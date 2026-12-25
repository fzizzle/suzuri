//! The lamp: a line at the foot of the page on which the light goes from noon to deep night,
//! for the page, its figures and sheets, and the window around it together. Between light and
//! dark ground there is no rest. There the horizon crosses the page.

mod color;
mod lamp;
mod ui;

#[cfg(test)]
mod tests;

use gpui::{App, actions};
use workspace::Workspace;

pub use lamp::Lamp;

actions!(
    lamp,
    [
        /// Shows the lamp, to make the page lighter or darker.
        TheLamp,
        /// Makes the light one stop lighter, and glides on while the key is held.
        Lighter,
        /// Makes the light one stop darker, and glides on while the key is held.
        Darker,
        /// Leaves the light as it is and closes the lamp.
        Keep,
        /// Closes the lamp with the light as it was before.
        Dismiss,
        /// Shows sheets and figures as printed while the key is held.
        ShowPrinted,
    ]
);

/// Brings back the light that was kept, and makes the lamp ready in every window.
pub fn init(cx: &mut App) {
    let lamp = Lamp::init(cx);
    cx.observe_new(move |workspace: &mut Workspace, _, _| {
        let opened = lamp.clone();
        workspace.register_action(move |_, _: &TheLamp, window, cx| {
            opened.update(cx, |lamp, cx| lamp.open(window, cx));
        });
        let lamp = lamp.clone();
        workspace.register_action_renderer(move |root, workspace, window, cx| {
            ui::render(root, &lamp, workspace, window, cx)
        });
    })
    .detach();
}
