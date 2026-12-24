//! How names and numbers are written in the little room a list has.
use std::collections::HashMap;

use serde::{Deserialize, Deserializer};

/// A title on one line, whatever its author typed.
pub fn title(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() { untitled() } else { words }
}

pub fn untitled() -> String {
    "Untitled".into()
}

pub fn read_title<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    String::deserialize(from).map(|text| title(&text))
}

/// A comment's first sentence, short enough for a list.
pub fn headline(comment: &str) -> String {
    const LONGEST: usize = 80;
    let line = comment.lines().next().unwrap_or_default();
    let sentence = line.split_once(". ").map_or(line, |(first, _)| first).trim_end_matches('.');
    if sentence.chars().count() <= LONGEST {
        return sentence.into();
    }
    let cut: String = sentence.chars().take(LONGEST).collect();
    format!("{}…", cut.rsplit_once(' ').map_or(cut.as_str(), |(words, _)| words))
}

pub fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}

/// Several requests that fail alike say so once.
pub fn distinct_lines(text: &str) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    lines.dedup();
    lines.join("\n")
}

/// `1,000` for 1000.
pub fn count(number: usize) -> String {
    let digits = number.to_string();
    let first = digits.len() % 3;
    let groups = (first..digits.len()).step_by(3).map(|at| &digits[at..at + 3]);
    Some(&digits[..first]).filter(|start| !start.is_empty()).into_iter().chain(groups).collect::<Vec<_>>().join(",")
}

/// `1 finding`, `3 findings`.
pub fn counted(number: usize, what: &str) -> String {
    format!("{} {what}{}", count(number), if number == 1 { "" } else { "s" })
}

/// Each path's file name, with as many of its folders as it takes to tell it from the others.
pub fn file_names<'a>(paths: &[&'a str]) -> Vec<&'a str> {
    let mut names = vec![""; paths.len()];
    let mut unnamed: Vec<usize> = (0..paths.len()).collect();
    let mut depth = 0;
    while !unnamed.is_empty() {
        let mut uses = HashMap::new();
        for &i in &unnamed {
            names[i] = paths[i].rmatch_indices('/').nth(depth).map_or(paths[i], |(at, _)| &paths[i][at + 1..]);
            *uses.entry(names[i]).or_insert(0) += 1;
        }
        unnamed.retain(|&i| uses[names[i]] > 1 && names[i] != paths[i]);
        depth += 1;
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_one_line_and_never_empty() {
        for (typed, shown) in [("Fix it", "Fix it"), ("Fix it\nand  this ", "Fix it and this"), ("", "Untitled"), (" \n", "Untitled")] {
            assert_eq!(title(typed), shown);
        }
    }

    #[test]
    fn a_headline_is_the_first_sentence() {
        let long = "word ".repeat(30);
        for (comment, title) in [
            ("The button is cut off. It should wrap.", "The button is cut off"),
            ("Use v1.2 here.\nMore", "Use v1.2 here"),
            (long.as_str(), &format!("{}…", "word ".repeat(16).trim_end())),
        ] {
            assert_eq!(headline(comment), title);
        }
    }

    #[test]
    fn a_repeated_line_is_said_once() {
        for (text, shown) in [("", ""), ("no gh\nno gh", "no gh"), ("no gh\noffline", "no gh\noffline")] {
            assert_eq!(distinct_lines(text), shown);
        }
    }

    #[test]
    fn thousands_are_separated() {
        for (number, shown) in [(0, "0"), (999, "999"), (1000, "1,000"), (12345, "12,345"), (1234567, "1,234,567")] {
            assert_eq!(count(number), shown);
        }
    }

    #[test]
    fn files_with_one_name_show_their_folders() {
        for (paths, names) in [
            (&["src/a.ts", "src/b.ts"][..], &["a.ts", "b.ts"][..]),
            (&["cart/index.ts", "bill/index.ts", "bill/a.ts"], &["cart/index.ts", "bill/index.ts", "a.ts"]),
            (&["x/ui/index.ts", "y/ui/index.ts", "index.ts"], &["x/ui/index.ts", "y/ui/index.ts", "index.ts"]),
            (&["same.ts", "same.ts"], &["same.ts", "same.ts"]),
        ] {
            assert_eq!(file_names(paths), names);
        }
    }
}
