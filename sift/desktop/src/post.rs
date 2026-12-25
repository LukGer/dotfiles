//! Adds the findings you kept to your pending GitHub review, or submits it. Each finding goes on
//! its line in the live diff, moved by its anchor when the PR changed; one that cannot be placed
//! comments on its whole file, or folds into the review body when its file is not in the diff.
//! Findings you already posted are skipped.
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::github::{self, gh};
use crate::process::run_verbose;
use crate::protocol::Post;
use crate::store::{Attached, Finding, Findings, Review};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Submission {
    #[default]
    Pending,
    Comment,
    Approve,
    RequestChanges,
}

impl Submission {
    pub fn label(self) -> &'static str {
        match self {
            Submission::Pending => "Pending",
            Submission::Comment => "Comment",
            Submission::Approve => "Approve",
            Submission::RequestChanges => "Request changes",
        }
    }

    /// What GitHub calls it. A pending review is not submitted yet.
    pub fn event(self) -> Option<&'static str> {
        match self {
            Submission::Pending => None,
            Submission::Comment => Some("COMMENT"),
            Submission::Approve => Some("APPROVE"),
            Submission::RequestChanges => Some("REQUEST_CHANGES"),
        }
    }

    pub fn done(self) -> &'static str {
        match self {
            Submission::Pending => "Saved",
            Submission::Comment => "Commented",
            Submission::Approve => "Approved",
            Submission::RequestChanges => "Requested changes",
        }
    }

    /// Whether GitHub takes it with this many comments and this message.
    pub fn is_complete(self, comments: usize, message: &str) -> bool {
        match self {
            Submission::Pending => comments > 0,
            Submission::Comment => comments > 0 || !message.trim().is_empty(),
            Submission::Approve => true,
            Submission::RequestChanges => !message.trim().is_empty(),
        }
    }
}

#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Posted {
    pub submitted: bool,
    /// The pending review that is left when something failed.
    pub retry: Option<String>,
    pub message: String,
    /// Positions in the review's findings.
    pub posted: Vec<usize>,
    /// Those that were on GitHub already.
    pub skipped: Vec<usize>,
    /// Why Sift could not note what was posted.
    pub unsaved: Option<String>,
}

/// What a PR says once it is submitted. A comment that follows an approval leaves that in place.
pub fn status(before: Option<String>, submission: Submission, head: &str) -> String {
    before.filter(|_| submission == Submission::Comment).unwrap_or_else(|| format!("{} · {head:.7}", submission.done()))
}

/// Keeps the hosted pictures of a finding, named by its position.
type Keep<'a> = dyn Fn(&BTreeMap<usize, Vec<Attached>>) -> Result<(), String> + 'a;

/// Submits, with the picked findings of `review` when there are any.
pub fn post(post: &Post, review: Option<&Review>, keep: &Keep) -> Result<Posted, String> {
    if post.head.is_empty() {
        return Err("Refresh the inbox to verify the PR commit before posting.".into());
    }
    match review.filter(|_| !post.picks.is_empty()) {
        Some(review) => post_comments(&Gh, post, review, keep),
        None => submit_bare(post),
    }
}

fn submit_bare(post: &Post) -> Result<Posted, String> {
    if github::pull(&post.key)?.head != post.head {
        return Err("New commits arrived. Refresh before submitting.".into());
    }
    let event = post.submission.event().ok_or("There are no comments to save.")?;
    gh(&["api", &format!("repos/{}/pulls/{}/reviews", post.key.repo, post.key.number), "-f", &format!("event={event}"),
        "-f", &format!("commit_id={}", post.head), "-f", &format!("body={}", post.message)])?;
    Ok(Posted { submitted: true, ..Posted::default() })
}

const AI_SUFFIX: &str = "(added by AI)";
const TRANSIENT: &str = "Something went wrong while executing your query";

trait Github {
    /// The reply to a GraphQL request, or what `gh` said when it failed.
    fn graphql(&self, payload: &Value) -> Result<Value, String>;
    /// Each changed file of the PR with its patch.
    fn files(&self, repo: &str, number: u64) -> Result<Vec<(String, String)>, String>;
    /// Hosts a local picture and returns its URL.
    fn upload(&self, repo: &str, file: &Path, name: &str) -> Result<String, String>;
    fn wait(&self) {}
}

