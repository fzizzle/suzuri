//! What stands on a line while writing: formulas beside words, and the words of a list below each
//! other.

use super::reading_page::{assert_near, place_at, place_of};
use super::*;
use gpui::{EntityInputHandler as _, Pixels, point, px};

fn move_to(offset: usize, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(offset)..MultiBufferOffset(offset)]);
        });
    });
    cx.executor().run_until_parked();
}

fn type_text(text: &str, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, window, cx| editor.insert(text, window, cx));
    cx.executor().run_until_parked();
}

/// Where the letter at `offset` begins as it is painted, marks and all, which is what a click
/// asks for too.
fn painted_x(offset: usize, cx: &mut EditorTestContext) -> Pixels {
    let y = place_at(offset, cx).y + px(5.);
    cx.update_editor(|editor, window, cx| {
        (0..1000)
            .map(|x| px(x as f32))
            .find(|x| editor.character_index_for_point(point(*x, y), window, cx) == Some(offset))
            .expect("the letter is painted")
    })
}

#[gpui::test]
async fn test_a_wrapped_item_goes_on_under_its_words(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.cx.simulate_resize(gpui::size(px(1000.), px(3000.)));
    cx.update_editor(|editor, _, cx| {
        editor.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
    });
    let long = "word ".repeat(60);
    let items = [
        ("- ", "bullet"),
        ("  - ", "nested"),
        ("    1. ", "deeper"),
        ("- [ ] ", "task"),
        ("  - [x] ", "within"),
    ];
    let mut note = String::from("top\n\n");
    for (mark, name) in items {
        note.push_str(&format!("{mark}{name} {long}\n"));
    }
    note.push_str(&format!("\n10. number {long}"));
    cx.set_state(&format!("ˇ{note}"));
    cx.executor().run_until_parked();

    // Where the second letter of every row the item takes stands. A click left of the first one
    // finds that one too.
    let edges = |name: &str, cx: &mut EditorTestContext| -> Vec<Pixels> {
        let start = note.find(name).expect("the item is in the note");
        let mut row = place_at(start, cx).y;
        let mut edges = vec![painted_x(start + 1, cx)];
        for index in 0..60 {
            let word = start + name.len() + 1 + index * 5;
            let y = place_at(word, cx).y;
            if y > row + px(1.) {
                edges.push(painted_x(word + 1, cx));
                row = y;
            }
        }
        edges
    };
    for (mark, name) in items.into_iter().chain([("10. ", "number")]) {
        let drawn = edges(name, &mut cx);
        assert!(drawn.len() > 1, "{name} is not wrapped");
        for edge in &drawn {
            assert_near(*edge, f32::from(drawn[0]), name);
        }
        // The words stay under each other when the mark shows as it is written.
        let words = note.find(name).expect("the item is in the note");
        move_to(words - mark.trim_start().len(), &mut cx);
        let written = edges(name, &mut cx);
        for edge in &written {
            assert_near(*edge, f32::from(written[0]), name);
        }
        move_to(0, &mut cx);
        assert_eq!(edges(name, &mut cx), drawn);
    }
}

#[gpui::test]
async fn test_the_space_after_a_mark_is_edited_like_any(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("top\n\n- ˇ");
    cx.executor().run_until_parked();
    type_text("w", &mut cx);
    type_text("ord", &mut cx);
    cx.assert_editor_state("top\n\n- wordˇ");

    cx.set_state("top\n\n3. ˇword");
    cx.executor().run_until_parked();
    assert_eq!(cx.display_text(), "top\n\n3. word");
    cx.update_editor(|editor, window, cx| editor.backspace(&Default::default(), window, cx));
    cx.executor().run_until_parked();
    cx.assert_editor_state("top\n\n3.ˇword");
    type_text(" ", &mut cx);
    cx.assert_editor_state("top\n\n3. ˇword");
}

#[gpui::test]
async fn test_a_row_keeps_its_height_while_its_formula_is_edited(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let formula = r"\begin{pmatrix} a \\ b \\ c \end{pmatrix}";
    let note = format!("top\n\nwith ${formula}$ here\n\nbelow");
    cx.set_state(&format!("ˇ{note}"));
    cx.executor().run_until_parked();
    let height = |cx: &mut EditorTestContext| place_of("below", cx).y - place_of("with", cx).y;
    let line = place_of("with", &mut cx).y - place_of("top", &mut cx).y;
    let drawn = height(&mut cx);
    assert!(drawn > line * 1.5, "the formula is taller than a line");

    let start = note.find('$').expect("there is a formula");
    for offset in [start, start + 10, start + formula.len() + 2] {
        move_to(offset, &mut cx);
        assert!(cx.display_text().contains("pmatrix"), "the source shows");
        assert_eq!(height(&mut cx), drawn, "with the cursor at {offset}");
    }
    // A brace that closes nothing makes it no formula.
    move_to(start + 1, &mut cx);
    type_text("}", &mut cx);
    assert_eq!(height(&mut cx), drawn, "while it is typed");
    move_to(0, &mut cx);
    assert!(height(&mut cx) < drawn, "what is no formula stands as text");
}

#[test]
fn test_a_formula_is_no_larger_than_the_words_beside_it() {
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(WideCodeTextSystem(gpui::NoopTextSystem)),
    );
    let mut test_cx = cx.clone();
    cx.foreground_executor().clone().block_test(async move {
        let mut cx = markdown_test_context(&mut test_cx).await;
        let mut scale = |family: &'static str| {
            cx.cx.update(|_, cx| {
                SettingsStore::update_global(cx, |store, cx| {
                    store.update_user_settings(cx, |content| {
                        content.markdown_preview.get_or_insert_default().font_family =
                            Some(settings::FontFamilyName(family.into()));
                    });
                });
                Look::Writing.formula_scale(cx)
            })
        };
        assert_eq!(scale("Large Letters"), 1.);
        // Its capitals are 0.5584 em high, those of a formula 0.683.
        assert!((scale(WIDE_CODE_FONT) - 0.5584 / 0.683).abs() < 0.001);
    });
}
