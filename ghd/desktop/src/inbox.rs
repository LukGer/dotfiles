//! The rows of `ghd inbox --watch`, grouped in the terminal inbox's sections.
use std::fs;

use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::{paths, words};
use crate::store::PrKey;

#[derive(Clone, Debug, Deserialize)]
pub struct Row {
    pub pr: Pr,
    #[serde(default)]
    pub signals: Vec<Signal>,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub last_read: Option<DateTime<Utc>>,
}

/// One line of `ghd inbox --watch`.
#[derive(Debug, Deserialize)]
pub struct Update {
    pub rows: Option<Vec<Row>>,
    /// The PRs that newly need you.
    #[serde(default)]
    pub alerts: Vec<Alert>,
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Deserialize)]
pub struct Alert {
    /// The PR, as `PrKey::id` writes it.
    pub key: String,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Pr {
    pub repo: String,
    pub number: u64,
    #[serde(deserialize_with = "words::read_title")]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default, rename = "HeadSHA")]
    pub head_sha: String,
    #[serde(default)]
    pub author: Option<Author>,
    #[serde(default)]
    pub checks_failed: bool,
    #[serde(default)]
    pub mergeable: String,
    #[serde(default)]
    pub head_committed_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Author {
    Login(String),
    Actor { login: String },
}

impl Author {
    pub fn login(&self) -> &str {
        match self {
            Author::Login(login) | Author::Actor { login } => login,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Signal {
    pub kind: String,
    #[serde(default)]
    pub who: String,
    /// What happened, as a sentence.
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Review,
    Conversation,
    OnYours,
    YoursToMove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalTone {
    Normal,
    Warning,
    Danger,
    Success,
}

impl Signal {
    pub fn asks_for_review(&self) -> bool {
        self.kind.starts_with("review requested")
    }

    /// Rows that an older ghd cached have no sentence.
    pub fn says(&self) -> &str {
        if self.text.is_empty() { &self.kind } else { &self.text }
    }

    /// A signal in a row's few words, matching the terminal inbox's `label`.
    pub fn short_label(&self) -> String {
        match self.kind.as_str() {
            "review requested" | "bot review" => self.who.clone(),
            "review requested, already reviewed" => format!("{} · reviewed", self.who),
            "review requested, already approved" => format!("{} · approved", self.who),
            "reply" if self.count > 1 => format!("{} replied ×{}", self.who, self.count),
            "reply" => format!("{} replied", self.who),
            "mention" => format!("{} mentioned you", self.who),
            "changes requested" => format!("{}: changes", self.who),
            "approved" | "commented" => format!("{}: {}", self.who, self.kind),
            "merge conflict" => "conflict".into(),
            other => other.to_owned(),
        }
    }

    pub fn tone(&self) -> SignalTone {
        match self.kind.as_str() {
            "changes requested" => SignalTone::Warning,
            "checks failing" | "merge conflict" => SignalTone::Danger,
            "ready to merge" | "approved" => SignalTone::Success,
            _ => SignalTone::Normal,
        }
    }
}

impl Row {
    pub fn key(&self) -> PrKey {
        PrKey::new(self.pr.repo.clone(), self.pr.number)
    }

    /// The first signal is the most urgent one and decides the section.
    pub fn section(&self) -> Section {
        match self.signals.first().map_or("", |s| s.kind.as_str()) {
            kind if kind.starts_with("review requested") => Section::Review,
            "reply" | "mention" => Section::Conversation,
            "ready to merge" | "checks failing" | "merge conflict" => Section::YoursToMove,
            _ => Section::OnYours,
        }
    }

    /// A review request that a colleague already reviewed or approved.
    pub fn is_covered(&self) -> bool {
        self.signals.first().is_some_and(|signal| signal.kind.starts_with("review requested, already"))
    }

    pub fn is_bot(&self) -> bool {
        self.signals.first().is_some_and(|signal| signal.kind == "bot review")
    }

    pub fn who(&self) -> String {
        self.signals.first().map(|signal| signal.who.clone()).unwrap_or_default()
    }

    /// What happened in a row's few words, matching the terminal inbox's `rowLabel`.
    pub fn signal_label(&self) -> String {
        let Some(first) = self.signals.first() else { return String::new() };
        let base = first.short_label();
        let more = self.signals.len().saturating_sub(1);
        if more > 0 { format!("{base} +{more}") } else { base }
    }

    pub fn tone(&self) -> SignalTone {
        self.signals.first().map_or(SignalTone::Normal, Signal::tone)
    }
}

/// How long ago `at` was, in one unit.
pub fn age(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let minutes = (now - at).num_minutes();
    match minutes {
        ..1 => "now".into(),
        1..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", minutes / 60),
        1440..525_600 => format!("{}d", minutes / 1440),
        _ => format!("{}y", minutes / 525_600),
    }
}

fn parse(json: &[u8]) -> Result<Vec<Row>, String> {
    // An empty inbox is `null`.
    serde_json::from_slice::<Option<Vec<Row>>>(json).map(Option::unwrap_or_default).map_err(|e| e.to_string())
}

/// The rows the terminal inbox last saw, so the window opens with content.
pub fn cached() -> Vec<Row> {
    fs::read(paths::cache().join("inbox-rows.json")).ok().and_then(|data| parse(&data).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals_choose_the_section_and_what_it_says() {
        for (kind, section, covered, bot, label) in [
            ("review requested", Section::Review, false, false, "ada"),
            ("review requested, already reviewed", Section::Review, true, false, "ada · reviewed"),
            ("review requested, already approved", Section::Review, true, false, "ada · approved"),
            ("reply", Section::Conversation, false, false, "ada replied"),
            ("mention", Section::Conversation, false, false, "ada mentioned you"),
            ("changes requested", Section::OnYours, false, false, "ada: changes"),
            ("bot review", Section::OnYours, false, true, "ada"),
            ("merge conflict", Section::YoursToMove, false, false, "conflict"),
        ] {
            let json = format!(r#"[{{"pr":{{"Repo":"o/r","Number":1,"Title":"t"}},"signals":[{{"kind":"{kind}","who":"ada"}}]}}]"#);
            let row = &parse(json.as_bytes()).unwrap()[0];
            assert_eq!((row.section(), row.is_covered(), row.is_bot(), row.signal_label().as_str(), row.who().as_str()), (section, covered, bot, label, "ada"), "{kind}");
        }
    }

    #[test]
    fn an_update_has_rows_or_says_what_failed() {
        for (line, rows, alerts, error) in [
            (r#"{"rows":[{"pr":{"Repo":"o/r","Number":1,"Title":"t"},"unread":true}],"alerts":[{"key":"o/r#1","text":"ada replied"}]}"#, Some(1), 1, ""),
            (r#"{"rows":null,"error":"offline"}"#, None, 0, "offline"),
        ] {
            let update: Update = serde_json::from_str(line).unwrap();
            assert_eq!((update.rows.map(|rows| rows.len()), update.alerts.len(), update.error.as_str()), (rows, alerts, error));
        }
    }

    #[test]
    fn ages_use_one_unit() {
        let now = Utc::now();
        for (minutes, shown) in [(-3, "now"), (0, "now"), (59, "59m"), (60, "1h"), (1439, "23h"), (4320, "3d"), (525_599, "364d"), (525_600, "1y"), (1_576_800, "3y")] {
            assert_eq!(age(now - chrono::Duration::minutes(minutes), now), shown);
        }
    }

    #[test]
    fn an_empty_inbox_is_not_an_error() {
        assert!(parse(b"null").unwrap().is_empty());
        assert!(parse(b"nope").is_err());
    }
}
