//! Two computers with one note, and a remote between them that is played here. Whatever both do, and
//! in whatever order, they come to rest, and nothing that was written is gone from both.

use super::*;
use fs::FakeFs;
use futures::FutureExt as _;
use gpui::TestAppContext;
use rand::prelude::*;
use serde_json::json;
use std::{collections::BTreeSet, sync::Arc};

const NOTE: &str = "/notes/note.md";
const KEPT: &str = "/kept";
const START: &str =
    "# Kiln\n\nword1 a.\n\nword2 b.\n\nword3 c.\n\nword4 d.\n\nword5 e.\n\nword6 f.\n";
const HERE_FIRST: usize = 0;
const THERE_SECOND: usize = 1;

struct Computer {
    fs: Arc<FakeFs>,
    store: Store,
    /// One without leaves marks in the note, and waits until somebody takes them out.
    has_questions: bool,
    head: String,
    /// What it has last seen of the remote, and what of it is being joined.
    pulled: usize,
    joining: Option<usize>,
    has_to_push: bool,
    commits: usize,
    page: Option<String>,
}

struct World {
    executor: BackgroundExecutor,
    remote: Vec<String>,
    computers: Vec<Computer>,
    words: usize,
    /// Somebody who had them on the page has taken them out.
    taken_out: BTreeSet<String>,
}

fn words_in(text: &str) -> impl Iterator<Item = String> {
    text.split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| word.starts_with("word"))
        .map(str::to_string)
}

impl World {
    async fn new(cx: &TestAppContext, have_questions: [bool; 2]) -> Self {
        let mut computers = Vec::new();
        for has_questions in have_questions {
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree("/notes", json!({ "note.md": START })).await;
            let store = Store::new(KEPT.into());
            store
                .opened(fs.as_ref(), Path::new(NOTE), START, START)
                .await
                .unwrap();
            computers.push(Computer {
                fs,
                store,
                has_questions,
                head: START.to_string(),
                pulled: 0,
                joining: None,
                has_to_push: false,
                commits: 0,
                page: Some(START.to_string()),
            });
        }
        Self {
            executor: cx.executor(),
            remote: vec![START.to_string()],
            computers,
            words: 6,
            taken_out: BTreeSet::new(),
        }
    }

    fn file(&self, computer: usize) -> String {
        let bytes = self.computers[computer].fs.read_file_sync(NOTE).unwrap();
        String::from_utf8(bytes).unwrap()
    }

    async fn questions(&self, computer: usize) -> suzuri_kept::Questions {
        let Computer { fs, store, .. } = &self.computers[computer];
        store.questions(fs.as_ref(), Path::new(NOTE)).await.unwrap()
    }

    /// The paragraph here, and the other one.
    async fn open(&self, computer: usize) -> Vec<(String, String)> {
        let questions = self.questions(computer).await;
        let text = &questions.text;
        let open = questions.open.iter();
        open.map(|question| (text[question.place.clone()].into(), question.theirs.clone()))
            .collect()
    }

    /// The page is given what the file has now.
    async fn read(&mut self, computer: usize) {
        let new = self.file(computer);
        let computer = &mut self.computers[computer];
        let (fs, store, note) = (computer.fs.as_ref(), &computer.store, Path::new(NOTE));
        match computer.page.replace(new.clone()) {
            Some(page) if page != new => {
                let why = suzuri_kept::Why::GaveWay;
                store.keep_before(fs, note, &page, &new, why).await.unwrap();
                store.ask_about(fs, note, None, &new).await.unwrap();
                store.questions_in(fs, note, &new).await.unwrap();
                store.take_in(fs, note, &new).await.unwrap();
            }
            Some(_) => {}
            None => {
                store.opened(fs, note, &new, &new).await.unwrap();
            }
        }
    }

    /// If the page is open.
    async fn follow(&mut self, computer: usize) {
        if self.computers[computer].page.is_some() {
            self.read(computer).await;
        }
    }

    fn restart(&mut self, computer: usize) {
        let computer = &mut self.computers[computer];
        computer.store = Store::new(KEPT.into());
        computer.page = None;
    }

