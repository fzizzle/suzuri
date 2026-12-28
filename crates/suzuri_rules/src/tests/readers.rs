use std::collections::HashSet;

use suzuri_note_text::awkward::{AwkwardNote, ExpectKind, Expected, awkward_notes, line_number};
use suzuri_voice::context::scan::{LinkTarget, scan};

/// Known failing `(note_name, tool_name, reason)` cells.
/// Every entry must fail and every failing cell must be listed here.
const KNOWN: &[(&str, &str, &str)] = &[
    (
        "07-four-backticks-with-three",
        "study_parts",
        "parts::lines closes a four-backtick fence on a three-backtick line, exposing Fake Heading Inside.",
    ),
    (
        "08-inline-triple-backticks",
        "study_parts",
        "parts::lines treats an inline triple-backtick code span as opening a fenced code block and hides After Inline.",
    ),
    (
        "09-code-in-quote",
        "study_parts",
        "parts::lines does not close a code fence when the surrounding blockquote ends, hiding Real After Quote.",
    ),
    (
        "12-words-behind-closing-dollars",
        "study_formulas",
        "suzuri_study::read skips the first display formula when prose follows the closing $$ on the same line.",
    ),
    (
        "15-steps-lettered-and-ordinal",
        "paper",
        "suzuri_paper::steps collapses Step 2a and Step 2b to Some(2) and accepts Step 2nd as a fourth step.",
    ),
    (
        "16-steps-underscores",
        "paper",
        "suzuri_paper::steps ignores __Step N.__ bold underscore openings and falls back to one unnumbered answer step.",
    ),
    (
        "17-questions-letter-digit",
        "question_strip",
        "note_questions does not recognize letter+digit sub-questions such as A1. and A2.",
    ),
    (
        "18-question-repeated-in-callout",
        "question_strip",
        "note_questions returns the repeated question callout on line 5 instead of the Exercise 1 heading on line 1.",
    ),
    (
        "19-french-and-german-names",
        "question_strip",
        "note_questions does not recognize the German heading name Aufgabe 2 as a question.",
    ),
    (
        "14-comments-obsidian-and-html",
        "assistants_voice",
        "voice::context::scan does not strip Obsidian %% comments, leaking HiddenLink into links and prose and Hidden Obsidian Heading into prose.",
    ),
    (
        "14-comments-obsidian-and-html",
        "assistants_outgoing",
        "outgoing::length_to consumes to the end of the note on an unclosed %%, dropping visible text after it.",
    ),
    (
        "02-properties-toml",
        "exam",
        "exam::questions::lines does not skip leading +++ TOML properties, exposing Fake Heading.",
    ),
    (
        "04-properties-blank-first-line",
        "exam",
        "exam::questions::lines does not skip leading --- properties with a blank first line, exposing Fake Heading.",
    ),
    (
        "06-bom-before-properties",
        "exam",
        "exam::questions::lines does not skip BOM-prefixed --- properties, exposing Fake Heading.",
    ),
    (
        "09-code-in-quote",
        "exam",
        "exam::questions::lines does not close a code fence when the surrounding blockquote ends, hiding Real After Quote.",
    ),
    (
        "11-dollars-blank-line",
        "exam",
        "exam::questions::lines lets display math cross a blank line, hiding Real Heading After Blank.",
    ),
    (
        "12-words-behind-closing-dollars",
        "exam",
        "exam::questions::lines only closes display math when a line ends with $$, hiding Question 2 after prose follows $$.",
    ),
    (
        "14-comments-obsidian-and-html",
        "exam",
        "exam::questions::lines does not strip Obsidian %% comments, exposing Hidden Obsidian Heading.",
    ),
    (
        "17-questions-letter-digit",
        "exam",
        "exam::questions::find does not recognize letter+digit sub-questions such as A1. and A2.",
    ),
    (
        "18-question-repeated-in-callout",
        "exam",
        "exam::questions::find returns the repeated question callout on line 5 instead of the Exercise 1 heading on line 1.",
    ),
    (
        "19-french-and-german-names",
        "exam",
        "exam::questions::find does not recognize the German heading name Aufgabe 2 as a question.",
    ),
];

