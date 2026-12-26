//! Deletion beside something drawn in place of its Markdown.

use std::ops::Range;

use editor::Editor;
use gpui::{Action, App, Context, Subscription, WeakEntity, Window};
use multi_buffer::{
    MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};

use crate::{
    BlockRenderKind, InlineKind, InlineMarker, LivePreviewAddon, is_selected_in_table,
    selection_offset_ranges, still_page,
};

pub(crate) fn guard_deletion<A: Action>(
    editor: &mut Editor,
    forward: bool,
    cx: &mut Context<Editor>,
) -> Subscription {
    let weak = cx.weak_entity();
    editor.register_action::<A>(move |_, window, cx| {
        let in_table = weak.read_with(cx, is_selected_in_table).unwrap_or(false);
        if !in_table
            && !protects_block(&weak, forward, cx)
            && !enter_inline(&weak, forward, true, window, cx)
        {
            cx.propagate();
        }
    })
}

/// A drawn block needs its own line. Joining a heading onto the closing
/// fence of the properties turns the properties into ordinary text.
pub(crate) fn protects_block(weak: &WeakEntity<Editor>, forward: bool, cx: &App) -> bool {
    weak.read_with(cx, |editor, cx| {
        let Some(addon) = editor.addon::<LivePreviewAddon>() else {
            return false;
        };
        if addon.reading.on || addon.applied_blocks.is_empty() || editor.read_only(cx) {
            return false;
        }
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let selections = selection_offset_ranges(editor, &snapshot);
        addon.applied_blocks.iter().any(|block| {
            if block.below || matches!(block.kind, BlockRenderKind::Heading { .. }) {
                return false;
            }
            let start = block.range.start.to_offset(&snapshot).0;
            let end = block.range.end.to_offset(&snapshot).0;
            selections
                .iter()
                .any(|selection| breaks_block(selection, start..end, forward, &snapshot))
        })
    })
    .unwrap_or(false)
}

fn breaks_block(
    selection: &Range<usize>,
    block: Range<usize>,
    forward: bool,
    snapshot: &MultiBufferSnapshot,
) -> bool {
    let mut cut = selection.clone();
    if selection.is_empty() {
        // The first character is enough. A word stops at the line break.
        if forward {
            cut.end = (cut.end + 1).min(snapshot.len().0);
        } else {
            cut.start = cut.start.saturating_sub(1);
        }
    }
    if cut.is_empty() {
        return false;
    }
    if cut.start < block.end && block.start < cut.end {
        // A deliberate selection of the whole block can still remove it.
        return selection.is_empty() || cut.start > block.start || cut.end < block.end;
    }
    // A blank line can go. The break separating two lines of text must stay.
    if cut.start == block.end {
        let after = MultiBufferOffset(cut.end).to_point(snapshot);
        return after.column < snapshot.line_len(MultiBufferRow(after.row));
    }
    if cut.end == block.start {
        return MultiBufferOffset(cut.start).to_point(snapshot).column > 0;
    }
    false
}

/// From outside a drawn expression, take the first step into its words.
/// Once inside, the usual keys can edit the source.
pub(crate) fn enter_inline(
    weak: &WeakEntity<Editor>,
    forward: bool,
    word: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    weak.update(cx, |editor, cx| {
        let Some(markers) = editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.markers.as_ref())
        else {
            return false;
        };
        if markers.inline.is_empty()
            || editor.read_only(cx)
            || !still_page::selections_open_source(editor)
        {
            return false;
        }
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let mut selections = selection_offset_ranges(editor, &snapshot);
        let mut entered = false;
        for selection in &mut selections {
            if selection.start != selection.end {
                continue;
            }
            let at = selection.start;
            let side = |edge| {
                if forward {
                    snapshot.chars_at(MultiBufferOffset(edge)).next()
                } else {
                    snapshot.reversed_chars_at(MultiBufferOffset(edge)).next()
                }
            };
            let edge = if word && matches!(side(at), Some(' ' | '\t')) {
                if forward { at + 1 } else { at - 1 }
            } else {
                at
            };
            if !matches!(
                side(edge),
                Some('$' | '\\' | ')' | ']' | '[' | '<' | '>' | '*' | '_' | '~' | '`')
            ) {
                continue;
            }
            let place = markers.inline.iter().find_map(|marker| {
                let span = marker.reveal_span();
                let boundary = if forward { span.start } else { span.end };
                if boundary.to_offset(&snapshot).0 != edge {
                    return None;
                }
                let body = inline_body(marker, &snapshot)?;
                Some(if forward { body.start } else { body.end })
            });
            if let Some(place) = place {
                *selection = place..place;
                entered = true;
            }
        }
        if entered {
            editor.change_selections(Default::default(), window, cx, |selected| {
                selected.select_ranges(
                    selections
                        .into_iter()
                        .map(|range| MultiBufferOffset(range.start)..MultiBufferOffset(range.end)),
                );
            });
        }
        entered
    })
    .unwrap_or(false)
}

fn inline_body(marker: &InlineMarker, snapshot: &MultiBufferSnapshot) -> Option<Range<usize>> {
    if !matches!(
        marker.kind,
        InlineKind::Hide {
            reading_only: false,
            ..
        } | InlineKind::Link { .. }
            | InlineKind::Math { .. }
    ) {
        return None;
    }
    let span = marker.reveal_span();
    let start = span.start.to_offset(snapshot).0;
    let source: String = snapshot.text_for_range(span.clone()).collect();
    let end = start + source.len();
    let body = match source.as_bytes().first()? {
        b'\\' if source.starts_with(r"\(") && source.ends_with(r"\)") => start + 2..end - 2,
        b'[' if source.starts_with("[[") && source.ends_with("]]") => {
            let from = source.find('|').map_or(2, |pipe| pipe + 1);
            start + from..end - 2
        }
        b'[' => {
            let close = source.find("](").or_else(|| source.find("]["))?;
            start + 1..start + close
        }
        b'<' if source.ends_with('>') && matches!(marker.kind, InlineKind::Link { .. }) => {
            start + 1..end - 1
        }
        sign @ (b'$' | b'*' | b'_' | b'~' | b'`') => {
            let width = source
                .bytes()
                .take_while(|byte| byte == sign)
                .count()
                .min(source.bytes().rev().take_while(|byte| byte == sign).count());
            if width == 0 {
                return None;
            }
            start + width..end - width
        }
        _ => return None,
    };
    (!body.is_empty()).then_some(body)
}
