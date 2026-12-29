//! Rule 8: I am asked before something is lost, and never otherwise.
//!
//! Each row says whether something is asked, whether the tab is still there and where the words
//! are. Each row has a program of its own.

use super::super::*;
use super::program::{App, Change, Start};
use anyhow::ensure;
use workspace::RestoreOnStartupBehavior;

const NOTE: &str = "The beam holds.\n";
const OTHER: &str = "The wall stands.\n";
const THIRD: &str = "The roof leaks.\n";
/// What another program writes in the place of `NOTE`.
const THEIRS: &str = "The long beam holds.\n";
const TWO_PARTS: &str = "The beam holds.\n\nThe wall stands.\n";

const MINE: &str = "Mine. ";
const LATER: &str = "Later. ";
/// So long does a write to the slow disk take.
const SLOW: Duration = Duration::from_secs(10);

/// Rows in which the program does something else than the table says: the row, what is found, and
/// one sentence about it. A row that fails in another way counts as a fault.
const KNOWN: &[(&str, &str, &str)] = &[(
    "page without a file, Window, Don't Save",
    r#"after the restart the tabs are ["other.md", "note.md", "untitled"], and the untitled page has Some("")"#,
    "The words are gone, but an empty untitled tab comes back.",
)];

/// Keys of the program's keymap. `secondary` is Ctrl, and Cmd on a Mac.
mod keys {
    pub const TAB: &str = "secondary-w";
    pub const OTHERS: &str = "alt-secondary-t";
    pub const SEVERAL: &str = "secondary-k w";
    pub const EVERYTHING: &str = "secondary-k secondary-w";
    pub const WINDOW: &str = "secondary-shift-w";
    pub const SAVE: &str = "secondary-s";
    pub const NEW_PAGE: &str = "secondary-n";
    pub const SPLIT: &str = "secondary-\\";
}

/// The ways to close the note that is in front.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Tab,
    /// All tabs but the one in front, which then is the other note.
    Others,
    /// All tabs of the column.
    Several,
    /// All tabs of all columns.
    Everything,
    Window,
    Quit,
}

const WAYS: [Way; 6] = [
    Way::Tab,
    Way::Others,
    Way::Several,
    Way::Everything,
    Way::Window,
    Way::Quit,
];

impl Way {
    fn go(self, app: &mut App) {
        match self {
            Way::Tab => app.press(keys::TAB),
            Way::Others => {
                app.open("other.md");
                app.press(keys::OTHERS);
            }
            Way::Several => app.press(keys::SEVERAL),
            Way::Everything => app.press(keys::EVERYTHING),
            Way::Window => app.press(keys::WINDOW),
            Way::Quit => app.quit(),
        }
    }

    /// What was to be closed is, and nothing is asked. `other.md` is the tab that was not in front.
    fn has_closed(self, app: &mut App) -> Result<()> {
        match self {
            Way::Tab | Way::Others => has_tabs(app, &["other.md"]),
            Way::Several | Way::Everything => has_tabs(app, &[]),
            Way::Window | Way::Quit => has_gone(app),
        }
    }
}

struct Table<'a> {
    cx: &'a TestAppContext,
    faults: Vec<String>,
}

impl Table<'_> {
    fn row(&mut self, name: impl Into<String>, row: impl FnOnce(&TestAppContext) -> Result<()>) {
        let name = name.into();
        let known = KNOWN.iter().find(|known| known.0 == name);
        match (row(self.cx), known) {
            (Ok(()), None) => {}
            (Err(error), Some(known)) if error.to_string() == known.1 => {}
            (Err(error), _) => self.faults.push(format!("{name}: {error:#}")),
            (Ok(()), Some(_)) => self
                .faults
                .push(format!("{name}: holds now, take it out of KNOWN")),
        }
    }
}

/// Goes through these parts of the table and says all that does not hold.
fn check(cx: &TestAppContext, parts: &[fn(&mut Table)]) {
    let mut table = Table {
        cx,
        faults: Vec::new(),
    };
    for part in parts {
        part(&mut table);
    }
    let faults = table.faults;
    assert!(faults.is_empty(), "\n{}\n", faults.join("\n"));
}

/// One table, in parts that each run in well under a minute.
mod nothing_is_closed_unasked_and_nothing_asked_twice {
    use super::*;

    #[gpui::test]
    fn of_what_is_saved_or_saves_itself(cx: &mut TestAppContext) {
        check(cx, &[nothing_to_lose]);
    }

    #[gpui::test]
    fn of_what_was_typed(cx: &mut TestAppContext) {
        check(cx, &[typed]);
    }

    #[gpui::test]
    fn of_what_is_typed_while_asked_or_written(cx: &mut TestAppContext) {
        check(cx, &[typed_while_asked, typed_while_written]);
    }

    #[gpui::test]
    fn of_quitting_with_several_windows_or_tabs(cx: &mut TestAppContext) {
        check(cx, &[quitting, edited_in_two_views]);
    }

    #[gpui::test]
    fn of_quitting_while_a_question_stands(cx: &mut TestAppContext) {
        check(cx, &[projects_at_quit, drafts_at_quit]);
    }

    #[gpui::test]
    fn of_a_dropped_connection(cx: &mut TestAppContext) {
        check(cx, &[after_a_drop]);
    }

    #[gpui::test]
    fn when_a_link_changes(cx: &mut TestAppContext) {
        check(cx, &[changed_link]);
    }

    #[gpui::test]
    fn of_a_note_changed_or_deleted(cx: &mut TestAppContext) {
        check(cx, &[changed_elsewhere, deleted]);
    }

    #[gpui::test]
    fn of_pages_without_a_file_full_disks_and_second_tabs(cx: &mut TestAppContext) {
        check(cx, &[pages_without_a_file, disk_full, open_twice]);
    }

    #[gpui::test]
    fn of_a_window_that_holds_one_note(cx: &mut TestAppContext) {
        check(cx, &[one_note_closed, one_note_left]);
    }
}

fn after_a_delay() -> AutosaveSetting {
    AutosaveSetting::AfterDelay {
        milliseconds: settings::DelayMs(1000),
    }
}

fn folder(autosave: AutosaveSetting, cx: &TestAppContext) -> App {
    let notes = json!({ "note.md": NOTE, "other.md": OTHER, "third.md": THIRD });
    App::new(notes, autosave, cx)
}

/// Starts with the folder and opens `other.md`, and then `note.md`, which is in front.
fn open_two(mut app: App) -> App {
    app.start(Start::Folder);
    app.open("other.md");
    app.open("note.md");
    app
}

fn two_notes(autosave: AutosaveSetting, cx: &TestAppContext) -> App {
    open_two(folder(autosave, cx))
}

/// The same, where a window that closes keeps no draft. As the program is set it keeps one, and
/// then has nothing to ask.
fn two_notes_without_drafts(cx: &TestAppContext) -> App {
    let mut app = folder(AutosaveSetting::Off, cx);
    app.keep_no_drafts();
    open_two(app)
}

fn two_notes_for(way: Way, cx: &TestAppContext) -> App {
    if way == Way::Window {
        two_notes_without_drafts(cx)
    } else {
        two_notes(AutosaveSetting::Off, cx)
    }
}

/// Types at the start of the page in front, where the cursor of a note just opened stands.
fn type_on(app: &mut App, words: &str, page: &str) -> Result<()> {
    app.type_text(words);
    let found = app.page();
    ensure!(found == page, "typed \"{words}\", the page has {found:?}");
    Ok(())
}

fn type_mine(app: &mut App) -> Result<()> {
    type_on(app, MINE, &format!("{MINE}{NOTE}"))
}

/// Both notes have something unsaved, and `note.md` is in front.
fn type_in_both(app: &mut App) -> Result<()> {
    app.open("other.md");
    type_on(app, MINE, &format!("{MINE}{OTHER}"))?;
    app.open("note.md");
    type_mine(app)
}

fn has_tabs(app: &mut App, wanted: &[&str]) -> Result<()> {
    ensure!(app.is_running(), "the program is gone");
    not_asked(app)?;
    let tabs = app.tabs();
    ensure!(tabs == wanted, "the tabs are {tabs:?}, not {wanted:?}");
    Ok(())
}

fn has_gone(app: &mut App) -> Result<()> {
    if app.is_running() {
        not_asked(app)?;
        anyhow::bail!("the window stayed");
    }
    Ok(())
}

fn not_asked(app: &mut App) -> Result<()> {
    if app.is_asked() {
        anyhow::bail!("asked: {:?}", app.question());
    }
    Ok(())
}

fn asked(app: &mut App, words: &str) -> Result<()> {
    ensure!(app.is_running(), "the program is gone, nothing was asked");
    let question = app.question();
    ensure!(
        question
            .as_ref()
            .is_some_and(|question| question.contains(words)),
        "no question with \"{words}\", but {question:?}"
    );
    Ok(())
}

fn has_page(app: &mut App, name: &str, wanted: &str) -> Result<()> {
    let page = app.page_of(name);
    ensure!(
        page.as_deref() == Some(wanted),
        "the page of {name} has {page:?}, not {wanted:?}"
    );
    Ok(())
}

fn has_text(app: &App, name: &str, wanted: &str) -> Result<()> {
    ensure!(app.has_file(name), "there is no {name}");
    let file = app.file(name);
    ensure!(file == wanted, "{name} has {file:?}, not {wanted:?}");
    Ok(())
}

/// Both files are as they were.
fn files_as_before(app: &App) -> Result<()> {
    has_text(app, "note.md", NOTE)?;
    has_text(app, "other.md", OTHER)
}

/// No version of a note was put aside, and no line says so. Where the program has gone, it is
/// started again to look.
fn nothing_kept(app: &mut App) -> Result<()> {
    if !app.is_running() {
        app.start(Start::Folder);
    }
    for name in ["note.md", "other.md", "third.md"] {
        let kept = app.kept(name);
        ensure!(kept.is_empty(), "kept of {name}: {kept:?}");
    }
    let lines = app.kept_lines();
    ensure!(lines.is_empty(), "lines about {lines:?}");
    ensure!(!app.shows("suzuri-kept"), "a line about a kept version");
    ensure!(
        !app.shows("suzuri-not-being-saved"),
        "a line about saving: not being saved"
    );
    Ok(())
}

