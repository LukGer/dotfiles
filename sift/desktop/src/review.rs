//! Runs an agent review of a PR and saves it in the store.
//!
//! Usage: sift review <owner/repo> <pr> opencode [provider/model#variant] [--instructions <text>]
//!
//! Sift runs it. It checks the PR head out into a throwaway detached worktree,
//! gathers the review packet, runs the pr-review skill in it, and removes the
//! worktree when the agent exits. OpenCode runs the review. Instructions from the human steer its
//! scope and focus.
use std::fs::{self, File};
use std::path::Path;
use std::time::Instant;

use chrono::Local;

use crate::git::{self, Worktree};
use crate::models::{self, Tiers};
use crate::packet::{self, Packet, Window};
use crate::pr::PrKey;
use crate::process::{Scratch, exit_code, run_sift, unique_id};
use crate::store::{Meta, Saved, Store};
use crate::{check, github, opencode, paths};

const TOOL: &str = "opencode";
/// How the sessions of reviews start. The plugins in `sift/review` know them by it.
const SESSION: &str = "ses_sift";

pub fn main(args: &[String]) -> i32 {
    let Some(request) = Request::parse(args) else {
        eprintln!("usage: sift review <owner/repo> <pr> opencode [provider/model#variant] [--instructions <text>]");
        return 2;
    };
    exit_code(review(&request))
}

/// Runs `sift review` apart from this process, to its end.
pub fn launch(key: PrKey, model: String, instructions: String) -> Result<(), String> {
    let request = Request { key, model, instructions };
    run_sift("review", "review", &request.key, &request.args())
}

#[derive(Debug, PartialEq)]
struct Request {
    key: PrKey,
    model: String,
    instructions: String,
}

impl Request {
    /// What `parse` reads back.
    fn args(&self) -> Vec<String> {
        vec![self.key.repo.clone(), self.key.number.to_string(), TOOL.into(), self.model.clone(), "--instructions".into(), self.instructions.clone()]
    }

    fn parse(args: &[String]) -> Option<Request> {
        let mut words = Vec::new();
        let mut instructions = String::new();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg == "--instructions" { instructions = args.next()?.clone() } else { words.push(arg.as_str()) }
        }
        let (repo, number, model) = match words[..] {
            [repo, number, TOOL] => (repo, number, models::REVIEW),
            [repo, number, TOOL, model] => (repo, number, model),
            _ => return None,
        };
        Some(Request { key: PrKey::new(repo, number.parse().ok()?), model: model.to_owned(), instructions })
    }
}

/// The newest review of this PR at the same commit, held, when it has a session but no review,
/// used the same model, and no other run has it.
fn unfinished(store: &Path, wanted: &Meta) -> Option<(Saved, File)> {
    let saved = Saved::all(store).into_iter().find(|saved| saved.meta.key == wanted.key && saved.meta.sha == wanted.sha)?;
    if !saved.meta.session.starts_with(SESSION) || saved.meta.model != wanted.model || saved.is_written() {
        return None;
    }
    let lock = saved.hold()?;
    println!("  Resuming the unfinished review from {}.", saved.meta.at);
    Some((saved, lock))
}

/// Where the agent works. Dropping it cleans up.
enum Checkout {
    Worktree { worktree: Worktree, merge_base: Option<String> },
    /// Without a clone there is only the diff.
    Empty(Scratch),
}

impl Checkout {
    fn of(meta: &Meta, base: &str) -> Result<Checkout, String> {
        let (key, head) = (&meta.key, &meta.sha);
        let clone = match git::clone_for(key) {
            Ok(clone) => clone,
            Err(missing) => {
                println!("  {missing}, so this is a diff-only review.");
                return Scratch::new("review").map(Checkout::Empty);
            }
        };
        println!("  Fetching the PR into a detached worktree...");
        git::fetch_pr(&clone, key, head, base)?;
        // The session names the folder, so that a run which continues it finds what was left there.
        let dir = paths::cache().join(format!("{}-{}-{}-{}", key.repo_name(), key.number, head.get(..7).unwrap_or(head), meta.session));
        let worktree = Worktree::new(&clone, dir, head)?;
        Ok(Checkout::Worktree { worktree, merge_base: git::merge_base(&clone, base, head) })
    }

