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

/// Where `run_sift` leaves the output of a command.
pub fn log_of(command: &str, key: &PrKey) -> PathBuf {
    paths::cache().join(format!("desktop-{command}-{}.log", key.file_name()))
}

/// The processes of `sift <command>` about a PR, whoever started it, and all that they started.
pub fn processes_of(command: &str, key: &PrKey) -> Result<Vec<u32>, String> {
    let sift = std::env::current_exe().map_err(|e| e.to_string())?;
    let listed = run(Command::new("ps").args(["-axww", "-o", "pid=,ppid=,command="]))?;
    Ok(family(&String::from_utf8_lossy(&listed), &format!("{} {command} {} {} ", sift.display(), key.repo, key.number)))
}

/// The processes in `listed` whose command starts with `wanted`, then their descendants.
fn family(listed: &str, wanted: &str) -> Vec<u32> {
    let processes: Vec<(u32, u32, &str)> = listed.lines().filter_map(|line| {
        let (pid, rest) = line.trim_start().split_once(' ')?;
        let (parent, command) = rest.trim_start().split_once(' ')?;
        Some((pid.parse().ok()?, parent.parse().ok()?, command))
    }).collect();
    let mut found: Vec<u32> = processes.iter().filter(|(.., command)| command.starts_with(wanted)).map(|(pid, ..)| *pid).collect();
    let mut at = 0;
    while let Some(&parent) = found.get(at) {
        let children: Vec<u32> = processes.iter().filter(|(pid, of, _)| *of == parent && !found.contains(pid)).map(|(pid, ..)| *pid).collect();
        found.extend(children);
        at += 1;
    }
    found
}

/// Whether the process whose command ends with `wanted` was started before you logged in. Logging out
/// leaves background processes running, but without network names, the keychain or a screen.
pub fn is_from_earlier_login(wanted: &str) -> Result<bool, String> {
    let user = run(Command::new("id").arg("-u"))?;
    // `ps -x` leaves out `loginwindow`, which root starts.
    let listed = run(Command::new("ps").args(["-axww", "-o", "uid=,etime=,command="]))?;
    Ok(outlived_login(&String::from_utf8_lossy(&listed), String::from_utf8_lossy(&user).trim(), wanted))
}

fn outlived_login(listed: &str, user: &str, wanted: &str) -> bool {
    let own: Vec<(&str, &str)> = listed.lines().filter_map(|line| {
        let (_, rest) = line.trim_start().split_once(' ').filter(|(uid, _)| *uid == user)?;
        rest.trim_start().split_once(' ')
    }).collect();
    // `[[days-]hours:]minutes:seconds`, padded with zeros, so a longer one is always older.
    let age = |matches: &dyn Fn(&str) -> bool| {
        own.iter().filter(|(_, command)| matches(command.trim())).map(|(age, _)| (age.len(), *age)).max()
    };
    let login = age(&|command| command.contains("/loginwindow.app/"));
    login.is_some_and(|login| age(&|command| command.ends_with(wanted)) > Some(login))
}

pub fn interrupt(processes: &[u32]) -> Result<(), String> {
    run(Command::new("kill").arg("-INT").args(processes.iter().map(u32::to_string))).map(drop)
}

/// Runs `sift <command>` about a PR in its own process group, so it outlives the app.
pub fn run_sift(command: &str, what: &str, key: &PrKey, args: &[String]) -> Result<(), String> {
    fs::create_dir_all(paths::cache()).map_err(|e| e.to_string())?;
    let path = log_of(command, key);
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
    fn a_command_is_found_with_all_it_started() {
        let listed = "  1     0 /sbin/launchd\n 40    30 opencode run a\n 20     1 /a b/sift review o/r 7 opencode m\n 30    20 node x\n 50     1 /a b/sift review o/r 71 opencode m\n 60    50 opencode run b\n";
        for (wanted, found) in [("/a b/sift review o/r 7 ", &[20, 30, 40][..]), ("/a b/sift review o/r 71 ", &[50, 60]), ("/a b/sift visual o/r 7 ", &[])] {
            assert_eq!(family(listed, wanted), found, "{wanted}");
        }
    }

    #[test]
    fn a_process_older_than_the_login_is_from_an_earlier_one() {
        let login = "/System/Library/CoreServices/loginwindow.app/Contents/MacOS/loginwindow console";
        for (login_age, age, expected) in [
            ("24:18", "06:40", false),
            ("24:18", "24:19", true),
            ("24:18", "01:02:03", true),
            ("23:59:59", "04-17:12:00", true),
            ("09-00:00:00", "10-00:00:00", true),
            ("10-00:00:00", "09-00:00:00", false),
            ("01:02:03", "59:59", false),
        ] {
            let listed = format!("  501 {login_age:>11} {login}\n  501 {age:>11} /bin/opencode serve --service\n  502 20-00:00:00 {login}\n  502 30-00:00:00 /bin/opencode serve --service\n");
            assert_eq!(outlived_login(&listed, "501", "opencode serve --service"), expected, "{age} against {login_age}");
        }
        for unknown in [format!("501 24:18 {login}\n"), "501 24:18 /bin/opencode serve --service\n".into()] {
            assert!(!outlived_login(&unknown, "501", "opencode serve --service"), "{unknown}");
        }
    }

    #[test]
    fn commands_take_large_input_and_say_why_they_failed() {
        let big = "x".repeat(1 << 20);
        assert_eq!(run_with_input(Command::new("wc").arg("-c"), &big).map(|out| String::from_utf8_lossy(&out).trim().to_owned()), Ok((1 << 20).to_string()));
        let failing = |script: &str| [run(Command::new("sh").args(["-c", script])), run_verbose(Command::new("sh").args(["-c", script]), "")].map(Result::unwrap_err);
        assert_eq!(failing("echo first >&2; echo last >&2; exit 3"), ["last", "first\nlast"]);
        assert_eq!(failing("exit 3"), ["failed without a message", ""]);
    }
}
