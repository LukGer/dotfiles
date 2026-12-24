//! Finds any model OpenCode lists.
use rune::{El, ScrollSpec, Tx, col, row, text};
use rune_kit::{Dialog, Kit, ScrollBar, TextInput};

use super::{chosen_fill, label, pressable};
use crate::app::{App, Loading, ModelPicker, element};

pub fn view(app: &App, picker: &ModelPicker, k: &Kit, layer: &mut Vec<El>) {
    let search = TextInput::new(&picker.search)
        .label("Find a model")
        .placeholder("Find a model")
        .width(None)
        .on_edit_opt(|app: &mut App| app.picker.as_mut().map(|picker| &mut picker.search))
        .on_key_preview(App::key)
        .build(k)
        .key(element::MODEL_SEARCH);
    let found = app.found_models();
    let chosen = app.found_model();
    let state = match &app.catalog_loading {
        Loading::Busy => Some("Asking OpenCode for its models…".to_owned()),
        Loading::Failed(error) => Some(format!("OpenCode did not list its models: {error}")),
        Loading::Ready if found.is_empty() => Some("No model matches".to_owned()),
        Loading::Ready => None,
    };
    let rows = found.iter().enumerate().map(|(i, model)| {
        let (provider, name) = model.split_once('/').unwrap_or(("", model));
        let used = (*model).to_owned();
        let line = pressable(k).key(element::model(model)).w_full().role("button").label((*model).to_owned())
            .child(text(name.to_owned()).font(k.ty.ui).color(k.c.text_base).truncate().grow(1.0).min_w(0.0))
            .child(label(provider, k))
            .on_press(move |app: &mut App, tx: &mut Tx| app.use_model(used.clone(), tx));
        chosen_fill(line, i == chosen, true, k)
    });
    let list = col().key("models").w_full().h(320.0).scroll(ScrollSpec::default()).child(col().w_full().children(rows)).scroll_bar(k);
    let state = state.map(|state| row().px(8.0).child(label(&state, k).wrap()));
    let body = col().w_full().px(16.0).pb(16.0).gap(12.0).child(search).children(state).child(list);
    Dialog::new("model-picker", "Choose a model").open(true).width(480.0).fit().on_close(|app: &mut App| app.picker = None).child(body).build(k, layer);
}
