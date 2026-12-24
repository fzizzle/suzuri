//! A diagram with a slider in a note being read. It works as in one being written, only that the
//! page around it has other measures, and no cursor to give the keys back to.

use super::note_files::Vault;
use super::slider_page::{
    TRACK, bounds, click, draw, five, is_focused, note_has_focus, open, pass, place, put_cursor,
    text, track, views,
};
use super::*;
use crate::reading::{is_reading, measures::Measures};
use gpui::px;

fn note_with(before: &str) -> String {
    let lines = (0..40)
        .map(|index| format!("para{index:03}\n\n"))
        .collect::<String>();
    format!("{before}![[x.html]]\n\nBelow\n\n{lines}")
}

async fn written<'a>(cx: &'a mut TestAppContext, note: &str) -> Vault<'a> {
    let mut vault = open(cx, note, &[("x.html", &five("a"))]).await;
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                // It asks for frames while it fades away.
                settings.editor.scrollbar.get_or_insert_default().show =
                    Some(settings::ShowScrollbar::Never);
            });
        });
        let bindings = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        )
        .expect("the default keymap");
        cx.bind_keys(bindings);
    });
    vault.cx.simulate_resize(gpui::size(px(900.), px(600.)));
    draw(&mut vault);
    vault
}

async fn read<'a>(cx: &'a mut TestAppContext, note: &str) -> Vault<'a> {
    let mut vault = written(cx, note).await;
    switch(&mut vault);
    assert!(reads(&mut vault));
    vault
}

fn switch(vault: &mut Vault) {
    vault.cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-e"
    } else {
        "ctrl-e"
    });
    frames(vault);
}

fn reads(vault: &mut Vault) -> bool {
    vault
        .editor
        .read_with(vault.cx, |editor, _| is_reading(editor))
}

/// The next frame of the screen. Returns how many had asked for it.
fn frame(vault: &mut Vault) -> usize {
    pass(vault, 16);
    let count = vault.cx.update(|window, cx| window.simulate_next_frame(cx));
    vault.cx.run_until_parked();
    count
}

fn frames(vault: &mut Vault) {
    for _ in 0..25 {
        frame(vault);
    }
}

fn press(vault: &mut Vault, keys: &str) {
    vault.cx.simulate_keystrokes(keys);
    frames(vault);
}

/// In lines.
fn scrolled(vault: &mut Vault) -> f64 {
    vault.editor.update(vault.cx, |editor, cx| {
        let row = editor.scroll_position(cx).y;
        editor.display_snapshot(cx).visual_y_for_row(row)
    })
}

/// How far the text after the diagram is under it, in lines.
fn room_below(vault: &mut Vault) -> f32 {
    let diagram = bounds(vault, "mdlp-page-x");
    vault
        .editor
        .update_in(vault.cx, |editor, window, cx| {
            let offset = editor.text(cx).find("Below").expect("the text below");
            let map = editor.display_snapshot(cx);
            let position = map
                .buffer_snapshot()
                .anchor_after(MultiBufferOffset(offset));
            let y = editor.window_y_of_text(position, &map, window, cx)?.start;
            Some((y - diagram.bottom()) / Measures::new(cx).line_height())
        })
        .expect("the text below is drawn")
}

