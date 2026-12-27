//! A question keeps the other version until it is answered, whatever happens to the note.

use super::*;
use crate::join::{Apart, Base, blocks, join_apart};
use futures::future::FusedFuture as _;
use std::task::Poll;

mod new_name;

const BASE: &str = "# Kiln\n\nIt holds.\n\nWarm it slowly.\n\nThe door is thick.\n\nEnd.\n";
const HERE: &str = "Warm it for two hours.";
const THERE: &str = "Warm it until noon.";

fn ours() -> String {
    BASE.replace("Warm it slowly.", HERE)
}

fn theirs() -> String {
    BASE.replace("Warm it slowly.", THERE)
        .replace("End.", "Over.")
}

fn joined() -> String {
    ours().replace("End.", "Over.")
}

/// As a page does it that has something unsaved when the other version comes.
async fn ask(fs: &FakeFs, store: &Store) -> anyhow::Result<Asked> {
    let (ours, theirs) = (ours(), theirs());
    let read = blocks(BASE);
    let base = Base {
        text: BASE,
        read: &read,
    };
    let apart = join_apart(base, &ours, &theirs).unwrap();
    assert_eq!(apart.text, joined());
    let asking = Asking {
        note: Path::new(NOTE),
        apart: &apart,
        ours: &ours,
        is_typed: true,
        theirs: &theirs,
        written: Some(SystemTime::UNIX_EPOCH),
    };
    store.ask(fs, asking).await
}

async fn save_text(
    fs: &FakeFs,
    executor: &BackgroundExecutor,
    store: &Store,
    text: &str,
    expected: &str,
) -> anyhow::Result<Done> {
    let new = new_text(text, Some(expected));
    done(save(fs, executor, store, Path::new(NOTE), new).await)
}

async fn asked(cx: &TestAppContext) -> (Arc<FakeFs>, Store) {
    let fs = disk(cx, &theirs()).await;
    let store = Store::new(STORE.into());
    ask(&fs, &store).await.unwrap();
    let saved = save_text(&fs, &cx.executor(), &store, &joined(), BASE).await;
    assert_eq!(saved.unwrap().kept, None, "the question tells of it");
    (fs, store)
}

/// Somebody else has put `text` into the file, and a page reads it.
async fn change_elsewhere(fs: &FakeFs, store: &Store, text: &str) {
    fs.insert_file(NOTE, text.as_bytes().to_vec()).await;
    let read = store.questions_in(fs, Path::new(NOTE), text);
    read.await.unwrap();
}

async fn open(fs: &FakeFs) -> Vec<(String, String)> {
    let store = Store::new(STORE.into());
    let questions = store.questions(fs, Path::new(NOTE)).await.unwrap();
    let text = questions.text;
    let open = questions.open.into_iter();
    open.map(|question| (text[question.place].to_string(), question.theirs))
        .collect()
}

fn is_open(here: &str) -> Vec<(String, String)> {
    vec![(here.to_string(), THERE.to_string())]
}

/// The file has the other version until the question is on the disk.
#[gpui::test]
async fn the_program_may_stop_at_every_step_of_asking(cx: &mut TestAppContext) {
    let note = Path::new(NOTE);
    for cannot_change_places in [false, true] {
        let mut ended_after = None;
        for steps in 0..STEPS {
            let fs = disk(cx, &theirs()).await;
            fs.set_cannot_change_places(cannot_change_places);
            let executor = cx.executor();
            let work = async {
                let store = Store::new(STORE.into());
                ask(&fs, &store).await.unwrap();
                save_text(&fs, &executor, &store, &joined(), BASE)
                    .await
                    .unwrap();
            };
            let mut work = work.boxed_local();
            for _ in 0..steps {
                if futures::poll!(work.as_mut()).is_ready() {
                    ended_after.get_or_insert(steps);
                    break;
                }
            }
            drop(work);

            let store = Store::new(STORE.into());
            clean(fs.as_ref(), &store, |_| false).await.unwrap();
            let file = text_of(&fs, note);
            assert_eq!(files_beside(&fs), 0, "after {steps} steps");
            store.opened(fs.as_ref(), note, &file, &file).await.unwrap();
            let open = open(&fs).await;
            if file == joined() {
                assert_eq!(open, is_open(HERE), "after {steps} steps");
                assert!(kept_texts(&fs).contains(&theirs()));
            } else {
                assert_eq!(file, theirs(), "after {steps} steps");
                assert_eq!(open, [], "after {steps} steps");
            }
        }
        assert!(ended_after.is_some(), "more steps are needed");
    }
}

#[gpui::test]
async fn nothing_is_asked_that_cannot_be_written_down(cx: &mut TestAppContext) {
    let fs = disk(cx, &theirs()).await;
    let store = Store::new(STORE.into());
    fs.set_full(true);
    assert!(ask(&fs, &store).await.is_err());
    fs.set_full(false);
    assert_eq!(open(&fs).await, []);
    assert_eq!(text_of(&fs, NOTE.as_ref()), theirs());
}

/// The joined text did not get into the file.
#[gpui::test]
async fn a_question_that_came_to_nothing_leaves_the_one_before(cx: &mut TestAppContext) {
    let (fs, store) = asked(cx).await;
    let before = open(&fs).await;
    let note = Path::new(NOTE);
    let text = joined();
    let read = blocks(&text);
    let base = Base {
        text: &text,
        read: &read,
    };
    let here = text.replace(HERE, "Warm it for three hours.");
    let there = text.replace(HERE, "Do not warm it.");
    let apart = join_apart(base, &here, &there).unwrap();
    let asking = Asking {
        note,
        apart: &apart,
        ours: &here,
        is_typed: true,
        theirs: &there,
        written: None,
    };
    let last = store.ask(fs.as_ref(), asking).await.unwrap();
    let new = [("Warm it for three hours.", "Do not warm it.")]
        .map(|(here, there)| (here.to_string(), there.to_string()));
    assert_eq!(open(&fs).await, new, "the newer one takes the place");
    assert!(kept_texts(&fs).contains(&theirs()), "the older one is kept");
    // Another window reads what the file has until it is written over.
    store.questions_in(fs.as_ref(), note, &there).await.unwrap();
    assert_eq!(open(&fs).await, new);
    store.did_not_ask(fs.as_ref(), &last, note).await.unwrap();
    assert_eq!(open(&fs).await, before);
}