    async fn write(&mut self, computer: usize, text: String) {
        self.read(computer).await;
        let before = self.file(computer);
        let new = NewText {
            page: 1,
            text: text.clone(),
            format: Format::default(),
            expected: Expected::Text(before),
        };
        let Computer { fs, store, .. } = &self.computers[computer];
        suzuri_kept::save(fs.as_ref(), &self.executor, store, Path::new(NOTE), new)
            .await
            .mtime
            .unwrap();
        self.computers[computer].page = Some(text);
    }

    /// Puts something new in the place of `old`, which is taken out by that.
    async fn change(&mut self, computer: usize, old: &str, new: &str) {
        let text = self.file(computer);
        assert!(text.contains(old), "{old} is not in {text}");
        self.write(computer, text.replace(old, new)).await;
        self.taken_out.extend(words_in(old));
    }

    async fn keep_own(&self, computer: usize) {
        let question = self.questions(computer).await.open[0].clone();
        let Computer { fs, store, .. } = &self.computers[computer];
        store
            .answer(fs.as_ref(), Path::new(NOTE), &question)
            .await
            .unwrap();
    }

    async fn take_other(&mut self, computer: usize) {
        self.read(computer).await;
        let questions = self.questions(computer).await;
        let Some(question) = questions.open.first() else {
            return;
        };
        let mut text = self.file(computer);
        let place = join::follow(&questions.text, &text, &question.place).unwrap();
        let Computer { fs, store, .. } = &self.computers[computer];
        let ours = [text[place.clone()].to_string()];
        store
            .keep_other_version(fs.as_ref(), Path::new(NOTE), text.as_bytes(), Some(&ours))
            .await
            .unwrap();
        text.replace_range(place, &question.theirs);
        self.write(computer, text).await;
    }

    /// The student has both before them and takes one.
    async fn take_out_marks(&mut self, computer: usize, is_first: bool) {
        let file = self.file(computer);
        if !join::has_marks(&file) {
            return;
        }
        let (mut first, mut second) = (String::new(), String::new());
        let mut is_in = (true, true);
        for line in file.split_inclusive('\n') {
            match line.trim_end() {
                HERE => is_in = (true, false),
                MIDDLE => is_in = (false, true),
                THERE => is_in = (true, true),
                _ => {
                    if is_in.0 {
                        first.push_str(line);
                    }
                    if is_in.1 {
                        second.push_str(line);
                    }
                }
            }
        }
        let (text, other) = match is_first {
            true => (first, second),
            false => (second, first),
        };
        let stay: BTreeSet<String> = words_in(&text).collect();
        self.taken_out
            .extend(words_in(&other).filter(|word| !stay.contains(word)));
        self.write(computer, text).await;
    }

    /// One turn of the sync, as `run_cycle` goes. Resolves to whether it did anything.
    async fn sync(&mut self, computer: usize) -> bool {
        let file = self.file(computer);
        if join::has_marks(&file) {
            return false;
        }
        let index = computer;
        let computer = &mut self.computers[computer];
        let joined = computer.joining.take();
        if file != computer.head || joined.is_some() {
            computer.head = file;
            computer.commits += 1;
            computer.has_to_push = true;
            computer.pulled = joined.unwrap_or(computer.pulled);
        }
        let last = self.remote.len() - 1;
        if computer.pulled == last {
            if !computer.has_to_push {
                return false;
            }
            assert!(!join::has_marks(&computer.head), "marks are never pushed");
            self.remote.push(computer.head.clone());
            computer.pulled = last + 1;
            computer.has_to_push = false;
            return true;
        }
        let base = self.remote[computer.pulled].clone();
        let theirs = self.remote[last].clone();
        if !computer.has_to_push || computer.head == base || theirs == base {
            // Git needs nobody for that.
            if theirs != base {
                computer.head = theirs;
            }
            computer.commits += usize::from(computer.has_to_push);
            computer.pulled = last;
            let text = computer.head.clone();
            computer.fs.insert_file(NOTE, text.into_bytes()).await;
            self.follow(index).await;
            return true;
        }
        if theirs == computer.head {
            computer.commits += 1;
            computer.pulled = last;
            return true;
        }
        let ours = computer.head.clone();
        let both = format!("{HERE}\n{ours}\n{BEFORE}\n{base}\n{MIDDLE}\n{theirs}\n{THERE}\n");
        let joined = Versions::in_file(&both).unwrap().joined();
        computer.fs.insert_file(NOTE, both.into_bytes()).await;
        computer.joining = Some(last);
        let has_questions = computer.has_questions;
        self.follow(index).await;
        self.settle(index).await;
        self.follow(index).await;
        let is_apart = joined == Joined::NotAtAll || !has_questions && joined.is_apart();
        assert_eq!(join::has_marks(&self.file(index)), is_apart);
        true
    }

