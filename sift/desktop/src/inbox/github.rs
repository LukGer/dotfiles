//! What the inbox reads from GitHub, through the `gh` CLI.
use std::collections::{HashMap, HashSet};
use std::process::{Command, Stdio};
use std::thread;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::Value;

use super::rows::{Notification, key};
use super::{Actor, Check, Comment, Pr, Review, ReviewRequest, Thread};

/// Runs `gh` with its arguments and returns its standard output.
pub type Gh<'a> = dyn Fn(&[&str]) -> Result<Vec<u8>, String> + Send + Sync + 'a;

/// The real `gh`.
pub fn run_gh(args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("gh").args(args).stdin(Stdio::null()).output().map_err(|e| format!("gh: {e}"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(format!("gh {}: {}", args[0], String::from_utf8_lossy(&output.stderr).trim()))
}

/// Everything the inbox reads from GitHub in one refresh.
#[derive(Debug, Default)]
pub struct Snapshot {
    pub viewer: String,
    pub prs: Vec<Pr>,
    pub requested: HashSet<String>,
    pub threads: HashMap<String, Notification>,
}

const REQUESTED: &str = "is:pr is:open archived:false review-requested:@me";
const INVOLVED: &str = "is:pr is:open archived:false involves:@me";

/// How far back read state is looked up; older PRs fall back to what Sift remembers locally.
fn notification_window() -> Duration {
    Duration::days(60)
}

/// Reads the open PRs that involve you or ask for your review, and your recent notification
/// threads, all at once.
pub fn fetch(gh: &Gh<'_>) -> Result<Snapshot, String> {
    let (requested, involved, threads) = thread::scope(|scope| {
        let requested = scope.spawn(|| search_all(gh, REQUESTED));
        let involved = scope.spawn(|| search_all(gh, INVOLVED));
        let since = (Utc::now() - notification_window()).to_rfc3339_opts(SecondsFormat::Secs, true);
        let threads = gh(&["api", "--paginate", &format!("notifications?all=true&per_page=50&since={since}")]).and_then(|out| decode_notifications(&out));
        let joined = |handle: thread::ScopedJoinHandle<'_, Result<SearchPage, String>>| handle.join().unwrap_or_else(|_| Err("the PR search panicked".into()));
        (joined(requested), joined(involved), threads)
    });
    let errors: Vec<String> = [requested.as_ref().err(), involved.as_ref().err(), threads.as_ref().err()].into_iter().flatten().cloned().collect();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let (requested, involved, threads) = (requested?, involved?, threads?);
    let mut snapshot = Snapshot { viewer: requested.viewer, requested: requested.prs.iter().map(key).collect(), threads, ..Snapshot::default() };
    let mut seen = HashSet::new();
    for pr in requested.prs.into_iter().chain(involved.prs) {
        if seen.insert(key(&pr)) {
            snapshot.prs.push(pr);
        }
    }
    Ok(snapshot)
}

/// The ETag of your notifications, which changes whenever any of them does. Asking with the known
/// tag costs no rate limit while nothing changed; GitHub ignores If-Modified-Since here.
pub fn notifications_tag(gh: &Gh<'_>, known: &str) -> Result<String, String> {
    let if_none_match = format!("If-None-Match: {known}");
    let mut args = vec!["api", "-i"];
    if !known.is_empty() {
        args.extend(["-H", &if_none_match]);
    }
    args.push("notifications?all=true&per_page=1");
    let out = match gh(&args) {
        Err(error) if error.ends_with("HTTP 304") => return Ok(known.into()),
        result => result?,
    };
    String::from_utf8_lossy(&out).lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("etag"))
        .map(|(_, value)| value.trim().to_owned())
        .ok_or_else(|| "notifications came back without an ETag".into())
}

/// Marks a notification thread read on GitHub.
pub fn read_on_github(gh: &Gh<'_>, thread_id: &str) -> Result<(), String> {
    gh(&["api", "-X", "PATCH", &format!("notifications/threads/{thread_id}")]).map(drop)
}

#[derive(Debug, Default)]
struct SearchPage {
    viewer: String,
    prs: Vec<Pr>,
    cursor: String,
    done: bool,
}

/// Follows a PR search through all its pages.
fn search_all(gh: &Gh<'_>, search: &str) -> Result<SearchPage, String> {
    let (query, q) = (format!("query={PR_QUERY}"), format!("q={search}"));
    let mut all = SearchPage::default();
    loop {
        let after = format!("after={}", all.cursor);
        let mut args = vec!["api", "graphql", "-f", &query, "-f", &q];
        if !all.cursor.is_empty() {
            args.extend(["-f", &after]);
        }
        let page = decode_search(&gh(&args)?)?;
        (all.viewer, all.cursor) = (page.viewer, page.cursor);
        all.prs.extend(page.prs);
        if page.done {
            return Ok(all);
        }
    }
}

const PR_QUERY: &str = r"query($q: String!, $after: String) {
  viewer { login }
  search(query: $q, type: ISSUE, first: 25, after: $after) {
    pageInfo { hasNextPage endCursor }
    nodes { ... on PullRequest {
      number title url body headRefName isDraft createdAt
      repository { nameWithOwner }
      author { login __typename }
      mergeable mergeStateStatus reviewDecision
      reviews(last: 30) { nodes { author { login __typename } state submittedAt url body } }
      comments(last: 30) { nodes { author { login __typename } createdAt url body } }
      reviewThreads(last: 30) { nodes { isResolved comments(last: 5) { nodes { author { login __typename } createdAt url body } } } }
      timelineItems(last: 5, itemTypes: [REVIEW_REQUESTED_EVENT]) { nodes { ... on ReviewRequestedEvent {
        createdAt requestedReviewer { __typename ... on User { login } ... on Team { slug } }
      } } }
      commits(last: 1) { nodes { commit { oid committedDate statusCheckRollup { state contexts(first: 40) { nodes {
        __typename
        ... on CheckRun { conclusion completedAt }
        ... on StatusContext { state createdAt }
      } } } } } }
    } }
  }
}";

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}

