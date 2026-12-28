#![cfg(test)]

use editor::MultiBufferOffset;
use file_finder::FileFinder;
use gpui::{Entity, KeyContext, Keymap, Keystroke, TestAppContext, VisualTestContext};
use language::Buffer;
use project::{FakeFs, Fs as _, Project};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use util::path;
use workspace::MultiWorkspace;

use crate::{
    ContextMenuPlacement, Cut, NewDirectory, NewFile, Paste, ProjectPanel, Rename, ValidationState,
    project_panel_tests::{drag_entries_onto, find_project_entry, init_test, select_path},
};

async fn open_panel(
    folder: Value,
    cx: &mut TestAppContext,
) -> (Arc<FakeFs>, Entity<ProjectPanel>, VisualTestContext) {
    open_panel_at(path!("/root"), folder, cx).await
}

/// Opens `path`, which is the folder or something in it.
async fn open_panel_at(
    path: &str,
    folder: Value,
    cx: &mut TestAppContext,
) -> (Arc<FakeFs>, Entity<ProjectPanel>, VisualTestContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/root"), folder).await;
    let project = Project::test(fs.clone(), [path.as_ref()], cx).await;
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

#[gpui::test]
async fn test_a_note_renamed_without_an_ending_stays_a_note(cx: &mut TestAppContext) {
    let (fs, panel, mut cx) = open_panel(
        json!({ "L05.md": "", "L06.md": "", "slides.pdf": "", "Lectures": {} }),
        cx,
    )
    .await;
    let cx = &mut cx;
    for (old, typed, new) in [
        ("L05.md", "Gauss points", "Gauss points.md"),
        // An ending that was typed stays, and other files and folders are called what one likes.
        ("Gauss points.md", "Gauss points.txt", "Gauss points.txt"),
        ("slides.pdf", "slides", "slides"),
        ("Lectures", "Week 1", "Week 1"),
    ] {
        select_path(&panel, &format!("root/{old}"), cx);
        panel.update_in(cx, |panel, window, cx| panel.rename(&Rename, window, cx));
        assert!(name_it(&panel, typed, cx), "{typed}");
        confirm(&panel, cx).await;
        let root = Path::new(path!("/root"));
        assert!(
            fs.metadata(&root.join(new)).await.unwrap().is_some(),
            "{new}"
        );
        assert!(
            fs.metadata(&root.join(old)).await.unwrap().is_none(),
            "{old}"
        );
    }

    // The name is said to be taken while it is typed.
    fs.insert_file(path!("/root/L05.md"), Vec::new()).await;
    cx.run_until_parked();
    select_path(&panel, "root/L06.md", cx);
    panel.update_in(cx, |panel, window, cx| panel.rename(&Rename, window, cx));
    assert!(!name_it(&panel, "L05", cx));
}

/// A note made in the finder is not on the disk before it is saved, and was then saved over the one
/// that had got its name.
#[gpui::test]
async fn test_a_note_does_not_get_the_name_of_an_unsaved_one(cx: &mut TestAppContext) {
    let (fs, panel, mut cx) = open_panel(json!({ "L05.md": "", "L07.md": "" }), cx).await;
    let cx = &mut cx;
    let _open = open_notes(&panel, ["L05.md", "L06.md"], cx).await;
    assert!(!fs.is_file(Path::new(path!("/root/L06.md"))).await);
    // Whether the renamed one is open or not.
    for old in ["L05.md", "L07.md"] {
        select_path(&panel, &format!("root/{old}"), cx);
        panel.update_in(cx, |panel, window, cx| panel.rename(&Rename, window, cx));
        assert!(!name_it(&panel, "L06", cx), "{old}");
        let renamed = panel.update_in(cx, |panel, window, cx| panel.confirm_edit(true, window, cx));
        assert!(renamed.is_none(), "{old}");
        assert!(name_it(&panel, "L08", cx), "{old}");
        assert!(name_it(&panel, old, cx), "its own name");
        panel.update_in(cx, |panel, window, cx| {
            panel.cancel(&menu::Cancel, window, cx)
        });
    }
    assert!(fs.is_file(Path::new(path!("/root/L05.md"))).await);
}

/// Opens notes that need not be there yet. They stay open as long as what this returns.
async fn open_notes(
    panel: &Entity<ProjectPanel>,
    names: [&str; 2],
    cx: &mut VisualTestContext,
) -> Vec<Entity<Buffer>> {
    let project = panel.read_with(cx, |panel, _| panel.project.clone());
    let mut open = Vec::new();
    for name in names {
        let buffer = project.update(cx, |project, cx| {
            let path = Path::new(path!("/root")).join(name);
            let path = project.find_project_path(path, cx).unwrap();
            project.open_buffer(path, cx)
        });
        open.push(buffer.await.unwrap());
    }
    open
}

#[gpui::test]
async fn test_a_moved_note_does_not_get_the_name_of_an_unsaved_one(cx: &mut TestAppContext) {
    let (fs, panel, mut cx) = open_panel(json!({ "TD": { "L06.md": "moved" } }), cx).await;
    let cx = &mut cx;
    select_path(&panel, "root/TD/L06.md", cx);
    let _open = open_notes(&panel, ["TD/L06.md", "L06.md"], cx).await;
    let [there, unsaved, numbered] = [
        path!("/root/TD/L06.md"),
        path!("/root/L06.md"),
        path!("/root/L06 copy.md"),
    ]
    .map(Path::new);

    drag_entries_onto(&panel, &["root/TD/L06.md"], "root", false, cx);
    assert_eq!(fs.load(there).await.unwrap(), "moved");
    assert!(!fs.is_file(unsaved).await);

    select_path(&panel, "root/TD/L06.md", cx);
    panel.update_in(cx, |panel, window, cx| panel.cut(&Cut, window, cx));
    select_path(&panel, "root", cx);
    panel.update_in(cx, |panel, window, cx| panel.paste(&Paste, window, cx));
    cx.run_until_parked();
    assert_eq!(fs.load(numbered).await.unwrap(), "moved");
    assert!(!fs.is_file(there).await);
    assert!(!fs.is_file(unsaved).await);
}

/// Windows does not rename what was opened by itself.
#[cfg(not(target_os = "windows"))]
#[gpui::test]
async fn test_a_note_opened_by_itself_stays_a_note(cx: &mut TestAppContext) {
    let (fs, panel, mut cx) = open_panel_at("/root/L05.md", json!({ "L05.md": "" }), cx).await;
    let cx = &mut cx;
    select_path(&panel, "L05.md", cx);
    panel.update_in(cx, |panel, window, cx| panel.rename(&Rename, window, cx));
    assert!(name_it(&panel, "Gauss points", cx));
    confirm(&panel, cx).await;
    assert!(fs.is_file(Path::new("/root/Gauss points.md")).await);
    assert!(!fs.is_file(Path::new("/root/L05.md")).await);
}

/// A file that was opened by itself stands in the list with a name, but has no path there.
#[gpui::test]
#[cfg_attr(target_os = "windows", ignore)]
async fn test_rename_a_file_opened_by_itself(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/course", json!({ "Beams.md": "# Beams" }))
        .await;
    fs.insert_tree("/else", json!({ "Loose.md": "# Loose" }))
        .await;
    let project = Project::test(
        fs.clone(),
        ["/course".as_ref(), "/else/Loose.md".as_ref()],
        cx,
    )
    .await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |root, _| root.workspace().clone())
        .expect("the window is there");
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let panel = workspace.update_in(cx, ProjectPanel::new);
    cx.run_until_parked();

    select_path(&panel, "Loose.md", cx);
    panel.update_in(cx, |panel, window, cx| panel.rename(&Rename, window, cx));
    cx.run_until_parked();
    let (name, chosen) = panel.update(cx, |panel, cx| {
        panel.filename_editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let chosen = editor.selections.newest::<MultiBufferOffset>(&snapshot);
            (editor.text(cx), chosen.start.0..chosen.end.0)
        })
    });
    assert_eq!((name.as_str(), chosen), ("Loose.md", 0..5));

    let renamed = panel.update_in(cx, |panel, window, cx| {
        panel
            .filename_editor
            .update(cx, |editor, cx| editor.insert("Tight", window, cx));
        panel.confirm_edit(true, window, cx).expect("a new name")
    });
    renamed.await.expect("it is renamed");
    cx.run_until_parked();
    assert!(fs.is_file("/else/Tight.md".as_ref()).await);
    assert!(!fs.is_file("/else/Loose.md".as_ref()).await);
    assert!(fs.is_file("/course/Beams.md".as_ref()).await);
    let shown = panel.update_in(cx, |panel, window, cx| {
        let mut names = Vec::new();
        panel.for_each_visible_entry(0..10, window, cx, &mut |_, entry, _, _| {
            names.push(entry.filename);
        });
        names.join(" ")
    });
    assert!(
        shown.contains("Tight.md") && !shown.contains("Loose.md"),
        "{shown}"
    );
}

