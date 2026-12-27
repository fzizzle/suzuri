//! A question keeps the other version until it is answered, whatever happens to the note.

use super::*;
use crate::join::{Base, blocks, join_apart};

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
async fn ask(fs: &FakeFs, store: &Store) -> anyhow::Result<Questions> {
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
    store.did_not_ask(fs.as_ref(), note, &last).await.unwrap();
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
