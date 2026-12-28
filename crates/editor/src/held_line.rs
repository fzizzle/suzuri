//! SUZURI: A line that stays where it is on the screen while text comes into the note that nobody
//! wrote here. What comes in gets its height over several frames, as its formulas and pictures are
//! drawn, and the page goes along with that for a moment.

use std::time::{Duration, Instant};

use gpui::{Context, Window};
use multi_buffer::Anchor;
use text::Bias;

use crate::{
    DisplayPoint, Editor, RowExt as _,
    display_map::{DisplayRow, DisplaySnapshot, ToDisplayPoint as _},
    scroll::{ScrollOffset, WasScrolled},
};

/// From the first frame on.
const HELD_FOR: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
pub(crate) struct HeldLine {
    line: Anchor,
    /// In lines of text, from the top of the page to where its text starts.
    below_top: ScrollOffset,
    /// When it was drawn first.
    since: Option<Instant>,
}

impl HeldLine {
    pub(crate) fn scroll_top(&self, map: &DisplaySnapshot) -> ScrollOffset {
        map.row_for_visual_y((text_top(self.line, map) - self.below_top).max(0.))
    }
}

fn text_top(line: Anchor, map: &DisplaySnapshot) -> ScrollOffset {
    let row = line.to_display_point(map).row();
    map.visual_y_for_row(row.as_f64()) + ScrollOffset::from(map.row_space(row).above)
}

impl Editor {
    /// Keeps a line where it was drawn last, although the text above it may have changed since: the
    /// one that is written, or the one in the middle of the page, which it also is when the cursor
    /// is out of sight. It is over as soon as anything scrolls.
    pub fn hold_line(&mut self, is_written: bool, cx: &mut Context<Self>) {
        let Some(drawn) = self.last_position_map.clone() else {
            return;
        };
        let map = &drawn.snapshot;
        let bounds = drawn.text_hitbox.bounds;
        let row_at = |y: gpui::Pixels| {
            let lines = ScrollOffset::from((y - bounds.top()) / drawn.line_height);
            let row = map.row_after_visual_offset(drawn.scroll_position.y, lines);
            DisplayRow(row as u32).min(map.max_point().row())
        };
        let written = is_written.then(|| {
            let head = self.selections.newest_anchor().head();
            if head.is_valid(map.buffer_snapshot()) {
                return Some(head.to_display_point(map).row());
            }
            // Written since the last frame.
            let cursor = self.pixel_position_of_newest_cursor?;
            Some(row_at(cursor.y))
        });
        let row = written
            .flatten()
            .filter(|row| drawn.visible_row_range.contains(row))
            .unwrap_or_else(|| row_at(bounds.center().y));
        let start = map
            .clip_point(DisplayPoint::new(row, 0), Bias::Left)
            .to_offset(map, Bias::Left);
        let line = map.buffer_snapshot().anchor_after(start);
        self.leave_opened_place();
        self.scroll_manager.held_line = Some(HeldLine {
            line,
            below_top: text_top(line, map) - map.visual_y_for_row(drawn.scroll_position.y),
            since: None,
        });
        cx.notify();
    }

    /// Whether a line is held now. Nothing else may put the page back meanwhile, as that is a
    /// scroll, which ends it.
    pub fn holds_line(&self) -> bool {
        self.scroll_manager.held_line.is_some()
    }

    pub(crate) fn keep_held_line(
        &mut self,
        map: &DisplaySnapshot,
        max_scroll_top: ScrollOffset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> WasScrolled {
        let Some(mut held) = self.scroll_manager.held_line.take() else {
            return WasScrolled(false);
        };
        let now = cx.background_executor().now();
        let since = *held.since.get_or_insert(now);
        if now.saturating_duration_since(since) > HELD_FOR {
            return WasScrolled(false);
        }
        let mut position = self.scroll_manager.scroll_position(map, cx);
        let y = held.scroll_top(map).min(max_scroll_top);
        let was_scrolled = if (position.y - y).abs() < 1e-3 {
            WasScrolled(false)
        } else {
            position.y = y;
            self.set_scroll_position_internal(position, true, true, window, cx)
        };
        self.scroll_manager.held_line = Some(held);
        was_scrolled
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::{Pixels, TestAppContext, point};
    use multi_buffer::MultiBufferOffset;

    use crate::{Editor, editor_tests::init_test, test::editor_test_context::EditorTestContext};

    fn frame(cx: &mut EditorTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn y_of(line: &str, cx: &mut EditorTestContext) -> Pixels {
        cx.update_editor(|editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let text = map.buffer_snapshot();
            let at = text.text().find(line).unwrap();
            let at = text.anchor_after(MultiBufferOffset(at));
            editor.window_y_of_text(at, &map, window, cx).unwrap().start
        })
    }

    fn insert_above(line: &str, new: &str, editor: &mut Editor, cx: &mut gpui::Context<Editor>) {
        editor.buffer().update(cx, |buffer, cx| {
            let at = buffer.snapshot(cx).text().find(line).unwrap();
            let at = MultiBufferOffset(at);
            buffer.edit([(at..at, new)], None, cx);
        });
    }

    #[gpui::test]
    async fn test_a_held_line_stays_when_text_comes_in_above_it(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let mut cx = EditorTestContext::new(cx).await;
        let lines = (100..200).map(|line| format!("line {line}\n"));
        let text = lines.collect::<String>().replace("line 120", "ˇline 120");
        cx.set_state(&text);
        cx.update_editor(|editor, window, cx| {
            editor.set_scroll_position(point(0., 12.5), window, cx)
        });
        frame(&mut cx);
        let is_in_the_middle = |y: Pixels, cx: &mut EditorTestContext| {
            let bounds = cx.update_editor(|editor, _, _| *editor.last_bounds().unwrap());
            (y - bounds.center().y).abs() < gpui::px(40.)
        };
        for is_written in [true, false] {
            let line = if is_written {
                "line 120".to_string()
            } else {
                (100..200)
                    .map(|line| format!("line {line}"))
                    .find(|line| {
                        let y = y_of(line, &mut cx);
                        is_in_the_middle(y, &mut cx)
                    })
                    .unwrap()
            };
            let before = y_of(&line, &mut cx);
            cx.update_editor(|editor, _, cx| {
                editor.hold_line(is_written, cx);
                insert_above("line 114", "one\ntwo\nthree\n", editor, cx);
            });
            frame(&mut cx);
            assert_eq!(y_of(&line, &mut cx), before, "{line}");

            // What came in gets higher when it is drawn.
            cx.update_editor(|editor, _, cx| insert_above("line 114", "four\n", editor, cx));
            frame(&mut cx);
            assert_eq!(y_of(&line, &mut cx), before, "{line}");

            // The page goes where it is taken.
            cx.update_editor(|editor, window, cx| {
                let y = editor.scroll_position(cx).y;
                editor.set_scroll_position(point(0., y + 1.), window, cx);
            });
            frame(&mut cx);
            let moved = y_of(&line, &mut cx);
            assert!(moved < before);
            cx.update_editor(|editor, _, cx| insert_above("line 105", "five\n", editor, cx));
            frame(&mut cx);
            assert_eq!(y_of(&line, &mut cx), moved, "{line}");
        }

        // It is over after a moment.
        let before = y_of("line 120", &mut cx);
        cx.update_editor(|editor, _, cx| editor.hold_line(true, cx));
        frame(&mut cx);
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.update_editor(|editor, _, cx| insert_above("line 119", "six\n", editor, cx));
        frame(&mut cx);
        assert!(y_of("line 120", &mut cx) > before);
    }
}
