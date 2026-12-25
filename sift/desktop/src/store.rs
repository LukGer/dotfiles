//! Reviews: the files `sift review` writes, and what Sift makes of them.
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::pr::PrKey;
use crate::process::{hold, is_held, replace_file};
use crate::words;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Workflow {
    Classic,
    Agent,
    Paired,
    Direct,
}

impl Workflow {
    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::Agent => "Optimized · Agent",
            Self::Paired => "Optimized · Paired",
            Self::Direct => "Optimized · Direct",
        }
    }
}

/// What a review is of and how it was made. The plugins in `sift/review` read it too.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Meta {
    #[serde(flatten)]
    pub key: PrKey,
    #[serde(default = "words::untitled", deserialize_with = "words::read_title")]
    pub title: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub sha: String,
    /// Local time.
    #[serde(default)]
    pub at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub middle_model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub verification_model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<Workflow>,
    #[serde(default)]
    pub packet_context_lines: usize,
    #[serde(default)]
    pub delta: bool,
    /// The OpenCode session that writes the review.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session: String,
    /// Where the agent works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// Empty when the review had only the diff.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub merge_base: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
}

impl Meta {
    pub fn at(now: NaiveDateTime) -> Meta {
        Meta { at: now.format("%Y-%m-%d %H:%M").to_string(), ..Meta::default() }
    }

    pub fn by_agent(&self) -> bool {
        !self.tool.starts_with(READER)
    }
}

/// A finished review, with what you decided about it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Review {
    pub id: String,
    pub meta: Meta,
    pub findings: Findings,
    /// How you submitted it.
    pub submitted: Option<String>,
    /// Whether you have not opened it yet.
    pub unopened: bool,
    pub saved_at: Option<SystemTime>,
}

/// The files of a review.
#[derive(Clone, Debug)]
pub struct Saved {
    pub meta: Meta,
    base: PathBuf,
}

