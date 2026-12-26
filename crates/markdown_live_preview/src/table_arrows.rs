//! Arrow keys at the edge of a cell. Within a wrapped cell they stay with
//! its own editor. Beyond the grid they return to the text of the note.

use editor::{
    Editor,
    actions::{MoveLeft, MoveRight},
    display_map::ToDisplayPoint as _,
};
use gpui::{Action, App, Context, Subscription, WeakEntity, Window};
use multi_buffer::{Anchor, MultiBufferRow, ToOffset as _, ToPoint as _};
use std::ops::Range;
use text::Point;
use zed_actions::editor::{MoveDown, MoveUp};

use crate::{
    LivePreviewAddon, active_cell_editor, beside, commit_active_cell, parse_table_at,
    refocus_main_editor, start_cell_edit,
};

pub(crate) fn enter(
    note: &WeakEntity<Editor>,
    cell: Range<Anchor>,
    onward: bool,
    window: &mut Window,
    cx: &mut App,
) {
    start_cell_edit(note.clone(), cell, None, window, cx);
    if let Ok(Some(field)) = note.read_with(cx, |editor, _| active_cell_editor(editor)) {
        beside::put_cursor_at_end(&field, !onward, window, cx);
    }
}

pub(crate) fn register(
    note: &WeakEntity<Editor>,
    field: &mut Editor,
    cx: &Context<Editor>,
) -> [Subscription; 4] {
    [
        on::<MoveLeft>(note, field, false, false, cx),
        on::<MoveRight>(note, field, true, false, cx),
        on::<MoveUp>(note, field, false, true, cx),
        on::<MoveDown>(note, field, true, true, cx),
    ]
}

fn on<A: Action>(
    note: &WeakEntity<Editor>,
    field: &mut Editor,
    onward: bool,
    vertical: bool,
    cx: &Context<Editor>,
) -> Subscription {
    let note = note.clone();
    let weak = cx.weak_entity();
    field.register_action::<A>(move |_, window, cx| {
        let at_edge = weak
            .update(cx, |field, cx| {
                if field.selections.count() != 1 {
                    return false;
                }
                let map = field.display_snapshot(cx);
                let selection = field.selections.newest_anchor();
                let at = selection.head().to_point(map.buffer_snapshot());
                if selection.tail().to_point(map.buffer_snapshot()) != at {
                    return false;
                }
                if vertical {
                    let row = at.to_display_point(&map).row();
                    if onward {
                        row == map.max_point().row()
                    } else {
                        row.0 == 0
                    }
                } else {
                    at == if onward {
                        map.buffer_snapshot().max_point()
                    } else {
                        Point::zero()
                    }
                }
            })
            .unwrap_or(false);
        if !at_edge {
            cx.propagate();
            return;
        }
        let next = note.update(cx, |editor, cx| {
            let active = editor.addon::<LivePreviewAddon>()?.active_cell.as_ref()?;
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let start = active.cell_range.start.to_offset(&snapshot);
            let (table, structure) = parse_table_at(&snapshot, start)?;
            let cells = structure.cells_in_order();
            let index = cells.iter().position(|cell| {
                *cell != (Anchor::Min..Anchor::Min) && cell.start.to_offset(&snapshot) == start
            })?;
            let stride = if vertical { structure.header.len() } else { 1 };
            let mut index = index;
            while let Some(other) = if onward {
                index.checked_add(stride)
            } else {
                index.checked_sub(stride)
            } && let Some(cell) = cells.get(other)
            {
                if *cell != (Anchor::Min..Anchor::Min) {
                    return Some(cell.clone());
                }
                index = other;
            }
            let row = if onward { table.end } else { table.start }
                .to_point(&snapshot)
                .row;
            leave(editor, row, onward, false, window, cx);
            None
        });
        if let Ok(Some(cell)) = next {
            enter(&note, cell, onward, window, cx);
        }
    })
}

/// Enter and Escape return to the same place as an arrow leaving the last row.
pub(crate) fn finish(
    editor: &mut Editor,
    cancel: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let Some(active) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.active_cell.as_ref())
    else {
        return;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let at = active.cell_range.start.to_offset(&snapshot);
    let row = parse_table_at(&snapshot, at)
        .map_or(at, |(table, _)| table.end)
        .to_point(&snapshot)
        .row;
    leave(editor, row, true, cancel, window, cx);
}

fn leave(
    editor: &mut Editor,
    row: u32,
    onward: bool,
    cancel: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if cancel {
        if let Some(mut active) = editor
            .addon_mut::<LivePreviewAddon>()
            .and_then(|addon| addon.active_cell.take())
            && crate::field_source::can_write(editor, cx)
        {
            active.source.restore(editor.buffer(), cx);
        }
        cx.notify();
    } else {
        commit_active_cell(editor, cx);
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let place = if onward {
        Point::new(row + 1, 0).min(snapshot.max_point())
    } else if row == 0 {
        Point::zero()
    } else {
        Point::new(row - 1, snapshot.line_len(MultiBufferRow(row - 1)))
    };
    editor.change_selections(Default::default(), window, cx, |selections| {
        selections.select_ranges([place..place]);
    });
    crate::return_keys_to_cursor(editor);
    refocus_main_editor(editor, window, cx);
}

/// Tab after the last cell. Keep the edit to that cell separate from the new row.
pub(crate) fn append_row(note: &WeakEntity<Editor>, window: &mut Window, cx: &mut App) {
    let Ok(Some((table, previous))) = note.update(cx, |editor, cx| {
        if !crate::field_source::can_write(editor, cx) {
            return None;
        }
        let previous = editor
            .addon::<LivePreviewAddon>()?
            .active_cell
            .as_ref()?
            .cell_range
            .clone();
        commit_active_cell(editor, cx);
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let (table, _) = parse_table_at(&snapshot, previous.start.to_offset(&snapshot))?;
        editor
            .buffer()
            .update(cx, |buffer, cx| buffer.finalize_last_transaction(cx));
        Some((
            snapshot.anchor_before(table.start)..snapshot.anchor_after(table.end),
            previous,
        ))
    }) else {
        return;
    };
    crate::add_and_edit(
        note,
        &table,
        crate::TableStructuralChange::AddRow,
        window,
        cx,
    );

    // Only the untouched first field of this row may undo the addition.
    // A later edit in another view must never be taken back here.
    let weak = note.clone();
    note.update(cx, |editor, cx| {
        let added = editor.buffer().update(cx, |buffer, cx| {
            buffer.finalize_last_transaction(cx);
            buffer.last_transaction_id(cx)
        })?;
        let active = editor
            .addon_mut::<LivePreviewAddon>()?
            .active_cell
            .as_mut()?;
        let undo = active.editor.update(cx, |field, cx| {
            let empty = field.buffer().read(cx).last_transaction_id(cx);
            field.register_action::<editor::actions::Undo>(move |_, window, cx| {
                let undone = weak.update(cx, |editor, cx| {
                    let field = active_cell_editor(editor)?;
                    if !crate::field_source::can_write(editor, cx)
                        || field.read(cx).buffer().read(cx).last_transaction_id(cx) != empty
                        || editor.buffer().read(cx).last_transaction_id(cx) != Some(added)
                    {
                        return None;
                    }
                    editor.addon_mut::<LivePreviewAddon>()?.active_cell = None;
                    editor.buffer().update(cx, |buffer, cx| buffer.undo(cx))
                });
                if let Ok(Some(_)) = undone {
                    enter(&weak, previous.clone(), false, window, cx);
                } else {
                    cx.propagate();
                }
            })
        });
        active._subscriptions.push(undo);
        Some(())
    })
    .ok();
}
