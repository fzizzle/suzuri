//! The contents list of a note: its headings, in the words they are read as.

use gpui::{App, Entity};
use language::{BufferSnapshot, OutlineItem, ToOffset};
use pulldown_cmark::{Event, Options, Parser};

const MARKDOWN: &str = "Markdown";

pub(crate) fn is_note(buffer: &BufferSnapshot) -> bool {
    buffer
        .language()
        .is_some_and(|language| language.name() == MARKDOWN)
}

pub(crate) fn is_open_in(editor: &Entity<editor::Editor>, cx: &App) -> bool {
    editor
        .read(cx)
        .buffer()
        .read(cx)
        .snapshot(cx)
        .as_singleton()
        .is_some_and(is_note)
}

/// `item` as an entry of the contents list, or nothing when it is a line of the
/// note's properties or of a block of code.
pub(crate) fn heading<T: ToOffset>(
    mut item: OutlineItem<T>,
    note: &BufferSnapshot,
) -> Option<OutlineItem<T>> {
    let start = item.source_range_for_text.start.to_offset(note);
    let page = note.syntax_layers().next()?;
    let mut node = page
        .node()
        .descendant_for_byte_range(start, start + 1)
        .filter(|_| page.language.name() == MARKDOWN)?;
    while !matches!(node.kind(), "atx_heading" | "setext_heading") {
        node = node.parent()?;
    }

    item.text = heading_text(&item.text).into();
    item.highlight_ranges = Vec::new();
    item.name_ranges = vec![0..item.text.len()];
    Some(item)
}

/// The words of a heading without the signs that make it one, or that make a part
/// of it bold or a link. A formula keeps its source between dollar signs.
fn heading_text(source: &str) -> String {
    let line = source.trim();
    let line = if line.starts_with('#') {
        line.to_string()
    } else {
        // Without its signs `1. Shape functions` would be read as a list.
        format!("# {line}")
    };
    let options = Options::ENABLE_MATH | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_WIKILINKS;
    let mut text = String::new();
    for event in Parser::new_ext(&line, options) {
        match event {
            Event::Text(words) | Event::Code(words) => text.push_str(&words),
            Event::InlineMath(formula) | Event::DisplayMath(formula) => {
                text.push('$');
                text.push_str(&formula);
                text.push('$');
            }
            Event::SoftBreak | Event::HardBreak => text.push(' '),
            _ => {}
        }
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        line.trim_matches(['#', ' ']).to_string()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::heading_text;

    #[test]
    fn test_a_heading_is_read_without_its_signs() {
        for (source, expected) in [
            ("# Three-bar truss", "Three-bar truss"),
            ("## 1. Shape functions", "1. Shape functions"),
            ("### **Step 2** — the *stiffness*", "Step 2 — the stiffness"),
            ("## `solve` and ~~old~~ new", "solve and old new"),
            ("## See [[L05 Gauss points|lecture 5]]", "See lecture 5"),
            ("## See [[L05 Gauss points]]", "See L05 Gauss points"),
            ("## A [link](https://example.org)", "A link"),
            (
                r"## The matrix $\mathbf{K}_e$",
                r"The matrix $\mathbf{K}_e$",
            ),
            ("## Closed ##", "Closed"),
            ("1. Without signs", "1. Without signs"),
            ("## C# and F#", "C# and F#"),
        ] {
            assert_eq!(heading_text(source), expected, "{source}");
        }
    }
}
