//! A note gets another name. The store hears of it a moment later, as the file could only have been
//! put aside, and by then a page can have been saved under the new name.

use super::*;

const NEW: &str = "/notes/other name.md";
/// Another version that the student has not decided about, under the old name.
const WAITING: &str = "Waiting for an answer.\n";
const TOLD_LATER: &str = "Nobody has read this yet.\n";

/// What happens between the renaming and the moment in which the store hears of it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Meanwhile {
    Nothing,
    AnotherParagraphTyped,
    /// The same, and nothing was asked about the note.
    TypedWithNoQuestion,
    /// The one that is asked about is written on.
    AskedParagraphTyped,
    /// Another version comes to the new name, and another paragraph is asked about.
    AnotherAsked,
    /// What was asked under the old name gets into the file only now.
    SavedWhatWasAsked,
    /// Whoever has renamed the note has also exchanged the paragraph.
    AnsweredElsewhere,
}

async fn save_at(
    note: &Path,
    fs: &FakeFs,
    executor: &BackgroundExecutor,
    store: &Store,
    text: &str,
    expected: &str,
) {
    let saved = save(fs, executor, store, note, new_text(text, Some(expected))).await;
    saved.mtime.unwrap();
}

/// There was a note of the new name before, and all that is noted down about it is still there.
async fn another_note_before(fs: &FakeFs, executor: &BackgroundExecutor, store: &Store) {
    let before = "# Road\n\nIt is wet.\n\nIt rains.\n\nWe walk.\n\nThe end.\n";
    let new = Path::new(NEW);
    let ours = before.replace("It rains.", "It rains a lot.");
    let theirs = before.replace("It rains.", "It never rains.");
    fs.insert_file(new, theirs.clone().into_bytes()).await;
    let attempt = attempt_at(new, fs, store, before, ours, theirs.clone()).await;
    save_at(new, fs, executor, store, &attempt.text, &theirs).await;
    let waiting = Some("The road is dry.\n");
    store
        .ask_about(fs, new, waiting, &attempt.text)
        .await
        .unwrap();
    fs.remove_file(new, Default::default()).await.unwrap();
}

