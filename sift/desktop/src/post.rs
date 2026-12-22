//! Adds the findings you kept to your pending GitHub review, or submits it. Each finding goes on
//! its line in the live diff, moved by its anchor when the PR changed; one that cannot be placed
//! comments on its whole file, or folds into the review body when its file is not in the diff.
//! Findings you already posted are skipped.
use std::collections::BTreeMap;
use std::fs;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use crate::commands::{Post, Posted, Submission};
use crate::pictures;

const AI_SUFFIX: &str = "(added by AI)";
const TRANSIENT: &str = "Something went wrong while executing your query";

/// What posting needs from GitHub.
pub trait Github {
    /// The reply to a GraphQL request, or what `gh` said when it failed.
    fn graphql(&self, payload: &Value) -> Result<Value, String>;
    /// Each changed file of the PR with its patch.
    fn files(&self, repo: &str, number: u64) -> Result<Vec<(String, String)>, String>;
    /// Hosts a local picture and returns its URL.
    fn upload(&self, repo: &str, file: &str, name: &str) -> Result<String, String>;
    /// Waits before asking again after a transient failure.
    fn wait(&self) {}
}

/// GitHub through `gh`.
pub struct Gh;

impl Github for Gh {
    fn graphql(&self, payload: &Value) -> Result<Value, String> {
        serde_json::from_slice(&gh(&["api", "graphql", "--input", "-"], &payload.to_string())?).map_err(|e| e.to_string())
    }

    fn files(&self, repo: &str, number: u64) -> Result<Vec<(String, String)>, String> {
        let out = gh(&["api", "--paginate", &format!("repos/{repo}/pulls/{number}/files"), "--jq", ".[] | {filename, patch}"], "")?;
        String::from_utf8_lossy(&out).lines().map(|line| {
            let file: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
            Ok((text(&file, "filename"), text(&file, "patch")))
        }).collect()
    }

    fn upload(&self, repo: &str, file: &str, name: &str) -> Result<String, String> {
        pictures::upload(repo, file, name)
    }

    fn wait(&self) {
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Runs `gh`, failing with everything it said, which GitHub's transient errors are told by.
fn gh(args: &[&str], input: &str) -> Result<Vec<u8>, String> {
    let mut child = Command::new("gh").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("gh: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("gh has no stdin")?;
    let input = input.to_owned();
    let writer = std::thread::spawn(move || std::io::Write::write_all(&mut stdin, input.as_bytes()));
    let output = child.wait_with_output().map_err(|e| format!("gh: {e}"))?;
    let _ = writer.join();
    if output.status.success() {
        return Ok(output.stdout);
    }
    let said = if output.stderr.is_empty() { &output.stdout } else { &output.stderr };
    Err(String::from_utf8_lossy(said).trim().to_owned())
}

const PR_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) {
    id headRefOid reviews(states: PENDING, first: 1) { nodes { id } }
    reviewThreads(first: 100, after: $after) {
      pageInfo { hasNextPage endCursor }
      nodes { path subjectType diffSide line originalLine isResolved
        comments(first: 1) { nodes { viewerDidAuthor body url originalCommit { oid } } }
      }
    }
  } } }";
const CREATE_REVIEW: &str = "mutation($input: AddPullRequestReviewInput!) {
  addPullRequestReview(input: $input) { pullRequestReview { id } } }";
const ADD_THREAD: &str = "mutation($input: AddPullRequestReviewThreadInput!) {
  addPullRequestReviewThread(input: $input) { thread { id } } }";
const SUBMIT_REVIEW: &str = "mutation($input: SubmitPullRequestReviewInput!) {
  submitPullRequestReview(input: $input) { pullRequestReview { id } } }";

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}

/// Asks GitHub, and once more when a read failed for a reason of GitHub's own.
fn graphql(github: &dyn Github, query: &str, variables: Value) -> Result<Value, String> {
    let payload = json!({"query": query, "variables": variables});
    let mut retry = query.starts_with("query");
    loop {
        let reply = github.graphql(&payload).and_then(|reply| match reply["errors"].as_array() {
            Some(errors) if !errors.is_empty() => Err(errors.iter().map(|error| text(error, "message")).collect::<Vec<_>>().join("; ")),
            _ => Ok(reply["data"].clone()),
        });
        match reply {
            Err(error) if retry && error.contains(TRANSIENT) => {
                retry = false;
                github.wait();
            }
            reply => return reply,
        }
    }
}

/// Lines of one file's patch on the new side, numbered, each with the hunk it is in.
type Patch = BTreeMap<i64, (usize, String)>;

fn parse_patch(patch: &str) -> Patch {
    let mut lines = Patch::new();
    let (mut hunk, mut new) = (None::<usize>, 0);
    for raw in patch.lines() {
        if let Some(start) = hunk_start(raw) {
            (hunk, new) = (Some(hunk.map_or(0, |hunk| hunk + 1)), start);
        } else if !raw.starts_with(['-', '\\']) {
            lines.insert(new, (hunk.unwrap_or_default(), raw.chars().skip(1).collect()));
            new += 1;
        }
    }
    lines
}

