//! How a note is written: plain text in, plain data out.
//!
//! No editor and no window live here. Every tool that reads a note asks this
//! crate instead of deciding on its own where a block begins or ends.

mod links;
mod rename;
mod rename_decision;
#[cfg(test)]
mod trial_firm;

use std::borrow::Cow;
use std::ops::Range;
use std::path::{Path, PathBuf};

#[cfg(any(test, feature = "test-support"))]
pub mod awkward;

pub use links::*;
pub use rename::*;
pub use rename_decision::*;

const QUARTO_EXTENSION: &str = "qmd";

pub const NOTE_ENDINGS: [&str; 3] = ["md", QUARTO_EXTENSION, "markdown"];

/// The part after the last dot of a note's name.
pub fn is_note_ending(ending: &str) -> bool {
    NOTE_ENDINGS
        .iter()
        .any(|known| ending.eq_ignore_ascii_case(known))
}

pub fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|ending| ending.to_str())
        .is_some_and(is_note_ending)
}

/// Where a list of names would stand beside any file. Only to read one that is there.
pub fn study_list_beside(file: &Path) -> PathBuf {
    file.with_extension("study")
}

/// Where the list of names of `note` is, or would be made. None beside a file that is no note.
pub fn study_file_for(note: &Path) -> Option<PathBuf> {
    is_markdown(note).then(|| study_list_beside(note))
}

pub fn is_quarto(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ending| ending.eq_ignore_ascii_case(QUARTO_EXTENSION))
}

/// Where the block of properties at the head of `note` begins and ends, in
/// bytes, including its closing line break.
///
/// Returns `None` when the note has no properties block at its head.
///
/// The rule matches Zed's markdown parser (`tree-sitter-md`), which draws the
/// page:
/// - Starts at the very top of the note, after an optional UTF-8 byte-order
///   mark (which Zed strips when loading a file into a buffer).
/// - Opening line: up to three leading spaces, then `---` or `+++`, optional
///   spaces or tabs, and a line break (`\r\n`, `\n` or `\r`).
/// - Closing line: at column 0, the same three marks (`---` for `---`, `+++`
///   for `+++`), optional spaces or tabs, and a line break (`\r\n`, `\n` or
///   `\r`). A line of `...`, an unclosed block, or a closing line at the end
///   of the file without a line break is not properties on the drawn page.
/// - Empty blocks (`---\n---\n`) and blocks beginning with a blank line count
///   as properties, as on the drawn page.
pub fn properties(note: &str) -> Option<Range<usize>> {
    property_block(note).map(|block| block.range)
}

pub struct PropertyBlock {
    pub range: Range<usize>,
    pub body: Range<usize>,
    pub toml: bool,
}

/// The bytes between the two matching delimiters, and the format they declare.
pub fn property_block(note: &str) -> Option<PropertyBlock> {
    let start = if note.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let bytes = note.as_bytes();
    let mut at = start;

    let mut spaces = 0;
    while spaces < 3 && bytes.get(at) == Some(&b' ') {
        at += 1;
        spaces += 1;
    }

    let fence = match bytes.get(at..at + 3) {
        Some(b"---") => b"---",
        Some(b"+++") => b"+++",
        _ => return None,
    };
    at += 3;

    while matches!(bytes.get(at), Some(b' ' | b'\t')) {
        at += 1;
    }
    at += line_break_len(bytes, at)?;

    let body = at;
    while at < bytes.len() {
        if bytes.get(at..at + 3) == Some(fence.as_slice()) {
            let mut close = at + 3;
            while matches!(bytes.get(close), Some(b' ' | b'\t')) {
                close += 1;
            }
            if let Some(break_len) = line_break_len(bytes, close) {
                return Some(PropertyBlock {
                    range: start..close + break_len,
                    body: body..at,
                    toml: fence == b"+++",
                });
            }
        }
        while at < bytes.len() && !matches!(bytes[at], b'\n' | b'\r') {
            at += 1;
        }
        at += line_break_len(bytes, at)?;
    }

    None
}

/// `note` with any leading properties block replaced by spaces, keeping every
/// line break and every byte offset after it the same.
///
/// A UTF-8 byte-order mark before the block is also replaced by three spaces
/// so markdown parsers do not see a stray character before the body.
pub fn blank_properties(note: &str) -> Cow<'_, str> {
    let Some(range) = properties(note) else {
        return Cow::Borrowed(note);
    };
    let mut out = String::with_capacity(note.len());
    for byte in &note.as_bytes()[..range.end] {
        match byte {
            b'\n' => out.push('\n'),
            b'\r' => out.push('\r'),
            _ => out.push(' '),
        }
    }
    out.push_str(&note[range.end..]);
    Cow::Owned(out)
}

