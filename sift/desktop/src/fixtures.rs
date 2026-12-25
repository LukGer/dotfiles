//! Kind and unkind data to look at the window with, in debug builds only:
//! `cargo run -- --data worst`. It has no server, so nothing outside is run.
use std::collections::HashMap;
use std::path::Path;
use std::time::SystemTime;

use chrono::{Duration, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::inbox::{Row, Update};
use crate::packet::Shown;
use crate::pr::PrKey;
use crate::protocol::{Dossier, Event, Screens};
use crate::store::{Findings, Meta, Review, Running};
use crate::visual;
use crate::visual_run::{Log, Status};

pub const SETS: [(&str, &str); 5] = [("demo", "Demo data"), ("worst", "Worst case"), ("empty", "Empty"), ("one", "One"), ("huge", "1,000 rows")];

/// The set that `--data` asks for.
pub fn wanted() -> Option<usize> {
    let args = rune::extra_args();
    let name = args.get(args.iter().position(|arg| arg == "--data")? + 1)?;
    SETS.iter().position(|(set, _)| set == name)
}

pub fn read(set: usize) -> Value {
    let mut data: Value = match SETS[set].0 {
        "demo" => serde_json::from_str(include_str!("../fixtures/demo.json")),
        "worst" => serde_json::from_str(include_str!("../fixtures/worst.json")),
        "one" => serde_json::from_str(include_str!("../fixtures/one.json")),
        "huge" => Ok(huge()),
        _ => Ok(json!({"rows": []})),
    }
    .expect("a fixture is JSON");
    fill_in(&mut data);
    data
}

/// What `opencode models` would list.
pub fn models(set: usize) -> Vec<String> {
    let listed: &[&str] = match SETS[set].0 {
        "empty" => &[],
        "one" => &["claude-agent/opus"],
        "worst" => &["a/b", "openrouter/some-very-long-organisation-name/an-experimental-model-with-an-unreasonably-long-identifier-20261222-preview"],
        _ => &["claude-agent/fable", "claude-agent/haiku", "claude-agent/opus", "claude-agent/sonnet", "openai/gpt-6.3-astra", "openai/gpt-6.3-astra-fast"],
    };
    let copies = if SETS[set].0 == "huge" { 100 } else { 1 };
    (0..copies).flat_map(|i| listed.iter().map(move |model| if i == 0 { (*model).to_owned() } else { format!("{model}-{i}") })).collect()
}

fn huge() -> Value {
    let mut data: Value = serde_json::from_str(include_str!("../fixtures/demo.json")).expect("the demo is JSON");
    let first = data["rows"][0].clone();
    data["rows"] = (0..1000)
        .map(|i| {
            let mut row = first.clone();
            row["pr"]["Number"] = json!(i + 7);
            row
        })
        .collect();
    let review = &mut data["reviews"][0];
    let finding = review["findings"]["findings"][0].clone();
    review["findings"]["findings"] = vec![finding; 300].into();
    let file = review["diff"].as_str().unwrap_or_default().to_owned();
    review["diff"] = (0..1000).map(|i| file.replace("total.ts", &format!("total-{i}.ts"))).collect::<String>().into();
    data
}

/// `ago:90` is 90 minutes ago, `fixture:a.png` a picture next to the fixtures.
fn fill_in(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(fill_in),
        Value::Object(fields) => fields.values_mut().for_each(fill_in),
        Value::String(text) => {
            if let Some(minutes) = text.strip_prefix("ago:").and_then(|minutes| minutes.parse().ok()) {
                *text = (Utc::now() - Duration::minutes(minutes)).to_rfc3339();
            } else if let Some(file) = text.strip_prefix("fixture:") {
                *text = format!("{}/fixtures/code/unity/.reviews/pr-7-visual/{file}", env!("CARGO_MANIFEST_DIR"));
            }
        }
        _ => {}
    }
}

/// What the server would say.
pub fn events(data: &Value) -> Vec<Event> {
    let list = |name: &str| data[name].as_array().cloned().unwrap_or_default();
    let rows: Vec<Row> = serde_json::from_value(data["rows"].clone()).expect("a fixture has inbox rows");
    let reviews = reviews(data);
    let dossiers = rows.iter().map(|row| {
        let key = row.key();
        let clone = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/code").join(key.repo_name());
        let run = visual::find(&clone, key.number, &row.pr.branch, &row.pr.body);
        let screens = Screens { run, can_capture: visual::can_capture(&clone), ..Screens::default() };
        // Reviews are listed the newest first, and the fixtures list them the oldest first.
        Event::Pr(Dossier { reviews: reviews.iter().rev().filter(|review| review.meta.key == key).cloned().collect(), key, screens })
    });
    let running = list("running").iter().map(|run| {
        let passes = serde_json::from_value::<Vec<String>>(run["passes"].clone()).unwrap_or_default();
        (key_of(run), Running { model: "claude-agent/opus#high".into(), passes: passes.into_iter().map(|pass| (pass, false)).collect(), tools: 0 })
    }).collect();
    let captures = list("visual").iter().map(|run| {
        let said = run["said"].as_str().unwrap_or_default();
        let log = Log { lines: said.lines().map(str::to_owned).enumerate().collect() };
        (key_of(run), if run["running"] == true { Status::Running(log) } else { Status::Waiting(said.into()) })
    }).collect();
    let inbox = Update { error: data["error"].as_str().unwrap_or_default().into(), reloaded: true, rows: Some(rows.clone()), ..Update::default() };
    dossiers.chain([Event::Running(running), Event::Captures(captures), Event::Inbox(inbox)]).collect()
}

fn key_of(run: &Value) -> PrKey {
    PrKey::deserialize(run).expect("a fixture names its PR")
}

fn reviews(data: &Value) -> Vec<Review> {
    data["reviews"].as_array().into_iter().flatten().enumerate().map(|(i, review)| Review {
        id: i.to_string(),
        meta: Meta::deserialize(&review["meta"]).expect("a fixture names its PR"),
        findings: Findings::deserialize(&review["findings"]).expect("a fixture has findings"),
        saved_at: Some(SystemTime::now()),
        ..Review::default()
    }).collect()
}

/// What the agents read, by review.
pub fn packets(data: &Value) -> HashMap<String, Shown> {
    let text = |review: &Value, field: &str| review[field].as_str().unwrap_or_default().to_owned();
    data["reviews"].as_array().into_iter().flatten().enumerate()
        .map(|(i, review)| (i.to_string(), Shown { description: text(review, "description"), diff: text(review, "diff") })).collect()
}
