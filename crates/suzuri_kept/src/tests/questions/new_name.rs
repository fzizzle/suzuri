//! A note gets another name. Its history stays together through saves, returns and restarts.

use super::*;

const NEW: &str = "/notes/other name.md";
/// Another version that the student has not decided about, under the old name.
const WAITING: &str = "Waiting for an answer.\n";
const TOLD_LATER: &str = "Nobody has read this yet.\n";

/// What happens as soon as the note has its new name.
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
    /// Another paragraph is typed and saved, and then an old copy comes back.
    OldCopyAfterTyping,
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
    // The very text that is asked about later.
    let theirs = joined().replace("The door is thick.", "The door is open.");
    let theirs = theirs.as_bytes();
    let keep = store.keep_other_version(fs, new, theirs, None);
    keep.await.unwrap();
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
        OldCopyAfterTyping,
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
            rename(&fs, &store, old, new).await;
            // What is asked in the end, and what was typed last.
            let (now, expected, typed) = match meanwhile {
                Nothing => (file.clone(), vec![first.clone()], Some(HERE)),
                AnotherParagraphTyped | TypedWithNoQuestion | OldCopyAfterTyping => {
                    let thin = "The door is thin.";
                    let now = file.replace("The door is thick.", thin);
                    let is_asked = meanwhile != TypedWithNoQuestion;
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
            let mut waiting = vec![WAITING.to_string()];
            let mut now = now;
            if meanwhile == OldCopyAfterTyping {
                waiting.push(std::mem::replace(&mut now, file.clone()));
                fs.insert_file(new, file.clone().into_bytes()).await;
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
            if is_name_used_before {
                waiting.push("The road is dry.\n".into());
            }
            for waiting in &waiting {
                if !versions.contains(waiting) {
                    fault(format!("an undecided version is gone: {waiting:?}"));
                }
            }
            // While it is closed, what was typed last goes from the file.
            if let Some(typed) = typed.filter(|_| meanwhile != OldCopyAfterTyping) {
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

const CAPITALS: &str = "/notes/Note.md";
const ASIDE: &str = "/notes/aside.md";

/// A note that has something of each kind that is kept and noted down: a question, versions, one
/// of them told of and one not, one that nobody has decided about, and a paragraph not read yet.
struct Thing {
    text: String,
    /// Every whole text, that of the file too.
    texts: Vec<String>,
    asked: (String, String),
    untold: String,
    unread: Unread,
}

impl Thing {
    async fn new(word: &str, note: &Path, fs: &FakeFs, executor: &BackgroundExecutor) -> Self {
        let store = Store::new(STORE.into());
        let before = format!("# {word}\n\nIt holds.\n\nThe {word} is warm.\n\nEnd.\n");
        let [here, there] = ["cold", "red"].map(|how| format!("The {word} is {how}."));
        let [ours, theirs] =
            [&here, &there].map(|block| before.replace(&format!("The {word} is warm."), block));
        fs.insert_file(note, theirs.clone().into_bytes()).await;
        let attempt = attempt_at(note, fs, &store, &before, ours, theirs.clone()).await;
        save_at(note, fs, executor, &store, &attempt.text, &theirs).await;
        let [told, untold, waiting] =
            ["Told", "Untold", "Waiting"].map(|what| format!("{what} of the {word}.\n"));
        for (text, is_told) in [(&told, true), (&untold, false)] {
            let keep = store.keep(fs, note, text.as_bytes(), None, Why::GaveWay);
            let kept = keep.await.unwrap();
            if is_told {
                store.mark_told(fs, &kept).await.unwrap();
            }
        }
        let ask_about = store.ask_about(fs, note, Some(&waiting), &attempt.text);
        ask_about.await.unwrap();
        let unread = Unread::new("End.", SystemTime::UNIX_EPOCH);
        let set = store.set_unread(fs, note, std::slice::from_ref(&unread));
        set.await.unwrap();
        Self {
            text: attempt.text.clone(),
            texts: vec![attempt.text, theirs, told, untold.clone(), waiting],
            asked: (here, there),
            untold,
            unread,
        }
    }

    /// The program has started again and opened the note, which is called `name` now.
    async fn faults(&self, name: &Path, fs: &FakeFs) -> Vec<String> {
        let store = Store::new(STORE.into());
        let opened = store.opened(fs, name, &self.text, &self.text).await;
        let told_now = opened.unwrap();
        let mut faults = Vec::new();
        let versions = store.versions(fs, name).await.unwrap();
        let texts = versions.iter().map(|kept| text_of(fs, &kept.path));
        faults.extend(faults_in(&self.texts, Some(&self.text), texts.collect()));
        let open = open_at(fs, &name.to_string_lossy()).await;
        if open != [self.asked.clone()] {
            faults.push(format!("is asked {open:?} and not {:?}", self.asked));
        }
        if !told_now
            .iter()
            .any(|kept| text_of(fs, &kept.path) == self.untold)
        {
            faults.push("one that nobody was told of is forgotten".into());
        }
        if store.unread(fs, name).await.unwrap() != std::slice::from_ref(&self.unread) {
            faults.push("what was not read counts as read".into());
        }
        faults
    }
}

/// Each of `texts` is there once, unless the file has it.
fn faults_in(texts: &[String], file: Option<&str>, there: Vec<String>) -> Vec<String> {
    let texts = texts.iter().filter(|text| Some(text.as_str()) != file);
    let times = texts.map(|text| (text, there.iter().filter(|there| *there == text).count()));
    times
        .filter(|(_, times)| *times != 1)
        .map(|(text, times)| format!("{times} times: {text:?}"))
        .collect()
}

/// The page of each of these has another name now, and keeps it.
async fn rename_all(names: &[(&Path, &Path)], fs: &FakeFs, store: &Store) {
    let mut moves = Vec::new();
    for (old, new) in names {
        let inode = fs.metadata(new).await.unwrap().unwrap().inode;
        moves.push((
            old.to_path_buf(),
            new.to_path_buf(),
            Some((inode, inode.into())),
            None,
        ));
    }
    let batch = Arc::new((uuid::Uuid::new_v4(), moves));
    store.names.lock().pending.push_back(batch);
    store.flush_names(fs).await.unwrap();
}

/// Another note had the new name before, only the capitals change, or two notes swap their names.
/// Wherever the program ends, nothing is gone from the disk at that moment, and after the next
/// start each note has its own history. Both sides of a swap must agree.
#[gpui::test]
async fn a_renaming_may_be_cut_off_anywhere(cx: &mut TestAppContext) {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Names {
        Fresh,
        UsedBefore,
        CapitalsOnly,
        Swapped,
    }

    let (old, new, aside) = (Path::new(NOTE), Path::new(NEW), Path::new(ASIDE));
    let capitals = Path::new(CAPITALS);
    let mut faults = Vec::new();
    for names in [
        Names::Fresh,
        Names::UsedBefore,
        Names::CapitalsOnly,
        Names::Swapped,
    ] {
        let mut ended_after = None;
        for steps in 0..4 * STEPS {
            let (fs, executor) = (disk(cx, "").await, cx.executor());
            fs.set_case_sensitive(names != Names::CapitalsOnly);
            let mine = Thing::new("kiln", old, &fs, &executor).await;
            let mut texts = mine.texts.clone();
            let mut other = None;
            if matches!(names, Names::UsedBefore | Names::Swapped) {
                let there = Thing::new("road", new, &fs, &executor).await;
                texts.extend(there.texts.clone());
                other = Some(there);
            }
            let move_file = async |from: &Path, to: &Path| {
                let moved = fs.rename(from, to, Default::default());
                moved.await.unwrap()
            };
            let (now_at, renamed): (_, &[(&Path, &Path)]) = match names {
                Names::Fresh => (new, &[(old, new)]),
                Names::CapitalsOnly => (capitals, &[(old, capitals)]),
                Names::UsedBefore => {
                    fs.remove_file(new, Default::default()).await.unwrap();
                    (new, &[(old, new)])
                }
                Names::Swapped => {
                    move_file(new, aside).await;
                    (new, &[(old, new), (new, old)])
                }
            };
            move_file(old, now_at).await;
            if names == Names::Swapped {
                move_file(aside, old).await;
            }

            let store = Store::new(STORE.into());
            let mut work = rename_all(renamed, &fs, &store).boxed_local();
            for _ in 0..steps {
                if futures::poll!(work.as_mut()).is_ready() {
                    ended_after.get_or_insert(steps);
                    break;
                }
            }
            drop(work);

            let mut fault = |fault| faults.push(format!("{names:?}, after {steps}: {fault}"));
            let on_disk = fs.files().into_iter().map(|path| text_of(&fs, &path));
            let on_disk = on_disk.collect::<Vec<_>>();
            for text in &texts {
                if !on_disk.contains(text) {
                    fault(format!("not on the disk: {text:?}"));
                }
            }
            let is_known = open_at(&fs, now_at.to_str().unwrap()).await == [mine.asked.clone()];
            if ended_after.is_some() && !is_known {
                fault("nothing is written down".to_string());
            }
            let store = Store::new(STORE.into());
            clean(fs.as_ref(), &store, |_| false).await.unwrap();
            let owner = if is_known { now_at } else { old };
            for found in mine.faults(owner, &fs).await {
                fault(format!("the kiln: {found}"));
            }
            if let Some(other) = other {
                if names == Names::Swapped {
                    assert_eq!(is_known, open_at(&fs, NOTE).await == [other.asked.clone()]);
                }
                if open_at(&fs, NOTE).await == [other.asked.clone()] {
                    for found in other.faults(old, &fs).await {
                        fault(format!("the road: {found}"));
                    }
                } else if open_at(&fs, NEW).await != [other.asked.clone()] {
                    let versions = store.versions(fs.as_ref(), new).await.unwrap();
                    let there = versions
                        .iter()
                        .filter(|v| v.is_left)
                        .map(|k| text_of(&fs, &k.path));
                    for found in faults_in(&other.texts, None, there.collect()) {
                        fault(format!("the note before: {found}"));
                    }
                } else if names == Names::Swapped && ended_after.is_some() {
                    fault("the second page did not follow".into());
                }
            }
            if ended_after.is_some() {
                break;
            }
        }
        assert!(ended_after.is_some(), "{names:?}: more steps are needed");
    }
    assert!(
        faults.is_empty(),
        "{}:\n{}",
        faults.len(),
        faults.join("\n")
    );
}

/// Each page acts on what it saw, even when another program has since written a name.
#[gpui::test]
async fn the_last_words_stay_with_the_note(cx: &mut TestAppContext) {
    #[derive(Debug, Clone, Copy)]
    enum Change {
        Restart,
        Returned,
        SecondWindow,
        SecondProgram,
        LaterName,
        SlowPage,
        Folder,
        Capitals,
        Reused,
    }
    use Change::*;
    let (a, b, c) = (Path::new(NOTE), Path::new(NEW), Path::new(ASIDE));
    let unique = "Saved here, after the first copy.\n";
    for change in [
        Restart,
        Returned,
        SecondWindow,
        SecondProgram,
        LaterName,
        SlowPage,
        Folder,
        Capitals,
        Reused,
    ] {
        let d = disk(cx, BASE).await;
        let fs = d.as_ref();
        let store = Store::new(STORE.into());
        let again = Store::new(STORE.into());
        store.opened(fs, a, BASE, BASE).await.unwrap();
        let first = store.home(fs, a).await.unwrap();
        let late = again.home(fs, a).await.unwrap();
        let mut dest = match change {
            Folder => Path::new("/books/note.md"),
            Capitals => Path::new(CAPITALS),
            _ => b,
        };
        if matches!(change, Folder) {
            fs.rename(Path::new("/notes"), Path::new("/books"), Default::default())
                .await
                .unwrap();
        } else {
            fs.rename(a, dest, Default::default()).await.unwrap();
        }
        report(&store, fs, &first, dest).await.unwrap();
        save_at(dest, fs, &cx.executor(), &store, unique, BASE).await;
        let second = store.home(fs, dest).await.unwrap();
        match change {
            Returned | SecondWindow | SecondProgram => {
                clean(fs, &again, |_| false).await.unwrap();
                fs.insert_file(a, BASE.as_bytes().to_vec()).await;
                report(&store, fs, &second, a).await.unwrap();
                if matches!(change, SecondWindow) {
                    fs.rename(b, c, Default::default()).await.unwrap();
                    report(&store, fs, &second, c).await.unwrap();
                } else if matches!(change, SecondProgram) {
                    report(&again, fs, &late, b).await.unwrap();
                }
                dest = a;
            }
            LaterName => {
                fs.rename(b, c, Default::default()).await.unwrap();
                report(&store, fs, &second, c).await.unwrap();
                report(&again, fs, &late, b).await.unwrap();
                dest = c;
            }
            SlowPage | Reused => {
                store.fresh(fs, a).await.unwrap();
                save(
                    fs,
                    &cx.executor(),
                    &store,
                    a,
                    new_text("An unrelated story.\n", None),
                )
                .await
                .mtime
                .unwrap();
                if matches!(change, SlowPage) {
                    cx.executor()
                        .advance_clock(std::time::Duration::from_secs(5));
                    report(&again, fs, &late, b).await.unwrap();
                }
                assert_ne!(again.home(fs, a).await.unwrap().folder, first.folder);
            }
            _ => {}
        }
        let restart = Store::new(STORE.into());
        clean(fs, &restart, |_| false).await.unwrap();
        assert_eq!(
            restart.home(fs, dest).await.unwrap().folder,
            first.folder,
            "{change:?}"
        );
        fs.insert_file(dest, BASE.as_bytes().to_vec()).await;
        let told = restart.opened(fs, dest, BASE, BASE).await.unwrap();
        assert!(
            told.iter()
                .any(|k| !k.is_left && text_of(fs, &k.path) == unique),
            "{change:?}"
        );
    }
}

#[gpui::test]
async fn a_late_program_cannot_give_a_stranger_a_question(cx: &mut TestAppContext) {
    let (a, b, c) = (Path::new(NOTE), Path::new(NEW), Path::new(ASIDE));
    let d = disk(cx, "").await;
    let fs = d.as_ref();
    let thing = Thing::new("kiln", a, fs, &cx.executor()).await;
    let one = Store::new(STORE.into());
    let two = Store::new(STORE.into());
    let stale = two.home(fs, a).await.unwrap();
    // Preview c takes the whole record as the name of the note.
    let record = one.folder_of(&stale).join(".note");
    assert_eq!(PathBuf::from(fs.load(&record).await.unwrap()), a);
    assert_eq!(one.home(fs, a).await.unwrap(), stale);
    let before = two.questions(fs, a).await.unwrap().open.remove(0);
    for (from, to) in [(a, b), (b, c)] {
        fs.rename(from, to, Default::default()).await.unwrap();
        rename(fs, &one, from, to).await;
    }
    report(&two, fs, &stale, b).await.unwrap();
    let store = Store::new(STORE.into());
    assert!(store.versions(fs, b).await.unwrap().is_empty());
    let other = "Different note, nothing in common.\n";
    fs.insert_file(b, other.as_bytes().to_vec()).await;
    assert!(store.opened(fs, b, other, other).await.unwrap().is_empty());
    assert_eq!(open_at(fs, ASIDE).await, [thing.asked]);
    two.answer(fs, &before).await.unwrap();
    assert!(open_at(fs, ASIDE).await.is_empty());
}

#[gpui::test]
async fn an_earlier_note_is_safe_even_before_a_new_file_is_written(cx: &mut TestAppContext) {
    let a = Path::new(NOTE);
    let fs = disk(cx, OLD).await;
    let fs = fs.as_ref();
    let store = Store::new(STORE.into());
    store.remember(fs, a, OLD).await.unwrap();
    fs.remove_file(a, Default::default()).await.unwrap();
    store.fresh(fs, a).await.unwrap();
    let store = Store::new(STORE.into());
    clean(fs, &store, |_| false).await.unwrap();
    let kept = store.versions(fs, a).await.unwrap();
    assert!(
        kept.iter()
            .any(|k| k.is_left && text_of(fs, &k.path) == OLD)
    );
}

#[gpui::test]
async fn a_late_open_does_not_replace_an_earlier_note(cx: &mut TestAppContext) {
    let (a, b) = (Path::new(NOTE), Path::new(NEW));
    let other = "Unique of first note.\n";
    for step in 0..STEPS {
        let d = disk(cx, BASE).await;
        let fs = d.as_ref();
        let store = Store::new(STORE.into());
        fs.insert_file(b, BASE.as_bytes().to_vec()).await;
        save_at(b, fs, &cx.executor(), &store, other, BASE).await;
        fs.remove_file(b, Default::default()).await.unwrap();
        let mut opening = store.opened(fs, a, BASE, BASE).boxed_local();
        let mut done = false;
        for _ in 0..step {
            if let std::task::Poll::Ready(result) = futures::poll!(opening.as_mut()) {
                result.unwrap();
                done = true;
                break;
            }
        }
        fs.rename(a, b, Default::default()).await.unwrap();
        if !done {
            opening.await.unwrap();
        }
        rename(fs, &store, a, b).await;
        save_at(
            b,
            fs,
            &cx.executor(),
            &store,
            "More of the new note.\n",
            BASE,
        )
        .await;
        let kept = store.versions(fs, b).await.unwrap();
        assert!(
            kept.iter()
                .any(|k| k.is_left && text_of(fs, &k.path) == other),
            "{step}"
        );
        if done {
            return;
        }
    }
    panic!("more steps are needed");
}

#[gpui::test]
async fn one_damaged_name_cannot_change_another_note(cx: &mut TestAppContext) {
    let (a, b) = (Path::new(NOTE), Path::new(NEW));
    for damaged in [b"".as_slice(), b"{", br#"{"version":2}"#, b"\xff"] {
        let d = disk(cx, "").await;
        let fs = d.as_ref();
        let mine = Thing::new("kiln", a, fs, &cx.executor()).await;
        let other = Thing::new("road", b, fs, &cx.executor()).await;
        let store = Store::new(STORE.into());
        let home = store.home(fs, a).await.unwrap();
        let path = store.folder_of(&home).join(".note");
        for k in store.untold(fs, a).await.unwrap() {
            store.mark_told(fs, &k).await.unwrap();
        }
        fs.insert_file(&path, damaged.to_vec()).await;
        fs.insert_file(a, BASE.as_bytes().to_vec()).await;
        let told = store.opened(fs, a, BASE, BASE).await.unwrap();
        assert_eq!(told.len(), 1);
        store.mark_told(fs, &told[0]).await.unwrap();
        assert!(store.opened(fs, a, BASE, BASE).await.unwrap().is_empty());
        let store = Store::new(STORE.into());
        let kept = store.versions(fs, a).await.unwrap();
        assert!(kept.iter().all(|k| k.is_left));
        let texts = kept.iter().map(|k| text_of(fs, &k.path)).collect();
        assert_eq!(faults_in(&mine.texts, None, texts), Vec::<String>::new());
        assert!(open_at(fs, NOTE).await.is_empty());
        store
            .keep(fs, a, b"New text.", None, Why::GaveWay)
            .await
            .unwrap();
        assert_eq!(fs.load_bytes(&path).await.unwrap(), damaged);
        assert!(other.faults(b, fs).await.is_empty());
        assert_eq!(
            store.seen(fs, &home, "file").await.unwrap(),
            Some(mine.text)
        );
        assert_eq!(store.noted(fs, &home).await.unwrap().list().open.len(), 1);
    }
}

#[gpui::test]
async fn a_question_with_an_earlier_copy(cx: &mut TestAppContext) {
    let (a, b) = (Path::new(NOTE), Path::new(NEW));
    let d = disk(cx, "").await;
    let fs = d.as_ref();
    let store = Store::new(STORE.into());
    let theirs = theirs();
    fs.insert_file(b, theirs.as_bytes().to_vec()).await;
    let older = store
        .keep_other_version(fs, b, theirs.as_bytes(), None)
        .await
        .unwrap();
    fs.remove_file(b, Default::default()).await.unwrap();
    fs.insert_file(a, BASE.as_bytes().to_vec()).await;
    store.opened(fs, a, BASE, BASE).await.unwrap();
    fs.rename(a, b, Default::default()).await.unwrap();
    rename(fs, &store, a, b).await;
    fs.insert_file(b, theirs.as_bytes().to_vec()).await;
    let attempt = attempt_at(b, fs, &store, BASE, ours(), theirs.clone()).await;
    save_at(b, fs, &cx.executor(), &store, &attempt.text, &theirs).await;
    let questions = open_at(fs, NEW).await;
    assert_eq!(questions, is_open(HERE));
    assert!(store.is_asked_about(fs, &older).await.unwrap());
    assert_eq!(
        store
            .versions(fs, b)
            .await
            .unwrap()
            .iter()
            .filter(|k| text_of(fs, &k.path) == theirs)
            .count(),
        1
    );
}

/// A late report from the window that watches a single file must not give it the
/// next note's questions or let it save there. A deliberate Save As is a new note.
#[gpui::test]
async fn the_page_that_watches_only_one_file(cx: &mut TestAppContext) {
    let (a, b, c) = (Path::new(NOTE), Path::new(NEW), Path::new(ASIDE));
    for intentional in [false, true] {
        let d = disk(cx, "").await;
        let fs = d.as_ref();
        let mine = Thing::new("kiln", a, fs, &cx.executor()).await;
        let (one, two, keeper) = cx.update(|cx| {
            KeptVersions::init(STORE.into(), d.clone(), cx);
            let one = cx.new(|_| ());
            let two = cx.new(|_| ());
            for page in [&one, &two] {
                KeptVersions::observe(page, a.into(), cx);
            }
            (one, two, KeptVersions::global(cx).unwrap())
        });
        cx.run_until_parked();
        fs.rename(a, b, Default::default()).await.unwrap();
        cx.update(|cx| {
            KeptVersions::moved([(Some(one.entity_id()), a.into(), b.into(), None)], cx)
        });
        cx.run_until_parked();
        let first = one.entity_id().as_u64();
        let second = two.entity_id().as_u64();
        if intentional {
            let file = keeper
                .update(cx, |v, cx| v.for_save(second, a.into(), true, cx))
                .await
                .unwrap();
            fs.insert_file(a, OLD.as_bytes().to_vec()).await;
            drop(file);
            assert_eq!(cx.update(|cx| KeptVersions::comes_back(a, cx)), None);
            assert_eq!(open_at(fs, NEW).await, [mine.asked]);
        } else {
            fs.rename(b, c, Default::default()).await.unwrap();
            cx.update(|cx| {
                KeptVersions::moved([(Some(one.entity_id()), b.into(), c.into(), None)], cx)
            });
            drop(
                keeper
                    .update(cx, |v, cx| v.for_save(first, c.into(), false, cx))
                    .await
                    .unwrap(),
            );
            fs.insert_file(b, OLD.as_bytes().to_vec()).await;
            cx.executor().advance_clock(Duration::from_secs(5));
            cx.update(|cx| {
                KeptVersions::moved([(Some(two.entity_id()), a.into(), b.into(), None)], cx)
            });
            assert!(
                keeper
                    .update(cx, |v, cx| v.for_save(second, b.into(), false, cx))
                    .await
                    .is_err()
            );
            assert!(open_at(fs, NEW).await.is_empty());
            assert_eq!(open_at(fs, ASIDE).await, [mine.asked]);
        }
    }
}

/// An editor can write a fresh file under the same name. Only a surviving
/// sibling with the old identity and text casts doubt on the history.
#[gpui::test]
async fn the_old_file_may_still_be_there_after_a_restart(cx: &mut TestAppContext) {
    for case in ["replaced", "copy", "moved", "moved and edited"] {
        let d = disk(cx, BASE).await;
        let fs = d.as_ref();
        let store = Store::new(STORE.into());
        let (a, b) = (Path::new(NOTE), Path::new(NEW));
        store.opened(fs, a, BASE, BASE).await.unwrap();
        let old = store
            .keep(fs, a, OLD.as_bytes(), None, Why::GaveWay)
            .await
            .unwrap();
        if case.starts_with("moved") {
            fs.rename(a, b, Default::default()).await.unwrap();
            if case == "moved and edited" {
                fs.write(b, b"A change.").await.unwrap();
            }
        } else {
            fs.remove_file(a, Default::default()).await.unwrap();
            if case == "copy" {
                fs.insert_file(b, BASE.as_bytes().to_vec()).await;
            }
        }
        fs.insert_file(a, THEIRS.as_bytes().to_vec()).await;
        let (page, keeper, restart) = cx.update(|cx| {
            KeptVersions::init(STORE.into(), d.clone(), cx);
            let page = cx.new(|_| ());
            KeptVersions::observe(&page, a.into(), cx);
            (
                page,
                KeptVersions::global(cx).unwrap(),
                KeptVersions::store(cx).unwrap().0,
            )
        });
        cx.run_until_parked();
        restart.opened(fs, a, THEIRS, THEIRS).await.unwrap();
        let id = page.entity_id().as_u64();
        let check = keeper.update(cx, |v, cx| v.for_save(id, a.into(), false, cx));
        let (history, ready, _) = check.await.unwrap();
        assert!(ready);
        let versions = history.versions(fs, a).await.unwrap();
        let found = versions.iter().find(|k| k.path == old.path).unwrap();
        assert_eq!(found.is_left, case == "moved", "{case}");
    }
}

#[gpui::test]
async fn one_save_does_not_hold_a_second_notes_name(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let keeper = cx.update(|cx| {
        KeptVersions::init(STORE.into(), fs.clone(), cx);
        KeptVersions::global(cx).unwrap()
    });
    let (_store, ready, _) = keeper
        .update(cx, |v, cx| v.for_save(1, NOTE.into(), false, cx))
        .await
        .unwrap();
    assert!(ready);
    fs.create_dir(Path::new(STORE)).await.unwrap();
    assert!(
        fs.try_lock_file(
            Path::new(STORE).join(".naming").as_path(),
            fs::FileLockKind::Exclusive
        )
        .await
        .unwrap()
        .is_some()
    );
}

#[gpui::test]
async fn a_page_can_open_during_the_first_write_of_its_record(cx: &mut TestAppContext) {
    let d = disk(cx, BASE).await;
    let fs = d.as_ref();
    let store = Store::new(STORE.into());
    let note = Path::new(NOTE);
    let home = store.home(fs, note).await.unwrap();
    let folder = store.folder_of(&home);
    fs.create_dir(&folder).await.unwrap();
    let record = folder.join(crate::store::OF_NOTE);
    let temp = fs::path_beside(&record, "new");
    fs.write(&temp, &serde_json::to_vec(&home).unwrap())
        .await
        .unwrap();
    let seen = store.home(fs, note).await.unwrap();
    fs.rename(&temp, &record, Default::default()).await.unwrap();
    assert_eq!(seen, store.home(fs, note).await.unwrap());
}

/// As soon as one note has its new name, a restart finds the entire batch.
#[gpui::test]
async fn a_folder_rename_is_one_step(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let (a, b) = (Path::new(NOTE), Path::new(NEW));
    let one = Thing::new("kiln", a, &fs, &cx.executor()).await;
    let two = Thing::new("road", b, &fs, &cx.executor()).await;
    fs.insert_file(ASIDE, OLD.as_bytes().to_vec()).await;
    let new = |name: &Path| Path::new("/books").join(name.file_name().unwrap());
    fs.rename(Path::new("/notes"), Path::new("/books"), Default::default())
        .await
        .unwrap();
    let (send, snapshot) = futures::channel::oneshot::channel();
    let _watch = cx.update(|cx| {
        KeptVersions::init(STORE.into(), fs.clone(), cx);
        let mut once = Some(send);
        let disk = fs.clone();
        let watching = cx.subscribe(&KeptVersions::global(cx).unwrap(), move |_, event, _| {
            if matches!(event, KeptEvent::Renamed { note, .. } if *note == new(a)) {
                let files = disk
                    .files()
                    .into_iter()
                    .map(|p| (p.clone(), disk.read_file_sync(p).unwrap()))
                    .collect::<Vec<_>>();
                once.take().unwrap().send(files).unwrap();
            }
        });
        KeptVersions::moved(
            [a, b, Path::new(ASIDE)].map(|old| (None, old.into(), new(old), Some(0))),
            cx,
        );
        watching
    });
    let restart = FakeFs::new(cx.executor());
    for (path, contents) in snapshot.await.unwrap() {
        restart.create_dir(path.parent().unwrap()).await.unwrap();
        restart.insert_file(&path, contents).await;
    }
    let store = Store::new(STORE.into());
    clean(restart.as_ref(), &store, |_| false).await.unwrap();
    let again = store.all_untold(restart.as_ref()).await.unwrap();
    for (name, thing) in [(new(a), &one), (new(b), &two)] {
        assert!(
            again
                .iter()
                .any(|kept| kept.note == name && text_of(&restart, &kept.path) == thing.untold)
        );
        assert_eq!(thing.faults(&name, &restart).await, Vec::<String>::new());
    }
    cx.run_until_parked();
    assert_eq!(store.all_homes(fs.as_ref()).await.unwrap().len(), 2);
    assert_eq!(two.faults(&new(b), &fs).await, Vec::<String>::new());
}

#[gpui::test]
async fn a_folder_rename_follows_the_previous_one(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let (a, b) = (Path::new(NOTE), Path::new(NEW));
    let one = Thing::new("kiln", a, &fs, &cx.executor()).await;
    let two = Thing::new("road", b, &fs, &cx.executor()).await;
    let under = |dir: &str, name: &Path| Path::new(dir).join(name.file_name().unwrap());
    fs.rename(Path::new("/notes"), Path::new("/last"), Default::default())
        .await
        .unwrap();
    cx.update(|cx| {
        KeptVersions::init(STORE.into(), fs.clone(), cx);
        for (from, to) in [("/notes", "/middle"), ("/middle", "/last")] {
            KeptVersions::moved(
                [a, b].map(|old| (None, under(from, old), under(to, old), Some(0))),
                cx,
            );
        }
    });
    cx.run_until_parked();
    for (name, thing) in [(a, one), (b, two)] {
        assert_eq!(
            thing.faults(&under("/last", name), &fs).await,
            Vec::<String>::new()
        );
    }
}

#[gpui::test]
async fn the_destination_moved_while_the_folder_was_being_renamed(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let fs = fs.as_ref();
    let (a, b, aside) = (Path::new(NOTE), Path::new(NEW), Path::new(ASIDE));
    let road = Thing::new("road", b, fs, &cx.executor()).await;
    let store = Store::new(STORE.into());
    let from = store.home(fs, a).await.unwrap();
    let batch = store.with_homes(store.homes(fs, b).await.unwrap());
    fs.rename(b, aside, Default::default()).await.unwrap();
    rename_all(&[(b, aside)], fs, &store).await;
    report(&batch, fs, &from, b).await.unwrap();
    assert_eq!(road.faults(aside, fs).await, Vec::<String>::new());
}

/// The writer has not even taken the file lock. A new page and a first save
/// already know which history belongs to which note.
#[gpui::test(iterations = 5)]
async fn nobody_comes_between_while_a_folder_is_renamed(cx: &mut TestAppContext) {
    for (open, reuse) in [(true, false), (false, true), (true, true)] {
        let fs = disk(cx, OLD).await;
        let (old, new) = (Path::new(NEW), Path::new("/books/other name.md"));
        let road = Thing::new("road", old, &fs, &cx.executor()).await;
        let beam = "# Beam\n\nThe beam bends.\n";
        fs.rename(Path::new("/notes"), Path::new("/books"), Default::default())
            .await
            .unwrap();
        fs.create_dir(Path::new("/notes")).await.unwrap();
        if open && reuse {
            fs.insert_file(old, beam.as_bytes().to_vec()).await;
        }
        let (keeper, store, page) = cx.update(|cx| {
            KeptVersions::init(STORE.into(), fs.clone(), cx);
            (
                KeptVersions::global(cx).unwrap(),
                KeptVersions::store(cx).unwrap().0,
                cx.new(|_| ()),
            )
        });
        let lock = store.naming(fs.as_ref()).await.unwrap();
        let inode = fs.metadata(new).await.unwrap().unwrap().inode;
        cx.update(|cx| KeptVersions::moved([(None, old.into(), new.into(), Some(inode))], cx));
        if !open {
            let (history, ready, _) = keeper
                .update(cx, |v, cx| v.for_save(0, new.into(), false, cx))
                .await
                .unwrap();
            assert!(ready);
            save_at(new, &fs, &cx.executor(), &history, &road.text, &road.text).await;
            assert_ne!(inode, fs.metadata(new).await.unwrap().unwrap().inode);
        }
        let name = if reuse { old } else { new };
        if open {
            cx.update(|cx| KeptVersions::observe(&page, name.into(), cx));
            let text = if reuse { beam } else { &road.text };
            let task = cx.background_spawn({
                let (store, fs, text) = (store.clone(), fs.clone(), text.to_owned());
                async move { store.opened(fs.as_ref(), name, &text, &text).await }
            });
            cx.run_until_parked();
            let told = task
                .now_or_never()
                .expect("opening waited for the rename")
                .unwrap();
            assert_eq!(told.is_empty(), reuse);
        }
        let id = page.entity_id().as_u64();
        for _ in 0..2 {
            let check = keeper.update(cx, |v, cx| v.for_save(id, name.into(), !open, cx));
            cx.run_until_parked();
            let (history, ready, _) = check
                .now_or_never()
                .expect("saving waited for the rename")
                .unwrap();
            assert!(ready);
            if !open && !fs.is_file(old).await {
                let saved = save(
                    fs.as_ref(),
                    &cx.executor(),
                    &history,
                    old,
                    new_text(beam, None),
                )
                .await;
                saved.mtime.unwrap();
                assert!(saved.recorded);
            }
        }
        drop(lock);
        cx.run_until_parked();
        assert_eq!(fs.load(new).await.unwrap(), road.text);
        assert!(road.faults(new, &fs).await.is_empty());
        if reuse {
            assert_eq!(fs.load(old).await.unwrap(), beam);
            assert!(
                store
                    .versions(fs.as_ref(), new)
                    .await
                    .unwrap()
                    .iter()
                    .all(|v| text_of(&fs, &v.path) != beam)
            );
        }
    }
}

#[gpui::test]
async fn one_report_twice_or_a_second_move(cx: &mut TestAppContext) {
    let (a, b) = (Path::new(NOTE), Path::new(NEW));
    for again in [false, true] {
        for delay in [10, 5000] {
            for reuse in [false, true] {
                let fs = disk(cx, OLD).await;
                let road = Thing::new("road", a, &fs, &cx.executor()).await;
                let keepers = cx.update(|cx| {
                    [(); 2].map(|_| {
                        KeptVersions::init(STORE.into(), fs.clone(), cx);
                        KeptVersions::global(cx).unwrap()
                    })
                });
                fs.rename(a, b, Default::default()).await.unwrap();
                let inode = fs.metadata(b).await.unwrap().unwrap().inode;
                let report = |cx: &mut TestAppContext, i: usize, inode| {
                    keepers[i].update(cx, |v, cx| {
                        v.follow([(None, a.into(), b.into(), Some(inode))], cx)
                    });
                    cx.run_until_parked();
                };
                report(cx, 0, inode);
                let beam = if reuse {
                    Some(Thing::new("beam", a, &fs, &cx.executor()).await)
                } else {
                    None
                };
                cx.executor().advance_clock(Duration::from_millis(delay));
                report(cx, usize::from(again), inode);
                assert!(
                    road.faults(b, &fs).await.is_empty(),
                    "{again} {delay} {reuse}"
                );
                if let Some(beam) = beam {
                    assert!(beam.faults(a, &fs).await.is_empty());
                    fs.rename(
                        a,
                        b,
                        fs::RenameOptions {
                            overwrite: true,
                            ..Default::default()
                        },
                    )
                    .await
                    .unwrap();
                    report(cx, 0, fs.metadata(b).await.unwrap().unwrap().inode);
                    assert!(beam.faults(b, &fs).await.is_empty());
                }
            }
        }
    }
}

/// The page is still looking for the history of its note when the folder gets another name.
#[gpui::test(iterations = 10)]
async fn a_folder_is_renamed_right_after_a_note_was_opened(cx: &mut TestAppContext) {
    let fs = disk(cx, OLD).await;
    let (old, new) = (Path::new(NEW), Path::new("/books/other name.md"));
    let road = Thing::new("road", old, &fs, &cx.executor()).await;
    let page = cx.update(|cx| {
        KeptVersions::init(STORE.into(), fs.clone(), cx);
        let page = cx.new(|_| ());
        KeptVersions::observe(&page, old.into(), cx);
        page
    });
    cx.executor().simulate_random_delay().await;
    fs.rename(Path::new("/notes"), Path::new("/books"), Default::default())
        .await
        .unwrap();
    let id = page.entity_id();
    cx.update(|cx| KeptVersions::moved([(Some(id), old.into(), new.into(), None)], cx));
    cx.run_until_parked();
    assert_eq!(road.faults(new, &fs).await, Vec::<String>::new());
}

/// Both windows of the same note can hear the same report. Also try no window at all.
#[gpui::test]
async fn the_history_follows_the_file(cx: &mut TestAppContext) {
    let (a, b, c, cap) = (
        Path::new(NOTE),
        Path::new(NEW),
        Path::new(ASIDE),
        Path::new(CAPITALS),
    );
    for how in [
        "twice",
        "back",
        "roundtrip",
        "swap",
        "replaced then swapped",
        "opening",
        "new at old name",
        "late news",
        "other folder",
        "chain",
        "early",
        "sync",
        "capitals",
        "recycled",
    ] {
        for windows in 0..=2 {
            let fs = disk(cx, OLD).await;
            let mut one = Thing::new("kiln", a, &fs, &cx.executor()).await;
            let new = matches!(how, "new at old name" | "late news" | "other folder");
            let opening = new || how == "opening";
            let swap = matches!(how, "swap" | "opening" | "replaced then swapped");
            let linked = swap || how == "chain";
            let two = if linked {
                Some(Thing::new("road", b, &fs, &cx.executor()).await)
            } else {
                None
            };
            let (pages, keeper) = cx.update(|cx| {
                KeptVersions::init(STORE.into(), fs.clone(), cx);
                let pages = (0..windows)
                    .map(|_| {
                        let p = cx.new(|_| ());
                        if !opening {
                            KeptVersions::observe(&p, a.into(), cx);
                        }
                        p
                    })
                    .collect::<Vec<_>>();
                (pages, KeptVersions::global(cx).unwrap())
            });
            cx.run_until_parked();
            if matches!(how, "sync" | "replaced then swapped") {
                fs.remove_file(a, Default::default()).await.unwrap();
                fs.insert_file(a, one.text.as_bytes().to_vec()).await;
            }
            if how == "capitals" {
                fs.set_case_sensitive(false);
            }
            let to = match how {
                "capitals" => cap,
                "other folder" => {
                    fs.create_dir(Path::new("/notes/old")).await.unwrap();
                    Path::new("/notes/old/away.md")
                }
                _ => b,
            };
            let inode = fs.metadata(a).await.unwrap().unwrap().inode;
            if how == "recycled" {
                // Model a disk that gave the deleted road's number to the kiln.
                Thing::new("road", b, &fs, &cx.executor()).await;
                fs.remove_file(b, Default::default()).await.unwrap();
                let store = Store::new(STORE.into());
                fs.atomic_write(store.seen_path(&Home::first(b), "inode"), inode.to_string())
                    .await
                    .unwrap();
                one.text = one.text.replace("End.", "A change while closed.\n\nEnd.");
                one.texts[0] = one.text.clone();
                fs.write(a, one.text.as_bytes()).await.unwrap();
            }
            if linked {
                fs.rename(b, c, Default::default()).await.unwrap();
            }
            fs.rename(a, to, Default::default()).await.unwrap();
            let other = if swap { a } else { c };
            if swap {
                fs.rename(c, a, Default::default()).await.unwrap();
            }
            if new {
                fs.insert_file(a, OLD.as_bytes().to_vec()).await;
            }
            if how == "late news" {
                let store = keeper.read_with(cx, |v, _| v.store.clone());
                store.opened(fs.as_ref(), a, OLD, OLD).await.unwrap();
            }
            if how == "early" {
                let fresh = Store::new(STORE.into());
                fresh
                    .opened(fs.as_ref(), b, &one.text, &one.text)
                    .await
                    .unwrap();
            }
            let mut reports = vec![(None, a.to_path_buf(), to.to_path_buf(), Some(inode))];
            if linked {
                reports.push((
                    None,
                    b.to_path_buf(),
                    other.to_path_buf(),
                    Some(fs.metadata(other).await.unwrap().unwrap().inode),
                ));
            }
            let again = matches!(how, "twice" | "back" | "roundtrip");
            let end = match how {
                "twice" => c,
                "back" | "roundtrip" => a,
                _ => to,
            };
            let writer = keeper.read_with(cx, |v, _| v.store.naming.clone());
            let held = opening.then(|| writer.try_lock().unwrap());
            if opening {
                // The page read A just before the swap, or its replacement before the news.
                for page in &pages {
                    cx.update(|cx| KeptVersions::observe(page, a.into(), cx));
                }
            }
            if how == "other folder" {
                cx.run_until_parked();
            }
            cx.update(|cx| {
                for n in 0..windows.max(1) {
                    reports[0].0 = pages.get(n).map(|p| p.entity_id());
                    KeptVersions::moved(reports.clone(), cx);
                }
            });
            if let Some(lock) = held {
                cx.run_until_parked();
                drop(lock);
            }
            if again {
                fs.rename(b, end, Default::default()).await.unwrap();
                cx.update(|cx| {
                    KeptVersions::moved(
                        [(
                            pages.first().map(|p| p.entity_id()),
                            b.into(),
                            end.into(),
                            Some(inode),
                        )],
                        cx,
                    )
                });
            }
            cx.run_until_parked();
            let end = if how == "roundtrip" {
                fs.rename(a, c, Default::default()).await.unwrap();
                cx.update(|cx| {
                    KeptVersions::moved(
                        [(
                            pages.first().map(|p| p.entity_id()),
                            a.into(),
                            c.into(),
                            Some(inode),
                        )],
                        cx,
                    )
                });
                cx.run_until_parked();
                c
            } else {
                end
            };
            let errors = one.faults(end, &fs).await;
            assert!(errors.is_empty(), "{how} {windows}: {errors:?}");
            if let Some(two) = two {
                assert!(two.faults(other, &fs).await.is_empty(), "{how} {windows}");
            }
            let on_page = if new { a } else { end };
            for p in pages {
                let check = keeper.update(cx, |v, cx| {
                    v.for_save(p.entity_id().as_u64(), on_page.into(), false, cx)
                });
                let saved = check
                    .await
                    .unwrap_or_else(|e| panic!("{how} {windows}: {e}"));
                assert!(saved.1, "{how} {windows}");
            }
        }
    }
}

#[gpui::test]
async fn both_copies_of_the_names(cx: &mut TestAppContext) {
    let (a, b, c) = (Path::new(NOTE), Path::new(NEW), Path::new(ASIDE));
    let last = Path::new("/kept/.names0");
    let previous = Path::new("/kept/.names1");
    for how in [
        "whole",
        "short",
        "byte",
        "older",
        "both",
        "both cold",
        "newer",
        "preview",
    ] {
        let fs = disk(cx, OLD).await;
        let one = Thing::new("kiln", a, &fs, &cx.executor()).await;
        let store = Store::new(STORE.into());
        let first = store.home(fs.as_ref(), a).await.unwrap();
        for (old, new) in [(a, b), (b, c)] {
            fs.rename(old, new, Default::default()).await.unwrap();
            rename(&fs, &store, old, new).await;
        }
        let still = Path::new("/notes/still.md");
        let road = Thing::new("road", still, &fs, &cx.executor()).await;
        let mut bytes = fs.load_bytes(last).await.unwrap();
        match how {
            "short" => bytes.truncate(bytes.len() / 2),
            "byte" => bytes[3] ^= 1,
            "older" => bytes = fs.load_bytes(previous).await.unwrap(),
            "both" | "both cold" => {
                bytes.clear();
                fs.write(previous, b"torn").await.unwrap();
            }
            "newer" => bytes[0] = b'2',
            _ => {}
        }
        fs.write(last, &bytes).await.unwrap();
        let restart = Store::new(STORE.into());
        match how {
            "both" | "both cold" => {
                fs.insert_file(a, THEIRS.as_bytes().to_vec()).await;
                assert!(open_at(&fs, NOTE).await.is_empty());
                let kept = restart.versions(fs.as_ref(), a).await.unwrap();
                assert!(!kept.is_empty() && kept.iter().all(|k| k.is_left));
                let untold = restart.all_untold(fs.as_ref()).await.unwrap();
                assert!(
                    untold
                        .iter()
                        .any(|k| k.is_left && text_of(&fs, &k.path) == one.untold)
                );
                let keeper = cx.update(|cx| {
                    KeptVersions::init(STORE.into(), fs.clone(), cx);
                    KeptVersions::global(cx).unwrap()
                });
                let ready = |cx: &mut TestAppContext, name: &Path| {
                    keeper.update(cx, |v, cx| v.for_save(7, name.into(), false, cx))
                };
                if how == "both" {
                    assert!(ready(cx, still).await.unwrap().1);
                }
                fs.rename(still, b, Default::default()).await.unwrap();
                let inode = fs.metadata(b).await.unwrap().unwrap().inode;
                cx.update(|cx| {
                    KeptVersions::moved([(None, still.into(), b.into(), Some(inode))], cx)
                });
                cx.run_until_parked();
                assert!(ready(cx, b).await.unwrap().1);
                assert!(ready(cx, c).await.unwrap().1);
                assert_eq!(road.faults(b, &fs).await, Vec::<String>::new());
                assert!(open_at(&fs, NOTE).await.is_empty());
            }
            "newer" => {
                assert!(report(&restart, fs.as_ref(), &first, b).await.is_err());
                assert_eq!(fs.load_bytes(last).await.unwrap(), bytes);
            }
            "preview" => {
                // Preview c uses the original path, then moves that folder and its marks.
                let folder = store.folder_of(&first);
                assert_eq!(
                    PathBuf::from(fs.load(&folder.join(".note")).await.unwrap()),
                    a
                );
                let plain = Store::new(STORE.into());
                let dest = plain.home(fs.as_ref(), b).await.unwrap();
                fs.write(&folder.join("preview.md"), b"Earlier words.")
                    .await
                    .unwrap();
                fs.rename(&folder, &store.folder_of(&dest), Default::default())
                    .await
                    .unwrap();
                fs.write(&store.folder_of(&dest).join(".note"), NEW.as_bytes())
                    .await
                    .unwrap();
                for label in ["file", "asked", "own", "questions", "unread"] {
                    let old = store.seen_path(&first, label);
                    if fs.is_file(&old).await {
                        fs.rename(&old, &store.seen_path(&dest, label), Default::default())
                            .await
                            .unwrap();
                    }
                }
                assert_eq!(open_at(&fs, NEW).await, [one.asked]);
                assert!(
                    restart
                        .versions(fs.as_ref(), b)
                        .await
                        .unwrap()
                        .iter()
                        .any(|k| text_of(&fs, &k.path) == "Earlier words.")
                );
                assert_eq!(
                    restart.home(fs.as_ref(), a).await.unwrap().folder,
                    first.folder
                );
            }
            _ => assert_eq!(
                open_at(&fs, if how == "whole" { ASIDE } else { NEW }).await,
                [one.asked],
                "{how}"
            ),
        }
    }
}

#[gpui::test]
async fn a_full_store_leaves_the_batch_for_the_next_rename(cx: &mut TestAppContext) {
    use std::{cell::Cell, rc::Rc};
    let (a, b, c) = (Path::new(NOTE), Path::new(NEW), Path::new(ASIDE));
    let fs = disk(cx, OLD).await;
    let road = Thing::new("road", a, &fs, &cx.executor()).await;
    let warnings = Rc::new(Cell::new(0));
    let (keeper, _watch) = cx.update(|cx| {
        KeptVersions::init(STORE.into(), fs.clone(), cx);
        let keeper = KeptVersions::global(cx).unwrap();
        let count = warnings.clone();
        let watch = cx.subscribe(&keeper, move |_, event, _| {
            if matches!(event, KeptEvent::Unavailable) {
                count.set(count.get() + 1);
            }
        });
        (keeper, watch)
    });
    fs.rename(a, b, Default::default()).await.unwrap();
    let first = fs.metadata(b).await.unwrap().unwrap().inode;
    fs.set_full(true);
    cx.update(|cx| KeptVersions::moved([(None, a.into(), b.into(), Some(first))], cx));
    cx.run_until_parked();
    fs.set_full(false);
    assert_eq!(warnings.get(), 1);
    let (store, _, _) = keeper
        .update(cx, |v, cx| v.for_save(1, b.into(), false, cx))
        .await
        .unwrap();
    let typed = format!("{}More.", road.text);
    let saved = save(
        fs.as_ref(),
        &cx.executor(),
        &store,
        b,
        new_text(&typed, Some(&road.text)),
    )
    .await;
    saved.mtime.unwrap();
    assert_eq!(fs.load(b).await.unwrap(), typed);
    fs.rename(b, c, Default::default()).await.unwrap();
    let next = fs.metadata(c).await.unwrap().unwrap().inode;
    assert_ne!(first, next);
    fs.insert_file(a, OURS.as_bytes().to_vec()).await;
    cx.update(|cx| KeptVersions::moved([(None, b.into(), c.into(), Some(next))], cx));
    cx.run_until_parked();
    assert_eq!(warnings.get(), 1);
    assert_eq!(open_at(&fs, ASIDE).await, [road.asked]);
    assert_eq!(fs.load(c).await.unwrap(), typed);
    assert!(open_at(&fs, NOTE).await.is_empty());
}
