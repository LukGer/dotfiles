//! Runs other programs. Every call blocks: run them off the UI thread.
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use crate::paths;
use crate::pr::PrKey;

/// Runs `command` and returns its output, or the last line it complained with.
pub fn run(command: &mut Command) -> Result<Vec<u8>, String> {
    run_with_input(command, "")
}

pub fn run_with_input(command: &mut Command, input: &str) -> Result<Vec<u8>, String> {
    run_verbose(command, input).map_err(|said| said.lines().next_back().unwrap_or("failed without a message").to_owned())
}

/// Runs `command` with `input` on its standard input and returns its output, or everything it
/// complained with.
pub fn run_verbose(command: &mut Command, input: &str) -> Result<Vec<u8>, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("{name}: {e}"))?;
    let mut stdin = child.stdin.take().ok_or_else(|| format!("{name} has no stdin"))?;
    let input = input.to_owned();
    // A large input must not block while the command's output fills up.
    let writer = thread::spawn(move || stdin.write_all(input.as_bytes()));
    let output = child.wait_with_output().map_err(|e| format!("{name}: {e}"))?;
    let _ = writer.join();
    if output.status.success() {
        return Ok(output.stdout);
    }
    let said = if output.stderr.is_empty() { &output.stdout } else { &output.stderr };
    Err(String::from_utf8_lossy(said).trim().to_owned())
}

/// Runs `sift <command>` about a PR in its own process group, so it outlives the app.
pub fn run_sift(command: &str, what: &str, key: &PrKey, args: &[String]) -> Result<(), String> {
    let cache = paths::cache();
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let path = cache.join(format!("desktop-{command}-{}.log", key.file_name()));
    let log = File::create(&path).map_err(|e| e.to_string())?;
    let status = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg(command)
        .args(args)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .process_group(0)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(format!("The {what} of {} failed. Its output is in {}", key.short(), path.display())) }
}

pub fn exit_code(result: Result<(), String>) -> i32 {
    result.map_or_else(|error| { eprintln!("{error}"); 1 }, |()| 0)
}

/// 32 random hexadecimal digits.
pub fn unique_id() -> Result<String, String> {
    run(&mut Command::new("uuidgen")).map(|id| String::from_utf8_lossy(&id).trim().replace('-', "").to_lowercase())
}

/// Replaces `file` in one step, for files that others read at any time.
pub fn replace_file(file: &Path, content: impl AsRef<[u8]>) -> Result<(), String> {
    let partial = file.with_added_extension("tmp");
    fs::write(&partial, content).and_then(|()| fs::rename(&partial, file)).map_err(|e| format!("{}: {e}", file.display()))
}

/// Marks a run as going on for as long as the returned file lives. `is_held` takes the same lock for
/// a moment, so this tries more than once.
pub fn hold(lock: &Path) -> Option<File> {
    let lock = File::create(lock).ok()?;
    for _ in 0..20 {
        if lock.try_lock().is_ok() {
            return Some(lock);
        }
        thread::sleep(Duration::from_millis(25));
    }
    None
}

pub fn is_held(lock: &Path) -> bool {
    File::open(lock).is_ok_and(|lock| lock.try_lock_shared().is_err())
}

/// A directory of its own for one command, removed when dropped.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Result<Scratch, String> {
        let mut dirs = (1..).map(|n: u32| std::env::temp_dir().join(format!("sift-{name}-{}-{n}", std::process::id())));
        loop {
            let dir = dirs.next().expect("a free name");
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(Scratch(dir)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(format!("{}: {error}", dir.display())),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_take_large_input_and_say_why_they_failed() {
        let big = "x".repeat(1 << 20);
        assert_eq!(run_with_input(Command::new("wc").arg("-c"), &big).map(|out| String::from_utf8_lossy(&out).trim().to_owned()), Ok((1 << 20).to_string()));
        let failing = |script: &str| [run(Command::new("sh").args(["-c", script])), run_verbose(Command::new("sh").args(["-c", script]), "")].map(Result::unwrap_err);
        assert_eq!(failing("echo first >&2; echo last >&2; exit 3"), ["last", "first\nlast"]);
        assert_eq!(failing("exit 3"), ["failed without a message", ""]);
    }
}
