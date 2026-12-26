//! Where the lines of a narrow table cell break: not between a word or a formula and its bracket.

use super::*;
use gpui::{Bounds, Pixels, px};

const NOTE: &str = "ˇTop\n\n\
    | $E_{max}$ (gigapascals) | $k$ (W/m K) | $a$ ($10^{-6}$ m²/s) | rate ($q$), then more |\n\
    | --- | --- | --- | --- |\n\
    | 1 | 2 | 3 | 4 |\n\nEnd\n";

#[gpui::test]
async fn test_a_word_in_a_cell_keeps_its_bracket(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(NOTE);
    cx.executor().run_until_parked();
    cx.dispatch_action(crate::reading::ToggleReadingMode);
    let piece = |column: usize, piece: usize, cx: &mut EditorTestContext| -> Bounds<Pixels> {
        let selector = format!("mdlp-cell-h-{column}-piece-{piece}").leak();
        cx.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    };
    let mut has_wrapped = false;
    for width in [900., 500., 420., 360., 300.] {
        cx.cx.simulate_resize(gpui::size(px(width), px(900.)));
        cx.executor().run_until_parked();
        let formula = piece(0, 0, &mut cx);
        let unit = piece(0, 1, &mut cx);
        if unit.top() >= formula.bottom() {
            has_wrapped = true;
            // Formulas and words begin at the same place.
            assert!(
                (unit.left() - formula.left()).abs() < px(1.),
                "{width}: {unit:?}"
            );
        }
        // One line of text is what the other cells of one word have.
        let line = piece(3, 0, &mut cx).size.height;
        assert!(unit.size.height < line * 1.5, "{width}: {unit:?}");

        let holds = [(2, 1, 2), (3, 1, 2), (3, 2, 3)];
        for (column, before, after) in holds {
            let (before, after) = (
                piece(column, before, &mut cx),
                piece(column, after, &mut cx),
            );
            assert!(
                (before.right() - after.left()).abs() < px(1.)
                    && (before.center().y - after.center().y).abs() < px(4.),
                "{width}, column {column}: {before:?} {after:?}"
            );
        }
    }
    assert!(has_wrapped, "the cell is narrow enough for two lines");
}

#[test]
fn test_unbreakable_runs_keep_units_whole() {
    fn pieces(text: &str) -> Vec<&str> {
        unbreakable_runs(text)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }
    assert_eq!(pieces("(kg/m³)"), ["(kg/m³)"]);
    assert_eq!(pieces("(W/m K)"), ["(W/m K)"]);
    assert_eq!(pieces("W/m² K"), ["W/m² K"]);
    assert_eq!(pieces("m²/s)"), ["m²/s)"]);
    assert_eq!(pieces("J/(kg K)"), ["J/(kg K)"]);
    assert_eq!(
        pieces("plain words in a remark"),
        ["plain", "words", "in", "a", "remark"]
    );
    assert!(
        pieces("https://example.org/some/very/long/path/segment").len() > 2,
        "a long address still wraps"
    );
}

#[gpui::test]
async fn test_units_in_a_wide_table_do_not_break(cx: &mut TestAppContext) {
    let note = "ˇTop\n\n\
        | Sample | $a$ (GPa) | $d$ (kg/m³) | $c$ (W/m K) | $b$ ($10^{-6}$ m²/s) | $r$ | Notes |\n\
        | --- | --: | --: | --: | --: | --: | --- |\n\
        | Iron | 180 | 7200 | 45 | 12 | 0.28 | standard grade for long bars and heavy beams |\n\
        | Brass | 95 | 8400 | 110 | 34 | 0.35 | easy to machine |\n\nEnd\n";
    let mut cx = markdown_test_context(cx).await;
    cx.cx.simulate_resize(gpui::size(px(1280.), px(900.)));
    cx.set_state(note);
    cx.executor().run_until_parked();
    cx.dispatch_action(crate::reading::ToggleReadingMode);
    cx.executor().run_until_parked();

    let piece = |column: usize, piece: usize, cx: &mut EditorTestContext| -> Bounds<Pixels> {
        let selector = format!("mdlp-cell-h-{column}-piece-{piece}").leak();
        cx.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    };
    let one_line = piece(1, 1, &mut cx).size.height;
    let density_unit = piece(2, 1, &mut cx);
    let thermal_unit = piece(3, 1, &mut cx);
    assert!(
        density_unit.size.height < one_line * 1.5,
        "(kg/m³) broke across lines: {density_unit:?} vs {one_line:?}"
    );
    assert!(
        thermal_unit.size.height < one_line * 1.5,
        "(W/m K) broke across lines: {thermal_unit:?} vs {one_line:?}"
    );
}

