//! A note gets another name, and the links to it follow. With real files, as the names of a vault
//! are read from the disk.

use super::*;
use futures::StreamExt as _;
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
};

/// Renames `Old.md` to `New.md`.
async fn rename(
    workspace: &Entity<Workspace>,
    answers: &[&str],
    cx: &mut VisualTestContext,
) -> Option<String> {
    rename_file(workspace, ("Old.md", "New.md"), answers, cx).await
}

/// Renames a file, answering what is asked on the way. The answer is the refusal, if there was one.
async fn rename_file(
    workspace: &Entity<Workspace>,
    (from, to): (&str, &str),
    answers: &[&str],
    cx: &mut VisualTestContext,
) -> Option<String> {
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    cx.update(|window, _| window.activate_window());
    let renamed = project.update(cx, |project, cx| {
        let worktree = project.visible_worktrees(cx).next().unwrap().read(cx).id();
        let entry = project
            .entry_for_path(&(worktree, rel_path(from)).into(), cx)
            .unwrap()
            .id;
        project.rename_entry(entry, (worktree, rel_path(to)).into(), cx)
    });
    for answer in answers {
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "nothing asks for {answer}");
        cx.simulate_prompt_answer(answer);
    }
    let refused = renamed.await.err().map(|error| error.to_string());
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    refused
}

async fn open_reader(
    cx: &mut TestAppContext,
) -> (
    TempTree,
    TempTree,
    Entity<Workspace>,
    Entity<Editor>,
    VisualTestContext,
) {
    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({
        "Old.md": "old\n",
        "Old.study": "{}",
        "Reader.md": "see [[Old]]\n\nmore\n",
    }));
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let fs = RealFs::new(None, cx.executor());
    let (workspace, editor, cx) = open_window(fs, folder.path(), "Reader.md", cx).await;
    (folder, kept, workspace, editor, cx)
}

#[gpui::test]
async fn test_links_follow_a_rename(cx: &mut TestAppContext) {
    let (folder, _kept, workspace, editor, mut cx) = open_reader(cx).await;
    let cx = &mut cx;
    let read = |file: &str| fs::read_to_string(folder.path().join(file)).ok();

    assert_eq!(rename(&workspace, &[], cx).await, None);
    assert_eq!(read("Reader.md").as_deref(), Some("see [[New]]\n\nmore\n"));
    assert_eq!(page(&editor, cx), "see [[New]]\n\nmore\n");
    assert_eq!(read("New.md").as_deref(), Some("old\n"));
    assert_eq!(read("New.study").as_deref(), Some("{}"));
    assert_eq!(read("Old.md"), None);
}

#[gpui::test]
async fn test_unsaved_words_are_asked_about_before_a_rename(cx: &mut TestAppContext) {
    let (folder, _kept, workspace, editor, mut cx) = open_reader(cx).await;
    let cx = &mut cx;
    let read = |file: &str| fs::read_to_string(folder.path().join(file)).ok();
    write(&editor, "more", "mine", cx);

    let refused = rename(&workspace, &["Don't rename"], cx).await;
    assert_eq!(refused.as_deref(), Some("Nothing was renamed."));
    assert_eq!(read("Reader.md").as_deref(), Some("see [[Old]]\n\nmore\n"));
    assert_eq!(read("Old.md").as_deref(), Some("old\n"));

    assert_eq!(rename(&workspace, &["Save and rename"], cx).await, None);
    assert_eq!(read("Reader.md").as_deref(), Some("see [[New]]\n\nmine\n"));
    assert_eq!(read("New.md").as_deref(), Some("old\n"));
}