#[gpui::test]
async fn test_a_file_of_code_can_lose_its_ending(cx: &mut TestAppContext) {
    let (fs, panel, mut cx) =
        open_panel(json!({ "main.rs": "", "a.md": "", "b.rs": "" }), cx).await;
    let cx = &mut cx;
    select_path(&panel, "root/a.md", cx);
    panel.update_in(cx, |panel, window, cx| panel.rename(&Rename, window, cx));
    assert!(name_it(&panel, "README", cx));
    confirm(&panel, cx).await;
    assert!(fs.is_file(Path::new(path!("/root/README"))).await);
}

fn bind_keys(asset: &str, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        let bindings =
            settings::KeymapFile::load_asset_allow_partial_failure(asset, cx).expect("a keymap");
        cx.clear_key_bindings();
        cx.bind_keys(bindings);
    });
}

/// A click in the file list leaves the keyboard there. Ctrl+P moved its selection, and the name
/// typed next was given to another file.
#[gpui::test]
async fn test_the_finder_opens_from_the_file_list(cx: &mut TestAppContext) {
    cx.update(file_finder::init);
    let (_, panel, mut cx) = open_panel(json!({ "Beta.md": "", "Gamma.md": "" }), cx).await;
    let cx = &mut cx;
    cx.update(|_, cx| editor::init(cx));
    let workspace = panel
        .read_with(cx, |panel, _| panel.workspace.clone())
        .upgrade()
        .unwrap();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.focus_panel::<ProjectPanel>(window, cx);
    });
    for keymap in ["keymaps/default-linux.json", "keymaps/default-windows.json"] {
        bind_keys(keymap, cx);
        select_path(&panel, "root/Gamma.md", cx);
        panel.update_in(cx, |panel, window, cx| {
            window.focus(&panel.focus_handle, cx);
        });
        cx.run_until_parked();
        let selected = panel.read_with(cx, |panel, _| panel.selection);

        cx.simulate_keystrokes("ctrl-p");
        cx.run_until_parked();
        workspace.update(cx, |workspace, cx| {
            assert!(
                workspace.active_modal::<FileFinder>(cx).is_some(),
                "{keymap}"
            );
        });
        assert_eq!(panel.read_with(cx, |panel, _| panel.selection), selected);
        cx.dispatch_action(menu::Cancel);
        cx.run_until_parked();

        cx.simulate_keystrokes("up");
        assert_ne!(panel.read_with(cx, |panel, _| panel.selection), selected);
    }
}

