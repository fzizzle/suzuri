//! What is asked about a line stays with its note and with that line, and typed words are not lost.

use std::path::{Path, PathBuf};

use db::{AppDatabase, sqlez::thread_safe_connection::ThreadSafeConnection};
use project::Fs as _;

use super::fields::save_after_delay;
use super::*;

const NOTE: &str = "First.\n\nAfter it.\n\nEnd.\n";
const OTHER: &str = "North.\n\nSouth.\n\nWest.\n";
const FIRST: usize = 2;
/// In the other note this is the line "South.".
const AFTER: usize = 10;
const HALF: &str = "Why is";
const BOX: &str = "mdlp-question-box";
const LOST: &str = "mdlp-question-lost";

pub(super) fn questions<F>(desk: &mut Desk<F>) -> ThreadSafeConnection {
    desk.cx.update(|_, cx| AppDatabase::global(cx).clone())
}

async fn change(database: &ThreadSafeConnection, sql: impl Into<String>) {
    let sql = sql.into();
    let change = database.write(move |connection| connection.exec(&sql)?());
    change.await.unwrap();
}

fn read(database: &ThreadSafeConnection, column: &str) -> Vec<String> {
    let sql = format!("SELECT {column} FROM suzuri_asked_lines");
    database.select(&sql).unwrap()().unwrap()
}

/// What was asked since the questions were due.
fn asked(database: &ThreadSafeConnection) -> Vec<String> {
    let mut asked = read(database, "CASE WHEN due_at > 0 THEN question ELSE '' END");
    asked.retain(|question| !question.is_empty());
    asked
}

/// The record of the names, and what stood in it before nobody could read it.
async fn names_cannot_be_read(fs: &FakeFs) -> (PathBuf, Option<Vec<u8>>) {
    let store = fs.paths(true).into_iter();
    let store = store.filter(|path| path.to_string_lossy().contains(".kept-"));
    let names = store.min().unwrap().join(".names0");
    let before = fs.load_bytes(&names).await.ok();
    fs.insert_file(&names, b"2 of a newer version".to_vec())
        .await;
    (names, before)
}

async fn names_can_be_read(fs: &FakeFs, (names, before): (PathBuf, Option<Vec<u8>>)) {
    match before {
        Some(before) => fs.insert_file(&names, before).await,
        None => fs.remove_file(&names, Default::default()).await.unwrap(),
    }
}

impl Desk {
    /// What stands in the box for this line when it opens.
    #[track_caller]
    pub(super) fn ask_at(&mut self, at: usize) -> String {
        self.comes_to_the_front();
        self.select(&[at..at]);
        self.one_key("shift-f7");
        self.settle(350);
        self.in_the_box().expect("the box")
    }

    pub(super) fn comes_to_the_front(&mut self) {
        self.cx.update(|window, _| window.activate_window());
        self.cx.run_until_parked();
    }

    fn in_the_box(&mut self) -> Option<String> {
        self.see().field.map(|(words, _)| words)
    }

    pub(super) fn types(&mut self, words: &str) {
        self.comes_to_the_front();
        self.cx.simulate_input(words);
        self.settle(500);
    }

    pub(super) fn presses(&mut self, key: &'static str) {
        self.comes_to_the_front();
        self.one_key(key);
        self.settle(500);
    }

    /// Before anything has ended that the key before began, as with a slow disk.
    fn presses_at_once(&mut self, keys: &[&'static str]) {
        for key in keys {
            self.cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx);
            });
        }
    }

    fn leaves_the_box_at_once(&mut self) {
        self.workspace
            .update_in(&mut self.cx, |workspace, window, cx| {
                assert!(workspace.hide_modal(window, cx))
            });
    }

    fn clicks_into_the_box(&mut self) {
        self.comes_to_the_front();
        self.press_field(BOX);
    }

    fn clicks_beside_the_box(&mut self) {
        self.comes_to_the_front();
        self.cx
            .simulate_click(Default::default(), Default::default());
        self.settle(300);
    }

    fn shows(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    /// If another note has the new name already, that one gets the old name.
    async fn renames(&mut self, from: &Path, to: &Path) {
        let between = from.with_file_name("between.md");
        let moves = if self.fs.is_file(to).await {
            vec![(from, &*between), (to, from), (&between, to)]
        } else {
            vec![(from, to)]
        };
        for (from, to) in moves {
            let renamed = self.fs.rename(from, to, Default::default()).await;
            renamed.unwrap();
            self.settle(6000);
        }
    }

    pub(super) fn closes(mut self) {
        self.cx.update(|window, _| window.remove_window());
        self.cx.run_until_parked();
    }
}

