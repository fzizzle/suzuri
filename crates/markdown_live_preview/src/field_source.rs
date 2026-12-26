//! A field has its own cursor and undo history. Its letters must also reach the
//! note before the next key, which might close the tab without a focus change.

use crate::LivePreviewAddon;
use editor::Editor;
use gpui::{App, Context, Entity};
use multi_buffer::{Anchor, MultiBuffer, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use std::ops::Range;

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
