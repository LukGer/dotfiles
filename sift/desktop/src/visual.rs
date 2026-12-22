//! Visual evidence for a PR: what unity's `visual-review` skill captured.
//!
//! A run on this machine is read from `<clone>/.reviews/<key>-visual/states.json`. Without one,
//! the block the skill writes into the PR description is parsed, so a colleague's run shows too.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;

const START: &str = "<!-- visual-review:start -->";
const END: &str = "<!-- visual-review:end -->";

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    LocalRun,
    Description,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub source: Source,
    pub headline: String,
    pub shots: Vec<Shot>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shot {
    pub num: String,
    pub screen: String,
    pub state: String,
    pub verdict: Verdict,
    /// How to reach the state, what is wrong with it, and how it was captured.
    pub notes: Vec<String>,
    pub before: Option<Picture>,
    pub after: Option<Picture>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    File(PathBuf),
    Url(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Verdict {
    /// Board images carry their verdicts in the picture.
    #[default]
    Unstated,
    Shown,
    Changed,
    New,
    Unchanged,
    NeedsWork,
    NotHandled,
    NotApplicable,
}

impl Verdict {
    fn parse(label: &str) -> Option<Verdict> {
        let label = label.to_lowercase().replace('-', " ");
        // Authors append remarks: "Shown (retaken at `c9931e0`)".
        [
            ("not applicable", Verdict::NotApplicable),
            ("not handled", Verdict::NotHandled),
            ("needs work", Verdict::NeedsWork),
            ("unchanged", Verdict::Unchanged),
            ("changed", Verdict::Changed),
            ("shown", Verdict::Shown),
            ("new", Verdict::New),
        ]
        .into_iter()
        .find_map(|(name, verdict)| label.starts_with(name).then_some(verdict))
    }

    pub fn label(self) -> &'static str {
        match self {
            Verdict::Unstated => "Verdict in image",
            Verdict::Shown => "Shown",
            Verdict::Changed => "Changed",
            Verdict::New => "New",
            Verdict::Unchanged => "Unchanged",
            Verdict::NeedsWork => "Needs work",
            Verdict::NotHandled => "Not handled",
            Verdict::NotApplicable => "Not applicable",
        }
    }

    pub fn needs_attention(self) -> bool {
        matches!(self, Verdict::NeedsWork | Verdict::NotHandled)
    }
}

/// The newest local run for this PR, else the run in its description.
pub fn find(clone: &Path, number: u64, branch: &str, description: &str) -> Option<Run> {
    local_run(clone, number, branch).or_else(|| from_description(description))
}

/// Whether a run for this PR finished composing its screens after `start`.
pub fn captured_since(clone: &Path, number: u64, start: SystemTime) -> bool {
    let states = clone.join(".reviews").join(reviewer_run(number)).join("states.json");
    fs::metadata(states).and_then(|states| states.modified()).is_ok_and(|written| written >= start)
}

/// The skill names reviewer runs after the PR.
fn reviewer_run(number: u64) -> String {
    format!("pr-{number}-visual")
}

fn local_run(clone: &Path, number: u64, branch: &str) -> Option<Run> {
    let reviews = clone.join(".reviews");
    // The skill names author runs after the branch's last segment.
    let mut names = vec![reviewer_run(number)];
    if let Some(last) = branch.rsplit('/').next().filter(|last| !last.is_empty()) {
        names.push(format!("local-{last}-visual"));
    }
    names
        .into_iter()
        .map(|name| reviews.join(name))
        .filter_map(|dir| {
            let path = dir.join("states.json");
            let written = fs::metadata(&path).and_then(|m| m.modified()).ok()?;
            Some((written, parse_states(&fs::read(path).ok()?, &dir)?))
        })
        .max_by_key(|(written, _)| *written)
        .map(|(_, run)| run)
}

#[derive(Deserialize)]
struct States {
    #[serde(default)]
    headline: String,
    rows: Vec<StateRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StateRow {
    #[serde(default)]
    num: String,
    screen: String,
    state: String,
    viewport: Option<String>,
    verdict: String,
    note: Option<String>,
    reason: Option<String>,
    rule: Option<String>,
    to_see: Option<String>,
    captured_by: Option<String>,
    before: Option<StateImage>,
    after: Option<StateImage>,
}

#[derive(Deserialize)]
struct StateImage {
    src: String,
}

fn parse_states(json: &[u8], dir: &Path) -> Option<Run> {
    let states: States = serde_json::from_slice(json).ok()?;
    let picture = |image: Option<StateImage>| image.map(|image| Picture::File(dir.join(image.src)));
    let shots = states.rows.into_iter().map(|row| {
        let labelled = |label: &str, value: Option<String>| value.map(|value| format!("{label}{value}"));
        Shot {
            num: row.num,
            screen: row.screen,
            state: match row.viewport.as_deref() {
                None | Some("desktop") => row.state,
                Some(viewport) => format!("{} ({viewport})", row.state),
            },
            verdict: Verdict::parse(&row.verdict).unwrap_or_default(),
            notes: [row.note, row.reason, labelled("Rule: ", row.rule), labelled("To see it: ", row.to_see), labelled("Captured by: ", row.captured_by)]
                .into_iter()
                .flatten()
                .collect(),
            before: picture(row.before),
            after: picture(row.after),
        }
    });
    Some(Run { source: Source::LocalRun, headline: states.headline, shots: shots.collect() })
}

/// Reads the skill's block in a PR description. Older runs hold one board image per screen,
/// newer ones a table row per state.
pub fn from_description(description: &str) -> Option<Run> {
    let block = description.split_once(START)?.1;
    let block = block.split_once(END).map_or(block, |(block, _)| block);
    let mut run = Run { source: Source::Description, headline: String::new(), shots: Vec::new() };
    let mut screen = String::new();
    for line in block.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if run.headline.is_empty() {
            run.headline = line.replace('`', "");
        } else if let Some(title) = line.strip_prefix("**").and_then(|rest| rest.strip_suffix("**")) {
            screen = title.into();
        } else if line.starts_with('|') {
            run.shots.extend(table_row(line, &screen));
        } else if let Some((alt, url)) = image(line) {
            run.shots.push(board(&alt, url));
        }
    }
    (!run.shots.is_empty()).then_some(run)
}

/// A board's alt text names its screen and what it shows: "Form: before and after".
fn board(alt: &str, url: String) -> Shot {
    let (screen, shows) = alt.rsplit_once(": ").unwrap_or((alt, "board"));
    let mut letters = shows.chars();
    let state = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
    Shot { screen: screen.into(), state, after: Some(Picture::Url(url)), ..Shot::default() }
}

fn table_row(line: &str, screen: &str) -> Option<Shot> {
    let cells = cells(line);
    let [state, before, after] = cells.as_slice() else { return None };
    let mut lines = state.split("<br>").map(str::trim);
    let name = lines.next()?.strip_prefix("**")?.strip_suffix("**")?;
    let (num, state) = match name.split_once(' ') {
        Some((num, rest)) if num.strip_prefix('V').is_some_and(|n| n.parse::<u32>().is_ok()) => (num, rest),
        _ => ("", name),
    };
    let picture = |cell: &str| image(cell).map(|(_, url)| Picture::Url(url));
    Some(Shot {
        num: num.into(),
        screen: screen.into(),
        state: state.into(),
        verdict: lines.next().and_then(Verdict::parse).unwrap_or_default(),
        notes: lines.map(str::to_owned).collect(),
        before: picture(before),
        after: picture(after),
    })
}

/// The cells of a table row, whose text may hold escaped pipes.
fn cells(line: &str) -> Vec<String> {
    const ESCAPED: &str = "\u{0}";
    let line = line.replace("\\|", ESCAPED);
    line.trim_matches('|').split('|').map(|cell| cell.trim().replace(ESCAPED, "|")).collect()
}

/// The alt text and URL of the first markdown image in `text`.
fn image(text: &str) -> Option<(String, String)> {
    let (alt, rest) = text.split_once("![")?.1.split_once("](")?;
    let url = rest.split_once(')')?.0;
    url.starts_with("https://").then(|| (alt.into(), url.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSET: &str = "https://github.com/user-attachments/assets/";

    fn block(body: &str) -> String {
        format!("intro\n{START}\n\nVisual review, captured at `abc`.\n\n{body}\n\n{END}\n![after the block](https://x/y)")
    }

    #[test]
    fn reads_a_table_row_per_state() {
        let body = format!(
            "**Products › Quantity**\n\n| State | Before | After |\n| --- | --- | --- |\n\
             | **V4 Today \\| tomorrow**<br>Not handled<br>Blank grid | ![Before: x]({ASSET}1) | ![After: x]({ASSET}2) |\n\
             | **V5 Dialog**<br>Shown (retaken at `c9`)<br>To see it: Save. | After only | ![After: y]({ASSET}3) |"
        );
        let run = from_description(&block(&body)).unwrap();
        assert_eq!(run.headline, "Visual review, captured at abc.");
        assert_eq!(run.shots, [
            Shot {
                num: "V4".into(), screen: "Products › Quantity".into(), state: "Today | tomorrow".into(), verdict: Verdict::NotHandled,
                notes: vec!["Blank grid".into()],
                before: Some(Picture::Url(format!("{ASSET}1"))), after: Some(Picture::Url(format!("{ASSET}2"))),
            },
            Shot {
                num: "V5".into(), screen: "Products › Quantity".into(), state: "Dialog".into(), verdict: Verdict::Shown,
                notes: vec!["To see it: Save.".into()],
                before: None, after: Some(Picture::Url(format!("{ASSET}3"))),
            },
        ]);
    }

    #[test]
    fn reads_a_board_per_screen() {
        let run = from_description(&block(&format!("**Form: before and after**\n\n![Form: before and after]({ASSET}1)\n\n<details>\n\n![Form: states]({ASSET}2)\n</details>"))).unwrap();
        let read: Vec<_> = run.shots.iter().map(|s| (s.screen.as_str(), s.state.as_str(), s.verdict)).collect();
        assert_eq!(read, [("Form", "Before and after", Verdict::Unstated), ("Form", "States", Verdict::Unstated)]);
    }

    #[test]
    fn descriptions_without_pictures_have_no_run() {
        for text in ["", "no block", &block("No state needs attention.")] {
            assert_eq!(from_description(text), None);
        }
    }

    #[test]
    fn a_local_run_wins_over_the_description() {
        let clone = std::env::temp_dir().join(format!("sift-visual-{}", std::process::id()));
        for (name, number, branch) in [("pr-7-visual", 7, "me/topic"), ("local-topic-visual", 8, "me/topic")] {
            let dir = clone.join(".reviews").join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("states.json"), r#"{"headline":"1 screen changed","rows":[{"num":"V1","screen":"Users","state":"Empty","viewport":"mobile","verdict":"needs-work","note":null,"toSee":"Open Users","before":null,"after":{"src":"raw/a.png"}}]}"#).unwrap();
            let run = find(&clone, number, branch, &block(&format!("![x]({ASSET}1)"))).unwrap();
            assert_eq!(run.source, Source::LocalRun);
            let shot = &run.shots[0];
            assert_eq!((shot.state.as_str(), shot.verdict), ("Empty (mobile)", Verdict::NeedsWork));
            assert_eq!(shot.after, Some(Picture::File(dir.join("raw/a.png"))));
            assert_eq!(shot.notes, ["To see it: Open Users"]);
            fs::remove_dir_all(&clone).unwrap();
        }
    }
}