fn check_table(tool: &str, check: impl Fn(&AwkwardNote) -> Option<String>) {
    let notes = awkward_notes();
    let mut unexpected_red = Vec::new();
    let mut unexpectedly_green = Vec::new();

    for note in &notes {
        let known = KNOWN.iter().find(|(n, t, _)| *n == note.name && *t == tool);
        match (check(note), known) {
            (None, None) => {}
            (Some(reason), Some(_)) => {
                let _ = reason;
            }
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

fn expected_headings(note: &AwkwardNote) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Heading => out.push((expect.line, expect.text.as_str())),
            // Checked by other tools or rows in this module.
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
    out
}

fn expected_formulas(note: &AwkwardNote) -> (Vec<&Expected>, bool) {
    let mut items = Vec::new();
    let mut has_inline = false;
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Formula => {
                if expect.id == "inline" {
                    has_inline = true;
                }
                items.push(expect);
            }
            // Checked by other tools or rows in this module.
            ExpectKind::Heading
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
    (items, has_inline)
}

fn expected_steps(note: &AwkwardNote) -> Vec<&Expected> {
    let mut out = Vec::new();
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Step => out.push(expect),
            // Checked by other tools or rows in this module.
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
    out
}

fn expected_questions(note: &AwkwardNote) -> Vec<&Expected> {
    let mut out = Vec::new();
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Question => out.push(expect),
            // Checked by other tools or rows in this module.
            ExpectKind::Heading
            | ExpectKind::Formula
            | ExpectKind::Step
            | ExpectKind::AnswerHidden
            | ExpectKind::Link
            | ExpectKind::Words
            | ExpectKind::OutgoingAbsent
            | ExpectKind::OutgoingPresent
            | ExpectKind::LookupAbsent => {}
        }
    }
    out
}

fn expected_answers_hidden(note: &AwkwardNote) -> Vec<&Expected> {
    let mut out = Vec::new();
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::AnswerHidden => out.push(expect),
            // Checked by other tools or rows in this module.
            ExpectKind::Heading
            | ExpectKind::Formula
            | ExpectKind::Question
            | ExpectKind::Step
            | ExpectKind::Link
            | ExpectKind::Words
            | ExpectKind::OutgoingAbsent
            | ExpectKind::OutgoingPresent
            | ExpectKind::LookupAbsent => {}
        }
    }
    out
}

fn check_study_parts(note: &AwkwardNote) -> Option<String> {
    let expected = expected_headings(note);
    let parts = suzuri_study::parts::Parts::new(note.text);
    let got: Vec<(usize, &str)> = parts
        .iter()
        .filter(|part| !part.title.is_empty())
        .map(|part| (line_number(note.text, part.start), part.title.as_str()))
        .collect();
    if got != expected {
        return Some(format!("expected headings {expected:?}, got {got:?}"));
    }
    None
}

fn check_study_formulas(note: &AwkwardNote) -> Option<String> {
    // When a note only specifies `display` formulas (notes 12, 16, 19 also have
    // inline variables like `$F$`, `$a$`, `$x$`), check only display formulas.
    // When a note specifies `inline` rows (note 13), check inline formulas too.
    let (expected, check_inline) = expected_formulas(note);
    let expected_rows: Vec<(usize, bool, &str)> = expected
        .iter()
        .map(|item| (item.line, item.id == "display", item.text.trim()))
        .collect();

    let study = suzuri_study::read(note.text, "{}");
    let got_rows: Vec<(usize, bool, String)> = study
        .formulas
        .iter()
        .filter(|formula| check_inline || formula.display)
        .map(|formula| {
            let delimiter_len = if formula.display { 2 } else { 1 };
            let open_offset = formula.range.start.saturating_sub(delimiter_len);
            (
                line_number(note.text, open_offset),
                formula.display,
                formula.source.trim().to_string(),
            )
        })
        .collect();

    let got_refs: Vec<(usize, bool, &str)> = got_rows
        .iter()
        .map(|(line, display, src)| (*line, *display, src.as_str()))
        .collect();
    if got_refs != expected_rows {
        return Some(format!(
            "expected formulas {expected_rows:?}, got {got_refs:?}"
        ));
    }
    None
}

