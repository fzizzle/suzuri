use suzuri_note_text::awkward::{AwkwardNote, ExpectKind, KnownFailure, check_table};

use crate::word_count::count_words;

const KNOWN_WORD_COUNT: &[KnownFailure] = &[
    KnownFailure {
        note: "08-inline-triple-backticks",
        tool: "word_count",
        failure: "expected 7 words, got 1",
        reason: "prose_lines treats an inline triple-backtick code span as opening a fenced block and skips the rest of the note.",
    },
    KnownFailure {
        note: "09-code-in-quote",
        tool: "word_count",
        failure: "expected 7 words, got 10",
        reason: "prose_lines ignores blockquote fences, counting Fake Inside Quote.",
    },
    KnownFailure {
        note: "11-dollars-blank-line",
        tool: "word_count",
        failure: "expected 10 words, got 2",
        reason: "prose_lines lets display math cross a blank line, skipping Real Heading After Blank and surrounding prose.",
    },
    KnownFailure {
        note: "12-words-behind-closing-dollars",
        tool: "word_count",
        failure: "expected 12 words, got 13",
        reason: "prose_lines counts the trailing {#eq-1} attribute after closing $$ as a word.",
    },
];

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
