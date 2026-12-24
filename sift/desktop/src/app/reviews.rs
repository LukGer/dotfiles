//! The code reviews that run and that are saved.
use std::thread;
use std::time::{Duration, SystemTime};

use super::{App, OpenPr};
use crate::pr::PrKey;
use crate::store::{Saved, Store};
use crate::{models, paths, review, verify};

impl App {
    pub(super) fn watch_store(&self) {
        let Some(handle) = self.handle.clone() else { return };
        thread::spawn(move || {
            let mut seen = None;
            loop {
                thread::sleep(Duration::from_secs(2));
                let store = Store::load(&paths::store());
                let now = (store.finished.values().map(Vec::len).sum::<usize>(), store.running.clone(), store.unopened.clone());
                if seen.as_ref() != Some(&now) {
                    seen = Some(now);
                    handle.update(|app, _| app.adopt(store));
                }
            }
        });
    }

    pub(super) fn adopt(&mut self, store: Store) {
        let path = |store: &Store, key: &PrKey| store.newest(key).map(|saved| saved.id().to_owned());
        let newer = self.open_key().filter(|key| path(&self.store, key) != path(&store, key));
        let ready: Vec<PrKey> = store.unopened.iter().filter(|key| path(&self.store, key) != path(&store, key) || !self.store.unopened.contains(key)).cloned().collect();
        self.store = store;
        self.count();
        let busy = self.in_detail_mode() || self.posting.is_some() || self.is_drafting();
        if let Some(key) = newer.filter(|_| !busy) {
            self.load(key);
        }
        for key in ready {
            let news = if self.capturing(&key) { "Your code review is ready, the screens are still coming" } else { "Your review is ready" };
            self.alert(&key, news);
        }
    }

    pub(super) fn opened(&mut self, key: &PrKey) {
        let saved = self.store.opened(key);
        self.report("Sift could not save that you opened the review", saved);
    }

    pub fn running(&self, key: &PrKey) -> bool {
        self.store.running.contains_key(key) || self.starting.contains(key)
    }

    pub fn progress(&self, key: &PrKey) -> String {
        let running = self.store.running.get(key);
        match running.and_then(|running| running.passes.iter().rev().find(|(_, done)| !done)) {
            Some((pass, _)) => pass.clone(),
            None if !self.running(key) => "Capturing screens".into(),
            None if running.is_some_and(|running| running.tools > 0) => "Reading the changes".into(),
            None => "Starting".into(),
        }
    }

    /// Whether commits were pushed after the PR's newest review.
    pub fn stale(&self, key: &PrKey) -> bool {
        let saved = self.pr.as_ref().filter(|open| &open.key == key).and_then(|open| open.review.as_ref()).or_else(|| self.store.newest(key));
        if let (Some(saved), Some(pr)) = (saved, self.inbox_pr(key))
            && !saved.meta.sha.is_empty() && !pr.head_sha.is_empty() {
                return saved.meta.sha != pr.head_sha;
            }
        let reviewed = saved.and_then(Saved::saved_at);
        let pushed = self.inbox_pr(key).and_then(|pr| pr.head_committed_at).map(SystemTime::from);
        matches!((reviewed, pushed), (Some(reviewed), Some(pushed)) if pushed > reviewed)
    }

    pub fn start_review(&mut self, model: usize, instructions: String) {
        self.review(model, instructions, true);
    }

    pub fn review_code(&mut self, model: usize) {
        self.review(model, String::new(), false);
    }

    /// The model of the review that is open, or the last used one.
    pub fn review_model(&self) -> usize {
        let used = self.pr.as_ref().and_then(|open| open.review.as_ref()).map(|saved| &saved.meta.model);
        used.and_then(|used| self.models.iter().position(|model| model == used)).unwrap_or(self.model)
    }

    pub(super) fn review(&mut self, model: usize, instructions: String, screens: bool) {
        self.menu = false;
        self.model = model;
        let Some(key) = self.open_key() else { return };
        let Some(model) = self.models.get(self.model).cloned() else { return };
        if self.running(&key) {
            return;
        }
        if screens {
            self.capture_along(&key, &model);
        }
        self.advance_inbox(&key, true);
        self.tell(format!("Reviewing {} with {}", key.short(), models::short(&model)));
        self.starting.insert(key.clone());
        let reviewed = key.clone();
        self.background(move || {
            review::launch(reviewed, model, instructions)?;
            Ok(Store::load(&paths::store()))
        }, move |app, result: Result<Store, String>| {
            app.starting.remove(&key);
            match result {
                Ok(store) => app.adopt(store),
                Err(error) => app.fail(error),
            }
        });
    }

    pub fn can_check_flags(&self, open: &OpenPr) -> bool {
        open.unchecked() > 0 && !self.checking.contains(&open.key)
    }

    pub fn check_flags(&mut self) {
        let Some(open) = &self.pr else { return };
        let Some(saved) = open.review.clone().filter(|_| open.unchecked() > 0) else { return };
        let key = open.key.clone();
        if !self.checking.insert(key.clone()) {
            return;
        }
        let checked = saved.clone();
        self.background(move || verify::verify(&checked), move |app, result| {
            app.checking.remove(&key);
            let shown = app.open_mut(&key).filter(|open| open.review.as_ref().is_some_and(|shown| shown.id() == saved.id()));
            let reloaded = shown.map_or(Ok(()), |open| open.show_review(saved));
            app.recount(&key);
            app.report("Your flags were not all checked", result.and(reloaded));
        });
    }
}
