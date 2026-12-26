//! A box of the writing view takes no more room than its lines.

use super::reading_page::{assert_near, place_of};
use super::*;
use gpui::{Bounds, Pixels, px};

async fn written(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    let mut cx = markdown_test_context(cx).await;
    cx.cx.simulate_resize(gpui::size(px(1000.), px(3000.)));
    cx.set_state(&format!("ˇ{note}"));
    settle(&mut cx);
    cx
}

fn settle(cx: &mut EditorTestContext) {
    for _ in 0..10 {
        cx.executor().run_until_parked();
        cx.cx.update(|window, cx| window.simulate_next_frame(cx));
    }
    cx.executor().run_until_parked();
}

fn line_height(cx: &mut EditorTestContext) -> Pixels {
    cx.update_editor(|editor, window, cx| {
        editor
            .style(cx)
            .text
            .line_height_in_pixels(window.rem_size())
    })
}

fn drawn(selector: &'static str, cx: &mut EditorTestContext) -> Bounds<Pixels> {
    cx.cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// The rows the box is drawn in are those of its lines, so what follows stays where it is when
/// the cursor goes into the box and shows them.
#[gpui::test]
async fn test_a_box_takes_the_rows_of_its_lines(cx: &mut TestAppContext) {
    for lines in ["> 1. one\n> 2. two", "> one\n> two\n> three"] {
        let note = format!("top\n\n> [!note] Box\n{lines}\n\nafter\n\nlast");
        let mut cx = written(&note, &mut cx.clone()).await;
        let outside = place_of("after", &mut cx).y;
        cx.set_state(&note.replace("one", "oˇne"));
        settle(&mut cx);
        assert!(
            cx.cx.debug_bounds("mdlp-callout-Box").is_none(),
            "the lines of the box are shown"
        );
        assert_near(
            place_of("after", &mut cx).y,
            f32::from(outside),
            "after the box",
        );
    }
}

/// A formula that is taller than a line leaves part of a row over, half above and half below.
#[gpui::test]
async fn test_what_a_box_leaves_of_its_rows_is_shared(cx: &mut TestAppContext) {
    let note = "top\n\n> [!note] Box\n> $\\dfrac{a}{b}$ and words\n\nafter\n\nlast";
    let mut cx = written(note, cx).await;
    let line = line_height(&mut cx);
    let card = drawn("mdlp-callout-Box", &mut cx);
    let above = card.top() - (place_of("top", &mut cx).y + line * 2.);
    let below = (place_of("after", &mut cx).y - line) - card.bottom();
    assert_near(above, f32::from(below), "as much above as below");
    assert!(
        below <= line / 2. + px(1.),
        "{below:?} below, rows of {line:?}"
    );
}

/// Folding a box and opening it leaves its title where it is.
#[gpui::test]
async fn test_a_box_keeps_its_title_in_place_when_folded(cx: &mut TestAppContext) {
    let note = "top\n\n> [!note]+ Box\n> words\n\nafter";
    let mut cx = written(note, cx).await;
    let open = drawn("mdlp-callout-title-Box", &mut cx);
    cx.cx.simulate_click(open.center(), gpui::Modifiers::none());
    settle(&mut cx);
    let folded = drawn("mdlp-callout-title-Box", &mut cx);
    assert_near(folded.top(), f32::from(open.top()), "the title");
}
