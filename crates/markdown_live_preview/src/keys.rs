//! Where the next key acts. An open field is separate: if its last write was
//! refused it can still be waiting while the reader types in the note.

use editor::Editor;
use gpui::{Context, Window};
use multi_buffer::{Anchor, ToPoint as _};
use std::ops::Range;

use crate::{
    LivePreviewAddon,
    cells::{TableCellSelection, TableUnitSelection},
    field_source::{self, Asks, Exit},
    tables::table_in,
};
use KeysAt::*;

#[derive(Default)]
pub(super) enum KeysAt {
    #[default]
    Note,
    Field,
    Cells(TableCellSelection),
    Unit(TableUnitSelection),
    Nowhere,
}

#[derive(Default)]
pub(super) struct Keys {
    at: KeysAt,
    cursor: Option<language::Selection<Anchor>>,
    // The end of a drawing and the line below it. A sheet can move the
    // cursor from one to the other before the first letter makes room.
    beside: Option<[Anchor; 2]>,
}

impl Keys {
    pub(super) fn in_note(&self) -> bool {
        matches!(self.at, Note)
    }
}

pub(super) fn at(editor: &Editor) -> &KeysAt {
    editor
        .addon::<LivePreviewAddon>()
        .map_or(&Note, |addon| &addon.keys.at)
}

pub(super) fn in_note(editor: &Editor) -> bool {
    matches!(at(editor), Note)
}

pub(super) fn set(editor: &mut Editor, to: KeysAt, cx: &mut Context<Editor>) {
    let cursor = editor.selections.newest_anchor().clone();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let keys = &mut addon.keys;
    keys.at = if matches!(to, Note) && addon.reading.on {
        Nowhere
    } else {
        to
    };
    if !keys.in_note()
        || keys
            .beside
            .is_some_and(|places| !places.contains(&cursor.head()))
    {
        keys.beside = None;
    }
    keys.cursor = Some(cursor);
    show_cursor(editor, cx);
}

// The open formula and the editor both draw according to this flag. The
// selection stays on the page even when its cursor cannot take a letter.
fn show_cursor(editor: &mut Editor, cx: &mut Context<Editor>) {
    editor.set_show_local_cursors(in_note(editor) && !crate::reading::is_reading(editor), cx);
}

pub(super) fn beside(editor: &mut Editor, places: Option<[Anchor; 2]>, cx: &mut Context<Editor>) {
    set(editor, Note, cx);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
        && addon.keys.in_note()
    {
        addon.keys.beside = places;
    }
}

pub(super) fn at_end(editor: &Editor) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.keys.beside)
        .is_some_and(|[end, _]| editor.selections.newest_anchor().head() == end)
}

// A selection report arrives after the step that moved the cursor. A field
// or a menu may already have taken the keys in that same step. Anchors also
// distinguish a new choice from text simply shifting under the cursor.
pub(super) fn selection_changed(editor: &mut Editor, cx: &mut Context<Editor>) {
    if !editor.has_pending_selection()
        && editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
            addon.keys.cursor.as_ref() == Some(editor.selections.newest_anchor())
        })
    {
        return;
    }
    set(editor, Note, cx);
}

pub(super) fn selected_cells(editor: &Editor) -> Option<&TableCellSelection> {
    match at(editor) {
        Cells(cells) => Some(cells),
        Note | Field | Unit(_) | Nowhere => None,
    }
}

pub(super) fn selected_unit(editor: &Editor) -> Option<&TableUnitSelection> {
    match at(editor) {
        Unit(unit) => Some(unit),
        Note | Field | Cells(_) | Nowhere => None,
    }
}

pub(super) fn table(editor: &Editor) -> Option<(&Range<Anchor>, usize)> {
    match at(editor) {
        Cells(cells) => Some((&cells.table_range, cells.edits)),
        Unit(unit) => Some((&unit.table_range, unit.edits)),
        Note | Field | Nowhere => None,
    }
}

/// Choose a place without scrolling. The first letter will bring it into view.
pub(super) fn beside_table(
    editor: &mut Editor,
    range: &Range<Anchor>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if field_source::refusal(editor, Asks::Control, cx).is_none() {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        if let Some((table, _)) = table_in(&snapshot, range) {
            field_source::put_beside(
                editor,
                table.end.to_point(&snapshot).row,
                true,
                Exit::Command,
                window,
                cx,
            );
            return;
        }
    }
    set(editor, Nowhere, cx);
}

pub(super) fn clear_selection(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let Some((range, _)) = table(editor) else {
        return false;
    };
    let range = range.clone();
    beside_table(editor, &range, window, cx);
    cx.notify();
    true
}
