//! What is taken back while the note is being saved stays taken back. Until the save has ended, the
//! page that was brought back to the text of the save before differs from what the file gets, so it
//! is not one that follows its file.

use super::*;
use std::path::Path;

/// The disk is busy for so long that one can act while a save is under way.
const SLOW: Duration = Duration::from_millis(800);

const NOTE: &str = path!("/notes/note.md");
const NEW_NOTE: &str = path!("/notes/Blue.md");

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

/// Saves what was just typed, and leaves the disk busy with it.
fn begin_save(desk: &mut Desk, by_hand: bool, path: &str) {
    let before = on_disk(desk, path);
    desk.fs.set_flushing_takes(SLOW);
    if by_hand {
        desk.one_key("ctrl-s");
        desk.pause(200);
    } else {
        desk.pause(1300);
    }
    assert_eq!(on_disk(desk, path), before, "not inside the save");
}

/// The note with the cursor behind "After".
async fn open_text(cx: &mut TestAppContext) -> Desk {
    let mut desk = open(FIELDS, cx).await;
    let at = FIELDS.find("After it").unwrap() + "After".len();
    desk.select(&[at..at]);
    desk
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

    fn close(desk: &mut Desk) {
        desk.cx.update(|window, _| window.remove_window());
        desk.cx.run_until_parked();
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
        for flushing in [SLOW, Duration::from_secs(8)] {
            let row = format!("a letter, {how}, {flushing:?}");
            let mut desk = open_text(cx).await;
            desk.one_key("x");
            let typed = desk.look().text;
            begin_save(&mut desk, by_hand, NOTE);
            desk.fs.set_flushing_takes(flushing);
            desk.one_key("backspace");
            assert_eq!(desk.look().text, FIELDS);
            if flushing > SLOW {
                settle(&mut desk);
            }
            faults.check_taken_back(&row, &mut desk, by_hand, (NOTE, FIELDS, &typed));
            Faults::close(&mut desk);
        }

        // A deleted word and Ctrl+Z, also with the tab closed at once.
        for closes in [false, true] {
            let row = format!("a deleted word, {how}, closed: {closes}");
            let mut desk = open(FIELDS, cx).await;
            let at = FIELDS.find("After it").unwrap();
            desk.select(&[at..at + "After".len()]);
            desk.one_key("backspace");
            let typed = desk.look().text;
            begin_save(&mut desk, by_hand, NOTE);
            desk.one_key("ctrl-z");
            assert_eq!(desk.look().text, FIELDS);
            if closes {
                desk.one_key("ctrl-w");
                // With autosave off the tab asks, as the file gets the note without the word.
                desk.pause(200);
                faults.check(&row, "a question", desk.cx.has_pending_prompt(), by_hand);
                if desk.cx.has_pending_prompt() {
                    desk.cx.simulate_prompt_answer("Save");
                }
                settle(&mut desk);
                faults.check(&row, "the file", on_disk(&desk, NOTE).as_str(), FIELDS);
                faults.check(&row, "a question", desk.cx.has_pending_prompt(), false);
                let tabs = desk
                    .workspace
                    .read_with(&desk.cx, |workspace, cx| workspace.items(cx).count());
                faults.check(&row, "tabs", tabs, 0);
            } else {
                faults.check_taken_back(&row, &mut desk, by_hand, (NOTE, FIELDS, &typed));
            }
            Faults::close(&mut desk);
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
            begin_save(&mut desk, by_hand, NOTE);
            desk.one_key("escape");
            assert_eq!(desk.look().text, FIELDS);
            faults.check_taken_back(&row, &mut desk, by_hand, (NOTE, FIELDS, &typed));
            Faults::close(&mut desk);
        }

        // Taken back, saved again, and one more letter typed and deleted, all during the first
        // save.
        {
            let row = format!("two saves, {how}");
            let mut desk = open_text(cx).await;
            desk.one_key("x");
            begin_save(&mut desk, by_hand, NOTE);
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
            Faults::close(&mut desk);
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
            begin_save(&mut desk, by_hand, NEW_NOTE);
            assert!(desk.fs.read_file_sync(NEW_NOTE).is_err());
            desk.one_key("backspace");
            assert_eq!(desk.look().text, "");
            faults.check_taken_back(&row, &mut desk, by_hand, (NEW_NOTE, "", &typed));
            Faults::close(&mut desk);
        }

        // Another program writes another paragraph after our words are in the file, and before the
        // save has ended.
        {
            let row = format!("another program, {how}");
            let mut desk = open_text(cx).await;
            desk.one_key("x");
            let typed = desk.look().text;
            begin_save(&mut desk, by_hand, NOTE);
            desk.one_key("backspace");
            let saved_version = |desk: &Desk| {
                desk.editor.read_with(&desk.cx, |editor, cx| {
                    let buffer = editor.buffer().read(cx).as_singleton().unwrap();
                    buffer.read(cx).saved_version().clone()
                })
            };
            let before = saved_version(&desk);
            while on_disk(&desk, NOTE) != typed {
                if !desk.cx.dispatcher.tick(false) {
                    assert!(desk.cx.dispatcher.advance_clock_to_next_timer());
                }
            }
            assert_eq!(saved_version(&desk), before, "the save has ended");
            let theirs = typed.replace("Rods", "Beams");
            desk.fs.insert_file(NOTE, theirs.into_bytes()).await;
            settle(&mut desk);
            let both = FIELDS.replace("Rods", "Beams");
            faults.check(&row, "the page", desk.look().text.as_str(), both.as_str());
            faults.check(
                &row,
                "the file",
                on_disk(&desk, NOTE).as_str(),
                both.as_str(),
            );
            faults.check(&row, "unsaved", is_unsaved(&desk), false);
            Faults::close(&mut desk);
        }

        // The save fails.
        for (is_taken_back, is_written_elsewhere) in [(false, true), (true, true), (true, false)] {
            let row = format!(
                "a failed save, {how}, taken back: {is_taken_back}, written elsewhere: \
                 {is_written_elsewhere}"
            );
            let mut desk = open_text(cx).await;
            desk.one_key("x");
            let typed = desk.look().text;
            begin_save(&mut desk, by_hand, NOTE);
            if is_taken_back {
                desk.one_key("backspace");
                assert_eq!(desk.look().text, FIELDS);
            }
            // Nothing can be written into the note; the kept versions can be.
            desk.fs.set_cannot_change_places(true);
            desk.fs.set_read_only_path(Path::new(NOTE));
            let theirs = FIELDS.replace("Rods", "Beams");
            if is_taken_back && is_written_elsewhere {
                desk.fs.insert_file(NOTE, theirs.clone().into_bytes()).await;
            }
            // What fails is told when it was asked for by hand.
            settle(&mut desk);
            if desk.cx.has_pending_prompt() {
                desk.cx.simulate_prompt_answer("OK");
                desk.pause(200);
            }
            match (is_taken_back, is_written_elsewhere) {
                // Nothing was saved, so the page still has what the file has not.
                (false, _) => {
                    faults.check(&row, "the page", desk.look().text.as_str(), typed.as_str());
                    faults.check(&row, "unsaved", is_unsaved(&desk), true);
                    desk.fs.set_read_only_path(Path::new(path!("/nowhere")));
                    desk.fs.insert_file(NOTE, theirs.clone().into_bytes()).await;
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
            Faults::close(&mut desk);
        }
    }
    assert!(faults.0.is_empty(), "\n{}", faults.0.join("\n"));
}
