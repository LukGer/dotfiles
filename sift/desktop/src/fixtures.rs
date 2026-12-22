//! Kind and unkind data to look at the window with, in debug builds only:
//! `cargo run -- --data worst`. It lives in a temporary store, and nothing outside is run.
use std::fs;
use std::path::PathBuf;

use chrono::{Duration, Utc};
use rune::{El, Tx, row};
use rune_kit::{Kit, SegmentedControl};
use serde_json::{Value, json};

use crate::app::App;
use crate::store::PrKey;
use crate::visual_run;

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
    let write = |name: String, text: String| fs::write(dir.join(name), text).expect("the temporary directory is writable");
    for (i, review) in data["reviews"].as_array().into_iter().flatten().enumerate() {
        let text = |field: &str| review[field].as_str().unwrap_or_default();
        write(format!("{i}.json"), review["meta"].to_string());
        write(format!("{i}.findings"), review["findings"].to_string());
        write(format!("{i}.md"), "review".into());
        write(format!("{i}.packet.md"), format!("# t\n## Description\n{}\n## Commits\n\n## Diff\n```diff\n{}```\n", text("description"), text("diff")));
    }
    for (i, run) in data["running"].as_array().into_iter().flatten().enumerate() {
        write(format!("run-{i}.json"), json!({"repo": run["repo"], "pr": run["pr"], "model": "claude-agent/opus#high"}).to_string());
        let passes = run["passes"].as_array().into_iter().flatten();
        write(format!("run-{i}.progress"), passes.map(|label| json!({"kind": "agent_start", "label": label}).to_string() + "\n").collect());
    }
    for run in data["visual"].as_array().into_iter().flatten() {
        let key = PrKey::new(run["repo"].as_str().unwrap_or_default(), run["pr"].as_u64().unwrap_or_default());
        visual_run::pretend(&dir, &key, run["said"].as_str().unwrap_or_default(), run["running"] == true);
    }
    dir
}

pub fn switch(set: usize, k: &Kit) -> El {
    let labels = SETS.map(|(_, label)| label);
    let sets = SegmentedControl::new(&labels, Some(set)).key("data").label("Data").fit().on_pick(|app: &mut App, set, _: &mut Tx| app.show_fixture(set)).build(k);
    row().key("data-switch").w_full().h(40.0).center().fill(k.c.layer_01).child(sets)
}