    /// Resolves to whether something is asked now.
    async fn settle(&self, computer: usize) -> bool {
        let Computer {
            fs,
            store,
            has_questions,
            ..
        } = &self.computers[computer];
        let (fs, note) = (fs.as_ref(), Path::new(NOTE));
        if *has_questions {
            let mut kept = Vec::new();
            let settled = settle(fs, &self.executor, store, note, None, &mut kept).await;
            return settled.unwrap();
        }
        // An older version of the app, which had no questions.
        let file = fs.load(note).await.unwrap();
        if let Some(versions) = Versions::in_file(&file) {
            let text = match versions.joined() {
                Joined::Clean(text) => text,
                Joined::Apart(_) | Joined::NotAtAll => {
                    join::with_marks(versions.ours, versions.theirs)
                }
            };
            fs.write(note, text.as_bytes()).await.unwrap();
        }
        false
    }

    async fn come_to_rest(&mut self) {
        for turn in 0.. {
            assert!(turn < 20, "it goes on and on");
            let mut is_done = true;
            for computer in 0..2 {
                self.take_out_marks(computer, true).await;
                is_done &= !self.sync(computer).await;
            }
            if is_done {
                break;
            }
        }
        let last = self.remote.last().unwrap();
        for computer in 0..2 {
            assert_eq!(self.file(computer), *last);
            assert!(!join::has_marks(last));
        }
    }

    /// In the notes, or where a computer keeps what is not in them any more.
    async fn found(&self, computer: usize) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        for path in self.computers[computer].fs.files() {
            let is_kept = path.starts_with(KEPT) && !path.starts_with(format!("{KEPT}/.seen"));
            if is_kept || path == Path::new(NOTE) {
                let bytes = self.computers[computer].fs.read_file_sync(&path).unwrap();
                found.extend(words_in(&String::from_utf8(bytes).unwrap()));
            }
        }
        for (_, theirs) in self.open(computer).await {
            assert!(words_in(&theirs).all(|word| found.contains(&word)));
        }
        found
    }

    async fn assert_nothing_is_lost(&self, what: &str) {
        let mut found = self.found(HERE_FIRST).await;
        found.extend(self.found(THERE_SECOND).await);
        for word in 1..=self.words {
            let word = format!("word{word}");
            assert!(
                found.contains(&word) || self.taken_out.contains(&word),
                "{word} is gone {what}"
            );
        }
    }

    fn new_word(&mut self) -> String {
        self.words += 1;
        format!("word{}", self.words)
    }
}

impl Joined {
    fn is_apart(&self) -> bool {
        matches!(self, Self::Apart(_))
    }
}

/// One has pushed, and the other has to join.
async fn both_changed(cx: &TestAppContext, have_questions: [bool; 2]) -> World {
    let mut world = World::new(cx, have_questions).await;
    let (first, second) = (world.new_word(), world.new_word());
    let first = format!("{first} here.");
    let second = format!("{second} there.");
    world.change(HERE_FIRST, "word2 b.", &first).await;
    world.change(THERE_SECOND, "word2 b.", &second).await;
    while world.sync(HERE_FIRST).await {}
    world.sync(THERE_SECOND).await;
    world
}

fn pair(here: &str, there: &str) -> Vec<(String, String)> {
    vec![(here.to_string(), there.to_string())]
}

