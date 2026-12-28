//! How long the words of the evening stay, and how they are found again.

use gpui::{Modifiers, MouseMoveEvent, ScrollDelta, ScrollEvent, UpdateGlobal as _, point};
use markdown_live_preview::{evening_line_at, evening_line_bounds};

use super::*;

/// Three notches of the wheel over the middle of the page.
fn wheel(lines: f32, cx: &mut VisualTestContext) {
    let position = point(px(450.), px(300.));
    cx.simulate_event(MouseMoveEvent {
        position,
        ..Default::default()
    });
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Lines(point(0., -lines)),
        ..Default::default()
    });
    frames(cx);
}

fn wait(milliseconds: u64, cx: &mut VisualTestContext) {
    cx.executor()
        .advance_clock(Duration::from_millis(milliseconds));
    frames(cx);
}

fn is_shown(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("evening-words-away").is_some()
}

/// The foot of the line that the words are under.
fn foot_of_line(note: &Entity<Editor>, row: u32, cx: &mut VisualTestContext) -> Option<Pixels> {
    cx.update(|_, cx| {
        let text = note.read(cx).buffer().read(cx).snapshot(cx);
        let at = text.anchor_before(Point::new(row, 0));
        let line = evening_line_at(note, at, cx)?;
        Some(evening_line_bounds(note, &line, cx)?.bottom())
    })
}

