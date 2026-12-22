mod changes;
mod findings;
mod icons;
mod inbox;
mod keys;
mod models;
mod post;
mod screens;
pub mod theme;

use rune::{Align, Color, Cx, El, ScrollSpec, TextStyle, Tx, col, el, row, text};
use rune_kit::markdown::Markdown;
use rune_kit::{Button, ButtonVariant, Kit, ScrollBar, TextArea, TextInput};

use crate::app::{App, Draft, Notice, Tab};
use crate::keys::{Action, Binding, Place, active, caps};

/// Text is easiest to read at this width.
const PAGE: f32 = 720.0;
const LIST: f32 = 280.0;
/// Asks for a flag's or a finding's comment.
const WRONG: &str = "What is wrong here?";
const BAR: f32 = 52.0;
/// Clears the window's close, minimise and zoom buttons.
const TRAFFIC_LIGHTS: f32 = 84.0;

pub fn view(app: &App, cx: &mut Cx<App>) -> El {
    // Pointer presses leave no control focused, so the next key is always the screen's.
    cx.keyboard_focus_only();
    let k = theme::kit(cx.system_dark());
    let mut layer = Vec::new();
    let page = match (&app.pr, app.tab) {
        (None, _) => message(&k, "No PR to show", "Your review requests and reviews appear here."),
        (Some(open), Tab::Findings) => findings::view(app, open, &k, &mut layer),
        (Some(open), Tab::Changes) => changes::view(app, open, &k),
        (Some(open), Tab::Chat) => conversation(app, &app.chats[&open.key], &k),
        (Some(open), Tab::Screens) => screens::view(app, open, &k),
    };
    let page = if app.pr.as_ref().is_some_and(|open| app.in_detail_mode() && app.tab != Tab::Chat && app.stale(&open.key)) {
        col().w_full().child(row().w_full().px(16.0).py(8.0).fill(k.c.layer_02)
            .child(text("New commits arrived · You’re reading an earlier review").font(k.ty.ui_medium).color(k.c.text_base))
            .child(el().grow(1.0)).child(hint("r", "Review new changes", &k).on_press(|app: &mut App, tx: &mut Tx| app.run(Action::Reviews, tx))))
            .child(page.grow(1.0).min_h(0.0))
    } else { page };
    let detail = col().key("detail").grow(1.0).min_w(0.0).h_full().min_h(0.0).child(bar(app, &k)).child(rule(&k)).child(page.grow(1.0).min_h(0.0));
    let inbox = app.shows_inbox().then(|| [inbox::view(app, &k).grow(1.0).min_w(0.0), edge(&k)]);
    let frame = row().key("frame").w_full().grow(1.0).min_h(0.0).children(inbox.into_iter().flatten()).child(detail);
    let window = col().key("window").w_full().h_full().min_h(0.0).fill(k.c.bg_base).child(frame).child(footer(app, &k));
    #[cfg(debug_assertions)]
    let window = window.children(app.fixture.map(|set| crate::fixtures::switch(set, &k)));
    if let (Some(open), Some(dialog)) = (&app.pr, &app.posting) {
        post::view(open, dialog, &k, &mut layer);
    }
    if let Some(picker) = &app.picker {
        models::view(app, picker, &k, &mut layer);
    }
    if app.key_sheet {
        keys::view(app, &k, &mut layer);
    }
    rune_kit::root(window, layer)
}

fn bar(app: &App, k: &Kit) -> El {
    let start = if app.shows_inbox() { 20.0 } else { TRAFFIC_LIGHTS };
    let bar = row().key("bar").w_full().h(BAR).pl(start).pr(16.0).gap(12.0).center_y().window_drag();
    let Some(open) = &app.pr else { return bar };
    let number = text(open.key.short()).font(k.ty.ui).color(k.c.text_faint);
    let title = text(open.title.clone()).font(k.ty.ui).color(k.c.text_base).truncate().grow(1.0).min_w(0.0);
    let tabs = Tab::ALL.map(|tab| option(tab.title(), tab.key()[0], app.tab == tab, Action::View(tab), k));
    bar.child(number).child(title).child(row().key("tabs").gap(4.0).children(tabs).child(option("Chat", "t", app.tab == Tab::Chat, Action::Chat, k)))
}

