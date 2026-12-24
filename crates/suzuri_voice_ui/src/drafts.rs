//! The questions that were begun about each note and not sent.

use editor::Editor;
use gpui::{App, Entity, EntityId};

use crate::talking::path_of;

/// A note, also in another window, where it is another buffer, or after it was closed.
#[derive(Clone)]
pub(crate) struct NoteKey {
    buffer: EntityId,
    path: Option<String>,
}

impl NoteKey {
    pub(crate) fn of(note: &Entity<Editor>, cx: &App) -> Self {
        let text = note.read(cx).buffer();
        let buffer = text.read(cx).as_singleton();
        Self {
            buffer: buffer.map_or(text.entity_id(), |buffer| buffer.entity_id()),
            path: path_of(note, cx),
        }
    }

    pub(crate) fn is_same(&self, other: &Self) -> bool {
        self.buffer == other.buffer || self.path.is_some() && self.path == other.path
    }
}

#[derive(Default)]
pub(crate) struct Drafts(Vec<(NoteKey, String)>);

impl Drafts {
    pub(crate) fn of(&self, note: &NoteKey) -> &str {
        let draft = self.0.iter().find(|(own, _)| own.is_same(note));
        draft.map_or("", |(_, draft)| draft)
    }

    pub(crate) fn set(&mut self, note: NoteKey, draft: String) {
        self.0.retain(|(own, _)| !own.is_same(&note));
        if !draft.is_empty() {
            self.0.push((note, draft));
        }
    }
}