/// The formula is in the page of the book and not yet in its file. The Line reads the page.
#[gpui::test]
async fn test_a_formula_book_in_use_keeps_its_name(cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({
        "Formulas.md": "# Heat\n",
        "Reader.md": "$$\nq = -\\lambda \\frac{dT}{dx}\n$$\n",
    }));
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let fs = RealFs::new(None, cx.executor());
    let (workspace, _reader, mut cx) = open_window(fs, folder.path(), "Reader.md", cx).await;
    let cx = &mut cx;
    let book = workspace
        .update_in(cx, |workspace, window, cx| {
            let project = workspace.project().read(cx);
            let worktree = project.worktrees(cx).next().unwrap().read(cx).id();
            let path = (worktree, rel_path("Formulas.md"));
            workspace.open_path(path, None, true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    let formula = "Heat\n\n$$\nq = -\\lambda \\frac{dT}{dx}\n$$";
    write(&book, "Heat", formula, cx);

    let refused = rename_file(&workspace, ("Formulas.md", "Heat.md"), &[], cx).await;
    let sentence = "“Reader” would no longer find its formulas in “Formulas”.";
    assert_eq!(refused.as_deref(), Some(sentence));
    assert!(folder.path().join("Formulas.md").is_file());
}

/// A vault with real files and the hook of the app, open on `Reader.md`.
async fn open_vault(
    files: serde_json::Value,
    cx: &mut TestAppContext,
) -> (TempTree, TempTree, Entity<Workspace>, VisualTestContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(files);
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let fs = RealFs::new(None, cx.executor());
    let (workspace, _reader, cx) = open_window(fs, folder.path(), "Reader.md", cx).await;
    (folder, kept, workspace, cx)
}

/// Where a click leads from each link of a note, in the order of the links.
async fn clicked(
    workspace: &Entity<Workspace>,
    folder: &Path,
    note: &str,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let editor = workspace
        .update_in(cx, |workspace, window, cx| {
            let project = workspace.project().read(cx);
            let worktree = project.worktrees(cx).next().unwrap().read(cx).id();
            workspace.open_path((worktree, rel_path(note)), None, true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    let words = page(&editor, cx);
    let mut targets = Vec::new();
    for link in suzuri_note_text::destinations(&words) {
        let written = words[link.range].to_string();
        let link = match link.written {
            suzuri_note_text::Written::Wiki => markdown_live_preview::LinkedFile::Note(written),
            _ => markdown_live_preview::LinkedFile::File(written),
        };
        let found = cx
            .update(|_, cx| markdown_live_preview::find_linked_file(&editor, link, cx))
            .await;
        let found = found.and_then(|path| Some(path.strip_prefix(folder).ok()?.to_path_buf()));
        targets.push(found.unwrap_or_default().to_string_lossy().into_owned());
    }
    targets
}

/// Opens `note` in the folder that holds it, and says where each link of its page leads and what
/// the page holds.
async fn opened_targets(
    workspace: &Entity<Workspace>,
    folder: &Path,
    note: &str,
    cx: &mut VisualTestContext,
) -> (Vec<String>, String) {
    let editor = workspace
        .update_in(cx, |workspace, window, cx| {
            let project = workspace.project().read(cx);
            let path = project
                .find_project_path(folder.join(note), cx)
                .expect("the note is in an open folder");
            workspace.open_path(path, None, true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    let words = page(&editor, cx);
    let mut targets = Vec::new();
    for link in suzuri_note_text::destinations(&words) {
        let written = words[link.range].to_string();
        let link = match link.written {
            suzuri_note_text::Written::Wiki => markdown_live_preview::LinkedFile::Note(written),
            _ => markdown_live_preview::LinkedFile::File(written),
        };
        let found = cx
            .update(|_, cx| markdown_live_preview::find_linked_file(&editor, link, cx))
            .await;
        let found = found.and_then(|path| Some(path.strip_prefix(folder).ok()?.to_path_buf()));
        targets.push(found.unwrap_or_default().to_string_lossy().into_owned());
    }
    (targets, words)
}

/// Moves `from` to `to` through the app's rename action, from one open folder to another.
async fn move_across_folders(
    workspace: &Entity<Workspace>,
    folder: &Path,
    from: &str,
    to: &str,
    cx: &mut VisualTestContext,
) {
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let renamed = project.update(cx, |project, cx| {
        let source = project
            .find_project_path(folder.join(from), cx)
            .expect("the note to move is in an open folder");
        let entry = project
            .entry_for_path(&source, cx)
            .expect("the note to move is listed")
            .id;
        let destination = project
            .find_project_path(folder.join(to), cx)
            .expect("the destination is in an open folder");
        project.rename_entry(entry, destination, cx)
    });
    renamed.await.expect("the move should succeed");
    cx.run_until_parked();
}

/// Two sibling folders of one vault are opened, in this order. The reader moves from `two` to
/// `one`. A later duplicate beside it takes no ordinary Markdown link from the original note.
async fn moved_reader_and_later_duplicate(
    first_root: &str,
    second_root: &str,
    cx: &mut TestAppContext,
) {
    let original = "original in two\n";
    let duplicate = "duplicate in one\n";
    let files = json!({
        ".obsidian": {},
        "one": {
            "sub": {
                "Anchor.md": "anchor in one\n",
                "Control.md": "[c](Notes.md)\n",
                "Direct.md": "[d](../../two/sub/Flow/Notes.md)\n",
                "Flow": {},
            },
        },
        "two": {
            "sub": {
                "R.md": "[t](sub/Flow/Notes.md)\n",
                "Flow": { "Notes.md": original },
            },
        },
    });
    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(files);
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let real_fs = RealFs::new(None, cx.executor());
    let first = folder.path().join(first_root);
    let first_note = if first_root == "one" {
        "sub/Anchor.md"
    } else {
        "sub/R.md"
    };
    let (workspace, _opened, mut cx) = open_window(real_fs, &first, first_note, cx).await;
    let cx = &mut cx;
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let second = folder.path().join(second_root);
    project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(&second, true, cx)
        })
        .await
        .unwrap();
    cx.run_until_parked();
    let label = format!("{first_root} opened before {second_root}");

    let reader_before = "two/sub/R.md";
    let reader_after = "one/sub/R.md";
    let original_file = folder.path().join("two/sub/Flow/Notes.md");
    let duplicate_file = folder.path().join("one/sub/Flow/Notes.md");

    let (before_targets, before_page) =
        opened_targets(&workspace, folder.path(), reader_before, cx).await;
    let before_disk = fs::read_to_string(folder.path().join(reader_before)).unwrap();
    assert_eq!(
        before_page, before_disk,
        "{label}: the open reader before the move"
    );
    assert_eq!(
        before_targets,
        ["two/sub/Flow/Notes.md"],
        "{label}: before the move, reader disk {before_disk:?}"
    );
    assert_eq!(
        fs::read_to_string(&original_file).unwrap(),
        original,
        "{label}: the original target before the move"
    );

    move_across_folders(&workspace, folder.path(), reader_before, reader_after, cx).await;
    assert!(
        !folder.path().join(reader_before).exists(),
        "{label}: the reader stayed at {reader_before}"
    );
    let after_disk = fs::read_to_string(folder.path().join(reader_after))
        .unwrap_or_else(|error| panic!("{label}: the reader did not arrive: {error}"));
    let (after_targets, after_page) =
        opened_targets(&workspace, folder.path(), reader_after, cx).await;
    assert_eq!(
        after_page, after_disk,
        "{label}: the open reader after the move"
    );
    assert_eq!(
        after_targets,
        ["two/sub/Flow/Notes.md"],
        "{label}: after the move, reader disk {after_disk:?}"
    );
    assert_eq!(
        fs::read_to_string(&original_file).unwrap(),
        original,
        "{label}: the original target after the move"
    );

    let made = project.update(cx, |project, cx| {
        let path = project
            .find_project_path(&duplicate_file, cx)
            .expect("the duplicate's folder is open");
        project.create_entry(path, false, cx)
    });
    made.await.expect("the duplicate should be made");
    fs::write(&duplicate_file, duplicate).expect("the duplicate should have its own words");
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(&duplicate_file).unwrap(),
        duplicate,
        "{label}: the duplicate on disk"
    );

    // The first lookup asks for the name again and starts a new scan. Let the scan finish; the
    // control link then proves the fresh index holds the duplicate before the reader asks again.
    let (immediate, _) = opened_targets(&workspace, folder.path(), reader_after, cx).await;
    assert_eq!(fs::read_to_string(&original_file).unwrap(), original);
    assert_ne!(
        fs::canonicalize(&original_file).unwrap(),
        fs::canonicalize(&duplicate_file).unwrap()
    );
    cx.run_until_parked();
    let (control_targets, _) =
        opened_targets(&workspace, folder.path(), "one/sub/Control.md", cx).await;
    assert_eq!(
        control_targets,
        ["one/sub/Flow/Notes.md"],
        "{label}: a fresh scan did not see the duplicate; the control link reached {control_targets:?}"
    );
    let (fresh_targets, fresh_page) =
        opened_targets(&workspace, folder.path(), reader_after, cx).await;
    assert_eq!(
        fresh_page, after_disk,
        "{label}: the open reader after the duplicate appeared"
    );
    let (direct, _) = opened_targets(&workspace, folder.path(), "one/sub/Direct.md", cx).await;
    assert_eq!(direct, ["two/sub/Flow/Notes.md"]);
    let opened = fresh_targets
        .first()
        .map(String::as_str)
        .unwrap_or("<no target>");
    let opened_words = fresh_targets
        .first()
        .and_then(|path| fs::read_to_string(folder.path().join(path)).ok())
        .unwrap_or_default();
    assert_eq!(
        fresh_targets,
        ["two/sub/Flow/Notes.md"],
        "{label}: before and after move {after_targets:?} ({original:?}), reader disk {after_disk:?}, first lookup with duplicate {immediate:?}, direct control {direct:?}, fresh resolver selected {opened:?} ({opened_words:?}), not two/sub/Flow/Notes.md ({original:?})"
    );
}

#[gpui::test]
async fn test_a_later_duplicate_takes_no_ordinary_link_from_a_moved_reader_one_first(
    cx: &mut TestAppContext,
) {
    moved_reader_and_later_duplicate("one", "two", cx).await;
}

#[gpui::test]
async fn test_a_later_duplicate_takes_no_ordinary_link_from_a_moved_reader_two_first(
    cx: &mut TestAppContext,
) {
    moved_reader_and_later_duplicate("two", "one", cx).await;
}

/// The list of files starts a rename for each thing that is dragged, all at once.
async fn drag(
    workspace: &Entity<Workspace>,
    names: &[&str],
    into: &str,
    cx: &mut VisualTestContext,
) {
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let renamed = project.update(cx, |project, cx| {
        let worktree = project.visible_worktrees(cx).next().unwrap().read(cx).id();
        names
            .iter()
            .map(|name| {
                let entry = project
                    .entry_for_path(&(worktree, rel_path(name)).into(), cx)
                    .unwrap()
                    .id;
                let to = format!("{into}/{name}");
                project.rename_entry(entry, (worktree, rel_path(&to)).into(), cx)
            })
            .collect::<Vec<_>>()
    });
    for renamed in renamed {
        renamed.await.unwrap();
    }
    cx.run_until_parked();
}

/// Three notes that link to one another are dragged into a folder. `others` are further files of the
/// vault.
async fn drag_three_together(others: serde_json::Value, reader: &str, cx: &mut TestAppContext) {
    let mut files = json!({
        "One.md": "[[Two]] [t](Three.md)\n",
        "Two.md": "[t](One.md)\n",
        "Three.md": "[[One]]\n",
        "Reader.md": "[a](One.md) [b](Two.md) [c](Three.md)\n",
        "sub": {},
    });
    files
        .as_object_mut()
        .unwrap()
        .extend(others.as_object().unwrap().clone());
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let cx = &mut cx;
    drag(&workspace, &["One.md", "Two.md", "Three.md"], "sub", cx).await;
    let written = fs::read_to_string(folder.path().join("Reader.md")).unwrap();
    assert_eq!(written, reader);
    // Which of them moved first decides how the moved notes are spelled, not where they lead.
    for (note, targets) in [
        (
            "Reader.md",
            &["sub/One.md", "sub/Two.md", "sub/Three.md"][..],
        ),
        ("sub/One.md", &["sub/Two.md", "sub/Three.md"]),
        ("sub/Two.md", &["sub/One.md"]),
        ("sub/Three.md", &["sub/One.md"]),
    ] {
        let found = clicked(&workspace, folder.path(), note, cx).await;
        assert_eq!(found, targets, "{note}");
    }
}

#[gpui::test]
async fn test_files_dragged_together_all_arrive(cx: &mut TestAppContext) {
    // Each name is the only one of its kind, so a bare link still finds its file.
    let kept = "[a](One.md) [b](Two.md) [c](Three.md)\n";
    drag_three_together(json!({}), kept, cx).await;
}

#[gpui::test]
async fn test_dragged_files_keep_their_links_beside_files_of_their_names(cx: &mut TestAppContext) {
    let others = json!({ "a": { "One.md": "", "Two.md": "", "Three.md": "" } });
    let rewritten = "[a](sub/One.md) [b](sub/Two.md) [c](sub/Three.md)\n";
    drag_three_together(others, rewritten, cx).await;
}

/// A moved folder is listed before the notes in it. The next rename must see them, also when it
/// follows at once.
async fn move_two_folders(one_by_one: bool, cx: &mut TestAppContext) {
    let files = json!({
        "Heat": { "Notes.md": "heat [[Flow/Notes]]\n" },
        "Flow": { "Notes.md": "flow [[Heat/Notes]]\n" },
        "Stress": { "Notes.md": "stress [[Heat/Notes]] [[Flow/Notes]]\n" },
        "Archive": {},
        "Reader.md": "[[Heat/Notes]] [[Flow/Notes]] [[Stress/Notes]]\n",
    });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let cx = &mut cx;
    if one_by_one {
        drag(&workspace, &["Heat"], "Archive", cx).await;
        drag(&workspace, &["Flow"], "Archive", cx).await;
    } else {
        drag(&workspace, &["Heat", "Flow"], "Archive", cx).await;
    }
    let found = clicked(&workspace, folder.path(), "Reader.md", cx).await;
    let wanted = [
        "Archive/Heat/Notes.md",
        "Archive/Flow/Notes.md",
        "Stress/Notes.md",
    ];
    assert_eq!(found, wanted);
}

#[gpui::test]
async fn test_folders_dragged_together_keep_their_links(cx: &mut TestAppContext) {
    move_two_folders(false, cx).await;
}

#[gpui::test]
async fn test_folders_moved_one_after_another_keep_their_links(cx: &mut TestAppContext) {
    move_two_folders(true, cx).await;
}

/// A link with a folder in it, after the folder was moved and moved back, and then another note of
/// the name is made. Without the moves the new note takes nothing.
#[gpui::test]
async fn test_a_folder_moved_and_moved_back_leaves_no_loose_link(cx: &mut TestAppContext) {
    let start = "[[Flow/Notes]]\n";
    let files = json!({
        "Flow": { "Notes.md": "flow\n" },
        "Heat": { "Notes.md": "heat\n" },
        "Algebra": {},
        "sub": {},
        "Reader.md": start,
    });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let cx = &mut cx;
    drag(&workspace, &["Flow"], "sub", cx).await;
    let refused = rename_file(&workspace, ("sub/Flow", "Flow"), &[], cx).await;
    assert_eq!(refused, None);
    let reader = fs::read_to_string(folder.path().join("Reader.md")).unwrap();
    assert_eq!(reader, start);
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let made = project.update(cx, |project, cx| {
        let worktree = project.visible_worktrees(cx).next().unwrap().read(cx).id();
        project.create_entry((worktree, rel_path("Algebra/Notes.md")), false, cx)
    });
    made.await.unwrap();
    cx.run_until_parked();
    let found = clicked(&workspace, folder.path(), "Reader.md", cx).await;
    assert_eq!(found, ["Flow/Notes.md"]);
}

/// The app writes the links of a note. The notes server, which would write them too, is not asked.
#[gpui::test]
async fn test_f2_on_a_link_leaves_the_writing_to_the_app(cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    cx.update(markdown_live_preview::init);
    let folder = TempTree::new(json!({ "Old.md": "old\n", "Reader.md": "see [[Old]]\n" }));
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let fs = RealFs::new(None, cx.executor());
    let (workspace, editor, mut cx) = open_window(fs, folder.path(), "Reader.md", cx).await;
    let cx = &mut cx;
    let asked = Arc::new(AtomicUsize::new(0));
    let languages = workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).languages().clone()
    });
    let renames = lsp::FileOperationRegistrationOptions {
        filters: vec![lsp::FileOperationFilter {
            scheme: Some("file".into()),
            pattern: lsp::FileOperationPattern {
                glob: "**/*".into(),
                matches: None,
                options: None,
            },
        }],
    };
    let mut servers = languages.register_fake_lsp(
        "Markdown",
        language::FakeLspAdapter {
            name: "markdown-oxide",
            capabilities: lsp::ServerCapabilities {
                workspace: Some(lsp::WorkspaceServerCapabilities {
                    workspace_folders: None,
                    file_operations: Some(lsp::WorkspaceFileOperationsServerCapabilities {
                        will_rename: Some(renames),
                        ..Default::default()
                    }),
                }),
                ..Default::default()
            },
            initializer: Some(Box::new({
                let asked = asked.clone();
                move |server| {
                    let asked = asked.clone();
                    server.set_request_handler::<lsp::request::WillRenameFiles, _, _>(
                        move |_, _| {
                            asked.fetch_add(1, Ordering::SeqCst);
                            async { Ok(None) }
                        },
                    );
                }
            })),
            ..Default::default()
        },
    );
    languages.add(language::markdown_lang());
    let _server = servers.next().await.unwrap();
    cx.run_until_parked();

    let pressed = editor.update_in(cx, |editor, window, cx| {
        let place = editor::MultiBufferOffset(editor.text(cx).find("Old").unwrap());
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([place..place])
        });
        editor.rename(&editor::actions::Rename, window, cx)
    });
    pressed.unwrap().await.unwrap();
    cx.run_until_parked();
    let entered = editor.update_in(cx, |editor, window, cx| {
        let field = editor.pending_rename().unwrap().editor.clone();
        field.update(cx, |field, cx| field.set_text("New", window, cx));
        editor.confirm_rename(&editor::actions::ConfirmRename, window, cx)
    });
    entered.unwrap().await.unwrap();
    cx.run_until_parked();
    let reader = fs::read_to_string(folder.path().join("Reader.md")).unwrap();
    assert_eq!(reader, "see [[New]]\n");
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

/// Two folders are opened, each with a note and a picture of the same names. What is moved in one
/// takes no link of the other, and what arrives takes none either.
#[gpui::test]
async fn test_a_move_in_one_opened_folder_leaves_the_links_of_another(cx: &mut TestAppContext) {
    let start = "[t](Flow/Notes.md) ![[img/pic.png]]\n";
    let files = json!({
        "one": {
            "Week 1": { "Reader.md": start },
            "Flow": { "Notes.md": "one\n" },
            "img": { "pic.png": "one" },
        },
        "two": {
            "Flow": { "Notes.md": "two\n" },
            "img": { "pic.png": "two" },
            "sub": {},
        },
    });
    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(files);
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let fs = RealFs::new(None, cx.executor());
    let one = folder.path().join("one");
    let (workspace, _reader, mut cx) = open_window(fs, &one, "Week 1/Reader.md", cx).await;
    let cx = &mut cx;
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let two = folder.path().join("two");
    let (worktree, _) = project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(&two, true, cx)
        })
        .await
        .unwrap();
    cx.run_until_parked();
    let two = worktree.read_with(cx, |worktree, _| worktree.id());
    for name in ["Flow", "img"] {
        let moved = project.update(cx, |project, cx| {
            let entry = project
                .entry_for_path(&(two, rel_path(name)).into(), cx)
                .unwrap()
                .id;
            let to = format!("sub/{name}");
            project.rename_entry(entry, (two, rel_path(&to)).into(), cx)
        });
        moved.await.unwrap();
        cx.run_until_parked();
        let reader = fs::read_to_string(folder.path().join("one/Week 1/Reader.md")).unwrap();
        assert_eq!(reader, start, "{name}");
    }
}

