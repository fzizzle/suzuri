//! The stand: one step of an exercise at a time in large type, to be read from
//! an arm's length while the work itself is done on paper.
//!
//! It lies over a note in reading view as a [`PageLayer`], and neither the note
//! nor its page changes under it. While it is open it has the keys, in a
//! context of its own; the bindings are in the default keymaps.
//!
//! [`PageLayer`]: markdown_live_preview::PageLayer

mod draw;
mod fit;
mod motion;
mod needs;
mod stand;
mod steps;
#[cfg(test)]
mod tests;

use std::any::TypeId;

use command_palette_hooks::CommandPaletteFilter;
use editor::Editor;
use gpui::{App, Context, Div, Entity, InteractiveElement as _, Window, actions};
use markdown_live_preview::{is_live_preview_enabled, is_partly_off_page, reading::is_reading};
use workspace::Workspace;

pub use stand::HOLD;

actions!(
    stand,
    [
        /// Shows an exercise one step at a time in large type, to be read from the paper on the desk.
        TheStand,
        /// Shows the clue, the result, and then the next step. Held, shows the question.
        GoOn,
        /// Goes back by one.
        GoBack,
        /// Covers the result again.
        CoverAgain,
        /// Gives the page back.
        Close,
    ]
);

/// Call it after live preview and the command list are set up.
pub fn init(cx: &mut App) {
    // The others are keys of the stand, and mean nothing away from it.
    CommandPaletteFilter::update_global(cx, |filter, _| {
        filter.hide_action_types(&[
            TypeId::of::<GoOn>(),
            TypeId::of::<GoBack>(),
            TypeId::of::<CoverAgain>(),
            TypeId::of::<Close>(),
        ]);
    });
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action_renderer(offer);
    })
    .detach();
}

/// The command is there while a note is in front that is being read, and shows all of itself:
/// the stand reads the whole note, also what is kept off the page, as the answers of an exam.
fn offer(div: Div, workspace: &Workspace, _: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let Some(note) = note_being_read(workspace, cx) else {
        return div;
    };
    div.on_action(cx.listener(move |workspace, _: &TheStand, window, cx| {
        stand::open(workspace, &note, window, cx);
    }))
}

fn note_being_read(workspace: &Workspace, cx: &App) -> Option<Entity<Editor>> {
    let note = workspace.active_item_as::<Editor>(cx)?;
    let editor = note.read(cx);
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let is_note = buffer.read(cx).language()?.name() == "Markdown";
    let is_whole = !is_partly_off_page(editor);
    (is_note && is_whole && is_live_preview_enabled(editor, cx) && is_reading(editor))
        .then_some(note)
}
