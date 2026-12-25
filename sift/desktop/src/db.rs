//! What Sift remembers, in SQLite: reviews with your decisions, read marks and chats. Only the
//! server writes it. Agents write files, which `take_in` copies here once they are finished; from
//! then on the files are only a record of what the agent said.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use rusqlite::types::Type;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::chat::Turn;
use crate::inbox::{Mark, Row};
use crate::pr::PrKey;
use crate::store::{Finding, Findings, Review, Saved};

/// Each brings the database one version further. Never change one that was released: add another.
const MIGRATIONS: &[&str] = &["
    CREATE TABLE reviews (
        id TEXT PRIMARY KEY, repo TEXT NOT NULL, pr INTEGER NOT NULL,
        meta TEXT NOT NULL, summary TEXT NOT NULL,
        submitted TEXT, unopened INTEGER NOT NULL, saved_at INTEGER
    ) STRICT;
    CREATE INDEX reviews_of_pr ON reviews (repo, pr);
    CREATE TABLE findings (
        review TEXT NOT NULL REFERENCES reviews (id) ON DELETE CASCADE, position INTEGER NOT NULL,
        severity TEXT NOT NULL, category TEXT NOT NULL, decision TEXT, data TEXT NOT NULL,
        PRIMARY KEY (review, position)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE marks (repo TEXT NOT NULL, pr INTEGER NOT NULL, data TEXT NOT NULL, PRIMARY KEY (repo, pr)) STRICT;
    CREATE TABLE inbox (position INTEGER PRIMARY KEY, data TEXT NOT NULL) STRICT;
    CREATE TABLE looked (repo TEXT NOT NULL, pr INTEGER NOT NULL, screen TEXT NOT NULL, PRIMARY KEY (repo, pr, screen)) STRICT, WITHOUT ROWID;
    CREATE TABLE chats (repo TEXT NOT NULL, pr INTEGER NOT NULL, session TEXT NOT NULL, PRIMARY KEY (repo, pr)) STRICT;
    CREATE TABLE turns (
        id TEXT PRIMARY KEY, repo TEXT NOT NULL, pr INTEGER NOT NULL, asked INTEGER NOT NULL,
        question TEXT NOT NULL, answer TEXT NOT NULL, error TEXT, done INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX turns_of_pr ON turns (repo, pr, asked);
    CREATE TABLE done (what TEXT PRIMARY KEY) STRICT;
", "
    CREATE TABLE runs (repo TEXT NOT NULL, pr INTEGER NOT NULL, started INTEGER NOT NULL, failed TEXT, PRIMARY KEY (repo, pr)) STRICT;
"];

pub struct Db(Mutex<Connection>);

/// Where Sift kept things before it had a database.
pub struct Before {
    pub marks: PathBuf,
    pub inbox: PathBuf,
    /// The folder with the visual reviews.
    pub visual: PathBuf,
}

fn said(error: impl std::fmt::Display) -> String {
    format!("Sift's database: {error}")
}

fn json(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(said)
}

/// Column `at` of a row, which holds JSON.
fn parsed<T: DeserializeOwned>(row: &rusqlite::Row, at: usize) -> rusqlite::Result<T> {
    serde_json::from_str(&row.get::<_, String>(at)?).map_err(|e| rusqlite::Error::FromSqlConversionFailure(at, Type::Text, Box::new(e)))
}

fn millis(time: SystemTime) -> i64 {
    time.duration_since(SystemTime::UNIX_EPOCH).ok().and_then(|since| i64::try_from(since.as_millis()).ok()).unwrap_or_default()
}

fn time(millis: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(millis.try_into().unwrap_or_default())
}

pub fn file(store: &Path) -> PathBuf {
    store.join("sift.db")
}

impl Db {
    /// Opens the database of `store`, and brings it up to date.
    pub fn open(store: &Path) -> Result<Db, String> {
        Db::migrated(&file(store), MIGRATIONS)
    }

    fn migrated(file: &Path, migrations: &[&str]) -> Result<Db, String> {
        let mut connection = Connection::open(file).map_err(said)?;
        connection.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;").map_err(said)?;
        let version: usize = connection.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(said)?;
        if version > migrations.len() {
            return Err(said("a newer Sift wrote it. Run dot to update"));
        }
        if version > 0 && version < migrations.len() {
            let backup = file.with_extension(format!("v{version}.db"));
            let _ = fs::remove_file(&backup);
            connection.execute("VACUUM INTO ?1", [backup.to_string_lossy()]).map_err(said)?;
        }
        let change = connection.transaction().map_err(said)?;
        for migration in &migrations[version..] {
            change.execute_batch(migration).map_err(said)?;
        }
        change.pragma_update(None, "user_version", migrations.len()).map_err(said)?;
        change.commit().map_err(said)?;
        Ok(Db(Mutex::new(connection)))
    }

    /// For a `sift` command that runs beside the server. `None` before there is a database.
    pub fn read_only(store: &Path) -> Option<Db> {
        let file = file(store);
        let connection = file.exists().then(|| Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY))?.ok()?;
        connection.busy_timeout(Duration::from_secs(5)).ok()?;
        Some(Db(Mutex::new(connection)))
    }

    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change<T>(&self, work: impl FnOnce(&Transaction) -> Result<T, String>) -> Result<T, String> {
        let mut connection = self.connection();
        let change = connection.transaction().map_err(said)?;
        let done = work(&change)?;
        change.commit().map_err(said)?;
        Ok(done)
    }

    fn all<T>(&self, query: &str, params: impl rusqlite::Params, read: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>) -> Result<Vec<T>, String> {
        let connection = self.connection();
        let mut statement = connection.prepare_cached(query).map_err(said)?;
        statement.query_map(params, read).and_then(Iterator::collect).map_err(said)
    }

    fn execute(&self, query: &str, params: impl rusqlite::Params) -> Result<(), String> {
        self.connection().execute(query, params).map(drop).map_err(said)
    }

    /// The names of the reviews that are here.
    pub fn known(&self) -> Result<BTreeSet<String>, String> {
        self.all("SELECT id FROM reviews", [], |row| row.get(0)).map(|ids| ids.into_iter().collect())
    }

    /// Copies the finished reviews in `store` that are not here yet, and returns their PRs. The
    /// files of one that does not parse stay behind, and are named in the second list.
    pub fn take_in(&self, store: &Path) -> Result<(Vec<Review>, Vec<String>), String> {
        let known = self.known()?;
        let ready = Saved::unknown(store, &known).into_iter().filter(Saved::ready);
        let (mut taken, mut broken) = (Vec::new(), Vec::new());
        for saved in ready {
            match saved.review() {
                Ok(review) => taken.push(review),
                Err(error) => broken.push(error),
            }
        }
        self.change(|change| taken.iter().try_for_each(|review| insert(change, review)))?;
        Ok((taken, broken))
    }

    /// Copies what Sift kept in files of their own, the first time only. Take the reviews in first:
    /// they name the PRs.
    pub fn adopt(&self, before: &Before) -> Result<(), String> {
        if !self.all("SELECT what FROM done WHERE what = 'adopt'", [], |_| Ok(()))?.is_empty() {
            return Ok(());
        }
        let marks: HashMap<String, Mark> = read_json(&before.marks)?.unwrap_or_default();
        let rows: Vec<Row> = read_json(&before.inbox).ok().flatten().unwrap_or_default();
        let mut keys: BTreeSet<PrKey> = self.all("SELECT DISTINCT repo, pr FROM reviews", [], key_of)?.into_iter().collect();
        keys.extend(rows.iter().map(Row::key));
        self.change(|change| {
            change.execute("INSERT INTO done VALUES ('adopt')", []).map_err(said)?;
            for (id, mark) in &marks {
                let Some(key) = PrKey::parse(id) else { continue };
                change.execute("INSERT OR IGNORE INTO marks VALUES (?1, ?2, ?3)", params![key.repo, key.number, json(mark)?]).map_err(said)?;
            }
            for (at, row) in rows.iter().enumerate() {
                change.execute("INSERT OR IGNORE INTO inbox VALUES (?1, ?2)", params![at, json(row)?]).map_err(said)?;
            }
            for key in keys {
                let looked: Vec<String> = read_json(&before.visual.join(key.file_name()).with_added_extension("looked")).ok().flatten().unwrap_or_default();
                for screen in looked {
                    change.execute("INSERT OR IGNORE INTO looked VALUES (?1, ?2, ?3)", params![key.repo, key.number, screen]).map_err(said)?;
                }
            }
            Ok(())
        })
    }

    pub fn add(&self, review: &Review) -> Result<(), String> {
        self.change(|change| insert(change, review))
    }

    /// A PR's reviews, the newest first.
    pub fn reviews(&self, key: &PrKey) -> Result<Vec<Review>, String> {
        self.read_reviews("repo = ?1 AND pr = ?2 ORDER BY id DESC", params![key.repo, key.number])
    }

    pub fn review(&self, id: &str) -> Result<Review, String> {
        self.read_reviews("id = ?1", [id])?.pop().ok_or_else(|| said(format!("there is no review {id}")))
    }

    fn read_reviews(&self, which: &str, params: impl rusqlite::Params) -> Result<Vec<Review>, String> {
        let mut reviews = self.all(&format!("SELECT id, meta, summary, submitted, unopened, saved_at FROM reviews WHERE {which}"), params, |row| {
            Ok(Review {
                id: row.get(0)?,
                meta: parsed(row, 1)?,
                findings: parsed(row, 2)?,
                submitted: row.get(3)?,
                unopened: row.get(4)?,
                saved_at: row.get::<_, Option<i64>>(5)?.map(time),
            })
        })?;
        for review in &mut reviews {
            review.findings.findings = findings(&self.connection(), &review.id)?;
        }
        Ok(reviews)
    }

    /// Changes the findings of a review as they are now, whoever else changed them since.
    pub fn edit<T>(&self, review: &str, edit: impl FnOnce(&mut Vec<Finding>) -> Result<T, String>) -> Result<T, String> {
        self.change(|change| {
            let mut all = findings(change, review)?;
            let done = edit(&mut all)?;
            write_findings(change, review, &all)?;
            Ok(done)
        })
    }

    /// Copies your unposted flags from older reviews of the PR into its newest one.
    pub fn carry_flags(&self, key: &PrKey) -> Result<(), String> {
        let reviews = self.reviews(key)?;
        let Some([newest, older @ ..]) = Some(reviews.as_slice()).filter(|reviews| reviews.len() > 1) else { return Ok(()) };
        let mut known = newest.findings.findings.clone();
        let had = known.len();
        for finding in older.iter().flat_map(|review| &review.findings.findings) {
            if finding.flag.is_some() && finding.is_open() && known.iter().all(|other| other.flag != finding.flag) {
                known.push(finding.clone());
            }
        }
        let carried = known.split_off(had);
        if carried.is_empty() { Ok(()) } else { self.edit(&newest.id, |findings| { findings.extend(carried); Ok(()) }) }
    }

    pub fn submitted(&self, review: &str, how: &str) -> Result<(), String> {
        self.execute("UPDATE reviews SET submitted = ?2 WHERE id = ?1", [review, how])
    }

    pub fn opened(&self, key: &PrKey) -> Result<(), String> {
        self.execute("UPDATE reviews SET unopened = 0 WHERE repo = ?1 AND pr = ?2", params![key.repo, key.number])
    }

    /// Notes that a code review of the PR starts, in place of what became of the one before it.
    pub fn run_started(&self, key: &PrKey, at: SystemTime) -> Result<(), String> {
        self.execute("INSERT OR REPLACE INTO runs VALUES (?1, ?2, ?3, NULL)", params![key.repo, key.number, millis(at)])
    }

    pub fn run_failed(&self, key: &PrKey, why: &str) -> Result<(), String> {
        self.execute("UPDATE runs SET failed = ?3 WHERE repo = ?1 AND pr = ?2", params![key.repo, key.number, why])
    }

    pub fn forget_run(&self, key: &PrKey) -> Result<(), String> {
        self.execute("DELETE FROM runs WHERE repo = ?1 AND pr = ?2", params![key.repo, key.number])
    }

    /// Forgets a failure that you were told of, but not a review that started since.
    pub fn failure_seen(&self, key: &PrKey) -> Result<(), String> {
        self.execute("DELETE FROM runs WHERE repo = ?1 AND pr = ?2 AND failed IS NOT NULL", params![key.repo, key.number])
    }

    /// The code reviews whose end was not noted, with when they started.
    pub fn open_runs(&self) -> Result<Vec<(PrKey, SystemTime)>, String> {
        self.all("SELECT repo, pr, started FROM runs WHERE failed IS NULL", [], |row| Ok((key_of(row)?, time(row.get(2)?))))
    }

    /// The code reviews that failed, with why, until you were told.
    pub fn failures(&self) -> Result<Vec<(PrKey, String)>, String> {
        self.all("SELECT repo, pr, failed FROM runs WHERE failed IS NOT NULL", [], |row| Ok((key_of(row)?, row.get(2)?)))
    }

    pub fn marks(&self) -> Result<HashMap<String, Mark>, String> {
        self.all("SELECT repo, pr, data FROM marks", [], |row| Ok((key_of(row)?.id(), parsed(row, 2)?))).map(|marks| marks.into_iter().collect())
    }

    pub fn set_mark(&self, key: &PrKey, mark: &Mark) -> Result<(), String> {
        self.execute("INSERT OR REPLACE INTO marks VALUES (?1, ?2, ?3)", params![key.repo, key.number, json(mark)?])
    }

    /// The inbox as it was last seen.
    pub fn inbox(&self) -> Result<Vec<Row>, String> {
        self.all("SELECT data FROM inbox ORDER BY position", [], |row| parsed(row, 0))
    }

    pub fn set_inbox(&self, rows: &[Row]) -> Result<(), String> {
        self.change(|change| {
            change.execute("DELETE FROM inbox", []).map_err(said)?;
            for (at, row) in rows.iter().enumerate() {
                change.execute("INSERT INTO inbox VALUES (?1, ?2)", params![at, json(row)?]).map_err(said)?;
            }
            Ok(())
        })
    }

    /// The ids of a PR's screens that you have looked at.
    pub fn looked(&self, key: &PrKey) -> Result<BTreeSet<String>, String> {
        self.all("SELECT screen FROM looked WHERE repo = ?1 AND pr = ?2", params![key.repo, key.number], |row| row.get(0)).map(|screens| screens.into_iter().collect())
    }

    pub fn set_looked(&self, key: &PrKey, screens: &BTreeSet<String>) -> Result<(), String> {
        self.change(|change| {
            change.execute("DELETE FROM looked WHERE repo = ?1 AND pr = ?2", params![key.repo, key.number]).map_err(said)?;
            for screen in screens {
                change.execute("INSERT INTO looked VALUES (?1, ?2, ?3)", params![key.repo, key.number, screen]).map_err(said)?;
            }
            Ok(())
        })
    }

    /// The OpenCode session of a PR's chat.
    pub fn chat_session(&self, key: &PrKey) -> Result<Option<String>, String> {
        self.connection().query_row("SELECT session FROM chats WHERE repo = ?1 AND pr = ?2", params![key.repo, key.number], |row| row.get(0)).optional().map_err(said)
    }

    pub fn set_chat_session(&self, key: &PrKey, session: &str) -> Result<(), String> {
        self.execute("INSERT OR REPLACE INTO chats VALUES (?1, ?2, ?3)", params![key.repo, key.number, session])
    }

    pub fn turns(&self, key: &PrKey) -> Result<Vec<Turn>, String> {
        self.all("SELECT id, question, answer, error, done FROM turns WHERE repo = ?1 AND pr = ?2 ORDER BY asked, rowid", params![key.repo, key.number], |row| {
            Ok(Turn { id: row.get(0)?, question: row.get(1)?, answer: row.get(2)?, error: row.get(3)?, done: row.get(4)? })
        })
    }

    pub fn set_turn(&self, key: &PrKey, turn: &Turn) -> Result<(), String> {
        let Turn { id, question, answer, error, done } = turn;
        self.execute(
            "INSERT INTO turns VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (id) DO UPDATE SET answer = excluded.answer, error = excluded.error, done = excluded.done",
            params![id, key.repo, key.number, millis(SystemTime::now()), question, answer, error, done],
        )
    }

    /// The questions that had no answer yet when the server stopped.
    pub fn unanswered(&self) -> Result<BTreeMap<PrKey, Vec<Turn>>, String> {
        let keys = self.all("SELECT DISTINCT repo, pr FROM turns WHERE NOT done", [], key_of)?;
        keys.into_iter().map(|key| self.turns(&key).map(|turns| (key, turns.into_iter().filter(|turn| !turn.done).collect()))).collect()
    }

    pub fn forget_chat(&self, key: &PrKey) -> Result<(), String> {
        self.change(|change| {
            for table in ["turns", "chats"] {
                change.execute(&format!("DELETE FROM {table} WHERE repo = ?1 AND pr = ?2"), params![key.repo, key.number]).map_err(said)?;
            }
            Ok(())
        })
    }
}

fn key_of(row: &rusqlite::Row) -> rusqlite::Result<PrKey> {
    Ok(PrKey::new(row.get::<_, String>(0)?, row.get(1)?))
}

fn read_json<T: DeserializeOwned>(file: &Path) -> Result<Option<T>, String> {
    match fs::read(file) {
        Ok(data) => serde_json::from_slice(&data).map(Some).map_err(|e| format!("{}: {e}", file.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", file.display())),
    }
}

fn insert(change: &Transaction, review: &Review) -> Result<(), String> {
    let Review { id, meta, findings, submitted, unopened, saved_at } = review;
    let summary = Findings { findings: Vec::new(), ..findings.clone() };
    let new = change.execute("INSERT OR IGNORE INTO reviews VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![id, meta.key.repo, meta.key.number, json(meta)?, json(&summary)?, submitted, unopened, saved_at.map(millis)]).map_err(said)?;
    if new == 1 { write_findings(change, id, &findings.findings) } else { Ok(()) }
}

fn findings(connection: &Connection, review: &str) -> Result<Vec<Finding>, String> {
    let mut statement = connection.prepare_cached("SELECT data, decision FROM findings WHERE review = ?1 ORDER BY position").map_err(said)?;
    let read = |row: &rusqlite::Row| {
        let decision = row.get::<_, Option<String>>(1)?.and_then(|word| serde_json::from_value(word.into()).ok());
        Ok(Finding { decision, ..parsed(row, 0)? })
    };
    statement.query_map([review], read).and_then(Iterator::collect).map_err(said)
}

fn write_findings(change: &Transaction, review: &str, findings: &[Finding]) -> Result<(), String> {
    change.execute("DELETE FROM findings WHERE review = ?1", [review]).map_err(said)?;
    for (at, finding) in findings.iter().enumerate() {
        let decision = finding.decision.map(|decision| serde_json::json!(decision).as_str().unwrap_or_default().to_owned());
        // The decision has a column, so it is not said again here.
        let data = json(&Finding { decision: None, ..finding.clone() })?;
        change.execute("INSERT INTO findings VALUES (?1, ?2, ?3, ?4, ?5, ?6)", params![review, at, finding.severity, finding.category, decision, data]).map_err(said)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDateTime;
    use serde_json::{Value, json};

    use super::*;
    use crate::process::Scratch;
    use crate::store::{Decision, Meta};

    fn key() -> PrKey {
        PrKey::new("o/r", 1)
    }

    fn finding(flag: Option<&str>, decision: Option<Decision>) -> Finding {
        Finding { file: "a.rs".into(), line: 1, category: "bug".into(), severity: "P2".into(), title: "t".into(), comment: "c".into(), flag: flag.map(String::from), decision, ..Finding::default() }
    }

    /// The files of a finished review of o/r#1, `day` days in.
    fn written(dir: &Path, day: u64, findings: &Value) -> Saved {
        let saved = Saved::new(dir, Meta { key: key(), title: "t".into(), ..Meta::default() }, NaiveDateTime::default() + Duration::from_secs(day * 86_400), "x");
        saved.save_meta().unwrap();
        fs::write(saved.review_file(), "review").unwrap();
        fs::write(saved.findings_file(), findings.to_string()).unwrap();
        saved
    }

    #[test]
    fn a_review_is_taken_in_once_and_keeps_your_decisions_and_what_sift_does_not_know() {
        let dir = Scratch::new("db-take-in").unwrap();
        let saved = written(&dir.0, 1, &json!({"tldr": "t", "extra": 1, "findings": [
            {"file": "a", "line": 1, "anchor": "x", "category": "bug", "severity": "P1", "title": "t", "comment": "c", "specialist": "security", "decision": "skip",
             "verification": [{"model": "m", "verdict": "confirmed", "reason": "r", "seen": 2}]}, finding(None, None)]}));
        saved.mark_unopened().unwrap();
        fs::write(dir.0.join("19700102-000000__o_r__1__x.submitted"), "Approved · abc").unwrap();
        let before = fs::read(saved.findings_file()).unwrap();
        let db = Db::open(&dir.0).unwrap();
        assert_eq!(db.take_in(&dir.0).unwrap().0.len(), 1);
        // The database counts milliseconds.
        let kept = db.reviews(&key()).unwrap().remove(0);
        let written = saved.review().unwrap();
        assert_eq!(kept.saved_at.map(millis), written.saved_at.map(millis));
        assert_eq!(kept, Review { saved_at: kept.saved_at, ..written });
        db.edit(&saved.name(), |findings| { (findings[1].decision, findings[1].comment) = (Some(Decision::Keep), "edited".into()); Ok(()) }).unwrap();
        db.opened(&key()).unwrap();
        drop(db);

        let db = Db::open(&dir.0).unwrap();
        assert!(db.take_in(&dir.0).unwrap().0.is_empty());
        let review = db.review(&saved.name()).unwrap();
        let findings = &review.findings.findings;
        assert_eq!((review.submitted.as_deref(), review.unopened), (Some("Approved · abc"), false));
        assert_eq!((findings[0].decision, findings[1].decision, findings[1].comment.as_str()), (Some(Decision::Skip), Some(Decision::Keep), "edited"));
        assert_eq!((&review.findings.other["extra"], &findings[0].other["specialist"], &findings[0].verification[0].other["seen"]), (&json!(1), &json!("security"), &json!(2)));
        assert_eq!(fs::read(saved.findings_file()).unwrap(), before, "the agent's file stays as it was");
    }

    #[test]
    fn a_review_that_does_not_parse_is_named_and_the_others_are_taken_in() {
        let dir = Scratch::new("db-broken").unwrap();
        written(&dir.0, 1, &json!({"findings": 7}));
        written(&dir.0, 2, &json!({"findings": []}));
        let (taken, broken) = Db::open(&dir.0).unwrap().take_in(&dir.0).unwrap();
        assert_eq!((taken.len(), broken.len()), (1, 1), "{broken:?}");
    }

    #[test]
    fn an_edit_that_fails_changes_nothing() {
        let dir = Scratch::new("db-edit").unwrap();
        let db = Db::open(&dir.0).unwrap();
        db.add(&Review { id: "r".into(), findings: Findings { findings: vec![finding(None, None)], ..Findings::default() }, ..Review::default() }).unwrap();
        assert!(db.edit("r", |findings| -> Result<(), String> { findings.clear(); Err("no".into()) }).is_err());
        assert_eq!(db.review("r").unwrap().findings.findings.len(), 1);
    }

    #[test]
    fn unposted_flags_move_to_the_newest_review_once() {
        let dir = Scratch::new("db-flags").unwrap();
        let flag = |id, decision| finding(Some(id), Some(decision));
        written(&dir.0, 1, &json!({"findings": [flag("a", Decision::Keep), flag("b", Decision::Posted), flag("c", Decision::Skip), finding(None, None)]}));
        written(&dir.0, 2, &json!({"findings": [finding(None, None)]}));
        let db = Db::open(&dir.0).unwrap();
        db.take_in(&dir.0).unwrap();
        for _ in 0..2 {
            db.carry_flags(&key()).unwrap();
            let flags: Vec<_> = db.reviews(&key()).unwrap()[0].findings.findings.iter().map(|finding| finding.flag.clone()).collect();
            assert_eq!(flags, [None, Some("a".to_owned())]);
        }
    }

    #[test]
    fn what_sift_kept_in_files_is_adopted_once() {
        let dir = Scratch::new("db-adopt").unwrap();
        let before = Before { marks: dir.0.join("marks.json"), inbox: dir.0.join("rows.json"), visual: dir.0.join("visual") };
        written(&dir.0, 1, &json!({"findings": []}));
        fs::create_dir_all(&before.visual).unwrap();
        fs::write(&before.marks, r#"{"o/r#1": {"read": "2026-12-01T00:00:00Z"}, "o/r#2": {"hidden": "2026-12-02T00:00:00Z"}}"#).unwrap();
        fs::write(&before.inbox, r#"[{"pr": {"Repo": "o/r", "Number": 2}}]"#).unwrap();
        fs::write(before.visual.join("o_r__1.looked"), r#"["5-0"]"#).unwrap();
        let db = Db::open(&dir.0).unwrap();
        db.take_in(&dir.0).unwrap();
        db.adopt(&before).unwrap();
        let marks = db.marks().unwrap();
        assert_eq!((marks["o/r#1"].read.is_some(), marks["o/r#2"].hidden.is_some()), (true, true));
        assert_eq!((db.inbox().unwrap()[0].key(), db.looked(&key()).unwrap()), (PrKey::new("o/r", 2), BTreeSet::from(["5-0".to_owned()])));
        db.set_looked(&key(), &BTreeSet::new()).unwrap();
        db.set_mark(&key(), &Mark::default()).unwrap();
        db.adopt(&before).unwrap();
        assert_eq!((db.looked(&key()).unwrap().len(), db.marks().unwrap()["o/r#1"]), (0, Mark::default()));
    }

    #[test]
    fn an_upgrade_keeps_a_copy_and_an_older_sift_keeps_its_hands_off() {
        let dir = Scratch::new("db-upgrade").unwrap();
        let file = file(&dir.0);
        Db::open(&dir.0).unwrap().set_chat_session(&key(), "ses_1").unwrap();
        let next = [MIGRATIONS, &["ALTER TABLE chats ADD COLUMN model TEXT"]].concat();
        let db = Db::migrated(&file, &next).unwrap();
        assert_eq!(db.chat_session(&key()).unwrap().as_deref(), Some("ses_1"));
        drop(db);
        let copy = Connection::open(file.with_extension(format!("v{}.db", MIGRATIONS.len()))).unwrap();
        assert_eq!(copy.query_row("SELECT count(*) FROM chats", [], |row| row.get::<_, u32>(0)), Ok(1));
        assert!(Db::open(&dir.0).is_err());
    }

    #[test]
    fn a_chat_is_kept_in_order_until_it_is_forgotten() {
        let dir = Scratch::new("db-chat").unwrap();
        let db = Db::open(&dir.0).unwrap();
        let mut turns: Vec<Turn> = ["b", "a"].map(|id| Turn { id: id.into(), question: format!("{id}?"), ..Turn::default() }).into();
        turns.iter().for_each(|turn| db.set_turn(&key(), turn).unwrap());
        (turns[0].answer, turns[0].done) = ("Because.".into(), true);
        db.set_turn(&key(), &turns[0]).unwrap();
        assert_eq!(db.turns(&key()).unwrap(), turns);
        assert_eq!(db.unanswered().unwrap(), BTreeMap::from([(key(), vec![turns[1].clone()])]));
        db.forget_chat(&key()).unwrap();
        assert!(db.turns(&key()).unwrap().is_empty());
    }
}
