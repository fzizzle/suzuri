//! Lists while writing: the rows an item is wrapped to go on under its words, not under its mark.
//!
//! The mark stays as it is written, or as it is drawn in its place. Only the space after it is
//! made a placeholder, which is as wide as it takes for the words to begin at a whole number of
//! spaces, because wrapped rows can stand in by whole spaces only. Continuation lines inside the
//! same item (such as the line after `<br>` at the end of a row) get matching indentation so they
//! start under the item's words too. On a page being read the marks are drawn by
//! [`Plan::conceal`](crate::reading::page::Plan::conceal) instead.

use std::{any::TypeId, ops::Range, sync::Arc};

use collections::{HashMap, HashSet};
use editor::{FoldPlaceholder, display_map::Concealment};
use gpui::{App, Pixels, SharedString, px};
use multi_buffer::{
    MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use text::Point;
use ui::prelude::*;

use crate::{
    LivePreviewFoldTag,
    formulas::at_editor_font_size,
    markers::{InlineKind, MarkerSet},
    reading::page::Look,
    still_page::RevealSignature,
};

/// Distinct from what [`marker_content_key`](crate::folds::marker_content_key) gives.
const CONTENT_KEY: u64 = u64::MAX - 1;
/// Distinct from `CONTENT_KEY` and from the line-break and soft-break keys.
const CONTINUATION_KEY_BASE: u64 = u64::MAX - 16;
/// Matches `editor::hanging_lines::LEAST_ROOM`.
const LEAST_ROOM: f32 = 0.8;

pub(crate) fn conceal(
    markers: &MarkerSet,
    snapshot: &MultiBufferSnapshot,
    concealments: &mut Vec<Concealment>,
) {
    let placeholder = FoldPlaceholder {
        constrain_width: false,
        merge_adjacent: false,
        type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
        collapsed_text: Some(SharedString::new_static(" ")),
        hangs_line: true,
        ..FoldPlaceholder::default()
    };
    concealments.extend(markers.list_items.iter().filter_map(|item| {
        let words = item.words_start().to_offset(snapshot);
        let space = MultiBufferOffset(words.0.checked_sub(1)?);
        // Without a space the item is still being written.
        if !matches!(snapshot.chars_at(space).next(), Some(' ' | '\t')) {
            return None;
        }
        Some(Concealment {
            // What is typed on either side stays outside.
            range: snapshot.anchor_after(space)..snapshot.anchor_before(words),
            placeholder: placeholder.clone(),
            content_key: CONTENT_KEY,
        })
    }));
}

/// Aligns the leading spaces of continuation lines inside list items with where
/// the item's first line of text begins after its hanging mark placeholder.
pub(crate) fn conceal_continuations(
    markers: &MarkerSet,
    reveal: &RevealSignature,
    joined_rows: &HashMap<u32, u32>,
    snapshot: &MultiBufferSnapshot,
    cx: &App,
    concealments: &mut Vec<Concealment>,
) {
    if markers.list_items.is_empty() {
        return;
    }
    let font_size = Look::Writing.text_size(cx);
    let space = writing_space_width(font_size, cx);
    if space <= px(0.) {
        return;
    }

    let joined_targets: HashSet<u32> = joined_rows.values().copied().collect();
    let item_starts: HashSet<u32> = markers
        .list_items
        .iter()
        .map(|item| item.whole().start.to_point(snapshot).row)
        .collect();
    // Widgets have their own place, and in code the spaces mean something.
    let other_rows: HashSet<u32> = markers
        .blocks
        .iter()
        .map(|block| &block.range)
        .chain(&markers.indented_code)
        .flat_map(|range| range.start.to_point(snapshot).row..=range.end.to_point(snapshot).row)
        .collect();
    // A mark is written out where the cursor touches it, and then the words begin further on.
    let written_marks: HashSet<u32> = markers
        .inline
        .iter()
        .enumerate()
        .filter(|(index, marker)| {
            matches!(
                marker.kind,
                InlineKind::Bullet | InlineKind::Checkbox { .. }
            ) && reveal.reveals_inline(*index)
        })
        .map(|(_, marker)| marker.range.start.to_point(snapshot).row)
        .collect();

    // Innermost list item (later in `markers.list_items`) wins for each continuation row.
    let mut row_columns: HashMap<u32, usize> = HashMap::default();
    for item in &markers.list_items {
        let start_row = item.whole().start.to_point(snapshot).row;
        let end_row = item.whole().end.to_point(snapshot).row;
        if end_row <= start_row {
            continue;
        }
        let Some(columns) = item_hang_columns(
            item.whole().start.to_offset(snapshot)..item.words_start().to_offset(snapshot),
            written_marks.contains(&start_row),
            font_size,
            space,
            snapshot,
            cx,
        ) else {
            continue;
        };
        for row in (start_row + 1)..=end_row {
            if !item_starts.contains(&row) {
                row_columns.insert(row, columns);
            }
        }
    }

    for (row, columns) in row_columns {
        // Not where the cursor is either: the line would jump aside when it comes and goes.
        if joined_targets.contains(&row) || other_rows.contains(&row) {
            continue;
        }
        let line_len = snapshot.line_len(MultiBufferRow(row));
        let line: String = snapshot
            .text_for_range(Point::new(row, 0)..Point::new(row, line_len))
            .collect();
        if line.trim().is_empty() {
            continue;
        }
        let indentation = line.len() - line.trim_start_matches(' ').len();
        if indentation == 0 || indentation == columns {
            continue;
        }
        concealments.push(Concealment {
            range: snapshot.anchor_before(Point::new(row, 0))
                ..snapshot.anchor_after(Point::new(row, indentation as u32)),
            placeholder: FoldPlaceholder {
                render: Arc::new(move |_, _, _| {
                    at_editor_font_size(move |font_size, cx| {
                        div()
                            .w(writing_space_width(font_size, cx) * columns as f32)
                            .into_any_element()
                    })
                    .into_any_element()
                }),
                constrain_width: false,
                merge_adjacent: false,
                type_tag: Some(TypeId::of::<LivePreviewFoldTag>()),
                collapsed_text: Some(SharedString::from(" ".repeat(columns))),
                ..FoldPlaceholder::default()
            },
            content_key: CONTINUATION_KEY_BASE.wrapping_sub(columns as u64),
        });
    }
}

fn writing_space_width(font_size: Pixels, cx: &App) -> Pixels {
    let font_id = cx.text_system().resolve_font(&Look::Writing.font(cx));
    cx.text_system().layout_width(font_id, font_size, ' ')
}

fn writing_text_width(text: &str, font_size: Pixels, cx: &App) -> Pixels {
    let font_id = cx.text_system().resolve_font(&Look::Writing.font(cx));
    text.chars()
        .map(|ch| cx.text_system().layout_width(font_id, font_size, ch))
        .fold(px(0.), |total, width| total + width)
}

/// How many spaces wide the item's mark and its hanging space placeholder are on its first row.
fn item_hang_columns(
    marker_range: Range<MultiBufferOffset>,
    revealed: bool,
    font_size: Pixels,
    space: Pixels,
    snapshot: &MultiBufferSnapshot,
    cx: &App,
) -> Option<usize> {
    if marker_range.start >= marker_range.end {
        return None;
    }
    let marker: String = snapshot.text_for_range(marker_range).collect();
    let before = marker.strip_suffix([' ', '\t'])?;
    let leading_len = before.len() - before.trim_start_matches(' ').len();
    let (leading, mark) = before.split_at(leading_len);
    let before_width = if !revealed && matches!(mark, "-" | "+" | "*") {
        writing_text_width(leading, font_size, cx) + writing_text_width("•", font_size, cx)
    } else if !revealed && (mark.ends_with("[ ]") || mark.ends_with("[x]") || mark.ends_with("[X]"))
    {
        writing_text_width(leading, font_size, cx) + ui::Checkbox::container_size()
    } else {
        writing_text_width(before, font_size, cx)
    };
    let columns = ((before_width / space + LEAST_ROOM - 0.01).ceil() as usize).max(1);
    Some(columns)
}