/// Makes the question due. `asked_at` is the file of the page where an older version was asked it.
pub(super) async fn now_due(database: &ThreadSafeConnection, asked_at: Option<&Path>) {
    let asked_at = asked_at.map_or(String::new(), |path| {
        format!(", home = NULL, abs_path = '{}'", path.display())
    });
    let sql = format!("UPDATE suzuri_asked_lines SET due_at = 0{asked_at} WHERE question != ''");
    change(database, sql).await;
}

/// Neither a new name nor another note under the old one changes whose question it is.
#[gpui::test]
async fn a_question_goes_with_its_note(cx: &mut TestAppContext) {
    save_after_delay(cx);
    for (way, new, older_at) in [
        ("renamed", "renamed.md", None),
        ("closed, then renamed", "renamed.md", None),
        ("moved to another folder", "deeper/note.md", None),
        ("the names swapped", "other.md", None),
        ("asked by an older version", "renamed.md", Some("note.md")),
        ("so, after the rename", "renamed.md", Some("renamed.md")),
    ] {
        let mut desk = open_note(NOTE, cx, Desk::settle).await;
        let fs = desk.fs.clone();
        let file = |name: &str| Path::new(path!("/notes")).join(name);
        let [from, to, again] = ["note.md", new, "deeper/again.md"].map(file);
        fs.create_dir(&file("deeper")).await.unwrap();
        fs.insert_file(file("other.md"), NOTE.into()).await;
        desk.settle(500);
        desk.ask_at(FIRST);
        desk.types("Why first?");
        desk.presses("enter");
        desk.ask_at(AFTER);
        desk.types(HALF);
        desk.clicks_beside_the_box();
        if way == "closed, then renamed" {
            desk.presses("ctrl-w");
        }
        desk.renames(&from, &to).await;
        now_due(&questions(&mut desk), older_at.map(file).as_deref()).await;
        desk.closes();
        if new != "other.md" {
            fs.insert_file(&from, NOTE.into()).await;
        }

        for (name, is_asked, half) in [
            ("note.md", false, ""),
            (new, true, HALF),
            ("deeper/again.md", true, HALF),
        ] {
            let mut desk = Desk::reopen(fs.clone(), path!("/notes"), name, cx).await;
            desk.settle(500);
            let found = (desk.shows("mdlp-question-strip"), desk.ask_at(AFTER));
            assert_eq!(found, (is_asked, half.into()), "{name}, {way}");
            assert!(!desk.shows(LOST), "{name}, {way}");
            if name == new {
                now_due(&questions(&mut desk), None).await;
                desk.renames(&to, &again).await;
            }
            desk.closes();
        }
    }
}

/// An older version wrote down only under which name it was asked. Another note can have had that
/// name before. The line says which of them it is about, and none is asked about a line that it
/// does not have. One with a similar line is asked too, but only keeps the question if it is put off
/// there again.
#[gpui::test]
async fn an_old_question_goes_to_the_note_with_its_line(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let similar = "First.\n\nSouth. Perhaps.\n\nEnd.\n";
    for (new, text, is_put_off) in [
        ("renamed.md", NOTE, false),
        ("other.md", NOTE, false),
        ("renamed.md", similar, false),
        ("other.md", similar, false),
        ("renamed.md", similar, true),
    ] {
        let mut desk = open_note(text, cx, Desk::settle).await;
        let (fs, database) = (desk.fs.clone(), questions(&mut desk));
        let [first, new_path] = ["note.md", new].map(|name| Path::new(path!("/notes")).join(name));
        if new == "other.md" {
            fs.insert_file(&new_path, OTHER.into()).await;
            desk.settle(500);
        }
        desk.renames(&first, &new_path).await;
        if new != "other.md" {
            fs.insert_file(&first, OTHER.into()).await;
            desk.settle(6000);
        }
        desk.closes();
        let mut desk = Desk::reopen(fs.clone(), path!("/notes"), "note.md", cx).await;
        desk.settle(500);
        desk.ask_at(AFTER);
        desk.types("Why south?");
        desk.presses("enter");
        desk.closes();
        now_due(&database, Some(&first)).await;

        let mut desk = Desk::reopen(fs.clone(), path!("/notes"), new, cx).await;
        desk.settle(500);
        let is_asked = desk.shows("mdlp-question-strip");
        assert_eq!(is_asked, text == similar, "{text:?} is {new}");
        if is_put_off {
            assert_eq!(desk.ask_at(AFTER), "Why south?");
            desk.presses("enter");
        }
        desk.closes();
        now_due(&database, None).await;
        let mut desk = Desk::reopen(fs.clone(), path!("/notes"), "note.md", cx).await;
        desk.settle(500);
        let is_asked = desk.shows("mdlp-question-strip");
        assert_eq!(is_asked, !is_put_off, "{text:?} is {new}");
        desk.closes();
        now_due(&database, Some(&first)).await;
        fs.insert_file(&first, "North.\n\nWest.\n".into()).await;
        let mut desk = Desk::reopen(fs.clone(), path!("/notes"), "note.md", cx).await;
        desk.settle(500);
        assert_eq!(asked(&database), [""; 0], "the line is gone");
        desk.closes();
    }
}

