//! Paper: the exercise one is in as a sheet to print, with the working of the covered steps left
//! empty for the pen. Beside the sheet the steps are uncovered one at a time, and one that went
//! wrong is empty again on the next.

pub mod blank;
mod cover;
pub mod page;
mod print;
pub mod steps;
mod storage;
#[cfg(test)]
mod tests;

use editor::Editor;
use gpui::{App, Entity, InteractiveElement as _, actions};
use markdown_live_preview::reading::is_reading;
use workspace::Workspace;

pub use print::SheetsFolder;

actions!(
    paper,
    [
        /// Makes a PDF of the exercise to print, with the working of the covered steps as empty lines, or of all steps when none is covered.
        Print,
        /// Covers the working of the step that is being read, for a sheet that leaves it empty.
        CoverThisStep
    ]
);

/// Call it after `markdown_live_preview::init`.
pub fn init(cx: &mut App) {
    cx.observe_new(|editor: &mut Editor, window, cx| {
        if let Some(window) = window
            && editor.mode().is_full()
        {
            for subscription in cover::register(editor, window, cx) {
                subscription.detach();
            }
        }
    })
    .detach();
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        // Only while a note is read, so that the command list offers them where they do something.
        workspace.register_action_renderer(|div, workspace, _, cx| {
            if note_being_read(workspace, cx).is_none() {
                return div;
            }
            div.on_action(cx.listener(|workspace, _: &Print, window, cx| {
                if let Some(note) = note_being_read(workspace, cx) {
                    print::print(workspace, note, window, cx);
                }
            }))
            .on_action(cx.listener(|workspace, _: &CoverThisStep, window, cx| {
                if let Some(note) = note_being_read(workspace, cx) {
                    cover::close_what_reads_all(&note, window, cx);
                    note.update(cx, |note, cx| cover::cover_this_step(note, window, cx));
                }
            }))
        });
    })
    .detach();
}

fn note_being_read(workspace: &Workspace, cx: &App) -> Option<Entity<Editor>> {
    workspace.active_item_as::<Editor>(cx).filter(|note| {
        let note = note.read(cx);
        is_reading(note) && !suzuri_clock::is_under_way(note)
    })
}
