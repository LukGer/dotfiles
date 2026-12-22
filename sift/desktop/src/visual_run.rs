//! Runs a repository's `visual-review` skill on a PR, in OpenCode and without a terminal.
//!
//! Usage: sift visual <owner/repo> <pr> <provider/model#variant>
//!        sift visual <owner/repo> <pr> --reply <text>
//!
//! When the agent needs the reader, it ends its turn with a question. The run then waits until a
//! reply continues its session.
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::commands::{has_visual_review, run};
use crate::store::{PrKey, beside};
use crate::opencode::{self, Event};
use crate::{paths, visual};

/// Where a visual review stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Running(Log),
    /// With what the agent said last.
    Waiting(String),
    Done,
}

/// The latest output of a run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Log {
    /// Each with its number in the whole output.
    pub lines: Vec<(usize, String)>,
}

impl Log {
    pub const KEPT: usize = 6;
    const WIDEST: usize = 300;

    fn add(&mut self, text: &str) {
        let next = self.lines.last().map_or(0, |(number, _)| number + 1);
        let lines = text.lines().map(str::trim).filter(|line| !line.is_empty()).map(|line| line.chars().take(Self::WIDEST).collect());
        self.lines.extend((next..).zip(lines));
        self.trim();
    }

    fn trim(&mut self) {
        self.lines.drain(..self.lines.len().saturating_sub(Self::KEPT));
    }

    /// This log one line closer to the latest, so that lines which came together still move in one
    /// by one. `KEPT` steps always catch up.
    pub fn follow(mut self, latest: &Log) -> Log {
        let last = self.lines.last().map(|(number, _)| *number);
        let Some(next) = latest.lines.iter().find(|(number, _)| Some(*number) > last) else { return latest.clone() };
        self.lines.push(next.clone());
        self.trim();
        self
    }
}

/// The agent ends its last message with this, so that a question after the captures still waits.
const FINISHED: &str = "VISUAL REVIEW FINISHED";

#[derive(Serialize, Deserialize)]
struct Saved {
    repo: String,
    pr: u64,
    model: String,
    session: String,
    started: SystemTime,
    said: String,
    log: Log,
    /// The OpenCode process of the latest turn.
    process: Option<u32>,
    done: bool,
}

