//! Saves a follow-up review from a review conversation, next to the original.
//!
//! Usage: sift save <owner/repo> <pr> <tool> <markdown file> <findings file>
use std::fs;
use std::time::SystemTime;

use chrono::{Local, NaiveDateTime};
use serde_json::Value;

use crate::pr::PrKey;
use crate::process::{exit_code, unique_id};
use crate::store::{Finding, Findings, Meta, READER, Review, Saved};
use crate::{github, paths};

pub fn main(args: &[String]) -> i32 {
    let [repo, number, tool, review, findings] = args else {
        eprintln!("usage: sift save <owner/repo> <pr> <tool> <markdown file> <findings file>");
        return 2;
    };
    let read = |file: &String| fs::read_to_string(file).map_err(|e| format!("{file}: {e}"));
    exit_code(number.parse().map_err(|_| format!("{number} is not a PR number")).and_then(|number| {
        let saved = save(&PrKey::new(repo, number), tool, &read(review)?, &read(findings)?)?;
        saved.mark_unopened()?;
        println!("Saved ad-hoc review: {}", saved.review_file().display());
        Ok(())
    }))
}

/// The first flag on a PR that has no review yet, as a review of its own.
pub fn of_flag(key: &PrKey, flag: Finding) -> Result<Review, String> {
    let now = Local::now();
    Ok(Review {
        id: format!("{}__{}__{READER}-{}", now.format("%Y%m%d-%H%M%S"), key.file_name(), unique_id()?),
        meta: ad_hoc(key, READER, now.naive_local())?,
        findings: Findings { findings: vec![flag], ..Findings::default() },
        saved_at: Some(SystemTime::now()),
        ..Review::default()
    })
}

/// A review of the PR's current head.
fn ad_hoc(key: &PrKey, tool: &str, now: NaiveDateTime) -> Result<Meta, String> {
    let pull = github::pull(key)?;
    Ok(Meta { key: key.clone(), tool: format!("{tool} (ad-hoc)"), sha: pull.head, title: pull.title, ..Meta::at(now) })
}

fn save(key: &PrKey, tool: &str, review: &str, findings: &str) -> Result<Saved, String> {
    let store = paths::store();
    fs::create_dir_all(&store).map_err(|e| e.to_string())?;
    let now = Local::now().naive_local();
    write(Saved::new(&store, ad_hoc(key, tool, now)?, now, &format!("{tool}-adhoc")), review, findings)
}

fn write(saved: Saved, review: &str, findings: &str) -> Result<Saved, String> {
    serde_json::from_str::<Value>(findings).map_err(|e| format!("The findings are not JSON: {e}"))?;
    for (file, content) in [(saved.review_file(), review), (saved.findings_file(), findings)] {
        fs::write(&file, content).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    saved.save_meta()?;
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Scratch;

    #[test]
    fn saves_of_the_same_second_do_not_replace_each_other() {
        let store = Scratch::new("save").unwrap();
        for review in ["one", "two", "three"] {
            write(Saved::new(&store.0, Meta::default(), NaiveDateTime::default(), "you"), review, "{}").unwrap();
        }
        let mut reviews: Vec<String> = Saved::all(&store.0).iter().map(|saved| fs::read_to_string(saved.review_file()).unwrap()).collect();
        reviews.sort_unstable();
        assert_eq!(reviews, ["one", "three", "two"]);
    }

    #[test]
    fn findings_that_are_not_json_are_not_saved() {
        let store = Scratch::new("save-bad").unwrap();
        assert!(write(Saved::new(&store.0, Meta::default(), NaiveDateTime::default(), "you"), "", "{").is_err());
        assert_eq!(fs::read_dir(&store.0).unwrap().count(), 0);
    }
}
