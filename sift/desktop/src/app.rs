//! The window's state and everything that changes it.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::mem;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use rune::{AppHandle, Image, ImageCache, Key, KeyEvent, Mods, TextEdit, Tx, Waker};
use rune_kit::diff::{Annotation, DiffAction, DiffLine, DiffMode, DiffState, LineRange, LineRef, Side, parse};

use crate::choices::{self, Choice};
use crate::commands::{self, Post, Submission};
use crate::inbox::{self, Pr, Row, Section, Signal, SignalTone, Update};
use crate::keys::{self, Action};
use crate::store::{Attached, Decision, Finding, Findings, PrKey, Saved, Store, Tally};
use crate::visual::{self, Picture, Run, Shot};
use crate::visual_run::{self, Log, Start, Status};
use crate::words::{file_names, headline};
use crate::{notify, paths, snippet, words};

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
        ["Review", "Changes", "Screens", "Chat"][self as usize]
    }

    pub fn key(self) -> &'static [&'static str] {
        [&["1"], &["2"], &["3"], &["t"]][self as usize]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compare {
    #[default]
    Slider,
    Both,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Loading {
    #[default]
    Ready,
    Busy,
    Failed(String),
}

/// What the text being written is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Comment(usize),
    Lines(LineRange),
    Shot(usize),
    /// What the next review should look at.
    Instructions,
    /// The reply to a visual review that waits for one.
    Answer,
}

pub struct Draft {
    pub target: Target,
    pub edit: TextEdit,
    pub saving: bool,
}

pub struct OpenPr {
    pub key: PrKey,
    pub title: String,
    pub branch: String,
    pub description: String,
    pub review: Option<Saved>,
    pub findings: Findings,
    /// Positions in `findings` as they are listed: the reader's flags, then by severity.
    pub order: Vec<usize>,
    /// The chosen row: the overview, then the findings in `order`.
    pub cursor: usize,
    /// The overview's choice, once you moved.
    pub submitted: Option<String>,
    /// Whether the overview lists every message, not only the first few.
    pub all_news: bool,
    /// When you had last read the PR as it was opened. What came after is news.
    last_read: Option<DateTime<Utc>>,
    pub why: bool,
    pub whole_summary: bool,
    pub show_previous: bool,
    /// The code the chosen finding is about.
    pub snippet: DiffState,
    pub diff: DiffState,
    pub diff_loading: Loading,
    /// What the changes call each file.
    pub file_names: Vec<String>,
    pub file: usize,
    pub seen: BTreeSet<usize>,
    /// Scroll here once the changes have been laid out.
    reveal: Option<LineRef>,
    /// Findings as they were before each decision, the latest last.
    decided: Vec<(usize, Option<Decision>)>,
    pub visual: Option<Run>,
    /// Whether the repository has a visual-review skill.
    pub can_run_visual: bool,
    pub shot: usize,
    pub draft: Option<Draft>,
}

pub struct PostDialog {
    pub head: String,
    pub confirm_change: bool,
    retry: Option<String>,
    pub submission: Submission,
    pub message: TextEdit,
    pub sending: bool,
    pub error: Option<String>,
}

pub struct Notice {
    pub text: String,
    pub failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Ready,
    Reviewing,
    ToReview,
    Conversation,
    OnYours,
    Approved,
    YoursToMove,
    Hidden,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Group::Ready => "Reviews ready",
            Group::Reviewing => "Reviews running",
            Group::ToReview => "Review requests",
            Group::Conversation => "Conversations",
            Group::OnYours => "Reviews on your PRs",
            Group::Approved => "Approved",
            Group::YoursToMove => "Your PRs",
            Group::Hidden => "Hidden",
        }
    }

    pub fn is_active_review(self) -> bool {
        matches!(self, Group::Ready | Group::Reviewing)
    }
}

/// One line of the inbox.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: PrKey,
    pub title: String,
    pub who: String,
    pub label: String,
    pub review_note: Option<String>,
    pub at: Option<DateTime<Utc>>,
    pub unread: bool,
    pub hidden: bool,
    pub covered: bool,
    pub bot: bool,
    pub tone: SignalTone,
}

pub struct Chat {
    pub input: TextEdit,
    pub model: usize,
    pub messages: Vec<(String, String)>,
    pub waiting: Option<String>,
    pub error: Option<String>,
    session: Option<String>,
    scroll: bool,
}

/// Finds a model that is not among the listed ones.
pub struct ModelPicker {
    pub search: TextEdit,
    chosen: Option<String>,
}