/// The note without its leading properties block.
pub fn without_properties(note: &str) -> &str {
    match properties(note) {
        Some(range) => &note[range.end..],
        None => note,
    }
}

fn line_break_len(bytes: &[u8], at: usize) -> Option<usize> {
    match bytes.get(at) {
        Some(b'\n') => Some(1),
        Some(b'\r') => Some(if bytes.get(at + 1) == Some(&b'\n') {
            2
        } else {
            1
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Zed's markdown parser (`tree-sitter-md`) takes for properties on
    /// the drawn page. Zed's buffer strips a leading UTF-8 BOM on load, so we
    /// strip it here the same way and shift the node range back into `note`.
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

    struct Case {
        name: &'static str,
        note: &'static str,
        expected: Option<&'static str>,
    }

    const CASES: &[Case] = &[
        Case {
            name: "empty note",
            note: "",
            expected: None,
        },
        Case {
            name: "plain note without properties",
            note: "# Heading\n\nBody.\n",
            expected: None,
        },
        Case {
            name: "ordinary YAML properties",
            note: "---\ntitle: Beam\n---\n\nBody.\n",
            expected: Some("---\ntitle: Beam\n---\n"),
        },
        Case {
            name: "TOML properties with +++",
            note: "+++\ntitle = \"Beam\"\n+++\n\nBody.\n",
            expected: Some("+++\ntitle = \"Beam\"\n+++\n"),
        },
        Case {
            name: "mismatched --- closed by +++",
            note: "---\ntitle: Beam\n+++\nBody.\n",
            expected: None,
        },
        Case {
            name: "mismatched +++ closed by ---",
            note: "+++\ntitle = \"Beam\"\n---\nBody.\n",
            expected: None,
        },
        Case {
            name: "ellipsis closing line is not properties on the page",
            note: "---\ntitle: Beam\n...\nBody.\n",
            expected: None,
        },
        Case {
            name: "spaces and tabs after opening and closing dashes",
            note: "---  \t\ntitle: Beam\n--- \t \nBody.\n",
            expected: Some("---  \t\ntitle: Beam\n--- \t \n"),
        },
        Case {
            name: "spaces and tabs after +++ fences",
            note: "+++ \t\ntitle = \"Beam\"\n+++\t \nBody.\n",
            expected: Some("+++ \t\ntitle = \"Beam\"\n+++\t \n"),
        },
        Case {
            name: "Windows CRLF line endings",
            note: "---\r\ntitle: Beam\r\n---\r\nBody.\r\n",
            expected: Some("---\r\ntitle: Beam\r\n---\r\n"),
        },
        Case {
            name: "bare CR line endings",
            note: "---\rtitle: Beam\r---\rBody.",
            expected: Some("---\rtitle: Beam\r---\r"),
        },
        Case {
            name: "UTF-8 byte-order mark before properties",
            note: "\u{feff}---\ntitle: Beam\n---\nBody.\n",
            expected: Some("---\ntitle: Beam\n---\n"),
        },
        Case {
            name: "UTF-8 byte-order mark without properties",
            note: "\u{feff}# Heading\nBody.\n",
            expected: None,
        },
        Case {
            name: "unclosed block is not properties",
            note: "---\ntitle: Beam\nBody.\n",
            expected: None,
        },
        Case {
            name: "closing dashes at EOF without line break",
            note: "---\ntitle: Beam\n---",
            expected: None,
        },
        Case {
            name: "empty YAML block",
            note: "---\n---\nBody.\n",
            expected: Some("---\n---\n"),
        },
        Case {
            name: "empty TOML block",
            note: "+++\n+++\nBody.\n",
            expected: Some("+++\n+++\n"),
        },
        Case {
            name: "blank line right after opening dashes",
            note: "---\n\ntitle: Beam\n---\nBody.\n",
            expected: Some("---\n\ntitle: Beam\n---\n"),
        },
        Case {
            name: "leading blank line before dashes",
            note: "\n---\ntitle: Beam\n---\nBody.\n",
            expected: None,
        },
        Case {
            name: "two rules in the middle of a note",
            note: "# Heading\n\n---\ntitle: not properties\n---\n\nAfter.\n",
            expected: None,
        },
        Case {
            name: "four dashes do not open properties",
            note: "----\ntitle: Beam\n----\nBody.\n",
            expected: None,
        },
        Case {
            name: "four dashes inside do not close properties",
            note: "---\ntitle: Beam\n----\n---\nBody.\n",
            expected: Some("---\ntitle: Beam\n----\n---\n"),
        },
        Case {
            name: "text after opening dashes",
            note: "--- yaml\ntitle: Beam\n---\nBody.\n",
            expected: None,
        },
        Case {
            name: "spaces between opening dashes",
            note: "- - -\ntitle: Beam\n---\nBody.\n",
            expected: None,
        },
        Case {
            name: "indented opening dashes up to three spaces",
            note: "   ---\ntitle: Beam\n---\nBody.\n",
            expected: Some("   ---\ntitle: Beam\n---\n"),
        },
        Case {
            name: "indented opening pluses up to three spaces",
            note: "   +++\ntitle = \"Beam\"\n+++\nBody.\n",
            expected: Some("   +++\ntitle = \"Beam\"\n+++\n"),
        },
        Case {
            name: "four leading spaces on opening dashes",
            note: "    ---\ntitle: Beam\n---\nBody.\n",
            expected: None,
        },
        Case {
            name: "leading tab on opening dashes",
            note: "\t---\ntitle: Beam\n---\nBody.\n",
            expected: None,
        },
        Case {
            name: "indented closing dashes do not close",
            note: "---\ntitle: Beam\n ---\nBody.\n",
            expected: None,
        },
        Case {
            name: "text after closing dashes does not close",
            note: "---\ntitle: Beam\n--- more\n---\nBody.\n",
            expected: Some("---\ntitle: Beam\n--- more\n---\n"),
        },
        Case {
            name: "properties only with trailing newline",
            note: "---\ntitle: Beam\n---\n",
            expected: Some("---\ntitle: Beam\n---\n"),
        },
        Case {
            name: "multibyte UTF-8 characters inside properties",
            note: "---\ntitle: température in °C — Δ\n---\nBody.\n",
            expected: Some("---\ntitle: température in °C — Δ\n---\n"),
        },
    ];

    #[test]
    fn properties_table_and_agreement_with_drawn_page() {
        let mut failures = Vec::new();
        for case in CASES {
            let got = properties(case.note);
            let got_slice = got.as_ref().map(|range| &case.note[range.clone()]);
            if got_slice != case.expected {
                failures.push(format!(
                    "{}: properties gave {:?}, expected {:?}",
                    case.name, got_slice, case.expected
                ));
            }

            let drawn = drawn_page_properties(case.note);
            if got != drawn {
                failures.push(format!(
                    "{}: properties {:?} disagreed with drawn page {:?}",
                    case.name, got, drawn
                ));
            }

            let blanked = blank_properties(case.note);
            if blanked.len() != case.note.len() {
                failures.push(format!(
                    "{}: blank_properties changed byte length ({} != {})",
                    case.name,
                    blanked.len(),
                    case.note.len()
                ));
            }
            let expected_body = match &got {
                Some(range) => &case.note[range.end..],
                None => case.note,
            };
            if without_properties(case.note) != expected_body {
                failures.push(format!("{}: without_properties disagreed", case.name));
            }
            if let Some(range) = &got {
                let prefix = &blanked[..range.end];
                if !prefix.bytes().all(|b| matches!(b, b' ' | b'\n' | b'\r')) {
                    failures.push(format!(
                        "{}: blank_properties left non-blank bytes in prefix: {:?}",
                        case.name, prefix
                    ));
                }
                let orig_breaks: Vec<u8> = case.note.as_bytes()[..range.end]
                    .iter()
                    .copied()
                    .filter(|b| matches!(b, b'\n' | b'\r'))
                    .collect();
                let blank_breaks: Vec<u8> = prefix
                    .bytes()
                    .filter(|b| matches!(b, b'\n' | b'\r'))
                    .collect();
                if orig_breaks != blank_breaks {
                    failures.push(format!(
                        "{}: blank_properties changed line breaks",
                        case.name
                    ));
                }
                if &blanked[range.end..] != expected_body {
                    failures.push(format!("{}: blank_properties altered body", case.name));
                }
            } else if blanked != case.note {
                failures.push(format!(
                    "{}: blank_properties altered a note with no properties",
                    case.name
                ));
            }
        }
        assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
    }
}