pub fn main(args: &[String]) -> i32 {
    let Some((key, start)) = parse(args) else {
        eprintln!("usage: sift visual <owner/repo> <pr> (<provider/model#variant> | --reply <text>)");
        return 2;
    };
    match review(&key, start) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Start {
    New { model: String },
    Reply(String),
}

impl Start {
    /// The arguments that `parse` reads back.
    pub fn args(self) -> Vec<String> {
        match self {
            Start::New { model } => vec![model],
            Start::Reply(text) => vec!["--reply".into(), text],
        }
    }
}

fn parse(args: &[String]) -> Option<(PrKey, Start)> {
    let (repo, number, start) = match args {
        [repo, number, flag, text] if flag == "--reply" => (repo, number, Start::Reply(text.clone())),
        [repo, number, model] => (repo, number, Start::New { model: model.clone() }),
        _ => return None,
    };
    Some((PrKey::new(repo, number.parse().ok()?), start))
}

fn dir(store: &Path) -> PathBuf {
    store.join("visual")
}

/// The path of a PR's run without an extension.
fn base(store: &Path, key: &PrKey) -> PathBuf {
    dir(store).join(format!("{}__{}", key.repo.replace('/', "_"), key.number))
}

fn review(key: &PrKey, start: Start) -> Result<(), String> {
    let clone = paths::clone_of(&key.repo);
    if !has_visual_review(&clone) {
        return Err(format!("{} has no visual-review skill.", clone.display()));
    }
    let base = base(&paths::store(), key);
    fs::create_dir_all(dir(&paths::store())).map_err(|e| e.to_string())?;
    let _lock = hold(&base).ok_or_else(|| format!("A visual review of {} is already running.", key.short()))?;

    let (mut saved, message) = match start {
        Start::New { model } => {
            let id = run(&mut Command::new("uuidgen"))?;
            let session = format!("ses_visual{}", String::from_utf8_lossy(&id).trim().to_lowercase().replace('-', ""));
            (Saved { repo: key.repo.clone(), pr: key.number, model, session, started: SystemTime::now(), said: String::new(), log: Log::default(), process: None, done: false }, brief(key))
        }
        Start::Reply(text) => {
            let saved = read(&base).ok_or_else(|| format!("No visual review of {} is waiting for a reply.", key.short()))?;
            (Saved { said: String::new(), process: None, done: false, ..saved }, text)
        }
    };
    let _ = fs::remove_file(beside(&base, "cancelled"));
    write(&base, &saved)?;

    let mut command = opencode::command(&clone);
    command.args(["run", "--format", "json", "--agent", "sift-visual", "--model", &saved.model, "--session", &saved.session, "--title", &format!("#{} visual review", key.number), "--", &message]);
    let ended = opencode::render_run(&mut command, |event| {
        match &event {
            Event::Started(process) => saved.process = Some(*process),
            Event::Text(text) => {
                saved.log.add(text);
                saved.said = text.trim().to_owned();
            }
            Event::Tool { label, output } => saved.log.add(if output.trim().is_empty() { label } else { output }),
        }
        if let Err(error) = write(&base, &saved) {
            eprintln!("{error}");
        }
        // It was cancelled before there was a process to interrupt.
        if let (Event::Started(process), true) = (&event, beside(&base, "cancelled").exists()) {
            let _ = interrupt(*process);
        }
    });
    saved.done = ended.is_ok() && saved.said.ends_with(FINISHED) && visual::captured_since(&clone, key.number, saved.started);
    if fs::remove_file(beside(&base, "cancelled")).is_ok() {
        saved.said = "You cancelled it. Reply to go on from here, or start over.".into();
    } else if let Err(error) = ended {
        saved.said = error;
    } else if saved.said.is_empty() {
        saved.said = "It stopped without saying why.".into();
    }
    write(&base, &saved)
}

/// Interrupts a run, which then waits for a reply.
pub fn cancel(store: &Path, key: &PrKey) -> Result<(), String> {
    let base = base(store, key);
    fs::write(beside(&base, "cancelled"), "").map_err(|e| e.to_string())?;
    read(&base).filter(|_| held(&base)).and_then(|saved| saved.process).map_or(Ok(()), interrupt)
}

fn interrupt(process: u32) -> Result<(), String> {
    run(Command::new("kill").args(["-INT", &process.to_string()])).map(drop)
}

fn brief(key: &PrKey) -> String {
    format!("Run the visual-review skill, .agents/skills/visual-review/SKILL.md, for {} as reviewer.", key.url())
}

/// Marks the run as going on for as long as the file lives. Sift takes the same lock for a moment
/// to see whether anyone holds it, so this tries more than once.
fn hold(base: &Path) -> Option<File> {
    let lock = File::create(beside(base, "lock")).ok()?;
    for _ in 0..20 {
        if lock.try_lock().is_ok() {
            return Some(lock);
        }
        thread::sleep(Duration::from_millis(25));
    }
    None
}

fn held(base: &Path) -> bool {
    File::open(beside(base, "lock")).is_ok_and(|lock| lock.try_lock_shared().is_err())
}

fn read(base: &Path) -> Option<Saved> {
    serde_json::from_slice(&fs::read(beside(base, "json")).ok()?).ok()
}

/// Replaces the file in one step, because Sift reads it while the run goes on.
fn write(base: &Path, saved: &Saved) -> Result<(), String> {
    let (file, partial) = (beside(base, "json"), beside(base, "json.tmp"));
    let json = serde_json::to_vec_pretty(saved).map_err(|e| e.to_string())?;
    fs::write(&partial, json).and_then(|()| fs::rename(&partial, &file)).map_err(|e| format!("{}: {e}", file.display()))
}

/// Every PR's latest run.
pub fn load(store: &Path) -> BTreeMap<PrKey, Status> {
    let files = fs::read_dir(dir(store)).into_iter().flatten().flatten().map(|entry| entry.path());
    files
        .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        .filter_map(|path| {
            let base = path.with_extension("");
            // Looked at before the file: a run writes its last word before it lets go.
            let running = held(&base);
            let saved = read(&base)?;
            let status = match (running, saved.done) {
                (true, _) => Status::Running(saved.log),
                (false, true) => Status::Done,
                (false, false) => Status::Waiting(saved.said),
            };
            Some((PrKey::new(saved.repo, saved.pr), status))
        })
        .collect()
}

/// Saves a made-up run. One that is going on stays so until Sift quits.
#[cfg(debug_assertions)]
pub fn pretend(store: &Path, key: &PrKey, said: &str, running: bool) {
    fs::create_dir_all(dir(store)).expect("the temporary directory is writable");
    let base = base(store, key);
    let mut log = Log::default();
    log.add(said);
    let saved = Saved { repo: key.repo.clone(), pr: key.number, model: "a/b".into(), session: "ses_visual".into(), started: SystemTime::now(), said: said.into(), log, process: None, done: false };
    write(&base, &saved).expect("the temporary directory is writable");
    if running {
        std::mem::forget(hold(&base));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_keeps_the_latest_lines_and_their_numbers() {
        let mut log = Log::default();
        for (text, first, lines) in [("one\n\n  two ", 0, &["one", "two"][..]), ("3\n4\n5\n6\n7", 1, &["two", "3", "4", "5", "6", "7"]), ("", 1, &["two", "3", "4", "5", "6", "7"]), ("a\nb\nc\nd\ne\nf\ng", 8, &["b", "c", "d", "e", "f", "g"])] {
            log.add(text);
            assert_eq!(log.lines, (first..).zip(lines.iter().map(|line| line.to_string())).collect::<Vec<_>>(), "{text}");
        }
    }

    #[test]
    fn lines_that_came_together_are_followed_one_by_one() {
        let log = |numbers: &[usize]| Log { lines: numbers.iter().map(|n| (*n, n.to_string())).collect() };
        for (shown, latest, steps) in [
            (&[][..], &[0, 1][..], &[&[0][..], &[0, 1], &[0, 1]][..]),
            (&[0, 1], &[0, 1, 2, 3], &[&[0, 1, 2], &[0, 1, 2, 3]]),
            // Lines that came and went between two looks are skipped.
            (&[0, 1, 2, 3, 4, 5], &[20, 21, 22, 23, 24, 25], &[&[1, 2, 3, 4, 5, 20], &[2, 3, 4, 5, 20, 21], &[3, 4, 5, 20, 21, 22], &[4, 5, 20, 21, 22, 23], &[5, 20, 21, 22, 23, 24], &[20, 21, 22, 23, 24, 25]]),
            // A new run counts from the start.
            (&[7, 8], &[0], &[&[0]]),
        ] {
            let mut shown = log(shown);
            for step in steps {
                shown = shown.follow(&log(latest));
                assert_eq!(shown, log(step), "towards {latest:?}");
            }
        }
    }

    #[test]
    fn arguments_survive_the_trip_to_the_command() {
        for start in [Start::New { model: "a/b#high".into() }, Start::Reply("--yes, stop it".into())] {
            let args: Vec<String> = ["o/r".to_owned(), "7".to_owned()].into_iter().chain(start.clone().args()).collect();
            assert_eq!(parse(&args), Some((PrKey::new("o/r", 7), start)));
        }
        for wrong in [&["o/r", "x", "a/b"][..], &["o/r", "7"], &["o/r", "7", "a/b", "c"]] {
            assert_eq!(parse(&wrong.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>()), None, "{wrong:?}");
        }
    }
}