/// Everything goes along: each question, each kept version, which of them nobody was told of, and
/// what the file had last. So does what was written down under the new name already.
#[gpui::test]
async fn a_new_name_takes_everything_along(cx: &mut TestAppContext) {
    use Meanwhile::*;

    let (old, new) = (Path::new(NOTE), Path::new(NEW));
    let question = |here: &str, there: &str| (here.to_string(), there.to_string());
    let first = question(HERE, THERE);
    let typed_on = "Warm it for two hours. Or";
    let mut faults = Vec::new();
    for meanwhile in [
        Nothing,
        AnotherParagraphTyped,
        TypedWithNoQuestion,
        AskedParagraphTyped,
        AnotherAsked,
        SavedWhatWasAsked,
        AnsweredElsewhere,
    ] {
        for is_name_used_before in [false, true] {
            let fs = disk(cx, &theirs()).await;
            let (executor, store) = (cx.executor(), Store::new(STORE.into()));
            if is_name_used_before {
                // In an earlier run of the program.
                let store = Store::new(STORE.into());
                another_note_before(&fs, &executor, &store).await;
            }
            if meanwhile != TypedWithNoQuestion {
                ask(&fs, &store).await.unwrap();
            }
            let mut file = theirs();
            if meanwhile != SavedWhatWasAsked {
                file = joined();
                save_at(old, &fs, &executor, &store, &file, BASE).await;
            }
            let untold = TOLD_LATER.as_bytes();
            let keep = store.keep(fs.as_ref(), old, untold, None, Why::GaveWay);
            keep.await.unwrap();
            let unread = [Unread::new("End.", SystemTime::UNIX_EPOCH)];
            store.set_unread(fs.as_ref(), old, &unread).await.unwrap();
            let ask_about = store.ask_about(fs.as_ref(), old, Some(WAITING), &file);
            ask_about.await.unwrap();

            fs.rename(old, new, Default::default()).await.unwrap();
            // Later than anything of the other note, by the times in the names of the versions.
            let versions = store.versions(fs.as_ref(), new).await.unwrap();
            let last = versions.first().and_then(Kept::when);
            let millisecond = Duration::from_millis(1);
            let at = last.map_or_else(|| Local::now() - millisecond, |last| last + millisecond);
            while Local::now() < at {
                std::thread::sleep(millisecond);
            }
            // What is asked in the end, and what was typed last.
            let (now, expected, typed) = match meanwhile {
                Nothing => (file.clone(), vec![first.clone()], Some(HERE)),
                AnotherParagraphTyped | TypedWithNoQuestion => {
                    let thin = "The door is thin.";
                    let now = file.replace("The door is thick.", thin);
                    let is_asked = meanwhile == AnotherParagraphTyped;
                    let expected = is_asked.then(|| first.clone()).into_iter().collect();
                    (now, expected, Some(thin))
                }
                AskedParagraphTyped => {
                    let now = file.replace(HERE, typed_on);
                    (now, vec![question(typed_on, THERE)], Some(typed_on))
                }
                AnotherAsked => {
                    let (thin, is_open) = ("The door is thin.", "The door is open.");
                    let [ours, theirs] =
                        [thin, is_open].map(|door| file.replace("The door is thick.", door));
                    fs.insert_file(new, theirs.clone().into_bytes()).await;
                    let asked = attempt_at(new, &fs, &store, &file, ours, theirs.clone());
                    let asked = asked.await;
                    file = theirs;
                    let both = vec![first.clone(), question(thin, is_open)];
                    (asked.text, both, Some(thin))
                }
                SavedWhatWasAsked => (joined(), vec![first.clone()], Some(HERE)),
                AnsweredElsewhere => {
                    let now = file.replace(HERE, "Leave it cold.");
                    fs.insert_file(new, now.clone().into_bytes()).await;
                    let read = store.questions_in(fs.as_ref(), new, &now);
                    read.await.unwrap();
                    (now, vec![], None)
                }
            };
            if !matches!(meanwhile, Nothing | AnsweredElsewhere) {
                save_at(new, &fs, &executor, &store, &now, &file).await;
            }

            let mut fault = |fault: String| {
                let before = if is_name_used_before {
                    ", a name used before"
                } else {
                    ""
                };
                faults.push(format!("{meanwhile:?}{before}: {fault}"));
            };
            let all_kept = kept_texts(&fs);
            if !store.note_moved(fs.as_ref(), old, new, at).await.unwrap() {
                fault("the windows do not hear that anything moved".into());
            }
            let found = open_at(&fs, NEW).await;
            if found != expected {
                fault(format!("is asked {found:?} and not {expected:?}"));
            }
            if !open_at(&fs, NOTE).await.is_empty() {
                fault("still asked under the old name".into());
            }
            let texts = async |store: &Store| {
                let versions = store.versions(fs.as_ref(), new).await.unwrap();
                let texts = versions.iter().map(|kept| text_of(&fs, &kept.path));
                texts.collect::<Vec<_>>()
            };
            let versions = texts(&store).await;
            for text in &all_kept {
                if !versions.contains(text) {
                    fault(format!("not kept of the new name: {text:?}"));
                }
            }
            let told_later = store.untold(fs.as_ref(), new).await.unwrap();
            if !told_later
                .iter()
                .any(|kept| text_of(&fs, &kept.path) == TOLD_LATER)
            {
                fault("one that nobody was told of is forgotten".into());
            }
            let still_unread = store.unread(fs.as_ref(), new).await.unwrap();
            if !unread.iter().all(|unread| still_unread.contains(unread)) {
                fault("what was not read counts as read".into());
            }

            // The program starts again, and opens the note as it is.
            let store = Store::new(STORE.into());
            store.opened(fs.as_ref(), new, &now, &now).await.unwrap();
            let found = open_at(&fs, NEW).await;
            if found != expected {
                fault(format!(
                    "after a start is asked {found:?} and not {expected:?}"
                ));
            }
            let versions = texts(&store).await;
            let mut waiting = vec![WAITING];
            if is_name_used_before {
                waiting.push("The road is dry.\n");
            }
            for waiting in waiting {
                if !versions.iter().any(|text| text == waiting) {
                    fault(format!("an undecided version is gone: {waiting:?}"));
                }
            }
            // While it is closed, what was typed last goes from the file.
            if let Some(typed) = typed {
                let without = now.replace(typed, "Written elsewhere.");
                fs.insert_file(new, without.clone().into_bytes()).await;
                let store = Store::new(STORE.into());
                let told = store.opened(fs.as_ref(), new, &without, &without).await;
                let told = told.unwrap();
                if !told
                    .iter()
                    .any(|kept| text_of(&fs, &kept.path).contains(typed))
                {
                    fault(format!("{typed:?} went without a word"));
                }
            }
        }
    }
    assert!(
        faults.is_empty(),
        "{}:\n{}",
        faults.len(),
        faults.join("\n")
    );
}