fn is_kept(app: &mut App, name: &str, text: &str) -> Result<()> {
    let kept = app.kept(name);
    ensure!(
        kept.iter().any(|kept| kept == text),
        "{text:?} is not kept, only {kept:?}"
    );
    Ok(())
}

/// Quits, where the program still runs, and starts again with the folder.
fn restart(app: &mut App) -> Result<()> {
    if app.is_running() {
        // What was given up would come back only once its window has been written down.
        app.wait(SETTLED);
        app.quit();
        ensure!(!app.is_running(), "it does not quit: {:?}", app.question());
    }
    app.start(Start::Folder);
    Ok(())
}

/// What was given up is nowhere, now and after a restart.
fn is_given_up(app: &mut App) -> Result<()> {
    files_as_before(app)?;
    if app.is_running() {
        nothing_kept(app)?;
    }
    restart(app)?;
    app.open("other.md");
    has_page(app, "other.md", OTHER)?;
    app.open("note.md");
    has_page(app, "note.md", NOTE)?;
    nothing_kept(app)
}

fn nothing_to_lose(table: &mut Table) {
    let mine = format!("{MINE}{NOTE}");
    for way in WAYS {
        table.row(format!("saved, {way:?}"), |cx| {
            let mut app = two_notes(AutosaveSetting::Off, cx);
            type_mine(&mut app)?;
            app.press(keys::SAVE);
            app.wait(SETTLED);
            has_text(&app, "note.md", &mine)?;
            way.go(&mut app);
            way.has_closed(&mut app)?;
            has_text(&app, "note.md", &mine)?;
            nothing_kept(&mut app)?;
            restart(&mut app)?;
            app.open("note.md");
            has_page(&mut app, "note.md", &mine)?;
            nothing_kept(&mut app)
        });
        table.row(format!("typed, autosave on, {way:?}"), |cx| {
            let mut app = two_notes(after_a_delay(), cx);
            type_mine(&mut app)?;
            // Before saving after a delay is due.
            has_text(&app, "note.md", NOTE)?;
            way.go(&mut app);
            way.has_closed(&mut app)?;
            has_text(&app, "note.md", &mine)?;
            nothing_kept(&mut app)
        });
        // The app keeps the text that was there before, so there is no `nothing_kept` here.
        table.row(format!("changed elsewhere, nothing typed, {way:?}"), |cx| {
            let mut app = two_notes(after_a_delay(), cx);
            app.other_program(Change::Write("note.md", THEIRS));
            app.wait(SETTLED);
            has_page(&mut app, "note.md", THEIRS)?;
            way.go(&mut app);
            way.has_closed(&mut app)?;
            has_text(&app, "note.md", THEIRS)
        });
    }
}

fn typed(table: &mut Table) {
    let mine = format!("{MINE}{NOTE}");
    for way in [
        Way::Tab,
        Way::Others,
        Way::Several,
        Way::Everything,
        Way::Window,
    ] {
        for answer in ["Save", "Don't Save", "Cancel"] {
            table.row(format!("typed, autosave off, {way:?}, {answer}"), |cx| {
                let mut app = two_notes_for(way, cx);
                type_mine(&mut app)?;
                way.go(&mut app);
                asked(&mut app, "note.md")?;
                app.answer(answer);
                match answer {
                    "Save" => {
                        way.has_closed(&mut app)?;
                        has_text(&app, "note.md", &mine)?;
                        nothing_kept(&mut app)
                    }
                    "Don't Save" => {
                        way.has_closed(&mut app)?;
                        is_given_up(&mut app)
                    }
                    _ => {
                        not_asked(&mut app)?;
                        files_as_before(&app)?;
                        has_page(&mut app, "note.md", &mine)?;
                        nothing_kept(&mut app)?;
                        // As in Zed, a clean tab beside the one asked about may close all the
                        // same: no word is lost by that.
                        let tabs: &[&str] = match way {
                            Way::Several | Way::Everything => &["note.md"],
                            _ => &["other.md", "note.md"],
                        };
                        has_tabs(&mut app, tabs)
                    }
                }
            });
        }
    }

    // The same question for two notes at once.
    for way in [Way::Several, Way::Everything, Way::Window] {
        for answer in ["Save all", "Cancel"] {
            table.row(format!("two typed, {way:?}, {answer}"), |cx| {
                let mut app = two_notes_for(way, cx);
                type_in_both(&mut app)?;
                way.go(&mut app);
                asked(&mut app, "note.md\nother.md")?;
                app.answer(answer);
                let other = format!("{MINE}{OTHER}");
                if answer == "Save all" {
                    way.has_closed(&mut app)?;
                    has_text(&app, "note.md", &mine)?;
                    has_text(&app, "other.md", &other)?;
                    nothing_kept(&mut app)
                } else {
                    files_as_before(&app)?;
                    has_page(&mut app, "note.md", &mine)?;
                    has_page(&mut app, "other.md", &other)?;
                    nothing_kept(&mut app)?;
                    has_tabs(&mut app, &["other.md", "note.md"])
                }
            });
        }
        table.row(format!("two typed, {way:?}, Discard all"), |cx| {
            let mut app = two_notes_for(way, cx);
            type_in_both(&mut app)?;
            way.go(&mut app);
            asked(&mut app, "note.md\nother.md")?;
            app.answer("Discard all");
            way.has_closed(&mut app)?;
            is_given_up(&mut app)
        });
    }

    table.row("typed, autosave off, Quit", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        type_mine(&mut app)?;
        app.quit();
        has_gone(&mut app)?;
        files_as_before(&app)?;
        app.start(Start::Nothing);
        has_page(&mut app, "note.md", &mine)?;
        nothing_kept(&mut app)
    });
    // As the program is set, a window keeps a draft.
    table.row("typed, drafts kept, Window", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        type_mine(&mut app)?;
        app.press(keys::WINDOW);
        has_gone(&mut app)?;
        files_as_before(&app)?;
        app.start(Start::Nothing);
        has_page(&mut app, "note.md", &mine)?;
        nothing_kept(&mut app)
    });
    table.row("typed, drafts kept, one window of two", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        type_mine(&mut app)?;
        app.open_in_new_window("third.md");
        app.window(0);
        app.press(keys::WINDOW);
        app.window(0);
        has_tabs(&mut app, &["third.md"])?;
        files_as_before(&app)?;
        app.open_in_new_window("");
        app.open("note.md");
        has_page(&mut app, "note.md", &mine)?;
        nothing_kept(&mut app)
    });

    table.row("typed, a note alone in its window, Tab", |cx| {
        let mut app = folder(AutosaveSetting::Off, cx);
        app.start(Start::File);
        type_mine(&mut app)?;
        app.press(keys::TAB);
        asked(&mut app, "note.md")?;
        app.answer("Cancel");
        has_page(&mut app, "note.md", &mine)
    });

    // A command of Vim's can close without a question, or write everything.
    table.row("two typed, close all without saving (:qa!)", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        type_in_both(&mut app)?;
        app.command(Box::new(workspace::CloseAllItemsAndPanes {
            save_intent: Some(SaveIntent::Skip),
        }));
        has_tabs(&mut app, &[])?;
        is_given_up(&mut app)
    });
    table.row("two typed, close all saving (:wqa)", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        type_in_both(&mut app)?;
        app.command(Box::new(workspace::CloseAllItemsAndPanes {
            save_intent: Some(SaveIntent::SaveAll),
        }));
        has_tabs(&mut app, &[])?;
        has_text(&app, "note.md", &mine)?;
        has_text(&app, "other.md", &format!("{MINE}{OTHER}"))?;
        nothing_kept(&mut app)
    });
}

