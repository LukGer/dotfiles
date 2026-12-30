//! The window's state and everything that changes it.
mod captures;
mod changes;
mod chat;
pub mod choices;
mod drafts;
pub mod element;
mod inbox;
pub mod keys;
mod link;
mod models;
mod open_pr;
mod pictures;
mod posting;
mod reviews;
#[cfg(test)]
mod tests;
mod walk;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Instant;

use rune::{AppHandle, Image, ImageCache, Key, KeyEvent, TextEdit, Tx, Waker};
use rune_kit::diff::DiffMode;

use crate::inbox::{Marking, Row};
use crate::notify;
use crate::packet::Shown;
use crate::pr::PrKey;
use crate::protocol::{Command, Dossier, Event};
use crate::settings::Settings;
use crate::store::Running;
use crate::visual_run::Status;

use keys::Action;

pub use captures::{Compare, Screens};
pub use chat::Chat;
pub use drafts::{Draft, Target};
use drafts::SetAside;
pub use inbox::{Group, Item};
use link::Link;
pub use models::ModelPicker;
pub use open_pr::{OpenPr, Page};
use open_pr::Stop;
pub use posting::PostDialog;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Findings,
    Changes,
    Screens,
    Chat,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Findings, Tab::Changes, Tab::Screens];

    pub fn title(self) -> &'static str {
        ["Findings", "Changes", "Screens", "Chat"][self as usize]
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Loading {
    #[default]
    Ready,
    Busy,
    Failed(String),
}

pub struct Notice {
    pub text: String,
    pub failed: bool,
}

pub struct App {
    pub chats: HashMap<PrKey, Chat>,
    history: Vec<Tab>,
    search_origin: Option<PrKey>,
    reveal_pr: Option<PrKey>,
    set_aside: Vec<SetAside>,
    handle: Option<AppHandle<App>>,
    images: Option<ImageCache>,
    pub pictures: HashMap<PathBuf, Image>,
    lost: BTreeSet<PathBuf>,
    link: Link,
    /// How many commands the server has not answered, and the news it sent meanwhile.
    unsent: usize,
    held: Vec<Event>,
    /// Why there is no server, once that was said.
    server_lost: Option<String>,
    /// Whether a server was ever there.
    greeted: bool,
    /// What the server has on each PR.
    prs: BTreeMap<PrKey, Dossier>,
    /// What the agents read of the reviews that were on show, by review.
    packets: HashMap<String, Shown>,
    /// The code reviews that run.
    pub running: BTreeMap<PrKey, Running>,
    /// Each PR's latest visual review.
    pub captures: BTreeMap<PrKey, Status>,
    /// The same, with all the output that `captures` still catches up with.
    latest_captures: BTreeMap<PrKey, Status>,
    pub checking: BTreeSet<PrKey>,
    /// PRs whose visual review was told to stop.
    pub cancelling: BTreeSet<PrKey>,
    /// PRs whose code review was told to stop.
    pub cancelling_reviews: BTreeSet<PrKey>,
    pub models: Vec<String>,
    pub model: usize,
    /// Every model OpenCode lists, once the picker has asked for them.
    pub catalog: Vec<String>,
    pub catalog_loading: Loading,
    pub picker: Option<ModelPicker>,
    pub inbox: Vec<Row>,
    pub inbox_loading: Loading,
    /// The PRs that were unread at the last refresh. They stay on top, so the inbox keeps still
    /// while you read.
    unread_first: BTreeSet<PrKey>,
    /// What "Mark all as read" marked, and when. GitHub hears of it once you can no longer undo it.
    read_all: Option<(Instant, Vec<PrKey>)>,
    pub unread_only: bool,
    pub hovered_row: Option<PrKey>,
    /// What the reader looks for: a PR in the inbox, a file in the changes.
    pub search: Option<TextEdit>,
    pub settings: Result<Settings, String>,
    pub in_settings: bool,
    pub key_sheet: bool,
    /// The inbox's chosen PR, which the window always shows.
    pub pr: Option<OpenPr>,
    /// Whether macOS keeps Sift from posting notifications.
    pub notifications_off: bool,
    pub tab: Tab,
    pub diff_mode: DiffMode,
    pub compare: Compare,
    pub stage_width: f32,
    pub menu: bool,
    pub posting: Option<PostDialog>,
    pub notice: Option<Notice>,
    /// The set of made-up data on show.
    #[cfg(debug_assertions)]
    pub fixture: Option<usize>,
}

