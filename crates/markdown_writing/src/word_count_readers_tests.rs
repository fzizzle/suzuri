use suzuri_note_text::awkward::{AwkwardNote, ExpectKind, awkward_notes};

use crate::word_count::count_words;

/// Known failing `(note_name, tool_name, reason)` cells.
/// Every entry must fail and every failing cell must be listed here.
const KNOWN: &[(&str, &str, &str)] = &[
    (
        "08-inline-triple-backticks",
        "word_count",
        "prose_lines treats an inline triple-backtick code span as opening a fenced block and skips the rest of the note.",
    ),
    (
        "09-code-in-quote",
        "word_count",
        "prose_lines ignores blockquote fences, counting the fake heading inside the quote.",
    ),
    (
        "11-dollars-blank-line",
        "word_count",
        "prose_lines lets display math cross a blank line, skipping Real Heading After Blank and surrounding prose.",
    ),
    (
        "12-words-behind-closing-dollars",
        "word_count",
        "prose_lines counts the trailing {#eq-1} attribute after closing $$ as a word.",
    ),
];

fn check_word_count(note: &AwkwardNote) -> Option<String> {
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
        return Some("missing words expectation".to_string());
    };
    let got = count_words(note.text);
    (got != expected).then(|| format!("expected {expected} words, got {got}"))
}

#[test]
fn readers_word_count() {
    let notes = awkward_notes();
    let mut unexpected_red = Vec::new();
    let mut unexpectedly_green = Vec::new();

    for note in &notes {
        let known = KNOWN
            .iter()
            .find(|(n, t, _)| *n == note.name && *t == "word_count");
        match (check_word_count(note), known) {
            (None, None) | (Some(_), Some(_)) => {}
            (Some(reason), None) => {
                unexpected_red.push(format!("({}, word_count): {reason}", note.name));
            }
            (None, Some((_, _, why))) => unexpectedly_green.push(format!(
                "({}, word_count): KNOWN cell is now green — remove from KNOWN ({why})",
                note.name
            )),
        }
    }

    assert!(
        unexpected_red.is_empty() && unexpectedly_green.is_empty(),
        "tool word_count table mismatch:\nRED (not in KNOWN):\n{}\nGREEN (still in KNOWN):\n{}",
        unexpected_red.join("\n"),
        unexpectedly_green.join("\n")
    );
}