pub struct App {
    pub chats: HashMap<PrKey, Chat>,
    history: Vec<Tab>,
    search_origin: Option<PrKey>,
    reveal_pr: Option<PrKey>,
    drafts: Vec<(PrKey, Option<PathBuf>, Target, String)>,
    handle: Option<AppHandle<App>>,
    images: Option<ImageCache>,
    pub pictures: HashMap<PathBuf, Image>,
    /// Pictures that could not be downloaded.
    lost: BTreeSet<PathBuf>,
    pub store: Store,
    pub tallies: BTreeMap<PrKey, Tally>,
    starting: BTreeSet<PrKey>,
    ready_reviews: BTreeSet<PrKey>,
    pub checking: BTreeSet<PrKey>,
    /// PRs whose visual review was told to stop.
    pub cancelling: BTreeSet<PrKey>,
    pub models: Vec<String>,
    pub model: usize,
    /// Every model OpenCode lists, once the picker has asked for them.
    pub catalog: Vec<String>,
    pub catalog_loading: Loading,
    pub picker: Option<ModelPicker>,
    pub inbox: Vec<Row>,
    pub inbox_loading: Loading,
    /// Takes what you do to the inbox to GitHub and Sift's marks.
    inbox_commands: Option<Sender<inbox::Command>>,
    /// Show only unread PRs (plus active/ready reviews).
    pub unread_only: bool,
    /// The inbox row currently under the pointer, for revealing quick row actions.
    pub hovered_row: Option<PrKey>,
    /// What the reader looks for: a PR in the inbox, a file in the changes.
    pub search: Option<TextEdit>,
    pub key_sheet: bool,
    /// The inbox's chosen PR, which the window always shows.
    pub pr: Option<OpenPr>,
    /// Whether macOS keeps Sift from posting notifications.
    pub notifications_off: bool,
    pub tab: Tab,
    pub diff_mode: DiffMode,
    pub compare: Compare,
    /// How much of the slider shows the screen before the change, from 0 to 1.
    pub split: f32,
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
        let mut app = App {
            chats: HashMap::new(),
            history: Vec::new(),
            search_origin: None,
            reveal_pr: None,
            drafts: Vec::new(),
            handle,
            images: None,
            pictures: HashMap::new(),
            lost: BTreeSet::new(),
            store: Store::default(),
            tallies: BTreeMap::new(),
            starting: BTreeSet::new(),
            ready_reviews: BTreeSet::new(),
            checking: BTreeSet::new(),
            cancelling: BTreeSet::new(),
            models: commands::models(),
            model: 0,
            catalog: Vec::new(),
            catalog_loading: Loading::Ready,
            picker: None,
            inbox: inbox::cached(),
            inbox_loading: Loading::Ready,
            inbox_commands: None,
            unread_only: false,
            hovered_row: None,
            search: None,
            key_sheet: false,
            pr: None,
            notifications_off: false,
            tab: Tab::default(),
            diff_mode: DiffMode::Unified,
            compare: Compare::default(),
            split: 0.5,
            stage_width: 0.0,
            menu: false,
            posting: None,
            notice: None,
            #[cfg(debug_assertions)]
            fixture: None,
        };
        app.adopt(Store::load(&paths::store()));
        app
    }

    pub fn set_waker(&mut self, waker: Waker) {
        self.images = Some(ImageCache::new(waker));
        #[cfg(debug_assertions)]
        if let Some(set) = crate::fixtures::wanted() {
            return self.show_fixture(set);
        }
        match rune::extra_args().iter().find_map(|arg| PrKey::parse(arg)) {
            Some(key) => self.open(key),
            None => self.show_first(),
        }
        self.watch_store();
        self.watch_visual();
        self.watch_inbox();
        if let Some(handle) = self.handle.clone() {
            notify::start(handle);
        }
    }

    /// Starts over with made-up data, cut off from every command and the real reviews.
    #[cfg(debug_assertions)]
    pub fn show_fixture(&mut self, set: usize) {
        let data = crate::fixtures::read(set);
        *self = App { images: self.images.take(), fixture: Some(set), catalog: crate::fixtures::models(set), inbox: Vec::new(), store: Store::load(&crate::fixtures::store(&data)), ..App::new(None) };
        let rows = serde_json::from_value(data["rows"].clone()).expect("a fixture has inbox rows");
        let error = data["error"].as_str().unwrap_or_default().to_owned();
        self.take_update(Update { rows: Some(rows), alerts: Vec::new(), error });
    }

    /// Runs `work` on a thread and `apply` with its result on the UI thread.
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

    fn tell(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { text: text.into(), failed: false });
    }

    pub fn poll(&mut self, _now: f64, tx: &mut Tx) -> bool {
        #[cfg(debug_assertions)]
        if self.fixture.is_some() {
            self.load_pictures();
        }
        if let Some(key) = self.reveal_pr.take() {
            tx.scroll_into_view(row_key(&key));
            return true;
        }
        if self.tab == Tab::Chat
            && let Some(chat) = self.chat_mut().filter(|chat| chat.scroll) {
                chat.scroll = false;
                tx.scroll_to_bottom_instant("conversation");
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

    fn watch_store(&self) {
        let Some(handle) = self.handle.clone() else { return };
        thread::spawn(move || {
            let mut seen = None;
            loop {
                thread::sleep(Duration::from_secs(2));
                let store = Store::load(&paths::store());
                let now = (store.finished.values().map(Vec::len).sum::<usize>(), store.running.clone());
                if seen.as_ref() != Some(&now) {
                    seen = Some(now);
                    handle.update(|app, _| app.adopt(store));
                }
            }
        });
    }

    /// Looks more often than at the reviews, so the log flows.
    fn watch_visual(&self) {
        let Some(handle) = self.handle.clone() else { return };
        thread::spawn(move || {
            let mut seen = None;
            let mut steps = 0;
            loop {
                thread::sleep(if steps > 0 { LINE_BY_LINE } else { Duration::from_millis(250) });
                let visual = visual_run::load(&paths::store());
                if seen.as_ref() != Some(&visual) {
                    seen = Some(visual.clone());
                    steps = Log::KEPT;
                }
                if steps > 0 {
                    steps -= 1;
                    handle.update(|app, tx| {
                        // No input caused this, so its motion would be skipped.
                        tx.animated();
                        app.take_visual(visual);
                    });
                }
            }
        });
    }

    fn watch_inbox(&mut self) {
        let Some(handle) = self.handle.clone() else { return };
        self.inbox_loading = Loading::Busy;
        let (commands, taken) = mpsc::channel();
        self.inbox_commands = Some(commands);
        thread::spawn(move || inbox::watch(taken, |update| handle.update(|app, _| app.take_update(update))));
    }

    fn take_update(&mut self, update: Update) {
        let awaited = self.inbox_loading == Loading::Busy;
        self.inbox_loading = if update.error.is_empty() { Loading::Ready } else { Loading::Failed(words::distinct_lines(&update.error)) };
        if update.rows.is_some() || update.error.is_empty() {
            self.inbox = update.rows.unwrap_or_default();
            self.count();
        }
        for alert in update.alerts {
            self.alert(&alert.key, &alert.text);
        }
        match self.pr.as_ref().map(|open| open.key.clone()) {
            None => self.show_first(),
            // You were looking at this PR in focused mode while its news came in.
            Some(key) if awaited && self.in_detail_mode() => self.mark(true, |row| row.key() == key),
            Some(_) => {}
        }
    }

    /// Says it in a notification, or in the window while you look at it.
    fn alert(&mut self, key: &PrKey, text: &str) {
        let title = self.inbox_pr(key).map_or_else(|| key.short(), |pr| pr.title.clone());
        if self.notifications_off || !notify::post(key, text, &title) {
            self.tell(format!("{text}: {title}"));
        }
    }

    fn tell_inbox(&mut self, command: inbox::Command) {
        let Some(commands) = &self.inbox_commands else { return };
        if commands.send(command).is_err() {
            self.fail("The inbox stopped, so it did not take that.".to_owned());
        }
    }

    /// Marks PRs here at once, then for the terminal and on GitHub.
    fn mark(&mut self, read: bool, which: impl Fn(&Row) -> bool) {
        let mut keys = Vec::new();
        for row in self.inbox.iter_mut().filter(|row| row.unread == read && which(row)) {
            row.unread = !read;
            if !read {
                row.hidden = false;
            }
            keys.push(row.key());
        }
        if !keys.is_empty() {
            self.tell_inbox(if read { inbox::Command::Read(keys) } else { inbox::Command::Unread(keys) });
        }
    }

    /// Moves a PR to the Hidden section at the bottom of the inbox, or restores it.
    pub fn set_hidden(&mut self, key: &PrKey, hidden: bool) {
        if self.inbox.iter().find(|row| row.key() == *key).is_none_or(|row| row.hidden == hidden) {
            return;
        }
        let next_selection = if hidden && self.chosen().as_ref() == Some(key) {
            let keys = self.shown_keys();
            let at = keys.iter().position(|k| k == key);
            let remaining: Vec<PrKey> = keys.into_iter().filter(|k| k != key).collect();
            at.and_then(|i| remaining.get(i).or_else(|| remaining.last()).cloned())
        } else {
            None
        };
        if let Some(row) = self.inbox.iter_mut().find(|row| row.key() == *key) {
            row.hidden = hidden;
            if hidden {
                row.unread = false;
            }
        }
        if hidden {
            self.ready_reviews.remove(key);
        }
        if self.hovered_row.as_ref() == Some(key) {
            self.hovered_row = None;
        }
        let keys = vec![key.clone()];
        self.tell_inbox(if hidden { inbox::Command::Hide(keys) } else { inbox::Command::Unhide(keys) });
        if let Some(next) = next_selection {
            self.show(next);
        }
    }

    /// Takes the latest state of every run, but only the next line of its output.
    fn take_visual(&mut self, mut visual: BTreeMap<PrKey, Status>) {
        let stopped: Vec<(PrKey, &str)> = visual.iter().filter(|(key, _)| self.capturing(key)).filter_map(|(key, status)| match status {
            Status::Running(_) => None,
            Status::Waiting(_) => Some((key.clone(), "The visual review needs you")),
            Status::Done => Some((key.clone(), "Your visual review is ready")),
        }).collect();
        for (key, status) in &mut visual {
            if let (Status::Running(latest), Some(Status::Running(shown))) = (status, self.store.visual.remove(key)) {
                *latest = shown.follow(latest);
            }
        }
        self.store.visual = visual;
        for (key, news) in stopped {
            self.cancelling.remove(&key);
            self.show_captures(&key);
            self.alert(&key, news);
        }
    }

    fn adopt(&mut self, mut store: Store) {
        let path = |store: &Store, key: &PrKey| store.newest(key).map(|saved| saved.base.clone());
        let newer = self.pr.as_ref().map(|open| open.key.clone()).filter(|key| path(&self.store, key) != path(&store, key));
        self.take_visual(mem::take(&mut store.visual));
        store.visual = mem::take(&mut self.store.visual);
        self.store = store;
        self.count();
        let busy = self.in_detail_mode() || self.posting.is_some() || self.pr.as_ref().is_some_and(|open| open.draft.is_some());
        if let Some(key) = newer {
            if busy && self.store.newest(&key).is_some() {
                self.ready_reviews.insert(key);
                self.tell("New review ready · Open it from the inbox.");
            } else if !busy {
                self.load(key);
            }
        }
    }

    fn count(&mut self) {
        self.tallies = self
            .inbox
            .iter()
            .filter_map(|row| Some((row.key(), self.store.newest(&row.key()).filter(|saved| saved.by_agent())?.findings().ok()?.tally())))
            .collect();
    }

    pub fn inbox_row(&self, key: &PrKey) -> Option<&Row> {
        self.inbox.iter().find(|row| row.key() == *key)
    }

    pub fn inbox_pr(&self, key: &PrKey) -> Option<&Pr> {
        self.inbox_row(key).map(|row| &row.pr)
    }

    /// Focused on findings walkthrough, changes, or screens — sidebar is hidden and arrow keys act there.
    /// When false (Overview), the 50/50 inbox+overview is shown and arrow keys always navigate the inbox.
    pub fn in_detail_mode(&self) -> bool {
        self.pr.is_some() && (self.tab != Tab::Findings || self.pr.as_ref().is_some_and(OpenPr::in_review))
    }

    pub fn shows_inbox(&self) -> bool {
        !self.in_detail_mode()
    }

    pub fn running(&self, key: &PrKey) -> bool {
        self.store.running.contains_key(key) || self.starting.contains(key)
    }

    /// The inbox as it is shown, in sections and order.
    pub fn groups(&self) -> Vec<(Group, Vec<Item>)> {
        let mut groups: BTreeMap<Group, Vec<Item>> = BTreeMap::new();
        for row in &self.inbox {
            let key = row.key();
            let group = if self.ready_reviews.contains(&key) {
                Group::Ready
            } else if self.running(&key) {
                Group::Reviewing
            } else if row.hidden {
                Group::Hidden
            } else {
                match row.section() {
                    Section::Review => Group::ToReview,
                    Section::Conversation => Group::Conversation,
                    Section::OnYours => Group::OnYours,
                    Section::Approved => Group::Approved,
                    Section::YoursToMove => Group::YoursToMove,
                }
            };
            let review_note = if group == Group::Reviewing {
                Some(self.progress(&key))
            } else if let Some(tally) = self.tallies.get(&key) {
                let note = tally_note(*tally);
                Some(if self.stale(&key) { "New commits".into() } else { note })
            } else {
                None
            };
            let item = Item {
                key,
                title: row.pr.title.clone(),
                who: row.who(),
                label: row.signal_label(),
                review_note,
                at: row.headline().and_then(|signal| signal.at),
                unread: row.unread,
                hidden: row.hidden,
                covered: row.is_covered(),
                bot: row.is_bot(),
                tone: row.tone(),
            };
            groups.entry(group).or_default().push(item);
        }
        groups.retain(|_, items| !items.is_empty());
        // Within each section, keep unread rows first (and bots last).
        for items in groups.values_mut() {
            items.sort_by_key(|item| (item.bot, !item.unread, item.covered));
        }
        groups.into_iter().collect()
    }

    /// The inbox, filtered by unread-only and search when active.
    pub fn shown_groups(&self) -> Vec<(Group, Vec<Item>)> {
        let mut groups = self.groups();
        if self.unread_only {
            for (group, items) in &mut groups {
                if !group.is_active_review() {
                    items.retain(|item| item.unread);
                }
            }
            groups.retain(|(_, items)| !items.is_empty());
        }
        if let Some(wanted) = self.wanted().filter(|_| !self.in_detail_mode()) {
            for (_, items) in &mut groups {
                items.retain(|item| contains(&format!("{} {} {} {}", item.title, item.key.short(), item.who, item.label), &wanted));
            }
            groups.retain(|(_, items)| !items.is_empty());
        }
        groups
    }

    fn wanted(&self) -> Option<String> {
        self.search.as_ref().map(|edit| edit.text.trim().to_owned()).filter(|text| !text.is_empty())
    }

    /// The files the changes list: all of them, or those the reader looks for.
    pub fn shown_files(&self) -> Vec<usize> {
        let files = self.pr.as_ref().map_or(&[][..], |open| open.diff.files());
        let wanted = self.wanted().filter(|_| self.in_detail_mode()).unwrap_or_default();
        (0..files.len()).filter(|&i| contains(files[i].path(), &wanted)).collect()
    }

    /// What a running review is doing.
    pub fn progress(&self, key: &PrKey) -> String {
        let running = self.store.running.get(key);
        match running.and_then(|running| running.passes.iter().rev().find(|(_, done)| !done)) {
            Some((pass, _)) => pass.clone(),
            None if running.is_some_and(|running| running.tools > 0) => "Reading the changes".into(),
            None => "Starting".into(),
        }
    }

    /// Whether commits were pushed after the PR's newest review.
    pub fn stale(&self, key: &PrKey) -> bool {
        let saved = self.pr.as_ref().filter(|open| &open.key == key).and_then(|open| open.review.as_ref()).or_else(|| self.store.newest(key));
        if let (Some(saved), Some(pr)) = (saved, self.inbox_pr(key))
            && !saved.meta.sha.is_empty() && !pr.head_sha.is_empty() {
                return saved.meta.sha != pr.head_sha;
            }
        let reviewed = saved.and_then(Saved::saved_at);
        let pushed = self.inbox_pr(key).and_then(|pr| pr.head_committed_at).map(SystemTime::from);
        matches!((reviewed, pushed), (Some(reviewed), Some(pushed)) if pushed > reviewed)
    }

    /// The PR the inbox's keys act on: the one shown, or the first that a search finds.
    pub fn chosen(&self) -> Option<PrKey> {
        let shown = self.pr.as_ref().map(|open| open.key.clone());
        if self.search.is_none() || self.in_detail_mode() {
            return shown;
        }
        let keys = self.shown_keys();
        shown.filter(|key| keys.contains(key)).or_else(|| keys.into_iter().next())
    }

    fn show_first(&mut self) {
        if let Some(key) = self.shown_keys().into_iter().next() {
            self.show(key);
        }
    }

    fn shown_keys(&self) -> Vec<PrKey> {
        self.shown_groups().into_iter().flat_map(|(_, items)| items).map(|item| item.key).collect()
    }

    /// Selects the PR in the 50/50 overview and marks it read.
    pub fn open(&mut self, key: PrKey) {
        if self.posting.is_some() { return }
        if self.ready_reviews.remove(&key) && self.pr.as_ref().is_some_and(|open| open.key == key && open.draft.is_none()) {
            self.load(key.clone());
        }
        self.go_in(key);
    }

    /// Shows the PR and marks it read.
    fn go_in(&mut self, key: PrKey) -> bool {
        let shown = self.show(key.clone());
        if shown {
            self.search = None;
            self.mark(true, |row| row.key() == key);
        }
        shown
    }

    /// Shows the PR beside the inbox. Text that is being written keeps its PR open.
    pub fn show(&mut self, key: PrKey) -> bool {
        if self.posting.is_some() { return false }
        let Some(open) = &self.pr else {
            self.load(key);
            return true;
        };
        if open.key == key {
            return true;
        }
        if open.draft.as_ref().is_some_and(|draft| !draft.edit.text.trim().is_empty()) {
            self.fail("Save or cancel your comment first.");
            return false;
        }
        self.load(key);
        true
    }

    fn load(&mut self, key: PrKey) {
        if let Err(error) = self.store.carry_flags(&key) {
            self.fail(format!("Your earlier flags were not copied: {error}"));
        }
        let review = self.store.newest(&key).cloned();
        self.open_review(key, review);
    }

    pub fn open_review(&mut self, key: PrKey, review: Option<Saved>) {
        let before = self.pr.take().filter(|open| open.key == key);
        let row = self.inbox_row(&key);
        let pr = row.map(|row| &row.pr);
        let mut open = OpenPr {
            title: pr.map(|pr| pr.title.clone()).or_else(|| review.as_ref().map(|saved| saved.meta.title.clone())).unwrap_or_default(),
            branch: pr.map(|pr| pr.branch.clone()).unwrap_or_default(),
            description: pr.map(|pr| pr.body.clone()).unwrap_or_default(),
            review: None,
            findings: Findings::default(),
            order: Vec::new(),
            cursor: 0,
            submitted: None,
            all_news: false,
            last_read: before.as_ref().map_or_else(|| row.and_then(|row| row.last_read), |open| open.last_read),
            why: true,
            whole_summary: false,
            show_previous: false,
            snippet: DiffState::new(Vec::new()),
            diff: DiffState::new(Vec::new()),
            diff_loading: Loading::Busy,
            file_names: Vec::new(),
            file: 0,
            seen: BTreeSet::new(),
            reveal: None,
            decided: Vec::new(),
            visual: None,
            can_run_visual: commands::has_visual_review(&paths::clone_of(&key.repo)),
            shot: 0,
            draft: None,
            key,
        };
        open.diff.set_mode(self.diff_mode);
        if let Some(saved) = review {
            let packet = saved.packet();
            if open.description.is_empty() {
                open.description = packet.description;
            }
            if !packet.diff.is_empty() {
                open.show_diff(&packet.diff);
            }
            if let Err(error) = open.show_review(saved) {
                self.fail(error);
            }
        }
        open.find_visual();
        self.menu = false;
        self.picker = None;
        self.posting = None;
        if before.is_none() {
            self.history.clear();
            self.tab = Tab::Findings;
        }
        let key = open.key.clone();
        self.pr = Some(open);
        self.background(|| thread::sleep(REST), move |app, ()| app.fetch(&key));
    }

    /// Gets what is not on this machine yet, once you rest on a PR.
    fn fetch(&mut self, key: &PrKey) {
        let Some(open) = self.open_mut(key) else { return };
        let needs_diff = open.diff_loading == Loading::Busy;
        self.load_pictures();
        if needs_diff {
            let (wanted, key) = (key.clone(), key.clone());
            self.background(move || commands::diff(&wanted), move |app, diff| {
                let Some(open) = app.open_mut(&key) else { return };
                match diff {
                    Ok(diff) => open.show_diff(&diff),
                    Err(error) => open.diff_loading = Loading::Failed(error),
                }
            });
        }
        if self.inbox_row(key).is_none() {
            let (wanted, key) = (key.clone(), key.clone());
            self.background(move || commands::details(&wanted), move |app, details| {
                let (Some(open), Ok(details)) = (app.open_mut(&key), details) else { return };
                (open.title, open.description, open.branch) = (details.title, details.body, details.branch);
                open.find_visual();
                app.load_pictures();
            });
        }
    }

    fn open_mut(&mut self, key: &PrKey) -> Option<&mut OpenPr> {
        self.pr.as_mut().filter(|open| open.key == *key)
    }

    pub fn picture(&self, picture: &Picture) -> Option<&Image> {
        self.pictures.get(&file_of(picture)?)
    }

    pub fn is_lost(&self, picture: &Picture) -> bool {
        file_of(picture).is_none_or(|file| self.lost.contains(&file) || self.pictures.get(&file).is_some_and(|image| image.error().is_some()))
    }

    /// Decodes the open PR's pictures, downloading the ones that are not cached yet.
    fn load_pictures(&mut self) {
        let Some(open) = &self.pr else { return };
        let mut missing = Vec::new();
        for picture in open.pictures() {
            match (file_of(&picture), picture) {
                (Some(path), Picture::Url(url)) if !path.exists() => missing.push((path, url)),
                (Some(path), _) => self.show_picture(path),
                (None, _) => {}
            }
        }
        for (path, url) in missing {
            self.background(move || commands::download(&url), |app, file| match file {
                Ok(path) => app.show_picture(path),
                Err(_) => {
                    app.lost.insert(path);
                }
            });
        }
    }

    fn show_picture(&mut self, path: PathBuf) {
        if let Some(images) = &self.images {
            self.pictures.entry(path).or_insert_with_key(|path| images.file(path, 0.0, 2.0));
        }
    }

    fn advance_inbox(&mut self, key: &PrKey, requests_only: bool) {
        self.go_to(Tab::Findings);
        self.change_pr(|open| open.choose(0));
        let rows: Vec<_> = self.shown_groups().into_iter().flat_map(|(group, rows)| rows.into_iter().map(move |row| (group, row))).collect();
        let start = rows.iter().position(|(_, row)| &row.key == key).map_or(0, |i| i + 1);
        let next = rows.iter().cycle().skip(start).take(rows.len()).find(|(group, row)| {
            &row.key != key && !row.hidden && ((*group == Group::ToReview && !row.covered) || (!requests_only && (*group == Group::Ready || row.unread && *group != Group::Reviewing)))
        });
        if let Some((_, row)) = next {
            self.show(row.key.clone());
            self.reveal_pr = Some(row.key.clone());
        }
    }

    pub fn start_review(&mut self, model: usize, instructions: String) {
        self.menu = false;
        self.model = model;
        let Some(key) = self.pr.as_ref().map(|open| open.key.clone()) else { return };
        let Some(model) = self.models.get(self.model).cloned() else { return };
        if self.running(&key) {
            return;
        }
        self.advance_inbox(&key, true);
        self.tell(format!("Reviewing {} with {}", key.short(), short_model(&model)));
        self.starting.insert(key.clone());
        let reviewed = key.clone();
        self.background(move || {
            commands::review(&reviewed, &model, &instructions)?;
            Ok(Store::load(&paths::store()))
        }, move |app, result: Result<Store, String>| {
            app.starting.remove(&key);
            match result {
                Ok(store) => {
                    app.adopt(store);
                    app.ready_reviews.insert(key.clone());
                    app.alert(&key, "Your review is ready");
                }
                Err(error) => app.fail(error),
            }
        });
    }

    fn pick_model(&mut self, tx: &mut Tx) {
        self.menu = false;
        self.picker = Some(ModelPicker { search: focused(String::new()), chosen: None });
        tx.focus("model-search", false);
        if self.catalog.is_empty() {
            self.catalog_loading = Loading::Busy;
        }
        self.background(commands::all_models, |app, listed| match listed {
            Ok(models) => (app.catalog, app.catalog_loading) = (models, Loading::Ready),
            Err(error) => app.catalog_loading = Loading::Failed(error),
        });
    }

    /// The models that have every word of the picker's search.
    pub fn found_models(&self) -> Vec<&str> {
        let Some(picker) = &self.picker else { return Vec::new() };
        self.catalog.iter().map(String::as_str).filter(|model| picker.search.text.split_whitespace().all(|word| contains(model, word))).collect()
    }

    /// The row of `found_models` that Enter takes.
    pub fn found_model(&self) -> usize {
        let chosen = self.picker.as_ref().and_then(|picker| picker.chosen.as_deref());
        self.found_models().iter().position(|model| Some(*model) == chosen).unwrap_or(0)
    }

    fn step_model(&mut self, step: Step, tx: &mut Tx) {
        let found = self.found_models();
        let Some(model) = found.get(step.from(self.found_model(), found.len())).map(|model| (*model).to_owned()) else { return };
        tx.scroll_into_view(model_key(&model));
        if let Some(picker) = &mut self.picker { picker.chosen = Some(model); }
    }

    /// Adds `model` to the listed ones. It answers the chat or takes the instructions being
    /// written, or else starts its review.
    pub fn use_model(&mut self, model: String, tx: &mut Tx) {
        self.picker = None;
        let at = self.models.iter().position(|listed| *listed == model).unwrap_or_else(|| {
            self.models.push(model);
            self.models.len() - 1
        });
        if self.tab == Tab::Chat {
            self.run(Action::Model(at), tx);
            tx.focus("question", false);
        } else if self.pr.as_ref().is_some_and(|open| open.draft.is_some()) {
            self.run(Action::Model(at), tx);
            tx.focus("draft", false);
        } else {
            self.start_review(at, String::new());
        }
    }

    pub fn chat_mut(&mut self) -> Option<&mut Chat> {
        self.chats.get_mut(&self.pr.as_ref()?.key)
    }

    pub fn send(&mut self) {
        let Some(key) = self.chosen() else { return };
        let Some(chat) = self.chats.get_mut(&key) else { return };
        let Some(model) = self.models.get(chat.model).cloned() else { return };
        let question = chat.input.text.trim().to_owned();
        if question.is_empty() || chat.waiting.is_some() { return }
        chat.waiting = Some(question.clone());
        chat.input = focused(String::new());
        chat.error = None;
        chat.scroll = true;
        let session = chat.session.clone();
        let wanted = key.clone();
        self.background(move || commands::ask(&wanted, &model, &question, session.as_deref()), move |app, result| {
            let Some(chat) = app.chats.get_mut(&key) else { return };
            let Some(question) = chat.waiting.take() else { return };
            match result {
                Ok(reply) => {
                    chat.session = Some(reply.session);
                    chat.messages.push((question, reply.answer));
                }
                Err(error) => {
                    chat.error = Some(error);
                    if chat.input.text.is_empty() {
                        chat.input = focused(question);
                    } else {
                        chat.error = Some(format!("{} · {question}", chat.error.take().unwrap_or_default()));
                    }
                }
            }
            chat.scroll = true;
        });
    }

    /// Picks one of the overview's choices and does it.
    pub fn choose(&mut self, choice: Choice, tx: &mut Tx) {
        if let Some(key) = self.pr.as_ref().map(|open| open.key.clone()) {
            self.ready_reviews.remove(&key);
            self.mark(true, |row| row.key() == key);
        }

        if let Some(action) = choice.action() {
            return self.run(action, tx);
        }
        match choice {
            Choice::Progress => tx.scroll_into_view("review-progress"),
            Choice::Signal(index) => {
                let Some(key) = self.pr.as_ref().map(|open| open.key.clone()) else { return };
                let url = self.inbox_row(&key).and_then(|row| row.signals.get(index)).map(|signal| signal.url.clone());
                let _ = tx.open_url(&url.filter(|url| !url.is_empty()).unwrap_or_else(|| key.url()));
            }
            Choice::AllNews => {
                self.change_pr(|open| open.all_news = true);
            }
            Choice::Findings => self.change_pr(OpenPr::start_review_walkthrough),
            Choice::Review(model) => self.start_review(model, String::new()),
            _ => self.write(Target::Instructions, tx),
        }
    }

    /// Whether a visual review of this PR is going on.
    pub fn capturing(&self, key: &PrKey) -> bool {
        matches!(self.store.visual.get(key), Some(Status::Running(_)))
    }

    pub fn start_visual_review(&mut self) {
        let Some(model) = self.models.get(self.model).cloned() else { return };
        self.run_visual_review(Start::New { model });
    }

    fn run_visual_review(&mut self, start: Start) {
        let Some(key) = self.chosen().filter(|key| !self.capturing(key)) else { return };
        self.store.visual.insert(key.clone(), Status::Running(Log::default()));
        self.background(move || (commands::visual_review(&key, start), Store::load(&paths::store())), |app, (result, store)| {
            app.adopt(store);
            if let Err(error) = result {
                app.fail(error);
            }
        });
    }

    /// Shows a PR's new screens. A run writes over the files of the one before it.
    fn show_captures(&mut self, key: &PrKey) {
        let captures = paths::clone_of(&key.repo).join(".reviews");
        self.pictures.retain(|path, image| {
            let old = path.starts_with(&captures);
            if let Some(images) = self.images.as_ref().filter(|_| old) {
                images.evict(image.id());
            }
            !old
        });
        if let Some(open) = self.open_mut(key) {
            open.find_visual();
        }
        self.load_pictures();
    }

    pub fn cancel_visual_review(&mut self) {
        let Some(key) = self.chosen().filter(|key| self.capturing(key)) else { return };
        if self.cancelling.insert(key.clone()) {
            self.background(move || (visual_run::cancel(&paths::store(), &key), key), |app, (result, key)| {
                if let Err(error) = result {
                    app.cancelling.remove(&key);
                    app.fail(format!("The visual review was not cancelled: {error}"));
                }
            });
        }
    }

    pub fn reload(&mut self) {
        self.inbox_loading = Loading::Busy;
        self.tell_inbox(inbox::Command::Reload);
        if let Some(open) = &mut self.pr {
            open.find_visual();
        }
        self.lost.clear();
        self.pictures.retain(|_, image| image.error().is_none());
        self.load_pictures();
    }

    /// Has an agent check the flags it has not seen yet.
    pub fn check_flags(&mut self) {
        let Some(open) = &self.pr else { return };
        let Some(saved) = open.review.clone().filter(|_| open.unchecked() > 0) else { return };
        let key = open.key.clone();
        if !self.checking.insert(key.clone()) {
            return;
        }
        let file = saved.file("findings");
        self.background(move || crate::verify::verify(&file), move |app, result| {
            app.checking.remove(&key);
            let shown = app.open_mut(&key).filter(|open| open.review.as_ref().is_some_and(|shown| shown.base == saved.base));
            let reloaded = shown.map_or(Ok(()), |open| open.show_review(saved));
            if let Err(error) = result.and(reloaded) {
                app.fail(format!("Your flags were not all checked: {error}"));
            }
        });
    }

    pub fn read(&mut self, row: usize) {
        self.go_to(Tab::Findings);
        if let Some(open) = &mut self.pr {
            open.choose(row);
        }
    }

    /// Marks the chosen finding in place. The same decision again takes it back.
    pub fn decide(&mut self, decision: Decision) {
        let Some(index) = self.pr.as_ref().and_then(OpenPr::current) else { return };
        self.decide_at(index, decision);
    }

    /// Toggles a finding's decision in place (e.g. from the review summary).
    pub fn decide_at(&mut self, index: usize, decision: Decision) {
        let Some(open) = &mut self.pr else { return };
        if open.submitted.is_some() { return }
        let Some(finding) = open.findings.findings.get(index) else { return };
        let was = finding.decision;
        if was == Some(Decision::Posted) {
            return;
        }
        let next = if was == Some(decision) { None } else { Some(decision) };
        if let Err(error) = open.set_decision(index, next) {
            return self.fail(error);
        }
        open.decided.push((index, was));
    }

    fn undo(&mut self) {
        let Some(open) = &mut self.pr else { return };
        let Some((index, was)) = open.decided.pop() else { return };
        if let Err(error) = open.set_decision(index, was) {
            open.decided.push((index, was));
            return self.fail(error);
        }
        if let Some(at) = open.order.iter().position(|&i| i == index) {
            open.choose(at + 1);
        }
    }

    /// Opens the changes at the chosen finding.
    pub fn show_in_changes(&mut self) {
        let Some(open) = &mut self.pr else { return };
        let Some((file, at)) = open.current().and_then(|i| open.place(i)) else { return };
        open.show_file(file);
        open.diff.set_cursor(Some(DiffLine { file, at }));
        open.reveal = Some(at);
        self.go_to(Tab::Changes);
    }

    pub fn write(&mut self, target: Target, tx: &mut Tx) {
        let Some(open) = &mut self.pr else { return };
        let text = match target {
            Target::Comment(index) => open.findings.findings[index].comment.clone(),
            Target::Lines(range) if range.end.side == Side::Old || range.start.side == Side::Old => {
                return self.fail("GitHub only takes comments from Sift on lines of the new version.");
            }
            Target::Lines(_) | Target::Shot(_) | Target::Instructions | Target::Answer => String::new(),
        };
        let base = open.review.as_ref().map(|saved| saved.base.clone());
        let text = self.drafts.iter().position(|(key, review, kind, _)| *key == open.key && *review == base && *kind == target)
            .map_or(text, |i| self.drafts.remove(i).3);
        open.draft = Some(Draft { target, edit: focused(text), saving: false });
        open.annotate();
        tx.focus("draft", false);
    }

    pub fn drop_draft(&mut self) {
        if let Some(open) = &mut self.pr {
            open.draft = None;
            open.annotate();
        }
    }

    fn keep_rewrite(&mut self, index: usize) {
        if self.pr.as_ref().is_some_and(|open| open.findings.findings[index].decision != Some(Decision::Keep)) {
            self.decide_at(index, Decision::Keep);
        }
        let Some(open) = &mut self.pr else { return };
        if open.findings.findings[index].decision == Some(Decision::Keep) {
            let at = (open.cursor..open.order.len()).chain(0..open.cursor)
                .find(|&at| open.findings.findings[open.order[at]].decision.is_none());
            open.choose(at.unwrap_or(open.order.len()) + 1);
        }
    }

    pub fn save_draft(&mut self) {
        let Some(open) = &mut self.pr else { return };
        let Some(draft) = open.draft.as_mut().filter(|draft| !draft.saving) else { return };
        let comment = draft.edit.text.trim().to_owned();
        if comment.is_empty() {
            return;
        }
        if let Target::Comment(index) = draft.target {
            let saved = open.review.as_ref().map_or(Ok(()), |saved| saved.set(index, "comment", &comment));
            return match saved {
                Ok(()) => {
                    open.findings.findings[index].comment = comment;
                    self.drop_draft();
                    self.keep_rewrite(index);
                }
                Err(error) => self.fail(format!("The comment was not saved: {error}")),
            };
        }
        let target = draft.target;
        if target == Target::Instructions {
            self.drop_draft();
            return self.start_review(self.model, comment);
        }
        if target == Target::Answer {
            self.drop_draft();
            return self.run_visual_review(Start::Reply(comment));
        }
        draft.saving = true;
        let flag = open.flag(target, comment);
        let key = open.key.clone();
        if let Some(saved) = open.review.clone() {
            let result = saved.add(&flag).map_err(|error| error.to_string()).and_then(|()| open.show_review(saved));
            return self.flagged(result);
        }
        let wanted = key.clone();
        self.background(move || commands::save_flag(&wanted, &flag), move |app, result| {
            app.store = Store::load(&paths::store());
            let saved = app.store.newest(&key).cloned();
            let Some(open) = app.open_mut(&key) else { return };
            let shown = result.and_then(|()| saved.map_or(Ok(()), |saved| open.show_review(saved)));
            app.flagged(shown);
        });
    }

    fn flagged(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.drop_draft();
                self.tell("Flagged. It is in your findings.");
            }
            Err(error) => {
                if let Some(draft) = self.pr.as_mut().and_then(|open| open.draft.as_mut()) {
                    draft.saving = false;
                }
                self.fail(format!("The flag was not saved: {error}"));
            }
        }
    }

    pub fn ask_to_post(&mut self) {
        let Some(open) = &self.pr else { return };
        if open.submitted.is_some() { return }
        let head = self.inbox_pr(&open.key).map(|pr| pr.head_sha.clone()).filter(|sha| !sha.is_empty())
            .or_else(|| open.review.as_ref().map(|saved| saved.meta.sha.clone())).unwrap_or_default();
        let confirm_change = self.stale(&open.key);
        let submission = if open.picks().is_empty() { Submission::Approve } else { Submission::Comment };
        self.posting = Some(PostDialog { head, confirm_change, retry: None, submission, message: focused(String::new()), sending: false, error: None });
    }

    pub fn post(&mut self) {
        let Some(submission) = self.posting.as_ref().map(|dialog| dialog.submission) else { return };
        self.post_as(submission);
    }

    pub fn post_pending(&mut self) {
        self.post_as(Submission::Pending);
    }

    fn post_as(&mut self, submission: Submission) {
        let (Some(open), Some(dialog)) = (&self.pr, &mut self.posting) else { return };
        if dialog.sending { return }
        let current = self.inbox.iter().find(|row| row.key() == open.key).map(|row| &row.pr.head_sha);
        if let Some(head) = current.filter(|head| !head.is_empty() && **head != dialog.head) {
            dialog.head.clone_from(head);
            dialog.confirm_change = true;
        }
        if dialog.confirm_change {
            dialog.confirm_change = false;
            dialog.error = Some(format!("New commits arrived. Submit again to confirm posting against {:.7}.", dialog.head));
            return;
        }
        let picks = open.picks();
        let findings_file = open.review.as_ref().map(|saved| saved.file("findings")).unwrap_or_default();
        if picks.is_empty() && submission != Submission::Approve {
            return;
        }
        dialog.sending = true;
        dialog.error = None;
        let post = Post { retry: dialog.retry.clone(), head: dialog.head.clone(), key: open.key.clone(), findings_file, picks, submission, message: dialog.message.text.trim().into() };
        let key = open.key.clone();
        self.background(move || commands::post(&post), move |app, result| app.finish_post(&key, submission, result));
    }

    fn finish_post(&mut self, key: &PrKey, submission: Submission, result: Result<commands::Posted, String>) {
        let posted = match result {
            Ok(posted) if posted.retry.is_some() => {
                if let Some(dialog) = &mut self.posting {
                    dialog.sending = false;
                    dialog.retry = posted.retry;
                    dialog.error = Some(posted.message);
                }
                return;
            }
            Ok(posted) => posted,
            Err(error) => {
                if let Some(dialog) = &mut self.posting {
                    dialog.sending = false;
                    dialog.error = Some(error);
                }
                return;
            }
        };
        let Some(dialog) = self.posting.take() else { return };
        let Some(open) = self.open_mut(key) else { return };
        let mut failure = None;
        for position in posted.posted.iter().chain(&posted.skipped) {
            if let Some(index) = position.checked_sub(1)
                && let Err(error) = open.set_decision(index, Some(Decision::Posted)) {
                    failure = Some(error);
                }
        }
        open.decided.clear();
        if posted.submitted {
            let action = if submission == Submission::Approve { "Approved" } else { "Commented" };
            let status = format!("{action} · {:.7}", dialog.head);
            if let Some(saved) = &open.review
                && let Err(error) = std::fs::write(saved.file("submitted"), &status) {
                    failure = Some(error.to_string());
                }
            open.submitted = Some(status);
        }
        self.advance_inbox(key, false);
        self.count();
        let summary = post_summary(key, submission, &posted);
        if let Some(error) = failure {
            self.fail(format!("{summary} Local save failed: {error}"));
        } else {
            self.tell(summary);
        }
    }

    /// One step out: dialog → draft → tab → review walkthrough → 50/50 inbox+overview.
    pub fn back(&mut self) {
        if self.picker.take().is_some() { return }
        if let Some(dialog) = &self.posting {
            if !dialog.sending { self.posting = None; }
            return;
        }
        let Some(open) = &mut self.pr else { return };
        if let Some(draft) = &open.draft {
            if draft.saving { return }
            self.drafts.push((open.key.clone(), open.review.as_ref().map(|saved| saved.base.clone()), draft.target, draft.edit.text.clone()));
            self.drop_draft();
        } else if self.tab != Tab::Findings {
            self.tab = self.history.pop().unwrap_or(Tab::Findings);
            self.menu = false;
        } else if open.in_review() {
            open.choose(0);
        }
    }

    fn go_to(&mut self, tab: Tab) {
        if let Some(key) = self.pr.as_ref().map(|open| open.key.clone()) {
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
        if self.notice.take_if(|notice| !notice.failed || name == "esc").is_some_and(|notice| notice.failed) {
            return true;
        }
        if let Some(binding) = keys::active(self).into_iter().find(|binding| binding.keys.contains(&&*name)) {
            if !matches!(binding.action, Action::Next | Action::Previous | Action::First | Action::Last | Action::Decide(_) | Action::Undo) {
                tx.instant();
            }
            self.run(binding.action, tx);
            return true;
        }
        self.tab == Tab::Changes && !self.is_writing() && self.pr.as_mut().is_some_and(|open| open.diff.key(ev, tx))
    }

    fn is_writing(&self) -> bool {
        self.search.is_some() || self.posting.is_some() || self.pr.as_ref().is_some_and(|open| open.draft.is_some())
    }

    pub fn run(&mut self, action: Action, tx: &mut Tx) {
        if matches!(action, Action::Chat | Action::View(_) | Action::Reviews) && self.pr.as_ref().is_some_and(|open| open.draft.is_some()) {
            self.back();
            if self.pr.as_ref().is_some_and(|open| open.draft.is_some()) { return }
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
                tx.focus("search", false);
            }
            Action::EndFind => {
                self.search = None;
                if let Some(key) = self.search_origin.take() {
                    tx.scroll_into_view(row_key(&key));
                    self.show(key);
                }
            }
            Action::Reviews => {
                self.go_to(Tab::Findings);
                if let Some(open) = &mut self.pr {
                    open.choose(0);
                }
                self.menu = true;
            }
            Action::Instruct => {
                self.go_to(Tab::Findings);
                if let Some(open) = &mut self.pr {
                    open.choose(0);
                }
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
                self.chats.entry(key).or_insert_with(|| Chat {
                    input: focused(String::new()), model: self.model, messages: vec![], waiting: None, error: None, session: None, scroll: true,
                });
                self.go_to(Tab::Chat);
                tx.focus("question", false);
            }
            Action::Send => self.send(),
            Action::MarkRead(read) => {
                let chosen = self.chosen();
                self.mark(read, |row| Some(row.key()) == chosen);
            }
            Action::ReadAll => self.mark(true, |_| true),
            Action::Hide(hidden) => {
                if let Some(key) = self.chosen() {
                    self.set_hidden(&key, hidden);
                    if !hidden {
                        tx.scroll_into_view(row_key(&key));
                    }
                }
            }
            Action::UnreadOnly => {
                self.unread_only = !self.unread_only;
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
                    dialog.submission = submission;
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
            Action::Compare => self.compare = if self.compare == Compare::Slider { Compare::Both } else { Compare::Slider },
            Action::SlideLeft => self.split = (self.split - SLIDE).max(0.0),
            Action::SlideRight => self.split = (self.split + SLIDE).min(1.0),
            Action::VisualReview => self.start_visual_review(),
            Action::CancelVisual => self.cancel_visual_review(),
            Action::Answer => self.write(Target::Answer, tx),
            Action::View(tab) => self.go_to(tab),
            Action::GitHub => {
                if let Some(key) = self.chosen() {
                    let news = self.inbox_row(&key).and_then(|row| row.headline()).map(|signal| signal.url.clone());
                    let _ = tx.open_url(&news.filter(|url| !url.is_empty()).unwrap_or_else(|| key.url()));
                }
            }
            Action::AllowNotifications => {
                if let Err(error) = rune_notify::open_settings() {
                    self.fail(format!("System Settings did not open: {error}"));
                }
            }
            Action::Refresh => self.reload(),
            Action::Keys => self.key_sheet = !self.key_sheet,
        }
    }

    fn change_pr(&mut self, change: impl FnOnce(&mut OpenPr)) {
        if let Some(open) = &mut self.pr {
            change(open);
        }
    }

    /// Moves along whatever the screen lists: inbox in Overview mode, findings/changes/screens in detail mode.
    fn step(&mut self, step: Step, tx: &mut Tx) {
        if !self.in_detail_mode() {
            let keys = self.shown_keys();
            let at = self.chosen().and_then(|chosen| keys.iter().position(|key| *key == chosen)).unwrap_or(0);
            if let Some(key) = keys.get(step.from(at, keys.len())) {
                self.show(key.clone());
                tx.scroll_into_view(row_key(key));
            }
            return;
        }
        match (self.tab, step) {
            (Tab::Changes, Step::Next) if self.search.is_none() => return self.press_in_diff(Key::Down, tx),
            (Tab::Changes, Step::Previous) if self.search.is_none() => return self.press_in_diff(Key::Up, tx),
            (Tab::Changes, _) => return self.turn_file(step, tx),
            _ => {}
        }
        let Some(open) = &mut self.pr else { return };
        match self.tab {
            Tab::Findings => {
                if !open.order.is_empty() {
                    let count = open.order.len() + 1; // findings 1..=N plus summary N+1
                    let at = open.cursor.saturating_sub(1);
                    open.choose(step.from(at, count) + 1);
                }
            }
            Tab::Screens => {
                open.shot = step.from(open.shot, open.shots().len());
                tx.scroll_into_view(format!("shot-{}", open.shot));
            }
            Tab::Changes | Tab::Chat => {}
        }
    }

    /// Jumps to the next or previous unread PR in the inbox, wrapping around (matching terminal `shift+↑`/`shift+↓`).
    fn step_unread(&mut self, delta: isize, tx: &mut Tx) {
        let items: Vec<Item> = self.shown_groups().into_iter().flat_map(|(_, items)| items).collect();
        let n = items.len();
        if n == 0 {
            return;
        }
        let at = self.chosen().and_then(|chosen| items.iter().position(|item| item.key == chosen)).unwrap_or(0);
        let mut next = at;
        for _ in 0..n {
            next = (next as isize + delta).rem_euclid(n as isize) as usize;
            if items[next].unread {
                let key = items[next].key.clone();
                self.show(key.clone());
                tx.scroll_into_view(row_key(&key));
                return;
            }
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
            if self.pr.as_ref().is_some_and(|open| open.findings.tally().undecided > 0) {
                return self.change_pr(OpenPr::start_review_walkthrough);
            }
            return self.ask_to_post();
        }
        let Some(key) = self.chosen() else { return };
        self.open(key);
        let Some(choice) = choices::chosen(self) else { return };
        match choice {
            Choice::Review(_) | Choice::Reviews => {
                if let Some(model) = self.pr.as_ref().and_then(|open| open.review.as_ref()).and_then(|saved| self.models.iter().position(|model| *model == saved.meta.model)) {
                    self.model = model;
                }
                self.menu = true;
            }
            other => self.choose(other, tx),
        }
    }

    fn turn_file(&mut self, step: Step, tx: &mut Tx) {
        let files = self.shown_files();
        let Some(open) = &mut self.pr else { return };
        let to = files.iter().position(|&file| file == open.file).map_or(0, |at| step.from(at, files.len()));
        if let Some(&file) = files.get(to) {
            open.show_file(file);
            tx.scroll_into_view(format!("file-{file}"));
        }
    }

    fn next_finding(&mut self, step: Step) {
        let Some(open) = &mut self.pr else { return };
        let placed: Vec<usize> = (1..=open.order.len()).filter(|&row| open.finding_at(row).is_some_and(|index| open.place(index).is_some())).collect();
        let at = placed.iter().position(|&row| row == open.cursor);
        // The first press shows the chosen finding, if the changes are somewhere else.
        let to = at.map_or(0, |at| if open.current().is_some_and(|index| open.shows_finding(index)) { step.from(at, placed.len()) } else { at });
        if let Some(&row) = placed.get(to) {
            open.choose(row);
            self.show_in_changes();
        }
    }

    fn press_in_diff(&mut self, key: Key, tx: &mut Tx) {
        let Some(open) = &mut self.pr else { return };
        if let DiffAction::Comment(range) = open.diff.handle_key(&KeyEvent { key, mods: Mods::default() }, tx) {
            self.write(Target::Lines(range), tx);
        }
    }

    fn flag_chosen(&mut self, tx: &mut Tx) {
        match &self.pr {
            Some(open) if self.tab == Tab::Screens => self.write(Target::Shot(open.shot), tx),
            Some(open) if !open.has_line() => self.tell("Choose a line with ↓ and ↑ first. Shift selects several."),
            _ => self.press_in_diff(Key::Enter, tx),
        }
    }
}