/// Where a hunk header `@@ -1,3 +4,5 @@` starts on the new side.
fn hunk_start(line: &str) -> Option<i64> {
    let old = line.strip_prefix("@@ -")?;
    let (old, new) = old.split_once(" +")?;
    let (from, length) = old.split_once(',').unwrap_or((old, "0"));
    if from.is_empty() || !from.chars().chain(length.chars()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    new.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Line,
    File,
    Body,
}

#[derive(Clone, Debug, PartialEq)]
struct Placement {
    kind: Kind,
    start_line: Option<i64>,
    line: i64,
    note: String,
}

fn place(finding: &Value, diff: &BTreeMap<String, Patch>) -> Placement {
    let mut line = finding["line"].as_i64().unwrap_or_default();
    let at = |kind, start_line, line, note: &str| Placement { kind, start_line, line, note: note.into() };
    let Some(lines) = diff.get(finding["file"].as_str().unwrap_or_default()) else { return at(Kind::Body, None, line, "file not in diff") };
    let anchor = finding["anchor"].as_str().unwrap_or_default().trim();
    let (mut note, mut shift) = (String::new(), 0);
    if lines.get(&line).is_none_or(|(_, text)| !anchor.is_empty() && text.trim() != anchor) {
        let hits: Vec<i64> = lines.iter().filter(|(_, (_, text))| !anchor.is_empty() && text.trim() == anchor).map(|(n, _)| *n).collect();
        let [hit] = hits[..] else {
            return at(Kind::File, None, line, if anchor.is_empty() { "line not in diff" } else { "line does not match the diff" });
        };
        (note, shift, line) = (format!("line corrected {line} -> {hit}"), hit - line, hit);
    }
    let Some(start) = finding["start_line"].as_i64().map(|start| start + shift).filter(|start| *start < line) else { return at(Kind::Line, None, line, &note) };
    if lines.get(&start).map(|(hunk, _)| hunk) == lines.get(&line).map(|(hunk, _)| hunk) {
        return at(Kind::Line, Some(start), line, &note);
    }
    let note = [note.as_str(), "range dropped"].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("; ");
    at(Kind::Line, None, line, &note)
}

fn emoji(category: &str) -> &'static str {
    match category {
        "bug" => "🐛",
        "security" => "🔒",
        "risk" => "⚠️",
        "quality" => "🧹",
        "design" => "🎨",
        "completeness" => "📋",
        _ => "•",
    }
}

fn is_flag(finding: &Value) -> bool {
    finding["flag"].as_str().is_some_and(|flag| !flag.is_empty())
}

fn pictures_of(finding: &Value) -> &[Value] {
    finding["pictures"].as_array().map_or(&[], Vec::as_slice)
}

/// What a finding says on GitHub: a reader's flag in their own words, the agent's marked as its.
fn comment_text(finding: &Value) -> String {
    let comment = text(finding, "comment");
    if is_flag(finding) {
        return [comment, pictures::markdown(pictures_of(finding))].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n");
    }
    let severity = text(finding, "severity");
    let nit = if severity == "P3" { "nit: " } else { "" };
    format!("[{severity}] {} {nit}{comment}\n\n{AI_SUFFIX}", emoji(&text(finding, "category")))
}

fn review_body(tldr: &str, folded: &[&Value]) -> String {
    let mut parts: Vec<String> = Some(tldr.to_owned()).filter(|tldr| !tldr.is_empty()).into_iter().collect();
    let notes: Vec<String> = folded.iter().filter(|finding| !is_flag(finding)).map(|finding| {
        format!("- [{}] {} `{}:{}` {}", text(finding, "severity"), emoji(&text(finding, "category")), text(finding, "file"), finding["line"], text(finding, "comment"))
    }).collect();
    if !notes.is_empty() {
        parts.push(format!("**Further notes**\n{}", notes.join("\n")));
    }
    if !parts.is_empty() {
        parts.push(AI_SUFFIX.into());
    }
    folded.iter().filter(|finding| is_flag(finding)).map(|finding| comment_text(finding)).chain(parts).collect::<Vec<_>>().join("\n\n")
}

fn position(placement: &Placement) -> String {
    match (&placement.kind, placement.start_line) {
        (Kind::File, _) => "whole file".into(),
        (_, Some(start)) => format!("{start}-{}", placement.line),
        _ => placement.line.to_string(),
    }
}

/// Your earlier comment of the same words at the same place, if there is one.
fn existing_comment(finding: &Value, placement: &Placement, review_sha: &str, threads: &[Value]) -> Option<String> {
    let body = comment_text(finding);
    let file = text(finding, "file");
    threads.iter().filter(|thread| text(thread, "path") == file).find_map(|thread| {
        let root = thread["comments"]["nodes"].get(0)?;
        if root["viewerDidAuthor"] != json!(true) || text(root, "body").trim() != body.trim() {
            return None;
        }
        if text(thread, "subjectType") != "FILE" {
            let original = text(&root["originalCommit"], "oid") == review_sha && thread["originalLine"] == finding["line"];
            let current = placement.kind == Kind::Line && thread["line"].as_i64() == Some(placement.line);
            if text(thread, "diffSide") != "RIGHT" || !(original || current) {
                return None;
            }
        }
        let status = if thread["isResolved"] == json!(true) { "Resolved" } else { "Already posted" };
        Some(format!("{status}: {file}:{} {}", finding["line"], text(root, "url")))
    })
}

