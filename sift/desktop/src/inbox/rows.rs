//! Rows from open PRs, and what Sift remembers about reading and hiding them.
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::signals::signals;
use super::{Kind, Pr, Row, Signal};

/// The part of a GitHub notification thread the inbox reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notification {
    pub thread_id: String,
    pub reason: String,
    pub last_read_at: Option<DateTime<Utc>>,
}

/// What Sift remembers locally about a PR: when you read it here, which covers PRs without a
/// notification thread, when you marked it unread, which GitHub's API cannot record, and when you
/// hid it to the bottom of the inbox.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Mark {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<DateTime<Utc>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marking {
    Read,
    /// Until you read it again.
    Unread,
    /// Goes to the bottom of the inbox, read, until a newer signal arrives.
    Hidden,
    Shown,
}

impl Row {
    pub fn mark(&mut self, marking: Marking, now: DateTime<Utc>) {
        match marking {
            Marking::Read => (self.unread, self.last_read) = (false, Some(now)),
            Marking::Unread => (self.unread, self.hidden) = (true, false),
            Marking::Hidden => (self.hidden, self.unread, self.last_read) = (true, false, Some(now).max(newest(&self.signals))),
            Marking::Shown => (self.hidden, self.unread) = (false, newest(&self.signals) > self.last_read),
        }
    }
}

/// Turns open PRs into inbox rows: hidden PRs last, then bot reviews last, then unread first, then
/// the most urgent, then the most recent. PRs with nothing to act on are left out. The maps are
/// keyed by `PrKey::id`; `requested` holds the PRs a search found your review requested on.
pub fn build(prs: Vec<Pr>, requested: &HashSet<String>, threads: &HashMap<String, Notification>, marks: &HashMap<String, Mark>, viewer: &str) -> Vec<Row> {
    let mut rows: Vec<Row> = prs.into_iter().filter_map(|pr| {
        let key = pr.key().id();
        let (thread, mark) = (threads.get(&key).cloned().unwrap_or_default(), marks.get(&key).copied().unwrap_or_default());
        let signals = signals(&pr, viewer, requested.contains(&key), thread.reason == "mention");
        let newest = newest(&signals);
        let last_read = thread.last_read_at.max(mark.read);
        let hidden = mark.hidden.is_some() && newest <= mark.hidden;
        let unread = !hidden && (newest > last_read || mark.unread > last_read);
        (!signals.is_empty()).then_some(Row { mine: pr.author.login == viewer, pr, signals, unread, hidden, last_read, thread_id: thread.thread_id })
    }).collect();
    rows.sort_by(|a, b| {
        let order = |row: &Row| (row.hidden, row.signals[0].kind == Kind::BotReview, !row.unread, row.signals[0].kind);
        order(a).cmp(&order(b)).then_with(|| newest(&b.signals).cmp(&newest(&a.signals)))
    });
    rows
}

pub fn newest(signals: &[Signal]) -> Option<DateTime<Utc>> {
    signals.iter().map(|signal| signal.at).max().flatten()
}

