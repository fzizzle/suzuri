//! Table escapes are absent from the editable field. Remember which bars
//! had one so that editing a word need not respell the rest of the cell.
use crate::tables::cell_math_ranges;
use collections::HashMap;
use editor::Editor;
use gpui::App;
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};
use std::ops::Range;

pub(super) struct OriginalBars(Vec<(Range<Anchor>, usize)>);

fn slashes(text: &str, at: usize) -> usize {
    text.as_bytes()[..at]
        .iter()
        .rev()
        .take_while(|&&byte| byte == b'\\')
        .count()
}

impl OriginalBars {
    pub(super) fn new(source: &str, field: &Editor, cx: &App) -> Self {
        if !source.contains('|') {
            return Self(Vec::new());
        }
        let snapshot = field.buffer().read(cx).snapshot(cx);
        // The field drops one table escape before each escaped bar.
        let mut removed = 0;
        Self(
            source
                .match_indices('|')
                .map(|(at, _)| {
                    let count = slashes(source, at);
                    removed += usize::from(count > 0);
                    let start = MultiBufferOffset(at - removed);
                    (
                        snapshot.anchor_after(start)..snapshot.anchor_before(start + 1usize),
                        count,
                    )
                })
                .collect(),
        )
    }

    pub(super) fn write(&self, field: &Editor, text: &str, cx: &App) -> String {
        if !text.contains('|') {
            return text.to_owned();
        }
        let snapshot = field.buffer().read(cx).snapshot(cx);
        let mut original = HashMap::default();
        for (span, count) in &self.0 {
            let at = span.start.to_offset(&snapshot).0;
            if span.end.to_offset(&snapshot).0 == at + 1
                && text.as_bytes().get(at) == Some(&b'|')
                && slashes(text, at) == count.saturating_sub(1)
            {
                original.insert(at, *count);
            }
        }
        escape(text, &original)
    }
}

/// How new text is written in a cell, whose bars are all its own.
pub(super) fn escape_new(text: &str) -> String {
    escape(text, &HashMap::default())
}

/// `original` has the bars that were in the cell before, with the slashes each had in the file.
fn escape(text: &str, original: &HashMap<usize, usize>) -> String {
    // Pair only new TeX norm signs. A bar brought in from the file
    // must never become the other half of a new pair.
    let mut norms = HashMap::default();
    let formulas = cell_math_ranges(text);
    for (_, range) in &formulas {
        let mut bars = text[range.clone()]
            .match_indices('|')
            .map(|(at, _)| range.start + at)
            .peekable();
        let mut first: Option<usize> = None;
        while let Some(at) = bars.next() {
            if original.contains_key(&at) {
                continue;
            }
            if slashes(text, at) % 2 == 1 {
                if let Some(left) = first.take() {
                    norms.insert(left, (left - 1, left + 1));
                    norms.insert(at, (at - 1, at + 1));
                } else {
                    first = Some(at);
                }
            } else if bars.peek() == Some(&(at + 1)) && !original.contains_key(&(at + 1)) {
                norms.insert(at, (at, at + 2));
                bars.next();
            }
        }
    }
    let mut written = String::with_capacity(text.len());
    let mut formulas = formulas.into_iter().map(|(_, range)| range).peekable();
    let mut from = 0;
    for (at, _) in text.match_indices('|') {
        if at < from {
            continue;
        }
        if let Some(&(start, end)) = norms.get(&at) {
            written.push_str(&text[from..start]);
            written.push_str(r"\Vert");
            if text[end..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                written.push(' ');
            }
            from = end;
            continue;
        }
        written.push_str(&text[from..at]);
        while formulas.peek().is_some_and(|range| range.end <= at) {
            formulas.next();
        }
        let in_math = formulas.peek().is_some_and(|range| range.contains(&at));
        let escape = match original.get(&at) {
            Some(0) => !in_math,
            Some(_) => true,
            None => slashes(text, at).is_multiple_of(2),
        };
        if escape {
            written.push('\\');
        }
        written.push('|');
        from = at + 1;
    }
    written.push_str(&text[from..]);
    written
}
