//! Runs a command in a new Rex, Ghostty or Terminal.app window.
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::commands::run_with_input;

const REX: &str = r#"on run {cmd, cwd, pathEnv}
  tell application "Rex"
    new session at cwd running cmd
    activate
  end tell
end run
"#;
const GHOSTTY: &str = r#"on run {cmd, cwd, pathEnv}
  tell application "Ghostty"
    set cfg to new surface configuration
    set command of cfg to cmd
    set initial working directory of cfg to cwd
    set environment variables of cfg to {pathEnv}
    new window with configuration cfg
  end tell
end run
"#;
const TERMINAL: &str = r#"on run {cmd, cwd, pathEnv}
  tell application "Terminal"
    do script "cd " & quoted form of cwd & " && " & cmd
    activate
  end tell
end run
"#;

/// Opens a window that runs `command` in `dir`.
pub fn open(command: &[&str], dir: &Path) -> Result<(), String> {
    let installed = |app: &str| [PathBuf::from("/Applications"), env::home_dir().unwrap_or_default().join("Applications")].iter().any(|dir| dir.join(app).is_dir());
    let script = script(&env::var("TERM_PROGRAM").unwrap_or_default(), env::var_os("REX_BLOCK").is_some(), installed);
    let command = command.iter().map(|word| quoted(word)).collect::<Vec<_>>().join(" ");
    let path = format!("PATH={}", env::var("PATH").unwrap_or_default());
    run_with_input(Command::new("osascript").args(["-", &command]).arg(dir).arg(path), script).map(drop)
}

/// The script for the terminal Sift was started from, else for the best one installed.
fn script(program: &str, in_rex: bool, installed: impl Fn(&str) -> bool) -> &'static str {
    match program {
        "rex" => REX,
        "tmux" if in_rex => REX,
        "ghostty" => GHOSTTY,
        _ if installed("Rex.app") => REX,
        _ if installed("Ghostty.app") => GHOSTTY,
        _ => TERMINAL,
    }
}

/// `word` as one word of a shell command.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_terminal_you_are_in_comes_before_the_ones_installed() {
        for (program, in_rex, installed, expected) in [
            ("rex", false, &[][..], REX),
            ("tmux", true, &["Ghostty.app"], REX),
            ("tmux", false, &["Ghostty.app"], GHOSTTY),
            ("ghostty", false, &["Rex.app"], GHOSTTY),
            ("", false, &["Rex.app", "Ghostty.app"], REX),
            ("Apple_Terminal", false, &[], TERMINAL),
        ] {
            assert_eq!(script(program, in_rex, |app| installed.contains(&app)), expected, "{program} {in_rex} {installed:?}");
        }
    }

    #[test]
    fn words_survive_the_shell() {
        for word in ["/visual-review 42", "it's $HOME `x` \"y\"", ""] {
            let out = Command::new("sh").arg("-c").arg(format!("printf %s {}", quoted(word))).output().unwrap();
            assert_eq!(String::from_utf8(out.stdout).unwrap(), word);
        }
    }
}
