//! What you can do with a PR from its overview. The message that brought you there comes first.
use std::borrow::Cow;
use std::time::SystemTime;

use crate::app::{App, Tab, short_model};
use crate::keys::Action;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    /// Opens what a message is about on GitHub.
    Signal(usize),
    /// Lists the messages that are left out at first.
    AllNews,
    Findings,
    Progress,
    Post,
    /// Reviews with one of the models.
    Review(usize),
    /// Reviews with a model that is not listed.
    OtherModel,
    Instruct,
    Reviews,
    Changes,
    Chat,
}

impl Choice {
    /// The action that does the same, when it has a key of its own.
    pub fn action(self) -> Option<Action> {
        match self {
            Choice::Post => Some(Action::Post),
            Choice::Reviews => Some(Action::Reviews),
            Choice::Instruct => Some(Action::Instruct),
            Choice::OtherModel => Some(Action::OtherModel),
            Choice::Changes => Some(Action::View(Tab::Changes)),
            Choice::Chat => Some(Action::Chat),
            Choice::Progress | Choice::Signal(_) | Choice::AllNews | Choice::Findings | Choice::Review(_) => None,
        }
    }

    pub fn label(self, app: &App) -> Cow<'static, str> {
        match self {
            Choice::Signal(_) => "Open on GitHub".into(),
            Choice::AllNews => format!("{} more", hidden_news(app)).into(),
            Choice::Progress => "View progress".into(),
            Choice::Findings => {
                if app.pr.as_ref().is_some_and(|open| open.submitted.is_some()) { return "View submitted review".into() }
                let tally = app.pr.as_ref().map_or_else(Default::default, |open| open.findings.tally());
                match (tally.total, tally.undecided) {
                    (0, _) => "Review summary".into(),
                    (1, 1) => "Review 1 finding".into(),
                    (n, u) if u == n => format!("Review {n} findings").into(),
                    (n, u) if u > 0 => format!("Continue review ({u} of {n} left)").into(),
                    (_, _) => "Review summary".into(),
                }
            }
            Choice::Post => match app.pr.as_ref().map_or(0, |open| open.picks().len()) {
                0 => "Approve…".into(),
                n => format!("Post {n}…").into(),
            },
            Choice::Review(model) => format!("Review with {}", short_model(&app.models[model])).into(),
            Choice::OtherModel => "Review with another model…".into(),
            Choice::Instruct => "Review with instructions…".into(),
            Choice::Reviews if app.pr.as_ref().is_some_and(|open| app.stale(&open.key)) => "Review new changes…".into(),
            Choice::Reviews => {
                if app.pr.as_ref().is_some_and(|open| open.review.is_some()) {
                    "Review again, or see past reviews…".into()
                } else {
                    "Review…".into()
                }
            }
            Choice::Changes => "Read the changes".into(),
            Choice::Chat => "Chat about this PR".into(),
        }
    }
}

/// How many messages the overview leaves out.
pub fn hidden_news(app: &App) -> usize {
    const SHOWN: usize = 3;
    let Some(open) = app.pr.as_ref().filter(|open| !open.all_news) else { return 0 };
    let all = app.inbox_row(&open.key).map_or(0, |row| row.signals.len());
    // "1 more" would take the line of the message itself.
    if all > SHOWN + 1 { all - SHOWN } else { 0 }
}

/// The choices as they are listed.
pub fn of(app: &App) -> Vec<Choice> {
    let Some(open) = &app.pr else { return Vec::new() };
    let signals = app.inbox_row(&open.key).map_or(&[][..], |row| &row.signals);
    let hidden = hidden_news(app);
    let mut choices: Vec<Choice> = (0..signals.len() - hidden).filter(|&i| !signals[i].asks_for_review()).map(Choice::Signal).collect();
    if hidden > 0 {
        choices.push(Choice::AllNews);
    }
    if app.running(&open.key) {
        // It is busy: there is nothing to start.
        choices.push(Choice::Progress);
    } else if open.review.is_none() {
        choices.extend((0..app.models.len()).map(Choice::Review));
        choices.extend([Choice::OtherModel, Choice::Instruct]);
    } else {
        choices.push(Choice::Findings);
        if open.submitted.is_none() { choices.push(Choice::Post); }
        choices.push(Choice::Reviews);
    }
    choices.extend([Choice::Changes, Choice::Chat]);
    choices
}

/// The chosen one. Until you move, that is the most urgent message, unless it asks for a review
/// or is older than the one you have.
pub fn chosen(app: &App) -> Option<Choice> {
    let open = app.pr.as_ref()?;
    let choices = of(app);
    if app.running(&open.key) { return Some(Choice::Progress) }
    let reviewed = open.review.as_ref().and_then(|saved| saved.saved_at());
    let top = app.inbox_row(&open.key).and_then(|row| row.signals.first());
    let is_next = top.is_some_and(|signal| !signal.asks_for_review() && reviewed.is_none_or(|reviewed| signal.at.map(SystemTime::from) > Some(reviewed)));
    if !is_next && open.review.is_some() && app.stale(&open.key) {
        return Some(Choice::Reviews);
    }
    choices.into_iter().find(|choice| is_next || !matches!(choice, Choice::Signal(_) | Choice::AllNews))
}
