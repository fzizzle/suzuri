//! SUZURI: Lines that stand in from the left without a space being written in front of them, as a
//! reason that is set beside its formula. All the rows of such a line are wrapped under each other,
//! as those of an indented line are.

use std::ops::Range;

use gpui::Context;
use multi_buffer::{Anchor, MultiBufferRow, ToPoint as _};
use project::InlayId;
use text::{Bias, Point, Rope};
use util::post_inc;

use crate::{
    DisplayPoint, DisplayRow, DisplaySnapshot, Editor, RowExt as _,
    display_map::ToDisplayPoint as _,
    inlays::{Inlay, InlayContent},
};

#[derive(Default)]
pub(crate) struct LineIndents {
    lines: Vec<(InlayId, Anchor, u32)>,
    /// See [`Editor::set_rows_drawn_below`].
    pub(crate) rows_below: u32,
}

/// Lines that stand in, and the block below them that is drawn up beside them.
#[derive(Debug)]
pub(crate) struct LinesBesideBlock {
    pub(crate) lines: Range<DisplayRow>,
    pub(crate) spaces: u32,
    pub(crate) block: Range<DisplayRow>,
    /// Nothing is written between these lines and the block before them in the list.
    pub(crate) follows: bool,
}

impl DisplaySnapshot {
    /// The text the page is at when this is at its top. To the left of a line that stands in is the
    /// end of the line above, which is another row.
    pub(crate) fn text_at_top(&self, top: DisplayPoint) -> Point {
        let mut text = self.clip_point(top, Bias::Left);
        if text.row() < top.row() {
            let after_room = self.clip_point(top, Bias::Right);
            if after_room.row() == top.row() {
                text = after_room;
            }
        }
        text.to_point(self)
    }
}

impl Editor {
    /// Has the lines that begin at these places stand in by so many spaces, and no other lines.
    /// What is selected, copied or searched is the text as before.
    pub fn set_line_indents(&mut self, indents: Vec<(Anchor, u32)>, cx: &mut Context<Self>) {
        let is_same = self.line_indents.lines.len() == indents.len()
            && self
                .line_indents
                .lines
                .iter()
                .zip(&indents)
                .all(|((_, line, spaces), new)| (line, spaces) == (&new.0, &new.1));
        if is_same {
            return;
        }
        let lines = indents
            .into_iter()
            .map(|(line, spaces)| {
                let id = InlayId::DebuggerValue(post_inc(&mut self.next_inlay_id));
                (id, line, spaces)
            })
            .collect();
        let old = std::mem::replace(&mut self.line_indents.lines, lines);
        let old = old.into_iter().map(|(id, _, _)| id).collect::<Vec<_>>();
        let new = self
            .line_indents
            .lines
            .iter()
            .map(|(id, line, spaces)| Inlay {
                id: *id,
                position: *line,
                content: InlayContent::Text(Rope::from(" ".repeat(*spaces as usize).as_str())),
            })
            .collect();
        self.splice_inlays(&old, new, cx);
    }

