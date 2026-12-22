//! PR overview and step-by-step findings walkthrough with a floating pill toolbar.
use chrono::Utc;
use rune::{Color, Curve, Easing, El, Icon, TextStyle, Transition, Tx, col, el, row, text};
use rune_kit::diff::{DiffRowKind, DiffState, DiffView};
use rune_kit::markdown::MissingImage;
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, Kit, Menu, MenuItem, Spinner};

use super::{WRONG, act_here, check, composer, icons, key_cap, label, markdown, model_options, page, pill_key_cap, pressable, rule, scroller, theme, title_style};
use crate::app::{App, OpenPr, Target, short_model};
use crate::choices::{self, Choice};
use crate::inbox::age;
use crate::keys::Action;
use crate::store::{Confirmation, Decision, Finding, Verification};
use crate::visual::Picture;
use crate::{commands, snippet};

/// At least what a column of code and the line numbers beside it take.
const COLUMN: f32 = 8.0;
const GUTTER: f32 = 96.0;
/// Readable page width for findings and overview.
const CONTENT_MAX: f32 = 760.0;
/// Space kept under the finding content so the floating pill never hides the last lines.
const PILL_CLEARANCE: f32 = 96.0;

pub fn view(app: &App, open: &OpenPr, k: &Kit, layer: &mut Vec<El>) -> El {
    if open.is_overview() {
        return page(&open.page_key(), k, overview(app, open, k, layer));
    }
    let body = if open.is_summary() {
        summary_page(open, k)
    } else if let Some(index) = open.current() {
        reader(app, open, index, k)
    } else {
        overview(app, open, k, layer)
    };
    walkthrough_frame(open, body, k)
}

/// Focused review layout: compact walkthrough header, scrollable finding content, and floating pill toolbar.
fn walkthrough_frame(open: &OpenPr, content: El, k: &Kit) -> El {
    // Keep finding code and prose crisp on step changes (no slow crossfade ghosting on reading data);
    // the top progress indicator, decision badge and pill toolbar carry the stateful motion.
    let scroll = scroller(
        &open.page_key(),
        k,
        col().w_full().items_center().child(content.w_full().max_w(CONTENT_MAX + 64.0).px(32.0).pt(24.0).pb(PILL_CLEARANCE)),
    )
    .instant_changes()
    .transition(Transition::none());
    let mut stage = col().key("walkthrough-stage").w_full().grow(1.0).min_h(0.0).child(scroll);
    let editing_comment = open.draft.as_ref().is_some_and(|draft| matches!(draft.target, Target::Comment(_)));
    if !editing_comment {
        stage = stage.child(pill_toolbar(open, k));
    }
    col().key("findings").w_full().h_full().min_h(0.0).child(walkthrough_header(open, k)).child(rule(k)).child(stage)
}

