//! `<br>` begins a new line.

use super::reading_page::{assert_near, place_of};
use super::*;
use crate::reading::ToggleReadingMode;
use editor::display_map::DisplayRow;
use gpui::{Pixels, Point};

/// A note with the cursor on its first line, wrapped as a note is.
async fn written(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    let mut cx = markdown_test_context(cx).await;
    cx.cx.simulate_resize(gpui::size(px(1000.), px(3000.)));
    cx.update_editor(|editor, _, cx| {
        editor.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
    });
    cx.set_state(&format!("ˇ{note}"));
    cx.executor().run_until_parked();
    cx
}

fn read_it(cx: &mut EditorTestContext) {
    cx.dispatch_action(ToggleReadingMode);
    cx.executor().run_until_parked();
}

fn move_to(text: &str, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, window, cx| {
        let offset = editor.text(cx).find(text).expect("in the note");
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(offset)..MultiBufferOffset(offset)]);
        });
    });
    cx.executor().run_until_parked();
}

fn rows(cx: &mut EditorTestContext) -> u32 {
    cx.update_editor(|editor, _, cx| editor.display_snapshot(cx).max_point().row().0 + 1)
}

fn height_of_row(text: &str, cx: &mut EditorTestContext) -> Option<f32> {
    cx.update_editor(|editor, _, cx| {
        let offset = editor.text(cx).find(text).expect("in the note");
        let display = editor.display_snapshot(cx);
        let row = MultiBufferOffset(offset).to_display_point(&display).row();
        display
            .line_style_for_row(row)
            .map(|style| style.line_height)
    })
}

fn breaks_found(cx: &mut EditorTestContext) -> usize {
    cx.update_editor(|editor, _, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
        addon.markers.as_ref().map_or(0, |markers| {
            markers
                .inline
                .iter()
                .filter(|marker| matches!(marker.kind, InlineKind::LineBreak { .. }))
                .count()
        })
    })
}

/// `second` stands one row below `first` and begins where that does.
#[track_caller]
fn assert_under(first: &str, second: &str, cx: &mut EditorTestContext) {
    let (first_place, second_place) = (place_of(first, cx), place_of(second, cx));
    assert_near(second_place.x, f32::from(first_place.x), second);
    assert!(
        second_place.y > first_place.y + px(10.) && second_place.y < first_place.y + px(40.),
        "{second} at {second_place:?} is not the row below {first} at {first_place:?}"
    );
}

#[gpui::test]
async fn test_br_begins_a_new_line(cx: &mut TestAppContext) {
    let note = "top\n\none<br>two\n\nsix<br/>ten\n\nred<br />tan\n\nbig<BR>bog";
    let mut cx = written(note, cx).await;
    let text = cx.display_text();
    for rows in ["one\ntwo", "six\nten", "red\ntan", "big\nbog"] {
        assert!(text.contains(rows), "{rows:?} is not in {text:?}");
    }
    for (first, second) in [
        ("one", "two"),
        ("six", "ten"),
        ("red", "tan"),
        ("big", "bog"),
    ] {
        assert_under(first, second, &mut cx);
    }

    read_it(&mut cx);
    let text = cx.display_text();
    assert!(!text.to_lowercase().contains("<br"), "{text:?}");
    for (first, second) in [
        ("one", "two"),
        ("six", "ten"),
        ("red", "tan"),
        ("big", "bog"),
    ] {
        assert_under(first, second, &mut cx);
    }
}

#[gpui::test]
async fn test_br_in_a_list_goes_on_under_the_words(cx: &mut TestAppContext) {
    let note = "top\n\n- bullet first<br>bullet second\n- plain\n\n1. number first<br> number second\n\
        2. [ ] task first<br>task second\n  - nested first<br>nested second";
    let mut cx = written(note, cx).await;
    let items = [
        ("bullet first", "bullet second"),
        ("number first", "number second"),
        ("task first", "task second"),
        ("nested first", "nested second"),
    ];
    for (first, second) in items {
        assert_under(first, second, &mut cx);
    }
    read_it(&mut cx);
    for (first, second) in items {
        assert_under(first, second, &mut cx);
    }
}

#[gpui::test]
async fn test_br_in_a_box(cx: &mut TestAppContext) {
    let after_the_box = |note: &str| format!("top\n\n> [!note] Box\n> - {note}\n\nafter the box");
    let mut cx = written(&after_the_box("item words"), cx).await;
    let _ = only_callout_body(&mut cx);
    let one_row = place_of("after", &mut cx).y;

    cx.set_state(&format!("ˇ{}", after_the_box("item<br>$x = 0$ words")));
    cx.executor().run_until_parked();
    let body = only_callout_body(&mut cx);
    let places = body.update(&mut cx.cx, |body, cx| {
        let text = body.text(cx);
        let display = body.display_snapshot(cx);
        ["item", "$x", "words"].map(|sought| {
            let offset = text.find(sought).expect("in the box");
            MultiBufferOffset(offset).to_display_point(&display).row()
        })
    });
    assert_eq!(places, [DisplayRow(0), DisplayRow(1), DisplayRow(1)]);
    // The box is as high as its rows.
    let _ = only_callout_body(&mut cx);
    let two_rows = place_of("after", &mut cx).y;
    assert!(
        two_rows > one_row + px(15.),
        "{two_rows:?} against {one_row:?}"
    );
}

