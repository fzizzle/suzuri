use suzuri_note_text::awkward::{AwkwardNote, ExpectKind, KnownFailure, check_table};

use crate::word_count::count_words;

const KNOWN_WORD_COUNT: &[KnownFailure] = &[];

fn check_word_count(note: &AwkwardNote) -> Vec<String> {
    let mut issues = Vec::new();
    let mut expected_words = None;
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Words => {
                expected_words = Some(
                    expect
                        .id
                        .parse::<usize>()
                        .expect("words expectation count must parse as usize"),
                );
            }
            // Only word counts apply to markdown_writing::word_count.
            ExpectKind::Heading
            | ExpectKind::Formula
            | ExpectKind::Question
            | ExpectKind::Step
            | ExpectKind::AnswerHidden
            | ExpectKind::Link
            | ExpectKind::OutgoingAbsent
            | ExpectKind::OutgoingPresent
            | ExpectKind::LookupAbsent => {}
        }
    }

    let Some(expected) = expected_words else {
        issues.push("missing words expectation".to_string());
        return issues;
    };
    let got = count_words(note.text);
    if got != expected {
        issues.push(format!("expected {expected} words, got {got}"));
    }
    issues
}

#[test]
fn readers_word_count() {
    check_table("word_count", KNOWN_WORD_COUNT, check_word_count);
}
