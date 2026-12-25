//! What the window hears from Sift's server and what it tells it. The window shows what you do at
//! once, and keeps the server's news back until the server knows of it too.
use std::sync::mpsc::{self, Sender};
use std::thread;

use rune::AppHandle;
use serde::de::DeserializeOwned;

use super::{App, Loading};
use crate::client::{Line, News};
use crate::pr::PrKey;
use crate::protocol::{Command, Dossier, Event, Reply};
use crate::store::{Review, Tally};

pub(super) enum Link {
    /// To nowhere. It keeps what it was told.
    Off(Vec<Command>),
    Server { line: Line, queue: Sender<Command> },
}

impl Link {
    pub(super) fn open(handle: &AppHandle<App>) -> Link {
        let hears = handle.clone();
        let line = Line::open(move |news| hears.update(move |app, tx| match news {
            News::Event(event) => {
                if matches!(event, Event::Captures(_)) {
                    // No input caused this, so its motion would be skipped.
                    tx.animated();
                }
                app.hear(event);
            }
            News::Lost(why) => app.lose_server(why),
        }));
        let (queue, commands) = mpsc::channel();
        let (sends, answered) = (line.clone(), handle.clone());
        thread::spawn(move || {
            for command in commands {
                let reply = sends.send(&command);
                answered.update(move |app, _| app.answered(reply));
            }
        });
        Link::Server { line, queue }
    }
}

impl App {
    /// Tells the server what the window already shows.
    pub(super) fn command(&mut self, command: Command) {
        match &mut self.link {
            Link::Off(sent) => sent.push(command),
            Link::Server { queue, .. } => {
                self.unsent += 1;
                // The queue's thread lives as long as the window.
                let _ = queue.send(command);
            }
        }
    }

    fn answered(&mut self, reply: Reply) {
        self.unsent -= 1;
        if self.unsent == 0 {
            for event in std::mem::take(&mut self.held) {
                self.hear(event);
            }
        }
        if let Err(error) = reply {
            self.fail(error);
            // It shows something that did not happen.
            if let Some(key) = self.open_key() {
                self.ask(Command::Load(key), |_, _: Result<Option<crate::github::Pull>, _>| {});
            }
        }
    }

