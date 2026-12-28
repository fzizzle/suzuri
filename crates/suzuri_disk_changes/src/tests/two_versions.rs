//! A paragraph that was changed here and elsewhere stays as it is here, and nothing goes until it is
//! chosen. Afterwards one Undo has both again.

use markdown_live_preview::{
    Cover, CoverOf, is_live_preview_enabled, lay_cover, lay_sheet, lift_sheet, sheet_is_laid,
};
use suzuri_kept::Store;

use super::{arrivals::Desk, *};
use crate::{
    double_strokes::{ASKED, DrawnVersions},
    two_versions::{Keep, Show, Switch, Which},
};

const START: &str = "# Kiln\n\nIt holds.\n\nWarm it slowly.\n\nThe door is thick.\n\nThe floor is \
                     brick.\n\nIt cools for a day.\n";
const HERE: &str = "Warm it for two hours.";
const THERE: &str = "Warm it until noon.";
const PATH: &str = path!("/notes/note.md");

fn with(paragraph: &str) -> String {
    START.replace("Warm it slowly.", paragraph)
}

fn both() -> Option<(String, String, Which)> {
    Some((HERE.into(), THERE.into(), Which::Here))
}

impl Desk {
    /// Something here is not saved yet when the other version comes.
    async fn asked(cx: &mut TestAppContext) -> Self {
        let mut desk = Self::new(START, cx).await;
        desk.bind_keys();
        write(&desk.editor, "Warm it slowly.", HERE, &mut desk.cx);
        desk.comes_in(&with(THERE)).await;
        desk.settle();
        desk
    }

    fn bind_keys(&mut self) {
        self.cx.update(|_, cx| {
            let keymap = settings::DEFAULT_KEYMAP_PATH;
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(keymap, cx);
            cx.bind_keys(keys.unwrap());
        });
    }

    fn settle(&mut self) {
        wait(SETTLED, &self.cx);
        self.frames(200);
    }

    pub fn asks(&mut self) -> DrawnVersions {
        ASKED.take();
        self.frames(0);
        ASKED.with_borrow(DrawnVersions::clone)
    }

    fn press(&mut self, keys: &str) {
        self.frames(0);
        self.cx.simulate_keystrokes(keys);
        self.frames(50);
    }

    /// Covers everything after the paragraph that has these words.
    fn cover_after(&mut self, words: &str) {
        let place = self.text().find(words).unwrap();
        self.editor.update_in(&mut self.cx, |editor, window, cx| {
            let note = editor.buffer().read(cx).snapshot(cx);
            let below = note.anchor_before(MultiBufferOffset(place));
            lay_sheet(editor, below, window, cx);
        });
        self.frames(50);
        assert!(self.is_covered());
    }

    fn is_covered(&self) -> bool {
        self.editor
            .read_with(&self.cx, |editor, _| sheet_is_laid(editor))
    }

    fn text(&self) -> String {
        page(&self.editor, &self.cx)
    }

    /// As it is on the disk, for a program that starts now.
    async fn noted(&self) -> Vec<(String, String)> {
        let store = Store::new(path!("/kept").into());
        let questions = store.questions(self.fs.as_ref(), PATH.as_ref()).await;
        let questions = questions.unwrap();
        let open = questions.open.iter();
        open.map(|question| {
            let here = questions.text[question.place.clone()].to_string();
            (here, question.theirs.clone())
        })
        .collect()
    }

    async fn assert_asks(&mut self, here: &str) {
        let drawn = self.asks();
        assert_eq!(drawn.strokes, 1, "{drawn:?}");
        assert_eq!(self.noted().await, [(here.to_string(), THERE.to_string())]);
    }

    async fn assert_was_answered_elsewhere(&mut self) {
        self.settle();
        assert_eq!(self.text(), with(THERE));
        assert_eq!(self.asks().strokes, 0);
        assert_eq!(self.noted().await, []);
        assert!(self.has_kept(HERE).await);
    }

