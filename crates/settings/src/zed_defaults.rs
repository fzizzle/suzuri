//! What Zed ships and Suzuri does not, for those of Zed's tests that expect it. A test calls what it
//! needs after it has made the settings.

use crate::{AutosaveSetting, DockPosition, DockSide, SettingsContent, SettingsStore};
use gpui::{App, UpdateGlobal as _};

/// Nothing is saved by itself, so a close asks.
pub fn autosave_off(cx: &mut App) {
    change(cx, |zed| {
        zed.workspace.autosave = Some(AutosaveSetting::Off)
    });
}

/// The panels on Zed's sides.
pub fn panel_sides(cx: &mut App) {
    change(cx, |zed| {
        zed.project_panel.get_or_insert_default().dock = Some(DockSide::Right);
        zed.outline_panel.get_or_insert_default().dock = Some(DockSide::Right);
        zed.collaboration_panel.get_or_insert_default().dock = Some(DockPosition::Right);
        zed.git_panel.get_or_insert_default().dock = Some(DockPosition::Right);
        zed.agent.get_or_insert_default().dock = Some(DockPosition::Left);
    });
}

/// Use is counted.
pub fn usage_counted(cx: &mut App) {
    change(cx, |zed| {
        zed.telemetry.get_or_insert_default().metrics = Some(true)
    });
}

fn change(cx: &mut App, to_zeds: impl FnOnce(&mut SettingsContent)) {
    SettingsStore::update_global(cx, |store, cx| store.update_default_settings(cx, to_zeds));
}
