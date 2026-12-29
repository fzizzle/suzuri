//! Another program renames a note, or its folder, at the very moment of a save. The list of files
//! has not seen the new file of that save by then, so only the save can say that it is the same
//! note. With real files, as a fake disk does not have such a moment.

use super::{ways_to_lose::pass_time, *};
use std::{fs, io::Write as _, os::unix::fs::MetadataExt as _, sync::mpsc, thread, time::Instant};
use suzuri_kept::Why;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    RenamesTheFolder,
    RenamesTheNote,
    /// It has the note open, and writes into the old file while the new one comes in its place.
    WritesOnAndRenamesTheFolder,
    /// Then the file is another one, and must not be taken for the note.
    ReplacesTheNoteAndRenamesTheFolder,
    RenamesTheFolderAndReplacesTheNote,
}

const ANOTHER: &str = "Another note.\n";
const OLDER: &str = "An older text.\n";
const THEIRS: &str = "\nTheirs.\n";

fn replace(note: &Path) {
    let new = note.with_file_name(".new.part");
    fs::write(&new, ANOTHER).unwrap();
    fs::rename(new, note).unwrap();
}

/// The clock of the test is not to run ahead of the real one here. Between the two reports of a
/// rename the note seems to be deleted, and who is deleted for a second gets a kept version.
async fn a_moment(cx: &VisualTestContext) {
    let start = Instant::now();
    pass_time(cx).await;
    wait(start.elapsed(), cx);
}

