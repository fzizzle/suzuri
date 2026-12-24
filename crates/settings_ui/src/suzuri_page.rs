//! The settings window's Suzuri page. It holds the fork's own settings in a
//! file Zed never edits, so `page_data.rs` carries one line for it instead of
//! sections woven into Zed's pages.

use std::num::NonZeroU32;

use crate::{SettingField, SettingItem, SettingsPage, SettingsPageItem, USER};

pub(crate) fn suzuri_page() -> SettingsPage {
    SettingsPage {
        title: "Suzuri",
        items: auto_sync_section()
            .into_iter()
            .chain(results_section())
            .chain(command_list_section())
            .collect(),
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
