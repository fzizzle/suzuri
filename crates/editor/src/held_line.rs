//! SUZURI: A scroll request names a line once. As the page changes around it, resolve that
//! line against the current map and the current limits, before drawing.

use std::{any::TypeId, ops::Range};

use gpui::{App, Bounds, Context, EntityId, Pixels, Window};
use multi_buffer::Anchor;
use text::Bias;

use crate::{
    DisplayPoint, Editor, RowExt as _,
    display_map::{DisplayRow, DisplaySnapshot, ToDisplayPoint as _},
    scroll::{ScrollAnchor, ScrollOffset, WasScrolled},
};

pub(crate) struct Hold {
    text: Anchor,
    goal: Goal,
    also: Option<Also>,
}

/// What has to be in sight as well, for as long as its owner asks for it. The page moves from the
/// goal by what that takes, and goes back to the goal without it.
struct Also {
    owner: TypeId,
    text: Anchor,
    measure: Measure,
}

impl Hold {
    /// Around this the heights have to be right.
    pub(crate) fn destination(&self) -> Anchor {
        self.also.as_ref().map_or(self.text, |also| also.text)
    }
}

/// Geometry for the current layout. All vertical positions are visual rows
/// from the start of the document. Insets and line height are in pixels.
pub struct MeasuredPage<'a> {
    pub map: &'a DisplaySnapshot,
    pub window: &'a Window,
    pub bounds: Bounds<Pixels>,
    pub line_height: Pixels,
    pub scrolled: f64,
    /// How far down the editor has moved in the window since the last frame, because the search
    /// bar opened or closed. An owner that remembers a height under the top of the editor takes
    /// this off it. `scrolled` has it already.
    pub bar_moved: Pixels,
}

impl MeasuredPage<'_> {
    pub fn lines(&self, distance: Pixels) -> f64 {
        f64::from(distance / self.line_height)
    }

    pub fn fit(&self, span: Range<f64>, above: Pixels, below: Pixels) -> f64 {
        self.fit_at(self.scrolled, span, above, below)
    }

    pub fn fit_at(&self, start: f64, span: Range<f64>, above: Pixels, below: Pixels) -> f64 {
        let to = fit(
            start,
            span,
            self.lines(above),
            self.lines(self.bounds.size.height - below),
        );
        // A rounded row boundary may differ from the edge by a fraction of a pixel.
        if self.line_height * (to - start).abs() as f32 <= gpui::px(1.) {
            start
        } else {
            to
        }
    }
}

type Measure = Box<dyn Fn(&Editor, &MeasuredPage, &mut Context<Editor>) -> Option<f64>>;

enum Goal {
    /// An owner in another crate can measure its contents, but cannot scroll the editor.
    Measured(TypeId, Measure),
    /// Text is coming in from elsewhere. Keep the line relative to the page.
    Incoming(ScrollOffset),
    /// At this height in the window, but not above the page.
    Window(Pixels),
    /// The page as it was, by the height of a line in the window, as the bars above a note can come
    /// and go. The line can begin above the page. `None` is the very top of the note.
    Restored(Option<Pixels>),
    /// So many lines under the top of the page, and the row that was at the top then.
    Page(ScrollOffset, ScrollOffset),
    /// The row of the text so many lines under the top.
    Row(ScrollOffset),
    /// Leave room to read the section under a heading.
    Heading,
    /// Remember the last page for the next change of height, until an edit or scroll.
    Inside {
        from_top: Pixels,
        edits: usize,
        body: (EntityId, Anchor),
        rows: crate::display_map::RowsId,
    },
    /// A saved place either identified the first visible text, or only
    /// the row at the top and the fraction scrolled past it.
    Opened { lines: f64, is_row: bool },
}

fn text_top(line: Anchor, map: &DisplaySnapshot) -> ScrollOffset {
    let row = line.to_display_point(map).row();
    map.visual_y_for_row(row.as_f64()) + ScrollOffset::from(map.row_space(row).above)
}

/// Move as little as possible, keeping the start of a line taller than the page.
fn fit(start: f64, span: Range<f64>, above: f64, bottom: f64) -> f64 {
    start.max(span.end - bottom).min(span.start - above)
}

