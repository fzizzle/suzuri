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
            .chain(voice_section())
            .collect(),
    }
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
    use super::*;

    /// The page finds a field and its default by this path, so a slip in it
    /// shows nothing.
    #[test]
    fn test_every_setting_on_the_page_has_a_default() {
        let mut titles = Vec::new();
        let defaults =
            settings::parse_json_with_comments::<serde_json::Value>(&settings::default_settings())
                .expect("valid defaults");
        for item in &suzuri_page().items {
            let SettingsPageItem::SettingItem(item) = item else {
                continue;
            };
            let path = item.field.json_path().expect("a path");
            let default = path
                .split('.')
                .try_fold(&defaults, |value, key| value.get(key));
            assert!(default.is_some(), "{path}");
            titles.push(item.title);
        }
        assert!(titles.contains(&"Model"));
        assert_eq!(titles.len(), 5);
    }
}