impl OpenPr {
    fn show_diff(&mut self, patch: &str) {
        let mode = self.diff.mode();
        self.diff = DiffState::new(parse(patch));
        self.diff.set_mode(mode);
        let paths: Vec<&str> = self.diff.files().iter().map(|file| file.path()).collect();
        self.file_names = file_names(&paths).into_iter().map(str::to_owned).collect();
        self.diff_loading = Loading::Ready;
        self.seen.clear();
        self.show_file(0);
        self.choose(self.cursor);
        self.annotate();
    }

    pub fn show_file(&mut self, file: usize) {
        self.file = file;
        self.seen.insert(file);
        self.diff.show_only(Some(file));
    }

    fn show_review(&mut self, saved: Saved) -> Result<(), String> {
        self.findings = saved.findings()?;
        self.submitted = std::fs::read_to_string(saved.file("submitted")).ok();
        self.review = Some(saved);
        let findings = &self.findings.findings;
        self.order = (0..findings.len()).collect();
        self.order.sort_by_key(|&i| (!self.findings.reopened(&findings[i]), findings[i].flag.is_none(), findings[i].severity.clone()));
        self.choose(self.cursor);
        self.annotate();
        Ok(())
    }

    pub fn is_overview(&self) -> bool {
        self.cursor == 0
    }

