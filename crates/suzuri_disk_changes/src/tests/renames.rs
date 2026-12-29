//! A note gets another name, and the links to it follow. With real files, as the names of a vault
//! are read from the disk.

use super::*;
use std::fs;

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

/// The list of files starts a rename for each file that is dragged, all at once.
#[gpui::test]
async fn test_files_dragged_together_all_arrive(cx: &mut TestAppContext) {
    let files = json!({
        "One.md": "[[Two]] [t](Three.md)\n",
        "Two.md": "[t](One.md)\n",
        "Three.md": "[[One]]\n",
        "Reader.md": "[a](One.md) [b](Two.md) [c](Three.md)\n",
        "sub": {},
        // A bare name that no longer says where its file is would now open one of these.
        "a": { "One.md": "", "Two.md": "", "Three.md": "" },
    });
    let (folder, _kept, workspace, mut cx) = open_vault(files, cx).await;
    let cx = &mut cx;
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let renamed = project.update(cx, |project, cx| {
        let worktree = project.visible_worktrees(cx).next().unwrap().read(cx).id();
        ["One.md", "Two.md", "Three.md"].map(|name| {
            let entry = project
                .entry_for_path(&(worktree, rel_path(name)).into(), cx)
                .unwrap()
                .id;
            let to = format!("sub/{name}");
            project.rename_entry(entry, (worktree, rel_path(&to)).into(), cx)
        })
    });
    for renamed in renamed {
        renamed.await.unwrap();
    }
    cx.run_until_parked();
    let read = |file: &str| fs::read_to_string(folder.path().join(file)).ok();
    assert_eq!(
        read("Reader.md").as_deref(),
        Some("[a](sub/One.md) [b](sub/Two.md) [c](sub/Three.md)\n")
    );
    // Which of them moved first decides how these are spelled. Each still says its file.
    for (file, links) in [
        ("sub/One.md", &["Two]]", "Three.md)"][..]),
        ("sub/Two.md", &["One.md)"]),
        ("sub/Three.md", &["One]]"]),
    ] {
        let words = read(file).unwrap();
        for link in links {
            let beside = [format!("[{link}"), format!("({link}")];
            let by_folder = format!("sub/{link}");
            assert!(
                beside.iter().any(|link| words.contains(link)) || words.contains(&by_folder),
                "{file}: {words:?}"
            );
        }
    }
}

/// A mark at the start of a file and a lone return are not on its page.
#[gpui::test]
async fn test_links_follow_in_files_of_other_forms(cx: &mut TestAppContext) {
    let files = json!({
        "Old.md": "old\n",
        "Marked.md": "\u{feff}see [[Old]]\n",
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
