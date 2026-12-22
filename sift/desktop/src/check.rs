//! Validates a findings file before Sift accepts it.
//!
//! Usage: sift check <findings file> [--head <sha>]
//!
//! With --head, run inside the PR's checkout: every anchor must be the text of
//! its line at that commit. Reviewers run this before saving; sift review runs it
//! again before opening the result.
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

const CATEGORIES: [&str; 6] = ["bug", "security", "risk", "quality", "design", "completeness"];
const SEVERITIES: [&str; 4] = ["P0", "P1", "P2", "P3"];
const REQUIRED: [&str; 7] = ["file", "line", "anchor", "category", "severity", "title", "comment"];
const VERDICTS: [&str; 3] = ["confirmed", "refuted", "uncertain"];

pub fn main(args: &[String]) -> i32 {
    let (file, head) = match args {
        [file] => (file, None),
        [file, flag, head] if flag == "--head" => (file, Some(head.as_str())),
        _ => {
            eprintln!("usage: sift check <findings file> [--head <sha>]");
            return 2;
        }
    };
    match check(Path::new(file), head, Path::new(".")) {
        Ok(count) => {
            println!("ok: {count} finding(s)");
            0
        }
        Err(found) => {
            println!("{}", found.join("\n"));
            1
        }
    }
}

/// How many findings a valid file holds, or everything wrong with it.
pub fn check(file: &Path, head: Option<&str>, cwd: &Path) -> Result<usize, Vec<String>> {
    let data = fs::read_to_string(file).map_err(|e| e.to_string()).and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()));
    let data = data.map_err(|error| vec![format!("{}: not valid JSON ({error})", file.display())])?;
    let found = problems(&data, head, cwd);
    if found.is_empty() { Ok(data["findings"].as_array().map_or(0, Vec::len)) } else { Err(found) }
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.trim().is_empty())
}

fn problems(data: &Value, head: Option<&str>, cwd: &Path) -> Vec<String> {
    let Some(data) = data.as_object() else { return vec!["the file is not a JSON object".to_owned()] };
    let mut found = Vec::new();
    if data.get("tldr").and_then(text).is_none() {
        found.push("tldr: missing".to_owned());
    }
    let Some(findings) = data.get("findings").and_then(Value::as_array) else {
        found.push("findings: missing list".to_owned());
        return found;
    };
    for (n, finding) in findings.iter().enumerate().map(|(i, finding)| (i + 1, finding)) {
        if !finding.is_object() {
            found.push(format!("finding {n}: not an object"));
            continue;
        }
        let line = finding["line"].as_i64();
        let missing: Vec<&str> = REQUIRED.into_iter().filter(|&key| if key == "line" { line.is_none() } else { text(&finding[key]).is_none() }).collect();
        found.extend(missing.iter().map(|key| format!("finding {n}: {key} missing")));
        for (key, allowed) in [("category", &CATEGORIES[..]), ("severity", &SEVERITIES[..])] {
            if let Some(value) = finding[key].as_str().filter(|_| !missing.contains(&key))
                && !allowed.contains(&value)
            {
                found.push(format!("finding {n}: {key} {value} is not one of {}", allowed.join(", ")));
            }
        }
        if let Some(votes) = finding.get("verification") {
            let vote = |v: &Value| VERDICTS.contains(&v["verdict"].as_str().unwrap_or_default()) && text(&v["model"]).is_some() && text(&v["reason"]).is_some();
            if !votes.as_array().is_some_and(|votes| (1..=2).contains(&votes.len()) && votes.iter().all(vote)) {
                found.push(format!("finding {n}: verification needs one or two model verdicts with reasons"));
            }
        }
        let start = &finding["start_line"];
        if !start.is_null() && !start.as_i64().zip(line).is_some_and(|(start, line)| start < line) {
            found.push(format!("finding {n}: start_line must be below line"));
        }
        if let (Some(head), Some(file), Some(line), Some(anchor)) = (head, text(&finding["file"]), line, text(&finding["anchor"])) {
            let pointer = format!("{file}:{line}");
            let short = &head[..head.len().min(7)];
            match line_at(head, file, line, cwd) {
                None => found.push(format!("finding {n}: {pointer} does not exist at {short}")),
                Some(actual) if actual.trim() != anchor.trim() => found.push(format!("finding {n}: anchor does not match {pointer} at {short}: '{}'", actual.trim())),
                Some(_) => {}
            }
        }
    }
    found
}

