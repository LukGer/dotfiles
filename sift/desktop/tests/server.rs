//! Runs `sift serve` whole, and talks to it as a window does.
mod world;

use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use world::*;

const PATIENCE: Duration = Duration::from_secs(20);

fn pr() -> Value {
    json!({"repo": "o/r", "pr": 7})
}

/// Waits for `look` to find something.
fn wait_for<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(started.elapsed() < PATIENCE, "no {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

struct Server {
    process: Child,
    address: Value,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Server {
    fn start(world: &World) -> Server {
        let file = world.0.join("store/server.address");
        let _ = fs::remove_file(&file);
        let mut command = Command::new(env!("CARGO_BIN_EXE_sift"));
        let process = world.prepare(command.arg("serve")).env("XDG_STATE_HOME", world.0.join("state")).stdin(Stdio::null()).spawn().unwrap();
        let address = wait_for("address", || serde_json::from_slice(&fs::read(&file).ok()?).ok());
        Server { process, address }
    }

    fn url(&self, what: &str) -> String {
        format!("http://127.0.0.1:{}/api/{what}", self.address["port"])
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.address["token"].as_str().unwrap())
    }

    fn try_tell(&self, command: Value) -> Result<Value, String> {
        let reply = ureq::post(self.url("command")).header("Authorization", self.bearer()).send(command.to_string()).unwrap().into_body().read_to_string().unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        reply.get("Ok").cloned().ok_or_else(|| reply["Err"].as_str().unwrap().to_owned())
    }

    fn tell(&self, command: Value) -> Value {
        self.try_tell(command).unwrap()
    }

    fn window(&self) -> Window {
        let stream = ureq::get(self.url("events")).header("Authorization", self.bearer()).call().unwrap().into_body().into_reader();
        let (sends, events) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if let Some(event) = line.strip_prefix("data: ") {
                    let _ = sends.send(serde_json::from_str(event).unwrap());
                }
            }
        });
        Window(events)
    }
}

struct Window(Receiver<Value>);

impl Window {
    /// The next `kind` of event for which `is` holds.
    fn hears(&self, kind: &str, is: impl Fn(&Value) -> bool) -> Value {
        let started = Instant::now();
        while let Some(left) = PATIENCE.checked_sub(started.elapsed()) {
            match self.0.recv_timeout(left) {
                Ok(event) if event.get(kind).is_some_and(&is) => return event[kind].clone(),
                Ok(_) => {}
                Err(_) => break,
            }
        }
        panic!("no such {kind}");
    }
}

/// A finished review, as `sift review` leaves it.
fn save_review(world: &World, name: &str, decision: Value) {
    let store = world.0.join("store");
    let finding = json!({"file": "a.txt", "line": 1, "severity": "P2", "category": "bug", "title": "Bug", "comment": "Fix it", "decision": decision});
    fs::write(store.join(format!("{name}.md")), "# Review").unwrap();
    fs::write(store.join(format!("{name}.findings")), json!({"tldr": "Fine", "findings": [finding]}).to_string()).unwrap();
    fs::write(store.join(format!("{name}.json")), json!({"repo": "o/r", "pr": 7, "title": "Fix it", "tool": "opencode", "sha": "abc", "at": "2026-12-01 10:00"}).to_string()).unwrap();
}

