//! What every key does. The key handler, the hints on screen and the key sheet all read this.
use std::borrow::Cow;

use rune::{Key, KeyEvent};

use crate::app::{short_model, App, Compare, Loading, OpenPr, Tab, Target};
use crate::choices::{self, Choice};
use crate::commands::Submission;
use crate::store::Decision;
use crate::visual_run::Status;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Back,
    Next,
    Previous,
    First,
    Last,
    NextUnread,
    PreviousUnread,
    Open,
    Find,
    EndFind,
    Reviews,
    Instruct,
    Model(usize),
    OtherModel,
    UseModel,
    Chat,
    Send,
    MarkRead(bool),
    ReadAll,
    Hide(bool),
    UnreadOnly,
    ScrollDown,
    ScrollUp,
    Decide(Decision),
    Undo,
    Edit,
    Why,
    Summary,
    PreviousReview,
    InChanges,
    CheckFlags,
    Post,
    Submission(Submission),
    Submit,
    SubmitPending,
    Save,
    NextFile,
    PreviousFile,
    NextChange,
    PreviousChange,
    NextFinding,
    PreviousFinding,
    Split,
    Flag,
    Compare,
    SlideLeft,
    SlideRight,
    VisualReview,
    /// Replies to the visual review.
    Answer,
    CancelVisual,
    View(Tab),
    GitHub,
    AllowNotifications,
    Refresh,
    Keys,
}

impl Action {
    /// Whether it only changes what is in view.
    pub fn is_move(self) -> bool {
        use Action::*;
        matches!(self, Back | Next | Previous | First | Last | NextUnread | PreviousUnread | NextFile | PreviousFile | NextChange | PreviousChange | NextFinding | PreviousFinding | ScrollDown | ScrollUp | Find)
    }
}

/// Where a key is shown besides the key sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Sheet,
    Footer,
    /// The footer's main button.
    Main,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    /// As `name` spells them. The first one is shown.
    pub keys: &'static [&'static str],
    pub label: Cow<'static, str>,
    pub action: Action,
    pub place: Place,
}

fn bind(place: Place, keys: &'static [&'static str], label: impl Into<Cow<'static, str>>, action: Action) -> Binding {
    Binding { keys, label: label.into(), action, place }
}

fn sheet(keys: &'static [&'static str], label: impl Into<Cow<'static, str>>, action: Action) -> Binding {
    bind(Place::Sheet, keys, label, action)
}

fn footer(keys: &'static [&'static str], label: impl Into<Cow<'static, str>>, action: Action) -> Binding {
    bind(Place::Footer, keys, label, action)
}

fn main(keys: &'static [&'static str], label: impl Into<Cow<'static, str>>, action: Action) -> Binding {
    bind(Place::Main, keys, label, action)
}

/// A key press as it is written on screen: `j`, `↓`, `⌘ R`.
pub fn name(ev: &KeyEvent) -> Cow<'_, str> {
    let key = match &ev.key {
        Key::Text(text) if text == " " => "space",
        Key::Text(text) => text,
        Key::Command(letter) => return format!("⌘ {}", letter.to_ascii_uppercase()).into(),
        Key::Up => "↑",
        Key::Down => "↓",
        Key::Left => "←",
        Key::Right => "→",
        Key::Enter => "enter",
        Key::Escape => "esc",
        _ => "",
    };
    if ev.mods.cmd || ev.mods.ctrl {
        let modifier = if ev.mods.cmd { "⌘" } else { "⌃" };
        if ev.mods.shift { format!("⇧ {modifier} {key}").into() } else { format!("{modifier} {key}").into() }
    } else if ev.mods.shift && !matches!(ev.key, Key::Text(_)) && !key.is_empty() {
        format!("⇧ {key}").into()
    } else {
        key.into()
    }
}

