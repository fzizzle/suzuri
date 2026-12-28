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

async fn change(database: &ThreadSafeConnection, sql: &'static str) {
    let change = database.write(move |connection| connection.exec(sql)?());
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

/// Neither a new name nor another note under the old one changes whose question it is.
#[gpui::test]
async fn a_question_goes_with_its_note(cx: &mut TestAppContext) {
    save_after_delay(cx);
    const OLDER: &str = "asked by an older version";
    for (way, new) in [
        ("renamed", "renamed.md"),
        ("closed, then renamed", "renamed.md"),
        ("moved to another folder", "deeper/note.md"),
        (OLDER, "renamed.md"),
    ] {
        let mut desk = open_note(NOTE, cx, Desk::settle).await;
        desk.ask_at(FIRST);
        desk.types("Why first?");
        desk.presses("enter");
        desk.ask_at(AFTER);
        desk.types(HALF);
        desk.clicks_beside_the_box();
        let mut now_due = "UPDATE suzuri_asked_lines SET due_at = 0 WHERE question != ''";
        if way == OLDER {
            now_due = "UPDATE suzuri_asked_lines SET due_at = 0, home = NULL WHERE question != ''";
        }
        change(&questions(&mut desk), now_due).await;
        if way == "closed, then renamed" {
            desk.presses("ctrl-w");
        }
        let fs = desk.fs.clone();
        let [from, to] = ["note.md", new].map(|name| Path::new(path!("/notes")).join(name));
        fs.create_dir(to.parent().unwrap()).await.unwrap();
        fs.rename(&from, &to, Default::default()).await.unwrap();
        desk.settle(6000);
        desk.closes();
        fs.insert_file(&from, NOTE.into()).await;

        for (name, is_asked, half) in [("note.md", false, ""), (new, true, HALF)] {
            let mut desk = Desk::reopen(fs.clone(), path!("/notes"), name, cx).await;
            desk.settle(500);
            let found = (desk.shows("mdlp-question-strip"), desk.ask_at(AFTER));
            assert_eq!(found, (is_asked, half.into()), "{name}, {way}");
            assert!(!desk.shows(LOST), "{name}, {way}");
            desk.closes();
        }
    }
}

#[gpui::test]
async fn a_link_leads_to_the_questions_of_its_note(cx: &mut TestAppContext) {
    save_after_delay(cx);
    let mut desk = open_note(NOTE, cx, Desk::settle).await;
    desk.ask_at(AFTER);
    desk.types(HALF);
    let fs = desk.fs.clone();
    desk.closes();
    fs.insert_symlink(path!("/notes/link.md"), path!("/notes/note.md").into())
        .await;
    let mut desk = Desk::reopen(fs, path!("/notes"), "link.md", cx).await;
    desk.settle(500);
    assert_eq!(desk.ask_at(AFTER), HALF);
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
    change(&database, "UPDATE suzuri_asked_lines SET due_at = 0").await;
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