fn foot_of_page(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Pixels {
    note.read_with(cx, |note, _| {
        note.drawn_text().expect("a page").bounds().bottom()
    })
}

#[gpui::test]
async fn the_words_stay_while_the_page_is_read(cx: &mut TestAppContext) {
    let source = format!("{NOTE}\n{}", "Read the scale.\n\n".repeat(60));
    let (desk, cx) = Desk::with_note(&source, cx).await;
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    frames(cx);
    let line_height = |cx: &mut VisualTestContext| {
        note.update_in(cx, |note, window, cx| {
            let text = &note.style(cx).text;
            text.line_height_in_pixels(window.rem_size())
        })
    };
    let written = line_height(cx);
    cx.dispatch_action(ToggleReadingMode);
    frames(cx);
    assert_ne!(line_height(cx), written);
    assert!(is_shown(cx), "the words are on the page that is read");

    wheel(3., cx);
    wait(200, cx);
    assert!(has_room(&note, cx), "they are on the page after the wheel");
    wheel(40., cx);
    wheel(-80., cx);
    assert!(has_room(&note, cx), "and when the reader is back");
    cx.simulate_keystrokes("f13");
    wait(200, cx);
    assert!(has_room(&note, cx), "a key does not take them away");
    assert_eq!(cx.update(|window, cx| window.simulate_next_frame(cx)), 0);
    cx.simulate_keystrokes("escape");
    wait(200, cx);
    assert!(!has_room(&note, cx), "nothing is left open under the line");
}

#[gpui::test]
async fn the_words_are_in_sight_when_the_note_opens(cx: &mut TestAppContext) {
    let source = "Read the scale.\n\n".repeat(80);
    for (row, long) in [(60, false), (36, true), (158, true)] {
        let (desk, cx) = Desk::with_note(&source, cx).await;
        // The page is left at its top, with the line far below it.
        desk.note.update_in(cx, |note, window, cx| {
            let text = note.buffer().read(cx).snapshot(cx);
            let line = Spot::new(Point::new(row, 0), &text);
            let words = "Check it. ".repeat(if long { 30 } else { 1 });
            note.set_evening_place(Some(line), Some(words), window, cx);
        });
        desk.close(cx).await;
        let note = desk.open(path!("/notes/Intervals.md"), cx).await;
        for _ in 0..12 {
            frames(cx);
        }
        assert!(has_room(&note, cx), "{row}");
        let bottom = foot_of_line(&note, row, cx).expect("the line is on the page");
        let page = foot_of_page(&note, cx);
        let least = px(if long { 90. } else { 40. });
        assert!(page - bottom > least, "{row}: {bottom:?} of {page:?}");
    }
}

#[gpui::test]
async fn a_line_in_sight_stays_where_it_is_when_its_words_come(cx: &mut TestAppContext) {
    let source = "Read the scale.\n\n".repeat(80);
    let (desk, cx) = Desk::with_note(&source, cx).await;
    desk.at(30, cx);
    desk.note.update_in(cx, |note, window, cx| {
        note.set_scroll_position(point(0., 24.4), window, cx);
    });
    frames(cx);
    let top_of_line = |note: &Entity<Editor>, cx: &mut VisualTestContext| {
        note.update_in(cx, |note, window, cx| {
            let map = note.display_snapshot(cx);
            let line = map.buffer_snapshot().anchor_before(Point::new(30, 0));
            note.window_y_of_text(line, &map, window, cx)
                .expect("the note is drawn")
                .start
        })
    };
    let before = top_of_line(&desk.note, cx);
    let mut moved = Vec::new();
    let mut look = |when, note: &Entity<Editor>, cx: &mut VisualTestContext| {
        for _ in 0..4 {
            frames(cx);
        }
        assert!(has_room(note, cx), "{when}");
        let top = top_of_line(note, cx);
        if (top - before).abs() > px(1.) {
            moved.push((when, top));
        }
    };
    ask_and_write(&desk, cx);
    look("as they are written", &desk.note, cx);
    cx.simulate_keystrokes("enter enter x");
    release("x", cx);
    wait(2000, cx);
    assert!(desk.evening(cx).is_none());
    look("as they are left", &desk.note, cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    look("as the note opens", &note, cx);
    cx.simulate_keystrokes("escape");
    wait(200, cx);
    cx.dispatch_action(GoodNightWords);
    look("as they are called back", &note, cx);
    assert!(moved.is_empty(), "from {before:?}: {moved:?}");
}

#[gpui::test]
async fn a_page_that_somebody_moved_is_left_there(cx: &mut TestAppContext) {
    let source = "Read the scale.\n\n".repeat(80);
    let (desk, cx) = Desk::with_note(&source, cx).await;
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    // As a link to a heading does.
    note.update_in(cx, |note, window, cx| {
        note.set_scroll_position(point(0., 70.), window, cx);
    });
    for _ in 0..12 {
        frames(cx);
    }
    let y = note.update(cx, |note, cx| note.scroll_position(cx).y);
    assert!(y > 60., "{y}");
}

/// Whoever has pressed a key is at work in the note, and the words no longer move it.
#[gpui::test]
async fn the_page_is_the_readers_after_the_first_key(cx: &mut TestAppContext) {
    let source = "Read the scale.\n\n".repeat(80);
    let (desk, cx) = Desk::with_note(&source, cx).await;
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    let scrolled = |height, cx: &mut VisualTestContext| {
        cx.simulate_resize(size(px(900.), px(height)));
        frames(cx);
        note.update(cx, |note, cx| note.scroll_position(cx).y)
    };
    assert_eq!(scrolled(650., cx), 0.);
    assert!(scrolled(150., cx) > 0., "the words are kept in sight");
    assert_eq!(scrolled(650., cx), 0.);
    cx.simulate_keystrokes("f13");
    wait(200, cx);
    assert!(is_shown(cx));
    assert_eq!(scrolled(150., cx), 0.);
}

mod leave {
    gpui::actions!(evening_test, [Leave]);
}

#[gpui::test]
async fn a_key_that_closes_the_window_does_so_out_of_the_dark(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let left = Rc::new(std::cell::Cell::new(false));
    cx.update(|_, cx| {
        cx.bind_keys([gpui::KeyBinding::new("ctrl-q", leave::Leave, None)]);
        let left = left.clone();
        cx.on_action(move |_: &leave::Leave, _| left.set(true));
    });
    desk.at(4, cx);
    cx.dispatch_action(GoodNight);
    draw(cx);
    cx.simulate_input("compare the slopes");
    cx.simulate_keystrokes("enter enter");
    draw(cx);
    cx.simulate_keystrokes("ctrl-q");
    assert!(left.get());
    assert_eq!(desk.words(cx).as_deref(), Some("compare the slopes"));
}

#[gpui::test]
async fn escape_puts_the_words_away_and_the_line_brings_them_back(cx: &mut TestAppContext) {
    let source = format!("{NOTE}\n{}", "Read the scale.\n\n".repeat(60));
    let (desk, cx) = Desk::with_note(&source, cx).await;
    assert!(!is_offered(cx), "nothing was left here");
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    frames(cx);
    let words =
        |cx: &mut VisualTestContext| note.read_with(cx, |note, cx| note.evening_place(cx).1);

    // Out of sight they do not hear Escape.
    wheel(40., cx);
    cx.simulate_keystrokes("escape");
    wait(200, cx);
    assert_eq!(words(cx).as_deref(), Some("Check the sum."));
    wheel(-80., cx);
    assert!(has_room(&note, cx));
    cx.simulate_keystrokes("escape");
    wait(200, cx);
    assert!(!has_room(&note, cx));
    assert_eq!(words(cx), None);

    // From far away in the note.
    wheel(40., cx);
    assert!(foot_of_line(&note, 4, cx).is_none());
    assert!(is_offered(cx));
    cx.dispatch_action(GoodNightWords);
    for _ in 0..4 {
        frames(cx);
    }
    assert!(has_room(&note, cx) && foot_of_line(&note, 4, cx).is_some());
    wait(5000, cx);
    assert!(has_room(&note, cx));

    // They do not come by themselves the next time, and can still be had.
    drop(note);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    frames(cx);
    frames(cx);
    assert!(!has_room(&note, cx) && is_offered(cx));
}

fn is_offered(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| window.is_action_available(&GoodNightWords, cx))
}

#[gpui::test]
async fn words_go_when_the_note_is_written_in_and_can_be_had_back(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    frames(cx);
    cx.simulate_keystrokes("x");
    wait(200, cx);
    assert!(!has_room(&note, cx));
    cx.dispatch_action(GoodNightWords);
    frames(cx);
    assert!(has_room(&note, cx));
}

#[gpui::test]
async fn a_click_on_the_way_out_puts_the_words_away(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    frames(cx);
    let hint = cx.debug_bounds("evening-words-away").expect("the hint");
    // On the words themselves, and then on the small line below them.
    for (up, stays) in [(28., true), (0., false)] {
        let at = hint.center() - point(px(0.), px(up));
        cx.simulate_click(at, Modifiers::default());
        wait(200, cx);
        assert_eq!(has_room(&note, cx), stays, "{up}");
    }
}

#[gpui::test]
async fn what_is_open_hears_escape_before_the_words(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    frames(cx);
    let is_open = Rc::new(std::cell::Cell::new(true));
    note.update(cx, |note, cx| {
        let layer = Rc::new(OverThePage(is_open.clone()));
        set_page_layer(note, LayerOwner::Study, Some(layer), cx);
    });
    frames(cx);
    cx.simulate_keystrokes("escape");
    wait(200, cx);
    assert!(!is_open.get() && has_room(&note, cx));
    cx.simulate_keystrokes("escape");
    wait(200, cx);
    assert!(!has_room(&note, cx));
}

#[gpui::test]
async fn the_words_make_way_and_come_back(cx: &mut TestAppContext) {
    let source = format!("{NOTE}\n{}", "Read the scale.\n\n".repeat(60));
    let (desk, cx) = Desk::with_note(&source, cx).await;
    desk.keep_words(cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    frames(cx);
    let opening = |cx: &mut VisualTestContext| note.read_with(cx, |note, cx| note.opening(cx));
    let ours = opening(cx);
    assert!(ours.is_some());

    // For what asks for the room in the page, which gives it back.
    let theirs = note.read_with(cx, |note, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        Some((text.anchor_after(Point::new(2, 0)), px(75.)))
    });
    note.update(cx, |note, cx| note.set_opening(theirs, cx));
    wait(100, cx);
    assert_eq!(opening(cx), theirs);
    note.update(cx, |note, cx| note.set_opening(ours, cx));
    wait(100, cx);
    assert_eq!(opening(cx), ours);

    // For what keeps a part of the note off the page.
    keep_off(&note, cx);
    frames(cx);
    assert!(!has_room(&note, cx));
    note.update_in(cx, |note, window, cx| {
        markdown_live_preview::lay_cover(
            note,
            markdown_live_preview::CoverOf::Exam,
            None,
            window,
            cx,
        );
    });
    frames(cx);
    frames(cx);
    assert!(has_room(&note, cx));

    // And for another good night, that is not said in the end, here or where they are out of sight.
    let before = opening(cx);
    for row in [4, 80] {
        note.update_in(cx, |note, window, cx| {
            note.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([Point::new(row, 2)..Point::new(row, 2)])
            });
        });
        frames(cx);
        cx.dispatch_action(GoodNight);
        frames(cx);
        cx.simulate_input("Check each reading.");
        frames(cx);
        assert!(has_room(&note, cx));
        cx.simulate_keystrokes("escape");
        frames(cx);
        assert!(desk.evening(cx).is_none());
        assert_eq!(opening(cx), before, "from row {row}");
    }
}

