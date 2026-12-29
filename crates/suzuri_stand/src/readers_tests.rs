use suzuri_note_text::awkward::{
    AwkwardNote, ExpectKind, Expected, KnownFailure, check_table, line_number,
};

use crate::steps::{PieceKind, blocks, exercises};

const KNOWN_STAND_BLOCKS: &[KnownFailure] = &[];
const KNOWN_STAND_EXERCISES: &[KnownFailure] = &[];

fn check_stand_blocks(note: &AwkwardNote) -> Vec<String> {
    let mut issues = Vec::new();
    let mut expected_headings = Vec::new();
    let mut expected_formulas = Vec::new();
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Heading => expected_headings.push((
                expect.line,
                expect.id.parse::<usize>().unwrap_or(0),
                expect.text.as_str(),
            )),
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
    let got_headings: Vec<(usize, usize, &str)> = parsed
        .iter()
        .filter_map(|block| {
            block.heading.map(|level| {
                (
                    line_number(note.text, block.piece.range.start),
                    level,
                    block.text().unwrap_or("").trim(),
                )
            })
        })
        .collect();
    if got_headings != expected_headings {
        issues.push(format!(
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
        issues.push(format!(
            "display formulas mismatch: expected {expected_formulas:?}, got {got_formulas:?}"
        ));
    }

    issues
}

fn check_stand_exercises(note: &AwkwardNote) -> Vec<String> {
    let mut issues = Vec::new();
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
    // `exercises()` intentionally omits questions that have no steps to step through.
    if !expected_steps.is_empty() && found.is_empty() {
        issues.push(format!(
            "expected at least 1 exercise for {} steps, got 0",
            expected_steps.len()
        ));
    }

    let got_steps: Vec<(usize, String)> = found
        .iter()
        .flat_map(|exercise| &exercise.steps)
        .filter(|step| !step.label.is_empty())
        .map(|step| (line_number(note.text, step.range.start), step.label.clone()))
        .collect();

    if expected_steps.is_empty() {
        if !got_steps.is_empty() {
            issues.push(format!("expected 0 named steps, got {got_steps:?}"));
        }
        return issues;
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
        issues.push(format!(
            "steps mismatch: expected {expected_ids:?}, got {got_steps:?} (normalized {normalized_got:?})"
        ));
    }

    issues
}

#[test]
fn readers_stand_blocks() {
    check_table("stand_blocks", KNOWN_STAND_BLOCKS, check_stand_blocks);
}

#[test]
fn readers_stand_exercises() {
    check_table(
        "stand_exercises",
        KNOWN_STAND_EXERCISES,
        check_stand_exercises,
    );
}
