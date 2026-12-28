use super::autoplay::replace_in_line;
use super::note_files::Vault;
use super::playing_page::{assert_at, click_mark, frame, frames, is_playing};
use super::slider_page::{
    TRACK, bounds, click, draw, draw_changes, five, is_focused, open, pass, place, press,
    put_cursor, text, track, views,
};
use super::*;
use crate::frames_page::Speed;
use gpui::{Bounds, KeyDownEvent, Keystroke, Pixels, px};

const NOTE: &str = "Intro\n\n![[x.html]]\n\nEnd\n";

/// As `five`, wide enough for all of the row. One way takes two seconds.
async fn open_wide(cx: &mut TestAppContext) -> Vault<'_> {
    let wide = five("a").replace("0 0 200 100", "0 0 400 100");
    let mut vault = open(cx, NOTE, &[("x.html", &wide)]).await;
    put_cursor(&mut vault, Point::new(4, 3));
    frame(&mut vault, 1_000);
    vault
}

fn speed(vault: &mut Vault) -> String {
    let view = views(vault)[0].clone();
    view.read_with(vault.cx, |view, cx| view.speed(cx).label().to_string())
}

/// The speed that is to be read in the row.
fn seen_speed(vault: &mut Vault) -> Option<String> {
    let view = views(vault)[0].clone();
    let speed = view.read_with(vault.cx, |view, _| view.seen_speed());
    speed.map(|speed| speed.label().to_string())
}

#[track_caller]
fn place_of_speed(vault: &mut Vault) -> Bounds<Pixels> {
    let view = views(vault)[0].clone();
    view.read_with(vault.cx, |view, _| view.place_of_speed())
        .expect("the row has a place for the speed")
}

/// Under the last of the other entries, past a line between them.
fn speed_in_menu(vault: &mut Vault) -> gpui::Point<Pixels> {
    let above = bounds(vault, "MENU_ITEM-Save Picture As…").center();
    let last = bounds(vault, "MENU_ITEM-Open in Browser").center();
    last + (last - above) + gpui::point(px(0.), px(8.))
}

fn move_pointer(vault: &mut Vault, position: gpui::Point<Pixels>) {
    vault
        .cx
        .simulate_mouse_move(position, None, Modifiers::default());
    draw_changes(vault);
}

fn set_speed_for_all(vault: &mut Vault, speed: f32) {
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .markdown_live_preview
                    .get_or_insert_default()
                    .diagram_speed = Some(speed);
            });
        });
    });
    vault.cx.run_until_parked();
    draw_changes(vault);
}

#[gpui::test]
async fn test_a_diagram_plays_at_its_speed(cx: &mut TestAppContext) {
    let mut vault = open_wide(cx).await;
    click_mark(&mut vault, "mdlp-page-x");
    frames(&mut vault, 2);
    assert_at(&mut vault, 2.2);
    // Another speed goes on from where it is.
    press(&mut vault, ">");
    assert_at(&mut vault, 2.2);
    frames(&mut vault, 2);
    assert_at(&mut vault, 2.5);
    press(&mut vault, ">");
    frames(&mut vault, 2);
    assert_at(&mut vault, 2.9);
    press(&mut vault, "< < <");
    assert_at(&mut vault, 2.9);
    frames(&mut vault, 2);
    assert_at(&mut vault, 3.);
    press(&mut vault, "<");
    frames(&mut vault, 2);
    assert_at(&mut vault, 3.05);
    assert!(is_playing(&mut vault, 0));

    // The rest at the end is as long as ever.
    press(&mut vault, "> > > >");
    for _ in 0..12 {
        frame(&mut vault, 25);
    }
    // It came there after 237.5 of the 300.
    frame(&mut vault, 225);
    assert_at(&mut vault, 4.);
    frame(&mut vault, 100);
    assert_at(&mut vault, 3.65);
}

#[gpui::test]
async fn test_another_speed_does_not_jump_with_reduced_motion(cx: &mut TestAppContext) {
    let mut vault = open_wide(cx).await;
    vault.cx.update(|_, cx| cx.set_reduce_motion(true));
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "home space < <");
    frame(&mut vault, 50);
    // At a quarter of the speed it takes a second to get halfway to the next.
    frame(&mut vault, 800);
    assert_eq!(place(&mut vault, 0), (0, 0.));
    press(&mut vault, "> > > >");
    assert_eq!(place(&mut vault, 0), (0, 0.));
    frame(&mut vault, 60);
    assert_eq!(place(&mut vault, 0), (1, 1.));
}

