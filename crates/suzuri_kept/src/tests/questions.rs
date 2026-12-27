//! A question keeps the other version until it is answered, whatever happens to the note.

use super::*;
use crate::join::{Base, blocks, join_apart};
use std::task::Poll;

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
) -> anyhow::Result<Saved> {
    let new = new_text(text, Some(expected));
    save(fs, executor, store, Path::new(NOTE), new).await
}

async fn asked(cx: &TestAppContext) -> (Arc<FakeFs>, Store) {
    let fs = disk(cx, &theirs()).await;
    let store = Store::new(STORE.into());
    ask(&fs, &store).await.unwrap();
    let saved = save_text(&fs, &cx.executor(), &store, &joined(), BASE).await;
    assert_eq!(saved.unwrap().kept, None, "the question tells of it");
    (fs, store)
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
        store.questions_in(fs.as_ref(), note, &text).await.unwrap();
        assert_eq!(!open(&fs).await.is_empty(), is_still_open, "{text}");
        assert!(kept_texts(&fs).contains(&theirs()));

        // Or while the note was closed.
        let (fs, _) = asked(cx).await;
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
        .note_moved(fs.as_ref(), NOTE.as_ref(), new)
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
    let moved = store.note_moved(fs.as_ref(), NOTE.as_ref(), new);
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

/// `ours` and the file `theirs` were both written from `text`.
async fn attempt_with(
    fs: &FakeFs,
    store: &Store,
    text: &str,
    ours: String,
    theirs: String,
) -> Attempt {
    let read = blocks(text);
    let base = Base { text, read: &read };
    let apart = join_apart(base, &ours, &theirs).unwrap();
    let asking = Asking {
        note: Path::new(NOTE),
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
                store.note_moved(fs.as_ref(), note, new).await.unwrap();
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
            store.note_moved(fs.as_ref(), note, new).await.unwrap();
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
        AskedBack,
        /// Nothing: it was saved by a run of the program before this one.
        InAnEarlierRun,
    }
    for decided in [
        Decided::Answered,
        Decided::ChangedElsewhere,
        Decided::AskedBack,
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
                    let elsewhere = joined().replace(HERE, "Leave it cold.");
                    let read = store.questions_in(fs.as_ref(), note, &elsewhere);
                    read.await.unwrap();
                }
                let anew = ask(&fs, &store).await.unwrap();
                let take_back = store.did_not_ask(fs.as_ref(), &anew, note);
                take_back.await.unwrap();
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

/// Every order in which each of so many windows comes up twice: to ask, and later to end.
fn orders(windows: usize) -> Vec<Vec<usize>> {
    let mut orders = vec![Vec::new()];
    for _ in 0..2 * windows {
        let longer = orders.iter().flat_map(|order: &Vec<usize>| {
            let comes_again =
                |window: &usize| order.iter().filter(|seen| *seen == window).count() < 2;
            (0..windows)
                .filter(comes_again)
                .map(|window| [order.as_slice(), &[window]].concat())
        });
        orders = longer.collect();
    }
    orders
}

/// Several windows read the same file, and each asks before any of them has saved. At most one of
/// them gets to save, the others give up. In whatever order: what is asked then is what that one
/// asked.
#[gpui::test]
async fn of_several_windows_only_what_the_saved_one_asked_stays(cx: &mut TestAppContext) {
    let note = Path::new(NOTE);
    let question = |here: &str, there: &str| (here.to_string(), there.to_string());
    let first = (ours(), question(HERE, THERE));
    let last = (
        BASE.replace("End.", "End now."),
        question("End now.", "Over."),
    );
    let day = "Warm it for a day.";
    let otherwise = (BASE.replace("Warm it slowly.", day), question(day, THERE));
    // Each with what it wrote and what it asks. The second asks about another paragraph or the
    // very same, the third about that of the first, in the same words or in others.
    let cases = [
        vec![first.clone(), last.clone()],
        vec![first.clone(), first.clone()],
        vec![first.clone(), last.clone(), first.clone()],
        vec![first, last, otherwise],
    ];

    let mut faults = Vec::new();
    for (case, windows) in cases.iter().enumerate() {
        for order in orders(windows.len()) {
            let asks_at = |window| order.iter().position(|other| *other == window);
            // The first and the third are alike, so it is enough that one of them asks first.
            if windows.len() == 3 && asks_at(2) < asks_at(0) {
                continue;
            }
            let savers = (0..windows.len()).map(Some);
            for saver in std::iter::once(None).chain(savers) {
                // Who saves has asked when nobody else had: all asked before that.
                let saves_at = saver.and_then(|saver| order.iter().rposition(|w| *w == saver));
                if saves_at.is_some_and(|saves_at| {
                    (0..windows.len()).any(|window| asks_at(window) > Some(saves_at))
                }) {
                    continue;
                }
                let mut file = theirs();
                let fs = disk(cx, &file).await;
                let store = Store::new(STORE.into());
                let mut attempts = windows.iter().map(|_| None).collect::<Vec<_>>();
                for &window in &order {
                    match attempts[window].take() {
                        None => {
                            let ours = windows[window].0.clone();
                            let asking = attempt_with(&fs, &store, BASE, ours, theirs());
                            attempts[window] = Some(asking.await);
                        }
                        Some(Attempt { text, .. }) if saver == Some(window) => {
                            let executor = cx.executor();
                            let saved = save_text(&fs, &executor, &store, &text, &file);
                            saved.await.unwrap();
                            file = text;
                        }
                        Some(Attempt { asked, .. }) => {
                            let take_back = store.did_not_ask(fs.as_ref(), &asked, note);
                            take_back.await.unwrap();
                        }
                    }
                    // Any page does this, on reloading and on opening.
                    let read = store.questions_in(fs.as_ref(), note, &file);
                    read.await.unwrap();
                }
                let expected = saver.map(|saver| windows[saver].1.clone());
                let expected = expected.into_iter().collect::<Vec<_>>();
                let found = open_at(&fs, NOTE).await;
                if found != expected {
                    faults.push(format!("case {case}, {order:?}, {saver:?}: {found:?}"));
                }
            }
        }
    }
    assert!(faults.is_empty(), "{}: {}", faults.len(), faults.join("\n"));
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
                        let moved = store.note_moved(fs.as_ref(), note, new);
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