/// What is wrong afterwards.
async fn row(does: Does, after: u64, types_on: bool, cx: &mut TestAppContext) -> Vec<String> {
    let folder = TempTree::new(json!({ "week 1": { "note.md": NOTE } }));
    let root = folder.path();
    let (old, new) = match does {
        Does::RenamesTheNote => ("week 1/note.md", "week 1/beam.md"),
        _ => ("week 1/note.md", "week 2/note.md"),
    };
    let (store, real_fs) = cx.read(|cx| KeptVersions::store(cx).unwrap());
    let before = root.join(old);
    store
        .keep(
            real_fs.as_ref(),
            &before,
            OLDER.as_bytes(),
            None,
            Why::GaveWay,
        )
        .await
        .unwrap();
    let (workspace, editor, mut cx) = open_window(real_fs.clone(), root, old, cx).await;
    let cx = &mut cx;

    write(&editor, "Second.", "Mine.", cx);
    let other = thread::spawn({
        let (from, to) = (before.clone(), root.join(new));
        move || {
            if does == Does::WritesOnAndRenamesTheFolder {
                let mut open = fs::File::options().append(true).open(&from).unwrap();
                // The save has begun when its own file is there.
                while fs::read_dir(from.parent().unwrap()).unwrap().count() == 1 {
                    thread::yield_now();
                }
                open.write_all(THEIRS.as_bytes()).unwrap();
            }
            // The new text is there from the moment the save changes the places of the two files.
            while !fs::read_to_string(&from).unwrap().contains("Mine.") {
                thread::yield_now();
            }
            thread::sleep(Duration::from_millis(after));
            if does == Does::ReplacesTheNoteAndRenamesTheFolder {
                replace(&from);
            }
            if does == Does::RenamesTheNote {
                fs::rename(from, to).unwrap();
            } else {
                fs::rename(from.parent().unwrap(), to.parent().unwrap()).unwrap();
                if does == Does::RenamesTheFolderAndReplacesTheNote {
                    replace(&to);
                }
            }
        }
    });
    while !other.is_finished() {
        a_moment(cx).await;
    }
    other.join().unwrap();
    if types_on {
        write(&editor, "Mine.", "Mine, and more.", cx);
    }
    let file = root.join(new);
    let read = || fs::read_to_string(&file).unwrap();
    let name = |cx: &VisualTestContext| {
        editor.read_with(cx, |editor, cx| {
            let page = editor.buffer().read(cx).as_singleton().unwrap().read(cx);
            page.file().unwrap().path().as_unix_str().to_string()
        })
    };
    let is_saved = |cx: &VisualTestContext| {
        !editor.read_with(cx, |editor, cx| editor.is_dirty(cx)) && read() == page(&editor, cx)
    };
    let is_another = matches!(
        does,
        Does::ReplacesTheNoteAndRenamesTheFolder | Does::RenamesTheFolderAndReplacesTheNote
    );
    let theirs = format!("{NOTE}{THEIRS}");
    let theirs = match does {
        Does::WritesOnAndRenamesTheFolder => vec![&*theirs],
        _ => Vec::new(),
    };
    // It is told of the older text too, which was kept before the note was opened.
    let told_of = |cx: &VisualTestContext| {
        let kept = kept_lines(cx).into_iter();
        let text = |path| fs::read_to_string(path).unwrap_or_else(|error| error.to_string());
        let texts = kept.map(|kept| text(kept.path));
        texts.filter(|text| text != OLDER).collect::<Vec<_>>()
    };
    // Longer than the report of a change takes, and than a refused save waits for its next try.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        a_moment(cx).await;
        if name(cx) == new && is_saved(cx) && told_of(cx) == theirs {
            break;
        }
    }
    let at = name(cx);
    let mut faults = Vec::new();
    let mut check = |is_right: bool, what: String| {
        if !is_right {
            faults.push(format!("{does:?}, {after} ms, types on {types_on}: {what}"));
        }
    };
    let versions = store.versions(real_fs.as_ref(), &file).await.unwrap();
    let texts = versions
        .iter()
        .map(|v| fs::read_to_string(&v.path).unwrap());
    let texts = texts.collect::<Vec<_>>();
    let told = is_told(&workspace, &editor, cx);
    let kept = told_of(cx);
    let words = if types_on { "Mine, and more." } else { "Mine." };
    check(
        page(&editor, cx) == NOTE.replace("Second.", words),
        format!("the page has {:?}", page(&editor, cx)),
    );
    if is_another {
        check(read() == ANOTHER, format!("written over: {:?}", read()));
        // If the list saw the other file before the folder was renamed, that is a change of the note
        // from elsewhere, and the page goes along and asks.
        check(at == old || told, format!("the page went to {at}"));
        let is_dirty = editor.read_with(cx, |editor, cx| editor.is_dirty(cx));
        check(told || !is_dirty, "not told".into());
        if at == old && !is_dirty {
            // The replacement may come after the save ended. A clean page at a
            // deleted name must still have its text in that note's history.
            let versions = store.versions(real_fs.as_ref(), &before).await.unwrap();
            let text = page(&editor, cx);
            check(
                versions
                    .iter()
                    .any(|v| fs::read_to_string(&v.path).is_ok_and(|s| s == text)),
                "the text is missing from the deleted note's history".into(),
            );
        }
    } else {
        check(at == new, format!("the page is at {at}"));
        check(is_saved(cx), format!("not saved: {:?}", read()));
        check(!told, "told that it is not saved".into());
        check(kept == theirs, format!("told of {kept:?}"));
        check(!before.exists(), "the old name is back".into());
        let history = [theirs, vec![OLDER]].concat();
        check(texts == history, format!("its history: {texts:?}"));
        // If the folder moves at the last step of the save, the text it began with is left there.
        for left in fs::read_dir(file.parent().unwrap()).unwrap() {
            let left = left.unwrap().path();
            let text = fs::read_to_string(&left).unwrap();
            check(left == file || text == NOTE, format!("hidden: {text:?}"));
        }
    }
    cx.update(|window, _| window.remove_window());
    faults
}

