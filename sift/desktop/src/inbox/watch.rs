//! Keeps the inbox current: reloads when GitHub says something changed, and takes your marks.
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use chrono::{DateTime, Utc};

use super::github::{self, Gh};
use super::Row;
use super::rows::{self, Marking};
use crate::paths;
use crate::pr::PrKey;

/// GitHub's X-Poll-Interval for notifications.
const POLL: Duration = Duration::from_secs(60);

/// Reloads anyway after this long, because CI and merge state change without a notification.
fn sweep() -> chrono::Duration {
    chrono::Duration::minutes(5)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Reload,
    Mark(Marking, Vec<PrKey>),
}

/// The inbox as it now is. `rows` is `None` until a load has succeeded.
#[derive(Debug, Default)]
pub struct Update {
    pub rows: Option<Vec<Row>>,
    /// The PRs that newly need you.
    pub alerts: Vec<Alert>,
    pub error: String,
    /// Whether the rows are new from GitHub, not only marked.
    pub reloaded: bool,
}

#[derive(Debug, PartialEq)]
pub struct Alert {
    pub key: PrKey,
    pub text: String,
}

/// Keeps the inbox current until `commands` closes, telling `update` every change.
pub fn watch(commands: Receiver<Command>, update: impl FnMut(Update)) {
    let gh: Box<Gh<'static>> = Box::new(github::run_gh);
    let marks = paths::inbox_marks();
    let load = {
        let marks = marks.clone();
        Box::new(move || {
            let snapshot = github::fetch(&github::run_gh)?;
            Ok(rows::build(snapshot.prs, &snapshot.requested, &snapshot.threads, &rows::load_marks(&marks)?, &snapshot.viewer))
        })
    };
    Watch { load, gh, marks, cache: paths::inbox_rows(), now: Utc::now, rows: None, tag: String::new(), updated: None }.run(commands, POLL, update);
}

struct Watch {
    load: Box<dyn Fn() -> Result<Vec<Row>, String>>,
    gh: Box<Gh<'static>>,
    marks: PathBuf,
    cache: PathBuf,
    now: fn() -> DateTime<Utc>,
    rows: Option<Vec<Row>>,
    tag: String,
    updated: Option<DateTime<Utc>>,
}

