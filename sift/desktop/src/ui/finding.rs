//! One finding: what it says, the code it is about, and why it is one.
use rune::{Color, Curve, Easing, El, Icon, Transition, Tx, col, el, row, text};
use rune_kit::diff::{DiffRowKind, DiffState, DiffView, Side};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, Kit};

use super::{composer, heading, icons, key_cap, label, markdown, pressable, rule, screens, theme, title_style};
use crate::app::{App, OpenPr, Target};
use crate::app::keys::{Action, key_of};
use crate::store::{Confirmation, Decision, Finding, Verification};
use crate::visual::Picture;
use crate::words::capitalized;
use crate::{models, snippet};

/// At least what a column of code and the line numbers beside it take.
const COLUMN: f32 = 8.0;
const GUTTER: f32 = 96.0;

pub fn view(app: &App, open: &OpenPr, index: usize, k: &Kit) -> El {
    let finding = &open.findings().findings[index];
    let mut body = col()
        .gap(20.0)
        .child(col().w_full().gap(10.0).child(finding_badges(open, finding, k)).child(text(finding.headline()).font(title_style(k)).color(k.c.text_base).wrap_anywhere().selectable(true)));

    match open.draft.as_ref().filter(|draft| draft.target == Target::Comment(index)) {
        Some(draft) => body = body.child(composer(app, draft, k)),
        None if !finding.comment.trim().is_empty() && finding.comment.trim_end_matches('.') != finding.headline() => {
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
    body.child(reasoning_card(app, open, index, finding, k))
}

pub fn severity_badge(finding: &Finding, k: &Kit) -> El {
    let variant = match finding {
        _ if finding.is_urgent() => BadgeVariant::Danger,
        _ if finding.is_minor() => BadgeVariant::Neutral,
        _ => BadgeVariant::Warning,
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
        col().grow(1.0).min_w(0.0).gap(6.0).child(label).child(screens::preview(app, &Picture::File(picture.file.clone()), k))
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
            .children(key_of(app, Action::InChanges).map(|key| key_cap(key, k)))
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
        .marked_line(move |_: &App, _, side, line| side == Side::New && (first..=last).contains(&line))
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
        .children(key_of(app, Action::Why).map(|key| key_cap(key, k)))
        .on_press(|app: &mut App, tx: &mut Tx| app.run(Action::Why, tx));

    let header = row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(heading("Verification & reasoning", k))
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
        let check_btn = app.can_check_flags(open).then(|| {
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
        .child(text(models::short(&vote.model)).font(k.ty.small).color(k.c.text_faint));
    let mut block = col().w_full().gap(4.0).child(head);
    if !vote.reason.trim().is_empty() {
        block = block.child(text(vote.reason.clone()).font(k.ty.ui).color(k.c.text_base).wrap_anywhere().selectable(true));
    }
    block
}

/// `DiffView` borrows its state from the app, and is only built while a PR is open.
fn snippet_of(app: &App) -> &DiffState {
    &app.pr.as_ref().expect("a finding needs an open PR").snippet
}

fn snippet_of_mut(app: &mut App) -> &mut DiffState {
    &mut app.pr.as_mut().expect("a finding needs an open PR").snippet
}