impl App {
    pub fn new(handle: Option<AppHandle<App>>) -> App {
        App {
            chats: HashMap::new(),
            history: Vec::new(),
            search_origin: None,
            reveal_pr: None,
            set_aside: Vec::new(),
            handle,
            images: None,
            pictures: HashMap::new(),
            lost: BTreeSet::new(),
            link: Link::Off(Vec::new()),
            unsent: 0,
            held: Vec::new(),
            server_lost: None,
            greeted: false,
            prs: BTreeMap::new(),
            packets: HashMap::new(),
            running: BTreeMap::new(),
            captures: BTreeMap::new(),
            latest_captures: BTreeMap::new(),
            checking: BTreeSet::new(),
            cancelling: BTreeSet::new(),
            cancelling_reviews: BTreeSet::new(),
            models: crate::models::usual(),
            model: 0,
            catalog: Vec::new(),
            catalog_loading: Loading::Ready,
            picker: None,
            inbox: Vec::new(),
            inbox_loading: Loading::Busy,
            unread_first: BTreeSet::new(),
            read_all: None,
            unread_only: false,
            hovered_row: None,
            search: None,
            settings: Ok(Settings::default()),
            in_settings: false,
            key_sheet: false,
            pr: None,
            notifications_off: false,
            tab: Tab::default(),
            diff_mode: DiffMode::Unified,
            compare: Compare::default(),
            stage_width: 0.0,
            menu: false,
            posting: None,
            notice: None,
            #[cfg(debug_assertions)]
            fixture: None,
        }
    }

    pub fn set_waker(&mut self, waker: Waker) {
        self.images = Some(ImageCache::new(waker));
        #[cfg(debug_assertions)]
        if let Some(set) = crate::fixtures::wanted() {
            return self.show_fixture(set);
        }
        if let Some(handle) = self.handle.clone() {
            self.link = Link::open(&handle);
            let clicked = handle.clone();
            notify::start(
                move |key| clicked.update(move |app, _| app.open_news(key)),
                move |off| handle.update(move |app, _| app.notifications_off = off),
            );
        }
        if let Some(key) = rune::extra_args().iter().find_map(|arg| PrKey::parse(arg)) {
            self.open(key);
        }
    }

    /// Starts over with made-up data, cut off from every command and the real reviews.
    #[cfg(debug_assertions)]
    pub fn show_fixture(&mut self, set: usize) {
        let data = crate::fixtures::read(set);
        *self = App { images: self.images.take(), fixture: Some(set), catalog: crate::fixtures::models(set), packets: crate::fixtures::packets(&data), ..App::new(None) };
        for event in crate::fixtures::events(&data) {
            self.hear(event);
        }
    }