#[gpui::test]
async fn a_light_without_words_goes_when_the_page_is_moved(cx: &mut TestAppContext) {
    let source = format!("{NOTE}\n{}", "Read the scale.\n\n".repeat(60));
    let (desk, cx) = Desk::with_note(&source, cx).await;
    desk.note.update_in(cx, |note, window, cx| {
        let text = note.buffer().read(cx).snapshot(cx);
        let line = Spot::new(Point::new(4, 0), &text);
        note.set_evening_place(Some(line), None, window, cx);
    });
    desk.close(cx).await;
    let _note = desk.open(path!("/notes/Intervals.md"), cx).await;
    frames(cx);
    wait(700, cx);
    wheel(1., cx);
    wait(200, cx);
    // It would fade by itself about now.
    wait(1800, cx);
    assert_eq!(cx.update(|window, cx| window.simulate_next_frame(cx)), 0);
}

/// Asks at the line about the readings, and writes without saying it.
fn write_words(desk: &Desk, cx: &mut VisualTestContext) {
    desk.at(4, cx);
    ask_and_write(desk, cx);
}

fn ask_and_write(desk: &Desk, cx: &mut VisualTestContext) {
    cx.dispatch_action(GoodNight);
    draw(cx);
    cx.simulate_input("check the sum");
    assert_eq!(desk.words(cx), None, "nothing is said yet");
}

