//! What you can do with a PR from its overview.
use std::borrow::Cow;
use std::time::SystemTime;

use crate::app::{App, OpenPr, Screens, Tab};
use crate::app::keys::{Action, post_label};
use crate::models;
use crate::words::counted;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    /// Opens what a message is about on GitHub.
    Signal(usize),
    /// Lists the messages that are left out at first.
    AllNews,
    Answer,
    /// Goes through what the review found and captured.
    Findings,
    /// Reviews with the last used model.
    Review,
    Post,
    /// Lists the models and the past reviews.
    Reviews,
    /// Captures only the screens.
    Capture,
    /// Stops the code review that runs.
    Cancel,
    Changes,
    Chat,
}

impl Choice {
    /// The action that does the same, when it has a key of its own.
    pub fn action(self) -> Option<Action> {
        match self {
            Choice::Answer => Some(Action::Answer),
            Choice::Post => Some(Action::Post),
            Choice::Reviews => Some(Action::Reviews),
            Choice::Capture => Some(Action::VisualReview),
            Choice::Cancel => Some(Action::CancelReview),
            Choice::Changes => Some(Action::View(Tab::Changes)),
            Choice::Chat => Some(Action::Chat),
            Choice::Signal(_) | Choice::AllNews | Choice::Findings | Choice::Review => None,
        }
    }

    pub fn label(self, app: &App) -> Cow<'static, str> {
        let Some(open) = &app.pr else { return "Open".into() };
        match self {
            Choice::Signal(_) => "Open on GitHub".into(),
            Choice::AllNews => format!("{} more", hidden_news(app)).into(),
            Choice::Answer => "Answer the visual review".into(),
            Choice::Findings => walk_label(open).into(),
            Choice::Post => post_label(app, open),
            Choice::Review => {
                let model = models::short(&app.models[app.review_model()]);
                let what = match (open.review.is_some() && app.stale(&open.key), app.captures_along(open)) {
                    (true, false) => "Review new changes",
                    (true, true) => "Review new changes and screens",
                    (false, true) => "Review code and screens",
                    (false, false) => "Review",
                };
                format!("{what} with {model}").into()
            }
            Choice::Reviews if open.review.is_some() => "Review again, or see past reviews…".into(),
            Choice::Reviews => "Choose a model or add instructions…".into(),
            Choice::Capture => {
                let again = if open.shots().is_empty() { "" } else { " again" };
                format!("Capture screens{again} with {}", models::short(&app.models[app.model])).into()
            }
            Choice::Cancel if app.cancelling_reviews.contains(&open.key) => "Cancelling the code review…".into(),
            Choice::Cancel => "Cancel the code review".into(),
            Choice::Changes => "Read the changes".into(),
            Choice::Chat => "Chat about this PR".into(),
        }
    }
}

fn walk_label(open: &OpenPr) -> String {
    if open.submitted().is_some() {
        return "View submitted review".into();
    }
    let (tally, screens) = (open.findings().tally(), open.unlooked());
    let left: Vec<String> = [(tally.undecided, "finding"), (screens, "screen")].into_iter().filter(|(left, _)| *left > 0).map(|(left, what)| counted(left, what)).collect();
    let started = tally.undecided < tally.total || !open.looked.is_empty();
    match (left.is_empty(), started) {
        (true, _) => "Review summary".into(),
        (false, true) => format!("Continue review ({} left)", left.join(", ")),
        (false, false) => format!("Review {}", left.join(" and ")),
    }
}

pub fn hidden_news(app: &App) -> usize {
    const SHOWN: usize = 3;
    let Some(open) = app.pr.as_ref().filter(|open| !open.all_news) else { return 0 };
    let all = app.inbox_row(&open.key).map_or(0, |row| row.signals.len());
    // "1 more" would take the line of the message itself.
    if all > SHOWN + 1 { all - SHOWN } else { 0 }
}

pub fn of(app: &App) -> Vec<Choice> {
    let Some(open) = &app.pr else { return Vec::new() };
    let signals = app.inbox_row(&open.key).map_or(&[][..], |row| &row.signals);
    let hidden = hidden_news(app);
    let running = app.is_running(&open.key);
    let reviewed = open.review.is_some();
    let screens = app.screens(open);
    let captures = open.can_run_visual && match screens {
        // A review captures them too.
        Screens::Missing => reviewed || running,
        Screens::Captured { outdated, .. } => outdated,
        _ => false,
    };
    let mut choices: Vec<Choice> = (0..signals.len() - hidden).filter(|&i| !signals[i].asks_for_review()).map(Choice::Signal).collect();
    choices.extend([
        (hidden > 0, Choice::AllNews),
        (screens == Screens::Asking, Choice::Answer),
        (!running && !reviewed, Choice::Review),
        (reviewed || !open.shots().is_empty(), Choice::Findings),
        (!running && reviewed && app.stale(&open.key), Choice::Review),
        (open.can_post(), Choice::Post),
        (!running, Choice::Reviews),
        (captures, Choice::Capture),
        (running, Choice::Cancel),
        (true, Choice::Changes),
        (true, Choice::Chat),
    ].into_iter().filter(|(offered, _)| *offered).map(|(_, choice)| choice));
    choices
}

/// The one that Enter takes. It never leaves Sift or starts a review that nobody asked for.
pub fn chosen(app: &App) -> Option<Choice> {
    let open = app.pr.as_ref()?;
    if app.asks(&open.key) {
        return Some(Choice::Answer);
    }
    let saved = open.review.as_ref();
    let walk = if saved.is_some() || open.unlooked() > 0 { Choice::Findings } else { Choice::Changes };
    if app.is_running(&open.key) {
        // Its screens can be looked at before the agent is through the code.
        return Some(if saved.is_some() { Choice::Changes } else { walk });
    }
    let top = app.inbox_row(&open.key).and_then(|row| row.signals.first());
    let reviewed = saved.and_then(|saved| saved.saved_at);
    let asked = top.is_some_and(|signal| signal.asks_for_review() || reviewed.is_some_and(|reviewed| signal.at.map(SystemTime::from) <= Some(reviewed)));
    Some(if asked && (saved.is_none() || app.stale(&open.key)) { Choice::Review } else { walk })
}
