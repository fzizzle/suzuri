use std::collections::HashSet;

use suzuri_note_text::awkward::{
    AwkwardNote, ExpectKind, Expected, KnownFailure, check_table, line_number,
};
use suzuri_voice::context::scan::{LinkTarget, scan};

const KNOWN_STUDY_PARTS: &[KnownFailure] = &[
    KnownFailure {
        note: "07-four-backticks-with-three",
        tool: "study_parts",
        failure: r#"expected headings [(1, "Real Start"), (12, "Real End")], got [(1, "Real Start"), (5, "Fake Heading Inside"), (12, "Real End")]"#,
        reason: "parts::lines closes a four-backtick fence on a three-backtick line, exposing Fake Heading Inside.",
    },
    KnownFailure {
        note: "08-inline-triple-backticks",
        tool: "study_parts",
        failure: r#"expected headings [(1, "Start"), (5, "After Inline")], got [(1, "Start")]"#,
        reason: "parts::lines treats an inline triple-backtick code span as opening a fenced code block and hides After Inline.",
    },
    KnownFailure {
        note: "09-code-in-quote",
        tool: "study_parts",
        failure: r#"expected headings [(1, "Top"), (6, "Real After Quote")], got [(1, "Top")]"#,
        reason: "parts::lines does not close a code fence when the surrounding blockquote ends, hiding Real After Quote.",
    },
];

const KNOWN_STUDY_FORMULAS: &[KnownFailure] = &[KnownFailure {
    note: "12-words-behind-closing-dollars",
    tool: "study_formulas",
    failure: r#"expected formulas [(4, true, "m = 2, \\quad a = 3"), (11, true, "E = m c^2")], got [(11, true, "E = m c^2")]"#,
    reason: "suzuri_study::read skips the first display formula when prose follows the closing $$ on the same line.",
}];

const KNOWN_PAPER: &[KnownFailure] = &[
    KnownFailure {
        note: "15-steps-lettered-and-ordinal",
        tool: "paper",
        failure: "expected 3 distinct steps [(5, Some(1)), (9, Some(2)), (13, Some(2))], got [(5, Some(1)), (9, Some(2)), (13, Some(2)), (17, Some(2))]",
        reason: "suzuri_paper::steps collapses Step 2a and Step 2b to Some(2) and accepts Step 2nd as a fourth step.",
    },
    KnownFailure {
        note: "16-steps-underscores",
        tool: "paper",
        failure: "expected 2 distinct steps [(5, Some(1)), (9, Some(2))], got [(5, None)]",
        reason: "suzuri_paper::steps ignores __Step N.__ bold underscore openings and falls back to one unnumbered answer step.",
    },
];

const KNOWN_QUESTION_STRIP: &[KnownFailure] = &[
    KnownFailure {
        note: "17-questions-letter-digit",
        tool: "question_strip",
        failure: "expected question lines [3, 7], got []",
        reason: "note_questions does not recognize letter+digit sub-questions A1./A2. (a wish of the brief/plan, not something the drawn page marks).",
    },
    KnownFailure {
        note: "19-french-and-german-names",
        tool: "question_strip",
        failure: "expected question lines [1, 9], got [1]",
        reason: "note_questions does not recognize German heading Aufgabe 2 (a wish of the brief/plan, not something the drawn page marks).",
    },
];

const KNOWN_ASSISTANTS_VOICE: &[KnownFailure] = &[];
const KNOWN_ASSISTANTS_OUTGOING: &[KnownFailure] = &[];