/// The marks file; a missing file has no marks.
pub fn load_marks(path: &Path) -> Result<HashMap<String, Mark>, String> {
    match fs::read(path) {
        Ok(data) => serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", path.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(HashMap::new()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

/// Marks `row`, and notes it in Sift's marks at `path`. Reading it on GitHub is the watch's part.
pub fn mark(path: &Path, row: &mut Row, marking: Marking, now: DateTime<Utc>) -> Result<(), String> {
    row.mark(marking, now);
    let mut marks = load_marks(path)?;
    let mark = marks.entry(row.key().id()).or_default();
    match marking {
        Marking::Read => mark.read = row.last_read,
        Marking::Unread => (mark.unread, mark.hidden) = (Some(now), None),
        Marking::Hidden => (mark.hidden, mark.read) = (row.last_read, row.last_read),
        Marking::Shown => mark.hidden = None,
    }
    let data = serde_json::to_vec_pretty(&marks).map_err(|e| e.to_string())?;
    path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(path, data)).map_err(|e| format!("{}: {e}", path.display()))
}

/// For each row in `next`, its most urgent signal more urgent than a bot review that is newer
/// than both your last read and what `before` already showed unread. Older signals stay quiet, so
/// a bot review or failing checks after a push cannot replay an old mention. Hidden rows never
/// alert.
pub fn alerts<'a>(before: &[Row], next: &'a [Row]) -> Vec<(&'a Row, &'a Signal)> {
    let seen: HashMap<String, Option<DateTime<Utc>>> = before.iter().filter(|row| row.unread).map(|row| (row.key().id(), newest(&row.signals))).collect();
    next.iter().filter(|row| !row.hidden).filter_map(|row| {
        let since = row.last_read.max(seen.get(&row.key().id()).copied().flatten());
        row.signals.iter().find(|signal| signal.kind < Kind::BotReview && signal.at > since).map(|signal| (row, signal))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::signals::tests::{at, bot, person, review, said};
    use crate::inbox::{ReviewRequest, Thread};
    use crate::process::Scratch;

    fn requested(keys: &[&str]) -> HashSet<String> {
        keys.iter().map(|key| key.to_string()).collect()
    }

    fn one<T: Clone>(value: T) -> HashMap<String, T> {
        HashMap::from([("o/r#1".to_string(), value)])
    }

    #[test]
    fn unread_follows_github_and_local_marks() {
        let requested_pr = Pr { repo: "o/r".into(), number: 1, author: person("ada"), created_at: at(5), ..Pr::default() };
        let read = |hour| Notification { last_read_at: at(hour), ..Notification::default() };
        let mentioned = |hour| Notification { reason: "mention".into(), ..read(hour) };
        let bob = person("bob");
        for (name, thread, mark, said_, unread) in [
            ("never read", Notification::default(), Mark::default(), vec![], true),
            ("read on GitHub after the signal", read(6), Mark::default(), vec![], false),
            ("read on GitHub before the signal", read(4), Mark::default(), vec![], true),
            ("read in Sift without a GitHub thread", Notification::default(), Mark { read: at(6), ..Mark::default() }, vec![], false),
            ("marked unread in Sift after reading", read(6), Mark { unread: at(7), ..Mark::default() }, vec![], true),
            ("read on GitHub after marking unread", read(8), Mark { unread: at(7), ..Mark::default() }, vec![], false),
            ("a mention after reading", mentioned(6), Mark::default(), vec![said(&bob, 9, "@me")], true),
            ("a push after reading an old mention", mentioned(6), Mark::default(), vec![said(&bob, 4, "@me")], false),
            ("activity that is no mention does not count", Notification { reason: "subscribed".into(), ..read(6) }, Mark::default(), vec![said(&bob, 9, "@me")], false),
        ] {
            let pr = Pr { comments: said_, ..requested_pr.clone() };
            let rows = build(vec![pr], &requested(&["o/r#1"]), &one(thread), &one(mark), "me");
            assert_eq!(rows.iter().map(|row| row.unread).collect::<Vec<_>>(), [unread], "{name}");
        }
    }

    fn numbers(rows: &[Row]) -> Vec<u64> {
        rows.iter().map(|row| row.pr.number).collect()
    }

    #[test]
    fn rows_put_bots_last_then_unread_then_urgency_then_recency() {
        let (me, ada, bob) = (person("me"), person("ada"), person("bob"));
        let pr = |number, author: &crate::inbox::Actor, change: &dyn Fn(&mut Pr)| {
            let mut pr = Pr { repo: "o/r".into(), number, author: author.clone(), created_at: at(0), head_committed_at: at(0), ..Pr::default() };
            change(&mut pr);
            pr
        };
        let prs = vec![
            pr(1, &me, &|p| p.reviews = vec![review(&bot("coderabbitai"), "COMMENTED", 9)]),
            pr(2, &ada, &|_| {}),
            pr(3, &me, &|p| p.reviews = vec![review(&ada, "APPROVED", 3)]),
            pr(4, &me, &|p| p.reviews = vec![review(&bob, "CHANGES_REQUESTED", 2)]),
            pr(5, &bob, &|p| p.created_at = at(4)),
            pr(6, &ada, &|p| p.created_at = at(1)),
            pr(7, &ada, &|_| {}),
            pr(8, &me, &|p| p.reviews = vec![review(&ada, "COMMENTED", 1)]),
            pr(9, &bob, &|p| (p.created_at, p.reviews) = (at(5), vec![review(&ada, "APPROVED", 6)])),
        ];
        let read = |hour| Notification { last_read_at: at(hour), ..Notification::default() };
        let threads = HashMap::from([("o/r#6".to_string(), read(2)), ("o/r#8".to_string(), read(2))]);
        let rows = build(prs, &requested(&["o/r#5", "o/r#6", "o/r#9"]), &threads, &HashMap::new(), "me");
        assert_eq!(numbers(&rows), [5, 9, 4, 3, 6, 8, 1]);
    }

    #[test]
    fn hidden_rows_sort_last_and_resurface_on_a_new_signal() {
        let (me, ada, bob) = (person("me"), person("ada"), person("bob"));
        let pr = |number, author: &crate::inbox::Actor, created| Pr { repo: "o/r".into(), number, author: author.clone(), created_at: at(created), ..Pr::default() };
        let prs = vec![
            pr(1, &ada, 5),
            Pr { reviews: vec![review(&bot("coderabbitai"), "COMMENTED", 4)], created_at: None, ..pr(2, &me, 0) },
            pr(3, &bob, 1),
            Pr { review_requests: vec![ReviewRequest { reviewer: "me".into(), at: at(8) }], ..pr(4, &ada, 2) },
        ];
        let hidden = Mark { hidden: at(6), read: at(6), ..Mark::default() };
        let marks = HashMap::from([("o/r#1".to_string(), hidden), ("o/r#4".to_string(), hidden)]);
        let rows = build(prs, &requested(&["o/r#1", "o/r#3", "o/r#4"]), &HashMap::new(), &marks, "me");
        // #4 got re-requested at 8 (after hidden at 6), so it moves back up unread; #1 stays hidden at the bottom.
        assert_eq!(numbers(&rows), [4, 3, 2, 1]);
        assert_eq!((rows[0].hidden, rows[0].unread), (false, true));
        assert_eq!((rows[3].hidden, rows[3].unread), (true, false));
    }

    #[test]
    fn marks_survive_a_rebuild() {
        let dir = Scratch::new("marks").unwrap();
        let path = dir.0.join("marks.json");
        assert_eq!(load_marks(&path), Ok(HashMap::new()));
        let pr = Pr { repo: "o/r".into(), number: 1, created_at: at(1), ..Pr::default() };
        let mut row = Row { pr: pr.clone(), signals: vec![Signal { kind: Kind::Requested, who: String::new(), at: at(1), url: String::new(), count: 0 }], unread: true, ..Row::default() };
        let rebuilt = |pr: &Pr| build(vec![pr.clone()], &requested(&["o/r#1"]), &HashMap::new(), &load_marks(&path).unwrap(), "me").remove(0);
        let state = |row: &Row| (row.hidden, row.unread);

        for (marking, hour, expected) in [
            (Marking::Read, 2, (false, false)),
            (Marking::Unread, 3, (false, true)),
            (Marking::Hidden, 4, (true, false)),
            (Marking::Shown, 5, (false, false)),
            (Marking::Hidden, 6, (true, false)),
        ] {
            mark(&path, &mut row, marking, at(hour).unwrap()).unwrap();
            assert_eq!((state(&row), state(&rebuilt(&pr))), (expected, expected), "{marking:?}");
        }
        let replied = Pr { threads: vec![Thread { is_resolved: false, comments: vec![said(&person("me"), 2, "q"), said(&person("bob"), 7, "ping")] }], ..pr.clone() };
        assert_eq!(state(&rebuilt(&replied)), (false, true), "a newer signal resurfaces a hidden row");
    }

    #[test]
    fn alerts_say_only_what_is_new_and_urgent() {
        let row = |number, unread, kind, hour| Row {
            pr: Pr { repo: "o/r".into(), number, ..Pr::default() }, unread,
            signals: vec![Signal { kind, who: String::new(), at: at(hour), url: String::new(), count: 0 }], ..Row::default()
        };
        let read_at = |mut row: Row, hour, more: Option<(Kind, u32)>| {
            row.last_read = at(hour);
            row.signals.extend(more.map(|(kind, hour)| Signal { kind, who: String::new(), at: at(hour), url: String::new(), count: 0 }));
            row
        };
        let before = [row(1, true, Kind::Requested, 1), row(2, false, Kind::Approved, 1)];
        for (name, after, want) in [
            ("unchanged unread row", row(1, true, Kind::Requested, 1), None),
            ("newer signal on an unread row", row(1, true, Kind::Requested, 2), Some(Kind::Requested)),
            ("read row turned unread", read_at(row(2, true, Kind::Approved, 2), 1, None), Some(Kind::Approved)),
            ("new review request", row(3, true, Kind::Requested, 1), Some(Kind::Requested)),
            ("new mention", row(3, true, Kind::Mention, 1), Some(Kind::Mention)),
            ("new colleague review", row(3, true, Kind::ChangesRequested, 1), Some(Kind::ChangesRequested)),
            ("my checks failing stays quiet", row(3, true, Kind::ChecksFailing, 1), None),
            ("a bot review stays quiet", row(3, true, Kind::BotReview, 1), None),
            ("a new read row stays quiet", read_at(row(3, false, Kind::Requested, 1), 2, None), None),
            ("a bot review under an old mention stays quiet", read_at(row(3, true, Kind::Mention, 1), 2, Some((Kind::BotReview, 3))), None),
            ("failing checks under an old mention stay quiet", read_at(row(3, true, Kind::Mention, 1), 2, Some((Kind::ChecksFailing, 3))), None),
            ("a new review under an old mention alerts as the review", read_at(row(3, true, Kind::Mention, 1), 2, Some((Kind::Commented, 3))), Some(Kind::Commented)),
            ("a hidden row stays quiet", Row { hidden: true, ..row(3, false, Kind::Requested, 5) }, None),
        ] {
            let next = [after];
            assert_eq!(alerts(&before, &next).first().map(|(_, signal)| signal.kind), want, "{name}");
        }
    }
}
