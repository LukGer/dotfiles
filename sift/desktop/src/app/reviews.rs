//! The code reviews that run and that are saved.
use std::time::SystemTime;

use super::{App, OpenPr};
use crate::pr::PrKey;
use crate::models;
use crate::protocol::Command;
use crate::store::Running;

impl App {
    pub(super) fn opened(&mut self, key: &PrKey) {
        if !self.is_unopened(key) {
            return;
        }
        for review in self.prs.get_mut(key).into_iter().flat_map(|dossier| &mut dossier.reviews) {
            review.unopened = false;
        }
        self.command(Command::Opened(key.clone()));
    }

    pub fn is_running(&self, key: &PrKey) -> bool {
        self.running.contains_key(key)
    }

    pub fn progress(&self, key: &PrKey) -> String {
        let running = self.running.get(key);
        match running.and_then(|running| running.passes.iter().rev().find(|(_, done)| !done)) {
            Some((pass, _)) => pass.clone(),
            None if running.is_none() => "Capturing screens".into(),
            None if running.is_some_and(|running| running.tools > 0) => "Reading the changes".into(),
            None => "Starting".into(),
        }
    }

    /// Whether commits were pushed after the PR's newest review.
    pub fn stale(&self, key: &PrKey) -> bool {
        let saved = self.pr.as_ref().filter(|open| &open.key == key).and_then(|open| open.review.as_ref()).or_else(|| self.reviews(key).first());
        if let (Some(saved), Some(pr)) = (saved, self.inbox_pr(key))
            && !saved.meta.sha.is_empty() && !pr.head_sha.is_empty() {
                return saved.meta.sha != pr.head_sha;
            }
        let reviewed = saved.and_then(|saved| saved.saved_at);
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
        if self.is_running(&key) {
            return;
        }
        if screens {
            self.capture_along(&key, &model);
        }
        self.advance_inbox(&key, true);
        self.tell(format!("Reviewing {} with {}", key.short(), models::short(&model)));
        self.running.insert(key.clone(), Running { model: model.clone(), ..Running::default() });
        self.command(Command::Review { key, model, instructions });
    }

    pub(super) fn cancel_review(&mut self) {
        let Some(key) = self.chosen().filter(|key| self.is_running(key)) else { return };
        if self.cancelling_reviews.insert(key.clone()) {
            self.ask(Command::CancelReview(key.clone()), move |app, cancelled: Result<(), String>| match cancelled {
                Ok(()) => app.tell(format!("Cancelled the code review of {}", key.short())),
                Err(error) => {
                    app.cancelling_reviews.remove(&key);
                    app.fail(format!("The code review was not cancelled: {error}"));
                }
            });
        }
    }

    /// Says that a review failed, below what else failed, and that you were told.
    pub(super) fn review_failed(&mut self, key: PrKey, text: String) {
        let earlier = self.notice.take().filter(|notice| notice.failed && !notice.text.contains(&text)).map(|notice| notice.text);
        self.fail(earlier.into_iter().chain([text]).collect::<Vec<_>>().join("\n"));
        self.command(Command::FailureSeen(key));
    }

    pub fn can_check_flags(&self, open: &OpenPr) -> bool {
        open.unchecked() > 0 && !self.checking.contains(&open.key)
    }

    pub fn check_flags(&mut self) {
        let Some(open) = &self.pr else { return };
        let Some(review) = open.review_id().filter(|_| self.can_check_flags(open)) else { return };
        self.checking.insert(open.key.clone());
        self.command(Command::CheckFlags { review });
    }
}
