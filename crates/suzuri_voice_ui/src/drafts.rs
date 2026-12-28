//! The questions that were begun about each note and not sent.

use gpui::App;
use markdown_live_preview::NoteKey;

#[derive(Default)]
pub(crate) struct Drafts(Vec<(NoteKey, String)>);

impl Drafts {
    pub(crate) fn of(&self, note: &NoteKey, cx: &App) -> &str {
        let draft = self.0.iter().find(|(own, _)| own.is_same(note, cx));
        draft.map_or("", |(_, draft)| draft)
    }

    pub(crate) fn set(&mut self, note: NoteKey, draft: String, cx: &App) {
        self.0.retain(|(own, _)| !own.is_same(&note, cx));
        if !draft.is_empty() {
            self.0.push((note, draft));
        }
    }
}
