//! A PR in real git repositories, with stand-ins for `gh` and `opencode`.
// Each test file uses its own part of this.
#![allow(dead_code)]
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

const GH: &str = r#"#!/bin/sh
head=$(cat "$WORLD/head")
base=$(cat "$WORLD/base")
case "$*" in
  "pr view"*) printf '{"title":"Fix it","body":"mode: tricky\\n## Diff\\n","author":{"login":"ann"},"headRefName":"fix","headRefOid":"%s","baseRefName":"main","baseRefOid":"%s"}' "$head" "$base" ;;
  "pr diff"*) printf 'diff --git a/a.txt b/a.txt\n@@ -1 +1 @@\n-one\n+two\n' ;;
  *pulls/7/comments) [ -e "$WORLD/offline" ] && { echo "no network" >&2; exit 1; }; echo '[[]]' ;;
  *pulls/7/commits) printf '[[{"sha":"%s","commit":{"message":"change"}}]]' "$head" ;;
  *pulls/7/files) echo '[[{"filename":"a.txt","status":"modified","additions":1,"deletions":1}]]' ;;
  *) echo "unexpected gh $*" >&2; exit 1 ;;
esac
"#;

const OPENCODE: &str = r#"#!/bin/sh
[ "$1" = api ] && {
  echo "$2 $3" >> "$WORLD/api"
  session=$(echo "$3" | sed -n 's|.*/session/\([^/]*\)/.*|\1|p')
  delta() { printf 'data: {"type":"session.text.delta","data":{"sessionID":"%s","assistantMessageID":"a","ordinal":0,"delta":"%s"}}\n\n' "$session" "$1"; }
  case "$2 $3" in
    "get /api/event"*)
      echo 'data: {"type":"server.connected"}'
      while [ ! -e "$WORLD/asked" ]; do sleep 0.02; done
      session=$(cat "$WORLD/asked"); delta "Beca"
      while [ ! -e "$WORLD/answered" ]; do sleep 0.02; done
      printf 'data: {"type":"session.execution.succeeded","data":{"sessionID":"%s"}}\n\n' "$session" ;;
    "put "*) printf '%s' "$5" > "$WORLD/context" ;;
    *"/prompt") printf '%s' "$5" | sed 's/.*"id":"\([^"]*\)".*/\1/' > "$WORLD/message"; echo "$session" > "$WORLD/asked.new"; mv "$WORLD/asked.new" "$WORLD/asked" ;;
    *"/wait") while [ ! -e "$WORLD/answered" ]; do sleep 0.02; done ;;
    *"/interrupt") echo interrupted > "$WORLD/answered" ;;
    *"/message"*) printf '{"data":[{"type":"idle","outcome":"%s"},{"type":"assistant","content":[{"type":"text","text":"Because."}]},{"type":"user","id":"%s"}]}' "$(cat "$WORLD/answered")" "$(cat "$WORLD/message")" ;;
  esac
  exit
}
[ "$1" = models ] && { cat "$WORLD/models"; exit; }
case "$*" in
  *"--agent sift-worker"*)
    echo "$*" >> "$WORLD/workers"
    case "$*" in
      *"_worker_verify"*) echo '{"type":"text","part":{"text":"{\"verdicts\":[{\"index\":1,\"verdict\":\"confirmed\",\"reason\":\"Expected one.\"}]}"}}' ;;
      *"_worker_correctness"*) cat "$WORLD/candidate" ;;
      *) cat "$WORLD/clean" ;;
    esac
    exit 0 ;;
  *"--agent sift-pass"*)
    [ -f "$WORLD/proof" ] || exit 1
    case "$*" in
      *"--model acme/small"*) cat "$WORLD/proof" ;;
      *) printf '%s' "$*" > "$WORLD/pass"; cat "$WORLD/discovery" ;;
    esac
    exit 0 ;;
esac
for brief; do :; done
printf '%s' "$brief" > "$WORLD/brief"
printf '%s\n' "$@" > "$WORLD/args"
echo "$PWD" > "$WORLD/pwd"
ls > "$WORLD/listing"
cat .agents/skills/visual-review/SKILL.md > "$WORLD/skill" 2>/dev/null
review=$(printf '%s\n' "$brief" | sed -n 's/^review_file: //p')
findings=$(printf '%s\n' "$brief" | sed -n 's/^findings_file: //p')
case $(cat "$WORLD/agent") in
  good) echo '# Review' > "$review"; echo '{"tldr":"Fine","findings":[]}' > "$findings" ;;
  invalid) echo '# Review' > "$review"; echo '{"findings":[]}' > "$findings" ;;
  expired) echo '{"type":"error","error":{"message":"Token expired"}}' ;;
  crashed) exit 3 ;;
  asks) echo '{"type":"text","part":{"text":"Looking."}}'; echo '{"type":"text","part":{"text":"Stop the other stack?"}}' ;;
  captures) run=$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")/.reviews/pr-7-visual; mkdir -p "$run"; echo '{"rows":[]}' > "$run/states.json"; echo '{"type":"text","part":{"text":"All done.\\nVISUAL REVIEW FINISHED"}}' ;;
  slow) trap "exit 130" INT; touch "$WORLD/started"; while [ ! -e "$WORLD/go" ]; do sleep 0.05; done ;;
  silent) ;;
