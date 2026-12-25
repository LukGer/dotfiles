//! The PR that the window shows.
use std::collections::BTreeSet;
use std::sync::LazyLock;
use std::thread;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rune_kit::diff::{Annotation, DiffMode, DiffState, LineRef, Side, parse};

use super::{App, Draft, Loading, Step, Tab, Target, element};
use crate::inbox::Signal;
use crate::pr::PrKey;
use crate::protocol::{Command, Dossier};
use crate::store::{Decision, Finding, Findings, Review};
use crate::visual::{self, Picture, Run, Shot};
use crate::words::file_names;
use crate::{github, snippet};

/// How long to stay on a PR before its changes and pictures are fetched.
const REST: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stop {
    /// A finding, or the summary after them.
    Row(usize),
    Shot(usize),
}

pub struct OpenPr {
    pub key: PrKey,
    pub title: String,
    pub(super) head: String,
    pub description: String,
    pub review: Option<Review>,
    /// Positions in `findings` as they are listed: the reader's flags, then by severity.
    pub order: Vec<usize>,
    /// The chosen row: the overview, then the findings in `order`, then the summary.
    pub cursor: usize,
    pub all_news: bool,
    /// When you had last read the PR as it was opened. What came after is news.
    last_read: Option<DateTime<Utc>>,
    pub why: bool,
    pub whole_summary: bool,
    pub show_previous: bool,
    pub snippet: DiffState,
    pub diff: DiffState,
    pub diff_loading: Loading,
    pub file_names: Vec<String>,
    pub file: usize,
    pub seen: BTreeSet<usize>,
    /// Scroll here once the changes have been laid out.
    pub(super) reveal: Option<LineRef>,
    pub(super) decided: Vec<(usize, Option<Decision>)>,
    pub visual: Option<Run>,
    pub can_run_visual: bool,
    pub changes_screens: bool,
    /// The ids of the screens you have looked at.
    pub looked: BTreeSet<String>,
    pub shot: usize,
    /// The screen that shows how it was before the change. Every other one shows how it is now.
    pub flipped: Option<usize>,
    pub draft: Option<Draft>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Overview,
    /// A position in the review's findings.
    Finding(usize),
    Summary,
}

impl App {
    pub fn open(&mut self, key: PrKey) {
        if self.posting.is_some() { return }
        self.go_in(key);
    }

    pub fn open_news(&mut self, key: PrKey) {
        self.open(key.clone());
        if self.asks(&key) && self.open_mut(&key).is_some() && self.posting.is_none() {
            self.go_to(Tab::Screens);
        }
    }

    pub(super) fn go_in(&mut self, key: PrKey) -> bool {
        let shown = self.show(key.clone());
        if shown {
            // It came in while you were busy with the review before it.
            if self.is_unopened(&key) && !self.is_drafting() {
                self.load(key.clone());
            }
            self.opened(&key);
            self.search = None;
            self.read_pr(&key);
        }
        shown
    }

    /// Shows the PR beside the inbox. Text that is being written keeps its PR open.
    pub fn show(&mut self, key: PrKey) -> bool {
        if self.posting.is_some() { return false }
        let Some(open) = &self.pr else {
            self.load(key);
            return true;
        };
        if open.key == key {
            return true;
        }
        if open.draft.as_ref().is_some_and(|draft| !draft.edit.text.trim().is_empty()) {
            self.fail("Save or cancel your comment first.");
            return false;
        }
        self.load(key);
        true
    }

    pub(super) fn load(&mut self, key: PrKey) {
        let review = self.reviews(&key).first().cloned();
        self.open_review(key.clone(), review);
        self.load_from_github(key);
    }

    /// The inbox has what GitHub says about its PRs, so this is for the others.
    pub(super) fn load_from_github(&mut self, key: PrKey) {
        if self.inbox_row(&key).is_some() {
            return;
        }
        self.ask(Command::Load(key.clone()), move |app, pull: Result<Option<github::Pull>, String>| {
            let Some(open) = app.open_mut(&key) else { return };
            match pull {
                Ok(Some(pull)) => (open.title, open.description, open.head) = (pull.title, pull.body, pull.head),
                Ok(None) => {}
                Err(error) => app.fail(format!("The PR did not load: {error}")),
            }
            app.load_pictures();
        });
    }

