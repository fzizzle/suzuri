//! SUZURI: How a selection looks on a line that stands in beside a block, as a reason beside its
//! formula. The block has its rows below that line and is drawn up to its left, so what is selected
//! is not where the rows are.

use std::ops::Range;

use gpui::{Pixels, px};

use super::{EditorLayout, HighlightedRange, HighlightedRangeLine};
use crate::{DisplayPoint, DisplayRow, RowExt as _, line_indents::LinesBesideBlock};

/// Between the formula and the reason, in lines.
const APART: f32 = 0.5;

/// `highlighted` as it is to be painted, in parts that each have one left edge. A reason with its
/// formula is one even area. Of a reason alone only its own column is.
pub(super) fn parts(
    range: &Range<DisplayPoint>,
    first_row: DisplayRow,
    highlighted: HighlightedRange,
    layout: &EditorLayout,
) -> Vec<HighlightedRange> {
    let steps = &layout.lines_beside_blocks;
    if steps.is_empty() {
        return vec![highlighted];
    }
    let position_map = &layout.position_map;
    let line_height = position_map.line_height;
    let left = layout.content_origin.x - Pixels::from(position_map.scroll_pixel_position.x);
    let right = |end_x: Pixels| {
        layout
            .selected_block_width
            .map_or(end_x, |width| layout.content_origin.x + width)
    };
    let left_of_lines = |step: &LinesBesideBlock, row: DisplayRow| {
        let first_drawn = layout.visible_display_row_range.start;
        let line = position_map
            .line_layouts
            .get(row.0.checked_sub(first_drawn.0)? as usize)?;
        Some(left + line.x_for_index(step.spaces as usize))
    };
    let has_block = |step: &LinesBesideBlock| {
        range.start.row() <= step.block.start && step.block.start < range.end.row()
    };
    let has_all = |step: &LinesBesideBlock| {
        has_block(step) && range.start <= DisplayPoint::new(step.lines.start, step.spaces)
    };
    let is_between = |row: DisplayRow| {
        steps.windows(2).any(|pair| {
            (pair[0].block.end..pair[1].lines.start).contains(&row)
                && pair[1].follows
                && has_block(&pair[0])
                && has_all(&pair[1])
        })
    };
    // A formula can go up into the empty line before its reason.
    let below_empty_line = |row: DisplayRow| {
        let first_drawn = layout.visible_display_row_range.start;
        let line = position_map
            .line_layouts
            .get(row.0.checked_sub(first_drawn.0)? as usize)?;
        steps
            .iter()
            .find(|step| line.len == 0 && step.lines.start == row.next_row())
    };

    let new_part = |start_y: Pixels| HighlightedRange {
        start_y,
        lines: Vec::new(),
        color: highlighted.color,
        corner_radius: highlighted.corner_radius,
    };
    let mut parts: Vec<(HighlightedRange, Pixels)> = Vec::new();
    let mut y = highlighted.start_y;
    for (index, line) in highlighted.lines.iter().enumerate() {
        let row = DisplayRow(first_row.0 + index as u32);
        let mut top = y;
        y += line.line_height;
        let step = steps
            .iter()
            .find(|step| (step.lines.start..step.block.end).contains(&row));
        let (start_x, end_x) = match step {
            Some(step) if has_all(step) => {
                if row == range.start.row() {
                    // The formula can be higher than the first line of its reason.
                    top -= line_height * position_map.snapshot.row_space(row).above;
                }
                (left, right(line.end_x))
            }
            Some(step) if step.lines.contains(&row) => {
                let own = left_of_lines(step, row).unwrap_or(line.start_x);
                (line.start_x.max(own), line.end_x)
            }
            Some(_) => continue,
            None if is_between(row) => (left, right(line.end_x)),
            None => {
                let own = below_empty_line(row)
                    .filter(|step| !has_block(step))
                    .and_then(|step| left_of_lines(step, step.lines.start));
                (own.unwrap_or(line.start_x), line.end_x)
            }
        };
        let line = HighlightedRangeLine {
            line_height: y - top,
            start_x,
            end_x,
        };
        let goes_on = parts.last().is_some_and(|(part, bottom)| {
            let is_below = (*bottom - top).abs() < px(0.5);
            let is_under = part.lines.last().is_some_and(|above| {
                (above.start_x - start_x).abs() < px(0.5)
                    // Only the first line of a selection begins further to the right.
                    || part.lines.len() == 1 && above.start_x > start_x
            });
            is_below && is_under
        });
        if !goes_on {
            parts.push((new_part(top), top));
        }
        if let Some((part, bottom)) = parts.last_mut() {
            part.lines.push(line);
            *bottom = y;
        }
    }
    let mut parts = parts.into_iter().map(|(part, _)| part).collect::<Vec<_>>();

    // The formula of a reason of which only a part is selected, or nothing.
    for step in steps
        .iter()
        .filter(|step| has_block(step) && !has_all(step))
    {
        let Some(reason) = (step.lines.start.0..step.lines.end.0)
            .find_map(|row| left_of_lines(step, DisplayRow(row)))
        else {
            continue;
        };
        let top = position_map.viewport_y_for_row(step.lines.start.as_f64());
        let bottom = position_map.viewport_y_for_row(step.block.end.as_f64());
        let mut part = new_part(layout.content_origin.y + top);
        part.lines.push(HighlightedRangeLine {
            line_height: bottom - top,
            start_x: left,
            end_x: (reason - line_height * APART).max(left),
        });
        parts.push(part);
    }
    parts
}