/// A mark at the start of a file and a lone return are not on its page.
#[gpui::test]
async fn test_links_follow_in_files_of_other_forms(cx: &mut TestAppContext) {
    let files = json!({
        "Old.md": "old\n",
        "Marked.md": "\u{feff}see [[Old]]\n",
        "Windows.md": "see [[Old]]\r\nmore\r\n",
        "Reader.md": "a\rsee [[Old]]\r\nmore\n",
    });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    assert_eq!(rename(&workspace, &[], &mut cx).await, None);
    let read = |file: &str| fs::read_to_string(folder.path().join(file)).unwrap();
    assert!(
        read("Marked.md").starts_with('\u{feff}'),
        "the mark is kept"
    );
    assert!(
        read("Marked.md").contains("see [[New]]"),
        "{:?}",
        read("Marked.md")
    );
    assert!(
        read("Reader.md").contains("see [[New]]"),
        "{:?}",
        read("Reader.md")
    );
    assert_eq!(read("Windows.md"), "see [[New]]\r\nmore\r\n");
}

/// Out of a hidden folder a file can be found by its name, and could take a link that led to
/// another one of that name.
#[gpui::test]
async fn test_a_file_that_comes_out_of_hiding_takes_no_link(cx: &mut TestAppContext) {
    let files = json!({
        ".drafts": { "Notes.md": "new\n" },
        ".pics": { "pic.png": "new" },
        "b": { "Heat": { "Notes.md": "old\n", "pic.png": "old" } },
        "Reader.md": "[t](Notes.md) ![](pic.png)\n",
        "out": {},
    });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let cx = &mut cx;
    for (from, to) in [(".drafts", "drafts"), (".pics/pic.png", "out/pic.png")] {
        assert_eq!(rename_file(&workspace, (from, to), &[], cx).await, None);
    }
    let read = fs::read_to_string(folder.path().join("Reader.md")).unwrap();
    assert_eq!(read, "[t](b/Heat/Notes.md) ![](b/Heat/pic.png)\n");
}

