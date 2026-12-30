use super::*;
use crate::store::hash;
use encoding_rs::UTF_8;
use fs::{FakeFs, Fs, MTime};
use futures::FutureExt as _;
use gpui::{BackgroundExecutor, TestAppContext};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use text::LineEnding;

mod questions;
mod taking_apart;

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

/// What came of a save that wrote the note, and that came upon at most one other version.
struct Done {
    mtime: MTime,
    kept: Option<Kept>,
}

fn done(mut saved: Saved) -> anyhow::Result<Done> {
    let kept = saved.kept.pop();
    assert_eq!(saved.kept, []);
    let mtime = saved.mtime?;
    Ok(Done { mtime, kept })
}

async fn save_page(
    fs: &FakeFs,
    executor: &BackgroundExecutor,
    expected: Option<&str>,
) -> anyhow::Result<Done> {
    let store = Store::new(STORE.into());
    let new = new_text(OURS, expected);
    done(save(fs, executor, &store, Path::new(NOTE), new).await)
}

fn text_of(fs: &FakeFs, path: &Path) -> String {
    String::from_utf8(fs.read_file_sync(path).unwrap()).unwrap()
}

/// The page of a note has another name, and keeps it.
async fn rename(fs: &FakeFs, store: &Store, old: &Path, new: &Path) {
    let home = store.home(fs, old).await.unwrap();
    report(store, fs, &home, new).await.unwrap();
}

