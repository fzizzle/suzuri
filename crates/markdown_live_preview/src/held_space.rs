//! Space held down in the source of a formula. One space and forty of them typeset the same, so all
//! that the repeats of the key do there is to push the source apart. It happens to somebody who
//! means to hold Space as while reading, where it shows how the row came about.

use editor::Editor;
use gpui::{App, Focusable as _};
use multi_buffer::ToOffset as _;

use crate::{
    LivePreviewAddon,
    blocks::selection_offset_ranges,
    markers::{BlockRenderKind, InlineKind},
    page_layer, still_page,
};

pub(crate) fn init(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        let types_space = event.keystroke.key_char.as_deref() == Some(" ");
        if !types_space || !window.is_key_repeat() {
            return;
        }
        let is_in_formula = page_layer::note_editors(cx).into_iter().any(|editor| {
            let editor = editor.read(cx);
            editor.focus_handle(cx).is_focused(window) && writes_in_formula(editor, cx)
        });
        if is_in_formula {
            cx.stop_propagation();
        }
    })
    .detach();
}

/// Whether what is typed goes into the source of a formula.
pub(crate) fn writes_in_formula(editor: &Editor, cx: &App) -> bool {
    if editor.read_only(cx) || !still_page::selections_open_source(editor) {
        return false;
    }
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return false;
    };
    if addon.open_row.is_open() {
        return true;
    }
    let Some(markers) = &addon.markers else {
        return false;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let formulas = markers
        .inline
        .iter()
        .filter(|marker| matches!(marker.kind, InlineKind::Math { .. }))
        .map(|marker| &marker.range)
        .chain(
            markers
                .blocks
                .iter()
                .filter(|block| matches!(block.kind, BlockRenderKind::Math { .. }))
                .map(|block| &block.range),
        )
        .map(|range| range.start.to_offset(&snapshot).0..range.end.to_offset(&snapshot).0)
        .collect::<Vec<_>>();
    selection_offset_ranges(editor, &snapshot)
        .iter()
        .any(|selected| {
            formulas
                .iter()
                .any(|formula| formula.start < selected.start && selected.end < formula.end)
        })
}
