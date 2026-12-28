//! SUZURI: A tab can still take input while a question or a write is pending.

use std::path::PathBuf;

use crate::ItemHandle;
use collections::HashMap;
use gpui::{App, EntityId};
use language::Rope;

struct State {
    /// Losing the file after “Don’t Save” puts the saved words at risk as well.
    is_deleted: bool,
    /// Another window can have a copy of its own of the same file.
    file: Option<PathBuf>,
    words: Rope,
}

fn state(item: &dyn ItemHandle, cx: &App) -> Option<(EntityId, State)> {
    let buffer = item.read_only_toggle_buffer(cx)?;
    let text = buffer.read(cx);
    let file = text.file().and_then(|file| file.as_local());
    let state = State {
        is_deleted: item.has_deleted_file(cx),
        file: file.map(|file| file.abs_path(cx)),
        words: text.as_rope().clone(),
    };
    Some((buffer.entity_id(), state))
}

/// The texts when we asked about them or began saving them. Two tabs
/// showing one buffer, or the same words of one file, share one answer,
/// even if the first tab has gone.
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

    /// False when another view has already supplied this same text.
    pub(crate) fn note(&mut self, item: &dyn ItemHandle, cx: &App) -> bool {
        if let Some((id, state)) = state(item, cx) {
            if self.knows(id, &state) {
                return false;
            }
            self.0.insert(id, state);
        }
        true
    }

    /// An unlisted text needs its own question. Search results and other
    /// views without a text of their own have nothing more to ask about.
    pub(crate) fn has(&self, item: &dyn ItemHandle, cx: &App) -> bool {
        state(item, cx).is_none_or(|(id, state)| self.knows(id, &state))
    }

    fn knows(&self, id: EntityId, now: &State) -> bool {
        self.0.iter().any(|(known, then)| {
            let is_file = now.file.is_some() && now.file == then.file;
            (*known == id || is_file)
                && now.is_deleted == then.is_deleted
                && now.words.to_string() == then.words.to_string()
        })
    }
}