/// Top strip inside the findings walkthrough: return to Overview, clickable progress pips, and tally.
fn walkthrough_header(open: &OpenPr, k: &Kit) -> El {
    let back = pressable(k)
        .key("back-to-overview")
        .role("button")
        .label("Back to overview")
        .child(icons::draw(&icons::ARROW_LEFT, 15.0, k.c.text_muted))
        .child(text("Overview").font(k.ty.ui).color(k.c.text_base))
        .child(key_cap("esc", k))
        .on_press(|app: &mut App, tx: &mut Tx| {
            tx.instant();
            app.read(0);
        });

    let tally = open.findings.tally();
    let skipped = open.findings.findings.iter().filter(|f| f.decision == Some(Decision::Skip)).count();
    let mut parts = Vec::new();
    if tally.kept > 0 {
        parts.push(format!("{} kept", tally.kept));
    }
    if skipped > 0 {
        parts.push(format!("{skipped} skipped"));
    }
    if tally.undecided > 0 {
        parts.push(format!("{} left", tally.undecided));
    }
    let stats = text(parts.join(" · ")).font(k.ty.small.features("'tnum' 1")).color(k.c.text_faint);

    let left = row().grow(1.0).min_w(0.0).justify_start().center_y().child(back);
    let right = row().grow(1.0).min_w(0.0).justify_end().center_y().child(stats);

    row()
        .key("walkthrough-header")
        .w_full()
        .h(44.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .child(left)
        .child(progress_strip(open, k))
        .child(right)
}

fn progress_strip(open: &OpenPr, k: &Kit) -> El {
    let total = open.order.len();
    if total == 0 {
        return el();
    }
    let spring = k.motion.control;
    if total > 24 {
        let done = total.saturating_sub(open.findings.tally().undecided);
        let pct = (done as f32 / total as f32).clamp(0.0, 1.0);
        let fill = el().key("progress-bar-fill").w(160.0 * pct).h(5.0).radius(999.0).fill(k.c.text_base).frame_motion(spring);
        let track = el().w(160.0).h(5.0).radius(999.0).fill(k.c.layer_02).child(fill);
        return row().gap(8.0).center_y().child(track).child(text(format!("{done}/{total}")).font(k.ty.small.features("'tnum' 1")).color(k.c.text_faint));
    }

    let active_bg = || {
        el()
            .key("active-pip-bg")
            .matched("review-progress-active")
            .matched_in_place()
            .matched_motion(spring)
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .radius(999.0)
            .fill(k.c.text_base.alpha(0.1))
    };

    let mut pips = row()
        .key("progress-strip")
        .h(28.0)
        .px(4.0)
        .gap(2.0)
        .center_y()
        .radius(999.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .motion(spring);

    for (at, &index) in open.order.iter().enumerate() {
        let step = at + 1;
        let finding = &open.findings.findings[index];
        let is_current = open.cursor == step;
        let dot_w = if is_current { 18.0 } else { 7.0 };
        let base_dot = el().key(format!("pip-dot-{step}")).size(dot_w, 7.0).radius(999.0).frame_motion(spring).motion(spring);
        let dot = match finding.decision {
            Some(Decision::Keep) => base_dot.fill(k.c.success.icon),
            Some(Decision::Posted) => base_dot.fill(k.c.text_faint),
            Some(Decision::Skip) => base_dot.fill(k.c.border_strong),
            None if is_current => base_dot.fill(k.c.text_base),
            None => base_dot.fill(Color::TRANSPARENT).border(1.5, if finding.is_minor() { k.c.border_strong } else { k.c.warning.icon }),
        };
        let pip = row()
            .key(format!("pip-{step}"))
            .role("button")
            .label(format!("Finding {step}: {}", finding.title))
            .h(20.0)
            .px(5.0)
            .center()
            .radius(999.0)
            .hover_fill(k.c.hover)
            .children(is_current.then(active_bg))
            .child(dot)
            .on_press(move |app: &mut App| app.read(step));
        pips = pips.child(pip);
    }

    // Final summary step
    let summary_step = total + 1;
    let is_summary = open.is_summary();
    let summary_pip = row()
        .key("pip-summary")
        .role("button")
        .label("Review summary")
        .h(20.0)
        .px(7.0)
        .center()
        .radius(999.0)
        .hover_fill(k.c.hover)
        .children(is_summary.then(active_bg))
        .child(text("Summary").font(k.ty.small_medium).color(if is_summary { k.c.text_base } else { k.c.text_faint }))
        .on_press(move |app: &mut App| app.read(summary_step));
    pips.child(el().size(1.0, 12.0).mx(2.0).fill(k.c.border_muted)).child(summary_pip)
}

/// Floating pill-shaped toolbar pinned at the bottom of the findings walkthrough.
fn pill_toolbar(open: &OpenPr, k: &Kit) -> El {
    let spring = k.motion.control;
    let total = open.order.len();
    let has_prev = open.cursor > 1;
    let has_next = !open.is_summary() && total > 0;
    let prev = pill_icon_button("pill-prev", &icons::ARROW_LEFT, "Previous finding", has_prev, Action::Previous, k);
    let next = pill_icon_button("pill-next", &icons::ARROW_RIGHT, "Next finding", has_next, Action::Next, k);
    let counter_text = if open.is_summary() { "Summary".to_owned() } else { format!("{} / {}", open.cursor, total) };
    let counter = text(counter_text).font(k.ty.small_medium.features("'tnum' 1")).color(k.c.text_muted).px(6.0);

    let mut bar = row()
        .key("finding-pill")
        .h(46.0)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .radius(999.0)
        .fill(if k.dark { k.c.layer_02 } else { k.c.bg_base })
        .border(1.0, if k.dark { k.c.border_strong } else { k.c.border_base })
        .motion(spring)
        .frame_motion(spring)
        .no_window_drag()
        .child(prev)
        .child(counter)
        .child(next);

    if let Some(index) = open.current().filter(|_| open.submitted.is_none()) {
        let decision = open.findings.findings[index].decision;
        bar = bar.child(pill_divider(k));
        if decision == Some(Decision::Posted) {
            bar = bar.child(text("Posted").font(k.ty.small_medium).color(k.c.text_faint).px(10.0));
        } else {
            let approved = decision == Some(Decision::Keep);
            let skipped = decision == Some(Decision::Skip);
            let approve_btn = pill_action(
                "pill-approve",
                &icons::CHECK,
                if approved { "Kept" } else { "Keep" },
                "space",
                approved,
                Action::Decide(Decision::Keep),
                k,
            );
            let skip_btn = pill_action("pill-skip", &icons::X, if skipped { "Skipped" } else { "Skip" }, "x", skipped, Action::Decide(Decision::Skip), k);
            let rewrite_btn = pill_action("pill-rewrite", &icons::PENCIL, "Rewrite", "e", false, Action::Edit, k);
            bar = bar.child(approve_btn).child(skip_btn).child(rewrite_btn);
        }
    }

    let kept = open.picks().len();
    let undecided = open.findings.tally().undecided;
    if open.submitted.is_some() { return bar; }
    let resume = undecided > 0 && open.is_summary();
    let post_label = if resume {
        format!("Continue review · {undecided} left")
    } else if kept > 0 {
        format!("Post {kept}")
    } else if undecided == 0 {
        "Approve PR".into()
    } else {
        "Post early…".into()
    };
    let primary = kept > 0 || undecided == 0 || open.is_summary();
    let post_btn = row()
        .key("pill-post")
        .role("button")
        .label(post_label.clone())
        .h(34.0)
        .pl(13.0)
        .pr(7.0)
        .gap(6.0)
        .center_y()
        .radius(999.0)
        .motion(spring)
        .frame_motion(spring)
        .press_scale(0.97)
        .child(text(post_label).font(k.ty.ui_medium).color(if primary { k.c.text_contrast } else { k.c.text_muted }))
        .child(pill_key_cap(if resume { "enter" } else { "p" }, primary, k))
        .on_press(move |app: &mut App, tx: &mut Tx| {
            tx.instant();
            app.run(if resume { Action::Open } else { Action::Post }, tx);
        });
    let post_btn = if primary { post_btn.fill(k.c.bg_contrast) } else { post_btn.hover_fill(k.c.hover) };

    bar = bar.child(pill_divider(k)).child(post_btn);
    let elevated = k.elevate(bar, &k.elevation.floating);
    row().key("pill-dock").pin(Some(0.0), None, Some(0.0), Some(20.0)).justify_center().child(elevated)
}

fn pill_divider(k: &Kit) -> El {
    el().size(1.0, 20.0).mx(3.0).fill(k.c.border_muted)
}

fn pill_icon_button(key: &'static str, glyph: &'static Icon, label_text: &'static str, enabled: bool, action: Action, k: &Kit) -> El {
    let color = if enabled { k.c.text_base } else { k.c.text_faint.alpha(0.4) };
    let btn = row()
        .key(key)
        .role("button")
        .label(label_text)
        .size(34.0, 34.0)
        .center()
        .radius(999.0)
        .fill(k.c.text_base.alpha(if enabled { 0.06 } else { 0.0 }))
        .motion(k.motion.control)
        .child(icons::draw(glyph, 16.0, color));
    if enabled {
        btn.hover_fill(k.c.hover).press_scale(0.95).on_press(move |app: &mut App, tx: &mut Tx| app.run(action, tx))
    } else {
        btn
    }
}

fn pill_action(key: &'static str, glyph: &'static Icon, text_label: &'static str, shortcut: &'static str, active: bool, action: Action, k: &Kit) -> El {
    let (fill, fg, border) = match (active, action) {
        (true, Action::Decide(Decision::Keep)) => (k.c.success.icon.alpha(0.16), k.c.success.fg, Some(k.c.success.icon.alpha(0.35))),
        (true, _) => (k.c.pressed, k.c.text_base, None),
        (false, _) => (Color::TRANSPARENT, k.c.text_base, None),
    };
    let icon_color = if active { fg } else { k.c.text_muted };
    let spring = k.motion.control;
    let mut btn = row()
        .key(key)
        .role("button")
        .label(text_label)
        .h(34.0)
        .pl(11.0)
        .pr(7.0)
        .gap(6.0)
        .center_y()
        .radius(999.0)
        .fill(fill)
        .hover_fill(if active { fill } else { k.c.hover })
        .motion(spring)
        .frame_motion(spring)
        .press_scale(0.97)
        .child(icons::draw(glyph, 15.0, icon_color))
        .child(text(text_label).font(if active { k.ty.ui_medium } else { k.ty.ui }).color(fg))
        .child(pill_key_cap(shortcut, false, k))
        .on_press(move |app: &mut App, tx: &mut Tx| {
            if action == Action::Edit {
                tx.instant();
            }
            app.run(action, tx);
        });
    if let Some(bd) = border {
        btn = btn.border(1.0, bd);
    }
    btn
}

/// What the PR is about and where it stands: what is new, its review card, then its description.
fn overview(app: &App, open: &OpenPr, k: &Kit, layer: &mut Vec<El>) -> El {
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
    let at = |wanted| choices::of(app).iter().position(|choice| *choice == wanted);
    let lines = signals[..signals.len() - hidden].iter().enumerate().map(|(i, signal)| {
        let is_news = open.is_news(signal);
        let dot = el().size(6.0, 6.0).radius(3.0).fill(if is_news { k.c.info.icon } else { k.c.border_strong });
        let what = text(signal.says().to_owned()).font(k.ty.ui).color(if is_news { k.c.text_base } else { k.c.text_muted }).truncate();
        let line = [dot, what].into_iter().chain(signal.at.map(|at| label(&age(at, now), k)));
        at(Choice::Signal(i)).map_or_else(choice_line, |at| choice_row(app, at, Choice::Signal(i), k)).children(line)
    });
    let more = at(Choice::AllNews).map(|at| {
        let name = text(Choice::AllNews.label(app).into_owned()).font(k.ty.ui).color(k.c.text_muted);
        choice_row(app, at, Choice::AllNews, k).child(el().size(6.0, 6.0)).child(name)
    });
    Some(col().w_full().child(col().ml(-8.0).mr(-8.0).children(lines).children(more)))
}

fn review(app: &App, open: &OpenPr, k: &Kit, layer: &mut Vec<El>) -> El {
    let block = col().key("review").w_full().padding(16.0).gap(10.0).radius(k.radius.md).border(1.0, k.c.border_muted);
    let choices = choice_list(app, open, k, layer);
    if app.running(&open.key) {
        return block.child(progress(app, open, k)).child(choices);
    }
    let tally = open.findings.tally();
    let state = match (&open.review, tally.total) {
        _ if open.submitted.is_some() => open.submitted.clone().unwrap(),
        (None, _) => "Not reviewed yet".to_owned(),
        (_, 0) => "Nothing found".to_owned(),
        (_, 1) => "1 finding".to_owned(),
        (_, n) => format!("{n} findings"),
    };
    let by = open.review.as_ref().filter(|saved| saved.by_agent()).map(|saved| label(&format!("{} · {}", short_model(&saved.meta.model), saved.meta.at), k).truncate().min_w(0.0));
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
    block.child(head).children(summary).child(review_context(open, k)).child(choices)
}

/// What you can do with the PR, or the instructions being written for its review.
fn choice_list(app: &App, open: &OpenPr, k: &Kit, layer: &mut Vec<El>) -> El {
    if let Some(draft) = open.draft.as_ref().filter(|draft| draft.target == Target::Instructions) {
        let models = row().ml(-8.0).flex_wrap().gap(4.0).children(model_options(app, app.model, k));
        return col().key("instructions").w_full().gap(8.0).child(models).child(composer(draft, "Instructions for the review", "What should the review look at?", "Review", k));
    }
    let mut list = col().key("choices");
    let primary = choices::chosen(app);
    for (at, choice) in choices::of(app).into_iter().enumerate() {
        if matches!(choice, Choice::Signal(_) | Choice::AllNews | Choice::Progress) {
            continue;
        }
        let is_primary = primary == Some(choice);
        let name = text(choice.label(app).into_owned()).font(if is_primary { k.ty.ui_medium } else { k.ty.ui }).color(k.c.text_base).grow(1.0);
        let shortcut = match choice {
            Choice::Post => Some("p"),
            Choice::Reviews => Some("r"),
            Choice::Instruct => Some("i"),
            Choice::OtherModel => Some("R"),
            Choice::Changes => Some("2"),
            Choice::Chat => Some("t"),
            Choice::Findings if is_primary => Some("enter"),
            Choice::Review(0) => Some("r"),
            _ => None,
        };
        let line = choice_row(app, at, choice, k).child(name).children(shortcut.map(|key| key_cap(key, k)));
        let anchor_menu = choice == Choice::Reviews || (open.review.is_none() && choice == Choice::Review(0));
        list = list.child(if anchor_menu { reviews(app, open, line, k, layer) } else { line });
    }
    col().w_full().child(list.ml(-8.0).mr(-8.0))
}

fn choice_line() -> El {
    row().w_full().h(34.0).px(8.0).gap(10.0).center_y()
}

fn choice_row(app: &App, at: usize, choice: Choice, k: &Kit) -> El {
    choice_line()
        .key(format!("choice-{at}"))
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
        let mark = if *done { check(k.c.text_faint, k) } else { Spinner::new().size(14.0).build(k) };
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
        .images(move |url| pictures.get(&commands::attachment_file(url)?).cloned())
        .missing_image(MissingImage::AltText)
        .on_link_tx(|_: &mut App, url, tx: &mut Tx| {
            let _ = tx.open_url(url);
        })
        .build(k);
    col().key("description").w_full().child(text)
}

/// Who wrote the PR and what stands in its way, in one quiet line.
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
    if pr.is_some_and(|pr| pr.mergeable == "CONFLICTING") {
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

/// The first line of the agent's summary. A press shows the rest.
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

/// Opens from `trigger`: another review, and the past ones.
fn reviews(app: &App, open: &OpenPr, trigger: El, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut menu = Menu::new("reviews-menu").label("Reviews").trigger(trigger).open(app.menu).on_close(|app: &mut App| app.menu = false);
    let mut models: Vec<_> = app.models.iter().enumerate().collect();
    models.sort_by_key(|(_, model)| !open.review.as_ref().is_some_and(|saved| saved.meta.model == **model));
    for (i, model) in models {
        menu = menu.item(MenuItem::new(format!("Review with {}", short_model(model))).radio(i == app.model).on_select(move |app: &mut App| app.start_review(i, String::new())));
    }
    menu = menu.item(MenuItem::new("Review with another model…").on_select_tx(|app: &mut App, tx: &mut Tx| app.run(Action::OtherModel, tx)));
    menu = menu.item(MenuItem::new("Review with instructions…").on_select_tx(|app: &mut App, tx: &mut Tx| {
        app.menu = false;
        app.choose(Choice::Instruct, tx);
    }));
    menu = menu.separator();
    for saved in app.store.finished.get(&open.key).map_or(&[][..], Vec::as_slice).iter().take(8) {
        let shown = open.review.as_ref().is_some_and(|shown| shown.base == saved.base);
        let by = if saved.by_agent() { short_model(&saved.meta.model) } else { "your flags".into() };
        let (key, name, saved) = (open.key.clone(), format!("{} · {by}", saved.meta.at), saved.clone());
        menu = menu.item(MenuItem::new(name).radio(shown).on_select(move |app: &mut App| app.open_review(key.clone(), Some(saved.clone()))));
    }
    menu.build(k, layer)
}

/// One finding in the walkthrough: P value, type emoji, confirmation badge, title, description,
/// code snippet, and reasoning/verification.
fn reader(app: &App, open: &OpenPr, index: usize, k: &Kit) -> El {
    let finding = &open.findings.findings[index];
    let mut body = col()
        .gap(20.0)
        .child(col().w_full().gap(10.0).child(finding_badges(open, finding, k)).child(text(finding.title.clone()).font(title_style(k)).color(k.c.text_base).wrap_anywhere().selectable(true)));

    match open.draft.as_ref().filter(|draft| draft.target == Target::Comment(index)) {
        Some(draft) => body = body.child(composer(draft, "Rewrite comment", WRONG, "Save & keep", k)),
        None if !finding.comment.trim().is_empty() && finding.comment.trim_end_matches('.') != finding.title => {
            body = body.child(markdown(finding.comment.clone()).key(format!("comment-{index}")).build(k));
        }
        None => {}
    }

    if !finding.pictures.is_empty() {
        body = body.child(screenshots(app, finding, k));
    }
    if !finding.file.is_empty() {
        body = body.child(code(app, open, index, finding, k));
    }
    body = body.child(reasoning_card(app, open, index, finding, k));
    body
}

fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}

fn severity_badge(finding: &Finding, k: &Kit) -> El {
    let variant = match finding.severity.as_str() {
        "P0" | "P1" => BadgeVariant::Danger,
        "P2" => BadgeVariant::Warning,
        _ => BadgeVariant::Neutral,
    };
    Badge::new(finding.severity.clone()).variant(variant).build(k)
}

fn category_pill(finding: &Finding, k: &Kit) -> El {
    let (glyph, label) = if finding.flag.is_some() {
        (&icons::FLAG, format!("Flagged · {}", capitalized(&finding.category)))
    } else {
        (icons::category(&finding.category), capitalized(&finding.category))
    };
    row()
        .h(22.0)
        .px(8.0)
        .gap(5.0)
        .center_y()
        .radius(k.radius.sm)
        .fill(k.c.layer_02)
        .child(icons::draw(glyph, 13.0, k.c.text_muted))
        .child(text(label).font(k.ty.small_medium).color(k.c.text_base))
}

fn status_pill(glyph: &'static Icon, label: &str, fill: Color, fg: Color, k: &Kit) -> El {
    row()
        .h(22.0)
        .px(8.0)
        .gap(5.0)
        .center_y()
        .radius(k.radius.sm)
        .fill(fill)
        .child(icons::draw(glyph, 13.0, fg))
        .child(text(label.to_owned()).font(k.ty.small_medium).color(fg))
}

fn confirmation_badge(finding: &Finding, k: &Kit) -> El {
    match finding.confirmation() {
        Confirmation::Confirmed => status_pill(&icons::CIRCLE_CHECK, "Confirmed", k.c.success.bg, k.c.success.fg, k),
        Confirmation::Disputed => status_pill(&icons::CIRCLE_X, "Disputed", k.c.danger.bg, k.c.danger.fg, k),
        Confirmation::Uncertain => status_pill(&icons::HELP_CIRCLE, "Not confirmed", k.c.warning.bg, k.c.warning.fg, k),
        Confirmation::Unverified if finding.is_unchecked() => status_pill(&icons::CIRCLE_DASHED, "Not checked", k.c.layer_02, k.c.text_muted, k),
        Confirmation::Unverified => status_pill(&icons::CIRCLE_DASHED, "Unverified", k.c.layer_02, k.c.text_muted, k),
    }
}

fn finding_badges(open: &OpenPr, finding: &Finding, k: &Kit) -> El {
    let decision = match finding.decision {
        Some(Decision::Keep) => Some(status_pill(&icons::CHECK, "Kept", k.c.success.bg, k.c.success.fg, k)),
        Some(Decision::Skip) => Some(Badge::new("Skipped").variant(BadgeVariant::Neutral).build(k)),
        Some(Decision::Posted) => Some(Badge::new("Posted").variant(BadgeVariant::Neutral).build(k)),
        None => None,
    }
    .map(|badge| {
        badge
            .key(format!("decision-{}-{:?}", open.cursor, finding.decision))
            .animated_changes()
            .transition(Transition::scale(0.94).combined(Transition::opacity()))
            .transition_motion(Curve::tween(0.11, Easing::EASE_OUT), Curve::tween(0.08, Easing::EASE_OUT))
    });
    let pos = text(format!("{} of {}", open.cursor, open.order.len())).font(k.ty.small.features("'tnum' 1")).color(k.c.text_faint);
    row()
        .w_full()
        .flex_wrap()
        .gap(8.0)
        .center_y()
        .child(severity_badge(finding, k))
        .child(category_pill(finding, k))
        .child(confirmation_badge(finding, k))
        .child(el().grow(1.0))
        .children(decision)
        .child(pos)
}

fn screenshots(app: &App, finding: &Finding, k: &Kit) -> El {
    let shown = finding.pictures.iter().map(|picture| {
        let label = text(picture.label.clone()).font(k.ty.small).color(k.c.text_faint);
        col().grow(1.0).min_w(0.0).gap(6.0).child(label).child(super::screens::preview(app, &Picture::File(picture.file.clone()), k))
    });
    let mut block = col().w_full().gap(8.0);
    if let Some(screen) = &finding.screen {
        block = block.child(label(screen, k).wrap_anywhere());
    }
    block.child(row().w_full().gap(12.0).items_start().children(shown))
}

fn code(app: &App, open: &OpenPr, index: usize, finding: &Finding, k: &Kit) -> El {
    let pointer = match finding.start_line {
        Some(start) if start < finding.line => format!("{}:{}-{}", finding.file, start, finding.line),
        _ => format!("{}:{}", finding.file, finding.line),
    };
    let path = text(pointer).font(k.ty.mono).color(k.c.text_muted).truncate_middle().grow(1.0).min_w(0.0);
    let block = col().w_full().radius(k.radius.md).border(1.0, k.c.border_muted).clip_rounded(k.radius.md);
    if open.snippet.files().is_empty() {
        let hint = if open.place(index).is_some() { "" } else { "This line is not part of the changes." };
        return block.padding(12.0).gap(4.0).child(path).child(text(hint).font(k.ty.small).color(k.c.text_faint));
    }
    let open_in_changes = open.place(index).map(|_| {
        pressable(k)
            .key("open-in-changes")
            .role("button")
            .label("See in changes")
            .h(26.0)
            .px(6.0)
            .child(icons::draw(&icons::FILE_DIFF, 14.0, k.c.text_muted))
            .child(text("See in changes").font(k.ty.small).color(k.c.text_muted))
            .child(key_cap("d", k))
            .on_press(|app: &mut App, tx: &mut Tx| app.run(Action::InChanges, tx))
    });
    let (first, last) = (finding.start_line.unwrap_or(finding.line), finding.line);
    let lines = DiffView::new(snippet_of, snippet_of_mut)
        .look(theme::diff(k))
        .key(format!("snippet-{index}"))
        .whole(true)
        .sticky_headers(false)
        .header_height(0.0)
        .file_header(|_: &App, _, _| el())
        .decorate_row(|_: &App, meta, line| if matches!(meta.kind, DiffRowKind::Gap(_) | DiffRowKind::FileHeader) { el() } else { line })
        .marked_line(move |_: &App, _, side, line| side == rune_kit::diff::Side::New && (first..=last).contains(&line))
        .build(app, k);
    let lines = if open.snippet.wrap() {
        lines
    } else {
        let columns = open.snippet.files().iter().map(snippet::longest_line).max().unwrap_or(0);
        col().key("wide-code").w_full().scroll_x().child(lines.min_w(columns as f32 * COLUMN + GUTTER))
    };
    block
        .child(row().w_full().h(36.0).pl(12.0).pr(6.0).gap(8.0).center_y().fill(k.c.layer_01).child(path).children(open_in_changes))
        .child(rule(k))
        .child(lines)
}

/// Verification verdicts and reviewer evidence, visible by default so confirmation is never hidden.
fn reasoning_card(app: &App, open: &OpenPr, index: usize, finding: &Finding, k: &Kit) -> El {
    let toggle_label = if open.why { "Hide" } else { "Show" };
    let toggle = pressable(k)
        .key("toggle-reasoning")
        .role("button")
        .label(if open.why { "Hide reasoning" } else { "Show reasoning" })
        .h(26.0)
        .px(6.0)
        .child(icons::draw(if open.why { &icons::EYE_OFF } else { &icons::EYE }, 14.0, k.c.text_faint))
        .child(text(toggle_label).font(k.ty.small).color(k.c.text_faint))
        .child(key_cap("v", k))
        .on_press(|app: &mut App, tx: &mut Tx| app.run(Action::Why, tx));

    let heading_style = TextStyle { size: 11.0, line_height: 14.0, tracking: 0.5, ..k.ty.small_medium };
    let header = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(text("VERIFICATION & REASONING").font(heading_style).color(k.c.text_faint))
        .child(el().grow(1.0))
        .child(toggle);

    let mut card = col().key(format!("reasoning-{index}")).w_full().padding(16.0).gap(12.0).radius(k.radius.md).fill(k.c.layer_01).border(1.0, k.c.border_muted).child(header);
    if !open.why {
        return card;
    }

    if !finding.verification.is_empty() {
        let mut votes = col().w_full().gap(10.0);
        for vote in &finding.verification {
            votes = votes.child(verification_row(vote, k));
        }
        card = card.child(votes);
    } else if finding.is_unchecked() {
        let check_btn = (!app.checking.contains(&open.key)).then(|| {
            Button::new("Check flag")
                .variant(ButtonVariant::Ghost)
                .on_press(|app: &mut App, tx: &mut Tx| app.run(Action::CheckFlags, tx))
                .build(k)
                .key("check-flag-inline")
        });
        card = card.child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(text("Not checked by an agent yet.").font(k.ty.ui).color(k.c.text_muted).grow(1.0))
                .children(check_btn),
        );
    } else {
        card = card.child(text("No automated verification recorded for this finding.").font(k.ty.small).color(k.c.text_faint));
    }

    if !finding.detail.is_empty() {
        if !finding.verification.is_empty() {
            card = card.child(rule(k));
        }
        card = card.child(col().w_full().gap(6.0).child(text("Evidence").font(k.ty.small_medium).color(k.c.text_muted)).child(markdown(finding.detail.clone()).key(format!("why-{index}")).build(k)));
    }
    card
}

fn verification_row(vote: &Verification, k: &Kit) -> El {
    let badge = match vote.verdict.as_str() {
        "confirmed" => status_pill(&icons::CIRCLE_CHECK, "Confirmed", k.c.success.bg, k.c.success.fg, k),
        "refuted" => status_pill(&icons::CIRCLE_X, "Refuted", k.c.danger.bg, k.c.danger.fg, k),
        "uncertain" => status_pill(&icons::HELP_CIRCLE, "Uncertain", k.c.warning.bg, k.c.warning.fg, k),
        other => status_pill(&icons::CIRCLE_DASHED, other, k.c.layer_02, k.c.text_muted, k),
    };
    let head = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(badge)
        .child(text(short_model(&vote.model)).font(k.ty.small).color(k.c.text_faint));
    let mut block = col().w_full().gap(4.0).child(head);
    if !vote.reason.trim().is_empty() {
        block = block.child(text(vote.reason.clone()).font(k.ty.ui).color(k.c.text_base).wrap_anywhere().selectable(true));
    }
    block
}

/// Final step after walking through the findings: review approved vs skipped, then post.
fn summary_page(open: &OpenPr, k: &Kit) -> El {
    let mut approved = Vec::new();
    let mut undecided = Vec::new();
    let mut skipped = Vec::new();
    let mut posted = Vec::new();
    for (at, &index) in open.order.iter().enumerate() {
        let step = at + 1;
        match open.findings.findings[index].decision {
            Some(Decision::Keep) => approved.push((step, index)),
            None => undecided.push((step, index)),
            Some(Decision::Skip) => skipped.push((step, index)),
            Some(Decision::Posted) => posted.push((step, index)),
        }
    }

    let heading = if let Some(status) = &open.submitted { status.as_str() } else if open.order.is_empty() { "No findings" } else if undecided.is_empty() && !approved.is_empty() { "Ready to post" } else { "Review summary" };
    let subtitle = format!("{} kept · {} skipped{}", approved.len(), skipped.len(), if undecided.is_empty() { String::new() } else { format!(" · {} left", undecided.len()) });
    let mut page = col()
        .key("review-summary")
        .w_full()
        .gap(20.0)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(text(heading.to_owned()).font(title_style(k)).color(k.c.text_base))
                .child(text(subtitle).font(k.ty.ui).color(k.c.text_muted)),
        )
        .child(review_context(open, k));
    if !open.findings.tldr.is_empty() {
        page = page.child(markdown(open.findings.tldr.clone()).build(k));
    }

    if !approved.is_empty() {
        page = page.child(summary_group("Kept for posting", &approved, open, k));
    }
    if !undecided.is_empty() {
        page = page.child(summary_group("Still undecided", &undecided, open, k));
    }
    if !skipped.is_empty() {
        page = page.child(summary_group("Skipped", &skipped, open, k));
    }
    if !posted.is_empty() {
        page = page.child(summary_group("Already posted", &posted, open, k));
    }
    page
}