#[gpui::test]
async fn words_stay_when_the_note_closes_over_the_question(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    let path = path!("/notes/Intervals.md");
    write_words(&desk, cx);
    desk.close(cx).await;
    let note = desk.open(path, cx).await;
    frames(cx);
    assert!(desk.evening(cx).is_none() && has_room(&note, cx));
    let words =
        |cx: &mut VisualTestContext| note.read_with(cx, |note, cx| note.evening_place(cx).1);
    assert_eq!(words(cx).as_deref(), Some("check the sum"));
    // They are like any others from then on.
    cx.simulate_keystrokes("escape");
    wait(200, cx);
    assert!(!has_room(&note, cx) && is_offered(cx));
    assert_eq!(words(cx), None);
}

#[gpui::test]
async fn words_stay_when_the_window_closes_over_the_question(cx: &mut TestAppContext) {
    let mut app = cx.clone();
    let (desk, cx) = Desk::new(cx).await;
    write_words(&desk, cx);
    let fs = desk.fs.clone();
    let root = cx.update(|window, _| window.window_handle().downcast::<MultiWorkspace>());
    drop(desk);
    root.expect("the window")
        .update(cx, |root, window, cx| {
            root.close_window(&workspace::CloseWindow, window, cx);
        })
        .expect("the window is open");
    cx.run_until_parked();
    assert!(app.update(|cx| cx.windows()).is_empty());

    let (desk, cx) = Desk::window(fs, &mut app).await;
    frames(cx);
    assert!(has_room(&desk.note, cx));
    assert_eq!(desk.words(cx).as_deref(), Some("check the sum"));
}

