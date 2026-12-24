use super::frames_page::svg;
use super::note_files::Vault;
use super::playing_page::{click_mark, frame, frames, hide_scrollbars, is_playing};
use super::slider_page::{
    bounds, click, draw, draw_changes, five, open, place, press, put_cursor, step,
};
use super::*;
use crate::reading::ToggleReadingMode;
use gpui::{Modifiers, MouseButton, px};

const NONE: [usize; 0] = [];

fn playing(vault: &mut Vault, count: usize) -> Vec<usize> {
    (0..count)
        .filter(|index| is_playing(vault, *index))
        .collect()
}

fn scroll_to(vault: &mut Vault, row: f64) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., row), window, cx);
    });
    draw(vault);
    frames(vault, 2);
}

pub(super) fn replace_in_line(vault: &mut Vault, old: &str, new: &str) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        let start = editor.text(cx).find(old).expect("it is in the note");
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections
                .select_ranges([MultiBufferOffset(start)..MultiBufferOffset(start + old.len())]);
        });
        editor.insert(new, window, cx);
    });
    draw(vault);
    frames(vault, 3);
}

#[gpui::test]
async fn test_the_topmost_that_asks_for_it_plays(cx: &mut TestAppContext) {
    let good = five("a");
    let note = "Intro\n\n![[none.html|60]]\n\n<iframe src=\"frame.html\" allow=\"autoplay\"></iframe>\n\n\
                ![[embed.html|60|Autoplay]]\n\n![autoplay|60](link.html)\n\n\
                ![[picture.svg|autoplay|60]]\n\n![[lone.svg|autoplay|60]]\n\nEnd\n";
    let mut vault = open(
        cx,
        note,
        &[
            ("none.html", &good),
            ("frame.html", &good),
            ("embed.html", &good),
            ("link.html", &good),
            ("picture.html", &good),
            ("picture.svg", &svg("")),
            ("lone.svg", &svg("")),
        ],
    )
    .await;
    frames(&mut vault, 3);
    for (index, selector) in [
        (1, "mdlp-page-frame"),
        (2, "mdlp-page-embed"),
        (3, "mdlp-page-link"),
        (4, "mdlp-page-picture"),
    ] {
        assert_eq!(playing(&mut vault, 5), [index]);
        let before = place(&mut vault, index).1;
        frames(&mut vault, 5);
        assert_ne!(place(&mut vault, index).1, before);
        if index == 1 {
            click_mark(&mut vault, selector);
        } else {
            let picture = bounds(&mut vault, selector).origin + gpui::point(px(30.), px(10.));
            click(&mut vault, picture);
        }
        frames(&mut vault, 3);
    }
    // Each was stopped, and stays so.
    assert_eq!(playing(&mut vault, 5), NONE);
    put_cursor(&mut vault, Point::new(0, 0));
    step(&mut vault, ToggleLivePreview);
    assert_eq!(vault.cx.debug_bounds("mdlp-page-frame"), None);
    step(&mut vault, ToggleLivePreview);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 5), NONE);
    click_mark(&mut vault, "mdlp-page-frame");
    assert_eq!(playing(&mut vault, 5), [1]);
}

#[gpui::test]
async fn test_it_starts_once_half_of_it_is_in_sight(cx: &mut TestAppContext) {
    let good = five("a");
    let filler = "A line\n".repeat(100);
    let note = format!("![[x.html|autoplay]]\n{filler}\n![[y.html|autoplay]]\n{filler}");
    let mut vault = open(cx, &note, &[("x.html", &good), ("y.html", &good)]).await;
    hide_scrollbars(&mut vault);
    put_cursor(&mut vault, Point::new(40, 0));
    scroll_to(&mut vault, 0.);
    frames(&mut vault, 3);
    assert!(is_playing(&mut vault, 0));

    scroll_to(&mut vault, 40.);
    assert_eq!(playing(&mut vault, 1), [0]);

    let (rows, visible) = vault.editor.update_in(vault.cx, |editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        let line = Point::new(102, 0).to_display_point(&snapshot);
        let visible = editor.visible_line_count().expect("it was drawn");
        (line.row().0 as f64, visible)
    });
    // A row of it, which is less than half, and then nearly all.
    scroll_to(&mut vault, rows - visible + 1.);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), [0], "a corner is not enough");
    scroll_to(&mut vault, rows - visible + 6.);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), [1]);
    scroll_to(&mut vault, 0.);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), [0]);
}

#[gpui::test]
async fn test_one_started_by_hand_goes_before(cx: &mut TestAppContext) {
    let good = five("a");
    let filler = "A line\n".repeat(100);
    let note =
        format!("Intro\n\n![[x.html|autoplay]]\n\n![[y.html]]\n{filler}\n![[z.html|autoplay]]\n");
    let files = [("x.html", &*good), ("y.html", &good), ("z.html", &good)];
    let mut vault = open(cx, &note, &files).await;
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), [0]);
    click_mark(&mut vault, "mdlp-page-y");
    assert_eq!(playing(&mut vault, 2), [1]);
    frames(&mut vault, 5);
    assert_eq!(playing(&mut vault, 2), [1]);

    // Out of sight it waits, and another may play until it is back.
    scroll_to(&mut vault, 100.);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 3), [1, 2]);
    scroll_to(&mut vault, 0.);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 3), [1]);

    click_mark(&mut vault, "mdlp-page-y");
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 3), [0]);
}

