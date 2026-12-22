//! Runs an agent review of a PR and saves it in the store.
//!
//! Usage: sift review <owner/repo> <pr> opencode [provider/model#variant] [--instructions <text>]
//!
//! Sift runs it. It checks the PR head out into a throwaway detached worktree,
//! gathers the review packet, runs the pr-review skill in it, and removes the
//! worktree when the agent exits. The agent only reads; this module owns every
//! git write. OpenCode runs the review. Instructions from the human steer its
//! scope and focus.
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use chrono::Local;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::commands::{Scratch, all_models, run};
use crate::packet::{self, Packet, Window};
use crate::store::{PrKey, Saved, Store, beside};
use crate::{check, opencode, paths};

const TOOL: &str = "opencode";
const DEFAULT_MODEL: &str = "openai/gpt-6.2-sol#high";

pub fn main(args: &[String]) -> i32 {
    let Some(request) = Request::parse(args) else {
        eprintln!("usage: sift review <owner/repo> <pr> opencode [provider/model#variant] [--instructions <text>]");
        return 2;
    };
    match review(&request) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

#[derive(Debug, PartialEq)]
struct Request {
    key: PrKey,
    model: String,
    instructions: String,
}

impl Request {
    fn parse(args: &[String]) -> Option<Request> {
        let mut words = Vec::new();
        let mut instructions = String::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg == "--instructions" { instructions = args.next()?.clone() } else { words.push(arg.as_str()) }
        }
        let (repo, number, model) = match words[..] {
            [repo, number, TOOL] => (repo, number, DEFAULT_MODEL),
            [repo, number, TOOL, model] => (repo, number, model),
            _ => return None,
        };
        Some(Request { key: PrKey::new(repo, number.parse().ok()?), model: model.to_owned(), instructions })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    title: String,
    author: Author,
    head_ref_oid: String,
    base_ref_name: String,
}

#[derive(Deserialize)]
struct Author {
    login: String,
}

/// The models of a review's cheaper passes.
struct Tiers {
    middle: String,
    verification: String,
}

impl Tiers {
    fn of(model: &str) -> Tiers {
        let (middle, verification) = match model.split_once('/') {
            Some(("claude-agent", _)) => ("claude-agent/sonnet#high", "claude-agent/haiku"),
            Some(("openai", name)) if name.contains("-fast") => ("openai/gpt-6.1-terra-fast#high", "openai/gpt-6-luna-fast"),
            Some(("openai", _)) => ("openai/gpt-6.1-terra#high", "openai/gpt-6-luna"),
            _ => (model, model),
        };
        let or = |name: &str, tier: &str| std::env::var(name).ok().filter(|model| !model.is_empty()).unwrap_or_else(|| tier.to_owned());
        Tiers { middle: or("SIFT_MIDDLE_MODEL", middle), verification: or("SIFT_VERIFY_MODEL", verification) }
    }
}

/// Fails before the slow fetch when OpenCode lacks a model the review needs. A provider with no
/// models at all is not logged in.
fn require_models(needed: &[&str], available: &[String]) -> Result<(), String> {
    for model in needed {
        let provider = model.split('/').next().unwrap_or_default();
        if !available.iter().any(|listed| listed.starts_with(&format!("{provider}/"))) {
            return Err(format!("OpenCode has no {provider} models. Log in with: opencode auth login {provider}"));
        }
        let name = model.split('#').next().unwrap_or_default();
        if !available.iter().any(|listed| listed == name) {
            return Err(format!("{model} is not in `opencode models`."));
        }
    }
    Ok(())
}

/// Where a review is saved, and the OpenCode session that writes it.
struct Run {
    /// The review's path without an extension.
    base: PathBuf,
    id: String,
    session: String,
    /// The metadata of the unfinished review this continues, locked.
    resumed: Option<File>,
}

impl Run {
    fn start(store: &Path, key: &PrKey) -> Result<Run, String> {
        let id = run(&mut Command::new("uuidgen")).map(|id| String::from_utf8_lossy(&id).trim().to_lowercase())?;
        let name = format!("{}__{}__{}__{TOOL}-{id}", Local::now().format("%Y%m%d-%H%M%S"), key.repo.replace('/', "_"), key.number);
        Ok(Run { base: store.join(name), session: format!("ses_sift{}", id.replace('-', "")), id, resumed: None })
    }

    /// The newest review of this PR at `head`, when it has a session but no review, used this model,
    /// and no process holds its lock. Holding that lock keeps a second run from driving the same session.
    fn unfinished(store: &Path, key: &PrKey, head: &str, model: &str) -> Option<Run> {
        let part = format!("__{}__{}__", key.repo.replace('/', "_"), key.number);
        let mut names: Vec<String> = fs::read_dir(store).ok()?.flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| name.contains(&part) && name.ends_with(".json")).collect();
        names.sort_unstable_by(|a, b| b.cmp(a));
        let (name, meta) = names.iter().find_map(|name| {
            let meta: Value = serde_json::from_slice(&fs::read(store.join(name)).ok()?).ok()?;
            (meta["sha"] == head).then_some((name.strip_suffix(".json")?, meta))
        })?;
        let base = store.join(name);
        let session = meta["session"].as_str().filter(|session| session.starts_with("ses_sift"))?;
        if meta["model"] != model || written(&beside(&base, "md")) {
            return None;
        }
        let lock = File::open(beside(&base, "json")).ok()?;
        lock.try_lock().ok()?;
        println!("  Resuming the unfinished review from {}.", meta["at"].as_str().unwrap_or_default());
        let id = name.rsplit_once(&format!("__{TOOL}-"))?.1.to_owned();
        Some(Run { session: session.to_owned(), id, resumed: Some(lock), base })
    }

    fn file(&self, extension: &str) -> PathBuf {
        beside(&self.base, extension)
    }

    fn discard(&self) {
        for extension in ["json", "findings", "packet.md", "progress"] {
            let _ = fs::remove_file(self.file(extension));
        }
    }
}