fn typed_while_asked(table: &mut Table) {
    let latest = format!("{MINE}{LATER}{NOTE}");

    table.row("typed while asked, one tab, Don't Save", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        type_mine(&mut app)?;
        app.press(keys::TAB);
        asked(&mut app, "note.md")?;
        type_on(&mut app, LATER, &latest)?;
        app.answer("Don't Save");
        has_tabs(&mut app, &["other.md", "note.md"])?;
        has_page(&mut app, "note.md", &latest)?;
        files_as_before(&app)?;
        nothing_kept(&mut app)
    });

    // Only the note that was typed in is asked about again, by itself.
    for way in [Way::Several, Way::Everything, Way::Window] {
        table.row(format!("typed while asked, {way:?}, Discard all"), |cx| {
            let mut app = two_notes_for(way, cx);
            type_in_both(&mut app)?;
            way.go(&mut app);
            asked(&mut app, "note.md\nother.md")?;
            type_on(&mut app, LATER, &latest)?;
            app.answer("Discard all");
            asked(&mut app, "note.md")?;
            ensure!(app.page() == latest, "asked about the wrong text");
            if way != Way::Window {
                ensure!(app.tabs() == ["note.md"], "the tabs are {:?}", app.tabs());
            }
            app.answer("Don't Save");
            way.has_closed(&mut app)?;
            is_given_up(&mut app)
        });
    }

    for meanwhile in ["", LATER] {
        let name = if meanwhile.is_empty() {
            "page without a file and a note, Window, Discard all"
        } else {
            "typed while asked, page without a file, Window"
        };
        table.row(name, |cx| {
            let mut app = two_notes_without_drafts(cx);
            app.press(keys::TAB);
            app.open("other.md");
            type_on(&mut app, MINE, &format!("{MINE}{OTHER}"))?;
            app.press(keys::NEW_PAGE);
            type_on(&mut app, MINE, MINE)?;
            app.press(keys::WINDOW);
            asked(&mut app, "other.md\nuntitled")?;
            if !meanwhile.is_empty() {
                let page = format!("{MINE}{meanwhile}");
                type_on(&mut app, meanwhile, &page)?;
                app.answer("Discard all");
                asked(&mut app, "This note has unsaved changes")?;
                ensure!(app.page() == page, "asked about the wrong text");
                app.answer("Don't Save");
            } else {
                app.answer("Discard all");
            }
            has_gone(&mut app)?;
            is_given_up(&mut app)
        });
    }

    // Both tabs of one page see each other, so it is not named, and asked about at its last tab.
    table.row("typed, one page in two of four tabs, Discard all", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        type_in_both(&mut app)?;
        app.press(keys::NEW_PAGE);
        type_on(&mut app, "Shared.", "Shared.")?;
        app.press(keys::SPLIT);
        app.command(Box::new(workspace::JoinAll));
        let tabs = app.tabs();
        ensure!(tabs.len() == 4, "the tabs are {tabs:?}");
        app.press(keys::EVERYTHING);
        asked(&mut app, "note.md\nother.md")?;
        let question = app.question().unwrap_or_default();
        ensure!(!question.contains("untitled"), "{question}");
        app.answer("Discard all");
        asked(&mut app, "unsaved")?;
        ensure!(app.page() == "Shared.", "asked about the wrong text");
        ensure!(app.tabs() == ["untitled"], "the tabs are {:?}", app.tabs());
        app.answer("Don't Save");
        has_tabs(&mut app, &[])?;
        is_given_up(&mut app)
    });

    // A note that the question does not name keeps its window.
    for answer in ["Discard all", "Save all"] {
        table.row(
            format!("typed while asked in another note, Window, {answer}"),
            |cx| {
                let mut app = two_notes_without_drafts(cx);
                app.open("third.md");
                type_in_both(&mut app)?;
                app.press(keys::WINDOW);
                asked(&mut app, "note.md\nother.md")?;
                app.open("third.md");
                type_on(&mut app, LATER, &format!("{LATER}{THIRD}"))?;
                app.answer(answer);
                has_tabs(&mut app, &["other.md", "note.md", "third.md"])?;
                has_page(&mut app, "third.md", &format!("{LATER}{THIRD}"))?;
                has_text(&app, "third.md", THIRD)?;
                if answer == "Save all" {
                    has_text(&app, "note.md", &format!("{MINE}{NOTE}"))?;
                    has_text(&app, "other.md", &format!("{MINE}{OTHER}"))?;
                } else {
                    files_as_before(&app)?;
                }
                nothing_kept(&mut app)
            },
        );
    }

    table.row("typed while asked, autosave on, Everything", |cx| {
        let mut app = two_notes(after_a_delay(), cx);
        type_in_both(&mut app)?;
        // The other note is written first, and what is in front is typed in meanwhile.
        app.saving_takes(Duration::from_millis(100));
        app.press(keys::EVERYTHING);
        not_asked(&mut app)?;
        type_on(&mut app, LATER, &latest)?;
        app.wait(SETTLED);
        has_tabs(&mut app, &[])?;
        has_text(&app, "note.md", &latest)?;
        has_text(&app, "other.md", &format!("{MINE}{OTHER}"))?;
        nothing_kept(&mut app)
    });
}

/// What is typed once the write has begun cannot be in it, so the tab stays.
fn typed_while_written(table: &mut Table) {
    let mine = format!("{MINE}{NOTE}");
    let latest = format!("{MINE}{LATER}{NOTE}");
    for way in [Way::Tab, Way::Window] {
        table.row(
            format!("typed during the write, autosave on, {way:?}"),
            |cx| {
                let mut app = two_notes(after_a_delay(), cx);
                type_mine(&mut app)?;
                app.saving_takes(Duration::from_millis(500));
                way.go(&mut app);
                not_asked(&mut app)?;
                type_on(&mut app, LATER, &latest)?;
                app.wait(SETTLED);
                has_tabs(&mut app, &["other.md", "note.md"])?;
                has_page(&mut app, "note.md", &latest)?;
                has_text(&app, "note.md", &latest)?;
                nothing_kept(&mut app)
            },
        );
        table.row(format!("typed during the write, Save, {way:?}"), |cx| {
            let mut app = two_notes_for(way, cx);
            type_mine(&mut app)?;
            app.saving_takes(Duration::from_millis(500));
            way.go(&mut app);
            asked(&mut app, "note.md")?;
            app.answer("Save");
            type_on(&mut app, LATER, &latest)?;
            app.wait(SETTLED);
            has_tabs(&mut app, &["other.md", "note.md"])?;
            has_page(&mut app, "note.md", &latest)?;
            has_text(&app, "note.md", &mine)?;
            nothing_kept(&mut app)
        });
    }
}

fn changed_link(table: &mut Table) {
    let mine = format!("{MINE}{NOTE}");
    table.row(
        "an unopened draft belongs to the file the page read",
        |cx| {
            let mut app = folder(AutosaveSetting::Off, cx);
            app.other_program(Change::Link("link.md", "note.md"));
            app.start(Start::Folder);
            app.open("link.md");
            type_mine(&mut app)?;
            app.wait(SETTLED);
            app.crash();
            app.keep_no_drafts();
            app.start(Start::Folder);
            app.wait(SETTLED);
            app.open("link.md");
            app.wait(Duration::from_secs(25));
            let kept = app.put_aside("note.md");
            ensure!(
                kept.iter().any(|(left, _, text)| !left && *text == mine),
                "{kept:?}"
            );
            ensure!(app.put_aside("link.md").is_empty());
            app.press(super::steps::keys::LAST);
            app.wait(SETTLED);
            ensure!(app.page() == mine, "last version not found");
            has_text(&app, "note.md", NOTE)
        },
    );
    for (before, other) in [(false, NOTE), (false, OTHER), (true, NOTE), (true, OTHER)] {
        table.row(
            format!("link changes over restart, asked {before}, other {other}"),
            |cx| {
                let mut app = App::new(
                    json!({"note.md": NOTE, "other.md": other}),
                    after_a_delay(),
                    cx,
                );
                app.other_program(Change::Link("link.md", "note.md"));
                app.start(Start::Folder);
                app.open("link.md");
                type_mine(&mut app)?;
                if before {
                    app.other_program(Change::Link("link.md", "other.md"));
                    app.wait(SETTLED);
                    app.quit();
                } else {
                    app.wait(Duration::from_millis(900));
                    app.crash();
                    app.other_program(Change::Link("link.md", "other.md"));
                }
                has_gone(&mut app)?;
                app.start(Start::Folder);
                app.wait(SETTLED);
                has_page(&mut app, "link.md", &mine)?;
                has_text(&app, "other.md", other)?;
                app.press(keys::SAVE);
                app.wait(SETTLED);
                has_text(&app, "other.md", other)?;
                asked(&mut app, "also changed somewhere else")?;
                app.answer("Cancel");
                has_page(&mut app, "link.md", &mine)
            },
        );
    }
    table.row("the file itself becomes a link while saving", |cx| {
        let mut app = folder(AutosaveSetting::Off, cx);
        app.start(Start::Folder);
        app.open("note.md");
        type_mine(&mut app)?;
        app.wait(SETTLED);
        app.names_locked(true);
        app.hold_news(true);
        app.press(keys::SAVE);
        app.wait(Duration::from_millis(300));
        app.other_program(Change::Link("note.md", "other.md"));
        app.names_locked(false);
        app.wait(SETTLED);
        has_text(&app, "other.md", OTHER)?;
        has_page(&mut app, "note.md", &mine)
    });
    table.row("the link leads nowhere", |cx| {
        let mut app = folder(AutosaveSetting::Off, cx);
        app.other_program(Change::Link("link.md", "note.md"));
        app.start(Start::Folder);
        app.open("link.md");
        type_mine(&mut app)?;
        app.other_program(Change::Delete("note.md"));
        app.press(keys::SAVE);
        app.wait(SETTLED);
        asked(&mut app, "cannot find the linked file")?;
        app.answer("Cancel");
        app.wait(SETTLED);
        ensure!(app.shows("suzuri-answer-Save As"));
        ensure!(!app.shows("suzuri-answer-Keep it"));
        app.press_answer("Save As");
        app.choose_path("mine.md");
        app.wait(SETTLED);
        has_text(&app, "mine.md", &mine)
    });
    table.row("the link returns to the note", |cx| {
        let mut app = folder(after_a_delay(), cx);
        app.other_program(Change::Link("link.md", "note.md"));
        app.start(Start::Folder);
        app.open("link.md");
        type_mine(&mut app)?;
        app.other_program(Change::Link("link.md", "other.md"));
        app.wait(SETTLED);
        ensure!(app.shows("suzuri-answer-Save As"));
        app.other_program(Change::Link("link.md", "note.md"));
        app.wait(SETTLED);
        app.press(keys::SAVE);
        app.wait(SETTLED);
        not_asked(&mut app)?;
        has_text(&app, "other.md", OTHER)?;
        has_text(&app, "note.md", &mine)
    });
    table.row(
        "the file of a link goes away over a second and returns",
        |cx| {
            let mut app = folder(after_a_delay(), cx);
            app.other_program(Change::Link("link.md", "note.md"));
            app.start(Start::Folder);
            app.open("link.md");
            type_mine(&mut app)?;
            app.other_program(Change::Delete("note.md"));
            app.wait(Duration::from_millis(1200));
            app.other_program(Change::Write("note.md", NOTE));
            app.wait(SETTLED);
            not_asked(&mut app)?;
            ensure!(!app.shows("suzuri-answer-Save As"));
            has_page(&mut app, "link.md", &mine)?;
            let later = format!("{MINE}{LATER}{NOTE}");
            type_on(&mut app, LATER, &later)?;
            app.wait(SETTLED);
            has_text(&app, "note.md", &later)?;
            not_asked(&mut app)?;
            nothing_kept(&mut app)
        },
    );
    table.row(
        "the file of a link returns with another note's words",
        |cx| {
            let mut app = folder(after_a_delay(), cx);
            app.other_program(Change::Link("link.md", "note.md"));
            app.start(Start::Folder);
            app.open("link.md");
            type_mine(&mut app)?;
            app.other_program(Change::Delete("note.md"));
            app.wait(Duration::from_millis(1200));
            app.other_program(Change::Write("note.md", THEIRS));
            app.wait(SETTLED);
            app.press(keys::SAVE);
            app.wait(SETTLED);
            let both = format!("{mine}\n{THEIRS}");
            has_text(&app, "note.md", &both)?;
            has_page(&mut app, "link.md", &both)
        },
    );
    table.row(
        "the file of a link goes away and the link leads elsewhere",
        |cx| {
            let mut app = folder(after_a_delay(), cx);
            app.other_program(Change::Link("link.md", "note.md"));
            app.start(Start::Folder);
            app.open("link.md");
            type_mine(&mut app)?;
            app.other_program(Change::Delete("note.md"));
            app.wait(Duration::from_millis(1200));
            app.other_program(Change::Write("note.md", NOTE));
            app.other_program(Change::Link("link.md", "other.md"));
            app.wait(SETTLED);
            ensure!(app.shows("suzuri-answer-Save As"));
            app.press(keys::SAVE);
            app.wait(SETTLED);
            has_text(&app, "other.md", OTHER)?;
            has_text(&app, "note.md", NOTE)?;
            has_page(&mut app, "link.md", &mine)?;
            asked(&mut app, "also changed somewhere else")
        },
    );
    table.row("news of the rename comes after the save", |cx| {
        let mut app = folder(after_a_delay(), cx);
        app.other_program(Change::Link("link.md", "note.md"));
        app.start(Start::Folder);
        app.open("link.md");
        type_mine(&mut app)?;
        app.wait(SETTLED);
        app.hold_news(true);
        app.other_program(Change::Rename("note.md", "new.md"));
        app.other_program(Change::Link("link.md", "new.md"));
        let later = format!("{MINE}{LATER}{NOTE}");
        type_on(&mut app, LATER, &later)?;
        app.wait(SETTLED);
        app.hold_news(false);
        app.wait(SETTLED);
        app.press(keys::SAVE);
        app.wait(SETTLED);
        not_asked(&mut app)?;
        has_text(&app, "new.md", &later)
    });
    table.row(
        "the link to a folder moves, the ordinary note stays",
        |cx| {
            let notes = json!({"first":{"note.md":NOTE}, "other.md":OTHER});
            let mut app = App::new(notes, after_a_delay(), cx);
            app.other_program(Change::Link("here", "first"));
            let name = "first/note.md";
            app.keep_older(name, THIRD);
            app.start(Start::Folder);
            app.open("other.md");
            app.wait(SETTLED);
            app.other_program(Change::Rename("here", "there"));
            app.wait(SETTLED);
            let versions = app.put_aside(name);
            ensure!(
                versions
                    .iter()
                    .any(|(left, _, text)| !left && text == THIRD),
                "{versions:?}"
            );
            app.open(name);
            app.wait(Duration::from_secs(25));
            app.press(super::steps::keys::LAST);
            app.wait(SETTLED);
            ensure!(app.page() == THIRD, "earlier version not found");
            Ok(())
        },
    );
    for way in ["Save", "Save All", "Tab", "Quit"] {
        table.row(format!("a link changes before {way}"), |cx| {
            let mut app = folder(AutosaveSetting::Off, cx);
            app.keep_no_drafts();
            app.other_program(Change::Link("link.md", "note.md"));
            app.start(Start::Folder);
            app.open("link.md");
            type_mine(&mut app)?;
            app.hold_news(true);
            app.other_program(Change::Link("link.md", "other.md"));
            match way {
                "Save" => app.press(keys::SAVE),
                "Save All" => app.command(Box::new(workspace::SaveAll { save_intent: None })),
                "Tab" => app.press(keys::TAB),
                _ => app.quit(),
            }
            app.wait(SETTLED);
            has_text(&app, "other.md", OTHER)?;
            asked(&mut app, "also changed somewhere else")?;
            if way == "Save" {
                app.answer("Save As");
                app.choose_path("mine.md");
            } else {
                app.answer("Cancel");
                has_page(&mut app, "link.md", &mine)?;
                app.save_as("mine.md");
            }
            app.type_text("x");
            app.press(keys::SAVE);
            app.wait(SETTLED);
            has_text(&app, "mine.md", &mine.replacen(MINE, "Mine. x", 1))?;
            has_text(&app, "note.md", NOTE)?;
            has_text(&app, "other.md", OTHER)
        });
    }
}