impl Watch {
    fn run(mut self, commands: Receiver<Command>, poll: Duration, mut update: impl FnMut(Update)) {
        self.reload(&mut update);
        loop {
            match commands.recv_timeout(poll) {
                Ok(Command::Reload) => self.reload(&mut update),
                Ok(Command::Mark(marking, keys)) => self.mark(marking, &keys, &mut update),
                Err(RecvTimeoutError::Timeout) if self.due() => self.reload(&mut update),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn due(&mut self) -> bool {
        if self.updated.is_none_or(|updated| (self.now)() - updated >= sweep()) {
            return true;
        }
        let tag = github::notifications_tag(&self.gh, &self.tag);
        let changed = !matches!(&tag, Ok(tag) if *tag == self.tag);
        self.tag = tag.unwrap_or_default();
        changed
    }

    fn reload(&mut self, update: &mut impl FnMut(Update)) {
        let next = match (self.load)() {
            Ok(next) => next,
            Err(error) => return update(self.update(Vec::new(), error)),
        };
        let alerts = match (&self.rows, self.updated) {
            (Some(before), Some(_)) => rows::alerts(before, &next).into_iter().map(|(row, signal)| Alert { key: row.key(), text: signal.says() }).collect(),
            _ => Vec::new(),
        };
        (self.rows, self.updated) = (Some(next), Some((self.now)()));
        self.save();
        update(Update { reloaded: true, ..self.update(alerts, String::new()) });
    }

    fn mark(&mut self, marking: Marking, keys: &[PrKey], update: &mut impl FnMut(Update)) {
        let now = (self.now)();
        let mut rows = self.rows.take().unwrap_or_default();
        let mut errors = Vec::new();
        let mut read = Vec::new();
        for row in rows.iter_mut().filter(|row| keys.contains(&row.key())) {
            if (marking == Marking::Read || marking == Marking::Hidden && row.unread) && !row.thread_id.is_empty() {
                read.push(row.thread_id.clone());
            }
            errors.extend(rows::mark(&self.marks, row, marking, now).err());
        }
        self.rows = Some(rows);
        self.save();
        update(self.update(Vec::new(), errors.join("\n")));
        for thread in read {
            if let Err(error) = github::read_on_github(&self.gh, &thread) {
                update(self.update(Vec::new(), error));
            }
        }
    }

    fn update(&self, alerts: Vec<Alert>, error: String) -> Update {
        Update { rows: self.rows.clone(), alerts, error, reloaded: false }
    }

    /// Keeps the rows for the window's next start.
    fn save(&self) {
        if let (Some(rows), Some(dir)) = (&self.rows, self.cache.parent())
            && let Ok(data) = serde_json::to_vec(rows)
        {
            let _ = fs::create_dir_all(dir).and_then(|()| fs::write(&self.cache, data));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};

    use chrono::TimeZone;

    use super::*;
    use crate::inbox::{Kind, Pr, Signal};
    use crate::process::Scratch;

    fn start() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 1, 9, 0, 0).unwrap()
    }

    fn row(number: u64, hour: i64, thread: &str) -> Row {
        let at = Some(start() + chrono::Duration::hours(hour));
        Row {
            pr: Pr { repo: "o/r".into(), number, ..Pr::default() }, unread: true, thread_id: thread.into(),
            signals: vec![Signal { kind: Kind::Reply, who: "ada".into(), at, url: String::new(), count: 0 }], ..Row::default()
        }
    }

    fn key(number: u64) -> Vec<PrKey> {
        vec![PrKey::new("o/r", number)]
    }

    /// Runs a watch over `loads` through `commands`, and returns its updates and what it read on GitHub.
    fn run(loads: Vec<Result<Vec<Row>, String>>, commands: Vec<Command>) -> (Vec<Update>, Vec<String>) {
        let dir = Scratch::new("watch").unwrap();
        let patched = Arc::new(Mutex::new(Vec::new()));
        let gh = {
            let patched = patched.clone();
            Box::new(move |args: &[&str]| {
                patched.lock().unwrap().push(args.last().unwrap().to_string());
                Ok(Vec::new())
            })
        };
        let loaded = Cell::new(0);
        let load = Box::new(move || {
            loaded.set(loaded.get() + 1);
            loads[loaded.get() - 1].clone()
        });
        let (tx, rx) = mpsc::channel();
        commands.into_iter().for_each(|command| tx.send(command).unwrap());
        drop(tx);
        let mut updates = Vec::new();
        let watch = Watch { load, gh, marks: dir.0.join("marks.json"), cache: dir.0.join("rows.json"), now: || start() + chrono::Duration::hours(5), rows: None, tag: String::new(), updated: None };
        watch.run(rx, Duration::from_secs(3600), |update| updates.push(update));
        let patched = patched.lock().unwrap().clone();
        (updates, patched)
    }

    #[test]
    fn the_watch_reports_news_and_takes_marks() {
        type Case = (&'static str, Vec<Vec<Row>>, Vec<Command>, Vec<&'static str>, Vec<(bool, bool)>, Vec<&'static str>);
        let cases: Vec<Case> = vec![
            ("the first rows are no news", vec![vec![row(1, 0, "")]], vec![], vec![""], vec![(true, false)], vec![]),
            ("a new reply alerts", vec![vec![row(1, 0, "")], vec![row(1, 0, ""), row(2, 1, "")]], vec![Command::Reload],
                vec!["", "o/r#2 ada replied in your thread"], vec![(true, false), (true, false)], vec![]),
            ("read marks here and on GitHub", vec![vec![row(1, 0, "77")]], vec![Command::Mark(Marking::Read, key(1))],
                vec!["", ""], vec![(true, false), (false, false)], vec!["notifications/threads/77"]),
            ("unread stays local", vec![vec![row(1, 0, "")]], vec![Command::Mark(Marking::Read, key(1)), Command::Mark(Marking::Unread, key(1))],
                vec!["", "", ""], vec![(true, false), (false, false), (true, false)], vec![]),
            ("hide marks read on GitHub and unhide restores locally", vec![vec![row(1, 0, "88")]], vec![Command::Mark(Marking::Hidden, key(1)), Command::Mark(Marking::Shown, key(1))],
                vec!["", "", ""], vec![(true, false), (false, true), (false, false)], vec!["notifications/threads/88"]),
        ];
        for (name, loads, commands, alerts, first_row, patched) in cases {
            let (updates, read) = run(loads.into_iter().map(Ok).collect(), commands);
            let said: Vec<String> = updates.iter().map(|update| update.alerts.iter().map(|alert| format!("{} {}", alert.key.id(), alert.text)).collect::<Vec<_>>().join(", ")).collect();
            let rows: Vec<(bool, bool)> = updates.iter().map(|update| update.rows.as_ref().map(|rows| (rows[0].unread, rows[0].hidden)).unwrap()).collect();
            assert_eq!((said, rows, read), (alerts.iter().map(|alert| alert.to_string()).collect(), first_row, patched.iter().map(|p| p.to_string()).collect()), "{name}");
        }
    }

    #[test]
    fn a_failed_load_is_reported_and_the_watch_goes_on() {
        let (updates, _) = run(vec![Err("offline".into()), Err("offline".into())], vec![Command::Reload]);
        let errors: Vec<(&str, bool)> = updates.iter().map(|update| (update.error.as_str(), update.rows.is_some())).collect();
        assert_eq!(errors, [("offline", false), ("offline", false)]);
    }
}
