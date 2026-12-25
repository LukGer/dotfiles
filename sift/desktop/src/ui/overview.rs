//! What the PR is about and where it stands, beside the inbox.
use chrono::Utc;
use rune::{Color, El, Tx, col, el, row, text};
use rune_kit::markdown::MissingImage;
use rune_kit::{Badge, BadgeVariant, Kit, Menu, MenuItem, Spinner};

use super::standing::{context, screens_line};
use super::{act_here, check, composer, key_cap, label, markdown, model_options, title_style};
use crate::app::{App, OpenPr, Target};
use crate::app::choices::{self, Choice};
use crate::inbox::{Pr, age};
use crate::app::keys::{Action, key_of};
use crate::{github, models};

fn review_label(saved: &crate::store::Saved) -> String {
    if !saved.by_agent() { return "your flags".into(); }
    let mut by = models::short(&saved.meta.model);
    if let Some(workflow) = saved.meta.workflow {
        by.push_str(&format!(" · {}", workflow.label()));
    }
    if let Some(seconds) = saved.meta.seconds {
        by.push_str(&format!(" · {seconds}s"));
    }
    by
}

pub fn view(app: &App, open: &OpenPr, k: &Kit, layer: &mut Vec<El>) -> El {
    let title = text(open.title.clone()).font(title_style(k)).color(k.c.text_base).wrap_anywhere().selectable(true);
    col()
        .gap(24.0)
        .child(col().w_full().gap(6.0).child(title).child(about(app, open, k)))
        .children(news(app, open, k))
        .child(review(app, open, k, layer))
        .child(description(app, open, k))
}

/// The inbox's signals. A dot marks the ones since you last read the PR.
fn news(app: &App, open: &OpenPr, k: &Kit) -> Option<El> {
    let signals = app.inbox_row(&open.key).map(|row| &row.signals).filter(|signals| !signals.is_empty())?;
    let now = Utc::now();
    let hidden = choices::hidden_news(app);
    let offered = choices::of(app);
    let lines = signals[..signals.len() - hidden].iter().enumerate().map(|(i, signal)| {
        let is_news = open.is_news(signal);
        let dot = el().size(6.0, 6.0).radius(3.0).fill(if is_news { k.c.info.icon } else { k.c.border_strong });
        let what = text(signal.says().to_owned()).font(k.ty.ui).color(if is_news { k.c.text_base } else { k.c.text_muted }).truncate();
        let line = [dot, what].into_iter().chain(signal.at.map(|at| label(&age(at, now), k)));
        if offered.contains(&Choice::Signal(i)) { choice_row(app, Choice::Signal(i), k) } else { choice_line() }.children(line)
    });
    let more = offered.contains(&Choice::AllNews).then(|| {
        let name = text(Choice::AllNews.label(app).into_owned()).font(k.ty.ui).color(k.c.text_muted);
        choice_row(app, Choice::AllNews, k).child(el().size(6.0, 6.0)).child(name)
    });
    Some(col().w_full().child(col().ml(-8.0).mr(-8.0).children(lines).children(more)))
}