    /// Asks the server for something, and applies its reply.
    pub(super) fn ask<T: DeserializeOwned + Send + 'static>(&mut self, command: Command, apply: impl FnOnce(&mut App, Result<T, String>) + Send + 'static) {
        let line = match &mut self.link {
            Link::Off(sent) => return sent.push(command),
            Link::Server { line, .. } => line.clone(),
        };
        let reply = move || line.send(&command).and_then(|reply| serde_json::from_value(reply).map_err(|e| format!("Sift's server: {e}")));
        self.background(reply, apply);
    }

    fn lose_server(&mut self, why: String) {
        // It says so once, however often it tries again.
        if self.server_lost.as_ref() != Some(&why) {
            self.fail(why.clone());
            self.server_lost = Some(why);
        }
    }

    pub(super) fn hear(&mut self, event: Event) {
        if self.unsent > 0 {
            return self.held.push(event);
        }
        match event {
            Event::Hello { models, settings } => {
                self.server_lost = None;
                self.settings = settings;
                // Later on, the chats and the menu hold positions in the list.
                if !std::mem::replace(&mut self.greeted, true) {
                    self.models = models;
                }
                for key in self.chats.keys().cloned().collect::<Vec<_>>() {
                    self.command(Command::OpenChat(key));
                }
            }
            Event::Pr(dossier) => self.take_dossier(dossier),
            Event::Inbox(update) => self.take_update(update),
            Event::Running(running) => {
                self.running = running.into_iter().collect();
                self.cancelling_reviews.retain(|key| self.running.contains_key(key));
            }
            Event::ReviewFailed { key, text } => self.review_failed(key, text),
            Event::Settings(settings) => self.settings = Ok(settings),
            Event::Checking(checking) => self.checking = checking,
            Event::Captures(captures) => self.take_captures(captures.into_iter().collect()),
            Event::Chat { key, turns } => {
                if let Some(chat) = self.chats.get_mut(&key) {
                    chat.turns = turns;
                }
            }
            Event::Answer { key, text } => {
                if let Some(turn) = self.chats.get_mut(&key).and_then(|chat| chat.turns.last_mut()).filter(|turn| !turn.done) {
                    turn.answer = text;
                }
            }
            Event::Alert { key, text } => self.alert(&key, &text),
            Event::Failed(error) => self.fail(error),
        }
    }

    pub(super) fn take_dossier(&mut self, dossier: Dossier) {
        let key = dossier.key.clone();
        let before = self.prs.insert(key.clone(), dossier);
        let after = &self.prs[&key];
        let newest = |dossier: &Dossier| dossier.reviews.first().map(|review| review.id.clone());
        let is_newer = before.as_ref().and_then(newest) != newest(after);
        if before.is_some_and(|before| before.screens.run != after.screens.run) {
            self.forget_captured(&key);
        }
        if self.open_key().as_ref() != Some(&key) {
            return;
        }
        let busy = self.in_detail_mode() || self.posting.is_some() || self.is_drafting();
        if is_newer && !busy {
            return self.load(key);
        }
        if let Some(open) = &mut self.pr {
            open.take(&self.prs[&key]);
        }
        self.load_pictures();
    }

    pub fn reviews(&self, key: &PrKey) -> &[Review] {
        self.prs.get(key).map_or(&[], |dossier| &dossier.reviews)
    }

    pub fn is_unopened(&self, key: &PrKey) -> bool {
        self.reviews(key).iter().any(|review| review.unopened)
    }

    /// How much is left to decide of the PR's newest review, and how many screens to look at after.
    pub fn left(&self, key: &PrKey) -> Option<(Tally, usize)> {
        let dossier = self.prs.get(key)?;
        let tally = dossier.reviews.first().filter(|review| review.meta.by_agent())?.findings.tally();
        let screens = &dossier.screens;
        let shots = screens.run.iter().flat_map(|run| &run.shots).filter(|shot| shot.needs_a_look(&screens.looked)).count();
        Some((tally, if tally.undecided == 0 { shots } else { 0 }))
    }

    /// Changes the review on show. Tell the server too.
    pub(super) fn change_review(&mut self, change: impl FnOnce(&mut Review)) {
        let Some(review) = self.pr.as_mut().and_then(|open| open.review.as_mut()) else { return };
        change(review);
        let kept = self.prs.get_mut(&review.meta.key).into_iter().flat_map(|dossier| &mut dossier.reviews).find(|kept| kept.id == review.id);
        if let Some(kept) = kept {
            kept.clone_from(review);
        }
    }

    /// Shows the diff that the review was of, and the PR's description from then.
    pub(super) fn load_packet(&mut self) {
        let Some(id) = self.pr.as_ref().and_then(|open| open.review.as_ref()).map(|review| review.id.clone()) else { return };
        if self.packets.contains_key(&id) {
            return self.show_packet(&id);
        }
        self.ask(Command::Packet { review: id.clone() }, move |app, packet| {
            // Without it there is still the diff from GitHub.
            if let Ok(packet) = packet {
                app.packets.insert(id.clone(), packet);
                app.show_packet(&id);
            }
        });
    }

    fn show_packet(&mut self, review: &str) {
        let Some(open) = self.pr.as_mut().filter(|open| open.review.as_ref().is_some_and(|shown| shown.id == review)) else { return };
        let packet = &self.packets[review];
        if open.description.is_empty() {
            open.description.clone_from(&packet.description);
        }
        if !packet.diff.is_empty() && open.diff_loading != Loading::Ready {
            open.show_diff(&packet.diff);
        }
    }
}
