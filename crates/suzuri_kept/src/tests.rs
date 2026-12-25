use super::*;
use crate::{left_behind::clean, store::hash};
use encoding_rs::UTF_8;
use fs::{FakeFs, Fs};
use futures::FutureExt as _;
use gpui::{BackgroundExecutor, TestAppContext};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};
use text::LineEnding;

const NOTE: &str = "/notes/note.md";
const STORE: &str = "/kept";
const OLD: &str = "# Beam\n\nFirst.\n\nSecond.\n";
const OURS: &str = "# Beam\n\nFirst, by hand.\n\nSecond.\n";
const THEIRS: &str = "# Beam\n\nFirst.\n\nSecond.\n\nTheirs.\n";
/// A run that is stopped after so many of the smallest steps is long over.
const STEPS: usize = 150;

fn new_text(text: &str, expected: Option<&str>) -> NewText {
    NewText {
        page: 1,
        text: text.to_string(),
        format: Format {
            line_ending: LineEnding::Unix,
            encoding: UTF_8,
            has_bom: false,
        },
        expected: expected.map_or(Expected::NoFile, |text| Expected::Text(text.to_string())),
    }
}

async fn disk(cx: &TestAppContext, text: &str) -> Arc<FakeFs> {
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/notes", json!({ "note.md": text })).await;
    fs
}

async fn save_page(
    fs: &FakeFs,
    executor: &BackgroundExecutor,
    expected: Option<&str>,
) -> anyhow::Result<Saved> {
    let store = Store::new(STORE.into());
    save(
        fs,
        executor,
        &store,
        Path::new(NOTE),
        new_text(OURS, expected),
    )
    .await
}

fn text_of(fs: &FakeFs, path: &Path) -> String {
    String::from_utf8(fs.read_file_sync(path).unwrap()).unwrap()
}

/// Of the note.
fn kept_texts(fs: &FakeFs) -> Vec<String> {
    let files = fs.files().into_iter();
    files
        .filter(|path| path.starts_with(STORE))
        .filter(|path| !path.to_string_lossy().contains("/."))
        .map(|path| text_of(fs, &path))
        .collect()
}

fn files_beside(fs: &FakeFs) -> usize {
    let files = fs.files().into_iter();
    files.filter(|path| path.starts_with("/notes")).count() - 1
}

#[gpui::test]
async fn ordinary_saving_keeps_nothing(cx: &mut TestAppContext) {
    for cannot_change_places in [false, true] {
        let fs = disk(cx, OLD).await;
        fs.set_cannot_change_places(cannot_change_places);
        let saved = save_page(&fs, &cx.executor(), Some(OLD)).await.unwrap();
        assert_eq!(saved.kept, None);
        assert_eq!(text_of(&fs, NOTE.as_ref()), OURS);
        let metadata = fs.metadata(NOTE.as_ref()).await.unwrap().unwrap();
        assert_eq!(metadata.mtime, saved.mtime);
        assert_eq!(files_beside(&fs), 0);
        assert_eq!(kept_texts(&fs), [""; 0]);
    }
}

#[gpui::test]
async fn what_no_page_has_seen_is_kept(cx: &mut TestAppContext) {
    for cannot_change_places in [false, true] {
        for expected in [Some(OLD), None] {
            let fs = disk(cx, THEIRS).await;
            fs.set_cannot_change_places(cannot_change_places);
            let saved = save_page(&fs, &cx.executor(), expected).await.unwrap();
            assert_eq!(text_of(&fs, NOTE.as_ref()), OURS);
            assert_eq!(text_of(&fs, &saved.kept.clone().unwrap().path), THEIRS);
            assert_eq!(kept_texts(&fs), [THEIRS]);
            assert_eq!(files_beside(&fs), 0);

            let store = Store::new(STORE.into());
            let kept = saved.kept.unwrap();
            assert_eq!(kept.why(), Some(Why::CameWhileSaving));
            assert!(kept.when().is_some());
            let untold = store.all_untold(fs.as_ref()).await.unwrap();
            assert_eq!(untold, std::slice::from_ref(&kept));
            store.mark_told(fs.as_ref(), &kept).await.unwrap();
            assert_eq!(store.all_untold(fs.as_ref()).await.unwrap(), []);
        }
    }
}

/// An old copy has nothing that is new, and neither has one of which the page has everything.
#[gpui::test]
async fn what_the_page_knows_is_not_kept(cx: &mut TestAppContext) {
    for there in [
        OLD.replace("First.\n\n", ""),
        OURS.to_string(),
        OLD.replace('\n', "\r\n"),
        String::new(),
    ] {
        let fs = disk(cx, &there).await;
        let saved = save_page(&fs, &cx.executor(), Some(OLD)).await.unwrap();
        assert_eq!(saved.kept, None, "{there:?}");
        assert_eq!(text_of(&fs, NOTE.as_ref()), OURS);
    }
}