fn written(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|file| file.len() > 0)
}

/// Where the agent works. Dropping it cleans up.
enum Checkout {
    Worktree { clone: PathBuf, dir: PathBuf, merge_base: Option<String> },
    /// Without a clone there is only the diff.
    Empty(Scratch),
}

impl Checkout {
    fn of(key: &PrKey, pull: &Pull, id: &str) -> Result<Checkout, String> {
        let clone = paths::clone_of(&key.repo);
        let (head, base) = (&pull.head_ref_oid, &pull.base_ref_name);
        if !git(&clone, &["remote", "get-url", "origin"]).is_ok_and(|url| hosts(&url, &key.repo)) {
            println!("  No clone of {} in {}, so this is a diff-only review.", key.repo, clone.parent().unwrap_or(&clone).display());
            return Scratch::new("review").map(Checkout::Empty);
        }
        println!("  Fetching the PR into a detached worktree...");
        let base_refspec = format!("+refs/heads/{base}:refs/remotes/origin/{base}");
        git(&clone, &["fetch", "-q", "origin", &format!("refs/pull/{}/head", key.number), &base_refspec])
            .or_else(|_| git(&clone, &["fetch", "-q", "origin", head, &base_refspec]))
            .map_err(|error| format!("{error}\nCould not fetch {}#{} into {}.", key.repo, key.number, clone.display()))?;
        let name = key.repo.rsplit('/').next().unwrap_or(&key.repo);
        let dir = paths::cache().join(format!("{name}-{}-{}-{TOOL}-{id}", key.number, head.get(..7).unwrap_or(head)));
        if !dir.is_dir() {
            git(&clone, &["-c", "core.hooksPath=/dev/null", "worktree", "add", "-q", "--detach", &dir.to_string_lossy(), head])
                .map_err(|error| format!("{error}\nCould not create {}.", dir.display()))?;
        }
        let merge_base = git(&clone, &["merge-base", &format!("origin/{base}"), head]).ok();
        Ok(Checkout::Worktree { clone, dir, merge_base })
    }

    fn dir(&self) -> &Path {
        match self {
            Checkout::Worktree { dir, .. } => dir,
            Checkout::Empty(scratch) => &scratch.0,
        }
    }

    fn merge_base(&self) -> Option<&str> {
        match self {
            Checkout::Worktree { merge_base, .. } => merge_base.as_deref(),
            Checkout::Empty(_) => None,
        }
    }

