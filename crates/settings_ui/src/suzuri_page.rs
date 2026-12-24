//! The settings window's Suzuri page. It holds the fork's own settings in a
//! file Zed never edits, so `page_data.rs` carries one line for it instead of
//! sections woven into Zed's pages.

use std::num::NonZeroU32;

use gpui::App;
use project::DisableAiSettings;
use settings::Settings as _;

use crate::{SettingField, SettingItem, SettingsPage, SettingsPageItem, USER};

pub(crate) fn suzuri_page(cx: &App) -> SettingsPage {
    let mut items = Vec::from(auto_sync_section());
    items.extend(results_section());
    items.extend(command_list_section());
    // There is no voice then.
    if !DisableAiSettings::get_global(cx).disable_ai {
        items.extend(voice_section());
    }
    SettingsPage {
        title: "Suzuri",
        items: items.into(),
    }
}

fn results_section() -> [SettingsPageItem; 2] {
    [
        SettingsPageItem::SectionHeader("Search Results"),
        SettingsPageItem::SettingItem(SettingItem {
            title: "Edit in Results",
            description: "Change notes by typing in a list of search results, references, diagnostics or changes. When off, typing over search results starts a new search.",
            field: Box::new(SettingField::<bool> {
                organization_override: None,
                json_path: Some("edit_in_results"),
                pick: |content| content.editor.edit_in_results.as_ref(),
                write: |content, value, _| content.editor.edit_in_results = value,
            }),
            metadata: None,
            files: USER,
        }),
    ]
}

fn auto_sync_section() -> [SettingsPageItem; 3] {
    [
        SettingsPageItem::SectionHeader("Auto Sync"),
        SettingsPageItem::SettingItem(SettingItem {
            title: "Sync Delay",
            description: "Seconds to wait after your last edit before syncing.",
            field: Box::new(SettingField::<NonZeroU32> {
                organization_override: None,
                json_path: Some("auto_sync.sync_delay_seconds"),
                pick: |content| content.auto_sync.as_ref()?.sync_delay_seconds.as_ref(),
                write: |content, value, _| {
                    content.auto_sync.get_or_insert_default().sync_delay_seconds = value;
                },
            }),
            metadata: None,
            files: USER,
        }),
        SettingsPageItem::SettingItem(SettingItem {
            title: "Pull Interval",
            description: "Minutes between checks for changes from your other computers.",
            field: Box::new(SettingField::<NonZeroU32> {
                organization_override: None,
                json_path: Some("auto_sync.pull_interval_minutes"),
                pick: |content| content.auto_sync.as_ref()?.pull_interval_minutes.as_ref(),
                write: |content, value, _| {
                    content
                        .auto_sync
                        .get_or_insert_default()
                        .pull_interval_minutes = value;
                },
            }),
            metadata: None,
            files: USER,
        }),
    ]
}

fn command_list_section() -> [SettingsPageItem; 2] {
    [
        SettingsPageItem::SectionHeader("Command List"),
        SettingsPageItem::SettingItem(SettingItem {
            title: "Show Programming Commands",
            description: "Whether to list the commands that are about programming: agents, git, the debugger, tasks and the like. Auto leaves them out in a folder of notes.",
            field: Box::new(SettingField {
                organization_override: None,
                json_path: Some("command_palette.show_programming_commands"),
                pick: |content| {
                    content
                        .command_palette
                        .as_ref()?
                        .show_programming_commands
                        .as_ref()
                },
                write: |content, value, _| {
                    content
                        .command_palette
                        .get_or_insert_default()
                        .show_programming_commands = value;
                },
            }),
            metadata: None,
            files: USER,
        }),
    ]
}

fn voice_section() -> [SettingsPageItem; 4] {
    [
        SettingsPageItem::SectionHeader("Voice"),
        SettingsPageItem::SettingItem(SettingItem {
            title: "Model",
            description: "The model that answers. \"auto\" takes Claude Opus, and Claude Sonnet for a long note. A Claude model such as \"sonnet\" is used for every note, and \"provider/model\" names one that is set up in Suzuri.",
            field: Box::new(SettingField::<String> {
                organization_override: None,
                json_path: Some("voice.model"),
                pick: |content| content.voice.as_ref()?.model.as_ref(),
                write: |content, value, _| {
                    content.voice.get_or_insert_default().model = value;
                },
            }),
            metadata: None,
            files: USER,
        }),
        SettingsPageItem::SettingItem(SettingItem {
            title: "Quiet",
            description: "Write answers on the page instead of speaking them.",
            field: Box::new(SettingField::<bool> {
                organization_override: None,
                json_path: Some("voice.quiet"),
                pick: |content| content.voice.as_ref()?.quiet.as_ref(),
                write: |content, value, _| {
                    content.voice.get_or_insert_default().quiet = value;
                },
            }),
            metadata: None,
            files: USER,
        }),
        SettingsPageItem::SettingItem(SettingItem {
            title: "Press Shift Twice to Talk",
            description: "Start and end a talk with Shift. Without it, use the command or give it a key of your own.",
            field: Box::new(SettingField::<bool> {
                organization_override: None,
                json_path: Some("voice.shift_twice"),
                pick: |content| content.voice.as_ref()?.shift_twice.as_ref(),
                write: |content, value, _| {
                    content.voice.get_or_insert_default().shift_twice = value;
                },
            }),
            metadata: None,
            files: USER,
        }),
    ]
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, UpdateGlobal as _};
    use settings::SettingsStore;

    use super::*;

    fn titles(cx: &App) -> Vec<&'static str> {
        let page = suzuri_page(cx);
        let titles = page.items.iter().map(|item| match item {
            SettingsPageItem::SettingItem(item) => item.title,
            SettingsPageItem::SectionHeader(title) => title,
            _ => panic!("nothing else is on the page"),
        });
        titles.collect()
    }

    /// The page finds a field and its default by this path, so a slip in it
    /// shows nothing.
    #[gpui::test]
    fn test_every_setting_on_the_page_has_a_default(cx: &mut TestAppContext) {
        let defaults =
            settings::parse_json_with_comments::<serde_json::Value>(&settings::default_settings())
                .expect("valid defaults");
        let page = cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            suzuri_page(cx)
        });
        let mut settings = 0;
        for item in &page.items {
            let SettingsPageItem::SettingItem(item) = item else {
                continue;
            };
            let path = item.field.json_path().expect("a path");
            let default = path
                .split('.')
                .try_fold(&defaults, |value, key| value.get(key));
            assert!(default.is_some(), "{path}");
            settings += 1;
        }
        assert_eq!(settings, 7);
    }

    #[gpui::test]
    fn test_without_ai_the_page_says_nothing_of_the_voice(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            assert!(titles(cx).contains(&"Voice"));
            SettingsStore::update_global(cx, |store, cx| {
                let settings = store.set_user_settings(r#"{ "disable_ai": true }"#, cx);
                settings.result().expect("valid settings");
            });
            assert_eq!(
                titles(cx),
                [
                    "Auto Sync",
                    "Sync Delay",
                    "Pull Interval",
                    "Search Results",
                    "Edit in Results",
                    "Command List",
                    "Show Programming Commands",
                ]
            );
        });
    }
}