/// The keys to press together for `key`, as a keyboard labels them: `J` is Shift and J.
pub fn caps(key: &str) -> Vec<Cow<'_, str>> {
    key.split(' ').flat_map(|part| match part {
        "esc" => vec!["Esc".into()],
        "enter" => vec!["Enter".into()],
        "space" => vec!["Space".into()],
        _ if key.len() == 1 && part.chars().all(|c| c.is_ascii_uppercase()) => vec!["⇧".into(), part.into()],
        _ => vec![part.to_uppercase().into()],
    }).collect()
}

/// What the keys do right now.
pub fn active(app: &App) -> Vec<Binding> {
    if app.key_sheet {
        return vec![sheet(&["esc", "?", "q"], "Close", Action::Keys)];
    }
    if app.picker.is_some() {
        return vec![sheet(&["enter"], "Use", Action::UseModel), sheet(&["↓"], "Next", Action::Next), sheet(&["↑"], "Previous", Action::Previous), sheet(&["esc"], "Cancel", Action::Back)];
    }
    if app.tab == Tab::Chat {
        let mut bindings = vec![footer(&["esc"], "Back", Action::Back), footer(&["⌘ enter"], "Send", Action::Send)];
        bindings.extend(models(app));
        return bindings;
    }
    if app.posting.is_some() {
        return posting();
    }
    if let Some(draft) = app.pr.as_ref().and_then(|open| open.draft.as_ref()) {
        let save = match draft.target {
            Target::Comment(_) => "Save & keep",
            Target::Lines(_) | Target::Shot(_) => "Flag",
            Target::Instructions => "Review",
            Target::Answer => "Send",
        };
        let mut bindings = vec![sheet(&["⌘ enter"], save, Action::Save), sheet(&["esc"], "Close", Action::Back)];
        if draft.target == Target::Instructions {
            bindings.extend(models(app));
        }
        return bindings;
    }
    if app.search.is_some() {
        return vec![footer(&["enter"], "Open", Action::Open), footer(&["↓"], "Next", Action::Next), footer(&["↑"], "Previous", Action::Previous), footer(&["esc"], "Cancel", Action::EndFind)];
    }
    let mut bindings = page(app);
    bindings.extend(everywhere(app));
    bindings
}

const MODELS: [&[&str]; 9] = [&["⌘ 1"], &["⌘ 2"], &["⌘ 3"], &["⌘ 4"], &["⌘ 5"], &["⌘ 6"], &["⌘ 7"], &["⌘ 8"], &["⌘ 9"]];

/// Picks the model of the review or the chat being written.
fn models(app: &App) -> impl Iterator<Item = Binding> {
    let listed = MODELS.iter().zip(&app.models).enumerate().map(|(i, (key, model))| sheet(key, short_model(model), Action::Model(i)));
    listed.chain([sheet(&["⌘ 0"], "Another model…", Action::OtherModel)])
}

fn posting() -> Vec<Binding> {
    vec![
        sheet(&["⌘ enter"], "Post", Action::Submit),
        sheet(&["⇧ ⌘ enter"], "Save pending", Action::SubmitPending),
        sheet(&["⌘ 1"], "Comment", Action::Submission(Submission::Comment)),
        sheet(&["⌘ 2"], "Approve", Action::Submission(Submission::Approve)),
        sheet(&["esc"], "Cancel", Action::Back),
    ]
}

/// The keys of whatever has them: the 50/50 inbox+overview, or a focused PR view.
pub fn page(app: &App) -> Vec<Binding> {
    match &app.pr {
        Some(open) if app.in_detail_mode() => match app.tab {
            Tab::Findings => findings(app, open),
            Tab::Changes => changes(open),
            Tab::Screens => screens(app, open),
            Tab::Chat => vec![],
        },
        _ => inbox(app),
    }
}

