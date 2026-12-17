//! The few lines of a diff that a finding is about.
use rune_kit::diff::{FileDiff, Line, Side};

const CONTEXT: usize = 4;
const LONGEST: usize = 18;

/// `file` cut down to new lines `first` to `last` and their surroundings, when one hunk shows them.
pub fn around(file: &FileDiff, first: u32, last: u32) -> Option<FileDiff> {
    let at = |lines: &[Line], number: u32| lines.iter().position(|line| line.new == Some(number));
    let (hunk, end) = file.hunks.iter().find_map(|hunk| Some((hunk, at(&hunk.lines, last)?)))?;
    let start = at(&hunk.lines, first).unwrap_or(end);
    let to = (end + CONTEXT + 1).min(hunk.lines.len());
    let from = start.saturating_sub(CONTEXT).max(to.saturating_sub(LONGEST));

    let mut cut = hunk.clone();
    cut.lines = hunk.lines[from..to].to_vec();
    for line in &mut cut.lines {
        line.pair = line.pair.and_then(|pair| pair.checked_sub(from)).filter(|pair| *pair < to - from);
    }
    let numbers = |side| cut.lines.iter().filter_map(move |line| line.number(side));
    (cut.old_start, cut.old_count) = (numbers(Side::Old).next().unwrap_or(0), numbers(Side::Old).count() as u32);
    (cut.new_start, cut.new_count) = (numbers(Side::New).next().unwrap_or(0), numbers(Side::New).count() as u32);
    let mut file = file.clone();
    file.hunks = vec![cut];
    Some(file)
}

/// Whether every line can be broken to fit. A longer word is only shown whole by scrolling.
pub fn wraps(file: &FileDiff) -> bool {
    const LONGEST_WORD: usize = 48;
    let mut lines = file.hunks.iter().flat_map(|hunk| &hunk.lines);
    lines.all(|line| line.text.split([' ', '\t', '.', '(', '[', '/', '-']).all(|word| word.chars().count() <= LONGEST_WORD))
}

pub fn longest_line(file: &FileDiff) -> usize {
    file.hunks.iter().flat_map(|hunk| &hunk.lines).map(|line| line.text.chars().count()).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_kit::diff::parse;

    #[test]
    fn a_snippet_keeps_the_lines_around_the_finding() {
        let added: String = (1..=40).map(|n| format!("+line {n}\n")).collect();
        let patch = format!("diff --git a/a.rs b/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a.rs\n@@ -0,0 +1,40 @@\n{added}");
        let file = &parse(&patch)[0];
        for (first, last, shown) in [
            (10, 10, Some((6, 14))),
            (1, 2, Some((1, 6))),
            (40, 40, Some((36, 40))),
            (5, 30, Some((17, 34))),
            (41, 41, None),
        ] {
            let lines = around(file, first, last).map(|cut| {
                let hunk = &cut.hunks[0];
                (hunk.new_start, hunk.new_start + hunk.new_count - 1)
            });
            assert_eq!(lines, shown, "{first}-{last}");
        }
    }

    #[test]
    fn only_a_very_long_word_needs_scrolling() {
        for (line, fits) in [("short words only ".repeat(20), true), ("a/path/of/many/folders/".repeat(9), true), ("x".repeat(48), true), ("x".repeat(49), false)] {
            let file = &rune_kit::diff::parse(&format!("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-a\n+{line}\n"))[0];
            assert_eq!(wraps(file), fits, "{line}");
        }
    }
}
