//! Gathers a PR's review packet once, deterministically, for every reviewer.
//!
//! Without a merge base there is no checkout and the diff comes from
//! `gh pr diff`. The packet is markdown: the window, PR text,
//! commits, files, Jira keys, existing review threads and the reviewable diff.
//! Lockfiles, generated files and huge diffs are listed instead of diffed. The
//! review mode follows the reviewable size, or the size since `previous`. With
//! `previous_base`, that delta replays the previous review's changes onto
//! the current merge base first, so rebasing a stack adds nothing to it.
use crate::pr::PrKey;
use crate::{git, github};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

const THREAD_BODY: usize = 200;
const LOCKFILES: [&str; 14] = [
    "package-lock.json", "pnpm-lock.yaml", "yarn.lock", "bun.lock", "bun.lockb", "npm-shrinkwrap.json", "Cargo.lock",
    "go.sum", "poetry.lock", "uv.lock", "Gemfile.lock", "composer.lock", "Podfile.lock", "mise.lock",
];
const GENERATED: [&str; 11] = [
    "gen/*", "*/gen/*", "generated/*", "*/generated/*", "*/__generated__/*", "*.gen.*", "*.generated.*", "*.min.js",
    "*.min.css", "*.map", "*.snap",
];
const LARGE_DIFF: usize = 100_000;
const SINGLE_PASS_LINES: usize = 200;

pub struct Packet {
    pub text: String,
    pub mode: &'static str,
    /// How many lines come before the diff.
    pub context_lines: usize,
    pub complete_diff: bool,
    pub jira: Vec<String>,
    pub discussed: bool,
    pub changed_instructions: String,
}

/// The parts of a saved packet the app shows.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Shown {
    pub description: String,
    pub diff: String,
}

const DESCRIPTION: &str = "## Description";
const COMMITS: &str = "## Commits";
const DIFF: &str = "## Diff";

/// Reads back what `gather` wrote. Without a packet there is nothing to show.
pub fn read(file: &Path) -> Shown {
    fs::read_to_string(file).map(|text| shown(&text)).unwrap_or_default()
}

fn shown(text: &str) -> Shown {
    let heading = |heading: &str| format!("\n{heading}\n");
    // PR descriptions have headings of their own, so the diff is the last one.
    let (context, diff) = text.rsplit_once(&heading(DIFF)).unwrap_or((text, ""));
    let diff = diff.trim_start().strip_prefix("```diff\n").unwrap_or(diff);
    let diff = diff.trim_end().strip_suffix("```").unwrap_or(diff);
    let description = context.split_once(&heading(DESCRIPTION)).map_or("", |(_, rest)| rest);
    let description = description.rsplit_once(&heading(COMMITS)).map_or(description, |(body, _)| body);
    Shown { description: description.trim().into(), diff: diff.into() }
}

/// A packet with nothing but what the app shows.
#[cfg(test)]
fn pretend(description: &str, diff: &str) -> String {
    format!("# t\n{DESCRIPTION}\n{description}\n{COMMITS}\n\n{DIFF}\n```diff\n{diff}```\n")
}

pub struct Context {
    pub pull: github::Pull,
    pub threads: Value,
}

pub fn threads(key: &PrKey) -> Result<Value, String> {
    gh_api(&format!("repos/{}/pulls/{}/comments", key.repo, key.number))
}

pub fn gather(key: &PrKey, context: &Context, window: &Window, dir: &Path) -> Result<Packet, String> {
    build(key, context, window, dir, &gh_api, &|| github::diff_bytes(key))
}

/// The commits a packet covers: the PR, and what changed since the previous review.
pub struct Window<'a> {
    /// None without a checkout.
    pub merge_base: Option<&'a str>,
    pub head: &'a str,
    pub previous: Option<&'a str>,
    pub previous_base: Option<&'a str>,
}

type Api<'a> = dyn Fn(&str) -> Result<Value, String> + 'a;