#[gpui::test]
async fn bytes_that_are_no_text_are_kept_as_they_are(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let there = b"\x00\x01\x02\x00\xff\xfe\x00\x03".repeat(40);
    fs.write(NOTE.as_ref(), &there).await.unwrap();
    let saved = save_page(&fs, &cx.executor(), Some(OLD)).await.unwrap();
    let kept = saved.kept.unwrap().path;
    assert_eq!(fs.read_file_sync(kept).unwrap(), there);
}

#[gpui::test]
async fn a_note_that_is_gone_is_not_made_again_unasked(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    fs.remove_file(NOTE.as_ref(), Default::default())
        .await
        .unwrap();
    let error = save_page(&fs, &cx.executor(), Some(OLD)).await.err();
    assert_eq!(error.unwrap().to_string(), IS_GONE);
    assert!(!fs.is_file(NOTE.as_ref()).await);
    save_page(&fs, &cx.executor(), None).await.unwrap();
    assert_eq!(text_of(&fs, NOTE.as_ref()), OURS);
}

#[gpui::test]
async fn a_full_disk_changes_nothing(cx: &mut TestAppContext) {
    for cannot_change_places in [false, true] {
        let fs = disk(cx, THEIRS).await;
        fs.set_cannot_change_places(cannot_change_places);
        fs.set_full(true);
        let error = save_page(&fs, &cx.executor(), Some(OLD)).await.err();
        assert!(format!("{:#}", error.unwrap()).contains("storage"));
        assert_eq!(text_of(&fs, NOTE.as_ref()), THEIRS);
        assert_eq!(files_beside(&fs), 0);
    }
}

/// Old versions go, but never the last one of a note, and never one that nobody was told of.
#[gpui::test]
async fn old_versions_are_tidied_away(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let store = Store::new(STORE.into());
    let mut kept = Vec::new();
    for (note, text) in [
        (NOTE, "one"),
        (NOTE, "two"),
        (NOTE, "three"),
        ("/notes/other.md", "four"),
    ] {
        let keep = store.keep(
            fs.as_ref(),
            note.as_ref(),
            text.as_bytes(),
            None,
            Why::GaveWay,
        );
        kept.push(keep.await.unwrap());
    }
    for kept in &kept[1..] {
        store.mark_told(fs.as_ref(), kept).await.unwrap();
    }
    let now = Local::now();
    store
        .tidy(fs.as_ref(), now + chrono::TimeDelta::days(89))
        .await
        .unwrap();
    assert_eq!(kept_texts(&fs).len(), 4);
    store
        .tidy(fs.as_ref(), now + chrono::TimeDelta::days(91))
        .await
        .unwrap();
    assert_eq!(kept_texts(&fs), ["one", "three", "four"]);
}

/// What was in the file when Suzuri saw it last, and what it has now.
#[gpui::test]
async fn what_a_file_lost_while_closed_is_kept(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let (fs, note) = (fs.as_ref(), Path::new(NOTE));
    save_page(fs, &cx.executor(), Some(OLD)).await.unwrap();
    let store = Store::new(STORE.into());
    assert_eq!(store.opened(fs, note, OURS, OURS).await.unwrap(), []);
    // The page came back with its own text, and has everything.
    assert_eq!(store.opened(fs, note, THEIRS, OURS).await.unwrap(), []);
    let kept = store.opened(fs, note, OLD, OLD).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].why(), Some(Why::WhileClosed));
    assert_eq!(text_of(fs, &kept[0].path), THEIRS);
    store.mark_told(fs, &kept[0]).await.unwrap();
    assert_eq!(store.opened(fs, note, OLD, OLD).await.unwrap(), []);
}