/// Neither a season nor the room it takes makes an open question old.
#[gpui::test]
async fn what_is_asked_about_is_never_tidied_away(cx: &mut TestAppContext) {
    let (fs, store) = asked(cx).await;
    let note = Path::new(NOTE);
    let big = "x".repeat(201 * 1024 * 1024);
    let keep = store.keep_other_version(fs.as_ref(), note, big.as_bytes(), None);
    keep.await.unwrap();
    let newest = store.keep_other_version(fs.as_ref(), note, b"newest", None);
    newest.await.unwrap();
    let later = Local::now() + chrono::TimeDelta::days(1000);
    store.tidy(fs.as_ref(), later).await.unwrap();
    let mut kept = kept_texts(&fs);
    kept.sort();
    let mut expected = vec![theirs(), "newest".to_string()];
    expected.sort();
    assert_eq!(kept, expected);
    assert_eq!(open(&fs).await, is_open(HERE));

    let questions = store.questions(fs.as_ref(), note).await.unwrap();
    store
        .answer(fs.as_ref(), note, &questions.open[0])
        .await
        .unwrap();
    assert_eq!(open(&fs).await, []);
    store.tidy(fs.as_ref(), later).await.unwrap();
    assert_eq!(kept_texts(&fs), ["newest"]);
}

/// One that cannot be read may be about any of them.
#[gpui::test]
async fn with_a_question_that_cannot_be_read_nothing_is_old(cx: &mut TestAppContext) {
    let (fs, store) = asked(cx).await;
    let note = Path::new(NOTE);
    let newest = store.keep_other_version(fs.as_ref(), note, b"newest", None);
    newest.await.unwrap();
    let path = store.seen_path(note, "questions");
    fs.atomic_write(path, "{".into()).await.unwrap();
    let later = Local::now() + chrono::TimeDelta::days(1000);
    assert!(store.tidy(fs.as_ref(), later).await.is_err());
    assert_eq!(kept_texts(&fs).len(), 2);
    let saved = save_text(&fs, &cx.executor(), &store, BASE, &joined()).await;
    saved.unwrap();
    assert_eq!(text_of(&fs, NOTE.as_ref()), BASE);
}

#[gpui::test]
async fn a_question_stays_with_what_is_written_here(cx: &mut TestAppContext) {
    let (fs, store) = asked(cx).await;
    let executor = cx.executor();
    let mut last = joined();
    for (text, here) in [
        (last.replace("It holds.", "It holds well."), HERE),
        (format!("New.\n\n{}", joined()), HERE),
        (
            joined().replace(HERE, "Warm it for three hours."),
            "Warm it for three hours.",
        ),
    ] {
        save_text(&fs, &executor, &store, &text, &last)
            .await
            .unwrap();
        assert_eq!(open(&fs).await, is_open(here));
        last = text;
    }

    // The same as the other one, or none at all, is an answer.
    for answer in [
        joined().replace(HERE, THERE),
        joined().replace(&format!("{HERE}\n\n"), ""),
    ] {
        let (fs, store) = asked(cx).await;
        save_text(&fs, &executor, &store, &answer, &joined())
            .await
            .unwrap();
        assert_eq!(open(&fs).await, []);
        assert!(kept_texts(&fs).contains(&theirs()));
    }
}

/// When the paragraph is exchanged by somebody else, that was the answer. Writing it back would be
/// the start of an exchange without end.
#[gpui::test]
async fn a_question_ends_when_the_paragraph_is_changed_elsewhere(cx: &mut TestAppContext) {
    let note = Path::new(NOTE);
    let marks = join::with_marks(&joined(), &theirs());
    for (text, is_still_open) in [
        (joined(), true),
        (joined().replace("It holds.", "It holds well."), true),
        (marks, true),
        (joined().replace(HERE, THERE), false),
        (joined().replace(HERE, "Leave it cold."), false),
        (joined().replace(&format!("{HERE}\n\n"), ""), false),
    ] {
        let (fs, store) = asked(cx).await;
        change_elsewhere(&fs, &store, &text).await;
        assert_eq!(!open(&fs).await.is_empty(), is_still_open, "{text}");
        assert!(kept_texts(&fs).contains(&theirs()));

        // Or while the note was closed, and by a program that writes files in its own way.
        let (fs, _) = asked(cx).await;
        let format = Format {
            line_ending: LineEnding::Windows,
            encoding: encoding_rs::UTF_16LE,
            has_bom: true,
        };
        fs.insert_file(NOTE, format.write(&text).unwrap()).await;
        let store = Store::new(STORE.into());
        store.opened(fs.as_ref(), note, &text, &text).await.unwrap();
        assert_eq!(!open(&fs).await.is_empty(), is_still_open, "{text}");
    }
}

#[gpui::test]
async fn an_answer_can_be_taken_back(cx: &mut TestAppContext) {
    let (fs, store) = asked(cx).await;
    let (note, executor) = (Path::new(NOTE), cx.executor());
    let question = store.questions(fs.as_ref(), note).await.unwrap().open[0].clone();

    // The one from here stays.
    store.answer(fs.as_ref(), note, &question).await.unwrap();
    store
        .ask_again(fs.as_ref(), note, &joined(), &question)
        .await
        .unwrap();
    assert_eq!(open(&fs).await, is_open(HERE));

    // The other one stays, and is in the file already or not yet.
    for is_undo_saved in [false, true] {
        let chosen = joined().replace(HERE, THERE);
        save_text(&fs, &executor, &store, &chosen, &joined())
            .await
            .unwrap();
        assert_eq!(open(&fs).await, []);
        if is_undo_saved {
            save_text(&fs, &executor, &store, &joined(), &chosen)
                .await
                .unwrap();
        }
        store
            .ask_again(fs.as_ref(), note, &joined(), &question)
            .await
            .unwrap();
        // The file as it is means nothing new.
        let file = text_of(&fs, note);
        store.questions_in(fs.as_ref(), note, &file).await.unwrap();
        save_text(&fs, &executor, &store, &joined(), &file)
            .await
            .unwrap();
        assert_eq!(open(&fs).await, is_open(HERE));
    }
}