fn gh_api(endpoint: &str) -> Result<Value, String> {
    let out = github::gh(&["api", "--method", "GET", "--paginate", "--slurp", endpoint])?;
    let pages: Vec<Value> = serde_json::from_slice(&out).map_err(|e| e.to_string())?;
    Ok(match pages.first() {
        Some(Value::Array(_)) => Value::Array(pages.into_iter().flat_map(|page| page.as_array().cloned().unwrap_or_default()).collect()),
        first => first.cloned().unwrap_or_default(),
    })
}

/// A diff as text, with bytes that are not UTF-8 written as `\xNN` so the rest survives.
fn lossless(bytes: &[u8]) -> String {
    bytes.utf8_chunks().fold(String::new(), |mut text, chunk| {
        text.push_str(chunk.valid());
        chunk.invalid().iter().for_each(|byte| text.push_str(&format!("\\x{byte:02x}")));
        text
    })
}

fn file_diffs(patch: &str) -> Vec<(String, String)> {
    let mut blocks: Vec<(String, String)> = Vec::new();
    for line in patch.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            let header = line.trim_end_matches('\n');
            let path = header.rfind(" b/").map_or("", |at| &header[at + 3..]);
            blocks.push((path.to_owned(), String::new()));
        }
        if let Some((_, block)) = blocks.last_mut() {
            block.push_str(line);
        }
    }
    blocks
}

fn changed_lines(block: &str) -> usize {
    block.split_once("\n@@").map_or(0, |(_, hunks)| hunks.lines().filter(|line| line.starts_with(['+', '-'])).count())
}

fn marked_generated(cwd: &Path, head: &str, paths: &[&str]) -> Result<HashSet<String>, String> {
    if paths.is_empty() {
        return Ok(HashSet::new());
    }
    let out = git::text_with_input(cwd, &["check-attr", &format!("--source={head}"), "--stdin", "-z", "linguist-generated"], &paths.join("\0"))?;
    let fields: Vec<&str> = out.split('\0').collect();
    Ok(fields.as_chunks::<3>().0.iter().filter(|[_, _, value]| matches!(*value, "set" | "true")).map(|[path, ..]| (*path).to_owned()).collect())
}

/// Whether `text` fits `pattern`, where `*` stands for any run of characters, `/` included.
fn matches(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((literal, rest)) => text.strip_prefix(literal).is_some_and(|text| (0..=text.len()).filter(|&at| text.is_char_boundary(at)).any(|at| matches(rest, &text[at..]))),
    }
}

fn exclusion(path: &str, block: &str, generated: &HashSet<String>) -> Option<String> {
    if LOCKFILES.contains(&path.rsplit('/').next().unwrap_or(path)) {
        return Some("lockfile".to_owned());
    }
    if generated.contains(path) || GENERATED.iter().any(|pattern| matches(pattern, path)) {
        return Some("generated".to_owned());
    }
    (block.len() > LARGE_DIFF).then(|| format!("diff over {} KB", LARGE_DIFF / 1000))
}

fn numstat(cwd: &Path, start: &str, end: &str, paths: &[&str]) -> Result<Vec<(String, usize, usize)>, String> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let out = git::text(cwd, &[&["diff", "--numstat", start, end, "--"], paths].concat())?;
    // A binary file counts `-` lines.
    let count = |field: &str| field.parse().unwrap_or(0);
    Ok(out
        .lines()
        .filter_map(|line| {
            let [added, deleted, path] = line.splitn(3, '\t').collect::<Vec<_>>()[..] else { return None };
            Some((path.to_owned(), count(added), count(deleted)))
        })
        .collect())
}