#[gpui::test]
async fn test_br_before_the_end_of_a_line_breaks_once(cx: &mut TestAppContext) {
    let note = "top\n\none<br>\ntwo\n\nbelow\n\nsix<br><br>ten";
    let mut cx = written(note, cx).await;
    let text = cx.display_text();
    assert!(text.contains("one\ntwo\n\nbelow"), "{text:?}");
    assert!(text.contains("six\n\nten"), "{text:?}");

    read_it(&mut cx);
    let y = |text: &str, cx: &mut EditorTestContext| place_of(text, cx).y;
    let row = y("two", &mut cx) - y("one", &mut cx);
    assert_near(row, 24., "one row");
    assert_near(y("below", &mut cx) - y("two", &mut cx), 40., "a paragraph");
    assert_near(y("ten", &mut cx) - y("six", &mut cx), 48., "an empty row");
}

/// Such a line is HTML of its own, which the `markdown` crate draws.
#[gpui::test]
async fn test_br_alone_is_one_empty_line(cx: &mut TestAppContext) {
    let distance = |cx: &mut EditorTestContext| place_of("two", cx).y - place_of("one", cx).y;
    let mut cx = written("one\n\n<br>\n\ntwo", cx).await;
    read_it(&mut cx);
    let text = cx.display_text();
    assert!(!text.contains("<br>"), "{text:?}");
    let room = distance(&mut cx);
    assert!(
        room > px(40.) && room < px(100.),
        "one empty line between two paragraphs, not {room:?}"
    );
}

#[gpui::test]
async fn test_the_mark_shows_on_the_line_being_edited(cx: &mut TestAppContext) {
    let note = "top\n\none<br> two\nthree<br>\n- item<br>more\n\nbelow";
    let mut cx = written(note, cx).await;
    let places = |cx: &mut EditorTestContext| -> (u32, Vec<Point<Pixels>>) {
        let places = ["one", "three", "more", "below"].map(|text| place_of(text, cx));
        (rows(cx), places.to_vec())
    };
    let elsewhere = places(&mut cx);
    assert!(!cx.display_text().contains("<br>"));

    move_to("one", &mut cx);
    let text = cx.display_text();
    assert!(text.contains("one<br>\n two"), "{text:?}");
    assert!(!text.contains("three<br>"), "{text:?}");
    assert_eq!(places(&mut cx), elsewhere);

    move_to("three", &mut cx);
    let text = cx.display_text();
    assert!(text.contains("three<br>\n"), "{text:?}");
    assert!(!text.contains("one<br>"), "{text:?}");
    assert_eq!(places(&mut cx), elsewhere);

    move_to("item", &mut cx);
    let text = cx.display_text();
    assert!(text.contains("item<br>\n"), "{text:?}");
    assert_eq!(places(&mut cx), elsewhere);

    move_to("top", &mut cx);
    assert!(!cx.display_text().contains("<br>"));
    assert_eq!(places(&mut cx), elsewhere);
}

#[gpui::test]
async fn test_br_in_code_and_formulas_is_text(cx: &mut TestAppContext) {
    let note = "top\n\nin `a<br>b` code, $a<br>b$\n\n```\nc<br>d\n```\n\n%% e<br>f %%\n\n\
        | g<br>h | i |\n| --- | --- |\n| j | k |";
    let mut cx = written(note, cx).await;
    assert_eq!(breaks_found(&mut cx), 0);
    let text = cx.display_text();
    assert!(text.contains("a<br>b"), "{text:?}");
}

#[gpui::test]
async fn test_backspace_after_br_takes_one_sign(cx: &mut TestAppContext) {
    let mut cx = written("top\n\none<br>two", cx).await;
    move_to("two", &mut cx);
    cx.update_editor(|editor, window, cx| editor.backspace(&Default::default(), window, cx));
    cx.executor().run_until_parked();
    cx.assert_editor_state("top\n\none<brˇtwo");

    cx.set_state("top\n\none<br>ˇtwo");
    cx.executor().run_until_parked();
    cx.update_editor(|editor, window, cx| editor.insert("x", window, cx));
    cx.executor().run_until_parked();
    cx.assert_editor_state("top\n\none<br>xˇtwo");
    assert!(cx.display_text().contains("one<br>\nxtwo"));
}

#[gpui::test]
async fn test_a_formula_after_br_does_not_grow_the_row_above(cx: &mut TestAppContext) {
    let formula = r"$\begin{bmatrix} a \\ b \\ c \\ d \end{bmatrix}$";
    let note = format!("top\n\nabove<br>{formula} beside");
    let mut cx = written(&note, cx).await;
    for view in ["written", "read"] {
        assert_eq!(height_of_row("above", &mut cx), None, "{view}");
        assert!(
            height_of_row("beside", &mut cx).is_some_and(|height| height > 2.),
            "{view}"
        );
        read_it(&mut cx);
    }
}
