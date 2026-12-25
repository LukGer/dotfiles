//! The frame around each step of a review: its header, its progress and the floating pill.
use rune::{Color, El, Icon, Transition, Tx, col, el, row, text};
use rune_kit::Kit;

use super::{icons, key_cap, key_cap_in, pressable, rule, scroller};
use crate::app::{App, OpenPr, Step, Tab, Target};
use crate::app::keys::{Action, key_of, post_label, way_back};
use crate::store::Decision;
use crate::words::counted;

const CONTENT_MAX: f32 = 760.0;
/// Space kept under the finding content so the floating pill never hides the last lines.
const PILL_CLEARANCE: f32 = 96.0;
/// Rounds the ends of anything.
const PILL: f32 = 999.0;

pub fn frame(app: &App, open: &OpenPr, content: El, k: &Kit) -> El {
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
        stage = stage.child(pill_toolbar(app, open, k));
    }
    col().key("findings").w_full().h_full().min_h(0.0).child(header(app, open, k)).child(rule(k)).child(stage)
}

pub fn header(app: &App, open: &OpenPr, k: &Kit) -> El {
    let out = way_back(app);
    let back = pressable(k)
        .key("back-to-overview")
        .role("button")
        .label(format!("Back to {}", out.to_lowercase()))
        .child(icons::draw(&icons::ARROW_LEFT, 15.0, k.c.text_muted))
        .child(text(out).font(k.ty.ui).color(k.c.text_base))
        .children(key_of(app, Action::Back).map(|key| key_cap(key, k)))
        .on_press(|app: &mut App, tx: &mut Tx| {
            tx.instant();
            app.back();
        });

    let tally = open.findings().tally();
    let skipped = open.findings().findings.iter().filter(|f| f.decision == Some(Decision::Skip)).count();
    let mut parts = Vec::new();
    if tally.kept > 0 {
        parts.push(format!("{} kept", tally.kept));
    }
    if skipped > 0 {
        parts.push(format!("{skipped} skipped"));
    }
    if tally.undecided > 0 {
        parts.push(format!("{} left", counted(tally.undecided, "finding")));
    }
    if open.unlooked() > 0 {
        parts.push(format!("{} left", counted(open.unlooked(), "screen")));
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
        .child(progress_strip(app, open, k))
        .child(right)
}

fn progress_strip(app: &App, open: &OpenPr, k: &Kit) -> El {
    let total = open.order.len();
    let on_findings = app.tab == Tab::Findings;
    let spring = k.motion.control;
    if total > 24 {
        let done = total.saturating_sub(open.findings().tally().undecided);
        let pct = (done as f32 / total as f32).clamp(0.0, 1.0);
        let fill = el().key("progress-bar-fill").w(160.0 * pct).h(5.0).radius(PILL).fill(k.c.text_base).frame_motion(spring);
        let track = el().w(160.0).h(5.0).radius(PILL).fill(k.c.layer_02).child(fill);
        return row().gap(8.0).center_y().child(track).child(text(format!("{done}/{total}")).font(k.ty.small.features("'tnum' 1")).color(k.c.text_faint));
    }

    let active_bg = || {
        el()
            .key("active-pip-bg")
            .matched("review-progress-active")
            .matched_in_place()
            .matched_motion(spring)
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .radius(PILL)
            .fill(k.c.text_base.alpha(0.1))
    };

    let mut pips = row()
        .key("progress-strip")
        .h(28.0)
        .px(4.0)
        .gap(2.0)
        .center_y()
        .radius(PILL)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .motion(spring);

    for (at, &index) in open.order.iter().enumerate() {
        let step = at + 1;
        let finding = &open.findings().findings[index];
        let is_current = on_findings && open.cursor == step;
        let dot_w = if is_current { 18.0 } else { 7.0 };
        let base_dot = el().key(format!("pip-dot-{step}")).size(dot_w, 7.0).radius(PILL).frame_motion(spring).motion(spring);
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
            .label(format!("Finding {step}: {}", finding.headline()))
            .h(20.0)
            .px(5.0)
            .center()
            .radius(PILL)
            .hover_fill(k.c.hover)
            .children(is_current.then(active_bg))
            .child(dot)
            .on_press(move |app: &mut App| app.read(step));
        pips = pips.child(pip);
    }

    let line = || el().size(1.0, 12.0).mx(2.0).fill(k.c.border_muted);
    let shots = open.shots().len();
    if shots > 0 {
        let is_current = app.tab == Tab::Screens;
        let (all, left) = (open.to_look(), open.unlooked());
        let done = all - left;
        let screens = row()
            .key("pip-screens")
            .role("button")
            .label(format!("Screens, {done} of {all} looked at"))
            .h(20.0)
            .px(7.0)
            .center()
            .radius(PILL)
            .hover_fill(k.c.hover)
            .children(is_current.then(active_bg))
            .child(text(if all > 0 { format!("Screens {done}/{all}") } else { "Screens".into() }).font(k.ty.small_medium.features("'tnum' 1")).color(if is_current { k.c.text_base } else { k.c.text_faint }))
            .on_press(App::show_screens);
        pips = pips.children((total > 0).then(line)).child(screens);
    }

    let summary_step = total + 1;
    let is_summary = on_findings && open.is_summary();
    let summary_pip = row()
        .key("pip-summary")
        .role("button")
        .label("Review summary")
        .h(20.0)
        .px(7.0)
        .center()
        .radius(PILL)
        .hover_fill(k.c.hover)
        .children(is_summary.then(active_bg))
        .child(text("Summary").font(k.ty.small_medium).color(if is_summary { k.c.text_base } else { k.c.text_faint }))
        .on_press(move |app: &mut App| app.read(summary_step));
    pips.children((total + shots > 0).then(line)).child(summary_pip)
}

fn pill_toolbar(app: &App, open: &OpenPr, k: &Kit) -> El {
    let spring = k.motion.control;
    let prev = pill_icon_button("pill-prev", &icons::ARROW_LEFT, "Previous finding", open.can_step(app.tab, Step::Previous), Action::Previous, k);
    let next = pill_icon_button("pill-next", &icons::ARROW_RIGHT, "Next finding", open.can_step(app.tab, Step::Next), Action::Next, k);
    let counter_text = if open.is_summary() { "Summary".to_owned() } else { format!("{} / {}", open.cursor, open.order.len()) };
    let counter = text(counter_text).font(k.ty.small_medium.features("'tnum' 1")).color(k.c.text_muted).px(6.0);

    let mut bar = row()
        .key("finding-pill")
        .h(46.0)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .radius(PILL)
        .fill(if k.dark { k.c.layer_02 } else { k.c.bg_base })
        .border(1.0, if k.dark { k.c.border_strong } else { k.c.border_base })
        .motion(spring)
        .frame_motion(spring)
        .no_window_drag()
        .child(prev)
        .child(counter)
        .child(next);

    if let Some(index) = open.current().filter(|&index| open.can_decide(index)) {
        let decision = open.findings().findings[index].decision;
        bar = bar.child(pill_divider(k));
        let approved = decision == Some(Decision::Keep);
        let skipped = decision == Some(Decision::Skip);
        let approve_btn = pill_action(
            app,
            "pill-approve",
            &icons::CHECK,
            if approved { "Kept" } else { "Keep" },
            approved,
            Action::Decide(Decision::Keep),
            k,
        );
        let skip_btn = pill_action(app, "pill-skip", &icons::X, if skipped { "Skipped" } else { "Skip" }, skipped, Action::Decide(Decision::Skip), k);
        let rewrite_btn = pill_action(app, "pill-rewrite", &icons::PENCIL, "Rewrite", false, Action::Edit, k);
        bar = bar.child(approve_btn).child(skip_btn).child(rewrite_btn);
    }

    let kept = open.picks().len();
    let more = open.has_more();
    let docked = |bar: El| row().key("pill-dock").pin(Some(0.0), None, Some(0.0), Some(20.0)).justify_center().child(k.elevate(bar, &k.elevation.floating));
    if !open.can_post() { return docked(bar); }
    let resume = more && open.is_summary();
    let action = if resume { Action::Open } else { Action::Post };
    let post_label = if resume {
        "Continue review".into()
    } else if kept == 0 && more {
        "Submit early…".into()
    } else {
        post_label(app, open).into_owned()
    };
    let primary = kept > 0 || !more || open.is_summary();
    let post_btn = row()
        .key("pill-post")
        .role("button")
        .label(post_label.clone())
        .h(34.0)
        .pl(13.0)
        .pr(7.0)
        .gap(6.0)
        .center_y()
        .radius(PILL)
        .motion(spring)
        .frame_motion(spring)
        .press_scale(0.97)
        .child(text(post_label).font(k.ty.ui_medium).color(if primary { k.c.text_contrast } else { k.c.text_muted }))
        .children(key_of(app, action).map(|key| key_cap_in(key, primary, PILL, k)))
        .on_press(move |app: &mut App, tx: &mut Tx| {
            tx.instant();
            app.run(action, tx);
        });
    let post_btn = if primary { post_btn.fill(k.c.bg_contrast) } else { post_btn.hover_fill(k.c.hover) };

    bar = bar.child(pill_divider(k)).child(post_btn);
    docked(bar)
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
        .radius(PILL)
        .fill(k.c.text_base.alpha(if enabled { 0.06 } else { 0.0 }))
        .motion(k.motion.control)
        .child(icons::draw(glyph, 16.0, color));
    if enabled {
        btn.hover_fill(k.c.hover).press_scale(0.95).on_press(move |app: &mut App, tx: &mut Tx| app.run(action, tx))
    } else {
        btn
    }
}

fn pill_action(app: &App, key: &'static str, glyph: &'static Icon, text_label: &'static str, active: bool, action: Action, k: &Kit) -> El {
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
        .radius(PILL)
        .fill(fill)
        .hover_fill(if active { fill } else { k.c.hover })
        .motion(spring)
        .frame_motion(spring)
        .press_scale(0.97)
        .child(icons::draw(glyph, 15.0, icon_color))
        .child(text(text_label).font(if active { k.ty.ui_medium } else { k.ty.ui }).color(fg))
        .children(key_of(app, action).map(|key| key_cap_in(key, false, PILL, k)))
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
