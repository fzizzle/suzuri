use suzuri_note_text::awkward::{AwkwardNote, ExpectKind, Expected, awkward_notes, line_number};

use crate::steps::{PieceKind, blocks, exercises};

/// Known failing `(note_name, tool_name, reason)` cells.
/// Starts empty for the first discovery run; every entry must fail and every
/// failing cell must be listed here.
const KNOWN: &[(&str, &str, &str)] = &[];

fn check_table(tool: &str, check: impl Fn(&AwkwardNote) -> Option<String>) {
    let notes = awkward_notes();
    let mut unexpected_red = Vec::new();
    let mut unexpectedly_green = Vec::new();

    for note in &notes {
        let known = KNOWN.iter().find(|(n, t, _)| *n == note.name && *t == tool);
        match (check(note), known) {
            (None, None) => {}
            (Some(_), Some(_)) => {}
            (Some(reason), None) => {
                unexpected_red.push(format!("({}, {}): {reason}", note.name, tool))
            }
            (None, Some((_, _, why))) => unexpectedly_green.push(format!(
                "({}, {}): KNOWN cell is now green — remove from KNOWN ({why})",
                note.name, tool
            )),
        }
    }

    assert!(
        unexpected_red.is_empty() && unexpectedly_green.is_empty(),
        "tool {tool} table mismatch:\nRED (not in KNOWN):\n{}\nGREEN (still in KNOWN):\n{}",
        unexpected_red.join("\n"),
        unexpectedly_green.join("\n")
    );
}

fn check_stand_blocks(note: &AwkwardNote) -> Option<String> {
    let mut expected_headings = Vec::new();
    let mut expected_formulas = Vec::new();
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Heading => expected_headings.push((expect.line, expect.text.as_str())),
            ExpectKind::Formula if expect.id == "display" => {
                expected_formulas.push((expect.line, expect.text.as_str()));
            }
            // Checked by stand_exercises, stand_book, or other crates.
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

    let parsed = blocks(note.text);
    let got_headings: Vec<(usize, &str)> = parsed
        .iter()
        .filter(|block| block.heading.is_some())
        .map(|block| {
            (
                line_number(note.text, block.piece.range.start),
                block.text().unwrap_or("").trim(),
            )
        })
        .collect();
    if got_headings != expected_headings {
        return Some(format!(
            "headings mismatch: expected {expected_headings:?}, got {got_headings:?}"
        ));
    }

    let got_formulas: Vec<(usize, &str)> = parsed
        .iter()
        .filter_map(|block| match &block.piece.kind {
            PieceKind::Formula(latex) => Some((
                line_number(note.text, block.piece.range.start),
                latex.trim(),
            )),
            _ => None,
        })
        .collect();
    if got_formulas != expected_formulas {
        return Some(format!(
            "display formulas mismatch: expected {expected_formulas:?}, got {got_formulas:?}"
        ));
    }

    None
}

fn check_stand_exercises(note: &AwkwardNote) -> Option<String> {
    let mut expected_steps: Vec<&Expected> = Vec::new();
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Step => expected_steps.push(expect),
            // Checked by stand_blocks, stand_book, or other crates.
            ExpectKind::Heading
            | ExpectKind::Formula
            | ExpectKind::Question
            | ExpectKind::AnswerHidden
            | ExpectKind::Link
            | ExpectKind::Words
            | ExpectKind::OutgoingAbsent
            | ExpectKind::OutgoingPresent
            | ExpectKind::LookupAbsent => {}
        }
    }

    let found = exercises(note.text);
    let got_steps: Vec<(usize, String)> = found
        .iter()
        .flat_map(|exercise| &exercise.steps)
        .filter(|step| !step.label.is_empty())
        .map(|step| (line_number(note.text, step.range.start), step.label.clone()))
        .collect();

    if expected_steps.is_empty() {
        if !got_steps.is_empty() {
            return Some(format!("expected 0 named steps, got {got_steps:?}"));
        }
        return None;
    }

    let got_count = got_steps.len();
    let expected_ids: Vec<(usize, String)> = expected_steps
        .iter()
        .map(|item| (item.line, item.id.clone()))
        .collect();
    let normalized_got: Vec<(usize, String)> = got_steps
        .iter()
        .map(|(line, label)| {
            let id = label
                .split_whitespace()
                .last()
                .unwrap_or(label)
                .trim_end_matches('.')
                .to_string();
            (*line, id)
        })
        .collect();

    if got_count != expected_steps.len() || normalized_got != expected_ids {
        return Some(format!(
            "steps mismatch: expected {expected_ids:?}, got {got_steps:?} (normalized {normalized_got:?})"
        ));
    }

    None
}

#[test]
fn readers_stand_blocks() {
    check_table("stand_blocks", check_stand_blocks);
}

#[test]
fn readers_stand_exercises() {
    check_table("stand_exercises", check_stand_exercises);
}