const KNOWN_EXAM: &[KnownFailure] = &[
    KnownFailure {
        note: "02-properties-toml",
        tool: "exam",
        failure: r#"lines() headings mismatch: expected [(6, 1, "Real Heading")], got [(3, 1, "Fake Heading"), (6, 1, "Real Heading")]"#,
        reason: "exam::questions::lines does not skip leading +++ TOML properties, exposing Fake Heading.",
    },
    KnownFailure {
        note: "04-properties-blank-first-line",
        tool: "exam",
        failure: r#"lines() headings mismatch: expected [(7, 1, "Real Heading")], got [(4, 1, "Fake Heading"), (7, 1, "Real Heading")]"#,
        reason: "exam::questions::lines does not skip leading --- properties with a blank first line, exposing Fake Heading.",
    },
    KnownFailure {
        note: "06-bom-before-properties",
        tool: "exam",
        failure: r#"lines() headings mismatch: expected [(6, 1, "Visible Heading")], got [(3, 1, "Fake Heading"), (6, 1, "Visible Heading")]"#,
        reason: "exam::questions::lines does not skip BOM-prefixed --- properties; exam reads editor text and Zed strips BOM on load.",
    },
    KnownFailure {
        note: "09-code-in-quote",
        tool: "exam",
        failure: r#"lines() headings mismatch: expected [(1, 1, "Top"), (6, 2, "Real After Quote")], got [(1, 1, "Top")]"#,
        reason: "exam::questions::lines does not close a code fence when the surrounding blockquote ends, hiding Real After Quote.",
    },
    KnownFailure {
        note: "11-dollars-blank-line",
        tool: "exam",
        failure: r#"lines() headings mismatch: expected [(1, 1, "Math Note"), (6, 2, "Real Heading After Blank")], got [(1, 1, "Math Note")]"#,
        reason: "exam::questions::lines lets display math cross a blank line, hiding Real Heading After Blank.",
    },
    KnownFailure {
        note: "12-words-behind-closing-dollars",
        tool: "exam",
        failure: r#"lines() headings mismatch: expected [(1, 2, "Question 1"), (8, 2, "Question 2")], got [(1, 2, "Question 1")]; question "1" answer_hidden check failed: missing from answer; question "1" answer_hidden check failed: present in shown; question "2" answer_hidden check failed: present in shown"#,
        reason: "exam::questions::lines only closes display math at line end, merging Question 2 after trailing prose and failing answer_hidden checks.",
    },
    KnownFailure {
        note: "14-comments-obsidian-and-html",
        tool: "exam",
        failure: r#"lines() headings mismatch: expected [(1, 1, "Visible Title"), (17, 2, "After Code")], got [(1, 1, "Visible Title"), (4, 2, "Hidden Obsidian Heading"), (17, 2, "After Code")]"#,
        reason: "exam::questions::lines does not strip Obsidian %% comments, exposing Hidden Obsidian Heading.",
    },
    KnownFailure {
        note: "17-questions-letter-digit",
        tool: "exam",
        failure: r#"find() questions mismatch: expected [(3, "A1"), (7, "A2")], got []; question "A1" answer_hidden check failed: missing question; question "A2" answer_hidden check failed: missing question"#,
        reason: "exam::questions::find does not recognize letter+digit sub-questions A1./A2. (a wish of the brief/plan, not something the drawn page marks).",
    },
    KnownFailure {
        note: "19-french-and-german-names",
        tool: "exam",
        failure: r#"find() questions mismatch: expected [(1, "1"), (9, "2")], got [(1, "1")]; question "2" answer_hidden check failed: missing question"#,
        reason: "exam::questions::find does not recognize German heading Aufgabe 2 (a wish of the brief/plan, not something the drawn page marks).",
    },
];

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

