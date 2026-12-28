//! Cells of a table on their way through the clipboard. Other programs get them as lines with tabs,
//! as spreadsheets do. A table gets them as they were written, one to one.

use std::ops::Range;

use editor::Editor;
use gpui::{App, ClipboardEntry, ClipboardItem, Context, Window};
use multi_buffer::{Anchor, ToOffset as _};
use serde::{Deserialize, Serialize};

use crate::{
    LivePreviewAddon,
    callout_block::refocus_main_editor,
    cell_bars, cell_steps,
    cells::{TableCellSelection, TableStructuralChange, rewrite_table, same},
    field_source::Asks,
    keys::{self, KeysAt},
    tables::{TableCellPosition, TableStructure, bar_before_empty_cell, parse_table_at, table_in},
};

/// Goes along with the text on the clipboard, so that cells are not taken for words with tabs.
#[derive(Serialize, Deserialize)]
struct CopiedCells {
    /// The rows, each with the source of its cells.
    cells_of_a_table: Vec<Vec<String>>,
}

pub(crate) fn copy(rows: Vec<Vec<String>>, cx: &mut App) {
    let text = rows
        .iter()
        .map(|row| {
            let cells = row.iter().map(|cell| cell.replace(r"\|", "|"));
            cells.collect::<Vec<_>>().join("\t")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let copied = CopiedCells {
        cells_of_a_table: rows,
    };
    cx.write_to_clipboard(ClipboardItem::new_string_with_json_metadata(text, copied));
}

// At a text cursor only a rectangle of tabs and lines looks like a spreadsheet. Lines whose tabs
// all come first are indented words.
fn spreadsheet(text: &str) -> bool {
    let lines = text.lines().collect::<Vec<_>>();
    let tabs = lines.first().unwrap_or(&"").matches('\t').count();
    tabs > 0
        && lines.len() > 1
        && lines.iter().all(|line| line.matches('\t').count() == tabs)
        && lines
            .iter()
            .any(|line| line.trim_start_matches([' ', '\t']).contains('\t'))
}

/// A single cell is pasted as the words in it.
fn cells_on_clipboard(takes_text: bool, cx: &App) -> Option<Vec<Vec<String>>> {
    let item = cx.read_from_clipboard()?;
    let string = item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::String(string) => Some(string),
        _ => None,
    })?;
    let cells = match string.metadata_json::<CopiedCells>() {
        Some(copied) => copied.cells_of_a_table,
        None if takes_text || spreadsheet(string.text()) => string
            .text()
            .lines()
            .map(|line| {
                let cells = line.split('\t');
                cells
                    .map(|cell| cell_bars::escape_new(cell.trim()))
                    .collect()
            })
            .collect(),
        None => return None,
    };
    let is_one = cells.len() < 2 && cells.iter().all(|row| row.len() < 2);
    (!is_one).then_some(cells)
}

/// Cutting or clearing the rectangle changes its contents but leaves it
/// in place for the next key. A later edit from elsewhere still invalidates it.
pub(crate) fn keep_selection(editor: &mut Editor, cx: &mut Context<Editor>) {
    let edits = editor.buffer().read(cx).read(cx).edit_count();
    if let Some(selected) = keys::selected_cells(editor).cloned() {
        keys::set(
            editor,
            KeysAt::Cells(TableCellSelection { edits, ..selected }),
            cx,
        );
    }
}

/// Pastes cells over the selected ones, from the first of them on. Returns false when there is
/// nothing to paste as cells, or nowhere to.
pub(crate) fn paste_over_selected(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if keys::selected_unit(editor).is_some() {
        crate::field_source::say(editor, Some("Select cells to paste.".into()), false, cx);
        return true;
    }
    let selected = keys::selected_cells(editor).map(|cells| {
        let first = (*cells.grid_rows().start(), *cells.columns().start());
        (cells.table_range.clone(), first)
    });
    let Some((table, first)) = selected else {
        return false;
    };
    let Some(cells) = cells_on_clipboard(true, cx) else {
        return false;
    };
    // A refused rectangle must not fall through to a paste as plain text.
    write_cells(editor, &table, first, cells, window, cx);
    true
}

