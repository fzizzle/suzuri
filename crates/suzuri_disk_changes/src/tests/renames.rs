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
async fn test_a_formula_book_in_use_is_asked_about(cx: &mut TestAppContext) {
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

    let kept = rename_file(
        &workspace,
        ("Formulas.md", "Heat.md"),
        &["Don't rename"],
        cx,
    )
    .await;
    assert_eq!(kept.as_deref(), Some("Nothing was renamed."));
    assert!(folder.path().join("Formulas.md").is_file());
}

#[gpui::test]
async fn test_explicit_book_keeps_its_folders_when_the_reader_moves(cx: &mut TestAppContext) {
    let start = "---\nbook: sub/Flow/Notes\n---\n\n$$\na = b\n$$\n";
    let files = json!({
        "sub": {
            "Flow": { "Notes.md": "Heat\n\n$$\na = b\n$$\n" },
            "Other.md": "---\nbook: Flow/Notes\n---\n",
        },
        "Flow": {},
        "Reader.md": start,
    });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let cx = &mut cx;
    drag(&workspace, &["Reader.md"], "sub", cx).await;
    assert_eq!(
        fs::read_to_string(folder.path().join("sub/Reader.md")).unwrap(),
        start
    );
    let other = "---\nbook: Flow/Notes\n---\n";
    assert_eq!(
        fs::read_to_string(folder.path().join("sub/Other.md")).unwrap(),
        other
    );
    let book = folder.path().join("sub/Flow/Notes.md");
    assert_eq!(
        fresh_book(&workspace, "sub/Reader.md", cx).await,
        Some(book.clone())
    );

    // A later note with the short suffix must not take the explicit path.
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let made = project.update(cx, |project, cx| {
        let worktree = project.visible_worktrees(cx).next().unwrap().read(cx).id();
        project.create_entry((worktree, rel_path("Flow/Notes.md")), false, cx)
    });
    made.await.unwrap();
    cx.run_until_parked();
    assert!(folder.path().join("Flow/Notes.md").is_file());
    // The fresh lookup sees the new note: the short suffix is now ambiguous.
    assert_eq!(
        fresh_line(&workspace, "sub/Reader.md", Some("Flow/Notes"), cx).await,
        None
    );
    assert_eq!(
        fs::read_to_string(folder.path().join("sub/Reader.md")).unwrap(),
        start
    );
    assert_eq!(
        fresh_book(&workspace, "sub/Reader.md", cx).await,
        Some(book)
    );
    assert_eq!(
        fs::read_to_string(folder.path().join("sub/Other.md")).unwrap(),
        other
    );
}

#[gpui::test]
async fn test_explicit_book_rewrites_with_the_most_folders_when_the_book_folder_moves(
    cx: &mut TestAppContext,
) {
    let start = "---\nbook: sub/in/Flow/Notes\n---\n\n$$\na = b\n$$\n";
    let wanted = "---\nbook: sub/Flow/Notes\n---\n\n$$\na = b\n$$\n";
    let files = json!({
        ".obsidian": { "app.json": "{}" },
        "sub": {
            "in": { "Flow": { "Notes.md": "Heat\n\n$$\na = b\n$$\n" } },
            "R.md": start,
        },
    });
    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(files);
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let fs = RealFs::new(None, cx.executor());
    let (workspace, _reader, mut cx) =
        open_window(fs, &folder.path().join("sub"), "R.md", cx).await;
    let cx = &mut cx;
    let refused = rename_file(&workspace, ("in/Flow", "Flow"), &[], cx).await;
    assert_eq!(refused, None);
    assert_eq!(
        fs::read_to_string(folder.path().join("sub/R.md")).unwrap(),
        wanted
    );
    let book = folder.path().join("sub/Flow/Notes.md");
    assert_eq!(fresh_book(&workspace, "R.md", cx).await, Some(book.clone()));

    // Recreate a note at the old path. The specific path still reaches the moved book.
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let made_dir = project.update(cx, |project, cx| {
        let worktree = project.visible_worktrees(cx).next().unwrap().read(cx).id();
        project.create_entry((worktree, rel_path("in/Flow")), true, cx)
    });
    made_dir.await.unwrap();
    cx.run_until_parked();
    let made = project.update(cx, |project, cx| {
        let worktree = project.visible_worktrees(cx).next().unwrap().read(cx).id();
        project.create_entry((worktree, rel_path("in/Flow/Notes.md")), false, cx)
    });
    made.await.unwrap();
    cx.run_until_parked();
    assert!(folder.path().join("sub/in/Flow/Notes.md").is_file());
    // The fresh lookup sees the new note: the short suffix is now ambiguous.
    assert_eq!(
        fresh_line(&workspace, "R.md", Some("Flow/Notes"), cx).await,
        None
    );
    assert_eq!(
        fs::read_to_string(folder.path().join("sub/R.md")).unwrap(),
        wanted
    );
    assert_eq!(fresh_book(&workspace, "R.md", cx).await, Some(book));
}