    async fn has_kept(&self, words: &str) -> bool {
        let store = Store::new(path!("/kept").into());
        let versions = store.versions(self.fs.as_ref(), PATH.as_ref()).await;
        for kept in versions.unwrap() {
            if self.fs.load(&kept.path).await.unwrap().contains(words) {
                return true;
            }
        }
        false
    }
}

#[gpui::test]
async fn saving_goes_on_while_it_is_asked(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    assert!(!is_told(&desk.workspace, &desk.editor, &desk.cx));
    assert_eq!(file(&desk.fs).await, with(HERE));
    desk.assert_asks(HERE).await;
    assert_eq!(desk.asks().look, None);
    assert!(desk.has_kept(THERE).await);
    assert_eq!(kept_lines(&desk.cx), [], "the strokes say it");

    // Nothing is drawn while nothing changes.
    desk.frames(1000);
    assert_eq!(desk.frame(), 0);

    write(&desk.editor, "It holds.", "It holds well.", &mut desk.cx);
    write(&desk.editor, HERE, "Warm it for three hours.", &mut desk.cx);
    desk.settle();
    assert_eq!(file(&desk.fs).await, desk.text());
    desk.assert_asks("Warm it for three hours.").await;
    assert_eq!(kept_lines(&desk.cx), []);
}

#[gpui::test]
async fn a_note_opened_alone_is_asked_about_too(cx: &mut TestAppContext) {
    let mut desk = Desk::alone(START, cx).await;
    write(&desk.editor, "Warm it slowly.", HERE, &mut desk.cx);
    desk.comes_in(&with(THERE)).await;
    desk.settle();
    assert!(!is_told(&desk.workspace, &desk.editor, &desk.cx));
    assert_eq!(file(&desk.fs).await, with(HERE));
    desk.assert_asks(HERE).await;
    assert!(desk.has_kept(THERE).await);
}

/// However long the delay is, and however long one types without a rest.
#[gpui::test]
async fn a_note_opened_alone_does_not_stay_unwritten_either(cx: &mut TestAppContext) {
    let mut desk = Desk::alone(START, cx).await;
    desk.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::AfterDelay {
                    milliseconds: settings::DelayMs(8000),
                });
            })
        });
    });
    for _ in 0..7 {
        write(&desk.editor, "It holds.", "It holds..", &mut desk.cx);
        wait(Duration::from_secs(1), &desk.cx);
    }
    assert_ne!(file(&desk.fs).await, START);
}

/// Git has put both versions into the note, and goes on with the other files. A page that has
/// something unsaved takes nothing of that, nor does it say anything too early.
#[gpui::test]
async fn nothing_comes_in_before_the_sync_is_done(cx: &mut TestAppContext) {
    during_a_sync(false, cx).await;
}

#[gpui::test]
async fn saving_by_hand_waits_until_the_sync_is_done(cx: &mut TestAppContext) {
    during_a_sync(true, cx).await;
}

async fn during_a_sync(is_saved_by_hand: bool, cx: &mut TestAppContext) {
    let mut desk = Desk::new(START, cx).await;
    write(&desk.editor, "Warm it slowly.", HERE, &mut desk.cx);
    let (store, _) = desk.cx.read(KeptVersions::store).unwrap();
    let sync = store.taking_apart();
    let there = with(THERE);
    let both = format!(
        "{}\n{START}\n{}\n{START}\n{}\n{there}\n{}\n",
        join::START,
        join::BEFORE,
        join::NEXT,
        join::THERE
    );
    desk.comes_in(&both).await;
    if is_saved_by_hand {
        answer(&desk.editor, keep_both_in_place, &mut desk.cx);
    }
    for _ in 0..20 {
        desk.settle();
        assert!(!is_told(&desk.workspace, &desk.editor, &desk.cx));
        assert_eq!(desk.text(), with(HERE));
        assert_eq!(file(&desk.fs).await, both);
    }

    desk.comes_in(&there).await;
    drop(sync);
    desk.settle();
    assert!(!is_told(&desk.workspace, &desk.editor, &desk.cx));
    assert_eq!(desk.text(), with(HERE));
    assert_eq!(file(&desk.fs).await, with(HERE));
    desk.assert_asks(HERE).await;
    assert_eq!(kept_lines(&desk.cx), []);
}