async fn report(
    store: &Store,
    fs: &FakeFs,
    home: &Home,
    new: &Path,
) -> anyhow::Result<Vec<KeptEvent>> {
    let page = Task::ready(Some(home.clone())).shared();
    let moves = vec![(home.name.clone(), new.to_path_buf(), None, Some(page))];
    let batch = Arc::new((uuid::Uuid::new_v4(), moves));
    store.names.lock().pending.push_back(batch);
    store.flush_names(fs).await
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

    // A second page that has not heard of what the first one saved.
    let (fs, store) = (disk(cx, OLD).await, Store::new(STORE.into()));
    let executor = cx.executor();
    let first = new_text(OURS, Some(OLD));
    done(save(fs.as_ref(), &executor, &store, NOTE.as_ref(), first).await).unwrap();
    let second = NewText {
        page: 2,
        ..new_text(THEIRS, Some(OLD))
    };
    let saved = done(save(fs.as_ref(), &executor, &store, NOTE.as_ref(), second).await);
    assert_eq!(text_of(&fs, &saved.unwrap().kept.unwrap().path), OURS);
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

/// It comes after the file was read and before it is written, where two files cannot change places.
#[gpui::test]
async fn what_comes_right_before_writing_in_place_is_kept(cx: &mut TestAppContext) {
    let mut found = 0;
    for steps in 0..STEPS {
        let fs = disk(cx, OLD).await;
        fs.set_cannot_change_places(true);
        let executor = cx.executor();
        let mut saving = save_page(&fs, &executor, Some(OLD)).boxed_local();
        for _ in 0..steps {
            if futures::poll!(saving.as_mut()).is_ready() {
                assert!(found > 0, "nothing came in between");
                return;
            }
        }
        // Of what this one has, nothing is on the page.
        fs.write(NOTE.as_ref(), THEIRS.as_bytes()).await.unwrap();
        let saved = saving.await.unwrap();
        // It is the last one if it came after the page was written.
        if text_of(&fs, NOTE.as_ref()) == OURS {
            assert_eq!(
                text_of(&fs, &saved.kept.unwrap().path),
                THEIRS,
                "after {steps} steps"
            );
            found += 1;
        } else {
            assert_eq!(text_of(&fs, NOTE.as_ref()), THEIRS, "after {steps} steps");
        }
        assert_eq!(files_beside(&fs), 0);
    }
    panic!("more steps are needed");
}

/// At whatever step of a save the folder gets another name, once or twice, what another program wrote
/// is in the note, or kept and told of, and so is what it writes on right then in the file it has
/// open. If the save failed, that can be at the next start.
#[gpui::test]
async fn a_folder_that_moves_hides_no_words(cx: &mut TestAppContext) {
    let mut faults = Vec::new();
    let last = format!("{THEIRS}\nTheir last words.\n");
    for (cannot_change_places, writes_on) in [(false, false), (true, false), (false, true)] {
        for again_after in [None, Some(1), Some(2), Some(3), Some(5)] {
            let mut has_ended = false;
            for steps in 0..STEPS {
                let fs = disk(cx, THEIRS).await;
                fs.set_cannot_change_places(cannot_change_places);
                let (executor, store) = (cx.executor(), Store::new(STORE.into()));
                let new = new_text(OURS, Some(OLD));
                let mut saving =
                    save(fs.as_ref(), &executor, &store, NOTE.as_ref(), new).boxed_local();
                let mut saved = None;
                let mut folder = "/notes";
                let mut theirs = THEIRS;
                for (steps, to) in [(Some(steps), "/moved"), (again_after, "/last")] {
                    for _ in 0..steps.unwrap_or_default() {
                        if saved.is_none() {
                            saved = saving.as_mut().now_or_never();
                        }
                    }
                    has_ended |= saved.is_some() && folder == "/notes";
                    if steps.is_some() {
                        fs.rename(folder.as_ref(), to.as_ref(), Default::default())
                            .await
                            .unwrap();
                        folder = to;
                    }
                    if writes_on && to == "/moved" {
                        let files = fs.files().into_iter();
                        let mut files = files.filter(|file| file.starts_with(folder));
                        if let Some(open) = files.find(|file| text_of(&fs, file) == THEIRS) {
                            // It is at rest a moment later.
                            fs.set_next_mtime(SystemTime::now() - Duration::from_millis(800));
                            fs.write(&open, last.as_bytes()).await.unwrap();
                            theirs = &last;
                        }
                    }
                }
                if has_ended {
                    break;
                }
                let saved = match saved {
                    Some(saved) => saved,
                    None => saving.as_mut().await,
                };
                // This run of the program is over.
                drop(saving);
                drop(store);
                let text = text_of(&fs, &Path::new(folder).join("note.md"));
                let mut kept = saved.kept;
                if saved.mtime.is_err() {
                    kept.extend(started_again(&fs, &Path::new(folder).join("note.md")).await);
                }
                let is_told = kept.iter().any(|kept| text_of(&fs, &kept.path) == theirs);
                if text != theirs && !is_told {
                    faults.push(format!(
                        "cannot change places {cannot_change_places}, writes on {writes_on}, after \
                         {steps} steps, again after {again_after:?}: {:?}, {text:?}, {:?}",
                        saved.mtime,
                        fs.files()
                    ));
                }
            }
            assert!(has_ended, "more steps are needed");
        }
    }
    assert!(faults.is_empty(), "{}: {faults:#?}", faults.len());
}

/// The program ends at whatever step of a save, and the folder got another name right before. What
/// another program wrote is in a note, or told of once a note of the folder is opened, and so is the
/// text of the page as soon as it was in the folder.
#[gpui::test]
async fn a_folder_that_moved_as_the_program_ended_hides_no_words(cx: &mut TestAppContext) {
    let mut faults = Vec::new();
    for ([is_new, is_written_over], ends_after) in [[false, false], [true, false], [false, true]]
        .into_iter()
        .flat_map(|how| [0, 1, 2, 3, 5, 8].map(|steps| (how, steps)))
    {
        let mut has_ended = false;
        for steps in 0..STEPS {
            let fs = FakeFs::new(cx.executor());
            let name = if is_new { "other.md" } else { "note.md" };
            fs.insert_tree("/notes", json!({ name: THEIRS })).await;
            fs.set_cannot_change_places(is_written_over);
            let (executor, store) = (cx.executor(), Store::new(STORE.into()));
            let new = new_text(OURS, (!is_new).then_some(OLD));
            let mut saving = save(fs.as_ref(), &executor, &store, NOTE.as_ref(), new).boxed_local();
            has_ended = (0..steps).any(|_| saving.as_mut().now_or_never().is_some());
            if has_ended {
                break;
            }
            fs.rename("/notes".as_ref(), "/moved".as_ref(), Default::default())
                .await
                .unwrap();
            let _ = (0..ends_after).any(|_| saving.as_mut().now_or_never().is_some());
            drop(saving);
            drop(store);

            let files = || {
                let files = fs.files().into_iter();
                files.filter(|file| !file.starts_with(STORE))
            };
            let before = files().map(|file| text_of(&fs, &file)).collect::<Vec<_>>();
            let kept = started_again(&fs, &Path::new("/moved").join(name)).await;
            let mut after = files().collect::<Vec<_>>();
            let is_tidy = after
                .iter()
                .all(|file| file.extension().is_some_and(|extension| extension == "md"));
            after.extend(kept.into_iter().map(|kept| kept.path));
            let after = after.iter().map(|file| text_of(&fs, file));
            let after = after.collect::<Vec<_>>();
            for text in [OURS, THEIRS].map(String::from) {
                let was_there = text == THEIRS || before.contains(&text);
                if !is_tidy || was_there && !after.contains(&text) {
                    faults.push(format!(
                        "new {is_new}, written over {is_written_over}, moved after {steps} steps, ended after {ends_after} more: \
                         {before:?} became {after:?}, tidy {is_tidy}",
                    ));
                }
            }
        }
        assert!(has_ended, "more steps are needed");
    }
    assert!(faults.is_empty(), "{}: {faults:#?}", faults.len());
}

/// All that is told when the program starts again, and `note` is opened.
async fn started_again(fs: &FakeFs, note: &Path) -> Vec<Kept> {
    let store = Store::new(STORE.into());
    let mut told = clean_up(fs, &store).await.unwrap();
    told.extend(store.all_untold(fs).await.unwrap());
    let text = text_of(fs, note);
    told.extend(store.opened(fs, note, &text, &text).await.unwrap());
    told
}

/// A second copy of the program, or one on another computer that has the same folder, is in the
/// middle of a save. Whoever opens the note meanwhile takes nothing away from it, also if the folder
/// could not be noted down.
#[gpui::test]
async fn what_a_program_is_at_is_left_to_it(cx: &mut TestAppContext) {
    let note = Path::new(NOTE);
    for is_noted in [true, false] {
        let mut was_there = 0;
        for steps in 0..STEPS {
            let fs = disk(cx, THEIRS).await;
            if !is_noted {
                fs.set_read_only_path("/kept/.folders".as_ref());
            }
            let (executor, store) = (cx.executor(), Store::new(STORE.into()));
            let new = new_text(OURS, Some(OLD));
            let mut saving = save(fs.as_ref(), &executor, &store, note, new).boxed_local();
            if (0..steps).any(|_| saving.as_mut().now_or_never().is_some()) {
                break;
            }
            let there = beside(&fs, "/notes");
            if there.is_empty() {
                continue;
            }
            was_there += 1;
            let text = text_of(&fs, note);
            for folder in [STORE, "/elsewhere"] {
                let other = Store::new(folder.into());
                let opened = other.opened(fs.as_ref(), note, &text, &text).await;
                opened.unwrap();
                assert_eq!(beside(&fs, "/notes"), there, "{folder}, after {steps}");
            }
            let saved = saving.await;
            saved.mtime.unwrap();
            assert_eq!(saved.recorded, is_noted);
            assert_eq!(text_of(&fs, note), OURS);
            let kept = saved.kept.iter().map(|kept| text_of(&fs, &kept.path));
            assert_eq!(kept.collect::<Vec<_>>(), [THEIRS], "after {steps} steps");
        }
        assert!(was_there > 3, "{was_there}");
    }
}

/// What an ended program left is told of at the first opening and not at the next ones, at whatever
/// step it ended, also where the file cannot be removed, and also if an older version has the words.
/// If the folder moved, what was kept already is under the old name, and the start tells of it.
#[gpui::test]
async fn what_was_left_is_told_of_once(cx: &mut TestAppContext) {
    let older = format!("{THEIRS}\nAn older paragraph.\n");
    let rows = [[false, false], [true, false], [true, true]];
    let rows = rows.into_iter().flat_map(|row| [(row, false), (row, true)]);
    for ([stays, is_older_there], moves) in rows {
        let mut has_ended = false;
        for steps in 0..STEPS {
            let fs = disk(cx, THEIRS).await;
            let store = Store::new(STORE.into());
            if is_older_there {
                let keep = store.keep(
                    fs.as_ref(),
                    NOTE.as_ref(),
                    older.as_bytes(),
                    None,
                    Why::GaveWay,
                );
                let kept = keep.await.unwrap();
                store.mark_told(fs.as_ref(), &kept).await.unwrap();
            }
            let (executor, new) = (cx.executor(), new_text(OURS, Some(OLD)));
            let mut saving = save(fs.as_ref(), &executor, &store, NOTE.as_ref(), new).boxed_local();
            while text_of(&fs, NOTE.as_ref()) != OURS {
                assert!(futures::poll!(saving.as_mut()).is_pending());
            }
            has_ended = (0..steps).any(|_| saving.as_mut().now_or_never().is_some());
            if has_ended {
                break;
            }
            drop(saving);
            drop(store);
            let folder = if moves { "/moved" } else { "/notes" };
            if moves {
                let to = folder.as_ref();
                fs.rename("/notes".as_ref(), to, Default::default())
                    .await
                    .unwrap();
            }
            let left = beside(&fs, folder).len();
            if stays {
                fs.set_read_only_path(folder.as_ref());
            }
            let mut told = Vec::new();
            for _ in 0..3 {
                let store = Store::new(STORE.into());
                let note = Path::new(folder).join("note.md");
                let mut kept = Vec::new();
                if moves {
                    kept.extend(clean_up(fs.as_ref(), &store).await.unwrap());
                    kept.extend(store.all_untold(fs.as_ref()).await.unwrap());
                }
                kept.extend(store.opened(fs.as_ref(), &note, OURS, OURS).await.unwrap());
                for kept in &kept {
                    assert!(text_of(&fs, &kept.path).contains("Theirs."));
                    store.mark_told(fs.as_ref(), kept).await.unwrap();
                }
                told.push(kept.len());
            }
            let row = format!(
                "stays {stays}, older {is_older_there}, moves {moves}, after {steps} steps: {told:?}"
            );
            assert_eq!(told[1..], [0, 0], "{row}");
            assert!(told[0] == 1 || moves && told[0] == 2, "{row}");
            assert_eq!(beside(&fs, folder).len(), if stays { left } else { 0 });
        }
        assert!(has_ended, "more steps are needed");
    }
}

fn beside(fs: &FakeFs, folder: &str) -> Vec<PathBuf> {
    let mut files = fs.files();
    files.retain(|file| {
        let name = file.file_name().unwrap().to_string_lossy();
        file.starts_with(folder) && fs::label_beside(&name).is_some()
    });
    files
}

/// The old text need not fit the encoding that the note is to have from now on.
#[gpui::test]
async fn a_note_gets_another_encoding(cx: &mut TestAppContext) {
    let there = OLD.replace("First.", "$θ = π$");
    for cannot_change_places in [false, true] {
        let fs = disk(cx, &there).await;
        fs.set_cannot_change_places(cannot_change_places);
        let store = Store::new(STORE.into());
        let mut new = new_text("La clé.\n", Some(&there));
        new.format.encoding = encoding_rs::WINDOWS_1252;
        let saved = save(fs.as_ref(), &cx.executor(), &store, NOTE.as_ref(), new).await;
        let saved = done(saved);
        saved.unwrap();
        assert_eq!(fs.read_file_sync(NOTE).unwrap(), b"La cl\xe9.\n");
        assert!(
            kept_texts(&fs).is_empty(),
            "the page already had the old text"
        );
        assert_eq!(files_beside(&fs), 0);
    }
}

/// An agent writes a paragraph word by word into the file, and the page follows.
#[gpui::test]
async fn a_paragraph_that_grows_is_not_kept_again_and_again(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let (fs, note) = (fs.as_ref(), Path::new(NOTE));
    let store = Store::new(STORE.into());
    let mut page = OLD.to_string();
    for _ in 0..50 {
        let new = format!("{} more\n", page.trim_end());
        let kept = store.keep_before(fs, note, &page, &new, Why::GaveWay);
        assert_eq!(kept.await.unwrap(), None);
        store.take_in(fs, note, &new).await.unwrap();
        page = new;
    }
    assert_eq!(kept_texts(fs).len(), 0);
    // Of a number that is written on, the first one is something else.
    let short = page.replace("First.", "Turns = 1");
    let long = page.replace("First.", "Turns = 10");
    let kept = store.keep_before(fs, note, &short, &long, Why::GaveWay);
    kept.await.unwrap();
    assert_eq!(kept_texts(fs), [short]);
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

/// Somebody can delete it at any moment of the saving, until the file has the new text.
#[gpui::test]
async fn a_note_that_is_gone_is_not_made_again_unasked(cx: &mut TestAppContext) {
    let mut wrong = Vec::new();
    for cannot_change_places in [false, true] {
        let mut tried = 0;
        for steps in 0..STEPS {
            let fs = disk(cx, OLD).await;
            fs.set_cannot_change_places(cannot_change_places);
            let executor = cx.executor();
            let mut saving = save_page(&fs, &executor, Some(OLD)).boxed_local();
            let mut is_over = false;
            for _ in 0..steps {
                is_over = futures::poll!(saving.as_mut()).is_ready();
                if is_over {
                    break;
                }
            }
            if is_over || text_of(&fs, NOTE.as_ref()) != OLD {
                break;
            }
            fs.remove_file(NOTE.as_ref(), Default::default())
                .await
                .unwrap();
            let error = saving.await.err().map(|error| error.to_string());
            let files = fs.files().into_iter();
            let there = files
                .filter(|path| path.starts_with("/notes"))
                .collect::<Vec<_>>();
            if error.as_deref() != Some(IS_GONE) || !there.is_empty() {
                wrong.push((cannot_change_places, steps, error, there));
            }
            tried += 1;
        }
        assert!(tried > 0 && tried < STEPS, "{tried} steps were tried");
    }
    assert!(
        wrong.is_empty(),
        "cannot change places, steps, error, files: {wrong:#?}"
    );

    // Asked for, it is made again, with its folder.
    let fs = disk(cx, OLD).await;
    let all = fs::RemoveOptions {
        recursive: true,
        ignore_if_not_exists: false,
    };
    fs.remove_dir("/notes".as_ref(), all).await.unwrap();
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

/// The program can be open for weeks.
#[gpui::test]
async fn old_versions_are_tidied_away_while_the_program_runs(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    cx.update(|cx| KeptVersions::init(STORE.into(), fs.clone(), cx));
    let kept_versions = cx.read(KeptVersions::global).unwrap();
    kept_versions.update(cx, |kept_versions, cx| kept_versions.clean_up(cx));
    cx.run_until_parked();
    let store = Store::new(STORE.into());
    for text in ["one", "two"] {
        let keep = store.keep(
            fs.as_ref(),
            NOTE.as_ref(),
            text.as_bytes(),
            None,
            Why::GaveWay,
        );
        let kept = keep.await.unwrap();
        store.mark_told(fs.as_ref(), &kept).await.unwrap();
        if text == "one" {
            let old = kept
                .path
                .with_file_name("note, 2020-01-31 10.20.30.456, x.md");
            fs.rename(&kept.path, &old, Default::default())
                .await
                .unwrap();
        }
    }
    let home = store.home(fs.as_ref(), NOTE.as_ref()).await.unwrap();
    for _ in 0..3 {
        assert_eq!(kept_texts(&fs).len(), 2);
        cx.executor()
            .advance_clock(Duration::from_secs(60 * 60 - 1));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(kept_texts(&fs), ["two"]);
        fs.write(
            &store
                .folder_of(&home)
                .join("note, 2020-01-31 10.20.30.456, x.md"),
            b"one",
        )
        .await
        .unwrap();
    }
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
    fs.insert_file(note, THEIRS.into()).await;
    assert_eq!(store.opened(fs, note, THEIRS, OURS).await.unwrap(), []);
    fs.insert_file(note, OLD.into()).await;
    let kept = store.opened(fs, note, OLD, OLD).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].why(), Some(Why::WhileClosed));
    assert_eq!(text_of(fs, &kept[0].path), THEIRS);
    store.mark_told(fs, &kept[0]).await.unwrap();
    assert_eq!(store.opened(fs, note, OLD, OLD).await.unwrap(), []);
}

/// A page has read the file, and says so only when another one is saved. What was typed in that one
/// is told of all the same if it goes while the note is closed.
#[gpui::test]
async fn a_page_that_reads_late_hides_nothing(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let (fs, note) = (fs.as_ref(), Path::new(NOTE));
    let store = Store::new(STORE.into());
    store.opened(fs, note, OLD, OLD).await.unwrap();
    let new = new_text(OURS, Some(OLD));
    done(save(fs, &cx.executor(), &store, note, new).await).unwrap();
    store.take_in(fs, note, OLD).await.unwrap();

    fs.insert_file(note, THEIRS.into()).await;
    let store = Store::new(STORE.into());
    let told = store.opened(fs, note, THEIRS, THEIRS).await.unwrap();
    let told = told.iter().map(|kept| text_of(fs, &kept.path));
    assert_eq!(told.collect::<Vec<_>>(), [OURS]);
}

/// Whether the student is told of it when an agent changes a note.
#[gpui::test]
async fn what_was_not_read_goes_along_with_the_note(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let store = Store::new(STORE.into());
    let (old, new) = (Path::new(NOTE), Path::new("/notes/other.md"));
    let written = SystemTime::UNIX_EPOCH + Duration::from_secs(5000);
    let unread = vec![
        Unread::new("First.", written),
        Unread::new("Second.", written),
    ];
    store.set_unread(fs.as_ref(), old, &unread).await.unwrap();
    rename(&fs, &store, old, new).await;
    assert_eq!(store.unread(fs.as_ref(), old).await.unwrap(), []);
    let found = store.unread(fs.as_ref(), new).await.unwrap();
    assert_eq!(found, unread);
    assert!(found[0].is("First.") && !found[0].is("Second."));
    store.set_unread(fs.as_ref(), new, &[]).await.unwrap();
    assert_eq!(store.unread(fs.as_ref(), new).await.unwrap(), []);
}

#[gpui::test]
async fn it_is_known_who_wrote_a_paragraph(cx: &mut TestAppContext) {
    const THE_OTHER_NAME: &str = "/notes/other name.md";
    let fs = disk(cx, OLD).await;
    let note = Path::new(NOTE);
    // Each time with a new store, as after a restart.
    let change = async |note: &'static str, old: &str, new: &str| {
        let store = Store::new(STORE.into());
        let (fs, note) = (fs.as_ref(), Path::new(note));
        fs.insert_file(note, new.into()).await;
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
    rename(&fs, &store, note, new_name).await;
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

/// The program may stop between any two steps. Before the next start there is an old version in the
/// file or a new one, and after it nothing is lost and nothing is left beside the note.
#[gpui::test]
async fn it_may_stop_at_every_step(cx: &mut TestAppContext) {
    for cannot_change_places in [false, true] {
        for there in [OLD, THEIRS] {
            let mut ended_after = None;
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
                let store = Store::new(STORE.into());
                clean_up(fs.as_ref(), &store).await.unwrap();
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
                }
            }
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
    clean_up(fs.as_ref(), &store).await.unwrap();
    assert_eq!(kept_texts(&fs), [OLD]);
    let untold = store.all_untold(fs.as_ref()).await.unwrap();
    assert_eq!(untold[0].note, Path::new(NOTE));
    assert_eq!(untold[0].why(), Some(Why::LeftBehind));
}

/// The program ends in the middle of writing in place, or the disk is gone for a moment.
#[gpui::test]
async fn half_a_text_is_found_or_taken_back(cx: &mut TestAppContext) {
    for has_ended in [false, true] {
        let fs = disk(cx, OLD).await;
        fs.set_cannot_change_places(true);
        fs.set_stops_halfway();
        let executor = cx.executor();
        let mut saving = save_page(&fs, &executor, Some(OLD)).boxed_local();
        if has_ended {
            while text_of(&fs, NOTE.as_ref()) == OLD {
                assert!(futures::poll!(saving.as_mut()).is_pending());
            }
            drop(saving);
            assert_ne!(text_of(&fs, NOTE.as_ref()), OURS);
        } else {
            assert!(saving.await.is_err());
            assert_eq!(text_of(&fs, NOTE.as_ref()), OLD);
        }
        assert_eq!(files_beside(&fs), 0);
        let store = Store::new(STORE.into());
        clean_up(fs.as_ref(), &store).await.unwrap();
        let expected: &[&str] = if has_ended { &[OLD] } else { &[] };
        assert_eq!(kept_texts(&fs), expected);
    }
}

/// The disk is full by the time another version is to be kept. That one stays in the file then, and
/// the page has its own.
#[gpui::test]
async fn what_cannot_be_kept_stays_in_the_file(cx: &mut TestAppContext) {
    for cannot_change_places in [false, true] {
        let mut failed = 0;
        let mut is_over = false;
        for steps in 0..STEPS {
            let fs = disk(cx, THEIRS).await;
            fs.set_cannot_change_places(cannot_change_places);
            let executor = cx.executor();
            let mut saving = save_page(&fs, &executor, Some(OLD)).boxed_local();
            for _ in 0..steps {
                is_over |= futures::poll!(saving.as_mut()).is_ready();
                if is_over {
                    break;
                }
            }
            if is_over {
                break;
            }
            fs.set_full(true);
            if saving.await.is_err() {
                failed += 1;
                assert_eq!(text_of(&fs, NOTE.as_ref()), THEIRS, "after {steps} steps");
            } else {
                assert_eq!(kept_texts(&fs), [THEIRS], "after {steps} steps");
            }
            assert_eq!(files_beside(&fs), 0, "after {steps} steps");
        }
        assert!(failed > 0 && is_over, "{failed} failed");
    }
}

/// Another program writes one version after the other while a page is saved, where two files cannot
/// change places. The student hears now of every version that is kept, whatever becomes of the save.
#[gpui::test]
async fn a_save_tells_of_all_that_it_kept(cx: &mut TestAppContext) {
    let (mut has_failed, mut most) = (false, 0);
    for every in 1..60 {
        for gets_full in [false, true] {
            let fs = disk(cx, THEIRS).await;
            fs.set_cannot_change_places(true);
            let (executor, store) = (cx.executor(), Store::new(STORE.into()));
            let new = new_text(OURS, Some(OLD));
            let mut saving = save(fs.as_ref(), &executor, &store, NOTE.as_ref(), new).boxed_local();
            let mut steps = 0;
            let saved = loop {
                if let std::task::Poll::Ready(saved) = futures::poll!(saving.as_mut()) {
                    break saved;
                }
                steps += 1;
                if steps % every == 0 {
                    if gets_full {
                        fs.set_full(true);
                    } else {
                        let theirs = format!("{OLD}\nTheirs {steps}.\n");
                        fs.write(NOTE.as_ref(), theirs.as_bytes()).await.unwrap();
                    }
                }
            };
            fs.set_full(false);
            let paths = |kept: Vec<Kept>| {
                let mut paths = kept.into_iter().map(|kept| kept.path).collect::<Vec<_>>();
                paths.sort();
                paths
            };
            let (is_saved, told) = (saved.mtime.is_ok(), paths(saved.kept));
            has_failed |= !is_saved && !told.is_empty();
            most = most.max(told.len());
            let untold = store.all_untold(fs.as_ref()).await.unwrap();
            assert_eq!(
                told,
                paths(untold),
                "{every} steps, full: {gets_full}, saved: {is_saved}"
            );
        }
    }
    assert!(has_failed && most > 1, "{has_failed}, {most} at once");
}

/// The text that a page took to be in the file, when its note is gone from the folder.
#[gpui::test]
async fn the_last_text_of_a_note_is_never_removed(cx: &mut TestAppContext) {
    for is_there in [true, false] {
        let fs = disk(cx, OURS).await;
        let beside = left_behind(&fs, "note.md", OLD).await;
        if !is_there {
            fs.remove_file(NOTE.as_ref(), Default::default())
                .await
                .unwrap();
        }
        let store = Store::new(STORE.into());
        clean_up(fs.as_ref(), &store).await.unwrap();
        assert!(!fs.is_file(&beside).await);
        let expected: &[&str] = if is_there { &[] } else { &[OLD] };
        assert_eq!(kept_texts(&fs), expected);
    }
}

/// A version stands for what goes only if it has each paragraph whole, and as often: of two that
/// are the same, one is not both. Of a number that is part of another one, nothing is kept yet.
#[gpui::test]
async fn a_version_counts_for_its_whole_paragraphs(cx: &mut TestAppContext) {
    // An older version, the text that goes, what of it the note lacks, and whether that text is
    // kept beside the older one.
    let rows: [(&str, &[u8], &[&str], bool); 8] = [
        ("Turns = 10", b"Turns = 1", &["Turns = 1"], true),
        ("A", b"A\n\nA", &["A"], true),
        ("A\n\nA", b"A\n\nA\n\nB", &["A"], false),
        ("A", b"A\n\nB", &["A"], false),
        ("A\n\nB", b"A\n\nA\n\nB", &["A", "B"], true),
        // Neither a mark at the start nor Windows line ends hide one of the two.
        ("A", b"\xef\xbb\xbfA\n\nA", &["A"], true),
        ("A\nB", b"A\r\nB\r\n\r\nA\r\nB", &["A\nB"], true),
        // What is no text cannot be counted.
        ("A", b"A\n\n\xe9", &["A"], true),
    ];
    let mut wrong = Vec::new();
    for (older, goes, missing, is_kept) in rows {
        let fs = disk(cx, OLD).await;
        let store = Store::new(STORE.into());
        let missing = missing
            .iter()
            .map(|text| text.to_string())
            .collect::<Vec<_>>();
        let keep = async |text: &[u8], missing: Option<&[String]>| {
            let why = Why::GaveWay;
            let keep = store.keep(fs.as_ref(), NOTE.as_ref(), text, missing, why);
            keep.await.unwrap()
        };
        keep(older.as_bytes(), None).await;
        let first = keep(goes, Some(&missing)).await;
        // The same text is not kept a second time.
        assert_eq!(keep(goes, Some(&missing)).await, first);
        let versions = store.versions(fs.as_ref(), NOTE.as_ref()).await.unwrap();
        if versions.len() != 1 + usize::from(is_kept) {
            wrong.push((older, String::from_utf8_lossy(goes), is_kept));
        }
    }
    assert!(wrong.is_empty(), "older, goes, to be kept: {wrong:#?}");
}

/// Neither a start nor an opening takes a file of which this store does not know that a run of the
/// program made it, however much its name looks like one.
#[gpui::test]
async fn cleaning_up_touches_nothing_else(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let store = Store::new(STORE.into());
    let new = new_text(OURS, Some(OLD));
    save(fs.as_ref(), &cx.executor(), &store, NOTE.as_ref(), new)
        .await
        .mtime
        .unwrap();
    drop(store);
    let [note, old] = [b"note.md", OLD.as_bytes()].map(hash);
    let of_an_older_version = format!("{note}-{old}");
    let from_another_computer = format!("{note}-{old}-{}", hash(b"its run"));
    let others = [
        PathBuf::from("/notes/.~lock.note.md#"),
        PathBuf::from("/notes/~note.tmp"),
        PathBuf::from("/notes/.note.md.tmp"),
        PathBuf::from("/notes/.~draft.week-one.other.suzuri.tmp"),
        PathBuf::from("/notes/.~draft.week-one-two.other.suzuri.tmp"),
        fs::path_beside(NOTE.as_ref(), &of_an_older_version),
        fs::path_beside(NOTE.as_ref(), &from_another_computer),
    ];
    for path in &others {
        fs.insert_file(path, b"of somebody else".to_vec()).await;
    }
    assert_eq!(started_again(&fs, NOTE.as_ref()).await, []);
    for path in others {
        assert!(fs.is_file(&path).await, "{path:?}");
    }
}

/// A file of an ended run of the program, as the save of a note leaves it if it ends in the middle.
async fn left_behind(fs: &FakeFs, note: &str, text: &str) -> PathBuf {
    let run = Store::new(STORE.into());
    run.note_folder(fs, "/notes".as_ref()).await.unwrap();
    let [name, old] = [note, OLD].map(|text| hash(text.as_bytes()));
    let label = format!("{name}-{old}-{}", run.run());
    let beside = fs::path_beside(&Path::new("/notes").join(note), &label);
    fs.insert_file(&beside, text.into()).await;
    beside
}

/// A file that could not be removed at first can be the last one with its words when it can: the note
/// has another text by then, or the version in which they were is gone or has another one. An older version can have
/// only what the note did not have.
#[gpui::test]
async fn a_file_that_stays_can_be_the_last_with_its_words(cx: &mut TestAppContext) {
    let both = format!("{THEIRS}\nMore.\n");
    // What the file has, the note, an older version, and what then happens.
    let rows = [
        (THEIRS, THEIRS, None, "the note is written"),
        (THEIRS, THEIRS, None, "the note goes"),
        (OLD, OLD, None, "the note goes"),
        (&*both, THEIRS, Some("More.\n"), "the note goes"),
        (THEIRS, OURS, None, "the version goes"),
        (THEIRS, OURS, None, "the version is emptied"),
        (THEIRS, OURS, None, "the version is written"),
        (THEIRS, OURS, None, "more is written in the version"),
        (THEIRS, OURS, None, "nothing"),
    ];
    for (words, in_note, older, then) in rows {
        let fs = disk(cx, in_note).await;
        let neighbour = Path::new("/notes/other.md");
        fs.insert_file(neighbour, OURS.into()).await;
        if let Some(older) = older {
            let store = Store::new(STORE.into());
            let keep = store.keep(
                fs.as_ref(),
                NOTE.as_ref(),
                older.as_bytes(),
                None,
                Why::GaveWay,
            );
            let kept = keep.await.unwrap();
            store.mark_told(fs.as_ref(), &kept).await.unwrap();
        }
        left_behind(&fs, "note.md", words).await;
        fs.set_read_only_path("/notes".as_ref());
        let store = Store::new(STORE.into());
        let opened = store.opened(fs.as_ref(), neighbour, OURS, OURS).await;
        let first = opened.unwrap();
        assert_eq!(beside(&fs, "/notes").len(), 1);

        fs.set_read_only_path("/elsewhere".as_ref());
        match then {
            "the note is written" => fs.write(NOTE.as_ref(), OURS.as_bytes()).await,
            "the note goes" => fs.remove_file(NOTE.as_ref(), Default::default()).await,
            "the version goes" => fs.remove_file(&first[0].path, Default::default()).await,
            "the version is emptied" => fs.write(&first[0].path, b"").await,
            "the version is written" => fs.write(&first[0].path, OLD.as_bytes()).await,
            "more is written in the version" => fs.write(&first[0].path, both.as_bytes()).await,
            _ => Ok(()),
        }
        .unwrap();
        let store = Store::new(STORE.into());
        let opened = store.opened(fs.as_ref(), neighbour, OURS, OURS).await;
        let row = format!("{words:?}, {then}");
        assert_eq!(
            first.len() + opened.unwrap().len(),
            if then.starts_with("the version") {
                2
            } else {
                1
            },
            "{row}"
        );
        assert_eq!(beside(&fs, "/notes"), Vec::<PathBuf>::new(), "{row}");
        let kept = kept_texts(&fs);
        assert!(kept.iter().any(|kept| kept.contains(words)), "{row}");
    }
}

/// In a folder that cannot be written in, nothing can be removed.
#[gpui::test]
async fn a_file_that_stays_does_not_hide_the_next(cx: &mut TestAppContext) {
    for other in ["a.md", "z.md"] {
        let fs = disk(cx, OURS).await;
        left_behind(&fs, "note.md", THEIRS).await;
        fs.insert_file(format!("/notes/{other}"), OURS.into()).await;
        left_behind(&fs, other, OLD).await;
        fs.rename("/notes".as_ref(), "/moved".as_ref(), Default::default())
            .await
            .unwrap();
        fs.set_read_only_path("/moved".as_ref());
        let store = Store::new(STORE.into());
        let note = Path::new("/moved/note.md");
        let told = store.opened(fs.as_ref(), note, OURS, OURS).await.unwrap();
        let told = told.iter().map(|kept| text_of(&fs, &kept.path));
        assert_eq!(told.collect::<Vec<_>>(), [THEIRS], "{other}");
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
        rename(&fs, &store, first, then).await;
        let note = then.to_path_buf();
        let older = Kept { note, ..older };
        let newer = store.keep(fs.as_ref(), then, b"two", None, why).await;
        let newer = newer.unwrap();
        let note = store.note_of(fs.as_ref(), &older.path).await.unwrap();
        assert_eq!(note, then);
        let versions = store.versions(fs.as_ref(), then).await.unwrap();
        assert_eq!(versions, [newer, older]);
    }
}

/// The two known limits. The words must still be there in either case.
#[gpui::test]
async fn known_limits_of_finding_the_latest_version(cx: &mut TestAppContext) {
    #[derive(Debug, Clone, Copy)]
    enum Change {
        Closed,
        ClockBack,
    }
    use Change::*;
    let (a, b) = (Path::new(NOTE), Path::new("/notes/new.md"));
    for (case, expected, reason) in [
        (
            Closed,
            vec!["second"],
            "Without an open page no watcher reports the rename. Look under the old name.",
        ),
        (
            ClockBack,
            vec!["first", "second"],
            "Versions sort by the local time in the file name. A clock turned back puts the newer version second.",
        ),
    ] {
        let d = disk(cx, OLD).await;
        let fs = d.as_ref();
        let store = Store::new(STORE.into());
        let first = store
            .keep(fs, a, b"first", None, Why::GaveWay)
            .await
            .unwrap();
        fs.rename(a, b, Default::default()).await.unwrap();
        if matches!(case, ClockBack) {
            let later = first
                .path
                .with_file_name("note, 2099-12-01 09.30.00.000, before a change from elsewhere.md");
            fs.rename(&first.path, &later, Default::default())
                .await
                .unwrap();
            rename(fs, &store, a, b).await;
        }
        store
            .keep(fs, b, b"second", None, Why::GaveWay)
            .await
            .unwrap();
        let restart = Store::new(STORE.into());
        let at = async |note: &Path| {
            restart
                .versions(fs, note)
                .await
                .unwrap()
                .iter()
                .map(|k| text_of(fs, &k.path))
                .collect::<Vec<_>>()
        };
        let current = at(b).await;
        assert_ne!(
            current,
            ["second", "first"],
            "{case:?} works now. Remove it from the known cases."
        );
        assert_eq!(current, expected, "{case:?} {reason}");
        let mut both = at(a).await;
        both.extend(current);
        both.sort();
        assert_eq!(both, ["first", "second"]);
    }
}

/// What is kept of a deleted note stays its own when another one gets the name, also twice.
#[gpui::test]
async fn a_new_note_has_nothing_of_an_earlier_one(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let (fs, note) = (fs.as_ref(), Path::new(NOTE));
    let store = Store::new(STORE.into());
    let texts = [OLD, "Steel.\n", "Wood.\n"];
    store.remember(fs, note, OLD).await.unwrap();
    for (index, new) in texts.iter().enumerate().skip(1) {
        // A page of the same note leaves all as it is as long as the file is there.
        assert_eq!(store.fresh(fs, note).await.unwrap(), []);
        crate::store::remove(fs, note).await.unwrap();
        store.fresh(fs, note).await.unwrap();
        let kept = store.versions(fs, note).await.unwrap();
        assert!(kept.iter().all(|kept| kept.is_left), "{kept:?}");
        let mut there = kept_texts(fs);
        there.sort();
        let mut before = texts[..index].to_vec();
        before.sort();
        assert_eq!(there, before);

        let page = NewText {
            page: index as u64,
            ..new_text(new, None)
        };
        let saved = save(fs, &cx.executor(), &store, note, page).await;
        done(saved).unwrap();
    }
    let why = Why::GaveWay;
    let own = store.keep(fs, note, b"Stone.", None, why).await.unwrap();
    let versions = store.versions(fs, note).await.unwrap();
    assert_eq!(versions.len(), 3);
    let of_note = versions.into_iter().filter(|kept| !kept.is_left);
    assert_eq!(of_note.collect::<Vec<_>>(), [own]);
}

/// Real files, as a fake disk knows nothing of rights, links and attributes.
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod on_disk {
    use super::*;
    use fs::RealFs;
    use rustix::fs::{XattrFlags, getxattr, setxattr};
    use std::{
        os::unix::fs::{MetadataExt as _, PermissionsExt as _},
        path::PathBuf,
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

        async fn save(&self, note: &Path, text: &str, old: &str) -> anyhow::Result<Done> {
            let new = new_text(text, Some(old));
            done(save(self.fs.as_ref(), &self.executor, &self.store, note, new).await)
        }

        /// All files with a text of the note, also those that only the program knows of.
        fn kept_files(&self) -> Vec<String> {
            let folder = self.folder.path().join("kept");
            let folder = std::fs::read_dir(folder).into_iter().flatten();
            let mut folders = folder.map(|entry| entry.unwrap().path());
            let Some(folder) = folders.find(|path| path.join(".note").is_file()) else {
                return Vec::new();
            };
            let Ok(entries) = std::fs::read_dir(folder) else {
                return Vec::new();
            };
            let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
            names
                .filter(|name| name != ".note" && name != ".writing")
                .collect()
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

    /// The folder gets another name, or goes, as soon as the new text is in it. A copy of it can be at
    /// the old name then, as a sync makes one.
    #[gpui::test]
    async fn what_the_note_had_is_kept_though_its_folder_moves(cx: &mut TestAppContext) {
        use std::{fs, io::Write as _, thread, time::Duration};

        const LONG_AGO: SystemTime = SystemTime::UNIX_EPOCH;
        for written in ["before", "as it is saved", "while it is kept"] {
            for then in ["stays", "moves", "moves and is copied back", "goes"] {
                let row = format!("written {written}, the folder {then}");
                let mut disk = Disk::new(cx);
                let note = disk.note();
                let folder = note.parent().unwrap().to_owned();
                let moved = folder.with_file_name("moved");
                let after = if then == "stays" { &folder } else { &moved }.clone();
                let mut file = fs::File::options().append(true).open(&note).unwrap();
                let mut write = move |words: &str| {
                    file.write_all(words.as_bytes()).unwrap();
                    file.set_modified(LONG_AGO).unwrap();
                };
                if written != "as it is saved" {
                    write("\nTheirs.\n");
                }
                let act = move || {
                    match then {
                        "stays" => {}
                        "goes" => fs::remove_dir_all(&folder).unwrap(),
                        _ => fs::rename(&folder, &moved).unwrap(),
                    }
                    if then == "moves and is copied back" {
                        fs::create_dir(&folder).unwrap();
                        for file in fs::read_dir(&moved).unwrap().flatten() {
                            fs::copy(file.path(), folder.join(file.file_name())).unwrap();
                        }
                    }
                    match written {
                        "before" => {}
                        "as it is saved" => write("\nTheirs.\n"),
                        _ => write("\nTheir last words.\n"),
                    }
                };
                let act = parking_lot::Mutex::new(Some(act));
                let changes = disk.store.changes.clone();
                disk.store.placed = Some(Arc::new(move |_, _| {
                    let mut act = act.lock().take().unwrap();
                    if written != "while it is kept" {
                        return act();
                    }
                    // The version waits for this. By then the old text has been read.
                    let lock = changes.clone().try_lock_owned().unwrap();
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(150));
                        act();
                        drop(lock);
                    });
                }));
                let new = new_text(OURS, Some(OLD));
                let saved = save(disk.fs.as_ref(), &disk.executor, &disk.store, &note, new).await;
                if then == "goes" {
                    assert!(saved.mtime.is_err(), "{row}: said to be saved");
                    continue;
                }
                saved.mtime.unwrap();
                let kept = saved.kept.iter().map(|kept| read(&kept.path));
                let last = format!("{THEIRS}\nTheir last words.\n");
                let theirs = match written {
                    "while it is kept" => vec![THEIRS, &*last],
                    _ => vec![THEIRS],
                };
                assert_eq!(kept.collect::<Vec<_>>(), theirs, "{row}");
                assert_eq!(read(after.join("note.md")), OURS, "{row}");
                assert_eq!(fs::read_dir(after).unwrap().count(), 1, "{row}");
            }
        }
    }

    /// A save with its history never queues behind the other 999 notes.
    #[gpui::test]
    async fn a_save_while_a_folder_changes_its_name(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let fs = disk.fs.as_ref();
        let old = disk.folder.path().join("notes");
        let new = disk.folder.path().join("lessons");
        let paths = (0..1000).map(|i| format!("{i}.md")).collect::<Vec<_>>();
        for path in &paths {
            let note = old.join(path);
            std::fs::write(&note, OLD).unwrap();
            disk.store.remember(fs, &note, OLD).await.unwrap();
        }
        let last = paths.last().unwrap();
        let (page, keeper) = cx.update(|cx| {
            KeptVersions::init(disk.store.folder.clone(), disk.fs.clone(), cx);
            let page = cx.new(|_| ());
            KeptVersions::observe(&page, old.join(last), cx);
            (page, KeptVersions::global(cx).unwrap())
        });
        let id = page.entity_id();
        let before = keeper
            .read_with(cx, |v, _| v.pages[&id.as_u64()].clone())
            .await
            .unwrap();
        let last_folder = disk.folder.path().join("books");
        let (send, done) = futures::channel::oneshot::channel();
        let _watch = cx.update(|cx| {
            let mut once = Some(send);
            let end = last_folder.join(last);
            cx.subscribe(&keeper, move |_, event, _| {
                if matches!(event,KeptEvent::Renamed{note,..} if *note==end) {
                    once.take().unwrap().send(()).unwrap();
                }
            })
        });
        // Another writer of names holds its turn, so that neither rename can be written down yet:
        // what a save waited for would never come.
        let names = disk.store.folder.join(".naming");
        let turn = fs.lock_file(&names, fs::FileLockKind::Exclusive).await;
        let turn = turn.unwrap();
        for (from, to) in [(&old, &new), (&new, &last_folder)] {
            std::fs::rename(from, to).unwrap();
            let note = to.join(last);
            std::fs::write(&note, THEIRS).unwrap();
            let moves = paths.iter().map(|name| {
                (
                    (name == last).then_some(id),
                    from.join(name),
                    to.join(name),
                    Some(0),
                )
            });
            cx.update(|cx| KeptVersions::moved(moves, cx));
            let ready = keeper.update(cx, |v, cx| v.for_save(id.as_u64(), note.clone(), false, cx));
            let start = std::time::Instant::now();
            while !ready.is_ready() {
                let waits = "the save waits for the folder's new name to be written down";
                assert!(start.elapsed() < Duration::from_secs(30), "{waits}");
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(1));
            }
            let (store, available, _) = ready.await.unwrap();
            assert!(available);
            let saved = save(fs, &disk.executor, &store, &note, new_text(OURS, Some(OLD))).await;
            saved.mtime.unwrap();
            assert!(saved.recorded);
            assert_eq!(read(&note), OURS);
            assert!(
                store
                    .versions(fs, &note)
                    .await
                    .unwrap()
                    .iter()
                    .any(
                        |k| k.path.starts_with(store.folder_of(&before)) && read(&k.path) == THEIRS
                    )
            );
        }
        drop(turn);
        done.await.unwrap();
        for number in 1..=2 {
            let line = read(&disk.store.folder.join(format!(".names{}", number % 2)));
            let body = line.splitn(3, ' ').nth(2).unwrap();
            let table: serde_json::Value = serde_json::from_str(body).unwrap();
            assert_eq!(table["number"], number);
            assert_eq!(table["homes"].as_array().unwrap().len(), paths.len());
        }
        for name in paths {
            let after = disk.store.home(fs, &last_folder.join(&name)).await.unwrap();
            assert_eq!(after.folder, Home::first(&old.join(&name)).folder);
        }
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
        assert_eq!(after.mode(), before.mode());
        assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));
        assert_eq!(after.modified().unwrap(), saved.mtime.timestamp_for_user());
        assert!(after.modified().unwrap() >= before.modified().unwrap());
        #[cfg(target_os = "macos")]
        assert_eq!(after.created().unwrap(), before.created().unwrap());
        if has_attributes {
            let mut value = [0; 8];
            let length = getxattr(&note, "user.of_another_program", &mut value[..]).unwrap();
            assert_eq!(&value[..length], b"7");
        }
        // Last, as a disk that cannot do this has to pass the rest too.
        assert_ne!(after.ino(), before.ino(), "the files changed places");
    }

    #[gpui::test]
    async fn a_link_cannot_replace_the_checked_destination(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let link = disk.folder.path().join("link.md");
        std::os::unix::fs::symlink("notes/note.md", &link).unwrap();
        assert!(disk.save(&link, OURS, OLD).await.is_err());
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(read(disk.note()), OLD);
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

    #[gpui::test]
    async fn a_backup_beside_a_note_has_its_own_rights(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let note = disk.note();
        let other = disk.folder.path().join("other.md");
        std::fs::hard_link(&note, &other).unwrap();
        std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::write(&disk.store.folder, b"").unwrap();

        let new = note.with_file_name("new.md");
        let text = new_text(OURS, None);
        let saved = save(disk.fs.as_ref(), &disk.executor, &disk.store, &new, text).await;
        saved.mtime.unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().mode() & 0o777;
        assert_eq!(mode(&new), mode(&disk.store.folder));

        let saved = disk.save(&note, OURS, "Earlier.\n").await.unwrap();
        let backup = saved.kept.unwrap().path;
        assert_eq!(read(&other), OURS);
        assert_eq!(mode(&other), 0o600);
        assert_eq!(read(&backup), OLD);
        assert_eq!(mode(&backup), 0o600);
        std::fs::remove_file(&disk.store.folder).unwrap();
        std::fs::set_permissions(&backup, std::fs::Permissions::from_mode(0o400)).unwrap();
        let restart = Store::new(disk.store.folder.clone());
        let found = restart
            .opened(disk.fs.as_ref(), &note, OURS, OURS)
            .await
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(read(&found[0].path), OLD);
        assert_eq!(mode(&backup), 0o400);
    }

    #[gpui::test]
    async fn backup_beside_a_note_with_a_read_only_run_marker(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let note = disk.note();
        std::fs::hard_link(&note, disk.folder.path().join("other.md")).unwrap();
        let fs = disk.fs.as_ref();
        let home = disk.store.home(fs, &note).await.unwrap();
        let folder = disk.store.folder_of(&home);
        fs.create_private_dir(&folder).await.unwrap();
        let reading = fs
            .lock_file(&folder.join(".reading"), fs::FileLockKind::Exclusive)
            .await
            .unwrap();
        let saved = disk.save(&note, OURS, "Earlier.\n").await.unwrap();
        drop(reading);
        let copy = saved.kept.unwrap().path;
        assert_eq!(copy.parent(), note.parent());
        let marker = disk
            .store
            .folder_of_seen()
            .join(format!("{}.run", disk.store.run()));
        let restart = Store::new(disk.store.folder.clone());
        drop(disk.store);
        std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o400)).unwrap();
        if std::fs::OpenOptions::new()
            .write(true)
            .open(&marker)
            .is_ok()
        {
            return;
        }
        let found = restart.opened(fs, &note, OURS, OURS).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(read(&found[0].path), OLD);
        assert_eq!(read(copy), OLD);
        assert_eq!(read(note), OURS);
    }

    #[gpui::test]
    async fn backup_beside_a_note_waits_for_its_old_marker(cx: &mut TestAppContext) {
        for backup in [false, true] {
            let disk = Disk::new(cx);
            let note = disk.note();
            let folder = note.parent().unwrap();
            let fs = disk.fs.as_ref();
            disk.store.note_folder(fs, folder).await.unwrap();
            let run = disk.store.run();
            let marker = disk.store.folder_of_seen().join(format!("{run}.run"));
            let name = hash(b"note.md");
            let label = if backup {
                format!("aside-{name}-{}-{run}", hash(THEIRS.as_bytes()))
            } else {
                format!("{name}-{}-{run}", hash(OLD.as_bytes()))
            };
            let copy = fs::path_beside(&note, &label);
            std::fs::write(&copy, THEIRS).unwrap();
            let restart = Store::new(disk.store.folder.clone());
            drop(disk.store);
            std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o400)).unwrap();
            if std::fs::OpenOptions::new()
                .write(true)
                .open(&marker)
                .is_ok()
            {
                return;
            }
            clean_up(fs, &restart).await.unwrap();
            assert_eq!(read(&copy), THEIRS);
            assert_eq!(restart.folders(fs).await.unwrap(), [folder]);
            std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o600)).unwrap();
            let again = Store::new(restart.folder.clone());
            clean_up(fs, &again).await.unwrap();
            let found = again.all_untold(fs).await.unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(read(&found[0].path), THEIRS);
            assert!(!copy.exists());
            assert!(again.folders(fs).await.unwrap().is_empty());
        }
    }

    /// The second name of a file would go on having the old text.
    #[gpui::test]
    async fn a_file_with_two_names_keeps_both(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let other = disk.folder.path().join("other.md");
        std::fs::hard_link(disk.note(), &other).unwrap();
        let before = std::fs::metadata(disk.note()).unwrap();
        for (text, old) in [(OURS, OLD), (OLD, OURS), (OURS, OLD)] {
            let saved = disk.save(&disk.note(), text, old).await.unwrap();
            assert_eq!(saved.kept, None);
            assert_eq!(
                (read(disk.note()), read(&other)),
                (text.into(), text.into())
            );
        }
        let after = std::fs::metadata(&other).unwrap();
        assert_eq!(after.ino(), before.ino(), "it is still the same file");
        assert_eq!(disk.names(), ["note.md"]);
        // Nothing is left of ordinary saving, however often it is done.
        assert_eq!(disk.kept_files(), [""; 0]);

        std::fs::write(&other, THEIRS).unwrap();
        let saved = disk.save(&disk.note(), OLD, OURS).await.unwrap();
        assert_eq!(read(&other), OLD);
        assert_eq!(read(saved.kept.unwrap().path), THEIRS);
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

    #[gpui::test]
    async fn writing_over_waits_for_both_names_of_the_file(cx: &mut TestAppContext) {
        use std::io::Write as _;

        for busy in [false, true] {
            let disk = Disk::new(cx);
            let note = disk.note();
            let other = disk.folder.path().join("other.md");
            let missing = disk.fs.overwrite_if(&other, b"", b"new").await;
            assert_eq!(missing.unwrap_err().kind(), std::io::ErrorKind::NotFound);
            assert!(!other.exists());
            std::fs::hard_link(&note, &other).unwrap();
            let aside = if busy {
                Some(
                    disk.store
                        .put_aside(disk.fs.as_ref(), &note, OLD.as_bytes())
                        .await
                        .unwrap(),
                )
            } else {
                None
            };

            // The first writer has not yet shortened the file.
            let mut first = std::fs::File::options().write(true).open(&other).unwrap();
            first.try_lock().unwrap();
            first.write_all(b"New").unwrap();
            let between = read(&note);
            assert!(disk.save(&note, OURS, &between).await.is_err());
            assert_eq!(read(&other), between);
            first.set_len(3).unwrap();
            first.sync_all().unwrap();
            drop(first);

            disk.save(&note, OURS, "New").await.unwrap();
            assert_eq!(read(&other), OURS);
            if let Some((copy, _)) = aside {
                assert_eq!(read(copy), OLD);
            }
        }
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
        // Only over what is expected there.
        for (old, new, is_written) in [
            (OURS, THEIRS, false),
            (&OLD[..5], THEIRS, false),
            (OLD, THEIRS, true),
            (THEIRS, "a", true),
            ("a", "", true),
            ("", OURS, true),
        ] {
            let before = read(disk.note());
            let note = disk.note();
            let written = disk.fs.overwrite_if(&note, old.as_bytes(), new.as_bytes());
            assert_eq!(written.await.unwrap().is_some(), is_written, "{old:?}");
            let expected = if is_written { new } else { before.as_str() };
            assert_eq!(read(disk.note()), expected);
        }
    }

    /// `cargo test -p suzuri_kept --lib -- --ignored --nocapture what_one_save_costs`
    #[gpui::test]
    #[ignore = "a measurement"]
    async fn what_one_save_costs(cx: &mut TestAppContext) {
        let disk = Disk::new(cx);
        let paragraph = "A sentence of the note, with $M = q L^2 / 8$ in it.\n\n";
        for (paragraphs, rounds) in [(1300, 100), (20_000, 20)] {
            let text = |round: usize| format!("Round {round}.\n\n{}", paragraph.repeat(paragraphs));
            let mut before = Vec::new();
            let mut now = Vec::new();
            let mut in_place = Vec::new();
            let mut digest = Vec::new();
            for round in 1..rounds {
                let started = std::time::Instant::now();
                let rope = text(round).as_str().into();
                let saved = disk.fs.save(&disk.note(), &rope, LineEnding::Unix).await;
                saved.unwrap();
                before.push(started.elapsed());

                let (old, new) = (text(round), text(round + 1));
                let started = std::time::Instant::now();
                let saved = disk.save(&disk.note(), &new, &old).await;
                now.push(started.elapsed());
                assert_eq!(saved.unwrap().kept, None);

                let second_name = disk.folder.path().join("a second name");
                std::fs::hard_link(disk.note(), &second_name).unwrap();
                let started = std::time::Instant::now();
                let saved = disk.save(&disk.note(), &old, &new).await;
                in_place.push(started.elapsed());
                assert_eq!(saved.unwrap().kept, None);
                std::fs::remove_file(&second_name).unwrap();

                let started = std::time::Instant::now();
                assert_ne!(base_digest(&old), base_digest(&new));
                digest.push(started.elapsed());
            }
            for (name, mut times) in [
                ("as it was once", before),
                ("a save", now),
                ("a save in place", in_place),
                ("two digests", digest),
            ] {
                times.sort();
                println!(
                    "{} letters, {name}: half of them under {:?}, 95 of 100 under {:?}",
                    text(1).len(),
                    times[times.len() / 2],
                    times[times.len() * 95 / 100]
                );
            }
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
        ("wall.sync-conflict-20261225-101010-ABCDEFG.qmd", "wall.qmd"),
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

#[gpui::test]
async fn last_look_cleanup_is_not_a_failed_save(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    fs.set_cannot_change_places(true);
    let executor = cx.executor();
    let mut saving = save_page(&fs, &executor, Some(OLD)).boxed_local();
    let aside = loop {
        assert!(futures::poll!(saving.as_mut()).is_pending());
        if let Some(path) = fs.files().into_iter().find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".written over ")
        }) {
            break path;
        }
    };
    fs.set_read_only_path(&aside);
    let saved = saving.await;
    assert_eq!(text_of(&fs, NOTE.as_ref()), OURS);
    assert!(saved.is_ok(), "{:?}", saved.err());
}

