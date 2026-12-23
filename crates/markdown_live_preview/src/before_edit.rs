//! Puts source back on the page before a command edits the note.
//!
//! The editor works out what a command changes from the rows on screen. A
//! hidden line is on the row of the line beside it, and all the lines of a
//! widget are in one place, so an edit beside either would take it along.

use std::ops::Range;

use collections::HashSet;
use editor::{
    Editor,
    actions::{
        Cut, CutToEndOfLine, DeleteToEndOfLine, DeleteToNextSubwordEnd, DeleteToNextWordEnd,
        KillRingCut,
    },
};
use gpui::{Action, Context, Subscription, Window};
use multi_buffer::{MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToPoint as _};
use text::Point;
use util::ResultExt as _;

use crate::{
    LivePreviewAddon, apply_decorations, comments, selection_offset_ranges, selection_row_ranges,
    sheet, still_page,
};

/// See [`editor::Addon::before_edit`]. Typing gets here too, for every key.
pub(crate) fn prepare_edit(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    sheet::prepare_edit(editor, window, cx);
    show_hidden_text_nearby(editor, cx);

    // One end of the selection is where the widget starts.
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let selected = selection_offset_ranges(editor, &snapshot)
        .into_iter()
        .filter(|selection| !selection.is_empty())
        .map(|selection| MultiBufferOffset(selection.end).to_point(&snapshot))
        .collect::<Vec<_>>();
    if !selected.is_empty() {
        remove_widgets(editor, |start| selected.contains(&start), cx);
    }
}

/// These can take the line break after the cursor, which puts the end of what
/// they delete where the widget below starts. Typing must not get here: it
/// would build that widget again for every key.
pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> Vec<Subscription> {
    vec![
        remove_widgets_below_before::<Cut>(editor, cx),
        remove_widgets_below_before::<CutToEndOfLine>(editor, cx),
        remove_widgets_below_before::<KillRingCut>(editor, cx),
        remove_widgets_below_before::<DeleteToEndOfLine>(editor, cx),
        remove_widgets_below_before::<DeleteToNextWordEnd>(editor, cx),
        remove_widgets_below_before::<DeleteToNextSubwordEnd>(editor, cx),
    ]
}

fn remove_widgets_below_before<A: Action>(
    editor: &mut Editor,
    cx: &mut Context<Editor>,
) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<A>(move |_, _, cx| {
        weak_editor
            .update(cx, |editor, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let rows = selection_row_ranges(editor, &snapshot);
                remove_widgets(
                    editor,
                    |start| rows.iter().any(|rows| rows.end + 1 == start.row),
                    cx,
                );
            })
            .log_err();
        cx.propagate();
    })
}

/// The next pass over the page puts them back.
fn remove_widgets(
    editor: &mut Editor,
    is_in_reach: impl Fn(Point) -> bool,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let widgets = addon
        .applied_blocks
        .iter()
        .filter(|block| !block.below && is_in_reach(block.range.start.to_point(&snapshot)))
        .map(|block| block.block_id)
        .collect::<HashSet<_>>();
    if !widgets.is_empty() {
        editor.remove_blocks(widgets, None, cx);
        restore_page_after_edit(cx);
    }
}

fn show_hidden_text_nearby(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(markers) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.markers.clone())
        .filter(|markers| !markers.hidden.is_empty())
    else {
        return;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let hidden = markers.hidden_offsets(&snapshot);
    let reached = selection_row_ranges(editor, &snapshot)
        .into_iter()
        .map(|rows| rows_in_reach(rows, &hidden, &snapshot))
        .collect::<Vec<_>>();
    let shown = markers
        .hidden
        .iter()
        .filter(|range| {
            let rows = range.start.to_point(&snapshot).row..range.end.to_point(&snapshot).row;
            reached
                .iter()
                .any(|reached| reached.start <= rows.end && rows.start <= reached.end)
        })
        .cloned()
        .collect::<Vec<_>>();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if addon.shown_for_edit == shown {
        return;
    }
    addon.shown_for_edit = shown;
    if still_page::selections_need_a_pass(editor, cx) {
        apply_decorations(editor, cx);
    }
    restore_page_after_edit(cx);
}

/// The first and last row a command can reach from `rows`. No command goes
/// further than the line beside the cursor's, but what is hidden beyond that
/// one is on its row.
fn rows_in_reach(
    rows: Range<u32>,
    hidden: &[Range<usize>],
    snapshot: &MultiBufferSnapshot,
) -> Range<u32> {
    let shows_something = |row: &u32| {
        let start = Point::new(*row, 0);
        let end = Point::new(*row, snapshot.line_len(MultiBufferRow(*row)));
        let line = snapshot.text_for_range(start..end).collect::<String>();
        let start = snapshot.point_to_offset(start).0;
        !comments::without_ranges(&line, start, hidden)
            .trim()
            .is_empty()
    };
    let last_row = snapshot.max_point().row;
    let above = (0..rows.start).rev().filter(shows_something).nth(1);
    let below = (rows.end + 1..=last_row).filter(shows_something).nth(1);
    above.map_or(0, |row| row + 1)..below.map_or(last_row, |row| row - 1)
}

/// Hides again what a command left alone, before the next frame is drawn. A
/// command that turns out to have nothing to do causes no pass of its own.
fn restore_page_after_edit(cx: &mut Context<Editor>) {
    let editor = cx.weak_entity();
    cx.defer(move |cx| {
        editor
            .update(cx, |editor, cx| {
                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                    addon.shown_for_edit.clear();
                }
                if still_page::selections_need_a_pass(editor, cx) {
                    apply_decorations(editor, cx);
                }
            })
            // The editor was closed by the command.
            .ok();
    });
}
