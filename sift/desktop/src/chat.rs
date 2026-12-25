//! Asking an agent about a PR, in one OpenCode session per PR. The answer is followed as it is
//! written, but what counts is what OpenCode saved when the turn ended: its events are not kept,
//! so some may be missed.
use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::github::{self, Pull};
use crate::paths;
use crate::pr::PrKey;
use crate::process::{run_verbose, unique_id};

/// The largest PR to chat about. It travels as an argument, and macOS allows 1 MB of those.
const LARGEST: usize = 700_000;
pub const STOPPED: &str = "You stopped the answer.";
const EVENTS: [&str; 5] = ["session.text.delta", "session.execution.succeeded", "session.execution.failed", "session.execution.interrupted", "permission.asked"];
/// How often to look again for the end of a turn that OpenCode says is over.
const LOOKS: u32 = 30;

/// A question and what came of it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Turn {
    /// The question's message in OpenCode.
    pub id: String,
    pub question: String,
    pub answer: String,
    pub error: Option<String>,
    pub done: bool,
}

impl Turn {
    pub fn new(question: String) -> Result<Turn, String> {
        Ok(Turn { id: format!("msg_{}", unique_id()?), question, ..Turn::default() })
    }

    fn end(&mut self, ended: Result<(String, Option<String>), String>) {
        self.done = true;
        match ended {
            Ok((answer, error)) => (self.answer, self.error) = (answer, error),
            Err(error) => self.error = Some(error),
        }
    }
}

fn api(method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let mut command = Command::new("opencode");
    command.args(["api", method, path]);
    if let Some(body) = body {
        command.args(["-d", &body.to_string()]);
    }
    let reply = run_verbose(&mut command, "").map_err(|said| refusal(&said))?;
    if reply.iter().all(u8::is_ascii_whitespace) { Ok(Value::Null) } else { serde_json::from_slice(&reply).map_err(|e| format!("OpenCode: {e}")) }
}

/// What OpenCode said when it refused: its message, when it wrote one.
fn refusal(said: &str) -> String {
    let message = said.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).find_map(|line| line["message"].as_str().map(str::to_owned));
    // Its own errors come with a stack trace, the cause last.
    let error = said.lines().rev().find_map(|line| line.strip_prefix("Error: "));
    format!("OpenCode: {}", message.as_deref().or(error).or(said.lines().next_back()).unwrap_or("failed without a message"))
}

/// `provider/model#variant` as the API takes it.
fn model_ref(model: &str) -> Value {
    let (provider, name) = model.split_once('/').unwrap_or(("", model));
    match name.split_once('#') {
        Some((id, variant)) => json!({"providerID": provider, "id": id, "variant": variant}),
        None => json!({"providerID": provider, "id": name}),
    }
}

/// Gets the PR's session ready for a question: with `model`, and with the PR as it is now. Without
/// an `earlier` session it starts one.
pub fn prepare(key: &PrKey, model: &str, earlier: Option<String>) -> Result<String, String> {
    let entry = json!({"value": context(key, &github::pull(key)?, &github::diff(key)?)});
    if entry.to_string().len() > LARGEST {
        return Err("This PR is too large to chat about.".into());
    }
    let session = match earlier {
        Some(session) => {
            api("post", &format!("/api/session/{session}/model"), Some(&json!({"model": model_ref(model)})))?;
            session
        }
        None => {
            // Not in a repository, whose own instructions would join in.
            let dir = paths::cache().join("chat");
            fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let session = format!("ses_chat{}", unique_id()?);
            let title = format!("#{} chat", key.number);
            api("post", "/api/session", Some(&json!({"id": session, "agent": "sift-chat", "title": title, "model": model_ref(model), "location": {"directory": dir}})))?;
            session
        }
    };
    api("put", &format!("/api/experimental/session/{session}/instructions/entries/pr"), Some(&entry))?;
    Ok(session)
}

/// Asks `turn`'s question and waits for its end. `on_text` gets the answer so far, as it grows.
pub fn ask(session: &str, turn: &mut Turn, on_text: impl FnMut(&str)) {
    let asked = Events::listen().and_then(|events| {
        api("post", &format!("/api/session/{session}/prompt"), Some(&json!({"id": turn.id, "text": turn.question})))?;
        Ok(events)
    });
    match asked {
        Ok(events) => {
            events.follow(session, on_text);
            resume(session, turn);
        }
        Err(error) => turn.end(Err(error)),
    }
}

