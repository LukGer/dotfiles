//! The text being written: comments, flags, instructions and answers.
use std::path::PathBuf;
use std::time::SystemTime;

use rune::{TextEdit, Tx};
use rune_kit::diff::{LineRange, LineRef, Side};

use super::pictures::file_of;
use super::{App, OpenPr, element, focused};
use crate::pr::PrKey;
use crate::store::{Attached, Decision, Finding, Store};
use crate::visual::Picture;
use crate::visual_run::Start;
use crate::words::headline;
use crate::{paths, save};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Comment(usize),
    Lines(LineRange),
    Shot(usize),
    /// What the next review should look at.
    Instructions,
    /// The reply to a visual review that waits for one.
    Answer,
}

pub struct Draft {
    pub target: Target,
    pub edit: TextEdit,
    pub saving: bool,
}

/// Text that was closed before it was saved.
pub(super) struct SetAside {
    key: PrKey,
    review: Option<PathBuf>,
    target: Target,
    text: String,
}

impl App {
    /// Opens an editor. Text that is being written elsewhere is set aside, unless it is being saved.
    pub fn write(&mut self, target: Target, tx: &mut Tx) {
        self.set_draft_aside();
        if self.is_drafting() {
            return;
        }
        let Some(open) = &mut self.pr else { return };
        let text = match target {
            Target::Comment(index) => open.findings.findings[index].comment.clone(),
            Target::Lines(range) if range.end.side == Side::Old || range.start.side == Side::Old => {
                return self.fail("GitHub only takes comments from Sift on lines of the new version.");
            }
            Target::Lines(_) | Target::Shot(_) | Target::Instructions | Target::Answer => String::new(),
        };
        let kept = self.set_aside.iter().position(|kept| kept.key == open.key && kept.review == open.review_id() && kept.target == target);
        let text = kept.map_or(text, |i| self.set_aside.remove(i).text);
        open.draft = Some(Draft { target, edit: focused(text), saving: false });
        open.annotate();
        tx.focus(element::DRAFT, false);
    }

    /// Closes the draft, and keeps its text for when you write there again.
    pub(super) fn set_draft_aside(&mut self) {
        let Some(open) = &self.pr else { return };
        let Some(draft) = open.draft.as_ref().filter(|draft| !draft.saving) else { return };
        self.set_aside.push(SetAside { key: open.key.clone(), review: open.review_id(), target: draft.target, text: draft.edit.text.clone() });
        self.drop_draft();
    }

    pub fn drop_draft(&mut self) {
        if let Some(open) = &mut self.pr {
            open.draft = None;
            open.annotate();
        }
    }

    pub fn save_draft(&mut self) {
        let Some(open) = &mut self.pr else { return };
        let Some(draft) = open.draft.as_mut().filter(|draft| !draft.saving) else { return };
        let comment = draft.edit.text.trim().to_owned();
        if comment.is_empty() {
            return;
        }
        if let Target::Comment(index) = draft.target {
            let saved = open.review.as_ref().map_or(Ok(()), |saved| saved.edit_one(index, |finding| finding.comment.clone_from(&comment)));
            return match saved {
                Ok(()) => {
                    open.findings.findings[index].comment = comment;
                    self.drop_draft();
                    if self.decide_at(index, Some(Decision::Keep)) {
                        self.go_on();
                    }
                }
                Err(error) => self.fail(format!("The comment was not saved: {error}")),
            };
        }
        let (target, key) = (draft.target, open.key.clone());
        if target == Target::Instructions {
            self.drop_draft();
            return self.start_review(self.model, comment);
        }
        if target == Target::Answer {
            self.drop_draft();
            return self.capture(key, Start::Reply(comment));
        }
        draft.saving = true;
        let flag = open.flag(target, comment);
        if let Some(saved) = open.review.clone() {
            let result = saved.edit(|findings| findings.push(flag)).and_then(|()| open.show_review(saved));
            return self.flagged(result);
        }
        let wanted = key.clone();
        self.background(move || save::save_flag(&wanted, &flag), move |app, result| {
            app.store = Store::load(&paths::store());
            let saved = app.store.newest(&key).cloned();
            let Some(open) = app.open_mut(&key) else { return };
            let shown = result.and_then(|()| saved.map_or(Ok(()), |saved| open.show_review(saved)));
            app.flagged(shown);
        });
    }

    pub(super) fn flagged(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                let target = self.pr.as_ref().and_then(|open| open.draft.as_ref()).map(|draft| draft.target);
                self.drop_draft();
                self.recount_open();
                if let Some(Target::Shot(shot)) = target {
                    self.change_pr(|open| open.looked.extend(open.shots().get(shot).map(|shot| shot.id.clone())));
                    self.save_looked();
                    self.next_screen();
                }
                self.tell("Flagged. It is in your findings.");
            }
            Err(error) => {
                if let Some(draft) = self.pr.as_mut().and_then(|open| open.draft.as_mut()) {
                    draft.saving = false;
                }
                self.fail(format!("The flag was not saved: {error}"));
            }
        }
    }
}

impl OpenPr {
    pub(super) fn flag(&self, target: Target, comment: String) -> Finding {
        let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos().to_string();
        let mut flag = Finding {
            category: "bug".into(),
            severity: "P2".into(),
            title: headline(&comment),
            comment,
            decision: Some(Decision::Keep),
            flag: Some(id),
            ..Finding::default()
        };
        match target {
            Target::Lines(range) => {
                let (first, last) = (range.start.line.min(range.end.line), range.start.line.max(range.end.line));
                flag.file = self.diff.files()[range.file].path().to_owned();
                flag.line = last;
                flag.start_line = (first < last).then_some(first);
                flag.anchor = self.diff.line_text(range.file, LineRef::new(Side::New, last)).unwrap_or_default().to_owned();
            }
            Target::Shot(index) => {
                if let Some(shot) = self.shots().get(index) {
                    flag.screen = Some(shot.name());
                    flag.pictures = [("Before", &shot.before), ("After", &shot.after)].into_iter().filter_map(|(label, picture)| attached(label, picture.as_ref()?)).collect();
                }
            }
            Target::Comment(_) | Target::Instructions | Target::Answer => {}
        }
        flag
    }
}

fn attached(label: &str, picture: &Picture) -> Option<Attached> {
    let url = match picture {
        Picture::Url(url) => Some(url.clone()),
        Picture::File(_) => None,
    };
    Some(Attached { label: label.into(), file: file_of(picture)?, url })
}