fn thread_input(finding: &Value, placement: &Placement) -> Value {
    let mut thread = json!({"path": text(finding, "file"), "body": comment_text(finding)});
    if placement.kind == Kind::File {
        thread["subjectType"] = json!("FILE");
        return thread;
    }
    (thread["line"], thread["side"]) = (json!(placement.line), json!("RIGHT"));
    if let Some(start) = placement.start_line {
        (thread["startLine"], thread["startSide"]) = (json!(start), json!("RIGHT"));
    }
    thread
}

fn pull_request_with_threads(github: &dyn Github, repo: &str, number: u64) -> Result<(Value, Vec<Value>), String> {
    let (owner, name) = repo.split_once('/').ok_or_else(|| format!("{repo} is no owner/repo"))?;
    let variables = json!({"owner": owner, "name": name, "number": number});
    let pull = graphql(github, PR_QUERY, variables.clone())?["repository"]["pullRequest"].clone();
    let mut page = pull["reviewThreads"].clone();
    let mut threads = page["nodes"].as_array().cloned().unwrap_or_default();
    while page["pageInfo"]["hasNextPage"] == json!(true) {
        let mut next = variables.clone();
        next["after"] = page["pageInfo"]["endCursor"].clone();
        page = graphql(github, PR_QUERY, next)?["repository"]["pullRequest"]["reviewThreads"].clone();
        threads.extend(page["nodes"].as_array().cloned().unwrap_or_default());
    }
    Ok((pull, threads))
}

fn read(path: &std::path::Path) -> Result<Value, String> {
    let data = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", path.display()))
}

/// Hosts the local screenshots of `findings` and keeps their URLs in the findings file, so a retry
/// after a failed post does not upload them again.
fn host_pictures(github: &dyn Github, repo: &str, post: &Post, findings: &mut [Value]) -> Result<(), String> {
    let mut hosted = false;
    for finding in findings.iter_mut() {
        for picture in finding["pictures"].as_array_mut().into_iter().flatten().filter(|picture| picture["url"].as_str().is_none_or(str::is_empty)) {
            picture["url"] = json!(github.upload(repo, &text(picture, "file"), &text(picture, "label").to_lowercase())?);
            hosted = true;
        }
    }
    if !hosted {
        return Ok(());
    }
    let mut data = read(&post.findings_file)?;
    for saved in data["findings"].as_array_mut().into_iter().flatten().filter(|saved| is_flag(saved)) {
        if let Some(finding) = findings.iter().find(|finding| finding["flag"] == saved["flag"]) {
            saved["pictures"] = finding["pictures"].clone();
        }
    }
    let written = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
    fs::write(&post.findings_file, written).map_err(|e| format!("{}: {e}", post.findings_file.display()))
}

