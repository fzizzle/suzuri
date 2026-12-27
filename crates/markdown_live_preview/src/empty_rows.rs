//! The grammar of Markdown gives up at a table row with nothing in any of its cells, which every new
//! row is. All that follows, down to the end of the note, is one error then: no headings, no boxes,
//! no tasks.
//!
//! Such a note is read once more, with a letter in each empty row. The letter takes the place of a
//! space, so every place in the note stays what it is, and nobody gets to see it.

use std::{ops::Range, sync::Arc};

use collections::HashMap;
use tree_sitter::{InputEdit, Node, Parser, Point, Tree};

#[cfg(test)]
thread_local! {
    /// How often a note was read from its start to its end, and not only where it changed.
    pub(crate) static WHOLE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone)]
pub(crate) struct ReadAgain {
    /// The note with the letters in its empty rows.
    text: Arc<str>,
    note: Tree,
    words: Vec<Words>,
}

/// The words of a paragraph, a heading or a cell, which have a grammar of their own.
#[derive(Clone)]
struct Words {
    range: Range<usize>,
    start: Point,
    /// Its places are counted from the start of the words, so it can be used where they move.
    tree: Tree,
}

/// `None` for a note that the grammar can read as it is. The first of `blocks` is the whole note.
pub(crate) fn read_again(
    text: &str,
    blocks: &[Node],
    inlines: &[Node],
    previous: Option<&ReadAgain>,
) -> Option<ReadAgain> {
    let note = blocks.first().filter(|note| note.has_error())?;
    let text = fill_empty_rows(text)?;
    if let Some(previous) = previous
        && *previous.text == *text
    {
        return Some(previous.clone());
    }
    let tree = language::with_parser(|parser| {
        parser.set_language(&note.language()).ok()?;
        let old = previous.map(|previous| {
            let mut tree = previous.note.clone();
            tree.edit(&edit_between(&previous.text, &text));
            tree
        });
        #[cfg(test)]
        if old.is_none() {
            WHOLE_READS.set(WHOLE_READS.get() + 1);
        }
        parser.parse(&text, old.as_ref())
    })?;
    let words = inlines.first().and_then(|inline| {
        language::with_parser(|parser| {
            parser.set_language(&inline.language()).ok()?;
            Some(read_words(&tree, &text, previous, parser))
        })
    });
    Some(ReadAgain {
        text: text.into(),
        note: tree,
        words: words.unwrap_or_default(),
    })
}

impl ReadAgain {
    /// Puts what was read in the place of the first of `blocks` and of its words.
    pub(crate) fn replace<'a>(&'a self, blocks: &mut Vec<Node<'a>>, inlines: &mut Vec<Node<'a>>) {
        let Some((note, examples)) = blocks.split_first_mut() else {
            return;
        };
        *note = self.note.root_node();
        // Those of a note that is written out in this one stay.
        inlines.retain(|inline| {
            examples.iter().any(|example| {
                example.start_byte() <= inline.start_byte()
                    && inline.end_byte() <= example.end_byte()
            })
        });
        inlines.extend(self.words.iter().map(|words| {
            words
                .tree
                .root_node_with_offset(words.range.start, words.start)
        }));
    }
}

fn fill_empty_rows(text: &str) -> Option<String> {
    let mut filled = None;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        if let Some(place) = place_in_empty_row(line) {
            filled.get_or_insert_with(|| text.as_bytes().to_vec())[start + place] = b'x';
        }
        start += line.len();
    }
    String::from_utf8(filled?).ok()
}

/// Where a letter can stand in this line, if it is a table row without a word. It can be in a quote.
fn place_in_empty_row(line: &str) -> Option<usize> {
    let line = line.trim_end();
    let (before, cells) = line.split_at(line.find('|')?);
    let is_empty = before.chars().all(|sign| matches!(sign, ' ' | '\t' | '>'))
        && cells.chars().all(|sign| matches!(sign, ' ' | '\t' | '|'));
    (is_empty && cells.len() > 1).then_some(before.len() + 1)
}

/// The one stretch of text in which two texts differ.
fn edit_between(old: &str, new: &str) -> InputEdit {
    let (old_bytes, new_bytes) = (old.as_bytes(), new.as_bytes());
    let same = |(one, other): &(&u8, &u8)| one == other;
    let mut start = old_bytes.iter().zip(new_bytes).take_while(same).count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let rest = old.len().min(new.len()) - start;
    let from_end = old_bytes.iter().rev().zip(new_bytes.iter().rev());
    let mut end = from_end.take(rest).take_while(same).count();
    while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
        end -= 1;
    }
    InputEdit {
        start_byte: start,
        old_end_byte: old.len() - end,
        new_end_byte: new.len() - end,
        start_position: point_at(old, start),
        old_end_position: point_at(old, old.len() - end),
        new_end_position: point_at(new, new.len() - end),
    }
}

fn point_at(text: &str, offset: usize) -> Point {
    let before = &text.as_bytes()[..offset];
    let row = before.iter().filter(|byte| **byte == b'\n').count();
    let line_start = before.iter().rposition(|byte| *byte == b'\n');
    Point::new(row, offset - line_start.map_or(0, |at| at + 1))
}

/// Reads all words of the note, except for those that were read before.
fn read_words(
    note: &Tree,
    text: &str,
    previous: Option<&ReadAgain>,
    parser: &mut Parser,
) -> Vec<Words> {
    let known = previous
        .iter()
        .flat_map(|previous| {
            let words = previous.words.iter();
            words.map(|words| (&previous.text[words.range.clone()], &words.tree))
        })
        .collect::<HashMap<_, _>>();
    let mut words = Vec::new();
    let mut stack = vec![note.root_node()];
    while let Some(node) = stack.pop() {
        if !matches!(node.kind(), "inline" | "pipe_table_cell") {
            crate::extraction::push_children(node, &mut stack);
            continue;
        }
        let Some(source) = text.get(node.byte_range()) else {
            continue;
        };
        let ranges = ranges_of_words(node);
        let tree = match known.get(source) {
            Some(tree) if tree.included_ranges() == ranges => Some((*tree).clone()),
            _ => parser
                .set_included_ranges(&ranges)
                .ok()
                .and_then(|()| parser.parse(source, None)),
        };
        words.extend(tree.map(|tree| Words {
            range: node.byte_range(),
            start: node.start_position(),
            tree,
        }));
    }
    words
}

/// Without the `>` of a quote at the start of each line, counted from the start of the node.
fn ranges_of_words(node: Node) -> Vec<tree_sitter::Range> {
    let from_start = |point: Point| {
        let start = node.start_position();
        if point.row == start.row {
            Point::new(0, point.column - start.column)
        } else {
            Point::new(point.row - start.row, point.column)
        }
    };
    let range = |start: (usize, Point), end: (usize, Point)| tree_sitter::Range {
        start_byte: start.0 - node.start_byte(),
        end_byte: end.0 - node.start_byte(),
        start_point: from_start(start.1),
        end_point: from_start(end.1),
    };
    let mut ranges = Vec::new();
    let mut start = (node.start_byte(), node.start_position());
    for child in node.named_children(&mut node.walk()) {
        ranges.push(range(start, (child.start_byte(), child.start_position())));
        start = (child.end_byte(), child.end_position());
    }
    ranges.push(range(start, (node.end_byte(), node.end_position())));
    ranges.retain(|range| range.start_byte < range.end_byte);
    ranges
}