#[gpui::test]
async fn test_a_slider_works_on_a_page(cx: &mut TestAppContext) {
    let note = note_with("Intro\n\n");
    let mut vault = read(cx, &note).await;
    let diagram = bounds(&mut vault, "mdlp-page-x");
    assert_eq!(diagram.size, gpui::size(px(200.), px(136.)));
    let left = vault.editor.read_with(vault.cx, |editor, cx| {
        let bounds = editor.last_bounds().expect("the note is drawn");
        bounds.left() + (bounds.size.width - Measures::new(cx).column_width()) / 2.
    });
    assert!((diagram.left() - left).abs() <= px(1.), "in the column");

    // By the hand, on the picture and on the slider.
    let at = |x: f32, y: f32| diagram.origin + gpui::point(px(x), px(y));
    let none = Modifiers::none();
    let held = Some(MouseButton::Left);
    vault
        .cx
        .simulate_mouse_down(at(100., 40.), MouseButton::Left, none);
    vault.cx.simulate_mouse_move(at(140., 40.), held, none);
    vault
        .cx
        .simulate_mouse_up(at(140., 40.), MouseButton::Left, none);
    frames(&mut vault);
    assert_eq!(place(&mut vault, 0), (3, 3.));
    let track = track(&mut vault, 0);
    vault.cx.simulate_click(track.right_center(), none);
    frames(&mut vault);
    assert_eq!(place(&mut vault, 0), (4, 4.));

    // It plays, and only then asks for frames.
    assert_eq!(frame(&mut vault), 0);
    vault.cx.simulate_click(at(5., TRACK), none);
    frames(&mut vault);
    let position = place(&mut vault, 0).1;
    assert!(position < 4. && position > 0., "{position}");
    assert!(frame(&mut vault) > 0);
    vault.cx.simulate_keystrokes("space");
    frames(&mut vault);
    assert_eq!(frame(&mut vault), 0);
    assert_eq!(scrolled(&mut vault), 0., "the key was not for the page");

    // By the keys. Escape leads to the start, and then to the text, which stays where it is.
    press(&mut vault, "home right");
    assert_eq!(place(&mut vault, 0), (1, 1.));
    press(&mut vault, "escape");
    assert_eq!(place(&mut vault, 0), (2, 2.));
    assert!(is_focused(&mut vault, 0));
    press(&mut vault, "escape");
    assert!(note_has_focus(&mut vault));
    assert_eq!(scrolled(&mut vault), 0.);

    // The arrows go on down the page and back.
    click(&mut vault, at(100., 40.));
    press(&mut vault, "down");
    assert!(note_has_focus(&mut vault));
    assert!((scrolled(&mut vault) - 3.).abs() < 0.05);
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "up");
    assert!(note_has_focus(&mut vault));
    assert!(scrolled(&mut vault).abs() < 0.05);
    assert_eq!(text(&mut vault), note);
    assert_eq!(place(&mut vault, 0).0, 2);
}

/// A page gives a block more room above where the note has no blank line for it.
#[gpui::test]
async fn test_a_slider_is_as_high_as_it_is_on_a_page(cx: &mut TestAppContext) {
    let mut vault = written(cx, "Nothing yet\n").await;
    for before in ["", "Intro\n\n", "# Title\n", "> [!note] Box\n> text\n\n"] {
        vault.editor.update_in(vault.cx, |editor, window, cx| {
            editor.set_text(note_with(before), window, cx)
        });
        put_cursor(&mut vault, Point::new(4, 0));
        switch(&mut vault);
        assert!(reads(&mut vault));
        press(&mut vault, "home");
        let diagram = bounds(&mut vault, "mdlp-page-x");
        assert_eq!(diagram.size, gpui::size(px(200.), px(136.)), "{before:?}");
        let room = room_below(&mut vault);
        assert!(room > 0. && room < 1.5, "{room} lines after {before:?}");
        for _ in 0..5 {
            assert_eq!(frame(&mut vault), 0, "{before:?}");
        }
        draw(&mut vault);
        assert_eq!(bounds(&mut vault, "mdlp-page-x"), diagram, "{before:?}");

        // Its height is a whole number of lines again when the note is written.
        switch(&mut vault);
        assert!(!reads(&mut vault));
        let diagram = bounds(&mut vault, "mdlp-page-x");
        assert_eq!(diagram.size, gpui::size(px(200.), px(136.)), "{before:?}");
        assert_eq!(frame(&mut vault), 0, "{before:?}");
    }
}

#[gpui::test]
async fn test_a_slider_in_a_box_on_a_page(cx: &mut TestAppContext) {
    let note = "Intro\n\n> [!note] Box\n> ![[x.html]]\n\nEnd\n";
    let mut vault = read(cx, note).await;
    let diagram = bounds(&mut vault, "mdlp-page-x");
    assert_eq!(diagram.size, gpui::size(px(200.), px(136.)));
    click(&mut vault, diagram.center());
    press(&mut vault, "right");
    assert_eq!(place(&mut vault, 0), (3, 3.));
    press(&mut vault, "escape escape");
    assert!(note_has_focus(&mut vault));
    assert_eq!(frame(&mut vault), 0);
    assert_eq!(text(&mut vault), note);
}

/// The colours of the rectangles of this size, give or take a pixel. A round one is painted in
/// several pieces.
fn colors_of_size(vault: &mut Vault, size: gpui::Size<Pixels>) -> Vec<gpui::Background> {
    draw(vault);
    let (quads, scale) = vault
        .cx
        .update(|window, _| (window.painted_quads(), window.scale_factor()));
    quads
        .into_iter()
        .filter(|quad| {
            let difference = quad.bounds.size - size.scale(scale);
            difference.width.0.abs() <= 1. && difference.height.0.abs() <= 1.
        })
        .map(|quad| quad.background)
        .collect()
}