/// A tab of the PR: what it lists on the left, the chosen one on the right.
fn panes(name: &str, list: El, content: El, k: &Kit) -> El {
    let list = col().key("list").w(LIST).h_full().min_h(0.0).child(scroller(&format!("{name}-list"), k, col().w_full().px(8.0).pt(8.0).pb(16.0).child(list)));
    row().key(name.to_owned()).w_full().min_h(0.0).child(list).child(edge(k)).child(content.grow(1.0).min_w(0.0).h_full().min_h(0.0))
}

/// Marks the chosen row of a list, stronger where the keys work.
fn chosen_fill(line: El, chosen: bool, has_keys: bool, k: &Kit) -> El {
    match (chosen, has_keys) {
        (true, true) => line.fill(k.c.text_base.alpha(0.14)),
        (true, false) => line.fill(k.c.hover),
        _ => line.hover_fill(k.c.hover),
    }
}

fn notice_line(notice: &Notice, k: &Kit) -> El {
    let (glyph, icon_color, text_color) = if notice.failed {
        (&icons::CIRCLE_X, k.c.danger.fg, k.c.danger.fg)
    } else {
        (&icons::CIRCLE_CHECK, k.c.success.icon, k.c.text_base)
    };
    row()
        .key("notice")
        .w_full()
        .gap(10.0)
        .center_y()
        .child(icons::draw(glyph, 16.0, icon_color))
        .child(text(notice.text.clone()).font(k.ty.ui).color(text_color).max_lines(2).truncate().selectable(true).grow(1.0).min_w(0.0))
        .child(hint("esc", "Dismiss", k).key("dismiss").on_press(|app: &mut App| app.notice = None))
}

fn title_style(k: &Kit) -> TextStyle {
    TextStyle { size: 20.0, line_height: 28.0, tracking: -0.4, ..k.ty.body_medium }
}

/// A scrolling page of readable width.
fn page(key: &str, k: &Kit, content: El) -> El {
    scroller(key, k, col().w_full().child(content.w_full().max_w(PAGE + 64.0).px(32.0).pt(24.0).pb(48.0)))
}

/// A page with one message in its middle.
fn message(k: &Kit, title: &str, hint: &str) -> El {
    col()
        .w_full()
        .center()
        .gap(6.0)
        .child(text(title.to_owned()).font(k.ty.body_medium).color(k.c.text_base))
        .child(text(hint.to_owned()).font(k.ty.ui).color(k.c.text_muted).wrap().max_w(420.0).align(Align::Center))
}

/// The strip under the window: what the keys do now and the main action, or what just happened.
fn footer(app: &App, k: &Kit) -> El {
    let strip = row().w_full().min_h(48.0).px(16.0).gap(10.0).center_y();
    let footer = |strip: El| col().key("footer").w_full().child(rule(k)).child(strip);
    if let Some(notice) = &app.notice {
        return footer(strip.py(8.0).child(notice_line(notice, k)));
    }
    let (mains, others): (Vec<Binding>, Vec<Binding>) = active(app).into_iter().filter(|binding| binding.place != Place::Sheet).partition(|binding| binding.place == Place::Main);
    let hints = row().key("hints").gap(8.0).center_y().grow(1.0).min_w(0.0).children(others.iter().map(|binding| act(binding, k)));
    let mains = mains.into_iter().flat_map(|Binding { keys, label, action, .. }| {
        let press = move |app: &mut App, tx: &mut Tx| app.run(action, tx);
        [key_cap(keys[0], k).key("main-key"), Button::new(label.into_owned()).variant(ButtonVariant::Contrast).on_press(press).build(k).key("main")]
    });
    footer(strip.child(hints).children(mains))
}

fn rule(k: &Kit) -> El {
    el().w_full().h(1.0).fill(k.c.border_muted)
}

fn edge(k: &Kit) -> El {
    el().w(1.0).h_full().fill(k.c.border_muted)
}

/// Anything the pointer can press: it answers the hover and gives a little under the press.
fn pressable(k: &Kit) -> El {
    row().px(8.0).h(28.0).gap(6.0).center_y().radius(k.radius.md).hover_fill(k.c.hover).press_scale(0.97)
}