fn review(app: &App, open: &OpenPr, k: &Kit, layer: &mut Vec<El>) -> El {
    let block = col().key("review").w_full().padding(16.0).gap(10.0).radius(k.radius.md).border(1.0, k.c.border_muted);
    let choices = choice_list(app, open, k, layer);
    if app.running(&open.key) {
        return block.child(progress(app, open, k)).children(screens_line(app, open, k)).child(choices);
    }
    let tally = open.findings.tally();
    let state = match (&open.review, tally.total) {
        _ if open.submitted.is_some() => open.submitted.clone().unwrap(),
        (None, _) => "Not reviewed yet".to_owned(),
        (_, 0) => "Nothing found".to_owned(),
        (_, 1) => "1 finding".to_owned(),
        (_, n) => format!("{n} findings"),
    };
    let by = open.review.as_ref().filter(|saved| saved.by_agent()).map(|saved| label(&format!("{} · {}", review_label(saved), saved.meta.at), k).truncate().min_w(0.0));
    let mut head = row().w_full().gap(10.0).center_y().child(text(state).font(k.ty.ui_medium).color(k.c.text_base)).children(by).child(el().grow(1.0));
    if tally.total > 0 {
        let status = match (tally.undecided, tally.kept) {
            (0, kept) if kept > 0 => Some(Badge::new(format!("{kept} ready to post")).variant(BadgeVariant::Success).build(k)),
            (0, 0) => Some(Badge::new("All reviewed").variant(BadgeVariant::Neutral).build(k)),
            (u, kept) if kept > 0 => Some(Badge::new(format!("{kept} kept · {u} left")).variant(BadgeVariant::Accent).build(k)),
            _ => None,
        };
        head = head.children(status);
    }
    let summary = (!open.findings.tldr.is_empty()).then(|| summary(app, open, k));
    block.child(head).children(summary).child(context(open, k)).children(screens_line(app, open, k)).child(choices)
}

fn choice_list(app: &App, open: &OpenPr, k: &Kit, layer: &mut Vec<El>) -> El {
    if let Some(draft) = open.draft.as_ref().filter(|draft| draft.target == Target::Instructions) {
        let models = row().ml(-8.0).flex_wrap().gap(4.0).children(model_options(app, app.model, k));
        return col().key("instructions").w_full().gap(8.0).child(models).child(composer(app, draft, k));
    }
    let mut list = col().key("choices");
    let primary = choices::chosen(app);
    for choice in choices::of(app) {
        if matches!(choice, Choice::Signal(_) | Choice::AllNews) {
            continue;
        }
        let is_primary = primary == Some(choice);
        let name = text(choice.label(app).into_owned()).font(if is_primary { k.ty.ui_medium } else { k.ty.ui }).color(k.c.text_base).grow(1.0);
        let shortcut = if is_primary { Some(Action::Open) } else { choice.action() }.and_then(|action| key_of(app, action));
        let line = choice_row(app, choice, k).child(name).children(shortcut.map(|key| key_cap(key, k)));
        list = list.child(if choice == Choice::Reviews { reviews(app, open, line, k, layer) } else { line });
    }
    col().w_full().child(list.ml(-8.0).mr(-8.0))
}

fn choice_line() -> El {
    row().w_full().h(34.0).px(8.0).gap(10.0).center_y()
}

fn choice_row(app: &App, choice: Choice, k: &Kit) -> El {
    choice_line()
        .key(format!("choice-{choice:?}"))
        .role("button")
        .label(choice.label(app).into_owned())
        .radius(k.radius.md)
        .hover_fill(k.c.hover)
        .on_press(move |app: &mut App, tx: &mut Tx| {
            tx.instant();
            app.choose(choice, tx);
        })
}

fn progress(app: &App, open: &OpenPr, k: &Kit) -> El {
    let mut steps = col().key("review-progress").w_full().gap(8.0);
    let passes = app.store.running.get(&open.key).map_or(&[][..], |running| &running.passes);
    for (name, done) in passes {
        let mark = if *done { check(k.c.text_faint) } else { Spinner::new().size(14.0).build(k) };
        steps = steps.child(row().gap(10.0).center_y().child(mark).child(text(name.clone()).font(k.ty.ui).color(if *done { k.c.text_faint } else { k.c.text_base }).truncate()));
    }
    if passes.is_empty() {
        steps = steps.child(row().gap(10.0).center_y().child(Spinner::new().size(14.0).build(k)).child(text(app.progress(&open.key)).font(k.ty.ui).color(k.c.text_base)));
    }
    steps.child(label("It keeps going if you leave or close the window.", k))
}