fn changed_elsewhere(table: &mut Table) {
    let mine = format!("{MINE}{NOTE}");
    for answer in ["Keep both", "Keep this one", "Take the other one", "Cancel"] {
        table.row(
            format!("changed elsewhere and typed, Tab, {answer}"),
            |cx| {
                let mut app = two_notes(AutosaveSetting::Off, cx);
                type_mine(&mut app)?;
                app.other_program(Change::Write("note.md", THEIRS));
                app.wait(SETTLED);
                app.press(keys::TAB);
                asked(&mut app, "also changed somewhere else")?;
                asked(&mut app, "note.md")?;
                app.answer(answer);
                app.wait(SETTLED);
                match answer {
                    "Keep both" => {
                        has_tabs(&mut app, &["other.md"])?;
                        // Mine first, and theirs as a paragraph of its own.
                        has_text(&app, "note.md", &format!("{mine}\n{THEIRS}"))
                    }
                    "Keep this one" => {
                        has_tabs(&mut app, &["other.md"])?;
                        has_text(&app, "note.md", &mine)?;
                        is_kept(&mut app, "note.md", THEIRS)
                    }
                    "Take the other one" => {
                        has_tabs(&mut app, &["other.md"])?;
                        has_text(&app, "note.md", THEIRS)?;
                        is_kept(&mut app, "note.md", &mine)
                    }
                    _ => {
                        has_tabs(&mut app, &["other.md", "note.md"])?;
                        has_page(&mut app, "note.md", &mine)?;
                        has_text(&app, "note.md", THEIRS)
                    }
                }
            },
        );
    }

    table.row("changed in another paragraph, Tab, Keep both", |cx| {
        let notes = json!({ "note.md": TWO_PARTS, "other.md": OTHER });
        let mut app = App::new(notes, AutosaveSetting::Off, cx);
        app.start(Start::Folder);
        app.open("other.md");
        app.open("note.md");
        type_on(&mut app, MINE, &format!("{MINE}{TWO_PARTS}"))?;
        let theirs = TWO_PARTS.replace("The wall", "The long wall");
        app.other_program(Change::Write("note.md", &theirs));
        app.wait(SETTLED);
        app.press(keys::TAB);
        asked(&mut app, "also changed somewhere else")?;
        app.answer("Keep both");
        app.wait(SETTLED);
        has_tabs(&mut app, &["other.md"])?;
        let both = format!("{MINE}{theirs}");
        has_text(&app, "note.md", &both)
    });
}

/// Another program deletes `note.md`, which is in front with nothing typed, and it is said so.
fn delete_elsewhere(app: &mut App) -> Result<()> {
    app.other_program(Change::Delete("note.md"));
    app.wait(SETTLED);
    not_asked(app)?;
    has_page(app, "note.md", NOTE)
}

/// After the time that saving takes, the note is still not there.
fn stays_gone(app: &mut App) -> Result<()> {
    app.wait(SETTLED);
    ensure!(!app.has_file("note.md"), "the file was made again");
    Ok(())
}