/// Two subjects have a book each, with the same formula. A book that keeps its subject is renamed
/// without a word. One that loses it is asked about, and the other book never takes over.
#[gpui::test]
async fn test_the_books_of_two_subjects_stay_apart(cx: &mut TestAppContext) {
    let formula = "$$\nq = -\\lambda \\frac{dT}{dx}\n$$\n";
    let book = format!("# Heat\n\n{formula}");
    let files = json!({
        "Reader.md": "x\n",
        "FLM_FormulaBook.md": book,
        "ML_FormulaBook.md": book,
        "FLM_Week1.md": formula,
        "ML_Week1.md": formula,
    });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let cx = &mut cx;
    let books_of_weeks = || {
        let notes = fs::read_dir(folder.path()).unwrap();
        let notes = notes.map(|note| note.unwrap().path()).collect::<Vec<_>>();
        let notes = notes.iter().map(PathBuf::as_path).collect::<Vec<_>>();
        ["FLM_Week1.md", "ML_Week1.md"].map(|week| {
            let book = suzuri_line::book_near_path(&folder.path().join(week), &notes);
            book.map(|book| book.file_name().unwrap().to_string_lossy().into_owned())
        })
    };
    let ml = || Some("ML_FormulaBook.md".to_string());

    let renamed = ("FLM_FormulaBook.md", "FLM_FormulaBook_2027.md");
    assert_eq!(rename_file(&workspace, renamed, &[], cx).await, None);
    let flm = Some("FLM_FormulaBook_2027.md".to_string());
    assert_eq!(books_of_weeks(), [flm.clone(), ml()]);

    let renamed = ("FLM_FormulaBook_2027.md", "Thermo_FormulaBook.md");
    let refused = rename_file(&workspace, renamed, &["Don't rename"], cx).await;
    assert_eq!(refused.as_deref(), Some("Nothing was renamed."));
    assert_eq!(books_of_weeks(), [flm, ml()]);
    let asked = rename_file(&workspace, renamed, &["Rename anyway"], cx).await;
    assert_eq!(asked, None);
    assert_eq!(books_of_weeks(), [None, ml()]);

    // A book that is one no longer leaves its subject without, and not with the other's.
    let renamed = ("Thermo_FormulaBook.md", "FLM_FormulaBook.md");
    assert_eq!(rename_file(&workspace, renamed, &[], cx).await, None);
    let renamed = ("FLM_FormulaBook.md", "FLM laws.md");
    let asked = rename_file(&workspace, renamed, &["Rename anyway"], cx).await;
    assert_eq!(asked, None);
    assert_eq!(books_of_weeks(), [None, ml()]);
    let week = fs::read_to_string(folder.path().join("FLM_Week1.md")).unwrap();
    assert_eq!(week, formula);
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

/// What the Line finds for `written` in `note`, or for its `book:` property when `None`, read
/// fresh from disk.
async fn fresh_line(
    workspace: &Entity<Workspace>,
    note: &str,
    written: Option<&str>,
    cx: &mut VisualTestContext,
) -> Option<PathBuf> {
    let editor = workspace
        .update_in(cx, |workspace, window, cx| {
            let project = workspace.project().read(cx);
            let worktree = project.visible_worktrees(cx).next().unwrap().read(cx).id();
            workspace.open_path((worktree, rel_path(note)), None, true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    let words = page(&editor, cx);
    let written = match written {
        Some(written) => written.to_string(),
        None => {
            let link = suzuri_note_text::destinations(&words)
                .into_iter()
                .find(|link| link.written == suzuri_note_text::Written::Property)?;
            link.target(&words)
        }
    };
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let worktree = project.read_with(cx, |project, cx| {
        project.visible_worktrees(cx).next().unwrap()
    });
    let full = worktree.read_with(cx, |worktree, _| worktree.absolutize(rel_path(note)));
    let files = cx.update(|_, cx| markdown_live_preview::link_files(&project, full.parent(), cx));
    let files = files.await;
    let notes = files.notes.iter().map(|(_, path)| path);
    suzuri_note_text::named_by_line(&written, &full, notes, |path| path.as_path()).cloned()
}

/// The book that the Line finds for the `book:` property of `note`, read fresh from disk.
async fn fresh_book(
    workspace: &Entity<Workspace>,
    note: &str,
    cx: &mut VisualTestContext,
) -> Option<PathBuf> {
    fresh_line(workspace, note, None, cx).await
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

const BOARD: &str = r#"{"nodes":[{"type":"file","file":"A.md"}]}"#;

#[gpui::test]
async fn test_f2_refused_move_leaves_the_card_alone(cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    cx.update(markdown_live_preview::init);
    let folder = TempTree::new(json!({ "A.md": "first note\n", "Map.canvas": BOARD }));
    let root = folder.path();
    if root.join("a.md").exists() {
        return; // This disk cannot hold both spellings.
    }
    fs::write(root.join("a.md"), "second note\n").unwrap();
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let fs = RealFs::new(None, cx.executor());
    let (_workspace, editor, mut cx) = open_window(fs, root, "A.md", cx).await;
    let pressed = editor.update_in(&mut cx, |editor, window, cx| {
        editor.rename(&editor::actions::Rename, window, cx)
    });
    pressed.unwrap().await.unwrap();
    cx.run_until_parked();
    let entered = editor.update_in(&mut cx, |editor, window, cx| {
        let field = editor.pending_rename().unwrap().editor.clone();
        field.update(cx, |field, cx| field.set_text("a", window, cx));
        editor.confirm_rename(&editor::actions::ConfirmRename, window, cx)
    });
    let refusal = entered.unwrap().await.unwrap_err();
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(root.join("A.md")).unwrap(),
        "first note\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("a.md")).unwrap(),
        "second note\n"
    );
    assert_eq!(fs::read_to_string(root.join("Map.canvas")).unwrap(), BOARD);
    assert_eq!(refusal.to_string(), "“a” already exists.");
}

#[gpui::test]
async fn test_a_card_follows_a_move_even_when_only_case_changes(cx: &mut TestAppContext) {
    let files = json!({ "A.md": "first\n", "Reader.md": "", "Map.canvas": BOARD });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let mut from = "A.md";
    for to in ["a.md", "New.md"] {
        assert_eq!(
            rename_file(&workspace, (from, to), &[], &mut cx).await,
            None
        );
        let root = folder.path();
        assert!(crate::rename_record::is_listed(&root.join(to)));
        assert!(!crate::rename_record::is_listed(&root.join(from)));
        assert_eq!(fs::read_to_string(root.join(to)).unwrap(), "first\n");
        assert_eq!(
            fs::read_to_string(root.join("Map.canvas")).unwrap(),
            BOARD.replace("A.md", to)
        );
        from = to;
    }
}

#[gpui::test]
async fn test_dropping_the_rename_wait_only_cancels_before_agreement(cx: &mut TestAppContext) {
    let (folder, kept, workspace, editor, mut cx) = open_reader(cx).await;
    let project = workspace.read_with(&cx, |workspace, _| workspace.project().clone());
    let start = |cx: &mut VisualTestContext| {
        project.update(cx, |project, cx| {
            let from = project
                .find_project_path(folder.path().join("Old.md"), cx)
                .unwrap();
            let entry = project.entry_for_path(&from, cx).unwrap().id;
            project.rename_entry(entry, (from.worktree_id, rel_path("New.md")).into(), cx)
        })
    };
    cx.update(|window, _| window.activate_window());
    write(&editor, "more", "mine", &mut cx);
    let waiting = start(&mut cx);
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    drop(waiting);
    cx.run_until_parked();
    cx.simulate_prompt_answer("Save and rename");
    cx.run_until_parked();
    assert!(folder.path().join("Old.md").exists());
    assert!(!folder.path().join("New.md").exists());

    // Drop the caller's task as soon as the project announces the move, before its callback.
    let waiting = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (sent, moved) = futures::channel::oneshot::channel();
    let _subscription = cx.update(|_, cx| {
        let waiting = waiting.clone();
        let mut sent = Some(sent);
        cx.subscribe(&project, move |_, event, _| {
            if let project::Event::EntryRenamed { .. } = event
                && let Some(sent) = sent.take()
            {
                assert!(waiting.borrow_mut().take().is_some());
                sent.send(()).unwrap();
            }
        })
    });
    *waiting.borrow_mut() = Some(start(&mut cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer("Save and rename");
    moved.await.unwrap();
    assert!(
        until(&cx, "the rename to finish", || !kept
            .path()
            .join("unfinished.json")
            .exists())
        .await
    );
    let reader = || fs::read_to_string(folder.path().join("Reader.md")).unwrap();
    assert_eq!(reader(), "see [[New]]\n\nmine\n");
    assert_eq!(
        rename_file(&workspace, ("New.md", "Last.md"), &[], &mut cx).await,
        None
    );
    assert_eq!(reader(), "see [[Last]]\n\nmine\n");
}

#[gpui::test]
async fn test_a_card_follows_a_move_that_waits_for_a_save(cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({ "A.md": "first\n", "Map.canvas": BOARD }));
    let root = folder.path();
    let kept = keep_elsewhere(cx);
    cx.update(|cx| {
        crate::rename_links::init(kept.path().join("unfinished.json"), cx);
        // Start a real save after agreement so the project's move has to wait for it.
        project::on_rename(
            |project, from, to, cx| {
                let ready = crate::rename_links::rename(project.clone(), from.clone(), to, cx);
                cx.spawn(async move |cx| {
                    let after = ready.await?;
                    project.update(cx, |project, cx| {
                        let path = project.find_project_path(&from, cx).unwrap();
                        let page = project.get_open_buffer(&path, cx).unwrap();
                        assert!(page.read(cx).is_dirty());
                        project.save_buffer(page.clone(), cx).detach_and_log_err(cx);
                        assert!(page.read(cx).is_being_saved());
                    });
                    Ok(after)
                })
            },
            cx,
        );
    });
    let disk = RealFs::new(None, cx.executor());
    let (workspace, editor, mut cx) = open_window(disk.clone(), root, "A.md", cx).await;
    write(&editor, "first", "saved", &mut cx);
    let before = disk.metadata(&root.join("A.md")).await.unwrap().unwrap();
    assert_eq!(
        rename_file(&workspace, ("A.md", "New.md"), &[], &mut cx).await,
        None
    );
    let after = disk.metadata(&root.join("New.md")).await.unwrap().unwrap();
    assert_ne!(before.inode, after.inode);
    assert_eq!(fs::read_to_string(root.join("New.md")).unwrap(), "saved\n");
    assert_eq!(
        fs::read_to_string(root.join("Map.canvas")).unwrap(),
        BOARD.replace("A.md", "New.md")
    );
}

#[gpui::test]
async fn test_a_card_follows_a_save_queued_during_a_move(cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({ "A.md": "first\n", "Map.canvas": BOARD }));
    let root = folder.path();
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let disk = RealFs::new(None, cx.executor());
    let (workspace, editor, mut cx) = open_window(disk.clone(), root, "A.md", cx).await;
    write(&editor, "first", "saved", &mut cx);
    let before = disk.metadata(&root.join("A.md")).await.unwrap().unwrap();
    let project = workspace.read_with(&cx, |workspace, _| workspace.project().clone());
    let page = cx.read(|cx| note_buffer(&editor, cx).unwrap());
    let (queued, save) = futures::channel::oneshot::channel();
    let _subscription = cx.update(|_, cx| {
        let project = project.clone();
        let mut queued = Some(queued);
        cx.subscribe(&page, move |page, event, cx| {
            if matches!(event, BufferEvent::FileHandleChanged)
                && page
                    .read(cx)
                    .file()
                    .is_some_and(|file| file.path().as_unix_str() == "New.md")
                && let Some(queued) = queued.take()
            {
                let save = project.update(cx, |project, cx| project.save_buffer(page.clone(), cx));
                assert!(
                    !page.read(cx).is_being_saved(),
                    "the move must have queued the save"
                );
                assert!(queued.send(save).is_ok());
            }
        })
    });
    let (checking, resume) = cx.update(|_, cx| crate::rename_links::before_check(cx));
    let moving = project.update(&mut cx, |project, cx| {
        let from = project.find_project_path(root.join("A.md"), cx).unwrap();
        let entry = project.entry_for_path(&from, cx).unwrap().id;
        project.rename_entry(entry, (from.worktree_id, rel_path("New.md")).into(), cx)
    });
    checking.await.unwrap();
    let save = save.await.unwrap();
    cx.run_until_parked();
    // Give any save that the move has released time to finish before checking the file.
    if let Some(done) = page.update(&mut cx, |page, _| page.save_ended()) {
        done.await.unwrap();
    }
    resume.send(()).unwrap();
    moving.await.unwrap();
    save.await.unwrap();
    let after = disk.metadata(&root.join("New.md")).await.unwrap().unwrap();
    assert_ne!(before.inode, after.inode);
    assert_eq!(fs::read_to_string(root.join("New.md")).unwrap(), "saved\n");
    assert_eq!(
        fs::read_to_string(root.join("Map.canvas")).unwrap(),
        BOARD.replace("A.md", "New.md")
    );
}

#[gpui::test]
async fn test_a_moved_page_can_save_its_own_link(cx: &mut TestAppContext) {
    let files = json!({ "Reader.md": "[here](Reader.md)\n" });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    assert_eq!(
        rename_file(&workspace, ("Reader.md", "New.md"), &[], &mut cx).await,
        None
    );
    assert_eq!(
        fs::read_to_string(folder.path().join("New.md")).unwrap(),
        "[here](New.md)\n"
    );
}

#[gpui::test]
async fn test_a_card_stays_when_another_file_replaces_the_arrival(cx: &mut TestAppContext) {
    let files = json!({ "A.md": "first\n", "Reader.md": "", "Map.canvas": BOARD });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let project = workspace.read_with(&cx, |workspace, _| workspace.project().clone());
    let root = folder.path();
    let (checking, resume) = cx.update(|_, cx| crate::rename_links::before_check(cx));
    let moving = project.update(&mut cx, |project, cx| {
        let from = project.find_project_path(root.join("A.md"), cx).unwrap();
        let entry = project.entry_for_path(&from, cx).unwrap().id;
        project.rename_entry(entry, (from.worktree_id, rel_path("New.md")).into(), cx)
    });
    checking.await.unwrap();
    fs::rename(root.join("New.md"), root.join("Aside.md")).unwrap();
    fs::write(root.join("New.md"), "different\n").unwrap();
    resume.send(()).unwrap();
    moving.await.unwrap();
    assert_eq!(fs::read_to_string(root.join("Map.canvas")).unwrap(), BOARD);
}

#[gpui::test]
async fn test_a_card_stays_when_a_hard_link_takes_the_name(cx: &mut TestAppContext) {
    let files = json!({ "A.md": "first\n", "Reader.md": "", "Map.canvas": BOARD });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let root = folder.path();
    if root.join("a.md").exists() {
        return;
    }
    let project = workspace.read_with(&cx, |workspace, _| workspace.project().clone());
    let from = root.join("A.md");
    let to = root.join("a.md");
    let after = cx
        .update(|_, cx| crate::rename_links::rename(project, from.clone(), to.clone(), cx))
        .await
        .unwrap();
    // The destination appears between agreement and the move. Both names now have the same inode.
    fs::hard_link(&from, &to).unwrap();
    cx.update(|_, cx| after(false, None, cx)).await;
    assert_eq!(fs::read_to_string(root.join("Map.canvas")).unwrap(), BOARD);
    let refused = rename_file(&workspace, ("A.md", "a.md"), &[], &mut cx).await;
    assert_eq!(refused.as_deref(), Some("“a” already exists."));
    assert_eq!(fs::read_to_string(root.join("Map.canvas")).unwrap(), BOARD);
}

/// The project also runs the callback if refreshing the worktree failed after the disk operation.
async fn without_a_refresh(
    files: serde_json::Value,
    move_on_disk: impl FnOnce(&Path, &Path),
    cx: &mut TestAppContext,
) -> (TempTree, Vec<String>) {
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let project = workspace.read_with(&cx, |workspace, _| workspace.project().clone());
    let mut events = cx.events(&project);
    let from = folder.path().join("A.md");
    let to = folder.path().join("New.md");
    let after = cx
        .update(|_, cx| crate::rename_links::rename(project, from.clone(), to.clone(), cx))
        .await
        .unwrap();
    move_on_disk(&from, &to);
    cx.update(|_, cx| after(false, None, cx)).await;
    let messages = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            project::Event::Toast { message, .. } => Some(message),
            _ => None,
        })
        .collect();
    (folder, messages)
}

#[gpui::test]
async fn test_a_card_follows_a_move_without_a_refresh(cx: &mut TestAppContext) {
    let files = json!({ "A.md": "first\n", "Reader.md": "", "Map.canvas": BOARD });
    let (folder, _) = without_a_refresh(files, |from, to| fs::rename(from, to).unwrap(), cx).await;
    let board = fs::read_to_string(folder.path().join("Map.canvas")).unwrap();
    assert_eq!(board, BOARD.replace("A.md", "New.md"));
}

#[gpui::test]
async fn test_a_card_stays_when_another_file_arrives(cx: &mut TestAppContext) {
    let files = json!({ "A.md": "first\n", "Reader.md": "", "Map.canvas": BOARD });
    let (folder, messages) = without_a_refresh(
        files,
        |from, to| {
            fs::rename(from, from.with_file_name("Aside.md")).unwrap();
            fs::write(to, "another note\n").unwrap();
        },
        cx,
    )
    .await;
    assert_eq!(
        fs::read_to_string(folder.path().join("Map.canvas")).unwrap(),
        BOARD
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("Map.canvas"))
    );
}

#[gpui::test]
async fn test_a_list_left_behind_without_a_refresh_is_reported(cx: &mut TestAppContext) {
    let files = json!({ "A.md": "first\n", "Reader.md": "", "A.study": "{}" });
    let (folder, messages) =
        without_a_refresh(files, |from, to| fs::rename(from, to).unwrap(), cx).await;
    assert_eq!(
        fs::read_to_string(folder.path().join("A.study")).unwrap(),
        "{}"
    );
    assert!(messages.iter().any(|message| message.contains("A.study")));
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

/// A note that is renamed for another subject is asked about once, and may change its book. What it
/// names itself stays, and a note without a formula in either has nothing to ask.
#[gpui::test]
async fn test_a_note_may_be_renamed_for_another_subject(cx: &mut TestAppContext) {
    let formula = "$$\nq = -\\lambda \\frac{dT}{dx}\n$$\n";
    let book = format!("# Heat\n\n{formula}");
    let chosen = format!("---\nbook: ML_FormulaBook\n---\n{formula}");
    let files = json!({
        "Reader.md": "x\n",
        "FLM_FormulaBook.md": book,
        "ML_FormulaBook.md": book,
        "ML_Week1.md": formula,
        "ML_Week2.md": chosen,
        "ML_Week3.md": "words\n",
    });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let cx = &mut cx;

    for (from, to) in [
        ("ML_Week2.md", "FLM_Week2.md"),
        ("ML_Week3.md", "FLM_Week3.md"),
    ] {
        assert_eq!(rename_file(&workspace, (from, to), &[], cx).await, None);
    }
    let renamed = ("ML_Week1.md", "FLM_Week1.md");
    let refused = rename_file(&workspace, renamed, &["Don't rename"], cx).await;
    assert_eq!(refused.as_deref(), Some("Nothing was renamed."));
    assert!(folder.path().join("ML_Week1.md").is_file());
    let asked = rename_file(&workspace, renamed, &["Rename anyway"], cx).await;
    assert_eq!(asked, None);
    let week = fs::read_to_string(folder.path().join("FLM_Week1.md")).unwrap();
    assert_eq!(week, formula);
}

/// A folder and one that lies in it are both opened, so that a file is listed twice. It is one
/// file: a book is asked about as ever, and a note that names its book keeps it.
#[gpui::test]
async fn test_the_inner_folder_opened_first(cx: &mut TestAppContext) {
    one_folder_in_another(true, cx).await;
}

#[gpui::test]
async fn test_the_outer_folder_opened_first(cx: &mut TestAppContext) {
    one_folder_in_another(false, cx).await;
}

async fn one_folder_in_another(is_inner_first: bool, cx: &mut TestAppContext) {
    let formula = "$$\nq = -\\lambda \\frac{dT}{dx}\n$$\n";
    let book = format!("# Heat\n\n{formula}");
    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({
        "Reader.md": "x\n",
        "sub": {
            "Reader.md": "x\n",
            "R.md": "---\nbook: Flow/Notes\n---\n",
            "Flow": { "Notes.md": "x\n" },
            "Course": {
                "Formula Book.md": book,
                "Labs": { "Laws.md": book, "Week 1.md": formula },
            },
            "Weeks": {
                "FLM_FormulaBook.md": book,
                "ML_FormulaBook.md": book,
                "ML_Week1.md": formula,
                "FLM_Week2.md": formula,
            },
        },
    }));
    let kept = keep_elsewhere(cx);
    cx.update(|cx| crate::rename_links::init(kept.path().join("unfinished.json"), cx));
    let fs = RealFs::new(None, cx.executor());
    let outer = folder.path().to_path_buf();
    let inner = outer.join("sub");
    let (first, second, under) = if is_inner_first {
        (&inner, &outer, "")
    } else {
        (&outer, &inner, "sub/")
    };
    let (workspace, _reader, mut cx) = open_window(fs, first, "Reader.md", cx).await;
    let cx = &mut cx;
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(second, true, cx)
        })
        .await
        .unwrap();
    cx.run_until_parked();
    let within = |path: &str| format!("{under}{path}");

    let (from, to) = (
        within("Course/Labs/Laws.md"),
        within("Course/Labs/Formulas.md"),
    );
    let refused = rename_file(&workspace, (&from, &to), &[], cx).await;
    let sentence = "“Week 1” would look up its formulas in “Formulas” instead of “Formula Book”.";
    assert_eq!(refused.as_deref(), Some(sentence));

    let (from, to) = (
        within("Weeks/FLM_FormulaBook.md"),
        within("Weeks/FLM laws.md"),
    );
    let kept_name = rename_file(&workspace, (&from, &to), &["Don't rename"], cx).await;
    assert_eq!(kept_name.as_deref(), Some("Nothing was renamed."));

    let (from, to) = (within("Weeks/ML_Week1.md"), within("Weeks/FLM_Week1.md"));
    let kept_name = rename_file(&workspace, (&from, &to), &["Don't rename"], cx).await;
    assert_eq!(kept_name.as_deref(), Some("Nothing was renamed."));
    assert!(inner.join("Weeks/ML_Week1.md").is_file());
    let switched = rename_file(&workspace, (&from, &to), &["Rename anyway"], cx).await;
    assert_eq!(switched, None);
    let weeks = inner.join("Weeks");
    let notes = fs::read_dir(&weeks)
        .unwrap()
        .map(|note| note.unwrap().path())
        .collect::<Vec<_>>();
    let notes = notes.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    let found = suzuri_line::book_near_path(&weeks.join("FLM_Week1.md"), &notes);
    assert_eq!(found, Some(weeks.join("FLM_FormulaBook.md")));

    // The other opened folder hears of it from the disk, a moment later.
    let gone = weeks.join("ML_Week1.md");
    for _ in 0..200 {
        let is_listed = project.read_with(cx, |project, cx| {
            project.worktrees(cx).any(|worktree| {
                let worktree = worktree.read(cx);
                let mut entries = worktree.entries(false, 0);
                entries.any(|entry| worktree.absolutize(&entry.path) == gone)
            })
        });
        if !is_listed {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
    let (from, to) = (within("Flow"), within("Thermal"));
    assert_eq!(rename_file(&workspace, (&from, &to), &[], cx).await, None);
    let note = fs::read_to_string(inner.join("R.md")).unwrap();
    let named = note.lines().find_map(|line| line.strip_prefix("book: "));
    let notes = [inner.join("Thermal/Notes.md"), inner.join("R.md")];
    let found =
        suzuri_note_text::named_by_line(named.unwrap(), &inner.join("R.md"), &notes, |note| {
            note.as_path()
        });
    assert_eq!(found, Some(&notes[0]), "{note}");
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