    /// Those with a row in `rows`, and the one before them.
    pub(crate) fn lines_beside_blocks(
        &self,
        rows: Range<DisplayRow>,
        map: &DisplaySnapshot,
    ) -> Vec<LinesBesideBlock> {
        let buffer = map.buffer_snapshot();
        let lines = &self.line_indents.lines;
        let row_of = |line: &Anchor| line.to_point(buffer).row;
        let top = DisplayPoint::new(rows.start, 0).to_point(map).row;
        let mut first = lines.partition_point(|(_, line, _)| row_of(line) < top);
        // A block in view can belong to lines above, and what is between it and the one before it
        // is painted as well.
        for _ in 0..2 {
            first = first.saturating_sub(1);
            while let Some((_, line, _)) = lines.get(first)
                && let Some(before) = first.checked_sub(1)
                && lines
                    .get(before)
                    .is_some_and(|(_, above, _)| row_of(above) + 1 == row_of(line))
            {
                first = before;
            }
        }
        let mut found: Vec<LinesBesideBlock> = Vec::new();
        for (_, line, spaces) in lines.iter().skip(first) {
            let start = line.to_point(buffer);
            let end = Point::new(start.row, buffer.line_len(MultiBufferRow(start.row)));
            let start = start.to_display_point(map).row();
            if start >= rows.end {
                break;
            }
            let end = end.to_display_point(map).row().next_row();
            match found.last_mut() {
                // The next line of the same reason.
                Some(last) if last.lines.end == start => last.lines.end = end,
                _ => found.push(LinesBesideBlock {
                    lines: start..end,
                    spaces: *spaces,
                    block: end..end,
                    follows: false,
                }),
            }
        }
        let is_blank = |row: u32| map.line_len(DisplayRow(row)) == 0;
        found.retain_mut(|step| {
            let after = step.lines.end;
            // One blank line can be between them, or a few.
            let below = map
                .blocks_in_range(after..DisplayRow(after.0 + 8))
                .find(|(start, block)| *start >= after && block.is_replacement());
            let Some((start, block)) = below else {
                return false;
            };
            step.block = start..DisplayRow(start.0 + block.height());
            (after.0..start.0).all(is_blank)
        });
        for index in 1..found.len() {
            let between = found[index - 1].block.end.0..found[index].lines.start.0;
            found[index].follows = between.len() < 8 && between.into_iter().all(is_blank);
        }
        let first = found
            .iter()
            .position(|step| step.block.end > rows.start)
            .unwrap_or(found.len());
        found.drain(..first.saturating_sub(1));
        found
    }

    /// Lays out this many rows below the last one in view as well, for a block that is drawn beside
    /// the lines above it.
    pub fn set_rows_drawn_below(&mut self, rows: u32) {
        self.line_indents.rows_below = rows;
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use multi_buffer::{MultiBufferOffset, ToPoint as _};
    use text::Point;

    use crate::{
        actions::{Copy, SelectAll},
        editor_tests::init_test,
        test::editor_test_context::EditorTestContext,
    };

    #[gpui::test]
    async fn test_a_line_stands_in_and_stays_as_it_is_written(cx: &mut TestAppContext) {
        init_test(cx, |_| {});
        let mut cx = EditorTestContext::new(cx).await;
        let text = &format!("one\n{}\nthree", "word ".repeat(60).trim_end());
        cx.set_state(&format!("ˇ{text}"));
        cx.update_editor(|editor, _, cx| {
            editor.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
        });
        cx.run_until_parked();
        let before = cx.display_text();

        let line = cx.update_editor(|editor, _, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            snapshot.anchor_before(Point::new(1, 0))
        });
        cx.update_editor(|editor, _, cx| editor.set_line_indents(vec![(line, 6)], cx));
        cx.run_until_parked();
        let shown = cx.display_text();
        let rows = shown.split('\n').collect::<Vec<_>>();
        assert!(rows.len() > 3, "{shown}");
        assert_eq!((rows.first(), rows.last()), (Some(&"one"), Some(&"three")));
        let line_rows = &rows[1..rows.len() - 1];
        let stands_in = |row: &&str| row.starts_with("      word");
        assert!(line_rows.iter().all(stands_in), "{shown}");

        cx.dispatch_action(SelectAll);
        cx.dispatch_action(Copy);
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_ref(), Some(text));
        // The text begins after the room in front of it.
        let column = cx.update_editor(|editor, _, cx| {
            use crate::display_map::ToDisplayPoint as _;
            let map = editor.display_snapshot(cx);
            MultiBufferOffset(4).to_display_point(&map).column()
        });
        assert!(column == 0 || column == 6, "{column}");

        // A page with the line at its top is at that line, not at the one above.
        cx.update_editor(|editor, window, cx| {
            editor.set_scroll_position(gpui::point(0., 1.5), window, cx);
            let map = editor.display_snapshot(cx);
            let top = editor.scroll_manager.native_anchor(&map, cx);
            let line = top.anchor.to_point(map.buffer_snapshot());
            assert_eq!((line, top.offset.y), (Point::new(1, 0), 0.5));
        });

        cx.update_editor(|editor, _, cx| editor.set_line_indents(Vec::new(), cx));
        cx.run_until_parked();
        assert_eq!(cx.display_text(), before);
    }
}
