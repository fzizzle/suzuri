use super::frames_page::{page, svg};
use super::note_files::Vault;
use super::slider_page::{
    TRACK, bounds, click, draw, draw_changes, five, is_focused, note_has_focus, open, pass, place,
    press, put_cursor, step, text, track, views,
};
use super::*;
use gpui::{MouseDownEvent, px};
use serde_json::json;

const NOTE: &str = "Intro\n\n![[x.html]]\n\nEnd\n";

/// The next frame of the screen, some time after the last one. Returns how many
/// had asked for it.
pub(super) fn frame(vault: &mut Vault, milliseconds: u64) -> usize {
    pass(vault, milliseconds);
    let count = vault.cx.update(|window, cx| window.simulate_next_frame(cx));
    draw_changes(vault);
    count
}

pub(super) fn frames(vault: &mut Vault, count: usize) {
    for _ in 0..count {
        frame(vault, 50);
    }
}

/// A scrollbar asks for frames while it fades away.
pub(super) fn hide_scrollbars(vault: &mut Vault) {
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.editor.scrollbar.get_or_insert_default().show =
                    Some(settings::ShowScrollbar::Never);
            });
        });
    });
}

pub(super) fn is_playing(vault: &mut Vault, index: usize) -> bool {
    views(vault)[index]
        .clone()
        .read_with(vault.cx, |view, _| view.is_playing())
}

#[track_caller]
pub(super) fn assert_at(vault: &mut Vault, expected: f32) {
    let position = place(vault, 0).1;
    assert!(
        (position - expected).abs() < 1e-3,
        "{position}, not {expected}"
    );
}

pub(super) fn click_mark(vault: &mut Vault, selector: &'static str) {
    let mark = bounds(vault, selector).origin + gpui::point(px(5.), px(TRACK));
    vault.cx.simulate_click(mark, Modifiers::default());
    draw_changes(vault);
}

/// Five settings, where one way takes two seconds, playing from the third.
async fn playing(cx: &mut TestAppContext) -> Vault<'_> {
    let mut vault = open(cx, NOTE, &[("x.html", &five("a"))]).await;
    put_cursor(&mut vault, Point::new(4, 3));
    frame(&mut vault, 1_000);
    assert_eq!(frame(&mut vault, 1_000), 0, "it does not start by itself");
    click_mark(&mut vault, "mdlp-page-x");
    assert!(is_playing(&mut vault, 0));
    vault
}

#[gpui::test]
async fn test_a_diagram_plays_to_and_fro(cx: &mut TestAppContext) {
    let mut vault = playing(cx).await;
    assert_at(&mut vault, 2.);
    frames(&mut vault, 5);
    assert_at(&mut vault, 2.5);
    frames(&mut vault, 8);
    assert_at(&mut vault, 3.3);
    assert_eq!(place(&mut vault, 0).0, 3, "the numbers of a real setting");
    frames(&mut vault, 7);
    assert_at(&mut vault, 4.);
    // It rests there, and needs no frames for that.
    frame(&mut vault, 50);
    for _ in 0..4 {
        assert_eq!(frame(&mut vault, 50), 0);
        assert_at(&mut vault, 4.);
    }
    frames(&mut vault, 11);
    assert_at(&mut vault, 3.);
    frames(&mut vault, 30);
    assert_at(&mut vault, 0.);
    frames(&mut vault, 16);
    assert_at(&mut vault, 1.);
    assert_eq!(text(&mut vault), NOTE);
}

#[gpui::test]
async fn test_playing_takes_six_seconds_through_many_settings(cx: &mut TestAppContext) {
    let svgs = vec![svg(""); 61];
    let values = (0..61).collect::<Vec<_>>();
    let long = page(json!({"label": "a", "values": values, "start": 0, "svgs": svgs}));
    let mut vault = open(cx, NOTE, &[("x.html", &long)]).await;
    click_mark(&mut vault, "mdlp-page-x");
    frames(&mut vault, 60);
    assert_at(&mut vault, 30.);
}

