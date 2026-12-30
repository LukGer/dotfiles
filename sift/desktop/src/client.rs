//! A window's line to Sift's server. It starts the server when there is none, and replaces one that
//! is older than the window or your login.
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Child, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::process::is_from_earlier_login;
use crate::protocol::{Address, BUILD, Command, Event, Reply};
use crate::{opencode, paths};

/// How long the server may take to start.
const START: Duration = Duration::from_secs(20);
const RETRY: Duration = Duration::from_secs(2);

pub enum News {
    Event(Event),
    /// There is no server, for this reason. The line keeps trying.
    Lost(String),
}

#[derive(Clone, Default)]
pub struct Line(Arc<(Mutex<Option<Address>>, Condvar)>);

impl Line {
    /// Keeps a line to the server, and tells `hear` what comes over it.
    pub fn open(hear: impl Fn(News) + Send + 'static) -> Line {
        let line = Line::default();
        let kept = line.clone();
        thread::spawn(move || {
            loop {
                if let Err(error) = kept.listen(&hear) {
                    hear(News::Lost(error));
                    thread::sleep(RETRY);
                }
                kept.set(None);
            }
        });
        line
    }

    fn set(&self, address: Option<Address>) {
        let (current, changed) = &*self.0;
        *current.lock().unwrap_or_else(PoisonError::into_inner) = address;
        changed.notify_all();
    }

    /// Has the server do something, once there is one.
    pub fn send(&self, command: &Command) -> Reply {
        let (current, changed) = &*self.0;
        let current = current.lock().unwrap_or_else(PoisonError::into_inner);
        let (current, _) = changed.wait_timeout_while(current, START, |address| address.is_none()).unwrap_or_else(PoisonError::into_inner);
        let address = current.clone().ok_or("Sift's server is not running.")?;
        drop(current);
        let reply = address.post("command", &json!(command).to_string())?;
        serde_json::from_str(&reply).map_err(|e| format!("Sift's server: {e}"))?
    }

    fn listen(&self, hear: &impl Fn(News)) -> Result<(), String> {
        let address = reach()?;
        let events = address.get("events")?;
        self.set(Some(address));
        // The stream ends with the server.
        for line in BufReader::new(events.into_reader()).lines().map_while(Result::ok) {
            if let Some(event) = line.strip_prefix("data: ") {
                hear(News::Event(serde_json::from_str(event).map_err(|e| format!("Sift's server: {e}"))?));
            }
        }
        Ok(())
    }
}

impl Address {
    fn get(&self, what: &str) -> Result<ureq::Body, String> {
        let request = ureq::get(self.url(what)).header("Authorization", self.bearer());
        request.call().map(ureq::http::Response::into_body).map_err(said)
    }

    fn post(&self, what: &str, body: &str) -> Result<String, String> {
        let request = ureq::post(self.url(what)).header("Authorization", self.bearer());
        text(request.send(body).map_err(said)?.into_body())
    }

    fn url(&self, what: &str) -> String {
        format!("http://127.0.0.1:{}/api/{what}", self.port)
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// When the server that listens here was built.
    fn build(&self) -> Option<String> {
        let build: Value = serde_json::from_str(&text(self.get("build").ok()?).ok()?).ok()?;
        build.as_str().map(str::to_owned)
    }
}

fn said(error: ureq::Error) -> String {
    format!("Sift's server: {error}")
}

/// The whole body. A diff can be larger than what `ureq` reads by itself.
fn text(mut body: ureq::Body) -> Result<String, String> {
    body.with_config().limit(u64::MAX).read_to_string().map_err(said)
}

/// The address of a server as old as this window, which it starts if it has to.
fn reach() -> Result<Address, String> {
    opencode::renew_service()?;
    if let Some((address, build)) = running() {
        match build.parse::<u64>().ok().cmp(&BUILD.parse().ok()) {
            std::cmp::Ordering::Equal if !is_from_earlier_login("/Sift serve")? => return Ok(address),
            std::cmp::Ordering::Greater => return Err("Sift was updated. Close this window and open Sift again.".into()),
            std::cmp::Ordering::Equal | std::cmp::Ordering::Less => address.post("stop", "").map(drop)?,
        }
    }
    let started = Instant::now();
    let mut server = start()?;
    while started.elapsed() < START {
        thread::sleep(Duration::from_millis(50));
        if let Some((address, _)) = running().filter(|(_, build)| build == BUILD) {
            return Ok(address);
        }
        // The one before it had not let go yet, or another window's was first.
        if server.try_wait().map_err(|e| e.to_string())?.is_some() {
            thread::sleep(Duration::from_millis(200));
            if let Some((address, _)) = running().filter(|(_, build)| build == BUILD) {
                return Ok(address);
            }
            server = start()?;
        }
    }
    let log = fs::read_to_string(log_file()).unwrap_or_default();
    Err(format!("Sift's server did not start: {}", log.lines().next_back().unwrap_or("it said nothing")))
}

fn running() -> Option<(Address, String)> {
    let address: Address = serde_json::from_slice(&fs::read(paths::server_address()).ok()?).ok()?;
    let build = address.build()?;
    Some((address, build))
}

fn log_file() -> std::path::PathBuf {
    paths::cache().join("server.log")
}

/// Starts the server in its own process group, so that it outlives the window. macOS gives apps 256
/// open files, which a PR with many pictures uses up, and the server stops when it has none left.
fn start() -> Result<Child, String> {
    let failed = |e: std::io::Error| format!("Sift's server did not start: {e}");
    fs::create_dir_all(paths::cache()).map_err(failed)?;
    let log = File::create(log_file()).map_err(failed)?;
    std::process::Command::new("/bin/sh")
        .args(["-c", "ulimit -Sn 10240; exec \"$0\" serve"])
        .arg(std::env::current_exe().map_err(failed)?)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(failed)?)
        .stderr(log)
        .process_group(0)
        .spawn()
        .map_err(failed)
}