#[gpui::test]
async fn what_only_the_other_has_changed_comes_in(cx: &mut TestAppContext) {
    let mut desk = Desk::new(START, cx).await;
    write(&desk.editor, "Warm it slowly.", HERE, &mut desk.cx);
    let other = with(THERE).replace("for a day", "for two days");
    desk.comes_in(&other).await;
    desk.settle();
    let joined = with(HERE).replace("for a day", "for two days");
    assert_eq!(desk.text(), joined);
    assert_eq!(file(&desk.fs).await, joined);
    desk.assert_asks(HERE).await;
    assert!(is_said_to_be_mended(
        &desk.workspace,
        &desk.editor,
        &desk.cx
    ));
}

#[gpui::test]
async fn the_question_is_there_again_after_a_restart(cx: &mut TestAppContext) {
    let desk = Desk::asked(cx).await;
    let mut desk = desk.restart(cx).await;
    desk.settle();
    desk.assert_asks(HERE).await;
    assert_eq!(kept_lines(&desk.cx), []);
    desk.cx.dispatch_action(Show);
    assert_eq!(desk.asks().look, both());
}

/// One of a sync, for example, while the note was closed.
#[gpui::test]
async fn an_answer_from_elsewhere_ends_the_question(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.comes_in(&with(THERE)).await;
    desk.assert_was_answered_elsewhere().await;
}

#[gpui::test]
async fn an_answer_ends_the_question_of_a_closed_note(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    let fs = desk.fs.clone();
    desk.cx.update(|window, _| window.remove_window());
    desk.cx.run_until_parked();
    let text = with(THERE);
    fs.write(PATH.as_ref(), text.as_bytes()).await.unwrap();
    let mut desk = Desk::open(fs, cx).await;
    desk.assert_was_answered_elsewhere().await;
}

/// Before the file is written, what it has has to be on the disk elsewhere.
#[gpui::test]
async fn if_it_cannot_be_written_down_saving_waits(cx: &mut TestAppContext) {
    let mut desk = Desk::new(START, cx).await;
    write(&desk.editor, "Warm it slowly.", HERE, &mut desk.cx);
    desk.comes_in(&with(THERE)).await;
    desk.fs.set_full(true);
    desk.settle();
    assert!(is_told(&desk.workspace, &desk.editor, &desk.cx));
    assert_eq!(file(&desk.fs).await, with(THERE));
    assert_eq!(desk.text(), with(HERE));
    assert_eq!(desk.asks().strokes, 0);
    desk.fs.set_full(false);
    assert_eq!(desk.noted().await, []);
}

#[gpui::test]
async fn the_one_from_here_stays(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.cx.dispatch_action(Show);
    assert_eq!(desk.asks().look, both());
    desk.press("enter");
    let drawn = desk.asks();
    assert_eq!((drawn.strokes, drawn.look), (0, None));
    assert_eq!(
        drawn.said.as_deref(),
        Some("What you wrote here stays. Undo brings the other back.")
    );
    assert_eq!(desk.text(), with(HERE));
    desk.settle();
    assert_eq!(desk.noted().await, []);
    assert_eq!(file(&desk.fs).await, with(HERE));
    desk.frames(8000);
    assert_eq!(desk.asks().said, None, "it goes by itself");

    // Only the answer, and not what was typed before it.
    undo(&desk.editor, &mut desk.cx);
    assert_eq!(desk.text(), with(HERE));
    desk.assert_asks(HERE).await;
    desk.settle();
    desk.assert_asks(HERE).await;

    desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
        editor.redo(&Default::default(), window, cx)
    });
    desk.settle();
    assert_eq!(desk.asks().strokes, 0);
    assert_eq!(desk.noted().await, []);

    undo(&desk.editor, &mut desk.cx);
    undo(&desk.editor, &mut desk.cx);
    assert_eq!(desk.text(), START);
    assert!(desk.has_kept(THERE).await);
}