    pub fn in_review(&self) -> bool {
        self.cursor > 0
    }

    pub fn is_summary(&self) -> bool {
        self.cursor == self.order.len() + 1
    }

    pub fn can_undo(&self) -> bool {
        !self.decided.is_empty()
    }

    /// The finding that row `row` lists, as a position in `findings`.
    pub fn finding_at(&self, row: usize) -> Option<usize> {
        self.order.get(row.checked_sub(1)?).copied()
    }

    pub fn current(&self) -> Option<usize> {
        self.finding_at(self.cursor)
    }

    /// Whether a line of the changes is chosen, to flag it.
    pub fn has_line(&self) -> bool {
        self.diff.cursor().is_some()
    }

    /// Moves into the step-by-step findings walkthrough, starting at the first undecided finding.
    pub fn start_review_walkthrough(&mut self) {
        if self.submitted.is_some() {
            return self.choose(self.order.len() + 1);
        }
        let undecided = self.order.iter().position(|&index| self.findings.findings[index].decision.is_none());
        self.choose(undecided.unwrap_or(self.order.len()) + 1);
    }

    /// Whether the signal came after you last read the PR.
    pub fn is_news(&self, signal: &Signal) -> bool {
        signal.at > self.last_read
    }

    /// Names the scroller of the chosen row's page, so that keys can scroll it.
    pub fn page_key(&self) -> String {
        let name = if self.is_summary() {
            "summary".into()
        } else {
            self.current().map_or_else(|| "overview".into(), |index| index.to_string())
        };
        format!("page-{}-{name}", self.key.number)
    }