#[test]
fn test_units_in_a_small_table_fit_in_a_wide_font() {
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(WideCodeTextSystem(gpui::NoopTextSystem)),
    );
    let mut test_cx = cx.clone();
    cx.foreground_executor().clone().block_test(async move {
        let mut cx = markdown_test_context(&mut test_cx).await;
        cx.cx.update(|_, cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |content| {
                    content.markdown_preview.get_or_insert_default().font_family =
                        Some(settings::FontFamilyName(WIDE_CODE_FONT.into()));
                });
            });
        });
        cx.cx.simulate_resize(gpui::size(px(1280.), px(900.)));
        cx.set_state(indoc::indoc! {"
            ˇTop

            | Quantity | Unit |
            | --- | --- |
            | $p$ | W/m² K |
            | $q$ | W/m K |
        "});
        cx.executor().run_until_parked();

        let header = cx
            .cx
            .debug_bounds("mdlp-cell-h-1")
            .expect("header cell drawn");
        let unit = cx
            .cx
            .debug_bounds("mdlp-cell-0-1")
            .expect("unit cell drawn");
        assert!(
            unit.size.height <= header.size.height + px(2.),
            "W/m² K wrapped in writing view: {unit:?} vs {header:?}"
        );
    });
}

/// Words and units are held together only where there is room for them: a table that fits with
/// its longest words must not grow past the text for it.
#[gpui::test]
async fn test_held_words_do_not_make_a_table_wider_than_the_page(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let mut wrong = Vec::new();
    for (note, columns) in [
        (
            "| topic | reading and/or writing | input/output | before/after |\n\
             | --- | --- | --- | --- |\n\
             | 1 | yes/no and more | left/right and more | (see the text) of the book |",
            4,
        ),
        (
            "| a (kg/m³) | b (W/m K) | c (J/(kg K)) | d (m²/s) | e (W/m² K) |\n\
             | --- | --- | --- | --- | --- |\n\
             | 1 | 2 | 3 | 4 | 5 |",
            5,
        ),
    ] {
        for look in ["writing", "reading"] {
            cx.cx.simulate_resize(gpui::size(
                px(if look == "writing" { 470. } else { 450. }),
                px(900.),
            ));
            cx.set_state(&format!("ˇTop\n\n{note}\n\nEnd\n"));
            cx.executor().run_until_parked();
            if look == "reading" {
                cx.dispatch_action(crate::reading::ToggleReadingMode);
                cx.executor().run_until_parked();
            }
            let mut cell = |column: usize| {
                let selector = format!("mdlp-cell-h-{column}").leak();
                cx.cx.debug_bounds(selector).expect("the cell is drawn")
            };
            let table = cell(0).union(&cell(columns - 1));
            let text = cx
                .update_editor(|editor, _, _| *editor.last_bounds().expect("the editor is drawn"));
            if table.right() > text.right() - px(10.) {
                wrong.push(format!("{look}, {columns} columns: {table:?} in {text:?}"));
            }
            if look == "reading" {
                cx.dispatch_action(crate::reading::ToggleReadingMode);
                cx.executor().run_until_parked();
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
