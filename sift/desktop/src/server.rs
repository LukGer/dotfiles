//! `sift serve`: does everything Sift does, for any number of windows. It listens on this machine
//! only, and to whoever can read its address file.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Display;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use serde::Serialize;
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response};

use crate::chat::{self, Turn};
use crate::db::{Before, Db};
use crate::github::Pull;
use crate::inbox::{self, Row, Update};
use crate::pr::PrKey;
use crate::process::{exit_code, hold, log_of, replace_file, unique_id};
use crate::protocol::{Address, BUILD, Command, Dossier, Event, Post, Reply, Screens};
use crate::settings::Settings;
use crate::store::{Decision, Review, Running, Saved};
use crate::visual_run::{self, Log, Start, Status};
use crate::{github, models, opencode, packet, paths, post, review, save, verify, visual};

/// Between looks at whether a review that an earlier server started still runs.
const PATROL: Duration = Duration::from_secs(1);
/// Between looks at what the running agents write.
const LOOK: Duration = Duration::from_millis(250);
/// How many looks at the captures there are to one at the reviews.
const LOOKS_PER_SCAN: usize = 4;
/// How often a silent stream says that it is still there, which also finds the windows that left.
const PULSE: Duration = Duration::from_secs(15);

pub fn main() -> i32 {
    exit_code(serve())
}

fn serve() -> Result<(), String> {
    let store = paths::store();
    fs::create_dir_all(&store).map_err(|e| format!("{}: {e}", store.display()))?;
    let _only = hold(&store.join("server.lock")).ok_or("Sift's server is already running.")?;
    let hub = Hub::open(store)?;
    let server = tiny_http::Server::http("127.0.0.1:0").map_err(|e| format!("Sift's server: {e}"))?;
    let port = server.server_addr().to_ip().ok_or("Sift's server has no port.")?.port();
    let address = Address { port, token: unique_id()? };
    announce(&paths::server_address(), &address)?;
    hub.start();
    for request in server.incoming_requests() {
        let (hub, token) = (hub.clone(), address.token.clone());
        thread::spawn(move || {
            if let Err(error) = hub.answer(request, &token) {
                eprintln!("{error}");
            }
        });
    }
    Err("Sift's server could not take another connection, so it stopped.".into())
}

/// Writes how to reach the server, for its user only.
fn announce(file: &Path, address: &Address) -> Result<(), String> {
    let failed = |e: &dyn Display| format!("{}: {e}", file.display());
    let private = file.with_added_extension("tmp");
    let _ = fs::remove_file(&private);
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(&private).map_err(|e| failed(&e))?;
    replace_file(file, json!(address).to_string())
}

#[derive(Default)]
struct State {
    rows: Vec<Row>,
    /// The PRs you opened that are not in the inbox.
    pulls: HashMap<PrKey, Pull>,
    /// What the windows were last told of each PR.
    told: HashMap<PrKey, Dossier>,
    running: BTreeMap<PrKey, Running>,
    /// The reviews whose agent has not written anything yet, with their models.
    starting: BTreeMap<PrKey, String>,
    /// The reviews you cancelled, until they end.
    cancelled: BTreeSet<PrKey>,
    captures: BTreeMap<PrKey, Status>,
    /// The visual reviews that do not hold their lock yet.
    launching: BTreeSet<PrKey>,
    checking: BTreeSet<PrKey>,
    /// The answers being written.
    answers: BTreeMap<PrKey, String>,
    /// The chats to stop before their question is asked.
    stopped: BTreeSet<PrKey>,
    /// What did not parse, which is said once.
    broken: BTreeSet<String>,
    posting: usize,
}

