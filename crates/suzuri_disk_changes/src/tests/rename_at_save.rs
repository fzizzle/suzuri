//! Another program renames a note, or its folder, at the very moment of a save. The list of files
//! has not seen the new file of that save by then, so only the save can say that it is the same
//! note. With real files, as a fake disk does not have such a moment.

use super::{ways_to_lose::pass_time, *};
use std::{fs, thread};
use suzuri_kept::Why;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    RenamesTheFolder,
    RenamesTheNote,
    /// Then the file is another one, and must not be taken for the note.
    ReplacesTheNoteAndRenamesTheFolder,
    RenamesTheFolderAndReplacesTheNote,
}

const ANOTHER: &str = "Another note.\n";
const OLDER: &str = "An older text.\n";

fn replace(note: &Path) {
    let new = note.with_file_name(".new.part");
    fs::write(&new, ANOTHER).unwrap();
    fs::rename(new, note).unwrap();
}

/// The clock of the test is not to run much ahead of the real one here: between the two reports of a
/// rename the note seems to be deleted, and what happens to a deleted note takes its time.
async fn a_moment(cx: &VisualTestContext) {
    wait(Duration::from_millis(10), cx);
    pass_time(cx).await;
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
    let is_another = !matches!(does, Does::RenamesTheFolder | Does::RenamesTheNote);
    // Longer than the report of a change takes, and than a refused save waits for its next try.
    for _ in 0..400 {
        a_moment(cx).await;
        if name(cx) == new && is_saved(cx) {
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
    // It is told of the older text too, which was kept before the note was opened.
    let kept = kept_lines(cx).into_iter();
    let kept = kept.map(|kept| (fs::read_to_string(&kept.path), kept.path));
    let kept = kept.filter(|(text, _)| !text.as_ref().is_ok_and(|text| text == OLDER));
    let kept = kept.collect::<Vec<_>>();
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
        check(kept.is_empty(), format!("told of {kept:?}"));
        check(!before.exists(), "the old name is back".into());
        check(texts == [OLDER], format!("its history: {texts:?}"));
    }
    cx.update(|window, _| window.remove_window());
    faults
}

async fn rows(does: [Does; 2], cx: &mut TestAppContext) {
    init_test(cx);
    cx.executor().allow_parking();
    let _kept = keep_elsewhere(cx);
    let mut faults = Vec::new();
    for does in does {
        for after in [0, 5, 10, 20, 50] {
            for types_on in [false, true] {
                faults.extend(row(does, after, types_on, cx).await);
            }
        }
    }
    assert!(faults.is_empty(), "{faults:#?}");
}

#[gpui::test]
async fn a_note_renamed_at_its_save_stays_the_same_note(cx: &mut TestAppContext) {
    rows([Does::RenamesTheFolder, Does::RenamesTheNote], cx).await;
}

#[gpui::test]
async fn another_file_at_its_save_is_not_taken_for_the_note(cx: &mut TestAppContext) {
    rows(
        [
            Does::ReplacesTheNoteAndRenamesTheFolder,
            Does::RenamesTheFolderAndReplacesTheNote,
        ],
        cx,
    )
    .await;
}