impl Editor {
    /// Keeps a line where it was drawn last, although the text above it may have changed since: the
    /// one that is written, or the one in the middle of the page, which it also is when the cursor
    /// is out of sight. It is over as soon as anything scrolls.
    pub fn hold_line(&mut self, is_written: bool, cx: &mut Context<Self>) {
        // A tool that opened room in the page already holds the line it
        // belongs to. Incoming text must not replace it with a hidden cursor.
        if let Some((line, _)) = self.opening(cx)
            && self
                .scroll_manager
                .hold
                .as_ref()
                .is_some_and(|hold| hold.text == line && matches!(hold.goal, Goal::Measured(..)))
        {
            return;
        }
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
        let below = text_top(line, map) - map.visual_y_for_row(drawn.scroll_position.y);
        self.hold(line, Goal::Incoming(below), cx);
    }

    /// The page itself need not keep its top while incoming words hold another line.
    pub fn holds_line(&self) -> bool {
        matches!(
            self.scroll_manager.hold,
            Some(Hold {
                goal: Goal::Incoming(_),
                ..
            })
        )
    }

    /// Keeps the text at `y` in the window, clear of the bars above the editor.
    pub fn scroll_text_to_window_y(&mut self, text: Anchor, y: Pixels, cx: &mut Context<Self>) {
        self.hold(text, Goal::Window(y), cx);
    }

    pub fn show_heading(&mut self, text: Anchor, cx: &mut Context<Self>) {
        self.hold(text, Goal::Heading, cx);
    }

    /// The Line also uses this as the end of its glide to a heading.
    pub fn heading_y(y: Pixels, bounds: Bounds<Pixels>, line_height: Pixels) -> Pixels {
        let near = bounds.top() + (line_height * 3.).min(bounds.size.height * 0.25);
        if y >= bounds.top() && y <= near {
            y
        } else {
            near
        }
    }

    pub fn has_scroll_goal(&self) -> bool {
        self.scroll_manager.hold.is_some() || self.has_autoscroll_request()
    }

    pub fn hold_page_at(
        &mut self,
        place: Option<(Anchor, Pixels)>,
        show_cursor: bool,
        cx: &mut Context<Self>,
    ) {
        let (text, y) = place.map_or((Anchor::Min, None), |(text, y)| (text, Some(y)));
        self.hold(text, Goal::Restored(y), cx);
        if show_cursor {
            let cursor = self.selections.newest_anchor().head();
            self.also_show::<Self>(cursor, cx, move |editor, page, cx| {
                if !cursor.is_valid(page.map.buffer_snapshot()) {
                    return Some(page.scrolled);
                }
                let line =
                    editor.text_span(cursor, None, page.map, page.line_height, page.window, cx);
                let height = page.lines(page.bounds.size.height);
                Some(fit(page.scrolled, line, 0., height))
            });
        }
    }

    /// Keeps `line` where it is now, or the page if that is not in sight. A place where the page is
    /// held already stays the goal, unless it depends on where the page is.
    pub fn hold_here(&mut self, line: Anchor, window: &Window, cx: &mut Context<Self>) {
        let hold = self.scroll_manager.hold.as_ref();
        if hold.is_some_and(|hold| {
            let is_relative = matches!(
                hold.goal,
                Goal::Inside { .. } | Goal::Measured(..) | Goal::Heading
            );
            hold.also.is_none() && !is_relative
        }) {
            return;
        }
        // As the page is now, which may not have been drawn yet.
        let map = self.display_snapshot(cx);
        let scroll = self.scroll_manager.native_anchor(&map, cx);
        let top_row = self.scroll_position(cx).y;
        let scrolled = map.visual_y_for_row(top_row);
        let height = self.style(cx).text.line_height_in_pixels(window.rem_size());
        let below = self.text_span(line, None, &map, height, window, cx).start - scrolled;
        let is_seen = below >= 0. && below < self.visible_line_count().unwrap_or_default();
        if is_seen {
            self.hold(line, Goal::Page(below, top_row), cx);
        } else {
            let lines = -scroll.offset.y;
            self.hold(scroll.anchor, Goal::Row(lines), cx);
        }
    }

