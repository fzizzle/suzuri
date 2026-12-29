//! What is taken back while the note is being saved stays taken back. Until the save has ended, the
//! page that was brought back to the text of the save before differs from what the file gets, so it
//! is not one that follows its file. Nor is the file of a save that runs, or of one that stopped
//! halfway, taken for another program's work. One save at a time writes into a file, and the next
//! looks at it again before it does.

use super::*;
use fs::Fs as _;
use std::path::Path;
use util::rel_path::rel_path;

/// The disk is busy for so long that one can act while a save is under way.
const SLOW: Duration = Duration::from_millis(800);
/// Longer than a close waits for a save that runs.
const LONG: Duration = Duration::from_secs(30);

const NOTE: &str = path!("/notes/note.md");
const NEW_NOTE: &str = path!("/notes/Blue.md");
/// Not a note: its save writes into the file itself.
const BEAM: &str = path!("/notes/beam.txt");
const BEAMS: &str = "Rods carry tension.\nAfter it comes more.\n";

/// By hand only with Ctrl+S, else also by itself after a second without a key.
fn set_saving(by_hand: bool, cx: &mut TestAppContext) {
    let autosave = match by_hand {
        true => settings::AutosaveSetting::Off,
        false => settings::AutosaveSetting::AfterDelay {
            milliseconds: settings::DelayMs(1000),
        },
    };
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(autosave);
                // As the app is set for Markdown. A save that trims the space behind a new name
                // is another matter.
                let languages = &mut settings.project.all_languages.defaults;
                languages.remove_trailing_whitespace_on_save = Some(false);
            });
        });
    });
}

fn on_disk(desk: &Desk, path: &str) -> String {
    let bytes = desk.fs.read_file_sync(path).unwrap_or_default();
    String::from_utf8(bytes).unwrap()
}

/// Nine seconds, and a look.
fn settle(desk: &mut Desk) {
    wait(Duration::from_secs(9), &desk.cx);
    desk.pause(200);
}

fn is_unsaved(desk: &Desk) -> bool {
    desk.editor.read_with(&desk.cx, |editor, cx| {
        editor.buffer().read(cx).read(cx).is_dirty()
    })
}

fn is_being_saved(desk: &Desk) -> bool {
    desk.editor.read_with(&desk.cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().unwrap();
        buffer.read(cx).is_being_saved()
    })
}

/// Saves what was just typed, and leaves the disk busy with it.
fn begin_save(desk: &mut Desk, by_hand: bool) {
    begin_save_that_takes(desk, by_hand, SLOW);
}

fn begin_save_that_takes(desk: &mut Desk, by_hand: bool, flushing: Duration) {
    desk.fs.set_flushing_takes(flushing);
    if by_hand {
        desk.one_key("ctrl-s");
        desk.pause(200);
    } else {
        desk.pause(1300);
    }
    assert!(is_being_saved(desk), "not inside the save");
}

/// Goes on until the file has `text`, which is before the save has ended.
fn until_in_the_file(desk: &mut Desk, path: &str, text: &str) {
    while on_disk(desk, path) != text {
        if !desk.cx.dispatcher.tick(false) {
            assert!(desk.cx.dispatcher.advance_clock_to_next_timer());
        }
    }
    assert!(is_being_saved(desk), "the save has ended");
}

/// What a save that failed says, when it was asked for by hand.
fn hear_of_the_failure(desk: &mut Desk) {
    if desk.cx.has_pending_prompt() {
        desk.cx.simulate_prompt_answer("OK");
        desk.pause(200);
    }
}

/// The note or the other file, with the cursor behind "After", and what it has.
async fn open_text(path: &'static str, cx: &mut TestAppContext) -> (Desk, &'static str) {
    let (mut desk, text) = if path == NOTE {
        (open(FIELDS, cx).await, FIELDS)
    } else {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(path!("/notes"), json!({ "beam.txt": BEAMS }))
            .await;
        let mut desk = Desk::undrawn(fs, path!("/notes"), "beam.txt", cx).await;
        desk.cx.update(|window, _| window.activate_window());
        desk.pause(300);
        (desk, BEAMS)
    };
    let at = text.find("After").unwrap() + "After".len();
    desk.select(&[at..at]);
    (desk, text)
}

impl Desk {
    fn close_window(&mut self) {
        self.cx.update(|window, _| window.remove_window());
        self.cx.run_until_parked();
    }

    fn tabs(&self) -> usize {
        self.workspace
            .read_with(&self.cx, |workspace, cx| workspace.items(cx).count())
    }

    fn has_conflict(&self) -> bool {
        self.editor.read_with(&self.cx, |editor, cx| {
            editor.buffer().read(cx).read(cx).has_conflict()
        })
    }

    /// Whether a question is up, and whether it is about a change from somewhere else.
    fn asks_of_outside(&self) -> Option<bool> {
        self.cx
            .pending_prompt()
            .map(|(message, _)| message.contains("somewhere else"))
    }

    /// Saves the page as an agent's edit or a change of line endings does: without a look first.
    fn save_without_looking(&mut self) -> gpui::Task<gpui::Result<()>> {
        let project = self
            .workspace
            .read_with(&self.cx, |workspace, _| workspace.project().clone());
        let buffer = self.editor.read_with(&self.cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().unwrap()
        });
        project.update(&mut self.cx, |project, cx| project.save_buffer(buffer, cx))
    }

    /// Saves the page under this name, as one that picks it in "Save as" does.
    fn save_as(&mut self, name: &str) {
        let project = self
            .workspace
            .read_with(&self.cx, |workspace, _| workspace.project().clone());
        let buffer = self.editor.read_with(&self.cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().unwrap()
        });
        project
            .update(&mut self.cx, |project, cx| {
                let worktree = project.worktrees(cx).next().unwrap().read(cx).id();
                let path = (worktree, rel_path(name)).into();
                project.save_buffer_as(buffer, path, cx)
            })
            .detach();
    }
}

#[derive(Default)]
struct Faults(Vec<String>);