#[gpui::test]
async fn the_other_one_stays(cx: &mut TestAppContext) {
    take_the_other_one(true, cx).await;
}

#[gpui::test]
async fn undo_comes_before_the_other_one_is_saved(cx: &mut TestAppContext) {
    take_the_other_one(false, cx).await;
}

async fn take_the_other_one(is_saved: bool, cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.cx.dispatch_action(Show);
    desk.press("tab");
    let other = Some((HERE.into(), THERE.into(), Which::Elsewhere));
    assert_eq!(desk.asks().look, other);
    desk.press("enter");
    assert_eq!(desk.text(), with(THERE));
    let drawn = desk.asks();
    assert_eq!((drawn.strokes, drawn.look), (0, None));
    assert_eq!(
        drawn.said.as_deref(),
        Some("What came from elsewhere stays. Undo brings the other back.")
    );
    assert!(desk.has_kept(HERE).await);
    if is_saved {
        desk.settle();
        assert_eq!(desk.noted().await, []);
        assert_eq!(file(&desk.fs).await, with(THERE));
    }

    undo(&desk.editor, &mut desk.cx);
    assert_eq!(desk.text(), with(HERE));
    assert_eq!(desk.asks().strokes, 1);
    desk.settle();
    desk.assert_asks(HERE).await;
    assert_eq!(file(&desk.fs).await, with(HERE));

    // And after a restart.
    let mut desk = desk.restart(cx).await;
    desk.settle();
    desk.assert_asks(HERE).await;
}

/// The answer is given, and then the paragraph is written on.
#[gpui::test]
async fn what_is_written_after_the_answer_asks_nothing(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.cx.dispatch_action(Show);
    desk.press("tab");
    desk.press("enter");
    write(&desk.editor, THERE, "Warm it until one.", &mut desk.cx);
    desk.settle();
    assert_eq!(file(&desk.fs).await, with("Warm it until one."));
    assert_eq!(desk.asks().strokes, 0);
    assert_eq!(desk.noted().await, []);
}

#[gpui::test]
async fn escape_puts_it_off_and_writing_too(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.cx.dispatch_action(Show);
    assert!(desk.asks().look.is_some());
    desk.press("escape");
    assert_eq!(desk.asks().look, None);
    desk.assert_asks(HERE).await;

    desk.cx.dispatch_action(Show);
    desk.press("space");
    assert_eq!(desk.asks().look, None);
    assert!(desk.text().contains(' '));
    assert_eq!(desk.text().len(), with(HERE).len() + 1, "Space is a space");
    // The keys do again what they always do.
    let lines = desk.text().lines().count();
    desk.press("enter");
    assert!(desk.text().lines().count() > lines);
}

#[gpui::test]
async fn a_click_opens_it(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.frames(0);
    let stroke = desk.cx.debug_bounds("suzuri-double-stroke").unwrap();
    let paragraph = desk.y_of(HERE);
    assert!(stroke.top() < paragraph + px(20.) && paragraph < stroke.bottom());
    let (at, left) = (stroke.center(), gpui::MouseButton::Left);
    desk.cx.simulate_mouse_down(at, left, Default::default());
    let to = at + gpui::point(px(3.), px(3.));
    desk.cx.simulate_mouse_up(to, left, Default::default());
    assert_eq!(desk.asks().look, None, "a drag opens nothing");
    desk.cx.simulate_click(at, Default::default());
    assert_eq!(desk.asks().look, both());
}