fn deleted(table: &mut Table) {
    for answer in ["Close", "Cancel"] {
        table.row(format!("deleted elsewhere, last tab, {answer}"), |cx| {
            let mut app = two_notes(after_a_delay(), cx);
            delete_elsewhere(&mut app)?;
            app.press(keys::TAB);
            asked(&mut app, "deleted somewhere else")?;
            app.answer(answer);
            stays_gone(&mut app)?;
            let tabs: &[&str] = if answer == "Close" {
                &["other.md"]
            } else {
                &["other.md", "note.md"]
            };
            has_tabs(&mut app, tabs)?;
            restart(&mut app)?;
            stays_gone(&mut app)?;
            has_tabs(&mut app, tabs)?;
            if answer == "Cancel" {
                has_page(&mut app, "note.md", NOTE)?;
            }
            Ok(())
        });
    }

    table.row("deleted elsewhere, typed while asked, Close", |cx| {
        let mut app = two_notes(after_a_delay(), cx);
        delete_elsewhere(&mut app)?;
        app.press(keys::TAB);
        asked(&mut app, "deleted somewhere else")?;
        let typed = format!("{LATER}{NOTE}");
        type_on(&mut app, LATER, &typed)?;
        app.answer("Close");
        app.wait(SETTLED);
        has_tabs(&mut app, &["other.md", "note.md"])?;
        has_page(&mut app, "note.md", &typed)?;
        stays_gone(&mut app)
    });

    table.row("deleted elsewhere, put back while asked, Keep it", |cx| {
        let mut app = two_notes(after_a_delay(), cx);
        delete_elsewhere(&mut app)?;
        app.press(keys::TAB);
        asked(&mut app, "deleted somewhere else")?;
        app.other_program(Change::Write("note.md", THEIRS));
        app.wait(SETTLED);
        app.answer("Keep it");
        app.wait(SETTLED);
        has_tabs(&mut app, &["other.md", "note.md"])?;
        has_page(&mut app, "note.md", THEIRS)?;
        has_text(&app, "note.md", THEIRS)?;
        is_kept(&mut app, "note.md", NOTE)
    });

    for way in [Way::Several, Way::Everything] {
        table.row(format!("deleted elsewhere, {way:?}, Cancel"), |cx| {
            let mut app = two_notes(after_a_delay(), cx);
            delete_elsewhere(&mut app)?;
            app.open("other.md");
            way.go(&mut app);
            asked(&mut app, "deleted somewhere else")?;
            app.answer("Cancel");
            stays_gone(&mut app)?;
            has_page(&mut app, "note.md", NOTE)?;
            // As in Zed, the clean tab beside it may close all the same: no word is lost by that.
            has_tabs(&mut app, &["note.md"])
        });
    }

    // What the owner took off the page is on it no more, and may be nowhere else.
    table.row("emptied by hand, deleted elsewhere, Tab", |cx| {
        let mut app = two_notes(after_a_delay(), cx);
        app.press("secondary-a backspace");
        ensure!(app.page().is_empty(), "the page has {:?}", app.page());
        app.wait(SETTLED);
        has_text(&app, "note.md", "")?;
        app.other_program(Change::Delete("note.md"));
        app.wait(SETTLED);
        app.press(keys::TAB);
        asked(&mut app, "deleted somewhere else")
    });

    table.row("deleted elsewhere, Keep it, disk full", |cx| {
        let mut app = two_notes(after_a_delay(), cx);
        delete_elsewhere(&mut app)?;
        app.press(keys::TAB);
        asked(&mut app, "deleted somewhere else")?;
        app.disk_full(true);
        app.answer("Keep it");
        asked(&mut app, "could not be saved")?;
        asked(&mut app, "note.md")?;
        app.answer("Cancel");
        has_tabs(&mut app, &["other.md", "note.md"])?;
        has_page(&mut app, "note.md", NOTE)?;
        stays_gone(&mut app)
    });

    for (columns, in_columns) in [(2, "two columns"), (1, "one column")] {
        table.row(
            format!("deleted elsewhere, open twice, {in_columns}"),
            |cx| {
                let mut app = two_notes(after_a_delay(), cx);
                app.press(keys::SPLIT);
                delete_elsewhere(&mut app)?;
                if columns == 1 {
                    app.command(Box::new(workspace::JoinAll));
                }
                let tabs = app.tabs();
                ensure!(tabs.len() == 3, "the tabs are {tabs:?}");
                ensure!(app.columns() == columns, "{} columns", app.columns());
                app.open("note.md");
                app.press(keys::TAB);
                has_tabs(&mut app, &["other.md", "note.md"])?;
                app.open("note.md");
                app.press(keys::TAB);
                asked(&mut app, "deleted somewhere else")?;
                stays_gone(&mut app)
            },
        );
    }

    // Its tab goes with it, so there is nothing left to ask about. "This tab" and "the others"
    // cannot mean a note that has no tab, so those two ways are not here.
    for way in [Way::Several, Way::Everything, Way::Window, Way::Quit] {
        table.row(format!("deleted here, {way:?}"), |cx| {
            let mut app = two_notes(after_a_delay(), cx);
            app.delete_here("note.md");
            app.wait(SETTLED);
            has_tabs(&mut app, &["other.md"])?;
            way.go(&mut app);
            way.has_closed(&mut app)?;
            ensure!(!app.has_file("note.md"), "the file was made again");
            restart(&mut app)?;
            ensure!(!app.has_file("note.md"), "the file was made again");
            ensure!(app.page_of("note.md").is_none(), "its tab came back");
            Ok(())
        });
    }

    // Closed before a copy has been put aside: what is not asked about is still there.
    for (way, drafts) in [(Way::Window, true), (Way::Window, false), (Way::Quit, true)] {
        let name = if drafts { "" } else { " without drafts" };
        table.row(format!("deleted elsewhere, at once, {way:?}{name}"), |cx| {
            let mut app = if drafts {
                two_notes(after_a_delay(), cx)
            } else {
                two_notes_without_drafts(cx)
            };
            app.other_program(Change::Delete("note.md"));
            way.go(&mut app);
            has_gone(&mut app)?;
            restart(&mut app)?;
            has_page(&mut app, "note.md", NOTE)?;
            stays_gone(&mut app)?;
            // It is still the only copy.
            app.open("note.md");
            app.press(keys::TAB);
            asked(&mut app, "deleted somewhere else")
        });
    }

    // A window that closes keeps a note as a draft. Where that cannot be written it asks, also
    // about a note without a change in it, and once about one that is open twice.
    for way in [Way::Window, Way::Quit] {
        let row = format!("deleted elsewhere, open twice, no draft can be written, {way:?}");
        table.row(row, |cx| {
            let mut app = two_notes(after_a_delay(), cx);
            app.press(keys::SPLIT);
            app.other_program(Change::Delete("note.md"));
            app.disk_full(true);
            way.go(&mut app);
            asked(&mut app, "deleted somewhere else")?;
            asked(&mut app, "note.md")?;
            app.answer("Cancel");
            has_tabs(&mut app, &["other.md", "note.md", "note.md"])?;
            way.go(&mut app);
            asked(&mut app, "deleted somewhere else")?;
            app.answer("Close");
            has_gone(&mut app)
        });
    }

    table.row("a note opened on its own, deleted elsewhere, Tab", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        app.open_apart("third.md");
        app.other_program(Change::Delete("third.md"));
        app.wait(SETTLED);
        Way::Tab.go(&mut app);
        asked(&mut app, "deleted somewhere else")
    });

    // Nothing of these two can be lost: one is no note, and on the other there is nothing.
    for way in WAYS {
        for (what, name, text) in [
            ("no note", "data.txt", NOTE),
            ("an empty page", "note.md", ""),
        ] {
            table.row(format!("{what}, deleted elsewhere, {way:?}"), |cx| {
                let notes = json!({ name: text, "other.md": OTHER });
                let mut app = App::new(notes, after_a_delay(), cx);
                app.start(Start::Folder);
                app.open("other.md");
                app.open(name);
                app.other_program(Change::Delete(name));
                app.wait(SETTLED);
                ensure!(!app.has_file(name), "{name} was not deleted");
                has_page(&mut app, name, text)?;
                way.go(&mut app);
                way.has_closed(&mut app)?;
                ensure!(!app.has_file(name), "the file was made again");
                if text.is_empty() {
                    nothing_kept(&mut app)?;
                }
                Ok(())
            });
        }
        table.row(format!("an empty new page of a name, {way:?}"), |cx| {
            let notes = json!({ "other.md": OTHER });
            let mut app = App::new(notes, after_a_delay(), cx);
            app.start(Start::Folder);
            app.open("other.md");
            app.open("note.md");
            has_page(&mut app, "note.md", "")?;
            way.go(&mut app);
            way.has_closed(&mut app)?;
            ensure!(!app.has_file("note.md"), "the file was made");
            Ok(())
        });
    }
}

fn pages_without_a_file(table: &mut Table) {
    // No space at the end: saving a page of plain text takes that away.
    const WORDS: &str = "Mine.";
    /// A new page with words, in front of `note.md` and `other.md`.
    fn new_page(app: &mut App) -> Result<()> {
        app.press(keys::NEW_PAGE);
        type_on(app, WORDS, WORDS)
    }

    for way in [Way::Tab, Way::Window] {
        for answer in ["Save", "Don't Save", "Cancel"] {
            table.row(format!("page without a file, {way:?}, {answer}"), |cx| {
                let mut app = two_notes_for(way, cx);
                new_page(&mut app)?;
                way.go(&mut app);
                // Said so only of a page for which a note's name is offered. The name itself does
                // not reach the dialog of a test, so which one it is stays untried.
                asked(&mut app, "This note has unsaved changes")?;
                app.answer(answer);
                if answer == "Save" {
                    app.choose_path("Blue.md");
                    app.wait(SETTLED);
                }
                match (answer, way) {
                    ("Cancel", _) => {
                        has_tabs(&mut app, &["other.md", "note.md", "untitled"])?;
                        ensure!(app.page() == WORDS, "the page has {:?}", app.page());
                        Ok(())
                    }
                    (_, Way::Tab) => has_tabs(&mut app, &["other.md", "note.md"]),
                    _ => has_gone(&mut app),
                }?;
                if answer == "Save" {
                    has_text(&app, "Blue.md", WORDS)?;
                }
                if answer == "Don't Save" {
                    restart(&mut app)?;
                    nothing_kept(&mut app)?;
                    let (tabs, page) = (app.tabs(), app.page_of("untitled"));
                    ensure!(
                        tabs == ["other.md", "note.md"] && page.is_none(),
                        "after the restart the tabs are {tabs:?}, and the untitled page has {page:?}"
                    );
                }
                Ok(())
            });
        }
    }
    table.row("page without a file, drafts kept, Window", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        new_page(&mut app)?;
        app.press(keys::WINDOW);
        has_gone(&mut app)?;
        app.start(Start::Nothing);
        has_page(&mut app, "untitled", WORDS)
    });

    for way in WAYS {
        table.row(format!("page without a file, empty, {way:?}"), |cx| {
            let mut app = two_notes_for(way, cx);
            app.press(keys::NEW_PAGE);
            has_tabs(&mut app, &["other.md", "note.md", "untitled"])?;
            way.go(&mut app);
            match way {
                Way::Tab => has_tabs(&mut app, &["other.md", "note.md"]),
                _ => way.has_closed(&mut app),
            }
        });
    }
}

fn disk_full(table: &mut Table) {
    let mine = format!("{MINE}{NOTE}");
    // The question was not there when this was typed, and its answer counts for it all the same.
    table.row("disk full while written and typed in, Tab", |cx| {
        let mut app = two_notes(after_a_delay(), cx);
        type_mine(&mut app)?;
        app.saving_takes(Duration::from_millis(800));
        app.press(keys::TAB);
        app.wait(Duration::from_millis(400));
        type_on(&mut app, LATER, &format!("{MINE}{LATER}{NOTE}"))?;
        app.cannot_change_places();
        app.disk_full(true);
        app.wait(Duration::from_millis(600));
        asked(&mut app, "could not be saved")?;
        app.answer("Close Without Saving");
        app.wait(SETTLED);
        has_tabs(&mut app, &["other.md"])?;
        has_text(&app, "note.md", NOTE)
    });
    table.row("disk full, a note alone in its window, Tab", |cx| {
        let mut app = folder(after_a_delay(), cx);
        app.start(Start::File);
        type_mine(&mut app)?;
        app.disk_full(true);
        app.press(keys::TAB);
        app.wait(SETTLED);
        // The name as the warning gives it, above the reason.
        asked(&mut app, "lost.\nnote.md\n")
    });
    for way in [Way::Tab, Way::Window] {
        for answer in ["Cancel", "Close Without Saving"] {
            table.row(format!("disk full, {way:?}, {answer}"), |cx| {
                let mut app = two_notes(after_a_delay(), cx);
                type_mine(&mut app)?;
                app.disk_full(true);
                way.go(&mut app);
                app.wait(SETTLED);
                asked(&mut app, "could not be saved")?;
                app.answer(answer);
                app.wait(SETTLED);
                if answer == "Cancel" {
                    has_tabs(&mut app, &["other.md", "note.md"])?;
                    has_page(&mut app, "note.md", &mine)?;
                } else if way == Way::Tab {
                    has_tabs(&mut app, &["other.md"])?;
                } else {
                    has_gone(&mut app)?;
                }
                has_text(&app, "note.md", NOTE)
            });
        }
    }

    for way in [Way::Tab, Way::Window] {
        table.row(
            format!("disk full, {way:?}, Close Without Saving, then a restart"),
            |cx| {
                let mut app = two_notes(AutosaveSetting::Off, cx);
                type_mine(&mut app)?;
                // Long enough for a draft to be written.
                app.wait(Duration::from_secs(3));
                app.disk_full(true);
                way.go(&mut app);
                app.wait(SETTLED);
                asked(&mut app, "note.md")?;
                app.answer("Save");
                app.wait(SETTLED);
                asked(&mut app, "could not be saved")?;
                app.answer("Close Without Saving");
                app.wait(SETTLED);
                app.disk_full(false);
                is_given_up(&mut app)
            },
        );
        // The warning says that what was written last is lost, and what is typed while it is open
        // is that. Who keeps the tab keeps it all.
        for answer in ["Cancel", "Close Without Saving"] {
            table.row(
                format!("typed while the last warning is open, {way:?}, {answer}"),
                |cx| {
                    let mut app = two_notes(after_a_delay(), cx);
                    type_mine(&mut app)?;
                    app.disk_full(true);
                    way.go(&mut app);
                    app.wait(SETTLED);
                    asked(&mut app, "could not be saved")?;
                    let latest = format!("{MINE}{LATER}{NOTE}");
                    type_on(&mut app, LATER, &latest)?;
                    app.answer(answer);
                    app.wait(SETTLED);
                    if answer == "Cancel" {
                        has_tabs(&mut app, &["other.md", "note.md"])?;
                        has_page(&mut app, "note.md", &latest)?;
                    } else if way == Way::Tab {
                        has_tabs(&mut app, &["other.md"])?;
                    } else {
                        has_gone(&mut app)?;
                    }
                    has_text(&app, "note.md", NOTE)
                },
            );
        }
    }
}

