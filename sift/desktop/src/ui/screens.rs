use rune::{Align, Color, Cursor, El, ScrollSpec, Spring, Transition, Tx, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, Kit, SegmentedControl, Spinner};

use super::{WRONG, act_here, composer, label, markdown, panes, scroller};
use crate::app::{App, Compare, OpenPr, Target};
use crate::keys::Action;
use crate::visual::{Picture, Shot, Source, Verdict};
use crate::visual_run::{Log, Status};

/// Screenshots are taken at twice their size on screen.
const SCALE: f32 = 2.0;
/// Wider screens stack, so their text stays readable.
const STACK_ABOVE: f32 = 640.0;
/// A preview shows no more than this of a tall picture.
const TALLEST: f32 = 480.0;

pub fn view(app: &App, open: &OpenPr, k: &Kit) -> El {
    let Some(shot) = open.shots().get(open.shot) else {
        return match going_on(app, open, k) {
            Some(status) => scroller("visual-status", k, col().w_full().items_center().px(20.0).py(40.0).child(status)),
            None => no_run(open, k),
        };
    };
    let mut stage_pane = col().key("stage-pane").child(bar(app, shot, k));
    stage_pane = stage_pane.children(going_on(app, open, k).map(|status| col().w_full().px(20.0).pb(12.0).child(status)));
    if let Some(draft) = open.draft.as_ref().filter(|draft| draft.target == Target::Shot(open.shot)) {
        stage_pane = stage_pane.child(col().w_full().max_w(760.0).px(20.0).pb(12.0).child(composer(draft, "Flag this screen", WRONG, "Flag", k)));
    }
    stage_pane = stage_pane.child(scroller(&format!("stage-{}", open.shot), k, stage(app, shot, k)));
    panes("shots", shots(app, open, k), stage_pane, k)
}

/// What the visual review is doing, or what it asks.
fn going_on(app: &App, open: &OpenPr, k: &Kit) -> Option<El> {
    let block = col().key("going-on").w_full().max_w(760.0).gap(8.0);
    match app.store.visual.get(&open.key)? {
        Status::Done => None,
        Status::Running(log) => {
            let title = text("Running visual review").font(k.ty.body_medium).color(k.c.text_base);
            let cancelling = app.cancelling.contains(&open.key);
            let cancel = Button::new(if cancelling { "Cancelling…" } else { "Cancel" }).variant(ButtonVariant::Ghost).disabled(cancelling).on_press(App::cancel_visual_review).build(k).key("cancel-visual");
            let title = row().w_full().gap(10.0).center_y().child(Spinner::new().size(14.0).build(k)).child(title.grow(1.0)).child(cancel);
            Some(block.child(title).child(label("It keeps going if you leave or close the window.", k)).child(output(log, k)))
        }
        Status::Waiting(said) => {
            let title = text("The visual review needs you").font(k.ty.body_medium).color(k.c.text_base);
            // A long question scrolls, so the reply stays in reach.
            let question = col().w_full().max_h(280.0).scroll(ScrollSpec::default()).child(markdown(said.clone()).build(k)).key("question");
            let reply = match open.draft.as_ref().filter(|draft| draft.target == Target::Answer) {
                Some(draft) => composer(draft, "Reply to the visual review", "Answer, or say how to go on", "Send", k),
                None => row().ml(-8.0).flex_wrap().gap(4.0).children(act_here(app, Action::Answer, "Reply", k)).children(act_here(app, Action::VisualReview, "Start over", k)),
            };
            Some(block.child(title).child(question).child(reply))
        }
    }
}

const LOG_LINE: f32 = 22.0;