#[gpui::test]
async fn test_what_stops_a_diagram_and_what_does_not(cx: &mut TestAppContext) {
    let mut vault = playing(cx).await;
    let origin = bounds(&mut vault, "mdlp-page-x").origin;
    let picture = origin + gpui::point(px(100.), px(40.));
    let none = Modifiers::default();
    let play_on = |vault: &mut Vault| {
        if !is_playing(vault, 0) {
            vault.cx.simulate_keystrokes("home");
            pass(vault, 120);
            vault.cx.simulate_keystrokes("space");
            draw_changes(vault);
        }
        frames(vault, 7);
        assert!(is_playing(vault, 0));
    };

    // By typing it is not stopped.
    put_cursor(&mut vault, Point::new(4, 3));
    vault.cx.simulate_input("!");
    draw_changes(&mut vault);
    frames(&mut vault, 7);
    assert!(is_playing(&mut vault, 0));
    assert!(note_has_focus(&mut vault));
    click_mark(&mut vault, "mdlp-page-x");
    assert!(!is_playing(&mut vault, 0));
    frame(&mut vault, 120);
    assert_eq!(place(&mut vault, 0), (3, 3.));
    assert_eq!(frame(&mut vault, 50), 0);

    // 0.7 is nearest to 1.
    for (key, setting) in [("space", 1), ("escape", 1), ("right", 2), ("left", 0)] {
        play_on(&mut vault);
        assert_at(&mut vault, 0.7);
        press(&mut vault, key);
        assert!(!is_playing(&mut vault, 0), "{key}");
        frame(&mut vault, 120);
        assert_eq!(place(&mut vault, 0), (setting, setting as f32), "{key}");
        assert!(is_focused(&mut vault, 0), "{key}");
    }

    play_on(&mut vault);
    click(&mut vault, picture);
    assert!(!is_playing(&mut vault, 0));
    frame(&mut vault, 120);
    assert_eq!(place(&mut vault, 0), (1, 1.));

    // The hand takes over from where it is.
    play_on(&mut vault);
    vault
        .cx
        .simulate_mouse_down(picture, MouseButton::Left, none);
    let moved = picture + gpui::point(px(20.), px(0.));
    vault
        .cx
        .simulate_mouse_move(moved, Some(MouseButton::Left), none);
    assert_at(&mut vault, 1.1);
    vault.cx.simulate_mouse_up(moved, MouseButton::Left, none);
    frame(&mut vault, 120);
    assert_eq!(place(&mut vault, 0), (1, 1.));

    // Also when it has come to rest under the hand meanwhile.
    play_on(&mut vault);
    vault
        .cx
        .simulate_mouse_down(picture, MouseButton::Left, none);
    frame(&mut vault, 120);
    assert_at(&mut vault, 1.);
    vault
        .cx
        .simulate_mouse_move(moved, Some(MouseButton::Left), none);
    assert_at(&mut vault, 1.4);

    // Started while it is held, it plays, and the hand has let go of it.
    vault.cx.simulate_keystrokes("space");
    draw_changes(&mut vault);
    frames(&mut vault, 1);
    vault
        .cx
        .simulate_mouse_move(picture, Some(MouseButton::Left), none);
    assert_at(&mut vault, 1.5);
    vault.cx.simulate_mouse_up(picture, MouseButton::Left, none);
    frames(&mut vault, 1);
    assert_at(&mut vault, 1.6);

    play_on(&mut vault);
    let track = track(&mut vault, 0);
    click(&mut vault, track.center());
    assert!(!is_playing(&mut vault, 0));
    frame(&mut vault, 120);
    assert_eq!(place(&mut vault, 0), (2, 2.));

    // Quick presses on the mark are not a double click on the diagram.
    play_on(&mut vault);
    let mark = origin + gpui::point(px(5.), px(TRACK));
    for click_count in [1, 2] {
        vault.cx.simulate_event(MouseDownEvent {
            position: mark,
            modifiers: none,
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        vault.cx.simulate_mouse_up(mark, MouseButton::Left, none);
    }
    assert!(is_playing(&mut vault, 0));
}

fn assert_waits(vault: &mut Vault) {
    frames(vault, 3);
    assert_eq!(frame(vault, 50), 0);
    assert_eq!(frame(vault, 40_000), 0);
    assert!(is_playing(vault, 0));
}

#[gpui::test]
async fn test_a_playing_diagram_waits_for_its_window(cx: &mut TestAppContext) {
    let mut vault = playing(cx).await;
    frames(&mut vault, 7);
    vault.cx.deactivate_window();
    assert_waits(&mut vault);
    assert_at(&mut vault, 2.7);
    vault.cx.update(|window, _| window.activate_window());
    vault.cx.run_until_parked();
    draw_changes(&mut vault);
    frames(&mut vault, 1);
    assert_at(&mut vault, 2.8);

    // The keys are still those of the diagram.
    assert!(is_focused(&mut vault, 0));
    press(&mut vault, "space");
    assert!(!is_playing(&mut vault, 0));
    press(&mut vault, "backspace");
    assert_eq!(text(&mut vault), NOTE);

    // As they are when the editor gives it back the focus, which it does after
    // a dialog and when the note's tab is shown again.
    let note = vault.editor.clone();
    vault
        .cx
        .update(|window, cx| window.focus(&note.focus_handle(cx), cx));
    draw(&mut vault);
    draw(&mut vault);
    press(&mut vault, "space");
    assert!(is_playing(&mut vault, 0));

    // But not anymore when the reader has gone back to the text.
    vault.cx.deactivate_window();
    draw(&mut vault);
    vault.cx.update(|window, _| window.activate_window());
    vault.cx.run_until_parked();
    draw(&mut vault);
    press(&mut vault, "space escape escape");
    draw(&mut vault);
    draw(&mut vault);
    assert!(note_has_focus(&mut vault));
    vault.cx.simulate_input("!");
    assert_eq!(text(&mut vault), "Intro\n\n![[x.html]]\n!\nEnd\n");
}

#[gpui::test]
async fn test_a_playing_diagram_waits_out_of_sight(cx: &mut TestAppContext) {
    let note = format!("![[x.html]]\n{}", "A line\n".repeat(300));
    let mut vault = open(cx, &note, &[("x.html", &five("a"))]).await;
    hide_scrollbars(&mut vault);
    click_mark(&mut vault, "mdlp-page-x");
    frames(&mut vault, 7);
    let scroll_to = |vault: &mut Vault, row: f64| {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.set_scroll_position(gpui::point(0., row), window, cx);
        });
        draw(vault);
        draw_changes(vault);
    };
    scroll_to(&mut vault, 200.);
    // Its page is let go of meanwhile.
    assert_waits(&mut vault);
    scroll_to(&mut vault, 0.);
    assert_at(&mut vault, 2.7);
    frames(&mut vault, 1);
    assert_at(&mut vault, 2.8);
}

