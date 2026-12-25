mod changes;
mod chat;
mod finding;
mod icons;
mod inbox;
mod key_sheet;
mod models;
mod overview;
mod post;
mod screens;
mod settings;
mod standing;
mod summary;
pub mod theme;
mod walk;

use std::borrow::Cow;

use rune::{Align, Color, Cx, El, ScrollSpec, TextStyle, Tx, col, el, row, text};
use rune_kit::markdown::Markdown;
use rune_kit::{Button, ButtonVariant, Kit, ScrollBar, TextArea, TextInput};

use crate::app::{App, Draft, Notice, Page, Tab, Target, element};
use crate::app::keys::{self, Action, Binding, Place, active, binding_of, caps, key_of};
use crate::words::count;

/// Text is easiest to read at this width.
const PAGE: f32 = 720.0;
const LIST: f32 = 280.0;
const BAR: f32 = 52.0;
/// Clears the window's close, minimise and zoom buttons.
const TRAFFIC_LIGHTS: f32 = 84.0;

pub fn view(app: &App, cx: &mut Cx<App>) -> El {
    // Pointer presses leave no control focused, so the next key is always the screen's.
    cx.keyboard_focus_only();
    let k = theme::kit(cx.system_dark());
    if let (true, Ok(settings)) = (app.in_settings, &app.settings) {
        return settings::view(app, *settings, &k);
    }
    let mut layer = Vec::new();
    let page = match (&app.pr, app.tab) {
        (None, _) => message(&k, "No PR to show", "Your review requests and reviews appear here."),
        (Some(open), Tab::Findings) => match open.page() {
            Page::Overview => page(&open.page_key(), &k, overview::view(app, open, &k, &mut layer)),
            Page::Finding(index) => walk::frame(app, open, finding::view(app, open, index, &k), &k),
            Page::Summary => walk::frame(app, open, summary::view(app, open, &k), &k),
        },
        (Some(open), Tab::Changes) => changes::view(app, open, &k),
        (Some(open), Tab::Chat) => chat::view(app, &app.chats[&open.key], &k),
        (Some(open), Tab::Screens) => screens::view(app, open, &k),
    };
    let page = if app.pr.as_ref().is_some_and(|open| app.in_detail_mode() && app.tab != Tab::Chat && app.stale(&open.key)) {
        col().w_full().child(row().w_full().px(16.0).py(8.0).fill(k.c.layer_02)
            .child(text("New commits arrived · You’re reading an earlier review").font(k.ty.ui_medium).color(k.c.text_base))
            .child(el().grow(1.0)).child(act_here(app, Action::Reviews, "Review new changes", &k).unwrap_or_else(|| label("Reviewing the new ones now", &k))))
            .child(page.grow(1.0).min_h(0.0))
    } else { page };
    let detail = col().key("detail").grow(1.0).min_w(0.0).h_full().min_h(0.0).child(bar(app, &k)).child(rule(&k)).child(page.grow(1.0).min_h(0.0));
    let inbox = (!app.in_detail_mode()).then(|| [inbox::view(app, &k).grow(1.0).min_w(0.0), edge(&k)]);
    let frame = row().key("frame").w_full().grow(1.0).min_h(0.0).children(inbox.into_iter().flatten()).child(detail);
    let window = col().key("window").w_full().h_full().min_h(0.0).fill(k.c.bg_base).child(frame).child(footer(app, &k));
    #[cfg(debug_assertions)]
    let window = window.children(app.fixture.map(|set| fixture_switch(set, &k)));
    if let (Some(open), Some(dialog)) = (&app.pr, &app.posting) {
        post::view(app, open, dialog, &k, &mut layer);
    }
    if let Some(picker) = &app.picker {
        models::view(app, picker, &k, &mut layer);
    }
    if app.key_sheet {
        key_sheet::view(app, &k, &mut layer);
    }
    rune_kit::root(window, layer)
}

fn bar(app: &App, k: &Kit) -> El {
    let start = if app.in_detail_mode() { TRAFFIC_LIGHTS } else { 20.0 };
    let bar = row().key("bar").w_full().h(BAR).pl(start).pr(16.0).gap(12.0).center_y().window_drag();
    let Some(open) = &app.pr else { return bar };
    let number = text(open.key.short()).font(k.ty.ui).color(k.c.text_faint);
    let title = text(open.title.clone()).font(k.ty.ui).color(k.c.text_base).truncate().grow(1.0).min_w(0.0);
    let tabs = Tab::ALL.map(|tab| {
        let left = match tab {
            _ if open.submitted().is_some() => 0,
            Tab::Findings => open.findings().tally().undecided,
            Tab::Screens => open.unlooked(),
            Tab::Changes | Tab::Chat => 0,
        };
        let shown = app.tab == tab && app.in_detail_mode();
        let item = option(tab.title(), keys::of_tab(tab)[0], shown, Action::View(tab), k);
        if left > 0 { item.child(text(count(left)).font(k.ty.small_medium.features("'tnum' 1")).color(k.c.warning.fg)) } else { item }
    });
    bar.child(number).child(title).child(row().key("tabs").gap(4.0).children(tabs).child(option(Tab::Chat.title(), keys::of_tab(Tab::Chat)[0], app.tab == Tab::Chat, Action::Chat, k)))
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
        .child(hint(keys::DISMISS, "Dismiss", k).key("dismiss").on_press(|app: &mut App| app.notice = None))
}