/// Waits for the end of a turn that was asked before.
pub fn resume(session: &str, turn: &mut Turn) {
    let ended = (0..LOOKS).find_map(|look| {
        if look > 0 {
            thread::sleep(Duration::from_secs(1));
        }
        let messages = api("post", &format!("/api/experimental/session/{session}/wait"), None).and_then(|_| api("get", &format!("/api/session/{session}/message?limit=200"), None));
        messages.map(|messages| ending(&messages["data"], &turn.id)).transpose()
    });
    turn.end(ended.unwrap_or_else(|| Err("OpenCode stopped without an answer.".into())));
}

pub fn stop(session: &str) -> Result<(), String> {
    api("post", &format!("/api/session/{session}/interrupt"), None).map(drop)
}

/// The answer to message `id`, with what went wrong, once its turn has ended. `messages` are the
/// newest first.
fn ending(messages: &Value, id: &str) -> Option<(String, Option<String>)> {
    let messages = messages.as_array()?;
    let Some(asked) = messages.iter().position(|message| message["id"] == id) else {
        return Some((String::new(), Some("OpenCode never got the question.".into())));
    };
    let since = &messages[..asked];
    let outcome = since.iter().find(|message| message["type"] == "idle")?["outcome"].as_str().unwrap_or_default();
    let said: Vec<&Value> = since.iter().rev().filter(|message| message["type"] == "assistant").collect();
    let parts = said.iter().filter_map(|message| message["content"].as_array()).flatten();
    let texts: Vec<&str> = parts.filter(|part| part["type"] == "text").filter_map(|part| part["text"].as_str()).filter(|text| !text.trim().is_empty()).collect();
    let error = match outcome {
        "interrupted" => Some(STOPPED.to_owned()),
        "succeeded" if texts.is_empty() => Some("OpenCode returned no answer.".to_owned()),
        "succeeded" => None,
        _ => Some(said.iter().rev().find_map(|message| message["error"]["message"].as_str()).unwrap_or("OpenCode could not answer.").to_owned()),
    };
    Some((texts.join("\n\n"), error))
}

/// What happens in OpenCode, from when `listen` returns.
struct Events(Child, Box<dyn BufRead>);