#[gpui::test]
async fn test_a_playing_diagram_waits_under_the_sheet(cx: &mut TestAppContext) {
    let mut vault = playing(cx).await;
    put_cursor(&mut vault, Point::new(0, 0));
    frames(&mut vault, 7);
    assert_at(&mut vault, 2.7);
    step(&mut vault, ToggleSheet);
    assert_eq!(vault.cx.debug_bounds("mdlp-page-x"), None);
    assert_waits(&mut vault);
    step(&mut vault, ToggleSheet);
    assert_at(&mut vault, 2.7);
    frames(&mut vault, 1);
    assert_at(&mut vault, 2.8);
}

#[gpui::test]
async fn test_a_diagram_far_down_in_a_callout_waits(cx: &mut TestAppContext) {
    let filler = "> A line\n>\n".repeat(60);
    let note = format!("Intro\n\n> [!note] Title\n> ![[x.html]]\n>\n{filler}\nEnd\n");
    let mut vault = open(cx, &note, &[("x.html", &five("a"))]).await;
    let editor = vault.editor.clone();
    callout_body_editors(&editor, vault.cx);
    hide_scrollbars(&mut vault);
    draw(&mut vault);
    click_mark(&mut vault, "mdlp-page-x");
    frames(&mut vault, 7);
    assert_at(&mut vault, 2.7);
    // The callout is still there.
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., 30.), window, cx);
    });
    draw(&mut vault);
    assert_waits(&mut vault);
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., 0.), window, cx);
    });
    draw(&mut vault);
    draw_changes(&mut vault);
    assert_at(&mut vault, 2.7);
    frames(&mut vault, 1);
    assert_at(&mut vault, 2.8);
}