    pub fn open_review(&mut self, key: PrKey, review: Option<Review>) {
        let before = self.pr.take().filter(|open| open.key == key);
        let row = self.inbox_row(&key);
        let pr = row.map(|row| &row.pr);
        let mut open = OpenPr {
            title: pr.map(|pr| &pr.title).or(before.as_ref().map(|open| &open.title)).or(review.as_ref().map(|review| &review.meta.title)).cloned().unwrap_or_default(),
            description: pr.map(|pr| &pr.body).or(before.as_ref().map(|open| &open.description)).cloned().unwrap_or_default(),
            head: before.as_ref().map(|open| open.head.clone()).unwrap_or_default(),
            review: None,
            order: Vec::new(),
            cursor: 0,
            all_news: false,
            last_read: before.as_ref().map_or_else(|| row.and_then(|row| row.last_read), |open| open.last_read),
            why: true,
            whole_summary: false,
            show_previous: false,
            snippet: DiffState::new(Vec::new()),
            diff: DiffState::new(Vec::new()),
            diff_loading: Loading::Busy,
            file_names: Vec::new(),
            file: 0,
            seen: BTreeSet::new(),
            reveal: None,
            decided: Vec::new(),
            visual: None,
            can_run_visual: false,
            changes_screens: false,
            looked: BTreeSet::new(),
            shot: 0,
            flipped: None,
            draft: None,
            key,
        };
        open.diff.set_mode(self.diff_mode);
        if let Some(review) = review {
            open.show_review(review);
        }
        if let Some(dossier) = self.prs.get(&open.key) {
            open.take(dossier);
        }
        self.menu = false;
        self.picker = None;
        self.posting = None;
        if before.is_none() {
            self.history.clear();
            self.tab = Tab::Findings;
        }
        let key = open.key.clone();
        self.pr = Some(open);
        self.load_packet();
        self.background(|| thread::sleep(REST), move |app, ()| app.fetch(&key));
    }

    /// Gets what is not on this machine yet, once you rest on a PR.
    fn fetch(&mut self, key: &PrKey) {
        let Some(open) = self.open_mut(key) else { return };
        let needs_diff = open.diff_loading == Loading::Busy;
        self.load_pictures();
        if needs_diff {
            let key = key.clone();
            self.ask(Command::Diff(key.clone()), move |app, diff: Result<String, String>| {
                let Some(open) = app.open_mut(&key).filter(|open| open.diff_loading == Loading::Busy) else { return };
                match diff {
                    Ok(diff) => open.show_diff(&diff),
                    Err(error) => open.diff_loading = Loading::Failed(error),
                }
            });
        }
    }

    pub(super) fn open_key(&self) -> Option<PrKey> {
        self.pr.as_ref().map(|open| open.key.clone())
    }

    pub(super) fn open_mut(&mut self, key: &PrKey) -> Option<&mut OpenPr> {
        self.pr.as_mut().filter(|open| open.key == *key)
    }
}

impl OpenPr {
    pub(super) fn show_diff(&mut self, patch: &str) {
        let mode = self.diff.mode();
        self.diff = DiffState::new(parse(patch));
        self.diff.set_mode(mode);
        self.changes_screens = visual::shows_on_screen(patch);
        let paths: Vec<&str> = self.diff.files().iter().map(|file| file.path()).collect();
        self.file_names = file_names(&paths).into_iter().map(str::to_owned).collect();
        self.diff_loading = Loading::Ready;
        self.seen.clear();
        self.show_file(0);
        self.choose(self.cursor);
        self.annotate();
    }

    pub fn show_file(&mut self, file: usize) {
        self.file = file;
        self.seen.insert(file);
        self.diff.show_only(Some(file));
    }