fn line_at(head: &str, path: &str, line: i64, cwd: &Path) -> Option<String> {
    let shown = Command::new("git").current_dir(cwd).args(["show", &format!("{head}:{path}")]).output().ok().filter(|shown| shown.status.success())?;
    let index = usize::try_from(line).ok()?.checked_sub(1)?;
    String::from_utf8_lossy(&shown.stdout).lines().nth(index).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Scratch;
    use serde_json::json;

    fn valid() -> Value {
        json!({"file": "a.txt", "line": 2, "anchor": "second", "category": "bug", "severity": "P1", "title": "Title", "comment": "Comment."})
    }

    fn with(changes: Value) -> Value {
        let mut finding = valid();
        for (key, value) in changes.as_object().unwrap() {
            finding[key] = value.clone();
        }
        finding
    }

    fn review(findings: Vec<Value>) -> Value {
        json!({"tldr": "ok", "findings": findings})
    }

    #[test]
    fn problems_name_what_is_wrong() {
        let cases = [
            (review(vec![]), vec![]),
            (review(vec![valid(), with(json!({"start_line": 1}))]), vec![]),
            (review(vec![with(json!({"start_line": null}))]), vec![]),
            (json!("nope"), vec!["the file is not a JSON object"]),
            (json!({"findings": []}), vec!["tldr: missing"]),
            (json!({"tldr": " ", "findings": []}), vec!["tldr: missing"]),
            (json!({"tldr": "ok"}), vec!["findings: missing list"]),
            (review(vec![json!(1)]), vec!["finding 1: not an object"]),
            (review(vec![with(json!({"line": "2", "comment": " "}))]), vec!["finding 1: line missing", "finding 1: comment missing"]),
            (review(vec![with(json!({"severity": "high"}))]), vec!["finding 1: severity high is not one of P0, P1, P2, P3"]),
            (review(vec![with(json!({"category": "style"}))]), vec!["finding 1: category style is not one of bug, security, risk, quality, design, completeness"]),
            (review(vec![with(json!({"start_line": 2}))]), vec!["finding 1: start_line must be below line"]),
        ];
        for (data, expected) in cases {
            assert_eq!(problems(&data, None, Path::new(".")), expected, "{data}");
        }
    }

    #[test]
    fn verification_needs_one_or_two_reasoned_verdicts() {
        let cases = [
            (json!([{"model": "luna", "verdict": "confirmed", "reason": "Reachable caller."}]), true),
            (json!([{"model": "haiku", "verdict": "uncertain", "reason": "Missing requirements."}]), true),
            (json!([{"model": "luna", "verdict": "refuted", "reason": "Guard handles it."}]), true),
            (json!([]), false),
            (json!("confirmed"), false),
            (json!([{"model": "luna", "verdict": "yes", "reason": "Evidence."}]), false),
            (json!([{"model": "luna", "verdict": "confirmed", "reason": ""}]), false),
        ];
        for (verification, valid) in cases {
            let found = problems(&review(vec![with(json!({"verification": verification}))]), None, Path::new("."));
            assert_eq!(found.is_empty(), valid, "{verification}");
        }
    }

    #[test]
    fn the_command_exits_by_whether_the_file_holds_up() {
        let dir = Scratch::new("check-cli").unwrap();
        let file = dir.0.join("r.findings");
        for (content, code) in [(r#"{"tldr": "ok", "findings": []}"#, 0), ("{", 1), (r#"{"findings": []}"#, 1)] {
            fs::write(&file, content).unwrap();
            assert_eq!(main(&[file.display().to_string()]), code, "{content}");
        }
        assert_eq!(main(&[]), 2);
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git").current_dir(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    #[test]
    fn anchors_are_checked_against_head() {
        let repo = Scratch::new("check").unwrap();
        git(&repo.0, &["init", "-q"]);
        fs::write(repo.0.join("a.txt"), "first\nsecond\n").unwrap();
        git(&repo.0, &["add", "."]);
        git(&repo.0, &["commit", "-qm", "x"]);
        let head = git(&repo.0, &["rev-parse", "HEAD"]);
        let cases = [
            (valid(), ""),
            (with(json!({"anchor": "  second  "})), ""),
            (with(json!({"anchor": "first"})), "anchor does not match a.txt:2 at {head}: 'second'"),
            (with(json!({"line": 3})), "a.txt:3 does not exist at {head}"),
            (with(json!({"line": 0})), "a.txt:0 does not exist at {head}"),
            (with(json!({"file": "b.txt"})), "b.txt:2 does not exist at {head}"),
        ];
        for (finding, expected) in cases {
            let expected: Vec<String> = [expected].into_iter().filter(|e| !e.is_empty()).map(|e| format!("finding 1: {}", e.replace("{head}", &head[..7]))).collect();
            assert_eq!(problems(&review(vec![finding.clone()]), Some(&head), &repo.0), expected, "{finding}");
        }
    }
}