/// An older version did not follow the line when it was edited. A note is asked all the same while
/// it has the name, unless another one began under that.
#[gpui::test]
async fn an_old_question_is_asked_after_its_line_was_edited(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut wrong = Vec::new();
    let line = "The pump gives 3 bar at the inlet.";
    let (corrected, rewritten) = ("The pump gives 3 bars at the inlet.", "Look at the figure.");
    for (new, asked_at, now, is_asked) in [
        ("note.md", "note.md", corrected, true),
        ("note.md", "note.md", rewritten, true),
        ("note.md", "note.md", "", true),
        ("renamed.md", "note.md", corrected, true),
        ("renamed.md", "note.md", rewritten, false),
        ("renamed.md", "note.md", "", false),
        ("renamed.md", "renamed.md", corrected, true),
        ("renamed.md", "renamed.md", rewritten, true),
        ("renamed.md", "renamed.md", "", true),
        ("other.md", "note.md", corrected, true),
        ("other.md", "note.md", rewritten, false),
        ("other.md", "other.md", corrected, true),
        ("other.md", "other.md", rewritten, false),
    ] {
        let mut desk = open_note(&NOTE.replace("After it.", line), cx, Desk::settle).await;
        let (fs, database) = (desk.fs.clone(), questions(&mut desk));
        let file = |name: &str| Path::new(path!("/notes")).join(name);
        let [first, new_path] = ["note.md", new].map(file);
        desk.ask_at(AFTER);
        desk.types("Why there?");
        desk.presses("enter");
        write(&desk.editor, line, now, &mut desk.cx);
        desk.settle(6000);
        if new == "other.md" {
            fs.insert_file(&new_path, OTHER.into()).await;
            let mut other = Desk::reopen(fs.clone(), path!("/notes"), new, cx).await;
            other.settle(500);
            other.closes();
        }
        if new != "note.md" {
            desk.renames(&first, &new_path).await;
        }
        desk.closes();
        if new == "renamed.md" {
            fs.insert_file(&first, OTHER.into()).await;
        }
        now_due(&database, Some(&file(asked_at))).await;
        for name in ["note.md", new] {
            let mut desk = Desk::reopen(fs.clone(), path!("/notes"), name, cx).await;
            desk.settle(500);
            let found = !asked(&database).is_empty();
            if found != (is_asked && name == new) {
                wrong.push((name, new, asked_at, now));
            }
            desk.closes();
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Also to one that an older version was asked through the link, as long as the line is there.
#[gpui::test]
async fn a_link_leads_to_the_questions_of_its_note(cx: &mut TestAppContext) {
    save_after_delay(cx);
    for (leads_to, is_older) in [("note.md", false), ("note.md", true), ("other.md", true)] {
        let mut desk = open_note(NOTE, cx, Desk::settle).await;
        desk.ask_at(FIRST);
        desk.types("Why first?");
        desk.presses("enter");
        desk.ask_at(AFTER);
        desk.types(HALF);
        let fs = desk.fs.clone();
        let link = Path::new(path!("/notes/link.md"));
        now_due(&questions(&mut desk), is_older.then_some(link)).await;
        desk.closes();
        fs.insert_file(path!("/notes/other.md"), OTHER.into()).await;
        let target = Path::new(path!("/notes")).join(leads_to);
        fs.insert_symlink(link, target).await;
        let mut desk = Desk::reopen(fs, path!("/notes"), "link.md", cx).await;
        desk.settle(500);
        let found = (desk.shows("mdlp-question-strip"), desk.ask_at(AFTER));
        let is_its_note = leads_to == "note.md";
        let half = if is_its_note { HALF } else { "" };
        assert_eq!(found, (is_its_note, half.into()), "{leads_to}, {is_older}");
        desk.closes();
    }
}

/// Words about a line that is gone never look as if they were about another one. They are offered
/// there, and stay until they are saved or cleared.
#[gpui::test]
async fn words_about_a_line_that_is_gone_are_offered(cx: &mut TestAppContext) {
    save_after_delay(cx);
    for (text, line) in [(OTHER, "South."), ("First.\n\nEnd.\n", "End.")] {
        let mut desk = open_note(NOTE, cx, Desk::settle).await;
        desk.ask_at(AFTER);
        desk.types(HALF);
        desk.clicks_beside_the_box();
        desk.comes_in(text).await;
        desk.settle(3000);
        for _ in 0..2 {
            assert_eq!(desk.ask_at(AFTER), "", "{line}");
            assert!(desk.shows(LOST), "{line}");
            desk.presses("up");
            assert_eq!(desk.in_the_box().as_deref(), Some(HALF), "{line}");
            desk.presses("escape");
        }
        desk.ask_at(AFTER);
        desk.presses("up");
        desk.types(" it so?");
        desk.presses("escape");
        assert_eq!(desk.ask_at(AFTER), HALF, "{line}");
        desk.types(" it?");
        desk.presses("enter");
        let rows = read(
            &questions(&mut desk),
            "line || ' ' || question || coalesce(unsaved, '')",
        );
        assert_eq!(rows, [format!("{line} Why is it?")]);
        desk.closes();
    }
}

/// Enter closes the box only when the question is safe.
#[gpui::test]
async fn a_question_that_is_not_saved_stays_in_the_box(cx: &mut TestAppContext) {
    save_after_delay(cx);
    for is_line_gone in [true, false] {
        let mut desk = open_note(NOTE, cx, Desk::settle).await;
        let database = questions(&mut desk);
        desk.ask_at(AFTER);
        desk.types(HALF);
        if is_line_gone {
            write(&desk.editor, "After it.", "", &mut desk.cx);
        } else {
            let refuse = "CREATE TRIGGER refuse BEFORE INSERT ON suzuri_asked_lines
                BEGIN SELECT RAISE(ABORT, 'The disk is full.'); END";
            change(&database, refuse).await;
        }
        desk.presses("enter");
        assert_eq!(desk.in_the_box().as_deref(), Some(HALF));
        assert_eq!(read(&database, "question"), [""]);
        let told = desk
            .workspace
            .read_with(&desk.cx, |workspace, _| workspace.notification_ids().len());
        assert_eq!(told, 1, "the line is gone: {is_line_gone}");
        if !is_line_gone {
            change(&database, "DROP TRIGGER refuse").await;
        }
        desk.clicks_beside_the_box();
        let found = (desk.ask_at(AFTER), desk.shows(LOST));
        let expected = if is_line_gone { "" } else { HALF };
        assert_eq!(found, (expected.into(), is_line_gone));
        desk.closes();
    }
}

#[gpui::test]
async fn escape_gives_up_only_the_words_of_its_own_window(cx: &mut TestAppContext) {
    save_after_delay(cx);
    for there in ["Why here?", ""] {
        let mut desk = open_note(NOTE, cx, Desk::settle).await;
        let mut other = Desk::reopen(desk.fs.clone(), path!("/notes"), "note.md", cx).await;
        other.settle(300);
        assert_eq!(desk.ask_at(AFTER), "");
        assert_eq!(other.ask_at(AFTER), "");
        desk.clicks_into_the_box();
        desk.types("Why?");
        if !there.is_empty() {
            other.clicks_into_the_box();
            other.types(there);
        }
        desk.clicks_into_the_box();
        desk.presses("escape");
        other.clicks_beside_the_box();
        assert_eq!(desk.ask_at(AFTER), there);
        desk.closes();
        other.closes();
    }
}

/// With a slow disk a box can be left before it shows the words that were there already.
#[gpui::test]
async fn a_box_that_is_left_at_once_loses_no_words_from_before(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut wrong = Vec::new();
    for (before, last_key, after) in [
        ("", Some("escape"), "".to_string()),
        (HALF, Some("escape"), HALF.to_string()),
        (HALF, None, format!("{HALF}so")),
    ] {
        let mut desk = open_note(NOTE, cx, Desk::settle).await;
        desk.ask_at(AFTER);
        desk.types(before);
        desk.clicks_beside_the_box();
        desk.comes_to_the_front();
        desk.select(&[AFTER..AFTER]);
        desk.presses_at_once(&["shift-f7", "s", "o"]);
        match last_key {
            Some(key) => desk.presses_at_once(&[key]),
            None => desk.leaves_the_box_at_once(),
        }
        desk.settle(500);
        assert_eq!(desk.in_the_box(), None);
        let found = desk.ask_at(AFTER);
        if found != after {
            wrong.push((before, last_key, found));
        }
        desk.closes();
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[gpui::test]
async fn quitting_waits_for_the_words_of_a_box_that_has_just_closed(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut desk = open_note(NOTE, cx, Desk::settle).await;
    let database = questions(&mut desk);
    desk.ask_at(AFTER);
    desk.presses_at_once(&["s", "o"]);
    desk.leaves_the_box_at_once();
    cx.quit();
    assert_eq!(read(&database, "unsaved"), ["so"]);
}

/// Without a pause no more than two seconds of typing are lost when the power fails.
#[gpui::test]
async fn half_a_question_is_soon_safe(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut desk = open_note(NOTE, cx, Desk::settle).await;
    let database = questions(&mut desk);
    desk.ask_at(AFTER);
    for typed in 1..=60 {
        desk.cx.simulate_input("a");
        wait(Duration::from_millis(100), &desk.cx);
        let safe = read(&database, "unsaved").first().map_or(0, String::len);
        assert!(typed - safe <= 20, "{safe} of {typed} letters");
    }
    wait(Duration::from_millis(400), &desk.cx);
    assert_eq!(read(&database, "unsaved"), ["a".repeat(60)]);
}

/// Nobody can tell then whose the earlier questions are. They wait, and a new one is still kept.
#[gpui::test]
async fn one_can_ask_while_the_names_of_the_notes_cannot_be_read(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut desk = open_note(NOTE, cx, Desk::settle).await;
    let database = questions(&mut desk);
    desk.ask_at(FIRST);
    desk.types("Why first?");
    desk.presses("enter");
    now_due(&database, None).await;
    let fs = desk.fs.clone();
    desk.closes();
    let names = names_cannot_be_read(&fs).await;

    let mut desk = Desk::reopen(fs.clone(), path!("/notes"), "note.md", cx).await;
    desk.settle(500);
    assert!(!desk.shows("mdlp-question-strip"));
    assert_eq!(desk.ask_at(AFTER), "");
    desk.types("Why after?");
    desk.presses("enter");
    assert_eq!(desk.in_the_box(), None);
    desk.closes();

    names_can_be_read(&fs, names).await;
    let mut desk = Desk::reopen(fs, path!("/notes"), "note.md", cx).await;
    desk.settle(500);
    assert!(desk.shows("mdlp-question-strip"));
    assert_eq!(desk.ask_at(AFTER), "Why after?");
}

/// What is asked meanwhile waits for its own note. Escape gives words up as always.
#[gpui::test]
async fn nobody_gets_a_question_of_another_note_when_the_names_come_back(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut desk = open_note(NOTE, cx, Desk::settle).await;
    let (fs, database) = (desk.fs.clone(), questions(&mut desk));
    let [from, to] = ["note.md", "renamed.md"].map(|name| Path::new(path!("/notes")).join(name));
    fs.rename(&from, &to, Default::default()).await.unwrap();
    desk.settle(6000);
    desk.closes();
    fs.insert_file(&from, OTHER.into()).await;
    let notes = [("note.md", "Why south?"), ("renamed.md", "Why after?")];

    let names = names_cannot_be_read(&fs).await;
    for (name, question) in notes {
        let mut desk = Desk::reopen(fs.clone(), path!("/notes"), name, cx).await;
        desk.settle(500);
        for words in ["Not this.", question] {
            assert_eq!(desk.ask_at(AFTER), "", "{name}");
            desk.types(words);
            desk.presses(if words == question { "enter" } else { "escape" });
        }
        desk.closes();
    }
    names_can_be_read(&fs, names).await;
    for (name, question) in notes {
        now_due(&database, None).await;
        let mut desk = Desk::reopen(fs.clone(), path!("/notes"), name, cx).await;
        desk.settle(500);
        assert_eq!(asked(&database), [question], "{name}");
        assert_eq!(desk.ask_at(AFTER), question, "{name}");
        desk.closes();
    }
}

/// A folder that gets another name, or another place, takes the questions of its notes along. Also
/// those of a note that is opened for the first time afterwards. With real files.
#[gpui::test]
async fn the_questions_of_a_folder_go_with_it(cx: &mut TestAppContext) {
    use std::fs;
    use util::rel_path::rel_path;
    async fn time_passes(desk: &mut Desk<RealFs>) {
        for _ in 0..70 {
            desk.pause(100);
            let real_time = async { std::thread::sleep(Duration::from_millis(5)) };
            desk.cx.background_executor.spawn(real_time).await;
        }
    }
    async fn is_asked_later(desk: &mut Desk<RealFs>, question: &str) {
        desk.cx.update(|window, _| window.activate_window());
        desk.select(&[FIRST..FIRST]);
        desk.one_key("shift-f7");
        desk.pause(350);
        desk.cx.simulate_input(question);
        desk.pause(500);
        desk.one_key("enter");
        time_passes(desk).await;
        let kept = read(&questions(desk), "question");
        assert!(kept.contains(&question.to_string()), "{kept:?}");
    }
    fn closes(mut desk: Desk<RealFs>) {
        desk.cx.update(|window, _| window.remove_window());
        desk.cx.run_until_parked();
    }

    save_after_delay(cx);
    cx.executor().allow_parking();
    let disk = RealFs::new(None, cx.executor());
    let mut faults = Vec::new();
    for to in ["Tome", "Shelf/Book"] {
        for by_app in [true, false] {
            for is_older in [false, true] {
                let row = format!("to {to}, by the app: {by_app}, by an older version: {is_older}");
                let notes = json!({ "Book": {"open.md": NOTE, "second.md": NOTE}, "Shelf": {} });
                let folder = TempTree::new(json!({ "notes": notes }));
                let root = fs::canonicalize(folder.path()).unwrap().join("notes");
                let root_name = root.to_str().unwrap();
                // On an earlier day.
                let mut desk = Desk::undrawn(disk.clone(), root_name, "Book/second.md", cx).await;
                is_asked_later(&mut desk, "Why second?").await;
                closes(desk);
                let mut desk = Desk::reopen(disk.clone(), root_name, "Book/open.md", cx).await;
                desk.pause(400);
                is_asked_later(&mut desk, "Why open?").await;
                let database = questions(&mut desk);
                if is_older {
                    change(&database, "UPDATE suzuri_asked_lines SET home = NULL").await;
                }
                now_due(&database, None).await;

                let project = desk
                    .workspace
                    .read_with(&desk.cx, |workspace, _| workspace.project().clone());
                let tree = project.read_with(&desk.cx, |project, cx| {
                    project.worktrees(cx).next().unwrap().read(cx).id()
                });
                if by_app {
                    let renamed = project.update(&mut desk.cx, |project, cx| {
                        let old = (tree, rel_path("Book")).into();
                        let entry = project.entry_for_path(&old, cx).unwrap().id;
                        project.rename_entry(entry, (tree, rel_path(to)).into(), cx)
                    });
                    if let Err(error) = renamed.await {
                        faults.push(format!("{row}: {error:#}"));
                    }
                } else {
                    fs::rename(root.join("Book"), root.join(to)).unwrap();
                }
                time_passes(&mut desk).await;
                let second = format!("{to}/second.md");
                let opened = desk
                    .workspace
                    .update_in(&mut desk.cx, |workspace, window, cx| {
                        let path = (tree, rel_path(&second));
                        workspace.open_path(path, None, true, window, cx)
                    });
                opened.await.unwrap();
                time_passes(&mut desk).await;
                let strip = desk.cx.debug_bounds("mdlp-question-strip");
                let found = (asked(&database), strip.is_some());
                if found != (vec!["Why second?".to_string()], true) {
                    faults.push(format!("{row}: second.md is asked {found:?}"));
                }
                closes(desk);

                now_due(&database, None).await;
                let open = format!("{to}/open.md");
                let mut desk = Desk::reopen(disk.clone(), root_name, &open, cx).await;
                time_passes(&mut desk).await;
                let strip = desk.cx.debug_bounds("mdlp-question-strip");
                let found = (asked(&database), strip.is_some());
                if found != (vec!["Why open?".to_string()], true) {
                    faults.push(format!("{row}: open.md, opened again, is asked {found:?}"));
                }
                closes(desk);
            }
        }
    }
    assert!(faults.is_empty(), "\n{}\n", faults.join("\n"));
}
