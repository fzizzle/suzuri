//! A window with the note alone follows its file: what is typed goes into the file, whatever its
//! name is by now. If the file is gone it says so, the words stay, and closing asks. All that as in
//! a window with the folder.

use super::super::{
    ways_to_lose::pass_time,
    *,
};
use super::program::{App, Change, Start};
use anyhow::ensure;

const NOTE: &str = "The beam holds.\n";
const MINE: &str = "Mine. ";
const LATER: &str = "Later. ";
/// Longer than it takes to see that a file has another name or is gone.
const SEEN: Duration = Duration::from_secs(6);

/// Says all that does not hold.
fn check(rows: impl IntoIterator<Item = (String, Result<()>)>) {
    let faults = rows
        .into_iter()
        .filter_map(|(name, row)| Some(format!("{name}: {:#}", row.err()?)))
        .collect::<Vec<_>>();
    assert!(faults.is_empty(), "\n{}\n", faults.join("\n"));
}

/// The windows, and how often the note was saved in each: every time that makes a new file, which
/// comes in the place of the old one.
const WINDOWS: [(&str, Start, usize); 4] = [
    ("the folder, saved twice", Start::Folder, 2),
    ("the note alone, never saved", Start::File, 0),
    ("the note alone, saved once", Start::File, 1),
    ("the note alone, saved twice", Start::File, 2),
];

fn note_in(start: Start, autosave: AutosaveSetting, cx: &TestAppContext) -> App {
    let mut app = App::new(json!({ "note.md": NOTE }), autosave, cx);
    app.start(start);
    app.open("note.md");
    app
}

fn after_a_delay() -> AutosaveSetting {
    AutosaveSetting::AfterDelay {
        milliseconds: settings::DelayMs(1000),
    }
}

/// Goes on where the cursor is, at first the start of the note. Gives the text of the page.
fn type_and_save(app: &mut App, words: &str, by_hand: bool) -> Result<String> {
    let before = app.page();
    app.type_text(words);
    if by_hand {
        app.press("secondary-s");
    }
    app.wait(SETTLED);
    let page = app.page();
    ensure!(
        page.len() == before.len() + words.len() && page.contains(words),
        "typed {words:?} on {before:?}, the page has {page:?}"
    );
    Ok(page)
}

fn is_in(app: &mut App, name: &str, text: &str) -> Result<()> {
    let page = app.page_of(name);
    ensure!(
        page.as_deref() == Some(text),
        "the page of {name} has {page:?}, not {text:?}, tabs {:?}",
        app.tabs()
    );
    ensure!(app.has_file(name), "there is no {name}");
    let file = app.file(name);
    ensure!(file == text, "{name} has {file:?}, not {text:?}");
    ensure!(
        !app.shows("suzuri-not-being-saved"),
        "it says that it is not saved"
    );
    Ok(())
}

fn renamed(start: Start, saves: usize, by_hand: bool, cx: &TestAppContext) -> Result<()> {
    let autosave = if by_hand {
        AutosaveSetting::Off
    } else {
        after_a_delay()
    };
    let mut app = note_in(start, autosave, cx);
    let mut text = NOTE.to_string();
    for _ in 0..saves {
        text = type_and_save(&mut app, MINE, by_hand)?;
    }
    // The second time after a save under the new name.
    for (old, new) in [("note.md", "new.md"), ("new.md", "third.md")] {
        app.other_program(Change::Rename(old, new));
        app.wait(SEEN);
        is_in(&mut app, new, &text)?;
        text = type_and_save(&mut app, LATER, by_hand)?;
        is_in(&mut app, new, &text)?;
        ensure!(!app.has_file(old), "{old} is there again");
    }
    Ok(())
}

const BOOK_NOTE: &str = "Book/Part/note.md";
const CLOSED: &str = "Book/Part/closed.md";

fn book(saves: AutosaveSetting, cx: &TestAppContext) -> App {
    let notes = json!({
        "Book": {"Part": {"note.md": NOTE, "note.study": "{}", "closed.md": "Closed."}},
        "Other": {}
    });
    let mut app = App::new(notes, saves, cx);
    app.keep_older(BOOK_NOTE, "Before.");
    app.keep_older(CLOSED, "Earlier.");
    app.start(Start::Folder);
    app.open(BOOK_NOTE);
    app.wait(SETTLED);
    app
}

