//! Where a review stands, as the overview and the summary both show it.
use rune::{El, Tx, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Kit, Spinner};

use super::{label, pressable};
use crate::app::{App, OpenPr, Screens};
use crate::app::keys::Action;
use crate::words::counted;

pub fn screens_line(app: &App, open: &OpenPr, k: &Kit) -> Option<El> {
    let shots = open.shots();
    let captured = counted(shots.len(), "screen");
    let attention = shots.iter().filter(|shot| shot.verdict.needs_attention()).count();
    let needs_work = (attention > 0).then(|| format!("{attention} may need work"));
    let badge = |label: String, variant| Some(Badge::new(label).variant(variant).build(k));
    let (state, note, badge) = match app.screens(open) {
        Screens::NotNeeded => return None,
        Screens::Missing => ("Screens not captured".into(), Some("This PR changes the UI".into()), None),
        Screens::Capturing => ("Capturing screens".into(), app.capture_step(&open.key), Some(Spinner::new().size(14.0).build(k))),
        Screens::Asking => ("Screens".into(), None, badge("Needs your answer".into(), BadgeVariant::Warning)),
        Screens::Captured { outdated: true, .. } => (captured, Some("Of an earlier commit".into()), badge("Outdated".into(), BadgeVariant::Warning)),
        Screens::Captured { left: 0, .. } => (captured, needs_work, badge("All looked at".into(), BadgeVariant::Neutral)),
        Screens::Captured { left, .. } => (captured, needs_work, badge(format!("{left} to look at"), BadgeVariant::Accent)),
    };
    let line = row().key("screens-line").w_full().gap(10.0).center_y().child(text(state).font(k.ty.ui_medium).color(k.c.text_base));
    Some(line.children(note.map(|note| label(&note, k).truncate().min_w(0.0))).child(el().grow(1.0)).children(badge))
}

pub fn context(open: &OpenPr, k: &Kit) -> El {
    let mut details = col().w_full().gap(6.0);
    let previous = &open.findings().since_last_review;
    if !previous.is_empty() {
        let new = open.findings().findings.iter().filter(|f| f.flag.is_none() && !open.findings().reopened(f)).count();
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
    for gap in &open.findings().coverage_gaps {
        details = details.child(label(&format!("Not covered · {gap}"), k).wrap());
    }
    details
}
