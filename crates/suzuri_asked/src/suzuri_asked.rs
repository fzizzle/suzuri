//! Asked here, answered here: on a line of a note that is being read, `?` asks
//! what a sign is, and the answer stands beside the line.
//!
//! The answer is only ever quoted: from the names in the note's second file, or
//! from a sentence of the note that plainly says it. [`read`] finds those, and
//! says nothing where it is in doubt. No agent and no network is asked.
//!
//! Enter keeps an answer as a footnote. That is the only thing here that writes
//! into the note, and it is one step that can be taken back: see [`write`].
//!
//! What is drawn lies over the page as a [`PageLayer`], and the keys of an open
//! question are in the default keymaps under a context of their own.
//!
//! [`PageLayer`]: markdown_live_preview::PageLayer

mod asked;
mod draw;
mod footnote;
mod light;
mod motion;
mod page;
mod read;
mod signs;
#[cfg(test)]
mod tests;
mod write;

use std::any::TypeId;

use command_palette_hooks::CommandPaletteFilter;
use gpui::{App, actions};

pub use asked::HOLD;

actions!(
    asked,
    [
        /// Asks what a sign on this line of the note is.
        AskHere,
        /// Goes on to the next sign of the line.
        NextSign,
        /// Goes back to the sign before.
        PreviousSign,
        /// Asks for the sign that is shown, or keeps the answer as a footnote.
        Confirm,
        /// Takes back what was typed last.
        Erase,
        /// Held, shows the place that says so.
        LookThere,
        /// Closes what was opened last.
        PutAway,
    ]
);

/// Call it after live preview and the command list are set up.
pub fn init(cx: &mut App) {
    // The others are keys of an open question, and mean nothing without one.
    CommandPaletteFilter::update_global(cx, |filter, _| {
        filter.hide_action_types(&[
            TypeId::of::<NextSign>(),
            TypeId::of::<PreviousSign>(),
            TypeId::of::<Confirm>(),
            TypeId::of::<Erase>(),
            TypeId::of::<LookThere>(),
            TypeId::of::<PutAway>(),
        ]);
    });
    asked::init(cx);
}