fn open_twice(table: &mut Table) {
    let mine = format!("{MINE}{NOTE}");
    table.row("the same note in two tabs, Tab", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        app.press(keys::SPLIT);
        type_mine(&mut app)?;
        app.press(keys::TAB);
        has_tabs(&mut app, &["other.md", "note.md"])?;
        has_page(&mut app, "note.md", &mine)?;
        has_text(&app, "note.md", NOTE)?;
        nothing_kept(&mut app)
    });

    for way in [Way::Several, Way::Everything] {
        table.row(
            format!("Discard all, one of the two is in another window, {way:?}"),
            |cx| {
                let mut app = two_notes(AutosaveSetting::Off, cx);
                type_in_both(&mut app)?;
                app.open_in_new_window("note.md");
                let theirs = format!("{LATER}{NOTE}");
                type_on(&mut app, LATER, &theirs)?;
                app.window(0);
                way.go(&mut app);
                asked(&mut app, "note.md\nother.md")?;
                app.answer("Discard all");
                way.has_closed(&mut app)?;
                app.window(1);
                has_tabs(&mut app, &["note.md"])?;
                has_page(&mut app, "note.md", &theirs)?;
                files_as_before(&app)?;
                nothing_kept(&mut app)?;
                app.press(keys::TAB);
                asked(&mut app, "note.md")
            },
        );
    }
}

/// A note in two views still needs only one answer, even when its save fails.
fn edited_in_two_views(table: &mut Table) {
    for way in [Way::Window, Way::Quit] {
        for deleted in [false, true] {
            table.row(
                format!("one edit in two views, {way:?}, deleted {deleted}"),
                |cx| {
                    let mut app = two_notes(AutosaveSetting::Off, cx);
                    app.press(keys::SPLIT);
                    type_mine(&mut app)?;
                    if deleted {
                        app.other_program(Change::Delete("note.md"));
                    }
                    app.disk_full(true);
                    way.go(&mut app);
                    asked(&mut app, "note.md")?;
                    let group = app.question().unwrap().contains("following files");
                    app.answer(if group { "Save all" } else { "Save" });
                    asked(&mut app, "could not be saved")?;
                    asked(&mut app, "note.md")?;
                    app.answer("Close Without Saving");
                    has_gone(&mut app)?;
                    ensure!(!group, "Save all for one note");
                    Ok(())
                },
            );
        }
    }
}

fn quitting(table: &mut Table) {
    let written = format!("{MINE}{THIRD}");
    for (number, first) in [(2, "clean"), (2, "Save"), (2, "Don't Save"), (3, "clean")] {
        table.row(format!("Cancel in window {number}, first {first}"), |cx| {
            let mut app = two_notes_without_drafts(cx);
            if first != "clean" {
                type_mine(&mut app)?;
            }
            if number == 3 {
                app.open_in_new_window("other.md");
            }
            app.open_in_new_window("third.md");
            type_on(&mut app, MINE, &written)?;
            app.window(0);
            app.quit();
            if first != "clean" {
                asked(&mut app, "note.md")?;
                app.answer(first);
            }
            asked(&mut app, "third.md")?;
            app.answer("Cancel");
            app.window(0);
            has_tabs(&mut app, &["other.md", "note.md"])?;
            let typed = format!("{MINE}{NOTE}");
            has_page(
                &mut app,
                "note.md",
                if first == "clean" { NOTE } else { &typed },
            )?;
            has_text(&app, "note.md", if first == "Save" { &typed } else { NOTE })?;
            if number == 3 {
                app.window(1);
                has_tabs(&mut app, &["other.md"])?;
            }
            app.window(number - 1);
            has_page(&mut app, "third.md", &written)
        });
    }

    for answer in ["Cancel", "Don't Save", "Save"] {
        table.row(format!("deleted in the previous window, {answer}"), |cx| {
            let mut app = two_notes(AutosaveSetting::Off, cx);
            app.open_in_new_window("third.md");
            type_on(&mut app, MINE, &written)?;
            app.window(0);
            app.disk_full(true);
            app.quit();
            asked(&mut app, "third.md")?;
            app.other_program(Change::Delete("note.md"));
            app.wait(SETTLED);
            app.answer(answer);
            match answer {
                "Save" => {
                    asked(&mut app, "could not be saved")?;
                    asked(&mut app, "third.md")?;
                    app.answer("Cancel");
                }
                "Don't Save" => {
                    asked(&mut app, "deleted somewhere else")?;
                    asked(&mut app, "note.md")?;
                    app.answer("Cancel");
                }
                _ => {}
            }
            ensure!(app.is_running(), "the program went");
            app.window(0);
            has_tabs(&mut app, &["other.md", "note.md"])?;
            has_page(&mut app, "note.md", NOTE)?;
            app.window(1);
            has_page(&mut app, "third.md", &written)?;
            stays_gone(&mut app)
        });
    }

    // A window with a folder and one with the note alone each have a copy of their own.
    for answer in ["Close", "Keep it"] {
        table.row(format!("deleted, open in two copies, {answer}"), |cx| {
            let mut app = two_notes(AutosaveSetting::Off, cx);
            app.open_apart("note.md");
            app.other_program(Change::Delete("note.md"));
            app.wait(SETTLED);
            app.disk_full(true);
            app.quit();
            asked(&mut app, "deleted somewhere else")?;
            asked(&mut app, "note.md")?;
            if answer == "Keep it" {
                app.disk_full(false);
            }
            app.answer(answer);
            has_gone(&mut app)?;
            if answer == "Keep it" {
                return has_text(&app, "note.md", NOTE);
            }
            stays_gone(&mut app)
        });
    }

    table.row("deleted, open in two copies with other words", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        app.open_apart("note.md");
        let theirs = format!("{LATER}{NOTE}");
        type_on(&mut app, LATER, &theirs)?;
        app.other_program(Change::Delete("note.md"));
        app.wait(SETTLED);
        app.disk_full(true);
        app.quit();
        asked(&mut app, "`note.md` contains unsaved edits")?;
        app.answer("Don't Save");
        asked(&mut app, "deleted somewhere else")?;
        asked(&mut app, "note.md")?;
        app.answer("Cancel");
        app.window(0);
        has_page(&mut app, "note.md", NOTE)?;
        app.window(1);
        has_page(&mut app, "note.md", &theirs)
    });

    table.row("the file went after Don't Save in the first window", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        type_mine(&mut app)?;
        app.open_in_new_window("third.md");
        type_on(&mut app, MINE, &written)?;
        app.window(0);
        app.disk_full(true);
        app.quit();
        asked(&mut app, "note.md")?;
        app.answer("Don't Save");
        asked(&mut app, "third.md")?;
        app.other_program(Change::Delete("note.md"));
        app.answer("Don't Save");
        asked(&mut app, "note.md")?;
        app.answer("Cancel");
        app.window(0);
        has_page(&mut app, "note.md", &format!("{MINE}{NOTE}"))?;
        stays_gone(&mut app)
    });

    table.row("typed after answering in the first window", |cx| {
        let mut app = two_notes_without_drafts(cx);
        type_mine(&mut app)?;
        app.open_in_new_window("third.md");
        type_on(&mut app, MINE, &written)?;
        app.window(0);
        app.quit();
        asked(&mut app, "note.md")?;
        app.answer("Save");
        asked(&mut app, "third.md")?;
        app.window(0);
        let latest = format!("{MINE}{LATER}{NOTE}");
        type_on(&mut app, LATER, &latest)?;
        app.window(1);
        app.answer("Don't Save");
        asked(&mut app, "note.md")?;
        app.answer("Save");
        has_gone(&mut app)?;
        has_text(&app, "note.md", &latest)?;
        has_text(&app, "third.md", THIRD)
    });
}

