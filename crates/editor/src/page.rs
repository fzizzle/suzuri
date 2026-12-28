//! SUZURI: An editor as a finished page: the text is read, selected and searched, not written.
//! An addon says so with `Addon::is_page`, for as long as it likes, and nothing of the editor's
//! own settings is changed for it.

use std::{ops::Range, rc::Rc, sync::Arc};

use gpui::{App, ClickEvent, Context, Hsla, Window};
use language::{Bias, Point};
use multi_buffer::{Anchor, ToOffset as _, ToPoint as _};
use theme::Theme;

use crate::{
    DisplayPoint, Editor, EditorEvent, HighlightKey,
    display_map::{DisplaySnapshot, ToDisplayPoint as _},
};

/// Opens a link in the text of a page. See `Addon::link_at`.
pub struct PageLink {
    pub start: Anchor,
    pub open: Rc<dyn Fn(&mut Editor, &ClickEvent, &mut Window, &mut Context<Editor>)>,
}

/// How each of some ranges is coloured, and the ranges.
pub type RangeColors = (
    Arc<dyn Fn(&usize, &Theme) -> Hsla + Send + Sync>,
    Arc<[Range<Anchor>]>,
);

impl Editor {
    /// Whether the text is a finished page. Nothing can be typed into one, it has no gutter, no
    /// current line and nothing that belongs to the place of the cursor, and an item that is one
    /// has neither toolbar nor status bar around it.
    pub fn is_page(&self) -> bool {
        self.addons.values().any(|addon| addon.is_page())
    }

    /// Whether a selection is drawn over all of a block that is in it, and not only at its left edge.
    pub(crate) fn shows_selected_blocks(&self) -> bool {
        self.addons
            .values()
            .any(|addon| addon.shows_selected_blocks())
    }

    /// Whether an addon keeps every command away from the text for now.
    pub(crate) fn holds_text(&self) -> bool {
        self.addons.values().any(|addon| addon.holds_text())
    }

    /// Call it when an addon starts or stops to say that this is a page.
    pub fn page_changed(&mut self, cx: &mut Context<Self>) {
        self.is_over_page_link = false;
        cx.emit(EditorEvent::CapabilityChanged);
        cx.notify();
    }

    /// Has what is selected lie on this colour instead of the theme's.
    pub fn set_selection_color(&mut self, color: Option<Hsla>, cx: &mut Context<Self>) {
        if self.selection_color != color {
            self.selection_color = color;
            cx.notify();
        }
    }

    pub fn selection_color(&self) -> Option<Hsla> {
        self.selection_color
    }

    /// The ranges behind which `key` puts a colour, for what is not drawn as text.
    pub fn background_highlight(&self, key: HighlightKey) -> Option<&RangeColors> {
        self.background_highlights.get(&key)
    }

    /// Shows what a list of results has led to, where no cursor shows it. The cursor is there
    /// already.
    pub fn show_result(
        &mut self,
        found: Range<text::Anchor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What was found is to be seen, not the place the note was left at.
        self.leave_opened_place();
        // A note that was only just opened gets its addons when this update is over.
        cx.defer_in(window, move |editor, window, cx| {
            let Some(show) = editor.addons.values().find_map(|addon| addon.show_result()) else {
                return;
            };
            let snapshot = editor.buffer.read(cx).snapshot(cx);
            if let Some(found) = snapshot.buffer_anchor_range_to_anchor_range(found) {
                show(editor, found, window, cx);
            }
        });
    }

    /// What a search starts with: the selection, or where the cursor is. `None` when the reader
    /// sees neither, as on a page with nothing selected, or in the source of a widget, all of which
    /// the selections of the display map would take for selected.
    pub(crate) fn selection_to_search(
        &self,
        map: &DisplaySnapshot,
        cx: &mut App,
    ) -> Option<Range<Point>> {
        if self.is_page() {
            return self
                .addons
                .values()
                .find_map(|addon| addon.selected_on_page(self, cx));
        }
        if self.selections.line_mode() {
            return Some(self.selections.newest_adjusted(map).range());
        }
        let buffer = map.buffer_snapshot();
        let selection = self.selections.newest_anchor();
        let selected = selection.start.to_point(buffer)..selection.end.to_point(buffer);
        let is_in_widget = selected.is_empty() && !self.selections.newest::<Point>(map).is_empty();
        (!is_in_widget).then_some(selected)
    }

    /// The selections of a page that are only cursors. One in the source of a widget would show
    /// as all of the widget being selected.
    pub(crate) fn cursors_hidden_on_page(&self) -> Vec<usize> {
        if !self.is_page() || self.selections.line_mode() {
            return Vec::new();
        }
        self.selections
            .disjoint_anchors_arc()
            .iter()
            .chain(self.selections.pending_anchor())
            .filter(|selection| selection.start == selection.end)
            .map(|selection| selection.id)
            .collect()
    }

    /// `map` is what was painted. The text can have changed since, and the addon may know places
    /// in it that the painted text does not have yet.
    pub(crate) fn page_link_at(
        &self,
        position: DisplayPoint,
        map: &DisplaySnapshot,
        cx: &App,
    ) -> Option<PageLink> {
        let position = map.display_point_to_anchor(position, Bias::Left);
        let snapshot = self.buffer.read(cx).snapshot(cx);
        let offset = position.to_offset(&snapshot);
        self.addons
            .values()
            .find_map(|addon| addon.link_at(offset, &snapshot))
    }

    pub(crate) fn hover_page_link(
        &mut self,
        position: Option<DisplayPoint>,
        map: &DisplaySnapshot,
        cx: &mut Context<Self>,
    ) {
        let is_over = self.is_page()
            && position.is_some_and(|point| self.page_link_at(point, map, cx).is_some());
        if self.is_over_page_link != is_over {
            self.is_over_page_link = is_over;
            cx.notify();
        }
    }

