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

/// With a disk the test can stop, the other file is seen before the save ends and the folder moves
/// after it. Both ways of typing keep the page dirty, and closing and opening the window brings the
/// words back, while the other file keeps its bytes.
#[gpui::test]
async fn a_replacement_while_saving_keeps_the_page_after_a_restart(cx: &mut TestAppContext) {
    init_test(cx);
    let mut faults = Vec::new();
    for types_on in [false, true] {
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
        let saved = project.update(cx, |project, cx| project.save_buffer(buffer, cx));
        while fs.read_file_sync(path!("/notes/week 1/note.md")).unwrap() != typed.as_bytes() {
            assert!(
                cx.dispatcher.tick(false),
                "the save stopped before writing the note"
            );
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
        fs.pause_events();
        finish(fs.rename(
            path!("/notes/week 1").as_ref(),
            path!("/notes/week 2").as_ref(),
            Default::default(),
        ))
        .unwrap();
        fs.unpause_events_and_flush();
        cx.run_until_parked();
        let typed = if types_on {
            write(&editor, "Mine.", "Mine, and more.", cx);
            page(&editor, cx)
        } else {
            typed
        };
        let row = format!("types on {types_on}: {saved:?}");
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
