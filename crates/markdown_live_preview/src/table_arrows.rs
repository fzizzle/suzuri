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
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.active_cell = None;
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
    refocus_main_editor(editor, window, cx);
}
