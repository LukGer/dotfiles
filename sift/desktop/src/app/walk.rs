//! The way through a review: the findings, the screens, then the summary.
use rune::Tx;
use rune_kit::diff::DiffLine;

use super::{App, OpenPr, Step, Tab};
use crate::app::choices::Choice;
use crate::protocol::Command;
use crate::store::Decision;

impl App {
    pub fn read(&mut self, row: usize) {
        self.go_to(Tab::Findings);
        if let Some(open) = &mut self.pr {
            open.choose(row);
        }
    }

    /// Marks the chosen finding. The same decision again takes it back.
    pub fn decide(&mut self, decision: Decision) {
        let Some((index, open)) = self.pr.as_ref().and_then(|open| Some((open.current()?, open))) else { return };
        let taken_back = open.findings().findings[index].decision == Some(decision);
        self.decide_at(index, (!taken_back).then_some(decision));
    }

    pub fn decide_at(&mut self, index: usize, decision: Option<Decision>) {
        let Some(open) = self.pr.as_mut().filter(|open| open.can_decide(index)) else { return };
        let was = open.findings().findings[index].decision;
        if was == decision {
            return;
        }
        open.decided.push((index, was));
        self.set_decision(index, decision);
    }

    fn set_decision(&mut self, finding: usize, decision: Option<Decision>) {
        let Some(review) = self.pr.as_ref().and_then(OpenPr::review_id) else { return };
        self.change_review(|review| review.findings.findings[finding].decision = decision);
        self.command(Command::Decide { review, finding, decision });
    }

    pub(super) fn undo(&mut self) {
        let Some(open) = &mut self.pr else { return };
        let Some((index, was)) = open.decided.pop() else { return };
        let row = open.order.iter().position(|&i| i == index);
        self.set_decision(index, was);
        if let Some(at) = row {
            self.read(at + 1);
        }
    }

    /// Leads to what is left of the review: findings to decide, then screens to look at, then the
    /// summary.
    pub fn go_on(&mut self) {
        let Some(open) = &self.pr else { return };
        match (open.next_undecided(), open.next_shot()) {
            (Some(row), _) => self.read(row),
            (None, Some(shot)) => self.show_shot(shot),
            (None, None) => self.read(open.order.len() + 1),
        }
    }

    pub fn choose(&mut self, choice: Choice, tx: &mut Tx) {
        if let Some(key) = self.open_key() {
            self.opened(&key);
            self.read_pr(&key);
        }
        match choice {
            Choice::Signal(index) => {
                let Some(key) = self.open_key() else { return };
                self.open_on_github(&key, self.inbox_row(&key).and_then(|row| row.signals.get(index)).cloned(), tx);
            }
            Choice::AllNews => self.change_pr(|open| open.all_news = true),
            Choice::Findings => self.go_on(),
            Choice::Review => self.start_review(self.review_model(), String::new()),
            Choice::Answer | Choice::Post | Choice::Reviews | Choice::Capture | Choice::Cancel | Choice::Changes | Choice::Chat => {
                if let Some(action) = choice.action() {
                    self.run(action, tx);
                }
            }
        }
    }

    pub(super) fn next_finding(&mut self, step: Step) {
        let Some(open) = &mut self.pr else { return };
        let placed: Vec<usize> = (1..=open.order.len()).filter(|&row| open.finding_at(row).is_some_and(|index| open.place(index).is_some())).collect();
        let at = placed.iter().position(|&row| row == open.cursor);
        // The first press shows the chosen finding, if the changes are somewhere else.
        let to = at.map_or(0, |at| if open.current().is_some_and(|index| open.shows_finding(index)) { step.from(at, placed.len()) } else { at });
        if let Some(&row) = placed.get(to) {
            open.choose(row);
            self.show_in_changes();
        }
    }

    /// Opens the changes at the chosen finding.
    pub fn show_in_changes(&mut self) {
        let Some(open) = &mut self.pr else { return };
        let Some((file, at)) = open.current().and_then(|i| open.place(i)) else { return };
        open.show_file(file);
        open.diff.set_cursor(Some(DiffLine { file, at }));
        open.reveal = Some(at);
        self.go_to(Tab::Changes);
    }
}