/// Whether the student is told of it when an agent changes a note.
#[gpui::test]
async fn it_is_known_who_wrote_a_paragraph(cx: &mut TestAppContext) {
    const THE_OTHER_NAME: &str = "/notes/other name.md";
    let fs = disk(cx, OLD).await;
    let note = Path::new(NOTE);
    // Each time with a new store, as after a restart.
    let change = async |note: &'static str, old: &str, new: &str| {
        let store = Store::new(STORE.into());
        let (fs, note) = (fs.as_ref(), Path::new(note));
        let kept = store.keep_before(fs, note, old, new, Why::GaveWay).await;
        store.take_in(fs, note, new).await.unwrap();
        kept.unwrap().is_some()
    };
    let store = Store::new(STORE.into());
    store.opened(fs.as_ref(), note, OLD, OLD).await.unwrap();
    let of_agent = "# Beam\n\nIts own.\n\nSecond.\n";
    assert!(
        change(NOTE, OLD, of_agent).await,
        "nobody knows whose it was"
    );
    let changed = of_agent.replace("Its own.", "Its own, again.");
    assert!(!change(NOTE, of_agent, &changed).await);

    // "First, by hand." is written here, and the rest is there already.
    save_page(&fs, &cx.executor(), Some(&changed))
        .await
        .unwrap();
    let longer = OURS.replace("by hand.", "by hand. And more.");
    assert!(!change(NOTE, OURS, &longer).await, "it has all of it");
    let store = Store::new(STORE.into());
    let new_name = Path::new(THE_OTHER_NAME);
    store.note_moved(fs.as_ref(), note, new_name).await.unwrap();
    let without = "# Beam\n\nIts own.\n\nSecond.\n";
    assert!(change(THE_OTHER_NAME, &longer, without).await);
    // It comes back, and goes again.
    assert!(!change(THE_OTHER_NAME, without, OURS).await);
    assert!(change(THE_OTHER_NAME, OURS, without).await);

    // What was typed and is not saved yet is not in any list.
    let typed = without.replace("Its own.", "Typed here.");
    assert!(change(THE_OTHER_NAME, &typed, without).await);

    // Of a full disk nobody knows what it would have had.
    fs.set_full(true);
    let new = without.replace("Its own.", "Not noted down.");
    let store = Store::new(STORE.into());
    let written = store.note_written(fs.as_ref(), new_name, without, &new);
    assert!(written.await.is_err());
    fs.set_full(false);
    assert!(change(THE_OTHER_NAME, without, &new).await);
}

/// What is in the file beside the note, if there is one.
fn beside(fs: &FakeFs) -> Option<(PathBuf, String)> {
    let mut files = fs.files().into_iter();
    let path = files.find(|path| path.starts_with("/notes") && path != Path::new(NOTE))?;
    let text = text_of(fs, &path);
    Some((path, text))
}

/// Saves the page, and calls `between` after so many of the smallest steps. None if it was saved
/// before that.
async fn save_with(
    fs: &FakeFs,
    executor: &BackgroundExecutor,
    steps: usize,
    between: impl AsyncFnOnce(),
) -> Option<anyhow::Result<Saved>> {
    let mut saving = save_page(fs, executor, Some(OLD)).boxed_local();
    for _ in 0..steps {
        if futures::poll!(saving.as_mut()).is_ready() {
            return None;
        }
    }
    between().await;
    Some(saving.await)
}

/// Another program writes its version into the note after any step. It is in the file in the end, or
/// kept, and the text of the page is in the file or the page still has to save it.
#[gpui::test]
async fn another_program_may_write_after_every_step(cx: &mut TestAppContext) {
    let (mut over_ours, mut is_over) = (0, false);
    let executor = cx.executor();
    for steps in 0..STEPS {
        let fs = disk(cx, OLD).await;
        let mut had_ours = false;
        let saved = save_with(&fs, &executor, steps, async || {
            had_ours = text_of(&fs, NOTE.as_ref()) == OURS;
            fs.insert_file(NOTE, THEIRS.as_bytes().to_vec()).await;
        });
        let Some(saved) = saved.await else {
            is_over = true;
            continue;
        };
        let (text, kept) = (text_of(&fs, NOTE.as_ref()), kept_texts(&fs));
        assert_eq!(files_beside(&fs), 0);
        if text == THEIRS {
            assert_eq!(kept, [""; 0]);
            assert!(had_ours && saved.unwrap().kept.is_none());
        } else {
            assert_eq!((text.as_str(), kept), (OURS, vec![THEIRS.to_string()]));
            assert!(saved.unwrap().kept.is_some(), "it is told");
            over_ours += usize::from(had_ours);
        }
    }
    assert!(is_over, "more steps are needed");
    assert!(over_ours > 0, "it never came before the second change");
}

