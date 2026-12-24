//! SUZURI: the text of an editor in a column of its own width in the middle, for a page (see `page`)
//! and for text that is written like one. While the gutter shows anything the text goes without it.

use gpui::{App, Context, Pixels, px};
use project::project_settings::ProjectSettings;
use settings::{GitGutterSetting, Settings as _};

use crate::{Editor, EditorSettings};

/// While an editor has one of these, its text wraps at it, whatever the settings say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageColumn {
    pub width: Pixels,
    /// What stays free on each side of the column at least, as a share of the editor's width.
    pub margin_share: f32,
    /// The bounds of that share.
    pub least_margin: Pixels,
    pub most_margin: Pixels,
}

impl PageColumn {
    /// As wide as the editor.
    pub const FULL: Self = Self {
        width: Pixels::MAX,
        margin_share: 0.,
        least_margin: px(0.),
        most_margin: px(0.),
    };

    pub(crate) fn side_margin(&self, available: Pixels) -> Pixels {
        let share = (available * self.margin_share)
            .min(self.most_margin)
            .max(self.least_margin);
        ((available - self.width) / 2.).max(share)
    }

    /// How wide the text is in an editor as wide as `available`.
    pub fn text_width(&self, available: Pixels) -> Pixels {
        (available - self.side_margin(available) * 2.).max(px(0.))
    }
}

impl Editor {
    pub fn set_page_column(&mut self, column: Option<PageColumn>, cx: &mut Context<Self>) {
        if self.page_column != column {
            self.page_column = column;
            cx.notify();
        }
    }

    /// The column the text stands in now.
    pub fn page_column(&self, cx: &App) -> Option<PageColumn> {
        self.page_column.filter(|_| !self.shows_gutter(cx))
    }

    /// Whether there is anything in the gutter, as `EditorSnapshot::gutter_dimensions` has it.
    fn shows_gutter(&self, cx: &App) -> bool {
        if !self.show_gutter || self.is_page() {
            return false;
        }
        let settings = EditorSettings::get_global(cx).gutter;
        settings.folds
            || self.show_line_numbers.unwrap_or(settings.line_numbers)
            || self.show_runnables.unwrap_or(settings.runnables)
            || self.show_breakpoints.unwrap_or(settings.breakpoints)
            || self.show_bookmarks.unwrap_or(settings.bookmarks)
            || self.show_git_diff_gutter.unwrap_or_else(|| {
                matches!(
                    ProjectSettings::get_global(cx).git.git_gutter,
                    GitGutterSetting::TrackedFiles
                )
            })
            || self.render_git_blame_gutter(cx)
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
        cx.update_editor(|editor, _, cx| editor.set_show_gutter(false, cx));
        let column = PageColumn {
            width: px(300.),
            margin_share: 0.1,
            least_margin: px(20.),
            most_margin: px(40.),
        };
        for (editor_width, margin) in [(1000., 350.), (500., 100.), (350., 35.), (150., 20.)] {
            cx.cx
                .simulate_resize(gpui::size(px(editor_width), px(600.)));
            cx.update_editor(|editor, _, cx| editor.set_page_column(Some(column), cx));
            cx.run_until_parked();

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
            let margin = px(margin);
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
    }
}