impl Faults {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, row: &str, what: &str, is: T, wanted: T) {
        if is != wanted {
            self.0
                .push(format!("{row}: {what} is {is:?}, not {wanted:?}"));
        }
    }

    /// The page is `wanted`. By itself the file gets it with the next try; by hand the page says
    /// that it is unsaved, and the next Ctrl+S writes it. Nobody else has written, so nothing is
    /// asked.
    fn check_kept_whole(&mut self, row: &str, desk: &mut Desk, by_hand: bool, wanted: &str) {
        self.check(row, "the page", desk.look().text.as_str(), wanted);
        self.check(row, "unsaved", is_unsaved(desk), by_hand);
        if !by_hand {
            self.check(row, "the file", on_disk(desk, BEAM).as_str(), wanted);
        }
        desk.one_key("ctrl-s");
        desk.pause(200);
        self.check(row, "a question at Ctrl+S", desk.asks_of_outside(), None);
        if desk.cx.has_pending_prompt() {
            desk.cx.simulate_prompt_answer("Keep this one");
        }
        settle(desk);
        self.check(
            row,
            "the page after Ctrl+S",
            desk.look().text.as_str(),
            wanted,
        );
        self.check(
            row,
            "the file after Ctrl+S",
            on_disk(desk, BEAM).as_str(),
            wanted,
        );
        self.check(row, "unsaved after Ctrl+S", is_unsaved(desk), false);
    }

    /// The page is `wanted`, and by itself the file gets it. Without that the page says that it is
    /// unsaved, and the next Ctrl+S writes it.
    fn check_taken_back(
        &mut self,
        row: &str,
        desk: &mut Desk,
        by_hand: bool,
        (path, wanted, saved): (&str, &str, &str),
    ) {
        settle(desk);
        self.check(row, "the page", desk.look().text.as_str(), wanted);
        self.check(row, "unsaved", is_unsaved(desk), by_hand);
        let in_the_file = if by_hand { saved } else { wanted };
        self.check(row, "the file", on_disk(desk, path).as_str(), in_the_file);
        if by_hand {
            desk.fs.set_flushing_takes(SLOW);
            desk.one_key("ctrl-s");
            desk.pause(3000);
            self.check(
                row,
                "the file after Ctrl+S",
                on_disk(desk, path).as_str(),
                wanted,
            );
        }
        self.check(row, "a question", desk.cx.has_pending_prompt(), false);
    }
}

#[gpui::test]
async fn what_is_taken_back_during_a_save_stays_taken_back(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    for by_hand in [true, false] {
        set_saving(by_hand, cx);
        let how = if by_hand { "by hand" } else { "by itself" };

        // A letter and Backspace, also on a disk that takes longer than the next save waits.
        for (path, flushing) in [(NOTE, SLOW), (NOTE, Duration::from_secs(8)), (BEAM, SLOW)] {
            let row = format!("a letter, {how}, {path}, {flushing:?}");
            let (mut desk, whole) = open_text(path, cx).await;
            desk.one_key("x");
            let typed = desk.look().text;
            begin_save_that_takes(&mut desk, by_hand, flushing);
            desk.one_key("backspace");
            assert_eq!(desk.look().text, whole);
            if flushing > SLOW {
                settle(&mut desk);
            }
            faults.check_taken_back(&row, &mut desk, by_hand, (path, whole, &typed));
            desk.close_window();
        }

        // A deleted word and Ctrl+Z, also with the tab closed at once.
        for closes in [false, true] {
            let row = format!("a deleted word, {how}, closed: {closes}");
            let mut desk = open(FIELDS, cx).await;
            let at = FIELDS.find("After it").unwrap();
            desk.select(&[at..at + "After".len()]);
            desk.one_key("backspace");
            let typed = desk.look().text;
            begin_save(&mut desk, by_hand);
            desk.one_key("ctrl-z");
            assert_eq!(desk.look().text, FIELDS);
            if closes {
                desk.one_key("ctrl-w");
                // The close waits for the save. With autosave off it then asks about the word.
                wait(Duration::from_secs(2), &desk.cx);
                faults.check(
                    &row,
                    "the question",
                    desk.asks_of_outside(),
                    by_hand.then_some(false),
                );
                if desk.cx.has_pending_prompt() {
                    desk.cx.simulate_prompt_answer("Save");
                }
                wait(Duration::from_secs(7), &desk.cx);
                desk.pause(200);
                faults.check(&row, "the file", on_disk(&desk, NOTE).as_str(), FIELDS);
                faults.check(&row, "a question", desk.cx.has_pending_prompt(), false);
                faults.check(&row, "tabs", desk.tabs(), 0);
            } else {
                faults.check_taken_back(&row, &mut desk, by_hand, (NOTE, FIELDS, &typed));
            }
            desk.close_window();
        }

        // Escape in a field.
        for field in [
            "mdlp-cell-0-0",
            "mdlp-property-field-0",
            "mdlp-add-property",
        ] {
            let row = format!("Escape in {field}, {how}");
            let mut desk = open(FIELDS, cx).await;
            desk.click(field);
            desk.one_key("end");
            desk.one_key("x");
            let typed = desk.look().text;
            assert_ne!(typed, FIELDS);
            begin_save(&mut desk, by_hand);
            desk.one_key("escape");
            // Escape goes back to what was last saved by hand, also while that is being written.
            let left = if by_hand { typed.as_str() } else { FIELDS };
            assert_eq!(desk.look().text, left, "{row}");
            // Either way nothing is left to save by hand.
            faults.check_taken_back(&row, &mut desk, false, (NOTE, left, &typed));
            desk.close_window();
        }

        // Taken back, saved again, and one more letter typed and deleted, all during the first
        // save.
        {
            let row = format!("two saves, {how}");
            let (mut desk, _) = open_text(NOTE, cx).await;
            desk.one_key("x");
            begin_save(&mut desk, by_hand);
            desk.one_key("backspace");
            desk.one_key("ctrl-s");
            desk.pause(250);
            desk.one_key("z");
            desk.one_key("backspace");
            assert_eq!(desk.look().text, FIELDS);
            assert_eq!(on_disk(&desk, NOTE), FIELDS, "not inside the first save");
            settle(&mut desk);
            faults.check(&row, "the page", desk.look().text.as_str(), FIELDS);
            faults.check(&row, "the file", on_disk(&desk, NOTE).as_str(), FIELDS);
            faults.check(&row, "unsaved", is_unsaved(&desk), false);
            desk.close_window();
        }

        // A new note, emptied while it is saved for the first time.
        {
            let row = format!("a new note, {how}");
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/notes"), json!({})).await;
            let mut desk = Desk::undrawn(fs, path!("/notes"), "Blue.md", cx).await;
            desk.cx.update(|window, _| window.activate_window());
            desk.select(&[0..0]);
            desk.one_key("x");
            let typed = desk.look().text;
            assert_eq!(typed, "x");
            begin_save(&mut desk, by_hand);
            assert!(desk.fs.read_file_sync(NEW_NOTE).is_err());
            desk.one_key("backspace");
            assert_eq!(desk.look().text, "");
            faults.check_taken_back(&row, &mut desk, by_hand, (NEW_NOTE, "", &typed));
            desk.close_window();
        }
    }

    // Autosave on focus change during a running save waits for it instead of dropping the text.
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(settings::AutosaveSetting::OnFocusChange);
            });
        });
    });
    {
        let row = "autosave on focus change while a save runs";
        let (mut desk, whole) = open_text(BEAM, cx).await;
        desk.one_key("x");
        let typed = desk.look().text;
        begin_save_that_takes(&mut desk, true, Duration::from_secs(3));
        until_in_the_file(&mut desk, BEAM, &typed);
        desk.one_key("backspace");
        assert_eq!(desk.look().text, whole);
        let project = desk
            .workspace
            .read_with(&desk.cx, |workspace, _| workspace.project().clone());
        let editor = desk.editor.clone();
        desk.cx
            .update(|window, cx| workspace::Pane::autosave_item(&editor, project, window, cx))
            .detach();
        desk.fs.set_flushing_takes(SLOW);
        wait(Duration::from_secs(5), &desk.cx);
        desk.pause(500);
        faults.check(row, "the page", desk.look().text.as_str(), whole);
        faults.check(row, "the file", on_disk(&desk, BEAM).as_str(), whole);
        faults.check(row, "unsaved", is_unsaved(&desk), false);
        desk.close_window();
    }

    set_saving(true, cx);
    // A reload asked for on a clean page must not take away the next key.
    {
        let row = "typed after reload was requested";
        let (mut desk, whole) = open_text(NOTE, cx).await;
        desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
            editor.reload_file(&editor::actions::ReloadFile, window, cx);
        });
        desk.one_key("y");
        let typed = page(&desk.editor, &desk.cx);
        assert_ne!(typed, whole);
        settle(&mut desk);
        faults.check(row, "the page", desk.look().text.as_str(), typed.as_str());
        faults.check(row, "unsaved", is_unsaved(&desk), true);
        desk.close_window();
    }

    // Reloading while a save runs waits for the save, so page and file agree afterwards.
    {
        let row = "reloaded while a note save runs before swap";
        let (mut desk, whole) = open_text(NOTE, cx).await;
        desk.one_key("x");
        let typed = desk.look().text;
        begin_save(&mut desk, true);
        assert_eq!(on_disk(&desk, NOTE), whole, "already swapped");
        desk.cx.dispatch_action(editor::actions::ReloadFile);
        settle(&mut desk);
        faults.check(row, "the page", desk.look().text.as_str(), typed.as_str());
        faults.check(row, "the file", on_disk(&desk, NOTE), typed);
        faults.check(row, "unsaved", is_unsaved(&desk), false);
        desk.close_window();
    }
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}