/// A review that has started and not finished, whichever Sift started it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Running {
    pub model: String,
    pub passes: Vec<(String, bool)>,
    pub tools: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Verification {
    pub model: String,
    pub verdict: String,
    pub reason: String,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Keep,
    Skip,
    Posted,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Finding {
    pub file: String,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u32>,
    #[serde(default)]
    pub anchor: String,
    pub category: String,
    pub severity: String,
    pub title: String,
    pub comment: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verification: Vec<Verification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// The id of a finding the reader flagged. Posting leaves the AI signature off these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<String>,
    /// The screen a flag is about, until an agent finds the line behind it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Attached>,
    /// What an agent wrote that Sift does not show.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Attached {
    pub label: String,
    pub file: PathBuf,
    /// Where GitHub hosts it. Posting uploads the ones without.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirmation {
    Confirmed,
    Disputed,
    Uncertain,
    Unverified,
}

impl Finding {
    /// Whether it should not be merged like this.
    pub fn is_urgent(&self) -> bool {
        matches!(self.severity.as_str(), "P0" | "P1")
    }

    pub fn is_minor(&self) -> bool {
        self.severity == "P3"
    }

    /// The title as lists show it.
    pub fn headline(&self) -> String {
        let named = if self.title.trim().is_empty() { words::headline(&self.comment) } else { self.title.replace('`', "") };
        words::title(&named)
    }

    pub fn is_open(&self) -> bool {
        matches!(self.decision, None | Some(Decision::Keep))
    }

    /// A flag no agent has looked at yet.
    pub fn is_unchecked(&self) -> bool {
        self.flag.is_some() && self.verification.is_empty() && self.is_open()
    }

    pub fn confirmation(&self) -> Confirmation {
        if self.verification.is_empty() {
            return Confirmation::Unverified;
        }
        if self.verification.iter().any(|vote| vote.verdict == "refuted") {
            return Confirmation::Disputed;
        }
        if self.verification.last().is_some_and(|last| last.verdict == "confirmed") {
            return Confirmation::Confirmed;
        }
        Confirmation::Uncertain
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Findings {
    #[serde(default)]
    pub tldr: String,
    #[serde(default)]
    pub since_last_review: Vec<Previous>,
    #[serde(default)]
    pub coverage_gaps: Vec<String>,
    #[serde(default)]
    pub findings: Vec<Finding>,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Previous {
    pub finding: String,
    pub status: String,
    #[serde(default)]
    pub note: String,
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub total: usize,
    pub undecided: usize,
    pub kept: usize,
}

impl Findings {
    pub fn reopened(&self, finding: &Finding) -> bool {
        self.since_last_review.iter().any(|old| old.status == "open" && old.finding.trim().eq_ignore_ascii_case(finding.title.trim()))
    }

    pub fn tally(&self) -> Tally {
        let count = |decision| self.findings.iter().filter(|finding| finding.decision == decision).count();
        Tally { total: self.findings.len(), undecided: count(None), kept: count(Some(Decision::Keep)) }
    }
}

/// The tool of a review that holds only the reader's flags.
pub const READER: &str = "you";

impl Saved {
    /// A new review in `dir`. Names start with when it did, so that they sort by age.
    pub fn new(dir: &Path, meta: Meta, started: NaiveDateTime, name: &str) -> Saved {
        let name = format!("{}__{}__{name}", started.format("%Y%m%d-%H%M%S"), meta.key.file_name());
        let named = |n: u32| Saved { meta: meta.clone(), base: dir.join(if n > 1 { format!("{name}{n}") } else { name.clone() }) };
        (1..).map(named).find(|saved| !saved.meta_file().exists()).expect("a free name")
    }

    pub fn all(dir: &Path) -> Vec<Saved> {
        Saved::unknown(dir, &BTreeSet::new())
    }

    /// The reviews whose names are not in `known`, the newest first.
    pub fn unknown(dir: &Path, known: &BTreeSet<String>) -> Vec<Saved> {
        let files = fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path());
        let mut files: Vec<PathBuf> = files.filter(|path| path.extension().is_some_and(|extension| extension == "json")).collect();
        files.retain(|path| path.file_stem().is_some_and(|name| !known.contains(&*name.to_string_lossy())));
        files.sort_unstable_by(|a, b| b.cmp(a));
        files.into_iter().filter_map(|file| Some(Saved { meta: serde_json::from_slice(&fs::read(&file).ok()?).ok()?, base: file.with_extension("") })).collect()
    }

    /// Tells this review from every other.
    pub fn id(&self) -> &Path {
        &self.base
    }

    /// The store it is in.
    pub fn dir(&self) -> Option<&Path> {
        self.base.parent()
    }

    pub fn name(&self) -> String {
        self.base.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// The files of the review `id`, whose metadata does not matter.
    pub fn named(dir: &Path, id: &str) -> Saved {
        Saved { meta: Meta::default(), base: dir.join(id) }
    }

    fn file(&self, extension: &str) -> PathBuf {
        // Names can contain dots, so this adds instead of replacing.
        self.base.with_added_extension(extension)
    }

    fn meta_file(&self) -> PathBuf {
        self.file("json")
    }

    pub fn review_file(&self) -> PathBuf {
        self.file("md")
    }

    pub fn findings_file(&self) -> PathBuf {
        self.file("findings")
    }

    pub fn packet_file(&self) -> PathBuf {
        self.file("packet.md")
    }

    /// Where the progress plugin writes what the agent does.
    pub fn progress_file(&self) -> PathBuf {
        self.file("progress")
    }

    pub fn save_meta(&self) -> Result<(), String> {
        replace_file(&self.meta_file(), format!("{:#}\n", serde_json::json!(self.meta)))
    }

    /// Whether the agent wrote its review. Its findings may have been set aside since.
    pub fn is_written(&self) -> bool {
        has_content(&self.review_file())
    }

    pub fn is_finished(&self) -> bool {
        self.is_written() && has_content(&self.findings_file())
    }

    pub fn ready(&self) -> bool {
        self.is_finished() && !is_held(&self.lock_file())
    }

    fn lock_file(&self) -> PathBuf {
        self.file("lock")
    }

    /// Marks this review as running for as long as the file lives. `None` when another run has it.
    pub fn hold(&self) -> Option<File> {
        hold(&self.lock_file())
    }

    /// Removes a review that never started.
    pub fn discard(&self) {
        for file in [self.meta_file(), self.findings_file(), self.packet_file(), self.progress_file(), self.previous_file(), self.lock_file()] {
            let _ = fs::remove_file(file);
        }
    }

    /// Sets findings aside that do not hold up, and returns where.
    pub fn reject_findings(&self) -> Result<PathBuf, String> {
        let invalid = self.file("findings.invalid");
        fs::rename(self.findings_file(), &invalid).map_err(|e| e.to_string())?;
        Ok(invalid)
    }

    /// The empty file beside a review that you have not opened yet. A review can finish while the
    /// window is closed, so this is not kept in the window.
    fn unopened_file(&self) -> PathBuf {
        self.file("unopened")
    }

    pub fn mark_unopened(&self) -> Result<(), String> {
        fs::write(self.unopened_file(), "").map_err(|e| e.to_string())
    }

    fn submitted_file(&self) -> PathBuf {
        self.file("submitted")
    }

    pub fn findings(&self) -> Result<Findings, String> {
        let path = self.findings_file();
        let data = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The findings with your decisions, as they were when the next review started.
    pub fn previous_file(&self) -> PathBuf {
        self.file("previous")
    }

    /// The finished review these files hold.
    pub fn review(&self) -> Result<Review, String> {
        Ok(Review {
            id: self.name(),
            meta: self.meta.clone(),
            findings: self.findings()?,
            submitted: fs::read_to_string(self.submitted_file()).ok(),
            unopened: self.unopened_file().exists(),
            saved_at: self.saved_at(),
        })
    }

    fn saved_at(&self) -> Option<SystemTime> {
        fs::metadata(self.review_file()).and_then(|m| m.modified()).ok()
    }

    pub fn running(&self) -> Option<Running> {
        is_held(&self.lock_file()).then(|| progress(&fs::read_to_string(self.progress_file()).unwrap_or_default(), self.meta.model.clone()))
    }
}

fn has_content(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|file| file.len() > 0)
}

fn progress(events: &str, model: String) -> Running {
    let mut running = Running { model, passes: Vec::new(), tools: 0 };
    for event in events.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        let label = event["label"].as_str().unwrap_or_default();
        match event["kind"].as_str() {
            Some("agent_start") => running.passes.push((label.into(), false)),
            Some("agent_end") => {
                if let Some(pass) = running.passes.iter_mut().rev().find(|(name, done)| name == label && !done) {
                    pass.1 = true;
                }
            }
            Some("tool") => running.tools += 1,
            _ => {}
        }
    }
    running
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::process::Scratch;

    fn finding(severity: &str, category: &str, verdicts: &[&str]) -> Finding {
        let verification = verdicts.iter().map(|v| Verification { model: "m".into(), verdict: (*v).into(), ..Verification::default() }).collect();
        Finding { file: "src/a.ts".into(), line: 9, category: category.into(), severity: severity.into(), verification, ..Finding::default() }
    }

    /// Writes a finished review of o/r#`pr`, `day` days in.
    fn finished(dir: &Path, pr: u64, day: u64, title: &str, findings: &str) -> Saved {
        let meta = Meta { key: PrKey::new("o/r", pr), title: title.into(), ..Meta::default() };
        let saved = Saved::new(dir, meta, NaiveDateTime::default() + Duration::from_secs(day * 86_400), "x");
        saved.save_meta().unwrap();
        fs::write(saved.review_file(), "review").unwrap();
        fs::write(saved.findings_file(), findings).unwrap();
        saved
    }

    #[test]
    fn findings_the_verifiers_did_not_confirm_say_so() {
        for (verdicts, confirmation) in [
            (&[][..], Confirmation::Unverified),
            (&["confirmed"], Confirmation::Confirmed),
            (&["uncertain"], Confirmation::Uncertain),
            (&["uncertain", "confirmed"], Confirmation::Confirmed),
            (&["refuted", "confirmed"], Confirmation::Disputed),
        ] {
            assert_eq!(finding("P1", "bug", verdicts).confirmation(), confirmation, "{verdicts:?}");
        }
    }

    #[test]
    fn only_open_flags_wait_for_a_check() {
        let flag = Finding { flag: Some("1".into()), decision: Some(Decision::Keep), ..Finding::default() };
        for (finding, waits) in [
            (flag.clone(), true),
            (Finding { decision: None, ..flag.clone() }, true),
            (Finding { flag: None, ..flag.clone() }, false),
            (Finding { decision: Some(Decision::Skip), ..flag.clone() }, false),
            (Finding { decision: Some(Decision::Posted), ..flag.clone() }, false),
            (Finding { verification: self::finding("P2", "bug", &["uncertain"]).verification, ..flag.clone() }, false),
        ] {
            assert_eq!(finding.is_unchecked(), waits, "{finding:?}");
        }
    }

    #[test]
    fn progress_pairs_passes_that_share_a_label() {
        let events = r#"{"kind":"tool","label":"read"}
{"kind":"agent_start","label":"Deep"}
{"kind":"agent_start","label":"Deep"}
{"kind":"agent_end","label":"Deep"}
not json"#;
        let running = progress(events, "opus".into());
        assert_eq!(running.passes, [("Deep".into(), false), ("Deep".into(), true)]);
        assert_eq!(running.tools, 1);
    }

    #[test]
    fn only_a_finished_review_that_no_run_holds_is_ready() {
        let dir = Scratch::new("store-test").unwrap();
        let ready = finished(&dir.0, 1, 1, "ready", r#"{"tldr": "t", "findings": []}"#);
        let checked = finished(&dir.0, 2, 2, "written, and still being checked", "{}");
        let interrupted = finished(&dir.0, 3, 3, "interrupted", "{}");
        fs::write(interrupted.review_file(), "").unwrap();
        let _run = checked.hold().unwrap();
        fs::write(dir.0.join("20260104-000000__o_r__4__x.json"), "{").unwrap();
        for (saved, is_ready, is_running) in [(&ready, true, false), (&checked, false, true), (&interrupted, false, false)] {
            assert_eq!((saved.ready(), saved.running().is_some()), (is_ready, is_running), "{}", saved.meta.title);
        }
        let titles = |known: &[&Saved]| Saved::unknown(&dir.0, &known.iter().map(|saved| saved.name()).collect()).iter().map(|saved| saved.meta.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&[]), ["interrupted", "written, and still being checked", "ready"]);
        assert_eq!(titles(&[&checked, &interrupted]), ["ready"]);
    }
}