#[gpui::test]
async fn words_that_were_given_up_do_not_come_back(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    for is_clicked in [false, true] {
        let desk = Desk {
            note: desk.open(path!("/notes/Intervals.md"), cx).await,
            fs: desk.fs.clone(),
            workspace: desk.workspace.clone(),
            drew_unparsed: false,
        };
        draw(cx);
        write_words(&desk, cx);
        draw(cx);
        if is_clicked {
            let back = cx.debug_bounds("evening-back").expect("the hint");
            cx.simulate_click(back.center(), Modifiers::default());
        } else {
            cx.simulate_keystrokes("escape");
        }
        draw(cx);
        assert!(desk.evening(cx).is_none());
        desk.close(cx).await;
        let note = desk.open(path!("/notes/Intervals.md"), cx).await;
        frames(cx);
        assert!(!has_room(&note, cx), "{is_clicked}");
        assert!(!is_offered(cx));
        drop(note);
        desk.close(cx).await;
    }
}

#[gpui::test]
async fn words_stay_where_notes_open_at_their_top(cx: &mut TestAppContext) {
    let source = format!("{NOTE}\n{}", "Read the scale.\n\n".repeat(60));
    let (desk, cx) = Desk::with_note(&source, cx).await;
    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.restore_on_file_reopen = Some(false);
            });
        });
    });
    let path = path!("/notes/Intervals.md");
    write_words(&desk, cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(desk.words(cx).as_deref(), Some("check the sum"));
    desk.close(cx).await;
    let note = desk.open(path, cx).await;
    frames(cx);
    assert!(has_room(&note, cx));

    // Whoever works on there has read them.
    cx.simulate_keystrokes("x");
    wait(200, cx);
    assert!(!has_room(&note, cx) && is_offered(cx));
    note.update_in(cx, |note, window, cx| {
        note.set_scroll_position(point(0., 40.), window, cx);
        note.undo(&editor::actions::Undo, window, cx);
    });
    drop(note);
    desk.close(cx).await;
    let note = desk.open(path, cx).await;
    frames(cx);
    assert!(!has_room(&note, cx));
    assert_eq!(note.update(cx, |note, cx| note.scroll_position(cx).y), 0.);
}

#[gpui::test]
async fn escape_does_not_clear_another_windows_draft(cx: &mut TestAppContext) {
    let mut app = cx.clone();
    let (a, first) = Desk::new(cx).await;
    let (b, second) = Desk::window(a.fs.clone(), &mut app).await;
    write_words(&a, first);
    draw(first);
    write_words(&b, second);
    second.simulate_input(" again");
    draw(second);
    let draft = |cx: &mut VisualTestContext| {
        b.note
            .read_with(cx, |note, cx| note.note_work(cx).draft.map(|d| d.words))
    };
    assert_eq!(draft(second).as_deref(), Some("check the sum again"));
    first.update(|window, _| window.activate_window());
    draw(first);
    first.simulate_keystrokes("escape");
    draw(first);
    assert!(a.evening(first).is_none());
    assert_eq!(draft(second).as_deref(), Some("check the sum again"));
}

#[gpui::test]
async fn draft_without_restoring_the_page(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(cx).await;
    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.restore_on_file_reopen = Some(false)
            })
        })
    });
    write_words(&desk, cx);
    desk.close(cx).await;
    let note = desk.open(path!("/notes/Intervals.md"), cx).await;
    frames(cx);
    assert_eq!(
        note.read_with(cx, |note, cx| note.evening_place(cx).1)
            .as_deref(),
        Some("check the sum")
    );
}

#[gpui::test]
async fn another_window_does_not_read_an_unfinished_evening(cx: &mut TestAppContext) {
    let mut app = cx.clone();
    let (a, first) = Desk::new(cx).await;
    write_words(&a, first);
    wait(2000, first);
    let (b, second) = Desk::window(a.fs.clone(), &mut app).await;
    frames(second);
    assert_eq!(b.words(second), None);
    first.update(|window, _| window.activate_window());
    draw(first);
    first.simulate_keystrokes("escape");
    draw(first);
    assert!(a.evening(first).is_none());
    assert_eq!(b.words(second), None);
    assert!(
        b.note
            .read_with(second, |note, cx| note.note_work(cx).draft.is_none())
    );
}