/// Another program writes another paragraph after our words are in the file, and before the save
/// has ended. Its change is on the page, or there is a question.
#[gpui::test]
async fn another_programs_words_during_a_save_are_not_lost(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    for by_hand in [true, false] {
        set_saving(by_hand, cx);
        let how = if by_hand { "by hand" } else { "by itself" };
        for (path, is_typed_in, is_taken_back) in [
            (NOTE, true, true),
            (BEAM, true, false),
            (BEAM, false, false),
            (BEAM, true, true),
        ] {
            // Autosave does not write a page with nothing unsaved.
            if !is_typed_in && !by_hand {
                continue;
            }
            let row = format!(
                "another program, {how}, {path}, typed in: {is_typed_in}, taken back: \
                 {is_taken_back}"
            );
            let (mut desk, whole) = open_text(path, cx).await;
            if is_typed_in {
                desk.one_key("x");
            }
            let typed = desk.look().text;
            begin_save(&mut desk, by_hand);
            if is_taken_back {
                desk.one_key("backspace");
            }
            until_in_the_file(&mut desk, path, &typed);
            let theirs = typed.replace("Rods", "Beams");
            desk.fs.insert_file(path, theirs.clone().into_bytes()).await;
            settle(&mut desk);
            // Only a note is put together with the other version by itself.
            let (page, file, is_asked) = match (path, is_taken_back) {
                (NOTE, _) => {
                    let both = whole.replace("Rods", "Beams");
                    (both.clone(), both, false)
                }
                (_, false) => (theirs.clone(), theirs, false),
                (_, true) => (whole.to_string(), theirs, true),
            };
            faults.check(&row, "the page", desk.look().text.as_str(), page.as_str());
            faults.check(&row, "the file", on_disk(&desk, path), file);
            faults.check(&row, "unsaved", is_unsaved(&desk), is_asked);
            faults.check(&row, "two versions", desk.has_conflict(), is_asked);
            desk.close_window();
        }
    }
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}

/// Another program puts a different file in the note's place while a save of text taken back with
/// Backspace runs. The replacement stays, the page keeps its own text and is not called clean.
#[gpui::test]
async fn a_replacement_after_backspace_during_a_save_keeps_both_apart(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    let another = "Another note.\n";
    for by_hand in [false, true] {
        set_saving(by_hand, cx);
        let how = if by_hand { "by hand" } else { "by itself" };
        for same_time in [false, true] {
            let row = format!("replacement after backspace, {how}, same time: {same_time}");
            let (mut desk, whole) = open_text(NOTE, cx).await;
            desk.one_key("x");
            let typed = desk.look().text;
            begin_save(&mut desk, by_hand);
            desk.one_key("backspace");
            assert_eq!(desk.look().text, whole);
            until_in_the_file(&mut desk, NOTE, &typed);
            if same_time {
                let mtime = desk
                    .fs
                    .metadata(Path::new(NOTE))
                    .await
                    .unwrap()
                    .unwrap()
                    .mtime;
                desk.fs.set_next_mtime(mtime.timestamp_for_user());
            }
            desk.fs.insert_file(NOTE, another.as_bytes().to_vec()).await;
            settle(&mut desk);
            faults.check(&row, "the page", desk.look().text.as_str(), whole);
            faults.check(&row, "the file", on_disk(&desk, NOTE), another.to_string());
            faults.check(&row, "conflict", desk.has_conflict(), true);
            faults.check(&row, "unsaved", is_unsaved(&desk), true);
            if by_hand {
                hear_of_a_replaced_save(&mut desk, &row, &mut faults);
            } else {
                faults.check(&row, "a prompt", desk.cx.has_pending_prompt(), false);
            }
            desk.save_as("kept.md");
            settle(&mut desk);
            faults.check(
                &row,
                "the saved copy",
                on_disk(&desk, "/notes/kept.md"),
                whole.to_string(),
            );
            faults.check(
                &row,
                "the file after Save As",
                on_disk(&desk, NOTE),
                another.to_string(),
            );
            faults.check(
                &row,
                "a prompt after Save As",
                desk.cx.has_pending_prompt(),
                false,
            );
            desk.close_window();
        }
    }
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}

fn hear_of_a_replaced_save(desk: &mut Desk, row: &str, faults: &mut Faults) {
    let (title, detail) = desk
        .cx
        .pending_prompt()
        .unwrap_or_else(|| (String::new(), String::new()));
    faults.check(
        row,
        "the first save's prompt title",
        title.as_str(),
        "Failed to save",
    );
    if !detail.contains("Another program changed the file while it was being saved.") {
        faults.0.push(format!(
            "{row}: the first save's prompt detail is {detail:?}"
        ));
    }
    if desk.cx.has_pending_prompt() {
        desk.cx.simulate_prompt_answer("OK");
        desk.pause(200);
    }
    faults.check(
        row,
        "a prompt remains after answering the first",
        desk.cx.has_pending_prompt(),
        false,
    );
}