struct Hub {
    store: PathBuf,
    db: Arc<Db>,
    state: Mutex<State>,
    /// Whoever tells the windows something reads it while holding this, so what they hear last is
    /// the latest. Take it before `state`.
    windows: Mutex<Vec<Sender<Event>>>,
    scanning: Mutex<()>,
    inbox: Mutex<Option<Sender<inbox::Command>>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn tell(windows: &mut Vec<Sender<Event>>, event: &Event) {
    windows.retain(|window| window.send(event.clone()).is_ok());
}

fn reply(value: impl Serialize) -> Reply {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

/// Which visual reviews stopped, and what to say about it. A run that you cancelled is no news.
fn stopped(before: &BTreeMap<PrKey, Status>, now: &BTreeMap<PrKey, Status>) -> Vec<(PrKey, Option<&'static str>)> {
    let was_running = |key: &PrKey| matches!(before.get(key), Some(Status::Running(_)));
    now.iter().filter(|(key, _)| was_running(key)).filter_map(|(key, status)| match status {
        Status::Running(_) => None,
        Status::Failed(_) => Some((key.clone(), Some("The visual review failed"))),
        Status::Waiting(_) => Some((key.clone(), status.needs_answer().then_some("The visual review needs you"))),
        Status::Done => Some((key.clone(), Some("Your screens are ready"))),
    }).collect()
}

impl Hub {
    fn open(store: PathBuf) -> Result<Arc<Hub>, String> {
        let db = Arc::new(Db::open(&store)?);
        let hub = Hub { db, state: Mutex::default(), windows: Mutex::default(), scanning: Mutex::default(), inbox: Mutex::default(), store };
        hub.scan(true);
        hub.db.adopt(&Before { marks: paths::inbox_marks(), inbox: paths::inbox_rows(), visual: hub.store.join("visual") })?;
        locked(&hub.state).rows = hub.db.inbox()?;
        Ok(Arc::new(hub))
    }

    /// Starts what goes on without being asked.
    fn start(self: &Arc<Self>) {
        let (commands, taken) = mpsc::channel();
        *locked(&self.inbox) = Some(commands);
        let hub = self.clone();
        thread::spawn(move || inbox::watch(hub.db.clone(), taken, || hub.is_watched(), |update| hub.take_inbox(update)));
        let hub = self.clone();
        thread::spawn(move || {
            for look in 0.. {
                thread::sleep(LOOK);
                if hub.is_watched() {
                    hub.look_at_captures(false);
                    if look % LOOKS_PER_SCAN == 0 {
                        hub.scan(false);
                    }
                }
            }
        });
        for (key, started) in self.db.open_runs().unwrap_or_default() {
            locked(&self.state).starting.insert(key.clone(), String::new());
            let hub = self.clone();
            thread::spawn(move || hub.await_review(&key, started));
        }
        for (key, turns) in self.db.unanswered().unwrap_or_default() {
            for turn in turns {
                let hub = self.clone();
                let key = key.clone();
                thread::spawn(move || hub.resume(&key, turn));
            }
        }
    }

    fn is_watched(&self) -> bool {
        !locked(&self.windows).is_empty()
    }

    /// Tells every window what `event` reads.
    fn publish(&self, event: impl FnOnce() -> Event) {
        let mut windows = locked(&self.windows);
        let event = event();
        tell(&mut windows, &event);
    }

    fn fail(&self, error: String) {
        eprintln!("{error}");
        self.publish(|| Event::Failed(error));
    }

    fn alert(&self, key: &PrKey, text: &str) {
        self.publish(|| Event::Alert { key: key.clone(), text: text.into() });
    }

    /// A new window's events: all there is, then what changes.
    fn connect(&self) -> Receiver<Event> {
        if !self.is_watched() {
            self.look_at_captures(true);
            self.scan(true);
        }
        let (window, events) = mpsc::channel();
        let mut windows = locked(&self.windows);
        let rows = locked(&self.state).rows.clone();
        let prs: Vec<Dossier> = rows.iter().filter_map(|row| self.dossier(&row.key()).ok()).collect();
        locked(&self.state).told.extend(prs.iter().map(|dossier| (dossier.key.clone(), dossier.clone())));
        let hello = Event::Hello { models: models::favorites(), settings: Settings::load(&paths::settings()) };
        let inbox = Event::Inbox(Update { rows: Some(rows.clone()), reloaded: true, loading: true, ..Update::default() });
        let checking = Event::Checking(locked(&self.state).checking.clone());
        // It listens as long as it has the receiver, so nothing is refused here.
        for event in [hello].into_iter().chain(prs.into_iter().map(Event::Pr)).chain([inbox, self.running(), checking, self.captures()]) {
            let _ = window.send(event);
        }
        windows.push(window);
        drop(windows);
        self.tell_failures();
        let _ = self.tell_inbox(inbox::Command::Reload);
        events
    }

    fn dossier(&self, key: &PrKey) -> Result<Dossier, String> {
        self.db.carry_flags(key)?;
        let reviews = self.db.reviews(key)?;
        let looked = self.db.looked(key)?;
        let clone = paths::clone_of(key);
        let state = locked(&self.state);
        let pr = state.rows.iter().find(|row| row.key() == *key).map(|row| (&row.pr.branch, &row.pr.body));
        let (branch, body) = pr.or_else(|| state.pulls.get(key).map(|pull| (&pull.branch, &pull.body))).unzip();
        let empty = String::new();
        let run = visual::find(&clone, key.number, branch.unwrap_or(&empty), body.unwrap_or(&empty));
        Ok(Dossier { key: key.clone(), reviews, screens: Screens { run, can_capture: visual::can_capture(&clone), looked } })
    }

    /// Tells the windows about a PR. With `again`, also when nothing changed: a window that was
    /// refused something has to hear what is true.
    fn publish_pr(&self, key: &PrKey, again: bool) -> Result<(), String> {
        let mut windows = locked(&self.windows);
        let dossier = self.dossier(key)?;
        let told = locked(&self.state).told.insert(key.clone(), dossier.clone());
        if again || told.as_ref() != Some(&dossier) {
            tell(&mut windows, &Event::Pr(dossier));
        }
        Ok(())
    }

    fn running(&self) -> Event {
        let state = locked(&self.state);
        let starting = state.starting.iter().map(|(key, model)| (key.clone(), Running { model: model.clone(), ..Running::default() }));
        let mut running: BTreeMap<PrKey, Running> = starting.collect();
        running.extend(state.running.clone());
        Event::Running(running.into_iter().collect())
    }

    fn captures(&self) -> Event {
        Event::Captures(locked(&self.state).captures.clone().into_iter().collect())
    }

    fn publish_chat(&self, key: &PrKey) {
        self.publish(|| match self.db.turns(key) {
            Ok(mut turns) => {
                if let (Some(turn), Some(text)) = (turns.last_mut().filter(|turn| !turn.done), locked(&self.state).answers.get(key)) {
                    turn.answer.clone_from(text);
                }
                Event::Chat { key: key.clone(), turns }
            }
            Err(error) => Event::Failed(error),
        });
    }

    fn take_inbox(&self, mut update: Update) {
        if let Some(rows) = &update.rows {
            locked(&self.state).rows.clone_from(rows);
            for row in rows.iter().filter(|_| update.reloaded) {
                if let Err(error) = self.publish_pr(&row.key(), false) {
                    eprintln!("{error}");
                }
            }
        }
        let alerts = std::mem::take(&mut update.alerts);
        self.publish(|| Event::Inbox(update));
        for alert in alerts {
            self.alert(&alert.key, &alert.text);
        }
    }

    /// Takes in the reviews that finished, and notes the ones that run. It is `quiet` about what
    /// happened while nobody watched.
    fn scan(&self, quiet: bool) {
        let _one = locked(&self.scanning);
        let known = match self.db.known() {
            Ok(known) => known,
            Err(error) => return eprintln!("{error}"),
        };
        let mut running = BTreeMap::new();
        // The newest first, so an older run of the same PR does not replace it.
        for (key, run) in Saved::unknown(&self.store, &known).into_iter().filter_map(|saved| Some((saved.meta.key.clone(), saved.running()?))) {
            running.entry(key).or_insert(run);
        }
        let (taken, broken) = match self.db.take_in(&self.store) {
            Ok(taken) => taken,
            Err(error) => return eprintln!("{error}"),
        };
        for key in taken.iter().map(|review| &review.meta.key).collect::<BTreeSet<_>>() {
            if let Err(error) = self.publish_pr(key, false) {
                eprintln!("{error}");
            }
        }
        if std::mem::replace(&mut locked(&self.state).running, running.clone()) != running {
            self.publish(|| self.running());
        }
        for Review { meta, .. } in taken.iter().filter(|review| !quiet && review.unopened) {
            let capturing = matches!(locked(&self.state).captures.get(&meta.key), Some(Status::Running(_)));
            self.alert(&meta.key, if capturing { "Your code review is ready, the screens are still coming" } else { "Your review is ready" });
        }
        for error in broken {
            if locked(&self.state).broken.insert(error.clone()) {
                self.fail(format!("Sift cannot read a review: {error}"));
            }
        }
    }

    fn look_at_captures(&self, quiet: bool) {
        let mut captures = visual_run::load(&self.store);
        let before = {
            let mut state = locked(&self.state);
            for key in &state.launching {
                if !matches!(captures.get(key), Some(Status::Running(_))) {
                    captures.insert(key.clone(), Status::Running(Log::default()));
                }
            }
            std::mem::replace(&mut state.captures, captures.clone())
        };
        if before == captures {
            return;
        }
        let stopped = stopped(&before, &captures);
        for (key, _) in &stopped {
            if let Err(error) = self.publish_pr(key, false) {
                eprintln!("{error}");
            }
        }
        self.publish(|| self.captures());
        for (key, news) in stopped {
            // The code review says so once both are ready.
            let reviewing = captures[&key] == Status::Done && locked(&self.state).running.contains_key(&key);
            if let Some(news) = news.filter(|_| !quiet && !reviewing) {
                self.alert(&key, news);
            }
        }
    }

    fn tell_inbox(&self, command: inbox::Command) -> Reply {
        let sent = locked(&self.inbox).as_ref().is_some_and(|inbox| inbox.send(command).is_ok());
        if sent { Ok(Value::Null) } else { Err("The inbox stopped, so it did not take that.".into()) }
    }

    fn answer(self: &Arc<Self>, mut request: Request, token: &str) -> Result<(), String> {
        let wanted = format!("Bearer {token}");
        if !request.headers().iter().any(|header| header.field.equiv("Authorization") && header.value.as_str() == wanted) {
            return request.respond(Response::empty(401)).map_err(|e| e.to_string());
        }
        match (request.method(), request.url()) {
            (Method::Get, "/api/build") => respond(request, &json!(BUILD)),
            (Method::Get, "/api/events") => {
                let mut out = request.into_writer();
                // A window that leaves is no error.
                let _ = stream(&mut out, &self.connect());
                Ok(())
            }
            (Method::Post, "/api/command") => {
                let mut body = String::new();
                request.as_reader().read_to_string(&mut body).map_err(|e| e.to_string())?;
                let done = serde_json::from_str(&body).map_err(|e| format!("Sift's server does not know that command: {e}")).and_then(|command| self.obey(command));
                respond(request, &json!(done))
            }
            (Method::Post, "/api/stop") => {
                // Half a submission would be worse than a short wait.
                while locked(&self.state).posting > 0 {
                    thread::sleep(LOOK);
                }
                respond(request, &Value::Null)?;
                std::process::exit(0);
            }
            _ => request.respond(Response::empty(404)).map_err(|e| e.to_string()),
        }
    }

    fn obey(self: &Arc<Self>, command: Command) -> Reply {
        match command {
            Command::Reload => self.tell_inbox(inbox::Command::Reload),
            Command::Mark { marking, keys } => self.tell_inbox(inbox::Command::Mark(marking, keys)),
            Command::Load(key) => {
                self.publish_pr(&key, true)?;
                if locked(&self.state).rows.iter().any(|row| row.key() == key) {
                    return Ok(Value::Null);
                }
                let pull = github::pull(&key)?;
                locked(&self.state).pulls.insert(key.clone(), pull.clone());
                self.publish_pr(&key, false)?;
                reply(pull)
            }
            Command::Opened(key) => {
                self.db.opened(&key)?;
                self.publish_pr(&key, false).and_then(reply)
            }
            Command::Decide { review, finding, decision } => self.change_finding(&review, finding, |finding| finding.decision = decision),
            Command::Reword { review, finding, comment } => self.change_finding(&review, finding, |finding| finding.comment = comment),
            Command::Flag { key, review, finding } => {
                let id = match review {
                    Some(id) => {
                        self.db.edit(&id, |findings| { findings.push(*finding); Ok(()) })?;
                        id
                    }
                    None => {
                        let review = save::of_flag(&key, *finding)?;
                        self.db.add(&review)?;
                        review.id
                    }
                };
                self.publish_pr(&key, false)?;
                self.db.review(&id).and_then(reply)
            }
            Command::CheckFlags { review } => self.check_flags(self.db.review(&review)?),
            Command::Review { key, model, instructions } => self.review(key, model, instructions),
            Command::CancelReview(key) => self.cancel_review(&key).and_then(reply),
            Command::FailureSeen(key) => self.db.failure_seen(&key).and_then(reply),
            Command::Capture { key, start } => self.capture(key, start),
            Command::CancelCapture(key) => visual_run::cancel(&self.store, &key).and_then(reply),
            Command::Looked { key, screens } => {
                self.db.set_looked(&key, &screens)?;
                self.publish_pr(&key, false).and_then(reply)
            }
            Command::Post(post) => {
                locked(&self.state).posting += 1;
                let posted = self.post(&post);
                locked(&self.state).posting -= 1;
                posted
            }
            Command::OpenChat(key) => {
                self.publish_chat(&key);
                Ok(Value::Null)
            }
            Command::Ask { key, model, question } => self.ask(key, model, question),
            Command::StopAnswer(key) => {
                locked(&self.state).stopped.insert(key.clone());
                self.db.chat_session(&key)?.map_or(Ok(()), |session| chat::stop(&session)).and_then(reply)
            }
            Command::ForgetChat(key) => {
                if self.db.turns(&key)?.iter().any(|turn| !turn.done) {
                    return Err("Stop the answer before you start a new chat.".into());
                }
                self.db.forget_chat(&key)?;
                self.publish_chat(&key);
                Ok(Value::Null)
            }
            Command::Save(settings) => {
                settings.save(&paths::settings())?;
                self.publish(|| Event::Settings(settings));
                Ok(Value::Null)
            }
            Command::Packet { review } => reply(packet::read(&Saved::named(&self.store, &review).packet_file())),
            Command::Diff(key) => github::diff(&key).and_then(reply),
            Command::Models => opencode::models().and_then(reply),
            Command::Picture { url } => github::download(&url).and_then(reply),
        }
    }

    fn change_finding(&self, review: &str, at: usize, change: impl FnOnce(&mut crate::store::Finding)) -> Reply {
        self.db.edit(review, |findings| findings.get_mut(at).map(change).ok_or_else(|| "That finding is gone.".to_owned()))?;
        self.publish_pr(&self.db.review(review)?.meta.key, false).and_then(reply)
    }

    fn review(self: &Arc<Self>, key: PrKey, model: String, instructions: String) -> Reply {
        let started = SystemTime::now();
        {
            let mut state = locked(&self.state);
            if state.running.contains_key(&key) || state.starting.contains_key(&key) {
                return Ok(Value::Null);
            }
            self.db.run_started(&key, started)?;
            state.cancelled.remove(&key);
            state.starting.insert(key.clone(), model.clone());
        }
        self.publish(|| self.running());
        let hub = self.clone();
        thread::spawn(move || {
            let done = review::launch(key.clone(), model, instructions);
            hub.end_review(&key, done);
        });
        Ok(Value::Null)
    }

    /// Waits for a review that a server before this one started.
    fn await_review(&self, key: &PrKey, started: SystemTime) {
        while review::is_running(key) {
            thread::sleep(PATROL);
        }
        self.scan(false);
        let is_saved = self.db.reviews(key).is_ok_and(|reviews| reviews.iter().any(|review| review.meta.by_agent() && review.saved_at >= Some(started)));
        let failed = || format!("The review of {} failed. Its output is in {}", key.short(), log_of("review", key).display());
        self.end_review(key, if is_saved { Ok(()) } else { Err(failed()) });
    }

    fn end_review(&self, key: &PrKey, done: Result<(), String>) {
        if done.is_err() {
            review::tidy(&self.store, key);
        }
        self.scan(false);
        let cancelled = locked(&self.state).cancelled.remove(key);
        let noted = match done {
            Err(error) if !cancelled => self.db.run_failed(key, &error),
            _ => self.db.forget_run(key),
        };
        // Until here no other review of the PR can start, so this noted the right one.
        locked(&self.state).starting.remove(key);
        self.publish(|| self.running());
        if let Err(error) = noted {
            self.fail(error);
        }
        self.tell_failures();
    }

    /// Tells of the reviews that failed. Those stay in the database until a window has shown them.
    fn tell_failures(&self) {
        match self.db.failures() {
            Ok(failures) => failures.into_iter().for_each(|(key, text)| self.publish(|| Event::ReviewFailed { key, text })),
            Err(error) => self.fail(error),
        }
    }

    fn cancel_review(&self, key: &PrKey) -> Result<(), String> {
        {
            let mut state = locked(&self.state);
            if !state.running.contains_key(key) && !state.starting.contains_key(key) {
                return Err(review::not_running(key));
            }
            state.cancelled.insert(key.clone());
        }
        review::cancel(key).inspect_err(|_| { locked(&self.state).cancelled.remove(key); })
    }

    fn capture(self: &Arc<Self>, key: PrKey, start: Start) -> Reply {
        {
            let mut state = locked(&self.state);
            if matches!(state.captures.get(&key), Some(Status::Running(_))) || !state.launching.insert(key.clone()) {
                return Ok(Value::Null);
            }
        }
        self.look_at_captures(false);
        let hub = self.clone();
        thread::spawn(move || {
            let done = visual_run::launch(&key, start);
            locked(&hub.state).launching.remove(&key);
            hub.look_at_captures(false);
            if let Err(error) = done {
                hub.fail(error);
            }
        });
        Ok(Value::Null)
    }

    fn check_flags(self: &Arc<Self>, review: Review) -> Reply {
        let key = review.meta.key.clone();
        if !locked(&self.state).checking.insert(key.clone()) {
            return Ok(Value::Null);
        }
        let checking = |hub: &Hub| hub.publish(|| Event::Checking(locked(&hub.state).checking.clone()));
        checking(self);
        let hub = self.clone();
        thread::spawn(move || {
            let checked = verify::check(&review).and_then(|checked| hub.db.edit(&review.id, |findings| Ok(checked.record(findings))));
            locked(&hub.state).checking.remove(&key);
            checking(&hub);
            let told = hub.publish_pr(&key, false);
            if let Some(error) = checked.unwrap_or_else(Some).or(told.err()) {
                hub.fail(format!("Your flags were not all checked: {error}"));
            }
        });
        Ok(Value::Null)
    }

    fn post(&self, post: &Post) -> Reply {
        let review = post.review.as_ref().map(|id| self.db.review(id)).transpose()?;
        let id = post.review.as_deref().unwrap_or_default();
        let keep = |pictures: &BTreeMap<usize, Vec<_>>| self.db.edit(id, |findings| {
            for (&at, pictures) in pictures {
                if let Some(finding) = findings.get_mut(at) {
                    finding.pictures.clone_from(pictures);
                }
            }
            Ok(())
        });
        let mut posted = post::post(post, review.as_ref(), &keep)?;
        if let Some(review) = review {
            // GitHub has it, so from here on nothing may look like it failed.
            let noted = self.db.edit(id, |findings| {
                for &at in posted.posted.iter().chain(&posted.skipped).filter(|_| posted.retry.is_none()) {
                    if let Some(finding) = findings.get_mut(at) {
                        finding.decision = Some(Decision::Posted);
                    }
                }
                Ok(())
            });
            let submitted = if posted.submitted { self.db.submitted(id, &post::status(review.submitted, post.submission, &post.head)) } else { Ok(()) };
            posted.unsaved = noted.and(submitted).and_then(|()| self.publish_pr(&post.key, false)).err();
        }
        reply(posted)
    }

    fn ask(self: &Arc<Self>, key: PrKey, model: String, question: String) -> Reply {
        let turn = Turn::new(question)?;
        {
            // One question at a time, whichever window asks.
            let mut state = locked(&self.state);
            if self.db.turns(&key)?.iter().any(|turn| !turn.done) {
                return Err("The last question is still being answered.".into());
            }
            self.db.set_turn(&key, &turn)?;
            state.stopped.remove(&key);
        }
        self.publish_chat(&key);
        let hub = self.clone();
        thread::spawn(move || {
            let mut turn = turn;
            match hub.prepare_chat(&key, &model) {
                Ok(session) => chat::ask(&session, &mut turn, |text| hub.write_answer(&key, text)),
                Err(error) => (turn.done, turn.error) = (true, Some(error)),
            }
            hub.end_turn(&key, &turn);
        });
        Ok(Value::Null)
    }

    fn prepare_chat(&self, key: &PrKey, model: &str) -> Result<String, String> {
        let session = chat::prepare(key, model, self.db.chat_session(key)?)?;
        self.db.set_chat_session(key, &session)?;
        if locked(&self.state).stopped.remove(key) { Err(chat::STOPPED.into()) } else { Ok(session) }
    }

    fn write_answer(&self, key: &PrKey, text: &str) {
        self.publish(|| {
            locked(&self.state).answers.insert(key.clone(), text.to_owned());
            Event::Answer { key: key.clone(), text: text.to_owned() }
        });
    }

    fn end_turn(&self, key: &PrKey, turn: &Turn) {
        if let Err(error) = self.db.set_turn(key, turn) {
            self.fail(error);
        }
        locked(&self.state).answers.remove(key);
        self.publish_chat(key);
    }

    /// Goes on with a turn that a server before this one started.
    fn resume(&self, key: &PrKey, mut turn: Turn) {
        match self.db.chat_session(key) {
            Ok(Some(session)) => chat::resume(&session, &mut turn),
            _ => (turn.done, turn.error) = (true, Some("Sift stopped before it asked this.".into())),
        }
        self.end_turn(key, &turn);
    }
}

fn respond(request: Request, value: &Value) -> Result<(), String> {
    let kind = Header::from_bytes("Content-Type", "application/json").expect("a valid header");
    request.respond(Response::from_string(value.to_string()).with_header(kind)).map_err(|e| e.to_string())
}

fn stream(out: &mut impl Write, events: &Receiver<Event>) -> std::io::Result<()> {
    out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
    loop {
        match events.recv_timeout(PULSE) {
            Ok(event) => write!(out, "data: {}\n\n", json!(event))?,
            Err(RecvTimeoutError::Timeout) => out.write_all(b": still here\n\n")?,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        out.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visual_review_that_stops_says_so_once() {
        let key = PrKey::new("o/r", 1);
        let running = Status::Running(Log::default());
        for (before, now, expected) in [
            (Some(&running), running.clone(), None),
            (Some(&running), Status::Waiting("Stop it?".into()), Some(Some("The visual review needs you"))),
            (Some(&running), Status::Waiting("You cancelled it. Reply to go on from here, or start over.".into()), Some(None)),
            (Some(&running), Status::Done, Some(Some("Your screens are ready"))),
            (Some(&Status::Done), Status::Done, None),
            (None, Status::Waiting("old".into()), None),
        ] {
            let before = before.map(|status| (key.clone(), status.clone())).into_iter().collect();
            let news = stopped(&before, &BTreeMap::from([(key.clone(), now.clone())]));
            assert_eq!(news.first().map(|(_, news)| *news), expected, "{before:?} to {now:?}");
        }
    }
}