    /// Has the page show something as well, beside what it holds. `measure` starts from there, and
    /// ends the hold with `None`: the page then stands where it is.
    pub fn also_show<T: 'static>(
        &mut self,
        text: Anchor,
        cx: &mut Context<Self>,
        measure: impl Fn(&Editor, &MeasuredPage, &mut Context<Self>) -> Option<f64> + 'static,
    ) {
        if let Some(hold) = &mut self.scroll_manager.hold {
            hold.also = Some(Also {
                owner: TypeId::of::<T>(),
                text,
                measure: Box::new(measure),
            });
            cx.notify();
        }
    }

    /// The page goes back to where it was, unless it was moved since. Then it gives `false`.
    pub fn show_no_longer<T: 'static>(&mut self, cx: &mut Context<Self>) -> bool {
        let is_shown = self.also_shows::<T>();
        if is_shown && let Some(hold) = &mut self.scroll_manager.hold {
            hold.also = None;
            cx.notify();
        }
        is_shown
    }

    /// The page stays where it is, and nothing is shown for `T` any more.
    pub fn stay_after<T: 'static>(&mut self) {
        if self.also_shows::<T>() {
            self.release_page();
        }
    }

    fn also_shows<T: 'static>(&self) -> bool {
        let hold = self.scroll_manager.hold.as_ref();
        hold.and_then(|hold| hold.also.as_ref())
            .is_some_and(|also| also.owner == TypeId::of::<T>())
    }

    /// Remember a line drawn by a body. This never requests a scroll or another frame.
    pub fn remember_body_line(
        &mut self,
        text: Anchor,
        body: (EntityId, Anchor),
        drawn_y: Option<Pixels>,
        window: &Window,
        cx: &mut App,
    ) {
        if !self.has_scroll_goal() {
            let Some(drawn) = &self.last_position_map else {
                return;
            };
            // Use the same coordinates here and on the next change of
            // heights. A hitbox can start above the words it contains.
            let map = &drawn.snapshot;
            // Above the box, the ordinary scroll anchor already holds the
            // page. Don't let a title below it pull a later opening along.
            if drawn.scroll_position.y <= text.to_display_point(map).row().as_f64() {
                return;
            }
            let from_top = self.addons.values().find_map(|addon| {
                let span = addon.measured_text(
                    self,
                    text,
                    Some(body),
                    map,
                    drawn.line_height,
                    window,
                    cx,
                )?;
                let below = span.start - map.visual_y_for_row(drawn.scroll_position.y);
                Some(drawn.line_height * below as f32)
            });
            // A cached height can outlive its editor. Naming the line
            // in the actual drawing asks P2 to restore the map for it.
            let Some(from_top) =
                from_top.or_else(|| drawn_y.map(|y| y - drawn.text_hitbox.bounds.top()))
            else {
                return;
            };
            let rows = drawn.snapshot.rows_id();
            let edits = self.buffer.read(cx).snapshot(cx).edit_count();
            self.scroll_manager.hold = Some(Hold {
                text,
                goal: Goal::Inside {
                    from_top,
                    edits,
                    body,
                    rows,
                },
                also: None,
            });
        }
    }

    /// Resolve a target against each new map until the owner releases it,
    /// its text goes away or another scroll takes its place.
    pub fn hold_measured<T: 'static>(
        &mut self,
        text: Anchor,
        cx: &mut Context<Self>,
        measure: impl Fn(&Editor, &MeasuredPage, &mut Context<Self>) -> Option<f64> + 'static,
    ) {
        self.hold(
            text,
            Goal::Measured(TypeId::of::<T>(), Box::new(measure)),
            cx,
        );
    }

    /// The reader has acted on another line without asking to move the page.
    pub fn release_page(&mut self) {
        self.scroll_manager.hold = None;
    }

    pub fn held_by<T: 'static>(&self) -> bool {
        matches!(
            self.scroll_manager.hold.as_ref().map(|hold| &hold.goal),
            Some(Goal::Measured(owner, _)) if *owner == TypeId::of::<T>()
        )
    }

    pub fn release_hold<T: 'static>(&mut self) {
        if self.held_by::<T>() {
            self.release_page();
        }
    }

    pub fn remembers_body_line(&self) -> bool {
        self.scroll_manager
            .hold
            .as_ref()
            .is_some_and(|hold| matches!(hold.goal, Goal::Inside { .. }))
    }

    fn hold(&mut self, text: Anchor, goal: Goal, cx: &mut Context<Self>) {
        #[cfg(any(test, feature = "test-support"))]
        crate::page_counts::asked_to_scroll(cx.entity_id());
        self.scroll_manager.autoscroll_request = None;
        self.scroll_manager.hold = Some(Hold {
            text,
            goal,
            also: None,
        });
        cx.notify();
    }

    pub(crate) fn hold_opening(
        &mut self,
        scroll: ScrollAnchor,
        first: Option<(Anchor, f64)>,
        cx: &mut Context<Self>,
    ) {
        let (text, lines) = first.unwrap_or((scroll.anchor, -scroll.offset.y));
        self.hold(
            text,
            Goal::Opened {
                lines,
                is_row: first.is_none(),
            },
            cx,
        );
    }

    pub fn has_opening_hold(&self) -> bool {
        self.scroll_manager
            .hold
            .as_ref()
            .is_some_and(|hold| matches!(hold.goal, Goal::Opened { .. }))
    }

    pub fn leave_opened_place(&mut self) {
        if self.has_opening_hold() {
            self.scroll_manager.hold = None;
        }
    }

    /// The line in the measured document, before deciding which part to show.
    pub fn text_span(
        &self,
        text: Anchor,
        inside: Option<(EntityId, Anchor)>,
        map: &DisplaySnapshot,
        height: Pixels,
        window: &Window,
        cx: &mut App,
    ) -> Range<f64> {
        let row = text.to_display_point(map).row();
        if map.is_block_line(row)
            && let Some(span) = self
                .addons
                .values()
                .find_map(|addon| addon.measured_text(self, text, inside, map, height, window, cx))
        {
            return span;
        }
        let top = text_top(text, map);
        let bottom = map.visual_y_for_row(row.as_f64() + 1.) - f64::from(map.row_space(row).below);
        top..bottom
    }

    pub(crate) fn apply_hold(
        &mut self,
        map: &DisplaySnapshot,
        bounds: Bounds<Pixels>,
        line_height: Pixels,
        max_scroll_top: ScrollOffset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<WasScrolled> {
        let mut hold = self.scroll_manager.hold.take()?;
        if !hold.text.is_valid(map.buffer_snapshot()) {
            return None;
        }
        let inside = match hold.goal {
            Goal::Inside { body, edits, .. } if edits == map.buffer_snapshot().edit_count() => {
                Some(body)
            }
            Goal::Inside { .. } => return None,
            _ => None,
        };
        let text = hold.text;
        let mut position = self.scroll_manager.scroll_position(map, cx);
        let page_at = |row| MeasuredPage {
            map,
            window,
            bounds,
            line_height,
            scrolled: map.visual_y_for_row(row),
            bar_moved: Pixels::ZERO,
        };
        // A box travels with its pane. Only a search bar appearing or disappearing
        // asks to keep the line at its old position in the window.
        let bar_moved = self
            .expect_bounds_change
            .map_or(Pixels::ZERO, |previous| bounds.top() - previous.top());
        if let Goal::Inside { from_top, .. } = &mut hold.goal {
            *from_top -= bar_moved;
        }
        let y = match hold.goal {
            Goal::Inside { ref rows, .. }
                if *rows == map.rows_id() && self.expect_bounds_change.is_none() =>
            {
                position.y
            }
            Goal::Restored(None) => 0.,
            Goal::Measured(_, ref measure) => {
                let mut page = page_at(position.y);
                // The very top of a note stays the top.
                if position.y > 0. {
                    page.bar_moved = bar_moved;
                    page.scrolled += page.lines(bar_moved);
                }
                let to = measure(self, &page, cx)?;
                map.row_for_visual_y(to.max(0.))
            }
            Goal::Row(lines)
            | Goal::Opened {
                lines,
                is_row: true,
            } => {
                let row = text.to_display_point(map).row();
                let top = (row.as_f64() - lines).max(0.);
                if lines <= -1. {
                    top.min(crate::note_place::last_row_of_widgets(row, top, map).as_f64())
                } else {
                    top
                }
            }
            ref goal => {
                let top = if matches!(goal, Goal::Incoming(_)) {
                    text_top(text, map)
                } else if inside.is_some() {
                    // With no map for the body, the top of the entire widget
                    // would be a different line. Let the next drawing choose.
                    self.addons
                        .values()
                        .find_map(|addon| {
                            addon.measured_text(self, text, inside, map, line_height, window, cx)
                        })?
                        .start
                } else {
                    self.text_span(text, None, map, line_height, window, cx)
                        .start
                };
                let below = match *goal {
                    Goal::Measured(..) | Goal::Restored(None) => unreachable!(),
                    Goal::Incoming(lines)
                    | Goal::Page(lines, _)
                    | Goal::Row(lines)
                    | Goal::Opened { lines, .. } => lines,
                    Goal::Heading => {
                        let y = bounds.top()
                            + line_height * (top - map.visual_y_for_row(position.y)) as f32;
                        f64::from(
                            (Self::heading_y(y, bounds, line_height) - bounds.top()) / line_height,
                        )
                    }
                    Goal::Window(y) => f64::from((y - bounds.top()) / line_height).max(0.),
                    Goal::Inside { from_top, .. } => f64::from(from_top / line_height),
                    Goal::Restored(Some(y)) => f64::from((y - bounds.top()) / line_height),
                };
                let y = map.row_for_visual_y((top - below).max(0.));
                match *goal {
                    // Nothing has changed above the line, so do not round.
                    Goal::Page(_, was) if (y - was).abs() < 1e-3 => was,
                    _ => y,
                }
            }
        };
        let mut y = y.min(max_scroll_top);
        if let Some(also) = &hold.also {
            let page = page_at(y);
            let to = (also.measure)(self, &page, cx)?;
            if to != page.scrolled {
                y = map.row_for_visual_y(to.max(0.)).min(max_scroll_top);
            }
        }
        self.expect_bounds_change = None;
        let moved =
            if position.y == y || (y > 0. && y < max_scroll_top && (position.y - y).abs() < 1e-3) {
                WasScrolled(false)
            } else {
                position.y = y;
                self.set_scroll_position_internal(position, true, true, window, cx)
            };
        // This was our own adjustment. A reader scroll through set_anchor ends it.
        self.scroll_manager.hold = Some(hold);
        Some(moved)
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

        // An arrival can take longer than a second.
        let before = y_of("line 120", &mut cx);
        cx.update_editor(|editor, _, cx| editor.hold_line(true, cx));
        frame(&mut cx);
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.update_editor(|editor, _, cx| insert_above("line 119", "six\n", editor, cx));
        frame(&mut cx);
        assert_eq!(y_of("line 120", &mut cx), before);
    }

    #[gpui::test]
    async fn typing_at_the_foot_still_leaves_three_lines(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let mut cx = EditorTestContext::new(cx).await;
        let height = cx.update_editor(|editor, window, cx| {
            editor.set_vertical_scroll_margin(3, cx);
            editor
                .style(cx)
                .text
                .line_height_in_pixels(window.rem_size())
        });
        let window = cx.window;
        cx.simulate_window_resize(window, gpui::size(gpui::px(1000.), height * 10.));
        cx.set_state(&format!("{}ˇ{}", "line\n".repeat(9), "more\n".repeat(20)));
        cx.update_editor(|editor, window, cx| {
            editor.set_scroll_position(point(0., 0.), window, cx);
        });
        frame(&mut cx);
        cx.update_editor(|editor, window, cx| editor.insert("a", window, cx));
        frame(&mut cx);
        assert_eq!(
            cx.update_editor(|editor, _, cx| editor.scroll_position(cx).y),
            3.
        );
    }

    #[gpui::test]
    async fn a_line_at_a_window_position_waits_for_a_late_change(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let mut cx = EditorTestContext::new(cx).await;
        let text = (100..200)
            .map(|line| format!("line {line}\n"))
            .collect::<String>();
        cx.set_state(&text.replace("line 120", "ˇline 120"));
        frame(&mut cx);
        let y = cx.update_editor(|editor, _, cx| {
            let y = editor.last_bounds().unwrap().top() + gpui::px(80.);
            let line = editor.selections.newest_anchor().head();
            editor.scroll_text_to_window_y(line, y, cx);
            y
        });
        frame(&mut cx);
        assert_eq!(y_of("line 120", &mut cx), y);
        cx.update_editor(|editor, _, cx| insert_above("line 119", "new\n", editor, cx));
        frame(&mut cx);
        assert_eq!(y_of("line 120", &mut cx), y);

        // Restoring a page may leave the first line partly cut. Asking to
        // read that line puts it clear of the bars above the editor.
        let (top, line) = cx.update_editor(|editor, _, _| {
            (
                editor.last_bounds().unwrap().top(),
                editor.selections.newest_anchor().head(),
            )
        });
        let cut = top - gpui::px(5.);
        cx.update_editor(|editor, _, cx| editor.hold_page_at(Some((line, cut)), false, cx));
        frame(&mut cx);
        assert!((y_of("line 120", &mut cx) - cut).abs() <= gpui::px(1.));
        cx.update_editor(|editor, _, cx| editor.scroll_text_to_window_y(line, cut, cx));
        frame(&mut cx);
        assert_eq!(y_of("line 120", &mut cx), top);
    }
}