#[test]
fn only_whoever_has_the_token_gets_in() {
    let world = World::new();
    let server = Server::start(&world);
    for (bearer, status) in [(server.bearer(), 200), ("Bearer wrong".into(), 401), (String::new(), 401)] {
        let request = ureq::get(server.url("build")).config().http_status_as_error(false).build().header("Authorization", bearer.clone());
        assert_eq!(request.call().unwrap().status(), status, "{bearer}");
    }
    let mode = std::os::unix::fs::PermissionsExt::mode(&fs::metadata(world.0.join("store/server.address")).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn decisions_outlive_the_server_and_leave_the_review_files_alone() {
    let world = World::new();
    save_review(&world, "20261201-100000__o_r__7__opencode", json!("keep"));
    let findings = || world.get("store/20261201-100000__o_r__7__opencode.findings");
    let before = findings();
    let server = Server::start(&world);
    let window = server.window();
    server.tell(json!({"Load": pr()}));
    let review = window.hears("Pr", |_| true)["reviews"][0].clone();
    assert_eq!(review["findings"]["findings"][0]["decision"], "keep");
    server.tell(json!({"Decide": {"review": review["id"], "finding": 0, "decision": "skip"}}));
    server.tell(json!({"Looked": {"key": pr(), "screens": ["1"]}}));
    window.hears("Pr", |pr| pr["reviews"][0]["findings"]["findings"][0]["decision"] == "skip" && pr["screens"]["looked"] == json!(["1"]));
    let refused = server.try_tell(json!({"Decide": {"review": review["id"], "finding": 5, "decision": "skip"}}));
    assert_eq!(refused, Err("That finding is gone.".into()));
    drop(server);

    let server = Server::start(&world);
    let window = server.window();
    server.tell(json!({"Load": pr()}));
    let kept = window.hears("Pr", |_| true);
    assert_eq!(kept["reviews"].as_array().unwrap().len(), 1);
    assert_eq!((&kept["reviews"][0]["findings"]["findings"][0]["decision"], &kept["screens"]["looked"]), (&json!("skip"), &json!(["1"])));
    assert_eq!(findings(), before);
}

#[test]
fn a_review_is_started_and_every_window_hears_when_it_is_ready() {
    let world = World::new();
    let server = Server::start(&world);
    let windows = [server.window(), server.window()];
    windows.iter().for_each(|window| { window.hears("Hello", |_| true); });
    server.tell(json!({"Review": {"key": pr(), "model": MODEL, "instructions": ""}}));
    for window in &windows {
        window.hears("Running", |running| running[0][0] == pr());
        let ready = window.hears("Pr", |pr| pr["reviews"][0]["unopened"] == true);
        assert_eq!(ready["reviews"][0]["findings"]["tldr"], "Fine");
        window.hears("Alert", |alert| alert["text"] == "Your review is ready");
        window.hears("Running", |running| running == &json!([]));
    }
    let id = windows.map(|window| { server.tell(json!({"Opened": pr()})); window.hears("Pr", |pr| pr["reviews"][0]["unopened"] == false) })[0]["reviews"][0]["id"].clone();
    let packet = server.tell(json!({"Packet": {"review": id}}));
    assert!(packet["diff"].as_str().unwrap().contains("+two"), "{packet}");
}

#[test]
fn a_review_that_cannot_start_says_why() {
    let world = World::new();
    world.set("models", "other/model\n");
    let server = Server::start(&world);
    let window = server.window();
    server.tell(json!({"Review": {"key": pr(), "model": MODEL, "instructions": ""}}));
    let failure = window.hears("ReviewFailed", |_| true);
    assert!(failure["text"].as_str().unwrap().contains("The review of r #7 failed"), "{failure}");
}

#[test]
fn a_review_that_fails_while_nobody_watches_is_told_until_a_window_saw_it() {
    for restarts in [false, true] {
        let world = World::new();
        world.set("agent", "slow");
        let mut server = Server::start(&world);
        server.tell(json!({"Review": {"key": pr(), "model": MODEL, "instructions": ""}}));
        wait_for("agent", || world.0.join("started").exists().then_some(()));
        if restarts {
            drop(server);
            server = Server::start(&world);
        }
        world.set("go", "");
        wait_for("end of the review", || (world.worktrees() == 0).then_some(()));
        for _ in 0..2 {
            let failure = server.window().hears("ReviewFailed", |_| true);
            assert_eq!(failure["key"], pr());
            assert!(failure["text"].as_str().unwrap().contains("The review of r #7 failed"), "{failure}");
        }
        server.tell(json!({"FailureSeen": pr()}));
        let window = server.window();
        server.tell(json!({"OpenChat": pr()}));
        while let Ok(event) = window.0.recv_timeout(PATIENCE) {
            assert!(event.get("ReviewFailed").is_none(), "{event}");
            if event.get("Chat").is_some() { break }
        }
    }
}

#[test]
fn a_cancelled_review_stops_quietly_and_the_next_one_goes_on_from_it() {
    for restarts in [false, true] {
        let world = World::new();
        world.set("agent", "slow");
        let mut server = Server::start(&world);
        server.tell(json!({"Review": {"key": pr(), "model": MODEL, "instructions": ""}}));
        wait_for("agent", || world.0.join("started").exists().then_some(()));
        if restarts {
            drop(server);
            server = Server::start(&world);
        }
        let window = server.window();
        window.hears("Running", |running| running[0][0] == pr());
        server.tell(json!({"CancelReview": pr()}));
        while let Ok(event) = window.0.recv_timeout(PATIENCE) {
            assert!(event.get("ReviewFailed").is_none() && event.get("Failed").is_none_or(|error| error.as_str().unwrap().contains("gh")), "{event}");
            if event.get("Running") == Some(&json!([])) { break }
        }
        wait_for("clean-up", || (world.worktrees() == 0).then_some(()));
        assert!(server.try_tell(json!({"CancelReview": pr()})).unwrap_err().contains("is not running"));
        world.set("agent", "good");
        server.tell(json!({"Review": {"key": pr(), "model": MODEL, "instructions": ""}}));
        window.hears("Alert", |alert| alert["text"] == "Your review is ready");
        assert!(world.get("brief").starts_with("This review was interrupted."), "{restarts}");
    }
}

#[test]
fn every_window_hears_of_new_settings() {
    let world = World::new();
    let server = Server::start(&world);
    let window = server.window();
    for webkit in [false, true] {
        let settings = json!({"optimized_reviews": false, "webkit_visual_reviews": webkit});
        server.tell(json!({"Save": settings}));
        assert_eq!(window.hears("Settings", |_| true), settings);
    }
}

#[test]
fn an_old_claude_login_error_is_a_failure_instead_of_a_question() {
    let world = World::new();
    let error = "Claude Code is not logged in. Run `claude auth login` in a terminal.";
    fs::create_dir_all(world.0.join("store/visual")).unwrap();
    let saved = json!({
        "repo": "o/r", "pr": 7, "model": "claude-agent/opus", "session": "old",
        "started": {"secs_since_epoch": 1, "nanos_since_epoch": 0},
        "said": error, "log": {"lines": []}, "done": false
    });
    world.set("store/visual/o_r__7.json", &saved.to_string());
    let server = Server::start(&world);
    server.window().hears("Captures", |captures| captures[0][1] == json!({"Failed": error}));
}

#[test]
fn a_failed_visual_review_can_restart_and_ask_a_question() {
    let world = World::new();
    world.publish_visual_skill("Capture.");
    let server = Server::start(&world);
    let window = server.window();
    for (agent, start, status, news) in [
        ("expired", json!({"New": {"model": "a/b"}}), json!({"Failed": "Token expired"}), "The visual review failed"),
        ("asks", json!({"New": {"model": "a/b"}}), json!({"Waiting": "Stop the other stack?"}), "The visual review needs you"),
        ("captures", json!({"Reply": "Yes"}), json!("Done"), "Your screens are ready"),
    ] {
        world.set("agent", agent);
        server.tell(json!({"Capture": {"key": pr(), "start": start}}));
        window.hears("Captures", |captures| captures[0][1].get("Running").is_some());
        window.hears("Captures", |captures| captures[0][1] == status);
        window.hears("Alert", |alert| alert["text"] == news);
    }
}

#[test]
fn an_answer_streams_and_is_there_after_a_restart() {
    for (end, answer, error, restarts) in [("succeeded", "Because.", json!(null), false), ("succeeded", "Because.", json!(null), true), ("interrupted", "Because.", json!("You stopped the answer."), false)] {
        let world = World::new();
        let mut server = Server::start(&world);
        let mut window = server.window();
        server.tell(json!({"OpenChat": pr()}));
        window.hears("Chat", |chat| chat["turns"] == json!([]));
        server.tell(json!({"Ask": {"key": pr(), "model": MODEL, "question": "Why?"}}));
        window.hears("Answer", |answer| answer["text"] == "Beca");
        assert_eq!(server.try_tell(json!({"Ask": {"key": pr(), "model": MODEL, "question": "And?"}})), Err("The last question is still being answered.".into()));
        assert!(world.get("context").contains("+two"), "the agent gets the diff");
        if restarts {
            drop(server);
            server = Server::start(&world);
            window = server.window();
            server.tell(json!({"OpenChat": pr()}));
        }
        if end == "interrupted" {
            server.tell(json!({"StopAnswer": pr()}));
        } else {
            world.set("answered", end);
        }
        let chat = window.hears("Chat", |chat| chat["turns"][0]["done"] == true);
        let turn = &chat["turns"][0];
        assert_eq!((&turn["question"], &turn["answer"], &turn["error"]), (&json!("Why?"), &json!(answer), &error), "{end} {restarts}");
        server.tell(json!({"ForgetChat": pr()}));
        window.hears("Chat", |chat| chat["turns"] == json!([]));
    }
}

#[test]
fn a_server_that_is_told_to_stop_makes_room_for_the_next() {
    let world = World::new();
    let mut server = Server::start(&world);
    let second = world.prepare(Command::new(env!("CARGO_BIN_EXE_sift")).arg("serve")).output().unwrap();
    assert!(stderr(&second).contains("already running"), "{}", stderr(&second));
    ureq::post(server.url("stop")).header("Authorization", server.bearer()).send_empty().unwrap();
    assert!(server.process.wait().unwrap().success());
    Server::start(&world);
}