impl Events {
    fn listen() -> Result<Events, String> {
        let types: Vec<String> = EVENTS.iter().map(|name| format!("types={name}")).collect();
        let mut child = Command::new("opencode").args(["api", "get", &format!("/api/event?{}", types.join("&"))])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("opencode: {e}"))?;
        let mut out = BufReader::new(child.stdout.take().expect("piped stdout"));
        // It says that it is connected before anything else.
        let first = out.read_line(&mut String::new());
        let events = Events(child, Box::new(out));
        if first.is_ok_and(|read| read > 0) { Ok(events) } else { Err("OpenCode did not start.".into()) }
    }

    /// Returns when the turn of `session` ends, or the events do.
    fn follow(mut self, session: &str, mut on_text: impl FnMut(&str)) {
        let mut text = Text::default();
        let mut line = String::new();
        while { line.clear(); self.1.read_line(&mut line).is_ok_and(|read| read > 0) } {
            let Some(event) = line.strip_prefix("data: ").and_then(|data| serde_json::from_str::<Value>(data).ok()) else { continue };
            let data = &event["data"];
            if data["sessionID"] != session {
                continue;
            }
            match event["type"].as_str() {
                Some("session.text.delta") => on_text(text.add(data)),
                // Nobody sees the question here, and the agent would wait forever.
                Some("permission.asked") => {
                    let _ = api("post", &format!("/api/session/{session}/permission/{}/reply", data["id"].as_str().unwrap_or_default()), Some(&json!({"decision": "reject"})));
                }
                _ => return,
            }
        }
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The parts of an answer that is being written.
#[derive(Default)]
struct Text {
    so_far: String,
    part: Option<(Value, Value)>,
}

impl Text {
    fn add(&mut self, data: &Value) -> &str {
        let part = Some((data["assistantMessageID"].clone(), data["ordinal"].clone()));
        if self.part != part && !self.so_far.is_empty() {
            self.so_far.push_str("\n\n");
        }
        self.part = part;
        self.so_far.push_str(data["delta"].as_str().unwrap_or_default());
        &self.so_far
    }
}

/// The PR as the agent reads it.
fn context(key: &PrKey, pull: &Pull, diff: &str) -> String {
    let Pull { title, body, branch, base, head, .. } = pull;
    let body = if body.is_empty() { "(empty)" } else { body };
    format!(
        "# {}: {title}\n\n{}\nBranch: {branch} → {base}\nHead when loaded: {head}\n\n## Description\n\n{body}\n\n## Diff\n\n```diff\n{}\n```\n",
        key.id(), key.url(), diff.trim_end(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::Author;

    #[test]
    fn the_agent_reads_the_pr_with_its_description_and_diff() {
        let pull = Pull { title: "Example".into(), body: String::new(), author: Author { login: "ann".into() }, branch: "feature".into(), base: "main".into(), base_sha: "def".into(), head: "abc".into() };
        assert_eq!(context(&PrKey::new("o/r", 1), &pull, "+changed line\n"), "# o/r#1: Example\n\nhttps://github.com/o/r/pull/1\nBranch: feature → main\nHead when loaded: abc\n\n## Description\n\n(empty)\n\n## Diff\n\n```diff\n+changed line\n```\n");
    }

    #[test]
    fn models_are_named_as_the_api_takes_them() {
        for (model, expected) in [
            ("claude-agent/opus#medium", json!({"providerID": "claude-agent", "id": "opus", "variant": "medium"})),
            ("vercel/alibaba/qwen", json!({"providerID": "vercel", "id": "alibaba/qwen"})),
        ] {
            assert_eq!(model_ref(model), expected);
        }
    }

    #[test]
    fn a_turn_ends_with_what_opencode_saved_since_the_question() {
        let text = |text: &str| json!({"id": "a", "type": "assistant", "content": [{"type": "reasoning", "text": "hm"}, {"type": "text", "text": text}]});
        let idle = |outcome: &str| json!({"id": "i", "type": "idle", "outcome": outcome});
        let (question, earlier) = (json!({"id": "q", "type": "user"}), [idle("succeeded"), text("earlier")]);
        let failed = json!({"id": "a", "type": "assistant", "error": {"message": "Quota"}, "content": []});
        let some = |answer: &str, error: Option<&str>| Some((answer.to_owned(), error.map(str::to_owned)));
        for (since, expected) in [
            (vec![], None),
            (vec![text("half")], None),
            (vec![idle("succeeded"), text("two"), text("one")], some("one\n\ntwo", None)),
            (vec![idle("interrupted"), text("half")], some("half", Some("You stopped the answer."))),
            (vec![idle("failed"), failed], some("", Some("Quota"))),
            (vec![idle("succeeded")], some("", Some("OpenCode returned no answer."))),
        ] {
            let messages: Vec<Value> = since.into_iter().chain([question.clone()]).chain(earlier.clone()).collect();
            assert_eq!(ending(&json!(messages), "q"), expected, "{messages:?}");
        }
        assert_eq!(ending(&json!(earlier), "q"), some("", Some("OpenCode never got the question.")));
    }

    #[test]
    fn parts_of_an_answer_are_paragraphs() {
        let mut text = Text::default();
        for (message, ordinal, delta, so_far) in [("a", 0, "On", "On"), ("a", 0, "e", "One"), ("a", 1, "Two", "One\n\nTwo"), ("b", 1, "3", "One\n\nTwo\n\n3")] {
            assert_eq!(text.add(&json!({"assistantMessageID": message, "ordinal": ordinal, "delta": delta})), so_far);
        }
    }

    #[test]
    fn a_refusal_says_why() {
        for (said, expected) in [
            ("{\"message\":\"Session not found\"}\nHTTP 404 Not Found", "Session not found"),
            ("Error: exited\nError: Port 1 is in use.\n    at serve (a.js:2)\n", "Port 1 is in use."),
            ("no network", "no network"),
            ("", "failed without a message"),
        ] {
            assert_eq!(refusal(said), format!("OpenCode: {expected}"));
        }
    }
}
