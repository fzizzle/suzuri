//! Reading mode looks at the second file of a note, `note.study`, which names
//! the signs of its formulas and tells which row comes from the one above it.
//!
//! [`read`] turns the note and that file into plain data to draw from. It does
//! no work on any page and keeps nothing, so it can run on another thread.
//!
//! With such a file, Space held over a formula shows how the row above turns
//! into the row: see [`init`].

mod figure;
mod file;
mod look;
pub mod meanings;
mod moves;
mod names;
mod paint;
pub mod parts;
mod read;
#[cfg(test)]
mod tests;

use command_palette_hooks::CommandPaletteFilter;
use gpui::{App, actions};

pub use look::{
    elsewhere::{Elsewhere, look_elsewhere},
    hold_row, let_go_of_row, line_for_study, places_in,
    unknown::{BEFORE_YES, on_ask_row},
};
pub use read::outgoing;
pub use read::{
    Formula, KeptReason, Lean, Mark, Name, Place, Row, RowAt, SheetWords, Shown, Step, Study,
    entries_of, kept_on, one_line, read, rows_with, shortened, which_of,
};

actions!(
    study,
    [
        /// Held, shows how the row of a formula comes from the one above it.
        LookAtRow,
        /// Goes on to the next such row while the look is open.
        NextRow,
        /// Has the open look stay when the key is let go.
        KeepLook,
    ]
);

pub const UNDER_SHEET: &str = "The note says it further down, under the sheet.";

pub fn sheet_edge(editor: &gpui::Entity<editor::Editor>, cx: &mut App) -> Option<usize> {
    use multi_buffer::ToOffset as _;
    editor.update(cx, |editor, cx| {
        let point = markdown_live_preview::covered_from(editor, cx)?;
        Some(point.to_offset(&editor.buffer().read(cx).snapshot(cx)).0)
    })
}

/// Call it after live preview and the command list are set up.
pub fn init(cx: &mut App) {
    // They only mean something while a key is held over a note.
    CommandPaletteFilter::update_global(cx, |filter, _| filter.hide_namespace("study"));
    look::init(cx);
}

/// The clock owns the exam, including the time it is away from its page.
/// Other notes and windows must not offer a way to ask for its answers.
struct Exam(fn(&editor::Editor) -> bool);

impl gpui::Global for Exam {}

pub fn check_for_exam(check: fn(&editor::Editor) -> bool, cx: &mut App) {
    cx.set_global(Exam(check));
}

pub fn exam_in_progress(cx: &App) -> bool {
    cx.try_global::<Exam>().is_some_and(|exam| {
        markdown_live_preview::note_editors(cx)
            .into_iter()
            .any(|note| (exam.0)(note.read(cx)))
    })
}

/// Two windows can load the same file into separate buffers. They may
/// disagree about the text, so a sheet edge cannot be copied between them.
pub fn help_is_blocked(note: &gpui::Entity<editor::Editor>, cx: &App) -> bool {
    use markdown_live_preview::{
        is_note_partly_off_page, is_partly_off_page, note_editors, note_path, sheet_is_laid,
    };
    if exam_in_progress(cx) || is_note_partly_off_page(note, cx) {
        return true;
    }
    let editor = note.read(cx);
    let Some(own) = editor.buffer().read(cx).as_singleton() else {
        return false;
    };
    let path = |editor: &editor::Editor| {
        let buffer = editor.buffer().read(cx).as_singleton()?;
        let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
        Some(note_path(&path, editor.project(), cx))
    };
    note_editors(cx).into_iter().any(|other| {
        let other = other.read(cx);
        (sheet_is_laid(other) || is_partly_off_page(other))
            && other.buffer().read(cx).as_singleton().as_ref() != Some(&own)
            && path(editor).is_some_and(|own| path(other) == Some(own))
    })
}