#[gpui::test]
fn a_new_name_elsewhere_is_followed(cx: &mut TestAppContext) {
    let mut rows = Vec::new();
    for by_hand in [false, true] {
        for (window, start, saves) in WINDOWS {
            let how = if by_hand { "by hand" } else { "by itself" };
            rows.push((
                format!("{window} {how}"),
                renamed(start, saves, by_hand, cx),
            ));
        }
    }
    for (from, to) in [
        ("Book", "Tome"),
        (BOOK_NOTE, "new.md"),
        (CLOSED, "other.md"),
    ] {
        for typed in [true, false] {
            let row = || -> Result<()> {
                let mut app = book(after_a_delay(), cx);
                if typed {
                    app.type_text(MINE);
                }
                app.hold_news(true);
                app.other_program(Change::Rename(from, to));
                app.send_one_change();
                app.wait(Duration::from_millis(180));
                app.hold_news(false);
                app.wait(SEEN);
                if !typed {
                    app.type_text(MINE);
                    app.wait(SETTLED);
                }
                let new = BOOK_NOTE.replacen(from, to, 1);
                ensure!(app.file(&new) == format!("{MINE}{NOTE}"), "autosave failed");
                for (old, words) in [(BOOK_NOTE, "Before."), (CLOSED, "Earlier.")] {
                    let name = old.replacen(from, to, 1);
                    let versions = app.put_aside(&name);
                    ensure!(
                        versions
                            .iter()
                            .any(|(left, _, text)| !left && text == words),
                        "{name} has {versions:?}"
                    );
                    if name != old {
                        ensure!(app.kept(old).is_empty(), "versions left at {old}");
                    }
                }
                let text = type_and_save(&mut app, LATER, true)?;
                ensure!(app.file(&new) == text, "save by hand failed");
                Ok(())
            };
            rows.push((
                format!("{from} to {to} in two reports, typed before: {typed}"),
                row(),
            ));
        }
    }
    let reused = || -> Result<()> {
        let mut app = book(after_a_delay(), cx);
        let number = app.file_number(CLOSED);
        app.hold_news(true);
        app.other_program(Change::Rename(CLOSED, "other.md"));
        app.send_one_change();
        app.wait(SETTLED);
        // Model a recycled file number: the second report has new text and a new date.
        app.other_program(Change::Write("other.md", "Another note."));
        ensure!(app.file_number("other.md") == number, "file number changed");
        app.hold_news(false);
        app.wait(SEEN);
        ensure!(
            app.kept("other.md").is_empty(),
            "another note took the history"
        );
        ensure!(app.kept(CLOSED) == ["Earlier."], "history lost");
        Ok(())
    };
    rows.push(("file number used again".into(), reused()));
    check(rows);
}

/// The project refreshes the names itself. The disk can report the same move later,
/// or report the old name gone before it sends the new one.
#[gpui::test]
fn a_new_name_here_is_followed(cx: &mut TestAppContext) {
    let mut rows = Vec::new();
    let (old, closed) = (BOOK_NOTE, CLOSED);
    for (from, to, new) in [
        (old, "Book/Part/new.md", "Book/Part/new.md"),
        (old, "Book/Part/Note.md", "Book/Part/Note.md"),
        ("Book", "Tome", "Tome/Part/note.md"),
        ("Book", "book", "book/Part/note.md"),
        ("Book/Part", "Book/Next", "Book/Next/note.md"),
        (old, "Other/note.md", "Other/note.md"),
        ("Book", "Other/Book", "Other/Book/Part/note.md"),
    ] {
        for (news, by_hand) in [("together", true), ("apart", false), ("late", false)] {
            let row = || -> Result<()> {
                let saves = if by_hand {
                    AutosaveSetting::Off
                } else {
                    after_a_delay()
                };
                let mut app = book(saves, cx);
                app.type_text(MINE);
                // Autosave falls halfway between the two reports of the move.
                if news == "apart" {
                    app.wait(AUTOSAVE_DELAY - Duration::from_millis(15));
                }
                app.hold_news(news != "together");
                app.rename_here(from, to)?;
                let text = format!("{MINE}{NOTE}");
                if news == "apart" {
                    app.send_one_change();
                    app.wait(Duration::from_millis(30));
                    ensure!(app.file(new) == text, "autosave missed the move");
                    app.hold_news(false);
                }
                if by_hand {
                    app.wait(SETTLED);
                    app.press("secondary-s");
                }
                app.wait(SETTLED);
                ensure!(
                    app.page() == text && app.file(new) == text,
                    "not saved: {:?}",
                    app.file(new)
                );
                app.hold_news(false);
                app.wait(SEEN);
                ensure!(!app.has_file(old), "old file came back");
                let list = new.replace(".md", ".study");
                ensure!(app.has_file(&list), "the list of names stayed behind");
                ensure!(app.kept(old).is_empty(), "versions left behind");
                ensure!(
                    app.kept(new).iter().filter(|v| *v == "Before.").count() == 1,
                    "wrong versions: {:?}",
                    app.kept(new)
                );
                let other = closed.replacen(from, to, 1);
                ensure!(
                    app.kept(&other) == ["Earlier."],
                    "closed note lost its versions"
                );
                let text = type_and_save(&mut app, LATER, by_hand)?;
                ensure!(app.file(new) == text, "later save failed");
                Ok(())
            };
            rows.push((format!("{from} to {to}, news {news}"), row()));
        }
    }
    let undo = || -> Result<()> {
        let mut app = book(after_a_delay(), cx);
        app.rename_here("Book", "Tome")?;
        app.wait(Duration::from_secs(1));
        app.rename_here("Tome", "Book")?;
        app.wait(SEEN);
        let versions = app.put_aside(closed);
        ensure!(
            versions == [(false, Some(suzuri_kept::Why::GaveWay), "Earlier.".into())],
            "the closed note has {versions:?}"
        );
        ensure!(
            app.kept("Tome/Part/closed.md").is_empty(),
            "versions left behind"
        );
        Ok(())
    };
    rows.push((
        "folder renamed and taken back after a second".into(),
        undo(),
    ));
    check(rows);
}