fn heading(name: &str, k: &Kit) -> El {
    let style = TextStyle { size: 11.0, line_height: 14.0, tracking: 0.5, ..k.ty.small_medium };
    text(name.to_uppercase()).font(style).color(k.c.text_faint)
}

fn title_style(k: &Kit) -> TextStyle {
    TextStyle { size: 20.0, line_height: 28.0, tracking: -0.4, ..k.ty.body_medium }
}

fn page(key: &str, k: &Kit, content: El) -> El {
    scroller(key, k, col().w_full().child(content.w_full().max_w(PAGE + 64.0).px(32.0).pt(24.0).pb(48.0)))
}

fn message(k: &Kit, title: &str, hint: &str) -> El {
    col()
        .w_full()
        .center()
        .gap(6.0)
        .child(text(title.to_owned()).font(k.ty.body_medium).color(k.c.text_base))
        .child(text(hint.to_owned()).font(k.ty.ui).color(k.c.text_muted).wrap().max_w(420.0).align(Align::Center))
}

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
    key_cap_in(key, false, k.radius.sm, k)
}

/// A keycap inside a button. `contrast` is for the main one, which is dark on light.
fn key_cap_in(key: &'static str, contrast: bool, radius: f32, k: &Kit) -> El {
    let (fill, color) = if contrast { (k.c.text_contrast.alpha(0.18), k.c.text_contrast) } else { (k.c.text_base.alpha(0.1), k.c.text_muted) };
    let cap = |name: Cow<'static, str>| {
        let name = text(name.into_owned()).font(k.ty.small_medium).color(color);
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
    Some(input.build(k).key(element::SEARCH))
}

/// Markdown whose longest words and code still fit.
fn markdown(source: String) -> Markdown {
    Markdown::new(source).wrap_anywhere(true).selectable(true)
}

fn composer(app: &App, draft: &Draft, k: &Kit) -> El {
    let (label, placeholder) = match draft.target {
        Target::Comment(_) => ("Rewrite comment", "What is wrong here?"),
        Target::Lines(_) => ("Flag these lines", "What is wrong here?"),
        Target::Shot(_) => ("Flag this screen", "What is wrong here?"),
        Target::Instructions => ("Instructions for the review", "What should the review look at?"),
        Target::Answer => ("Reply to the visual review", "Answer, or say how to go on"),
    };
    let editor = TextArea::new(&draft.edit)
        .label(label.to_owned())
        .placeholder(placeholder.to_owned())
        .width(None)
        .auto_grow(3, 12)
        .return_inserts_newline(true)
        .on_key_preview(App::key)
        .on_edit_opt(|app: &mut App| app.pr.as_mut().and_then(|open| open.draft.as_mut()).map(|draft| &mut draft.edit))
        .build(k)
        .key(element::DRAFT);
    let save = binding_of(app, Action::Save).into_iter().flat_map(|save| {
        let button = Button::new(save.label.into_owned()).variant(ButtonVariant::Contrast).disabled(draft.saving).on_press(App::save_draft).build(k).key("save-draft");
        [key_cap(save.keys[0], k), button]
    });
    let buttons = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .justify_end()
        .children(key_of(app, Action::Back).map(|key| hint(key, "Close", k).key("cancel-draft").on_press(App::back)))
        .child(pressable(k).child(text("Discard").font(k.ty.ui).color(k.c.danger.fg)).on_press(App::drop_draft))
        .children(save);
    col().key("composer").w_full().gap(8.0).child(editor).child(buttons)
}

fn scroller(key: &str, k: &Kit, content: El) -> El {
    col().key(key.to_owned()).w_full().grow(1.0).scroll(ScrollSpec::default()).child(content).scroll_bar(k)
}

fn check(color: Color) -> El {
    icons::draw(&icons::CHECK, 14.0, color)
}

#[cfg(debug_assertions)]
fn fixture_switch(set: usize, k: &Kit) -> El {
    let labels = crate::fixtures::SETS.map(|(_, label)| label);
    let sets = rune_kit::SegmentedControl::new(&labels, Some(set)).key("data").label("Data").fit().on_pick(|app: &mut App, set, _: &mut Tx| app.show_fixture(set)).build(k);
    row().key("data-switch").w_full().h(40.0).center().fill(k.c.layer_01).child(sets)
}