#[gpui::test]
async fn test_the_word_counts_once_the_cursor_has_left_the_line(cx: &mut TestAppContext) {
    let good = five("a");
    let mut vault = open(
        cx,
        "Intro\n\n![[x.html]]\n\nEnd\n",
        &[("x.html", &good), ("y.html", &good)],
    )
    .await;
    frames(&mut vault, 3);
    replace_in_line(&mut vault, "x.html", "x.html|autoplay");
    assert_eq!(playing(&mut vault, 1), NONE);
    put_cursor(&mut vault, Point::new(4, 0));
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 1), [0]);

    // Anything else that changes in the line leaves it as it is.
    replace_in_line(&mut vault, "x.html|", "x.html|150|");
    assert_eq!(playing(&mut vault, 1), [0]);
    replace_in_line(&mut vault, "|autoplay", "");
    assert_eq!(playing(&mut vault, 1), [0]);
    put_cursor(&mut vault, Point::new(4, 0));
    assert_eq!(playing(&mut vault, 1), NONE);

    // Also in a line that is written anew.
    replace_in_line(&mut vault, "End", "![[y.html|autoplay]]");
    assert_eq!(playing(&mut vault, 2), NONE);
    put_cursor(&mut vault, Point::new(0, 0));
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), [1]);

    // Stopped by hand, it starts again when the word is put in again.
    click_mark(&mut vault, "mdlp-page-y");
    replace_in_line(&mut vault, "|autoplay", "|60");
    put_cursor(&mut vault, Point::new(0, 0));
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), NONE);
    replace_in_line(&mut vault, "|60", "|60|autoplay");
    put_cursor(&mut vault, Point::new(0, 0));
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), [1]);
}

#[gpui::test]
async fn test_the_cursor_can_be_in_the_line_when_the_note_is_opened(cx: &mut TestAppContext) {
    let mut vault = open(
        cx,
        "![[x.html|autoplay]]\n\nEnd\n",
        &[("x.html", &five("a"))],
    )
    .await;
    put_cursor(&mut vault, Point::new(0, 3));
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 1), [0]);
}

#[gpui::test]
async fn test_with_reduced_motion_nothing_starts_by_itself(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut vault = open(
        cx,
        "Intro\n\n![[x.html|autoplay]]\n\nEnd\n",
        &[("x.html", &five("a"))],
    )
    .await;
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 1), NONE);
    vault.cx.update(|_, cx| cx.set_reduce_motion(false));
    draw_changes(&mut vault);
    draw(&mut vault);
    frame(&mut vault, 50);
    assert_eq!(playing(&mut vault, 1), [0]);
}

#[gpui::test]
async fn test_one_the_reader_has_moved_does_not_start(cx: &mut TestAppContext) {
    let good = five("a");
    let note = "Intro\n\n![[x.html|autoplay]]\n\n![[y.html|60|autoplay]]\n\n\
                ![[z.html|60|autoplay]]\n\nEnd\n";
    let files = [("x.html", &*good), ("y.html", &good), ("z.html", &good)];
    let mut vault = open(cx, note, &files).await;
    frames(&mut vault, 3);
    let by_key = bounds(&mut vault, "mdlp-page-y").origin + gpui::point(px(30.), px(10.));
    click(&mut vault, by_key);
    press(&mut vault, "right");
    let held = bounds(&mut vault, "mdlp-page-z").origin + gpui::point(px(30.), px(10.));
    let moved = held + gpui::point(px(20.), px(0.));
    let none = Modifiers::default();
    vault.cx.simulate_mouse_down(held, MouseButton::Left, none);
    vault
        .cx
        .simulate_mouse_move(moved, Some(MouseButton::Left), none);
    vault.cx.simulate_mouse_up(moved, MouseButton::Left, none);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 3), [0]);
    click_mark(&mut vault, "mdlp-page-x");
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 3), NONE);
}

#[gpui::test]
async fn test_it_plays_on_a_page_and_stays_stopped(cx: &mut TestAppContext) {
    let good = five("a");
    let note = "Intro\n\n![[x.html|autoplay]]\n\n> [!note] Case\n> ![[y.html|autoplay]]\n\nEnd\n";
    let files = [("x.html", &*good), ("y.html", &good)];
    let mut vault = open(cx, note, &files).await;
    vault
        .editor
        .update_in(vault.cx, |editor, _, cx| editor.set_show_gutter(false, cx));
    draw(&mut vault);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), [0]);

    step(&mut vault, ToggleReadingMode);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), [0], "it plays on while it is read");
    let before = place(&mut vault, 0).1;
    frames(&mut vault, 5);
    assert_ne!(place(&mut vault, 0).1, before);
    click_mark(&mut vault, "mdlp-page-x");
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), [1], "the next one has its turn");
    let picture = bounds(&mut vault, "mdlp-page-y").origin + gpui::point(px(30.), px(10.));
    click(&mut vault, picture);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), NONE);

    // While the note is written again neither starts by itself.
    step(&mut vault, ToggleReadingMode);
    frames(&mut vault, 3);
    assert_eq!(playing(&mut vault, 2), NONE);
}