    fn background<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static, apply: impl FnOnce(&mut App, T) + Send + 'static) {
        let Some(handle) = self.handle.clone() else { return };
        thread::spawn(move || {
            let result = work();
            handle.update(move |app, _| apply(app, result));
        });
    }

    fn fail(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), failed: true });
    }

    fn report(&mut self, problem: &str, result: Result<(), impl Display>) {
        if let Err(error) = result {
            self.fail(format!("{problem}: {error}"));
        }
    }

    pub fn open_link(&mut self, url: &str, tx: &mut Tx) {
        self.report("The link did not open", tx.open_url(url));
    }

    pub fn open_picture(&mut self, file: &Path, tx: &mut Tx) {
        self.report("The picture did not open", tx.open_path(file));
    }

    fn tell(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), failed: false });
    }

    pub fn poll(&mut self, _now: f64, tx: &mut Tx) -> bool {
        #[cfg(debug_assertions)]
        if self.fixture.is_some() {
            self.load_pictures();
        }
        if let Some(key) = self.reveal_pr.take() {
            tx.scroll_into_view(element::row(&key));
            return true;
        }
        if self.tab == Tab::Chat
            && let Some(chat) = self.chat_mut().filter(|chat| chat.scroll) {
                chat.scroll = false;
                tx.scroll_to_bottom_instant(element::CONVERSATION);
                return true;
            }
        // A search shows what it finds as you type.
        let found = self.chosen().filter(|key| self.pr.as_ref().is_some_and(|open| open.key != *key));
        if let Some(key) = found {
            return self.show(key);
        }
        if self.tab != Tab::Changes {
            return false;
        }
        let Some(open) = self.pr.as_mut().filter(|open| open.diff_loading == Loading::Ready) else { return false };
        let Some(at) = open.reveal.take() else { return false };
        tx.instant();
        open.diff.scroll_to_line(open.file, at, tx);
        true
    }

    /// Whether one PR fills the window. If not, the inbox is beside its overview and has the arrow keys.
    pub fn in_detail_mode(&self) -> bool {
        self.pr.is_some() && (self.tab != Tab::Findings || self.pr.as_ref().is_some_and(OpenPr::in_review))
    }

    pub fn reload(&mut self) {
        self.inbox_loading = Loading::Busy;
        self.command(Command::Reload);
        if let Some(key) = self.open_key() {
            self.load_from_github(key);
        }
        self.lost.clear();
        self.pictures.retain(|_, image| image.error().is_none());
        self.load_pictures();
    }

    /// One step out: dialog → draft → tab → review → overview.
    pub fn back(&mut self) {
        if self.picker.take().is_some() { return }
        if let Some(dialog) = &self.posting {
            if !dialog.sending { self.posting = None; }
            return;
        }
        if self.is_drafting() {
            return self.set_draft_aside();
        }
        let Some(open) = &mut self.pr else { return };
        if self.tab != Tab::Findings {
            self.tab = self.history.pop().unwrap_or(Tab::Findings);
            self.menu = false;
        } else if open.in_review() {
            open.choose(0);
        }
    }

    pub fn last_tab(&self) -> Option<Tab> {
        self.history.last().copied()
    }

    fn go_to(&mut self, tab: Tab) {
        if let Some(key) = self.open_key() {
            self.go_in(key);
        }
        if tab == Tab::Findings {
            self.history.clear();
        } else if self.tab != tab {
            self.history.push(self.tab);
        }
        self.tab = tab;
        self.menu = false;
    }

    pub fn key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let in_review = self.tab == Tab::Findings && self.pr.as_ref().is_some_and(OpenPr::in_review);
        if !in_review {
            // Inbox and diff keys repeat all day, so nothing they do animates.
            tx.instant();
        }
        if self.menu {
            return false;
        }
        let name = keys::name(ev);
        // Good news leaves by itself. A failure stays until it is dismissed.
        if self.notice.take_if(|notice| !notice.failed || name == keys::DISMISS).is_some_and(|notice| notice.failed) {
            return true;
        }
        if let Some(binding) = keys::active(self).into_iter().find(|binding| binding.keys.contains(&&*name)) {
            if !matches!(binding.action, Action::Next | Action::Previous | Action::First | Action::Last | Action::Decide(_) | Action::Undo) {
                tx.instant();
            }
            self.run(binding.action, tx);
            return true;
        }
        !self.in_settings && self.tab == Tab::Changes && self.search.is_none() && self.posting.is_none() && !self.is_drafting() && self.pr.as_mut().is_some_and(|open| open.diff.key(ev, tx))
    }

    fn is_drafting(&self) -> bool {
        self.pr.as_ref().is_some_and(|open| open.draft.is_some())
    }

    pub fn run(&mut self, action: Action, tx: &mut Tx) {
        if matches!(action, Action::Chat | Action::View(_) | Action::Reviews) && self.is_drafting() {
            self.set_draft_aside();
            if self.is_drafting() { return }
        }
        match action {
            Action::Back => self.back(),
            Action::Next if self.picker.is_some() => self.step_model(Step::Next, tx),
            Action::Previous if self.picker.is_some() => self.step_model(Step::Previous, tx),
            Action::Next => self.step(Step::Next, tx),
            Action::Previous => self.step(Step::Previous, tx),
            Action::First => self.step(Step::First, tx),
            Action::Last => self.step(Step::Last, tx),
            Action::NextUnread => self.step_unread(1, tx),
            Action::PreviousUnread => self.step_unread(-1, tx),
            Action::Open => self.enter(tx),
            Action::Find => {
                self.search_origin = self.chosen();
                self.search = Some(focused("".into()));
                tx.focus(element::SEARCH, false);
            }
            Action::EndFind => {
                self.search = None;
                if let Some(key) = self.search_origin.take() {
                    tx.scroll_into_view(element::row(&key));
                    self.show(key);
                }
            }
            Action::Reviews => {
                self.read(0);
                self.model = self.review_model();
                self.menu = true;
            }
            Action::Instruct => {
                self.read(0);
                self.model = self.review_model();
                self.write(Target::Instructions, tx);
            }
            Action::Model(model) if self.tab == Tab::Chat => {
                if let Some(chat) = self.chat_mut() { chat.model = model; }
            }
            Action::Model(model) => self.model = model.min(self.models.len().saturating_sub(1)),
            Action::OtherModel => self.pick_model(tx),
            Action::UseModel => {
                if let Some(model) = self.found_models().get(self.found_model()).map(|model| (*model).to_owned()) {
                    self.use_model(model, tx);
                }
            }
            Action::Chat => {
                let Some(key) = self.chosen() else { return };
                self.chats.entry(key.clone()).or_insert_with(|| Chat::new(self.model));
                self.command(Command::OpenChat(key));
                self.go_to(Tab::Chat);
                tx.focus(element::QUESTION, false);
            }
            Action::Send => self.send(),
            Action::StopAnswer => self.stop_answer(),
            Action::NewChat => self.new_chat(tx),
            Action::MarkRead(read) => {
                let chosen = self.chosen();
                self.mark(if read { Marking::Read } else { Marking::Unread }, |row| row.unread == read && Some(row.key()) == chosen);
            }
            Action::ReadAll => self.mark_all_read(),
            Action::UnreadAll => self.unread_all(),
            Action::Hide(hidden) => {
                if let Some(key) = self.chosen() {
                    self.set_hidden(&key, hidden);
                    if !hidden {
                        tx.scroll_into_view(element::row(&key));
                    }
                }
            }
            Action::UnreadOnly => {
                self.unread_only = !self.unread_only;
                self.settle();
                let keys = self.shown_keys();
                if self.pr.as_ref().is_none_or(|open| !keys.contains(&open.key))
                    && let Some(first) = keys.into_iter().next() {
                        self.show(first);
                    }
            }
            Action::ScrollDown | Action::ScrollUp => {
                if let Some(open) = &self.pr {
                    tx.scroll_page(open.page_key(), if action == Action::ScrollDown { 1 } else { -1 });
                }
            }
            Action::Decide(decision) => self.decide(decision),
            Action::Undo => self.undo(),
            Action::Edit => {
                if let Some(index) = self.pr.as_ref().and_then(OpenPr::current) {
                    self.write(Target::Comment(index), tx);
                }
            }
            Action::Why => self.change_pr(|open| open.why = !open.why),
            Action::PreviousReview => self.change_pr(|open| open.show_previous = !open.show_previous),
            Action::Summary => self.change_pr(|open| open.whole_summary = !open.whole_summary),
            Action::InChanges => self.show_in_changes(),
            Action::CheckFlags => self.check_flags(),
            Action::Post => self.ask_to_post(),
            Action::Submission(submission) => {
                if let Some(dialog) = self.posting.as_mut().filter(|dialog| !dialog.sending) {
                    dialog.submission = Some(submission);
                    dialog.message.focused = true;
                }
            }
            Action::Submit => self.post(),
            Action::SubmitPending => self.post_pending(),
            Action::Save => self.save_draft(),
            Action::NextFile => self.turn_file(Step::Next, tx),
            Action::PreviousFile => self.turn_file(Step::Previous, tx),
            Action::NextChange => self.press_in_diff(Key::Text("j".into()), tx),
            Action::PreviousChange => self.press_in_diff(Key::Text("k".into()), tx),
            Action::NextFinding => self.next_finding(Step::Next),
            Action::PreviousFinding => self.next_finding(Step::Previous),
            Action::Split => {
                self.diff_mode = if self.diff_mode == DiffMode::Split { DiffMode::Unified } else { DiffMode::Split };
                let mode = self.diff_mode;
                self.change_pr(|open| open.diff.set_mode(mode));
            }
            Action::Flag => self.flag_chosen(tx),
            Action::Compare => self.compare = if self.compare == Compare::Flip { Compare::Both } else { Compare::Flip },
            Action::Flip => {
                let before = self.compare == Compare::Both || !self.pr.as_ref().is_some_and(OpenPr::shows_before);
                self.show_side(before);
            }
            Action::VisualReview => self.start_visual_review(),
            Action::CancelVisual => self.cancel_visual_review(),
            Action::CancelReview => self.cancel_review(),
            Action::Answer => {
                if self.tab != Tab::Screens {
                    self.go_to(Tab::Screens);
                }
                self.write(Target::Answer, tx);
            }
            Action::Look => self.look(),
            Action::View(tab) => {
                self.go_to(tab);
                let Some(open) = self.pr.as_ref().filter(|open| tab == Tab::Findings && !open.in_review()) else { return };
                match open.next_undecided() {
                    Some(row) => self.read(row),
                    None if !open.order.is_empty() => self.read(1),
                    None => self.tell(if open.review.is_some() { "The review found nothing" } else { "No findings yet" }),
                }
            }
            Action::GitHub => {
                if let Some(key) = self.chosen() {
                    self.open_on_github(&key, self.inbox_row(&key).and_then(Row::headline).cloned(), tx);
                }
            }
            Action::Settings => {
                match &self.settings {
                    Ok(_) => self.in_settings = !self.in_settings,
                    Err(error) => self.fail(format!("Could not load settings: {error}")),
                }
            }
            Action::ToggleReviews => self.toggle_reviews(),
            Action::ToggleWebKit => self.toggle_webkit(),
            Action::AllowNotifications => {
                self.report("System Settings did not open", rune_notify::open_settings());
            }
            Action::Refresh => self.reload(),
            Action::Keys => self.key_sheet = !self.key_sheet,
        }
    }

    pub fn toggle_reviews(&mut self) {
        self.toggle_setting(|s| &mut s.optimized_reviews);
    }

    pub fn toggle_webkit(&mut self) {
        self.toggle_setting(|s| &mut s.webkit_visual_reviews);
    }

    fn toggle_setting(&mut self, field: impl FnOnce(&mut Settings) -> &mut bool) {
        if let Ok(settings) = &mut self.settings {
            let value = field(settings);
            *value = !*value;
            let settings = *settings;
            self.command(Command::Save(settings));
        }
    }

    fn change_pr(&mut self, change: impl FnOnce(&mut OpenPr)) {
        if let Some(open) = &mut self.pr {
            change(open);
        }
    }

    fn step(&mut self, step: Step, tx: &mut Tx) {
        if !self.in_detail_mode() {
            let keys = self.shown_keys();
            let at = self.chosen().and_then(|chosen| keys.iter().position(|key| *key == chosen)).unwrap_or(0);
            if let Some(key) = keys.get(step.from(at, keys.len())) {
                self.show(key.clone());
                tx.scroll_into_view(element::row(key));
            }
            return;
        }
        match (self.tab, step) {
            (Tab::Changes, Step::Next) if self.search.is_none() => return self.press_in_diff(Key::Down, tx),
            (Tab::Changes, Step::Previous) if self.search.is_none() => return self.press_in_diff(Key::Up, tx),
            (Tab::Changes, _) => return self.turn_file(step, tx),
            _ => {}
        }
        match self.pr.as_ref().and_then(|open| open.stop(self.tab, step)) {
            Some(Stop::Row(row)) => self.read(row),
            Some(Stop::Shot(shot)) => {
                self.show_shot(shot);
                tx.scroll_into_view(element::shot(shot));
            }
            None => {}
        }
    }

    fn enter(&mut self, tx: &mut Tx) {
        if self.search.is_some() {
            if !self.in_detail_mode() {
                if let Some(key) = self.chosen() {
                    self.search = None;
                    self.show(key);
                    return self.enter(tx);
                } else {
                    self.search = None;
                }
                return;
            }
            let files = self.shown_files();
            self.search = None;
            self.change_pr(|open| {
                if let Some(&first) = files.first().filter(|_| !files.contains(&open.file)) {
                    open.show_file(first);
                }
            });
            return;
        }
        if self.pr.as_ref().is_some_and(OpenPr::is_summary) {
            return self.ask_to_post();
        }
        let Some(key) = self.chosen() else { return };
        self.open(key);
        let Some(choice) = choices::chosen(self) else { return };
        self.choose(choice, tx);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    First,
    Previous,
    Next,
    Last,
}

impl Step {
    /// Where the step leads from row `at` of `len`. It stops at the ends.
    fn from(self, at: usize, len: usize) -> usize {
        let last = len.saturating_sub(1);
        match self {
            Step::First => 0,
            Step::Previous => at.saturating_sub(1),
            Step::Next => (at + 1).min(last),
            Step::Last => last,
        }
    }
}

fn focused(text: String) -> TextEdit {
    let mut edit = TextEdit::new(text);
    edit.focused = true;
    edit
}

fn contains(text: &str, wanted: &str) -> bool {
    text.to_lowercase().contains(&wanted.to_lowercase())
}
