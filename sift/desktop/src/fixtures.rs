//! Kind and unkind data to look at the window with, in debug builds only:
//! `cargo run -- --data worst`. It lives in a temporary store, and nothing outside is run.
use std::fs;
use std::path::PathBuf;

use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::pr::PrKey;
use crate::store::{Meta, Saved};
use crate::{packet, visual_run};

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

/// Writes the set's reviews as Sift saves them.
pub fn store(data: &Value) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sift-fixtures-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("the temporary directory is writable");
    // Reviews are listed the newest first, and the fixtures list them the oldest first.
    let mut second = 0;
    let mut saved = |meta: Meta| {
        second += 1;
        let saved = Saved::new(&dir, meta, DateTime::from_timestamp(second, 0).expect("a second of 1970").naive_utc(), "fixture");
        saved.save_meta().expect("the temporary directory is writable");
        saved
    };
    let write = |file: PathBuf, text: String| fs::write(file, text).expect("the temporary directory is writable");
    for review in data["reviews"].as_array().into_iter().flatten() {
        let text = |field: &str| review[field].as_str().unwrap_or_default();
        let saved = saved(Meta::deserialize(&review["meta"]).expect("a fixture names its PR"));
        write(saved.findings_file(), review["findings"].to_string());
        write(saved.review_file(), "review".into());
        write(saved.packet_file(), packet::pretend(text("description"), text("diff")));
    }
    for run in data["running"].as_array().into_iter().flatten() {
        let saved = saved(Meta { key: PrKey::deserialize(run).expect("a fixture names its PR"), model: "claude-agent/opus#high".into(), ..Meta::default() });
        let passes = run["passes"].as_array().into_iter().flatten();
        std::mem::forget(saved.hold());
        write(saved.progress_file(), passes.map(|label| json!({"kind": "agent_start", "label": label}).to_string() + "\n").collect());
    }
    for run in data["visual"].as_array().into_iter().flatten() {
        let key = PrKey::deserialize(run).expect("a fixture names its PR");
        visual_run::pretend(&dir, &key, run["said"].as_str().unwrap_or_default(), run["running"] == true);
    }
    dir
}