fn check_paper(note: &AwkwardNote) -> Option<String> {
    let expected = expected_steps(note);
    let exercise = suzuri_paper::steps::exercise_at(note.text, 0);
    if expected.is_empty() {
        let fake_named: Vec<(usize, Option<u32>)> = exercise
            .steps
            .iter()
            .filter(|step| step.number.is_some())
            .map(|step| (line_number(note.text, step.named_at), step.number))
            .collect();
        if !fake_named.is_empty() {
            return Some(format!("expected 0 named steps, got {fake_named:?}"));
        }
        return None;
    }

    let got: Vec<(usize, Option<u32>)> = exercise
        .steps
        .iter()
        .map(|step| (line_number(note.text, step.named_at), step.number))
        .collect();
    let expected_lines_and_nums: Vec<(usize, Option<u32>)> = expected
        .iter()
        .map(|item| {
            let digits: String = item.id.chars().take_while(char::is_ascii_digit).collect();
            (item.line, digits.parse::<u32>().ok())
        })
        .collect();

    let distinct_nums: HashSet<Option<u32>> = got.iter().map(|(_, n)| *n).collect();
    if got != expected_lines_and_nums || distinct_nums.len() != expected.len() {
        return Some(format!(
            "expected {} distinct steps {expected_lines_and_nums:?}, got {got:?}",
            expected.len()
        ));
    }
    None
}

fn check_question_strip(note: &AwkwardNote) -> Option<String> {
    let expected = expected_questions(note);
    let questions = markdown_live_preview::note_questions(note.text);
    let mut distinct_lines = Vec::new();
    let mut seen_sources = HashSet::new();
    for question in &questions {
        if seen_sources.insert(question.source.clone()) {
            distinct_lines.push(line_number(note.text, question.source.start));
        }
    }
    let expected_lines: Vec<usize> = expected.iter().map(|item| item.line).collect();
    if distinct_lines != expected_lines {
        return Some(format!(
            "expected question lines {expected_lines:?}, got {distinct_lines:?}"
        ));
    }
    None
}

fn check_assistants_voice(note: &AwkwardNote) -> Option<String> {
    let scanned = scan(note.text);
    let mut expected_links = Vec::new();
    let mut absent_in_prose = Vec::new();

    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Link => expected_links.push((expect.line, expect.text.as_str())),
            ExpectKind::OutgoingAbsent => absent_in_prose.push(expect.text.as_str()),
            // Checked by other tools or rows in this module.
            ExpectKind::Heading
            | ExpectKind::Formula
            | ExpectKind::Question
            | ExpectKind::Step
            | ExpectKind::AnswerHidden
            | ExpectKind::Words
            | ExpectKind::OutgoingPresent
            | ExpectKind::LookupAbsent => {}
        }
    }

    let mut issues = Vec::new();
    let got_links: Vec<(usize, &str)> = scanned
        .links
        .iter()
        .map(|link| {
            let name = match &link.target {
                LinkTarget::Note(name) | LinkTarget::File(name) => name.as_str(),
            };
            (link.row as usize + 1, name)
        })
        .collect();
    if got_links != expected_links {
        issues.push(format!(
            "expected links {expected_links:?}, got {got_links:?}"
        ));
    }

    for forbidden in absent_in_prose {
        if scanned.prose.contains(forbidden) {
            issues.push(format!("prose leaked {forbidden:?}"));
        }
    }
    (!issues.is_empty()).then(|| issues.join("; "))
}

