//! How wide the columns of a table are on a page being read: as wide as what is in them. The
//! count of characters that serves while writing makes them wider, and them all unlike.

use gpui::{App, Pixels, SharedString, Window};
use parking_lot::Mutex;
use ui::prelude::*;

use super::{
    measures::Measures,
    page::{Look, space_width},
};
use crate::{CellPiece, MathCache, MathEntry, TableColumnMetrics, callout_title::text_widths};

/// The widths last measured. A table is drawn again with every frame it is seen in.
#[derive(Default)]
pub(crate) struct KnownColumns(Mutex<Option<(Setting, Vec<TableColumnMetrics>)>>);

/// What the widths depend on, besides the text of the table.
#[derive(PartialEq)]
struct Setting {
    measures: Measures,
    family: SharedString,
    /// How many of its formulas are typeset.
    formulas: usize,
}

impl KnownColumns {
    /// The widths of the columns of `rows` in points, of which the first is the header.
    pub(crate) fn get<'a>(
        &self,
        rows: impl Iterator<Item = &'a Vec<Vec<CellPiece>>> + Clone,
        window: &Window,
        cx: &App,
    ) -> Vec<TableColumnMetrics> {
        let setting = Setting {
            measures: Measures::new(cx),
            family: Look::Reading.font(cx).family,
            // A formula is as wide as its source until it is typeset.
            formulas: rows
                .clone()
                .flatten()
                .flatten()
                .filter(|piece| is_typeset(piece, cx))
                .count(),
        };
        let mut known = self.0.lock();
        if let Some((known_setting, columns)) = &*known
            && *known_setting == setting
        {
            return columns.clone();
        }
        let mut columns: Vec<TableColumnMetrics> = Vec::new();
        for (row_index, row) in rows.enumerate() {
            for (index, pieces) in row.iter().enumerate() {
                let (line, word) = cell_widths(pieces, row_index == 0, window, cx);
                let (line, word) = (f32::from(line), f32::from(word));
                match columns.get_mut(index) {
                    Some(column) => {
                        column.natural = column.natural.max(line);
                        column.length = column.length.max(line);
                        column.minimum = column.minimum.max(word);
                    }
                    None => columns.push(TableColumnMetrics {
                        natural: line,
                        minimum: word,
                        length: line,
                    }),
                }
            }
        }
        *known = Some((setting, columns.clone()));
        columns
    }
}

fn is_typeset(piece: &CellPiece, cx: &App) -> bool {
    let CellPiece::Math { key, .. } = piece else {
        return false;
    };
    cx.try_global::<MathCache>()
        .and_then(|cache| cache.entries.get(key))
        .is_some_and(|entry| matches!(entry, MathEntry::Ready { .. }))
}

/// The width of a cell's text on one line, and of its longest word or formula.
fn cell_widths(
    pieces: &[CellPiece],
    is_header: bool,
    window: &Window,
    cx: &App,
) -> (Pixels, Pixels) {
    let mut line = px(0.);
    let mut widest = px(0.);
    let mut word = px(0.);
    // What a line cannot break in, such as a formula and its bracket.
    let mut run = px(0.);
    let space = space_width(Look::Reading.text_size(cx), cx);
    for (index, piece) in pieces.iter().enumerate() {
        let source = match piece {
            // Each line counts by itself.
            CellPiece::Break => {
                widest = widest.max(line);
                line = px(0.);
                continue;
            }
            CellPiece::Text { markdown, .. } => markdown.read(cx).source().clone(),
            CellPiece::Math { key, .. } => format!("${}$", key.source).into(),
        };
        let (piece_line, piece_word) = text_widths(&source, is_header, window, cx);
        // The space behind it stays where the next piece has a line to itself.
        let space_after = match CellPiece::is_space_after(pieces, index) {
            true => space,
            false => px(0.),
        };
        line += piece_line + space_after;
        let before = index.checked_sub(1).and_then(|before| pieces.get(before));
        run = match before {
            Some(before) if piece.holds_to(before) => run + piece_word + space_after,
            _ => piece_word + space_after,
        };
        word = word.max(run);
    }
    (widest.max(line), word)
}