#[gpui::test]
async fn quitting_while_typing_writes_the_words_to_the_database(cx: &mut TestAppContext) {
    quit_while_typing(false, cx).await;
}

/// No tab is brought back then, and the note keeps its place all the same.
#[gpui::test]
async fn quitting_by_the_action_with_an_empty_start_writes_the_words(cx: &mut TestAppContext) {
    quit_while_typing(true, cx).await;
}

async fn quit_while_typing(by_action_with_empty_start: bool, cx: &mut TestAppContext) {
    let app = cx.clone();
    let (desk, cx) = Desk::new(cx).await;
    let state = desk
        .workspace
        .read_with(cx, |workspace, _| workspace.app_state().clone());
    let database = cx.update(|_, cx| {
        workspace::init(state, cx);
        db::AppDatabase::global(cx).clone()
    });
    // A window of the app has a place in the database, and quitting waits for what goes there.
    desk.workspace
        .update(cx, |workspace, _| workspace.set_random_database_id());
    write_words(&desk, cx);
    if by_action_with_empty_start {
        cx.update_global(|store: &mut SettingsStore, cx| {
            store.update_user_settings(cx, |settings| {
                let empty = settings::RestoreOnStartupBehavior::EmptyTab;
                settings.workspace.restore_on_startup = Some(empty);
            })
        });
        // What the Quit action does before it closes the app.
        let windows = [cx.update(|window, _| window.window_handle().downcast().unwrap())];
        let ready = cx.spawn(|mut cx| async move {
            workspace::prepare_windows_to_quit(&windows, &mut cx).await
        });
        assert!(ready.await);
    }
    drop(desk);
    app.quit();
    let place = database
        .select_row::<String>("SELECT place FROM suzuri_note_places")
        .unwrap()()
    .unwrap();
    assert!(place.is_some_and(|place| place.contains("check the sum")));
}

#[gpui::test]
async fn the_words_are_shown_again_after_a_start(cx: &mut TestAppContext) {
    let source = "## A heading\n\nPlain words.\n\n> [!tip]- A hint\n> Under it.\n\n\
        | Key | Count |\n| --- | --- |\n| a | 3 |\n\n- one item\n\n\
        $$\n\\begin{aligned}\nx &= 3 \\\\\ny &= 4\n\\end{aligned}\n$$\n\n\
        ![[drawing.svg|200]]\n\nThe end.";
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"/>"#;
    let (mut lost, mut early) = (Vec::new(), Vec::new());
    for under in [
        "## A heading",
        "Plain words.",
        "> [!tip]",
        "| Key",
        "- one item",
        "$$",
        "y &= 4",
        "![[drawing",
        "The end.",
    ] {
        let mut app = cx.new_app();
        let (desk, cx) = Desk::with_note(source, &mut app).await;
        desk.fs
            .insert_file(path!("/notes/drawing.svg"), svg.into())
            .await;
        let row = source[..source.find(under).expect("in the note")]
            .matches('\n')
            .count();
        desk.note.update_in(cx, |note, window, cx| {
            let text = note.buffer().read(cx).snapshot(cx);
            let line = Spot::new(Point::new(row as u32, 0), &text);
            note.set_evening_place(Some(line), Some("Numbers.".into()), window, cx);
        });
        desk.close(cx).await;
        let (desk, cx) = Desk::started(desk.fs.clone(), true, &mut app).await;
        wait(3000, cx);
        if cx.debug_bounds("evening-words-away").is_none() {
            lost.push(under);
        }
        if desk.drew_unparsed {
            early.push(under);
        }
    }
    assert!(lost.is_empty(), "lost under {lost:?}");
    assert!(early.is_empty(), "drawn before the parse under {early:?}");
}