fn closing_asks(app: &mut App, words: &str) -> Result<()> {
    app.press("secondary-w");
    let question = app.question().unwrap_or_default();
    ensure!(
        question.contains(words),
        "asked {question:?}, not {words:?}"
    );
    app.answer("Cancel");
    Ok(())
}

fn deleted(start: Start, saves: usize, cx: &TestAppContext) -> Result<()> {
    let mut app = note_in(start, after_a_delay(), cx);
    for _ in 0..saves {
        type_and_save(&mut app, MINE, false)?;
    }
    // The second time after it was made again here.
    for time in ["first", "second"] {
        app.other_program(Change::Delete("note.md"));
        app.wait(SEEN);
        ensure!(app.shows("deleted-elsewhere"), "{time}: it does not say so");
        closing_asks(&mut app, "deleted somewhere else")?;
        let text = type_and_save(&mut app, LATER, false)?;
        ensure!(!app.has_file("note.md"), "{time}: made again unasked");
        ensure!(
            app.shows("suzuri-not-being-saved"),
            "{time}: it does not say that nothing is saved"
        );
        closing_asks(&mut app, "unsaved edits")?;
        app.press("secondary-s");
        app.wait(SETTLED);
        is_in(&mut app, "note.md", &text)?;
    }
    Ok(())
}

#[gpui::test]
fn a_file_deleted_elsewhere_is_told_of(cx: &mut TestAppContext) {
    check(WINDOWS.map(|(window, start, saves)| (window.into(), deleted(start, saves, cx))));
}

/// Only a bin of the system is one. A folder of that name can be the student's own.
#[gpui::test]
fn a_folder_called_trash_is_a_folder(cx: &mut TestAppContext) {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let data = data.unwrap_or_else(|| util::paths::home_dir().join(".local/share"));
    let bin_of_home = if cfg!(target_os = "macos") {
        util::paths::home_dir().join(".Trash")
    } else {
        data.join("Trash/files")
    };
    check(
        [
            ("Trash", false),
            (".Trash", false),
            (".Trash-work/files", false),
            ("$Recycle.Bin", false),
            (".Trashes/501", false),
            (bin_of_home.to_str().expect("a plain name"), true),
            ("/media/stick/.Trash-1000/files", true),
            ("/media/stick/.Trash/1000/files", true),
            ("/Volumes/Stick/.Trashes/501", true),
        ]
        .map(|(folder, is_bin)| {
            let row = || {
                let mut app = note_in(Start::File, after_a_delay(), cx);
                let [name, new] = ["note.md", "new.md"].map(|name| format!("{folder}/{name}"));
                app.other_program(Change::Rename("note.md", &name));
                app.wait(SEEN);
                if is_bin {
                    ensure!(app.shows("deleted-elsewhere"), "it does not say so");
                    type_and_save(&mut app, LATER, false)?;
                    let file = app.file(&name);
                    ensure!(file == NOTE, "the file in the bin has {file:?}");
                    return Ok(());
                }
                app.other_program(Change::Rename(&name, &new));
                app.wait(SEEN);
                let text = type_and_save(&mut app, LATER, false)?;
                let file = app.file(&new);
                ensure!(file == text, "{new} has {file:?}, not {text:?}");
                ensure!(
                    !app.shows("deleted-elsewhere"),
                    "it says that it is deleted"
                );
                Ok(())
            };
            (folder.to_string(), row())
        }),
    );
}