fn time(value: &Value, name: &str) -> Option<DateTime<Utc>> {
    value[name].as_str().and_then(|at| DateTime::parse_from_rfc3339(at).ok()).map(|at| at.with_timezone(&Utc))
}

fn nodes<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value[name]["nodes"].as_array().map_or(&[], Vec::as_slice)
}

/// Authors of deleted accounts come back as null.
fn actor(value: &Value) -> Actor {
    Actor { login: text(&value["author"], "login"), kind: text(&value["author"], "__typename") }
}

fn comment(value: &Value) -> Comment {
    Comment { author: actor(value), created_at: time(value, "createdAt"), url: text(value, "url"), body: text(value, "body") }
}

fn decode_search(data: &[u8]) -> Result<SearchPage, String> {
    let body: Value = serde_json::from_slice(data).map_err(|e| format!("reading the PR search: {e}"))?;
    if let Some(error) = body["errors"].get(0) {
        return Err(format!("PR search: {}", text(error, "message")));
    }
    let search = &body["data"]["search"];
    Ok(SearchPage {
        viewer: text(&body["data"]["viewer"], "login"),
        cursor: text(&search["pageInfo"], "endCursor"),
        done: !search["pageInfo"]["hasNextPage"].as_bool().unwrap_or_default(),
        prs: search["nodes"].as_array().map_or(&[][..], Vec::as_slice).iter().filter(|node| node["number"].as_u64().is_some()).map(pr).collect(),
    })
}

const FAILED: [&str; 5] = ["FAILURE", "TIMED_OUT", "STARTUP_FAILURE", "ACTION_REQUIRED", "ERROR"];