    pub fn choose(&mut self, row: usize) {
        let max_row = self.order.len() + 1;
        self.cursor = row.min(max_row);
        let cut = self.current().and_then(|i| {
            let (file, at) = self.place(i)?;
            let first = self.findings.findings[i].start_line.unwrap_or(at.line);
            snippet::around(&self.diff.files()[file], first, at.line)
        });
        let wraps = cut.as_ref().is_none_or(snippet::wraps);
        self.snippet = DiffState::new(cut.into_iter().collect());
        self.snippet.set_wrap(wraps);
    }

    fn set_decision(&mut self, index: usize, decision: Option<Decision>) -> Result<(), String> {
        let Some(finding) = self.findings.findings.get_mut(index) else { return Ok(()) };
        let saved = self.review.as_ref().map_or(Ok(()), |saved| saved.set(index, "decision", decision));
        saved.map_err(|error| format!("Your decision was not saved: {error}"))?;
        finding.decision = decision;
        Ok(())
    }

    fn annotate(&mut self) {
        let placed = self.order.iter().enumerate().filter_map(|(row, &i)| self.place(i).map(|(file, at)| Annotation::new(file, at, (row + 1).to_string())));
        let mut notes: Vec<Annotation> = placed.collect();
        if let Some(Draft { target: Target::Lines(range), .. }) = &self.draft {
            let last = if range.end.line > range.start.line { range.end } else { range.start };
            notes.push(Annotation::new(range.file, last, DRAFT));
        }
        self.diff.set_annotations(notes);
    }

