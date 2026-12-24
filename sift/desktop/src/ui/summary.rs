//! The last step of a review: what you kept and skipped, and what is left.
use rune::{El, col, row, text};
use rune_kit::Kit;

use super::finding::severity_badge;
use super::standing::{context, screens_line};
use super::{act_here, heading, icons, label, markdown, pressable, rule, title_style};
use crate::app::{App, OpenPr};
use crate::app::choices::Choice;
use crate::app::keys::Action;
use crate::store::Decision;

pub fn view(app: &App, open: &OpenPr, k: &Kit) -> El {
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

    let state = if let Some(status) = &open.submitted { status.as_str() } else if open.has_more() { "Review summary" } else if !approved.is_empty() { "Ready to post" } else if open.review.is_some() && open.order.is_empty() { "No findings" } else { "Review summary" };
    let subtitle = format!("{} kept · {} skipped{}", approved.len(), skipped.len(), if undecided.is_empty() { String::new() } else { format!(" · {} left", undecided.len()) });
    let mut page = col()
        .key("review-summary")
        .w_full()
        .gap(20.0)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(text(state.to_owned()).font(title_style(k)).color(k.c.text_base))
                .child(text(subtitle).font(k.ty.ui).color(k.c.text_muted)),
        )
        .child(context(open, k))
        .children(screens_summary(app, open, k));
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

fn screens_summary(app: &App, open: &OpenPr, k: &Kit) -> Option<El> {
    let line = screens_line(app, open, k)?;
    let capture = act_here(app, Action::VisualReview, &Choice::Capture.label(app), k).filter(|_| app.screens(open).are_needed());
    let answer = act_here(app, Action::Answer, "Answer", k);
    let left = open.shots().iter().enumerate().filter(|(_, shot)| shot.needs_a_look(&open.looked)).map(|(i, shot)| {
        pressable(k)
            .key(format!("summary-shot-{i}"))
            .role("button")
            .label(shot.name())
            .w_full()
            .child(text(shot.name()).font(k.ty.ui).color(k.c.text_base).truncate().grow(1.0).min_w(0.0))
            .child(label(shot.verdict.label(), k))
            .on_press(move |app: &mut App| app.show_shot(i))
    });
    let actions = row().ml(-8.0).children(capture).children(answer);
    Some(col().key("summary-screens").w_full().padding(16.0).gap(8.0).radius(k.radius.md).border(1.0, k.c.border_muted).child(line).child(col().ml(-8.0).mr(-8.0).children(left)).child(actions))
}

fn summary_group(title: &'static str, rows: &[(usize, usize)], open: &OpenPr, k: &Kit) -> El {
    let title = heading(&format!("{title} ({})", rows.len()), k);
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
        let toggle_btn = toggle.filter(|_| open.can_decide(index)).map(|(lbl, dec)| {
            pressable(k)
                .key(format!("summary-toggle-{step}"))
                .role("button")
                .label(format!("{lbl} finding {step}"))
                .h(26.0)
                .px(8.0)
                .child(text(lbl).font(k.ty.small).color(k.c.text_muted))
                .on_press(move |app: &mut App| { app.decide_at(index, Some(dec)); })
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
    col().w_full().gap(6.0).child(title).child(list)
}