/// Only a bare cursor starts a paste across cells. Selected letters in the
/// field take text, even when it came from a table.
pub(crate) fn paste_at_open_cell(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some(cells) = cells_on_clipboard(false, cx) else {
        return false;
    };
    if let Some(field) = crate::cells::active_cell_editor(editor) {
        let field = field.read(cx);
        let snapshot = field.buffer().read(cx).snapshot(cx);
        if crate::blocks::selection_offset_ranges(field, &snapshot)
            .iter()
            .any(|range| !range.is_empty())
        {
            return false;
        }
    }
    let place = editor
        .addon::<LivePreviewAddon>()
        .and_then(LivePreviewAddon::open_cell)
        .and_then(|active| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            active.source.place(&snapshot)?;
            let start = active.cell_range.start.to_offset(&snapshot);
            let (table, structure) = parse_table_at(&snapshot, start)?;
            let table = snapshot.anchor_before(table.start)..snapshot.anchor_after(table.end);
            let place = structure.position_where(|cell| cell.start.to_offset(&snapshot) == start);
            Some((table, place?))
        });
    // Never fall through to pasting the whole rectangle as plain text in a stale field.
    if let Some((table, first)) = place {
        write_cells(editor, &table, first, cells, window, cx);
    }
    true
}

impl TableStructure {
    pub(crate) fn has_cell_at(&self, position: TableCellPosition) -> bool {
        self.cell_at(position)
            .is_some_and(|cell| *cell != (Anchor::Min..Anchor::Min))
    }

    pub(crate) fn position_where(
        &self,
        is_wanted: impl Fn(&Range<Anchor>) -> bool,
    ) -> Option<TableCellPosition> {
        let rows = std::iter::once(&self.header).chain(&self.rows);
        rows.enumerate().find_map(|(row, cells)| {
            let column = cells
                .iter()
                .position(|cell| *cell != (Anchor::Min..Anchor::Min) && is_wanted(cell))?;
            Some((row, column))
        })
    }
}

/// Writes over the cells of a table from `first` on, and selects what was written. The table grows
/// where it has no cells for them. All of it is one step to undo.
fn write_cells(
    editor: &mut Editor,
    table: &Range<Anchor>,
    first: TableCellPosition,
    cells: Vec<Vec<String>>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let columns = cells.iter().map(Vec::len).max().unwrap_or(0);
    let last = (
        first.0 + cells.len().saturating_sub(1),
        first.1 + columns.saturating_sub(1),
    );
    let places = cells
        .into_iter()
        .zip(first.0..)
        .flat_map(|(row, grid_row)| {
            let cells = row.into_iter().zip(first.1..);
            cells.map(move |(cell, column)| ((grid_row, column), cell))
        })
        .collect::<Vec<_>>();

    let mut nothing_new = false;
    let written = cell_steps::change_note(editor, Asks::Control, cx, |note| {
        let mut snapshot = note.snapshot();
        let Some((_, mut structure)) = table_in(&snapshot, table) else {
            return;
        };
        if places
            .iter()
            .any(|(place, _)| !structure.has_cell_at(*place))
        {
            let grow = TableStructuralChange::Grow {
                rows: last.0,
                columns: last.1 + 1,
            };
            rewrite_table(note, table, grow);
            snapshot = note.snapshot();
            let Some((_, grown)) = table_in(&snapshot, table) else {
                return;
            };
            structure = grown;
        }
        let edits = places
            .iter()
            .filter_map(|(place, cell)| {
                let range = structure.cell_at(*place)?;
                let range = range.start.to_offset(&snapshot)..range.end.to_offset(&snapshot);
                let bar = bar_before_empty_cell(&snapshot, range.start, cell);
                Some((range, format!("{bar} {cell} ")))
            })
            .filter(|edit| !same(&snapshot, edit))
            .collect::<Vec<_>>();
        nothing_new = edits.is_empty();
        note.replace(edits);
    });
    // With nothing new there is no step, and the cells are selected all the same.
    if written.is_err() && !nothing_new {
        return;
    }
    refocus_main_editor(editor, window, cx);
    let edits = editor.buffer().read(cx).read(cx).edit_count();
    keys::set(
        editor,
        KeysAt::Cells(TableCellSelection {
            edits,
            table_range: table.clone(),
            anchor: first,
            head: last,
        }),
        cx,
    );
    cx.notify();
}