/// Backspace after the save has stopped, but before the keeper has looked, still does not bring
/// back the letter that the save wrote. The other program's edit is joined with what is left.
#[gpui::test]
async fn a_backspace_after_a_replaced_save_stays_taken_back(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    for by_hand in [false, true] {
        set_saving(by_hand, cx);
        let how = if by_hand { "by hand" } else { "by itself" };
        let row = format!("backspace after the save stopped, {how}");
        let (mut desk, whole) = open_text(NOTE, cx).await;
        desk.one_key("x");
        let typed = desk.look().text;
        begin_save(&mut desk, by_hand);
        until_in_the_file(&mut desk, NOTE, &typed);
        let theirs = typed.replace("Rods", "Beams");
        desk.fs.insert_file(NOTE, theirs.clone().into_bytes()).await;
        while is_being_saved(&desk) {
            if !desk.cx.dispatcher.tick(false) {
                assert!(desk.cx.dispatcher.advance_clock_to_next_timer());
            }
        }
        desk.one_key("backspace");
        assert_eq!(desk.look().text, whole);
        settle(&mut desk);
        let both = whole.replace("Rods", "Beams");
        faults.check(&row, "the page", desk.look().text.as_str(), both.as_str());
        faults.check(&row, "the file", on_disk(&desk, NOTE), both.clone());
        faults.check(&row, "unsaved", is_unsaved(&desk), false);
        faults.check(&row, "conflict", desk.has_conflict(), false);
        if by_hand {
            hear_of_a_replaced_save(&mut desk, &row, &mut faults);
        } else {
            faults.check(&row, "a prompt", desk.cx.has_pending_prompt(), false);
        }
        desk.one_key("ctrl-s");
        desk.pause(3000);
        faults.check(&row, "still saving", is_being_saved(&desk), false);
        faults.check(
            &row,
            "a prompt after Ctrl+S",
            desk.cx.has_pending_prompt(),
            false,
        );
        faults.check(
            &row,
            "the page after Ctrl+S",
            desk.look().text.as_str(),
            both.as_str(),
        );
        faults.check(
            &row,
            "the file after Ctrl+S",
            on_disk(&desk, NOTE),
            both.clone(),
        );
        desk.close_window();
    }
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}

/// A local paragraph typed beside the letter that the save wrote stays when Backspace takes back
/// only that letter, and the other program's edit is joined from the version the save wrote.
#[gpui::test]
async fn a_mixed_edit_during_a_replaced_save_keeps_both_parts(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    for by_hand in [false, true] {
        set_saving(by_hand, cx);
        let how = if by_hand { "by hand" } else { "by itself" };
        let (mut desk, whole) = open_text(NOTE, cx).await;
        write(
            &desk.editor,
            "After it.",
            "Afterx it.\n\nLocal.",
            &mut desk.cx,
        );
        let typed = desk.look().text;
        let at = typed.find("Afterx").unwrap() + "Afterx".len();
        desk.select(&[at..at]);
        begin_save(&mut desk, by_hand);
        desk.one_key("backspace");
        let kept = desk.look().text;
        assert_ne!(kept, whole);
        assert!(!kept.contains("Afterx"), "Backspace did not take back x");
        assert!(kept.contains("After it.\n\nLocal."));
        assert!(kept.contains("Local."));
        until_in_the_file(&mut desk, NOTE, &typed);
        let theirs = typed.replace("Rods", "Beams");
        desk.fs.insert_file(NOTE, theirs.clone().into_bytes()).await;
        settle(&mut desk);
        let both = kept.replace("Rods", "Beams");
        let row = format!("mixed edit, backspace and local paragraph, {how}");
        faults.check(&row, "the page", desk.look().text.as_str(), both.as_str());
        faults.check(&row, "the file", on_disk(&desk, NOTE), both.clone());
        faults.check(&row, "unsaved", is_unsaved(&desk), false);
        faults.check(&row, "conflict", desk.has_conflict(), false);
        if by_hand {
            hear_of_a_replaced_save(&mut desk, &row, &mut faults);
        } else {
            faults.check(&row, "a prompt", desk.cx.has_pending_prompt(), false);
        }
        desk.one_key("ctrl-s");
        desk.pause(3000);
        faults.check(&row, "still saving", is_being_saved(&desk), false);
        faults.check(
            &row,
            "a prompt at Ctrl+S",
            desk.cx.has_pending_prompt(),
            false,
        );
        faults.check(
            &row,
            "the page after Ctrl+S",
            desk.look().text.as_str(),
            both.as_str(),
        );
        faults.check(
            &row,
            "the file after Ctrl+S",
            on_disk(&desk, NOTE),
            both.clone(),
        );
        desk.close_window();
    }
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}

/// A save whose only change is deleting a paragraph is replaced by an unrelated note. The old
/// deletion must not make the unrelated text look like just another edit of the same note.
#[gpui::test]
async fn a_deleted_paragraph_before_a_replacement_is_not_replaced_by_it(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    let original = "One.\n\nTwo.\n\nThree.\n\nFour.\n";
    let deleted = "One.\n\nTwo.\n\nThree.\n";
    let another = "A.\n\nB.\n\nC.\n";
    for by_hand in [false, true] {
        set_saving(by_hand, cx);
        let how = if by_hand { "by hand" } else { "by itself" };
        let row = format!("deleted paragraph before replacement, {how}");
        let mut desk = open(original, cx).await;
        let cut = original.find("\nFour.").unwrap();
        desk.select(&[cut..original.len()]);
        desk.one_key("backspace");
        assert_eq!(desk.look().text, deleted);
        let typed = desk.look().text;
        begin_save(&mut desk, by_hand);
        until_in_the_file(&mut desk, NOTE, &typed);
        desk.fs.insert_file(NOTE, another.as_bytes().to_vec()).await;
        settle(&mut desk);
        let page = desk.look().text;
        faults.check(&row, "the page", page.as_str(), deleted);
        faults.check(&row, "the file", on_disk(&desk, NOTE), another.to_string());
        faults.check(&row, "conflict", desk.has_conflict(), true);
        if by_hand {
            hear_of_a_replaced_save(&mut desk, &row, &mut faults);
        } else {
            faults.check(&row, "a prompt", desk.cx.has_pending_prompt(), false);
        }
        desk.close_window();
    }
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}

/// Another program edits the old text while an untouched page has a letter that the save wrote.
/// The page keeps that letter, or a question asks about it.
#[gpui::test]
async fn an_outside_edit_of_the_old_text_keeps_the_letter_being_saved(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    let (mut desk, whole) = open_text(NOTE, cx).await;
    desk.one_key("x");
    let typed = desk.look().text;
    set_saving(true, cx);
    begin_save(&mut desk, true);
    until_in_the_file(&mut desk, NOTE, &typed);
    let theirs = whole.replace("Rods", "Beams");
    desk.fs.insert_file(NOTE, theirs.clone().into_bytes()).await;
    settle(&mut desk);
    let row = "outside edit of the old text";
    let page = desk.look().text;
    let keeps_x = page.contains("Afterx it.");
    let asked = desk.asks_of_outside() == Some(true) || desk.has_conflict();
    faults.check(&row, "kept or asked", keeps_x || asked, true);
    let file = on_disk(&desk, NOTE);
    faults.check(
        &row,
        "the other program's Beams kept or a conflict",
        file.contains("Beams") || desk.has_conflict(),
        true,
    );
    hear_of_a_replaced_save(&mut desk, row, &mut faults);
    faults.check(
        &row,
        "a prompt after answering",
        desk.cx.has_pending_prompt(),
        false,
    );
    desk.close_window();
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}

