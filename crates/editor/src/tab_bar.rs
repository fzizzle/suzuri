//! SUZURI: What the bar with the open files says and an editor says instead while it is gone.

use super::*;
use settings::TabBarVisibility;

/// How the bar was shown before the command hid it.
struct ShownBefore(TabBarVisibility);

impl gpui::Global for ShownBefore {}

impl Editor {
    /// Whether the bar with the open files is above this editor now.
    pub(crate) fn is_below_tab_bar(&self, cx: &Context<Self>) -> bool {
        match self.workspace() {
            Some(workspace) => workspace.read(cx).is_tab_bar_seen_above(cx.entity_id(), cx),
            None => TabBarSettings::get_global(cx).show == TabBarVisibility::Always,
        }
    }

    pub(super) fn toggle_tab_bar(
        &mut self,
        _: &ToggleTabBar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace() else {
            return;
        };
        let show = TabBarSettings::get_global(cx).show;
        let is_shown = match show {
            TabBarVisibility::Always => true,
            TabBarVisibility::Never => false,
            TabBarVisibility::WhenSeveral => self.is_below_tab_bar(cx),
        };
        let was_always = cx
            .try_global::<ShownBefore>()
            .is_some_and(|before| before.0 == TabBarVisibility::Always);
        let new_show = if is_shown {
            cx.set_global(ShownBefore(show));
            TabBarVisibility::Never
        } else if !was_always && workspace.read(cx).has_several_above(cx.entity_id(), cx) {
            // It comes back as it does by itself, and goes with the last but one of the files.
            TabBarVisibility::WhenSeveral
        } else {
            TabBarVisibility::Always
        };
        let fs = workspace.read(cx).app_state().fs.clone();
        update_settings_file(fs, cx, move |setting, _| {
            setting.tab_bar.get_or_insert_default().show = Some(new_show);
        });
    }
}

/// Whether the bar with the open files is above an item now, which may be the editor of a diff
/// inside another item.
pub(crate) fn is_item_below_tab_bar(item: &dyn ItemHandle, cx: &App) -> bool {
    let editor = item.act_as::<Editor>(cx);
    let Some(workspace) = editor
        .as_ref()
        .and_then(|editor| editor.read(cx).workspace())
    else {
        return TabBarSettings::get_global(cx).show == TabBarVisibility::Always;
    };
    let workspace = workspace.read(cx);
    let item_in_pane = workspace
        .panes()
        .iter()
        .filter_map(|pane| pane.read(cx).active_item())
        .find(|item| item.act_as::<Editor>(cx) == editor)
        .map_or(item.item_id(), |item| item.item_id());
    workspace.is_tab_bar_seen_above(item_in_pane, cx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{editor_tests::init_test, test::build_editor_with_project};
    use gpui::{TestAppContext, VisualTestContext};
    use project::{FakeFs, Project};
    use settings::SettingsStore;
    use util::path;

    /// Returns the settings that are written then.
    async fn toggle(
        editor: &Entity<Editor>,
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> String {
        editor.update_in(cx, |editor, window, cx| {
            editor.toggle_tab_bar(&ToggleTabBar, window, cx);
        });
        cx.run_until_parked();
        let fs = workspace.read_with(cx, |workspace, _| workspace.app_state().fs.clone());
        let file = fs
            .as_fake()
            .files()
            .into_iter()
            .find(|file| file.ends_with("settings.json"))
            .expect("a settings file");
        fs.load(&file).await.expect("the settings are written")
    }

    #[gpui::test]
    async fn test_what_goes_by_the_bar_asks_whether_it_is_seen(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let show = |visibility, cx: &mut VisualTestContext| {
            cx.update_global(|store: &mut SettingsStore, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.tab_bar.get_or_insert_default().show = Some(visibility);
                    settings.tabs.get_or_insert_default().file_icons = Some(true);
                });
            });
            cx.run_until_parked();
        };
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            path!("/notes"),
            serde_json::json!({ "a.txt": "a", "b.txt": "b" }),
        )
        .await;
        let project = Project::test(fs, [path!("/notes").as_ref()], cx).await;
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

        // The path says that a file is unsaved only where no tab does.
        let names_unsaved = |editor: &Entity<Editor>, cx: &mut VisualTestContext| {
            cx.update(|_, cx| !is_item_below_tab_bar(editor, cx))
        };
        let mut editors = Vec::new();
        for path in [path!("/notes/a.txt"), path!("/notes/b.txt")] {
            // The command below changes it.
            show(TabBarVisibility::WhenSeveral, cx);
            let buffer = project
                .update(cx, |project, cx| project.open_local_buffer(path, cx))
                .await
                .expect("the file opens");
            workspace.update_in(cx, |workspace, window, cx| {
                let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
                let editor =
                    cx.new(|cx| build_editor_with_project(project.clone(), buffer, window, cx));
                workspace.add_item_to_active_pane(Box::new(editor.clone()), None, true, window, cx);
                editors.push(editor);
            });
            cx.run_until_parked();

            let is_alone = editors.len() == 1;
            for editor in &editors {
                let has_icon = editor.update_in(cx, |editor, window, cx| {
                    editor.breadcrumb_prefix(window, cx).is_some()
                });
                assert_eq!(has_icon, is_alone);
                assert_eq!(names_unsaved(editor, cx), is_alone);
            }

            let editor = editors.last().expect("an open file");
            let written = toggle(editor, &workspace, cx).await;
            assert!(
                written.contains(&format!("\"show\": {is_alone}")),
                "{written}"
            );
        }

        // It comes back as it was: among several not to stay with the last of them.
        for (before, name) in [
            (TabBarVisibility::Always, "true"),
            (TabBarVisibility::WhenSeveral, "\"when_several\""),
        ] {
            show(before, cx);
            let written = toggle(&editors[0], &workspace, cx).await;
            assert!(written.contains("\"show\": false"), "{written}");
            show(TabBarVisibility::Never, cx);
            let written = toggle(&editors[0], &workspace, cx).await;
            assert!(written.contains(&format!("\"show\": {name}")), "{written}");
        }

        // A file alone in the other half of the window, where the keys are.
        show(TabBarVisibility::WhenSeveral, cx);
        let alone = workspace.update_in(cx, |workspace, window, cx| {
            let pane = workspace.active_pane().clone();
            let other_pane =
                workspace.split_pane(pane, workspace::SplitDirection::Right, window, cx);
            let buffer = editors[0].read(cx).buffer().clone();
            let editor =
                cx.new(|cx| build_editor_with_project(project.clone(), buffer, window, cx));
            let item = Box::new(editor.clone());
            workspace.add_item(other_pane, item, None, true, true, window, cx);
            editor
        });
        cx.run_until_parked();
        assert!(names_unsaved(&alone, cx));
        for editor in &editors {
            assert!(!names_unsaved(editor, cx));
        }
    }
}
