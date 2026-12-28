//! Undo and Redo in an open field. Once the words of the field itself are used up they go on with
//! the steps of the note. What such a step changes is always shown: the cell it is in opens, or
//! the cursor goes to its place in the text.

use editor::{
    Editor,
    actions::{Redo, Undo},
};
use gpui::{Action, App, Context, Subscription, WeakEntity, Window, px};
use multi_buffer::{
    Anchor, MultiBuffer, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use std::{cell::Cell, ops::Range};

use crate::{
    LivePreviewAddon, beside,
    blocks::apply_decorations,
    callout_block::refocus_main_editor,
    cells::table_cell_source,
    field_source::{self, Asks, Refusal, refusal},
    keys,
    markers::BlockRenderKind,
    page::page_in_sight,
    reading, table_arrows,
    tables::{TableCellPosition, TableStructure, parse_table_at},
};

pub(crate) fn register(
    note: &WeakEntity<Editor>,
    field: &mut Editor,
    cx: &Context<Editor>,
) -> [Subscription; 2] {
    [
        go_on_with::<Undo>(note, field, true, cx),
        go_on_with::<Redo>(note, field, false, cx),
    ]
}

fn go_on_with<A: Action>(
    note: &WeakEntity<Editor>,
    field: &mut Editor,
    is_back: bool,
    cx: &Context<Editor>,
) -> Subscription {
    let note = note.clone();
    let weak = cx.weak_entity();
    field.register_action::<A>(move |_, window, cx| {
        // Redo has no more to bring back in a field that was written in since, as in any text.
        let is_used_up = weak
            .read_with(cx, |field, cx| {
                let words = field.buffer().read(cx);
                !has_step(words, true, cx) && (is_back || !has_step(words, false, cx))
            })
            .unwrap_or(false);
        let shown = is_used_up
            .then(|| note.update(cx, |editor, cx| step(editor, is_back, window, cx)))
            .and_then(Result::ok)
            .flatten();
        match shown {
            Some(Shown::Cell(cell)) => {
                let place = cell.start;
                table_arrows::enter(&note, cell, false, window, cx);
                show(&note, place, window, cx);
            }
            Some(Shown::Text(Some(place))) => {
                show(&note, place, window, cx);
            }
            Some(Shown::Text(None)) => {}
            None => cx.propagate(),
        }
    })
}

fn has_step(buffer: &MultiBuffer, is_back: bool, cx: &App) -> bool {
    next_step(buffer, is_back, cx).is_some()
}

fn next_step(buffer: &MultiBuffer, is_back: bool, cx: &App) -> Option<text::TransactionId> {
    let buffer = buffer.as_singleton()?.read(cx);
    let entry = if is_back {
        buffer.peek_undo_stack()
    } else {
        buffer.peek_redo_stack()
    };
    entry.map(|step| step.transaction_id())
}

/// A second writer can even add to the last step before it is closed.
fn size(buffer: &MultiBuffer, step: text::TransactionId, cx: &App) -> Option<usize> {
    Some(
        buffer
            .as_singleton()?
            .read(cx)
            .get_transaction(step)?
            .edit_ids
            .len(),
    )
}

/// The buffer is shared. Only steps begun in this view belong to its cells.
pub(super) fn remember(editor: &mut Editor, step: Option<text::TransactionId>, cx: &App) {
    if let Some(step) = step
        && let Some(size) = size(editor.buffer().read(cx), step, cx)
        && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
    {
        addon.own_steps.insert(step, size);
    }
}

pub(super) struct Change<'a, 'cx> {
    buffer: &'a mut MultiBuffer,
    cx: &'a mut Context<'cx, MultiBuffer>,
    pub(super) group_with: Option<text::TransactionId>,
}

impl Change<'_, '_> {
    pub(super) fn snapshot(&self) -> MultiBufferSnapshot {
        self.buffer.snapshot(self.cx)
    }

    pub(super) fn replace<S: Into<std::sync::Arc<str>>>(
        &mut self,
        edits: impl IntoIterator<Item = (Range<MultiBufferOffset>, S)>,
    ) {
        self.buffer.edit(edits, None, self.cx);
    }
}

/// A menu or drag can outlive permission to write. Resolve the edit only
/// after the last letter in the open field has reached the note.
pub(super) fn change_note(
    editor: &mut Editor,
    asks: Asks,
    cx: &mut Context<Editor>,
    change: impl FnOnce(&mut Change),
) -> Result<text::TransactionId, Refusal> {
    if let Some(reason) = refusal(editor, asks, cx) {
        field_source::explain(editor, reason, cx);
        return Err(reason);
    }
    field_source::leave(editor, field_source::Exit::Move, cx).ok_or(Refusal::Changed)?;
    let step = editor.buffer().update(cx, |buffer, cx| {
        let previous = buffer.last_transaction_id(cx);
        buffer.finalize_last_transaction(cx);
        buffer.start_transaction(cx);
        let mut note = Change {
            buffer,
            cx,
            group_with: None,
        };
        change(&mut note);
        let group_with = note.group_with;
        buffer.end_transaction(cx)?;
        // Each movement in a resize belongs to the same drag, unless
        // another writer has taken a step in between.
        if let Some(first) = group_with
            && previous == Some(first)
        {
            buffer.group_until_transaction(first, cx);
        }
        buffer.finalize_last_transaction(cx);
        buffer.last_transaction_id(cx)
    });
    let step = step.ok_or(Refusal::Changed)?;
    crate::sheet::wrote_here(editor);
    remember(editor, Some(step), cx);
    Ok(step)
}

/// Where a step of the note is to be seen.
enum Shown {
    Cell(Range<Anchor>),
    /// The cursor is there, or else the place itself is given.
    Text(Option<Anchor>),
}

/// Takes one step in the note, and closes the field. `None` if there is none to take from here.
fn step(
    editor: &mut Editor,
    is_back: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<Shown> {
    if refusal(editor, Asks::Field, cx).is_some() {
        return None;
    }
    let buffer = editor.buffer().clone();
    let last = buffer.read(cx).last_transaction_id(cx);
    let addon = editor.addon_mut::<LivePreviewAddon>()?;
    let opened_after = addon.open.as_mut()?.source_mut().opened_after;
    let next = next_step(buffer.read(cx), is_back, cx)?;
    // What another view or program has written since the field was opened stays.
    if last != opened_after
        || addon.own_steps.get(&next).copied()? != size(buffer.read(cx), next, cx)?
    {
        return None;
    }
    let came_from = addon
        .open_cell()
        .and_then(|cell| cell.came_from.clone())
        .filter(|(added, _)| is_back && last == Some(*added));
    let field = field_source::leave(editor, field_source::Exit::Move, cx)?.at?;

    let before = buffer.read(cx).snapshot(cx);
    buffer.update(cx, |buffer, cx| {
        if is_back {
            buffer.undo(cx)
        } else {
            buffer.redo(cx)
        }
    });
    cx.notify();
    if let Some((_, cell)) = came_from {
        return Some(Shown::Cell(cell));
    }
    let after = buffer.read(cx).snapshot(cx);
    let field = field.to_offset(&before);
    let changed = changed_text(&before, &after).unwrap_or(field..field);
    if let Some(cell) = changed_cell(editor, &before, &after, changed.start, field) {
        unfold_at(editor, changed.start, cx);
        return Some(Shown::Cell(cell));
    }
    unfold_at(editor, changed.end, cx);
    // Inside the properties no cursor shows. A letter below them gets a line of its own.
    let below = editor
        .addon::<LivePreviewAddon>()
        .into_iter()
        .flat_map(|addon| &addon.applied_blocks)
        .filter(|block| beside::has_ends_of_its_own(&block.kind))
        .map(|block| block.range.start.to_offset(&after)..block.range.end.to_offset(&after))
        .find(|block| block.start <= changed.end && changed.end < block.end)
        .map(|block| block.end);
    let cursor = below.unwrap_or(changed.end);
    field_source::put_cursor(editor, cursor, window, cx);
    refocus_main_editor(editor, window, cx);
    let hidden = below.map(|_| after.anchor_before(changed.start));
    Some(Shown::Text(hidden))
}

/// The part of the text that is not as it was, from its first letter to its last.
fn changed_text(
    before: &MultiBufferSnapshot,
    after: &MultiBufferSnapshot,
) -> Option<Range<MultiBufferOffset>> {
    let (before, after) = (before.text(), after.text());
    if before == after {
        return None;
    }
    let same = |one: &mut dyn Iterator<Item = (char, char)>| {
        one.take_while(|(one, other)| one == other)
            .map(|(letter, _)| letter.len_utf8())
            .sum::<usize>()
    };
    let start = same(&mut before.chars().zip(after.chars()));
    let rest = (&before[start..], &after[start..]);
    let end = same(&mut rest.0.chars().rev().zip(rest.1.chars().rev()));
    Some(MultiBufferOffset(start)..MultiBufferOffset(after.len() - end))
}

/// The cell to open after a step that changed a drawn table at `at`. `cell` was open before it.
fn changed_cell(
    editor: &Editor,
    before: &MultiBufferSnapshot,
    after: &MultiBufferSnapshot,
    at: MultiBufferOffset,
    cell: MultiBufferOffset,
) -> Option<Range<Anchor>> {
    // Below a last row that is gone there is no table any more.
    let (table, now) = parse_table_at(after, at).or_else(|| {
        let (table, _) = parse_table_at(before, at)?;
        parse_table_at(after, table.start)
    })?;
    if at < table.start {
        return None;
    }
    let (_, was) = parse_table_at(before, table.start)?;
    let open = parse_table_at(before, cell)
        .filter(|(open, _)| open.start == table.start)
        .and_then(|_| was.position_where(|other| other.start.to_offset(before) == cell));
    let is_drawn = open.is_some()
        || editor
            .addon::<LivePreviewAddon>()?
            .applied_blocks
            .iter()
            .any(|block| {
                matches!(block.kind, BlockRenderKind::Table(_))
                    && block.range.start.to_offset(after) == table.start
            });
    if !is_drawn {
        return None;
    }
    let (row, column) = changed_position(
        &words(&was, before),
        &words(&now, after),
        open.unwrap_or_default(),
    );
    let position = (0..=column)
        .rev()
        .map(|column| (row, column))
        .find(|position| now.has_cell_at(*position))
        .or_else(|| now.position_where(|_| true))?;
    now.cell_at(position).cloned()
}

fn words(table: &TableStructure, snapshot: &MultiBufferSnapshot) -> Vec<Vec<String>> {
    std::iter::once(&table.header)
        .chain(&table.rows)
        .map(|cells| {
            cells
                .iter()
                .map(|cell| table_cell_source(cell, snapshot))
                .collect()
        })
        .collect()
}

/// A row or column that came has its first cell opened. Where one went the cursor stays in its
/// row or column, as near as it can.
fn changed_position(
    before: &[Vec<String>],
    after: &[Vec<String>],
    open: TableCellPosition,
) -> TableCellPosition {
    let last_row = after.len().saturating_sub(1);
    if before.len() != after.len() {
        let row = before
            .iter()
            .zip(after)
            .take_while(|(before, after)| before == after)
            .count()
            .min(last_row);
        let column = if after.len() < before.len() {
            open.1
        } else {
            0
        };
        return (row, column);
    }
    let columns = |table: &[Vec<String>]| table.first().map_or(0, Vec::len);
    let (columns_before, columns_after) = (columns(before), columns(after));
    if columns_before != columns_after {
        let is_same = |column: &usize| {
            before
                .iter()
                .zip(after)
                .all(|(before, after)| before.get(*column) == after.get(*column))
        };
        let column = (0..columns_before.min(columns_after))
            .take_while(is_same)
            .count()
            .min(columns_after.saturating_sub(1));
        let row = if columns_after < columns_before {
            open.0
        } else {
            0
        };
        return (row, column);
    }
    before
        .iter()
        .zip(after)
        .enumerate()
        .find_map(|(row, (before, after))| {
            let column = before
                .iter()
                .zip(after)
                .position(|(before, after)| before != after)?;
            Some((row, column))
        })
        .unwrap_or(open)
}

/// Opens the folded section that a place is in.
fn unfold_at(editor: &mut Editor, at: MultiBufferOffset, cx: &mut Context<Editor>) {
    let is_folded = editor
        .display_snapshot(cx)
        .folds_in_range(at..at)
        .next()
        .is_some();
    if is_folded {
        editor.unfold_ranges(&[at..at], true, false, cx);
        // Unfolding takes away the widgets in its way.
        apply_decorations(editor, cx);
    }
}

fn show(note: &WeakEntity<Editor>, place: Anchor, window: &Window, cx: &mut App) {
    note.update(cx, |note, cx| bring_into_sight(note, place, window, cx))
        .ok();
}

/// Scrolls as little as it takes to show the line or the row of a table that `place` is in. Where
/// a row is in its table is known only once it was drawn.
fn bring_into_sight(editor: &mut Editor, place: Anchor, window: &Window, cx: &mut Context<Editor>) {
    let seen_with = Cell::new(None);
    reading::arrive(editor, window, cx, move |note, window, cx| {
        // The next key can have moved the cursor already, and the page with it.
        let cursor = note.read(cx).selections.newest_anchor().head();
        let first = seen_with.get().unwrap_or(cursor);
        seen_with.set(Some(first));
        if first != cursor {
            return;
        }
        let page = page_in_sight(note, cx);
        note.update(cx, |editor, cx| {
            let line = reading::screen_y(editor, place, window, cx);
            if let Some((page, line)) = page.zip(line) {
                let air = reading::line_height(editor, window, cx);
                let above = line.start - air - page.top();
                let below = line.end + air - page.bottom();
                let distance = if above < px(0.) {
                    above
                } else {
                    below.max(px(0.)).min(above)
                };
                if distance.abs() > px(1.) {
                    reading::scroll_by(editor, distance, window, cx);
                }
            }
        });
    });
}

/// The change of a table does not move the cursor of the note. So a step back or on in the note
/// can be far from the cursor, where the editor scrolls to.
pub(crate) fn register_note(editor: &mut Editor, cx: &mut Context<Editor>) -> [Subscription; 2] {
    [
        show_step_on(editor, Editor::undo, cx),
        show_step_on(editor, Editor::redo, cx),
    ]
}

fn show_step_on<A: Action>(
    editor: &mut Editor,
    step: fn(&mut Editor, &A, &mut Window, &mut Context<Editor>),
    cx: &mut Context<Editor>,
) -> Subscription {
    let weak = cx.weak_entity();
    editor.register_action::<A>(move |action, window, cx| {
        let Ok((before, selected)) = weak.read_with(cx, |editor, cx| {
            (
                editor.buffer().read(cx).snapshot(cx),
                keys::table(editor).map(|(range, _)| range.clone()),
            )
        }) else {
            cx.propagate();
            return;
        };
        if let Some(range) = selected {
            // The next letter can arrive before Edited. Finish the step here so
            // that it already has a cursor, even when Undo restored none.
            weak.update(cx, |editor, cx| {
                if refusal(editor, Asks::Control, cx).is_some() {
                    return;
                }
                let cursor = editor.selections.newest_anchor().head();
                step(editor, action, window, cx);
                if editor.buffer().read(cx).read(cx).edit_count() == before.edit_count() {
                    return;
                }
                if editor.selections.newest_anchor().head() == cursor {
                    keys::beside_table(editor, &range, window, cx);
                } else {
                    keys::set(editor, keys::KeysAt::Note, cx);
                }
            })
            .ok();
        } else {
            cx.propagate();
        }
        let weak = weak.clone();
        window.defer(cx, move |window, cx| {
            let place = weak.update(cx, |editor, cx| place_to_show(editor, &before, cx));
            if let Ok(Some(place)) = place {
                show(&weak, place, window, cx);
            }
        });
    })
}

/// Where a step was, if the cursor is not there. The page does not go to the cursor then.
fn place_to_show(
    editor: &mut Editor,
    before: &MultiBufferSnapshot,
    cx: &mut Context<Editor>,
) -> Option<Anchor> {
    let after = editor.buffer().read(cx).snapshot(cx);
    let changed = changed_text(before, &after)?;
    let cursor = editor.selections.newest_anchor().head().to_point(&after);
    let rows = changed.start.to_point(&after).row..=changed.end.to_point(&after).row;
    if rows.contains(&cursor.row) {
        return None;
    }
    editor.scroll_manager.take_autoscroll_request();
    unfold_at(editor, changed.start, cx);
    Some(after.anchor_before(changed.start))
}
