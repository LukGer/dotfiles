//! Asking an agent about a PR.
use std::fs;

use rune::TextEdit;

use super::{App, focused};
use crate::github::{self, Pull};
use crate::opencode;
use crate::pr::PrKey;
use crate::process::Scratch;

pub struct Chat {
    pub input: TextEdit,
    pub model: usize,
    pub messages: Vec<(String, String)>,
    pub waiting: Option<String>,
    pub error: Option<String>,
    session: Option<String>,
    pub(super) scroll: bool,
}

impl Chat {
    pub(super) fn new(model: usize) -> Chat {
        Chat { input: focused(String::new()), model, messages: vec![], waiting: None, error: None, session: None, scroll: true }
    }
}

impl App {
    pub fn chat_mut(&mut self) -> Option<&mut Chat> {
        self.chats.get_mut(&self.pr.as_ref()?.key)
    }

    pub fn send(&mut self) {
        let Some(key) = self.chosen() else { return };
        let Some(chat) = self.chats.get_mut(&key) else { return };
        let Some(model) = self.models.get(chat.model).cloned() else { return };
        let question = chat.input.text.trim().to_owned();
        if question.is_empty() || chat.waiting.is_some() { return }
        chat.waiting = Some(question.clone());
        chat.input = focused(String::new());
        chat.error = None;
        chat.scroll = true;
        let session = chat.session.clone();
        let wanted = key.clone();
        self.background(move || ask(&wanted, &model, &question, session), move |app, result| {
            let Some(chat) = app.chats.get_mut(&key) else { return };
            let Some(question) = chat.waiting.take() else { return };
            match result {
                Ok(reply) => {
                    chat.session = Some(reply.session);
                    chat.messages.push((question, reply.answer));
                }
                Err(error) => {
                    chat.error = Some(error);
                    if chat.input.text.is_empty() {
                        chat.input = focused(question);
                    } else {
                        chat.error = Some(format!("{} · {question}", chat.error.take().unwrap_or_default()));
                    }
                }
            }
            chat.scroll = true;
        });
    }
}

struct Answer {
    session: String,
    answer: String,
}

/// Asks the `sift-chat` agent about the PR, with its description and diff fetched fresh, so it
/// needs no checkout. `session` continues an earlier conversation.
fn ask(key: &PrKey, model: &str, question: &str, session: Option<String>) -> Result<Answer, String> {
    let context = context(key, &github::pull(key)?, &github::diff(key)?);
    let config = serde_json::json!({"default_agent": "sift-chat", "model": model, "instructions": ["pr.md"]});
    let scratch = Scratch::new("chat")?;
    for (name, content) in [("pr.md", context), ("opencode.json", config.to_string())] {
        fs::write(scratch.0.join(name), content).map_err(|e| e.to_string())?;
    }
    let mut agent = opencode::agent(&scratch.0, "sift-chat", model);
    if let Some(session) = &session {
        agent.args(["--session", session]);
    }
    let reply = opencode::ask(&mut agent, question)?;
    match reply.session.or(session) {
        Some(session) if !reply.texts.is_empty() => Ok(Answer { session, answer: reply.texts.join("\n\n") }),
        _ => Err("OpenCode returned no answer or session.".into()),
    }
}

/// The PR as the agent first reads it. The diff goes in a file, never in an argument.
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
    fn chat_reads_the_pr_from_a_file_with_its_description_and_diff() {
        let pull = Pull { title: "Example".into(), body: String::new(), author: Author { login: "ann".into() }, branch: "feature".into(), base: "main".into(), base_sha: "def".into(), head: "abc".into() };
        assert_eq!(context(&PrKey::new("o/r", 1), &pull, "+changed line\n"), "# o/r#1: Example\n\nhttps://github.com/o/r/pull/1\nBranch: feature → main\nHead when loaded: abc\n\n## Description\n\n(empty)\n\n## Diff\n\n```diff\n+changed line\n```\n");
    }
}