#[gpui::test]
async fn a_paragraph_changed_on_both_is_asked_about_and_synced(cx: &mut TestAppContext) {
    let mut world = both_changed(cx, [true, true]).await;
    assert!(world.file(1).contains("word8 there."));
    world.come_to_rest().await;
    assert!(world.file(0).contains("word8 there."), "it goes on");
    assert_eq!(world.open(1).await, pair("word8 there.", "word7 here."));
    assert_eq!(world.open(0).await, []);
    world.assert_nothing_is_lost("while it is open").await;
    let commits: Vec<usize> = world.computers.iter().map(|one| one.commits).collect();
    assert_eq!(commits, [1, 2]);
}

/// Each has a question about the version of the other.
async fn both_ask(cx: &TestAppContext) -> World {
    let mut world = both_changed(cx, [true, true]).await;
    let new = format!("{} here, later.", world.new_word());
    world.change(0, "word7 here.", &new).await;
    while world.sync(1).await {}
    // What the second had is in the remote now, and the first has written on.
    world.sync(0).await;
    assert_eq!(world.open(0).await, pair(&new, "word8 there."));
    assert_eq!(world.open(1).await, pair("word8 there.", "word7 here."));
    world
}

#[gpui::test]
async fn both_ask_at_the_same_time(cx: &mut TestAppContext) {
    let mut world = both_ask(cx).await;
    world.come_to_rest().await;
    // The later one has gone to the other computer, which has nothing to ask any more.
    assert!(world.file(1).contains("word9 here, later."));
    assert_eq!(world.open(1).await, []);
    assert_eq!(
        world.open(0).await,
        pair("word9 here, later.", "word8 there.")
    );
    world.assert_nothing_is_lost("when both have asked").await;
}

#[gpui::test]
async fn both_keep_their_own(cx: &mut TestAppContext) {
    let mut world = both_ask(cx).await;
    world.keep_own(0).await;
    world.keep_own(1).await;
    world.come_to_rest().await;
    assert_eq!(world.open(0).await, []);
    assert_eq!(world.open(1).await, []);
    for word in ["word8", "word9"] {
        assert!(world.found(0).await.contains(word) || world.found(1).await.contains(word));
    }
    world.assert_nothing_is_lost("when both keep theirs").await;
}

#[gpui::test]
async fn both_take_the_other(cx: &mut TestAppContext) {
    let mut world = both_ask(cx).await;
    world.take_other(0).await;
    world.take_other(1).await;
    world.come_to_rest().await;
    world
        .assert_nothing_is_lost("when both take the other")
        .await;
    for word in ["word8", "word9"] {
        assert!(world.found(0).await.contains(word) || world.found(1).await.contains(word));
    }
}

#[gpui::test]
async fn the_answer_of_the_other_computer_ends_the_question(cx: &mut TestAppContext) {
    for is_open in [true, false] {
        let mut world = both_changed(cx, [true, true]).await;
        world.come_to_rest().await;
        if !is_open {
            world.restart(1);
        }
        world.change(0, "word8 there.", "word7 here.").await;
        world.taken_out.clear();
        world.taken_out.insert("word2".to_string());
        world.come_to_rest().await;
        world.read(1).await;
        assert_eq!(world.open(1).await, []);
        assert!(world.file(1).contains("word7 here."));
        // Both are still to be had where the question was.
        assert!(world.found(1).await.contains("word7"));
        world.assert_nothing_is_lost("after the answer").await;
    }
}

#[gpui::test]
async fn one_computer_has_a_suzuri_without_questions(cx: &mut TestAppContext) {
    // The one that has to join is the newer.
    let mut world = both_changed(cx, [false, true]).await;
    assert_eq!(world.open(1).await.len(), 1);
    world.come_to_rest().await;
    assert!(world.file(0).contains("word8 there."));
    world.assert_nothing_is_lost("with an older one").await;

    // Or the older. It has marks of its own, which nobody else ever sees.
    let mut world = both_changed(cx, [true, false]).await;
    assert!(join::has_marks(&world.file(1)));
    assert!(!world.sync(1).await);
    world.take_out_marks(1, false).await;
    world.come_to_rest().await;
    assert!(world.file(0).contains("word7 here."));
    world.assert_nothing_is_lost("with an older one").await;
}