pub fn everywhere(app: &App) -> Vec<Binding> {
    let mut bindings = Vec::new();
    if let Some(key) = app.chosen() {
        let on_finding = app.tab == Tab::Findings && app.pr.as_ref().is_some_and(|open| open.current().is_some());
        bindings.extend(Tab::ALL.map(|tab| {
            // On a finding, `d` leads to its place in the changes.
            let keys = if tab == Tab::Changes && !on_finding { &["2", "d"] } else { tab.key() };
            sheet(keys, tab.title(), Action::View(tab))
        }));
        bindings.push(sheet(&["t"], "Chat about this PR", Action::Chat));
        bindings.push(sheet(&["o"], "Open on GitHub", Action::GitHub));
        if let Some(row) = app.inbox_row(&key)
            && !row.hidden {
                bindings.push(sheet(&["m"], if row.unread { "Mark as read" } else { "Mark as unread" }, Action::MarkRead(row.unread)));
            }
    }
    if app.notifications_off {
        bindings.push(sheet(&["⌘ ,"], "Turn notifications on", Action::AllowNotifications));
    }
    bindings.push(sheet(&["⌘ R"], "Refresh", Action::Refresh));
    bindings.push(footer(&["?"], "All keys", Action::Keys));
    bindings
}

const OUT: &[&str] = &["esc", "q"];
const DOWN: &[&str] = &["↓", "j"];
const UP: &[&str] = &["↑", "k"];
const FIRST: &[&str] = &["g"];
const LAST: &[&str] = &["G"];

fn rows(what: &str) -> [Binding; 4] {
    [
        sheet(DOWN, format!("Next {what}"), Action::Next),
        sheet(UP, format!("Previous {what}"), Action::Previous),
        sheet(FIRST, format!("First {what}"), Action::First),
        sheet(LAST, format!("Last {what}"), Action::Last),
    ]
}

/// Reads the page beside the findings, also while the inbox has the keys.
fn reading(open: &OpenPr) -> Vec<Binding> {
    let mut bindings = vec![sheet(&["J"], "Scroll down", Action::ScrollDown), sheet(&["K"], "Scroll up", Action::ScrollUp)];
    if open.is_overview() && open.findings.tldr.lines().count() > 1 {
        let label = if open.whole_summary { "Show less of the summary" } else { "Show the whole summary" };
        bindings.push(sheet(&["s"], label, Action::Summary));
    }
    bindings
}

fn inbox(app: &App) -> Vec<Binding> {
    let mut bindings = Vec::new();
    if let Some(open) = &app.pr {
        let enter_label = choices::chosen(app).map(|choice| choice.label(app)).unwrap_or_else(|| "Open".into());
        bindings.push(footer(&["enter"], enter_label, Action::Open));
        bindings.extend(reviewing(app));
        if !app.running(&open.key) {
            bindings.push(sheet(&["i"], "Review with instructions…", Action::Instruct));
        }
        if open.review.is_some() && open.submitted.is_none() {
            bindings.push(sheet(&["p"], Choice::Post.label(app), Action::Post));
        }

        if open.unchecked() > 0 && !app.checking.contains(&open.key) {
            let label = if open.unchecked() == 1 { "Check your flag".into() } else { format!("Check your {} flags", open.unchecked()) };
            bindings.push(footer(&["c"], label, Action::CheckFlags));
        }
        if let Some(row) = app.inbox_row(&open.key) {
            bindings.push(footer(&["h"], if row.hidden { "Unhide" } else { "Hide" }, Action::Hide(!row.hidden)));
        }
        bindings.extend(rows("PR"));
        bindings.extend(reading(open));
    }
    bindings.push(footer(&["/"], "Find", Action::Find));
    bindings.push(footer(&["u"], if app.unread_only { "Show all" } else { "Unread only" }, Action::UnreadOnly));
    if app.inbox.iter().any(|row| row.unread) {
        bindings.push(sheet(&["⇧ ↓"], "Next unread PR", Action::NextUnread));
        bindings.push(sheet(&["⇧ ↑"], "Previous unread PR", Action::PreviousUnread));
        bindings.push(sheet(&["M"], "Mark all as read", Action::ReadAll));
    }
    bindings
}

