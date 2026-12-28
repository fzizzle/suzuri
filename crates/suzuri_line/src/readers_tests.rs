use std::{path::Path, sync::Arc};

use suzuri_note_text::awkward::{AwkwardNote, ExpectKind, KnownFailure, check_table, line_number};

use crate::{
    note::{Note, headings},
    signs::{Formula, Reading},
};

const KNOWN_LINE_NOTE: &[KnownFailure] = &[];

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

fn check_line_note(note: &AwkwardNote) -> Vec<String> {
    let mut issues = Vec::new();
    let mut expected_headings = Vec::new();
    let mut expected_display_formulas = Vec::new();
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Heading => expected_headings.push((expect.line, expect.text.as_str())),
            ExpectKind::Formula if expect.id == "display" => {
                expected_display_formulas.push(expect.text.as_str());
            }
            // Checked by other tools or inline-only.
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

    // `Heading.level` is private, so only line and title can be checked here.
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
        issues.push(format!(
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
        issues.push(format!(
            "Note::read headings mismatch: expected {expected_headings:?}, got {parsed_headings:?}"
        ));
    }

    if NO_REAL_FORMULAS.contains(&note.name) && !parsed.formulas.is_empty() {
        issues.push(format!(
            "Note::read expected 0 formulas, got {}",
            parsed.formulas.len()
        ));
    }

    for latex in expected_display_formulas {
        let wanted = Formula::read(latex, Reading::Note);
        if !parsed
            .formulas
            .iter()
            .any(|(_, found)| found.is_same_as(&wanted))
        {
            issues.push(format!("Note::read missing display formula {latex:?}"));
        }
    }

    issues
}

#[test]
fn readers_line_note() {
    check_table("line_note", KNOWN_LINE_NOTE, check_line_note);
}
