//! Visual evidence for a PR: what unity's `visual-review` skill captured.
//!
//! A run on this machine is read from `<clone>/.reviews/<key>-visual/states.json`. Without one,
//! the block the skill writes into the PR description is parsed, so a colleague's run shows too.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::words;

/// Where the skill is, and where it saves its runs, in a clone.
pub const SKILL: &str = ".agents/skills/visual-review/SKILL.md";
const RUNS: &str = ".reviews";

const START: &str = "<!-- visual-review:start -->";
const END: &str = "<!-- visual-review:end -->";

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub enum Source {
    LocalRun,
    Description,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Run {
    pub source: Source,
    /// When a run on this machine was composed.
    pub at: Option<SystemTime>,
    pub headline: String,
    pub shots: Vec<Shot>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Shot {
    /// Names this capture, so a new one of the same state has to be looked at again.
    pub id: String,
    pub num: String,
    pub screen: String,
    pub state: String,
    pub verdict: Verdict,
    /// How to reach the state, what is wrong with it, and how it was captured.
    pub notes: Vec<String>,
    pub before: Option<Picture>,
    pub after: Option<Picture>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub enum Picture {
    File(PathBuf),
    Url(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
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

    /// Whether there is something for the reader to judge.
    pub fn needs_a_look(self) -> bool {
        !matches!(self, Verdict::Unchanged | Verdict::NotApplicable)
    }
}

impl Shot {
    pub fn needs_a_look(&self, looked: &BTreeSet<String>) -> bool {
        self.verdict.needs_a_look() && !looked.contains(&self.id)
    }

    pub fn name(&self) -> String {
        format!("{} › {}", self.screen, self.state)
    }
}

impl Run {
    /// Whether the screens show an older commit than `head`, which was pushed at `pushed`.
    pub fn is_older_than(&self, head: &str, pushed: Option<SystemTime>) -> bool {
        // The headline names the commit: "captured at `c9931e0`".
        let commit = self.headline.split(|c: char| !c.is_ascii_alphanumeric()).find(|word| word.len() >= 7 && word.chars().all(|c| c.is_ascii_hexdigit()) && word.contains(|c: char| c.is_ascii_digit()));
        match (commit, self.at, pushed) {
            (Some(commit), ..) if !head.is_empty() => !head.starts_with(commit) && !commit.starts_with(head),
            (_, Some(at), Some(pushed)) => at < pushed,
            _ => false,
        }
    }
}

fn is_on_screen(path: &str) -> bool {
    const SHOWN: [&str; 11] = ["tsx", "jsx", "css", "scss", "sass", "less", "vue", "svelte", "astro", "html", "svg"];
    const UNSEEN: [&str; 4] = [".test.", ".spec.", ".stories.", "__tests__/"];
    path.rsplit_once('.').is_some_and(|(_, extension)| SHOWN.contains(&extension)) && !UNSEEN.iter().any(|part| path.contains(part))
}

pub fn shows_on_screen(patch: &str) -> bool {
    patch.lines().filter_map(|line| line.strip_prefix("diff --git ")?.rsplit_once(" b/")).any(|(_, path)| is_on_screen(path))
}

/// The newest local run for this PR, else the run in its description.
pub fn find(clone: &Path, number: u64, branch: &str, description: &str) -> Option<Run> {
    local_run(clone, number, branch).or_else(|| from_description(description))
}

pub fn can_capture(clone: &Path) -> bool {
    clone.join(SKILL).exists()
}

pub fn is_captured_in(clone: &Path, picture: &Path) -> bool {
    picture.starts_with(clone.join(RUNS))
}

/// Whether a run for this PR finished composing its screens after `start`.
pub fn captured_since(clone: &Path, number: u64, start: SystemTime) -> bool {
    let states = clone.join(RUNS).join(reviewer_run(number)).join("states.json");
    fs::metadata(states).and_then(|states| states.modified()).is_ok_and(|written| written >= start)
}

/// The skill names reviewer runs after the PR.
fn reviewer_run(number: u64) -> String {
    format!("pr-{number}-visual")
}

fn local_run(clone: &Path, number: u64, branch: &str) -> Option<Run> {
    let reviews = clone.join(RUNS);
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
            Some((written, parse_states(&fs::read(path).ok()?, &dir, written)?))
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

fn parse_states(json: &[u8], dir: &Path, written: SystemTime) -> Option<Run> {
    let states: States = serde_json::from_slice(json).ok()?;
    let picture = |image: Option<StateImage>| image.map(|image| Picture::File(dir.join(image.src)));
    let run = written.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis();
    let shots = states.rows.into_iter().enumerate().map(|(i, row)| {
        let labelled = |label: &str, value: Option<String>| value.map(|value| format!("{label}{value}"));
        Shot {
            id: format!("{run}-{i}"),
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
    Some(Run { source: Source::LocalRun, at: Some(written), headline: states.headline, shots: shots.collect() })
}

/// Reads the skill's block in a PR description. Older runs hold one board image per screen,
/// newer ones a table row per state.
fn from_description(description: &str) -> Option<Run> {
    let block = description.split_once(START)?.1;
    let block = block.split_once(END).map_or(block, |(block, _)| block);
    let mut run = Run { source: Source::Description, at: None, headline: String::new(), shots: Vec::new() };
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
    Shot { id: url.clone(), screen: screen.into(), state: words::capitalized(shows), after: Some(Picture::Url(url)), ..Shot::default() }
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
    let (before, after) = (picture(before), picture(after));
    let id = match after.as_ref().or(before.as_ref()) {
        Some(Picture::Url(url)) => url.clone(),
        _ => format!("{screen} › {state}"),
    };
    Some(Shot {
        id,
        num: num.into(),
        screen: screen.into(),
        state: state.into(),
        verdict: lines.next().and_then(Verdict::parse).unwrap_or_default(),
        notes: lines.map(str::to_owned).collect(),
        before,
        after,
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
                id: format!("{ASSET}2"),
                num: "V4".into(), screen: "Products › Quantity".into(), state: "Today | tomorrow".into(), verdict: Verdict::NotHandled,
                notes: vec!["Blank grid".into()],
                before: Some(Picture::Url(format!("{ASSET}1"))), after: Some(Picture::Url(format!("{ASSET}2"))),
            },
            Shot {
                id: format!("{ASSET}3"),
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
    fn screens_are_older_than_a_later_commit() {
        let at = |seconds| Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds));
        for (headline, taken, head, pushed, older) in [
            ("captured at c9931e0", None, "c9931e0fffff", None, false),
            ("captured at c9931e0", None, "abc4567fffff", None, true),
            ("captured at c9931e0", at(1), "c9931e0fffff", at(2), false),
            ("3 screens changed", at(1), "abc4567fffff", at(2), true),
            ("3 screens changed", at(3), "abc4567fffff", at(2), false),
            ("the defaced screens", None, "abc4567fffff", at(2), false),
            ("captured at c9931e0", None, "", None, false),
        ] {
            let run = Run { source: Source::LocalRun, at: taken, headline: headline.into(), shots: vec![] };
            assert_eq!(run.is_older_than(head, pushed), older, "{headline} {taken:?} {head} {pushed:?}");
        }
    }

    #[test]
    fn only_changes_that_show_ask_for_screens() {
        for (path, shown) in [("src/Form.tsx", true), ("a/theme.css", true), ("src/Form.test.tsx", false), ("src/Form.stories.tsx", false), ("api/total.ts", false), ("README.md", false), ("Makefile", false)] {
            assert_eq!(shows_on_screen(&format!("diff --git a/{path} b/{path}\n+x\n")), shown, "{path}");
        }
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
            let dir = clone.join(RUNS).join(name);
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