/// Leads to the models, and to the past reviews if there are any.
fn reviewing(app: &App) -> Vec<Binding> {
    match &app.pr {
        Some(open) if app.running(&open.key) => vec![],
        Some(open) => {
            let reviews = if open.review.is_some() { sheet(&["r"], "Review again, or see past reviews", Action::Reviews) } else { footer(&["r"], "Review…", Action::Reviews) };
            vec![reviews, sheet(&["R"], "Review with another model…", Action::OtherModel)]
        }
        None => vec![],
    }
}

fn findings(app: &App, open: &OpenPr) -> Vec<Binding> {
    if open.is_summary() {
        return summary_keys(app, open);
    }
    if let Some(index) = open.current() {
        return finding_keys(app, open, index);
    }
    inbox(app)
}

/// What can be done on one finding. The floating pill toolbar holds the primary actions.
fn finding_keys(app: &App, open: &OpenPr, index: usize) -> Vec<Binding> {
    let mut bindings = vec![footer(&["esc", "q"], "Overview", Action::Back)];
    if open.place(index).is_some() {
        bindings.push(footer(&["d"], "See in changes", Action::InChanges));
    }
    if open.submitted.is_none() && open.findings.findings[index].decision != Some(Decision::Posted) {
        bindings.push(sheet(&["space", "a"], "Keep", Action::Decide(Decision::Keep)));
        bindings.push(sheet(&["x"], "Skip", Action::Decide(Decision::Skip)));
        bindings.push(sheet(&["e"], "Rewrite", Action::Edit));
    }
    bindings.push(sheet(&["v"], if open.why { "Hide reasoning" } else { "Show reasoning" }, Action::Why));
    bindings.push(bind(if open.can_undo() { Place::Footer } else { Place::Sheet }, &["u"], "Undo", Action::Undo));
    bindings.push(sheet(&["→", "l", "↓", "j"], "Next finding", Action::Next));
    bindings.push(sheet(&["←", "h", "↑", "k"], "Previous finding", Action::Previous));
    bindings.push(sheet(FIRST, "First finding", Action::First));
    bindings.push(sheet(LAST, "Last finding", Action::Last));
    bindings.extend(reading(open));

    if open.unchecked() > 0 && !app.checking.contains(&open.key) {
        let label = if open.unchecked() == 1 { "Check your flag".into() } else { format!("Check your {} flags", open.unchecked()) };
        bindings.push(footer(&["c"], label, Action::CheckFlags));
    }
    if open.review.is_some() && open.submitted.is_none() {
        bindings.push(sheet(&["p"], Choice::Post.label(app), Action::Post));
    }
    bindings.extend(reviewing(app));
    bindings
}

/// The final step of a findings walkthrough, before posting.
fn summary_keys(app: &App, open: &OpenPr) -> Vec<Binding> {
    let mut bindings = vec![footer(&["esc", "q"], "Overview", Action::Back)];
    bindings.push(sheet(&["←", "h", "↑", "k"], "Previous finding", Action::Previous));
    bindings.push(sheet(FIRST, "First finding", Action::First));
    bindings.extend(reading(open));
    bindings.push(bind(if open.can_undo() { Place::Footer } else { Place::Sheet }, &["u"], "Undo", Action::Undo));
    if open.submitted.is_none() {
        bindings.push(sheet(&["enter"], if open.findings.tally().undecided > 0 { "Continue review".into() } else { Choice::Post.label(app) }, Action::Open));
        bindings.push(sheet(&["p"], Choice::Post.label(app), Action::Post));
    }

    bindings.extend(reviewing(app));
    bindings
}