    /// Whether the clone has a commit, fetching it when it does not.
    fn knows(&self, commit: &str) -> bool {
        let Checkout::Worktree { clone, .. } = self else { return false };
        let has = || git(clone, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).is_ok();
        !commit.is_empty() && (has() || git(clone, &["fetch", "-q", "origin", commit]).is_ok() && has())
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        if let Checkout::Worktree { clone, dir, .. } = self
            && let Err(error) = git(clone, &["worktree", "remove", "--force", &dir.to_string_lossy()])
        {
            eprintln!("{error}");
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    run(Command::new("git").arg("-C").arg(dir).args(args)).map(|out| String::from_utf8_lossy(&out).trim().to_owned())
}

/// Whether a remote URL, over SSH or HTTPS, is that of `owner/repo`.
fn hosts(url: &str, repo: &str) -> bool {
    url.strip_suffix(".git").unwrap_or(url).strip_suffix(repo).is_some_and(|host| host.ends_with([':', '/']))
}

fn review(request: &Request) -> Result<(), String> {
    let Request { key, model, .. } = request;
    let id = format!("{}#{}", key.repo, key.number);
    let pull = run(Command::new("gh").args(["pr", "view", &key.number.to_string(), "--repo", &key.repo, "--json", "title,author,headRefOid,baseRefName"]))
        .and_then(|pull| serde_json::from_slice::<Pull>(&pull).map_err(|e| e.to_string()))
        .map_err(|error| format!("{error}\nCould not load {id}."))?;
    println!("{TOOL} {model} review of {id}: {} ({})", pull.title, pull.author.login);
    let tiers = Tiers::of(model);
    let available = all_models().map_err(|error| format!("Could not list OpenCode models: {error}"))?;
    require_models(&[model, &tiers.middle, &tiers.verification], &available)?;

    let store = paths::store();
    fs::create_dir_all(&store).map_err(|e| format!("{}: {e}", store.display()))?;
    let saved = Store::load(&store);
    let mut run = match Run::unfinished(&store, key, &pull.head_ref_oid, model) {
        Some(run) => run,
        None => Run::start(&store, key)?,
    };
    let checkout = Checkout::of(key, &pull, &run.id)?;
    let resuming = run.resumed.is_some();
    let brief = prepare(request, &pull, &tiers, &mut run, &checkout, saved.newest(key)).inspect_err(|_| {
        if !resuming {
            run.discard();
        }
    })?;

    let started = Instant::now();
    let args = ["run", "--format", "json", "--agent", "pr-review", "--model", model, "--session", &run.session, "--title", &format!("#{} review", key.number), &brief];
    opencode::render_run(opencode::command(checkout.dir()).args(args), |_| {}).map_err(|error| format!("{error}\nOpenCode review failed."))?;
    finish(&run, &checkout, &pull.head_ref_oid, started.elapsed().as_secs())
}

/// Gathers the packet, saves the review's metadata under a lock and returns the agent's brief.
fn prepare(request: &Request, pull: &Pull, tiers: &Tiers, run: &mut Run, checkout: &Checkout, previous: Option<&Saved>) -> Result<String, String> {
    let Request { key, model, instructions } = request;
    let head = &pull.head_ref_oid;
    println!("  Gathering the review packet...");
    let since = previous.map(|previous| &previous.meta).filter(|meta| checkout.merge_base().is_some() && meta.sha != *head && checkout.knows(&meta.sha));
    let window = Window {
        merge_base: checkout.merge_base(),
        head,
        previous: since.map(|meta| meta.sha.as_str()),
        previous_base: since.map(|meta| meta.merge_base.as_str()).filter(|base| checkout.knows(base)),
    };
    let packet = packet::gather(key, &window, checkout.dir()).map_err(|error| format!("{error}\nCould not gather the packet for {}#{}.", key.repo, key.number))?;
    fs::write(run.file("packet.md"), &packet.text).map_err(|e| e.to_string())?;

    let meta = json!({
        "repo": key.repo, "pr": key.number, "tool": TOOL, "model": model, "sha": head, "title": pull.title,
        "instructions": instructions, "middle_model": tiers.middle, "verification_model": tiers.verification, "mode": packet.mode,
        "at": Local::now().format("%Y-%m-%d %H:%M").to_string(), "session": run.session,
        "cwd": checkout.dir(), "merge_base": checkout.merge_base().unwrap_or_default(),
    });
    let file = run.file("json");
    let brief = brief(request, pull, tiers, run, checkout.merge_base(), &packet, previous);
    fs::write(&file, format!("{meta:#}\n")).map_err(|e| format!("{}: {e}", file.display()))?;
    if run.resumed.is_none() {
        let lock = File::open(&file).map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        run.resumed = Some(lock);
    }
    Ok(brief)
}

fn brief(request: &Request, pull: &Pull, tiers: &Tiers, run: &Run, merge_base: Option<&str>, packet: &Packet, previous: Option<&Saved>) -> String {
    let head = &pull.head_ref_oid;
    let file = |extension: &str| run.file(extension).display().to_string();
    let root = paths::dotfiles();
    let mut lines = Vec::new();
    if run.resumed.is_some() {
        lines.push("This review was interrupted. Continue it from where it stopped without repeating completed work; the brief is repeated below.\n".to_owned());
    }
    lines.extend([
        format!("{}#{}", request.key.repo, request.key.number),
        format!("base: {}", pull.base_ref_name),
        format!("merge_base: {}", merge_base.unwrap_or("none, no checkout: read the PR with gh pr diff")),
        format!("head: {head}"),
        format!("review_file: {}", file("md")),
        format!("findings_file: {}", file("findings")),
        format!("check: sift check {}{}", file("findings"), merge_base.map_or_else(String::new, |_| format!(" --head {head}"))),
        format!("packet: {}", file("packet.md")),
        format!("packet_context_lines: {}", packet.context_lines),
        format!("mode: {}", packet.mode),
        format!("review_skill: {}", root.join("ai/skills/pr-review/SKILL.md").display()),
        format!("middle_model: {}", tiers.middle),
        format!("verification_model: {}", tiers.verification),
        format!("verification_guidelines: {}", root.join("sift/review/verification.md").display()),
        format!("specialist_checklists: {}", root.join("sift/review/specialists").display()),
        format!("tool: {TOOL}"),
    ]);
    if let Some(previous) = previous {
        lines.extend([
            format!("previous_review: {}", previous.file("md").display()),
            format!("previous_findings: {}", previous.file("findings").display()),
            format!("previous_sha: {}", previous.meta.sha),
        ]);
    }
    lines.push("For GitHub API reads, use gh api --method GET <endpoint>.".to_owned());
    if !request.instructions.is_empty() {
        lines.push(format!("Instructions from the human who requested this review:\n{}", request.instructions));
    }
    lines.join("\n")
}

/// Accepts what the agent saved, and notes how long it took.
fn finish(run: &Run, checkout: &Checkout, head: &str, seconds: u64) -> Result<(), String> {
    let findings = run.file("findings");
    if !written(&run.file("md")) || !written(&findings) {
        return Err(format!("{TOOL} did not save the review and findings."));
    }
    if let Err(problems) = check::check(&findings, checkout.merge_base().map(|_| head), checkout.dir()) {
        let invalid = run.file("findings.invalid");
        fs::rename(&findings, &invalid).map_err(|e| e.to_string())?;
        return Err(format!("{}\n{TOOL} saved invalid findings; kept as {}.", problems.join("\n"), invalid.display()));
    }
    let (file, partial) = (run.file("json"), run.file("json.tmp"));
    let mut meta: Value = serde_json::from_slice(&fs::read(&file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    meta["seconds"] = seconds.into();
    fs::write(&partial, format!("{meta:#}\n")).and_then(|()| fs::rename(&partial, &file)).map_err(|e| format!("{}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_name_the_pr_the_model_and_the_instructions() {
        let request = |model: &str, instructions: &str| Some(Request { key: PrKey::new("o/r", 7), model: model.into(), instructions: instructions.into() });
        for (args, expected) in [
            (&["o/r", "7", "opencode"][..], request(DEFAULT_MODEL, "")),
            (&["o/r", "7", "opencode", "a/b", "--instructions", ""], request("a/b", "")),
            (&["o/r", "7", "opencode", "a/b", "--instructions", "Only a.txt"], request("a/b", "Only a.txt")),
            (&["o/r", "7", "claude"], None),
            (&["o/r", "x", "opencode"], None),
            (&["o/r", "7", "opencode", "--instructions"], None),
        ] {
            assert_eq!(Request::parse(&args.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>()), expected, "{args:?}");
        }
    }

    #[test]
    fn cheaper_passes_use_the_same_provider() {
        for (model, middle, verification) in [
            ("claude-agent/opus#medium", "claude-agent/sonnet#high", "claude-agent/haiku"),
            ("openai/gpt-6.3-astra#high", "openai/gpt-6.1-terra#high", "openai/gpt-6-luna"),
            ("openai/gpt-6.2-sol-fast#high", "openai/gpt-6.1-terra-fast#high", "openai/gpt-6-luna-fast"),
            ("xai/grok", "xai/grok", "xai/grok"),
        ] {
            let tiers = Tiers::of(model);
            assert_eq!((tiers.middle.as_str(), tiers.verification.as_str()), (middle, verification), "{model}");
        }
    }

    #[test]
    fn a_clone_belongs_to_the_repository_its_origin_names() {
        for (url, belongs) in [
            ("git@github.com:o/r.git", true),
            ("https://github.com/o/r", true),
            ("git@github.com:foo/r.git", false),
            ("git@github.com:xo/r.git", false),
        ] {
            assert_eq!(hosts(url, "o/r"), belongs, "{url}");
        }
    }
}