#[gpui::test]
async fn backup_beside_the_note_when_the_store_cannot_be_written(cx: &mut TestAppContext) {
    for (before, busy) in [(OLD, false), (THEIRS, false), (THEIRS, true)] {
        for in_place in [true, false] {
            let fs = disk(cx, before).await;
            fs.set_cannot_change_places(in_place);
            let mut locks = Vec::new();
            if busy {
                let store = Store::new(STORE.into());
                let kept = store
                    .keep(
                        fs.as_ref(),
                        NOTE.as_ref(),
                        OLD.as_bytes(),
                        None,
                        Why::GaveWay,
                    )
                    .await
                    .unwrap();
                let folder = kept.path.parent().unwrap();
                for lock in [".reading", crate::store::WRITING] {
                    locks.push(
                        fs.lock_file(&folder.join(lock), fs::FileLockKind::Exclusive)
                            .await
                            .unwrap(),
                    );
                }
            } else {
                fs.set_read_only_path(STORE.as_ref());
            }
            let saved = save_page(&fs, &cx.executor(), Some(OLD)).await.unwrap();
            assert_eq!(text_of(&fs, NOTE.as_ref()), OURS);
            if before == THEIRS {
                assert_eq!(text_of(&fs, &saved.kept.unwrap().path), THEIRS);
            }
            assert_eq!(files_beside(&fs), usize::from(before == THEIRS));
        }
    }
}