fn projects_at_quit(table: &mut Table) {
    table.row("two projects in a window, Cancel at the second", |cx| {
        let mut app = two_notes_without_drafts(cx);
        type_mine(&mut app)?;
        app.open_second_project();
        app.type_text(MINE);
        let before = app.all_pages();
        ensure!(
            before.len() == 3
                && before
                    .iter()
                    .filter(|(_, text)| text.starts_with(MINE))
                    .count()
                    == 2,
            "{before:?}"
        );
        app.quit();
        app.answer("Don't Save");
        ensure!(app.is_running() && app.is_asked(), "one question only");
        app.answer("Cancel");
        not_asked(&mut app)?;
        let after = app.all_pages();
        ensure!(after == before, "before {before:?}, after {after:?}");
        app.quit();
        app.answer("Don't Save");
        app.answer("Don't Save");
        has_gone(&mut app)
    });

    table.row(
        "a file goes from the hidden project after its answer",
        |cx| {
            let mut app = two_notes_without_drafts(cx);
            type_mine(&mut app)?;
            app.open_second_project();
            app.type_text(MINE);
            app.open_in_new_window("third.md");
            type_on(&mut app, MINE, &format!("{MINE}{THIRD}"))?;
            app.window(0);
            app.quit();
            app.answer("Don't Save");
            app.answer("Don't Save");
            asked(&mut app, "third.md")?;
            app.other_program(Change::Delete("note.md"));
            app.wait(SETTLED);
            app.answer("Don't Save");
            asked(&mut app, "note.md")?;
            app.answer("Cancel");
            not_asked(&mut app)
        },
    );

    table.row(
        "Quit twice while the question about two notes stands",
        |cx| {
            let mut app = two_notes_without_drafts(cx);
            type_in_both(&mut app)?;
            app.quit();
            asked(&mut app, "following files")?;
            app.quit();
            app.answer("Cancel");
            not_asked(&mut app)
        },
    );

    table.row("the project disconnects while Quit asks to save", |cx| {
        let mut app = two_notes_without_drafts(cx);
        type_mine(&mut app)?;
        app.quit();
        asked(&mut app, "note.md")?;
        app.disconnect();
        app.answer("Save");
        asked(&mut app, "could not be saved")?;
        asked(&mut app, "note.md")?;
        app.answer("Cancel");
        has_page(&mut app, "note.md", &format!("{MINE}{NOTE}"))
    });

    table.row("a project loses its connection after typing", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        type_mine(&mut app)?;
        app.disconnect();
        app.quit();
        asked(&mut app, "note.md")?;
        asked(&mut app, "could not be saved")?;
        app.answer("Cancel");
        has_page(&mut app, "note.md", &format!("{MINE}{NOTE}"))?;
        app.quit();
        asked(&mut app, "note.md")?;
        app.answer("Close Without Saving");
        has_gone(&mut app)
    });
}

/// A project that lost its connection cannot write, so closing a tab or the window asks first.
fn after_a_drop(table: &mut Table) {
    let mine = format!("{MINE}{NOTE}");

    for way in [Way::Tab, Way::Window] {
        table.row(
            format!("typed, the connection drops, {way:?}, Cancel then Close Without Saving"),
            |cx| {
                let mut app = two_notes(AutosaveSetting::Off, cx);
                type_mine(&mut app)?;
                app.disconnect();
                way.go(&mut app);
                asked(&mut app, "could not be saved")?;
                asked(&mut app, "note.md")?;
                app.answer("Cancel");
                not_asked(&mut app)?;
                if way == Way::Tab {
                    has_tabs(&mut app, &["other.md", "note.md"])?;
                }
                has_page(&mut app, "note.md", &mine)?;
                has_text(&app, "note.md", NOTE)?;
                way.go(&mut app);
                asked(&mut app, "could not be saved")?;
                app.answer("Close Without Saving");
                way.has_closed(&mut app)?;
                has_text(&app, "note.md", NOTE)
            },
        );
    }

    table.row(
        "typed in two notes, the connection drops, Everything, Cancel",
        |cx| {
            let mut app = two_notes(AutosaveSetting::Off, cx);
            type_in_both(&mut app)?;
            app.disconnect();
            app.press(keys::EVERYTHING);
            asked(&mut app, "could not be saved")?;
            app.answer("Cancel");
            asked(&mut app, "could not be saved")?;
            app.answer("Cancel");
            not_asked(&mut app)?;
            has_tabs(&mut app, &["other.md", "note.md"])?;
            has_page(&mut app, "note.md", &mine)?;
            has_page(&mut app, "other.md", &format!("{MINE}{OTHER}"))
        },
    );

    table.row("the connection drops while Tab asks to save", |cx| {
        let mut app = two_notes(AutosaveSetting::Off, cx);
        type_mine(&mut app)?;
        app.press(keys::TAB);
        asked(&mut app, "note.md")?;
        app.disconnect();
        app.answer("Save");
        asked(&mut app, "could not be saved")?;
        app.answer("Cancel");
        has_tabs(&mut app, &["other.md", "note.md"])?;
        has_page(&mut app, "note.md", &mine)
    });

    table.row(
        "the connection drops while Tab asks to save, Don't Save",
        |cx| {
            let mut app = two_notes(AutosaveSetting::Off, cx);
            type_mine(&mut app)?;
            app.press(keys::TAB);
            asked(&mut app, "note.md")?;
            app.disconnect();
            app.answer("Don't Save");
            not_asked(&mut app)?;
            has_tabs(&mut app, &["other.md"])?;
            has_text(&app, "note.md", NOTE)
        },
    );

    table.row("the connection drops while Window asks to save", |cx| {
        let mut app = two_notes_without_drafts(cx);
        type_mine(&mut app)?;
        app.press(keys::WINDOW);
        asked(&mut app, "note.md")?;
        app.disconnect();
        app.answer("Save");
        asked(&mut app, "could not be saved")?;
        app.answer("Cancel");
        not_asked(&mut app)?;
        has_tabs(&mut app, &["other.md", "note.md"])?;
        has_page(&mut app, "note.md", &mine)
    });

    table.row(
        "the connection drops while Window asks to save, Don't Save",
        |cx| {
            let mut app = two_notes_without_drafts(cx);
            type_mine(&mut app)?;
            app.press(keys::WINDOW);
            asked(&mut app, "note.md")?;
            app.disconnect();
            app.answer("Don't Save");
            has_gone(&mut app)?;
            has_text(&app, "note.md", NOTE)
        },
    );

    for way in [Way::Tab, Way::Window] {
        table.row(
            format!("typed while {way:?} asks, then the connection drops, Don't Save"),
            |cx| {
                let mut app = if way == Way::Window {
                    two_notes_without_drafts(cx)
                } else {
                    two_notes(AutosaveSetting::Off, cx)
                };
                type_mine(&mut app)?;
                way.go(&mut app);
                asked(&mut app, "note.md")?;
                let latest = format!("{MINE}{LATER}{NOTE}");
                type_on(&mut app, LATER, &latest)?;
                app.disconnect();
                app.answer("Don't Save");
                has_tabs(&mut app, &["other.md", "note.md"])?;
                has_page(&mut app, "note.md", &latest)?;
                files_as_before(&app)
            },
        );
    }

    table.row(
        "the same note in two tabs, the connection drops, Tab",
        |cx| {
            let mut app = two_notes(AutosaveSetting::Off, cx);
            app.press(keys::SPLIT);
            type_mine(&mut app)?;
            app.disconnect();
            app.press(keys::TAB);
            not_asked(&mut app)?;
            has_tabs(&mut app, &["other.md", "note.md"])?;
            has_page(&mut app, "note.md", &mine)
        },
    );
}

/// Until the last answer, even a draft on disk still belongs to the student.
fn drafts_at_quit(table: &mut Table) {
    for end in ["crash", "cancel, then crash", "type, cancel, then crash"] {
        table.row(format!("Don't Save, {end}"), |cx| {
            let mut app = two_notes(AutosaveSetting::Off, cx);
            type_mine(&mut app)?;
            app.open_in_new_window("third.md");
            type_on(&mut app, MINE, &format!("{MINE}{THIRD}"))?;
            app.window(0);
            app.wait(SETTLED);
            app.disk_full(true);
            app.quit();
            asked(&mut app, "note.md")?;
            app.answer("Don't Save");
            asked(&mut app, "third.md")?;
            if end.starts_with("type") {
                type_on(&mut app, LATER, &format!("{MINE}{LATER}{THIRD}"))?;
                app.answer("Don't Save");
                asked(&mut app, "third.md")?;
            }
            if end != "crash" {
                app.answer("Cancel");
                app.disk_full(false);
                app.wait(Duration::from_secs(5));
            } else {
                app.disk_full(false);
            }
            app.crash();
            app.start(Start::Nothing);
            let pages = app.all_pages();
            ensure!(
                pages.contains(&("note.md".into(), format!("{MINE}{NOTE}"))),
                "{pages:?}"
            );
            Ok(())
        });
    }
}

/// The folder in one window, and `note.md` by itself in another, in front, with something typed.
fn type_in_own_window(mut app: App) -> Result<App> {
    app.start(Start::Folder);
    app.open_in_new_window("note.md");
    type_mine(&mut app)?;
    Ok(app)
}

/// `note.md` by itself in the only window, with something typed.
fn type_in_only_window(mut app: App) -> Result<App> {
    app.start(Start::File);
    type_mine(&mut app)?;
    Ok(app)
}

fn has_windows(app: &App, wanted: usize) -> Result<()> {
    let count = app.window_count();
    ensure!(count == wanted, "there are {count} windows, not {wanted}");
    Ok(())
}

fn words_are_on_a_page(app: &mut App) -> Result<()> {
    let mine = format!("{MINE}{NOTE}");
    let pages = app.all_pages();
    ensure!(
        pages
            .iter()
            .any(|(name, text)| name == "note.md" && *text == mine),
        "no page has the words, only {pages:?}"
    );
    Ok(())
}

/// Nothing was asked and the program is gone. Started again by itself, it has the words on a page.
fn comes_back(app: &mut App) -> Result<()> {
    has_gone(app)?;
    app.start(Start::Nothing);
    words_are_on_a_page(app)
}