/// A key as a keycap, or one for each key of a chord.
fn key_cap(key: &'static str, k: &Kit) -> El {
    key_cap_styled(key, k.c.text_base.alpha(0.1), k.c.text_muted, k.radius.sm, k)
}

/// A keycap styled to sit inside a button (`contrast` for primary dark/light contrast buttons).
fn button_key_cap(key: &'static str, contrast: bool, k: &Kit) -> El {
    let (fill, fg) = if contrast { (k.c.text_contrast.alpha(0.18), k.c.text_contrast) } else { (k.c.text_base.alpha(0.1), k.c.text_muted) };
    key_cap_styled(key, fill, fg, k.radius.sm, k)
}

/// A rounded keycap that sits concentrically inside a pill button.
fn pill_key_cap(key: &'static str, contrast: bool, k: &Kit) -> El {
    let (fill, fg) = if contrast { (k.c.text_contrast.alpha(0.18), k.c.text_contrast) } else { (k.c.text_base.alpha(0.1), k.c.text_muted) };
    key_cap_styled(key, fill, fg, 999.0, k)
}

fn key_cap_styled(key: &'static str, fill: Color, fg: Color, radius: f32, k: &Kit) -> El {
    let cap = |name: std::borrow::Cow<'static, str>| {
        let name = text(name.into_owned()).font(k.ty.small_medium).color(fg);
        row().h(20.0).min_w(20.0).px(6.0).center().radius(radius).fill(fill).child(name)
    };
    row().gap(2.0).children(caps(key).into_iter().map(cap))
}

/// One of several views or options, with the key that picks it.
fn option(name: &str, key: &'static str, shown: bool, action: Action, k: &Kit) -> El {
    let title = text(name.to_owned()).font(k.ty.ui).color(if shown { k.c.text_base } else { k.c.text_muted });
    let item = pressable(k).key(name.to_owned()).role("button").child(key_cap(key, k)).child(title).on_press(move |app: &mut App, tx: &mut Tx| app.run(action, tx));
    if shown { item.fill(k.c.pressed) } else { item }
}

/// The models to pick from, with `picked` marked, and the way to all others.
fn model_options(app: &App, picked: usize, k: &Kit) -> Vec<El> {
    active(app).into_iter().filter(|binding| matches!(binding.action, Action::Model(_) | Action::OtherModel))
        .map(|binding| option(&binding.label, binding.keys[0], binding.action == Action::Model(picked), binding.action, k)).collect()
}

fn label(label: &str, k: &Kit) -> El {
    text(label.to_owned()).font(k.ty.small).color(k.c.text_muted)
}

/// A key and what it does. Pressing it does the same.
fn hint(key: &'static str, name: &str, k: &Kit) -> El {
    pressable(k).role("button").label(name.to_owned()).child(key_cap(key, k)).child(label(name, k))
}

fn act(binding: &Binding, k: &Kit) -> El {
    let action = binding.action;
    hint(binding.keys[0], &binding.label, k).key(format!("{action:?}")).on_press(move |app: &mut App, tx: &mut Tx| app.run(action, tx))
}

/// The hint of an action that is shown where it works instead of in the footer.
fn act_here(app: &App, action: Action, label: &str, k: &Kit) -> Option<El> {
    let binding = active(app).into_iter().find(|binding| binding.action == action)?;
    Some(act(&Binding { label: label.to_owned().into(), ..binding }, k))
}

fn search_box(app: &App, placeholder: &str, k: &Kit) -> Option<El> {
    let edit = app.search.as_ref()?;
    let input = TextInput::new(edit)
        .label(placeholder.to_owned())
        .placeholder(placeholder.to_owned())
        .width(None)
        .on_edit_opt(|app: &mut App| app.search.as_mut())
        .on_key_preview(App::key);
    Some(input.build(k).key("search"))
}

/// Markdown whose longest words and code still fit.
fn markdown(source: String) -> Markdown {
    Markdown::new(source).wrap_anywhere(true).selectable(true)
}