#[gpui::test]
async fn test_the_keys_for_the_speed(cx: &mut TestAppContext) {
    let mut vault = open_wide(cx).await;
    // In the text they are characters.
    vault.cx.simulate_input("<");
    assert_eq!(speed(&mut vault), "1×");
    let note = text(&mut vault);
    assert!(note.contains("End<"));

    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    for (key, expected) in [
        (">", "1.5×"),
        (">", "2×"),
        (">", "2×"),
        ("<", "1.5×"),
        ("<", "1×"),
        ("<", "0.5×"),
        ("<", "0.25×"),
        ("<", "0.25×"),
    ] {
        press(&mut vault, key);
        assert_eq!(speed(&mut vault), expected);
        assert!(!is_playing(&mut vault, 0));
    }
    // Where they are on other keys of other keyboards.
    for key in ["shift-.", "alt-x", "ctrl-alt-x"] {
        let mut keystroke = Keystroke::parse(key).expect("a key");
        keystroke.key_char = Some(">".to_string());
        vault.cx.simulate_event(KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        });
    }
    assert_eq!(speed(&mut vault), "1.5×");
    assert_eq!(place(&mut vault, 0), (2, 2.));
    assert_eq!(text(&mut vault), note);
}

#[gpui::test]
async fn play_and_speed_wait_for_a_click(cx: &mut TestAppContext) {
    let mut vault = open_wide(cx).await;
    let mark = bounds(&mut vault, "mdlp-page-x").origin + gpui::point(px(7.), px(TRACK));
    for (at, playing) in [(mark, false), (place_of_speed(&mut vault).center(), true)] {
        for (x, y, button) in [
            (5., 0., MouseButton::Left),
            (3., 3., MouseButton::Left),
            (0., 0., MouseButton::Middle),
            (4., 0., MouseButton::Left),
        ] {
            let none = Modifiers::none();
            vault.cx.simulate_mouse_down(at, MouseButton::Left, none);
            assert_eq!(is_playing(&mut vault, 0), playing);
            vault
                .cx
                .simulate_mouse_up(at + gpui::point(px(x), px(y)), button, none);
            frames(&mut vault, 3);
            if playing {
                assert_eq!(vault.cx.debug_bounds("MENU_ITEM-0.5×").is_some(), x == 4.);
            } else {
                assert_eq!(is_playing(&mut vault, 0), x == 4.);
            }
        }
    }
}

#[gpui::test]
async fn test_the_speed_is_chosen_from_a_menu(cx: &mut TestAppContext) {
    let mut vault = open_wide(cx).await;
    click_mark(&mut vault, "mdlp-page-x");
    let word = place_of_speed(&mut vault).center();
    let choose = |vault: &mut Vault, entry: &'static str| {
        draw(vault);
        let entry = bounds(vault, entry);
        click(vault, entry.center());
        frames(vault, 3);
    };
    // It takes some frames for the menu to have the keys.
    click(&mut vault, word);
    frames(&mut vault, 3);
    assert!(is_playing(&mut vault, 0));
    assert!(!is_focused(&mut vault, 0));
    // The same click takes it away again.
    click(&mut vault, word);
    frames(&mut vault, 3);
    assert_eq!(vault.cx.debug_bounds("MENU_ITEM-0.5×"), None);
    click(&mut vault, word);
    frames(&mut vault, 3);
    choose(&mut vault, "MENU_ITEM-0.5×");
    assert_eq!(speed(&mut vault), "0.5×");
    assert!(is_playing(&mut vault, 0));
    assert!(vault.cx.debug_bounds("MENU_ITEM-0.5×").is_none());

    // The keys are those of the diagram again.
    assert!(is_focused(&mut vault, 0));
    press(&mut vault, "space");
    assert!(!is_playing(&mut vault, 0));
    pass(&mut vault, 120);

    let picture = bounds(&mut vault, "mdlp-page-x").origin + gpui::point(px(100.), px(40.));
    vault
        .cx
        .simulate_mouse_down(picture, MouseButton::Right, Modifiers::default());
    frames(&mut vault, 3);
    let submenu = speed_in_menu(&mut vault);
    move_pointer(&mut vault, submenu);
    click(&mut vault, submenu);
    choose(&mut vault, "MENU_ITEM-2×");
    assert_eq!(speed(&mut vault), "2×");
    assert!(!is_playing(&mut vault, 0));
    assert!(is_focused(&mut vault, 0));
    assert_eq!(text(&mut vault), NOTE);
}

