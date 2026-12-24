//! The visual reviews that run, and the screens they captured.
use std::collections::{BTreeMap, BTreeSet};
use std::thread;
use std::time::{Duration, SystemTime};

use super::{App, Loading, OpenPr, Tab};
use crate::pr::PrKey;
use crate::visual_run::{self, Log, Start, Status};
use crate::{github, paths, visual};

/// Between the lines of a visual review's output that came together.
const LINE_BY_LINE: Duration = Duration::from_millis(80);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Screens {
    /// The PR changes nothing you can see, or its repository cannot capture it.
    NotNeeded,
    Missing,
    Capturing,
    /// The agent is stuck without you.
    Asking,
    Captured {
        left: usize,
        /// Whether commits were pushed after the screens were captured.
        outdated: bool,
    },
}

impl Screens {
    /// Whether they are missing, or show an earlier commit.
    pub fn are_needed(self) -> bool {
        matches!(self, Screens::Missing | Screens::Captured { outdated: true, .. })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compare {
    /// One at a time, in the same place.
    #[default]
    Flip,
    Both,
}

impl App {
    /// Looks more often than at the reviews, so the log flows.
    pub(super) fn watch_captures(&self) {
        let Some(handle) = self.handle.clone() else { return };
        thread::spawn(move || {
            let mut seen = None;
            let mut steps = 0;
            loop {
                thread::sleep(if steps > 0 { LINE_BY_LINE } else { Duration::from_millis(250) });
                let captures = visual_run::load(&paths::store());
                if seen.as_ref() != Some(&captures) {
                    seen = Some(captures.clone());
                    steps = Log::KEPT;
                }
                if steps > 0 {
                    steps -= 1;
                    handle.update(|app, tx| {
                        // No input caused this, so its motion would be skipped.
                        tx.animated();
                        app.take_captures(captures);
                    });
                }
            }
        });
    }

    /// Takes the latest state of every run, but only the next line of its output.
    pub(super) fn take_captures(&mut self, mut captures: BTreeMap<PrKey, Status>) {
        let stopped: Vec<(PrKey, Option<&str>)> = captures.iter().filter(|(key, _)| self.capturing(key)).filter_map(|(key, status)| match status {
            Status::Running(_) => None,
            Status::Waiting(_) if !status.needs_answer() => None,
            Status::Waiting(_) => Some((key.clone(), Some("The visual review needs you"))),
            // The code review says so once both are ready.
            Status::Done => Some((key.clone(), (!self.running(key)).then_some("Your screens are ready"))),
        }).collect();
        for (key, status) in &mut captures {
            if let (Status::Running(latest), Some(Status::Running(shown))) = (status, self.captures.remove(key)) {
                *latest = shown.follow(latest);
            }
        }
        self.captures = captures;
        self.cancelling.retain(|key| matches!(self.captures.get(key), Some(Status::Running(_))));
        for (key, news) in stopped {
            self.show_captures(&key);
            if let Some(news) = news {
                self.alert(&key, news);
            }
        }
    }

    pub fn capturing(&self, key: &PrKey) -> bool {
        matches!(self.captures.get(key), Some(Status::Running(_)))
    }

    /// Whether the visual review of this PR is stuck without you.
    pub fn asks(&self, key: &PrKey) -> bool {
        self.captures.get(key).is_some_and(Status::needs_answer)
    }

    pub fn capture_step(&self, key: &PrKey) -> Option<String> {
        match self.captures.get(key)? {
            Status::Running(log) => log.lines.last().map(|(_, line)| line.clone()),
            _ => None,
        }
    }

    pub fn screens(&self, open: &OpenPr) -> Screens {
        if self.capturing(&open.key) {
            return Screens::Capturing;
        }
        if self.asks(&open.key) {
            return Screens::Asking;
        }
        match &open.visual {
            Some(run) if !run.shots.is_empty() => {
                let pr = self.inbox_pr(&open.key);
                let outdated = pr.is_some_and(|pr| run.is_older_than(&pr.head_sha, pr.head_committed_at.map(SystemTime::from)));
                Screens::Captured { left: open.unlooked(), outdated }
            }
            _ if open.can_run_visual && open.changes_screens => Screens::Missing,
            _ => Screens::NotNeeded,
        }
    }

    pub fn captures_along(&self, open: &OpenPr) -> bool {
        open.can_run_visual && open.changes_screens && self.screens(open).are_needed()
    }

    pub(super) fn capture_along(&mut self, key: &PrKey, model: &str) {
        let Some(open) = self.open_mut(key).map(|open| &*open).filter(|open| open.can_run_visual) else { return };
        let start = Start::New { model: model.to_owned() };
        if open.diff_loading == Loading::Ready {
            if self.pr.as_ref().is_some_and(|open| self.captures_along(open)) {
                self.capture(key.clone(), start);
            }
            return;
        }
        let current = self.pr.as_ref().is_some_and(|open| matches!(self.screens(open), Screens::Captured { outdated: false, .. } | Screens::Asking));
        let (wanted, key) = (key.clone(), key.clone());
        self.background(move || github::diff(&wanted), move |app, diff| {
            if !current && diff.is_ok_and(|diff| visual::shows_on_screen(&diff)) {
                app.capture(key, start);
            }
        });
    }

    pub fn start_visual_review(&mut self) {
        let (Some(key), Some(model)) = (self.chosen(), self.models.get(self.model).cloned()) else { return };
        self.capture(key, Start::New { model });
    }

    pub(super) fn capture(&mut self, key: PrKey, start: Start) {
        if self.capturing(&key) {
            return;
        }
        self.captures.insert(key.clone(), Status::Running(Log::default()));
        self.background(move || (visual_run::launch(&key, start), visual_run::load(&paths::store())), |app, (result, captures)| {
            app.take_captures(captures);
            if let Err(error) = result {
                app.fail(error);
            }
        });
    }

    /// Shows a PR's new screens. A run writes over the files of the one before it.
    fn show_captures(&mut self, key: &PrKey) {
        let clone = paths::clone_of(key);
        self.pictures.retain(|path, image| {
            let old = visual::is_captured_in(&clone, path);
            if let Some(images) = self.images.as_ref().filter(|_| old) {
                images.evict(image.id());
            }
            !old
        });
        if let Some(open) = self.open_mut(key) {
            open.find_visual();
        }
        self.recount(key);
        self.load_pictures();
    }

    pub(super) fn looked(&self, key: &PrKey) -> BTreeSet<String> {
        self.store.dir.as_ref().map(|dir| visual_run::looked(dir, key)).unwrap_or_default()
    }

    /// Marks the chosen screen as looked at and goes on, or takes that back.
    pub(super) fn look(&mut self) {
        let Some(open) = &mut self.pr else { return };
        let Some(id) = open.shots().get(open.shot).map(|shot| shot.id.clone()) else { return };
        let looked = !open.looked.remove(&id);
        if looked {
            open.looked.insert(id);
        }
        self.save_looked();
        if looked {
            self.next_screen();
        }
    }

    pub(super) fn save_looked(&mut self) {
        let Some(open) = &mut self.pr else { return };
        let shown: BTreeSet<String> = open.shots().iter().map(|shot| shot.id.clone()).collect();
        open.looked.retain(|id| shown.contains(id));
        let saved = self.store.dir.as_ref().map_or(Ok(()), |dir| visual_run::set_looked(dir, &open.key, &open.looked));
        self.report("Sift could not save that you looked at this screen", saved);
        self.recount_open();
    }

    pub(super) fn next_screen(&mut self) {
        match self.pr.as_ref().and_then(OpenPr::next_shot) {
            Some(shot) => self.show_shot(shot),
            None => self.go_on(),
        }
    }

    pub fn show_side(&mut self, before: bool) {
        self.compare = Compare::Flip;
        self.change_pr(|open| open.flipped = before.then_some(open.shot));
    }

    /// Shows a screen as a step of the review, from which Escape leads to the overview.
    pub fn show_shot(&mut self, shot: usize) {
        if self.tab != Tab::Screens {
            self.read(0);
            self.tab = Tab::Screens;
        }
        self.change_pr(|open| open.shot = shot);
    }

    /// Shows the screens as a step of the review, at the first one that is left.
    pub fn show_screens(&mut self) {
        let shot = self.pr.as_ref().and_then(|open| open.next_shot()).unwrap_or(0);
        self.show_shot(shot);
    }

    pub fn cancel_visual_review(&mut self) {
        let Some(key) = self.chosen().filter(|key| self.capturing(key)) else { return };
        if self.cancelling.insert(key.clone()) {
            self.background(move || (visual_run::cancel(&paths::store(), &key), key), |app, (result, key)| {
                if let Err(error) = result {
                    app.cancelling.remove(&key);
                    app.fail(format!("The visual review was not cancelled: {error}"));
                }
            });
        }
    }
}