async fn rows(does: Does, cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let _kept = keep_elsewhere(cx);
    let mut faults = Vec::new();
    for after in [0, 5, 10, 20, 50] {
        for types_on in [false, true] {
            faults.extend(row(does, after, types_on, cx).await);
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

#[gpui::test]
async fn a_note_whose_folder_is_renamed_stays_the_same_note(cx: &mut TestAppContext) {
    rows(Does::RenamesTheFolder, cx).await;
}

#[gpui::test]
async fn a_note_that_is_renamed_stays_the_same_note(cx: &mut TestAppContext) {
    rows(Does::RenamesTheNote, cx).await;
}

#[gpui::test]
async fn what_another_program_wrote_is_told_though_the_folder_moves(cx: &mut TestAppContext) {
    rows(Does::WritesOnAndRenamesTheFolder, cx).await;
}

#[gpui::test]
async fn a_file_that_replaces_the_note_is_not_taken_for_it(cx: &mut TestAppContext) {
    rows(Does::ReplacesTheNoteAndRenamesTheFolder, cx).await;
}

#[gpui::test]
async fn a_file_that_replaces_the_moved_note_is_not_taken_for_it(cx: &mut TestAppContext) {
    rows(Does::RenamesTheFolderAndReplacesTheNote, cx).await;
}

/// Stop dispatching as soon as the new bytes are visible. The save cannot
/// finish between replacing the real file and moving the folder.
#[gpui::test]
async fn a_moved_replacement_on_disk_cannot_finish_the_save(cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let _kept = keep_elsewhere(cx);
    let (_, disk) = cx.read(|cx| KeptVersions::store(cx).unwrap());
    let folder = TempTree::new(json!({ "week 1": { "note.md": NOTE } }));
    let root = folder.path();
    let old = root.join("week 1/note.md");
    let new = root.join("week 2/note.md");
    let (workspace, editor, mut cx) = open_window(disk, root, "week 1/note.md", cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    let typed = page(&editor, cx);
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let buffer = cx.read(|cx| note_buffer(&editor, cx).unwrap());
    let saved = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
    let start = Instant::now();
    while fs::read_to_string(&old).unwrap() != typed {
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "the write did not arrive"
        );
        if !cx.dispatcher.tick(false) {
            thread::yield_now();
        }
    }
    replace(&old);
    fs::rename(root.join("week 1"), root.join("week 2")).unwrap();
    assert!(buffer.read_with(cx, |buffer, _| buffer.is_being_saved()));
    assert!(saved.await.is_err());
    assert!(
        until(cx, "a notice for the missing or replaced note", || is_told(
            &workspace, &editor, cx
        ))
        .await
    );
    assert!(editor.read_with(cx, |editor, cx| editor.is_dirty(cx)));
    assert_eq!(page(&editor, cx), typed);
    assert_eq!(fs::read_to_string(new).unwrap(), ANOTHER);
    assert!(!old.exists());
    cx.update(|window, _| window.remove_window());
}

/// A replacement first seen after a completed save is a normal outside change.
/// The page follows it, and its previous words belong to the note at the new name.
#[gpui::test]
async fn a_replacement_after_saving_keeps_the_words_in_the_moved_history(cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let _kept = keep_elsewhere(cx);
    let (store, fs) = cx.read(|cx| KeptVersions::store(cx).unwrap());
    let folder = TempTree::new(json!({"week 1":{"note.md":NOTE}}));
    let root = folder.path();
    let old = root.join("week 1/note.md");
    let new = root.join("week 2/note.md");
    let (workspace, editor, mut cx) = open_window(fs.clone(), root, "week 1/note.md", cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Mine.", cx);
    let typed = page(&editor, cx);
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let buffer = cx.read(|cx| note_buffer(&editor, cx).unwrap());
    project
        .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&old).unwrap(), typed);
    replace(&old);
    assert!(until(cx, "outside text", || page(&editor, cx) == ANOTHER).await);
    std::fs::rename(root.join("week 1"), root.join("week 2")).unwrap();
    assert!(
        until(cx, "the new name", || buffer
            .read_with(cx, |b, cx| b.file_read(cx))
            .as_ref()
            == Some(&new))
        .await
    );
    drop((project, buffer));
    let (_workspace, editor, mut reopened) =
        restart_in(root, workspace, editor, fs.clone(), cx, async |_| {}).await;
    assert_eq!(page(&editor, &reopened), ANOTHER);
    assert_eq!(std::fs::read_to_string(&new).unwrap(), ANOTHER);
    let versions = store.versions(fs.as_ref(), &new).await.unwrap();
    assert!(
        versions
            .iter()
            .any(|v| std::fs::read_to_string(&v.path).is_ok_and(|s| s == typed))
    );
    reopened.update(|window, _| window.remove_window());
}

fn finish<T>(future: impl std::future::Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    let waker = std::task::Waker::noop();
    let mut context = std::task::Context::from_waker(waker);
    loop {
        if let std::task::Poll::Ready(value) =
            std::future::Future::poll(future.as_mut(), &mut context)
        {
            return value;
        }
    }
}

/// The folder can move before the list sees the replacement or after the save ends.
/// In either order reopening the window brings the typed words back unsaved and
/// leaves the replacement untouched.
#[gpui::test]
async fn a_replacement_while_saving_keeps_the_page_after_a_restart(cx: &mut TestAppContext) {
    init_test(cx);
    let mut faults = Vec::new();
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Timing {
        ReplacementSeen,
        FolderMoved,
        SnapshotStale,
    }
    use Timing::*;
    for (types_on, timing) in [ReplacementSeen, FolderMoved, SnapshotStale]
        .into_iter()
        .flat_map(|timing| [(false, timing), (true, timing)])
    {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(path!("/notes"), json!({ "week 1": { "note.md": NOTE } }))
            .await;
        let (workspace, editor, mut cx) =
            open_window(fs.clone(), path!("/notes").as_ref(), "week 1/note.md", cx).await;
        let cx = &mut cx;
        let (store, _) = cx.read(|cx| KeptVersions::store(cx).unwrap());
        store
            .keep(
                fs.as_ref(),
                path!("/notes/week 1/note.md").as_ref(),
                OLDER.as_bytes(),
                None,
                Why::GaveWay,
            )
            .await
            .unwrap();
        write(&editor, "Second.", "Mine.", cx);
        let typed = page(&editor, cx);
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let tree = project.read_with(cx, |project, cx| project.worktrees(cx).next().unwrap());
        let first_inode = tree.read_with(cx, |tree, _| {
            tree.entry_for_path(rel_path("week 1/note.md"))
                .unwrap()
                .inode
        });
        let buffer = cx.read(|cx| note_buffer(&editor, cx).unwrap());
        fs.pause_events();
        let saved = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
        while fs.read_file_sync(path!("/notes/week 1/note.md")).unwrap() != typed.as_bytes() {
            assert!(
                cx.dispatcher.tick(false),
                "the save stopped before writing the note"
            );
        }
        let listed = |cx: &VisualTestContext| {
            tree.read_with(cx, |tree, _| {
                tree.entry_for_path(rel_path("week 1/note.md"))
                    .map(|entry| entry.inode)
            })
        };
        if timing == SnapshotStale {
            // The refresh saw our write. The replacement will arrive before the save ends.
            while listed(cx) == Some(first_inode) {
                assert!(cx.dispatcher.tick(false));
            }
            assert!(listed(cx).is_some());
        }
        fs.insert_file(
            path!("/notes/week 1/.new.part"),
            ANOTHER.as_bytes().to_vec(),
        )
        .await;
        finish(fs.rename(
            path!("/notes/week 1/.new.part").as_ref(),
            path!("/notes/week 1/note.md").as_ref(),
            project::RenameOptions {
                overwrite: true,
                ..Default::default()
            },
        ))
        .unwrap();
        let move_folder = || {
            finish(fs.rename(
                path!("/notes/week 1").as_ref(),
                path!("/notes/week 2").as_ref(),
                Default::default(),
            ))
            .unwrap();
        };
        let saved = if timing == FolderMoved {
            move_folder();
            assert!(buffer.read_with(cx, |buffer, _| buffer.is_being_saved()));
            saved.await
        } else {
            if timing == SnapshotStale {
                assert!(buffer.read_with(cx, |buffer, _| buffer.is_being_saved()));
            } else {
                fs.unpause_events_and_flush();
                while listed(cx) == Some(first_inode)
                    || fs.read_file_sync(path!("/notes/week 1/note.md")).unwrap()
                        != ANOTHER.as_bytes()
                {
                    assert!(
                        cx.dispatcher.tick(false),
                        "the list stopped before seeing the other file"
                    );
                }
            }
            let result = saved.await;
            if timing == SnapshotStale {
                fs.unpause_events_and_flush();
                cx.run_until_parked();
            }
            fs.pause_events();
            move_folder();
            result
        };
        fs.unpause_events_and_flush();
        cx.run_until_parked();
        let typed = if types_on {
            write(&editor, "Mine.", "Mine, and more.", cx);
            page(&editor, cx)
        } else {
            typed
        };
        let row = format!("{timing:?}, types on {types_on}: {saved:?}");
        if saved.is_ok() {
            faults.push(format!("{row}: the save succeeded"));
        }
        let text = page(&editor, cx);
        if text != typed {
            faults.push(format!("{row}: the page has {text:?}"));
        }
        if !editor.read_with(cx, |editor, cx| editor.is_dirty(cx)) {
            faults.push(format!("{row}: the page is clean"));
        }
        if fs.read_file_sync(path!("/notes/week 2/note.md")).unwrap() != ANOTHER.as_bytes() {
            faults.push(format!("{row}: the other file changed"));
        }
        let mut kept = store
            .versions(fs.as_ref(), path!("/notes/week 2/note.md").as_ref())
            .await
            .unwrap();
        kept.extend(
            store
                .versions(fs.as_ref(), path!("/notes/week 1/note.md").as_ref())
                .await
                .unwrap(),
        );
        let kept_texts = |kept: &[suzuri_kept::Kept]| {
            kept.iter()
                .map(|version| fs.read_file_sync(&version.path).unwrap())
                .collect::<Vec<_>>()
        };
        if !kept_texts(&kept)
            .iter()
            .any(|text| text == OLDER.as_bytes())
        {
            faults.push(format!("{row}: the history is {kept:?}"));
        }
        let (_workspace, editor, mut cx) =
            restart(workspace, editor, fs.clone(), cx, async |_, _| {}).await;
        let cx = &mut cx;
        let after = page(&editor, &cx);
        if after != typed {
            faults.push(format!("{row}: after restart the page has {after:?}"));
        }
        if !editor.read_with(cx, |editor, cx| editor.is_dirty(cx)) {
            faults.push(format!("{row}: after restart the page is clean"));
        }
        if fs.read_file_sync(path!("/notes/week 2/note.md")).unwrap() != ANOTHER.as_bytes() {
            faults.push(format!("{row}: after restart the other file changed"));
        }
        let mut kept = store
            .versions(fs.as_ref(), path!("/notes/week 2/note.md").as_ref())
            .await
            .unwrap();
        kept.extend(
            store
                .versions(fs.as_ref(), path!("/notes/week 1/note.md").as_ref())
                .await
                .unwrap(),
        );
        if !kept_texts(&kept)
            .iter()
            .any(|text| text == OLDER.as_bytes())
        {
            faults.push(format!("{row}: the history after restart is {kept:?}"));
        }
        cx.update(|window, _| window.remove_window());
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

/// With real files, the other program replaces the note and waits while the list and the save
/// finish before the folder moves. The page keeps what was typed and says it is unsaved, and the
/// other file keeps its bytes, both with typing before and after.
#[gpui::test]
async fn a_replacement_before_the_folder_moves_keeps_the_page_dirty_and_other_bytes(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    cx.executor().allow_parking();
    let _kept = keep_elsewhere(cx);
    let mut faults = Vec::new();
    for types_on in [false, true] {
        let folder = TempTree::new(json!({ "week 1": { "note.md": NOTE } }));
        let root = folder.path().to_path_buf();
        let before = root.join("week 1/note.md");
        let after = root.join("week 2/note.md");
        let (workspace, editor, mut cx) = open_window(
            RealFs::new(None, cx.executor()),
            &root,
            "week 1/note.md",
            cx,
        )
        .await;
        let cx = &mut cx;
        let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
        let tree = project.read_with(cx, |project, cx| project.worktrees(cx).next().unwrap());
        let buffer = cx.read(|cx| note_buffer(&editor, cx).unwrap());
        write(&editor, "Second.", "Mine.", cx);
        let (replaced_tx, replaced_rx) = mpsc::channel();
        let (move_tx, move_rx) = mpsc::channel();
        let other = thread::spawn({
            let (before, from, to) = (before.clone(), root.join("week 1"), root.join("week 2"));
            move || {
                while !fs::read_to_string(&before)
                    .unwrap_or_default()
                    .contains("Mine.")
                {
                    thread::yield_now();
                }
                replace(&before);
                replaced_tx.send(()).unwrap();
                move_rx.recv().unwrap();
                fs::rename(from, to).unwrap();
            }
        });
        while replaced_rx.try_recv().is_err() {
            a_moment(cx).await;
        }
        // The list sees the other file and the save ends before the folder moves.
        let replacement_inode = fs::metadata(&before).unwrap().ino();
        let path = util::rel_path::rel_path("week 1/note.md");
        while tree.read_with(cx, |tree, _| {
            tree.entry_for_path(path).map(|entry| entry.inode)
        }) != Some(replacement_inode)
            || buffer.read_with(cx, |buffer, _| buffer.is_being_saved())
        {
            a_moment(cx).await;
        }
        move_tx.send(()).unwrap();
        while !other.is_finished() {
            a_moment(cx).await;
        }
        other.join().unwrap();
        let new_path = util::rel_path::rel_path("week 2/note.md");
        let start = Instant::now();
        while tree.read_with(cx, |tree, _| {
            tree.entry_for_path(new_path).map(|entry| entry.inode)
        }) != Some(replacement_inode)
            && start.elapsed() < Duration::from_secs(4)
        {
            a_moment(cx).await;
        }
        let row = format!("types on {types_on}");
        if types_on {
            if page(&editor, cx).contains("Mine.") {
                write(&editor, "Mine.", "Mine, and more.", cx);
            } else {
                faults.push(format!(
                    "{row}: before typing the page has {:?}",
                    page(&editor, cx)
                ));
            }
        }
        for _ in 0..20 {
            a_moment(cx).await;
        }
        let words = if types_on { "Mine, and more." } else { "Mine." };
        let expected = NOTE.replace("Second.", words);
        let written = page(&editor, cx);
        if written != expected {
            faults.push(format!("{row}: the page has {written:?}"));
        }
        let is_dirty = editor.read_with(cx, |editor, cx| editor.is_dirty(cx));
        let told = is_told(&workspace, &editor, cx);
        if !is_dirty && !told {
            faults.push(format!("{row}: the page is clean and nothing says so"));
        }
        let other_bytes = fs::read_to_string(&after).unwrap();
        if other_bytes != ANOTHER {
            faults.push(format!("{row}: the other file has {other_bytes:?}"));
        }
        cx.update(|window, _| window.remove_window());
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

#[gpui::test]
async fn a_note_deleted_while_saving_asks_before_closing(cx: &mut TestAppContext) {
    let (fs, workspace, editor, mut cx) = open_note(NOTE, cx).await;
    let cx = &mut cx;
    let path = Path::new(path!("/notes/note.md"));
    write(&editor, "Second.", "Mine.", cx);
    let typed = page(&editor, cx);
    let project = workspace.read_with(cx, |w, _| w.project().clone());
    let buffer = cx.read(|cx| note_buffer(&editor, cx).unwrap());
    fs.pause_events();
    let saved = project.update(cx, |p, cx| p.save_buffer(buffer.clone(), cx));
    while fs.read_file_sync(path).unwrap() != typed.as_bytes() {
        assert!(cx.dispatcher.tick(false));
    }
    finish(fs.remove_file(path, Default::default())).unwrap();
    assert!(buffer.read_with(cx, |b, _| b.is_being_saved()));
    let result = saved.await;
    fs.unpause_events_and_flush();
    wait(SETTLED, cx);
    draw(cx);
    assert!(cx.debug_bounds("suzuri-answer-Keep it").is_some());
    let close = close_tab(&workspace, cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    close.await.unwrap();
    assert!(has_tabs(&workspace, cx));
    assert_eq!(page(&editor, cx), typed);
    assert!(!fs.is_file(path).await);
    assert!(is_kept(fs.as_ref(), &typed, cx).await);
    assert!(
        result.is_err() && editor.read_with(cx, |editor, cx| editor.is_dirty(cx)),
        "{result:?}"
    );
}

/// With a disk the test can stop, Backspace takes a letter back while a save runs and another
/// program puts its file in the note's place before the folder moves. The page keeps the text
/// without the letter, stays asked about, and the moved replacement keeps its bytes.
#[gpui::test]
async fn a_backspace_during_a_replaced_save_keeps_the_page_and_the_moved_file(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/notes"), json!({ "week 1": { "note.md": NOTE } }))
        .await;
    let (workspace, editor, mut cx) =
        open_window(fs.clone(), path!("/notes").as_ref(), "week 1/note.md", cx).await;
    let cx = &mut cx;
    write(&editor, "Second.", "Secondx.", cx);
    let typed = page(&editor, cx);
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let tree = project.read_with(cx, |project, cx| project.worktrees(cx).next().unwrap());
    let first_inode = tree.read_with(cx, |tree, _| {
        tree.entry_for_path(rel_path("week 1/note.md"))
            .unwrap()
            .inode
    });
    let buffer = cx.read(|cx| note_buffer(&editor, cx).unwrap());
    fs.pause_events();
    let saved = project.update(cx, |project, cx| project.save_buffer(buffer.clone(), cx));
    while fs.read_file_sync(path!("/notes/week 1/note.md")).unwrap() != typed.as_bytes() {
        assert!(
            cx.dispatcher.tick(false),
            "the save stopped before writing the note"
        );
    }
    editor.update_in(cx, |editor, window, cx| {
        let text = editor.text(cx);
        let at = text.find("Secondx.").unwrap() + "Secondx.".len() - 1;
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(at)..MultiBufferOffset(at)])
        });
        editor.backspace(&editor::actions::Backspace, window, cx);
    });
    assert_eq!(page(&editor, cx), NOTE);
    fs.insert_file(
        path!("/notes/week 1/.new.part"),
        ANOTHER.as_bytes().to_vec(),
    )
    .await;
    finish(fs.rename(
        path!("/notes/week 1/.new.part").as_ref(),
        path!("/notes/week 1/note.md").as_ref(),
        project::RenameOptions {
            overwrite: true,
            ..Default::default()
        },
    ))
    .unwrap();
    fs.unpause_events_and_flush();
    while tree.read_with(cx, |tree, _| {
        tree.entry_for_path(rel_path("week 1/note.md"))
            .map(|entry| entry.inode)
    }) == Some(first_inode)
        || fs.read_file_sync(path!("/notes/week 1/note.md")).unwrap() != ANOTHER.as_bytes()
    {
        assert!(
            cx.dispatcher.tick(false),
            "the list stopped before seeing the other file"
        );
    }
    let saved = saved.await;
    assert!(saved.is_err());
    fs.pause_events();
    finish(fs.rename(
        path!("/notes/week 1").as_ref(),
        path!("/notes/week 2").as_ref(),
        Default::default(),
    ))
    .unwrap();
    fs.unpause_events_and_flush();
    wait(SETTLED, cx);
    assert_eq!(page(&editor, cx), NOTE);
    assert_eq!(
        fs.read_file_sync(path!("/notes/week 2/note.md")).unwrap(),
        ANOTHER.as_bytes()
    );
    let conflict = buffer.read_with(cx, |buffer, _| buffer.has_conflict());
    assert!(
        conflict || is_told(&workspace, &editor, cx),
        "neither a conflict nor a notice of the replacement"
    );
    cx.update(|window, _| window.remove_window());
}

/// Change a folder link while the new text is being flushed beside its original note.
/// A following save may check the name, but must never write through the changed link.
#[gpui::test]
async fn a_folder_link_redirected_during_the_write(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::Off);
            })
        })
    });
    let mut faults = Vec::new();
    for redirect in [false, true] {
        for more in [false, true] {
            let fs = FakeFs::new(cx.executor());
            let root = Path::new(path!("/notes"));
            let away = Path::new(path!("/away"));
            let link = root.join("linked");
            let one = away.join("one/note.md");
            let two = away.join("two/note.md");
            fs.create_dir(root).await.unwrap();
            fs.insert_tree(
                away,
                json!({"one":{"note.md":NOTE},"two":{"note.md":ANOTHER}}),
            )
            .await;
            fs.insert_symlink(&link, away.join("one")).await;
            cx.update(|cx| KeptVersions::init(path!("/kept").into(), fs.clone(), cx));
            let (workspace, editor, mut window) =
                open_window(fs.clone(), root, "linked/note.md", cx).await;
            let cx = &mut window;
            let project = workspace.read_with(cx, |w, _| w.project().clone());
            let buffer = cx.read(|cx| note_buffer(&editor, cx).unwrap());
            assert_eq!(
                buffer.read_with(cx, |p, cx| p.file_read(cx)),
                Some(one.clone())
            );
            write(&editor, "Second.", "Mine.", cx);
            let written = NOTE.replace("Second.", "Mine.");
            assert_eq!(page(&editor, cx), written);

            fs.pause_events();
            fs.set_flushing_takes(Duration::from_secs(1));
            let save = project.update(cx, |p, cx| p.save_buffer(buffer.clone(), cx));
            cx.run_until_parked();
            let staged = || {
                fs.paths(false).iter().any(|path| {
                    path.parent() == one.parent()
                        && path != &one
                        && fs
                            .read_file_sync(path)
                            .is_ok_and(|bytes| bytes == written.as_bytes())
                })
            };
            for _ in 0..10 {
                if staged() {
                    break;
                }
                wait(Duration::from_secs(1), cx);
            }
            assert!(staged(), "the write did not reach the temporary file");
            if redirect {
                fs.insert_symlink(&link, away.join("two")).await;
            }
            if more {
                write(&editor, "Mine.", "Mine, and more.", cx);
            }
            assert!(buffer.read_with(cx, |p, _| p.is_being_saved()));
            assert_eq!(fs.read_file_sync(&one).unwrap(), NOTE.as_bytes());
            assert!(staged());
            let alias = link.join("note.md");
            assert_eq!(
                fs.read_file_sync(&alias).unwrap(),
                if redirect { ANOTHER } else { NOTE }.as_bytes()
            );
            fs.set_flushing_takes(Duration::ZERO);
            wait(Duration::from_secs(1), cx);
            let saved = save.await;
            fs.unpause_events_and_flush();
            cx.run_until_parked();
            wait(SETTLED, cx);
            wait(SETTLED, cx);

            let expected = if more {
                NOTE.replace("Second.", "Mine, and more.")
            } else {
                written.clone()
            };
            let text = page(&editor, cx);
            let dirty = editor.read_with(cx, |editor, cx| editor.is_dirty(cx));
            let (target, edits, conflict, changed) = buffer.read_with(cx, |p, cx| {
                (
                    p.file_read(cx),
                    p.has_unsaved_edits(),
                    p.has_conflict(),
                    p.link_changed,
                )
            });
            let notice = is_told(&workspace, &editor, cx);
            let resolved = fs.canonicalize(&alias).await.unwrap();
            let files = || {
                (
                    fs.read_file_sync(&one).unwrap(),
                    fs.read_file_sync(&two).unwrap(),
                )
            };
            let before = files();
            // The same check as an ordinary save, without authorizing any overwrite.
            let next = cx
                .read(|cx| project::check_note_link(&buffer, cx).unwrap())
                .await;
            wait(SETTLED, cx);
            let after = files();
            let following = page(&editor, cx);
            let report = format!(
                "redirect={redirect} more={more} saved={saved:?} text={text:?} dirty={dirty} edits={edits} conflict={conflict} link_changed={changed} notice={notice} target={target:?} resolved={resolved:?} next={next:?} following={following:?} original={:?} other={:?} files_unchanged={}",
                String::from_utf8_lossy(&before.0),
                String::from_utf8_lossy(&before.1),
                after == before
            );
            eprintln!("LINK_WRITE {report}");
            // A clean page may follow the changed link, but the displayed note and
            // the next save destination must then move together. An edit cannot follow.
            let followed = redirect
                && !more
                && text == ANOTHER
                && !dirty
                && !conflict
                && !changed
                && target.as_ref() == Some(&two)
                && next.as_ref().ok() == Some(&two);
            let stayed = text == expected
                && target.as_ref() == Some(&one)
                && if redirect {
                    next.as_ref()
                        .is_err_and(|e| e.to_string().contains("leads to another file"))
                } else {
                    next.as_ref().ok() == Some(&one) && dirty == more && !conflict && !changed
                };
            if saved.is_err()
                || !(followed || stayed)
                || edits != more
                || (more && !dirty)
                || &resolved != if redirect { &two } else { &one }
                || following != text
                || before.0 != written.as_bytes()
                || before.1 != ANOTHER.as_bytes()
                || after != before
            {
                faults.push(report);
            }
            cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}
