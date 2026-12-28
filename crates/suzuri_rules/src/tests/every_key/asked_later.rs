//! What is asked about a line stays with its note and with that line, and typed words are not lost.

use std::path::Path;

use db::{AppDatabase, sqlez::thread_safe_connection::ThreadSafeConnection};
use project::Fs as _;

use super::fields::save_after_delay;
use super::*;

const NOTE: &str = "First.\n\nAfter it.\n\nEnd.\n";
const FIRST: usize = 2;
const AFTER: usize = 10;
const HALF: &str = "Why is";
const BOX: &str = "mdlp-question-box";
const LOST: &str = "mdlp-question-lost";

fn questions(desk: &mut Desk) -> ThreadSafeConnection {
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

impl Desk {
    /// What stands in the box for this line when it opens.
    #[track_caller]
    fn ask_at(&mut self, at: usize) -> String {
        self.comes_to_the_front();
        self.select(&[at..at]);
        self.one_key("shift-f7");
        self.settle(350);
        self.in_the_box().expect("the box")
    }

    fn comes_to_the_front(&mut self) {
        self.cx.update(|window, _| window.activate_window());
        self.cx.run_until_parked();
    }

    fn in_the_box(&mut self) -> Option<String> {
        self.see().field.map(|(words, _)| words)
    }

    fn types(&mut self, words: &str) {
        self.comes_to_the_front();
        self.cx.simulate_input(words);
        self.settle(500);
    }

    fn presses(&mut self, key: &'static str) {
        self.comes_to_the_front();
        self.one_key(key);
        self.settle(500);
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

    fn closes(mut self) {
        self.cx.update(|window, _| window.remove_window());
        self.cx.run_until_parked();
    }
}

/// Makes the question due. `asked_at` is the file of the page where an older version was asked it.
async fn now_due(database: &ThreadSafeConnection, asked_at: Option<&Path>) {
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
        let [from, to, between, again] =
            ["note.md", new, "between.md", "deeper/again.md"].map(file);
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
        let moves = if new == "other.md" {
            vec![(&from, &between), (&to, &from), (&between, &to)]
        } else {
            vec![(&from, &to)]
        };
        for (from, to) in moves {
            fs.rename(from, to, Default::default()).await.unwrap();
            desk.settle(6000);
        }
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
                fs.rename(&to, &again, Default::default()).await.unwrap();
                desk.settle(6000);
            }
            desk.closes();
        }
    }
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
        let other = "North.\n\nSouth.\n\nWest.\n".into();
        fs.insert_file(path!("/notes/other.md"), other).await;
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
    for (text, line) in [
        ("North.\n\nSouth.\n\nWest.\n", "South."),
        ("First.\n\nEnd.\n", "End."),
    ] {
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
    let store = fs.paths(true).into_iter();
    let store = store.filter(|path| path.to_string_lossy().contains(".kept-"));
    let names = store.min().unwrap().join(".names0");
    let before = fs.load_bytes(&names).await.ok();
    fs.insert_file(&names, b"2 of a newer version".to_vec())
        .await;

    let mut desk = Desk::reopen(fs.clone(), path!("/notes"), "note.md", cx).await;
    desk.settle(500);
    assert!(!desk.shows("mdlp-question-strip"));
    assert_eq!(desk.ask_at(AFTER), "");
    desk.types("Why after?");
    desk.presses("enter");
    assert_eq!(desk.in_the_box(), None);
    desk.closes();

    match before {
        Some(before) => fs.insert_file(&names, before).await,
        None => fs.remove_file(&names, Default::default()).await.unwrap(),
    }
    let mut desk = Desk::reopen(fs, path!("/notes"), "note.md", cx).await;
    desk.settle(500);
    assert!(desk.shows("mdlp-question-strip"));
    assert_eq!(desk.ask_at(AFTER), "Why after?");
}