fn mode(lines: usize) -> &'static str {
    if lines <= SINGLE_PASS_LINES { "single" } else { "specialists" }
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Jira keys like `ABC-12`, each once, in the order they appear.
fn jira_keys(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let run = |from: usize, fits: fn(&char) -> bool| chars[from..].iter().take_while(|c| fits(c)).count();
    let mut keys: Vec<String> = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let starts = chars[at].is_ascii_uppercase() && (at == 0 || !word(chars[at - 1]));
        let project = 1 + run(at + 1, |c| c.is_ascii_uppercase() || c.is_ascii_digit());
        let dash = at + project;
        let number = if starts && project > 1 && chars.get(dash) == Some(&'-') { run(dash + 1, char::is_ascii_digit) } else { 0 };
        let end = dash + 1 + number;
        if number > 0 && !chars.get(end).copied().is_some_and(word) {
            let key: String = chars[at..end].iter().collect();
            if !keys.contains(&key) {
                keys.push(key);
            }
            at = end;
        } else {
            at += 1;
        }
    }
    keys
}

fn instruction_file(path: &str) -> bool {
    [".agents/", ".claude/", ".codex/"].iter().any(|dir| path.starts_with(dir))
        || ["AGENTS.md", "CLAUDE.md"].iter().any(|name| path == *name || path.ends_with(&format!("/{name}")))
}

