//! The line: one line in the page that finds an exercise from its question, and grants a wish.
//!
//! `course` holds the notes and answers a question, `files` knows the names of all other files,
//! `reply` is what both say, `reader` reads the notes and follows them,
//! `wishes` is what the line can do beside finding, and `line` is what is seen of it.

mod course;
mod files;
mod glide;
#[cfg(test)]
mod invented;
mod line;
mod note;
mod page;
mod reach;
mod reader;
mod reply;
mod row;
mod signs;
mod wishes;
mod words;

use gpui::{App, actions};
use workspace::Workspace;

actions!(
    the_line,
    [
        /// Opens the page at the place where you are, for a question to your notes or a wish.
        Open
    ]
);

pub fn init(cx: &mut App) {
    reach::init(cx);
    cx.observe_new(|workspace: &mut Workspace, _, cx| {
        reader::follow(workspace, cx);
        workspace
            .register_action(|workspace, _: &Open, window, cx| line::open(workspace, window, cx));
    })
    .detach();
}
