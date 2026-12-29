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

#[cfg(test)]
mod tests {
    use crate::{RootUserSettings as _, SettingsContent};
    use serde_json::json;

    /// What a new installation does before anybody changes a setting. `default.json` is one of
    /// Zed's files, so a merge can bring Zed's choice back without a word.
    #[test]
    fn what_suzuri_ships_is_still_the_default() {
        let shipped = SettingsContent::parse_json_with_comments(&crate::default_settings())
            .expect("the shipped settings");
        let shipped = serde_json::to_value(shipped).expect("the settings as JSON");
        let lost = [
            (
                "/title_bar/show_sign_in",
                json!(false),
                "a reader is asked to sign in",
            ),
            (
                "/telemetry/metrics",
                json!(false),
                "use is counted and sent away",
            ),
            (
                "/telemetry/diagnostics",
                json!(false),
                "crash reports are sent away",
            ),
            (
                "/autosave",
                json!({ "after_delay": { "milliseconds": 1000 } }),
                "a note is no longer saved a second after typing",
            ),
            (
                "/project_panel/dock",
                json!("left"),
                "the files are not on the left",
            ),
            (
                "/outline_panel/dock",
                json!("left"),
                "the outline is not on the left",
            ),
            ("/git_panel/dock", json!("left"), "git is not on the left"),
            (
                "/collaboration_panel/dock",
                json!("left"),
                "collaboration is not on the left",
            ),
            (
                "/agent/dock",
                json!("right"),
                "the chat is not on the right",
            ),
            (
                "/tab_bar/show",
                json!(true),
                "a note that is alone has no tab",
            ),
            (
                "/edit_in_results",
                json!(false),
                "typing in a list of results changes the notes",
            ),
            (
                "/languages/Markdown/ensure_final_newline_on_save",
                json!(false),
                "saving adds a line to a note that is being written",
            ),
            (
                "/ensure_final_newline_on_save",
                json!(true),
                "other files lose their last newline",
            ),
            (
                "/markdown_live_preview/enabled",
                json!(true),
                "a note shows its bare Markdown",
            ),
            (
                "/markdown_preview/open_markdown_files_in_preview",
                json!(false),
                "a note opens as a preview that cannot be written in",
            ),
        ]
        .into_iter()
        .filter(|(setting, ours, _)| shipped.pointer(setting) != Some(ours))
        .map(|(setting, _, lost)| format!("{lost} ({setting}: {:?})", shipped.pointer(setting)))
        .collect::<Vec<_>>();
        assert!(lost.is_empty(), "\n{}", lost.join("\n"));
    }
}
