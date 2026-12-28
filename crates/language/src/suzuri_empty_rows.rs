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
    if !is_markdown(grammar) {
        return places;
    }
    // Only the lines with a bar are read: from one bar to the next that is on a later line.
    let (mut at, mut read_to) = (from, from);
    for chunk in text.chunks_in_range(from..text.len()) {
        for (bar, _) in chunk.match_indices('|') {
            if at + bar < read_to {
                continue;
            }
            let row = text.offset_to_point(at + bar).row;
            let start = text.point_to_offset(Point::new(row, 0)).max(from);
            read_to = text.point_to_offset(Point::new(row, text.line_len(row)));
            let line = text.chunks_in_range(start..read_to).collect::<String>();
            places.extend(place_in_empty_row(&line).map(|place| start + place));
        }
        at += chunk.len();
    }
    places
}

/// Where a letter can stand in this line, if it is a table row without a word.
fn place_in_empty_row(line: &str) -> Option<usize> {
    let line = line.trim_end();
    let (before, cells) = line.split_at(line.find('|')?);
    let is_empty = before.chars().all(|sign| matches!(sign, ' ' | '\t' | '>'))
        && cells.chars().all(|sign| matches!(sign, ' ' | '\t' | '|'));
    (is_empty && cells.len() > 1).then_some(before.len() + 1)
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