#[gpui::test]
async fn a_closed_note_is_asked_about_when_it_is_opened(cx: &mut TestAppContext) {
    let mut world = World::new(cx, [true, true]).await;
    world.words = 8;
    world.change(0, "word2 b.", "word7 here.").await;
    world.change(1, "word2 b.", "word8 there.").await;
    while world.sync(0).await {}
    world.restart(1);
    world.come_to_rest().await;
    world.restart(1);
    world.read(1).await;
    assert_eq!(world.open(1).await, pair("word8 there.", "word7 here."));
}

/// The two versions are in the file until the question is written down.
#[gpui::test]
async fn the_program_may_stop_while_a_note_is_taken_apart(cx: &mut TestAppContext) {
    let mut is_over = false;
    let mut steps = 0;
    while !is_over {
        steps += 1;
        assert!(steps < 500);
        let mut world = World::new(cx, [true, true]).await;
        let ours = START.replace("word2 b.", "word7 here.");
        let theirs = START.replace("word2 b.", "word8 there.");
        let both = format!("{HERE}\n{ours}\n{BEFORE}\n{START}\n{MIDDLE}\n{theirs}\n{THERE}\n");
        let fs = world.computers[0].fs.clone();
        fs.insert_file(NOTE, both.into_bytes()).await;
        {
            let mut settle = world.settle(0).boxed_local();
            for _ in 0..steps {
                is_over = futures::poll!(settle.as_mut()).is_ready();
                if is_over {
                    break;
                }
            }
        }
        world.restart(0);
        if world.file(0) != ours {
            assert!(world.settle(0).await, "after {steps} steps");
        }
        assert_eq!(world.file(0), ours);
        world.read(0).await;
        let open = world.open(0).await;
        assert_eq!(open, pair("word7 here.", "word8 there."));
        assert!(world.found(0).await.contains("word8"));
    }
}

#[gpui::test(iterations = 60)]
async fn whatever_both_do_they_come_to_rest(cx: &mut TestAppContext, mut random: StdRng) {
    let have_questions = *[[true, true], [true, true], [true, false], [false, true]]
        .choose(&mut random)
        .unwrap();
    let mut world = World::new(cx, have_questions).await;
    let mut done = Vec::new();
    for _ in 0..40 {
        let computer = random.random_range(0..2);
        let what = random.random_range(0..10);
        done.push((computer, what));
        let has_marks = join::has_marks(&world.file(computer));
        match what {
            // Often the same few paragraphs, so that both have something to say about them.
            0..=2 if !has_marks => {
                let file = world.file(computer);
                let paragraphs: Vec<&str> = file.trim_end().split("\n\n").skip(1).collect();
                let Some(old) = paragraphs[..paragraphs.len().min(3)].choose(&mut random) else {
                    continue;
                };
                let word = world.new_word();
                let new = match random.random_range(0..6) {
                    0 => format!("{old}\n\n{word} below."),
                    _ => format!("{word} new."),
                };
                if new.contains(old) {
                    let new = file.replace(old, &new);
                    world.write(computer, new).await;
                } else {
                    world.change(computer, old, &new).await;
                }
            }
            3 if !world.open(computer).await.is_empty() && !has_marks => {
                world.keep_own(computer).await;
            }
            4 if !has_marks => world.take_other(computer).await,
            5 if random.random_bool(0.3) => world.restart(computer),
            6 => world.read(computer).await,
            7 => world.take_out_marks(computer, random.random()).await,
            _ => {
                world.sync(computer).await;
            }
        }
        world.assert_nothing_is_lost(&format!("{done:?}")).await;
    }
    world.come_to_rest().await;
    world
        .assert_nothing_is_lost(&format!("at rest {done:?}"))
        .await;
    let commits: usize = world.computers.iter().map(|one| one.commits).sum();
    for _ in 0..3 {
        world.sync(0).await;
        world.sync(1).await;
    }
    let after: usize = world.computers.iter().map(|one| one.commits).sum();
    assert_eq!(commits, after, "a commit without end");
}