fn description(app: &App, open: &OpenPr, k: &Kit) -> El {
    if open.description.is_empty() {
        return label("The author left no description.", k);
    }
    let pictures = app.pictures.clone();
    let text = markdown(open.description.clone())
        .images(move |url| pictures.get(&github::attachment_file(url)?).cloned())
        .missing_image(MissingImage::AltText)
        .on_link_tx(|app: &mut App, url, tx: &mut Tx| app.open_link(url, tx))
        .build(k);
    col().key("description").w_full().child(text)
}

fn about(app: &App, open: &OpenPr, k: &Kit) -> El {
    let part = |label: &str, color: Color| text(label.to_owned()).font(k.ty.small).color(color);
    let mut line = row().w_full().flex_wrap().gap(12.0).center_y();
    let pr = app.inbox_pr(&open.key);
    if let Some(author) = pr.map(|pr| &pr.author).filter(|author| !author.login.is_empty()) {
        line = line.child(part(&author.login, k.c.text_faint));
    }
    if app.stale(&open.key) {
        line = line.child(part("New commits since this review", k.c.warning.fg));
    }
    if pr.is_some_and(|pr| pr.checks_failed) {
        line = line.child(part("Checks fail", k.c.danger.fg));
    }
    if pr.is_some_and(Pr::has_conflicts) {
        line = line.child(part("Conflicts", k.c.danger.fg));
    }
    if app.inbox_row(&open.key).is_some_and(|row| row.hidden) {
        line = line.child(part("Hidden", k.c.text_faint));
    }
    if app.checking.contains(&open.key) {
        line = line.child(Spinner::new().size(12.0).build(k)).child(part("Checking your flags", k.c.text_muted));
    }
    line
}

fn summary(app: &App, open: &OpenPr, k: &Kit) -> El {
    let whole = &open.findings.tldr;
    let first = whole.lines().next().unwrap_or_default();
    let shown = if open.whole_summary { whole.replace('\n', "\n\n") } else { first.to_owned() };
    let has_more = whole.len() > first.len();
    let label = if open.whole_summary { "Less" } else { "More" };
    let more = act_here(app, Action::Summary, label, k).filter(|_| has_more);
    let text = text(shown).font(k.ty.ui).color(k.c.text_muted).wrap_anywhere().selectable(true);
    col().key("summary").w_full().gap(4.0).child(text).children(more.map(|more| row().ml(-8.0).child(more)))
}

fn reviews(app: &App, open: &OpenPr, trigger: El, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut menu = Menu::new("reviews-menu").label("Reviews").trigger(trigger).open(app.menu).on_close(|app: &mut App| app.menu = false);
    let mut models: Vec<_> = app.models.iter().enumerate().collect();
    models.sort_by_key(|(_, model)| !open.review.as_ref().is_some_and(|saved| saved.meta.model == **model));
    for (i, model) in models {
        menu = menu.item(MenuItem::new(format!("Review with {}", models::short(model))).radio(i == app.model).on_select(move |app: &mut App| app.start_review(i, String::new())));
    }
    menu = menu.item(MenuItem::new("Review with another model…").on_select_tx(|app: &mut App, tx: &mut Tx| app.run(Action::OtherModel, tx)));
    menu = menu.item(MenuItem::new("Review with instructions…").on_select_tx(|app: &mut App, tx: &mut Tx| app.run(Action::Instruct, tx)));
    if app.captures_along(open) {
        menu = menu.item(MenuItem::new("Review only the code").on_select(|app: &mut App| app.review_code(app.model)));
    }
    menu = menu.separator();
    for saved in app.store.finished.get(&open.key).map_or(&[][..], Vec::as_slice).iter().take(8) {
        let shown = open.review.as_ref().is_some_and(|shown| shown.id() == saved.id());
        let by = review_label(saved);
        let (key, name, saved) = (open.key.clone(), format!("{} · {by}", saved.meta.at), saved.clone());
        menu = menu.item(MenuItem::new(name).radio(shown).on_select(move |app: &mut App| app.open_review(key.clone(), Some(saved.clone()))));
    }
    menu.build(k, layer)
}
