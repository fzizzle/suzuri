use std::{path::Path, sync::Arc};

use suzuri_note_text::awkward::{AwkwardNote, ExpectKind, awkward_notes, line_number};

use crate::note::{Note, headings};

/// Known failing `(note_name, tool_name, reason)` cells.
/// Every entry must fail and every failing cell must be listed here.
const KNOWN: &[(&str, &str, &str)] = &[
    (
        "07-four-backticks-with-three",
        "line_note",
        "note::headings closes a four-backtick fence on a three-backtick line, exposing Fake Heading Inside.",
    ),
    (
        "08-inline-triple-backticks",
        "line_note",
        "note::headings treats an inline triple-backtick code span as opening a fenced block and hides After Inline.",
    ),
    (
        "11-dollars-blank-line",
        "line_note",
        "note::headings lets display math cross a blank line, hiding Real Heading After Blank.",
    ),
];

/// Notes in the corpus that contain zero real display or inline formulas.
const NO_REAL_FORMULAS: &[&str] = &[
    "02-properties-toml",
    "03-properties-ellipsis",
    "04-properties-blank-first-line",
    "05-rules-in-middle",
    "06-bom-before-properties",
    "07-four-backticks-with-three",
    "08-inline-triple-backticks",
    "09-code-in-quote",
    "10-hash-comment-in-code",
    "11-dollars-blank-line",
    "14-comments-obsidian-and-html",
];

fn check_line_note(note: &AwkwardNote) -> Option<String> {
    let mut expected_headings = Vec::new();
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Heading => expected_headings.push((expect.line, expect.text.as_str())),
            // Formula absence is checked via NO_REAL_FORMULAS; other kinds belong to other tools.
            ExpectKind::Formula
            | ExpectKind::Question
            | ExpectKind::Step
            | ExpectKind::AnswerHidden
            | ExpectKind::Link
            | ExpectKind::Words
            | ExpectKind::OutgoingAbsent
            | ExpectKind::OutgoingPresent
            | ExpectKind::LookupAbsent => {}
        }
    }

    let got_headings: Vec<(usize, &str)> = headings(note.text)
        .into_iter()
        .map(|h| {
            (
                line_number(note.text, h.range.start),
                note.text[h.title].trim(),
            )
        })
        .collect();
    if got_headings != expected_headings {
        return Some(format!(
            "headings() mismatch: expected {expected_headings:?}, got {got_headings:?}"
        ));
    }

    let path: Arc<Path> = Path::new(&format!("{}.md", note.name)).into();
    let parsed = Note::read(path, String::new(), note.text.into());
    let parsed_headings: Vec<(usize, &str)> = parsed
        .headings
        .iter()
        .map(|h| {
            (
                line_number(note.text, h.range.start),
                note.text[h.title.clone()].trim(),
            )
        })
        .collect();
    if parsed_headings != expected_headings {
        return Some(format!(
            "Note::read headings mismatch: expected {expected_headings:?}, got {parsed_headings:?}"
        ));
    }

    if NO_REAL_FORMULAS.contains(&note.name) && !parsed.formulas.is_empty() {
        return Some(format!(
            "Note::read expected 0 formulas, got {}",
            parsed.formulas.len()
        ));
    }

    None
}

#[test]
fn readers_line_note() {
    let notes = awkward_notes();
    let mut unexpected_red = Vec::new();
    let mut unexpectedly_green = Vec::new();

    for note in &notes {
        let known = KNOWN
            .iter()
            .find(|(n, t, _)| *n == note.name && *t == "line_note");
        match (check_line_note(note), known) {
            (None, None) | (Some(_), Some(_)) => {}
            (Some(reason), None) => {
                unexpected_red.push(format!("({}, line_note): {reason}", note.name));
            }
            (None, Some((_, _, why))) => unexpectedly_green.push(format!(
                "({}, line_note): KNOWN cell is now green — remove from KNOWN ({why})",
                note.name
            )),
        }
    }

    assert!(
        unexpected_red.is_empty() && unexpectedly_green.is_empty(),
        "tool line_note table mismatch:\nRED (not in KNOWN):\n{}\nGREEN (still in KNOWN):\n{}",
        unexpected_red.join("\n"),
        unexpectedly_green.join("\n")
    );
}