    /// The finding's line, when the diff shows it.
    pub fn place(&self, finding: usize) -> Option<(usize, LineRef)> {
        let finding = self.findings.findings.get(finding)?;
        let file = self.diff.file_index(&finding.file)?;
        let at = LineRef::new(Side::New, finding.line);
        self.diff.line_text(file, at).map(|_| (file, at))
    }

    fn flag(&self, target: Target, comment: String) -> Finding {
        let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos().to_string();
        let mut flag = Finding {
            file: String::new(),
            line: 0,
            start_line: None,
            anchor: String::new(),
            category: "bug".into(),
            severity: "P2".into(),
            title: headline(&comment),
            comment,
            detail: String::new(),
            verification: Vec::new(),
            decision: Some(Decision::Keep),
            flag: Some(id),
            screen: None,
            pictures: Vec::new(),
        };
        match target {
            Target::Lines(range) => {
                let (first, last) = (range.start.line.min(range.end.line), range.start.line.max(range.end.line));
                flag.file = self.diff.files()[range.file].path().to_owned();
                flag.line = last;
                flag.start_line = (first < last).then_some(first);
                flag.anchor = self.diff.line_text(range.file, LineRef::new(Side::New, last)).unwrap_or_default().to_owned();
            }
            Target::Shot(index) => {
                if let Some(shot) = self.shots().get(index) {
                    flag.screen = Some(format!("{} › {}", shot.screen, shot.state));
                    flag.pictures = [("Before", &shot.before), ("After", &shot.after)].into_iter().filter_map(|(label, picture)| attached(label, picture.as_ref()?)).collect();
                }
            }
            Target::Comment(_) | Target::Instructions | Target::Answer => {}
        }
        flag
    }

    pub fn is_split(&self) -> bool {
        self.diff.mode() == DiffMode::Split
    }

    fn shows_finding(&self, finding: usize) -> bool {
        self.place(finding).is_some_and(|(file, _)| file == self.file)
    }

    pub fn unchecked(&self) -> usize {
        self.findings.findings.iter().filter(|finding| finding.is_unchecked()).count()
    }

    pub fn picks(&self) -> Vec<usize> {
        let kept = |(i, finding): (usize, &Finding)| (finding.decision == Some(Decision::Keep)).then_some(i);
        self.findings.findings.iter().enumerate().filter_map(kept).collect()
    }

    pub fn shots(&self) -> &[Shot] {
        self.visual.as_ref().map_or(&[], |run| &run.shots)
    }

    fn find_visual(&mut self) {
        self.visual = visual::find(&paths::clone_of(&self.key.repo), self.key.number, &self.branch, &self.description);
        self.shot = self.shot.min(self.shots().len().saturating_sub(1));
    }

    fn pictures(&self) -> Vec<Picture> {
        let shots = self.shots().iter().flat_map(|shot| [shot.before.clone(), shot.after.clone()]).flatten();
        let links = self.description.split(['(', ')', '"', ' ', '\n']).filter(|part| commands::attachment_file(part).is_some());
        let flagged = self.findings.findings.iter().flat_map(|finding| &finding.pictures).map(|picture| Picture::File(picture.file.clone()));
        shots.chain(links.map(|url| Picture::Url(url.into()))).chain(flagged).collect()
    }
}

/// The id of the annotation that holds the text being written.
pub const DRAFT: &str = "draft";

fn file_of(picture: &Picture) -> Option<PathBuf> {
    match picture {
        Picture::File(path) => Some(path.clone()),
        Picture::Url(url) => commands::attachment_file(url),
    }
}

fn attached(label: &str, picture: &Picture) -> Option<Attached> {
    let url = match picture {
        Picture::Url(url) => Some(url.clone()),
        Picture::File(_) => None,
    };
    Some(Attached { label: label.into(), file: file_of(picture)?, url })
}

/// The inbox row of a PR.
pub fn row_key(key: &PrKey) -> String {
    format!("pr-{}-{}", key.repo, key.number)
}

fn focused(text: String) -> TextEdit {
    let mut edit = TextEdit::new(text);
    edit.focused = true;
    edit
}

fn contains(text: &str, wanted: &str) -> bool {
    text.to_lowercase().contains(&wanted.to_lowercase())
}

pub fn model_key(model: &str) -> String {
    format!("model-{model}")
}

/// `claude-agent/opus#high` reads as `opus high`.
pub fn short_model(model: &str) -> String {
    model.rsplit('/').next().unwrap_or(model).replace('#', " ")
}

/// Between the lines of a visual review's output that came together.
const LINE_BY_LINE: Duration = Duration::from_millis(80);

/// How long to stay on a PR before its changes and pictures are fetched.
const REST: Duration = Duration::from_millis(250);

/// How much of the screen one key press slides.
const SLIDE: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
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

fn tally_note(tally: Tally) -> String {
    let Tally { total, undecided, kept } = tally;
    match (total, undecided, kept) {
        (0, ..) => "Nothing found".into(),
        (1, 1, _) => "1 finding".into(),
        _ if undecided == total => format!("{total} findings"),
        (_, 1.., _) => format!("{undecided} of {total} left"),
        (_, 0, 1..) => format!("{kept} to post"),
        _ => "Done".into(),
    }
}

