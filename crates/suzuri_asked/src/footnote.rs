//! An answer that is kept: a footnote `[^sz-ask-1]` in the note, in the form
//! that the Obsidian plugin writes too, so that each reads what the other kept.

use std::ops::Range;

use crate::read::{line_around, quote_length};

const NAME: &str = "sz-ask-";

/// What the answer is about: a formula with its dollars, or a line without one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Spot {
    InLine(Range<usize>),
    /// In `$$`.
    Display(Range<usize>),
    Line(usize),
}

/// A text to put in, at its place in the note as it was.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Insertion {
    pub at: usize,
    pub text: String,
}

/// An answer that stands in a note.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Kept {
    pub name: String,
    /// Where the note refers to it.
    pub at: usize,
    pub definition: usize,
    pub tex: Option<String>,
    pub words: String,
}

/// What keeping an answer adds to a note whose lines end in `\n`. Nothing else
/// changes. `None` when the line has no place for a footnote.
pub(crate) fn insertions(
    note: &str,
    spot: &Spot,
    tex: &str,
    words: &str,
) -> Option<[Insertion; 2]> {
    let (at, before) = place_of_reference(note, spot)?;
    let lower = note.to_lowercase();
    let mut number = 1;
    while lower.contains(&format!("[^{NAME}{number}]")) {
        number += 1;
    }
    let one_line = |text: &str| {
        text.lines()
            .map(|line| line[quote_length(line)..].trim())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let reference = format!("[^{NAME}{number}]");
    let definition = format!(
        "\n\n{reference}: ${}$ {}",
        one_line(tex).trim(),
        one_line(words).trim()
    );
    Some([
        Insertion {
            at,
            text: before + &reference,
        },
        Insertion {
            at: note.trim_end().len(),
            text: definition,
        },
    ])
}

/// What a line begins with that is no line of words.
const NO_WORDS: &[&str] = &[
    "#", "[!", "$$", "|", "![", "```", "~~~", "%%", "<!--", "[^", "---",
];

/// Where the reference goes, and what has to come before it.
fn place_of_reference(note: &str, spot: &Spot) -> Option<(usize, String)> {
    let formula = match spot {
        Spot::Line(at) => {
            let line = line_around(note, *at);
            let written = note[line.clone()].trim_start_matches([' ', '\t', '>']);
            let has_words = !written.trim().is_empty()
                && !NO_WORDS.iter().any(|mark| written.starts_with(mark));
            return has_words.then(|| (end_of_words(note, line), String::new()));
        }
        Spot::InLine(formula) => {
            let line = line_around(note, formula.start).start..line_around(note, formula.end).end;
            let is_table = note[line.clone()]
                .trim_start_matches([' ', '\t', '>'])
                .starts_with('|');
            let end = if is_table {
                formula.end + end_of_cell(&note[formula.end..line.end])
            } else {
                line.end
            };
            let start = if is_table { formula.end } else { line.start };
            return Some((end_of_words(note, start..end), String::new()));
        }
        Spot::Display(formula) => formula,
    };
    // After the formula it would be a line of its own. The words that lead to the
    // formula take it when there are any.
    let mut start = line_around(note, formula.start).start;
    while start > 0 {
        let above = line_around(note, start - 1);
        let written = note[above.clone()].trim_start_matches([' ', '\t', '>']);
        if written.trim().is_empty() {
            start = above.start;
            continue;
        }
        let is_prose = !NO_WORDS.iter().any(|mark| written.starts_with(mark))
            && !written.trim_end().ends_with("$$");
        if is_prose {
            return Some((end_of_words(note, above), String::new()));
        }
        break;
    }
    let line = line_around(note, formula.start);
    let quote = &note[line.start..][..quote_length(&note[line])];
    let end = formula.end..line_around(note, formula.end).end;
    Some((end_of_words(note, end), format!("\n{quote}\n{quote}")))
}

/// The end of a line without blanks and without the name of its block, `^name`,
/// which has to stay the last.
fn end_of_words(note: &str, line: Range<usize>) -> usize {
    let words = note[line.clone()].trim_end();
    let words = match words.rsplit_once('^') {
        Some((before, name))
            if before.ends_with([' ', '\t'])
                && !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) =>
        {
            before.trim_end()
        }
        _ => words,
    };
    line.start + words.len()
}

/// How far it is to the `|` that ends a cell, past those in formulas.
fn end_of_cell(rest: &str) -> usize {
    let mut is_formula = false;
    let mut characters = rest.char_indices();
    while let Some((at, character)) = characters.next() {
        match character {
            '\\' => {
                characters.next();
            }
            '$' => is_formula = !is_formula,
            '|' if !is_formula => return at,
            _ => {}
        }
    }
    rest.len()
}

/// The answers that stand in a note, in the order they are referred to.
pub(crate) fn kept(note: &str) -> Vec<Kept> {
    let mark = format!("[^{NAME}");
    let mut answers = Vec::new();
    let mut references = Vec::new();
    for (at, _) in note.match_indices(&mark) {
        let rest = &note[at + mark.len()..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let Some(after) = rest[digits..].strip_prefix(']').filter(|_| digits > 0) else {
            continue;
        };
        let name = &rest[..digits];
        let line = line_around(note, at);
        let begins_line = note[line.start..at]
            .trim_start_matches([' ', '\t', '>'])
            .is_empty();
        match after.strip_prefix(':').filter(|_| begins_line) {
            Some(answer) => {
                let answer = answer.lines().next().unwrap_or("").trim();
                answers.push((name, answer, at));
            }
            None => references.push((name, at)),
        }
    }
    references
        .into_iter()
        .filter_map(|(name, at)| {
            let (_, answer, definition) = answers.iter().find(|(answer, ..)| *answer == name)?;
            let sign = answer
                .strip_prefix('$')
                .and_then(|rest| rest.split_once('$'));
            let (tex, words) = match sign {
                Some((tex, words)) => (Some(tex.to_string()), words.trim()),
                None => (None, *answer),
            };
            Some(Kept {
                name: name.to_string(),
                at,
                definition: *definition,
                tex,
                words: words.to_string(),
            })
        })
        .collect()
}