#[gpui::test]
async fn a_question_goes_along_with_the_note(cx: &mut TestAppContext) {
    let (fs, store) = asked(cx).await;
    let new = Path::new("/notes/other name.md");
    store
        .note_moved(fs.as_ref(), NOTE.as_ref(), new, Local::now())
        .await
        .unwrap();
    assert_eq!(open(&fs).await, []);
    let questions = store.questions(fs.as_ref(), new).await.unwrap();
    assert_eq!(questions.open.len(), 1);
    let names = store.asked_about(fs.as_ref()).await.unwrap();
    let versions = store.versions(fs.as_ref(), new).await.unwrap();
    assert!(names.contains(versions[0].path.file_name().unwrap().to_str().unwrap()));

    // Or while the file is about to be written.
    let fs = disk(cx, &theirs()).await;
    let store = Store::new(STORE.into());
    ask(&fs, &store).await.unwrap();
    let moved = store.note_moved(fs.as_ref(), NOTE.as_ref(), new, Local::now());
    moved.await.unwrap();
    let read = store.questions_in(fs.as_ref(), new, &theirs()).await;
    assert_eq!(read.unwrap().open.len(), 1);
}

/// One attempt to ask: a paragraph of `text` was written on here and elsewhere.
struct Attempt {
    asked: Asked,
    /// What it is about to write into the note.
    text: String,
    /// What is in the file until then.
    theirs: String,
}

async fn attempt(
    fs: &FakeFs,
    store: &Store,
    text: &str,
    paragraph: &str,
    [here, there]: [&str; 2],
) -> Attempt {
    let (ours, theirs) = (
        text.replace(paragraph, here),
        text.replace(paragraph, there),
    );
    attempt_with(fs, store, text, ours, theirs).await
}

fn apart(text: &str, ours: &str, theirs: &str) -> Option<Apart> {
    let read = blocks(text);
    join_apart(Base { text, read: &read }, ours, theirs)
}

/// `ours` and the file `theirs` were both written from `text`.
async fn attempt_with(
    fs: &FakeFs,
    store: &Store,
    text: &str,
    ours: String,
    theirs: String,
) -> Attempt {
    attempt_at(Path::new(NOTE), fs, store, text, ours, theirs).await
}

async fn attempt_at(
    note: &Path,
    fs: &FakeFs,
    store: &Store,
    text: &str,
    ours: String,
    theirs: String,
) -> Attempt {
    let apart = apart(text, &ours, &theirs).unwrap();
    let asking = Asking {
        note,
        apart: &apart,
        ours: &ours,
        is_typed: true,
        theirs: &theirs,
        written: None,
    };
    let asked = store.ask(fs, asking).await.unwrap();
    Attempt {
        asked,
        text: apart.text,
        theirs,
    }
}

async fn open_at(fs: &FakeFs, note: &str) -> Vec<(String, String)> {
    let store = Store::new(STORE.into());
    let questions = store.questions(fs, Path::new(note)).await.unwrap();
    let open = questions.open.iter();
    open.map(|question| {
        let here = questions.text[question.place.clone()].to_string();
        (here, question.theirs.clone())
    })
    .collect()
}