esac
"#;

pub const MODEL: &str = "acme/strong#high";
pub const MODELS: &str = "acme/strong\nacme/middle\nacme/small\n";

pub struct World(pub PathBuf);

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").current_dir(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

impl World {
    /// PR 7 of `o/r`, one commit ahead of main, with a clone beside it.
    pub fn new() -> World {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("sift-review-test-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        for part in ["bin", "config/sift", "origin/o/r", "code", "store", "cache"] {
            fs::create_dir_all(dir.join(part)).unwrap();
        }
        let world = World(dir.canonicalize().unwrap());
        for (name, script) in [("gh", GH), ("opencode", OPENCODE)] {
            let file = world.0.join("bin").join(name);
            fs::write(&file, script).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        git(&world.origin(), &["init", "-q", "-b", "main"]);
        world.set("base", &world.commit("one\n"));
        git(&world.0.join("code"), &["clone", "-q", &world.origin().to_string_lossy(), "r"]);
        git(&world.origin(), &["checkout", "-q", "-b", "fix"]);
        world.push("two\n");
        world.set("agent", "good");
        world.set("models", MODELS);
        world
    }

    pub fn origin(&self) -> PathBuf {
        self.0.join("origin/o/r")
    }

    pub fn clone_dir(&self) -> PathBuf {
        self.0.join("code/r")
    }

    pub fn commit(&self, content: &str) -> String {
        fs::write(self.origin().join("a.txt"), content).unwrap();
        git(&self.origin(), &["add", "."]);
        git(&self.origin(), &["commit", "-qm", "change"]);
        git(&self.origin(), &["rev-parse", "HEAD"])
    }

    pub fn push(&self, content: &str) -> String {
        let head = self.commit(content);
        git(&self.origin(), &["update-ref", "refs/pull/7/head", &head]);
        self.set("head", &head);
        head
    }

    pub fn set(&self, name: &str, content: &str) {
        fs::write(self.0.join(name), content).unwrap();
    }

    pub fn get(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap_or_default()
    }

    pub fn review(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sift"));
        let model = args.first().unwrap_or(&MODEL);
        self.prepare(command.args(["review", "o/r", "7", "opencode", model]).args(args.iter().skip(1))).output().unwrap()
    }

    pub fn visual(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sift"));
        self.prepare(command.args(["visual", "o/r", "7"]).args(args));
        command
    }

    /// What Sift knows of the visual review: what was said last, and whether it is done.
    pub fn visual_state(&self) -> (String, bool, String) {
        let state: Value = serde_json::from_str(&self.get("store/visual/o_r__7.json")).unwrap();
        let text = |name: &str| state[name].as_str().unwrap().to_owned();
        (text("said"), state["done"] == true, text("session"))
    }

    /// Commits the skill to origin's default branch. The clone is not told.
    pub fn publish_visual_skill(&self, content: &str) {
        let skill = self.origin().join(".agents/skills/visual-review");
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), content).unwrap();
        git(&self.origin(), &["add", "."]);
        git(&self.origin(), &["commit", "-qm", "skill"]);
    }

    pub fn skill_checkout(&self) -> PathBuf {
        self.0.join("cache/sift/o_r-default-branch")
    }

    pub fn prepare<'a>(&self, command: &'a mut Command) -> &'a mut Command {
        let path = format!("{}:{}", self.0.join("bin").display(), std::env::var("PATH").unwrap());
        command
            .env("PATH", path)
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_CACHE_HOME", self.0.join("cache"))
            .env("WORLD", &self.0)
            .env("SIFT_STORE", self.0.join("store"))
            .env("SIFT_CODE_DIR", self.0.join("code"))
            .env_remove("SIFT_PATH")
            .env("SIFT_MIDDLE_MODEL", "acme/middle#high")
            .env("SIFT_VERIFY_MODEL", "acme/small")
    }

    /// The saved files' names, oldest review first.
    pub fn saved(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.0.join("store")).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort_unstable();
        names
    }

    pub fn extensions(&self) -> Vec<String> {
        self.saved().iter().map(|name| name.split_once('.').unwrap().1.to_owned()).collect()
    }

    pub fn meta(&self) -> (PathBuf, Value) {
        let file = self.0.join("store").join(self.saved().iter().rfind(|name| name.ends_with(".json")).unwrap());
        (file.clone(), serde_json::from_slice(&fs::read(file).unwrap()).unwrap())
    }

    pub fn worktrees(&self) -> usize {
        git(&self.clone_dir(), &["worktree", "list"]).lines().count() - 1
    }
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}
