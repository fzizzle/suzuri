//! The stand: one step of an exercise at a time in large type, to be read from
//! an arm's length while the work itself is done on paper.
//!
//! It lies over a note in reading view as a [`PageLayer`], and neither the note
//! nor its page changes under it. While it is open it has the keys, in a
//! context of its own; the bindings are in the default keymaps.
//!
//! [`PageLayer`]: markdown_live_preview::PageLayer

mod before;
mod book;
mod draw;
mod fit;
mod motion;
mod needs;
mod results;
mod stand;
mod statements;
mod steps;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod fault {
    use std::cell::Cell;

    thread_local! {
        static ACTIVE: Cell<u32> = const { Cell::new(0) };
    }

    pub(crate) fn is(id: u32) -> bool {
        ACTIVE.with(|active| active.get() == id)
    }

    pub(crate) fn with<R>(id: u32, f: impl FnOnce() -> R) -> R {
        ACTIVE.with(|active| {
            let prev = active.replace(id);
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
            active.set(prev);
            match out {
                Ok(val) => val,
                Err(err) => std::panic::resume_unwind(err),
            }
        })
    }
}

#[cfg(not(test))]
pub(crate) mod fault {
    pub(crate) fn is(_: u32) -> bool {
        false
    }
}

use std::any::TypeId;

use command_palette_hooks::CommandPaletteFilter;
use editor::Editor;
use gpui::{App, Context, Div, Entity, Global, InteractiveElement as _, Window, actions};
use markdown_live_preview::{is_live_preview_enabled, is_note_partly_off_page};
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

struct KeptAway(fn(&Editor) -> bool);

impl Global for KeptAway {}

/// Has the stand stay away from a note that somebody has for themselves, also while nothing of
/// theirs shows on it, as of an exam while the note is written.
pub fn keep_away_while(is_taken: fn(&Editor) -> bool, cx: &mut App) {
    cx.set_global(KeptAway(is_taken));
}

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

/// The command is there while a note is in front that shows all of itself: the stand reads the
/// whole note, also what is kept off the page, as the answers of an exam. A note that is being
/// written is turned to reading view for it, but not one that is kept away from: an exam leaves
/// the page while the note is written, and comes back with it.
fn offer(div: Div, workspace: &Workspace, _: &mut Window, cx: &mut Context<Workspace>) -> Div {
    let Some(note) = note_in_front(workspace, cx) else {
        return div;
    };
    div.on_action(cx.listener(move |workspace, _: &TheStand, window, cx| {
        stand::open(workspace, &note, window, cx);
    }))
}

fn note_in_front(workspace: &Workspace, cx: &App) -> Option<Entity<Editor>> {
    let note = workspace.active_item_as::<Editor>(cx)?;
    let editor = note.read(cx);
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let is_note = buffer.read(cx).language()?.name() == "Markdown";
    let is_whole = !is_note_partly_off_page(&note, cx);
    let kept_away = cx.try_global::<KeptAway>();
    let is_free = is_whole && !kept_away.is_some_and(|kept| (kept.0)(editor));
    (is_note && is_free && is_live_preview_enabled(editor, cx)).then_some(note)
}