fn check_assistants_outgoing(note: &AwkwardNote) -> Option<String> {
    let talk = suzuri_study::outgoing::for_talk(note.text);
    let lookup = suzuri_study::outgoing::for_local_lookup(note.text);
    let mut issues = Vec::new();

    for expect in &note.expected {
        match expect.kind {
            ExpectKind::OutgoingAbsent => {
                if talk.contains(&expect.text) {
                    issues.push(format!("for_talk leaked {:?}", expect.text));
                }
            }
            ExpectKind::OutgoingPresent => {
                if !talk.contains(&expect.text) {
                    issues.push(format!("for_talk dropped {:?}", expect.text));
                }
            }
            ExpectKind::LookupAbsent => {
                if lookup.contains(&expect.text) {
                    issues.push(format!("for_local_lookup leaked {:?}", expect.text));
                }
            }
            // Checked by other tools or rows in this module.
            ExpectKind::Heading
            | ExpectKind::Formula
            | ExpectKind::Question
            | ExpectKind::Step
            | ExpectKind::AnswerHidden
            | ExpectKind::Link
            | ExpectKind::Words => {}
        }
    }

    (!issues.is_empty()).then(|| issues.join("; "))
}

fn check_exam(note: &AwkwardNote) -> Option<String> {
    let expected_heads = expected_headings(note);
    let lines = suzuri_clock::questions::lines(note.text);
    let got_heads: Vec<(usize, &str)> = lines
        .iter()
        .filter_map(|line| {
            line.heading()
                .map(|(_, title)| (line_number(note.text, line.start), title.trim()))
        })
        .collect();
    if got_heads != expected_heads {
        return Some(format!(
            "lines() headings mismatch: expected {expected_heads:?}, got {got_heads:?}"
        ));
    }

    let expected_qs = expected_questions(note);
    let expected_hidden = expected_answers_hidden(note);
    let found = suzuri_clock::questions::find(note.text);

    let got_qs: Vec<(usize, String)> = found
        .iter()
        .map(|q| (line_number(note.text, q.named_at), q.name()))
        .collect();
    let expected_q_pairs: Vec<(usize, String)> = expected_qs
        .iter()
        .map(|item| (item.line, item.id.clone()))
        .collect();
    if got_qs != expected_q_pairs {
        return Some(format!(
            "find() questions mismatch: expected {expected_q_pairs:?}, got {got_qs:?}"
        ));
    }

    for hidden in expected_hidden {
        let Some(question) = found.iter().find(|q| q.name() == hidden.id) else {
            return Some(format!(
                "answer_hidden refers to missing question {:?} (found: {:?})",
                hidden.id, got_qs
            ));
        };
        let in_answer = question
            .answer
            .iter()
            .any(|range| note.text[range.clone()].contains(&hidden.text));
        if !in_answer {
            return Some(format!(
                "question {:?} answer ranges did not contain {:?}",
                hidden.id, hidden.text
            ));
        }
        let in_shown = question
            .shown
            .iter()
            .any(|range| note.text[range.clone()].contains(&hidden.text));
        if in_shown {
            return Some(format!(
                "question {:?} shown ranges leaked {:?}",
                hidden.id, hidden.text
            ));
        }
    }

    None
}

#[test]
fn readers_study_parts() {
    check_table("study_parts", check_study_parts);
}

#[test]
fn readers_study_formulas() {
    check_table("study_formulas", check_study_formulas);
}

#[test]
fn readers_paper() {
    check_table("paper", check_paper);
}

#[test]
fn readers_question_strip() {
    check_table("question_strip", check_question_strip);
}

#[test]
fn readers_assistants_voice() {
    check_table("assistants_voice", check_assistants_voice);
}

#[test]
fn readers_assistants_outgoing() {
    check_table("assistants_outgoing", check_assistants_outgoing);
}

#[test]
fn readers_exam() {
    check_table("exam", check_exam);
}
