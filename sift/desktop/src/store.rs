//! Saved reviews: the metadata, findings and packet files `sift review` writes.
use std::collections::{BTreeMap, BTreeSet};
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
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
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
}

#[derive(Clone, Debug)]
pub struct Saved {
    pub meta: Meta,
    base: PathBuf,
}

/// A review that has started and not finished, whichever Sift started it.
#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    pub model: String,
    pub passes: Vec<(String, bool)>,
    pub tools: usize,
}

#[derive(Default)]
pub struct Store {
    /// Finished reviews per PR, newest first.
    pub finished: BTreeMap<PrKey, Vec<Saved>>,
    pub running: BTreeMap<PrKey, Running>,
    /// PRs whose newest review you have not opened yet.
    pub unopened: BTreeSet<PrKey>,
    /// Where it was loaded from.
    pub dir: Option<PathBuf>,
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

    fn is_open(&self) -> bool {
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

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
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

#[derive(Clone, Debug, Deserialize, Serialize)]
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
        let files = fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path());
        let mut files: Vec<PathBuf> = files.filter(|path| path.extension().is_some_and(|extension| extension == "json")).collect();
        files.sort_unstable_by(|a, b| b.cmp(a));
        files.into_iter().filter_map(|file| Some(Saved { meta: serde_json::from_slice(&fs::read(&file).ok()?).ok()?, base: file.with_extension("") })).collect()
    }

    /// Tells this review from every other.
    pub fn id(&self) -> &Path {
        &self.base
    }

    pub fn by_agent(&self) -> bool {
        !self.meta.tool.starts_with(READER)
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
        for file in [self.meta_file(), self.findings_file(), self.packet_file(), self.progress_file(), self.lock_file()] {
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

    pub fn submitted(&self) -> Option<String> {
        fs::read_to_string(self.submitted_file()).ok()
    }

    pub fn mark_submitted(&self, how: &str) -> Result<(), String> {
        fs::write(self.submitted_file(), how).map_err(|e| e.to_string())
    }

    fn written_findings(&self) -> Result<Findings, String> {
        let path = self.findings_file();
        let data = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The findings, each with a title that fits a list.
    pub fn findings(&self) -> Result<Findings, String> {
        let mut findings = self.written_findings()?;
        for finding in &mut findings.findings {
            let named = if finding.title.trim().is_empty() { words::headline(&finding.comment) } else { finding.title.replace('`', "") };
            finding.title = words::title(&named);
        }
        Ok(findings)
    }

    /// Changes the findings as they are written now, whoever else changed them since.
    pub fn edit(&self, change: impl FnOnce(&mut Vec<Finding>)) -> Result<(), String> {
        let mut findings = self.written_findings()?;
        change(&mut findings.findings);
        let json = serde_json::to_string_pretty(&findings).map_err(|e| e.to_string())?;
        replace_file(&self.findings_file(), json + "\n")
    }

    pub fn edit_one(&self, index: usize, change: impl FnOnce(&mut Finding)) -> Result<(), String> {
        self.edit(|findings| {
            if let Some(finding) = findings.get_mut(index) {
                change(finding);
            }
        })
    }

    pub fn saved_at(&self) -> Option<SystemTime> {
        fs::metadata(self.review_file()).and_then(|m| m.modified()).ok()
    }

    fn running(&self) -> Option<Running> {
        is_held(&self.lock_file()).then(|| progress(&fs::read_to_string(self.progress_file()).unwrap_or_default(), self.meta.model.clone()))
    }
}

fn has_content(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|file| file.len() > 0)
}

impl Store {
    pub fn load(dir: &Path) -> Store {
        let mut store = Store { dir: Some(dir.into()), ..Store::default() };
        for saved in Saved::all(dir) {
            let key = saved.meta.key.clone();
            // Its run still checks a review that the agent just wrote.
            if let Some(running) = saved.running() {
                store.running.entry(key).or_insert(running);
            } else if saved.is_finished() {
                store.finished.entry(key).or_default().push(saved);
            }
        }
        store.unopened = store.finished.iter().filter(|(_, reviews)| reviews[0].unopened_file().exists()).map(|(key, _)| key.clone()).collect();
        store
    }

    pub fn opened(&mut self, key: &PrKey) -> Result<(), String> {
        if !self.unopened.remove(key) {
            return Ok(());
        }
        self.newest(key).map_or(Ok(()), |saved| fs::remove_file(saved.unopened_file())).map_err(|e| e.to_string())
    }

    pub fn newest(&self, key: &PrKey) -> Option<&Saved> {
        self.finished.get(key)?.first()
    }

    /// Copies the reader's unposted flags from older reviews into the newest one.
    pub fn carry_flags(&self, key: &PrKey) -> Result<(), String> {
        let Some([newest, older @ ..]) = self.finished.get(key).map(Vec::as_slice) else { return Ok(()) };
        let mut known = newest.findings()?.findings;
        let had = known.len();
        for finding in older.iter().filter_map(|saved| saved.findings().ok()).flat_map(|review| review.findings) {
            if finding.flag.is_some() && finding.is_open() && known.iter().all(|other| other.flag != finding.flag) {
                known.push(finding);
            }
        }
        let carried = known.split_off(had);
        if carried.is_empty() { Ok(()) } else { newest.edit(|findings| findings.extend(carried)) }
    }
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
    fn unposted_flags_move_to_the_newest_review_once() {
        let dir = Scratch::new("flags-test").unwrap();
        let flag = |id: &str, decision| Finding { flag: Some(id.into()), decision: Some(decision), ..finding("P2", "bug", &[]) };
        for (day, findings) in [
            (1, vec![flag("a", Decision::Keep), flag("b", Decision::Posted), flag("c", Decision::Skip), finding("P1", "bug", &[])]),
            (2, vec![finding("P2", "bug", &[])]),
        ] {
            finished(&dir.0, 1, day, "t", &serde_json::json!({"tldr": "t", "findings": findings}).to_string());
        }
        let (store, key) = (Store::load(&dir.0), PrKey::new("o/r", 1));
        for _ in 0..2 {
            store.carry_flags(&key).unwrap();
            let flags: Vec<_> = store.newest(&key).unwrap().findings().unwrap().findings.into_iter().map(|f| f.flag).collect();
            assert_eq!(flags, [None, Some("a".to_owned())]);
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
    fn a_store_separates_finished_running_and_broken_reviews() {
        let dir = Scratch::new("store-test").unwrap();
        for (day, title) in [(1, "old"), (2, "new")] {
            finished(&dir.0, 1, day, title, r#"{"tldr": "t", "findings": []}"#);
        }
        let unfinished = [(2, "running"), (4, "interrupted")].map(|(pr, title)| finished(&dir.0, pr, 3, title, "{}"));
        for saved in &unfinished {
            fs::write(saved.review_file(), "").unwrap();
        }
        let checked = finished(&dir.0, 5, 3, "written, and still being checked", "{}");
        let _running = [&unfinished[0], &checked].map(|saved| saved.hold().unwrap());
        // Not held and let go: a program that another test starts could still have it.
        fs::write(unfinished[1].lock_file(), "").unwrap();
        fs::write(dir.0.join("20260104-000000__o_r__3__x.json"), "{").unwrap();

        let store = Store::load(&dir.0);
        assert_eq!(store.newest(&PrKey::new("o/r", 1)).unwrap().meta.title, "new");
        assert_eq!(store.finished.len(), 1);
        assert_eq!(store.running.keys().collect::<Vec<_>>(), [&PrKey::new("o/r", 2), &PrKey::new("o/r", 5)]);
    }

    #[test]
    fn an_edit_keeps_what_sift_does_not_know() {
        let dir = Scratch::new("edit-test").unwrap();
        let saved = finished(&dir.0, 1, 1, "t", r#"{"tldr":"t","extra":1,"findings":[{"file":"a","line":1,"anchor":"x","category":"bug","severity":"P1","title":"t","comment":"c","specialist":"security","verification":[{"model":"m","verdict":"confirmed","reason":"r","seen":2}]}]}"#);
        saved.edit_one(0, |finding| finding.comment = "edited".into()).unwrap();
        assert_eq!(saved.findings().unwrap().tally(), Tally { total: 1, undecided: 1, kept: 0 });
        saved.edit_one(0, |finding| finding.decision = Some(Decision::Keep)).unwrap();
        let findings = saved.findings().unwrap();
        assert_eq!(findings.tally(), Tally { total: 1, undecided: 0, kept: 1 });
        assert_eq!((findings.findings[0].comment.as_str(), findings.findings[0].anchor.as_str()), ("edited", "x"));
        let finding = &findings.findings[0];
        assert_eq!((&findings.other["extra"], &finding.other["specialist"], &finding.verification[0].other["seen"]), (&Value::from(1), &Value::from("security"), &Value::from(2)));
    }
}