#[gpui::test]
async fn backup_beside_a_note_survives_an_interrupted_save(cx: &mut TestAppContext) {
    interrupted_save(cx, BackupCase::Busy).await;
}

#[gpui::test]
async fn backup_beside_a_note_survives_another_start(cx: &mut TestAppContext) {
    interrupted_save(cx, BackupCase::AnotherStart).await;
}

#[gpui::test]
async fn backup_beside_a_note_without_a_run_marker(cx: &mut TestAppContext) {
    interrupted_save(cx, BackupCase::NoStore).await;
}

#[gpui::test]
async fn backup_beside_a_note_replaced_before_opening(cx: &mut TestAppContext) {
    interrupted_save(cx, BackupCase::Replaced).await;
}

#[gpui::test]
async fn backup_beside_a_note_after_the_store_disappears(cx: &mut TestAppContext) {
    interrupted_save(cx, BackupCase::LostStore).await;
}

#[gpui::test]
async fn backup_beside_a_note_cannot_replace_a_writer_lock(cx: &mut TestAppContext) {
    for available in [true, false] {
        let fs = disk(cx, OLD).await;
        fs.set_cannot_change_places(true);
        fs.set_cannot_lock_existing(true);
        if !available {
            fs.insert_file(STORE, Vec::new()).await;
        }
        let error = save_page(&fs, &cx.executor(), Some(OLD))
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("Save As"), "{error:#}");
        assert_eq!(text_of(&fs, NOTE.as_ref()), OLD);
        assert!(beside(&fs, "/notes").is_empty());
        fs.set_cannot_lock_existing(false);
        save_page(&fs, &cx.executor(), Some(OLD)).await.unwrap();
        assert_eq!(text_of(&fs, NOTE.as_ref()), OURS);
    }
}