fn pr(node: &Value) -> Pr {
    let mut pr = Pr {
        repo: text(&node["repository"], "nameWithOwner"),
        number: node["number"].as_u64().unwrap_or_default(),
        title: crate::words::title(&text(node, "title")),
        url: text(node, "url"),
        body: text(node, "body"),
        branch: text(node, "headRefName"),
        author: actor(node),
        is_draft: node["isDraft"].as_bool().unwrap_or_default(),
        created_at: time(node, "createdAt"),
        mergeable: text(node, "mergeable"),
        merge_state: text(node, "mergeStateStatus"),
        review_decision: text(node, "reviewDecision"),
        reviews: nodes(node, "reviews").iter().map(|review| Review {
            author: actor(review), state: text(review, "state"), submitted_at: time(review, "submittedAt"), url: text(review, "url"), body: text(review, "body"),
        }).collect(),
        comments: nodes(node, "comments").iter().map(comment).collect(),
        threads: nodes(node, "reviewThreads").iter().map(|thread| Thread {
            is_resolved: thread["isResolved"].as_bool().unwrap_or_default(),
            comments: nodes(thread, "comments").iter().map(comment).collect(),
        }).collect(),
        review_requests: nodes(node, "timelineItems").iter().filter_map(|event| {
            let reviewer = &event["requestedReviewer"];
            let name = match text(reviewer, "__typename").as_str() {
                _ if reviewer.is_null() => return None,
                "Team" => format!("team:{}", text(reviewer, "slug")),
                _ => text(reviewer, "login"),
            };
            Some(ReviewRequest { reviewer: name, at: time(event, "createdAt") })
        }).collect(),
        ..Pr::default()
    };
    let Some(head) = nodes(node, "commits").first().map(|commit| &commit["commit"]) else { return pr };
    pr.head_sha = text(head, "oid");
    pr.head_committed_at = time(head, "committedDate");
    let rollup = &head["statusCheckRollup"];
    if !rollup.is_null() {
        pr.checks_failed = matches!(rollup["state"].as_str(), Some("FAILURE" | "ERROR"));
        pr.checks = nodes(rollup, "contexts").iter().map(|check| Check {
            failed: [text(check, "conclusion"), text(check, "state")].iter().any(|status| FAILED.contains(&status.as_str())),
            at: time(check, "completedAt").or_else(|| time(check, "createdAt")),
        }).collect();
    }
    pr
}

