//! The `ghd` and `gh` commands behind the app's actions. Every call blocks: run them off the UI
//! thread.
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};

use serde::Deserialize;

use crate::inbox::Update;
use crate::paths;
use crate::store::{Finding, PrKey, READER};

fn run(command: &mut Command) -> Result<Vec<u8>, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let output = command.stdin(Stdio::null()).output().map_err(|e| format!("{name}: {e}"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let error = String::from_utf8_lossy(&output.stderr);
    Err(error.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("failed without a message").to_owned())
}

/// Follows the inbox for as long as `ghd inbox --watch` runs, and returns why it ended. It takes
/// commands on the pipe `started` gets, and stops once that is dropped.
pub fn watch_inbox(started: impl FnOnce(ChildStdin), update: impl Fn(Update)) -> String {
    let child = Command::new(paths::ghd()).args(["inbox", "--watch"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return error.to_string(),
    };
    started(child.stdin.take().expect("stdin is piped"));
    for line in BufReader::new(child.stdout.take().expect("stdout is piped")).lines().map_while(Result::ok) {
        match serde_json::from_str(&line) {
            Ok(next) => update(next),
            Err(error) => update(Update { rows: None, alerts: Vec::new(), error: error.to_string() }),
        }
    }
    let mut errors = String::new();
    let _ = child.stderr.take().expect("stderr is piped").read_to_string(&mut errors);
    let _ = child.wait();
    errors.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("ghd inbox --watch ended").to_owned()
}

#[derive(Deserialize)]
pub struct Details {
    #[serde(deserialize_with = "crate::words::read_title")]
    pub title: String,
    pub body: String,
    #[serde(rename = "headRefName")]
    pub branch: String,
}

pub fn details(key: &PrKey) -> Result<Details, String> {
    let json = run(Command::new("gh").args(["pr", "view", &key.number.to_string(), "-R", &key.repo, "--json", "title,body,headRefName"]))?;
    serde_json::from_slice(&json).map_err(|e| e.to_string())
}

pub fn diff(key: &PrKey) -> Result<String, String> {
    let diff = run(Command::new("gh").args(["pr", "diff", &key.number.to_string(), "-R", &key.repo]))?;
    Ok(String::from_utf8_lossy(&diff).into_owned())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Submission {
    #[default]
    Pending,
    Comment,
    Approve,
}

impl Submission {
    pub fn label(self) -> &'static str {
        match self {
            Submission::Pending => "Pending",
            Submission::Comment => "Comment",
            Submission::Approve => "Approve",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Post {
    pub key: PrKey,
    pub findings_file: PathBuf,
    /// Positions in the findings file, counted from 0.
    pub picks: Vec<usize>,
    pub head: String,
    pub retry: Option<String>,
    pub submission: Submission,
    pub message: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct Posted {
    pub submitted: bool,
    pub retry: Option<String>,
    pub message: String,
    /// Positions in the findings file, counted from 1.
    #[serde(default)]
    pub posted: Vec<usize>,
    #[serde(default)]
    pub skipped: Vec<usize>,
}

fn post_command(post: &Post) -> Command {
    let number = post.key.number.to_string();
    // `ghd post` needs a finding to post, so a bare approval goes straight to GitHub.
    if post.picks.is_empty() {
        let mut command = Command::new("gh");
        command.args(["api", &format!("repos/{}/pulls/{number}/reviews", post.key.repo), "-f", "event=APPROVE",
            "-f", &format!("commit_id={}", post.head), "-f", &format!("body={}", post.message)]);
        return command;
    }
    let mut command = Command::new(paths::ghd());
    let picks: Vec<String> = post.picks.iter().map(|i| (i + 1).to_string()).collect();
    command.args(["post", &post.key.repo, &number, "--json", "--review"]).arg(&post.findings_file).args(["--pick", &picks.join(",")]);
    command.args(["--expected-head", &post.head]);
    if let Some(id) = &post.retry {
        command.args(["--retry-review", id]);
    }
    let event = match post.submission {
        Submission::Pending => return command,
        Submission::Comment => "COMMENT",
        Submission::Approve => "APPROVE",
    };
    command.args(["--event", event, "--message", &post.message]);
    command
}

pub fn post(post: &Post) -> Result<Posted, String> {
    if post.head.is_empty() {
        return Err("Refresh the inbox to verify the PR commit before posting.".into());
    }
    if post.picks.is_empty() {
        let head = run(Command::new("gh").args(["pr", "view", &post.key.number.to_string(), "-R", &post.key.repo, "--json", "headRefOid", "-q", ".headRefOid"]))?;
        if String::from_utf8_lossy(&head).trim() != post.head {
            return Err("New commits arrived. Refresh before approving.".into());
        }
    }
    let output = post_command(post).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    // A partial failure exits 1 and still reports what was posted.
    if let Ok(posted) = serde_json::from_slice::<Posted>(&output.stdout) {
        if posted.retry.is_some() {
            return Ok(posted);
        }
        if !output.status.success() || (!posted.submitted && post.submission != Submission::Pending) || posted.posted.len() + posted.skipped.len() != post.picks.len() {
            return Err(posted.message);
        }
        return Ok(posted);
    }
    if output.status.success() && post.picks.is_empty() {
        return Ok(Posted { submitted: true, message: format!("Approved {}.", post.key.short()), ..Posted::default() });
    }
    Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
}

pub fn models() -> Vec<String> {
    let favorites = fs::read_to_string(paths::favorite_models()).unwrap_or_default();
    let favorites: Vec<String> = favorites.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect();
    if favorites.is_empty() { vec!["claude-agent/opus#medium".into(), "openai/gpt-6.3-astra#high".into()] } else { favorites }
}

/// Every model OpenCode can review with.
pub fn all_models() -> Result<Vec<String>, String> {
    let listed = run(Command::new("opencode").arg("models"))?;
    Ok(String::from_utf8_lossy(&listed).split_whitespace().map(str::to_owned).collect())
}

/// Runs a review to its end. It is in its own process group, so it outlives the app.
pub fn review(key: &PrKey, model: &str, instructions: &str) -> Result<(), String> {
    let cache = paths::cache();
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let path = cache.join(format!("desktop-review-{}.log", key.number));
    let log = File::create(&path).map_err(|e| e.to_string())?;
    let status = Command::new(paths::ghd())
        .args(["review", &key.repo, &key.number.to_string(), "opencode", model, "--again", "--instructions", instructions])
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .process_group(0)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(format!("The review of {} failed. Its output is in {}", key.short(), path.display())) }
}

/// Saves the first flag on a PR that has no review yet, as a review of its own.
pub fn save_flag(key: &PrKey, flag: &Finding) -> Result<(), String> {
    let cache = paths::cache();
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let file = |extension: &str| cache.join(format!("flag-{}.{extension}", std::process::id()));
    let (text, findings) = (file("md"), file("findings"));
    fs::write(&text, "Flagged by hand.").map_err(|e| e.to_string())?;
    fs::write(&findings, serde_json::json!({"tldr": "", "findings": [flag]}).to_string()).map_err(|e| e.to_string())?;
    let saved = run(Command::new(paths::ghd()).args(["save", &key.repo, &key.number.to_string(), READER]).args([&text, &findings]));
    for file in [text, findings] {
        let _ = fs::remove_file(file);
    }
    saved.map(drop)
}

/// Has an agent check the reader's flags. Its verdicts go into the findings file.
pub fn verify(findings_file: &Path) -> Result<(), String> {
    run(Command::new(paths::ghd()).arg("verify").arg(findings_file)).map(drop)
}

pub fn has_visual_review(clone: &Path) -> bool {
    clone.join(".agents/skills/visual-review/SKILL.md").exists()
}

/// Opens Claude Code in a terminal window on the repository's visual-review skill. The skill asks
/// before it stops a running stack, so it needs somewhere to talk.
pub fn visual_review(clone: &Path, number: u64) -> Result<(), String> {
    run(Command::new(paths::ghd()).current_dir(clone).args(["open", "window", "claude", &format!("/visual-review {number}")])).map(drop)
}

/// Opens `ghd chat` about the PR in a terminal window, where it asks for the model.
#[derive(Deserialize)]
pub struct Answer {
    pub session: String,
    pub answer: String,
}

pub fn ask(key: &PrKey, model: &str, question: &str, session: Option<&str>) -> Result<Answer, String> {
    let mut command = Command::new(paths::ghd());
    command.args(["chat", &key.repo, &key.number.to_string(), "--model", model]).arg(format!("--ask={question}"));
    if let Some(session) = session {
        command.args(["--session", session]);
    }
    serde_json::from_slice(&run(&mut command)?).map_err(|error| error.to_string())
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
    if file.exists() {
        return Ok(file);
    }
    fs::create_dir_all(file.parent().unwrap_or(Path::new("/"))).map_err(|e| e.to_string())?;
    let token = run(Command::new("gh").args(["auth", "token"]))?;
    let partial = file.with_extension(format!("{}.partial", std::process::id()));
    // The token goes through stdin, where `ps` cannot see it. curl drops it on the redirect
    // to GitHub's storage host.
    let mut curl = Command::new("curl")
        .args(["-fsSL", "--max-time", "60", "-K", "-", "-o"])
        .arg(&partial)
        .arg(url)
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let header = format!("header = \"Authorization: token {}\"\n", String::from_utf8_lossy(&token).trim());
    curl.stdin.take().ok_or("curl has no stdin")?.write_all(header.as_bytes()).map_err(|e| e.to_string())?;
    if !curl.wait().map_err(|e| e.to_string())?.success() {
        let _ = fs::remove_file(partial);
        return Err("the image could not be downloaded".into());
    }
    fs::rename(partial, &file).map_err(|e| e.to_string())?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posting_names_findings_by_their_position_in_the_file() {
        for (picks, submission, expected) in [
            (vec![0, 2], Submission::Pending, "post o/r 7 --json --review /f --pick 1,3 --expected-head abc"),
            (vec![1], Submission::Comment, "post o/r 7 --json --review /f --pick 2 --expected-head abc --event COMMENT --message hi"),
            (vec![1], Submission::Approve, "post o/r 7 --json --review /f --pick 2 --expected-head abc --event APPROVE --message hi"),
            (vec![], Submission::Approve, "api repos/o/r/pulls/7/reviews -f event=APPROVE -f commit_id=abc -f body=hi"),
        ] {
            let post = Post { key: PrKey::new("o/r", 7), findings_file: "/f".into(), picks, head: "abc".into(), retry: None, submission, message: "hi".into() };
            let command = post_command(&post);
            let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy()).collect();
            assert_eq!(args.join(" "), expected);
        }
    }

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
}
