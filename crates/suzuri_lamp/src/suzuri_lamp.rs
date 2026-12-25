//! "The lamp" — takes page, figures, PDF sheets and window chrome smoothly
//! from noon to deep night together, with a straight-edge horizon passage
//! between day and night.

pub mod color;
pub mod lamp;
mod ui;

#[cfg(test)]
mod stills;
#[cfg(test)]
mod tests;

use gpui::{App, AppContext as _, Entity, KeyBinding, actions};
use settings::SettingsStore;
use theme::GlobalTheme;
use workspace::Workspace;

use lamp::{GlobalLamp, LampController};

actions!(
    lamp,
    [
        /// Opens the lamp at the foot of the page to adjust light from noon to deep night.
        TheLamp,
        /// Keeps the current light of the lamp and closes it.
        KeepLight,
        /// Restores the light as it was before opening the lamp and closes it.
        CancelLamp,
    ]
);

/// Initializes the lamp, restores any persisted light outside settings, and
/// attaches its command and overlay to every workspace.
///
/// Call after `theme_settings::init` and `markdown_live_preview::init`.
pub fn init(cx: &mut App) {
    let controller = cx.new(|cx| LampController::new(cx));
    cx.set_global(GlobalLamp(controller.clone()));

    controller.update(cx, |lamp, cx| lamp.restore_from_storage(cx));

    cx.bind_keys([
        KeyBinding::new("enter", KeepLight, Some("Lamp")),
        KeyBinding::new("escape", CancelLamp, Some("Lamp")),
    ]);

    cx.observe_global::<SettingsStore>({
        let controller = controller.clone();
        move |cx| {
            controller.update(cx, |lamp, cx| lamp.on_settings_changed(cx));
        }
    })
    .detach();

    cx.observe_global::<GlobalTheme>({
        let controller = controller.clone();
        move |cx| {
            controller.update(cx, |lamp, cx| lamp.on_global_theme_changed(cx));
        }
    })
    .detach();

    cx.observe_new(move |workspace: &mut Workspace, _window, _cx| {
        let controller = controller.clone();
        workspace.register_action_renderer(move |div, workspace, window, cx| {
            let lamp_for_action = controller.clone();
            let div = div.on_action(move |_: &TheLamp, window, cx| {
                lamp_for_action.update(cx, |lamp, cx| lamp.open(window, cx));
            });
            ui::render_overlay(div, controller.clone(), workspace, window, cx)
        });
    })
    .detach();
}

/// Returns the global lamp controller entity if initialized.
pub fn controller(cx: &App) -> Option<Entity<LampController>> {
    cx.try_global::<GlobalLamp>().map(|global| global.0.clone())
}
