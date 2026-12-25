//! The signs that have no picture of their own. An editor marks each with a grey box, since one of
//! them in a program can be a trap. In a note they are wanted: a space that breaks no line stands
//! between a number and its unit. So a wide space is a space here, and what has no width is not
//! seen. On the line that is being edited both are marked, for whoever looks for one, and marking
//! the spaces moves nothing.

use std::ops::Range;

use editor::{
    Editor,
    display_map::{HighlightKey, is_wide_space},
};
use gpui::{Context, HighlightStyle, UnderlineStyle};
use multi_buffer::{MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _};
use text::Point;
use theme::ActiveTheme as _;
use ui::prelude::*;

use crate::{Extraction, SPACE, selection_row_ranges, still_page};

/// More lines than this are selected to be moved or copied, not to look for a space.
const MOST_ROWS: u32 = 200;

fn has_no_width(sign: char) -> bool {
    matches!(
        sign,
        '\u{ad}'
            | '\u{61c}'
            | '\u{200b}'
            | '\u{200c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
    )
}

impl Extraction<'_> {
    /// Hides the signs without a width off the line that is being edited. Those in code stay.
    pub(crate) fn hide_signs_without_width(&mut self) {
        if self.text.is_ascii() || !self.text.contains(has_no_width) {
            return;
        }
        // What is drawn in another's place has them within itself.
        let mut taken: Vec<Range<usize>> = self
            .inline
            .iter()
            .map(|marker| {
                marker.range.start.to_offset(self.snapshot).0
                    ..marker.range.end.to_offset(self.snapshot).0
            })
            .chain(self.code_spans.iter().cloned())
            .collect();
        taken.sort_by_key(|range| (range.start, range.end));

        let regions = self
            .prose_regions
            .iter()
            .chain(&self.heading_regions)
            .cloned()
            .collect::<Vec<_>>();
        for region in regions {
            let Some(text) = self.text.get(region.clone()) else {
                continue;
            };
            for (offset, sign) in text.match_indices(has_no_width) {
                let start = region.start + offset;
                let range = start..start + sign.len();
                let before = taken.partition_point(|other| other.start < range.end);
                if taken[..before].iter().any(|other| other.end > range.start) {
                    continue;
                }
                let line_start = self.text[..start].rfind('\n').map_or(0, |at| at + 1);
                let line_end = self.text[start..]
                    .find('\n')
                    .map_or(self.text.len(), |at| start + at);
                self.hide(range, line_start..line_end);
            }
        }
    }
}

/// Marks the wide spaces of the line that is being edited, and only those.
pub(crate) fn mark(editor: &mut Editor, cx: &mut Context<Editor>) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let is_drawn = editor
        .addon::<crate::LivePreviewAddon>()
        .is_some_and(|addon| addon.markers.is_some());
    let ranges = if is_drawn && still_page::selections_open_source(editor) {
        spaces_in_rows(&selection_row_ranges(editor, &snapshot), &snapshot)
    } else {
        Vec::new()
    };
    let key = HighlightKey::MarkdownLivePreview(SPACE);
    if ranges.is_empty() {
        if editor.text_highlights(key, cx).is_some() {
            editor.clear_highlights(key, cx);
        }
        return;
    }
    let ranges = ranges
        .into_iter()
        .map(|range| snapshot.anchor_after(range.start)..snapshot.anchor_before(range.end))
        .collect();
    let status = cx.theme().status();
    let style = HighlightStyle {
        background_color: Some(status.hint_background),
        underline: Some(UnderlineStyle {
            color: Some(status.hint),
            thickness: px(1.),
            wavy: false,
        }),
        ..Default::default()
    };
    editor.highlight_text(key, ranges, style, cx);
}

fn spaces_in_rows(
    rows: &[Range<u32>],
    snapshot: &MultiBufferSnapshot,
) -> Vec<Range<MultiBufferOffset>> {
    let mut spaces = Vec::new();
    let count = rows
        .iter()
        .map(|rows| rows.end - rows.start + 1)
        .sum::<u32>();
    if count > MOST_ROWS {
        return spaces;
    }
    for rows in rows {
        let end = Point::new(rows.end, snapshot.line_len(MultiBufferRow(rows.end)));
        let mut offset = Point::new(rows.start, 0).to_offset(snapshot);
        for chunk in snapshot.text_for_range(Point::new(rows.start, 0)..end) {
            if !chunk.is_ascii() {
                spaces.extend(
                    chunk
                        .match_indices(is_wide_space)
                        .map(|(at, space)| offset + at..offset + at + space.len()),
                );
            }
            offset += chunk.len();
        }
    }
    spaces.sort_by_key(|range| range.start);
    spaces.dedup();
    spaces
}
