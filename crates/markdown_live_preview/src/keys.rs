//! Where the next key acts. An open field is separate: if its last write was
//! refused it can still be waiting while the reader types in the note.

use editor::{
    Editor,
    actions::{
        ApplyAllDiffHunks, ConfirmCodeAction, ConfirmRename, Format, Newline, OrganizeImports,
        Paste, Redo, Undo,
    },
};
use gpui::{Action, App, AppContext as _, Context, Subscription, WeakEntity, Window};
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

pub(super) fn refuses_command(
    editor: &Editor,
    command: &dyn Action,
    window: &Window,
    cx: &App,
) -> bool {
    let command = command.as_any();
    if command.is::<Undo>()
        || command.is::<Redo>()
        || command.is::<git::RestoreFile>()
        || command.is::<ApplyAllDiffHunks>()
        || command.is::<Format>()
        || command.is::<OrganizeImports>()
        || command.is::<ConfirmCodeAction>()
        || command.is::<ConfirmRename>()
    {
        return false;
    }
    // Only Paste and Enter make a paragraph at the end of a drawing.
    !in_note(editor)
        || editor.a_field_has_the_keys(window, cx)
        || at_end(editor) && !command.is::<Paste>() && !command.is::<Newline>()
}

/// Our listeners run before the built-in ones. A table gets first use of
/// its commands. Otherwise the ordinary cursor must be able to take them.
pub(super) fn own_command<A: Action>(
    editor: &mut Editor,
    cx: &mut Context<Editor>,
    on_table: fn(&WeakEntity<Editor>, &mut Window, &mut App) -> bool,
    at_cursor: impl Fn(&WeakEntity<Editor>, &A, &mut Window, &mut App) -> bool + 'static,
) -> Subscription {
    let weak = cx.weak_entity();
    editor.register_action(move |action: &A, window, cx| {
        let Some(note) = weak.upgrade() else {
            cx.propagate();
            return;
        };
        let editor = note.read(cx);
        if editor.read_only(cx) {
            // Cut can still copy a selection that belongs to the table.
            if std::any::TypeId::of::<A>() == std::any::TypeId::of::<editor::actions::Cut>()
                && crate::cells::copy_selected_in_table(&weak, cx)
            {
                return;
            }
            note.update(cx, |editor, cx| {
                field_source::explain_read_only(editor, window, cx)
            });
            cx.propagate();
            return;
        }
        if table(editor).is_some() && on_table(&weak, window, cx) {
            return;
        }
        if !note.read(cx).refuses_command(action, window, cx)
            && !at_cursor(&weak, action, window, cx)
        {
            cx.propagate();
        }
    })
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

// Even a single cursor can become a selection when another program replaces its line.
fn can_return(e: &mut Editor, edits: usize, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let note = e.buffer().read(cx).snapshot(cx);
    if note.edit_count() == edits {
        return true;
    }
    let end = note.max_point().row;
    field_source::put_beside(e, end, true, Exit::Command, window, cx);
    false
}

/// Escape reaches the cell editor before the pointer leaves the first cell,
/// and the note afterwards. Neither may leave a press for the next move.
pub(super) fn cancel_cell_press(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    let press = editor
        .addon_mut::<LivePreviewAddon>()
        .and_then(|a| a.cell_press.take());
    let Some((_, _, Some((cursor, edits)))) = press else {
        return false;
    };
    if !matches!(at(editor), Field | Cells(_))
        || editor.selections.newest_anchor().head() != cursor
        || field_source::refusal(editor, Asks::Control, cx).is_some()
    {
        return false;
    }
    if matches!(at(editor), Field) {
        field_source::leave(editor, Exit::Cancel, cx);
        crate::callout_block::refocus_main_editor(editor, window, cx);
    }
    if can_return(editor, edits, window, cx) {
        set(editor, Note, cx);
    }
    cx.notify();
    true
}

pub(super) fn clear_selection(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if cancel_cell_press(editor, window, cx) {
        return true;
    }
    let Some((range, _)) = table(editor) else {
        return false;
    };
    let range = range.clone();
    end_drag(editor, window, cx);
    beside_table(editor, &range, window, cx);
    cx.notify();
    true
}

// The block where the press began may no longer be on screen at release.
fn end_drag(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.cell_press = None;
        addon.handle_press = None;
        addon.drag_source = None;
        addon.drop_boundary = None;
        addon.image_resize = None;
        let press = addon.image_press.take();
        if addon.image_move.take().is_some() {
            editor.clear_row_highlights::<crate::pictures::ImageDropTarget>();
        }
        if let Some((before, _, edits)) = press
            && field_source::refusal(editor, Asks::Control, cx).is_none()
            && can_return(editor, edits, window, cx)
        {
            let effects = editor::SelectionEffects::no_scroll();
            editor.change_selections(effects, window, cx, |s| s.select_anchors(before.to_vec()));
        }
        cx.notify();
    }
}

/// A key can arrive before mouse up. GPUI stops testing hover on a keypress,
/// so Enter must use the same target as the drop while it is still known.
pub(super) fn drag<T: gpui::Render + 'static>(
    preview: T,
    editor: WeakEntity<Editor>,
    window: &Window,
    cx: &mut App,
    confirm: impl Fn(&mut App) + 'static,
) -> gpui::Entity<T> {
    let owner = window.window_handle();
    let keys = cx.intercept_keystrokes(move |event, window, cx| {
        let key = &event.keystroke;
        if window.window_handle() == owner
            && key.modifiers == Default::default()
            && matches!(key.key.as_str(), "escape" | "enter")
            && cx.stop_active_drag(window)
        {
            cx.stop_propagation();
            if key.key == "enter" {
                confirm(cx);
            }
        }
    });
    cx.new(|cx| {
        cx.on_release_in(window, move |_, window, cx| {
            drop(keys);
            editor.update(cx, |e, cx| end_drag(e, window, cx)).ok();
        })
        .detach();
        preview
    })
}