struct Gh;

impl Github for Gh {
    fn graphql(&self, payload: &Value) -> Result<Value, String> {
        let reply = run_verbose(Command::new("gh").args(["api", "graphql", "--input", "-"]), &payload.to_string())?;
        serde_json::from_slice(&reply).map_err(|e| e.to_string())
    }

    fn files(&self, repo: &str, number: u64) -> Result<Vec<(String, String)>, String> {
        let out = gh(&["api", "--paginate", &format!("repos/{repo}/pulls/{number}/files"), "--jq", ".[] | {filename, patch}"])?;
        String::from_utf8_lossy(&out).lines().map(|line| {
            let file: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
            Ok((text(&file, "filename"), text(&file, "patch")))
        }).collect()
    }

    fn upload(&self, repo: &str, file: &Path, name: &str) -> Result<String, String> {
        github::upload(repo, file, name)
    }

    fn wait(&self) {
        std::thread::sleep(Duration::from_secs(1));
    }
}

const PR_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) {
    id headRefOid reviews(states: PENDING, first: 1) { nodes { id body } }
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
type Patch = BTreeMap<u32, (usize, String)>;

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
fn hunk_start(line: &str) -> Option<u32> {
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
    start_line: Option<u32>,
    line: u32,
    note: String,
}

fn place(finding: &Finding, diff: &BTreeMap<String, Patch>) -> Placement {
    let mut line = finding.line;
    let at = |kind, start_line, line, note: &str| Placement { kind, start_line, line, note: note.into() };
    let Some(lines) = diff.get(&finding.file) else { return at(Kind::Body, None, line, "file not in diff") };
    let anchor = finding.anchor.trim();
    let mut note = String::new();
    if lines.get(&line).is_none_or(|(_, text)| !anchor.is_empty() && text.trim() != anchor) {
        let hits: Vec<u32> = lines.iter().filter(|(_, (_, text))| !anchor.is_empty() && text.trim() == anchor).map(|(n, _)| *n).collect();
        let [hit] = hits[..] else {
            return at(Kind::File, None, line, if anchor.is_empty() { "line not in diff" } else { "line does not match the diff" });
        };
        (note, line) = (format!("line corrected {line} -> {hit}"), hit);
    }
    let start = finding.start_line.and_then(|start| (start + line).checked_sub(finding.line)).filter(|start| *start < line);
    let Some(start) = start else { return at(Kind::Line, None, line, &note) };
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

/// What a finding says on GitHub: a reader's flag in their own words, the agent's marked as its.
fn comment_text(finding: &Finding) -> String {
    let Finding { severity, category, comment, .. } = finding;
    if finding.flag.is_some() {
        return [comment.clone(), side_by_side(&finding.pictures)].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n");
    }
    let nit = if finding.is_minor() { "nit: " } else { "" };
    format!("[{severity}] {} {nit}{comment}\n\n{AI_SUFFIX}", emoji(category))
}

fn side_by_side(pictures: &[Attached]) -> String {
    let hosted: Vec<(&str, &str)> = pictures.iter().filter_map(|picture| Some((picture.label.as_str(), picture.url.as_deref()?))).collect();
    if hosted.is_empty() {
        return String::new();
    }
    let cells = |cell: &dyn Fn(&(&str, &str)) -> String| format!("| {} |", hosted.iter().map(cell).collect::<Vec<_>>().join(" | "));
    [cells(&|(label, _)| (*label).to_owned()), cells(&|_| "---".into()), cells(&|(label, url)| format!("![{label}]({url})"))].join("\n")
}

/// What a finding says in the review's body.
fn note(finding: &Finding) -> String {
    let Finding { severity, category, file, line, comment, .. } = finding;
    if finding.flag.is_some() { comment_text(finding) } else { format!("- [{severity}] {} `{file}:{line}` {comment}", emoji(category)) }
}

fn review_body(tldr: &str, folded: &[&Finding]) -> String {
    let (flags, notes): (Vec<&Finding>, Vec<&Finding>) = folded.iter().partition(|finding| finding.flag.is_some());
    let mut parts: Vec<String> = Some(tldr.to_owned()).filter(|tldr| !tldr.is_empty()).into_iter().collect();
    if !notes.is_empty() {
        parts.push(format!("**Further notes**\n{}", notes.into_iter().map(note).collect::<Vec<_>>().join("\n")));
    }
    if !parts.is_empty() {
        parts.push(AI_SUFFIX.into());
    }
    flags.into_iter().map(note).chain(parts).collect::<Vec<_>>().join("\n\n")
}

fn position(placement: &Placement) -> String {
    match (&placement.kind, placement.start_line) {
        (Kind::File, _) => "whole file".into(),
        (_, Some(start)) => format!("{start}-{}", placement.line),
        _ => placement.line.to_string(),
    }
}

/// Your earlier comment of the same words at the same place, if there is one.
fn existing_comment(finding: &Finding, placement: &Placement, review_sha: &str, threads: &[Value]) -> Option<String> {
    let body = comment_text(finding);
    let Finding { file, line, .. } = finding;
    threads.iter().filter(|thread| thread["path"] == *file).find_map(|thread| {
        let root = thread["comments"]["nodes"].get(0)?;
        if root["viewerDidAuthor"] != json!(true) || text(root, "body").trim() != body.trim() {
            return None;
        }
        if text(thread, "subjectType") != "FILE" {
            let original = text(&root["originalCommit"], "oid") == review_sha && thread["originalLine"] == *line;
            let current = placement.kind == Kind::Line && thread["line"] == placement.line;
            if text(thread, "diffSide") != "RIGHT" || !(original || current) {
                return None;
            }
        }
        let status = if thread["isResolved"] == json!(true) { "Resolved" } else { "Already posted" };
        Some(format!("{status}: {file}:{line} {}", text(root, "url")))
    })
}

fn thread_input(finding: &Finding, placement: &Placement) -> Value {
    let mut thread = json!({"path": finding.file, "body": comment_text(finding)});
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

/// Hosts the local screenshots of `findings` and keeps their URLs, so a retry after a failed post
/// does not upload them again.
fn host_pictures(github: &dyn Github, repo: &str, findings: &mut Findings, picks: &[usize], keep: &Keep) -> Result<(), String> {
    let mut hosted = BTreeMap::new();
    for &pick in picks {
        let pictures = &mut findings.findings[pick].pictures;
        let local = pictures.iter().any(|picture| picture.url.is_none());
        for picture in pictures.iter_mut().filter(|picture| picture.url.is_none()) {
            picture.url = Some(github.upload(repo, &picture.file, &picture.label.to_lowercase())?);
        }
        if local {
            hosted.insert(pick, pictures.clone());
        }
    }
    if hosted.is_empty() { Ok(()) } else { keep(&hosted) }
}

/// Posts the picked findings. A report that something failed carries the pending review to retry.
fn post_comments(github: &dyn Github, post: &Post, review: &Review, keep: &Keep) -> Result<Posted, String> {
    let (repo, number) = (post.key.repo.as_str(), post.key.number);
    let picks = &post.picks;
    let mut findings = review.findings.clone();
    if picks.iter().any(|&pick| pick >= findings.findings.len()) {
        return Err("The review changed. Look at it again before posting.".into());
    }
    let event = post.submission.event();

    let (pull, existing) = pull_request_with_threads(github, repo, number).map_err(|e| format!("Checking existing GitHub review threads failed: {e}"))?;
    let head = text(&pull, "headRefOid");
    if post.head != head {
        return Err("New commits arrived. Refresh and review the new changes before posting.".into());
    }
    let (pending, pending_body) = pull["reviews"]["nodes"].get(0).map(|review| (text(review, "id"), text(review, "body"))).unzip();
    if post.retry.as_ref().is_some_and(|retry| pending.as_ref() != Some(retry)) {
        return Err("The pending review changed. Check GitHub before posting again.".into());
    }
    let files = github.files(repo, number).map_err(|e| format!("Fetching the GitHub PR diff failed: {e}"))?;
    let diff: BTreeMap<String, Patch> = files.into_iter().map(|(file, patch)| (file, parse_patch(&patch))).collect();

    let review_sha = &review.meta.sha;
    let (mut fresh, mut skipped, mut notes) = (Vec::new(), Vec::new(), Vec::new());
    for &pick in picks {
        let finding = &findings.findings[pick];
        let placement = place(finding, &diff);
        if let Some(note) = existing_comment(finding, &placement, review_sha, &existing) {
            skipped.push(pick);
            notes.push(note);
        } else {
            fresh.push((pick, placement));
        }
    }
    host_pictures(github, repo, &mut findings, &fresh.iter().map(|(pick, _)| *pick).collect::<Vec<_>>(), keep)?;
    let (folded, threads): (Vec<_>, Vec<_>) = fresh.iter().map(|(pick, placement)| (*pick, &findings.findings[*pick], placement)).partition(|(_, _, placement)| placement.kind == Kind::Body);
    // A try that failed halfway has put them there already.
    if pending_body.is_some_and(|body| folded.iter().any(|(_, finding, _)| !body.contains(&note(finding)))) {
        return Err("Some comments no longer match the diff. Review them before submitting the pending review.".into());
    }
    let tldr = if !fresh.is_empty() && event.is_none() { findings.tldr.as_str() } else { "" };
    let body = if pending.is_some() && folded.is_empty() { String::new() } else { review_body(tldr, &folded.iter().map(|(_, finding, _)| *finding).collect::<Vec<_>>()) };

    if head != *review_sha {
        notes.push(format!("The PR has new commits since the review ({review_sha:.7} -> {head:.7}). Lines were re-placed by anchor."));
    }
    for (_, finding, placement) in &threads {
        let note = if placement.note.is_empty() { String::new() } else { format!(" ({})", placement.note) };
        notes.push(format!("{} {}{note}", finding.file, position(placement)));
    }

    if threads.is_empty() && body.is_empty() && event != Some("APPROVE") && !(post.retry.is_some() && event.is_some()) {
        let message = ["Nothing to post.".to_string()].into_iter().chain(notes).collect::<Vec<_>>().join("\n");
        return if event.is_none() { Ok(Posted { message, skipped, ..Posted::default() }) } else { Err(message) };
    }

    let review_id = match pending {
        Some(id) => id,
        None => {
            let input = json!({"pullRequestId": text(&pull, "id"), "commitOID": head, "body": body});
            let created = graphql(github, CREATE_REVIEW, json!({"input": input})).map_err(|e| format!("Creating the pending GitHub review failed: {e}"))?;
            text(&created["addPullRequestReview"]["pullRequestReview"], "id")
        }
    };
    let mut failed = Vec::new();
    let mut posted: Vec<usize> = folded.iter().map(|(pick, ..)| *pick).collect();
    for (pick, finding, placement) in &threads {
        let mut input = thread_input(finding, placement);
        input["pullRequestReviewId"] = json!(review_id);
        match graphql(github, ADD_THREAD, json!({"input": input})) {
            Ok(_) => posted.push(*pick),
            Err(error) => failed.push(format!("{}:{} {error}", finding.file, finding.line)),
        }
    }
    let added = posted.len() - folded.len();
    posted.sort_unstable();
    let url = post.key.url();
    let mut submitted = false;
    if let (Some(event), true) = (event, failed.is_empty()) {
        let body = [post.message.trim(), body.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n");
        let input = json!({"pullRequestReviewId": review_id, "event": event, "body": body});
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
    Ok(Posted { submitted, retry, message, posted, skipped, unsaved: None })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;

    use super::*;
    use crate::pr::PrKey;
    use crate::store::Meta;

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

        fn upload(&self, repo: &str, file: &Path, name: &str) -> Result<String, String> {
            self.uploads.borrow_mut().push((repo.into(), file.display().to_string(), name.into()));
            Ok(format!("https://{name}"))
        }
    }

    /// A finding with the `fields` that matter to a test.
    fn finding(fields: Value) -> Finding {
        let mut all = json!({"file": "f.ts", "line": 2, "severity": "P1", "category": "bug", "title": "Bug", "comment": "Fix this."});
        all.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        serde_json::from_value(all).unwrap()
    }

    fn at(file: &str, line: u32) -> Finding {
        finding(json!({"file": file, "line": line}))
    }

    /// Everything in a saved review of o/r#42 at `sha`, and how it is posted at the commit `head`.
    struct Case {
        review: RefCell<Review>,
        post: Post,
    }

    impl Case {
        fn new(sha: &str, head: &str, findings: &[Finding]) -> Case {
            let key = PrKey::new("o/r", 42);
            let findings = Findings { tldr: "Summary".into(), findings: findings.to_vec(), ..Findings::default() };
            let picks = (0..findings.findings.len()).collect();
            let review = Review { meta: Meta { key: key.clone(), sha: sha.into(), ..Meta::default() }, findings, ..Review::default() };
            let post = Post { key, review: None, picks, head: head.into(), retry: None, submission: Submission::Pending, message: String::new() };
            Case { review: RefCell::new(review), post }
        }

        fn post(&self, github: &dyn Github) -> Result<Posted, String> {
            let review = self.review.borrow().clone();
            post_comments(github, &self.post, &review, &|kept| {
                for (&at, pictures) in kept {
                    self.review.borrow_mut().findings.findings[at].pictures.clone_from(pictures);
                }
                Ok(())
            })
        }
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
            let result = Case::new("abc", "abc", &[at("f.ts", 2)]).post(&github);
            match expected_error {
                Some(expected) => assert!(result.as_ref().is_err_and(|error| error.contains(expected)), "{result:?}"),
                None => assert_eq!(result.map(|posted| posted.posted), Ok(vec![0])),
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
            let posted = Case::new("abc", "abc", &lines.iter().map(|&line| at("f.ts", line)).collect::<Vec<_>>()).post(&github).unwrap();
            let case = format!("{resolved} {viewer} {current_line:?} {original:?} {lines:?}");
            assert_eq!(github.mutations(ADD_THREAD).iter().map(|input| input["line"].as_i64().unwrap()).collect::<Vec<_>>(), expected, "{case}");
            assert_eq!(github.mutations.borrow().is_empty(), expected.is_empty(), "{case}");
            let skipped = !expected.contains(&2);
            assert_eq!(posted.skipped, if skipped { vec![0] } else { vec![] }, "{case}");
            if skipped {
                assert!(posted.message.contains(if resolved { "Resolved" } else { "Already posted" }) && posted.message.contains(url), "{case}: {}", posted.message);
            }
        }
    }

    #[test]
    fn findings_join_a_pending_review_or_start_one() {
        for pending in [false, true] {
            let github = Fake { pending: pending.then(|| json!({"id": "existing"})), ..Fake::default() };
            let posted = Case::new("abc", "abc", &[at("f.ts", 2)]).post(&github).unwrap();
            let asked: Vec<&str> = github.mutations.borrow().iter().map(|(query, _)| *query).collect();
            assert_eq!(asked, if pending { vec![ADD_THREAD] } else { vec![CREATE_REVIEW, ADD_THREAD] });
            let thread = &github.mutations(ADD_THREAD)[0];
            assert_eq!((thread["pullRequestReviewId"].as_str(), thread["body"].as_str()), (Some(if pending { "existing" } else { "new" }), Some("[P1] 🐛 Fix this.\n\n(added by AI)")));
            assert!(posted.message.contains("1 comment(s) added"), "{}", posted.message);
        }
    }

    #[test]
    fn the_report_names_only_what_was_posted() {
        for (pending, fail, lines, expected) in [
            (false, false, &[("f.ts", 2), ("f.ts", 3), ("gone.ts", 1)][..], Ok(vec![0, 1, 2])),
            (false, true, &[("f.ts", 2), ("f.ts", 3), ("gone.ts", 1)], Ok(vec![0, 2])),
            (true, true, &[("f.ts", 2), ("f.ts", 3)], Ok(vec![0])),
            (true, false, &[("f.ts", 2), ("gone.ts", 1)], Err("Some comments no longer match the diff.")),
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
                fn upload(&self, repo: &str, file: &Path, name: &str) -> Result<String, String> {
                    self.0.upload(repo, file, name)
                }
            }
            let fake = Fake { head: "new", pending: pending.then(|| json!({"id": "existing"})), ..Fake::default() };
            let case = Case::new("old", "new", &lines.iter().map(|(file, line)| at(file, *line)).collect::<Vec<_>>());
            let result = if fail { case.post(&FailOnLine3(fake)) } else { case.post(&fake) };
            let case = format!("{pending} {fail} {lines:?}");
            match expected {
                Err(expected) => assert!(result.as_ref().is_err_and(|error| error.contains(expected)), "{case}: {result:?}"),
                Ok(expected) => {
                    let posted = result.unwrap();
                    assert_eq!(posted.posted, expected, "{case}");
                    assert!(posted.message.contains("since the review (old -> new)"), "{case}");
                    assert_eq!((posted.message.contains("Cannot add thread"), posted.retry.is_some()), (fail, fail), "{case}");
                }
            }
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
            (None, Submission::RequestChanges, "Split it", None, Some(("new", "REQUEST_CHANGES", "Split it")), "review posted"),
            (None, Submission::Approve, "LGTM", Some(ADD_THREAD), None, "left pending"),
            (None, Submission::Approve, "LGTM", Some(SUBMIT_REVIEW), None, "left pending"),
        ] {
            let github = Fake { pending: pending.map(|body| json!({"id": "existing", "body": body})), fail, ..Fake::default() };
            let mut posting = Case::new("abc", "abc", &[at("f.ts", 2)]);
            (posting.post.submission, posting.post.message) = (submission, message.into());
            let posted = posting.post(&github).unwrap();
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
            assert_eq!(posted.posted, if fail == Some(ADD_THREAD) { vec![] } else { vec![0] }, "{case}");
        }
    }

    #[test]
    fn notes_that_an_earlier_try_left_in_the_pending_body_do_not_block_another() {
        let note = "**Further notes**\n- [P1] 🐛 `gone.ts:1` Fix this.\n\n(added by AI)";
        for (body, retry, submission, message, expected) in [
            (note, Some("pending"), Submission::Comment, "Look", Some(format!("Look\n\n{note}"))),
            (note, None, Submission::Approve, "", Some(note.into())),
            (note, Some("pending"), Submission::Pending, "", None),
        ] {
            let github = Fake { pending: Some(json!({"id": "pending", "body": body})), ..Fake::default() };
            let mut posting = Case::new("abc", "abc", &[at("f.ts", 2), at("gone.ts", 1)]);
            (posting.post.retry, posting.post.submission, posting.post.message) = (retry.map(String::from), submission, message.into());
            let posted = posting.post(&github).unwrap();
            assert_eq!((posted.posted, posted.retry), (vec![0, 1], None), "{submission:?}");
            assert!(github.mutations(CREATE_REVIEW).is_empty(), "{submission:?}");
            assert_eq!(github.mutations(SUBMIT_REVIEW).first().map(|input| text(input, "body")), expected, "{submission:?}");
        }
    }

    #[test]
    fn a_retry_only_submits_the_same_pending_review() {
        for (head, retry, expected) in [
            ("old", None, Some("New commits")),
            ("abc", Some("other"), Some("pending review changed")),
            ("abc", None, Some("Nothing to post")),
            ("abc", Some("pending"), None),
        ] {
            let github = Fake { pending: Some(json!({"id": "pending"})), threads: vec![json!({
                "path": "f.ts", "line": 2, "originalLine": 2, "subjectType": "LINE", "diffSide": "RIGHT", "isResolved": false,
                "comments": {"nodes": [{"viewerDidAuthor": true, "url": "u", "body": "[P1] 🐛 Fix this.\n\n(added by AI)", "originalCommit": {"oid": "abc"}}]},
            })], ..Fake::default() };
            let mut posting = Case::new("abc", head, &[at("f.ts", 2)]);
            (posting.post.retry, posting.post.submission) = (retry.map(String::from), Submission::Comment);
            let result = posting.post(&github);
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
        let lines: Vec<(u32, usize, &str)> = patch.iter().map(|(n, (hunk, text))| (*n, *hunk, text.as_str())).collect();
        assert_eq!(lines, [(1, 0, "a"), (2, 0, "B"), (3, 0, "C"), (4, 0, "d"), (21, 1, "x"), (22, 1, "y"), (23, 1, "y")]);
    }

    #[test]
    fn findings_are_placed_by_line_then_anchor() {
        let line = |start_line, line, note: &str| Placement { kind: Kind::Line, start_line, line, note: note.into() };
        let other = |kind, line, note: &str| Placement { kind, start_line: None, line, note: note.into() };
        for (fields, expected) in [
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
            assert_eq!(place(&finding(fields.clone()), &diff()), expected, "{fields}");
        }
    }

    #[test]
    fn comments_say_whose_they_are() {
        for (fields, expected) in [
            (json!({"category": "security", "severity": "P0", "comment": "Off by one."}), "[P0] 🔒 Off by one.\n\n(added by AI)"),
            (json!({"category": "bug", "severity": "P1", "comment": "Off by one."}), "[P1] 🐛 Off by one.\n\n(added by AI)"),
            (json!({"category": "quality", "severity": "P3", "comment": "Off by one."}), "[P3] 🧹 nit: Off by one.\n\n(added by AI)"),
            (json!({"category": "unknown", "severity": "P2", "comment": "Off by one."}), "[P2] • Off by one.\n\n(added by AI)"),
            (json!({"category": "bug", "severity": "P2", "comment": "Off by one.", "flag": "1", "pictures": []}), "Off by one."),
            (json!({"category": "bug", "severity": "P2", "comment": "Off by one.", "flag": "1", "pictures": [{"label": "Before", "file": "/b"}, {"label": "After", "file": "/a", "url": "https://a"}]}),
                "Off by one.\n\n| After |\n| --- |\n| ![After](https://a) |"),
        ] {
            assert_eq!(comment_text(&finding(fields.clone())), expected, "{fields}");
        }
    }

    #[test]
    fn local_screenshots_are_uploaded_once() {
        let github = Fake::default();
        let flag = finding(json!({"flag": "1", "pictures": [{"label": "Before", "file": "/b", "url": "https://kept"}, {"label": "After", "file": "/a"}]}));
        let mut posting = Case::new("abc", "abc", &[at("f.ts", 3), flag]);
        posting.post.picks = vec![1];
        for _ in 0..2 {
            posting.post(&github).unwrap();
        }
        assert_eq!(*github.uploads.borrow(), [("o/r".to_string(), "/a".to_string(), "after".to_string())]);
        assert_eq!(posting.review.borrow().findings.findings[1].pictures.iter().map(|picture| picture.url.as_deref()).collect::<Vec<_>>(), [Some("https://kept"), Some("https://after")]);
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
            let folded: Vec<Finding> = folded.into_iter().map(finding).collect();
            assert_eq!(review_body(tldr, &folded.iter().collect::<Vec<_>>()), expected);
        }
    }

    #[test]
    fn github_wants_something_to_say_with_everything_but_an_approval() {
        for (submission, comments, message, complete) in [
            (Submission::Approve, 0, "", true),
            (Submission::Comment, 0, "", false),
            (Submission::Comment, 0, " \n", false),
            (Submission::Comment, 0, "Please split this", true),
            (Submission::Comment, 1, "", true),
            (Submission::RequestChanges, 1, "", false),
            (Submission::RequestChanges, 0, "Please split this", true),
            (Submission::Pending, 0, "Note", false),
            (Submission::Pending, 1, "", true),
        ] {
            assert_eq!(submission.is_complete(comments, message), complete, "{submission:?} {comments} {message:?}");
        }
    }

    #[test]
    fn every_category_has_an_emoji() {
        assert_eq!(crate::check::CATEGORIES.map(|category| emoji(category) == emoji("unknown")), [false; 6]);
    }
}
