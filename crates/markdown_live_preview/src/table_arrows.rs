//! Arrow keys at the edge of a cell. Within a wrapped cell they stay with
//! its own editor. Beyond the grid they return to the text of the note.

use editor::{
    Editor,
    actions::{MoveLeft, MoveRight},
    display_map::ToDisplayPoint as _,
};
use gpui::{Action, App, Context, Subscription, WeakEntity, Window};
use multi_buffer::{Anchor, ToOffset as _, ToPoint as _};
use std::ops::Range;
use text::Point;
use zed_actions::editor::{MoveDown, MoveUp};

use crate::{
    LivePreviewAddon, beside,
    callout_block::refocus_main_editor,
    cells::{active_cell_editor, start_cell_edit},
    field_source,
    field_source::Exit,
    tables::parse_table_at,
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
            field_source::leave(editor, Exit::Move, cx)?;
            field_source::put_beside(editor, row, onward, Exit::Move, window, cx);
            refocus_main_editor(editor, window, cx);
            None
        });
        if let Ok(Some(cell)) = next {
            enter(&note, cell, onward, window, cx);
        }
    })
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
        field_source::leave(editor, Exit::Move, cx)?;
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
    crate::cells::add_and_edit(
        note,
        &table,
        crate::cells::TableStructuralChange::AddRow,
        window,
        cx,
    );

    // Undo goes back to where Tab was pressed.
    note.update(cx, |editor, _| {
        let active = editor
            .addon_mut::<LivePreviewAddon>()?
            .active_cell
            .as_mut()?;
        active.came_from = active.opened_after.map(|added| (added, previous));
        Some(())
    })
    .ok();
}
