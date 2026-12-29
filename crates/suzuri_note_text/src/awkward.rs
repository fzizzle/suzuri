//! Shared corpus of made-up awkward Markdown notes and their expected readings.
//!
//! Expected answers describe what the drawn page shows, not what any reader
//! currently returns.

/// What a row of a `.expected.md` file asserts about a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExpectKind {
    Heading,
    Formula,
    Question,
    Step,
    AnswerHidden,
    Link,
    Words,
    OutgoingAbsent,
    OutgoingPresent,
    LookupAbsent,
}

impl ExpectKind {
    fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "heading" => Ok(Self::Heading),
            "formula" => Ok(Self::Formula),
            "question" => Ok(Self::Question),
            "step" => Ok(Self::Step),
            "answer_hidden" => Ok(Self::AnswerHidden),
            "link" => Ok(Self::Link),
            "words" => Ok(Self::Words),
            "outgoing_absent" => Ok(Self::OutgoingAbsent),
            "outgoing_present" => Ok(Self::OutgoingPresent),
            "lookup_absent" => Ok(Self::LookupAbsent),
            other => Err(format!("unknown expectation kind: {other:?}")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expected {
    /// 1-indexed line number, or `0` for whole-note expectations.
    pub line: usize,
    pub kind: ExpectKind,
    pub id: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct AwkwardNote {
    pub name: &'static str,
    pub text: &'static str,
    pub expected: Vec<Expected>,
}

/// One expected failing `(note, tool)` cell and its exact failure string.
#[derive(Clone, Copy, Debug)]
pub struct KnownFailure {
    pub note: &'static str,
    pub tool: &'static str,
    pub failure: &'static str,
    pub reason: &'static str,
}

/// Runs `check` on every note in the awkward corpus and asserts exact agreement
/// with `known` in both directions, including exact failure strings.
pub fn check_table(
    tool: &str,
    known: &[KnownFailure],
    check: impl Fn(&AwkwardNote) -> Vec<String>,
) {
    let notes = awkward_notes();
    let mut bad_known = Vec::new();
    for (idx, entry) in known.iter().enumerate() {
        if entry.tool != tool {
            bad_known.push(format!(
                "KNOWN[{idx}] ({}, {}): expected tool {tool:?}",
                entry.note, entry.tool
            ));
        }
        if !notes.iter().any(|note| note.name == entry.note) {
            bad_known.push(format!(
                "KNOWN[{idx}] ({}, {}): unknown note name",
                entry.note, entry.tool
            ));
        }
        if known[..idx]
            .iter()
            .any(|prev| prev.note == entry.note && prev.tool == entry.tool)
        {
            bad_known.push(format!(
                "KNOWN[{idx}] ({}, {}): duplicate KNOWN entry",
                entry.note, entry.tool
            ));
        }
    }

    let mut unexpected_red = Vec::new();
    let mut mismatch_red = Vec::new();
    let mut unexpectedly_green = Vec::new();

    for note in &notes {
        let issues = check(note);
        let entry = known
            .iter()
            .find(|item| item.note == note.name && item.tool == tool);
        match (issues.is_empty(), entry) {
            (true, None) => {}
            (false, None) => {
                unexpected_red.push(format!("({}, {}): {}", note.name, tool, issues.join("; ")));
            }
            (true, Some(entry)) => {
                unexpectedly_green.push(format!(
                    "({}, {}): KNOWN cell is now green — remove from KNOWN ({})",
                    note.name, tool, entry.reason
                ));
            }
            (false, Some(entry)) => {
                let actual = issues.join("; ");
                if actual != entry.failure {
                    mismatch_red.push(format!(
                        "({}, {}): KNOWN failure mismatch\n  expected: {:?}\n  actual:   {:?}",
                        note.name, tool, entry.failure, actual
                    ));
                }
            }
        }
    }

    assert!(
        bad_known.is_empty()
            && unexpected_red.is_empty()
            && mismatch_red.is_empty()
            && unexpectedly_green.is_empty(),
        "tool {tool} table mismatch:\nINVALID KNOWN:\n{}\nRED (not in KNOWN):\n{}\nRED (failure changed):\n{}\nGREEN (still in KNOWN):\n{}",
        bad_known.join("\n"),
        unexpected_red.join("\n"),
        mismatch_red.join("\n"),
        unexpectedly_green.join("\n")
    );
}

/// 1-indexed line number containing `byte_offset` in `text`.
pub fn line_number(text: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(text.len());
    text.as_bytes()[..clamped]
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count()
        + 1
}

fn parse_expected(name: &str, raw: &str) -> Vec<Expected> {
    let mut items = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        assert!(
            parts.len() == 4,
            "{name}.expected.md line {}: expected 4 tab-separated columns, got {}: {line:?}",
            idx + 1,
            parts.len()
        );
        let line_no = parts[0].parse::<usize>().unwrap_or_else(|err| {
            panic!(
                "{name}.expected.md line {}: invalid line number {:?}: {err}",
                idx + 1,
                parts[0]
            )
        });
        let kind = ExpectKind::parse(parts[1])
            .unwrap_or_else(|err| panic!("{name}.expected.md line {}: {err}", idx + 1));
        items.push(Expected {
            line: line_no,
            kind,
            id: parts[2].to_string(),
            text: parts[3].to_string(),
        });
    }
    items
}

const RAW_NOTES: &[(&str, &str, &str)] = &[
    (
        "01-properties-unclosed",
        include_str!("../notes/01-properties-unclosed.md"),
        include_str!("../notes/01-properties-unclosed.expected.md"),
    ),
    (
        "02-properties-toml",
        include_str!("../notes/02-properties-toml.md"),
        include_str!("../notes/02-properties-toml.expected.md"),
    ),
    (
        "03-properties-ellipsis",
        include_str!("../notes/03-properties-ellipsis.md"),
        include_str!("../notes/03-properties-ellipsis.expected.md"),
    ),
    (
        "04-properties-blank-first-line",
        include_str!("../notes/04-properties-blank-first-line.md"),
        include_str!("../notes/04-properties-blank-first-line.expected.md"),
    ),
    (
        "05-rules-in-middle",
        include_str!("../notes/05-rules-in-middle.md"),
        include_str!("../notes/05-rules-in-middle.expected.md"),
    ),
    (
        "06-bom-before-properties",
        include_str!("../notes/06-bom-before-properties.md"),
        include_str!("../notes/06-bom-before-properties.expected.md"),
    ),
    (
        "07-four-backticks-with-three",
        include_str!("../notes/07-four-backticks-with-three.md"),
        include_str!("../notes/07-four-backticks-with-three.expected.md"),
    ),
    (
        "08-inline-triple-backticks",
        include_str!("../notes/08-inline-triple-backticks.md"),
        include_str!("../notes/08-inline-triple-backticks.expected.md"),
    ),
    (
        "09-code-in-quote",
        include_str!("../notes/09-code-in-quote.md"),
        include_str!("../notes/09-code-in-quote.expected.md"),
    ),
    (
        "10-hash-comment-in-code",
        include_str!("../notes/10-hash-comment-in-code.md"),
        include_str!("../notes/10-hash-comment-in-code.expected.md"),
    ),
    (
        "11-dollars-blank-line",
        include_str!("../notes/11-dollars-blank-line.md"),
        include_str!("../notes/11-dollars-blank-line.expected.md"),
    ),
    (
        "12-words-behind-closing-dollars",
        include_str!("../notes/12-words-behind-closing-dollars.md"),
        include_str!("../notes/12-words-behind-closing-dollars.expected.md"),
    ),
    (
        "13-dollar-inside-text",
        include_str!("../notes/13-dollar-inside-text.md"),
        include_str!("../notes/13-dollar-inside-text.expected.md"),
    ),
    (
        "14-comments-obsidian-and-html",
        include_str!("../notes/14-comments-obsidian-and-html.md"),
        include_str!("../notes/14-comments-obsidian-and-html.expected.md"),
    ),
    (
        "15-steps-lettered-and-ordinal",
        include_str!("../notes/15-steps-lettered-and-ordinal.md"),
        include_str!("../notes/15-steps-lettered-and-ordinal.expected.md"),
    ),
    (
        "16-steps-underscores",
        include_str!("../notes/16-steps-underscores.md"),
        include_str!("../notes/16-steps-underscores.expected.md"),
    ),
    (
        "17-questions-letter-digit",
        include_str!("../notes/17-questions-letter-digit.md"),
        include_str!("../notes/17-questions-letter-digit.expected.md"),
    ),
    (
        "18-question-repeated-in-callout",
        include_str!("../notes/18-question-repeated-in-callout.md"),
        include_str!("../notes/18-question-repeated-in-callout.expected.md"),
    ),
    (
        "19-french-and-german-names",
        include_str!("../notes/19-french-and-german-names.md"),
        include_str!("../notes/19-french-and-german-names.expected.md"),
    ),
    (
        "20-crlf-line-endings",
        include_str!("../notes/20-crlf-line-endings.md"),
        include_str!("../notes/20-crlf-line-endings.expected.md"),
    ),
    (
        "21-part-and-case-headings",
        include_str!("../notes/21-part-and-case-headings.md"),
        include_str!("../notes/21-part-and-case-headings.expected.md"),
    ),
];

pub fn awkward_notes() -> Vec<AwkwardNote> {
    RAW_NOTES
        .iter()
        .map(|(name, text, raw_expected)| AwkwardNote {
            name,
            text,
            expected: parse_expected(name, raw_expected),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::*;

    fn drawn_page_properties(note: &str) -> Option<Range<usize>> {
        let bom = if note.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        let buffer_text = &note[bom..];
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_md::LANGUAGE.into())
            .expect("tree-sitter-md language");
        let tree = parser.parse(buffer_text, None).expect("parse markdown");
        let root = tree.root_node();
        let mut cursor = root.walk();
        for child in root.children(&mut cursor) {
            if matches!(child.kind(), "minus_metadata" | "plus_metadata") {
                let range = child.byte_range();
                return Some(bom + range.start..bom + range.end);
            }
        }
        None
    }

    #[test]
    fn awkward_corpus_parses_and_matches_drawn_page_properties() {
        let notes = awkward_notes();
        assert_eq!(notes.len(), 21);
        for note in &notes {
            assert!(
                !note.expected.is_empty(),
                "{} has empty expectations",
                note.name
            );
            let got = crate::properties(note.text);
            let drawn = drawn_page_properties(note.text);
            assert_eq!(
                got, drawn,
                "{}: properties {:?} disagreed with tree-sitter-md {:?}",
                note.name, got, drawn
            );
        }
    }

    #[test]
    fn bom_and_crlf_notes_keep_exact_bytes() {
        let notes = awkward_notes();
        let bom = notes
            .iter()
            .find(|note| note.name == "06-bom-before-properties")
            .expect("06-bom-before-properties");
        assert!(
            bom.text.starts_with("\u{feff}---"),
            "06-bom-before-properties must start with UTF-8 BOM before ---"
        );

        let crlf = notes
            .iter()
            .find(|note| note.name == "20-crlf-line-endings")
            .expect("20-crlf-line-endings");
        assert!(
            crlf.text.contains("\r\n"),
            "20-crlf-line-endings must contain CRLF line endings"
        );
        assert!(
            crlf.text.ends_with("\r\n"),
            "20-crlf-line-endings must end with CRLF"
        );
        assert!(
            !crlf.text.replace("\r\n", "").contains('\n'),
            "20-crlf-line-endings must not contain bare LF"
        );
    }

    #[test]
    fn line_number_helper_is_one_indexed() {
        let sample = "first\nsecond\r\nthird";
        assert_eq!(line_number(sample, 0), 1);
        assert_eq!(line_number(sample, 5), 1);
        assert_eq!(line_number(sample, 6), 2);
        assert_eq!(line_number(sample, 14), 3);
    }
}
