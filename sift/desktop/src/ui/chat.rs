//! The conversation about a PR.
use rune::{El, ScrollSpec, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, Kit, ScrollBar, TextArea};

use super::{PAGE, markdown, model_options, pressable, rule, title_style};
use crate::app::{App, Chat, element};

pub fn view(app: &App, chat: &Chat, k: &Kit) -> El {
    let mut thread = col().gap(16.0);
    if chat.turns.is_empty() {
        thread = thread.child(text("Ask about this pull request").font(title_style(k)).color(k.c.text_base))
            .child(text("OpenCode reads the PR description and diff with each question.").font(k.ty.ui).color(k.c.text_muted));
        for prompt in ["Walk me through the changes", "Where could this break?", "What should I test manually?"].into_iter().filter(|_| chat.input.text.is_empty()) {
            thread = thread.child(pressable(k).key(prompt).child(text(prompt).font(k.ty.ui_medium).color(k.c.text_base))
                .on_press(move |app: &mut App, tx: &mut Tx| {
                    if let Some(chat) = app.chat_mut() { chat.input.text = prompt.into(); }
                    app.send();
                    tx.focus(element::QUESTION, false);
                }));
        }
    }
    let failure = |error: &String| text(error.clone()).font(k.ty.ui).color(k.c.danger.fg).wrap().selectable(true);
    for (i, turn) in chat.turns.iter().enumerate() {
        thread = thread.child(text(turn.question.clone()).font(k.ty.body_medium).color(k.c.text_base).wrap().selectable(true));
        if !turn.answer.is_empty() {
            thread = thread.child(markdown(turn.answer.clone()).key(format!("answer-{i}")).build(k));
        } else if !turn.done {
            thread = thread.child(text("Reading the PR…").font(k.ty.ui).color(k.c.text_muted));
        }
        thread = thread.children(turn.error.as_ref().map(failure)).children(turn.done.then(|| rule(k)));
    }
    thread = thread.children(chat.error.as_ref().map(failure));
    let input = TextArea::new(&chat.input).label("Question").placeholder("Ask a question…").width(None)
        .auto_grow(2, 8).return_inserts_newline(true).on_key_preview(App::key)
        .on_edit_opt(|app: &mut App| app.chat_mut().map(|chat| &mut chat.input)).build(k).key(element::QUESTION);
    let send = if chat.is_answering() {
        Button::new("Stop").on_press(App::stop_answer).build(k).key("stop-answer")
    } else {
        Button::new("Send").variant(ButtonVariant::Contrast).disabled(chat.input.text.trim().is_empty()).on_press(App::send).build(k).key("send")
    };
    let composer = col().w_full().max_w(PAGE).gap(8.0).pb(16.0).child(input)
        .child(row().w_full().center_y().child(row().flex_wrap().gap(4.0).grow(1.0).min_w(0.0).children(model_options(app, chat.model, k))).child(send));
    let messages = col().w_full().items_center().child(thread.w_full().max_w(PAGE).py(24.0));
    col().w_full().items_center().child(col().key(element::CONVERSATION).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::stick_bottom()).child(messages).scroll_bar(k)).child(composer)
}