/// Cut short between the move of a note and the move of its list, which has words to change.
#[gpui::test]
async fn test_a_list_left_behind_is_moved_and_then_written(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let real_fs = RealFs::new(None, cx.executor());
    let folder = TempTree::new(json!({ "Old.md": "old\n", "Old.study": "{}" }));
    let root = folder.path().to_path_buf();
    let moved = suzuri_note_text::Move {
        from: root.join("Old.md"),
        to: root.join("New.md"),
    };
    let write = suzuri_note_text::Write {
        path: root.join("New.study"),
        before: "{}".into(),
        after: "{\"beside\": []}".into(),
    };
    let record =
        crate::rename_record::Record::new(real_fs.as_ref(), &moved, root.clone(), &[write])
            .await
            .unwrap();
    fs::rename(root.join("Old.md"), root.join("New.md")).unwrap();
    let told = record.finish(real_fs.as_ref()).await;
    assert_eq!(told.as_deref(), Some("The rename of “Old” was finished."));
    let list = fs::read_to_string(root.join("New.study")).ok();
    assert_eq!(list.as_deref(), Some("{\"beside\": []}"));
}

/// A rename of `Old.md` that was cut short: what had happened by then, and what the next start finds
/// and says.
#[gpui::test]
async fn test_a_rename_that_was_cut_short_is_finished_or_told(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let real_fs = RealFs::new(None, cx.executor());
    let finished = "The rename of “Old” was finished.";
    let not_finished = "The rename of “Old” was not finished. Still to change by hand: “Reader”.";
    type Words = &'static [(&'static str, &'static str)];
    for (moves, writes, said, reader, list) in [
        // Cut short right after the move.
        (
            &[("Old.md", "New.md")][..],
            &[] as Words,
            Some(finished),
            "[[New]]\n",
            "New.study",
        ),
        // Before the move.
        (&[], &[], None, "[[Old]]\n", "Old.study"),
        // After the last write.
        (
            &[("Old.md", "New.md"), ("Old.study", "New.study")],
            &[("Reader.md", "[[New]]\n")],
            None,
            "[[New]]\n",
            "New.study",
        ),
        // The page was changed since.
        (
            &[("Old.md", "New.md")],
            &[("Reader.md", "mine\n")],
            Some(not_finished),
            "mine\n",
            "New.study",
        ),
        // A new file under the old name, and one that would draw the new links to itself.
        (
            &[("Old.md", "New.md")],
            &[("Old.md", "another\n")],
            Some(not_finished),
            "[[Old]]\n",
            "Old.study",
        ),
        (
            &[("Old.md", "New.md")],
            &[("sub/New.md", "another\n")],
            Some(not_finished),
            "[[Old]]\n",
            "Old.study",
        ),
    ] {
        let folder = TempTree::new(json!({
            "Old.md": "old\n",
            "Old.study": "{}",
            "Reader.md": "[[Old]]\n",
            "sub": {},
        }));
        let root = folder.path().to_path_buf();
        let moved = suzuri_note_text::Move {
            from: root.join("Old.md"),
            to: root.join("New.md"),
        };
        let write = suzuri_note_text::Write {
            path: root.join("Reader.md"),
            before: "[[Old]]\n".into(),
            after: "[[New]]\n".into(),
        };
        let record =
            crate::rename_record::Record::new(real_fs.as_ref(), &moved, root.clone(), &[write])
                .await
                .unwrap();
        for (from, to) in moves {
            fs::rename(root.join(from), root.join(to)).unwrap();
        }
        for (file, words) in writes {
            fs::write(root.join(file), words).unwrap();
        }
        let told = record.finish(real_fs.as_ref()).await;
        assert_eq!(told.as_deref(), said, "{moves:?} {writes:?}");
        let read = fs::read_to_string(root.join("Reader.md")).unwrap();
        assert_eq!(read, reader, "{moves:?} {writes:?}");
        assert!(root.join(list).is_file(), "{moves:?} {writes:?}: {list}");
    }
}