#[gpui::test]
async fn space_opens_it_where_the_reader_is(cx: &mut TestAppContext) {
    let far = (0..60).map(|number| format!("Paragraph {number} says something.\n\n"));
    let start = format!("{START}\n{}The end.\n", far.collect::<String>());
    let mut desk = Desk::new(&start, cx).await;
    desk.bind_keys();
    let old = "Paragraph 30 says something.";
    write(&desk.editor, old, HERE, &mut desk.cx);
    desk.comes_in(&start.replace(old, THERE)).await;
    desk.settle();
    desk.assert_asks(HERE).await;

    desk.put_cursor("It holds.");
    desk.read();
    let top = |desk: &mut Desk| {
        let editor = desk.editor.clone();
        editor.update(&mut desk.cx, |editor, cx| editor.scroll_position(cx).y)
    };
    // Space turns the page until the paragraph is what the reader is at.
    let mut turned = 0;
    loop {
        let before = top(&mut desk);
        desk.press("space");
        desk.frames(1500);
        if desk.asks().look.is_some() {
            assert_eq!(top(&mut desk), before, "the page stays");
            break;
        }
        assert!(top(&mut desk) > before);
        turned += 1;
        if desk.asks().strokes == 1 {
            // It can be at the edge of the page. Whoever wants it goes there.
            let from_middle = desk.y_of(HERE) - desk.page().center().y;
            let line = px(29.);
            desk.scroll(f64::from(from_middle / line));
            desk.frames(200);
        }
        assert!(turned < 12);
    }
    assert!(turned > 0);

    // Space again puts it off, and the next one turns the page. Page Down always did.
    let before = top(&mut desk);
    desk.press("space");
    assert_eq!(desk.asks().look, None);
    assert_eq!(top(&mut desk), before);
    desk.press("space");
    desk.frames(1500);
    assert_eq!(desk.asks().look, None);
    assert!(top(&mut desk) > before);

    let back = before - top(&mut desk);
    desk.scroll(back);
    desk.frames(200);
    desk.press("pagedown");
    desk.frames(1500);
    assert_eq!(desk.asks().look, None);
    assert!(top(&mut desk) > before);
}

#[gpui::test]
async fn in_reading_view_the_way_back_is_told(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.read();
    desk.cx.dispatch_action(Show);
    desk.press("tab");
    desk.press("enter");
    assert_eq!(desk.text(), with(THERE));
    let said = "What came from elsewhere stays. Out of reading mode, Undo brings the other back.";
    assert_eq!(desk.asks().said.as_deref(), Some(said));
    // Out of it by now.
    desk.read();
    let said = "What came from elsewhere stays. Undo brings the other back.";
    assert_eq!(desk.asks().said.as_deref(), Some(said));
    desk.settle();
    assert_eq!(file(&desk.fs).await, with(THERE));
    assert_eq!(desk.noted().await, []);
}

/// The other version could be the solution that is covered.
#[gpui::test]
async fn nothing_is_shown_while_a_part_is_kept_from_view(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.cx.dispatch_action(Show);
    assert!(desk.asks().look.is_some());
    desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
        let note = editor.buffer().read(cx).snapshot(cx);
        let hidden = note.anchor_after(MultiBufferOffset(0))..note.anchor_before(note.len());
        lay_cover(
            editor,
            CoverOf::Exam,
            Cover::parts(vec![hidden], vec![]),
            window,
            cx,
        );
    });
    assert_eq!(desk.asks(), DrawnVersions::default());
    desk.frames(50);
    desk.cx.dispatch_action(Show);
    desk.cx.dispatch_action(Keep);
    desk.cx.dispatch_action(Switch);
    assert_eq!(desk.asks(), DrawnVersions::default());
    desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
        lay_cover(editor, CoverOf::Exam, None, window, cx)
    });
    assert_eq!(desk.asks().look, None);
    desk.assert_asks(HERE).await;
}

