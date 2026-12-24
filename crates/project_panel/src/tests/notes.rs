#![cfg(test)]

use gpui::{Entity, TestAppContext, VisualTestContext};
use pretty_assertions::assert_eq;
use project::{FakeFs, Fs as _, Project};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use util::path;
use workspace::MultiWorkspace;

use crate::{
    NewDirectory, NewFile, ProjectPanel, ValidationState,
    project_panel_tests::{init_test, select_path},
};

async fn open_panel(
    folder: Value,
    cx: &mut TestAppContext,
) -> (Arc<FakeFs>, Entity<ProjectPanel>, VisualTestContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/root"), folder).await;
    let project = Project::test(fs.clone(), [path!("/root").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let panel = workspace.update_in(&mut cx, |workspace, window, cx| {
        let panel = ProjectPanel::new(workspace, window, cx);
        workspace.add_panel(panel.clone(), window, cx);
        panel
    });
    cx.run_until_parked();
    (fs, panel, cx)
}

/// Types `name` where a new file or folder is named, and returns what it says about it.
fn name_it(panel: &Entity<ProjectPanel>, name: &str, cx: &mut VisualTestContext) -> bool {
    cx.run_until_parked();
    panel.update_in(cx, |panel, window, cx| {
        panel
            .filename_editor
            .update(cx, |editor, cx| editor.set_text(name, window, cx));
        panel.populate_validation_error(cx);
        let state = panel.state.edit_state.as_ref().unwrap();
        matches!(state.validation_state, ValidationState::None)
    })
}

async fn confirm(panel: &Entity<ProjectPanel>, cx: &mut VisualTestContext) {
    let created = panel.update_in(cx, |panel, window, cx| {
        panel.confirm_edit(true, window, cx).unwrap()
    });
    created.await.unwrap();
    cx.run_until_parked();
}

#[gpui::test]
async fn test_a_new_file_in_a_folder_of_notes_is_a_note(cx: &mut TestAppContext) {
    let (fs, panel, mut cx) = open_panel(json!({ "L05.md": "", "Lectures": {} }), cx).await;
    let cx = &mut cx;

    select_path(&panel, "root/Lectures", cx);
    panel.update_in(cx, |panel, window, cx| panel.new_file(&NewFile, window, cx));
    assert!(name_it(&panel, "L06 Gauss points", cx));
    confirm(&panel, cx).await;
    assert!(
        fs.is_file(Path::new(path!("/root/Lectures/L06 Gauss points.md")))
            .await
    );

    // An ending that was typed stays.
    select_path(&panel, "root/Lectures", cx);
    panel.update_in(cx, |panel, window, cx| panel.new_file(&NewFile, window, cx));
    assert!(name_it(&panel, "plot.py", cx));
    confirm(&panel, cx).await;
    assert!(fs.is_file(Path::new(path!("/root/Lectures/plot.py"))).await);

    // A folder keeps its name, also when it is made by typing a slash.
    select_path(&panel, "root", cx);
    panel.update_in(cx, |panel, window, cx| {
        panel.new_directory(&NewDirectory, window, cx)
    });
    assert!(name_it(&panel, "TD", cx));
    confirm(&panel, cx).await;
    assert!(fs.is_dir(Path::new(path!("/root/TD"))).await);

    // The name is said to be taken while it is typed, not after.
    select_path(&panel, "root", cx);
    panel.update_in(cx, |panel, window, cx| panel.new_file(&NewFile, window, cx));
    assert!(!name_it(&panel, "L05", cx));
}

#[gpui::test]
async fn test_a_new_file_in_a_folder_of_code_keeps_its_name(cx: &mut TestAppContext) {
    let (fs, panel, mut cx) = open_panel(json!({ "main.rs": "" }), cx).await;
    let cx = &mut cx;
    select_path(&panel, "root", cx);
    panel.update_in(cx, |panel, window, cx| panel.new_file(&NewFile, window, cx));
    assert!(name_it(&panel, "Makefile", cx));
    confirm(&panel, cx).await;
    assert!(fs.is_file(Path::new(path!("/root/Makefile"))).await);
}
