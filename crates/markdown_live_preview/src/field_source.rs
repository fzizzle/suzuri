//! A field has its own cursor and undo history. Its letters must also reach the
//! note before the next key, which might close the tab without a focus change.

use crate::{
    ActivePropertyEdit, ActiveTableCell, LivePreviewAddon, PropertyEditTarget, cell_bars,
    fill_field, parse_table_at, resolve_property_value_span,
};
use editor::Editor;
use gpui::{App, Context, Entity, Window};
use multi_buffer::{
    Anchor, MultiBuffer, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use std::ops::Range;
use text::Point;

pub(super) fn can_write(editor: &Editor, cx: &App) -> bool {
    !editor.read_only(cx)
        && editor
            .addon::<LivePreviewAddon>()
            .is_some_and(|addon| addon.sheet.is_none())
        && !crate::note_is_covered(editor, cx)
}

pub(super) struct FieldSource {
    span: Range<Anchor>,
    pub(super) text: String,
    pub(super) original: String,
    transactions: Vec<text::TransactionId>,
}

impl FieldSource {
    pub(super) fn new(snapshot: &MultiBufferSnapshot, span: Range<MultiBufferOffset>) -> Self {
        let text: String = snapshot.text_for_range(span.clone()).collect();
        Self {
            span: snapshot.anchor_before(span.start)..snapshot.anchor_after(span.end),
            original: text.clone(),
            text,
            transactions: Vec::new(),
        }
    }

    /// The anchors follow edits elsewhere. Never overwrite another writer's
    /// change, even on Escape or when the field finally loses focus.
    pub(super) fn place(&self, snapshot: &MultiBufferSnapshot) -> Option<Range<MultiBufferOffset>> {
        if !self.span.start.is_valid(snapshot) || !self.span.end.is_valid(snapshot) {
            return None;
        }
        let span = self.span.start.to_offset(snapshot)..self.span.end.to_offset(snapshot);
        (span.end.0.checked_sub(span.start.0)? == self.text.len()
            && snapshot.text_for_range(span.clone()).collect::<String>() == self.text)
            .then_some(span)
    }

    pub(super) fn write(
        &mut self,
        buffer: &Entity<MultiBuffer>,
        span: Range<MultiBufferOffset>,
        replacement: String,
        cx: &mut Context<Editor>,
    ) -> Option<text::TransactionId> {
        if replacement == self.text {
            return None;
        }
        if replacement == self.original {
            self.restore(buffer, cx);
            return None;
        }
        buffer.update(cx, |buffer, cx| {
            // Keep one undo step per visit. Never group across another view's edit.
            let previous = buffer.last_transaction_id(cx);
            buffer.finalize_last_transaction(cx);
            buffer.edit([(span, replacement.clone())], None, cx);
            if buffer.last_transaction_id(cx) == previous {
                return None;
            }
            if let Some(last) = previous
                && self.transactions.last() == Some(&last)
            {
                buffer.group_until_transaction(last, cx);
            }
            buffer.finalize_last_transaction(cx);
            if let Some(last) = buffer.last_transaction_id(cx)
                && self.transactions.last() != Some(&last)
            {
                self.transactions.push(last);
            }
            self.text = replacement;
            self.transactions.last().copied()
        })
    }

    pub(super) fn restore(&mut self, buffer: &Entity<MultiBuffer>, cx: &mut Context<Editor>) {
        if self.transactions.is_empty() || self.place(&buffer.read(cx).snapshot(cx)).is_none() {
            return;
        }
        buffer.update(cx, |buffer, cx| {
            for transaction in self.transactions.drain(..).rev() {
                buffer.undo_transaction(transaction, cx);
            }
        });
        self.text.clone_from(&self.original);
    }
}

/// Saving may trim the space after the colon.
pub(super) fn new_key(line: &str) -> Option<&str> {
    let (key, value) = line.strip_suffix('\n')?.split_once(':')?;
    (!key.is_empty() && !key.contains('\n') && value.trim().is_empty()).then_some(key)
}

/// The note can change under a field, on reload or in another view. Take
/// the new words as the start of a visit, including for Escape and Undo.
pub(super) fn refresh(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let buffer = editor.buffer().clone();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let removed = if let Some(cell) = &mut addon.active_cell {
        if refresh_cell(cell, &buffer.read(cx).snapshot(cx), window, cx).is_some() {
            return;
        }
        addon.active_cell.take().map(|cell| cell.editor)
    } else if let Some(property) = &mut addon.active_property {
        if refresh_property(property, &buffer.read(cx).snapshot(cx), window, cx).is_some() {
            return;
        }
        addon.active_property.take().map(|property| property.editor)
    } else {
        return;
    };

    // The field's cursor has gone. A motion or a click must bring the
    // note's cursor back before it can take a key that changes the note.
    addon.cursor_left_behind = true;
    editor.forget_focused_descendant();
    if removed.is_some_and(|field| field.read(cx).is_focused(window)) {
        crate::refocus_main_editor(editor, window, cx);
    }
    cx.notify();
}

fn refresh_cell(
    cell: &mut ActiveTableCell,
    snapshot: &MultiBufferSnapshot,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<()> {
    // A change elsewhere can remove the table without touching these words.
    // Letters written through this field already have a known place.
    if cell.checked_at == snapshot.edit_count() {
        return Some(());
    }
    let start = cell.cell_range.start.to_offset(snapshot);
    let end = cell.cell_range.end.to_offset(snapshot);
    // Both edges must still belong to one cell. A removed row can
    // leave its anchors pointing at the next row.
    let (_, table) = parse_table_at(snapshot, start)?;
    cell.cell_range = table.cells_in_order().into_iter().find(|range| {
        *range != (Anchor::Min..Anchor::Min)
            && range.start.to_offset(snapshot) == start
            && range.end.to_offset(snapshot) == end
    })?;
    cell.checked_at = snapshot.edit_count();
    if cell.source.place(snapshot).is_some() {
        return Some(());
    }
    cell.source = FieldSource::new(snapshot, start..end);
    let raw = cell.source.text.trim();
    refill(&cell.editor, &raw.replace(r"\|", "|"), window, cx);
    cell.bars = cell_bars::OriginalBars::new(raw, cell.editor.read(cx), cx);
    cx.notify();
    Some(())
}

pub(super) fn has_key(snapshot: &MultiBufferSnapshot, start: MultiBufferOffset, key: &str) -> bool {
    let row = start.to_point(snapshot).row;
    let name: String = snapshot
        .text_for_range(Point::new(row, 0).to_offset(snapshot)..start)
        .collect();
    name.strip_suffix([':', '=']).map(str::trim) == Some(key)
}

fn refresh_property(
    property: &mut ActivePropertyEdit,
    snapshot: &MultiBufferSnapshot,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Option<()> {
    let range = &property.frontmatter_range;
    if !range.start.is_valid(snapshot) || !range.end.is_valid(snapshot) {
        return None;
    }
    let source = &property.source;
    if let Some(span) = source.place(snapshot) {
        return match &property.target {
            PropertyEditTarget::Value { key } => has_key(snapshot, span.start, key).then_some(()),
            PropertyEditTarget::NewKey => Some(()),
        };
    }
    let (span, words) = match &property.target {
        PropertyEditTarget::Value { key } => {
            let (span, raw) = resolve_property_value_span(snapshot, range, key)?;
            (
                MultiBufferOffset(span.start)..MultiBufferOffset(span.end),
                raw.trim().to_owned(),
            )
        }
        PropertyEditTarget::NewKey => {
            let end = Point::new(range.end.to_point(snapshot).row, 0).to_offset(snapshot);
            if source.text.is_empty() {
                // Nothing has been inserted yet. Stay just above the closing line.
                property.source = FieldSource::new(snapshot, end..end);
                return Some(());
            }
            let start = source.span.start.to_offset(snapshot);
            if start >= end {
                return None;
            }
            let line: String = snapshot.text_for_range(start..end).collect();
            (start..end, new_key(&line)?.to_owned())
        }
    };
    property.source = FieldSource::new(snapshot, span);
    refill(&property.editor, &words, window, cx);
    cx.notify();
    Some(())
}

fn refill(field: &Entity<Editor>, words: &str, window: &mut Window, cx: &mut Context<Editor>) {
    field.update(cx, |field, cx| {
        let snapshot = field.buffer().read(cx).snapshot(cx);
        let head = field.selections.newest_anchor().head().to_offset(&snapshot);
        let prefix: String = snapshot
            .text_for_range(MultiBufferOffset(0)..head)
            .collect();
        let at = if words.starts_with(&prefix) {
            head
        } else {
            MultiBufferOffset(words.len())
        };
        fill_field(field, words, window, cx);
        // Only the field's private history. The note keeps both writers' edits.
        field.buffer().update(cx, |buffer, cx| {
            while let Some(last) = buffer.last_transaction_id(cx) {
                buffer.forget_transaction(last, cx);
            }
        });
        field.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([at..at]);
        });
    });
}
