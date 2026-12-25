//! SUZURI: Lines whose wrapped rows go on under the text after a mark, as in a list.
//!
//! The rows a line is wrapped to can stand in by whole spaces only. So the last space of the mark
//! is a placeholder that sets [`FoldPlaceholder::hangs_line`](crate::FoldPlaceholder), and it is
//! drawn as wide as it takes for the text after it to begin at a whole number of spaces.

use gpui::{IndentAdjustment, LineFragment, Pixels};

/// The least width of the placeholder, in spaces.
const LEAST_ROOM: f32 = 0.8;

/// How wide the placeholder is after `before` on its row.
pub(crate) fn placeholder_width(before: Pixels, space: Pixels) -> Pixels {
    if space <= Pixels::ZERO {
        return space;
    }
    // Widths that were summed up are a hair off.
    let columns = (before / space + LEAST_ROOM - 0.01).ceil();
    space * columns - before
}

/// The indentation of the rows after the first of a line that hangs behind `mark`, which is
/// everything up to the end of the placeholder.
pub(crate) fn indentation(
    mark: &[LineFragment],
    space: Pixels,
    text_width: impl Fn(&str) -> Pixels,
) -> IndentAdjustment {
    let mut width = Pixels::ZERO;
    let mut leading_spaces = 0;
    let mut is_leading = true;
    for fragment in mark {
        match fragment {
            LineFragment::Text { text } => {
                width += text_width(text);
                if is_leading {
                    let spaces = text.len() - text.trim_start_matches(' ').len();
                    leading_spaces += spaces;
                    is_leading = spaces == text.len();
                }
            }
            LineFragment::Element {
                width: element_width,
                ..
            } => {
                width += *element_width;
                is_leading = false;
            }
        }
    }
    let columns = if space > Pixels::ZERO {
        (width / space).round() as u32
    } else {
        0
    };
    IndentAdjustment::ExtraColumns(columns.saturating_sub(leading_spaces as u32))
}

/// The indentation of the rows after the first of a line that is indented behind a concealment of
/// nothing, as text off the page leaves at the start of the line after it. The wrapper takes it
/// for the line's first letter, so the spaces after it are added here.
pub(crate) fn behind_unseen(line: &str, adjustment: IndentAdjustment) -> IndentAdjustment {
    let seen = line.trim_start_matches(crate::display_map::UNSEEN);
    let spaces = (seen.len() - seen.trim_start_matches(' ').len()) as u32;
    if seen.len() == line.len() || spaces == 0 {
        return adjustment;
    }
    match adjustment {
        IndentAdjustment::NoIndent => adjustment,
        IndentAdjustment::SameIndent => IndentAdjustment::ExtraColumns(spaces),
        IndentAdjustment::ExtraColumns(extra) => {
            IndentAdjustment::ExtraColumns(extra.saturating_add(spaces))
        }
    }
}