#[gpui::test]
async fn test_one_diagram_plays_at_a_time(cx: &mut TestAppContext) {
    let good = five("a");
    let note = "Intro\n\n> [!note] Title\n> ![[x.html]]\n\n![[y.html]]\n\nEnd\n";
    let mut vault = open(cx, note, &[("x.html", &good), ("y.html", &good)]).await;
    let editor = vault.editor.clone();
    callout_body_editors(&editor, vault.cx);
    draw(&mut vault);
    click_mark(&mut vault, "mdlp-page-x");
    frames(&mut vault, 7);
    click_mark(&mut vault, "mdlp-page-y");
    assert!(!is_playing(&mut vault, 0));
    assert!(is_playing(&mut vault, 1));
    frame(&mut vault, 120);
    assert_eq!(place(&mut vault, 0), (3, 3.));
    click_mark(&mut vault, "mdlp-page-x");
    assert!(is_playing(&mut vault, 0));
    assert!(!is_playing(&mut vault, 1));
}

#[gpui::test]
async fn test_with_reduced_motion_it_plays_from_setting_to_setting(cx: &mut TestAppContext) {
    let mut vault = playing(cx).await;
    vault.cx.update(|_, cx| cx.set_reduce_motion(true));
    draw_changes(&mut vault);
    // Asked for before.
    frame(&mut vault, 50);
    let mut seen = Vec::new();
    for _ in 0..60 {
        assert_eq!(frame(&mut vault, 50), 0);
        let (setting, position) = place(&mut vault, 0);
        assert_eq!(position, setting as f32);
        if seen.last() != Some(&setting) {
            seen.push(setting);
        }
    }
    // Three seconds: one to the end, the rest there, and most of the way back.
    assert_eq!(seen, [2, 3, 4, 3, 2, 1]);
}

#[gpui::test]
async fn test_a_single_setting_has_no_slider(cx: &mut TestAppContext) {
    let single = page(json!({"label": "a", "values": [1], "start": 0, "svgs": [svg("")]}));
    let mut vault = open(cx, NOTE, &[("x.html", &single)]).await;
    let diagram = bounds(&mut vault, "mdlp-page-x");
    assert_eq!(diagram.size.height, px(100.));
    click(&mut vault, diagram.center());
    press(&mut vault, "space right");
    frame(&mut vault, 50);
    assert!(!is_playing(&mut vault, 0));
    assert_eq!(place(&mut vault, 0), (0, 0.));
    assert_eq!(frame(&mut vault, 50), 0);
}

#[gpui::test]
async fn test_a_page_changed_on_disk_plays_on(cx: &mut TestAppContext) {
    let mut vault = playing(cx).await;
    frames(&mut vault, 7);
    let moved = five("a").replace("#3366cc", "#cc3366");
    vault.write("x.html", &moved).await;
    frames(&mut vault, 40);
    assert!(is_playing(&mut vault, 0));
    let before = place(&mut vault, 0).1;
    frames(&mut vault, 8);
    assert_ne!(place(&mut vault, 0).1, before);

    vault.write("x.html", "<p>An ordinary page</p>").await;
    frames(&mut vault, 40);
    assert_eq!(frame(&mut vault, 50), 0);
}

#[gpui::test]
async fn test_the_slider_keeps_its_length(cx: &mut TestAppContext) {
    let svgs = vec![svg(""); 3];
    let long = page(json!({
        "label": "Height =", "values": [1, 22, 333333], "start": 0, "unit": "m", "svgs": svgs,
    }));
    let note = "![[x.html]]\n\n![[y.html|60]]\n\nEnd\n";
    let mut vault = open(cx, note, &[("x.html", &long), ("y.html", &long)]).await;
    let diagram = bounds(&mut vault, "mdlp-page-x");
    let at_start = track(&mut vault, 0);
    assert!(at_start.size.width >= px(32.), "{at_start:?}");
    assert!(at_start.right() < diagram.right() - px(40.), "{at_start:?}");
    click(&mut vault, at_start.center());
    press(&mut vault, "end");
    frame(&mut vault, 120);
    assert_eq!(place(&mut vault, 0), (2, 2.));
    assert_eq!(track(&mut vault, 0), at_start);

    // Where the text does not fit there is still something to hold.
    let narrow = bounds(&mut vault, "mdlp-page-y");
    let track = track(&mut vault, 1);
    assert!(track.size.width > px(0.));
    assert!(track.right() < narrow.right());
}
