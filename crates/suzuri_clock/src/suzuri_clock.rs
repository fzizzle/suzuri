//! Against the clock: a practice exam with the questions of a note.
//!
//! One question shows at a time, with its answer covered, and beside it a thread burns down that
//! has a knot for each of them. After it the answers come one after another. A question whose
//! answer was different from one's own is what the note opens at on another day.

mod exam;
mod paint;
mod prompt;
pub mod questions;
mod storage;
#[cfg(test)]
mod tests;
mod time;

use std::time::Duration;

use editor::Editor;
use gpui::{App, Context, Entity, Window, actions};
use markdown_live_preview::reading::is_reading;
use workspace::Workspace;

pub use exam::is_under_way;
pub use paint::{background, line_of_keys, window_y_below};
pub use time::SetClock;

actions!(
    clock,
    [
        /// Asks the questions of the note one after another, as in an exam, and lets a thread burn down beside them.
        AnExam
    ]
);

/// Call it after `markdown_live_preview::init`.
pub fn init(cx: &mut App) {
    cx.observe_new(|editor: &mut Editor, window, cx| {
        if let Some(window) = window
            && editor.mode().is_full()
        {
            for subscription in exam::register(editor, window, cx) {
                subscription.detach();
            }
        }
    })
    .detach();
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        // Only while a note is read, so that the command list offers it where it does something.
        workspace.register_action_renderer(|div, workspace, _, cx| {
            use gpui::{InteractiveElement as _, prelude::FluentBuilder as _};
            div.when(note_to_ask(workspace, cx).is_some(), |div| {
                div.on_action(cx.listener(|workspace, _: &AnExam, window, cx| {
                    ask_for_length(workspace, window, cx)
                }))
            })
        });
    })
    .detach();
}

fn note_to_ask(workspace: &Workspace, cx: &App) -> Option<Entity<Editor>> {
    workspace
        .active_item_as::<Editor>(cx)
        .filter(|note| is_reading(note.read(cx)) && !exam::is_under_way(note.read(cx)))
}

fn ask_for_length(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(note) = note_to_ask(workspace, cx) else {
        return;
    };
    let questions = questions::find(&note.read(cx).text(cx));
    if questions.is_empty() {
        note.update(cx, exam::say_there_are_no_questions);
        return;
    }
    let proposal = time::proposed_length(questions.len());
    workspace.toggle_modal(window, cx, |window, cx| {
        let asked = note.clone();
        let begin = move |minutes: u32, window: &mut Window, cx: &mut App| {
            let timing = exam::Timing {
                started_at: time::now(cx),
                length: Duration::from_secs(u64::from(minutes) * 60),
            };
            asked.update(cx, |note, cx| {
                // The note can have changed while the line was open.
                let questions = questions::find(&note.text(cx));
                if !questions.is_empty() {
                    exam::begin(note, questions, timing, 0, window, cx);
                }
            });
        };
        prompt::Prompt::new(note, proposal, begin, window, cx)
    });
}