/// Under the reader's own sheet it waits, and nothing that is asked for lifts the sheet.
#[gpui::test]
async fn a_question_under_the_sheet_waits_unseen(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.cx.dispatch_action(Show);
    assert!(desk.asks().look.is_some());
    desk.cover_after("It holds.");
    assert_eq!(desk.asks(), DrawnVersions::default());

    desk.cx
        .dispatch_action(markdown_live_preview::reading::ToggleReadingMode);
    desk.frames(200);
    assert!(desk.is_covered());
    desk.cx.dispatch_action(Show);
    desk.cx.dispatch_action(Switch);
    desk.cx.dispatch_action(Keep);
    assert_eq!(desk.asks(), DrawnVersions::default());
    assert!(desk.is_covered());
    assert_eq!(desk.text(), with(HERE));

    desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
        assert!(lift_sheet(editor, window, cx));
    });
    desk.frames(50);
    assert_eq!(desk.asks().look, None);
    desk.assert_asks(HERE).await;
}

/// What is asked above the sheet can be answered there.
#[gpui::test]
async fn an_answer_leaves_the_sheet(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.cover_after(HERE);
    for keys in ["enter", "tab enter"] {
        desk.assert_asks(HERE).await;
        desk.cx.dispatch_action(Show);
        desk.press(keys);
        assert_eq!(desk.asks().strokes, 0);
        assert!(desk.is_covered());
        desk.cx.dispatch_action(editor::actions::Undo);
        desk.settle();
        desk.cover_after(HERE);
    }
}

/// And one that comes in does not show what is under it.
#[gpui::test]
async fn a_question_that_comes_in_leaves_the_sheet(cx: &mut TestAppContext) {
    let mut desk = Desk::new(START, cx).await;
    desk.bind_keys();
    write(&desk.editor, "Warm it slowly.", HERE, &mut desk.cx);
    desk.cover_after("It holds.");
    let theirs = with(THERE).replace("for a day", "for a week");
    desk.comes_in(&theirs).await;
    desk.settle();
    assert!(desk.text().contains("for a week"));
    assert!(desk.is_covered());
    assert_eq!(desk.asks(), DrawnVersions::default());
    assert_eq!(desk.noted().await, [(HERE.to_string(), THERE.to_string())]);
}

/// Without the drawn page the strokes are still there.
#[gpui::test]
async fn the_source_of_a_note_has_the_strokes_too(cx: &mut TestAppContext) {
    let mut desk = Desk::asked(cx).await;
    desk.cx
        .dispatch_action(markdown_live_preview::ToggleLivePreview);
    desk.frames(200);
    let is_drawn = desk
        .editor
        .read_with(&desk.cx, |editor, cx| is_live_preview_enabled(editor, cx));
    assert!(!is_drawn);
    desk.assert_asks(HERE).await;
    desk.cx.dispatch_action(Show);
    assert_eq!(desk.asks().look, both());
}

/// The sync has joined two versions of a note that is closed, or open here.
#[gpui::test]
async fn what_the_sync_asks_is_shown(cx: &mut TestAppContext) {
    let mut desk = Desk::new(START, cx).await;
    let (store, fs) = desk.cx.read(KeptVersions::store).unwrap();
    let (ours, theirs) = (with(HERE), with(THERE));
    write(&desk.editor, "Warm it slowly.", HERE, &mut desk.cx);
    desk.settle();
    assert_eq!(file(&desk.fs).await, ours);
    let read = join::blocks(START);
    let base = Base {
        text: START,
        read: &read,
    };
    let apart = join::join_apart(base, &ours, &theirs).unwrap();
    let asking = Asking {
        note: PATH.as_ref(),
        apart: &apart,
        ours: &ours,
        is_typed: false,
        theirs: &theirs,
        written: None,
    };
    store.ask(fs.as_ref(), asking).await.unwrap();
    desk.cx
        .update(|_, cx| KeptVersions::tell_asked(PATH.into(), cx));
    desk.settle();
    desk.assert_asks(HERE).await;
}

