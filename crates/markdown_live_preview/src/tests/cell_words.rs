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