fn summary_group(title: &'static str, rows: &[(usize, usize)], open: &OpenPr, k: &Kit) -> El {
    let heading_style = TextStyle { size: 11.0, line_height: 14.0, tracking: 0.5, ..k.ty.small_medium };
    let mut group = col()
        .w_full()
        .gap(6.0)
        .child(text(format!("{} ({})", title.to_uppercase(), rows.len())).font(heading_style).color(k.c.text_faint));
    let mut list = col().w_full().radius(k.radius.md).border(1.0, k.c.border_muted).clip_rounded(k.radius.md);
    for (i, &(step, index)) in rows.iter().enumerate() {
        if i > 0 {
            list = list.child(rule(k));
        }
        let finding = &open.findings.findings[index];
        let muted = matches!(finding.decision, Some(Decision::Skip | Decision::Posted));
        let toggle = match finding.decision {
            Some(Decision::Keep) => Some(("Skip", Decision::Skip)),
            Some(Decision::Skip) | None => Some(("Keep", Decision::Keep)),
            Some(Decision::Posted) => None,
        };
        let toggle_btn = toggle.filter(|_| open.submitted.is_none()).map(|(lbl, dec)| {
            pressable(k)
                .key(format!("summary-toggle-{step}"))
                .role("button")
                .label(format!("{lbl} finding {step}"))
                .h(26.0)
                .px(8.0)
                .child(text(lbl).font(k.ty.small).color(k.c.text_muted))
                .on_press(move |app: &mut App| app.decide_at(index, dec))
        });
        let item = row()
            .key(format!("summary-row-{step}"))
            .role("button")
            .label(format!("Finding {step}: {}", finding.title))
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(10.0)
            .center_y()
            .hover_fill(k.c.hover)
            .child(severity_badge(finding, k))
            .child(icons::draw(icons::category(&finding.category), 15.0, if muted { k.c.text_faint } else { k.c.text_muted }))
            .child(text(finding.title.clone()).font(k.ty.ui).color(if muted { k.c.text_faint } else { k.c.text_base }).truncate().grow(1.0).min_w(0.0))
            .children(toggle_btn)
            .on_press(move |app: &mut App| app.read(step));
        list = list.child(item);
    }
    group = group.child(list);
    group
}