#[gpui::test]
async fn a_note_whose_save_fails_keeps_what_it_has(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    for by_hand in [true, false] {
        set_saving(by_hand, cx);
        let how = if by_hand { "by hand" } else { "by itself" };

        for (is_taken_back, is_written_elsewhere, is_written_during) in [
            (false, true, false),
            (false, true, true),
            (true, true, true),
            (true, false, false),
        ] {
            let row = format!(
                "a failed save, {how}, taken back: {is_taken_back}, written elsewhere: \
                 {is_written_elsewhere}, during it: {is_written_during}"
            );
            let (mut desk, _) = open_text(NOTE, cx).await;
            desk.one_key("x");
            let typed = desk.look().text;
            begin_save(&mut desk, by_hand);
            if is_taken_back {
                desk.one_key("backspace");
                assert_eq!(desk.look().text, FIELDS);
            }
            // Nothing can be written into the note; the kept versions can be.
            desk.fs.set_cannot_change_places(true);
            desk.fs.set_read_only_path(Path::new(NOTE));
            let theirs = FIELDS.replace("Rods", "Beams");
            if is_written_during {
                desk.fs.insert_file(NOTE, theirs.clone().into_bytes()).await;
            }
            // What fails is told when it was asked for by hand.
            settle(&mut desk);
            hear_of_the_failure(&mut desk);
            match (is_taken_back, is_written_elsewhere) {
                // Nothing was saved, so the page still has what the file has not.
                (false, _) => {
                    // What came during the save can be on the page by now, or comes now.
                    if !is_written_during {
                        faults.check(&row, "the page", desk.look().text.as_str(), typed.as_str());
                        faults.check(&row, "unsaved", is_unsaved(&desk), true);
                    }
                    desk.fs.set_read_only_path(Path::new(path!("/nowhere")));
                    if !is_written_during {
                        desk.fs.insert_file(NOTE, theirs.clone().into_bytes()).await;
                    }
                    // Long enough for the other version to be put on the page.
                    settle(&mut desk);
                    settle(&mut desk);
                    let both = typed.replace("Rods", "Beams");
                    faults.check(&row, "the page", desk.look().text.as_str(), both.as_str());
                }
                (true, true) => {
                    faults.check(&row, "the page", desk.look().text.as_str(), theirs.as_str());
                    faults.check(&row, "unsaved", is_unsaved(&desk), false);
                }
                // The page is what the file is.
                (true, false) => {
                    faults.check(&row, "the page", desk.look().text.as_str(), FIELDS);
                    faults.check(&row, "unsaved", is_unsaved(&desk), false);
                }
            }
            desk.close_window();
        }
    }
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}

/// A tab closed while its save runs asks only the ordinary question, and only where something is
/// unsaved.
#[gpui::test]
async fn closing_during_a_save_asks_only_what_is_true(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    for by_hand in [true, false] {
        set_saving(by_hand, cx);
        let how = if by_hand { "by hand" } else { "by itself" };

        // After the file has the text and before the save has ended.
        for path in [NOTE, BEAM] {
            for then in [Some("backspace"), Some("y"), None] {
                let row = format!("closed, {how}, {path}, after {then:?}");
                let (mut desk, _) = open_text(path, cx).await;
                desk.one_key("x");
                let typed = desk.look().text;
                // Longer than what Suzuri has just written is waited for without knowing of a save.
                begin_save_that_takes(&mut desk, by_hand, Duration::from_secs(3));
                until_in_the_file(&mut desk, path, &typed);
                if let Some(key) = then {
                    desk.one_key(key);
                }
                let wanted = desk.look().text;
                desk.one_key("ctrl-w");
                settle(&mut desk);
                let of_outside = desk
                    .cx
                    .pending_prompt()
                    .map(|(message, _)| message.contains("somewhere else"));
                let asked = (by_hand && then.is_some()).then_some(false);
                faults.check(&row, "asked of a change from outside", of_outside, asked);
                if desk.cx.has_pending_prompt() {
                    let answer = match of_outside {
                        Some(true) => "Keep this one",
                        _ => "Save",
                    };
                    desk.cx.simulate_prompt_answer(answer);
                }
                settle(&mut desk);
                faults.check(&row, "the file", on_disk(&desk, path), wanted);
                faults.check(&row, "a question", desk.cx.has_pending_prompt(), false);
                faults.check(&row, "tabs", desk.tabs(), 0);
                desk.close_window();
            }
        }
    }

    // Closed right after Ctrl+S on a note, before the new file has changed places with the old one:
    // the tab waits for the save and closes with no question.
    set_saving(true, cx);
    {
        let row = "closed before swap, by hand, note";
        let (mut desk, whole) = open_text(NOTE, cx).await;
        desk.one_key("x");
        let typed = desk.look().text;
        begin_save_that_takes(&mut desk, true, Duration::from_secs(2));
        assert_eq!(on_disk(&desk, NOTE), whole, "already swapped");
        desk.one_key("ctrl-w");
        settle(&mut desk);
        faults.check(row, "a question", desk.cx.has_pending_prompt(), false);
        if desk.cx.has_pending_prompt() {
            desk.cx.simulate_prompt_answer("Cancel");
            desk.pause(200);
        }
        faults.check(row, "the file", on_disk(&desk, NOTE), typed);
        faults.check(row, "tabs", desk.tabs(), 0);
        desk.close_window();
    }

    // A new note, emptied and closed while it is saved for the first time.
    for by_hand in [true, false] {
        set_saving(by_hand, cx);
        let row = format!("closed, a new note, by hand: {by_hand}");
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(path!("/notes"), json!({})).await;
        let mut desk = Desk::undrawn(fs, path!("/notes"), "Blue.md", cx).await;
        desk.cx.update(|window, _| window.activate_window());
        desk.select(&[0..0]);
        desk.one_key("x");
        begin_save(&mut desk, by_hand);
        desk.one_key("backspace");
        desk.one_key("ctrl-w");
        settle(&mut desk);
        // A new note is written on leaving it, without a question.
        faults.check(&row, "a question", desk.cx.has_pending_prompt(), false);
        faults.check(&row, "the file", on_disk(&desk, NEW_NOTE).as_str(), "");
        faults.check(&row, "tabs", desk.tabs(), 0);
        desk.close_window();
    }

    // A save that never ends is not waited for, and is not another program either.
    set_saving(true, cx);
    for path in [NOTE, BEAM] {
        let row = format!("closed, a save that never ends, {path}");
        let (mut desk, whole) = open_text(path, cx).await;
        desk.one_key("x");
        desk.fs.set_flushing_takes(Duration::from_secs(3600));
        desk.one_key("ctrl-s");
        desk.pause(200);
        assert!(is_being_saved(&desk), "not inside the save");
        desk.one_key("backspace");
        desk.one_key("ctrl-w");
        desk.pause(8000);
        let of_outside = desk
            .cx
            .pending_prompt()
            .map(|(message, _)| message.contains("somewhere else"));
        faults.check(
            &row,
            "asked of a change from outside",
            of_outside,
            Some(false),
        );
        if desk.cx.has_pending_prompt() {
            desk.cx.simulate_prompt_answer("Cancel");
            desk.pause(200);
        }
        faults.check(&row, "the page", desk.look().text.as_str(), whole);
        faults.check(&row, "unsaved", is_unsaved(&desk), true);
        desk.close_window();
    }
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}