/// The latest output. A new line slides in from below and pushes the others up, where they fade.
fn output(log: &Log, k: &Kit) -> El {
    let slide = Spring::new(0.4, 0.0);
    let height = LOG_LINE * Log::KEPT as f32;
    let lines = log.lines.iter().enumerate().map(|(i, (number, line))| {
        let age = log.lines.len() - 1 - i;
        text(line.clone())
            .key(format!("log-{number}"))
            .font(k.ty.mono)
            .color(k.c.text_base)
            .w_full()
            .h(LOG_LINE)
            .truncate()
            .opacity((1.0 - age as f32 * 0.17).max(0.15))
            .opacity_motion(slide)
            .transition(Transition::asymmetric(Transition::offset(0.0, LOG_LINE), Transition::offset(0.0, -LOG_LINE)).combined(Transition::opacity()))
            .transition_motion(slide, slide)
    });
    col().key("visual-log").w_full().h(height).justify_end().items_start().clip_fade(0.0, LOG_LINE, 0.0, 0.0).motion(slide).children(lines)
}

fn run_button(label: &str, variant: ButtonVariant, k: &Kit) -> El {
    Button::new(label).variant(variant).on_press(App::start_visual_review).build(k).key("run-visual")
}

fn no_run(open: &OpenPr, k: &Kit) -> El {
    let (hint, can_run) = if open.can_run_visual {
        ("Run the repository's visual-review skill to capture every changed screen before and after, with its loading, empty and error states.", true)
    } else {
        ("This repository has no visual-review skill.", false)
    };
    let mut page = col()
        .key("no-run")
        .w_full()
        .h_full()
        .center()
        .gap(8.0)
        .child(text("No screenshots for this PR").font(k.ty.body_medium).color(k.c.text_base))
        .child(text(hint).font(k.ty.ui).color(k.c.text_muted).wrap().max_w(420.0).align(Align::Center));
    if can_run {
        page = page.child(el().h(6.0)).child(run_button("Run visual review", ButtonVariant::Contrast, k));
    }
    page
}

fn color(verdict: Verdict, k: &Kit) -> Color {
    match verdict {
        Verdict::NotHandled => k.c.danger.icon,
        Verdict::NeedsWork => k.c.warning.icon,
        Verdict::Changed | Verdict::New => k.c.info.icon,
        Verdict::Shown => k.c.success.icon,
        Verdict::Unchanged | Verdict::NotApplicable | Verdict::Unstated => k.c.icon_faint,
    }
}

fn shots(app: &App, open: &OpenPr, k: &Kit) -> El {
    let run = open.visual.as_ref();
    let source = match run.map(|run| &run.source) {
        Some(Source::LocalRun) => "From a run on this machine",
        _ => "From the PR description",
    };
    let attention = open.shots().iter().filter(|shot| shot.verdict.needs_attention()).count();
    let unstated = open.shots().iter().any(|shot| shot.verdict == Verdict::Unstated);
    let summary = match attention {
        0 if unstated => "Read the verdicts in the images".to_owned(),
        0 => "No state needs attention".to_owned(),
        1 => "1 state needs attention".to_owned(),
        n => format!("{n} states need attention"),
    };
    let intro = col()
        .w_full()
        .px(8.0)
        .pt(4.0)
        .pb(8.0)
        .gap(3.0)
        .child(text(summary).font(k.ty.ui_medium).color(k.c.text_base))
        .child(text(source).font(k.ty.small).color(k.c.text_faint));
    let mut list = col().w_full().gap(2.0).child(intro.key("intro"));
    let mut screen = "";
    for (i, shot) in open.shots().iter().enumerate() {
        if shot.screen != screen {
            screen = &shot.screen;
            list = list.child(text(screen.to_owned()).key(format!("screen-{i}")).font(k.ty.small_medium).color(k.c.text_muted).wrap().px(8.0).pt(12.0).pb(4.0));
        }
        list = list.child(shot_row(open, i, shot, k));
    }
    list.children(act_here(app, Action::VisualReview, "Run visual review again", k).map(|again| row().pt(12.0).child(again)))
}