#[gpui::test]
async fn notes_safe_two_paragraphs_with_the_same_other_version(cx: &mut TestAppContext) {
    let mut desk = Desk::new(START, cx).await;
    desk.bind_keys();
    write(&desk.editor, "Warm it slowly.", HERE, &mut desk.cx);
    write(
        &desk.editor,
        "The floor is brick.",
        "Use stone.",
        &mut desk.cx,
    );
    desk.comes_in(&with(THERE).replace("The floor is brick.", THERE))
        .await;
    desk.settle();
    assert_eq!(desk.noted().await.len(), 2);
    desk.cx.dispatch_action(Show);
    assert!(desk.asks().look.is_some());
    desk.press("enter");
    desk.settle();
    assert_eq!(desk.noted().await.len(), 1, "only one choice was made");
}

#[gpui::test]
async fn a_question_for_a_joining_that_did_not_happen_is_taken_back(cx: &mut TestAppContext) {
    written_over_while_asking(false, cx).await;
}

#[gpui::test]
async fn a_question_that_ctrl_s_asked_for_nothing_is_taken_back(cx: &mut TestAppContext) {
    written_over_while_asking(true, cx).await;
}

/// The page is written on between the question and the joining, so that the joining does not
/// happen. By itself or because of Ctrl+S, the app had already noted the question down.
async fn written_over_while_asking(is_saved_by_hand: bool, cx: &mut TestAppContext) {
    let mut desk = Desk::new(START, cx).await;
    write(&desk.editor, "Warm it slowly.", HERE, &mut desk.cx);
    desk.comes_in(&with(THERE)).await;
    if is_saved_by_hand {
        desk.cx.dispatch_action(Save { save_intent: None });
    }
    let is_noted = |desk: &Desk| {
        let mut files = desk.fs.files().into_iter();
        files.any(|file| file.extension().is_some_and(|end| end == "questions"))
    };
    assert!(!is_noted(&desk));
    while !is_noted(&desk) {
        if !desk.cx.executor().tick() {
            assert!(desk.cx.dispatcher.advance_clock_to_next_timer());
        }
    }
    assert_eq!(desk.text(), with(HERE), "not joined yet");

    // Two paragraphs where there was one cannot be asked about any more.
    let split = format!("{HERE}\n\nThen more.");
    write(&desk.editor, HERE, &split, &mut desk.cx);
    desk.settle();
    assert_eq!(desk.noted().await, []);
    // Ctrl+S has asked for both to be in the note. Without it the line below the page asks.
    let is_told = is_told(&desk.workspace, &desk.editor, &desk.cx);
    assert_eq!(is_told, !is_saved_by_hand);
    let in_the_file = file(&desk.fs).await;
    assert!(in_the_file.contains(THERE), "{in_the_file}");
    assert_eq!(
        in_the_file == with(THERE),
        !is_saved_by_hand,
        "{in_the_file}"
    );
}

#[gpui::test]
async fn a_question_for_a_joining_that_could_not_be_saved_is_taken_back(cx: &mut TestAppContext) {
    let mut desk = Desk::new(START, cx).await;
    write(&desk.editor, "Warm it slowly.", HERE, &mut desk.cx);
    let there = with(THERE).replace("for a day", "for a week");
    desk.comes_in(&there).await;
    // The disk is full once the joined text is on the page, before it is in the file.
    while !desk.text().contains("for a week") {
        if !desk.cx.executor().tick() {
            assert!(desk.cx.dispatcher.advance_clock_to_next_timer());
        }
    }
    assert_eq!(desk.noted().await.len(), 1, "asked, and not saved yet");
    desk.fs.set_full(true);
    desk.settle();
    assert_eq!(file(&desk.fs).await, there);
    assert_eq!(desk.noted().await, []);
}