/// Posts the picked findings. A report that something failed carries the pending review to retry.
pub fn post(github: &dyn Github, post: &Post) -> Result<Posted, String> {
    let (repo, number) = (post.key.repo.as_str(), post.key.number);
    let report = |message: String, posted: Vec<usize>, skipped: Vec<usize>| Posted { message, posted, skipped, ..Posted::default() };
    let meta = read(&post.findings_file.with_extension("json")).ok().filter(|meta| text(meta, "repo") == repo && meta["pr"].as_u64() == Some(number));
    let Some(meta) = meta else { return Ok(report(format!("No saved review with findings for {}. Run one first.", post.key.id()), vec![], vec![])) };
    let data = read(&post.findings_file)?;
    let findings = data["findings"].as_array().cloned().unwrap_or_default();
    if findings.is_empty() {
        return Ok(report("The saved review has no findings to post.".into(), vec![], vec![]));
    }
    let mut picks: Vec<usize> = post.picks.iter().copied().filter(|&pick| pick < findings.len()).collect();
    picks.sort_unstable();
    picks.dedup();
    if picks.is_empty() {
        return Ok(report("Nothing selected.".into(), vec![], vec![]));
    }
    let event = match post.submission {
        Submission::Pending => None,
        Submission::Comment => Some("COMMENT"),
        Submission::Approve => Some("APPROVE"),
    };

    let (pull, existing) = pull_request_with_threads(github, repo, number).map_err(|e| format!("Checking existing GitHub review threads failed: {e}"))?;
    if !post.head.is_empty() && post.head != text(&pull, "headRefOid") {
        return Err("New commits arrived. Refresh and review the new changes before posting.".into());
    }
    let pending = pull["reviews"]["nodes"].get(0).map(|review| text(review, "id"));
    if post.retry.as_ref().is_some_and(|retry| pending.as_ref() != Some(retry)) {
        return Err("The pending review changed. Check GitHub before posting again.".into());
    }
    let files = github.files(repo, number).map_err(|e| format!("Fetching the GitHub PR diff failed: {e}"))?;
    let diff: BTreeMap<String, Patch> = files.into_iter().map(|(file, patch)| (file, parse_patch(&patch))).collect();

    let review_sha = text(&meta, "sha");
    let (mut fresh, mut skipped, mut notes) = (Vec::new(), Vec::new(), Vec::new());
    for pick in picks {
        let placement = place(&findings[pick], &diff);
        if let Some(note) = existing_comment(&findings[pick], &placement, &review_sha, &existing) {
            skipped.push(pick + 1);
            notes.push(note);
        } else {
            fresh.push((pick, findings[pick].clone(), placement));
        }
    }
    let mut chosen: Vec<Value> = fresh.iter().map(|(_, finding, _)| finding.clone()).collect();
    host_pictures(github, repo, post, &mut chosen)?;
    for ((_, finding, _), hosted) in fresh.iter_mut().zip(chosen) {
        *finding = hosted;
    }
    let (threads, folded): (Vec<_>, Vec<_>) = fresh.iter().partition(|(_, _, placement)| placement.kind != Kind::Body);
    let tldr = if !fresh.is_empty() && event.is_none() { text(&data, "tldr") } else { String::new() };
    let folded_findings: Vec<&Value> = folded.iter().map(|(_, finding, _)| finding).collect();
    let body = if pending.is_some() { String::new() } else { review_body(&tldr, &folded_findings) };

    let head = text(&pull, "headRefOid");
    if head != review_sha {
        let short = |sha: &str| sha.chars().take(7).collect::<String>();
        notes.push(format!("The PR has new commits since the review ({} -> {}). Lines were re-placed by anchor.", short(&review_sha), short(&head)));
    }
    if !post.head.is_empty() && pending.is_some() && !folded.is_empty() {
        return Err("Some comments no longer match the diff. Review them before submitting the pending review.".into());
    }
    if pending.is_some() && !folded.is_empty() {
        notes.push("Not posted, the pending review's body is left alone. Add these yourself:".into());
        notes.extend(folded.iter().map(|(_, finding, _)| format!("- {}:{} {}", text(finding, "file"), finding["line"], text(finding, "comment"))));
    }
    for (_, finding, placement) in &threads {
        let note = if placement.note.is_empty() { String::new() } else { format!(" ({})", placement.note) };
        notes.push(format!("{} {}{note}", text(finding, "file"), position(placement)));
    }

    let submit_body = [post.message.trim(), body.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n");
    if threads.is_empty() && body.is_empty() && event != Some("APPROVE") && !(post.retry.is_some() && event.is_some()) {
        return Ok(report(["Nothing to post.".to_string()].into_iter().chain(notes).collect::<Vec<_>>().join("\n"), vec![], skipped));
    }

    let review_id = match pending.clone() {
        Some(id) => id,
        None => {
            let input = json!({"pullRequestId": text(&pull, "id"), "commitOID": head, "body": body});
            let created = graphql(github, CREATE_REVIEW, json!({"input": input})).map_err(|e| format!("Creating the pending GitHub review failed: {e}"))?;
            text(&created["addPullRequestReview"]["pullRequestReview"], "id")
        }
    };
    let (mut failed, mut posted) = (Vec::new(), Vec::new());
    for (pick, finding, placement) in &threads {
        let mut input = thread_input(finding, placement);
        input["pullRequestReviewId"] = json!(review_id);
        match graphql(github, ADD_THREAD, json!({"input": input})) {
            Ok(_) => posted.push(pick + 1),
            Err(error) => failed.push(format!("{}:{} {error}", text(finding, "file"), finding["line"])),
        }
    }
    let added = posted.len();
    if pending.is_none() {
        posted.extend(folded.iter().map(|(pick, _, _)| pick + 1));
    }
    posted.sort_unstable();
    let url = format!("https://github.com/{repo}/pull/{number}");
    let mut submitted = false;
    if let (Some(event), true) = (event, failed.is_empty()) {
        let input = json!({"pullRequestReviewId": review_id, "event": event, "body": submit_body});
        match graphql(github, SUBMIT_REVIEW, json!({"input": input})) {
            Ok(_) => submitted = true,
            Err(error) => failed.push(format!("Submitting the review: {error}")),
        }
    }
    let summary = match event {
        Some(event) if submitted => format!("{added} comment(s) added and {}: {url}", if event == "APPROVE" { "review approved" } else { "review posted" }),
        _ => {
            let left = if event.is_some() { " Something failed, so it was left pending." } else { "" };
            format!("{added} comment(s) added to your pending review.{left} Submit it at {url}/files")
        }
    };
    let failures = if failed.is_empty() { vec![] } else { ["Failed:".to_string()].into_iter().chain(failed.iter().cloned()).collect() };
    let message = [summary].into_iter().chain(notes).chain(failures).collect::<Vec<_>>().join("\n\n");
    let retry = (!failed.is_empty()).then_some(review_id);
    Ok(Posted { message, posted, skipped, submitted, retry })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;

    use super::*;
    use crate::commands::Scratch;
    use crate::store::PrKey;

    const PATCH: &str = "@@ -1,3 +1,4 @@\n a\n-b\n+B\n+C\n d\n@@ -20,2 +21,3 @@\n x\n+y\n+y\n\\ No newline at end of file";
    const TRANSIENT_ERROR: &str = "gh: Something went wrong while executing your query. Request ID: test-id";

    fn diff() -> BTreeMap<String, Patch> {
        BTreeMap::from([("f.ts".to_string(), parse_patch(PATCH))])
    }

    /// GitHub as a test wants it: a pull request, maybe a pending review, and mutations that fail on request.
    struct Fake {
        head: &'static str,
        pending: Option<Value>,
        threads: Vec<Value>,
        read_errors: RefCell<VecDeque<&'static str>>,
        fail: Option<&'static str>,
        reads: RefCell<usize>,
        mutations: RefCell<Vec<(&'static str, Value)>>,
        uploads: RefCell<Vec<(String, String, String)>>,
    }

    impl Default for Fake {
        fn default() -> Fake {
            Fake { head: "abc", pending: None, threads: vec![], read_errors: RefCell::default(), fail: None, reads: RefCell::default(), mutations: RefCell::default(), uploads: RefCell::default() }
        }
    }

    impl Fake {
        fn mutations(&self, query: &str) -> Vec<Value> {
            self.mutations.borrow().iter().filter(|(asked, _)| *asked == query).map(|(_, input)| input.clone()).collect()
        }
    }

    impl Github for Fake {
        fn graphql(&self, payload: &Value) -> Result<Value, String> {
            let query = payload["query"].as_str().unwrap();
            let input = payload["variables"]["input"].clone();
            if query == PR_QUERY {
                *self.reads.borrow_mut() += 1;
                if let Some(error) = self.read_errors.borrow_mut().pop_front() {
                    return Err(error.into());
                }
                // The threads come on a second page, to show the pages are followed.
                let first = payload["variables"]["after"].is_null();
                let page = if first {
                    json!({"nodes": [], "pageInfo": {"hasNextPage": !self.threads.is_empty(), "endCursor": "next-page"}})
                } else {
                    json!({"nodes": self.threads, "pageInfo": {"hasNextPage": false}})
                };
                let reviews: Vec<Value> = self.pending.iter().cloned().collect();
                return Ok(json!({"data": {"repository": {"pullRequest": {"id": "pr", "headRefOid": self.head, "reviews": {"nodes": reviews}, "reviewThreads": page}}}}));
            }
            let query = [CREATE_REVIEW, ADD_THREAD, SUBMIT_REVIEW].into_iter().find(|known| *known == query).unwrap();
            self.mutations.borrow_mut().push((query, input));
            if self.fail == Some(query) {
                return Err("GitHub said no".into());
            }
            Ok(json!({"data": {"addPullRequestReview": {"pullRequestReview": {"id": "new"}}}}))
        }

        fn files(&self, _: &str, _: u64) -> Result<Vec<(String, String)>, String> {
            Ok(vec![("f.ts".into(), PATCH.into())])
        }

        fn upload(&self, repo: &str, file: &str, name: &str) -> Result<String, String> {
            self.uploads.borrow_mut().push((repo.into(), file.into(), name.into()));
            Ok(format!("https://{name}"))
        }
    }

    fn finding(file: &str, line: i64) -> Value {
        json!({"file": file, "line": line, "severity": "P1", "category": "bug", "title": "Bug", "comment": "Fix this."})
    }

    /// A saved review of o/r#42 at `sha` with `findings`, and a post of the picks, counted from 0.
    fn saved(sha: &str, findings: Vec<Value>, picks: &[usize]) -> (Scratch, Post) {
        let scratch = Scratch::new("post-test").unwrap();
        let file = scratch.0.join("review.findings");
        fs::write(&file, json!({"tldr": "Summary", "findings": findings}).to_string()).unwrap();
        fs::write(file.with_extension("json"), json!({"repo": "o/r", "pr": 42, "sha": sha}).to_string()).unwrap();
        let post = Post { key: PrKey::new("o/r", 42), findings_file: file, picks: picks.to_vec(), head: String::new(), retry: None, submission: Submission::Pending, message: String::new() };
        (scratch, post)
    }

    #[test]
    fn only_transient_review_reads_are_retried() {
        for (read_errors, fail, expected_error, attempts) in [
            (vec![TRANSIENT_ERROR], None, None, (2, 1)),
            (vec![TRANSIENT_ERROR, TRANSIENT_ERROR], None, Some("Checking existing GitHub review threads"), (2, 0)),
            (vec!["gh: Resource not accessible by integration"], None, Some("Checking existing GitHub review threads"), (1, 0)),
            (vec![], Some(CREATE_REVIEW), Some("Creating the pending GitHub review"), (1, 1)),
        ] {
            let github = Fake { read_errors: RefCell::new(read_errors.into()), fail, ..Fake::default() };
            let (_scratch, post) = saved("abc", vec![finding("f.ts", 2)], &[0]);
            let result = super::post(&github, &post);
            match expected_error {
                Some(expected) => assert!(result.as_ref().is_err_and(|error| error.contains(expected)), "{result:?}"),
                None => assert_eq!(result.map(|posted| posted.posted), Ok(vec![1])),
            }
            assert_eq!((*github.reads.borrow(), github.mutations(CREATE_REVIEW).len()), attempts, "{expected_error:?}");
        }
    }

    #[test]
    fn comments_you_already_posted_are_skipped() {
        let url = "https://github.com/o/r/pull/42#discussion_r123";
        for (resolved, viewer, current_line, original, lines, expected) in [
            (true, true, Some(2), (2, "abc"), vec![2], vec![]),
            (false, true, Some(2), (2, "abc"), vec![2, 3], vec![3]),
            (true, true, None, (2, "abc"), vec![2], vec![]),
            (true, false, Some(2), (2, "abc"), vec![2], vec![2]),
            (true, true, Some(3), (3, "abc"), vec![2], vec![2]),
            (true, true, Some(3), (2, "old"), vec![2], vec![2]),
            (true, true, Some(2), (3, "old"), vec![2], vec![]),
        ] {
            let thread = json!({
                "path": "f.ts", "line": current_line, "originalLine": original.0, "subjectType": "LINE", "diffSide": "RIGHT", "isResolved": resolved,
                "comments": {"nodes": [{"viewerDidAuthor": viewer, "url": url, "body": "[P1] 🐛 Fix this.\n\n(added by AI)", "originalCommit": {"oid": original.1}}]},
            });
            let github = Fake { threads: vec![thread], ..Fake::default() };
            let picks: Vec<usize> = (0..lines.len()).collect();
            let (_scratch, post) = saved("abc", lines.iter().map(|&line| finding("f.ts", line)).collect(), &picks);
            let posted = super::post(&github, &post).unwrap();
            let case = format!("{resolved} {viewer} {current_line:?} {original:?} {lines:?}");
            assert_eq!(github.mutations(ADD_THREAD).iter().map(|input| input["line"].as_i64().unwrap()).collect::<Vec<_>>(), expected, "{case}");
            assert_eq!(github.mutations.borrow().is_empty(), expected.is_empty(), "{case}");
            let skipped = !expected.contains(&2);
            assert_eq!(posted.skipped, if skipped { vec![1] } else { vec![] }, "{case}");
            if skipped {
                assert!(posted.message.contains(if resolved { "Resolved" } else { "Already posted" }) && posted.message.contains(url), "{case}: {}", posted.message);
            }
        }
    }

    #[test]
    fn findings_join_a_pending_review_or_start_one() {
        for pending in [false, true] {
            let github = Fake { pending: pending.then(|| json!({"id": "existing"})), ..Fake::default() };
            let (_scratch, post) = saved("abc", vec![finding("f.ts", 2)], &[0]);
            let posted = super::post(&github, &post).unwrap();
            let asked: Vec<&str> = github.mutations.borrow().iter().map(|(query, _)| *query).collect();
            assert_eq!(asked, if pending { vec![ADD_THREAD] } else { vec![CREATE_REVIEW, ADD_THREAD] });
            let thread = &github.mutations(ADD_THREAD)[0];
            assert_eq!((thread["pullRequestReviewId"].as_str(), thread["body"].as_str()), (Some(if pending { "existing" } else { "new" }), Some("[P1] 🐛 Fix this.\n\n(added by AI)")));
            assert!(posted.message.contains("1 comment(s) added"), "{}", posted.message);
        }
    }

    #[test]
    fn the_report_names_only_what_was_posted() {
        for (pending, fail, picks, expected) in [
            (false, false, vec![0, 1, 2], vec![1, 2, 3]),
            (true, false, vec![0, 1, 2], vec![1, 2]),
            (false, true, vec![0, 1, 2], vec![1, 3]),
            (true, true, vec![0, 1, 2], vec![1]),
            (true, false, vec![2], vec![]),
        ] {
            struct FailOnLine3(Fake);
            impl Github for FailOnLine3 {
                fn graphql(&self, payload: &Value) -> Result<Value, String> {
                    let failing = payload["query"] == ADD_THREAD && payload["variables"]["input"]["line"] == 3;
                    let reply = self.0.graphql(payload);
                    if failing { Err("Cannot add thread".into()) } else { reply }
                }
                fn files(&self, repo: &str, number: u64) -> Result<Vec<(String, String)>, String> {
                    self.0.files(repo, number)
                }
                fn upload(&self, repo: &str, file: &str, name: &str) -> Result<String, String> {
                    self.0.upload(repo, file, name)
                }
            }
            let fake = Fake { head: "new", pending: pending.then(|| json!({"id": "existing"})), ..Fake::default() };
            let (_scratch, post) = saved("old", vec![finding("f.ts", 2), finding("f.ts", 3), finding("gone.ts", 1)], &picks);
            let posted = if fail { super::post(&FailOnLine3(fake), &post) } else { super::post(&fake, &post) }.unwrap();
            let case = format!("{pending} {fail} {picks:?}");
            assert_eq!(posted.posted, expected, "{case}");
            assert!(posted.message.contains("new commits"), "{case}");
            assert_eq!(posted.message.contains("Add these yourself"), pending, "{case}");
            assert_eq!((posted.message.contains("Cannot add thread"), posted.retry.is_some()), (fail, fail), "{case}");
        }
    }

    #[test]
    fn a_review_is_submitted_with_the_chosen_event() {
        let pending_body = Some("Summary\n\n(added by AI)");
        for (pending, submission, message, fail, submitted, summary) in [
            (None, Submission::Pending, "", None, None, "added to your pending review"),
            (None, Submission::Comment, "", None, Some(("new", "COMMENT", "")), "review posted"),
            (pending_body, Submission::Comment, "", None, Some(("existing", "COMMENT", "")), "review posted"),
            (None, Submission::Comment, "My note", None, Some(("new", "COMMENT", "My note")), "review posted"),
            (None, Submission::Approve, "LGTM", None, Some(("new", "APPROVE", "LGTM")), "review approved"),
            (pending_body, Submission::Approve, "LGTM", None, Some(("existing", "APPROVE", "LGTM")), "review approved"),
            (Some(""), Submission::Approve, "", None, Some(("existing", "APPROVE", "")), "review approved"),
            (None, Submission::Approve, "LGTM", Some(ADD_THREAD), None, "left pending"),
            (None, Submission::Approve, "LGTM", Some(SUBMIT_REVIEW), None, "left pending"),
        ] {
            let github = Fake { pending: pending.map(|body| json!({"id": "existing", "body": body})), fail, ..Fake::default() };
            let (_scratch, mut post) = saved("abc", vec![finding("f.ts", 2)], &[0]);
            (post.submission, post.message) = (submission, message.into());
            let posted = super::post(&github, &post).unwrap();
            let case = format!("{pending:?} {submission:?} {message} {fail:?}");
            let created: Vec<Value> = github.mutations(CREATE_REVIEW).iter().map(|input| input["body"].clone()).collect();
            let expected_created = if pending.is_some() { vec![] } else { vec![json!(if submission == Submission::Pending { "Summary\n\n(added by AI)" } else { "" })] };
            assert_eq!(created, expected_created, "{case}");
            let submits: Vec<(String, String, String)> = github.mutations(SUBMIT_REVIEW).iter().filter(|_| fail != Some(SUBMIT_REVIEW))
                .map(|input| (text(input, "pullRequestReviewId"), text(input, "event"), text(input, "body"))).collect();
            let expected_submits: Vec<(String, String, String)> = submitted.into_iter().map(|(id, event, body)| (id.into(), event.into(), body.into())).collect();
            assert_eq!(submits, expected_submits, "{case}");
            assert!(posted.message.contains(summary), "{case}: {}", posted.message);
            assert_eq!(posted.submitted, submitted.is_some(), "{case}");
            assert_eq!(posted.posted, if fail == Some(ADD_THREAD) { vec![] } else { vec![1] }, "{case}");
        }
    }

    #[test]
    fn posting_needs_a_saved_review_of_this_pr_with_findings() {
        for (pr, findings, message) in [
            (42, vec![], "The saved review has no findings to post."),
            (99, vec![finding("f.ts", 2)], "No saved review with findings for o/r#42."),
        ] {
            let (_scratch, post) = saved("abc", findings, &[0]);
            fs::write(post.findings_file.with_extension("json"), json!({"repo": "o/r", "pr": pr, "sha": "abc"}).to_string()).unwrap();
            let github = Fake::default();
            let posted = super::post(&github, &post).unwrap();
            assert!(posted.message.contains(message), "{}", posted.message);
            assert_eq!(*github.reads.borrow(), 0);
        }
    }

    #[test]
    fn a_retry_only_submits_the_same_pending_review() {
        for (head, retry, expected) in [
            ("old", None, Some("New commits")),
            ("", Some("other"), Some("pending review changed")),
            ("abc", Some("pending"), None),
        ] {
            let github = Fake { pending: Some(json!({"id": "pending"})), threads: vec![json!({
                "path": "f.ts", "line": 2, "originalLine": 2, "subjectType": "LINE", "diffSide": "RIGHT", "isResolved": false,
                "comments": {"nodes": [{"viewerDidAuthor": true, "url": "u", "body": "[P1] 🐛 Fix this.\n\n(added by AI)", "originalCommit": {"oid": "abc"}}]},
            })], ..Fake::default() };
            let (_scratch, mut post) = saved("abc", vec![finding("f.ts", 2)], &[0]);
            (post.head, post.retry, post.submission) = (head.into(), retry.map(String::from), Submission::Comment);
            let result = super::post(&github, &post);
            match expected {
                Some(expected) => assert!(result.as_ref().is_err_and(|error| error.contains(expected)), "{result:?}"),
                None => {
                    let submits = github.mutations(SUBMIT_REVIEW);
                    assert_eq!((submits.len(), submits[0]["pullRequestReviewId"].as_str()), (1, Some("pending")));
                    assert!(github.mutations(ADD_THREAD).is_empty());
                }
            }
        }
    }

    #[test]
    fn a_patch_keeps_new_side_lines_with_their_hunk() {
        let patch = parse_patch(PATCH);
        let lines: Vec<(i64, usize, &str)> = patch.iter().map(|(n, (hunk, text))| (*n, *hunk, text.as_str())).collect();
        assert_eq!(lines, [(1, 0, "a"), (2, 0, "B"), (3, 0, "C"), (4, 0, "d"), (21, 1, "x"), (22, 1, "y"), (23, 1, "y")]);
    }

    #[test]
    fn findings_are_placed_by_line_then_anchor() {
        let line = |start_line, line, note: &str| Placement { kind: Kind::Line, start_line, line, note: note.into() };
        let other = |kind, line, note: &str| Placement { kind, start_line: None, line, note: note.into() };
        for (finding, expected) in [
            (json!({"file": "f.ts", "line": 2, "anchor": "B"}), line(None, 2, "")),
            (json!({"file": "f.ts", "line": 2}), line(None, 2, "")),
            (json!({"file": "f.ts", "line": 9, "anchor": "  C "}), line(None, 3, "line corrected 9 -> 3")),
            (json!({"file": "f.ts", "line": 9, "anchor": "nope"}), other(Kind::File, 9, "line does not match the diff")),
            (json!({"file": "f.ts", "line": 9, "anchor": "y"}), other(Kind::File, 9, "line does not match the diff")),
            (json!({"file": "f.ts", "line": 9}), other(Kind::File, 9, "line not in diff")),
            (json!({"file": "other.ts", "line": 2, "anchor": "B"}), other(Kind::Body, 2, "file not in diff")),
            (json!({"file": "f.ts", "start_line": 1, "line": 3, "anchor": "C"}), line(Some(1), 3, "")),
            (json!({"file": "f.ts", "start_line": 3, "line": 5, "anchor": "d"}), line(Some(2), 4, "line corrected 5 -> 4")),
            (json!({"file": "f.ts", "start_line": 3, "line": 21, "anchor": "x"}), line(None, 21, "range dropped")),
            (json!({"file": "f.ts", "start_line": 3, "line": 3, "anchor": "C"}), line(None, 3, "")),
        ] {
            assert_eq!(place(&finding, &diff()), expected, "{finding}");
        }
    }

    #[test]
    fn comments_say_whose_they_are() {
        for (finding, expected) in [
            (json!({"category": "security", "severity": "P0", "comment": "Off by one."}), "[P0] 🔒 Off by one.\n\n(added by AI)"),
            (json!({"category": "bug", "severity": "P1", "comment": "Off by one."}), "[P1] 🐛 Off by one.\n\n(added by AI)"),
            (json!({"category": "quality", "severity": "P3", "comment": "Off by one."}), "[P3] 🧹 nit: Off by one.\n\n(added by AI)"),
            (json!({"category": "unknown", "severity": "P2", "comment": "Off by one."}), "[P2] • Off by one.\n\n(added by AI)"),
            (json!({"category": "bug", "severity": "P2", "comment": "Off by one.", "flag": "1", "pictures": []}), "Off by one."),
            (json!({"category": "bug", "severity": "P2", "comment": "Off by one.", "flag": "1", "pictures": [{"label": "After", "url": "https://a"}]}),
                "Off by one.\n\n| After |\n| --- |\n| ![After](https://a) |"),
        ] {
            assert_eq!(comment_text(&finding), expected, "{finding}");
        }
    }

    #[test]
    fn local_screenshots_are_uploaded_once() {
        let github = Fake::default();
        let flag = json!({"flag": "1", "file": "f.ts", "line": 2, "comment": "Cut off.", "pictures": [{"label": "Before", "url": "https://kept"}, {"label": "After", "file": "/a"}]});
        let (_scratch, post) = saved("abc", vec![finding("f.ts", 3), flag], &[1]);
        for _ in 0..2 {
            let mut findings = read(&post.findings_file).unwrap()["findings"].as_array().unwrap()[1..].to_vec();
            host_pictures(&github, "o/r", &post, &mut findings).unwrap();
        }
        assert_eq!(*github.uploads.borrow(), [("o/r".to_string(), "/a".to_string(), "after".to_string())]);
        let saved = &read(&post.findings_file).unwrap()["findings"][1];
        assert_eq!(saved["pictures"].as_array().unwrap().iter().map(|picture| text(picture, "url")).collect::<Vec<_>>(), ["https://kept", "https://after"]);
    }

    #[test]
    fn the_review_body_holds_the_tldr_and_what_could_not_be_placed() {
        for (tldr, folded, expected) in [
            ("", vec![], ""),
            ("Looks good.", vec![], "Looks good.\n\n(added by AI)"),
            ("", vec![json!({"category": "risk", "severity": "P2", "file": "x.ts", "line": 4, "comment": "Slow."})], "**Further notes**\n- [P2] ⚠️ `x.ts:4` Slow.\n\n(added by AI)"),
            ("", vec![json!({"flag": "1", "comment": "Cut off."})], "Cut off."),
            ("Looks good.", vec![json!({"flag": "1", "comment": "Cut off."})], "Cut off.\n\nLooks good.\n\n(added by AI)"),
        ] {
            assert_eq!(review_body(tldr, &folded.iter().collect::<Vec<_>>()), expected);
        }
    }
}
