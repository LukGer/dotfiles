//! Saves a follow-up review from a review conversation, next to the original.
//!
//! Usage: sift save <owner/repo> <pr> <tool> <markdown file> <findings file>
use crate::commands::run;
use crate::paths;
use crate::store::{PrKey, beside};
use chrono::{Local, NaiveDateTime};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn main(args: &[String]) -> i32 {
    let [repo, number, tool, review, findings] = args else {
        eprintln!("usage: sift save <owner/repo> <pr> <tool> <markdown file> <findings file>");
        return 2;
    };
    let read = |file: &String| fs::read_to_string(file).map_err(|e| format!("{file}: {e}"));
    let saved = number.parse().map_err(|_| format!("{number} is not a PR number")).and_then(|number| {
        let (review, findings) = (read(review)?, read(findings)?);
        save(&PrKey::new(repo, number), tool, &review, &findings)
    });
    match saved {
        Ok(base) => {
            println!("Saved ad-hoc review: {}.md", base.display());
            0
        }
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

/// Saves a review of the PR's current head and returns where, without an extension.
pub fn save(key: &PrKey, tool: &str, review: &str, findings: &str) -> Result<PathBuf, String> {
    let view = run(Command::new("gh").args(["pr", "view", &key.number.to_string(), "--repo", &key.repo, "--json", "headRefOid,title"]))?;
    let view: Value = serde_json::from_slice(&view).map_err(|e| e.to_string())?;
    let store = paths::store();
    fs::create_dir_all(&store).map_err(|e| e.to_string())?;
    write(&store, key, tool, &view, review, findings, Local::now().naive_local())
}

fn write(store: &Path, key: &PrKey, tool: &str, view: &Value, review: &str, findings: &str, now: NaiveDateTime) -> Result<PathBuf, String> {
    serde_json::from_str::<Value>(findings).map_err(|e| format!("The findings are not JSON: {e}"))?;
    let name = format!("{}__{}__{}__{tool}-adhoc", now.format("%Y%m%d-%H%M%S"), key.repo.replace('/', "_"), key.number);
    let base = (1..).map(|n| store.join(if n > 1 { format!("{name}{n}") } else { name.clone() })).find(|base| !beside(base, "json").exists()).expect("a free name");
    let meta = json!({"repo": key.repo, "pr": key.number, "tool": format!("{tool} (ad-hoc)"), "sha": view["headRefOid"], "title": view["title"], "at": now.format("%Y-%m-%d %H:%M").to_string()});
    for (extension, content) in [("md", review.to_owned()), ("findings", findings.to_owned()), ("json", meta.to_string())] {
        let file = beside(&base, extension);
        fs::write(&file, content).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Scratch;

    #[test]
    fn a_save_takes_the_next_free_name_beside_the_others() {
        let store = Scratch::new("save").unwrap();
        let now = NaiveDateTime::parse_from_str("2026-12-22 09:30:05", "%Y-%m-%d %H:%M:%S").unwrap();
        let view = json!({"headRefOid": "abc", "title": "Fix it"});
        let key = PrKey::new("o/r", 7);
        let bases: Vec<PathBuf> = (0..3).map(|_| write(&store.0, &key, "opus-4.5", &view, "Flagged.", r#"{"tldr": ""}"#, now).unwrap()).collect();
        let names: Vec<_> = bases.iter().map(|base| base.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["20261222-093005__o_r__7__opus-4.5-adhoc", "20261222-093005__o_r__7__opus-4.5-adhoc2", "20261222-093005__o_r__7__opus-4.5-adhoc3"]);
        let meta: Value = serde_json::from_str(&fs::read_to_string(beside(&bases[0], "json")).unwrap()).unwrap();
        assert_eq!(meta, json!({"repo": "o/r", "pr": 7, "tool": "opus-4.5 (ad-hoc)", "sha": "abc", "title": "Fix it", "at": "2026-12-22 09:30"}));
        assert_eq!(fs::read_to_string(beside(&bases[0], "md")).unwrap(), "Flagged.");
    }

    #[test]
    fn findings_that_are_not_json_are_not_saved() {
        let store = Scratch::new("save-bad").unwrap();
        let now = NaiveDateTime::default();
        assert!(write(&store.0, &PrKey::new("o/r", 7), "you", &json!({}), "", "{", now).is_err());
        assert_eq!(fs::read_dir(&store.0).unwrap().count(), 0);
    }
}
