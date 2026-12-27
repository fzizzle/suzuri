//! What is copied from a page. The marks of bold words, code and the like are not seen there, so a
//! selection can begin or end between two that belong together. The copy has both or none.

use std::ops::Range;

use collections::HashMap;
use editor::Editor;
use multi_buffer::{MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};

use crate::{
    LivePreviewAddon,
    blocks::selection_offset_ranges,
    markers::{InlineKind, MarkerSet},
};

/// The marks around some words: `**` and `**`, or two backticks.
struct Pair {
    opens: Range<usize>,
    closes: Range<usize>,
}

/// The source of all that is selected in `editor`, and whether that is more or less than its
/// selections hold.
pub(super) fn selected_source(
    editor: &Editor,
    snapshot: &MultiBufferSnapshot,
    cx: &mut gpui::App,
) -> (String, bool) {
    let limit = crate::sheet::covered_from(editor, cx).map(|point| point.to_offset(snapshot).0);
    let addon = editor.addon::<LivePreviewAddon>();
    let markers = addon.and_then(|addon| addon.markers.as_deref());
    let mut is_mended = false;
    let mut ranges = selection_offset_ranges(editor, snapshot);
    for range in &mut ranges {
        // The editor would copy the whole line of an extra cursor.
        if range.start == range.end {
            is_mended = true;
            continue;
        }
        let original = range.clone();
        // Drawings are selected as a whole. Touching an edge selects nothing.
        if let Some(addon) = addon {
            for block in addon.applied_blocks.iter().filter(|block| !block.below) {
                let start = block.range.start.to_offset(snapshot).0;
                let end = block.range.end.to_offset(snapshot).0;
                if range.start < end && start < range.end {
                    range.start = start.min(range.start);
                    range.end = end.max(range.end);
                }
            }
        }
        // A copy with added Markdown marks does not pass through the editor.
        if let Some(limit) = limit {
            range.end = range.end.min(limit);
        }
        is_mended |= *range != original;
    }

    // A block or a line can contain both the question and its covered answer.
    if editor.selections.has_excluded_ranges() {
        ranges = ranges
            .into_iter()
            .flat_map(|range| {
                let shown = editor.selections.selectable_ranges(range.clone(), snapshot);
                is_mended |= shown.as_slice() != [range];
                shown
            })
            .collect();
    }

    // A drag can start before an earlier selection. Two selections that reach
    // into the same drawing take it only once.
    ranges.retain(|range| !range.is_empty());
    ranges.sort_unstable_by_key(|range| range.start);
    ranges.dedup_by(|next, previous| {
        if next.start >= previous.end {
            return false;
        }
        previous.end = previous.end.max(next.end);
        is_mended = true;
        true
    });
    let texts = ranges
        .into_iter()
        .map(|range| {
            let pairs = markers.map_or(Vec::new(), |markers| pairs(markers, &range, snapshot));
            let selected = source(range.clone(), snapshot);
            let text = with_whole_pairs(range, &pairs, snapshot);
            is_mended |= text != selected;
            text
        })
        .collect::<Vec<_>>();
    (texts.join("\n"), is_mended)
}

fn source(range: Range<usize>, snapshot: &MultiBufferSnapshot) -> String {
    snapshot
        .text_for_range(MultiBufferOffset(range.start)..MultiBufferOffset(range.end))
        .collect()
}

/// The hidden marks that `range` begins or ends between, the outermost first.
fn pairs(markers: &MarkerSet, range: &Range<usize>, snapshot: &MultiBufferSnapshot) -> Vec<Pair> {
    let is_cut = |whole: &Range<usize>| {
        let holds = |end: usize| whole.start < end && end < whole.end;
        holds(range.start) || holds(range.end)
    };
    let mut marks: HashMap<(usize, usize), Vec<Range<usize>>> = HashMap::default();
    for marker in &markers.inline {
        if let InlineKind::Hide { reveal_span, .. } = &marker.kind {
            let whole =
                reveal_span.start.to_offset(snapshot).0..reveal_span.end.to_offset(snapshot).0;
            if is_cut(&whole) {
                let mark = marker.range.start.to_offset(snapshot).0
                    ..marker.range.end.to_offset(snapshot).0;
                marks
                    .entry((whole.start, whole.end))
                    .or_default()
                    .push(mark);
            }
        }
    }
    let mut wholes = marks.into_iter().collect::<Vec<_>>();
    wholes.sort_by_key(|((start, end), _)| (*start, std::cmp::Reverse(*end)));
    wholes
        .into_iter()
        .filter_map(|((start, end), mut marks)| {
            // Each `*` of a `**` is a mark of its own.
            marks.sort_by_key(|mark| mark.start);
            let opens = marks.iter().fold(start..start, |opens, mark| {
                if mark.start == opens.end {
                    start..mark.end
                } else {
                    opens
                }
            });
            let closes = marks.iter().rev().fold(end..end, |closes, mark| {
                if mark.end == closes.start {
                    mark.start..end
                } else {
                    closes
                }
            });
            let is_pair = !opens.is_empty()
                && opens.end <= closes.start
                && source(opens.clone(), snapshot) == source(closes.clone(), snapshot);
            is_pair.then_some(Pair { opens, closes })
        })
        .collect()
}

fn with_whole_pairs(
    mut range: Range<usize>,
    pairs: &[Pair],
    snapshot: &MultiBufferSnapshot,
) -> String {
    // A mark without any of its words is no part of what was selected.
    for pair in pairs {
        if (pair.closes.start..pair.closes.end).contains(&range.start) {
            range.start = pair.closes.end.min(range.end);
        }
    }
    for pair in pairs.iter().rev() {
        if pair.opens.start < range.end && range.end <= pair.opens.end {
            range.end = pair.opens.start.max(range.start);
        }
    }
    let mut before = String::new();
    let mut after = String::new();
    for pair in pairs {
        let begins_inside = pair.opens.start < range.start && range.start < pair.closes.start;
        let ends_inside = pair.opens.end < range.end && range.end < pair.closes.end;
        if begins_inside && range.end >= pair.closes.end {
            before += &source(pair.opens.start..range.start.min(pair.opens.end), snapshot);
        }
        if ends_inside && range.start <= pair.opens.start {
            let rest = source(range.end.max(pair.closes.start)..pair.closes.end, snapshot);
            after.insert_str(0, &rest);
        }
    }
    before + &source(range, snapshot) + &after
}
