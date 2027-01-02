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
use std::thread;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::opencode::{self, Event};
use crate::pr::PrKey;
use crate::settings::Settings;
use crate::process::{exit_code, hold, interrupt, is_held, replace_file, run_sift, unique_id};
use crate::{git, paths, visual};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub enum Status {
    Running(Log),
    /// With what the agent said last.
    Waiting(String),
    Failed(String),
    Done,
}

impl Status {
    /// Whether the agent is stuck without you. A run that you cancelled is not.
    pub fn needs_answer(&self) -> bool {
        matches!(self, Status::Waiting(said) if said != CANCELLED)
    }
}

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

const LEGACY_CLAUDE_ERROR: &str = "Claude Code is not logged in. Run `claude auth login` in a terminal.";
const CANCELLED: &str = "You cancelled it. Reply to go on from here, or start over.";

#[derive(Serialize, Deserialize)]
struct Saved {
    #[serde(flatten)]
    key: PrKey,
    model: String,
    session: String,
    #[serde(default)]
    webkit: bool,
    started: SystemTime,
    said: String,
    log: Log,
    /// The OpenCode process of the latest turn.
    process: Option<u32>,
    done: bool,
    #[serde(default)]
    failed: bool,
}

impl Saved {
    fn new(key: &PrKey, model: String, session: String, webkit: bool) -> Saved {
        Saved { key: key.clone(), model, session, webkit, started: SystemTime::now(), said: String::new(), log: Log::default(), process: None, done: false, failed: false }
    }
}

pub fn main(args: &[String]) -> i32 {
    let Some((key, start)) = parse(args) else {
        eprintln!("usage: sift visual <owner/repo> <pr> (<provider/model#variant> | --reply <text>)");
        return 2;
    };
    exit_code(review(&key, start))
}

/// Runs `sift visual` apart from this process, until it is done or needs an answer.
pub fn launch(key: &PrKey, start: Start) -> Result<(), String> {
    run_sift("visual", "visual review", key, &args(key, start))
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub enum Start {
    New { model: String },
    Reply(String),
}

/// What `parse` reads back.
fn args(key: &PrKey, start: Start) -> Vec<String> {
    let start = match start {
        Start::New { model } => vec![model],
        Start::Reply(text) => vec!["--reply".into(), text],
    };
    [key.repo.clone(), key.number.to_string()].into_iter().chain(start).collect()
}

fn parse(args: &[String]) -> Option<(PrKey, Start)> {
    let (repo, number, start) = match args {
        [repo, number, flag, text] if flag == "--reply" => (repo, number, Start::Reply(text.clone())),
        [repo, number, model] => (repo, number, Start::New { model: model.clone() }),
        _ => return None,
    };
    Some((PrKey::new(repo, number.parse().ok()?), start))
}

struct Files(PathBuf);

impl Files {
    fn of(store: &Path, key: &PrKey) -> Files {
        Files(store.join("visual").join(key.file_name()))
    }

    fn named(&self, extension: &str) -> PathBuf {
        self.0.with_added_extension(extension)
    }

    /// Exists from when you cancel the run until it stops.
    fn cancelled(&self) -> PathBuf {
        self.named("cancelled")
    }

    fn create_dir(&self) -> Result<(), String> {
        self.0.parent().map_or(Ok(()), fs::create_dir_all).map_err(|e| e.to_string())
    }

    /// Held while the run goes on.
    fn lock(&self) -> PathBuf {
        self.named("lock")
    }

    fn read(&self) -> Option<Saved> {
        serde_json::from_slice(&fs::read(self.named("json")).ok()?).ok()
    }

    fn write(&self, saved: &Saved) -> Result<(), String> {
        replace_file(&self.named("json"), serde_json::to_vec_pretty(saved).map_err(|e| e.to_string())?)
    }
}

fn review(key: &PrKey, start: Start) -> Result<(), String> {
    let clone = git::clone_for(key)?;
    let files = Files::of(&paths::store(), key);
    files.create_dir()?;
    let _lock = hold(&files.lock()).ok_or_else(|| format!("A visual review of {} is already running.", key.short()))?;

    let (mut saved, message) = match start {
        Start::New { model } => {
            let webkit = Settings::load(&paths::settings())?.webkit_visual_reviews;
            let message = brief(key, webkit, &model);
            (Saved::new(key, model, format!("ses_visual{}", unique_id()?), webkit), message)
        }
        Start::Reply(text) => {
            let saved = files.read().ok_or_else(|| format!("No visual review of {} is waiting for a reply.", key.short()))?;
            // The last turn ended before the agent heard of the PR.
            let message = if saved.process.is_none() { format!("{}\n\n{text}", brief(key, saved.webkit, &saved.model)) } else { text };
            (Saved { said: String::new(), process: None, done: false, failed: false, ..saved }, message)
        }
    };
    let _ = fs::remove_file(files.cancelled());
    files.write(&saved)?;
    let ended = capture(&files, &mut saved, &clone, &message)?;
    saved.done = ended.is_ok() && saved.said.ends_with(FINISHED) && visual::captured_since(&clone, key.number, saved.started);
    if fs::remove_file(files.cancelled()).is_ok() {
        saved.said = CANCELLED.into();
    } else if let Err(error) = ended {
        saved.failed = true;
        saved.said = error;
    } else if saved.said.is_empty() {
        saved.failed = true;
        saved.said = "It stopped without saying why.".into();
    }
    files.write(&saved)
}

/// Has the agent take its turn, and returns how that ended. It does nothing when the run is
/// cancelled before it.
fn capture(files: &Files, saved: &mut Saved, clone: &Path, message: &str) -> Result<Result<(), String>, String> {
    let Some(_turn) = turn(files, saved)? else { return Ok(Ok(())) };
    let checkout = match latest_skill(clone, &saved.key) {
        Ok(checkout) => checkout,
        Err(error) => return Ok(Err(error)),
    };
    let mut agent = opencode::agent(&checkout, "sift-visual", &saved.model);
    agent.args(["--session", &saved.session, "--title", &format!("#{} visual review", saved.key.number), "--", message]);
    Ok(opencode::follow(&mut agent, |event| {
        match &event {
            Event::Started(process) => saved.process = Some(*process),
            Event::Text(text) => {
                saved.log.add(text);
                saved.said = text.trim().to_owned();
            }
            Event::Tool { name, detail, output } => saved.log.add([output, detail, name].into_iter().find(|text| !text.trim().is_empty()).unwrap_or(name)),
        }
        if let Err(error) = files.write(saved) {
            eprintln!("{error}");
        }
        // It was cancelled before there was a process to interrupt.
        if let (Event::Started(process), true) = (&event, files.cancelled().exists()) {
            let _ = interrupt(&[*process]);
        }
    }))
}

/// A checkout with the newest skill. Runs share it, so only the one whose turn it is may ask.
fn latest_skill(clone: &Path, key: &PrKey) -> Result<PathBuf, String> {
    let checkout = paths::default_branch_of(key);
    git::check_out_default_branch(clone, &checkout).map_err(|error| format!("{error}\nCould not get the latest visual-review skill of {}.", key.repo))?;
    if visual::can_capture(&checkout) { Ok(checkout) } else { Err(format!("{} has no visual-review skill on its default branch.", key.repo)) }
}

/// Interrupts a run, which then waits for a reply.
pub fn cancel(store: &Path, key: &PrKey) -> Result<(), String> {
    let files = Files::of(store, key);
    fs::write(files.cancelled(), "").map_err(|e| e.to_string())?;
    files.read().filter(|_| is_held(&files.lock())).and_then(|saved| saved.process).map_or(Ok(()), |process| interrupt(&[process]))
}

fn brief(key: &PrKey, webkit: bool, model: &str) -> String {
    let task = format!("Run the visual-review skill, {}, for {} as reviewer.", visual::SKILL, key.url());
    if !webkit {
        return format!("{task}\n\nUse Playwright only. Skip fixture discovery and run the complete live visual-review workflow.");
    }
    let workflow = include_str!("../../review/visual-webkit.md").trim();
    let dir = paths::settings().with_file_name("fixtures").join(key.repo.replace('/', "_"));
    let mut fixtures = Vec::new();
    if let Ok(entries) = fs::read_dir(dir.join("seeds")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "json") && path.is_file() {
                fixtures.push(path.display().to_string());
            }
        }
        fixtures.sort();
    }
    let pack = dir.join(format!("pr-{}.json", key.number));
    if pack.is_file() {
        fixtures.insert(0, pack.display().to_string());
    }
    let prep = crate::models::Tiers::of(model).verification;
    format!("{task}\n\nPreparation model: {prep}\n\n{workflow}\n\nAvailable local fixtures: {}", serde_json::json!(fixtures))
}