    fn dir(&self) -> &Path {
        match self {
            Checkout::Worktree { worktree, .. } => &worktree.dir,
            Checkout::Empty(scratch) => &scratch.0,
        }
    }

    fn merge_base(&self) -> Option<&str> {
        match self {
            Checkout::Worktree { merge_base, .. } => merge_base.as_deref(),
            Checkout::Empty(_) => None,
        }
    }

    fn knows(&self, commit: &str) -> bool {
        matches!(self, Checkout::Worktree { .. }) && !commit.is_empty() && git::need(self.dir(), commit).is_ok()
    }
}

fn review(request: &Request) -> Result<(), String> {
    let Request { key, model, instructions } = request;
    let pull = github::pull(key).map_err(|error| format!("{error}\nCould not load {}.", key.id()))?;
    println!("{TOOL} {model} review of {}: {} ({})", key.id(), pull.title, pull.author.login);
    let tiers = Tiers::of(model);
    let available = opencode::models().map_err(|error| format!("Could not list OpenCode models: {error}"))?;
    models::require(&[model, &tiers.middle, &tiers.verification], &available)?;

    let store = paths::store();
    fs::create_dir_all(&store).map_err(|e| format!("{}: {e}", store.display()))?;
    let previous = Store::load(&store).newest(key).cloned();
    let now = Local::now().naive_local();
    let meta = Meta {
        key: key.clone(), tool: TOOL.into(), sha: pull.head.clone(), title: pull.title.clone(), model: model.clone(),
        middle_model: tiers.middle, verification_model: tiers.verification, instructions: instructions.clone(), ..Meta::at(now)
    };
    let (mut saved, _lock, resuming) = match unfinished(&store, &meta) {
        Some((mut saved, lock)) => {
            saved.meta = Meta { session: saved.meta.session, ..meta };
            (saved, lock, true)
        }
        None => {
            let id = unique_id()?;
            let saved = Saved::new(&store, Meta { session: format!("{SESSION}{id}"), ..meta }, now, &format!("{TOOL}-{id}"));
            let lock = saved.hold().ok_or_else(|| format!("Could not start a review in {}.", store.display()))?;
            (saved, lock, false)
        }
    };
    let prepared = Checkout::of(&saved.meta, &pull.base).and_then(|checkout| Ok((prepare(&mut saved, &checkout, previous.as_ref())?, checkout)));
    let (packet, checkout) = prepared.inspect_err(|_| {
        if !resuming {
            saved.discard();
        }
    })?;
    let brief = brief(&saved, &pull.base, &packet, previous.as_ref(), resuming);

    let started = Instant::now();
    let mut agent = opencode::agent(checkout.dir(), "pr-review", model);
    agent.args(["--session", &saved.meta.session, "--title", &format!("#{} review", key.number), &brief]);
    opencode::follow(&mut agent, |_| {}).map_err(|error| format!("{error}\nOpenCode review failed."))?;
    accept(&saved, &checkout)?;
    saved.meta.seconds = Some(started.elapsed().as_secs());
    saved.save_meta()?;
    saved.mark_unopened()
}

/// Gathers the packet and saves the review's metadata.
fn prepare(saved: &mut Saved, checkout: &Checkout, previous: Option<&Saved>) -> Result<Packet, String> {
    println!("  Gathering the review packet...");
    let head = &saved.meta.sha;
    let since = previous.map(|previous| &previous.meta).filter(|meta| checkout.merge_base().is_some() && meta.sha != *head && checkout.knows(&meta.sha));
    let window = Window {
        merge_base: checkout.merge_base(),
        head,
        previous: since.map(|meta| meta.sha.as_str()),
        previous_base: since.map(|meta| meta.merge_base.as_str()).filter(|base| checkout.knows(base)),
    };
    let key = &saved.meta.key;
    let packet = packet::gather(key, &window, checkout.dir()).map_err(|error| format!("{error}\nCould not gather the packet for {}.", key.id()))?;
    fs::write(saved.packet_file(), &packet.text).map_err(|e| e.to_string())?;
    saved.meta.mode = packet.mode.into();
    saved.meta.cwd = Some(checkout.dir().into());
    saved.meta.merge_base = checkout.merge_base().unwrap_or_default().into();
    saved.save_meta()?;
    Ok(packet)
}

