//! Submitting your review.
use rune::TextEdit;

use super::{App, OpenPr, Screens, focused};
use crate::post::{self, Post, Posted, Submission};
use crate::pr::PrKey;
use crate::store::{Decision, Saved};
use crate::words;

pub struct PostDialog {
    pub head: String,
    pub confirm_change: bool,
    pub(super) retry: Option<String>,
    /// `None` until you choose, when the review is not finished.
    pub submission: Option<Submission>,
    pub message: TextEdit,
    pub sending: bool,
    pub error: Option<String>,
}

impl App {
    pub fn ask_to_post(&mut self) {
        let Some(open) = &self.pr else { return };
        if !open.can_post() { return }
        let head = self.inbox_pr(&open.key).map(|pr| pr.head_sha.clone()).into_iter().chain([open.head.clone()]).find(|sha| !sha.is_empty())
            .or_else(|| open.review.as_ref().map(|saved| saved.meta.sha.clone())).unwrap_or_default();
        let confirm_change = self.stale(&open.key);
        let submission = if self.is_mine(&open.key) || !open.picks().is_empty() {
            Some(Submission::Comment)
        } else {
            let judged = open.review.as_ref().is_some_and(Saved::by_agent) && self.unfinished(open).is_empty();
            judged.then_some(Submission::Approve)
        };
        self.posting = Some(PostDialog { head, confirm_change, retry: None, submission, message: focused(String::new()), sending: false, error: None });
    }

    /// What you would submit without having judged it.
    pub fn unfinished(&self, open: &OpenPr) -> Vec<String> {
        if open.submitted.is_some() {
            return Vec::new();
        }
        let undecided = open.findings.tally().undecided;
        let findings = (undecided > 0).then(|| {
            let urgent = open.findings.findings.iter().filter(|finding| finding.decision.is_none() && finding.is_urgent()).count();
            let worst = if urgent > 0 { format!(", {urgent} of them P0 or P1") } else { String::new() };
            format!("{} still undecided{worst} · They won’t be included.", words::counted(undecided, "finding"))
        });
        let screens = match self.screens(open) {
            Screens::Missing => Some("This PR changes the UI, but its screens are not captured.".to_owned()),
            Screens::Capturing => Some("The screens are still being captured.".to_owned()),
            Screens::Asking => Some("The visual review waits for your answer.".to_owned()),
            Screens::Captured { outdated: true, .. } => Some("The screens show an earlier commit.".to_owned()),
            Screens::Captured { left, .. } if left > 0 => Some(format!("{} not looked at yet.", words::counted(left, "screen"))),
            Screens::NotNeeded | Screens::Captured { .. } => None,
        };
        findings.into_iter().chain(screens).collect()
    }

    pub fn post(&mut self) {
        let Some(submission) = self.posting.as_ref().and_then(|dialog| dialog.submission) else { return };
        self.post_as(submission);
    }

    pub fn post_pending(&mut self) {
        self.post_as(Submission::Pending);
    }

    fn post_as(&mut self, submission: Submission) {
        let (Some(open), Some(dialog)) = (&self.pr, &mut self.posting) else { return };
        if dialog.sending || !submission.is_complete(open.picks().len(), &dialog.message.text) { return }
        let current = self.inbox.iter().find(|row| row.key() == open.key).map(|row| &row.pr.head_sha);
        if let Some(head) = current.filter(|head| !head.is_empty() && **head != dialog.head) {
            dialog.head.clone_from(head);
            dialog.confirm_change = true;
        }
        if dialog.confirm_change {
            dialog.confirm_change = false;
            dialog.error = Some(format!("New commits arrived. Submit again to confirm posting against {:.7}.", dialog.head));
            return;
        }
        let comments = open.review.clone().map(|saved| (saved, open.picks())).filter(|(_, picks)| !picks.is_empty());
        dialog.sending = true;
        dialog.error = None;
        let post = Post { retry: dialog.retry.clone(), head: dialog.head.clone(), key: open.key.clone(), comments, submission, message: dialog.message.text.trim().into() };
        let key = open.key.clone();
        self.background(move || post::post(&post), move |app, result| app.finish_post(&key, submission, result));
    }

    pub(super) fn finish_post(&mut self, key: &PrKey, submission: Submission, result: Result<Posted, String>) {
        let posted = match result {
            Ok(posted) if posted.retry.is_some() => {
                if let Some(dialog) = &mut self.posting {
                    dialog.sending = false;
                    dialog.retry = posted.retry;
                    dialog.error = Some(posted.message);
                }
                return;
            }
            Ok(posted) => posted,
            Err(error) => {
                if let Some(dialog) = &mut self.posting {
                    dialog.sending = false;
                    dialog.error = Some(error);
                }
                return;
            }
        };
        let Some(dialog) = self.posting.take() else { return };
        let Some(open) = self.open_mut(key) else { return };
        let mut failure = None;
        for &index in posted.posted.iter().chain(&posted.skipped) {
            failure = open.set_decision(index, Some(Decision::Posted)).err().or(failure);
        }
        open.decided.clear();
        if posted.submitted {
            // A comment that follows an approval leaves it in place.
            let before = open.submitted.take().filter(|_| submission == Submission::Comment);
            let status = before.unwrap_or_else(|| format!("{} · {:.7}", submission.done(), dialog.head));
            failure = open.review.as_ref().and_then(|saved| saved.mark_submitted(&status).err()).or(failure);
            open.submitted = Some(status);
        }
        self.recount(key);
        self.advance_inbox(key, false);
        let summary = post_summary(key, submission, &posted);
        if let Some(error) = failure {
            self.fail(format!("{summary} Local save failed: {error}"));
        } else {
            self.tell(summary);
        }
    }
}

pub(super) fn post_summary(key: &PrKey, submission: Submission, posted: &Posted) -> String {
    let n = posted.posted.len();
    let skipped = posted.skipped.len();
    let comments = |c| words::counted(c, "comment");
    let base = match (submission, n) {
        (Submission::Approve, 0) => format!("Approved {}.", key.short()),
        (Submission::Approve, n) => format!("Approved {} with {}.", key.short(), comments(n)),
        (Submission::RequestChanges, 0) => format!("Requested changes on {}.", key.short()),
        (Submission::RequestChanges, n) => format!("Requested changes on {} with {}.", key.short(), comments(n)),
        (Submission::Comment, 0) if posted.submitted => format!("Commented on {}.", key.short()),
        (Submission::Pending, n) if n > 0 => format!("Added {} to your pending review on {}.", comments(n), key.short()),
        (Submission::Comment, n) if n > 0 => format!("Posted {} to {}.", comments(n), key.short()),
        _ => posted.message.lines().find(|line| !line.trim().is_empty()).unwrap_or("Review updated.").trim().to_owned(),
    };
    if skipped > 0 { format!("{base} ({skipped} already on GitHub)") } else { base }
}
