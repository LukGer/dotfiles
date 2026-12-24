//! What the inbox lists, and what you do to it.
use std::collections::BTreeMap;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;
use rune::Tx;

use super::{App, Loading, Tab, contains, element};
use crate::inbox::{self, Marking, Pr, Row, Section, Signal, Update};
use crate::pr::PrKey;
use crate::store::Tally;
use crate::{notify, paths, visual, words};

/// How long you can take back marking everything read.
const TAKE_BACK: Duration = Duration::from_secs(8);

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

/// A row of the inbox, with what Sift knows about its reviews.
pub struct Item<'a> {
    pub key: PrKey,
    pub row: &'a Row,
    pub review_note: Option<String>,
    pub asks: bool,
}

impl App {
    pub(super) fn watch_inbox(&mut self) {
        let Some(handle) = self.handle.clone() else { return };
        self.inbox_loading = Loading::Busy;
        let (commands, taken) = mpsc::channel();
        self.inbox_commands = Some(commands);
        thread::spawn(move || inbox::watch(taken, |update| handle.update(|app, _| app.take_update(update))));
    }

    pub(super) fn take_update(&mut self, update: Update) {
        let awaited = self.inbox_loading == Loading::Busy;
        self.inbox_loading = if update.error.is_empty() { Loading::Ready } else { Loading::Failed(words::distinct_lines(&update.error)) };
        if update.rows.is_some() || update.error.is_empty() {
            self.inbox = update.rows.unwrap_or_default();
            if let Some((_, keys)) = &self.read_all {
                self.inbox.iter_mut().filter(|row| keys.contains(&row.key())).for_each(|row| row.unread = false);
            }
            if update.reloaded {
                let open = self.open_key().filter(|key| self.unread_first.contains(key));
                self.settle();
                self.unread_first.extend(open);
            }
            self.count();
        }
        for alert in update.alerts {
            self.alert(&alert.key, &alert.text);
        }
        match self.open_key() {
            None => self.show_first(),
            // You were looking at this PR in focused mode while its news came in.
            Some(key) if awaited && self.in_detail_mode() => self.read_pr(&key),
            Some(_) => {}
        }
    }

    pub(super) fn settle(&mut self) {
        self.unread_first = self.inbox.iter().filter(|row| row.unread).map(Row::key).collect();
    }

    /// Says it in a notification, or in the window while you look at it.
    pub(super) fn alert(&mut self, key: &PrKey, text: &str) {
        let title = self.inbox_pr(key).map_or_else(|| key.short(), |pr| pr.title.clone());
        if self.notifications_off || !notify::post(key, text, &title) {
            self.tell(format!("{text}: {title}"));
        }
    }

    pub(super) fn tell_inbox(&mut self, command: inbox::Command) {
        let Some(commands) = &self.inbox_commands else { return };
        if commands.send(command).is_err() {
            self.fail("The inbox stopped, so it did not take that.".to_owned());
        }
    }

    /// Marks PRs here at once, then in Sift's marks and on GitHub.
    pub(super) fn mark(&mut self, marking: Marking, which: impl Fn(&Row) -> bool) {
        let mut keys = Vec::new();
        for row in self.inbox.iter_mut().filter(|row| which(row)) {
            row.mark(marking, Utc::now());
            keys.push(row.key());
        }
        if let Some((_, waiting)) = self.read_all.as_mut().filter(|_| marking == Marking::Unread) {
            waiting.retain(|key| !keys.contains(key));
        }
        if !keys.is_empty() {
            self.tell_inbox(inbox::Command::Mark(marking, keys));
        }
    }

    pub(super) fn read_pr(&mut self, key: &PrKey) {
        self.mark(Marking::Read, |row| row.unread && row.key() == *key);
    }