#[gpui::test]
async fn taking_back_a_question_takes_back_no_other(cx: &mut TestAppContext) {
    #[derive(Clone, Copy, Debug)]
    enum Between {
        Nothing,
        AnotherParagraphAsked,
        /// By a page that lacks what the file has since, and what is asked about there.
        AnotherParagraphAskedByAnOlderPage,
        SameParagraphAsked,
        /// And the newer attempt comes to nothing too, after the older one. Before that the
        /// question from before them both may have been answered.
        SameParagraphAskedInVain {
            is_older_answered: bool,
        },
        OlderAnswered,
        Renamed,
        /// The store hears of it only after the question was taken back.
        RenamedHeardLater,
    }
    use Between::*;

    const NEW: &str = "/notes/other name.md";
    let question = |here: &str, there: &str| (here.to_string(), there.to_string());
    let older = question("It holds well.", "It broke.");
    let first = question(HERE, THERE);
    let other_paragraph = question("The door is thin.", "The door is open.");
    let same_paragraph = question("Warm it for three hours.", "Do not warm it.");
    let (note, new) = (Path::new(NOTE), Path::new(NEW));
    // What comes in between, the name that the one who takes it back knows the note by, and what is
    // then asked under the old name and under the new one. A page knows the new name, the sync the
    // one it began with.
    let rows = [
        (Nothing, note, vec![older.clone()], vec![]),
        (
            AnotherParagraphAsked,
            note,
            vec![older.clone(), other_paragraph.clone()],
            vec![],
        ),
        (
            AnotherParagraphAskedByAnOlderPage,
            note,
            vec![older.clone(), other_paragraph],
            vec![],
        ),
        (
            SameParagraphAsked,
            note,
            vec![older.clone(), same_paragraph],
            vec![],
        ),
        (
            SameParagraphAskedInVain {
                is_older_answered: false,
            },
            note,
            vec![older.clone()],
            vec![],
        ),
        (
            SameParagraphAskedInVain {
                is_older_answered: true,
            },
            note,
            vec![],
            vec![],
        ),
        (OlderAnswered, note, vec![], vec![]),
        (Renamed, new, vec![], vec![older.clone()]),
        // Nobody has told the sync where the note went: one question too many stays.
        (Renamed, note, vec![], vec![older.clone(), first.clone()]),
        (RenamedHeardLater, new, vec![], vec![older.clone()]),
        (RenamedHeardLater, note, vec![], vec![older.clone()]),
    ];

    let mut faults = Vec::new();
    for (between, now_at, under_old_name, under_new_name) in rows {
        let fs = disk(cx, BASE).await;
        let store = Store::new(STORE.into());
        let about_older = [older.0.as_str(), older.1.as_str()];
        let before = attempt(&fs, &store, BASE, "It holds.", about_older).await;
        let about_first = [HERE, THERE];
        let taken = attempt(&fs, &store, &before.text, "Warm it slowly.", about_first).await;
        assert_eq!(open_at(&fs, NOTE).await, [older.clone(), first.clone()]);

        let mut newer = None;
        match between {
            Nothing | RenamedHeardLater => {}
            AnotherParagraphAsked => {
                let about = ["The door is thin.", "The door is open."];
                let door = "The door is thick.";
                newer = Some(attempt(&fs, &store, &taken.text, door, about).await);
            }
            AnotherParagraphAskedByAnOlderPage => {
                let door = "The door is thick.";
                let ours = BASE.replace(door, "The door is thin.");
                let theirs = before.text.replace(door, "The door is open.");
                newer = Some(attempt_with(&fs, &store, BASE, ours, theirs).await);
            }
            SameParagraphAsked | SameParagraphAskedInVain { .. } => {
                let about = ["Warm it for three hours.", "Do not warm it."];
                newer = Some(attempt(&fs, &store, &taken.text, HERE, about).await);
            }
            OlderAnswered => {
                let questions = store.questions(fs.as_ref(), note).await.unwrap();
                let answered = &questions.open[0];
                store.answer(fs.as_ref(), note, answered).await.unwrap();
            }
            Renamed => {
                let moved = store.note_moved(fs.as_ref(), note, new, Local::now());
                moved.await.unwrap();
            }
        }
        let take_back = store.did_not_ask(fs.as_ref(), &taken.asked, now_at);
        take_back.await.unwrap();
        if let SameParagraphAskedInVain { is_older_answered } = between
            && let Some(newer) = newer.take()
        {
            if is_older_answered {
                let questions = store.questions(fs.as_ref(), note).await.unwrap();
                let answer = store.answer(fs.as_ref(), note, &questions.open[0]);
                answer.await.unwrap();
            }
            let take_back = store.did_not_ask(fs.as_ref(), &newer.asked, note);
            take_back.await.unwrap();
        }
        if let RenamedHeardLater = between {
            let moved = store.note_moved(fs.as_ref(), note, new, Local::now());
            moved.await.unwrap();
        }
        // The newer attempt has not written the file yet. What is in it is no answer to it.
        if let Some(newer) = newer {
            let read = store.questions_in(fs.as_ref(), note, &newer.theirs);
            read.await.unwrap();
        }

        let found = (open_at(&fs, NOTE).await, open_at(&fs, NEW).await);
        if found != (under_old_name, under_new_name) {
            let name = now_at.display();
            faults.push(format!("{between:?}, taken back at {name}: {found:?}"));
        }
    }

    // Who stands behind a question that was noted down before: where the student or the file has
    // decided about it, who asked it until then says nothing any more.
    #[derive(Clone, Copy, Debug)]
    enum Decided {
        Answered,
        ChangedElsewhere,
        /// The page had been written on before it was saved, and is saved once more.
        TypedOnAndChangedElsewhere,
        /// The window that asked was closed before it could write anything.
        WindowClosed,
        AskedBack,
        /// Another window has saved the very same text, and asks about a newer version.
        OtherVersionChanged,
        /// Nothing: it was saved by a run of the program before this one.
        InAnEarlierRun,
    }
    for decided in [
        Decided::Answered,
        Decided::ChangedElsewhere,
        Decided::TypedOnAndChangedElsewhere,
        Decided::WindowClosed,
        Decided::AskedBack,
        Decided::OtherVersionChanged,
        Decided::InAnEarlierRun,
    ] {
        let fs = disk(cx, &theirs()).await;
        let mut store = Store::new(STORE.into());
        let asked = ask(&fs, &store).await.unwrap();
        let open = store.questions(fs.as_ref(), note).await.unwrap().open;
        let expected = match decided {
            // Asked anew and in vain: it goes.
            Decided::Answered | Decided::ChangedElsewhere => {
                if let Decided::Answered = decided {
                    let answer = store.answer(fs.as_ref(), note, &open[0]);
                    answer.await.unwrap();
                } else {
                    // A paragraph that is not in the file yet cannot be changed there.
                    let (executor, page, file) = (cx.executor(), joined(), theirs());
                    let saved = save_text(&fs, &executor, &store, &page, &file);
                    saved.await.unwrap();
                    let elsewhere = joined().replace(HERE, "Leave it cold.");
                    change_elsewhere(&fs, &store, &elsewhere).await;
                }
                let anew = ask(&fs, &store).await.unwrap();
                let take_back = store.did_not_ask(fs.as_ref(), &anew, note);
                take_back.await.unwrap();
                vec![]
            }
            Decided::TypedOnAndChangedElsewhere => {
                let typed_on = joined().replace(HERE, "Warm it for two hours. Or");
                let elsewhere = joined().replace(HERE, "Leave it cold.");
                let once_more = elsewhere.replace("It holds.", "It holds well.");
                let executor = cx.executor();
                let saved = save_text(&fs, &executor, &store, &typed_on, BASE).await;
                saved.unwrap();
                assert_eq!(open_at(&fs, NOTE).await.len(), 1, "asked all the same");
                change_elsewhere(&fs, &store, &elsewhere).await;
                let saved = save_text(&fs, &executor, &store, &once_more, &elsewhere).await;
                saved.unwrap();
                vec![]
            }
            Decided::WindowClosed => {
                let elsewhere = theirs().replace("It holds.", "It holds well.");
                let once_more = elsewhere.replace(THERE, "Leave it cold.");
                change_elsewhere(&fs, &store, &elsewhere).await;
                change_elsewhere(&fs, &store, &once_more).await;
                store = Store::new(STORE.into());
                change_elsewhere(&fs, &store, &once_more).await;
                vec![]
            }
            // It came to nothing, the student wants it all the same, and then another question
            // comes to nothing.
            Decided::AskedBack => {
                let take_back = store.did_not_ask(fs.as_ref(), &asked, note);
                take_back.await.unwrap();
                let (executor, page, file) = (cx.executor(), joined(), theirs());
                let ask_again = store.ask_again(fs.as_ref(), note, &page, &open[0]);
                ask_again.await.unwrap();
                let saved = save_text(&fs, &executor, &store, &page, &file);
                saved.await.unwrap();
                let about = ["The door is thin.", "The door is open."];
                let door = "The door is thick.";
                let other = attempt(&fs, &store, &joined(), door, about).await;
                let take_back = store.did_not_ask(fs.as_ref(), &other.asked, note);
                take_back.await.unwrap();
                vec![first.clone()]
            }
            Decided::OtherVersionChanged => {
                let newer = "Do not warm it.";
                let file = theirs().replace(THERE, newer);
                let same = attempt_with(&fs, &store, BASE, ours(), file.clone()).await;
                let saved = save_text(&fs, &cx.executor(), &store, &same.text, &file).await;
                saved.unwrap();
                let take_back = store.did_not_ask(fs.as_ref(), &asked, note);
                take_back.await.unwrap();
                vec![question(HERE, newer)]
            }
            // The very same is asked once more, and in vain.
            Decided::InAnEarlierRun => {
                let (executor, page, file) = (cx.executor(), joined(), theirs());
                let saved = save_text(&fs, &executor, &store, &page, &file);
                saved.await.unwrap();
                store = Store::new(STORE.into());
                let again = ask(&fs, &store).await.unwrap();
                let take_back = store.did_not_ask(fs.as_ref(), &again, note);
                take_back.await.unwrap();
                vec![first.clone()]
            }
        };
        let found = open_at(&fs, NOTE).await;
        if found != expected {
            faults.push(format!("{decided:?}: {found:?}"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// What becomes of a window that has asked about a paragraph.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// Also over what another one has saved a moment ago: it had looked just before that.
    Saves,
    /// Something was typed between the joining and the saving.
    SavesTypedOn,
    GivesUp,
    /// Then nobody says what came of it.
    Vanishes,
}

/// A window with a page of [`BASE`] in which one paragraph was written on. It comes up three
/// times: it reads the file, asks, and ends.
#[derive(Clone, Copy)]
struct Writes {
    paragraph: &'static str,
    here: &'static str,
}

/// What another page says of the file.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Reads {
    /// What it has each time that something has happened.
    EachTime,
    AtTheEnd,
    /// And each time also all that it had before, by pages that have taken their time.
    Late,
}

struct Way<'a> {
    windows: &'a [Writes],
    /// Which window comes up.
    order: &'a [usize],
    ends: &'a [End],
    reads: Reads,
    /// The student answers all that the file has a question about after so many times.
    answered_after: Option<usize>,
}

/// A question about a paragraph of [`BASE`]: what stands there now, and the other version.
#[derive(Clone, Debug, PartialEq)]
struct About {
    paragraph: &'static str,
    here: String,
    there: String,
}

/// How far a window has come.
enum Has {
    Begun,
    Read(String),
    /// And what the file will have a question about if it saves.
    Asked(Attempt, Option<About>),
    Ended,
}

/// Goes this way. What is asked in the end is what those have asked whose words stand in the
/// file, also after the next start. If it is anything else: what happened, one after the other.
async fn go(way: &Way<'_>, cx: &TestAppContext) -> Option<String> {
    let note = Path::new(NOTE);
    let mut file = theirs();
    let mut had = Vec::new();
    let fs = disk(cx, &file).await;
    let store = Store::new(STORE.into());
    let mut asked: Vec<About> = Vec::new();
    let mut windows = way.windows.iter().map(|_| Has::Begun).collect::<Vec<_>>();
    let mut happened = vec![format!("another page reads {:?}", way.reads)];
    for (step, &window) in way.order.iter().enumerate() {
        let Writes { paragraph, here } = way.windows[window];
        windows[window] = match std::mem::replace(&mut windows[window], Has::Ended) {
            Has::Begun => {
                happened.push(format!("{window} reads"));
                Has::Read(file.clone())
            }
            Has::Read(theirs) => {
                let ours = BASE.replace(paragraph, here);
                if let Some(apart) = apart(BASE, &ours, &theirs) {
                    happened.push(format!("{window} asks"));
                    let about = About {
                        paragraph,
                        here: here.to_string(),
                        there: apart.contested[0].theirs.clone(),
                    };
                    let attempt = attempt_with(&fs, &store, BASE, ours, theirs).await;
                    Has::Asked(attempt, Some(about))
                } else {
                    // Another one has written the same, and it is in the file.
                    Has::Ended
                }
            }
            Has::Asked(attempt, mut about) => {
                let end = way.ends[window];
                happened.push(format!("{window} {end:?}"));
                match end {
                    End::Saves | End::SavesTypedOn => {
                        let mut text = attempt.text;
                        if end == End::SavesTypedOn {
                            let typed_on = format!("{here} Said {window} times.");
                            text = text.replace(here, &typed_on);
                            if let Some(about) = &mut about {
                                about.here = typed_on;
                            }
                        }
                        save_text(&fs, &cx.executor(), &store, &text, BASE)
                            .await
                            .unwrap();
                        // Its question takes the place of an older one about the paragraph.
                        asked.retain(|asked| {
                            asked.paragraph != paragraph && text.contains(&asked.here)
                        });
                        asked.extend(about);
                        asked.sort_by_key(|asked| BASE.find(asked.paragraph));
                        had.push(std::mem::replace(&mut file, text));
                    }
                    End::GivesUp => {
                        let take_back = store.did_not_ask(fs.as_ref(), &attempt.asked, note);
                        take_back.await.unwrap();
                    }
                    End::Vanishes => {}
                }
                Has::Ended
            }
            Has::Ended => Has::Ended,
        };
        if way.reads == Reads::EachTime || step + 1 == way.order.len() {
            let read = store.questions_in(fs.as_ref(), note, &file);
            read.await.unwrap();
        }
        if way.reads == Reads::Late {
            for older in had.iter().filter(|older| **older != file) {
                let read = store.questions_in(fs.as_ref(), note, older);
                read.await.unwrap();
            }
        }
        if way.answered_after == Some(step + 1) {
            happened.push("all is answered".to_string());
            let questions = store.questions(fs.as_ref(), note).await.unwrap();
            for question in &questions.open {
                let here = &questions.text[question.place.clone()];
                let is_it = |asked: &About| asked.here == here && asked.there == question.theirs;
                let Some(answered) = asked.iter().position(is_it) else {
                    continue;
                };
                let answer = store.answer(fs.as_ref(), note, question);
                answer.await.unwrap();
                let answered = asked.remove(answered);
                // Whoever is about to ask the very same need not do so any more.
                for window in &mut windows {
                    if let Has::Asked(_, about) = window {
                        about.take_if(|about| {
                            about.paragraph == answered.paragraph && about.there == answered.there
                        });
                    }
                }
            }
        }
    }

    let expected = asked.into_iter().map(|asked| (asked.here, asked.there));
    let expected = expected.collect::<Vec<_>>();
    let mut found = Vec::new();
    // Until the file is changed or the program starts again, a window that vanished can still be
    // at it.
    if !way.ends.contains(&End::Vanishes) {
        found.push(("now", open(&fs).await));
    }
    let store = Store::new(STORE.into());
    let opened = store.opened(fs.as_ref(), note, &file, &file).await;
    opened.unwrap();
    found.push(("after the next start", open(&fs).await));
    let faults = found.iter().filter(|(_, found)| *found != expected);
    let faults = faults.map(|(when, found)| format!("{when} {found:?} and not {expected:?}"));
    let faults = faults.collect::<Vec<_>>();
    (!faults.is_empty()).then(|| format!("{}: {}", happened.join(", "), faults.join("; ")))
}

/// Every order in which each of so many windows comes up three times. Of two that read the file one
/// after the other, the first one reads first: the other way round is the same.
fn orders(windows: usize) -> Vec<Vec<usize>> {
    let mut orders = vec![Vec::new()];
    for _ in 0..3 * windows {
        let longer = orders.iter().flat_map(|order: &Vec<usize>| {
            let came = |window: usize, order: &[usize]| {
                order.iter().filter(|seen| **seen == window).count()
            };
            let is_next = move |window: &usize| {
                let is_the_same = order.split_last().is_some_and(|(last, before)| {
                    window < last && came(*window, order) == 0 && came(*last, before) == 0
                });
                came(*window, order) < 3 && !is_the_same
            };
            (0..windows)
                .filter(is_next)
                .map(|window| [order.as_slice(), &[window]].concat())
        });
        orders = longer.collect();
    }
    orders
}

/// Every way in which each of so many windows can end.
fn ends(windows: usize, each: &[End]) -> Vec<Vec<End>> {
    let mut ends = vec![Vec::new()];
    for _ in 0..windows {
        let longer = ends.iter().flat_map(|ends: &Vec<End>| {
            each.iter()
                .map(|end| [ends.as_slice(), &[*end]].concat())
                .collect::<Vec<_>>()
        });
        ends = longer.collect();
    }
    ends
}

const WARM: Writes = Writes {
    paragraph: "Warm it slowly.",
    here: HERE,
};
const LAST: Writes = Writes {
    paragraph: "End.",
    here: "End now.",
};
const OTHERWISE: Writes = Writes {
    paragraph: "Warm it slowly.",
    here: "Warm it for a day.",
};

fn assert_no_faults(gone: usize, mut faults: Vec<String>) {
    faults.sort_by_key(String::len);
    let shown = faults.iter().take(20).cloned().collect::<Vec<_>>();
    let count = faults.len();
    assert!(
        faults.is_empty(),
        "{count} of {gone} ways, the shortest are\n{}",
        shown.join("\n")
    );
}

/// Two windows write about another paragraph, the very same, and the same one in other words.
const TWO_WINDOWS: [[Writes; 2]; 3] = [[WARM, LAST], [WARM, WARM], [WARM, OTHERWISE]];

/// Two windows have the same note, and somebody else changes it. In whatever order they read the
/// file, ask and end: what is asked then is about what stands in the file, and all of it is.
#[gpui::test]
async fn of_two_windows_the_file_says_what_is_asked(cx: &mut TestAppContext) {
    use End::*;

    let (mut gone, mut faults) = (0, Vec::new());
    for windows in TWO_WINDOWS {
        for order in orders(2) {
            for ends in ends(2, &[Saves, SavesTypedOn, GivesUp, Vanishes]) {
                for reads in [Reads::EachTime, Reads::AtTheEnd, Reads::Late] {
                    let way = Way {
                        windows: &windows,
                        order: &order,
                        ends: &ends,
                        reads,
                        answered_after: None,
                    };
                    gone += 1;
                    faults.extend(go(&way, cx).await);
                }
            }
        }
    }
    assert_no_faults(gone, faults);
}

/// The same, and at any moment the student answers what is asked.
#[gpui::test]
async fn of_two_windows_what_was_answered_is_not_asked_again(cx: &mut TestAppContext) {
    let (mut gone, mut faults) = (0, Vec::new());
    for windows in TWO_WINDOWS {
        for order in orders(2) {
            for ends in ends(2, &[End::Saves, End::GivesUp]) {
                for answered_after in 1..order.len() {
                    let way = Way {
                        windows: &windows,
                        order: &order,
                        ends: &ends,
                        reads: Reads::EachTime,
                        answered_after: Some(answered_after),
                    };
                    gone += 1;
                    faults.extend(go(&way, cx).await);
                }
            }
        }
    }
    assert_no_faults(gone, faults);
}

/// The same with three, of which the third writes about what the first does. There are too many
/// orders for all of them, so each way to end has others.
#[gpui::test]
async fn of_three_windows_the_file_says_what_is_asked(cx: &mut TestAppContext) {
    use End::*;

    const ONE_IN: usize = 41;

    let orders = orders(3);
    let (mut gone, mut faults) = (0, Vec::new());
    for windows in [[WARM, LAST, WARM], [WARM, LAST, OTHERWISE]] {
        for ends in ends(3, &[Saves, GivesUp, Vanishes]) {
            for order in orders.iter().skip(gone % ONE_IN).step_by(ONE_IN) {
                let way = Way {
                    windows: &windows,
                    order,
                    ends: &ends,
                    reads: [Reads::EachTime, Reads::AtTheEnd, Reads::Late][gone % 3],
                    answered_after: None,
                };
                gone += 1;
                faults.extend(go(&way, cx).await);
            }
        }
    }
    assert_no_faults(gone, faults);
}

/// The program can end at any moment. The next start asks about what the file has, and about all of
/// it. So does a page that reads the file when only the window was closed, or the list could not be
/// written once more after the file was.
#[gpui::test]
async fn the_next_start_asks_about_the_file_as_it_is(cx: &mut TestAppContext) {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Work {
        /// A paragraph that is asked about is written on, and another one is asked about.
        AskingOnceMore,
        /// The page is written on before it is saved.
        SavingTypedOn,
        /// One of two windows saves, and the other gives up.
        TwoWindows,
    }
    /// The disk takes another time for each step in each of them.
    const ROUNDS: usize = 4;

    let note = Path::new(NOTE);
    let question = |here: &str, there: &str| (here.to_string(), there.to_string());
    let (longer, door) = ("Warm it for three hours.", "The door is thick.");
    let (thin, is_open_there) = ("The door is thin.", "The door is open.");
    let elsewhere = joined().replace(door, is_open_there);
    let once_more = joined().replace(HERE, longer).replace(door, thin);
    let both = vec![question(longer, THERE), question(thin, is_open_there)];
    let typed_on = "Warm it for two hours. Or";
    // What the file has before and after, and what is asked about it.
    let works = [
        (
            Work::AskingOnceMore,
            (elsewhere.clone(), is_open(HERE)),
            (once_more.clone(), both),
        ),
        (
            Work::SavingTypedOn,
            (theirs(), vec![]),
            (joined().replace(HERE, typed_on), is_open(typed_on)),
        ),
        (
            Work::TwoWindows,
            (theirs(), vec![]),
            (joined(), is_open(HERE)),
        ),
    ];
    let mut faults = Vec::new();
    for (work, before, after) in works {
        let mut stopped_before_noting_down = 0;
        for round in 0..ROUNDS {
            let mut is_over = false;
            for steps in 0.. {
                assert!(steps < 4 * STEPS, "{work:?} does not end");
                let (fs, store) = match work {
                    Work::AskingOnceMore => asked(cx).await,
                    Work::SavingTypedOn | Work::TwoWindows => {
                        (disk(cx, &before.0).await, Store::new(STORE.into()))
                    }
                };
                fs.insert_file(note, before.0.clone().into_bytes()).await;
                let executor = cx.executor();
                let working = async {
                    match work {
                        Work::AskingOnceMore => {
                            let (ours, theirs) = (once_more.clone(), elsewhere.clone());
                            let _asked = attempt_with(&fs, &store, &joined(), ours, theirs).await;
                            save_text(&fs, &executor, &store, &after.0, &joined())
                                .await
                                .unwrap();
                        }
                        Work::SavingTypedOn => {
                            let _asked = ask(&fs, &store).await.unwrap();
                            let saved = save_text(&fs, &executor, &store, &after.0, BASE);
                            saved.await.unwrap();
                        }
                        Work::TwoWindows => {
                            let _asked = attempt_with(&fs, &store, BASE, ours(), theirs()).await;
                            let ours = BASE.replace(LAST.paragraph, LAST.here);
                            let other = attempt_with(&fs, &store, BASE, ours, theirs()).await;
                            let saved = save_text(&fs, &executor, &store, &after.0, BASE);
                            saved.await.unwrap();
                            let take_back = store.did_not_ask(fs.as_ref(), &other.asked, note);
                            take_back.await.unwrap();
                        }
                    }
                };
                let mut working = working.boxed_local();
                for _ in 0..steps {
                    is_over = futures::poll!(working.as_mut()).is_ready();
                    if is_over {
                        break;
                    }
                }
                drop(working);

                let file = text_of(&fs, note);
                let (_, expected) = if file == after.0 { &after } else { &before };
                let mut found = Vec::new();
                if file == after.0 {
                    let list = fs.load(&store.seen_path(note, "questions")).await;
                    let is_awaited = list.is_ok_and(|list| list.contains("\"is_settled\":false"));
                    stopped_before_noting_down += usize::from(is_awaited);
                }
                if work == Work::AskingOnceMore && file == after.0 && round % 2 == 1 {
                    let read = store.questions_in(fs.as_ref(), note, &file);
                    read.await.unwrap();
                    found.push(("for another page", open(&fs).await));
                }
                let store = Store::new(STORE.into());
                clean(fs.as_ref(), &store, |_| false).await.unwrap();
                assert_eq!(text_of(&fs, note), file);
                store.opened(fs.as_ref(), note, &file, &file).await.unwrap();
                found.push(("after the next start", open(&fs).await));
                for (when, found) in found {
                    if found != *expected {
                        let fault = format!("{when} {found:?} and not {expected:?}");
                        faults.push(format!("{work:?} ends after {steps} steps: {fault}"));
                    }
                }
                if is_over {
                    break;
                }
            }
        }
        assert!(stopped_before_noting_down > 0, "{work:?}: try more rounds");
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The program before this one wrote down the text and what is open, and reads no more than that.
#[gpui::test]
async fn a_list_goes_from_one_version_of_the_program_to_another(cx: &mut TestAppContext) {
    let note = Path::new(NOTE);
    let place = joined().find(HERE).unwrap();
    let list = json!({
        "text": joined(),
        "open": [{
            "place": { "start": place, "end": place + HERE.len() },
            "theirs": THERE,
            "before": "Warm it slowly.",
            "written": null,
            "kept": "note, 2026-12-25 10.20.30.456, the other version.md",
        }],
    });
    for (file, expected) in [(joined(), is_open(HERE)), (theirs(), vec![])] {
        let fs = disk(cx, &file).await;
        let store = Store::new(STORE.into());
        let path = store.seen_path(note, "questions");
        fs.create_dir(path.parent().unwrap()).await.unwrap();
        let written = fs.atomic_write(path, list.to_string());
        written.await.unwrap();
        assert_eq!(open(&fs).await, is_open(HERE), "as it was noted down");
        store.opened(fs.as_ref(), note, &file, &file).await.unwrap();
        assert_eq!(open(&fs).await, expected, "{file}");
    }

    let fs = disk(cx, &theirs()).await;
    let store = Store::new(STORE.into());
    ask(&fs, &store).await.unwrap();
    for _ in ["about to be written", "written"] {
        let list = fs.load(&store.seen_path(note, "questions")).await.unwrap();
        let list: serde_json::Value = serde_json::from_str(&list).unwrap();
        assert_eq!(list["text"], joined());
        assert_eq!(list["open"][0]["theirs"], THERE);
        assert_eq!(list["open"][0]["place"]["start"], place);
        save_text(&fs, &cx.executor(), &store, &joined(), BASE)
            .await
            .unwrap();
    }
}

/// While a question is being written down, neither a page that reads the file nor a new name of
/// the note takes it away.
#[gpui::test]
async fn nothing_takes_a_question_away_while_it_is_written_down(cx: &mut TestAppContext) {
    #[derive(Clone, Copy, Debug)]
    enum Meanwhile {
        Read,
        Renamed,
    }

    let (note, new) = (Path::new(NOTE), Path::new("/notes/other name.md"));
    let mut faults = Vec::new();
    for meanwhile in [Meanwhile::Read, Meanwhile::Renamed] {
        let mut ended_after = None;
        for steps in 0..STEPS {
            let fs = disk(cx, &theirs()).await;
            let store = Store::new(STORE.into());
            let mut asking = ask(&fs, &store).boxed_local();
            let mut done = None;
            for _ in 0..steps {
                if let Poll::Ready(asked) = futures::poll!(asking.as_mut()) {
                    done = Some(asked);
                    break;
                }
            }
            if done.is_some() {
                ended_after = Some(steps);
                break;
            }
            let other = async {
                match meanwhile {
                    Meanwhile::Read => {
                        let file = theirs();
                        let read = store.questions_in(fs.as_ref(), note, &file);
                        read.await.unwrap();
                    }
                    Meanwhile::Renamed => {
                        let moved = store.note_moved(fs.as_ref(), note, new, Local::now());
                        moved.await.unwrap();
                    }
                }
            };
            let (asked, ()) = futures::join!(asking, other);
            // Where the other version went along with the name, nothing was asked, and the file
            // is not written.
            if asked.is_err() {
                continue;
            }
            // A page of either name reads the file, which is as it was.
            let file = theirs();
            for name in [note, new] {
                let read = store.questions_in(fs.as_ref(), name, &file);
                read.await.unwrap();
            }
            let open = [NOTE, "/notes/other name.md"];
            let open = [open_at(&fs, open[0]).await, open_at(&fs, open[1]).await].concat();
            if open != is_open(HERE) {
                faults.push(format!("{meanwhile:?} after {steps} steps: {open:?}"));
            }
        }
        assert!(ended_after.is_some(), "more steps are needed");
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// A paragraph that is asked about need not be on the page, but a question has it only once.
#[gpui::test]
async fn a_question_stands_for_one_of_two_that_are_the_same(cx: &mut TestAppContext) {
    enum Goes {
        WhileSaving,
        WhileClosed,
        AnotherIsAsked,
    }
    let note = Path::new(NOTE);
    let once = joined().replace(HERE, THERE);
    let twice = once.replace("Over.", THERE);
    let mut wrong = Vec::new();
    for (goes, name) in [
        (Goes::WhileSaving, "it is saved over"),
        (Goes::WhileClosed, "it went while the note was closed"),
        (Goes::AnotherIsAsked, "it was asked about before"),
    ] {
        // With one of them the text is that of the version that was kept with the question.
        for (text, is_kept) in [(&once, false), (&twice, true)] {
            let (fs, store) = asked(cx).await;
            let before = kept_texts(&fs);
            match goes {
                Goes::WhileSaving => {
                    fs.write(note, text.as_bytes()).await.unwrap();
                    let new = joined().replace("It holds.", "It holds well.");
                    let saved = save_text(&fs, &cx.executor(), &store, &new, &joined()).await;
                    saved.unwrap();
                }
                Goes::WhileClosed => {
                    store.remember(fs.as_ref(), note, text).await.unwrap();
                    let page = joined();
                    let opened = store.opened(fs.as_ref(), note, &page, &page).await;
                    opened.unwrap();
                }
                Goes::AnotherIsAsked => {
                    let page = joined();
                    for theirs in [Some(text.as_str()), None] {
                        let ask = store.ask_about(fs.as_ref(), note, theirs, &page);
                        ask.await.unwrap();
                    }
                }
            }
            let kept = kept_texts(&fs);
            if (kept.len() > before.len()) != is_kept || !kept.contains(text) {
                wrong.push((name, is_kept));
            }
        }
    }
    assert!(wrong.is_empty(), "when, to be kept once more: {wrong:#?}");
}

/// A page has read the file, and another one is saved before the first says so, or at that very
/// moment. What was read then is no answer to what is asked since.
#[gpui::test]
async fn a_page_that_is_saved_overtakes_one_that_reads(cx: &mut TestAppContext) {
    let note = Path::new(NOTE);
    let mut faults = Vec::new();
    for steps in 0..STEPS {
        let fs = disk(cx, &theirs()).await;
        let store = Store::new(STORE.into());
        ask(&fs, &store).await.unwrap();
        let (read, page, executor) = (theirs(), joined(), cx.executor());
        let mut reading = store.questions_in(fs.as_ref(), note, &read).boxed_local();
        // It is held up where it has looked at the file and not yet at the list.
        let asking = store.asking.lock().await;
        for _ in 0..steps {
            assert!(futures::poll!(reading.as_mut()).is_pending());
        }
        drop(asking);
        // The other one is saved as far as the first lets it.
        let mut saving = save_text(&fs, &executor, &store, &page, &read)
            .boxed_local()
            .fuse();
        for _ in 0..4 * STEPS {
            if let Poll::Ready(saved) = futures::poll!(&mut saving) {
                saved.unwrap();
                break;
            }
        }
        reading.await.unwrap();
        if !saving.is_terminated() {
            saving.await.unwrap();
        }
        let open = open(&fs).await;
        if open != is_open(HERE) {
            faults.push(format!("after {steps} steps: {open:?}"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
