//! SUZURI: What the built-in helper for notes suggests while one is written.
//!
//! It gives each suggestion the text to replace, and gets that wrong twice. A kind of callout
//! replaces all that stands before the cursor in a quote, so Enter after "goes to" took the line
//! away and put a callout "todo" there. A link replaces one of the two brackets after the cursor.

use language::{Anchor, BufferSnapshot, ToOffset as _, ToPoint as _};
use text::Point;

use crate::lsp_command::ParsedCompletionEdit;

pub(crate) const SERVER_NAME: &str = "markdown-oxide";

/// Lets the suggestion replace what it should, and says whether it has a place there at all.
pub(crate) fn mend(
    edit: &mut ParsedCompletionEdit,
    cursor: Anchor,
    snapshot: &BufferSnapshot,
) -> bool {
    let is_callout = edit.new_text.starts_with("> [!");
    if !is_callout && !edit.new_text.contains("]]") {
        return true;
    }
    let start = edit.replace_range.start.to_offset(snapshot);
    let position = cursor.to_point(snapshot);
    let cursor = cursor.to_offset(snapshot);
    let line_end = Point::new(position.row, snapshot.line_len(position.row)).to_offset(snapshot);
    if start > cursor {
        return false;
    }
    let after = snapshot
        .text_for_range(cursor..line_end)
        .collect::<String>();
    let brackets = after.bytes().take_while(|byte| *byte == b']').count();
    let replaced_brackets = if is_callout {
        let written = snapshot.text_for_range(start..cursor).collect::<String>();
        if !begins_a_callout(&written) || brackets > 1 || after.trim_end().len() != brackets {
            return false;
        }
        brackets
    } else {
        brackets.min(2)
    };
    edit.replace_range =
        edit.replace_range.start..snapshot.anchor_after(cursor + replaced_brackets);
    true
}

/// Whether a line of a quote is on its way to say what kind of callout it opens, as `> [!no`.
fn begins_a_callout(written: &str) -> bool {
    written
        .trim_start()
        .strip_prefix('>')
        .and_then(|written| written.trim_start().strip_prefix('['))
        .map(|written| written.strip_prefix('!').unwrap_or(written))
        .is_some_and(|kind| {
            kind.chars()
                .all(|letter| letter.is_alphanumeric() || letter == '-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext as _;
    use language::Buffer;

    /// Takes the suggestion `new_text` where `|` stands in the note. The helper replaces from `«`
    /// to one letter after the cursor, or to the cursor at the end of a line.
    fn take(note: &str, new_text: &str, cx: &mut gpui::TestAppContext) -> Option<String> {
        let start = note.find('«').expect("a start");
        let note = note.replace('«', "");
        let cursor = note.find('|').expect("a cursor");
        let buffer = cx.new(|cx| Buffer::local(note.replace('|', ""), cx));
        buffer.update(cx, |buffer, cx| {
            let snapshot = buffer.snapshot();
            let end = (cursor + 1).min(snapshot.len());
            let mut edit = ParsedCompletionEdit {
                replace_range: snapshot.anchor_before(start)..snapshot.anchor_after(end),
                insert_range: None,
                new_text: new_text.into(),
            };
            mend(&mut edit, snapshot.anchor_after(cursor), &snapshot).then(|| {
                buffer.edit([(edit.replace_range, edit.new_text)], None, cx);
                buffer.text()
            })
        })
    }

    #[gpui::test]
    fn test_a_kind_of_callout_replaces_no_words(cx: &mut gpui::TestAppContext) {
        let callout = "> [!todo] Title";
        for written in [
            "«> The heat is given to|",
            "«> |",
            "«>|",
            "«> [!note] A question|",
            "«> [!no|te] A rule",
            "«> [!no| rule",
            "«> see [this|",
            "«> > [!no|",
        ] {
            assert_eq!(take(written, callout, cx), None, "{written}");
        }
        for written in [
            "«> [!to|",
            "«> [!to|]",
            "«>[!|]",
            "«> [|]",
            "«> [!to|\n\nwords",
        ] {
            let note = take(written, callout, cx);
            let rest = written.split_once('\n').map_or("", |(_, rest)| rest);
            let expected = if rest.is_empty() {
                callout.to_string()
            } else {
                format!("{callout}\n{rest}")
            };
            assert_eq!(note.as_deref(), Some(expected.as_str()), "{written}");
        }
    }

    #[gpui::test]
    fn test_a_link_replaces_both_its_brackets(cx: &mut gpui::TestAppContext) {
        for (written, expected) in [
            ("see [[«Gas|]]", "see [[Gas law]]"),
            ("see [[«Gas|", "see [[Gas law]]"),
            ("see [[«|]] there", "see [[Gas law]] there"),
            ("> [[«Gas|]]]", "> [[Gas law]]]"),
        ] {
            assert_eq!(
                take(written, "Gas law]]", cx).as_deref(),
                Some(expected),
                "{written}"
            );
        }
        // Whatever else it suggests stays as it is.
        assert_eq!(take("«#t|", "#test", cx).as_deref(), Some("#test"));
    }
}
