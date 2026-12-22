//! Runs OpenCode, and renders V2's headless JSON stream into a review's log.
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

const DETAIL_KEYS: [&str; 7] = ["specialist", "description", "title", "path", "command", "pattern", "code"];

/// `opencode`, run in `dir`, with `PWD` following as it does after a shell's `cd`.
pub fn command(dir: &Path) -> Command {
    let mut command = Command::new("opencode");
    command.current_dir(dir).env("PWD", dir);
    command
}

/// Runs OpenCode to its end, printing what a person wants to see of its events.
pub fn render_run(command: &mut Command) -> Result<(), String> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).spawn().map_err(|e| format!("opencode: {e}"))?;
    let mut out = std::io::stdout();
    let mut error = None;
    for line in BufReader::new(child.stdout.take().expect("piped stdout")).split(b'\n').map_while(Result::ok) {
        error = render(&String::from_utf8_lossy(&line), &mut out).or(error);
    }
    let status = child.wait().map_err(|e| format!("opencode: {e}"))?;
    match error {
        Some(error) => Err(error),
        None if status.success() => Ok(()),
        None => Err(format!("opencode: {status}")),
    }
}

fn given(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(given) => *given,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

/// The first line of the most telling argument of a tool call, cut to 100 characters.
fn detail(args: &Value) -> String {
    let value = DETAIL_KEYS.iter().map(|key| &args[key]).find(|value| given(value)).map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_owned)).unwrap_or_default();
    let first = value.trim().lines().next().unwrap_or_default();
    if first.chars().count() > 100 { format!("{}…", first.chars().take(100).collect::<String>()) } else { first.to_owned() }
}

/// Writes what a person wants to see of one event, and returns the error it reports, if any.
fn render(line: &str, out: &mut impl Write) -> Option<String> {
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        let _ = writeln!(out, "{line}");
        return None;
    };
    let part = &event["part"];
    match event["type"].as_str() {
        Some("text") => {
            let _ = writeln!(out, "{}", part["text"].as_str().unwrap_or_default());
        }
        Some("tool_use") => {
            let _ = writeln!(out, "\n{}: {}", part["tool"].as_str().unwrap_or("tool"), detail(&part["state"]["input"]));
        }
        Some("error") => {
            let error = &event["error"];
            let message = [&error["message"], &error["data"]["message"]].into_iter().find_map(|message| message.as_str().filter(|m| !m.is_empty()));
            return Some(message.unwrap_or("OpenCode reported an error").to_owned());
        }
        _ => {}
    }
    let _ = out.flush();
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_render_text_tools_and_provider_errors() {
        let long = "x".repeat(120);
        let cases = [
            (json!({"type": "text", "part": {"text": "Reading"}}), "Reading\n".to_owned(), None),
            (json!({"type": "reasoning", "part": {"text": "Thinking"}}), String::new(), None),
            (json!({"type": "tool_use", "part": {"tool": "subagent", "state": {"input": {"description": "Security pass"}}}}), "\nsubagent: Security pass\n".to_owned(), None),
            (json!({"type": "tool_use", "part": {"tool": "shell", "state": {"input": {"title": "", "command": format!("{long}\nmore")}}}}), format!("\nshell: {}…\n", &long[..100]), None),
            (json!({"type": "tool_use", "part": {"state": {"input": {"line": 3}}}}), "\ntool: \n".to_owned(), None),
            (json!({"type": "error", "error": {"message": "Token expired"}}), String::new(), Some("Token expired")),
            (json!({"type": "error", "error": {"data": {"message": "Unavailable"}}}), String::new(), Some("Unavailable")),
            (json!({"type": "error", "error": {}}), String::new(), Some("OpenCode reported an error")),
        ];
        for (event, printed, error) in cases {
            let mut out = Vec::new();
            assert_eq!(render(&event.to_string(), &mut out).as_deref(), error, "{event}");
            assert_eq!(String::from_utf8(out).unwrap(), printed, "{event}");
        }
    }

    #[test]
    fn a_line_that_is_not_json_passes_through() {
        let mut out = Vec::new();
        assert_eq!(render("Fatal: no model", &mut out), None);
        assert_eq!(out, b"Fatal: no model\n");
    }
}
