use std::{path::Path, sync::Arc};

use suzuri_note_text::awkward::{AwkwardNote, ExpectKind, KnownFailure, check_table, line_number};

use crate::{
    note::{Note, Part, headings, parts},
    signs::{Formula, Reading},
};

const KNOWN_LINE_NOTE: &[KnownFailure] = &[
    KnownFailure {
        note: "07-four-backticks-with-three",
        tool: "line_note",
        failure: r#"headings() mismatch: expected [(1, "Real Start"), (12, "Real End")], got [(1, "Real Start"), (5, "Fake Heading Inside"), (12, "Real End")]; Note::read headings mismatch: expected [(1, "Real Start"), (12, "Real End")], got [(1, "Real Start"), (5, "Fake Heading Inside"), (12, "Real End")]; Note::read expected 0 formulas, got 1"#,
        reason: "note::headings and Note::read close a four-backtick fence on a three-backtick line, exposing Fake Heading Inside and the fenced formula.",
    },
    KnownFailure {
        note: "08-inline-triple-backticks",
        tool: "line_note",
        failure: r#"headings() mismatch: expected [(1, "Start"), (5, "After Inline")], got [(1, "Start")]; Note::read headings mismatch: expected [(1, "Start"), (5, "After Inline")], got [(1, "Start")]"#,
        reason: "note::headings and Note::read treat an inline triple-backtick code span as opening a fenced block and hide After Inline.",
    },
    KnownFailure {
        note: "11-dollars-blank-line",
        tool: "line_note",
        failure: r#"headings() mismatch: expected [(1, "Math Note"), (6, "Real Heading After Blank")], got [(1, "Math Note")]; Note::read headings mismatch: expected [(1, "Math Note"), (6, "Real Heading After Blank")], got [(1, "Math Note")]; Note::read expected 0 formulas, got 1"#,
        reason: "note::headings and Note::read let display math cross a blank line, hiding Real Heading After Blank and counting a fake formula.",
    },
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

    // Check extracted formulas across `Note::read`'s pieces via `note::parts`
    // (Formula::is_same_as enforces TELLING = 5 signs and rejects short formulas).
    let extracted_formulas: Vec<&str> = parsed
        .pieces
        .iter()
        .flat_map(|piece| {
            let source = note.text.get(piece.range.clone()).unwrap_or_default();
            parts(source).into_iter().filter_map(|part| match part {
                Part::Formula(latex) => Some(latex.trim()),
                Part::Text(_) => None,
            })
        })
        .collect();
    for latex in &expected_display_formulas {
        if !extracted_formulas.contains(latex) {
            issues.push(format!("Note::read missing display formula {latex:?}"));
        }
    }
    let expected_indexed = expected_display_formulas
        .iter()
        .filter(|latex| !Formula::read(latex, Reading::Note).is_nothing())
        .count();
    if parsed.formulas.len() < expected_indexed {
        issues.push(format!(
            "Note::read expected at least {expected_indexed} indexed formulas, got {}",
            parsed.formulas.len()
        ));
    }

    issues
}

#[test]
fn readers_line_note() {
    check_table("line_note", KNOWN_LINE_NOTE, check_line_note);
}
