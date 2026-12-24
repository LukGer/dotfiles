//! The PR inbox: which open PRs need you to act, how urgently, and whether you have read what
//! changed. `watch` keeps it current; the rest says how a row reads.
mod github;
mod rows;
mod signals;
mod watch;

use std::fs;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::pr::PrKey;
use crate::{paths, words};

pub use rows::Marking;
pub use watch::{Command, Update, watch};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Row {
    pub pr: Pr,
    #[serde(default)]
    pub signals: Vec<Signal>,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub mine: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_read: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thread_id: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct Pr {
    pub repo: String,
    pub number: u64,
    #[serde(deserialize_with = "words::read_title")]
    pub title: String,
    #[serde(rename = "URL")]
    pub url: String,
    pub body: String,
    pub branch: String,
    pub author: Actor,
    pub is_draft: bool,
    pub created_at: Option<DateTime<Utc>>,
    pub mergeable: String,
    pub merge_state: String,
    pub review_decision: String,
    #[serde(rename = "HeadSHA")]
    pub head_sha: String,
    pub head_committed_at: Option<DateTime<Utc>>,
    pub checks_failed: bool,
    pub checks: Vec<Check>,
    pub reviews: Vec<Review>,
    pub comments: Vec<Comment>,
    pub threads: Vec<Thread>,
    pub review_requests: Vec<ReviewRequest>,
}

impl Pr {
    pub fn key(&self) -> PrKey {
        PrKey::new(self.repo.clone(), self.number)
    }

    pub fn has_conflicts(&self) -> bool {
        self.mergeable == "CONFLICTING"
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Actor {
    pub login: String,
    #[serde(rename = "__typename")]
    pub kind: String,
}

impl Actor {
    pub fn is_bot(&self) -> bool {
        self.kind == "Bot"
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Review {
    pub author: Actor,
    pub state: String,
    pub submitted_at: Option<DateTime<Utc>>,
    pub url: String,
    pub body: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Comment {
    pub author: Actor,
    pub created_at: Option<DateTime<Utc>>,
    pub url: String,
    pub body: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct Thread {
    pub is_resolved: bool,
    pub comments: Vec<Comment>,
}

/// Names a user login, or `team:<slug>` for a team.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct ReviewRequest {
    pub reviewer: String,
    pub at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct Check {
    pub failed: bool,
    pub at: Option<DateTime<Utc>>,
}

/// A reason to act on a PR. Kinds are declared most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub enum Kind {
    #[serde(rename = "review requested")]
    Requested,
    #[serde(rename = "review requested, already reviewed")]
    RequestedReviewed,
    #[serde(rename = "review requested, already approved")]
    RequestedApproved,
    #[serde(rename = "reply")]
    Reply,
    #[serde(rename = "mention")]
    Mention,
    #[serde(rename = "changes requested")]
    ChangesRequested,
    #[serde(rename = "approved")]
    Approved,
    #[serde(rename = "commented")]
    Commented,
    #[serde(rename = "bot review")]
    BotReview,
    #[serde(rename = "ready to merge")]
    ReadyToMerge,
    #[serde(rename = "checks failing")]
    ChecksFailing,
    #[serde(rename = "merge conflict")]
    Conflict,
}

/// One reason to act, from `who` at `at`. Conflicts have no time. `count` says how many threads
/// one person replied in, and is zero for a single one.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Signal {
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub who: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub count: usize,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Review,
    Conversation,
    OnYours,
    Approved,
    YoursToMove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalTone {
    Normal,
    Warning,
    Danger,
    Success,
}

impl Kind {
    fn asks_for_review(self) -> bool {
        self <= Kind::RequestedApproved
    }
}

impl Signal {
    pub fn asks_for_review(&self) -> bool {
        self.kind.asks_for_review()
    }

    pub fn says(&self) -> String {
        let who = &self.who;
        match self.kind {
            Kind::Requested => format!("{who} asked for your review"),
            Kind::RequestedReviewed => format!("{who} asked for your review; others already reviewed"),
            Kind::RequestedApproved => format!("{who} asked for your review; already approved"),
            Kind::Reply if self.count > 1 => format!("{who} replied in {} threads", self.count),
            Kind::Reply => format!("{who} replied in your thread"),
            Kind::Mention => format!("{who} mentioned you"),
            Kind::ChangesRequested => format!("{who} requested changes"),
            Kind::Approved => format!("{who} approved"),
            Kind::Commented => format!("{who} commented"),
            Kind::BotReview => format!("{who} reviewed"),
            Kind::ReadyToMerge => "Ready to merge".into(),
            Kind::ChecksFailing => "Checks failing".into(),
            Kind::Conflict => "Merge conflict".into(),
        }
    }

    fn short_label(&self) -> String {
        let who = &self.who;
        match self.kind {
            Kind::Requested => who.clone(),
            Kind::RequestedReviewed => format!("{who} · reviewed"),
            Kind::RequestedApproved => format!("{who} · approved"),
            Kind::Reply if self.count > 1 => format!("{who} replied ×{}", self.count),
            Kind::Reply => format!("{who} replied"),
            Kind::Mention => format!("{who} mentioned you"),
            Kind::ChangesRequested => format!("{who}: changes"),
            Kind::Approved => format!("{who}: approved"),
            Kind::Commented => format!("{who}: commented"),
            Kind::BotReview => format!("{who}: reviewed"),
            Kind::ReadyToMerge => "ready to merge".into(),
            Kind::ChecksFailing => "checks failing".into(),
            Kind::Conflict => "conflict".into(),
        }
    }

    pub fn tone(&self) -> SignalTone {
        match self.kind {
            Kind::ChangesRequested => SignalTone::Warning,
            Kind::ChecksFailing | Kind::Conflict => SignalTone::Danger,
            Kind::ReadyToMerge | Kind::Approved => SignalTone::Success,
            _ => SignalTone::Normal,
        }
    }
}

impl Row {
    pub fn key(&self) -> PrKey {
        self.pr.key()
    }

    fn top(&self) -> Option<Kind> {
        self.signals.first().map(|signal| signal.kind)
    }

    /// The first signal is the most urgent one and decides the section.
    pub fn section(&self) -> Section {
        match self.top() {
            None => Section::OnYours,
            Some(kind) if kind.asks_for_review() => Section::Review,
            Some(Kind::Reply | Kind::Mention) => Section::Conversation,
            Some(Kind::Approved) => Section::Approved,
            Some(Kind::ReadyToMerge | Kind::ChecksFailing | Kind::Conflict) => Section::YoursToMove,
            Some(_) => Section::OnYours,
        }
    }

    /// A review request that a colleague already reviewed or approved.
    pub fn is_covered(&self) -> bool {
        matches!(self.top(), Some(Kind::RequestedReviewed | Kind::RequestedApproved))
    }

    pub fn is_bot(&self) -> bool {
        self.top() == Some(Kind::BotReview)
    }

    /// The signal a row speaks for: the most urgent one, but once approved the section says
    /// that, so the latest one.
    pub fn headline(&self) -> Option<&Signal> {
        if self.section() == Section::Approved {
            self.signals.iter().max_by_key(|signal| signal.at)
        } else {
            self.signals.first()
        }
    }

    pub fn who(&self) -> String {
        self.headline().map(|signal| signal.who.clone()).unwrap_or_default()
    }

    pub fn signal_label(&self) -> String {
        let Some(headline) = self.headline() else { return String::new() };
        let base = headline.short_label();
        let more = self.signals.len().saturating_sub(1);
        if more > 0 { format!("{base} +{more}") } else { base }
    }

    pub fn tone(&self) -> SignalTone {
        self.headline().map_or(SignalTone::Normal, Signal::tone)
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

/// The rows last seen, so the window opens with content.
pub fn cached() -> Vec<Row> {
    fs::read(paths::inbox_rows()).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default()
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
            ("bot review", Section::OnYours, false, true, "ada: reviewed"),
            ("merge conflict", Section::YoursToMove, false, false, "conflict"),
        ] {
            let json = format!(r#"{{"pr":{{"Repo":"o/r","Number":1,"Title":"t"}},"signals":[{{"kind":"{kind}","who":"ada"}}]}}"#);
            let row: Row = serde_json::from_str(&json).unwrap();
            assert_eq!((row.section(), row.is_covered(), row.is_bot(), row.signal_label().as_str(), row.who().as_str()), (section, covered, bot, label, "ada"), "{kind}");
        }
    }

    #[test]
    fn an_approved_pr_says_its_latest_signal() {
        let signal = |kind: &str, who: &str, hour: u8| format!(r#"{{"kind":"{kind}","who":"{who}","at":"2026-01-01T{hour:02}:00:00Z"}}"#);
        for (signals, section, label, who, hour, tone) in [
            (vec![signal("approved", "ada", 1), signal("approved", "bo", 2), signal("bot review", "rabbit", 3)], Section::Approved, "rabbit: reviewed +2", "rabbit", 3, SignalTone::Normal),
            (vec![signal("approved", "ada", 2), signal("commented", "bo", 1)], Section::Approved, "ada: approved +1", "ada", 2, SignalTone::Success),
            (vec![signal("approved", "ada", 1), signal("checks failing", "", 4)], Section::Approved, "checks failing +1", "", 4, SignalTone::Danger),
            (vec![signal("changes requested", "ada", 1), signal("approved", "bo", 2)], Section::OnYours, "ada: changes +1", "ada", 1, SignalTone::Warning),
        ] {
            let json = format!(r#"{{"pr":{{"Repo":"o/r","Number":1,"Title":"t"}},"signals":[{}]}}"#, signals.join(","));
            let row: Row = serde_json::from_str(&json).unwrap();
            let at = row.headline().and_then(|signal| signal.at).map(|at| at.format("%H").to_string());
            assert_eq!((row.section(), row.signal_label().as_str(), row.who().as_str(), at, row.tone()), (section, label, who, Some(format!("{hour:02}")), tone), "{label}");
        }
    }

    #[test]
    fn ages_use_one_unit() {
        let now = Utc::now();
        for (minutes, shown) in [(-3, "now"), (0, "now"), (59, "59m"), (60, "1h"), (1439, "23h"), (4320, "3d"), (525_599, "364d"), (525_600, "1y"), (1_576_800, "3y")] {
            assert_eq!(age(now - chrono::Duration::minutes(minutes), now), shown);
        }
    }
}
