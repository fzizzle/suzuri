//! Against the clock: a practice exam with the questions of a note.
//!
//! One question shows at a time, with its answer covered, and beside it a thread burns down that
//! has a knot for each of them. After it the answers come one after another. A question whose
//! answer was different from one's own is what the note opens at on another day.

mod exam;
mod paint;
mod prompt;
pub mod questions;
mod sentences;
mod storage;
#[cfg(test)]
mod tests;
mod time;

use std::time::Duration;

use editor::Editor;
use gpui::{App, Context, Entity, Focusable as _, Window, actions};
use markdown_live_preview::{LayerOwner, dismiss_page_layer, reading::is_reading};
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
    // The stand would show the answers.
    suzuri_stand::keep_away_while(
        |note| {
            exam::is_under_way(note)
                || note
                    .addon::<exam::Exams>()
                    .is_some_and(|exams| exams.asking_for_length)
        },
        cx,
    );
    suzuri_study::check_for_exam(exam::is_under_way, cx);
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
    cx.observe_new(|workspace: &mut Workspace, window, cx| {
        if let Some(window) = window {
            // A saved exam may also start in another window. A chat that is
            // still loading may appear after the exam has begun.
            cx.observe_global_in::<exam::ExamChanged>(window, close_chat_during_exam)
                .detach();
            for dock in workspace.all_docks() {
                cx.observe_in(dock, window, |workspace, _, window, cx| {
                    close_chat_during_exam(workspace, window, cx);
                })
                .detach();
            }
        }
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

fn close_chat_during_exam(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    for dock in workspace.all_docks() {
        let Some(panel) = dock.read(cx).visible_panel() else {
            continue;
        };
        if panel.persistent_name() != "AgentPanel" || !suzuri_study::exam_in_progress(cx) {
            continue;
        }
        let was_focused = panel.panel_focus_handle(cx).contains_focused(window, cx);
        dock.update(cx, |dock, cx| dock.set_open(false, window, cx));
        if was_focused {
            window.focus(&workspace.active_pane().focus_handle(cx), cx);
        }
    }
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
    markdown_live_preview::prepare_for_study(&note, window, cx);
    let proposal = time::proposed_length(questions.len());
    workspace.toggle_modal(window, cx, |window, cx| {
        let asked = note.clone();
        let begin = move |minutes: u32, window: &mut Window, cx: &mut App| {
            let timing = exam::Timing {
                started_at: time::now(cx),
                length: Duration::from_secs(u64::from(minutes) * 60),
            };
            // The note can have changed while the line was open.
            let questions = questions::find(&asked.read(cx).text(cx));
            if questions.is_empty() {
                return;
            }
            // A cancelled proposal leaves the stand at the same step.
            if dismiss_page_layer(&asked, LayerOwner::Stand, window, cx) {
                window.focus(&asked.focus_handle(cx), cx);
            }
            asked.update(cx, |note, cx| {
                exam::begin(note, questions, timing, window, cx);
            });
        };
        prompt::Prompt::new(note, proposal, begin, window, cx)
    });
}
