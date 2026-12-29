//! The line: one line in the page that finds an exercise from its question, and grants a wish.
//!
//! `course` holds the notes and answers a question, `files` knows the names of all other files,
//! `reply` is what both say, `reader` reads the notes and follows them,
//! `wishes` is what the line can do beside finding, and `line` is what is seen of it.

mod alone;
mod course;
mod files;
mod glide;
mod help;
#[cfg(test)]
mod invented;
#[cfg(test)]
mod keys_tests;
mod line;
mod note;
mod page;
mod reach;
mod reader;
#[cfg(test)]
mod readers_tests;
mod reply;
mod row;
mod signs;
mod wishes;
mod words;

use std::path::Path;

use editor::Editor;
use gpui::{Action, App};
use markdown_live_preview::is_note_extension;
use schemars::JsonSchema;
use serde::Deserialize;
use workspace::Workspace;

pub use reach::{book_near_path, finds_formulas, is_book_file, names_a_book, study_places};

/// Opens the page where you are, to find a note or a place in your notes, or for a wish.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, Action)]
#[action(namespace = the_line)]
#[serde(deny_unknown_fields)]
pub struct Open {
    /// For the key that finds files elsewhere: in a folder of code, while no note is in front, the
    /// line leaves that key to the file finder.
    #[serde(default)]
    pub only_around_notes: bool,
}

/// Both are the same command. Only so is its key shown beside it in lists and menus.
impl PartialEq for Open {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Whether a folder of notes is open, or a note is in front.
fn is_around_notes(workspace: &Workspace, cx: &App) -> bool {
    let is_note = |editor: &Editor| {
        editor
            .buffer()
            .read(cx)
            .as_singleton()
            .is_some_and(|buffer| {
                let buffer = buffer.read(cx);
                // A page that is not saved yet has its language alone.
                let language = buffer.language();
                let ending = buffer
                    .file()
                    .and_then(|file| Path::new(file.file_name(cx)).extension()?.to_str());
                language.is_some_and(|language| language.name() == "Markdown")
                    || ending.is_some_and(is_note_extension)
            })
    };
    suzuri_notes::is_folder_of_notes(workspace.project().read(cx), cx)
        || workspace
            .active_item_as::<Editor>(cx)
            .is_some_and(|editor| is_note(editor.read(cx)))
}

pub fn init(cx: &mut App) {
    reach::init(cx);
    cx.observe_new(|pane: &mut workspace::Pane, _, _| {
        pane.set_render_empty(line::empty_message);
    })
    .detach();
    cx.observe_new(|workspace: &mut Workspace, _, cx| {
        reader::follow(workspace, cx);
        workspace.register_action(|workspace, open: &Open, window, cx| {
            if open.only_around_notes && !is_around_notes(workspace, cx) {
                // The next binding of the key has it: the file finder.
                cx.propagate();
                return;
            }
            line::open(workspace, window, cx);
        });
    })
    .detach();
}
