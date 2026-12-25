//! What Sift asks of GitHub about one PR, through `gh`, and the pictures GitHub hosts.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths;
use crate::pr::PrKey;
use crate::process::{replace_file, run, run_with_input};
use crate::words;

pub fn gh(args: &[&str]) -> Result<Vec<u8>, String> {
    run(Command::new("gh").args(args))
}

/// A PR as GitHub has it now.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Pull {
    #[serde(deserialize_with = "words::read_title")]
    pub title: String,
    pub body: String,
    pub author: Author,
    #[serde(rename = "headRefName")]
    pub branch: String,
    #[serde(rename = "baseRefName")]
    pub base: String,
    #[serde(rename = "baseRefOid")]
    pub base_sha: String,
    #[serde(rename = "headRefOid")]
    pub head: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Author {
    pub login: String,
}

pub fn pull(key: &PrKey) -> Result<Pull, String> {
    let json = gh(&["pr", "view", &key.number.to_string(), "--repo", &key.repo, "--json", "title,body,author,headRefName,baseRefName,baseRefOid,headRefOid"])?;
    serde_json::from_slice(&json).map_err(|e| e.to_string())
}

pub fn diff_bytes(key: &PrKey) -> Result<Vec<u8>, String> {
    gh(&["pr", "diff", &key.number.to_string(), "--repo", &key.repo, "--color", "never"])
}

pub fn diff(key: &PrKey) -> Result<String, String> {
    diff_bytes(key).map(|diff| String::from_utf8_lossy(&diff).into_owned())
}

/// Runs `curl` as you. The token goes through stdin, where `ps` cannot see it.
fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let token = gh(&["auth", "token"])?;
    let header = format!("header = \"Authorization: Bearer {}\"\n", String::from_utf8_lossy(&token).trim());
    run_with_input(Command::new("curl").args(["--fail", "--silent", "--show-error", "--max-time", "60", "--config", "-"]).args(args), &header)
}

const ASSETS: &str = "https://github.com/user-attachments/assets/";

/// Where the attachment at `url` is cached. GitHub never changes one, so a cached file stays good.
pub fn attachment_file(url: &str) -> Option<PathBuf> {
    let id = url.strip_prefix(ASSETS)?;
    let safe = !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    safe.then(|| paths::cache().join("attachments").join(id))
}

/// Downloads an attachment, which a private repository serves only with a token.
pub fn download(url: &str) -> Result<PathBuf, String> {
    let file = attachment_file(url).ok_or("not a GitHub attachment")?;
    if !file.exists() {
        // curl drops the token on the redirect to GitHub's storage host.
        let picture = curl(&["--location", url])?;
        file.parent().map_or(Ok(()), fs::create_dir_all).map_err(|e| e.to_string())?;
        replace_file(&file, picture)?;
    }
    Ok(file)
}

/// The type of a picture, from its first bytes.
pub fn picture_type(data: &[u8]) -> Result<&'static str, String> {
    match data {
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Ok("webp"),
        [0x89, b'P', b'N', b'G', ..] => Ok("png"),
        [0xff, 0xd8, 0xff, ..] => Ok("jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Ok("gif"),
        _ => Err("not a PNG, JPEG, GIF or WebP picture".into()),
    }
}

/// Hosts a local picture on GitHub as `gh pr comment --attach` does, and returns its URL.
pub fn upload(repo: &str, path: &Path, name: &str) -> Result<String, String> {
    let kind = picture_type(&fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?)?;
    let repository = gh(&["api", &format!("repos/{repo}"), "--jq", ".id"])?;
    let query = [("name", format!("{name}.{kind}")), ("content_type", format!("image/{kind}")), ("repository_id", String::from_utf8_lossy(&repository).trim().to_owned())];
    let query: Vec<String> = query.iter().map(|(key, value)| format!("{key}={}", encode(value))).collect();
    let reply = curl(&[
        "-X", "POST", "-H", "Content-Type: application/octet-stream", "-H", "Accept: application/vnd.github+json",
        "--data-binary", &format!("@{}", path.display()), &format!("https://uploads.github.com/user-attachments/assets?{}", query.join("&")),
    ])?;
    let hosted: Value = serde_json::from_slice(&reply).map_err(|e| format!("GitHub's upload reply: {e}"))?;
    hosted["url"].as_str().map(str::to_owned).ok_or_else(|| "GitHub's upload reply has no URL".into())
}

/// `text` safe to put in a URL's query.
fn encode(text: &str) -> String {
    text.bytes().map(|byte| match byte {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(byte).to_string(),
        _ => format!("%{byte:02X}"),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_github_attachments_are_fetched_with_the_token() {
        for (url, allowed) in [
            ("https://github.com/user-attachments/assets/83a6fd4d-d8c2", true),
            ("https://github.com/user-attachments/assets/../../evil", false),
            ("https://github.com/user-attachments/assets/", false),
            ("https://example.com/a.png", false),
        ] {
            assert_eq!(attachment_file(url).is_some(), allowed, "{url}");
        }
    }

    #[test]
    fn pictures_are_named_by_their_content() {
        for (data, expected) in [(&b"\x89PNG\r\n"[..], Ok("png")), (b"\xff\xd8\xff\xe0", Ok("jpeg")), (b"GIF89a", Ok("gif")), (b"RIFF0000WEBP", Ok("webp")), (b"%PDF", Err(()))] {
            assert_eq!(picture_type(data).map_err(drop), expected);
        }
    }

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(encode("after shot.png"), "after%20shot.png");
        assert_eq!(encode("image/png"), "image%2Fpng");
    }
}