    pub(crate) fn open_page_link(
        &mut self,
        position: DisplayPoint,
        map: &DisplaySnapshot,
        click: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let link = self
            .is_page()
            .then(|| self.page_link_at(position, map, cx))
            .flatten();
        if let Some(link) = &link
            && self.pressed_page_link.take() == Some(link.start)
        {
            (link.open)(self, click, window, cx);
        }
        link.is_some()
    }

    /// Scrolls so that the text at `position` is `y` below the top of the window, however high
    /// the editor and its lines will be when it is drawn next.
    pub fn scroll_text_to_window_y(
        &mut self,
        position: Anchor,
        y: gpui::Pixels,
        cx: &mut Context<Self>,
    ) {
        self.request_autoscroll(
            crate::scroll::Autoscroll::Strategy(
                crate::scroll::AutoscrollStrategy::WindowY(y.into()),
                Some(position),
            ),
            cx,
        );
    }

    /// Where the lines start, from the left edge of the window, as the editor was drawn last.
    pub fn window_x_of_lines(&self) -> Option<gpui::Pixels> {
        Some(self.drawn_text()?.text_left())
    }

    /// Where the text at `position` starts, from the top of the window, and the height of its
    /// line, as the editor was drawn last. Inside a block it is the block.
    pub fn window_y_of_text(
        &self,
        position: Anchor,
        map: &DisplaySnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Range<gpui::Pixels>> {
        let bounds = self.last_bounds()?;
        let line_height = self
            .style
            .as_ref()?
            .text
            .line_height_in_pixels(window.rem_size());
        let row = position.to_display_point(map).row();
        let space = map.row_space(row);
        let scrolled = map.visual_y_for_row(self.scroll_manager.scroll_position(map, cx).y);
        let start = map.visual_y_for_row(f64::from(row.0)) + f64::from(space.above) - scrolled;
        let end = map.visual_y_for_row(f64::from(row.0) + 1.) - f64::from(space.below) - scrolled;
        Some(bounds.top() + line_height * start as f32..bounds.top() + line_height * end as f32)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui::{Modifiers, TestAppContext};
    use multi_buffer::{MultiBufferOffset, MultiBufferSnapshot};
    use settings::CurrentLineHighlight;

    use super::PageLink;
    use crate::{
        Addon, DisplayPoint, display_map::DisplayRow, editor_tests::init_test,
        test::editor_test_context::EditorTestContext,
    };

    /// A page whose second line is a link.
    struct Page {
        opened: Rc<Cell<usize>>,
    }

    impl Addon for Page {
        fn is_page(&self) -> bool {
            true
        }

        fn link_at(&self, offset: MultiBufferOffset, _: &MultiBufferSnapshot) -> Option<PageLink> {
            let opened = self.opened.clone();
            (offset.0 >= 4).then(|| PageLink {
                start: multi_buffer::Anchor::Min,
                open: Rc::new(move |_, _, _, _| opened.set(opened.get() + 1)),
            })
        }

        fn to_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    #[gpui::test]
    async fn test_a_page_is_read_not_written(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let mut cx = EditorTestContext::new(cx).await;
        cx.set_state("oneˇ\ntwo");
        let look = |cx: &mut EditorTestContext| {
            cx.update_editor(|editor, window, cx| {
                let snapshot = editor.snapshot(window, cx);
                (snapshot.show_gutter, snapshot.current_line_highlight)
            })
        };
        let writing = look(&mut cx);
        assert!(writing.0 && writing.1 != CurrentLineHighlight::None);
        let two = cx.pixel_position_for(DisplayPoint::new(DisplayRow(1), 1));

        let opened = Rc::new(Cell::new(0));
        cx.update_editor(|editor, _, cx| {
            editor.register_addon(Page {
                opened: opened.clone(),
            });
            editor.page_changed(cx);
        });
        cx.run_until_parked();
        assert_eq!(look(&mut cx), (false, CurrentLineHighlight::None));
        cx.simulate_input("x");
        cx.update_editor(|editor, window, cx| {
            editor.insert("x", window, cx);
            editor.backspace(&Default::default(), window, cx);
        });
        assert_eq!(cx.buffer_text(), "one\ntwo");

        // The text has moved to where the gutter was.
        cx.simulate_click(
            two - gpui::point(two.x - gpui::px(12.), gpui::px(0.)),
            Modifiers::none(),
        );
        assert_eq!(opened.get(), 1);

        // Beside the column of a page is nothing to click on.
        cx.cx
            .simulate_resize(gpui::size(gpui::px(1000.), gpui::px(600.)));
        cx.update_editor(|editor, _, cx| {
            let column = crate::PageColumn {
                width: gpui::px(300.),
                ..crate::PageColumn::FULL
            };
            editor.set_page_column(Some(column), cx);
        });
        cx.run_until_parked();
        let map = cx
            .editor
            .read_with(&cx.cx, |editor, _| editor.last_position_map.clone())
            .expect("the page is drawn");
        let second_row = map.content_origin.y + map.line_height * 1.5;
        for (x, times) in [(-100., 1), (4., 2)] {
            let x = map.content_origin.x + gpui::px(x);
            cx.simulate_click(gpui::point(x, second_row), Modifiers::none());
            assert_eq!(opened.get(), times, "{x:?}");
        }

        cx.update_editor(|editor, _, cx| {
            editor.unregister_addon::<Page>();
            editor.page_changed(cx);
        });
        cx.run_until_parked();
        assert_eq!(look(&mut cx), writing);
        cx.simulate_input("x");
        assert_ne!(cx.buffer_text(), "one\ntwo");
    }
}
