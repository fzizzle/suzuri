//! A note gets another name. For a moment its file could only have been put aside, and by the time
//! the name is certain a page can have been saved under it.

use super::*;

const NEW: &str = "/notes/other name.md";
/// Another version that the student has not decided about, under the old name.
const WAITING: &str = "Waiting for an answer.\n";
const TOLD_LATER: &str = "Nobody has read this yet.\n";

/// What happens between the renaming and the moment from which on it is certain.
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
            let turn = store.renamed(1, old, new, false).unwrap();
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
            store.write_down_renamings(fs.as_ref()).await.unwrap();
            store.settle(fs.as_ref(), turn).await.unwrap();
            store.take_over(fs.as_ref(), new).await.unwrap();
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
    let pages = (1..).zip(names);
    let turns = pages.filter_map(|(page, (old, new))| store.renamed(page, old, new, false));
    let turns = turns.collect::<Vec<_>>();
    store.write_down_renamings(fs).await.unwrap();
    for turn in turns {
        let note = store.settle(fs, turn).await.unwrap().unwrap();
        store.take_over(fs, &note).await.unwrap();
    }
}

/// Another note had the new name before, only the capitals change, or two notes swap their names.
/// Wherever the program ends, nothing is gone from the disk at that moment, and after the next
/// start each note has all that is its own, once. If that was before anything of it was written
/// down, all is as it was, under the old names.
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
            let is_known = fs.is_file(&Path::new(STORE).join(".names")).await;
            if ended_after.is_some() && !is_known {
                fault("nothing is written down".to_string());
            }
            let store = Store::new(STORE.into());
            clean(fs.as_ref(), &store, |_| false).await.unwrap();
            for found in mine.faults(if is_known { now_at } else { old }, &fs).await {
                fault(format!("the kiln: {found}"));
            }
            match (names, other) {
                (Names::Swapped, Some(other)) => {
                    for found in other.faults(if is_known { old } else { new }, &fs).await {
                        fault(format!("the road: {found}"));
                    }
                }
                (Names::UsedBefore, Some(other)) if is_known => {
                    let versions = store.versions(fs.as_ref(), now_at).await.unwrap();
                    let there = versions.iter().map(|kept| text_of(&fs, &kept.path));
                    for found in faults_in(&other.texts, None, there.collect()) {
                        fault(format!("the note before: {found}"));
                    }
                }
                _ => {}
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

/// The list is cut off, or of another version of the program. The folders still say whose they are,
/// also when another note has the old name by now. Nothing stops, and nobody is told of a version that
/// is not of the note.
#[gpui::test]
async fn a_list_that_cannot_be_read_is_put_aside(cx: &mut TestAppContext) {
    let (old, new, aside) = (Path::new(NOTE), Path::new(NEW), Path::new(ASIDE));
    let list = Path::new(STORE).join(".names");
    let mut faults = Vec::new();
    for damaged in [
        &b"{\"homes\":{\"/notes/no"[..],
        b"",
        b"\xff\xfe",
        b"{\"version\":2}",
    ] {
        let (fs, executor) = (disk(cx, "").await, cx.executor());
        let before = Thing::new("barn", new, &fs, &executor).await;
        fs.remove_file(new, Default::default()).await.unwrap();
        let mut mine = Thing::new("kiln", old, &fs, &executor).await;
        mine.texts.extend(before.texts);
        fs.rename(old, new, Default::default()).await.unwrap();
        rename_all(&[(old, new)], &fs, &Store::new(STORE.into())).await;
        let other = Thing::new("road", old, &fs, &executor).await;
        fs.insert_file(&list, damaged.to_vec()).await;

        let damage = String::from_utf8_lossy(damaged).into_owned();
        let mut fault = |fault: String| faults.push(format!("{damage:?}: {fault}"));
        let store = Store::new(STORE.into());
        let later = "Kept while the list is damaged.\n";
        let keep = store.keep(fs.as_ref(), new, later.as_bytes(), None, Why::GaveWay);
        match keep.await {
            Ok(kept) => store.mark_told(fs.as_ref(), &kept).await.unwrap(),
            Err(error) => {
                fault(format!("nothing is kept any more: {error:#}"));
                continue;
            }
        }
        mine.texts.push(later.to_string());
        clean(fs.as_ref(), &store, |_| false).await.unwrap();
        let files = fs.files().into_iter();
        let mut files = files.map(|path| (fs.read_file_sync(&path).unwrap(), path));
        if !files.any(|(bytes, path)| bytes == damaged && path != list) {
            fault("the damaged list is gone".into());
        }
        rename_all(&[(new, aside)], &fs, &store).await;
        for (thing, name) in [(&mine, aside), (&other, old)] {
            for found in thing.faults(name, &fs).await {
                fault(format!("{}: {found}", name.display()));
            }
            for kept in store.versions(fs.as_ref(), name).await.unwrap() {
                let text = text_of(&fs, &kept.path);
                if !thing.texts.contains(&text) {
                    fault(format!(
                        "{} has one of another note: {text:?}",
                        name.display()
                    ));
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