/// The same with real files, whose handles and events a fake disk has only in part.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[gpui::test]
async fn real_files_are_followed_too(cx: &mut TestAppContext) {
    use std::fs;

    /// What another program does with the note.
    #[derive(Clone, Copy, Debug)]
    enum Does {
        Rename,
        Delete,
        Write,
        /// As a sync program does it.
        PutANewOneInItsPlace,
        PutInTrash,
        DeleteAndPutBack,
    }

    async fn until(
        cx: &mut VisualTestContext,
        is_so: impl Fn(&mut VisualTestContext) -> bool,
    ) -> bool {
        for _ in 0..200 {
            wait(Duration::from_millis(100), cx);
            if is_so(cx) {
                return true;
            }
            pass_time(cx).await;
        }
        false
    }

    init_test(cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({ ".Trash-1000": { "files": {} } }));
    let trash = folder.path().join(".Trash-1000/files/note.md");
    let _kept = keep_elsewhere(cx);
    let real_fs = RealFs::new(None, cx.executor());
    let mut faults = Vec::new();
    for saves in 0..=2 {
        for does in [
            Does::Rename,
            Does::Delete,
            Does::Write,
            Does::PutANewOneInItsPlace,
            Does::PutInTrash,
            Does::DeleteAndPutBack,
        ] {
            let row = format!("saved {saves} times, {does:?}");
            let note = folder.path().join(format!("{row}.md"));
            let new = folder.path().join(format!("{row} new.md"));
            fs::write(&note, NOTE).unwrap();
            let (workspace, editor, mut cx) = open_window(real_fs.clone(), &note, "", cx).await;
            let cx = &mut cx;
            let mut last = "The beam".to_string();
            for save in 0..saves {
                let words = format!("Beam {save}");
                write(&editor, &last, &words, cx);
                // The file has the words a moment before the page knows of it.
                let is_saved = until(cx, |cx| {
                    let is_unsaved = editor.read_with(cx, |editor, cx| editor.is_dirty(cx));
                    !is_unsaved && fs::read_to_string(&note).unwrap().contains(&words)
                });
                assert!(is_saved.await, "{row}: not saved");
                last = words;
            }
            let theirs = format!("{NOTE}\nTheirs.\n").replace("The beam", &last);
            match does {
                Does::Rename => fs::rename(&note, &new).unwrap(),
                Does::Delete | Does::DeleteAndPutBack => fs::remove_file(&note).unwrap(),
                Does::PutInTrash => fs::rename(&note, &trash).unwrap(),
                Does::Write => fs::write(&note, &theirs).unwrap(),
                Does::PutANewOneInItsPlace => {
                    fs::write(&new, &theirs).unwrap();
                    fs::rename(&new, &note).unwrap();
                }
            }
            if !matches!(does, Does::Write | Does::PutANewOneInItsPlace) {
                // Longer than it takes to look for the file again.
                for _ in 0..70 {
                    wait(Duration::from_millis(100), cx);
                    pass_time(cx).await;
                }
                if matches!(does, Does::DeleteAndPutBack) {
                    fs::write(&note, &theirs).unwrap();
                } else {
                    write(&editor, &last, "Later", cx);
                }
            }
            let is_right = until(cx, |cx| match does {
                Does::Rename => {
                    let page = page(&editor, cx);
                    page.contains("Later") && fs::read_to_string(&new).unwrap() == page
                }
                Does::Delete | Does::PutInTrash => {
                    let is_there = page(&editor, cx).contains("Later");
                    is_there && is_told(&workspace, &editor, cx) && !note.exists()
                }
                Does::Write | Does::PutANewOneInItsPlace | Does::DeleteAndPutBack => {
                    page(&editor, cx) == theirs
                }
            });
            if !is_right.await {
                faults.push(row);
            }
        }
    }
    assert_eq!(faults, Vec::<String>::new());
}