#[gpui::test]
async fn backup_beside_a_busy_note_keeps_one_copy(cx: &mut TestAppContext) {
    let fs = disk(cx, THEIRS).await;
    fs.set_cannot_change_places(true);
    fs.insert_file(STORE, Vec::new()).await;
    let _writer = fs
        .lock_file(NOTE.as_ref(), fs::FileLockKind::Exclusive)
        .await
        .unwrap();
    let saved = save_page(&fs, &cx.executor(), Some(OLD)).await;
    assert!(saved.is_err());
    assert_eq!(text_of(&fs, NOTE.as_ref()), THEIRS);
    assert_eq!(files_beside(&fs), 1);
}

#[gpui::test]
async fn backup_beside_a_note_loses_its_marker_during_the_write(cx: &mut TestAppContext) {
    interrupted_save(cx, BackupCase::LostMarker).await;
}

enum BackupCase {
    Busy,
    AnotherStart,
    NoStore,
    Replaced,
    LostStore,
    LostMarker,
}

async fn interrupted_save(cx: &mut TestAppContext, case: BackupCase) {
    let has_marker = matches!(
        case,
        BackupCase::Busy | BackupCase::AnotherStart | BackupCase::LostMarker
    );
    let old = "A\n\nB\n\nMore.\n";
    let mixed = "B\n\nA\n\nMore.\n";
    let note = Path::new(NOTE);
    let fs = disk(cx, old).await;
    fs.set_cannot_change_places(true);
    let store = Store::new(STORE.into());
    let busy = if has_marker {
        let home = store.home(fs.as_ref(), note).await.unwrap();
        let folder = store.folder_of(&home);
        fs.create_private_dir(&folder).await.unwrap();
        let writing = folder.join(crate::store::WRITING);
        Some(
            fs.lock_file(&writing, fs::FileLockKind::Exclusive)
                .await
                .unwrap(),
        )
    } else {
        if matches!(case, BackupCase::LostStore) {
            store
                .note_folder(fs.as_ref(), note.parent().unwrap())
                .await
                .unwrap();
            let remove = fs::RemoveOptions {
                recursive: true,
                ..Default::default()
            };
            fs.remove_dir(STORE.as_ref(), remove).await.unwrap();
        }
        // Even the folder for the run marker cannot be made.
        fs.insert_file(STORE, Vec::new()).await;
        None
    };
    fs.set_stops_halfway();
    let executor = cx.executor();
    let new = new_text("B\n\nA\n\nxx", Some(old));
    let mut saving = save(fs.as_ref(), &executor, &store, note, new).boxed_local();
    while text_of(&fs, note) == old {
        assert!(futures::poll!(saving.as_mut()).is_pending());
    }
    assert_eq!(text_of(&fs, note), mixed);
    assert!(join::gives_way(old, mixed).is_empty());
    let copies = beside(&fs, "/notes");
    assert_eq!(copies.len(), 1);
    let copy = &copies[0];
    assert_eq!(text_of(&fs, copy), old);
    let marker = store.folder_of_seen().join(format!("{}.run", store.run()));
    assert_eq!(fs.is_file(&marker).await, has_marker);
    if matches!(case, BackupCase::LostMarker) {
        fs.remove_file(&marker, Default::default()).await.unwrap();
    }
    if !has_marker {
        fs.remove_file(STORE.as_ref(), Default::default())
            .await
            .unwrap();
    }

    // Another start and another window opening the note both leave a live save alone.
    if !matches!(case, BackupCase::Busy) {
        assert!(started_again(&fs, note).await.is_empty());
        assert_eq!(text_of(&fs, copy), old);
    }
    drop(saving);
    drop(store);
    drop(busy);
    if matches!(case, BackupCase::Replaced) {
        fs.atomic_write(note.into(), mixed.into()).await.unwrap();
    }

    let other = Store::new("/another store".into());
    assert!(
        other
            .opened(fs.as_ref(), note, mixed, mixed)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(text_of(&fs, copy), old);
    if !has_marker {
        let local = Store::new(STORE.into());
        let synced = Path::new("/synced/note.md");
        fs.insert_tree("/synced", json!({"note.md": mixed})).await;
        let foreign = synced.with_file_name(copy.file_name().unwrap());
        fs.insert_file(&foreign, old.as_bytes().to_vec()).await;
        assert!(
            local
                .opened(fs.as_ref(), synced, mixed, mixed)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(text_of(&fs, &foreign), old);

        fs.set_cannot_lock_existing(true);
        fs.write(copy, b"part").await.unwrap();
        assert!(
            local
                .opened(fs.as_ref(), note, mixed, mixed)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(text_of(&fs, copy), "part");
        fs.write(copy, old.as_bytes()).await.unwrap();
        fs.set_read_only_path(STORE.as_ref());
        let pending = local.opened(fs.as_ref(), note, mixed, mixed).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(&pending[0].path, copy);
        assert_eq!(pending[0].why(), Some(Why::LeftBehind));
        assert!(
            pending[0]
                .while_reading(fs.as_ref())
                .await
                .unwrap()
                .is_none()
        );
        fs.set_cannot_lock_existing(false);
        fs.set_read_only_path("/elsewhere".as_ref());
    }
    let restart = Store::new(STORE.into());
    let mut told = clean_up(fs.as_ref(), &restart).await.unwrap();
    told.extend(restart.all_untold(fs.as_ref()).await.unwrap());
    if !has_marker {
        told.extend(
            restart
                .opened(fs.as_ref(), note, mixed, mixed)
                .await
                .unwrap(),
        );
    }
    assert_eq!(told.len(), 1, "{:?}", fs.files());
    assert_eq!(told[0].note, note);
    assert_eq!(fs.read_file_sync(&told[0].path).unwrap(), old.as_bytes());
    assert_eq!(
        fs.is_file(copy).await,
        !has_marker || matches!(case, BackupCase::LostMarker)
    );
    assert_eq!(text_of(&fs, note), mixed);
}

#[gpui::test]
async fn last_look_recovery_keeps_the_exact_bytes(cx: &mut TestAppContext) {
    let fs = disk(cx, "").await;
    let store = Store::new(STORE.into());
    let old = b"First.\n\nSecond.\n";
    store
        .put_aside(fs.as_ref(), NOTE.as_ref(), old)
        .await
        .unwrap();
    // Only the prefix of the new file was written. It has both paragraphs but in the wrong order.
    fs.write(NOTE.as_ref(), b"Second.\n\nFirst.\n")
        .await
        .unwrap();
    clean_up(fs.as_ref(), &store).await.unwrap();
    let versions = store.all_untold(fs.as_ref()).await.unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(fs.load_bytes(&versions[0].path).await.unwrap(), old);
}

#[gpui::test]
async fn last_look_another_start_must_leave_the_live_backup(cx: &mut TestAppContext) {
    // The copy can be made and the file be written on in one step.
    for _ in 0..100 {
        let fs = disk(cx, OLD).await;
        fs.set_cannot_change_places(true);
        fs.set_stops_halfway();
        let executor = cx.executor();
        let mut saving = save_page(&fs, &executor, Some(OLD)).boxed_local();
        let other = Store::new(STORE.into());
        loop {
            assert!(futures::poll!(saving.as_mut()).is_pending());
            let aside = other.put_aside_before(fs.as_ref()).await.unwrap();
            if !aside.is_empty() {
                break;
            }
        }
        if text_of(&fs, NOTE.as_ref()) != OLD {
            continue;
        }
        clean_up(fs.as_ref(), &other).await.unwrap();
        while text_of(&fs, NOTE.as_ref()) == OLD {
            assert!(futures::poll!(saving.as_mut()).is_pending());
        }
        drop(saving);
        clean_up(fs.as_ref(), &other).await.unwrap();
        assert_eq!(kept_texts(&fs), [OLD]);
        assert_eq!(other.all_untold(fs.as_ref()).await.unwrap().len(), 1);
        return;
    }
    panic!("the copy was never there before the file was written on");
}

#[gpui::test]
async fn last_look_keep_the_last_handwritten_paragraph_before_an_agent_continues(
    cx: &mut TestAppContext,
) {
    let fs = disk(cx, OLD).await;
    let store = Store::new(STORE.into());
    let note = Path::new(NOTE);
    let mine = "The gate is";
    save(
        fs.as_ref(),
        &cx.executor(),
        &store,
        note,
        new_text(mine, Some(OLD)),
    )
    .await
    .mtime
    .unwrap();
    let mut before = mine.to_string();
    for word in [" open", " until", " noon"] {
        let after = format!("{before}{word}");
        fs.insert_file(note, after.clone().into_bytes()).await;
        assert!(
            store
                .keep_before(fs.as_ref(), note, &before, &after, Why::GaveWay)
                .await
                .unwrap()
                .is_none()
        );
        store.take_in(fs.as_ref(), note, &after).await.unwrap();
        before = after;
    }
    assert_eq!(kept_texts(&fs), [mine]);
}

#[gpui::test]
async fn last_look_typed_words_can_be_negated(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let store = Store::new(STORE.into());
    let note = Path::new(NOTE);
    let mine = "The gate is open.";
    store
        .note_written(fs.as_ref(), note, OLD, mine)
        .await
        .unwrap();
    store
        .keep_before(
            fs.as_ref(),
            note,
            mine,
            "False: The gate is open.",
            Why::GaveWay,
        )
        .await
        .unwrap();
    assert_eq!(kept_texts(&fs), [mine]);
    assert_eq!(store.all_untold(fs.as_ref()).await.unwrap().len(), 1);
}

#[gpui::test]
async fn last_look_old_text_still_matters_when_the_note_reopens(cx: &mut TestAppContext) {
    for asked in [false, true] {
        let fs = disk(cx, OURS).await;
        let store = Store::new(STORE.into());
        let note = Path::new(NOTE);
        if asked {
            store
                .ask_about(fs.as_ref(), note, Some(THEIRS), OLD)
                .await
                .unwrap();
        } else {
            fs.insert_file(note, THEIRS.into()).await;
            store.take_in(fs.as_ref(), note, THEIRS).await.unwrap();
            fs.insert_file(note, OURS.into()).await;
        }
        let later = Local::now() + chrono::TimeDelta::days(400);
        store.tidy(fs.as_ref(), later).await.unwrap();
        let found = store.opened(fs.as_ref(), note, OURS, OURS).await.unwrap();
        assert_eq!(found.len(), 1, "asked = {asked}");
        assert_eq!(fs.load(&found[0].path).await.unwrap(), THEIRS);
    }
}

#[gpui::test]
async fn last_look_tidy_leaves_a_comparison_open(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let store = Store::new(STORE.into());
    let note = Path::new(NOTE);
    let first = store
        .keep(fs.as_ref(), note, OLD.as_bytes(), None, Why::GaveWay)
        .await
        .unwrap();
    store.mark_told(fs.as_ref(), &first).await.unwrap();
    store
        .keep(fs.as_ref(), note, OURS.as_bytes(), None, Why::GaveWay)
        .await
        .unwrap();
    let reading = first.while_reading(fs.as_ref()).await.unwrap();
    let other = Store::new(STORE.into());
    let later = Local::now() + chrono::TimeDelta::days(91);
    other.tidy(fs.as_ref(), later).await.unwrap();
    assert!(fs.is_file(&first.path).await);
    drop(reading);
    other.tidy(fs.as_ref(), later).await.unwrap();
    assert!(!fs.is_file(&first.path).await);
}

#[gpui::test]
async fn last_look_recovery_can_show_the_backup_even_without_space_for_another_copy(
    cx: &mut TestAppContext,
) {
    let fs = disk(cx, OLD).await;
    let store = Store::new(STORE.into());
    store
        .put_aside(fs.as_ref(), NOTE.as_ref(), OLD.as_bytes())
        .await
        .unwrap();
    fs.write(NOTE.as_ref(), b"Half").await.unwrap();
    fs.set_full(true);
    let versions = cx
        .update(|cx| {
            KeptVersions::init(STORE.into(), fs.clone(), cx);
            KeptVersions::global(cx)
                .unwrap()
                .update(cx, |versions, cx| {
                    versions.clean_up(cx);
                    versions.untold()
                })
        })
        .await;
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].why(), Some(Why::LeftBehind));
    assert_eq!(fs.load(&versions[0].path).await.unwrap(), OLD);
    fs.set_full(false);
    clean_up(fs.as_ref(), &store).await.unwrap();
    assert_eq!(kept_texts(&fs), [OLD]);
}

#[gpui::test]
async fn write_over_reports_half_written_when_restore_fails(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    fs.set_cannot_change_places(true);
    fs.set_stops_halfway();
    let executor = cx.executor();
    let mut saving = save_page(&fs, &executor, Some(OLD)).boxed_local();
    while text_of(&fs, NOTE.as_ref()) == OLD {
        assert!(futures::poll!(saving.as_mut()).is_pending());
    }
    let mixed = fs.read_file_sync(NOTE).unwrap();
    let second = fs
        .overwrite_if(NOTE.as_ref(), &mixed, THEIRS.as_bytes())
        .await;
    assert_eq!(second.unwrap(), None);
    assert_eq!(fs.read_file_sync(NOTE).unwrap(), mixed);
    fs.set_full(true);
    let error = saving.await.err().expect("save should fail");
    let half = error
        .downcast_ref::<fs::HalfWritten>()
        .expect("unrestored write_over failure must report HalfWritten");
    let disk_mtime = fs.metadata(NOTE.as_ref()).await.unwrap().unwrap().mtime;
    assert_eq!(half.at, Some(disk_mtime));
}