    pub(super) fn show_review(&mut self, review: Review) {
        self.order = (0..review.findings.findings.len()).collect();
        self.order.sort_by_key(|&i| {
            let finding = &review.findings.findings[i];
            (!review.findings.reopened(finding), finding.flag.is_none(), finding.severity.clone())
        });
        self.review = Some(review);
        self.choose(self.cursor);
        self.annotate();
    }

    /// Takes what the server has on the PR now, but no other review than the one on show.
    pub(super) fn take(&mut self, dossier: &Dossier) {
        let latest = dossier.reviews.iter().find(|review| self.review.as_ref().is_some_and(|shown| shown.id == review.id && shown != *review));
        if let Some(latest) = latest {
            self.show_review(latest.clone());
        }
        let screens = &dossier.screens;
        self.can_run_visual = screens.can_capture;
        self.looked.clone_from(&screens.looked);
        if self.visual != screens.run {
            self.visual.clone_from(&screens.run);
            self.shot = self.shot.min(self.shots().len().saturating_sub(1));
            self.flipped = None;
        }
    }

    pub fn findings(&self) -> &Findings {
        static NONE: LazyLock<Findings> = LazyLock::new(Findings::default);
        self.review.as_ref().map_or(&NONE, |review| &review.findings)
    }

    /// How you submitted the review.
    pub fn submitted(&self) -> Option<&str> {
        self.review.as_ref()?.submitted.as_deref()
    }

    pub fn page(&self) -> Page {
        match self.cursor {
            0 => Page::Overview,
            row => self.finding_at(row).map_or(Page::Summary, Page::Finding),
        }
    }

    pub fn in_review(&self) -> bool {
        self.page() != Page::Overview
    }

    pub fn is_summary(&self) -> bool {
        self.page() == Page::Summary
    }

    /// Where a step through the review leads: past the findings, the screens and then the summary.
    /// `None` at the ends.
    pub(super) fn stop(&self, on: Tab, step: Step) -> Option<Stop> {
        let (findings, shots) = (self.order.len(), self.shots().len());
        let (at, first, last) = match on {
            Tab::Screens => (findings + self.shot, findings, (findings + shots).checked_sub(1)?),
            _ if self.is_summary() => (findings + shots, 0, findings + shots),
            _ => (self.cursor.checked_sub(1)?, 0, findings + shots),
        };
        let to = match step {
            Step::First => first,
            Step::Previous => at.checked_sub(1)?,
            Step::Next => at + 1,
            Step::Last => last,
        };
        if to < findings {
            Some(Stop::Row(to + 1))
        } else if to < findings + shots {
            Some(Stop::Shot(to - findings))
        } else {
            (to == findings + shots).then_some(Stop::Row(findings + 1))
        }
    }

    pub fn can_step(&self, on: Tab, step: Step) -> bool {
        self.stop(on, step).is_some()
    }

    pub fn can_undo(&self) -> bool {
        !self.decided.is_empty()
    }

    pub(super) fn review_id(&self) -> Option<String> {
        self.review.as_ref().map(|review| review.id.clone())
    }

    /// The finding that row `row` lists, as a position in `findings`.
    pub fn finding_at(&self, row: usize) -> Option<usize> {
        self.order.get(row.checked_sub(1)?).copied()
    }

    pub fn current(&self) -> Option<usize> {
        self.finding_at(self.cursor)
    }

    pub fn has_line(&self) -> bool {
        self.diff.cursor().is_some()
    }

    pub(super) fn next_undecided(&self) -> Option<usize> {
        let rows = (self.cursor + 1..=self.order.len()).chain(1..=self.cursor.min(self.order.len()));
        rows.filter(|_| self.submitted().is_none()).find(|&row| self.finding_at(row).is_some_and(|index| self.findings().findings[index].decision.is_none()))
    }

    pub(super) fn next_shot(&self) -> Option<usize> {
        let shots = (self.shot..self.shots().len()).chain(0..self.shot);
        shots.filter(|_| self.submitted().is_none()).find(|&shot| self.shots()[shot].needs_a_look(&self.looked))
    }

    pub fn shows_before(&self) -> bool {
        self.flipped == Some(self.shot)
    }