/// `DiffView` borrows its state from the app, and is only built while a PR is open.
fn snippet_of(app: &App) -> &DiffState {
    &app.pr.as_ref().expect("a finding needs an open PR").snippet
}

fn snippet_of_mut(app: &mut App) -> &mut DiffState {
    &mut app.pr.as_mut().expect("a finding needs an open PR").snippet
}

fn review_context(open: &OpenPr, k: &Kit) -> El {
    let mut details = col().w_full().gap(6.0);
    let previous = &open.findings.since_last_review;
    if !previous.is_empty() {
        let new = open.findings.findings.iter().filter(|f| f.flag.is_none() && !open.findings.reopened(f)).count();
        let fixed = previous.iter().filter(|old| old.status == "fixed").count();
        let pending = previous.iter().filter(|old| old.status == "open").count();
        details = details.child(text(format!("Since your review · {fixed} fixed · {pending} still open · {new} new")).font(k.ty.ui_medium).color(k.c.text_base));
        for old in previous.iter().filter(|old| old.status == "open" || open.show_previous) {
            details = details.child(label(&format!("{} · {}  {}", old.status, old.finding, old.note), k).wrap());
        }
        if previous.len() > pending {
            details = details.child(pressable(k).child(label(if open.show_previous { "Hide resolved" } else { "Show previous findings" }, k))
                .on_press(|app: &mut App, tx: &mut Tx| app.run(Action::PreviousReview, tx)));
        }
    }
    for gap in &open.findings.coverage_gaps {
        details = details.child(label(&format!("Not covered · {gap}"), k).wrap());
    }
    details
}
