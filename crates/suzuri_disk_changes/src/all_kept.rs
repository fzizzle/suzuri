//! The versions of a note that are kept, the newest first. Choosing one opens it beside the note.

use crate::Keeper;
use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Task, WeakEntity, Window,
};
use picker::{Picker, PickerDelegate};
use std::sync::Arc;
use suzuri_kept::{Kept, Why};
use ui::{ListItem, ListItemSpacing, prelude::*};
use workspace::ModalView;

pub(crate) struct AllKept {
    picker: Entity<Picker<Versions>>,
}

impl AllKept {
    pub(crate) fn new(
        keeper: WeakEntity<Keeper>,
        versions: Vec<Kept>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let versions = Versions {
            keeper,
            modal: cx.weak_entity(),
            shown: versions.clone(),
            all: versions,
            selected: 0,
        };
        Self {
            picker: cx.new(|cx| Picker::uniform_list(versions, window, cx)),
        }
    }
}

impl Render for AllKept {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().w(rems(34.)).child(self.picker.clone())
    }
}

impl Focusable for AllKept {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl EventEmitter<DismissEvent> for AllKept {}
impl ModalView for AllKept {}

struct Versions {
    keeper: WeakEntity<Keeper>,
    modal: WeakEntity<AllKept>,
    all: Vec<Kept>,
    shown: Vec<Kept>,
    selected: usize,
}

/// The day and the time, and why it was kept.
fn words(kept: &Kept) -> (String, String) {
    let when = match kept.when() {
        Some(when) => when.format("%A %-d %B %Y, %H:%M:%S").to_string(),
        // Somebody gave the file another name.
        None => {
            let name = kept.path.file_stem().unwrap_or_default();
            name.to_string_lossy().into_owned()
        }
    };
    let whose = if kept.is_left {
        "possibly an earlier note, "
    } else {
        ""
    };
    let why = kept.why().map_or("", Why::words);
    (when, format!("{whose}{why}"))
}

impl PickerDelegate for Versions {
    type ListItem = ListItem;

    fn name() -> &'static str {
        "kept versions"
    }

    fn placeholder_text(&self, _: &mut Window, _: &mut App) -> Arc<str> {
        "Kept versions of this note…".into()
    }

    fn match_count(&self) -> usize {
        self.shown.len()
    }

    fn selected_index(&self) -> usize {
        self.selected
    }

    fn set_selected_index(&mut self, index: usize, _: &mut Window, _: &mut Context<Picker<Self>>) {
        self.selected = index;
    }

    fn update_matches(
        &mut self,
        query: String,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Task<()> {
        let query = query.to_lowercase();
        let has_words = |kept: &&Kept| {
            let (when, why) = words(kept);
            let line = format!("{when} {why}").to_lowercase();
            query.split_whitespace().all(|word| line.contains(word))
        };
        self.shown = self.all.iter().filter(has_words).cloned().collect();
        self.selected = 0;
        Task::ready(())
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if let Some(kept) = self.shown.get(self.selected).cloned() {
            self.keeper
                .update(cx, |keeper, cx| keeper.open_kept(kept, window, cx))
                // The window is being closed.
                .ok();
        }
        self.dismissed(window, cx);
    }

    fn dismissed(&mut self, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.modal
            .update(cx, |_, cx| cx.emit(DismissEvent))
            // It is gone already.
            .ok();
    }

    fn render_match(
        &self,
        index: usize,
        selected: bool,
        _: &mut Window,
        _: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let (when, why) = words(self.shown.get(index)?);
        Some(
            ListItem::new(index)
                .inset(true)
                .spacing(ListItemSpacing::Sparse)
                .toggle_state(selected)
                .child(Label::new(when))
                .end_slot(Label::new(why).size(LabelSize::Small).color(Color::Muted)),
        )
    }
}
