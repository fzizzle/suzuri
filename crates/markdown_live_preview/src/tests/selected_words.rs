//! How a selection looks in a note: one calm area.

use super::book::set;
use super::reading_behaviour::{active, frames, read, switch};
use super::*;
use gpui::{point, px, size};

const NOTE: &str = "# Beam\n\nFirst words of the text.\n\n\
    **Step 1.** Short:\n\n$$\nx = \\frac{L}{2}\n$$\n\nNext, a [link](there.md).\n\n\n\
    - one\n- two\n\nEnd of it\n";

/// The empty lines were holes in the selection, and each line of text ended where its words end.
#[gpui::test]
async fn test_a_selection_is_one_area_with_its_empty_lines(cx: &mut TestAppContext) {
    let mut vault = read(cx, &[("Note.md", NOTE)], "Note.md").await;
    vault.cx.simulate_resize(size(px(1100.), px(1000.)));
    for is_book in [false, true] {
        set(&mut vault, is_book);
        for is_read in [false, true] {
            active(&mut vault).update_in(vault.cx, |editor, window, cx| {
                editor.select_all(&Default::default(), window, cx);
            });
            frames(&mut vault);
            let holes = vault.cx.update(|window, _| {
                let paths = window.painted_path_bounds();
                let area = paths
                    .iter()
                    .max_by(|one, other| one.size.width.cmp(&other.size.width))
                    .copied()
                    .expect("something is selected");
                // The last line ends with its words.
                let end = area.bottom() - px(60.).scale(window.scale_factor());
                let mut holes = Vec::new();
                for part in [0.1, 0.5, 0.95] {
                    let mut y = area.top() + px(3.).scale(1.);
                    while y < end {
                        let place = point(area.left() + area.size.width * part, y);
                        if !window.is_inside_a_painted_path(place) {
                            holes.push(place);
                        }
                        y += px(4.).scale(1.);
                    }
                }
                holes
            });
            assert!(
                holes.is_empty(),
                "book {is_book}, read {is_read}: {holes:?}"
            );
            switch(&mut vault);
        }
    }
}
