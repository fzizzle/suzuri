//! Deletion beside something drawn in place of its Markdown.

use std::ops::Range;

use editor::Editor;
use gpui::{Action, App, Context, Subscription, WeakEntity};
use multi_buffer::{
    MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};

use crate::{BlockRenderKind, LivePreviewAddon, is_selected_in_table, selection_offset_ranges};

pub(crate) fn guard_deletion<A: Action>(
    editor: &mut Editor,
    forward: bool,
    cx: &mut Context<Editor>,
) -> Subscription {
    let weak = cx.weak_entity();
    editor.register_action::<A>(move |_, _, cx| {
        let in_table = weak.read_with(cx, is_selected_in_table).unwrap_or(false);
        if !in_table && !protects_block(&weak, forward, cx) {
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