/// Reads `gh api --paginate notifications`, one JSON array per page, into the threads of pull
/// requests keyed by `key`.
fn decode_notifications(data: &[u8]) -> Result<HashMap<String, Notification>, String> {
    let mut threads = HashMap::new();
    for page in serde_json::Deserializer::from_slice(data).into_iter::<Vec<Value>>() {
        for thread in page.map_err(|e| format!("reading notifications: {e}"))? {
            let subject = &thread["subject"];
            let Some((_, number)) = subject["url"].as_str().and_then(|url| url.rsplit_once("/pulls/")) else { continue };
            let digits: String = number.chars().take_while(char::is_ascii_digit).collect();
            let (Ok(number), "PullRequest") = (digits.parse::<u64>(), subject["type"].as_str().unwrap_or_default()) else { continue };
            let pr = Pr { repo: text(&thread["repository"], "full_name"), number, ..Pr::default() };
            threads.insert(key(&pr), Notification { thread_id: text(&thread, "id"), reason: text(&thread, "reason"), last_read_at: time(&thread, "last_read_at") });
        }
    }
    Ok(threads)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use chrono::TimeZone;

    use super::*;

    const PR_NODE: &str = r#"{
      "number": 7, "title": "Add a thing", "url": "https://github.com/o/r/pull/7", "body": "Why.",
      "headRefName": "feat/thing", "isDraft": false, "createdAt": "2026-12-01T00:00:00Z",
      "repository": {"nameWithOwner": "o/r"}, "author": {"login": "ada", "__typename": "User"},
      "mergeable": "MERGEABLE", "mergeStateStatus": "BLOCKED", "reviewDecision": null,
      "reviews": {"nodes": [{"author": {"login": "coderabbitai", "__typename": "Bot"}, "state": "COMMENTED", "submittedAt": "2026-12-01T02:00:00Z", "url": "r", "body": "Looks off."}]},
      "comments": {"nodes": [{"author": {"login": "bob", "__typename": "User"}, "createdAt": "2026-12-01T02:30:00Z", "url": "c", "body": "@me ?"}]},
      "reviewThreads": {"nodes": [{"isResolved": false, "comments": {"nodes": [{"author": null, "createdAt": "2026-12-01T03:00:00Z", "url": "u", "body": "Why?"}]}}]},
      "timelineItems": {"nodes": [
        {"createdAt": "2026-12-01T01:00:00Z", "requestedReviewer": {"__typename": "User", "login": "me"}},
        {"createdAt": "2026-12-01T01:30:00Z", "requestedReviewer": {"__typename": "Team", "slug": "web"}},
        {"createdAt": "2026-12-01T01:45:00Z", "requestedReviewer": null}
      ]},
      "commits": {"nodes": [{"commit": {"oid": "abc", "committedDate": "2026-12-01T04:00:00Z", "statusCheckRollup": {"state": "FAILURE", "contexts": {"nodes": [
        {"__typename": "CheckRun", "conclusion": "FAILURE", "completedAt": "2026-12-01T05:00:00Z"},
        {"__typename": "CheckRun", "conclusion": "CANCELLED", "completedAt": "2026-12-01T06:00:00Z"},
        {"__typename": "CheckRun", "conclusion": null, "completedAt": null},
        {"__typename": "StatusContext", "state": "ERROR", "createdAt": "2026-12-01T07:00:00Z"}
      ]}}}}]}
    }"#;

    fn hour(hour: u32, minute: u32) -> Option<DateTime<Utc>> {
        Some(Utc.with_ymd_and_hms(2026, 12, 1, hour, minute, 0).unwrap())
    }

    fn actor(login: &str, kind: &str) -> Actor {
        Actor { login: login.into(), kind: kind.into() }
    }

    #[test]
    fn a_search_page_reads_into_prs() {
        let page = format!(r#"{{"data": {{"viewer": {{"login": "me"}}, "search": {{"pageInfo": {{"hasNextPage": false, "endCursor": "x"}}, "nodes": [{PR_NODE}, {{}}]}}}}}}"#);
        let got = decode_search(page.as_bytes()).unwrap();
        let check = |failed, at| Check { failed, at };
        let want = Pr {
            repo: "o/r".into(), number: 7, title: "Add a thing".into(), url: "https://github.com/o/r/pull/7".into(), body: "Why.".into(),
            branch: "feat/thing".into(), author: actor("ada", "User"), created_at: hour(0, 0), mergeable: "MERGEABLE".into(),
            merge_state: "BLOCKED".into(), head_sha: "abc".into(), head_committed_at: hour(4, 0), checks_failed: true,
            checks: vec![check(true, hour(5, 0)), check(false, hour(6, 0)), check(false, None), check(true, hour(7, 0))],
            reviews: vec![Review { author: actor("coderabbitai", "Bot"), state: "COMMENTED".into(), submitted_at: hour(2, 0), url: "r".into(), body: "Looks off.".into() }],
            comments: vec![Comment { author: actor("bob", "User"), created_at: hour(2, 30), url: "c".into(), body: "@me ?".into() }],
            threads: vec![Thread { is_resolved: false, comments: vec![Comment { author: Actor::default(), created_at: hour(3, 0), url: "u".into(), body: "Why?".into() }] }],
            review_requests: vec![ReviewRequest { reviewer: "me".into(), at: hour(1, 0) }, ReviewRequest { reviewer: "team:web".into(), at: hour(1, 30) }],
            ..Pr::default()
        };
        assert_eq!((got.viewer.as_str(), got.done, got.prs), ("me", true, vec![want]));
    }

    #[test]
    fn a_failed_search_says_why() {
        assert_eq!(decode_search(br#"{"errors": [{"message": "rate limited"}]}"#).unwrap_err(), "PR search: rate limited");
    }

    #[test]
    fn notifications_of_pull_requests_read_across_pages() {
        let body = br#"[
          {"id": "11", "reason": "mention", "last_read_at": null,
           "subject": {"type": "PullRequest", "url": "https://api.github.com/repos/o/r/pulls/7"}, "repository": {"full_name": "o/r"}},
          {"id": "12", "reason": "subscribed", "last_read_at": "2026-12-01T01:00:00Z",
           "subject": {"type": "Issue", "url": "https://api.github.com/repos/o/r/issues/8"}, "repository": {"full_name": "o/r"}}
        ][
          {"id": "13", "reason": "author", "last_read_at": "2026-12-01T01:00:00Z",
           "subject": {"type": "PullRequest", "url": "https://api.github.com/repos/o/s/pulls/9"}, "repository": {"full_name": "o/s"}}
        ]"#;
        let notification = |id: &str, reason: &str, last_read_at| Notification { thread_id: id.into(), reason: reason.into(), last_read_at };
        assert_eq!(decode_notifications(body).unwrap(), HashMap::from([
            ("o/r#7".to_string(), notification("11", "mention", None)),
            ("o/s#9".to_string(), notification("13", "author", hour(1, 0))),
        ]));
    }

    #[test]
    fn fetch_pages_both_searches_and_marks_what_asks_for_review() {
        let page = |next: bool, numbers: &[u64]| {
            let nodes: Vec<String> = numbers.iter().map(|n| PR_NODE.replacen(r#""number": 7"#, &format!(r#""number": {n}"#), 1)).collect();
            format!(r#"{{"data": {{"viewer": {{"login": "me"}}, "search": {{"pageInfo": {{"hasNextPage": {next}, "endCursor": "c{}"}}, "nodes": [{}]}}}}}}"#,
                numbers[numbers.len() - 1], nodes.join(","))
        };
        let calls = Mutex::new(Vec::new());
        let gh = |args: &[&str]| -> Result<Vec<u8>, String> {
            let call = args.join(" ");
            calls.lock().unwrap().push(call.clone());
            Ok(match () {
                _ if call.contains("notifications") => "[]".into(),
                _ if call.contains("review-requested:@me") && call.contains("after=c2") => page(false, &[3]),
                _ if call.contains("review-requested:@me") => page(true, &[1, 2]),
                _ if call.contains("involves:@me") => page(false, &[2, 4]),
                _ => return Err(format!("unexpected {call}")),
            }.into_bytes())
        };
        let got = fetch(&gh).unwrap();
        let mut numbers: Vec<u64> = got.prs.iter().map(|pr| pr.number).collect();
        numbers.sort();
        let mut requested: Vec<&str> = got.requested.iter().map(String::as_str).collect();
        requested.sort();
        assert_eq!((numbers, got.viewer.as_str(), requested), (vec![1, 2, 3, 4], "me", vec!["o/r#1", "o/r#2", "o/r#3"]), "{:?}", calls.lock().unwrap());
    }

    #[test]
    fn the_notifications_tag_costs_nothing_while_unchanged() {
        let fresh = "HTTP/2.0 200 OK\r\nEtag: W/\"new\"\r\nX-Poll-Interval: 60\r\n\r\n[]";
        let asked = |known: &str| if known.is_empty() { "api -i notifications?all=true&per_page=1".to_string() } else { format!("api -i -H If-None-Match: {known} notifications?all=true&per_page=1") };
        for (name, known, answer, want) in [
            ("first ask", "", Ok(fresh), Ok("W/\"new\"")),
            ("changed", "W/\"old\"", Ok(fresh), Ok("W/\"new\"")),
            ("unchanged", "W/\"old\"", Err("gh api: gh: HTTP 304"), Ok("W/\"old\"")),
            ("offline", "W/\"old\"", Err("gh api: offline"), Err("gh api: offline")),
        ] {
            let args = Mutex::new(String::new());
            let gh = |a: &[&str]| -> Result<Vec<u8>, String> {
                *args.lock().unwrap() = a.join(" ");
                answer.map(|out| out.as_bytes().to_vec()).map_err(String::from)
            };
            let got = notifications_tag(&gh, known);
            assert_eq!((args.into_inner().unwrap(), got), (asked(known), want.map(String::from).map_err(String::from)), "{name}");
        }
    }
}
