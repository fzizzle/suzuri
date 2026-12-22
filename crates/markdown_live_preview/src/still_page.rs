//! Keeps the page still while the cursor moves through it and while a formula
//! is being typed.

use std::{ops::Range, sync::Arc};

use editor::{Editor, display_map::BlockId};
use gpui::{Empty, Hsla, Size, Svg, svg};
use multi_buffer::{Anchor, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use ui::prelude::*;

use crate::{
    BlockRenderKind, EmbedState, LivePreviewAddon, MATH_FONT_SCALE, MarkerSet, MathEntry,
    fit_display_math,
    note_files::{Lookup, RESCAN_INTERVAL},
    note_font, rows_intersect, selection_offset_ranges, selection_row_ranges,
    sheet::Sheet,
};

/// Everything `apply_decorations` takes from the selections and the focus. A
/// pass with an equal signature over the same markers draws the same page, so
/// whatever else comes to decide what is drawn at the cursor belongs in here.
#[derive(Debug, PartialEq)]
pub(crate) struct RevealSignature {
    /// See [`reveals_source`]. Without it, paragraphs are also joined.
    reveals_source: bool,
    /// While a sheet covers the page below the cursor, no source shows.
    sheet: Option<Sheet>,
    /// Indices into `MarkerSet::inline` of the markers whose construct the
    /// selections touch, ascending.
    inline: Vec<usize>,
    /// Indices into `MarkerSet::blocks` of the blocks the selections open,
    /// ascending.
    blocks: Vec<usize>,
    /// The block opened by its `</>` button, and whether the selections are
    /// still in it. A pass closes it once they are not.
    source_revealed: Option<(Range<Anchor>, bool)>,
}

impl RevealSignature {
    pub(crate) fn reveals_inline(&self, index: usize) -> bool {
        self.inline.binary_search(&index).is_ok()
    }

    pub(crate) fn reveals_block(&self, index: usize) -> bool {
        self.blocks.binary_search(&index).is_ok()
    }
}

/// Whether the selections reveal source at all. See
/// [`crate::reveal_source_only_while_focused`].
pub(crate) fn reveals_source(editor: &Editor) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .is_none_or(|addon| !addon.reveal_requires_focus || addon.focused)
}

pub(crate) fn reveal_signature(
    editor: &Editor,
    markers: &MarkerSet,
    snapshot: &MultiBufferSnapshot,
) -> RevealSignature {
    let reveals_source = reveals_source(editor);
    let sheet = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.sheet.clone());
    let (rows, offsets) = if reveals_source && sheet.is_none() {
        (
            selection_row_ranges(editor, snapshot),
            selection_offset_ranges(editor, snapshot),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let touched = |range: &Range<Anchor>| {
        if offsets.is_empty() {
            return false;
        }
        let start = range.start.to_offset(snapshot).0;
        let end = range.end.to_offset(snapshot).0;
        offsets
            .iter()
            .any(|selection| selection.start <= end && start <= selection.end)
    };
    let on_selected_row = |range: &Range<Anchor>| {
        !rows.is_empty()
            && rows_intersect(
                &rows,
                range.start.to_point(snapshot).row,
                range.end.to_point(snapshot).row,
            )
    };

    RevealSignature {
        reveals_source,
        sheet,
        inline: markers
            .inline
            .iter()
            .enumerate()
            .filter(|(_, marker)| touched(marker.reveal_span()))
            .map(|(index, _)| index)
            .collect(),
        blocks: markers
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| match block.kind {
                BlockRenderKind::Heading { .. } => {
                    !editor.selection_is_from_search() && touched(&block.range)
                }
                _ => on_selected_row(&block.range),
            })
            .map(|(index, _)| index)
            .collect(),
        source_revealed: editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.source_revealed.clone())
            .map(|range| {
                let selected = on_selected_row(&range);
                (range, selected)
            }),
    }
}

/// Whether the selections, having moved, need a pass of `apply_decorations`.
pub(crate) fn selections_need_a_pass(editor: &Editor, cx: &mut Context<Editor>) -> bool {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return false;
    };
    let (Some(markers), Some(last_reveal)) = (&addon.markers, &addon.last_reveal) else {
        return true;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    if reveal_signature(editor, markers, &snapshot) != *last_reveal {
        return true;
    }
    if addon.applied_blocks.is_empty() {
        return false;
    }
    // Nothing reports a file added beside a note opened on its own, so a pass
    // looks for the missing ones again once in a while.
    let is_missing_a_file = addon.applied_blocks.iter().any(|block| {
        matches!(block.image_file, Some(Lookup::Missing))
            || matches!(block.embed.as_deref(), Some(EmbedState::Missing))
    });
    let now = cx.background_executor().now();
    if is_missing_a_file && now.duration_since(addon.last_pass_at) >= RESCAN_INTERVAL {
        return true;
    }
    // A vertical motion takes away the quotes it might land in, and unfolding
    // takes away every widget in its way. Only a pass puts them back.
    let display_snapshot = editor.display_snapshot(cx);
    addon.applied_blocks.iter().any(|block| {
        display_snapshot
            .block_for_id(BlockId::Custom(block.block_id))
            .is_none()
    })
}

/// A typeset formula, as [`MathEntry::Ready`] holds it.
pub(crate) struct FormulaDrawing {
    pub(crate) svg: Arc<[u8]>,
    pub(crate) width_em: f32,
    pub(crate) height_em: f32,
}

impl FormulaDrawing {
    pub(crate) fn size(&self, font_size: Pixels, available: Pixels) -> Size<Pixels> {
        let em = font_size * MATH_FONT_SCALE;
        fit_display_math(
            gpui::size(em * self.width_em, em * self.height_em),
            available,
        )
    }

    pub(crate) fn element(&self, font_size: Pixels, available: Pixels, color: Hsla) -> Svg {
        let size = self.size(font_size, available);
        svg()
            .data(&self.svg)
            .text_color(color)
            .h(size.height)
            .w(size.width)
    }
}

/// The last formula a display formula's block drew, handed from each block to
/// the one that replaces it as the source is edited.
pub(crate) type LastDrawing = Arc<parking_lot::Mutex<Option<FormulaDrawing>>>;

/// What stays under the source of a display formula that is not typeset yet or
/// does not parse: the last drawing, faded, and what is wrong with the source.
pub(crate) fn unfinished_formula(
    last_drawing: Option<&FormulaDrawing>,
    entry: Option<&MathEntry>,
    font_size: Pixels,
    available: Pixels,
    cx: &App,
) -> AnyElement {
    let Some(last_drawing) = last_drawing else {
        return Empty.into_any_element();
    };
    let colors = cx.theme().colors();
    let error = match entry {
        Some(MathEntry::Failed { message }) => message.lines().next().map(str::to_string),
        _ => None,
    };
    v_flex()
        .items_center()
        .max_w_full()
        .child(
            div()
                .debug_selector(|| "mdlp-math-unfinished".into())
                .opacity(0.5)
                .child(last_drawing.element(font_size, available, colors.editor_foreground)),
        )
        .when_some(error, |this, error| {
            this.child(
                div()
                    .debug_selector(|| "mdlp-math-error".into())
                    .max_w(available)
                    .truncate()
                    .font(note_font(cx))
                    .text_size(font_size * 0.85)
                    .text_color(colors.text_muted)
                    .child(error),
            )
        })
        .into_any_element()
}