const MOVED_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><rect width=\"40\" height=\"20\" fill=\"#112233\"/></svg>\n";
const LATER_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><rect width=\"40\" height=\"20\" fill=\"#bb4400\"/></svg>\n";

// One blue and one orange pixel.
const MOVED_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 16, 84, 50, 6, 0, 0, 174,
    0, 103, 21, 30, 161, 95, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
const LATER_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 216, 237, 194, 0, 0, 2,
    189, 1, 0, 19, 59, 4, 95, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn open_pictures_init(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        markdown_live_preview::init(cx);
        assets::Assets.load_test_fonts(cx);
    });
}

/// A real vault on disk with live preview drawing its notes, open on one note.
async fn open_picture_vault(
    folder: &Path,
    roots: &[&str],
    note: &str,
    cx: &mut TestAppContext,
) -> (
    TempTree,
    Entity<Workspace>,
    Entity<Editor>,
    VisualTestContext,
) {
    open_pictures_init(cx);
    cx.executor().allow_parking();
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let fs = RealFs::new(None, cx.executor());
    let root_paths: Vec<PathBuf> = roots
        .iter()
        .map(|root| {
            if root.is_empty() {
                folder.to_path_buf()
            } else {
                folder.join(root)
            }
        })
        .collect();
    let project = Project::test(fs, root_paths.iter().map(PathBuf::as_path), cx).await;
    assert_eq!(
        project.read_with(cx, |project, cx| project.visible_worktrees(cx).count()),
        roots.len()
    );
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let workspace = window
        .read_with(&cx, |multi_workspace, _| {
            multi_workspace.workspace().clone()
        })
        .unwrap();
    let editor = workspace
        .update_in(&mut cx, |workspace, window, cx| {
            let path = project_path_for(workspace.project().read(cx), &folder.join(note), cx);
            workspace.open_path(path, None, true, window, cx)
        })
        .await
        .expect("failed to open the note")
        .downcast::<Editor>()
        .expect("a note opens in an editor");
    let mut languages = Vec::new();
    for (name, grammar) in [
        ("markdown", tree_sitter_md::LANGUAGE.into()),
        ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE.into()),
    ] {
        let language = language::Language::new(grammars::load_config(name), Some(grammar))
            .with_queries(grammars::load_queries(name))
            .expect("the queries of Markdown");
        languages.push(Arc::new(language));
    }
    editor.update(&mut cx, |editor, cx| {
        let buffer = editor
            .buffer()
            .read(cx)
            .as_singleton()
            .expect("the note is one buffer");
        buffer.update(cx, |buffer, cx| {
            let registry = buffer.language_registry().expect("a language registry");
            languages
                .iter()
                .for_each(|language| registry.add(language.clone()));
            buffer.set_language(languages.first().cloned(), cx);
        });
    });
    cx.run_until_parked();
    cx.simulate_resize(gpui::size(gpui::px(1320.), gpui::px(800.)));
    (kept, workspace, editor, cx)
}