fn shot_row(open: &OpenPr, i: usize, shot: &Shot, k: &Kit) -> El {
    let chosen = open.shot == i;
    let line = row()
        .key(format!("shot-{i}"))
        .role("button")
        .label(format!("{}: {}", shot.state, shot.verdict.label()))
        .w_full()
        .px(8.0)
        .py(7.0)
        .gap(9.0)
        .radius(k.radius.md)
        .items_start()
        .child(row().h(18.0).center_y().child(dot(color(shot.verdict, k))))
        .child(text(shot.state.clone()).font(if chosen { k.ty.ui_medium } else { k.ty.ui }).color(k.c.text_base).wrap_anywhere().grow(1.0).min_w(0.0))
        .child(text(shot.num.clone()).font(k.ty.small).color(k.c.text_faint))
        .on_press(move |app: &mut App| {
            if let Some(open) = &mut app.pr {
                open.shot = i;
            }
        });
    if chosen { line.fill(k.c.pressed) } else { line.hover_fill(k.c.hover) }
}

fn bar(app: &App, shot: &Shot, k: &Kit) -> El {
    let variant = match shot.verdict {
        Verdict::NotHandled => BadgeVariant::Danger,
        Verdict::NeedsWork => BadgeVariant::Warning,
        Verdict::Shown => BadgeVariant::Success,
        Verdict::Changed | Verdict::New => BadgeVariant::Accent,
        Verdict::Unchanged | Verdict::NotApplicable | Verdict::Unstated => BadgeVariant::Neutral,
    };
    let mut bar = row()
        .key("stage-bar")
        .w_full()
        .h(44.0)
        .px(20.0)
        .gap(10.0)
        .center_y()
        .child(text(shot.state.clone()).font(k.ty.ui_medium).color(k.c.text_base).truncate().min_w(0.0))
        .child(Badge::new(shot.verdict.label()).variant(variant).build(k))
        .child(el().grow(1.0));
    if shot.before.is_some() && shot.after.is_some() {
        let modes = SegmentedControl::new(&["Slider", "Both"], Some(app.compare as usize))
            .key("compare")
            .label("Compare")
            .fit()
            .on_pick(|app: &mut App, i, _: &mut Tx| app.compare = if i == 0 { Compare::Slider } else { Compare::Both });
        bar = bar.child(modes.build(k));
    }
    bar
}

fn stage(app: &App, shot: &Shot, k: &Kit) -> El {
    let mut page = col().w_full().px(20.0).pb(24.0).gap(16.0);
    if !shot.notes.is_empty() {
        page = page.child(col().key("notes").w_full().max_w(760.0).child(markdown(shot.notes.join("\n\n")).build(k)));
    }
    match (&shot.before, &shot.after) {
        (Some(before), Some(after)) if app.compare == Compare::Slider => page.child(slider(app, before, after, k)),
        (Some(before), Some(after)) => {
            let wide = [before, after].into_iter().filter_map(|picture| natural(app, picture)).any(|[w, _]| w > STACK_ABOVE);
            let pair = if wide { col() } else { row().items_start() };
            page.child(pair.key("pair").w_full().gap(16.0).child(labelled("Before", app, before, wide, k)).child(labelled("After", app, after, wide, k)))
        }
        (None, Some(only)) | (Some(only), None) => page.child(framed(app, only, k)),
        (None, None) => page.child(text("No screenshot").font(k.ty.ui).color(k.c.text_muted)),
    }
}

fn natural(app: &App, picture: &Picture) -> Option<[f32; 2]> {
    app.picture(picture)?.size().map(|[w, h]| [w as f32 / SCALE, h as f32 / SCALE])
}

fn labelled(label: &str, app: &App, picture: &Picture, wide: bool, k: &Kit) -> El {
    let cell = col().gap(6.0).child(text(label.to_owned()).font(k.ty.small_medium).color(k.c.text_muted)).child(framed(app, picture, k));
    if wide { cell.w_full() } else { cell.grow(1.0).min_w(0.0) }
}

/// A picture at its natural size, or smaller to fit.
pub fn framed(app: &App, picture: &Picture, k: &Kit) -> El {
    let (Some(image), Some([width, _])) = (app.picture(picture), natural(app, picture)) else { return waiting(app, &[picture], k) };
    el().w_full().max_w(width).radius(k.radius.md).pixels(image.pixels()).border(1.0, k.c.border_muted)
}