/// Waits until no other run is capturing, because each starts the whole product. `None` when it is
/// cancelled before that.
fn turn(files: &Files, saved: &mut Saved) -> Result<Option<File>, String> {
    let queue = File::create(files.0.with_file_name("queue.lock")).map_err(|e| e.to_string())?;
    if queue.try_lock().is_ok() {
        return Ok(Some(queue));
    }
    saved.log.add("Waiting for the screens of another PR.");
    files.write(saved)?;
    while queue.try_lock().is_err() {
        if files.cancelled().exists() {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(250));
    }
    Ok(Some(queue))
}

pub fn load(store: &Path) -> BTreeMap<PrKey, Status> {
    let files = fs::read_dir(store.join("visual")).into_iter().flatten().flatten().map(|entry| entry.path());
    files
        .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        .filter_map(|path| {
            let files = Files(path.with_extension(""));
            // Looked at before the file: a run writes its last word before it lets go.
            let running = is_held(&files.lock());
            let saved = files.read()?;
            let status = if running {
                Status::Running(saved.log)
            } else if saved.done {
                Status::Done
            } else if saved.failed || saved.said == LEGACY_CLAUDE_ERROR {
                Status::Failed(saved.said)
            } else {
                Status::Waiting(saved.said)
            };
            Some((saved.key, status))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_is_told_how_to_finish() {
        assert!(include_str!("../../review/agents/sift-visual.md").contains(&format!("the line `{FINISHED}`")));
    }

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
            let key = PrKey::new("o/r", 7);
            assert_eq!(parse(&args(&key, start.clone())), Some((key, start)));
        }
        for wrong in [&["o/r", "x", "a/b"][..], &["o/r", "7"], &["o/r", "7", "a/b", "c"]] {
            assert_eq!(parse(&wrong.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>()), None, "{wrong:?}");
        }
    }
}