/// Settings that ask for calm have borders that are not there.
#[gpui::test]
async fn test_the_track_is_seen_without_borders(cx: &mut TestAppContext) {
    let mut vault = written(cx, &note_with("Intro\n\n")).await;
    vault.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.experimental_theme_overrides = Some(settings::ThemeStyleContent {
                    colors: settings::ThemeColorsContent {
                        border: Some("#00000000".to_string().into()),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            });
        });
    });
    frames(&mut vault);
    let track = track(&mut vault, 0);
    let colors = colors_of_size(&mut vault, track.size);
    assert!(colors.iter().any(|color| !color.is_transparent()));
}

/// Its paper is the box, not the page around that.
#[gpui::test]
async fn test_a_diagram_in_a_box_has_the_ground_of_the_box(cx: &mut TestAppContext) {
    let mut vault = read(cx, "> [!note] Box\n> ![[x.html]]\n\nEnd\n").await;
    let diagram = bounds(&mut vault, "mdlp-page-x");
    click(&mut vault, diagram.center());
    press(&mut vault, "right");
    let (page, fill) = vault.cx.update(|_, cx| {
        (
            cx.theme().colors().editor_background,
            crate::reading::callout::fill(CalloutKind::Note, cx),
        )
    });
    assert_ne!(page, page.blend(fill));
    let mut inside_ring = colors_of_size(&mut vault, gpui::size(px(20.), px(20.)));
    inside_ring.dedup();
    assert_eq!(inside_ring, [page.blend(fill).into()]);
}

#[gpui::test]
async fn test_the_key_of_reading_mode_works_on_a_diagram(cx: &mut TestAppContext) {
    let mut vault = written(cx, &note_with("Intro\n\n")).await;
    put_cursor(&mut vault, Point::new(0, 3));
    for is_read in [true, false] {
        let diagram = bounds(&mut vault, "mdlp-page-x");
        click(&mut vault, diagram.center());
        press(&mut vault, "right");
        assert!(is_focused(&mut vault, 0));
        let setting = place(&mut vault, 0).0;
        switch(&mut vault);
        assert_eq!(reads(&mut vault), is_read);
        assert!(note_has_focus(&mut vault));
        assert_eq!(place(&mut vault, 0).0, setting);

        // The diagram was left, so the keys do not go back to it.
        let view = views(&mut vault)[0].clone();
        vault
            .cx
            .update(|window, cx| view.update(cx, |view, cx| view.get_focus_back(window, cx)));
        frames(&mut vault);
        assert!(note_has_focus(&mut vault));
    }
}

#[gpui::test]
async fn test_the_way_back_works_on_a_diagram(cx: &mut TestAppContext) {
    let files = [("x.html", five("a")), ("Other.md", "Other".to_string())];
    let files = files
        .iter()
        .map(|(path, content)| (*path, content.as_str()))
        .collect::<Vec<_>>();
    let mut vault = open(cx, "Intro\n\n![[x.html]]\n\nEnd\n", &files).await;
    vault.cx.update(|_, cx| {
        let bindings = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        )
        .expect("the default keymap");
        cx.bind_keys(bindings);
    });
    let first = vault.editor.clone();
    let path = vault.folder.join("Other.md");
    let is_first = |vault: &mut Vault| {
        let first = first.entity_id();
        vault.workspace.read_with(vault.cx, |workspace, cx| {
            workspace
                .active_item_as::<Editor>(cx)
                .is_some_and(|editor| editor.entity_id() == first)
        })
    };
    switch(&mut vault);
    let diagram = bounds(&mut vault, "mdlp-page-x");
    vault
        .workspace
        .update_in(vault.cx, |workspace, window, cx| {
            workspace.open_abs_path(path, Default::default(), window, cx)
        })
        .await
        .expect("the other note opens");
    frames(&mut vault);
    assert!(!is_first(&mut vault));
    press(&mut vault, "alt-left");
    assert!(is_first(&mut vault));

    click(&mut vault, diagram.center());
    assert!(is_focused(&mut vault, 0));
    press(&mut vault, "alt-right");
    assert!(!is_first(&mut vault));
}
