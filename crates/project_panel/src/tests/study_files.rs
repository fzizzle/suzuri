#![cfg(test)]

//! A note's study list, the file of the same name ending in `.study`, goes with the note.

use fs::Fs as _;
use gpui::{Entity, TestAppContext, VisualTestContext};
use project::{FakeFs, Project};
use serde_json::{Value, json};
use std::{cell::RefCell, path::Path, rc::Rc, sync::Arc};
use util::path;
use workspace::MultiWorkspace;

use crate::{
    Copy, Cut, Duplicate, Paste, ProjectPanel, Redo, Rename, Undo,
    project_panel_tests::{drag_entries_onto, init_test, select_path},
};

/// What a row does in the file list. Paths start with the name of an open folder.
enum Do {
    Rename(&'static str, &'static str),
    /// Another program takes the new name, and the list has not heard of it yet.
    RenameToANameJustTaken(&'static str, &'static str),
    Drag(&'static str, &'static str),
    CutAndPaste(&'static str, &'static str),
    CopyAndPaste(&'static str, &'static str),
    Duplicate(&'static str),
    Undo,
    Redo,
    /// Another program writes a file.
    Write(&'static str, &'static str),
}

/// All files there are, with what is in them.
type Files = &'static [(&'static str, &'static str)];

struct Row {
    name: &'static str,
    /// The open folders.
    folders: Value,
    steps: Vec<(Do, Files)>,
    /// What the one message says, if there is one.
    message: &'static [&'static str],
}

fn rows() -> Vec<Row> {
    use Do::*;
    const ROD_QMD: Files = &[("root/Rod.qmd", "Note"), ("root/Rod.study", "List")];
    const BEAM: Files = &[("root/Beam.md", "Note"), ("root/Beam.study", "List")];
    vec![
        Row {
            name: "renamed to .qmd, undone and done again",
            folders: json!({ "root": { "Beam.md": "Note", "Beam.study": "List" } }),
            steps: vec![
                (Rename("root/Beam.md", "Rod.qmd"), ROD_QMD),
                (Undo, BEAM),
                (Redo, ROD_QMD),
            ],
            message: &[],
        },
        Row {
            name: "dragged into a folder",
            folders: json!({ "root": { "Beam.Markdown": "Note", "Beam.study": "List", "Week": {} } }),
            steps: vec![(
                Drag("root/Beam.Markdown", "root/Week"),
                &[
                    ("root/Week/Beam.Markdown", "Note"),
                    ("root/Week/Beam.study", "List"),
                ],
            )],
            message: &[],
        },
        Row {
            name: "cut and pasted into another open folder, and dragged back",
            folders: json!({
                "course": { "Beam.md": "Note", "Beam.study": "List" },
                "week": { "Rod.md": "Other" },
            }),
            steps: vec![
                (
                    CutAndPaste("course/Beam.md", "week/Rod.md"),
                    &[
                        ("week/Beam.md", "Note"),
                        ("week/Beam.study", "List"),
                        ("week/Rod.md", "Other"),
                    ],
                ),
                // Its path within the folder is the same in both.
                (
                    Drag("week/Beam.md", "course"),
                    &[
                        ("course/Beam.md", "Note"),
                        ("course/Beam.study", "List"),
                        ("week/Rod.md", "Other"),
                    ],
                ),
            ],
            message: &[],
        },
        Row {
            name: "a list with the new name is there already",
            folders: json!({
                "root": { "Beam.md": "Note", "Beam.study": "List", "Rod.study": "Other" },
            }),
            steps: vec![(
                Rename("root/Beam.md", "Rod.md"),
                &[
                    ("root/Beam.study", "List"),
                    ("root/Rod.md", "Note"),
                    ("root/Rod.study", "Other"),
                ],
            )],
            message: &["Beam.study", "Rod.study"],
        },
        Row {
            name: "the list cannot be moved",
            folders: json!({ "root": { "Beam.md": "Note", "Beam.study": "List", "Rod.study": {} } }),
            steps: vec![(
                Rename("root/Beam.md", "Rod.md"),
                &[("root/Beam.study", "List"), ("root/Rod.md", "Note")],
            )],
            message: &["Beam.study"],
        },
        Row {
            name: "the note cannot be moved",
            folders: json!({ "root": { "Beam.md": "Note", "Beam.study": "List" } }),
            steps: vec![(
                RenameToANameJustTaken("root/Beam.md", "Rod.md"),
                &[
                    ("root/Beam.md", "Note"),
                    ("root/Beam.study", "List"),
                    ("root/Rod.md", "Other"),
                ],
            )],
            message: &[],
        },
        Row {
            name: "a list written after the rename goes back with the note",
            folders: json!({ "root": { "Beam.md": "Note" } }),
            steps: vec![
                (Rename("root/Beam.md", "Rod.md"), &[("root/Rod.md", "Note")]),
                (
                    Write("root/Rod.study", "List"),
                    &[("root/Rod.md", "Note"), ("root/Rod.study", "List")],
                ),
                (Undo, BEAM),
            ],
            message: &[],
        },
        Row {
            name: "a copy and a duplicate leave one list beside the original",
            folders: json!({ "root": { "Beam.md": "Note", "Beam.study": "List", "Week": {} } }),
            steps: vec![
                (
                    CopyAndPaste("root/Beam.md", "root/Week"),
                    &[
                        ("root/Beam.md", "Note"),
                        ("root/Beam.study", "List"),
                        ("root/Week/Beam.md", "Note"),
                    ],
                ),
                (
                    Duplicate("root/Beam.md"),
                    &[
                        ("root/Beam copy.md", "Note"),
                        ("root/Beam.md", "Note"),
                        ("root/Beam.study", "List"),
                        ("root/Week/Beam.md", "Note"),
                    ],
                ),
            ],
            message: &[],
        },
    ]
}