fn post_summary(key: &PrKey, submission: Submission, posted: &commands::Posted) -> String {
    let n = posted.posted.len();
    let skipped = posted.skipped.len();
    let comments = |c| if c == 1 { "1 comment".to_owned() } else { format!("{c} comments") };
    let base = match (submission, n) {
        (Submission::Approve, 0) => format!("Approved {}.", key.short()),
        (Submission::Approve, n) => format!("Approved {} with {}.", key.short(), comments(n)),
        (Submission::Pending, n) if n > 0 => format!("Added {} to your pending review on {}.", comments(n), key.short()),
        (Submission::Comment, n) if n > 0 => format!("Posted {} to {}.", comments(n), key.short()),
        _ => posted.message.lines().find(|line| !line.trim().is_empty()).unwrap_or("Review updated.").trim().to_owned(),
    };
    if skipped > 0 { format!("{base} ({skipped} already on GitHub)") } else { base }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visual_review_says_once_that_it_stopped_and_takes_a_reply() {
        let (key, other) = (PrKey::new("o/r", 1), PrKey::new("o/r", 2));
        let store = |status: Status| Store { visual: [(key.clone(), status), (other.clone(), Status::Waiting("old".into()))].into(), ..Store::default() };
        for (status, news) in [
            (Status::Running(Log::default()), None),
            (Status::Waiting("Stop it?".into()), Some("The visual review needs you: t")),
            (Status::Done, Some("Your visual review is ready: t")),
        ] {
            let mut app = inbox_of(1);
            app.notifications_off = true;
            app.start_visual_review();
            assert!(app.capturing(&key));
            app.adopt(store(status.clone()));
            assert_eq!(app.notice.take().map(|notice| notice.text).as_deref(), news);
            app.adopt(store(status));
            assert!(app.notice.is_none());
        }
        let mut app = inbox_of(1);
        app.adopt(store(Status::Waiting("Stop it?".into())));
        app.go_to(Tab::Screens);
        app.run(Action::Answer, &mut Tx::default());
        app.pr.as_mut().unwrap().draft.as_mut().unwrap().edit = TextEdit::new("Yes");
        app.save_draft();
        assert!(app.capturing(&key) && app.pr.unwrap().draft.is_none());
    }

    #[test]
    fn stepping_stops_at_the_ends() {
        use Step::*;
        for (at, step, len, next) in [(0, Next, 3, 1), (2, Next, 3, 2), (1, Previous, 3, 0), (0, Previous, 3, 0), (0, Next, 0, 0), (0, Last, 3, 2), (2, First, 3, 0), (0, Last, 0, 0)] {
            assert_eq!(step.from(at, len), next, "{step:?} from {at} of {len}");
        }
    }

    fn finding(decision: Option<Decision>) -> Finding {
        Finding { decision, ..serde_json::from_str(r#"{"file":"a.rs","line":1,"category":"bug","severity":"P2","title":"t","comment":"c"}"#).unwrap() }
    }

    /// An inbox of unread PRs that ask for a review, numbered from 1.
    fn inbox_of(count: u64) -> App {
        let mut app = App::new(None);
        app.store = Store::default();
        let row = |number| format!(r#"{{"pr":{{"Repo":"o/r","Number":{number},"Title":"t"}},"signals":[{{"kind":"review requested"}}],"unread":true}}"#);
        let rows = (1..=count).map(row).collect::<Vec<_>>().join(",");
        app.take_update(Update { rows: Some(serde_json::from_str(&format!("[{rows}]")).unwrap()), ..Update::default() });
        app
    }

    fn state(app: &App) -> (u64, bool, Vec<u64>) {
        let unread = app.inbox.iter().filter(|row| row.unread).map(|row| row.pr.number);
        (app.pr.as_ref().map_or(0, |open| open.key.number), app.in_detail_mode(), unread.collect())
    }

    #[test]
    fn enter_checks_the_reviewed_commit_even_when_dates_are_missing() {
        for (sha, menu, summary) in [("older", true, false), ("current", false, true)] {
            let mut app = inbox_of(1);
            app.inbox[0].pr.head_sha = "current".into();
            let open = app.pr.as_mut().unwrap();
            let mut meta: crate::store::Meta = serde_json::from_str(r#"{"repo":"o/r","pr":1}"#).unwrap();
            meta.sha = sha.into();
            open.review = Some(Saved { meta, base: PathBuf::new() });
            app.run(Action::Open, &mut Tx::default());
            assert_eq!((app.menu, app.pr.unwrap().is_summary()), (menu, summary));
            assert!(app.posting.is_none());
        }
    }

    #[test]
    fn another_model_reviews_the_pr_or_takes_the_instructions_or_chat_in_progress() {
        for (opened, search, steps, used, reviews) in [
            (None, "", 0, "claude-agent/opus", true),
            (None, "", 2, "vercel/alibaba/qwen3.8-max", true),
            (None, "MAX vercel", 0, "vercel/alibaba/qwen3.8-max", true),
            (Some(Action::Instruct), "fast", 0, "openai/gpt-6.3-astra-fast", false),
            (Some(Action::Chat), "fast", 0, "openai/gpt-6.3-astra-fast", false),
        ] {
            let mut app = inbox_of(1);
            let mut tx = Tx::default();
            app.models = vec!["claude-agent/opus#high".into()];
            app.catalog = ["claude-agent/opus", "openai/gpt-6.3-astra-fast", "vercel/alibaba/qwen3.8-max"].map(String::from).into();
            let key = app.chosen().unwrap();
            if let Some(action) = opened { app.run(action, &mut tx); }
            let other = keys::active(&app).into_iter().find(|binding| binding.action == Action::OtherModel).expect("a key leads to the other models");
            app.run(other.action, &mut tx);
            app.picker.as_mut().unwrap().search.text = search.into();
            for _ in 0..steps { app.run(Action::Next, &mut tx); }
            app.run(Action::UseModel, &mut tx);
            let model = if opened == Some(Action::Chat) { app.chats[&key].model } else { app.model };
            assert_eq!((app.models[model].as_str(), app.running(&key), app.picker.is_none()), (used, reviews, true), "{opened:?} {search}");
        }
    }

    #[test]
    fn leaving_the_model_picker_or_finding_nothing_starts_no_review() {
        for (search, action, open) in [("", Action::Back, false), ("no such model", Action::UseModel, true)] {
            let mut app = inbox_of(1);
            let mut tx = Tx::default();
            app.catalog = vec!["claude-agent/opus".into()];
            app.run(Action::OtherModel, &mut tx);
            app.picker.as_mut().unwrap().search.text = search.into();
            app.run(action, &mut tx);
            assert_eq!((app.picker.is_some(), app.running(&app.chosen().unwrap())), (open, false), "{search}");
        }
    }

    #[test]
    fn successful_submission_returns_to_the_next_request() {
        for submission in [Submission::Approve, Submission::Comment, Submission::Pending] {
            let mut app = inbox_of(2);
            let open = app.pr.as_mut().unwrap();
            open.findings.findings = vec![finding(Some(Decision::Keep))];
            open.order = vec![0];
            open.start_review_walkthrough();
            let key = open.key.clone();
            app.ask_to_post();
            app.finish_post(&key, submission, Ok(commands::Posted {
                submitted: submission != Submission::Pending, posted: vec![1], ..Default::default()
            }));
            assert!(app.shows_inbox());
            assert_eq!(state(&app), (2, false, vec![2]));
            assert!(app.posting.is_none());
        }
    }

    #[test]
    fn partial_submission_keeps_the_message_and_retry_target() {
        let mut app = inbox_of(1);
        let key = app.chosen().unwrap();
        app.ask_to_post();
        let dialog = app.posting.as_mut().unwrap();
        dialog.sending = true;
        dialog.message.text = "My note".into();
        app.back();
        app.finish_post(&key, Submission::Approve, Ok(commands::Posted {
            message: "Still pending".into(), retry: Some("review".into()), ..Default::default()
        }));
        let dialog = app.posting.unwrap();
        assert_eq!(dialog.retry.as_deref(), Some("review"));
        assert_eq!(dialog.message.text, "My note");
        assert_eq!(dialog.error.as_deref(), Some("Still pending"));
        assert!(!dialog.sending);
    }

    #[test]
    fn chat_preserves_the_origin_and_isolates_each_pr() {
        let mut app = inbox_of(2);
        let mut tx = Tx::default();
        app.run(Action::View(Tab::Changes), &mut tx);
        app.run(Action::Chat, &mut tx);
        app.chat_mut().unwrap().input.text = "Why here?".into();
        app.back();
        assert_eq!(app.tab, Tab::Changes);
        app.back();
        app.show(PrKey::new("o/r", 2));
        app.run(Action::Chat, &mut tx);
        assert!(app.chat_mut().unwrap().input.text.is_empty());
        app.back();
        app.show(PrKey::new("o/r", 1));
        app.run(Action::Chat, &mut tx);
        assert_eq!(app.chat_mut().unwrap().input.text, "Why here?");
    }

    #[test]
    fn rewrite_survives_escape_and_undo_returns_from_summary() {
        let mut app = inbox_of(1);
        let mut tx = Tx::default();
        let open = app.pr.as_mut().unwrap();
        open.findings.findings = vec![finding(None)];
        open.order = vec![0];
        open.choose(1);
        app.run(Action::Edit, &mut tx);
        app.pr.as_mut().unwrap().draft.as_mut().unwrap().edit.text = "Rewritten".into();
        app.back();
        app.run(Action::Edit, &mut tx);
        app.save_draft();
        assert!(app.pr.as_ref().unwrap().is_summary());
        app.undo();
        let open = app.pr.unwrap();
        assert_eq!(open.current(), Some(0));
        assert_eq!(open.findings.findings[0].comment, "Rewritten");
        assert!(open.findings.findings[0].decision.is_none());
    }

    #[test]
    fn arrows_always_navigate_inbox_on_overview_and_detail_hides_sidebar() {
        use Action::*;
        let mut tx = Tx::default();
        let mut app = inbox_of(3);
        for (action, shown) in [
            (Next, (2, false, vec![1, 2, 3])),
            (MarkRead(true), (2, false, vec![1, 3])),
            (MarkRead(false), (2, false, vec![1, 2, 3])),
            (Last, (3, false, vec![1, 2, 3])),
            (View(Tab::Changes), (3, true, vec![1, 2])),
            (Back, (3, false, vec![1, 2])),
            (Previous, (2, false, vec![1, 2])),
            (ReadAll, (2, false, vec![])),
        ] {
            app.run(action, &mut tx);
            assert_eq!(state(&app), shown, "after {action:?}");
            assert_eq!(app.shows_inbox(), !app.in_detail_mode(), "sidebar matches mode after {action:?}");
        }
    }

    #[test]
    fn enter_acts_on_the_prs_top_signal_and_enters_review_mode_when_reviewed() {
        let pending = [None];
        let decided = [Some(Decision::Skip)];
        for (kind, at, review, expected_cursor, expected_menu, expected_posting) in [
            ("review requested", "2020", None, 0, true, false),
            ("reply", "2020", None, 0, false, false),
            ("review requested", "2090", Some(&pending), 1, false, false),
            ("review requested", "2020", Some(&decided), 2, false, false),
            ("reply", "2020", Some(&pending), 1, false, false),
            ("reply", "2090", Some(&pending), 0, false, false),
        ] {
            let mut app = inbox_of(1);
            app.inbox[0].signals[0] = serde_json::from_str(&format!(r#"{{"kind":"{kind}","at":"{at}-01-01T00:00:00Z"}}"#)).unwrap();
            let open = app.pr.as_mut().unwrap();
            let base = std::env::temp_dir().join(format!("sift-landing-{}", std::process::id()));
            if let Some(decisions) = review {
                std::fs::write(base.with_extension("md"), "review").unwrap();
                open.review = Some(Saved { meta: serde_json::from_str(r#"{"repo":"o/r","pr":1}"#).unwrap(), base: base.clone() });
                open.findings.findings = decisions.iter().map(|decision| finding(*decision)).collect();
                open.order = vec![0];
            }
            app.run(Action::Open, &mut Tx::default());
            assert_eq!(
                (app.pr.as_ref().unwrap().cursor, app.menu, app.posting.is_some()),
                (expected_cursor, expected_menu, expected_posting),
                "{kind} {at}"
            );
            let _ = std::fs::remove_file(base.with_extension("md"));
        }
    }

    #[test]
    fn moving_into_review_hides_sidebar_walks_findings_to_summary_and_back() {
        let mut app = inbox_of(1);
        let mut tx = Tx::default();
        let open = app.pr.as_mut().unwrap();
        open.review = Some(Saved { meta: serde_json::from_str(r#"{"repo":"o/r","pr":1}"#).unwrap(), base: PathBuf::new() });
        open.findings.findings = vec![finding(None), finding(None)];
        open.order = vec![0, 1];
        assert!(app.shows_inbox());
        // Enter moves into the findings walkthrough and hides the sidebar.
        app.run(Action::Open, &mut tx);
        assert_eq!(app.pr.as_ref().unwrap().cursor, 1);
        assert!(!app.shows_inbox());
        app.run(Action::Next, &mut tx);
        assert_eq!(app.pr.as_ref().unwrap().cursor, 2);
        app.run(Action::Next, &mut tx);
        assert!(app.pr.as_ref().unwrap().is_summary());
        app.run(Action::Previous, &mut tx);
        assert_eq!(app.pr.as_ref().unwrap().cursor, 2);
        // Esc returns to the 50/50 Overview with the sidebar visible again.
        app.run(Action::Back, &mut tx);
        assert_eq!(app.pr.as_ref().unwrap().cursor, 0);
        assert!(app.shows_inbox());
    }

    #[test]
    fn unread_only_filters_read_rows_but_keeps_active_reviews() {
        let mut app = inbox_of(2);
        app.inbox[0].unread = false;
        assert_eq!(app.shown_keys().len(), 2);
        app.run(Action::UnreadOnly, &mut Tx::default());
        assert_eq!(app.shown_keys(), vec![PrKey::new("o/r", 2)]);
        app.ready_reviews.insert(PrKey::new("o/r", 1));
        assert_eq!(app.shown_keys(), vec![PrKey::new("o/r", 1), PrKey::new("o/r", 2)]);
    }

    #[test]
    fn shift_arrows_jump_to_next_and_previous_unread_pr_wrapping_around() {
        let mut app = inbox_of(4);
        // PRs 1 and 3 in Review requests (1 unread, 3 read), PRs 2 and 4 in Conversations (2 read, 4 unread)
        app.inbox[1].signals[0] = serde_json::from_str(r#"{"kind":"reply"}"#).unwrap();
        app.inbox[3].signals[0] = serde_json::from_str(r#"{"kind":"reply"}"#).unwrap();
        app.inbox[1].unread = false;
        app.inbox[2].unread = false;
        // Order: [#1 (unread), #3 (read), #4 (unread), #2 (read)]
        let mut tx = Tx::default();
        app.show(PrKey::new("o/r", 3));
        app.run(Action::NextUnread, &mut tx);
        assert_eq!(app.pr.as_ref().unwrap().key.number, 4);
        app.run(Action::NextUnread, &mut tx);
        assert_eq!(app.pr.as_ref().unwrap().key.number, 1);
        app.run(Action::PreviousUnread, &mut tx);
        assert_eq!(app.pr.as_ref().unwrap().key.number, 4);
        // With no unread PRs left, stays put.
        app.run(Action::ReadAll, &mut tx);
        app.run(Action::NextUnread, &mut tx);
        assert_eq!(app.pr.as_ref().unwrap().key.number, 4);
    }

    #[test]
    fn the_overview_leaves_out_old_news_until_you_ask() {
        for (messages, shown, left_out) in [(1, 1, 0), (4, 4, 0), (5, 3, 2), (9, 3, 6)] {
            let mut app = inbox_of(1);
            app.inbox[0].signals = vec![serde_json::from_str(r#"{"kind":"reply"}"#).unwrap(); messages];
            let signals = |app: &App| choices::of(app).iter().filter(|choice| matches!(choice, Choice::Signal(_))).count();
            assert_eq!((signals(&app), choices::hidden_news(&app)), (shown, left_out), "{messages} messages");
            if left_out > 0 {
                app.choose(Choice::AllNews, &mut Tx::default());
                assert_eq!(signals(&app), messages);
            }
        }
    }

    #[test]
    fn the_file_you_see_first_counts_as_seen() {
        let mut app = inbox_of(1);
        let open = app.pr.as_mut().unwrap();
        open.show_diff("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-a\n+b\n");
        assert_eq!(open.seen.iter().copied().collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn flagging_is_the_main_action_once_a_line_is_chosen() {
        let mut app = inbox_of(1);
        app.tab = Tab::Changes;
        app.pr.as_mut().unwrap().show_diff("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n");
        let main = |app: &App| keys::active(app).into_iter().find(|binding| binding.place == keys::Place::Main).map(|binding| binding.action);
        assert_eq!(main(&app), None);
        app.run(Action::Next, &mut Tx::default());
        assert_eq!(main(&app), Some(Action::Flag));
    }

    #[test]
    fn the_changes_show_one_key_wherever_the_keys_are() {
        let mut app = inbox_of(1);
        for tab in [Tab::Findings, Tab::Changes] {
            app.tab = tab;
            let binding = keys::active(&app).into_iter().find(|binding| binding.action == Action::View(Tab::Changes)).unwrap();
            assert_eq!(binding.keys, ["2", "d"], "tab {tab:?}");
        }
    }

    #[test]
    fn news_you_waited_for_is_read_only_on_the_pr_you_are_in() {
        for (tab, loading, unread) in [(Tab::Changes, Loading::Busy, 0), (Tab::Changes, Loading::Ready, 1), (Tab::Findings, Loading::Busy, 1)] {
            let mut app = inbox_of(1);
            let news = app.inbox.clone();
            (app.tab, app.inbox_loading) = (tab, loading);
            app.take_update(Update { rows: Some(news), alerts: Vec::new(), error: String::new() });
            assert_eq!(state(&app).2.len(), unread, "tab {tab:?}");
        }
    }

    #[test]
    fn only_an_empty_comment_is_left_behind() {
        for (text, shown) in [("", 2), ("wrong", 1)] {
            let mut app = inbox_of(2);
            app.pr.as_mut().unwrap().draft = Some(Draft { target: Target::Shot(0), edit: TextEdit::new(text), saving: false });
            app.open(PrKey::new("o/r", 2));
            assert_eq!(state(&app).0, shown, "{text}");
        }
    }

    #[test]
    fn keep_and_skip_toggle_without_moving_even_on_the_last_finding() {
        let mut app = inbox_of(1);
        let open = app.pr.as_mut().unwrap();
        open.findings.findings = vec![finding(None), finding(None)];
        open.order = vec![0, 1];
        open.choose(1);
        for (row, decision, decided) in [
            (1, Decision::Keep, [Some(Decision::Keep), None]),
            (2, Decision::Skip, [Some(Decision::Keep), Some(Decision::Skip)]),
            (1, Decision::Keep, [None, Some(Decision::Skip)]),
        ] {
            app.read(row);
            app.run(Action::Decide(decision), &mut Tx::default());
            let open = app.pr.as_ref().unwrap();
            assert_eq!((open.cursor, open.findings.findings.iter().map(|f| f.decision).collect::<Vec<_>>()), (row, decided.to_vec()));
        }
    }

    #[test]
    fn no_screen_gives_a_key_two_meanings() {
        let mut app = inbox_of(1);
        let check = |app: &App, screen: &str| {
            let mut seen = BTreeSet::new();
            for key in keys::active(app).iter().flat_map(|binding| binding.keys) {
                assert!(seen.insert(*key), "{key} has two meanings in {screen}");
            }
            assert!(seen.contains("?") && seen.contains("esc") == app.in_detail_mode(), "{screen}");
        };
        check(&app, "the inbox");
        for tab in Tab::ALL {
            for cursor in [0, 1, 2] {
                for decision in [None, Some(Decision::Keep), Some(Decision::Posted)] {
                    app.tab = tab;
                    let open = app.pr.as_mut().unwrap();
                    open.diff_loading = Loading::Ready;
                    open.findings.findings = vec![finding(decision)];
                    open.order = vec![0];
                    open.cursor = cursor;
                    check(&app, &format!("{tab:?}, row {cursor}, {decision:?}"));
                }
            }
        }
    }

    #[test]
    fn the_inbox_says_what_is_left_of_a_review() {
        for (total, undecided, kept, note) in [
            (0, 0, 0, "Nothing found"),
            (1, 1, 0, "1 finding"),
            (5, 5, 0, "5 findings"),
            (5, 2, 1, "2 of 5 left"),
            (5, 0, 2, "2 to post"),
            (5, 0, 0, "Done"),
        ] {
            assert_eq!(tally_note(Tally { total, undecided, kept }), note);
        }
    }

    #[test]
    fn post_summary_stays_one_clean_line() {
        let key = PrKey::new("o/unity", 15543);
        let posted = commands::Posted { submitted: true, retry: None, message: "8 comment(s) added\npath/a.ts 1\npath/b.ts 2".into(), posted: vec![1, 2], skipped: vec![3] };
        assert_eq!(post_summary(&key, Submission::Comment, &posted), "Posted 2 comments to unity #15543. (1 already on GitHub)");
        assert_eq!(post_summary(&key, Submission::Pending, &commands::Posted { posted: vec![1], ..Default::default() }), "Added 1 comment to your pending review on unity #15543.");
        assert_eq!(post_summary(&key, Submission::Approve, &commands::Posted::default()), "Approved unity #15543.");
    }

    #[test]
    fn hiding_a_pr_sorts_it_to_bottom_marks_it_read_and_advances_selection() {
        let mut app = inbox_of(3);
        app.inbox[2].signals[0] = serde_json::from_str(r#"{"kind":"reply"}"#).unwrap();
        // Order: Review requests [#1, #2], Conversations [#3]. Selected: #1.
        let mut tx = Tx::default();
        app.run(Action::Hide(true), &mut tx);
        assert_eq!(app.pr.as_ref().unwrap().key.number, 2);
        assert!(app.inbox[0].hidden && !app.inbox[0].unread);
        let groups: Vec<(Group, Vec<u64>)> = app.groups().into_iter().map(|(g, items)| (g, items.into_iter().map(|i| i.key.number).collect())).collect();
        assert_eq!(groups, vec![(Group::ToReview, vec![2]), (Group::Conversation, vec![3]), (Group::Hidden, vec![1])]);

        // Hiding a non-selected PR leaves selection untouched.
        app.set_hidden(&PrKey::new("o/r", 3), true);
        assert_eq!(app.pr.as_ref().unwrap().key.number, 2);

        // Unread-only excludes hidden PRs.
        app.run(Action::UnreadOnly, &mut tx);
        assert_eq!(app.shown_keys(), vec![PrKey::new("o/r", 2)]);
        app.run(Action::UnreadOnly, &mut tx);

        // Unhiding restores the PR to its original section.
        app.show(PrKey::new("o/r", 1));
        app.run(Action::Hide(false), &mut tx);
        assert!(!app.inbox[0].hidden);
        assert_eq!(app.pr.as_ref().unwrap().key.number, 1);
        let groups: Vec<(Group, Vec<u64>)> = app.groups().into_iter().map(|(g, items)| (g, items.into_iter().map(|i| i.key.number).collect())).collect();
        assert_eq!(groups, vec![(Group::ToReview, vec![2, 1]), (Group::Hidden, vec![3])]);
    }
}
