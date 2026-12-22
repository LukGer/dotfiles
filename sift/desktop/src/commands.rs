//! The `gh` and `opencode` commands behind the app's actions. Every call blocks: run them off the UI
//! thread.
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::paths;
use crate::store::{Finding, PrKey, READER};
use crate::visual_run::Start;

pub fn run(command: &mut Command) -> Result<Vec<u8>, String> {
    run_with_input(command, "")
}

/// Runs `command` with `input` on its standard input and returns its output, or the last line it
/// complained with.
pub fn run_with_input(command: &mut Command, input: &str) -> Result<Vec<u8>, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("{name}: {e}"))?;
    let mut stdin = child.stdin.take().ok_or_else(|| format!("{name} has no stdin"))?;
    let input = input.to_owned();
    // A large input must not block while the command's output fills up.
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let output = child.wait_with_output().map_err(|e| format!("{name}: {e}"))?;
    let _ = writer.join();
    if output.status.success() {
        return Ok(output.stdout);
    }
    let error = String::from_utf8_lossy(&output.stderr);
    Err(error.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("failed without a message").to_owned())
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

#[derive(Debug, Default, PartialEq)]
pub struct Posted {
    pub submitted: bool,
    pub retry: Option<String>,
    pub message: String,
    /// Positions in the findings file, counted from 1.
    pub posted: Vec<usize>,
    pub skipped: Vec<usize>,
}

/// A bare approval, which has no finding to post, goes straight to GitHub.
fn approve_command(post: &Post) -> Command {
    let mut command = Command::new("gh");
    command.args(["api", &format!("repos/{}/pulls/{}/reviews", post.key.repo, post.key.number), "-f", "event=APPROVE",
        "-f", &format!("commit_id={}", post.head), "-f", &format!("body={}", post.message)]);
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
        run(&mut approve_command(post))?;
        return Ok(Posted { submitted: true, message: format!("Approved {}.", post.key.short()), ..Posted::default() });
    }
    // A partial failure still reports what was posted, with the pending review to retry.
    let posted = crate::post::post(&crate::post::Gh, post)?;
    if posted.retry.is_none() && ((!posted.submitted && post.submission != Submission::Pending) || posted.posted.len() + posted.skipped.len() != post.picks.len()) {
        return Err(posted.message);
    }
    Ok(posted)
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

/// Runs a review to its end.
pub fn review(key: &PrKey, model: &str, instructions: &str) -> Result<(), String> {
    let args = ["review", &key.repo, &key.number.to_string(), "opencode", model, "--instructions", instructions];
    run_apart(&args, &format!("desktop-review-{}.log", key.number), &format!("The review of {}", key.short()))
}

/// Runs a visual review until it is done or needs an answer.
pub fn visual_review(key: &PrKey, start: Start) -> Result<(), String> {
    let (number, start) = (key.number.to_string(), start.args());
    let args: Vec<&str> = ["visual", &key.repo, &number].into_iter().chain(start.iter().map(String::as_str)).collect();
    run_apart(&args, &format!("desktop-visual-{}.log", key.number), &format!("The visual review of {}", key.short()))
}

/// Runs a `sift` command in its own process group, so it outlives the app.
fn run_apart(args: &[&str], log: &str, what: &str) -> Result<(), String> {
    let cache = paths::cache();
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let path = cache.join(log);
    let log = File::create(&path).map_err(|e| e.to_string())?;
    let status = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .process_group(0)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(format!("{what} failed. Its output is in {}", path.display())) }
}

/// Saves the first flag on a PR that has no review yet, as a review of its own.
pub fn save_flag(key: &PrKey, flag: &Finding) -> Result<(), String> {
    let findings = serde_json::json!({"tldr": "", "findings": [flag]}).to_string();
    crate::save::save(key, READER, "Flagged by hand.", &findings).map(drop)
}

pub fn has_visual_review(clone: &Path) -> bool {
    clone.join(".agents/skills/visual-review/SKILL.md").exists()
}

/// What an agent answered about a PR, and the OpenCode session to continue it in.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub session: String,
    pub answer: String,
}

/// Asks the `sift-chat` agent about the PR, with its description and diff fetched fresh, so it
/// needs no checkout.
pub fn ask(key: &PrKey, model: &str, question: &str, session: Option<&str>) -> Result<Answer, String> {
    let number = key.number.to_string();
    let view: serde_json::Value = serde_json::from_slice(&run(Command::new("gh").args(["pr", "view", &number, "--repo", &key.repo, "--json", "title,body,url,headRefName,baseRefName,headRefOid"]))?)
        .map_err(|e| e.to_string())?;
    let diff = run(Command::new("gh").args(["pr", "diff", &number, "--repo", &key.repo, "--color", "never"]))?;
    let scratch = Scratch::new("chat")?;
    fs::write(scratch.0.join("pr.md"), chat_context(key, &view, &String::from_utf8_lossy(&diff))).map_err(|e| e.to_string())?;
    let config = serde_json::json!({"default_agent": "sift-chat", "model": model, "instructions": ["pr.md"]});
    fs::write(scratch.0.join("opencode.json"), config.to_string()).map_err(|e| e.to_string())?;
    let mut command = crate::opencode::command(&scratch.0);
    command.args(["run", "--format", "json", "--agent", "sift-chat", "--model", model]);
    if let Some(session) = session {
        command.args(["--session", session]);
    }
    answer(&run_with_input(&mut command, question)?, session)
}