fn changes(open: &OpenPr) -> Vec<Binding> {
    let mut bindings = vec![footer(OUT, "Findings", Action::Back)];
    if open.diff_loading != Loading::Ready {
        return bindings;
    }
    let other = if open.is_split() { "One column" } else { "Side by side" };
    let can_choose = !open.has_line() && open.diff.files().get(open.file).is_some_and(|file| !file.hunks.is_empty());
    bindings.extend([
        footer(&["→", "l", "]"], "Next file", Action::NextFile),
        sheet(&["←", "h", "["], "Previous file", Action::PreviousFile),
        footer(&["/"], "Find a file", Action::Find),
        bind(if can_choose { Place::Footer } else { Place::Sheet }, DOWN, if can_choose { "Choose a line" } else { "Next line, shift selects several" }, Action::Next),
        sheet(UP, "Previous line", Action::Previous),
        footer(&["J"], "Next change", Action::NextChange),
        sheet(&["K"], "Previous change", Action::PreviousChange),
        footer(&["n"], "Next finding", Action::NextFinding),
        sheet(&["N"], "Previous finding", Action::PreviousFinding),
        sheet(FIRST, "First file", Action::First),
        sheet(LAST, "Last file", Action::Last),
        sheet(&["s"], other, Action::Split),
        bind(if open.has_line() { Place::Main } else { Place::Sheet }, &["f", "enter"], "Flag this line", Action::Flag),
    ]);
    bindings
}

fn screens(app: &App, open: &OpenPr) -> Vec<Binding> {
    let mut bindings = vec![footer(OUT, "Findings", Action::Back)];
    if let Some(shot) = open.shots().get(open.shot) {
        bindings.extend(rows("screen"));
        if shot.before.is_some() && shot.after.is_some() {
            let slider = app.compare == Compare::Slider;
            bindings.push(footer(&["b"], if slider { "Both at once" } else { "Slider" }, Action::Compare));
            if slider {
                bindings.push(footer(&["→", "l"], "See more of before", Action::SlideRight));
                bindings.push(sheet(&["←", "h"], "See more of after", Action::SlideLeft));
            }
        }
        bindings.push(main(&["f", "enter"], "Flag this screen", Action::Flag));
    }
    if matches!(app.store.visual.get(&open.key), Some(Status::Waiting(_))) {
        bindings.push(main(&["a"], "Reply to the visual review", Action::Answer));
    }
    if app.capturing(&open.key) {
        bindings.push(sheet(&["x"], "Cancel the visual review", Action::CancelVisual));
    } else if open.can_run_visual {
        let label = if open.shots().is_empty() { "Run visual review" } else { "Run visual review again" };
        bindings.push(sheet(&["r"], label, Action::VisualReview));
    }
    bindings
}

#[cfg(test)]
mod tests {
    use rune::Mods;

    use super::*;

    #[test]
    fn shifted_letters_show_the_shift_key() {
        for (key, shown) in [("j", &["J"][..]), ("J", &["⇧", "J"]), ("⇧ ↓", &["⇧", "↓"]), ("⌘ R", &["⌘", "R"]), ("⌘ enter", &["⌘", "Enter"]), ("⇧ ⌘ enter", &["⇧", "⌘", "Enter"]), ("space", &["Space"]), ("?", &["?"]), ("→", &["→"])] {
            assert_eq!(caps(key), shown, "{key}");
        }
    }

    #[test]
    fn a_key_is_named_as_it_is_shown() {
        let cmd = Mods { cmd: true, ..Mods::default() };
        let shift_cmd = Mods { cmd: true, shift: true, ..Mods::default() };
        let shift = Mods { shift: true, ..Mods::default() };
        for (key, mods, shown) in [
            (Key::Text("j".into()), Mods::default(), "j"),
            (Key::Text("G".into()), shift, "G"),
            (Key::Text(" ".into()), Mods::default(), "space"),
            (Key::Down, Mods::default(), "↓"),
            (Key::Down, shift, "⇧ ↓"),
            (Key::Up, shift, "⇧ ↑"),
            (Key::Enter, cmd, "⌘ enter"),
            (Key::Enter, shift_cmd, "⇧ ⌘ enter"),
            (Key::Command('r'), cmd, "⌘ R"),
            (Key::Text("r".into()), Mods { ctrl: true, ..Mods::default() }, "⌃ r"),
            (Key::Escape, Mods::default(), "esc"),
        ] {
            assert_eq!(name(&KeyEvent { key, mods }), shown);
        }
    }
}
