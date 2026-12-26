//! How wide the columns of a table are on a page being read: as wide as what is in them. The
//! count of characters that serves while writing makes them wider, and them all unlike.

use gpui::{App, SharedString, Window};
use parking_lot::Mutex;

use super::{
    measures::Measures,
    page::{Look, space_width},
};
use crate::{CellPiece, MathCache, MathEntry, TableColumnMetrics, cell_widths};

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
        let space = space_width(Look::Reading.text_size(cx), cx);
        for (row_index, row) in rows.enumerate() {
            for (index, pieces) in row.iter().enumerate() {
                let is_header = row_index == 0;
                let widths = cell_widths(pieces, Look::Reading, is_header, space, window, cx);
                if columns.len() == index {
                    columns.push(TableColumnMetrics::default());
                }
                if let Some(column) = columns.get_mut(index) {
                    column.take_in_widths(widths);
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
