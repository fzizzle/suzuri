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