#[gpui::test]
async fn study_move_a_list_goes_with_its_note(cx: &mut TestAppContext) {
    init_test(cx);
    for (index, row) in rows().into_iter().enumerate() {
        let base = Path::new(path!("/rows")).join(index.to_string());
        let fs = FakeFs::new(cx.executor());
        let folders = row.folders.as_object().unwrap().keys();
        let folders = folders.map(|name| base.join(name)).collect::<Vec<_>>();
        fs.insert_tree(&base, row.folders.clone()).await;
        let (panel, messages, mut cx) = open(fs.clone(), &folders, cx).await;
        let cx = &mut cx;
        for (step, (action, expected)) in row.steps.into_iter().enumerate() {
            act(action, &base, &fs, &panel, cx).await;
            let mut files = Vec::new();
            for path in fs.files() {
                if let Ok(relative) = path.strip_prefix(&base) {
                    let text = fs.load(&path).await.unwrap();
                    files.push((relative.to_string_lossy().replace('\\', "/"), text));
                }
            }
            files.sort();
            let expected = expected
                .iter()
                .map(|(path, text)| (path.to_string(), text.to_string()))
                .collect::<Vec<_>>();
            assert_eq!(files, expected, "{}, step {step}", row.name);
        }
        let messages = messages.borrow();
        assert_eq!(
            messages.len(),
            usize::from(!row.message.is_empty()),
            "{}: {messages:?}",
            row.name
        );
        for part in row.message {
            assert!(messages[0].contains(part), "{}: {messages:?}", row.name);
        }
    }
}

/// Opens the folders in a window with a file list, and collects what it is told.
async fn open(
    fs: Arc<FakeFs>,
    folders: &[std::path::PathBuf],
    cx: &mut TestAppContext,
) -> (
    Entity<ProjectPanel>,
    Rc<RefCell<Vec<String>>>,
    VisualTestContext,
) {
    let folders = folders.iter().map(|path| path.as_path());
    let project = Project::test(fs, folders, cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |multi, _| multi.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let panel = workspace.update_in(&mut cx, ProjectPanel::new);
    cx.run_until_parked();
    let messages = Rc::new(RefCell::new(Vec::new()));
    let seen = messages.clone();
    panel.update(&mut cx, |panel, cx| {
        cx.subscribe(&panel.project, move |_, _, event, _| {
            if let project::Event::Toast { message, .. } = event {
                seen.borrow_mut().push(message.clone());
            }
        })
        .detach()
    });
    (panel, messages, cx)
}

async fn act(
    action: Do,
    base: &Path,
    fs: &FakeFs,
    panel: &Entity<ProjectPanel>,
    cx: &mut VisualTestContext,
) {
    match action {
        Do::Rename(path, to) => rename(panel, path, to, cx).await.unwrap(),
        Do::RenameToANameJustTaken(path, to) => {
            fs.pause_events();
            let taken = base.join(path).with_file_name(to);
            fs.write(&taken, b"Other").await.unwrap();
            assert!(rename(panel, path, to, cx).await.is_err());
            fs.unpause_events_and_flush();
        }
        Do::Drag(path, onto) => drag_entries_onto(panel, &[path], onto, false, cx),
        Do::CutAndPaste(path, onto) => {
            select_path(panel, path, cx);
            panel.update_in(cx, |panel, window, cx| panel.cut(&Cut, window, cx));
            select_path(panel, onto, cx);
            panel.update_in(cx, |panel, window, cx| panel.paste(&Paste, window, cx));
        }
        Do::CopyAndPaste(path, onto) => {
            select_path(panel, path, cx);
            panel.update_in(cx, |panel, window, cx| panel.copy(&Copy, window, cx));
            select_path(panel, onto, cx);
            panel.update_in(cx, |panel, window, cx| panel.paste(&Paste, window, cx));
        }
        Do::Duplicate(path) => {
            select_path(panel, path, cx);
            panel.update_in(cx, |panel, window, cx| {
                panel.duplicate(&Duplicate, window, cx)
            });
        }
        Do::Undo => panel.update_in(cx, |panel, window, cx| panel.undo(&Undo, window, cx)),
        Do::Redo => panel.update_in(cx, |panel, window, cx| panel.redo(&Redo, window, cx)),
        Do::Write(path, text) => fs.write(&base.join(path), text.as_bytes()).await.unwrap(),
    }
    cx.run_until_parked();
}

async fn rename(
    panel: &Entity<ProjectPanel>,
    path: &str,
    to: &str,
    cx: &mut VisualTestContext,
) -> anyhow::Result<()> {
    select_path(panel, path, cx);
    panel.update_in(cx, |panel, window, cx| panel.rename(&Rename, window, cx));
    cx.run_until_parked();
    panel
        .update_in(cx, |panel, window, cx| {
            panel
                .filename_editor
                .update(cx, |editor, cx| editor.set_text(to, window, cx));
            panel.confirm_edit(true, window, cx).expect("a new name")
        })
        .await
}