/// The project path of an absolute path, under the most specific opened folder
/// that holds it.
fn project_path_for(project: &Project, abs: &Path, cx: &App) -> project::ProjectPath {
    let worktree = project
        .visible_worktrees(cx)
        .filter(|worktree| {
            let tree = worktree.read(cx);
            let root: &Path = &tree.abs_path();
            abs.starts_with(root)
        })
        .max_by_key(|worktree| worktree.read(cx).abs_path().components().count())
        .expect("an opened folder holds this path");
    let tree = worktree.read(cx);
    let root: &Path = &tree.abs_path();
    let inside = abs.strip_prefix(root).expect("inside the opened folder");
    let inside = inside.to_string_lossy();
    project::ProjectPath {
        worktree_id: tree.id(),
        path: rel_path(inside.as_ref()).into(),
    }
}

/// Moves a folder with the app's own rename entry point, on the real disk.
async fn move_folder_with_app(
    workspace: &Entity<Workspace>,
    folder: &Path,
    from: &str,
    to: &str,
    cx: &mut VisualTestContext,
) {
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let from_abs = folder.join(from);
    let to_abs = folder.join(to);
    let (entry, to_path) = project.update(cx, |project, cx| {
        let from_path = project_path_for(project, &from_abs, cx);
        let to_path = project_path_for(project, &to_abs, cx);
        let entry = project
            .entry_for_path(&from_path, cx)
            .expect("the folder to move is listed")
            .id;
        (entry, to_path)
    });
    project
        .update(cx, |project, cx| project.rename_entry(entry, to_path, cx))
        .await
        .expect("the folder moves");
    cx.run_until_parked();
}