#[gpui::test]
fn test_the_finder_opens_from_the_other_lists(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        for keymap in ["keymaps/default-linux.json", "keymaps/default-windows.json"] {
            let bindings =
                settings::KeymapFile::load_asset_allow_partial_failure(keymap, cx).unwrap();
            let keymap = Keymap::new(bindings);
            for (place, action) in [
                ("ProjectPanel menu not_editing", "file_finder::Toggle"),
                ("OutlinePanel menu not_editing", "file_finder::Toggle"),
                ("CollabPanel menu not_editing", "file_finder::Toggle"),
                ("GitPanel menu ChangesList", "file_finder::Toggle"),
                ("GitPanel menu HistoryList", "file_finder::Toggle"),
                ("ThreadsSidebar menu not_searching", "file_finder::Toggle"),
                // Where a name is typed, the key belongs to the field.
                ("ProjectPanel menu editing", "menu::SelectPrevious"),
                ("Picker menu", "menu::SelectPrevious"),
            ] {
                let contexts =
                    ["Workspace", "Dock", place].map(|context| KeyContext::parse(context).unwrap());
                let (bindings, _) =
                    keymap.bindings_for_input(&[Keystroke::parse("ctrl-p").unwrap()], &contexts);
                assert_eq!(bindings[0].action().name(), action, "{place}");
            }
        }
    });
}

#[gpui::test]
async fn test_a_wished_row_gives_way_to_a_press_and_to_a_deletion(cx: &mut TestAppContext) {
    let (fs, panel, mut cx) = open_panel(json!({ "a.md": "", "b.md": "" }), cx).await;
    let [a, b] =
        ["root/a.md", "root/b.md"].map(|p| find_project_entry(&panel, p, &mut cx).unwrap());
    // While the list is rebuilt to select b.md: a.md is pressed, then b.md is deleted.
    for pressed in [true, false] {
        if !pressed {
            let gone = fs.remove_file(path!("/root/b.md").as_ref(), Default::default());
            gone.await.unwrap();
            cx.run_until_parked();
        }
        panel.update_in(&mut cx, |panel, window, cx| {
            let worktree = panel.project.read(cx).worktree_id_for_entry(a, cx).unwrap();
            panel.update_visible_entries(Some((worktree, b)), false, false, window, cx);
            if pressed {
                panel.deploy_context_menu(ContextMenuPlacement::AtEntry, a, window, cx);
            }
        });
        cx.run_until_parked();
        let selected = panel.read_with(&cx, |panel, _| panel.selection.unwrap().entry_id);
        assert_eq!(selected, a, "pressed: {pressed}");
    }
}