/// The PR as the chat agent first reads it. The diff goes in a file, never in an argument.
fn chat_context(key: &PrKey, view: &serde_json::Value, diff: &str) -> String {
    let text = |name: &str| view[name].as_str().unwrap_or_default().to_owned();
    let body = Some(text("body")).filter(|body| !body.is_empty()).unwrap_or_else(|| "(empty)".into());
    format!(
        "# {}: {}\n\n{}\nBranch: {} → {}\nHead when loaded: {}\n\n## Description\n\n{body}\n\n## Diff\n\n```diff\n{}\n```\n",
        key.id(), text("title"), text("url"), text("headRefName"), text("baseRefName"), text("headRefOid"), diff.trim_end(),
    )
}

/// The answer in OpenCode's JSON events, and the session they came from.
fn answer(events: &[u8], session: Option<&str>) -> Result<Answer, String> {
    let (mut parts, mut session) = (Vec::new(), session.map(str::to_owned));
    for line in String::from_utf8_lossy(events).lines().filter(|line| !line.trim().is_empty()) {
        let event: serde_json::Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
        if let Some(id) = event["sessionID"].as_str() {
            session = Some(id.into());
        }
        match event["type"].as_str() {
            Some("error") => return Err(format!("OpenCode: {}", event["error"])),
            Some("text") => parts.extend(event["part"]["text"].as_str().map(str::to_owned)),
            _ => {}
        }
    }
    match session {
        Some(session) if !parts.is_empty() => Ok(Answer { session, answer: parts.join("\n\n") }),
        _ => Err("OpenCode returned no answer or session.".into()),
    }
}

/// A directory of its own for one command, removed when dropped.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Result<Scratch, String> {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |at| at.as_nanos());
        let dir = std::env::temp_dir().join(format!("sift-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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
    fn a_bare_approval_goes_straight_to_github() {
        let post = Post { key: PrKey::new("o/r", 7), findings_file: "/f".into(), picks: vec![], head: "abc".into(), retry: None, submission: Submission::Approve, message: "hi".into() };
        let command = approve_command(&post);
        let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy()).collect();
        assert_eq!(args.join(" "), "api repos/o/r/pulls/7/reviews -f event=APPROVE -f commit_id=abc -f body=hi");
    }

    #[test]
    fn chat_reads_the_pr_from_a_file_with_its_description_and_diff() {
        let view = serde_json::json!({"title": "Example", "body": "", "url": "https://github.com/o/r/pull/1", "headRefName": "feature", "baseRefName": "main", "headRefOid": "abc"});
        let context = chat_context(&PrKey::new("o/r", 1), &view, "+changed line\n");
        assert_eq!(context, "# o/r#1: Example\n\nhttps://github.com/o/r/pull/1\nBranch: feature → main\nHead when loaded: abc\n\n## Description\n\n(empty)\n\n## Diff\n\n```diff\n+changed line\n```\n");
    }

    #[test]
    fn chat_answers_join_the_texts_and_keep_the_session() {
        let text = |word: &str| format!(r#"{{"sessionID": "ses_new", "type": "text", "part": {{"text": "{word}"}}}}"#);
        let answered = |answer: &str| Ok(Answer { session: "ses_new".into(), answer: answer.into() });
        for (events, session, expected) in [
            (format!("{}\n{}", text("First"), text("Second")), None, answered("First\n\nSecond")),
            (text("Again"), Some("ses_old"), answered("Again")),
            (r#"{"type": "text", "part": {"text": "Hi"}}"#.to_string(), Some("ses_old"), Ok(Answer { session: "ses_old".into(), answer: "Hi".into() })),
            (r#"{"type": "error", "error": "quota"}"#.to_string(), None, Err("OpenCode: \"quota\"".to_string())),
            (String::new(), Some("ses_old"), Err("OpenCode returned no answer or session.".to_string())),
        ] {
            assert_eq!(answer(events.as_bytes(), session), expected, "{events}");
        }
    }

    #[test]
    fn commands_take_large_input_and_say_why_they_failed() {
        let big = "x".repeat(1 << 20);
        assert_eq!(run_with_input(Command::new("wc").arg("-c"), &big).map(|out| String::from_utf8_lossy(&out).trim().to_owned()), Ok((1 << 20).to_string()));
        assert_eq!(run(Command::new("sh").args(["-c", "echo first >&2; echo last >&2; exit 3"])), Err("last".into()));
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