/// The other version cannot be kept then, so it goes back into the note, and the page must not
/// believe that its text is there.
#[gpui::test]
async fn a_full_disk_when_another_version_comes_out(cx: &mut TestAppContext) {
    let mut failed_after_it_was_saved = 0;
    let executor = cx.executor();
    for steps in 0..STEPS {
        let fs = disk(cx, OLD).await;
        let mut had_ours = false;
        let saved = save_with(&fs, &executor, steps, async || {
            had_ours = text_of(&fs, NOTE.as_ref()) == OURS;
            fs.insert_file(NOTE, THEIRS.as_bytes().to_vec()).await;
            fs.set_full(true);
        });
        let Some(saved) = saved.await else {
            continue;
        };
        assert_eq!(text_of(&fs, NOTE.as_ref()), THEIRS, "after {steps} steps");
        assert_eq!(kept_texts(&fs), [""; 0]);
        assert_eq!(files_beside(&fs), 0);
        if had_ours && let Err(error) = saved {
            assert!(format!("{error:#}").contains("could not be kept"));
            failed_after_it_was_saved += 1;
        }
    }
    assert!(failed_after_it_was_saved > 0);
}

/// The note has its old text and is not saved, or the new one and is.
#[gpui::test]
async fn the_disk_may_be_full_after_every_step(cx: &mut TestAppContext) {
    let mut stopped_in_the_first_file = 0;
    let executor = cx.executor();
    for steps in 0..STEPS {
        let fs = disk(cx, OLD).await;
        let saved = save_with(&fs, &executor, steps, async || {
            let is_begun = beside(&fs)
                .is_some_and(|(_, text)| text.len() < OURS.len() && OURS.starts_with(&text));
            if is_begun && text_of(&fs, NOTE.as_ref()) == OURS {
                stopped_in_the_first_file += 1;
            }
            fs.set_full(true);
        });
        let Some(saved) = saved.await else {
            continue;
        };
        let expected = if saved.is_ok() { OURS } else { OLD };
        assert_eq!(text_of(&fs, NOTE.as_ref()), expected);
        assert_eq!(kept_texts(&fs), [""; 0]);
        assert_eq!(files_beside(&fs), 0);
    }
    assert!(stopped_in_the_first_file > 0);
}

/// A program that has the first file open can write on in it when it has been looked at.
#[gpui::test]
async fn what_is_written_into_the_first_file_is_kept(cx: &mut TestAppContext) {
    let mut written = 0;
    let executor = cx.executor();
    for steps in 0..STEPS {
        let fs = disk(cx, OLD).await;
        let mut is_looked_at = false;
        let saved = save_with(&fs, &executor, steps, async || {
            let store = Store::new(STORE.into());
            let seen = store.seen(fs.as_ref(), NOTE.as_ref(), "file");
            if let Some((path, text)) = beside(&fs)
                && text == OLD
                && seen.await.unwrap().as_deref() == Some(OURS)
            {
                is_looked_at = true;
                fs.insert_file(path, THEIRS.as_bytes().to_vec()).await;
            }
        });
        if saved.await.is_some() && is_looked_at {
            written += 1;
            assert_eq!(text_of(&fs, NOTE.as_ref()), OURS);
            assert_eq!(kept_texts(&fs), [THEIRS]);
            assert_eq!(files_beside(&fs), 0);
        }
    }
    assert!(written > 0);
}

/// What was noted down last is not flushed, so after a power failure it can be the text before. Then
/// only the note itself tells whose the half of a text beside it is. It was flushed with its folder
/// before that was begun.
#[gpui::test]
async fn half_a_text_is_known_after_a_power_failure(cx: &mut TestAppContext) {
    let expected = hash(OLD.as_bytes());
    let label = format!("{}-{expected}", hash(b"note.md"));
    let half = &OURS.as_bytes()[..14];
    let without_its_end = [half, &[0; 9]].concat();
    for (note, seen, left, is_kept) in [
        (OURS, OLD, half, false),
        (OURS, OLD, without_its_end.as_slice(), false),
        (OURS, OLD, b"", false),
        (OURS, OLD, OURS.as_bytes(), false),
        // Changed by another program before the next start.
        (THEIRS, OURS, half, false),
        (THEIRS, OURS, without_its_end.as_slice(), false),
        // Nobody can know it now, so it is not thrown away.
        (THEIRS, OLD, half, true),
        (OURS, OLD, b"# Beam\n\nFirst, by others.\n", true),
    ] {
        let fs = disk(cx, note).await;
        let store = Store::new(STORE.into());
        store
            .note_folder(fs.as_ref(), "/notes".as_ref())
            .await
            .unwrap();
        store
            .remember(fs.as_ref(), NOTE.as_ref(), seen)
            .await
            .unwrap();
        let path = fs::path_beside(NOTE.as_ref(), &label);
        fs.insert_file(path, left.to_vec()).await;
        clean(fs.as_ref(), &store, |_| false).await.unwrap();
        assert_eq!(text_of(&fs, NOTE.as_ref()), note);
        assert_eq!(files_beside(&fs), 0);
        let left = String::from_utf8_lossy(left).into_owned();
        assert_eq!(kept_texts(&fs), Vec::from_iter(is_kept.then_some(left)));
    }
}