    /// How many screens there are to judge. Unchanged ones need no look.
    pub fn to_look(&self) -> usize {
        self.shots().iter().filter(|shot| shot.verdict.needs_a_look()).count()
    }

    pub fn unlooked(&self) -> usize {
        self.shots().iter().filter(|shot| shot.needs_a_look(&self.looked)).count()
    }

    pub fn has_more(&self) -> bool {
        self.next_undecided().is_some() || self.next_shot().is_some()
    }

    /// Whether the finding can still be kept or skipped. After submitting, only new flags can.
    pub fn can_decide(&self, index: usize) -> bool {
        self.findings().findings.get(index).is_some_and(|finding| finding.decision != Some(Decision::Posted) && (self.submitted().is_none() || finding.flag.is_some()))
    }

    /// Whether there is something to submit: anything at first, and new flags after that.
    pub fn can_post(&self) -> bool {
        self.submitted().is_none() || !self.picks().is_empty()
    }

    pub fn is_news(&self, signal: &Signal) -> bool {
        signal.at > self.last_read
    }

    /// Names the scroller of the chosen row's page, so that keys can scroll it.
    pub fn page_key(&self) -> String {
        format!("page-{}-{:?}", self.key.number, self.page())
    }

    pub fn choose(&mut self, row: usize) {
        let max_row = self.order.len() + 1;
        self.cursor = row.min(max_row);
        let cut = self.current().and_then(|i| {
            let (file, at) = self.place(i)?;
            let first = self.findings().findings[i].start_line.unwrap_or(at.line);
            snippet::around(&self.diff.files()[file], first, at.line)
        });
        let wraps = cut.as_ref().is_none_or(snippet::wraps);
        self.snippet = DiffState::new(cut.into_iter().collect());
        self.snippet.set_wrap(wraps);
    }

    pub(super) fn annotate(&mut self) {
        let placed = self.order.iter().enumerate().filter_map(|(row, &i)| self.place(i).map(|(file, at)| Annotation::new(file, at, (row + 1).to_string())));
        let mut notes: Vec<Annotation> = placed.collect();
        if let Some(Draft { target: Target::Lines(range), .. }) = &self.draft {
            let last = if range.end.line > range.start.line { range.end } else { range.start };
            notes.push(Annotation::new(range.file, last, element::DRAFT));
        }
        self.diff.set_annotations(notes);
    }

    pub fn place(&self, finding: usize) -> Option<(usize, LineRef)> {
        let finding = self.findings().findings.get(finding)?;
        let file = self.diff.file_index(&finding.file)?;
        let at = LineRef::new(Side::New, finding.line);
        self.diff.line_text(file, at).map(|_| (file, at))
    }

    pub fn is_split(&self) -> bool {
        self.diff.mode() == DiffMode::Split
    }

    pub(super) fn shows_finding(&self, finding: usize) -> bool {
        self.place(finding).is_some_and(|(file, _)| file == self.file)
    }

    pub fn unchecked(&self) -> usize {
        self.findings().findings.iter().filter(|finding| finding.is_unchecked()).count()
    }

    pub fn picks(&self) -> Vec<usize> {
        let kept = |(i, finding): (usize, &Finding)| (finding.decision == Some(Decision::Keep)).then_some(i);
        self.findings().findings.iter().enumerate().filter_map(kept).collect()
    }

    pub fn shots(&self) -> &[Shot] {
        self.visual.as_ref().map_or(&[], |run| &run.shots)
    }

    pub(super) fn pictures(&self) -> Vec<Picture> {
        let shots = self.shots().iter().flat_map(|shot| [shot.before.clone(), shot.after.clone()]).flatten();
        let links = self.description.split(['(', ')', '"', ' ', '\n']).filter(|part| github::attachment_file(part).is_some());
        let flagged = self.findings().findings.iter().flat_map(|finding| &finding.pictures).map(|picture| Picture::File(picture.file.clone()));
        shots.chain(links.map(|url| Picture::Url(url.into()))).chain(flagged).collect()
    }
}
