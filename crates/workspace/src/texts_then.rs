//! SUZURI: A tab can still take input while a question or a write is pending.

use crate::ItemHandle;
use collections::HashMap;
use gpui::{App, EntityId};

/// The texts when we asked about them or began saving them. Two tabs
/// showing one buffer share one answer, even if the first tab has gone.
#[derive(Default)]
pub(crate) struct TextsThen(HashMap<EntityId, clock::Global>);

impl TextsThen {
    pub(crate) fn of<'a>(items: impl IntoIterator<Item = &'a dyn ItemHandle>, cx: &App) -> Self {
        let mut texts = Self::default();
        for item in items {
            texts.note(item, cx);
        }
        texts
    }

    pub(crate) fn note(&mut self, item: &dyn ItemHandle, cx: &App) {
        if let Some(buffer) = item.read_only_toggle_buffer(cx) {
            self.0.insert(buffer.entity_id(), buffer.read(cx).version());
        }
    }

    /// An unlisted text needs its own question. Search results and other
    /// views without a text of their own have nothing more to ask about.
    pub(crate) fn has(&self, item: &dyn ItemHandle, cx: &App) -> bool {
        item.read_only_toggle_buffer(cx).is_none_or(|buffer| {
            self.0.get(&buffer.entity_id()) == Some(&buffer.read(cx).version())
        })
    }
}