/// The program may stop between any two steps. Before the next start there is an old version in the
/// file or a new one, and after it nothing is lost and nothing is left beside the note.
#[gpui::test]
async fn it_may_stop_at_every_step(cx: &mut TestAppContext) {
    for cannot_change_places in [false, true] {
        for there in [OLD, THEIRS] {
            let mut ended_after = None;
            let mut halves = 0;
            for steps in 0..STEPS {
                let fs = disk(cx, there).await;
                fs.set_cannot_change_places(cannot_change_places);
                let executor = cx.executor();
                let mut saving = save_page(&fs, &executor, Some(OLD)).boxed_local();
                for _ in 0..steps {
                    if futures::poll!(saving.as_mut()).is_ready() {
                        ended_after.get_or_insert(steps);
                        break;
                    }
                }
                drop(saving);

                let text = text_of(&fs, NOTE.as_ref());
                assert!(text == there || text == OURS, "{text:?}");
                let half = beside(&fs).filter(|(_, left)| text == OURS && left.len() < OLD.len());
                halves += usize::from(half.is_some());
                // The next start can be later than the next change from elsewhere.
                let text = if half.is_some() && steps % 2 == 0 {
                    fs.insert_file(NOTE, OLD.as_bytes().to_vec()).await;
                    OLD.to_string()
                } else {
                    text
                };
                let store = Store::new(STORE.into());
                clean(fs.as_ref(), &store, |_| false).await.unwrap();
                assert_eq!(text_of(&fs, NOTE.as_ref()), text);
                assert_eq!(files_beside(&fs), 0, "after {steps} steps");
                let kept = kept_texts(&fs);
                if there == THEIRS {
                    assert!(
                        text == THEIRS || kept == [THEIRS],
                        "after {steps} steps: {text:?}, kept {kept:?}"
                    );
                    let told = store.all_untold(fs.as_ref()).await.unwrap();
                    assert_eq!(told.len(), kept.len());
                } else {
                    let is_whole = |kept: &String| kept == OLD || kept == OURS;
                    assert!(kept.iter().all(is_whole), "after {steps} steps: {kept:?}");
                    assert!(half.is_none() || kept.is_empty());
                }
            }
            assert_eq!(halves > 0, there == OLD && !cannot_change_places);
            assert!(ended_after.is_some(), "more steps are needed");
        }
    }
}

/// Where two files cannot change places, the program can stop in the middle of the text.
#[gpui::test]
async fn half_a_text_that_was_written_over_is_found(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let store = Store::new(STORE.into());
    store
        .put_aside(fs.as_ref(), NOTE.as_ref(), OLD.as_bytes())
        .await
        .unwrap();
    fs.write(NOTE.as_ref(), &OURS.as_bytes()[..12])
        .await
        .unwrap();
    clean(fs.as_ref(), &store, |_| false).await.unwrap();
    assert_eq!(kept_texts(&fs), [OLD]);
    let untold = store.all_untold(fs.as_ref()).await.unwrap();
    assert_eq!(untold[0].note, Path::new(NOTE));
    assert_eq!(untold[0].why(), Some(Why::LeftBehind));
}

/// Files of other programs, and one that is being used.
#[gpui::test]
async fn cleaning_up_touches_nothing_else(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    save_page(&fs, &cx.executor(), Some(OLD)).await.unwrap();
    let in_use = fs::path_beside(NOTE.as_ref(), "0-0");
    let others = [
        "/notes/.~lock.note.md#".as_ref(),
        "/notes/~note.tmp".as_ref(),
        "/notes/.note.md.tmp".as_ref(),
        in_use.as_path(),
    ];
    for path in others {
        fs.insert_file(path, b"of somebody else".to_vec()).await;
    }
    clean_up(fs.as_ref(), &Store::new(STORE.into()))
        .await
        .unwrap();
    for path in others {
        assert!(fs.is_file(path).await, "{path:?}");
    }
}

#[gpui::test]
async fn the_same_text_is_kept_once(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let store = Store::new(STORE.into());
    let keep = async |text: &str, missing: Option<&[String]>| {
        store
            .keep(
                fs.as_ref(),
                NOTE.as_ref(),
                text.as_bytes(),
                missing,
                Why::CameWhileSaving,
            )
            .await
            .unwrap()
    };
    let theirs = keep(THEIRS, None).await;
    assert_eq!(keep(THEIRS, None).await, theirs);
    let missing = ["Theirs.".to_string()];
    let other = THEIRS.replace("# Beam", "# Plate");
    assert_eq!(keep(&other, Some(&missing)).await, theirs);
    let last = keep(&other, None).await;
    let versions = store.versions(fs.as_ref(), NOTE.as_ref()).await.unwrap();
    assert_eq!(versions, [last, theirs]);
    assert_eq!(kept_texts(&fs).len(), 2);
}