/// The box for writing a comment or a flag.
fn composer(draft: &Draft, label: &str, hint_text: &str, action: &str, k: &Kit) -> El {
    let editor = TextArea::new(&draft.edit)
        .label(label.to_owned())
        .placeholder(hint_text.to_owned())
        .width(None)
        .auto_grow(3, 12)
        .return_inserts_newline(true)
        .on_key_preview(App::key)
        .on_edit_opt(|app: &mut App| app.pr.as_mut().and_then(|open| open.draft.as_mut()).map(|draft| &mut draft.edit))
        .build(k)
        .key("draft");
    let save = Button::new(action.to_owned()).variant(ButtonVariant::Contrast).disabled(draft.saving).on_press(App::save_draft).build(k).key("save-draft");
    let buttons = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .justify_end()
        .child(hint("esc", "Close", k).key("cancel-draft").on_press(App::back))
        .child(pressable(k).child(text("Discard").font(k.ty.ui).color(k.c.danger.fg)).on_press(App::drop_draft))
        .child(key_cap("⌘ enter", k))
        .child(save);
    col().key("composer").w_full().gap(8.0).child(editor).child(buttons)
}

/// A column that scrolls in the space it is given.
fn scroller(key: &str, k: &Kit, content: El) -> El {
    col().key(key.to_owned()).w_full().grow(1.0).scroll(ScrollSpec::default()).child(content).scroll_bar(k)
}

fn check(color: Color, _k: &Kit) -> El {
    icons::draw(&icons::CHECK, 14.0, color)
}

fn conversation(app: &App, chat: &crate::app::Chat, k: &Kit) -> El {
    let mut thread = col().gap(16.0);
    if chat.messages.is_empty() && chat.waiting.is_none() {
        thread = thread.child(text("Ask about this pull request").font(title_style(k)).color(k.c.text_base))
            .child(text("OpenCode reads the PR description and diff with each question.").font(k.ty.ui).color(k.c.text_muted));
    }
    if chat.messages.is_empty() && chat.waiting.is_none() && chat.input.text.is_empty() {
        for prompt in ["Walk me through the changes", "Where could this break?", "What should I test manually?"] {
            thread = thread.child(pressable(k).key(prompt).child(text(prompt).font(k.ty.ui_medium).color(k.c.text_base))
                .on_press(move |app: &mut App, tx: &mut Tx| {
                    if let Some(chat) = app.chat_mut() { chat.input.text = prompt.into(); }
                    app.send();
                    tx.focus("question", false);
                }));
        }
    }
    let question = |q: &String| text(q.clone()).font(k.ty.body_medium).color(k.c.text_base).wrap().selectable(true);
    for (i, (prompt, answer)) in chat.messages.iter().enumerate() {
        thread = thread.child(question(prompt)).child(markdown(answer.clone()).key(format!("answer-{i}")).build(k)).child(rule(k));
    }
    if let Some(q) = &chat.waiting {
        thread = thread.child(question(q)).child(text("Reading the PR…").font(k.ty.ui).color(k.c.text_muted));
    }
    if let Some(error) = &chat.error {
        thread = thread.child(text(error.clone()).font(k.ty.ui).color(k.c.danger.fg).wrap().selectable(true));
    }
    let input = TextArea::new(&chat.input).label("Question").placeholder("Ask a question…").width(None)
        .auto_grow(2, 8).return_inserts_newline(true).on_key_preview(App::key)
        .on_edit_opt(|app: &mut App| app.chat_mut().map(|chat| &mut chat.input)).build(k).key("question");
    let send = Button::new("Send").variant(ButtonVariant::Contrast).disabled(chat.waiting.is_some() || chat.input.text.trim().is_empty())
        .on_press(App::send).build(k);
    let composer = col().w_full().max_w(PAGE).gap(8.0).pb(16.0).child(input)
        .child(row().w_full().center_y().child(row().flex_wrap().gap(4.0).grow(1.0).min_w(0.0).children(model_options(app, chat.model, k))).child(send));
    let messages = col().w_full().items_center().child(thread.w_full().max_w(PAGE).py(24.0));
    col().w_full().items_center().child(scroller("conversation", k, messages).min_h(0.0)).child(composer)
}