/// Makes a real file where the moved folder used to be, with other bytes, and
/// lets the project see it appear.
async fn put_later_picture(
    workspace: &Entity<Workspace>,
    folder: &Path,
    relative: &str,
    bytes: &[u8],
    cx: &mut VisualTestContext,
) {
    let abs = folder.join(relative);
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let path = project.read_with(cx, |project, cx| project_path_for(project, &abs, cx));
    project
        .update(cx, |project, cx| project.create_entry(path, false, cx))
        .await
        .expect("the old folder can be made again");
    fs::write(&abs, bytes).expect("the later picture is written to disk");
    cx.run_until_parked();
}

async fn picture_target(
    editor: &Entity<Editor>,
    note: &Path,
    cx: &mut VisualTestContext,
) -> (String, Option<PathBuf>, Option<Vec<u8>>, Vec<PathBuf>) {
    let words = page(editor, cx);
    assert_eq!(fs::read_to_string(note).unwrap(), words);
    let links = suzuri_note_text::destinations(&words);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].written, suzuri_note_text::Written::Embed);
    let link = markdown_live_preview::LinkedFile::File(links[0].target(&words));
    let found = cx
        .update(|_, cx| markdown_live_preview::find_linked_file(editor, link, cx))
        .await;
    let bytes = found.as_ref().and_then(|path| fs::read(path).ok());
    // figures_on_page exposes drawn SVGs only. PNGs use the same local file lookup.
    for _ in 0..6 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    let shown = cx.update(|_, cx| {
        markdown_live_preview::figures_on_page(editor, cx)
            .into_iter()
            .map(|figure| figure.file.to_path_buf())
            .collect()
    });
    (words, found, bytes, shown)
}