/// Names that a note can have, and a renaming in between, do not hide a version or change the order.
#[gpui::test]
async fn the_newest_is_the_first_whatever_the_name(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let store = Store::new(STORE.into());
    for (first, then) in [
        ("/notes/Zinc.md", "/notes/Alloy.md"),
        (
            "/notes/Älter 2020-01-01 10.10.10.100.md",
            "/notes/.hidden.md",
        ),
    ] {
        let (first, then) = (Path::new(first), Path::new(then));
        let why = Why::GaveWay;
        let older = store.keep(fs.as_ref(), first, b"one", None, why).await;
        let older = older.unwrap();
        assert!(
            older.when().unwrap()
                > "2026-01-01T00:00:00Z"
                    .parse::<chrono::DateTime<chrono::Utc>>()
                    .unwrap()
        );
        store.note_moved(fs.as_ref(), first, then).await.unwrap();
        let older = store.moved(&older, then);
        let newer = store.keep(fs.as_ref(), then, b"two", None, why).await;
        let newer = newer.unwrap();
        let note = store.note_of(fs.as_ref(), &older.path).await.unwrap();
        assert_eq!(note, then);
        let versions = store.versions(fs.as_ref(), then).await.unwrap();
        assert_eq!(versions, [newer, older]);
    }
}