fn instruction_changes(files: &[&str]) -> String {
    files.iter().copied().filter(|file| instruction_file(file)).collect::<Vec<_>>().join(", ")
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn thread_line(thread: &Value) -> String {
    let body = text(&thread["body"]).split_whitespace().collect::<Vec<_>>().join(" ");
    let body = if body.chars().count() > THREAD_BODY { format!("{}…", body.chars().take(THREAD_BODY).collect::<String>()) } else { body };
    let line = [&thread["line"], &thread["original_line"]].into_iter().find_map(Value::as_u64).map_or("?".to_owned(), |line| line.to_string());
    format!("- {}:{line} {}: {body}", text(&thread["path"]), text(&thread["user"]["login"]))
}

fn build(key: &PrKey, context: &Context, window: &Window, cwd: &Path, gh: &Api, diff: &dyn Fn() -> Result<Vec<u8>, String>) -> Result<Packet, String> {
    let PrKey { repo, number: pr } = key;
    let Context { pull, threads } = context;
    let head = window.head;
    let (range, commits, files, names, patch): (String, Vec<String>, Vec<String>, Vec<String>, String) = match window.merge_base {
        Some(base) => std::thread::scope(|scope| {
            let log = scope.spawn(|| git::text(cwd, &["log", "--format=%h %s", &format!("{base}..{head}")]));
            let stat = scope.spawn(|| git::text(cwd, &["diff", "--stat=120", base, head]));
            let names = scope.spawn(|| git::text(cwd, &["diff", "--name-only", base, head]));
            let patch = git::bytes(cwd, &["diff", base, head])?;
            Ok::<_, String>((
                format!("git diff {base} {head}"),
                log.join().unwrap()?.lines().map(str::to_owned).collect(),
                stat.join().unwrap()?.trim_end().lines().map(str::to_owned).collect(),
                names.join().unwrap()?.lines().map(str::to_owned).collect(),
                lossless(&patch),
            ))
        })?,
        None => {
            let commits = gh(&format!("repos/{repo}/pulls/{pr}/commits"))?;
            let changed = gh(&format!("repos/{repo}/pulls/{pr}/files"))?;
            let changed = changed.as_array().map(Vec::as_slice).unwrap_or_default();
            let commit = |c: &Value| format!("{} {}", text(&c["sha"]).get(..7).unwrap_or_default(), text(&c["commit"]["message"]).lines().next().unwrap_or_default());
            (
                format!("gh pr diff {pr} (no checkout)"),
                commits.as_array().map(Vec::as_slice).unwrap_or_default().iter().map(commit).collect(),
                changed.iter().map(|f| format!(" {} | {} +{} -{}", text(&f["filename"]), text(&f["status"]), f["additions"], f["deletions"])).collect(),
                changed.iter().map(|f| text(&f["filename"]).to_owned()).collect(),
                lossless(&diff()?),
            )
        }
    };
    let body = pull.body.as_str();
    let keys = jira_keys(&[pull.title.as_str(), pull.branch.as_str(), body].into_iter().chain(commits.iter().map(String::as_str)).collect::<Vec<_>>().join(" "));
    let flagged = instruction_changes(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let blocks = file_diffs(&patch);
    let paths: Vec<&str> = blocks.iter().map(|(path, _)| path.as_str()).collect();
    let generated = if window.merge_base.is_some() { marked_generated(cwd, head, &paths)? } else { HashSet::new() };
    let excluded: Vec<(&str, &str, String)> = blocks.iter().filter_map(|(path, block)| Some((path.as_str(), block.as_str(), exclusion(path, block, &generated)?))).collect();
    let reviewable: Vec<(&str, &str)> = blocks.iter().map(|(path, block)| (path.as_str(), block.as_str())).filter(|(path, _)| !excluded.iter().any(|(gone, ..)| gone == path)).collect();
    let mut size: usize = reviewable.iter().map(|(_, block)| changed_lines(block)).sum();
    let mut lines = vec![
        format!("# {} {}", key.id(), pull.title),
        format!("author: {}  branch: {} -> {}", pull.author.login, pull.branch, pull.base),
        format!("window: {range}"),
        format!("head: {head}"),
        format!("Jira: {}", if keys.is_empty() { "none".to_owned() } else { keys.join(", ") }),
        format!("reviewable: {} files, {size} changed lines", reviewable.len()),
    ];
    let mut since = Vec::new();
    if let (Some(previous), Some(base)) = (window.previous, window.merge_base) {
        let start = match window.previous_base {
            Some(previous_base) => git::merged_tree(cwd, previous_base, base, previous)?,
            None => previous.to_owned(),
        };
        let delta: Vec<_> = numstat(cwd, &start, head, &reviewable.iter().map(|(path, _)| *path).collect::<Vec<_>>())?.into_iter().filter(|(_, added, deleted)| added + deleted > 0).collect();
        size = delta.iter().map(|(_, added, deleted)| added + deleted).sum();
        lines.push(format!("previous: {previous} ({} reviewable files, {size} changed lines since)", delta.len()));
        since.extend(["".to_owned(), "## Since previous review".to_owned()]);
        if let Some(previous_base) = window.previous_base {
            since.push(format!("The previous review's changes ({previous_base}..{previous}) replayed onto the current merge base, so base and lower stack layers are not part of the delta."));
        }
        since.push(format!("`git diff {start} {head} -- <path>`"));
        since.extend(delta.iter().map(|(path, added, deleted)| format!("- {path} +{added} -{deleted}")));
    }
    let mode = mode(size);
    lines.push(format!("mode: {mode}"));
    if !flagged.is_empty() {
        lines.push(format!("review instructions changed: {flagged}"));
    }
    lines.extend(["".to_owned(), DESCRIPTION.to_owned(), if body.is_empty() { "(empty)".to_owned() } else { body.to_owned() }, String::new(), COMMITS.to_owned()]);
    lines.extend(commits);
    lines.extend([String::new(), "## Files".to_owned()]);
    lines.extend(files);
    if !excluded.is_empty() {
        lines.extend([
            String::new(),
            "## Excluded from the diff".to_owned(),
            "Not reviewed line by line; generated files are reviewed through their sources. Read one directly when a finding depends on it.".to_owned(),
        ]);
        lines.extend(excluded.iter().map(|(path, block, reason)| format!("- {path} ({reason}, {} changed lines)", changed_lines(block))));
    }
    let threads = threads.as_array().map(Vec::as_slice).unwrap_or_default();
    lines.extend([String::new(), "## Existing review threads".to_owned()]);
    if threads.is_empty() {
        lines.push("none".to_owned());
    }
    lines.extend(threads.iter().map(thread_line));
    lines.extend(since);
    let diff: String = reviewable.iter().map(|(_, block)| *block).collect();
    lines.push(String::new());
    let context_lines = lines.iter().map(|line| line.split('\n').count()).sum();
    lines.extend([DIFF.to_owned(), "```diff".to_owned(), diff.trim_end().to_owned(), "```".to_owned(), String::new()]);
    let complete_diff = window.merge_base.is_some() && excluded.is_empty();
    Ok(Packet { text: lines.join("\n"), mode, context_lines, complete_diff, jira: keys, discussed: !threads.is_empty(), changed_instructions: flagged })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::tests::Repo;
    use serde_json::json;

    fn context() -> Context {
        Context {
            pull: serde_json::from_value(json!({"title": "Fix ABC-12 login", "body": "Closes DEF-7.\n\nDetails.", "author": {"login": "ann"}, "headRefName": "feature/ABC-12-login", "baseRefName": "main", "headRefOid": "abc", "baseRefOid": "def"})).unwrap(),
            threads: json!([{"path": "a.txt", "line": 2, "user": {"login": "bob"}, "body": "Why second?"}, {"path": "a.txt", "line": null, "original_line": 1, "user": {"login": "cy"}, "body": "x".repeat(300)}]),
        }
    }

    fn no_diff() -> Result<Vec<u8>, String> {
        Err("no diff without a checkout".to_owned())
    }

    /// A repository whose second commit changes `a.txt` and adds `CLAUDE.md`.
    struct World {
        repo: Repo,
        base: String,
        head: String,
    }

    impl World {
        fn new() -> World {
            let repo = Repo::new();
            let base = repo.commit(&[("a.txt", b"first\nsecond\n")], "base");
            let head = repo.commit(&[("a.txt", b"first\nchanged\n"), ("CLAUDE.md", b"obey\n")], "GHI-3 change second line");
            World { repo, base, head }
        }

        fn commit(&self, files: &[(&str, &[u8])], message: &str) -> String {
            self.repo.commit(files, message)
        }

        fn packet(&self, base: &str, head: &str, previous: Option<&str>, previous_base: Option<&str>) -> String {
            let window = Window { merge_base: Some(base), head, previous, previous_base };
            build(&PrKey::new("o/r", 7), &context(), &window, self.repo.dir(), &|_| unreachable!(), &no_diff).unwrap().text
        }
    }

    fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
        text.split_once(start).unwrap().1.split_once(end).unwrap().0
    }

    #[test]
    fn a_packet_from_a_checkout_names_window_files_threads_and_tickets() {
        let world = World::new();
        let text = world.packet(&world.base, &world.head, None, None);
        for expected in [
            "# o/r#7 Fix ABC-12 login\n",
            "author: ann  branch: feature/ABC-12-login -> main\n",
            &format!("window: git diff {} {}\n", world.base, world.head),
            "GHI-3 change second line",
            "Jira: ABC-12, DEF-7, GHI-3\n",
            "- a.txt:2 bob: Why second?\n",
            &format!("- a.txt:1 cy: {}…\n", "x".repeat(200)),
            "review instructions changed: CLAUDE.md\n",
            "-second\n+changed",
        ] {
            assert!(text.contains(expected), "{expected:?} in\n{text}");
        }
    }

    #[test]
    fn a_packet_without_a_checkout_comes_from_github() {
        let gh = |endpoint: &str| -> Result<Value, String> {
            Ok(match endpoint.rsplit('/').next() {
                Some("files") => json!([{"filename": "a.txt", "status": "modified", "additions": 1, "deletions": 1}]),
                Some("commits") => json!([{"sha": "0123456789", "commit": {"message": "GHI-3 change second line\n\nbody"}}]),
                _ => unreachable!(),
            })
        };
        let diff = || Ok(b"diff --git a/a.txt b/a.txt\n-second\n+changed\n".to_vec());
        let window = Window { merge_base: None, head: "0123456789", previous: None, previous_base: None };
        let text = build(&PrKey::new("o/r", 7), &Context { threads: json!([]), ..context() }, &window, Path::new("."), &gh, &diff).unwrap().text;
        for expected in ["window: gh pr diff 7 (no checkout)\n", "\n0123456 GHI-3 change second line\n", " a.txt | modified +1 -1\n", "Jira: ABC-12, DEF-7, GHI-3\n", "+changed\n", "## Existing review threads\nnone\n"] {
            assert!(text.contains(expected), "{expected:?} in\n{text}");
        }
    }

    #[test]
    fn the_app_reads_back_what_a_packet_holds() {
        let world = World::new();
        let real = shown(&world.packet(&world.base, &world.head, None, None));
        assert_eq!(real.description, "Closes DEF-7.\n\nDetails.");
        assert!(real.diff.starts_with("diff --git ") && real.diff.contains("-second\n+changed"), "{}", real.diff);
        for (text, description, diff) in [
            (pretend("Hi\n\n## Summary\nmore", "diff --git a/a b/a\n"), "Hi\n\n## Summary\nmore", "diff --git a/a b/a\n"),
            (pretend("Hi\n## Diff\nfake", "real\n"), "Hi\n## Diff\nfake", "real\n"),
            ("nothing".into(), "", ""),
        ] {
            assert_eq!(shown(&text), Shown { description: description.into(), diff: diff.into() });
        }
    }

    #[test]
    fn instruction_files_are_named() {
        for (files, flagged) in [
            (&["src/x.ts"][..], ""),
            (&[".agents/skills/local-review/SKILL.md", "src/x.ts"], ".agents/skills/local-review/SKILL.md"),
            (&["AGENTS.md", ".claude/settings.json", "docs/CLAUDE.md", "NOTAGENTS.md"], "AGENTS.md, .claude/settings.json, docs/CLAUDE.md"),
        ] {
            assert_eq!(instruction_changes(files), flagged, "{files:?}");
        }
    }

    #[test]
    fn jira_keys_are_found_once_each() {
        for (text, keys) in [
            ("Fix ABC-12 and ABC-12 again, see DEF-7", &["ABC-12", "DEF-7"][..]),
            ("no tickets here, SHA-256 is not one", &["SHA-256"]),
            ("lowercase abc-1, glued xABC-1, ABC-1x, A-1", &[]),
            ("feature/ABC-12-login (GHI-3)", &["ABC-12", "GHI-3"]),
        ] {
            assert_eq!(jira_keys(text), keys, "{text}");
        }
    }

    #[test]
    fn a_diff_keeps_bytes_that_are_not_utf8() {
        let world = World::new();
        let head = world.commit(&[("legacy.txt", b"caf\xe9 and \xe2\x80\x99\n")], "change");
        assert!(world.packet(&world.head, &head, None, None).contains("+caf\\xe9 and ’\n"));
    }

    #[test]
    fn generated_files_lockfiles_and_huge_diffs_are_listed_instead_of_diffed() {
        for (path, reason) in [
            ("src/app.ts", None),
            ("packages/hub/src/gen/schemas/a.json", Some("generated")),
            ("gen/client.ts", Some("generated")),
            ("src/routeTree.gen.ts", Some("generated")),
            ("src/__generated__/types.ts", Some("generated")),
            ("src/__snapshots__/a.test.ts.snap", Some("generated")),
            ("marked/output.ts", Some("generated")),
            ("pnpm-lock.yaml", Some("lockfile")),
            ("sub/package-lock.json", Some("lockfile")),
            ("go.sum", Some("lockfile")),
            ("src/huge.ts", Some("diff over 100 KB")),
        ] {
            let world = World::new();
            let base = world.commit(&[(".gitattributes", b"marked/** linguist-generated\n")], "attributes");
            let content = "x = 1;\n".repeat(if path.contains("huge") { 20_000 } else { 1 });
            let head = world.commit(&[(path, content.as_bytes())], "change");
            if path == "marked/output.ts" {
                world.commit(&[(".gitattributes", b"marked/** -linguist-generated\n")], "different local attributes");
            }
            let text = world.packet(&base, &head, None, None);
            let diff = text.split_once("## Diff").unwrap().1;
            assert_eq!(diff.contains(&format!("diff --git a/{path}")), reason.is_none(), "{path}");
            assert_eq!(text.contains(&format!("- {path} ({}", reason.unwrap_or("-"))), reason.is_some(), "{path}");
            assert!(text.contains(&format!("reviewable: {} files", if reason.is_some() { 0 } else { 1 })), "{path}");
        }
    }

    #[test]
    fn the_mode_follows_the_reviewable_size() {
        for (lines, mode) in [(1, "single"), (200, "single"), (201, "specialists")] {
            let world = World::new();
            let head = world.commit(&[("src/app.ts", "x\n".repeat(lines).as_bytes()), ("pnpm-lock.yaml", "y\n".repeat(1000).as_bytes())], "change");
            let text = world.packet(&world.head, &head, None, None);
            assert!(text.contains(&format!("reviewable: 1 files, {lines} changed lines")), "{lines}");
            assert!(text.contains(&format!("\nmode: {mode}\n")), "{lines}");
        }
    }

    #[test]
    fn a_rereview_scopes_mode_and_delta_to_changes_since_the_previous_review() {
        for (lines, mode) in [(5, "single"), (300, "specialists")] {
            let world = World::new();
            let previous = world.commit(&[("src/app.ts", "x\n".repeat(500).as_bytes())], "previous");
            let head = world.commit(&[("src/new.ts", "y\n".repeat(lines).as_bytes()), ("pnpm-lock.yaml", "z\n".repeat(1000).as_bytes())], "change");
            let text = world.packet(&world.base, &head, Some(&previous), None);
            assert!(text.contains(&format!("previous: {previous} (1 reviewable files, {lines} changed lines since)")), "{text}");
            let since = between(&text, "## Since previous review", "## Diff");
            assert!(since.contains(&format!("git diff {previous} {head} --")) && since.contains("- src/new.ts +"), "{since}");
            assert!(!since.contains("src/app.ts") && !since.contains("pnpm-lock.yaml"), "{since}");
            assert!(text.contains(&format!("\nmode: {mode}\n")), "{lines}");
        }
    }

    #[test]
    fn a_rereview_after_a_stack_rebase_ignores_changes_from_the_lower_layer() {
        for (rebase_aware, mode) in [(true, "single"), (false, "specialists")] {
            let world = World::new();
            let original: Vec<String> = (0..1000).map(|i| format!("a{i}")).collect();
            let lower: Vec<String> = original.iter().enumerate().map(|(i, line)| if i < 300 { format!("lower{i}") } else { line.clone() }).collect();
            let mine = |lines: &[String]| lines.iter().enumerate().map(|(i, line)| if i >= 900 { format!("pr{i}\n") } else { format!("{line}\n") }).collect::<String>();
            let old_base = world.commit(&[("src/app.ts", (original.join("\n") + "\n").as_bytes())], "old base");
            let previous = world.commit(&[("src/app.ts", mine(&original).as_bytes())], "previous");
            world.repo.git(&["checkout", "-q", &old_base]);
            let base = world.commit(&[("src/app.ts", (lower.join("\n") + "\n").as_bytes())], "lower layer moved");
            world.commit(&[("src/app.ts", mine(&lower).as_bytes())], "rebased onto the lower layer");
            let head = world.commit(&[("src/new.ts", "y\n".repeat(5).as_bytes())], "change");
            let text = world.packet(&base, &head, Some(&previous), rebase_aware.then_some(old_base.as_str()));
            let since = between(&text, "## Since previous review", "## Diff");
            assert!(since.contains("- src/new.ts +5 -0"), "{since}");
            assert_eq!(since.contains("src/app.ts"), !rebase_aware, "{since}");
            assert!(text.contains(&format!("\nmode: {mode}\n")), "{rebase_aware}");
        }
    }
}