#[gpui::test]
async fn test_when_the_speed_is_seen(cx: &mut TestAppContext) {
    let mut vault = open_wide(cx).await;
    let diagram = bounds(&mut vault, "mdlp-page-x");
    let outside = gpui::point(diagram.left() + px(5.), diagram.bottom() + px(30.));
    let length = track(&mut vault, 0);
    move_pointer(&mut vault, outside);
    assert_eq!(seen_speed(&mut vault), None);
    move_pointer(&mut vault, diagram.center());
    assert_eq!(seen_speed(&mut vault).as_deref(), Some("1×"));
    move_pointer(&mut vault, outside);
    assert_eq!(seen_speed(&mut vault), None);

    // While it plays, also when the reader has gone on writing.
    click_mark(&mut vault, "mdlp-page-x");
    move_pointer(&mut vault, outside);
    put_cursor(&mut vault, Point::new(4, 3));
    assert_eq!(seen_speed(&mut vault).as_deref(), Some("1×"));
    click_mark(&mut vault, "mdlp-page-x");
    move_pointer(&mut vault, outside);
    // It has the keys.
    assert_eq!(seen_speed(&mut vault).as_deref(), Some("1×"));
    let word = place_of_speed(&mut vault).center();
    click(&mut vault, word);
    move_pointer(&mut vault, outside);
    frames(&mut vault, 3);
    // Its menu hangs from it.
    assert!(!is_focused(&mut vault, 0));
    assert_eq!(seen_speed(&mut vault).as_deref(), Some("1×"));
    press(&mut vault, "escape");
    frames(&mut vault, 3);
    put_cursor(&mut vault, Point::new(4, 3));
    assert_eq!(seen_speed(&mut vault), None);

    set_speed_for_all(&mut vault, 0.25);
    assert_eq!(seen_speed(&mut vault).as_deref(), Some("0.25×"));
    assert_eq!(track(&mut vault, 0), length);
}

#[gpui::test]
async fn test_a_narrow_row_has_no_speed(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE, &[("x.html", &five("a"))]).await;
    set_speed_for_all(&mut vault, 2.);
    assert_eq!(seen_speed(&mut vault), None);
    let end = bounds(&mut vault, "mdlp-page-x").top_right() + gpui::point(px(-3.), px(TRACK));
    click(&mut vault, end);
    frames(&mut vault, 3);
    assert!(is_focused(&mut vault, 0), "no menu has opened");
    // There it is chosen in the other menu.
    vault
        .cx
        .simulate_mouse_down(end, MouseButton::Right, Modifiers::default());
    draw(&mut vault);
    let submenu = speed_in_menu(&mut vault);
    move_pointer(&mut vault, submenu);
    draw(&mut vault);
    bounds(&mut vault, "MENU_ITEM-0.25×");
}

#[gpui::test]
async fn test_the_line_of_the_note_says_how_fast(cx: &mut TestAppContext) {
    let wide = five("a").replace("0 0 200 100", "0 0 400 100");
    let note = "Intro\n\n![[x.html|autoplay|0.5x]]\n\n![2×](y.html)\n\nEnd\n";
    let files = [("x.html", &*wide), ("y.html", &wide)];
    let mut vault = open(cx, note, &files).await;
    frames(&mut vault, 3);
    assert!(is_playing(&mut vault, 0));
    let second = views(&mut vault)[1].clone();
    let second = second.read_with(vault.cx, |view, cx| view.speed(cx).label());
    assert_eq!(second, "2×");
    assert_eq!(seen_speed(&mut vault).as_deref(), Some("0.5×"));
    let before = place(&mut vault, 0).1;
    frames(&mut vault, 4);
    assert_at(&mut vault, before + 0.2);

    // Another one counts once the cursor has left the line.
    let write = |vault: &mut Vault, old: &str, new: &str| {
        replace_in_line(vault, old, new);
        let while_writing = speed(vault);
        put_cursor(vault, Point::new(6, 0));
        frames(vault, 1);
        while_writing
    };
    assert_eq!(write(&mut vault, "0.5x", "2x"), "0.5×");
    assert_eq!(speed(&mut vault), "2×");
    assert!(is_playing(&mut vault, 0), "it plays on");
    write(&mut vault, "|autoplay|2x", "");
    assert_eq!(speed(&mut vault), "1×");
}

#[gpui::test]
async fn test_who_decides_on_the_speed(cx: &mut TestAppContext) {
    let mut vault = open_wide(cx).await;
    let view = views(&mut vault)[0].clone();
    let ask_in_line = |vault: &mut Vault, asked| {
        view.update(vault.cx, |view, cx| view.set_speed_in_line(asked, cx));
        draw_changes(vault);
    };
    set_speed_for_all(&mut vault, 1.7);
    assert_eq!(speed(&mut vault), "1.5×");
    ask_in_line(&mut vault, Some(0.6));
    assert_eq!(speed(&mut vault), "0.5×");
    ask_in_line(&mut vault, None);
    assert_eq!(speed(&mut vault), "1.5×");
    ask_in_line(&mut vault, Some(2.));

    // The reader before both, also with what is ordinary otherwise.
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "< <");
    assert_eq!(speed(&mut vault), "1×");
    ask_in_line(&mut vault, Some(0.25));
    set_speed_for_all(&mut vault, 2.);
    assert_eq!(speed(&mut vault), "1×");
}

#[test]
fn a_speed_is_one_of_five() {
    for (asked, expected) in [
        (0., "0.25×"),
        (-3., "0.25×"),
        (0.3, "0.25×"),
        (0.9, "1×"),
        (1.3, "1.5×"),
        (300., "2×"),
        (f32::INFINITY, "2×"),
    ] {
        assert_eq!(Speed::nearest(asked).label(), expected, "{asked}");
    }
}