async fn check_moved_picture_embed(
    roots: &[&str],
    extension: &str,
    direct: bool,
    cx: &mut TestAppContext,
) {
    let svg = extension == "svg";
    let (original, duplicate) = if svg {
        (MOVED_SVG.as_bytes(), LATER_SVG.as_bytes())
    } else {
        (MOVED_PNG, LATER_PNG)
    };
    let folder = TempTree::new(json!({".obsidian": {}, "sub": {"notes": {}, "Flow": {}}}));
    let root = folder.path();
    let note = if direct { "sub/R.md" } else { "sub/notes/R.md" };
    let reader = root.join(note);
    let picture = format!("Flow/pic.{extension}");
    let old = root.join("sub").join(&picture);
    let moved = root.join(&picture);
    fs::write(&reader, format!("Intro\n\n![[{picture}]]\n\nEnd\n")).unwrap();
    fs::write(&old, original).unwrap();
    let (_kept, workspace, editor, mut live) = open_picture_vault(root, roots, note, cx).await;
    let before = picture_target(&editor, &reader, &mut live).await;
    move_folder_with_app(&workspace, root, "sub/Flow", "Flow", &mut live).await;
    assert!(!old.exists());
    assert_eq!(fs::read(&moved).unwrap(), original);
    let after = picture_target(&editor, &reader, &mut live).await;
    // A brand new app has neither the previous image nor the shared directory index.
    let mut after_app = cx.new_app();
    let (_kept_after, _workspace, reopened, mut fresh) =
        open_picture_vault(root, roots, note, &mut after_app).await;
    let settled = picture_target(&reopened, &reader, &mut fresh).await;
    put_later_picture(
        &workspace,
        root,
        &format!("sub/{picture}"),
        duplicate,
        &mut live,
    )
    .await;
    assert_ne!(
        fs::canonicalize(&moved).unwrap(),
        fs::canonicalize(&old).unwrap()
    );
    assert_eq!(fs::read(&moved).unwrap(), original);
    assert_eq!(fs::read(&old).unwrap(), duplicate);
    let later = picture_target(&editor, &reader, &mut live).await;
    let mut later_app = cx.new_app();
    let (_kept_later, _workspace, reopened, mut fresh) =
        open_picture_vault(root, roots, note, &mut later_app).await;
    let final_target = picture_target(&reopened, &reader, &mut fresh).await;
    let relative = if direct {
        format!("../{picture}")
    } else {
        format!("../../{picture}")
    };
    let control = fresh
        .update(|_, cx| {
            markdown_live_preview::find_linked_file(
                &reopened,
                markdown_live_preview::LinkedFile::File(relative.clone()),
                cx,
            )
        })
        .await;
    assert_eq!(control.as_ref(), Some(&moved));
    let mut report = format!("direct control {relative} selected {control:?}");
    for (stage, result) in [
        ("before", &before),
        ("moved live", &after),
        ("moved fresh", &settled),
        ("duplicate live", &later),
        ("duplicate fresh", &final_target),
    ] {
        let identity = match result.2.as_deref() {
            Some(data) if data == original => "original",
            Some(data) if data == duplicate => "duplicate",
            _ => "missing or unknown",
        };
        report.push_str(&format!(
            "\n{stage}: disk and page {:?}, resolved {:?}, bytes {identity}, drawn SVGs {:?}",
            result.0, result.1, result.3
        ));
    }
    for (result, expected) in [(&before, &old), (&settled, &moved), (&final_target, &moved)] {
        assert_eq!(result.1.as_ref(), Some(expected), "{report}");
        assert_eq!(result.2.as_deref(), Some(original), "{report}");
    }
    if svg {
        assert_eq!(before.3, [old], "{report}");
        assert_eq!(settled.3, [moved.clone()], "{report}");
        assert_eq!(final_target.3, [moved], "{report}");
    }
}

#[gpui::test]
async fn moved_picture_png(cx: &mut TestAppContext) {
    check_moved_picture_embed(&[""], "png", false, cx).await;
}

#[gpui::test]
async fn moved_picture_drawn_svg(cx: &mut TestAppContext) {
    check_moved_picture_embed(&[""], "svg", false, cx).await;
}

#[gpui::test]
async fn moved_picture_nested_roots(cx: &mut TestAppContext) {
    check_moved_picture_embed(&["sub", ""], "png", false, cx).await;
}

#[gpui::test]
async fn moved_picture_direct_control(cx: &mut TestAppContext) {
    check_moved_picture_embed(&[""], "png", true, cx).await;
}