/// Rule 8 and "unsaved words belong to the note": closing or replacing the window of one note
/// asks, as it does not come back.
fn one_note_closed(table: &mut Table) {
    let mine = format!("{MINE}{NOTE}");
    table.row("typed, a note alone beside the folder, Window", |cx| {
        let mut app = type_in_own_window(folder(AutosaveSetting::Off, cx))?;
        app.press(keys::WINDOW);
        has_windows(&app, 2)?;
        asked(&mut app, "note.md")?;
        app.answer("Cancel");
        has_windows(&app, 2)?;
        has_page(&mut app, "note.md", &mine)?;
        app.press(keys::WINDOW);
        has_windows(&app, 2)?;
        asked(&mut app, "note.md")?;
        app.answer("Don't Save");
        has_windows(&app, 1)?;
        app.window(0);
        has_text(&app, "note.md", NOTE)?;
        nothing_kept(&mut app)?;
        app.open_in_new_window("note.md");
        has_page(&mut app, "note.md", NOTE)
    });
    table.row(
        "typed, a note alone beside the folder, Window, Save",
        |cx| {
            let mut app = type_in_own_window(folder(AutosaveSetting::Off, cx))?;
            app.press(keys::WINDOW);
            has_windows(&app, 2)?;
            asked(&mut app, "note.md")?;
            app.answer("Save");
            has_windows(&app, 1)?;
            has_text(&app, "note.md", &mine)
        },
    );
    table.row(
        "saving itself, a note alone beside the folder, Window",
        |cx| {
            let mut app = type_in_own_window(folder(after_a_delay(), cx))?;
            app.press(keys::WINDOW);
            has_windows(&app, 1)?;
            app.window(0);
            not_asked(&mut app)?;
            has_text(&app, "note.md", &mine)
        },
    );
    table.row(
        "changed elsewhere, a note alone beside the folder, Window",
        |cx| {
            let mut app = type_in_own_window(folder(after_a_delay(), cx))?;
            app.other_program(Change::Write("note.md", THEIRS));
            app.press(keys::WINDOW);
            has_windows(&app, 2)?;
            ensure!(app.is_asked(), "nothing was asked");
            has_text(&app, "note.md", THEIRS)
        },
    );
    table.row(
        "a note alone beside the folder, deleted elsewhere, Window",
        |cx| {
            let mut app = folder(AutosaveSetting::Off, cx);
            app.start(Start::Folder);
            app.open_in_new_window("note.md");
            app.other_program(Change::Delete("note.md"));
            app.wait(SETTLED);
            app.press(keys::WINDOW);
            has_windows(&app, 2)?;
            asked(&mut app, "deleted somewhere else")
        },
    );
    table.row(
        "a new and a typed note, no drafts, Window, Discard all",
        |cx| {
            let mut app = two_notes_without_drafts(cx);
            type_mine(&mut app)?;
            app.open("new.md");
            type_on(&mut app, MINE, MINE)?;
            app.press(keys::WINDOW);
            asked(&mut app, "new.md")?;
            app.answer("Discard all");
            has_gone(&mut app)?;
            ensure!(!app.has_file("new.md"), "the discarded page was written");
            has_text(&app, "note.md", NOTE)
        },
    );
    table.row(
        "saving itself to a slow disk, and a page without a file, Window",
        |cx| {
            let mut app = folder(after_a_delay(), cx);
            app.keep_no_drafts();
            app.start(Start::Folder);
            app.open("note.md");
            type_mine(&mut app)?;
            app.saving_takes(SLOW);
            app.press(keys::NEW_PAGE);
            app.type_text(LATER);
            app.press(keys::WINDOW);
            app.wait(SLOW / 2);
            not_asked(&mut app)?;
            app.wait(SLOW);
            ensure!(app.is_asked(), "nothing was asked");
            has_text(&app, "note.md", &mine)
        },
    );
    table.row(
        "saved by hand to a slow disk, and closed before it is there",
        |cx| {
            let mut app = two_notes_without_drafts(cx);
            type_mine(&mut app)?;
            app.saving_takes(SLOW);
            app.press(keys::SAVE);
            app.press(keys::WINDOW);
            app.wait(SLOW * 3 / 4);
            not_asked(&mut app)?;
            app.wait(SLOW);
            has_gone(&mut app)?;
            has_text(&app, "note.md", &mine)
        },
    );
    table.row("typed, a folder window beside another, Window", |cx| {
        let mut app = folder(AutosaveSetting::Off, cx);
        app.start(Start::Folder);
        app.open("note.md");
        type_mine(&mut app)?;
        app.open_in_new_window("other.md");
        app.window(0);
        app.press(keys::WINDOW);
        has_windows(&app, 1)?;
        app.window(0);
        not_asked(&mut app)?;
        app.open_in_new_window("");
        has_page(&mut app, "note.md", &mine)
    });
    table.row("typed, a note alone, the folder in its place", |cx| {
        let mut app = folder(AutosaveSetting::Off, cx);
        app.turn_ai_off();
        let mut app = type_in_only_window(app)?;
        app.open_folder_here();
        asked(&mut app, "note.md")?;
        app.answer("Cancel");
        has_page(&mut app, "note.md", &mine)
    });
}

/// Leaving the program asks only about what will not be on a page at the next start.
fn one_note_left(table: &mut Table) {
    let mine = format!("{MINE}{NOTE}");
    for (name, later) in [
        ("typed in two windows of one note, Quit", Some(LATER)),
        ("typed in one of two windows of one note, Quit", None),
    ] {
        table.row(name, |cx| {
            let mut app = type_in_own_window(folder(AutosaveSetting::Off, cx))?;
            app.wait(SETTLED);
            app.open_in_new_window("note.md");
            if let Some(later) = later {
                app.type_text(later);
            }
            app.quit();
            asked(&mut app, "note.md")
        });
    }
    table.row("two windows of one folder opened at once, Quit", |cx| {
        let mut app = folder(AutosaveSetting::Off, cx);
        app.start(Start::Folder);
        app.open("note.md");
        app.open_in_new_window("");
        app.open("other.md");
        has_windows(&app, 2)?;
        app.window(0);
        type_mine(&mut app)?;
        app.window(1);
        type_on(&mut app, LATER, &format!("{LATER}{OTHER}"))?;
        app.quit();
        asked(&mut app, "other.md")?;
        app.answer("Cancel");
        words_are_on_a_page(&mut app)
    });
    table.row("typed, two notes alone in one window, Quit", |cx| {
        let mut app = type_in_only_window(folder(AutosaveSetting::Off, cx))?;
        app.open_here("other.md");
        type_on(&mut app, MINE, &format!("{MINE}{OTHER}"))?;
        app.quit();
        asked(&mut app, "note.md")?;
        app.answer("Don't Save");
        has_gone(&mut app)?;
        app.start(Start::Nothing);
        has_page(&mut app, "other.md", &format!("{MINE}{OTHER}"))
    });
    table.row(
        "typed, a note alone, Quit, and the look for its words fails",
        |cx| {
            let mut app = type_in_own_window(folder(AutosaveSetting::Off, cx))?;
            app.quit();
            has_gone(&mut app)?;
            app.break_the_look_for_unsaved_text();
            app.start(Start::Nothing);
            has_windows(&app, 2)
        },
    );
    for (restores, name) in [
        (
            RestoreOnStartupBehavior::EmptyTab,
            "typed, a note alone, Quit, then nothing is to be restored",
        ),
        (
            RestoreOnStartupBehavior::LastWorkspace,
            "typed, a note alone, Quit, then only the last window is to be restored",
        ),
    ] {
        table.row(name, |cx| {
            // The window of the folder is the newer one.
            let mut app = type_in_only_window(folder(AutosaveSetting::Off, cx))?;
            app.open_in_new_window("");
            app.quit();
            has_gone(&mut app)?;
            app.restore_at_start(restores);
            app.start(Start::Nothing);
            words_are_on_a_page(&mut app)
        });
    }
    table.row("typed, a note alone and the only window, Window", |cx| {
        let mut app = type_in_only_window(folder(AutosaveSetting::Off, cx))?;
        app.press(keys::WINDOW);
        comes_back(&mut app)?;
        has_text(&app, "note.md", NOTE)
    });
    table.row("typed, a note alone beside the folder, Quit", |cx| {
        let mut app = type_in_own_window(folder(AutosaveSetting::Off, cx))?;
        app.quit();
        comes_back(&mut app)?;
        has_text(&app, "note.md", NOTE)
    });
    table.row("typed, a note alone beside the folder, crash", |cx| {
        let mut app = type_in_own_window(folder(AutosaveSetting::Off, cx))?;
        app.wait(SETTLED);
        app.crash();
        comes_back(&mut app)?;
        has_text(&app, "note.md", NOTE)
    });
    table.row("typed, a note alone, deleted while closed, Quit", |cx| {
        let mut app = type_in_own_window(folder(AutosaveSetting::Off, cx))?;
        app.quit();
        has_gone(&mut app)?;
        app.other_program(Change::Delete("note.md"));
        comes_back(&mut app)?;
        ensure!(!app.has_file("note.md"), "the file was made again");
        Ok(())
    });
    for (restores, name) in [
        (
            RestoreOnStartupBehavior::EmptyTab,
            "nothing restored at the start",
        ),
        (
            RestoreOnStartupBehavior::LastWorkspace,
            "only the last window restored",
        ),
    ] {
        table.row(format!("typed, a note alone, Quit, {name}"), |cx| {
            let mut app = folder(AutosaveSetting::Off, cx);
            app.restore_at_start(restores);
            let mut app = type_in_own_window(app)?;
            app.quit();
            asked(&mut app, "note.md")?;
            app.answer("Cancel");
            has_page(&mut app, "note.md", &mine)
        });
    }
    table.row(
        "typed, a folder window, Quit, nothing restored at the start",
        |cx| {
            let mut app = folder(AutosaveSetting::Off, cx);
            app.restore_at_start(RestoreOnStartupBehavior::EmptyTab);
            app.start(Start::Folder);
            app.open("note.md");
            type_mine(&mut app)?;
            app.quit();
            has_gone(&mut app)?;
            app.start(Start::Folder);
            has_page(&mut app, "note.md", &mine)
        },
    );
    table.row(
        "typed, a note alone, the folder added to its window, Quit",
        |cx| {
            let mut app = type_in_only_window(folder(AutosaveSetting::Off, cx))?;
            app.open("");
            has_windows(&app, 1)?;
            app.quit();
            asked(&mut app, "note.md")?;
            app.answer("Cancel");
            words_are_on_a_page(&mut app)
        },
    );
    table.row(
        "typed, a note alone, crash, nothing restored at the start",
        |cx| {
            let mut app = folder(AutosaveSetting::Off, cx);
            app.restore_at_start(RestoreOnStartupBehavior::EmptyTab);
            let mut app = type_in_own_window(app)?;
            app.wait(SETTLED);
            app.crash();
            comes_back(&mut app)
        },
    );
}