/// A save of a file that is not a note writes into it, so one that stops halfway leaves half of the
/// text there. The page keeps all of it.
#[gpui::test]
async fn a_save_that_stops_halfway_leaves_the_page_whole(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    for by_hand in [true, false] {
        set_saving(by_hand, cx);
        let how = if by_hand { "by hand" } else { "by itself" };

        // A letter is typed and saved. It is taken back while the save runs, after it, or not.
        for (is_taken_back_during, is_taken_back_after) in
            [(true, false), (false, true), (false, false)]
        {
            let row = format!(
                "halfway, {how}, taken back during: {is_taken_back_during}, after: \
                 {is_taken_back_after}"
            );
            let (mut desk, whole) = open_text(BEAM, cx).await;
            desk.one_key("x");
            let typed = desk.look().text;
            desk.fs.set_stops_halfway();
            begin_save(&mut desk, by_hand);
            assert!(on_disk(&desk, BEAM).len() < whole.len(), "not halfway");
            if is_taken_back_during {
                desk.one_key("backspace");
            }
            settle(&mut desk);
            hear_of_the_failure(&mut desk);
            if is_taken_back_after {
                desk.one_key("backspace");
                settle(&mut desk);
            }
            let wanted = if is_taken_back_during || is_taken_back_after {
                whole
            } else {
                typed.as_str()
            };
            faults.check_kept_whole(&row, &mut desk, by_hand, wanted);
            desk.close_window();
        }

        // Saved twice at once, and the second stops halfway.
        for is_typed_in in [true, false] {
            // Autosave does not write a page with nothing unsaved.
            if !is_typed_in && !by_hand {
                continue;
            }
            let row = format!("two saves, the second halfway, {how}, typed in: {is_typed_in}");
            let (mut desk, _) = open_text(BEAM, cx).await;
            if is_typed_in {
                desk.one_key("x");
            }
            let typed = desk.look().text;
            begin_save(&mut desk, by_hand);
            desk.fs.set_stops_halfway();
            desk.save_without_looking().detach();
            // While the first save ends and the second writes.
            for _ in 0..12 {
                desk.pause(100);
                faults.check(
                    &row,
                    "the page meanwhile",
                    desk.look().text.as_str(),
                    typed.as_str(),
                );
            }
            settle(&mut desk);
            hear_of_the_failure(&mut desk);
            faults.check_kept_whole(&row, &mut desk, by_hand, &typed);
            desk.close_window();
        }

        // Where nothing could be written, the file is as it was, and so is the page.
        {
            let row = format!("nothing written, {how}");
            let (mut desk, whole) = open_text(BEAM, cx).await;
            desk.fs.set_read_only_path(Path::new(BEAM));
            desk.one_key("x");
            if by_hand {
                desk.one_key("ctrl-s");
            }
            desk.pause(1300);
            hear_of_the_failure(&mut desk);
            desk.one_key("backspace");
            settle(&mut desk);
            hear_of_the_failure(&mut desk);
            faults.check(&row, "the page", desk.look().text.as_str(), whole);
            faults.check(&row, "unsaved", is_unsaved(&desk), false);
            desk.close_window();
        }
    }

    // Ctrl+S with nothing unsaved writes too.
    set_saving(true, cx);
    for is_typed_in in [false, true] {
        let row = format!("halfway, nothing unsaved, typed in: {is_typed_in}");
        let (mut desk, whole) = open_text(BEAM, cx).await;
        desk.fs.set_stops_halfway();
        begin_save(&mut desk, true);
        if is_typed_in {
            desk.one_key("y");
            desk.one_key("backspace");
        }
        settle(&mut desk);
        hear_of_the_failure(&mut desk);
        faults.check_kept_whole(&row, &mut desk, true, whole);
        desk.close_window();
    }

    // Closed after it, only the ordinary question is asked.
    for by_hand in [true, false] {
        set_saving(by_hand, cx);
        let row = format!("halfway, then closed, by hand: {by_hand}");
        let (mut desk, _) = open_text(BEAM, cx).await;
        desk.one_key("x");
        let typed = desk.look().text;
        desk.fs.set_stops_halfway();
        begin_save(&mut desk, by_hand);
        settle(&mut desk);
        hear_of_the_failure(&mut desk);
        desk.one_key("ctrl-w");
        settle(&mut desk);
        let of_outside = desk.asks_of_outside();
        faults.check(
            &row,
            "asked of a change from outside",
            of_outside,
            by_hand.then_some(false),
        );
        if desk.cx.has_pending_prompt() {
            let answer = match of_outside {
                Some(true) => "Keep this one",
                _ => "Save",
            };
            desk.cx.simulate_prompt_answer(answer);
        }
        settle(&mut desk);
        faults.check(&row, "the file", on_disk(&desk, BEAM), typed);
        faults.check(&row, "tabs", desk.tabs(), 0);
        desk.close_window();
    }

    // Another program writes while such a save runs. Its text is not taken for Suzuri's half.
    for by_hand in [true, false] {
        set_saving(by_hand, cx);
        let row = format!("halfway, another program, by hand: {by_hand}");
        let (mut desk, whole) = open_text(BEAM, cx).await;
        desk.one_key("x");
        let typed = desk.look().text;
        desk.fs.set_stops_halfway();
        begin_save(&mut desk, by_hand);
        let theirs = whole.replace("Rods", "Beams");
        desk.fs.insert_file(BEAM, theirs.clone().into_bytes()).await;
        settle(&mut desk);
        hear_of_the_failure(&mut desk);
        settle(&mut desk);
        faults.check(&row, "the page", desk.look().text.as_str(), typed.as_str());
        faults.check(&row, "the file", on_disk(&desk, BEAM), theirs);
        faults.check(&row, "two versions", desk.has_conflict(), true);
        desk.close_window();
    }

    // "Save as" with the file's own name writes into the page's file too. With another name it
    // does not, and the page's own file is saved as before.
    set_saving(true, cx);
    for name in ["beam.txt", "other.txt"] {
        let row = format!("halfway, saved as {name}");
        let (mut desk, whole) = open_text(BEAM, cx).await;
        desk.fs
            .insert_file(path!("/notes/other.txt"), b"Something else.\n".to_vec())
            .await;
        desk.one_key("x");
        let typed = desk.look().text;
        desk.fs.set_stops_halfway();
        desk.fs.set_flushing_takes(SLOW);
        desk.save_as(name);
        desk.pause(200);
        assert!(is_being_saved(&desk), "not inside the save");
        let wanted = if name == "beam.txt" {
            desk.one_key("backspace");
            whole
        } else {
            typed.as_str()
        };
        settle(&mut desk);
        faults.check_kept_whole(&row, &mut desk, true, wanted);
        desk.close_window();
    }

    // A reload requested before the failure is known must not load the half.
    {
        let row = "reloaded while a write stops halfway";
        let (mut desk, whole) = open_text(BEAM, cx).await;
        desk.one_key("x");
        desk.fs.set_stops_halfway();
        begin_save(&mut desk, true);
        desk.one_key("backspace");
        assert!(on_disk(&desk, BEAM).len() < whole.len(), "not halfway");
        desk.cx.dispatch_action(editor::actions::ReloadFile);
        settle(&mut desk);
        hear_of_the_failure(&mut desk);
        faults.check_kept_whole(row, &mut desk, true, whole);
        desk.close_window();
    }

    // Who does not want the page after such a save gets what the file has.
    {
        let row = "halfway, then loaded again";
        let (mut desk, _) = open_text(BEAM, cx).await;
        desk.one_key("x");
        desk.fs.set_stops_halfway();
        begin_save(&mut desk, true);
        settle(&mut desk);
        hear_of_the_failure(&mut desk);
        desk.cx.dispatch_action(editor::actions::ReloadFile);
        settle(&mut desk);
        let half = on_disk(&desk, BEAM);
        // What was asked of the page before is forgotten with the next key too.
        desk.one_key("y");
        desk.one_key("backspace");
        faults.check(row, "the page", desk.look().text.as_str(), half.as_str());
        faults.check(row, "unsaved", is_unsaved(&desk), false);
        desk.close_window();
    }

    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}

