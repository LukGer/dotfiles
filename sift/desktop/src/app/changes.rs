//! Moving through the changes.
use rune::{Key, KeyEvent, Mods, Tx};
use rune_kit::diff::DiffAction;

use super::{App, Step, Tab, Target, contains, element};

impl App {
    pub fn shown_files(&self) -> Vec<usize> {
        let files = self.pr.as_ref().map_or(&[][..], |open| open.diff.files());
        let wanted = self.wanted().filter(|_| self.in_detail_mode()).unwrap_or_default();
        (0..files.len()).filter(|&i| contains(files[i].path(), &wanted)).collect()
    }

    pub(super) fn turn_file(&mut self, step: Step, tx: &mut Tx) {
        let files = self.shown_files();
        let Some(open) = &mut self.pr else { return };
        let to = files.iter().position(|&file| file == open.file).map_or(0, |at| step.from(at, files.len()));
        if let Some(&file) = files.get(to) {
            open.show_file(file);
            tx.scroll_into_view(element::file(file));
        }
    }

    pub(super) fn press_in_diff(&mut self, key: Key, tx: &mut Tx) {
        let Some(open) = &mut self.pr else { return };
        if let DiffAction::Comment(range) = open.diff.handle_key(&KeyEvent { key, mods: Mods::default() }, tx) {
            self.write(Target::Lines(range), tx);
        }
    }

    pub(super) fn flag_chosen(&mut self, tx: &mut Tx) {
        match &self.pr {
            Some(open) if self.tab == Tab::Screens => self.write(Target::Shot(open.shot), tx),
            Some(open) if !open.has_line() => self.tell("Choose a line with ↓ and ↑ first. Shift selects several."),
            _ => self.press_in_diff(Key::Enter, tx),
        }
    }
}
