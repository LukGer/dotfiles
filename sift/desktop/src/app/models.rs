//! Finding a model that is not among the listed ones.
use rune::{TextEdit, Tx};

use super::{App, Loading, Step, Tab, contains, element, focused};
use crate::app::keys::Action;
use crate::protocol::Command;

pub struct ModelPicker {
    pub search: TextEdit,
    chosen: Option<String>,
}

impl App {
    pub(super) fn pick_model(&mut self, tx: &mut Tx) {
        self.menu = false;
        self.picker = Some(ModelPicker { search: focused(String::new()), chosen: None });
        tx.focus(element::MODEL_SEARCH, false);
        if self.catalog.is_empty() {
            self.catalog_loading = Loading::Busy;
        }
        self.ask(Command::Models, |app, listed| match listed {
            Ok(models) => (app.catalog, app.catalog_loading) = (models, Loading::Ready),
            Err(error) => app.catalog_loading = Loading::Failed(error),
        });
    }

    /// The models that have every word of the picker's search.
    pub fn found_models(&self) -> Vec<&str> {
        let Some(picker) = &self.picker else { return Vec::new() };
        self.catalog.iter().map(String::as_str).filter(|model| picker.search.text.split_whitespace().all(|word| contains(model, word))).collect()
    }

    /// The row of `found_models` that Enter takes.
    pub fn found_model(&self) -> usize {
        let chosen = self.picker.as_ref().and_then(|picker| picker.chosen.as_deref());
        self.found_models().iter().position(|model| Some(*model) == chosen).unwrap_or(0)
    }

    pub(super) fn step_model(&mut self, step: Step, tx: &mut Tx) {
        let found = self.found_models();
        let Some(model) = found.get(step.from(self.found_model(), found.len())).map(|model| (*model).to_owned()) else { return };
        tx.scroll_into_view(element::model(&model));
        if let Some(picker) = &mut self.picker { picker.chosen = Some(model); }
    }

    /// Adds `model` to the listed ones. It answers the chat or takes the instructions being
    /// written, or else starts its review.
    pub fn use_model(&mut self, model: String, tx: &mut Tx) {
        self.picker = None;
        let at = self.models.iter().position(|listed| *listed == model).unwrap_or_else(|| {
            self.models.push(model);
            self.models.len() - 1
        });
        if self.tab == Tab::Chat {
            self.run(Action::Model(at), tx);
            tx.focus(element::QUESTION, false);
        } else if self.is_drafting() {
            self.run(Action::Model(at), tx);
            tx.focus(element::DRAFT, false);
        } else {
            self.start_review(at, String::new());
        }
    }
}
