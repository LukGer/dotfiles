//! Runs OpenCode, and reads its headless JSON stream.
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::process::{is_from_earlier_login, run, run_with_input};

const DETAIL_KEYS: [&str; 7] = ["specialist", "description", "title", "path", "command", "pattern", "code"];

pub fn models() -> Result<Vec<String>, String> {
    let listed = run(Command::new("opencode").arg("models"))?;
    Ok(String::from_utf8_lossy(&listed).split_whitespace().map(str::to_owned).collect())
}

/// Restarts the background service if it is left from an earlier login.
pub fn renew_service() -> Result<(), String> {
    if is_from_earlier_login("opencode serve --service")? {
        run(Command::new("opencode").args(["service", "restart"]))?;
    }
    Ok(())
}

/// `opencode run` of an agent in `dir`, with `PWD` following as it does after a shell's `cd`. Its
/// message is still to be added, as the last argument or on stdin.
pub fn agent(dir: &Path, name: &str, model: &str) -> Command {
    let mut command = Command::new("opencode");
    command.current_dir(dir).env("PWD", dir).args(["run", "--format", "json", "--agent", name, "--model", model]);
    command
}

/// What an agent said in one turn, and the session to continue it in.
#[derive(Debug, Default, PartialEq)]
pub struct Reply {
    pub session: Option<String>,
    pub texts: Vec<String>,
}

pub fn ask(command: &mut Command, input: &str) -> Result<Reply, String> {
    reply(&run_with_input(command, input)?)
}

fn reply(events: &[u8]) -> Result<Reply, String> {
    let mut reply = Reply::default();
    for event in String::from_utf8_lossy(events).lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        reply.session = event["sessionID"].as_str().map(str::to_owned).or(reply.session);
        match read(&event) {
            Some(Ok(Event::Text(text))) => reply.texts.push(text),
            Some(Err(error)) => return Err(format!("OpenCode: {error}")),
            _ => {}
        }
    }
    Ok(reply)
}

/// Runs OpenCode to its end, printing what a person wants to see of its events, which `on_event`
/// gets too.
pub fn follow(command: &mut Command, mut on_event: impl FnMut(Event)) -> Result<(), String> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).spawn().map_err(|e| format!("opencode: {e}"))?;
    on_event(Event::Started(child.id()));
    let mut out = std::io::stdout();
    let mut error = None;
    for line in BufReader::new(child.stdout.take().expect("piped stdout")).split(b'\n').map_while(Result::ok) {
        match render(&String::from_utf8_lossy(&line), &mut out) {
            Some(Ok(event)) => on_event(event),
            Some(Err(message)) => error = Some(message),
            None => {}
        }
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

#[derive(Debug, PartialEq)]
pub enum Event {
    /// OpenCode runs, as this process.
    Started(u32),
    Text(String),
    Tool { name: String, detail: String, output: String },
}

/// What one event says, or the error it reports.
fn read(event: &Value) -> Option<Result<Event, String>> {
    let part = &event["part"];
    match event["type"].as_str()? {
        "text" => Some(Ok(Event::Text(part["text"].as_str().unwrap_or_default().to_owned()))),
        "tool_use" => {
            let (tool, state) = (part["tool"].as_str().unwrap_or("tool"), &part["state"]);
            let output = [&state["error"], &state["output"]].into_iter().find_map(Value::as_str).unwrap_or_default();
            Some(Ok(Event::Tool { name: tool.to_owned(), detail: detail(&state["input"]), output: output.to_owned() }))
        }
        "error" => {
            let error = &event["error"];
            let message = [error, &error["message"], &error["data"]["message"]].into_iter().find_map(|message| message.as_str().filter(|m| !m.is_empty()));
            Some(Err(message.unwrap_or("OpenCode reported an error").to_owned()))
        }
        _ => None,
    }
}

/// Writes what a person wants to see of one line of the stream, and returns what it says.
fn render(line: &str, out: &mut impl Write) -> Option<Result<Event, String>> {
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        let _ = writeln!(out, "{line}");
        return None;
    };
    let said = read(&event);
    let _ = match &said {
        Some(Ok(Event::Text(text))) => writeln!(out, "{text}"),
        Some(Ok(Event::Tool { name, detail, .. })) => writeln!(out, "\n{name}: {detail}"),
        _ => Ok(()),
    };
    let _ = out.flush();
    said
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_render_text_tools_and_provider_errors() {
        let long = "x".repeat(120);
        let tool = |name: &str, detail: &str, output: &str| Some(Ok(Event::Tool { name: name.into(), detail: detail.into(), output: output.into() }));
        let cases = [
            (json!({"type": "text", "part": {"text": "Reading"}}), "Reading\n".to_owned(), Some(Ok(Event::Text("Reading".into())))),
            (json!({"type": "reasoning", "part": {"text": "Thinking"}}), String::new(), None),
            (json!({"type": "tool_use", "part": {"tool": "subagent", "state": {"input": {"description": "Security pass"}, "output": "ok"}}}), "\nsubagent: Security pass\n".to_owned(), tool("subagent", "Security pass", "ok")),
            (json!({"type": "tool_use", "part": {"tool": "shell", "state": {"input": {"title": "", "command": format!("{long}\nmore")}}}}), format!("\nshell: {}…\n", &long[..100]), tool("shell", &format!("{}…", &long[..100]), "")),
            (json!({"type": "tool_use", "part": {"state": {"input": {"line": 3}}}}), "\ntool: \n".to_owned(), tool("tool", "", "")),
            (json!({"type": "error", "error": {"message": "Token expired"}}), String::new(), Some(Err("Token expired".into()))),
            (json!({"type": "error", "error": {"data": {"message": "Unavailable"}}}), String::new(), Some(Err("Unavailable".into()))),
            (json!({"type": "error", "error": {}}), String::new(), Some(Err("OpenCode reported an error".into()))),
        ];
        for (event, printed, said) in cases {
            let mut out = Vec::new();
            assert_eq!(render(&event.to_string(), &mut out), said, "{event}");
            assert_eq!(String::from_utf8(out).unwrap(), printed, "{event}");
        }
    }

    #[test]
    fn a_line_that_is_not_json_passes_through() {
        let mut out = Vec::new();
        assert_eq!(render("Fatal: no model", &mut out), None);
        assert_eq!(out, b"Fatal: no model\n");
    }

    #[test]
    fn a_reply_holds_the_texts_and_the_session() {
        let text = |word: &str| format!(r#"{{"sessionID": "ses_new", "type": "text", "part": {{"text": "{word}"}}}}"#);
        for (events, expected) in [
            (format!("{}\nnot json\n{}", text("First"), text("Second")), Ok(Reply { session: Some("ses_new".into()), texts: vec!["First".into(), "Second".into()] })),
            (r#"{"type": "text", "part": {"text": "Hi"}}"#.into(), Ok(Reply { session: None, texts: vec!["Hi".into()] })),
            (r#"{"type": "error", "error": "quota"}"#.into(), Err("OpenCode: quota".into())),
            (String::new(), Ok(Reply::default())),
        ] {
            assert_eq!(reply(events.as_bytes()), expected, "{events}");
        }
    }
}
