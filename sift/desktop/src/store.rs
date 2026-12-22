//! Saved reviews: the metadata, findings and packet files `sift review` writes.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{fs, io};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{visual_run, words};

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PrKey {
    pub repo: String,
    pub number: u64,
}

impl PrKey {
    /// `owner/repo#42`, as the inbox and the command line write it.
    pub fn id(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }

    pub fn parse(id: &str) -> Option<PrKey> {
        let (repo, number) = id.split_once('#')?;
        repo.contains('/').then_some(PrKey::new(repo, number.parse().ok()?))
    }

    pub fn new(repo: impl Into<String>, number: u64) -> PrKey {
        PrKey { repo: repo.into(), number }
    }

    pub fn url(&self) -> String {
        format!("https://github.com/{}/pull/{}", self.repo, self.number)
    }

    /// `unity #15543`
    pub fn short(&self) -> String {
        format!("{} #{}", self.repo.rsplit('/').next().unwrap_or(&self.repo), self.number)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Meta {
    pub repo: String,
    pub pr: u64,
    #[serde(default = "words::untitled", deserialize_with = "words::read_title")]
    pub title: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub sha: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub merge_base: String,
}

/// `base` with `.extension` added. Ids can contain dots, so this appends instead of replacing.
pub fn beside(base: &Path, extension: &str) -> PathBuf {
    let mut path = base.as_os_str().to_owned();
    path.push(".");
    path.push(extension);
    path.into()
}

#[derive(Clone, Debug)]
pub struct Saved {
    pub meta: Meta,
    /// The review's path without an extension.
    pub base: PathBuf,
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
    pub visual: BTreeMap<PrKey, visual_run::Status>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Verification {
    pub model: String,
    pub verdict: String,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Keep,
    Skip,
    Posted,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Finding {
    pub file: String,
    pub line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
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
    /// The screenshots a flag is about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Attached>,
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
    pub fn is_minor(&self) -> bool {
        self.severity == "P3"
    }

    /// A flag no agent has looked at yet.
    pub fn is_unchecked(&self) -> bool {
        self.flag.is_some() && self.verification.is_empty() && matches!(self.decision, None | Some(Decision::Keep))
    }

    /// Whether the verifiers confirmed this finding.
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

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Findings {
    #[serde(default)]
    pub tldr: String,
    #[serde(default)]
    pub since_last_review: Vec<Previous>,
    #[serde(default)]
    pub coverage_gaps: Vec<String>,
    #[serde(default)]
    pub findings: Vec<Finding>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Previous {
    pub finding: String,
    pub status: String,
    #[serde(default)]
    pub note: String,
}

/// How far the reader is through a review.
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

/// The tool name `sift save` gives a review that holds only the reader's flags.
pub const READER: &str = "you";

impl Saved {
    pub fn by_agent(&self) -> bool {
        !self.meta.tool.starts_with(READER)
    }

    /// A file of this review.
    pub fn file(&self, extension: &str) -> PathBuf {
        beside(&self.base, extension)
    }

    pub fn findings(&self) -> Result<Findings, String> {
        let path = self.file("findings");
        let data = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut findings: Findings = serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", path.display()))?;
        for finding in &mut findings.findings {
            let named = if finding.title.trim().is_empty() { words::headline(&finding.comment) } else { finding.title.replace('`', "") };
            finding.title = words::title(&named);
        }
        Ok(findings)
    }

    /// Changes the findings file, keeping every key this app does not model.
    fn rewrite(&self, change: impl FnOnce(&mut Vec<Value>)) -> io::Result<()> {
        let path = self.file("findings");
        let mut data: Value = serde_json::from_slice(&fs::read(&path)?)?;
        change(data["findings"].as_array_mut().ok_or_else(|| io::Error::other("the review has no list of findings"))?);
        fs::write(path, serde_json::to_string_pretty(&data)? + "\n")
    }

    pub fn set(&self, index: usize, field: &str, value: impl Serialize) -> io::Result<()> {
        let value = serde_json::to_value(value)?;
        self.rewrite(|findings| {
            if let Some(finding) = findings.get_mut(index) {
                finding[field] = value;
            }
        })
    }

    pub fn add(&self, finding: &Finding) -> io::Result<()> {
        let finding = serde_json::to_value(finding)?;
        self.rewrite(|findings| findings.push(finding))
    }

    pub fn packet(&self) -> Packet {
        fs::read_to_string(self.file("packet.md")).map(|text| Packet::parse(&text)).unwrap_or_default()
    }

    pub fn saved_at(&self) -> Option<SystemTime> {
        fs::metadata(self.file("md")).and_then(|m| m.modified()).ok()
    }
}

/// The parts of a review packet the app shows.
#[derive(Debug, Default, PartialEq)]
pub struct Packet {
    pub description: String,
    pub diff: String,
}

impl Packet {
    pub fn parse(text: &str) -> Packet {
        // PR descriptions have headings of their own, so the diff is the last `## Diff`.
        let (context, diff) = text.rsplit_once("\n## Diff\n").unwrap_or((text, ""));
        let diff = diff.trim_start().strip_prefix("```diff\n").unwrap_or(diff);
        let diff = diff.trim_end().strip_suffix("```").unwrap_or(diff);
        let description = context.split_once("\n## Description\n").map_or("", |(_, rest)| rest);
        let description = description.rsplit_once("\n## Commits\n").map_or(description, |(body, _)| body);
        Packet { description: description.trim().into(), diff: diff.into() }
    }
}

/// A run whose files have been quiet this long was interrupted.
const STALLED: Duration = Duration::from_secs(15 * 60);

impl Store {
    pub fn load(dir: &Path) -> Store {
        let mut store = Store { visual: visual_run::load(dir), ..Store::default() };
        let mut bases: Vec<PathBuf> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .map(|path| path.with_extension(""))
            .collect();
        // Names start with the time the review did.
        bases.sort_unstable_by(|a, b| b.cmp(a));
        for base in bases {
            let Some(meta) = fs::read(base.with_extension("json")).ok().and_then(|data| serde_json::from_slice::<Meta>(&data).ok()) else {
                continue;
            };
            let key = PrKey::new(meta.repo.clone(), meta.pr);
            let saved = Saved { meta, base };
            let finished = fs::metadata(saved.file("md")).is_ok_and(|m| m.len() > 0) && saved.file("findings").exists();
            if finished {
                store.finished.entry(key).or_default().push(saved);
            } else if !store.finished.contains_key(&key) && let Some(running) = saved.running() {
                store.running.entry(key).or_insert(running);
            }
        }
        store
    }

    pub fn newest(&self, key: &PrKey) -> Option<&Saved> {
        self.finished.get(key)?.first()
    }

    /// Copies the reader's unposted flags from older reviews into the newest one.
    pub fn carry_flags(&self, key: &PrKey) -> io::Result<()> {
        let Some([newest, older @ ..]) = self.finished.get(key).map(Vec::as_slice) else { return Ok(()) };
        let mut known = newest.findings().map_err(io::Error::other)?.findings;
        for finding in older.iter().filter_map(|saved| saved.findings().ok()).flat_map(|review| review.findings) {
            let open = finding.flag.is_some() && matches!(finding.decision, None | Some(Decision::Keep));
            if open && known.iter().all(|other| other.flag != finding.flag) {
                newest.add(&finding)?;
                known.push(finding);
            }
        }
        Ok(())
    }
}

impl Saved {
    fn running(&self) -> Option<Running> {
        let touched = ["progress", "json"].iter().filter_map(|e| fs::metadata(self.file(e)).ok()?.modified().ok()).max()?;
        if touched.elapsed().unwrap_or_default() > STALLED {
            return None;
        }
        let events = fs::read_to_string(self.file("progress")).unwrap_or_default();
        Some(progress(&events, self.meta.model.clone()))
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
    use super::*;

    fn finding(severity: &str, category: &str, verdicts: &[&str]) -> Finding {
        let verification = verdicts.iter().map(|v| Verification { model: "m".into(), verdict: (*v).into(), reason: String::new() }).collect();
        Finding {
            file: "src/a.ts".into(), line: 9, start_line: None, category: category.into(), severity: severity.into(),
            title: String::new(), comment: String::new(), detail: String::new(), verification,
            anchor: String::new(), decision: None, flag: None, screen: None, pictures: Vec::new(),
        }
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
    fn unposted_flags_move_to_the_newest_review_once() {
        let dir = std::env::temp_dir().join(format!("sift-flags-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let flag = |id: &str, decision| Finding { flag: Some(id.into()), decision: Some(decision), ..finding("P2", "bug", &[]) };
        for (name, findings) in [
            ("20260101-000000", vec![flag("a", Decision::Keep), flag("b", Decision::Posted), flag("c", Decision::Skip), finding("P1", "bug", &[])]),
            ("20260102-000000", vec![finding("P2", "bug", &[])]),
        ] {
            fs::write(dir.join(format!("{name}.json")), r#"{"repo":"o/r","pr":1}"#).unwrap();
            fs::write(dir.join(format!("{name}.md")), "review").unwrap();
            fs::write(dir.join(format!("{name}.findings")), serde_json::json!({"tldr": "t", "findings": findings}).to_string()).unwrap();
        }
        let (store, key) = (Store::load(&dir), PrKey::new("o/r", 1));
        for _ in 0..2 {
            store.carry_flags(&key).unwrap();
            let flags: Vec<_> = store.newest(&key).unwrap().findings().unwrap().findings.into_iter().map(|f| f.flag).collect();
            assert_eq!(flags, [None, Some("a".to_owned())]);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_pr_id_needs_a_repository_and_a_number() {
        for (id, key) in [("o/r#4", Some(PrKey::new("o/r", 4))), ("r#4", None), ("o/r", None), ("o/r#x", None)] {
            assert_eq!(PrKey::parse(id), key, "{id}");
            assert!(key.is_none_or(|key| key.id() == id));
        }
    }

    #[test]
    fn packets_split_into_description_and_diff() {
        for (text, description, diff) in [
            ("# t\n## Description\nHi\n\n## Summary\nmore\n## Commits\nx\n## Diff\n```diff\ndiff --git a/a b/a\n```\n", "Hi\n\n## Summary\nmore", "diff --git a/a b/a\n"),
            ("# t\n## Description\nHi\n## Diff\nfake\n## Commits\nx\n## Diff\n```diff\nreal\n```\n", "Hi\n## Diff\nfake", "real\n"),
            ("nothing", "", ""),
        ] {
            assert_eq!(Packet::parse(text), Packet { description: description.into(), diff: diff.into() });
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
        let dir = std::env::temp_dir().join(format!("sift-store-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        let meta = |pr: u64, title: &str| format!(r#"{{"repo":"o/r","pr":{pr},"title":"{title}"}}"#);
        for (name, title) in [("20260101-000000__o_r__1__x", "old"), ("20260102-000000__o_r__1__x", "new")] {
            write(&format!("{name}.json"), &meta(1, title));
            write(&format!("{name}.md"), "review");
            write(&format!("{name}.findings"), r#"{"tldr":"t","extra":1,"findings":[{"file":"a","line":1,"anchor":"x","category":"bug","severity":"P1","title":"t","comment":"c"}]}"#);
        }
        write("20260103-000000__o_r__2__x.json", &meta(2, "running"));
        write("20260104-000000__o_r__3__x.json", "{");

        let store = Store::load(&dir);
        let newest = store.newest(&PrKey::new("o/r", 1)).unwrap();
        assert_eq!(newest.meta.title, "new");
        assert_eq!(store.running.keys().collect::<Vec<_>>(), [&PrKey::new("o/r", 2)]);

        newest.set(0, "comment", "edited").unwrap();
        assert_eq!(newest.findings().unwrap().tally(), Tally { total: 1, undecided: 1, kept: 0 });
        newest.set(0, "decision", Decision::Keep).unwrap();
        assert_eq!(newest.findings().unwrap().tally(), Tally { total: 1, undecided: 0, kept: 1 });
        assert_eq!(newest.findings().unwrap().findings[0].comment, "edited");
        let raw = fs::read_to_string(newest.file("findings")).unwrap();
        assert!(raw.contains("\"extra\": 1") && raw.contains("\"anchor\": \"x\""), "unknown keys survive: {raw}");
        fs::remove_dir_all(dir).unwrap();
    }
}
