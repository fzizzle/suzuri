//! Deletion beside something drawn in place of its Markdown.

use std::ops::Range;

use editor::Editor;
use gpui::{Action, App, Context, Subscription, WeakEntity, Window};
use multi_buffer::{
    MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};

use crate::{
    LivePreviewAddon,
    block_edge::{delete_adjacent_citation, delete_adjacent_to_block},
    cells::{clear_selected_table_cells, delete_selected_table_unit},
    keys,
    markers::{BlockRenderKind, InlineKind, InlineMarker},
    still_page,
};

pub(crate) fn guard_deletion<A: Action>(
    editor: &mut Editor,
    forward: bool,
    delete: fn(&mut Editor, &A, &mut Window, &mut Context<Editor>),
    cx: &mut Context<Editor>,
) -> Subscription {
    keys::own_command(
        editor,
        cx,
        |_, _, _| false,
        move |weak, action, window, cx| {
            handle_deletion(weak, forward, true, window, cx, |editor, window, cx| {
                delete(editor, action, window, cx)
            })
        },
    )
}

pub(crate) fn delete_character<A: Action>(
    editor: &mut Editor,
    forward: bool,
    delete: fn(&mut Editor, &A, &mut Window, &mut Context<Editor>),
    cx: &mut Context<Editor>,
) -> Subscription {
    keys::own_command(
        editor,
        cx,
        |weak, window, cx| {
            clear_selected_table_cells(weak, cx) || delete_selected_table_unit(weak, window, cx)
        },
        move |weak, action, window, cx| {
            handle_deletion(weak, forward, false, window, cx, |editor, window, cx| {
                delete(editor, action, window, cx)
            }) || delete_adjacent_citation(weak, forward, cx)
                || delete_adjacent_to_block(weak, forward, cx)
        },
    )
}

/// Keep the cursors entering a mark or stopped at a block out of this
/// deletion. Run the editor's own command at the others so that indentation,
/// paired brackets and word boundaries still work. One undo restores them all.
fn handle_deletion(
    weak: &WeakEntity<Editor>,
    forward: bool,
    word: bool,
    window: &mut Window,
    cx: &mut App,
    delete: impl FnOnce(&mut Editor, &mut Window, &mut Context<Editor>),
) -> bool {
    weak.update(cx, |editor, cx| {
        let Some(addon) = editor.addon::<LivePreviewAddon>() else {
            return false;
        };
        if addon.reading.on || editor.read_only(cx) || editor.selections.pending_anchor().is_some()
        {
            return false;
        }
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let mut held = Vec::new();
        let mut ordinary = Vec::new();
        let reveal = still_page::selections_open_source(editor);
        for &selection in editor.selections.disjoint_anchors() {
            let offsets = selection.map(|anchor| anchor.to_offset(&snapshot));
            let range = offsets.start.0..offsets.end.0;
            if addon.applied_blocks.iter().any(|block| {
                if block.below || matches!(block.kind, BlockRenderKind::Heading { .. }) {
                    return false;
                }
                let start = block.range.start.to_offset(&snapshot).0;
                let end = block.range.end.to_offset(&snapshot).0;
                breaks_block(&range, start..end, forward, &snapshot)
            }) {
                held.push(selection);
            } else if range.is_empty()
                && reveal
                && let Some(markers) = &addon.markers
                && let Some(place) = inside(&markers.inline, range.start, forward, word, &snapshot)
            {
                let mut entered = selection;
                entered.collapse_to(
                    snapshot.anchor_before(MultiBufferOffset(place)),
                    language::SelectionGoal::None,
                );
                held.push(entered);
            } else {
                ordinary.push(offsets);
            }
        }
        if held.is_empty() {
            return false;
        }
        if ordinary.is_empty() {
            if held != editor.selections.disjoint_anchors() {
                editor.change_selections(Default::default(), window, cx, |s| s.select(held));
            }
        } else {
            editor.transact(window, cx, |editor, window, cx| {
                editor.change_selections(Default::default(), window, cx, |s| s.select(ordinary));
                delete(editor, window, cx);
                held.extend_from_slice(editor.selections.disjoint_anchors());
                editor.change_selections(Default::default(), window, cx, |s| s.select(held));
            });
        }
        true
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

fn inside(
    markers: &[InlineMarker],
    at: usize,
    forward: bool,
    word: bool,
    snapshot: &MultiBufferSnapshot,
) -> Option<usize> {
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
        return None;
    }
    markers.iter().find_map(|marker| {
        let span = marker.reveal_span();
        let boundary = if forward { span.start } else { span.end };
        if boundary.to_offset(snapshot).0 != edge {
            return None;
        }
        let body = inline_body(marker, snapshot)?;
        Some(if forward { body.start } else { body.end })
    })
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