    pub(super) fn mark_all_read(&mut self) {
        self.send_read_all();
        let mut keys = Vec::new();
        for row in self.inbox.iter_mut().filter(|row| row.unread) {
            row.unread = false;
            keys.push(row.key());
        }
        let now = Instant::now();
        self.tell(format!("Marked {} as read · ⌘ Z takes it back", words::counted(keys.len(), "PR")));
        self.read_all = Some((now, keys));
        self.background(|| thread::sleep(TAKE_BACK), move |app, ()| {
            if app.read_all.as_ref().is_some_and(|(at, _)| *at == now) {
                app.send_read_all();
            }
        });
    }

    pub(super) fn send_read_all(&mut self) {
        if let Some((_, keys)) = self.read_all.take().filter(|(_, keys)| !keys.is_empty()) {
            self.tell_inbox(inbox::Command::Mark(Marking::Read, keys));
        }
    }

    pub fn can_unread_all(&self) -> bool {
        self.read_all.is_some()
    }

    pub(super) fn unread_all(&mut self) {
        let Some((_, keys)) = self.read_all.take() else { return };
        self.inbox.iter_mut().filter(|row| keys.contains(&row.key())).for_each(|row| row.unread = true);
    }

    pub fn set_hidden(&mut self, key: &PrKey, hidden: bool) {
        if self.inbox_row(key).is_none_or(|row| row.hidden == hidden) {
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
        self.mark(if hidden { Marking::Hidden } else { Marking::Shown }, |row| row.key() == *key);
        if hidden {
            self.unread_first.remove(key);
            self.opened(key);
        }
        if self.hovered_row.as_ref() == Some(key) {
            self.hovered_row = None;
        }
        if let Some(next) = next_selection {
            self.show(next);
        }
    }

    pub fn inbox_row(&self, key: &PrKey) -> Option<&Row> {
        self.inbox.iter().find(|row| row.key() == *key)
    }

    pub fn inbox_pr(&self, key: &PrKey) -> Option<&Pr> {
        self.inbox_row(key).map(|row| &row.pr)
    }

    /// GitHub takes no approval from a PR's author.
    pub fn is_mine(&self, key: &PrKey) -> bool {
        self.inbox_row(key).is_some_and(|row| row.mine)
    }

    pub(super) fn open_on_github(&mut self, key: &PrKey, signal: Option<Signal>, tx: &mut Tx) {
        let url = signal.map(|signal| signal.url).filter(|url| !url.is_empty());
        self.open_link(&url.unwrap_or_else(|| key.url()), tx);
    }

    pub(super) fn count(&mut self) {
        (self.tallies, self.screens_left) = Default::default();
        for key in self.inbox.iter().map(Row::key).collect::<Vec<_>>() {
            self.recount(&key);
        }
    }

    /// Notes how much of a PR's review is left, for its row in the inbox.
    pub(super) fn recount(&mut self, key: &PrKey) {
        let tally = self.store.newest(key).filter(|saved| saved.by_agent()).and_then(|saved| Some(saved.findings().ok()?.tally()));
        let Some((tally, pr)) = tally.zip(self.inbox_pr(key)) else { return };
        let run = (tally.undecided == 0).then(|| visual::find(&paths::clone_of(key), key.number, &pr.branch, &pr.body)).flatten();
        let looked = self.looked(key);
        let left = run.map_or(0, |run| run.shots.iter().filter(|shot| shot.needs_a_look(&looked)).count());
        self.tallies.insert(key.clone(), tally);
        self.screens_left.insert(key.clone(), left);
    }

    pub(super) fn recount_open(&mut self) {
        if let Some(key) = self.open_key() {
            self.recount(&key);
        }
    }

    pub fn groups(&self) -> Vec<(Group, Vec<Item<'_>>)> {
        let mut groups: BTreeMap<Group, Vec<Item>> = BTreeMap::new();
        for row in &self.inbox {
            let key = row.key();
            let asks = self.asks(&key);
            let group = if self.store.unopened.contains(&key) {
                Group::Ready
            } else if self.running(&key) || self.capturing(&key) {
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
            let review_note = if asks {
                Some("Needs you".into())
            } else if group == Group::Reviewing {
                Some(self.progress(&key))
            } else if let Some(tally) = self.tallies.get(&key) {
                let note = tally_note(*tally);
                Some(match self.screens_left.get(&key) {
                    _ if self.stale(&key) => "New commits".into(),
                    Some(&left) if left > 0 => format!("{} left", words::counted(left, "screen")),
                    _ => note,
                })
            } else {
                None
            };
            groups.entry(group).or_default().push(Item { key, row, review_note, asks });
        }
        groups.retain(|_, items| !items.is_empty());
        // A row you read moves down with the next refresh.
        for items in groups.values_mut() {
            items.sort_by_key(|item| (item.row.is_bot(), !self.unread_first.contains(&item.key), item.row.is_covered()));
        }
        groups.into_iter().collect()
    }

    pub fn shown_groups(&self) -> Vec<(Group, Vec<Item<'_>>)> {
        let mut groups = self.groups();
        if self.unread_only {
            for (group, items) in &mut groups {
                if !group.is_active_review() {
                    items.retain(|item| item.row.unread || self.unread_first.contains(&item.key));
                }
            }
            groups.retain(|(_, items)| !items.is_empty());
        }
        if let Some(wanted) = self.wanted().filter(|_| !self.in_detail_mode()) {
            for (_, items) in &mut groups {
                items.retain(|item| contains(&format!("{} {} {} {}", item.row.pr.title, item.key.short(), item.row.who(), item.row.signal_label()), &wanted));
            }
            groups.retain(|(_, items)| !items.is_empty());
        }
        groups
    }

    pub(super) fn wanted(&self) -> Option<String> {
        self.search.as_ref().map(|edit| edit.text.trim().to_owned()).filter(|text| !text.is_empty())
    }

    /// The PR the inbox's keys act on: the one shown, or the first that a search finds.
    pub fn chosen(&self) -> Option<PrKey> {
        let shown = self.open_key();
        if self.search.is_none() || self.in_detail_mode() {
            return shown;
        }
        let keys = self.shown_keys();
        shown.filter(|key| keys.contains(key)).or_else(|| keys.into_iter().next())
    }

    pub(super) fn show_first(&mut self) {
        if let Some(key) = self.shown_keys().into_iter().next() {
            self.show(key);
        }
    }

    pub(super) fn shown_keys(&self) -> Vec<PrKey> {
        self.shown_groups().into_iter().flat_map(|(_, items)| items).map(|item| item.key).collect()
    }

    pub(super) fn step_unread(&mut self, delta: isize, tx: &mut Tx) {
        let items: Vec<Item> = self.shown_groups().into_iter().flat_map(|(_, items)| items).collect();
        let (len, at) = (items.len() as isize, self.chosen().and_then(|chosen| items.iter().position(|item| item.key == chosen)).unwrap_or(0) as isize);
        let next = (1..=len).map(|steps| &items[(at + delta * steps).rem_euclid(len) as usize]).find(|item| item.row.unread).map(|item| item.key.clone());
        if let Some(key) = next {
            tx.scroll_into_view(element::row(&key));
            self.show(key);
        }
    }

    pub(super) fn advance_inbox(&mut self, key: &PrKey, requests_only: bool) {
        self.go_to(Tab::Findings);
        self.change_pr(|open| open.choose(0));
        let rows: Vec<_> = self.shown_groups().into_iter().flat_map(|(group, rows)| rows.into_iter().map(move |row| (group, row))).collect();
        let start = rows.iter().position(|(_, row)| &row.key == key).map_or(0, |i| i + 1);
        let next = rows.iter().cycle().skip(start).take(rows.len()).find(|(group, item)| {
            &item.key != key && !item.row.hidden && ((*group == Group::ToReview && !item.row.is_covered()) || (!requests_only && (*group == Group::Ready || item.asks || item.row.unread && *group != Group::Reviewing)))
        });
        if let Some(key) = next.map(|(_, item)| item.key.clone()) {
            self.show(key.clone());
            self.reveal_pr = Some(key);
        }
    }
}

pub(super) fn tally_note(tally: Tally) -> String {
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
