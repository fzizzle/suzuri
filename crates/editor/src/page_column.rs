//! SUZURI: an editor as a page: its text in a column of its own width in the middle, and nothing
//! beside it.

use gpui::{Context, Pixels, px};

use crate::Editor;

/// While an editor has one of these, it has no gutter, marks no current line and draws no guides,
/// whatever its settings say. They apply again when it is taken away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageColumn {
    pub width: Pixels,
    /// What stays free on each side when the editor is narrower than the column.
    pub least_margin: Pixels,
}

impl PageColumn {
    /// As wide as the editor.
    pub const FULL: Self = Self {
        width: Pixels::MAX,
        least_margin: px(0.),
    };

    pub(crate) fn side_margin(&self, available: Pixels) -> Pixels {
        ((available - self.width) / 2.).max(self.least_margin)
    }
}

impl Editor {
    pub fn set_page_column(&mut self, column: Option<PageColumn>, cx: &mut Context<Self>) {
        if self.page_column != column {
            self.page_column = column;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, point};

    use super::*;
    use crate::{
        DisplayPoint, display_map::DisplayRow, editor_tests::init_test,
        test::editor_test_context::EditorTestContext,
    };

    #[gpui::test]
    async fn test_a_page_is_in_the_middle_and_can_be_clicked(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let mut cx = EditorTestContext::new(cx).await;
        cx.set_state(&format!("ˇ{}", "word ".repeat(40)));
        let shows_gutter = |cx: &mut EditorTestContext| {
            cx.update_editor(|editor, window, cx| editor.snapshot(window, cx).show_gutter)
        };
        assert!(shows_gutter(&mut cx));
        let column = PageColumn {
            width: px(300.),
            least_margin: px(20.),
        };
        for editor_width in [1000., 200.] {
            cx.cx
                .simulate_resize(gpui::size(px(editor_width), px(600.)));
            cx.update_editor(|editor, _, cx| editor.set_page_column(Some(column), cx));
            cx.run_until_parked();
            assert!(!shows_gutter(&mut cx));

            let (bounds, row_width, place, line_height) = cx.update_editor(|editor, window, cx| {
                let details = editor.text_layout_details(window, cx);
                let line_height = editor
                    .style(cx)
                    .text
                    .line_height_in_pixels(window.rem_size());
                let snapshot = editor.snapshot(window, cx);
                let second_row = DisplayRow(1);
                (
                    *editor.last_bounds().expect("the editor is drawn"),
                    snapshot.layout_row(second_row, &details).width,
                    snapshot.x_for_display_point(DisplayPoint::new(second_row, 7), &details),
                    line_height,
                )
            });
            let margin = column.side_margin(bounds.size.width);
            let text_width = bounds.size.width - margin * 2.;
            assert!(
                row_width <= text_width && row_width > text_width - px(60.),
                "{row_width:?} in {text_width:?}"
            );

            cx.cx.simulate_click(
                bounds.origin + point(margin + place + px(1.), line_height * 1.5),
                Modifiers::default(),
            );
            let clicked = cx.update_editor(|editor, _, cx| {
                editor
                    .selections
                    .newest_display(&editor.display_snapshot(cx))
                    .head()
            });
            assert_eq!(clicked, DisplayPoint::new(DisplayRow(1), 7));
        }

        cx.update_editor(|editor, _, cx| editor.set_page_column(None, cx));
        assert!(shows_gutter(&mut cx));
    }
}