/// A second save of a page waits until the one before it has ended, and looks at the file again
/// before it writes. However long that takes, it writes over nothing that nobody was asked about.
#[gpui::test]
async fn one_save_at_a_time_writes_into_a_file(cx: &mut TestAppContext) {
    init(false, cx);
    let mut faults = Faults::default();
    for by_hand in [true, false] {
        set_saving(by_hand, cx);
        let how = if by_hand { "by hand" } else { "by itself" };

        // The next save writes the page as it is by then.
        for (path, asks) in [
            (NOTE, "ctrl-s"),
            (BEAM, "ctrl-s"),
            (BEAM, "without looking"),
            (BEAM, "save as"),
        ] {
            let row = format!("saved again {asks}, {how}, {path}");
            let (mut desk, _) = open_text(path, cx).await;
            desk.one_key("x");
            begin_save(&mut desk, by_hand);
            desk.one_key("y");
            let wanted = desk.look().text;
            match asks {
                "ctrl-s" => desk.one_key("ctrl-s"),
                "save as" => desk.save_as("beam.txt"),
                _ => desk.save_without_looking().detach(),
            }
            desk.pause(100);
            let is_written = on_disk(&desk, path).contains("Afterxy");
            faults.check(&row, "written beside the first save", is_written, false);
            settle(&mut desk);
            faults.check(&row, "the page", desk.look().text.as_str(), wanted.as_str());
            faults.check(&row, "the file", on_disk(&desk, path), wanted);
            faults.check(&row, "unsaved", is_unsaved(&desk), false);
            faults.check(&row, "a question", desk.cx.has_pending_prompt(), false);
            desk.close_window();
        }

        // Asked for again just as the first save has ended, before the one that waited has looked:
        // that one does not take the new save for another program.
        {
            let row = format!("saved again as the first ends, {how}");
            let (mut desk, _) = open_text(BEAM, cx).await;
            desk.one_key("x");
            begin_save(&mut desk, by_hand);
            desk.one_key("y");
            let wanted = desk.look().text;
            let waited = desk.save_without_looking();
            while is_being_saved(&desk) {
                if !desk.cx.dispatcher.tick(false) {
                    assert!(desk.cx.dispatcher.advance_clock_to_next_timer());
                }
            }
            let at_once = desk.save_without_looking();
            settle(&mut desk);
            let said = [waited.await, at_once.await].map(|it| it.err().map(|it| it.to_string()));
            faults.check(&row, "what the two say", said, [None, None]);
            faults.check(&row, "the file", on_disk(&desk, BEAM), wanted);
            faults.check(&row, "unsaved", is_unsaved(&desk), false);
            desk.close_window();
        }

        // Another program writes while a save runs that takes long. One more letter, and the page
        // is saved or closed.
        for then in [
            "ctrl-s",
            "ctrl-s twice",
            "ctrl-w",
            "without looking",
            "nothing",
        ] {
            let row = format!("a long save, {how}, then {then}");
            let (mut desk, _) = open_text(BEAM, cx).await;
            desk.one_key("x");
            let typed = desk.look().text;
            begin_save_that_takes(&mut desk, by_hand, LONG);
            until_in_the_file(&mut desk, BEAM, &typed);
            let theirs = typed.replace("Rods", "Beams");
            desk.fs.insert_file(BEAM, theirs.clone().into_bytes()).await;
            desk.fs.set_flushing_takes(SLOW);
            desk.pause(500);
            desk.one_key("y");
            let wanted = desk.look().text;
            match then {
                "ctrl-s" | "ctrl-w" => desk.one_key(then),
                "ctrl-s twice" => {
                    desk.one_key("ctrl-s");
                    desk.one_key("ctrl-s");
                }
                "without looking" => desk.save_without_looking().detach(),
                _ => {}
            }
            // Longer than a close waits. Only a close asks anything yet, and only the ordinary
            // question, where it does not save by itself.
            desk.pause(8000);
            assert!(is_being_saved(&desk), "the save has ended");
            let asked = (then == "ctrl-w" && by_hand).then_some(false);
            faults.check(&row, "the first question", desk.asks_of_outside(), asked);
            if desk.cx.has_pending_prompt() {
                desk.cx.simulate_prompt_answer("Save");
                desk.pause(2000);
            }
            faults.check(
                &row,
                "the file meanwhile",
                on_disk(&desk, BEAM),
                theirs.clone(),
            );
            wait(LONG, &desk.cx);
            desk.pause(500);
            let is_asked = matches!(then, "ctrl-s" | "ctrl-s twice" | "ctrl-w");
            let asked = is_asked.then_some(true);
            faults.check(&row, "the question then", desk.asks_of_outside(), asked);
            faults.check(&row, "the file", on_disk(&desk, BEAM), theirs.clone());
            faults.check(&row, "the page", desk.look().text.as_str(), wanted.as_str());
            faults.check(&row, "tabs", desk.tabs(), 1);
            // What a save that nobody asked for by hand says is not the question here.
            if let Some(of_outside) = desk.asks_of_outside() {
                let answer = if of_outside { "Cancel" } else { "OK" };
                desk.cx.simulate_prompt_answer(answer);
            }
            settle(&mut desk);
            faults.check(
                &row,
                "another question",
                desk.cx.has_pending_prompt(),
                false,
            );
            faults.check(&row, "the file in the end", on_disk(&desk, BEAM), theirs);
            faults.check(&row, "unsaved", is_unsaved(&desk), true);
            faults.check(&row, "two versions", desk.has_conflict(), true);
            desk.close_window();
        }

        // The file is deleted while it is saved. The save that waited does not make it again.
        {
            let row = format!("a long save, {how}, then the file is deleted");
            let (mut desk, _) = open_text(BEAM, cx).await;
            desk.one_key("x");
            let typed = desk.look().text;
            begin_save_that_takes(&mut desk, by_hand, LONG);
            until_in_the_file(&mut desk, BEAM, &typed);
            desk.fs.set_flushing_takes(SLOW);
            desk.one_key("y");
            desk.save_without_looking().detach();
            desk.pause(500);
            desk.fs
                .remove_file(Path::new(BEAM), Default::default())
                .await
                .unwrap();
            wait(LONG, &desk.cx);
            desk.pause(2000);
            // The first save says that it did not get to its end.
            hear_of_the_failure(&mut desk);
            desk.pause(2000);
            faults.check(&row, "a file", desk.fs.read_file_sync(BEAM).is_ok(), false);
            faults.check(&row, "unsaved", is_unsaved(&desk), true);
            desk.close_window();
        }

        // Saved again with nothing typed: there is nothing to write, and the page follows.
        {
            let row = format!("a long save, {how}, then saved with nothing typed");
            let (mut desk, _) = open_text(BEAM, cx).await;
            desk.one_key("x");
            let typed = desk.look().text;
            begin_save_that_takes(&mut desk, by_hand, LONG);
            until_in_the_file(&mut desk, BEAM, &typed);
            let theirs = typed.replace("Rods", "Beams");
            desk.fs.insert_file(BEAM, theirs.clone().into_bytes()).await;
            desk.fs.set_flushing_takes(SLOW);
            desk.pause(500);
            desk.save_without_looking().detach();
            wait(LONG, &desk.cx);
            desk.pause(2000);
            faults.check(&row, "the file", on_disk(&desk, BEAM), theirs.clone());
            faults.check(&row, "the page", desk.look().text.as_str(), theirs.as_str());
            faults.check(&row, "unsaved", is_unsaved(&desk), false);
            faults.check(&row, "a question", desk.cx.has_pending_prompt(), false);
            desk.close_window();
        }

        // Nobody else writes: "Save" at closing is done when the save has ended.
        {
            let row = format!("a long save, {how}, closed");
            let (mut desk, _) = open_text(BEAM, cx).await;
            desk.one_key("x");
            begin_save_that_takes(&mut desk, by_hand, LONG);
            desk.fs.set_flushing_takes(SLOW);
            desk.one_key("y");
            let wanted = desk.look().text;
            desk.one_key("ctrl-w");
            desk.pause(8000);
            if desk.cx.has_pending_prompt() {
                desk.cx.simulate_prompt_answer("Save");
            }
            wait(LONG, &desk.cx);
            desk.pause(2000);
            faults.check(&row, "the file", on_disk(&desk, BEAM), wanted);
            faults.check(&row, "a question", desk.cx.has_pending_prompt(), false);
            faults.check(&row, "tabs", desk.tabs(), 0);
            desk.close_window();
        }
    }

    // A save that never ends: "Save" waits, and the tab can still be closed without saving.
    set_saving(true, cx);
    {
        let row = "a save that never ends, then not saved";
        let (mut desk, _) = open_text(BEAM, cx).await;
        desk.one_key("x");
        let typed = desk.look().text;
        begin_save_that_takes(&mut desk, true, Duration::from_secs(3600));
        desk.one_key("y");
        for (answer, tabs) in [("Save", 1), ("Don't Save", 0)] {
            desk.one_key("ctrl-w");
            desk.pause(8000);
            faults.check(row, "the question", desk.asks_of_outside(), Some(false));
            if desk.cx.has_pending_prompt() {
                desk.cx.simulate_prompt_answer(answer);
            }
            desk.pause(2000);
            faults.check(row, "tabs", desk.tabs(), tabs);
            faults.check(row, "the file", on_disk(&desk, BEAM), typed.clone());
        }
        wait(Duration::from_secs(3600), &desk.cx);
        desk.pause(2000);
        faults.check(row, "the file in the end", on_disk(&desk, BEAM), typed);
        desk.close_window();
    }

    // Taking back the letter also matters while the page is changing names.
    {
        let row = "taken back while saving as another name";
        let other = path!("/notes/other.txt");
        let (mut desk, whole) = open_text(BEAM, cx).await;
        desk.one_key("x");
        let typed = desk.look().text;
        desk.fs.set_flushing_takes(SLOW);
        desk.save_as("other.txt");
        desk.pause(200);
        assert_eq!(on_disk(&desk, other), typed);
        assert!(is_being_saved(&desk), "not inside the save");
        desk.one_key("backspace");
        assert_eq!(desk.look().text, whole);
        faults.check_taken_back(row, &mut desk, true, (other, whole, &typed));
        desk.close_window();
    }

    // "Save as" with another name writes beside the page's file, and does not wait. When the older
    // save finishes later, it leaves the new file alone.
    {
        let row = "saved as another name during a long save";
        let (mut desk, whole) = open_text(BEAM, cx).await;
        desk.one_key("x");
        let typed = desk.look().text;
        begin_save_that_takes(&mut desk, true, LONG);
        until_in_the_file(&mut desk, BEAM, &typed);
        let theirs = whole.replace("Rods", "Beams");
        desk.fs.insert_file(BEAM, theirs.into_bytes()).await;
        desk.fs.set_flushing_takes(SLOW);
        desk.save_as("other.txt");
        desk.pause(200);
        faults.check(
            row,
            "the other file",
            on_disk(&desk, path!("/notes/other.txt")),
            typed.clone(),
        );
        desk.pause(1500);
        desk.one_key("y");
        let wanted = desk.look().text;
        wait(LONG, &desk.cx);
        desk.pause(2000);
        let open_name = desk.editor.read_with(&desk.cx, |editor, cx| {
            editor
                .buffer()
                .read(cx)
                .as_singleton()
                .and_then(|b| b.read(cx).file().map(|f| f.file_name(cx).to_string()))
        });
        faults.check(
            row,
            "the open file",
            open_name.as_deref(),
            Some("other.txt"),
        );
        faults.check(row, "the page", desk.look().text.as_str(), wanted.as_str());
        faults.check(row, "two versions", desk.has_conflict(), false);
        desk.one_key("ctrl-s");
        settle(&mut desk);
        faults.check(row, "a question", desk.cx.has_pending_prompt(), false);
        if desk.cx.has_pending_prompt() {
            desk.cx.simulate_prompt_answer("Cancel");
            desk.pause(200);
        }
        faults.check(
            row,
            "the other file after Ctrl+S",
            on_disk(&desk, path!("/notes/other.txt")),
            wanted,
        );
        faults.check(row, "unsaved", is_unsaved(&desk), false);
        desk.close_window();
    }
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}
