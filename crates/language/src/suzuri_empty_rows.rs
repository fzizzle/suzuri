//! The grammar of Markdown gives up at a table row with nothing in any of its cells, which every new
//! row is: all that follows is one error then. So its parser is told of a letter in each empty row.
//! The letter takes the place of one byte, so every place stays what it is, and only the parser
//! hears of it: the text is not touched.

use std::ops::Range;

use text::{BufferSnapshot, Point, Rope};
use tree_sitter::{InputEdit, Tree};

use crate::Grammar;

fn is_markdown(grammar: &Grammar) -> bool {
    grammar.ts_language.id_for_node_kind("pipe_table_row", true) != 0
}

/// Where the letters go, from `from` to the end of the text. A row can be in a quote.
pub(crate) fn places(grammar: &Grammar, text: &Rope, from: usize) -> Vec<usize> {
    let mut places = Vec::new();
    let mut chunks = text.chunks_in_range(from..text.len());
    if !is_markdown(grammar) || !chunks.any(|chunk| chunk.contains('|')) {
        return places;
    }
    let (mut first, mut last, mut has_words) = (None, from, false);
    let bytes = text.bytes_in_range(from..text.len()).flatten().copied();
    for (at, byte) in (from..).zip(bytes.chain([b'\n'])) {
        match byte {
            b'\n' => {
                if let Some(first) = first.take()
                    && !has_words
                    && last > first
                {
                    places.push(first + 1);
                }
                has_words = false;
            }
            b'|' => (_, last) = (first.get_or_insert(at), at),
            b' ' | b'\t' | b'\r' => {}
            b'>' if first.is_none() => {}
            _ => has_words = true,
        }
    }
    places
}

/// What the parser gets of `chunk`, which begins at `at`.
pub(crate) fn fill<'a>(places: &[usize], at: usize, chunk: &'a [u8]) -> &'a [u8] {
    match places.binary_search(&at) {
        Ok(_) if !chunk.is_empty() => b"x",
        Ok(_) => chunk,
        Err(next) => {
            let until = places.get(next).map_or(chunk.len(), |place| place - at);
            &chunk[..chunk.len().min(until)]
        }
    }
}

/// A letter comes and goes with what its line says, which can be beside the edit. So the old tree
/// of a layer that begins at `start` has to be read again in the whole of every edited line.
pub(crate) fn touch(
    grammar: &Grammar,
    text: &BufferSnapshot,
    tree: &Tree,
    start: usize,
    edits: &[Range<usize>],
) -> Option<Tree> {
    if !is_markdown(grammar) {
        return None;
    }
    let origin = text.offset_to_point(start);
    let mut tree = tree.clone();
    for edit in edits.iter().filter(|edit| edit.end >= start) {
        let row = |offset: usize| text.offset_to_point(offset.max(start)).row;
        let (first, last) = (row(edit.start), row(edit.end));
        let from = text.point_to_offset(Point::new(first, 0)).max(start);
        let to = text.point_to_offset(Point::new(last, text.line_len(last)));
        let point = |offset| {
            let point = text.offset_to_point(offset) - origin;
            tree_sitter::Point::new(point.row as usize, point.column as usize)
        };
        tree.edit(&InputEdit {
            start_byte: from - start,
            old_end_byte: to - start,
            new_end_byte: to - start,
            start_position: point(from),
            old_end_position: point(to),
            new_end_position: point(to),
        });
    }
    Some(tree)
}

#[cfg(test)]
#[path = "suzuri_empty_rows_tests.rs"]
mod tests;
