//! Screenshots attached to findings: what type they are, and where GitHub hosts them.
use std::fs;
use std::process::Command;

use serde_json::Value;

/// The picture's type, from its first bytes.
pub fn extension(data: &[u8]) -> Result<&'static str, String> {
    match data {
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Ok("webp"),
        [0x89, b'P', b'N', b'G', ..] => Ok("png"),
        [0xff, 0xd8, 0xff, ..] => Ok("jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Ok("gif"),
        _ => Err("not a PNG, JPEG, GIF or WebP picture".into()),
    }
}

/// Hosts a local picture on GitHub as `gh pr comment --attach` does, and returns its URL.
pub fn upload(repo: &str, path: &str, name: &str) -> Result<String, String> {
    let data = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let kind = extension(&data)?;
    let gh = |args: &[&str]| crate::commands::run(Command::new("gh").args(args)).map(|out| String::from_utf8_lossy(&out).trim().to_owned());
    let repository = gh(&["api", &format!("repos/{repo}"), "--jq", ".id"])?;
    let token = gh(&["auth", "token"])?;
    let query = [("name", format!("{name}.{kind}")), ("content_type", format!("image/{kind}")), ("repository_id", repository)];
    let query: Vec<String> = query.iter().map(|(key, value)| format!("{key}={}", encode(value))).collect();
    let url = format!("https://uploads.github.com/user-attachments/assets?{}", query.join("&"));
    let config = format!("header = \"Authorization: Bearer {token}\"\n");
    let reply = crate::commands::run_with_input(
        Command::new("curl").args(["--silent", "--show-error", "--fail", "--max-time", "60", "--config", "-", "-X", "POST",
            "-H", "Content-Type: application/octet-stream", "-H", "Accept: application/vnd.github+json", "--data-binary"])
            .arg(format!("@{path}")).arg(url),
        &config,
    )?;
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

/// The hosted pictures side by side, each under its label.
pub fn markdown(pictures: &[Value]) -> String {
    let hosted: Vec<(&str, &str)> = pictures.iter().filter_map(|picture| Some((picture["label"].as_str().unwrap_or_default(), picture["url"].as_str()?))).collect();
    if hosted.is_empty() {
        return String::new();
    }
    let cells = |values: Vec<String>| format!("| {} |", values.join(" | "));
    [
        cells(hosted.iter().map(|(label, _)| label.to_string()).collect()),
        cells(hosted.iter().map(|_| "---".to_string()).collect()),
        cells(hosted.iter().map(|(label, url)| format!("![{label}]({url})")).collect()),
    ].join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn pictures_are_named_by_their_content() {
        for (data, expected) in [(&b"\x89PNG\r\n"[..], Ok("png")), (b"\xff\xd8\xff\xe0", Ok("jpeg")), (b"GIF89a", Ok("gif")), (b"RIFF0000WEBP", Ok("webp")), (b"%PDF", Err(()))] {
            assert_eq!(extension(data).map_err(drop), expected);
        }
    }

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(encode("after shot.png"), "after%20shot.png");
        assert_eq!(encode("image/png"), "image%2Fpng");
    }

    #[test]
    fn only_hosted_pictures_are_shown() {
        let shown = markdown(&[json!({"label": "Before", "url": "https://b"}), json!({"label": "After", "file": "/a"})]);
        assert_eq!(shown, "| Before |\n| --- |\n| ![Before](https://b) |");
        assert_eq!(markdown(&[json!({"label": "After", "file": "/a"})]), "");
    }
}
