//! SUZURI: A tab can still take input while a question or a write is pending.

use crate::ItemHandle;
use collections::HashMap;
use gpui::{App, EntityId};

/// Losing the file after “Don’t Save” puts the saved words at risk as well.
#[derive(PartialEq)]
struct State {
    version: clock::Global,
    deleted: bool,
}

fn state(item: &dyn ItemHandle, cx: &App) -> Option<(EntityId, State)> {
    let buffer = item.read_only_toggle_buffer(cx)?;
    let state = State {
        version: buffer.read(cx).version(),
        deleted: item.has_deleted_file(cx),
    };
    Some((buffer.entity_id(), state))
}

/// The texts when we asked about them or began saving them. Two tabs
/// showing one buffer share one answer, even if the first tab has gone.
#[derive(Default)]
pub(crate) struct TextsThen(HashMap<EntityId, State>);

impl TextsThen {
    pub(crate) fn of<'a>(items: impl IntoIterator<Item = &'a dyn ItemHandle>, cx: &App) -> Self {
        let mut texts = Self::default();
        for item in items {
            texts.note(item, cx);
        }
        texts
    }

    pub(crate) fn note(&mut self, item: &dyn ItemHandle, cx: &App) {
        if let Some((id, state)) = state(item, cx) {
            self.0.insert(id, state);
        }
    }

    /// An unlisted text needs its own question. Search results and other
    /// views without a text of their own have nothing more to ask about.
    pub(crate) fn has(&self, item: &dyn ItemHandle, cx: &App) -> bool {
        state(item, cx).is_none_or(|(id, state)| self.0.get(&id) == Some(&state))
    }
}