/// Real files, as a fake disk knows nothing of rights, links and attributes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod on_disk {
    use super::*;
    use fs::RealFs;
    use rustix::fs::{XattrFlags, getxattr, setxattr};
    use std::{
        os::unix::fs::{MetadataExt as _, PermissionsExt as _},
        sync::atomic::{AtomicBool, Ordering},
    };

    struct Disk {
        folder: tempfile::TempDir,
        fs: Arc<RealFs>,
        store: Store,
        executor: BackgroundExecutor,
    }

    impl Disk {
        fn new(cx: &TestAppContext) -> Self {
            cx.executor().allow_parking();
            let folder = tempfile::tempdir().unwrap();
            std::fs::create_dir(folder.path().join("notes")).unwrap();
            let this = Self {
                fs: RealFs::new(None, cx.executor()),
                store: Store::new(folder.path().join("kept")),
                executor: cx.executor(),
                folder,
            };
            std::fs::write(this.note(), OLD).unwrap();
            this
        }

        fn note(&self) -> PathBuf {
            self.folder.path().join("notes/note.md")
        }

        async fn save(&self, note: &Path, text: &str, old: &str) -> anyhow::Result<Saved> {
            let new = new_text(text, Some(old));
            save(self.fs.as_ref(), &self.executor, &self.store, note, new).await
        }

        fn names(&self) -> Vec<String> {
            let entries = std::fs::read_dir(self.folder.path().join("notes")).unwrap();
            let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
            let mut names = names.collect::<Vec<_>>();
            names.sort();
            names
        }
    }

    fn read(path: impl AsRef<Path>) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[gpui::test]
    async fn rights_attributes_and_times(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let note = disk.note();
        std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o640)).unwrap();
        let has_attributes =
            setxattr(&note, "user.of_another_program", b"7", XattrFlags::empty()).is_ok();
        let before = std::fs::metadata(&note).unwrap();

        let saved = disk.save(&note, OURS, OLD).await.unwrap();
        assert_eq!(read(&note), OURS);
        assert_eq!(disk.names(), ["note.md"]);
        let after = std::fs::metadata(&note).unwrap();
        // On Linux the date cannot be passed on, so it is the first file again.
        assert_eq!(after.ino() == before.ino(), cfg!(target_os = "linux"));
        assert_eq!(after.nlink(), 1);
        assert_eq!(after.created().unwrap(), before.created().unwrap());
        assert_eq!(after.mode(), before.mode());
        assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));
        assert_eq!(after.modified().unwrap(), saved.mtime.timestamp_for_user());
        assert!(after.modified().unwrap() >= before.modified().unwrap());
        if has_attributes {
            let mut value = [0; 8];
            let length = getxattr(&note, "user.of_another_program", &mut value[..]).unwrap();
            assert_eq!(&value[..length], b"7");
        }
    }

    #[gpui::test]
    async fn a_link_stays_and_its_file_is_written(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let link = disk.folder.path().join("link.md");
        std::os::unix::fs::symlink("notes/note.md", &link).unwrap();
        let created = || std::fs::metadata(disk.note()).unwrap().created().unwrap();
        let before = created();
        disk.save(&link, OURS, OLD).await.unwrap();
        assert_eq!(created(), before);
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(read(disk.note()), OURS);
    }

    /// The folder above it can be open to everybody on the computer.
    #[gpui::test]
    async fn nobody_else_can_read_what_is_kept(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let theirs = disk.save(&disk.note(), OURS, "Another.\n").await.unwrap();
        let kept = theirs.kept.unwrap().path;
        for folder in [
            kept.parent().unwrap(),
            kept.parent().unwrap().parent().unwrap(),
        ] {
            let mode = std::fs::metadata(folder).unwrap().mode();
            assert_eq!(mode & 0o777, 0o700, "{folder:?}");
        }
    }

    /// Whoever reads the note at this moment, as a sync program does, is to read one text to its end.
    #[gpui::test]
    async fn a_file_that_is_open_elsewhere_stays_as_it_is(cx: &mut TestAppContext) {
        use std::io::{Read as _, Write as _};

        let disk = Disk::new(cx);
        let created = || std::fs::metadata(disk.note()).unwrap().created().unwrap();
        let before = created();
        let mut old = OLD.to_string();
        for (round, writes) in [false, true, false].into_iter().enumerate() {
            let mut options = std::fs::File::options();
            let mut open = options.read(true).append(writes).open(disk.note()).unwrap();
            let ours = format!("{OURS}\nRound {round}.\n");
            disk.save(&disk.note(), &ours, &old).await.unwrap();
            assert_eq!(read(disk.note()), ours);
            assert_eq!(disk.names(), ["note.md"]);
            if writes {
                open.write_all(b"More.\n").unwrap();
                assert_eq!(read(disk.note()), ours, "not in the middle of the new text");
            } else {
                let mut text = String::new();
                open.read_to_string(&mut text).unwrap();
                assert_eq!(text, old);
            }
            old = ours;
        }
        assert_eq!(created() == before, cfg!(target_os = "macos"));
        let last = created();
        disk.save(&disk.note(), OURS, &old).await.unwrap();
        assert_eq!(created(), last, "closed again");
    }

    /// Another program can still have such a file open, and would write on in the middle of the note.
    #[gpui::test]
    async fn a_file_with_another_version_does_not_come_back(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        std::fs::write(disk.note(), THEIRS).unwrap();
        let inode = || std::fs::metadata(disk.note()).unwrap().ino();
        let before = inode();
        let saved = disk.save(&disk.note(), OURS, OLD).await.unwrap();
        assert_eq!(read(saved.kept.unwrap().path), THEIRS);
        assert_eq!(read(disk.note()), OURS);
        assert_ne!(inode(), before);
        assert_eq!(disk.names(), ["note.md"]);
    }

    /// The second name of a file would go on having the old text.
    #[gpui::test]
    async fn a_file_with_two_names_keeps_both(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let other = disk.folder.path().join("other.md");
        std::fs::hard_link(disk.note(), &other).unwrap();
        disk.save(&disk.note(), OURS, OLD).await.unwrap();
        assert_eq!(read(disk.note()), OURS);
        assert_eq!(read(other), OURS);
    }

    #[gpui::test]
    async fn a_note_that_must_not_be_written_is_not(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let note = disk.note();
        std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o444)).unwrap();
        if std::fs::OpenOptions::new().write(true).open(&note).is_ok() {
            return; // Nothing is forbidden to this user.
        }
        let error = disk.save(&note, OURS, OLD).await.err().unwrap();
        assert!(error.to_string().contains("ermission denied"), "{error:#}");
        assert_eq!(read(&note), OLD);
        assert_eq!(disk.names(), ["note.md"]);
    }

    #[gpui::test]
    async fn a_folder_that_cannot_be_written_in(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let folder = disk.folder.path().join("notes");
        let set_mode = |mode| {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        std::fs::write(disk.note(), THEIRS).unwrap();
        set_mode(0o555);
        let saved = disk.save(&disk.note(), OURS, OLD).await;
        set_mode(0o755);
        assert_eq!(read(disk.note()), OURS);
        assert_eq!(read(saved.unwrap().kept.unwrap().path), THEIRS);
        assert_eq!(disk.names(), ["note.md"]);
    }

    /// Shorter and longer texts, in the place of the old one.
    #[gpui::test]
    async fn writing_over(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        for text in ["", "a", OURS, "b", &OURS.repeat(3000), OLD] {
            let mtime = disk.fs.overwrite(&disk.note(), text.as_bytes()).await;
            assert_eq!(read(disk.note()), text);
            let metadata = std::fs::metadata(disk.note()).unwrap();
            let modified = metadata.modified().unwrap();
            assert_eq!(modified, mtime.unwrap().timestamp_for_user());
        }
    }

    /// `cargo test -p suzuri_kept --lib -- --ignored --nocapture what_one_save_costs`
    #[gpui::test]
    #[ignore = "a measurement"]
    async fn what_one_save_costs(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let paragraph = "A sentence of the note, with $M = q L^2 / 8$ in it.\n\n";
        let text = |round: usize| format!("Round {round}.\n\n{}", paragraph.repeat(1300));
        let mut before = Vec::new();
        let mut now = Vec::new();
        for round in 1..=200 {
            let started = std::time::Instant::now();
            let rope = text(round).as_str().into();
            let saved = disk.fs.save(&disk.note(), &rope, LineEnding::Unix).await;
            saved.unwrap();
            before.push(started.elapsed());
            let started = std::time::Instant::now();
            let saved = disk
                .save(&disk.note(), &text(round + 1), &text(round))
                .await;
            assert_eq!(saved.unwrap().kept, None);
            now.push(started.elapsed());
        }
        for (name, mut times) in [("before", before), ("now", now)] {
            times.sort();
            println!(
                "{} letters, {name}: half of them under {:?}, 95 of 100 under {:?}, all under {:?}",
                text(1).len(),
                times[times.len() / 2],
                times[times.len() * 95 / 100],
                times[times.len() - 1]
            );
        }
    }

    /// Another program puts its versions there as fast as it can, while the page is saved again and
    /// again. Every one of them is somewhere in the end: written over by that program itself, kept,
    /// or in the file.
    #[gpui::test]
    async fn whatever_comes_in_between_is_kept(cx: &mut TestAppContext) {
        use rustix::fs::{CWD, RenameFlags, renameat_with};

        const VERSIONS: usize = 60;
        let disk = Disk::new(cx);
        let is_over = Arc::new(AtomicBool::new(false));
        let other_program = std::thread::spawn({
            let (note, is_over) = (disk.note(), is_over.clone());
            let beside = disk.folder.path().join("theirs");
            move || {
                let mut found = String::new();
                for count in 0..VERSIONS {
                    std::fs::write(&beside, format!("{OLD}\nTheirs {count}.\n")).unwrap();
                    // An hour old, as a sync program sets it.
                    let file = std::fs::File::options().write(true).open(&beside).unwrap();
                    let hour = std::time::Duration::from_secs(3600);
                    file.set_modified(SystemTime::now() - hour).unwrap();
                    renameat_with(CWD, &beside, CWD, &note, RenameFlags::EXCHANGE).unwrap();
                    found += &read(&beside);
                    std::thread::sleep(std::time::Duration::from_millis(3));
                }
                is_over.store(true, Ordering::Relaxed);
                found
            }
        });
        let mut old = OLD.to_string();
        let mut round = 0;
        while !is_over.load(Ordering::Relaxed) {
            let ours = format!("{OLD}\nOurs {round}.\n");
            disk.save(&disk.note(), &ours, &old).await.unwrap();
            old = ours;
            round += 1;
        }

        let mut found = other_program.join().unwrap() + &read(disk.note());
        let versions = disk.store.versions(disk.fs.as_ref(), &disk.note()).await;
        let versions = versions.unwrap();
        assert!(!versions.is_empty(), "nothing came in between");
        for kept in &versions {
            found += &read(&kept.path);
        }
        for count in 0..VERSIONS {
            assert!(found.contains(&format!("Theirs {count}.\n")), "{count}");
        }
        assert_eq!(disk.names(), ["note.md"]);
    }
}

#[test]
fn second_files_are_known_by_their_names() {
    for (second, note) in [
        (
            "a/note.sync-conflict-20261225-101010-ABCDEFG.md",
            "a/note.md",
        ),
        ("note (conflicted copy 2026-12-25 101010).md", "note.md"),
        (
            "note (My Laptop's conflicted copy 2026-12-25).md",
            "note.md",
        ),
        ("note (2) (Case Conflict).md", "note (2).md"),
    ] {
        assert_eq!(note_of_second_file(second.as_ref()), Some(note.into()));
    }
    for name in [
        "note.md",
        "note (2).md",
        "a.sync-conflict-1.txt",
        "note.old.md",
    ] {
        assert_eq!(note_of_second_file(name.as_ref()), None);
    }
}