fn brief(saved: &Saved, base: &str, packet: &Packet, previous: Option<&Saved>, resuming: bool) -> String {
    let meta = &saved.meta;
    let merge_base = Some(meta.merge_base.as_str()).filter(|base| !base.is_empty());
    let findings = saved.findings_file();
    let root = paths::dotfiles();
    let mut lines = Vec::new();
    if resuming {
        lines.push("This review was interrupted. Continue it from where it stopped without repeating completed work; the brief is repeated below.\n".to_owned());
    }
    lines.extend([
        meta.key.id(),
        format!("base: {base}"),
        format!("merge_base: {}", merge_base.unwrap_or("none, no checkout: read the PR with gh pr diff")),
        format!("head: {}", meta.sha),
        format!("review_file: {}", saved.review_file().display()),
        format!("findings_file: {}", findings.display()),
        format!("check: sift check {}{}", findings.display(), merge_base.map_or_else(String::new, |_| format!(" --head {}", meta.sha))),
        format!("packet: {}", saved.packet_file().display()),
        format!("packet_context_lines: {}", packet.context_lines),
        format!("mode: {}", meta.mode),
        format!("review_skill: {}", root.join("ai/skills/pr-review/SKILL.md").display()),
        format!("middle_model: {}", meta.middle_model),
        format!("verification_model: {}", meta.verification_model),
        format!("verification_guidelines: {}", root.join("sift/review/verification.md").display()),
        format!("specialist_checklists: {}", root.join("sift/review/specialists").display()),
        format!("tool: {TOOL}"),
    ]);
    if let Some(previous) = previous {
        lines.extend([
            format!("previous_review: {}", previous.review_file().display()),
            format!("previous_findings: {}", previous.findings_file().display()),
            format!("previous_sha: {}", previous.meta.sha),
        ]);
    }
    lines.push("For GitHub API reads, use gh api --method GET <endpoint>.".to_owned());
    if !meta.instructions.is_empty() {
        lines.push(format!("Instructions from the human who requested this review:\n{}", meta.instructions));
    }
    lines.join("\n")
}

/// Accepts what the agent saved, unless its findings do not hold up.
fn accept(saved: &Saved, checkout: &Checkout) -> Result<(), String> {
    if !saved.is_finished() {
        return Err(format!("{TOOL} did not save the review and findings."));
    }
    check::check(&saved.findings_file(), checkout.merge_base().map(|_| saved.meta.sha.as_str()), checkout.dir()).map(drop).or_else(|problems| {
        let kept = saved.reject_findings()?;
        Err(format!("{}\n{TOOL} saved invalid findings; kept as {}.", problems.join("\n"), kept.display()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_name_the_pr_the_model_and_the_instructions() {
        let request = |model: &str, instructions: &str| Some(Request { key: PrKey::new("o/r", 7), model: model.into(), instructions: instructions.into() });
        for (args, expected) in [
            (&["o/r", "7", "opencode"][..], request(models::REVIEW, "")),
            (&["o/r", "7", "opencode", "a/b", "--instructions", ""], request("a/b", "")),
            (&["o/r", "7", "opencode", "a/b", "--instructions", "Only a.txt"], request("a/b", "Only a.txt")),
            (&["o/r", "7", "claude"], None),
            (&["o/r", "x", "opencode"], None),
            (&["o/r", "7", "opencode", "--instructions"], None),
        ] {
            assert_eq!(Request::parse(&args.iter().map(|&arg| arg.to_owned()).collect::<Vec<_>>()), expected, "{args:?}");
        }
        let sent = request("a/b#high", "--model\nOnly a.txt").unwrap();
        assert_eq!(Request::parse(&sent.args()), Some(sent));
    }
}