/// The top of a picture. A press opens the whole one.
pub fn preview(app: &App, picture: &Picture, k: &Kit) -> El {
    let framed = framed(app, picture, k);
    let (Some([width, height]), Picture::File(file)) = (natural(app, picture), picture) else { return framed };
    let file = file.clone();
    let shown = col()
        .key(format!("preview-{}", file.display()))
        .role("button")
        .label("Open the whole picture")
        .w_full()
        .max_w(width)
        .cursor(Cursor::Pointer)
        .child(col().w_full().max_h(TALLEST).clip_rounded(k.radius.md).child(framed))
        .on_press(move |_: &mut App, tx: &mut Tx| {
            let _ = tx.open_path(&file);
        });
    if height > TALLEST { shown.gap(6.0).child(label("Press to see all of it", k)) } else { shown }
}

/// Stands in for pictures that are on their way, or did not make it.
fn waiting(app: &App, pictures: &[&Picture], k: &Kit) -> El {
    let lost = pictures.iter().any(|picture| app.is_lost(picture));
    let state = if lost { label("The picture did not load", k) } else { Spinner::new().size(18.0).build(k) };
    col().w_full().h(if lost { 96.0 } else { 220.0 }).center().radius(k.radius.md).fill(k.c.layer_01).child(state)
}

/// The screen after the change, with the one before it revealed from the left.
fn slider(app: &App, before: &Picture, after: &Picture, k: &Kit) -> El {
    let (Some(old), Some(new)) = (app.picture(before), app.picture(after)) else { return waiting(app, &[before, after], k) };
    let (Some([old_w, old_h]), Some([new_w, new_h])) = (natural(app, before), natural(app, after)) else { return waiting(app, &[before, after], k) };
    let natural = old_w.max(new_w);
    let width = if app.stage_width > 0.0 { app.stage_width } else { natural };
    // Both keep one scale, so a screen that grew does not shift under the handle.
    let scale = width / natural;
    let height = old_h.max(new_h) * scale;
    let at = (width * app.split).round();
    let revealed = el()
        .absolute(0.0, 0.0)
        .w(at)
        .h(height)
        .clip_rounded(0.0)
        .fill(k.c.layer_01)
        .child(el().absolute(0.0, 0.0).w(old_w * scale).h(old_h * scale).pixels(old.pixels()));
    let handle = el().absolute(at - 1.0, 0.0).w(2.0).h(height).fill(k.c.border_focus);
    let grip = el().absolute(at - 12.0, height.min(480.0) / 2.0 - 12.0).size(24.0, 24.0).radius(12.0).fill(k.c.border_focus);
    let tag = |label: &str| text(label.to_owned()).font(k.ty.small_medium).color(k.c.text_muted);
    let frame = el()
        .key("slider")
        .role("slider")
        .label("Before and after")
        .w_full()
        .max_w(natural)
        .h(height)
        .radius(k.radius.md)
        .clip_rounded(k.radius.md)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .cursor(Cursor::ResizeEw)
        .on_layout(|app: &mut App, [_, _, width, _]| app.stage_width = width)
        .on_drag(|app: &mut App, drag, tx: &mut Tx| {
            tx.instant();
            app.split = (drag.x / drag.w.max(1.0)).clamp(0.0, 1.0);
        })
        .child(el().absolute(0.0, 0.0).w(new_w * scale).h(new_h * scale).pixels(new.pixels()))
        .child(revealed)
        .child(handle)
        .child(grip);
    col()
        .key("compare-stage")
        .w_full()
        .gap(6.0)
        .child(row().w_full().max_w(natural).justify_between().child(tag("Before")).child(tag("After")))
        .child(frame)
}

fn dot(color: Color) -> El {
    el().size(7.0, 7.0).radius(3.5).fill(color)
}