fn expected_headings_with_level(note: &AwkwardNote) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    for expect in &note.expected {
        match expect.kind {
            ExpectKind::Heading => out.push((
                expect.line,
                expect.id.parse::<usize>().unwrap_or(0),
                expect.text.as_str(),
            )),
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

fn check_study_parts(note: &AwkwardNote) -> Vec<String> {
    let mut issues = Vec::new();
    let expected = expected_headings(note);
    let parts = suzuri_study::parts::Parts::new(note.text);
    // `Part.level` is private, so only line and title can be checked here.
    let got: Vec<(usize, &str)> = parts
        .iter()
        .filter(|part| !part.title.is_empty())
        .map(|part| (line_number(note.text, part.start), part.title.as_str()))
        .collect();
    if got != expected {
        issues.push(format!("expected headings {expected:?}, got {got:?}"));
    }
    issues
}

fn check_study_formulas(note: &AwkwardNote) -> Vec<String> {
    // When a note only specifies `display` formulas (notes 12, 16, 19 also have
    // inline variables like `$F$`, `$a$`, `$x$`), check only display formulas.
    // When a note specifies `inline` rows (note 13), check inline formulas too.
    let mut issues = Vec::new();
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
        issues.push(format!(
            "expected formulas {expected_rows:?}, got {got_refs:?}"
        ));
    }
    issues
}

fn check_paper(note: &AwkwardNote) -> Vec<String> {
    let mut issues = Vec::new();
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
            issues.push(format!("expected 0 named steps, got {fake_named:?}"));
        }
        return issues;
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
        issues.push(format!(
            "expected {} distinct steps {expected_lines_and_nums:?}, got {got:?}",
            expected.len()
        ));
    }
    issues
}

fn check_question_strip(note: &AwkwardNote) -> Vec<String> {
    let mut issues = Vec::new();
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
        issues.push(format!(
            "expected question lines {expected_lines:?}, got {distinct_lines:?}"
        ));
    }
    issues
}

fn check_assistants_voice(note: &AwkwardNote) -> Vec<String> {
    let mut issues = Vec::new();
    let scanned = scan(&suzuri_study::outgoing::for_local_lookup(note.text));
    if scanned.prose.is_empty() {
        issues.push("prose was empty".to_string());
    }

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
    issues
}

fn check_assistants_outgoing(note: &AwkwardNote) -> Vec<String> {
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

    issues
}

fn check_exam(note: &AwkwardNote) -> Vec<String> {
    let mut issues = Vec::new();
    let expected_heads = expected_headings_with_level(note);
    let lines = suzuri_clock::questions::lines(note.text);
    let got_heads: Vec<(usize, usize, &str)> = lines
        .iter()
        .filter_map(|line| {
            line.heading()
                .map(|(level, title)| (line_number(note.text, line.start), level, title.trim()))
        })
        .collect();
    if got_heads != expected_heads {
        issues.push(format!(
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
        issues.push(format!(
            "find() questions mismatch: expected {expected_q_pairs:?}, got {got_qs:?}"
        ));
    }

    for hidden in expected_hidden {
        let Some(question) = found.iter().find(|q| q.name() == hidden.id) else {
            issues.push(format!(
                "question {:?} answer_hidden check failed: missing question",
                hidden.id
            ));
            continue;
        };
        let in_answer = question
            .answer
            .iter()
            .any(|range| note.text[range.clone()].contains(&hidden.text));
        if !in_answer {
            issues.push(format!(
                "question {:?} answer_hidden check failed: missing from answer",
                hidden.id
            ));
        }
        let in_shown = question
            .shown
            .iter()
            .any(|range| note.text[range.clone()].contains(&hidden.text));
        if in_shown {
            issues.push(format!(
                "question {:?} answer_hidden check failed: present in shown",
                hidden.id
            ));
        }
    }

    issues
}

#[test]
fn readers_study_parts() {
    check_table("study_parts", KNOWN_STUDY_PARTS, check_study_parts);
}

#[test]
fn readers_study_formulas() {
    check_table("study_formulas", KNOWN_STUDY_FORMULAS, check_study_formulas);
}

#[test]
fn readers_paper() {
    check_table("paper", KNOWN_PAPER, check_paper);
}

#[test]
fn readers_question_strip() {
    check_table("question_strip", KNOWN_QUESTION_STRIP, check_question_strip);
}

#[test]
fn readers_assistants_voice() {
    check_table(
        "assistants_voice",
        KNOWN_ASSISTANTS_VOICE,
        check_assistants_voice,
    );
}

#[test]
fn readers_assistants_outgoing() {
    check_table(
        "assistants_outgoing",
        KNOWN_ASSISTANTS_OUTGOING,
        check_assistants_outgoing,
    );
}

#[test]
fn readers_exam() {
    check_table("exam", KNOWN_EXAM, check_exam);
}
