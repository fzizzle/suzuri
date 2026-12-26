//! Asked here, answered here: on a line of a note that is being read, `?` asks
//! what a sign is, and the answer stands beside the line.
//!
//! The note answers first, and it is only ever quoted: from the names in its second
//! file, or from a sentence that plainly says it. [`read`] finds those, and says
//! nothing where it is in doubt. Only then the [`agent`] is asked, if the app has set
//! one, with the little of the note that [`sent`] picks. What it says stands in the
//! same place, and always with a line that says so.
//!
//! Enter keeps an answer of the note as a footnote. That is the only thing here that
//! writes into the note, and it is one step that can be taken back: see [`write`].
//! One of the agent goes into the second file instead: see [`keep`]. What the agent
//! said once is [`remembered`] on this computer. With an answer there, A offers a [`chat`]
//! about it.
//!
//! What is drawn lies over the page as a [`PageLayer`], and the keys of an open
//! question are in the default keymaps under a context of their own.
//!
//! [`PageLayer`]: markdown_live_preview::PageLayer

mod agent;
mod asked;
mod chat;
mod draw;
mod footnote;
mod keep;
mod light;
mod motion;
mod page;
mod read;
mod remembered;
mod sent;
#[cfg(test)]
mod tests;
mod write;

use std::any::TypeId;

use command_palette_hooks::CommandPaletteFilter;
use gpui::{App, actions};
use suzuri_study::meanings::signs;

pub use agent::{About, AgentQuestion, AgentReply, Answerer, AskClaude, set_answerer};
pub use asked::HOLD;
pub use chat::{ChatAbout, on_open_chat};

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
        /// Opens a chat about the sign, once there is an answer.
        OpenChat,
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
            TypeId::of::<OpenChat>(),
            TypeId::of::<PutAway>(),
        ]);
    });
    asked::init(cx);
}
