//! Keeps the page still while the cursor moves through it and while a formula
//! is being typed.

use std::{
    ops::{Range, RangeInclusive},
    sync::Arc,
};

use collections::HashMap;
use editor::{Editor, display_map::BlockId};
use gpui::{Empty, Hsla, Size, Svg, WeakEntity};
use math_render::NumbersPlace;
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use text::Point;
use ui::prelude::*;

use crate::{
    LivePreviewAddon,
    blocks::{AppliedBlock, rows_intersect, selection_offset_ranges, selection_row_ranges},
    embeds::EmbedState,
    equation_numbers::{self, Stand},
    formula_ink::FormulaInk,
    formulas::{MathEntry, fit_display_math},
    markers::{BlockMarker, BlockRenderKind, MarkerSet},
    note_files::{Lookup, RESCAN_INTERVAL},
    note_style::note_font,
    open_row,
    reading::{is_reading, page::Look},
    sheet::{Sheet, keeps_page_drawn},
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
    /// Index into `MarkerSet::blocks` of the formula with an open row, which stays drawn.
    open_block: Option<usize>,
}

impl RevealSignature {
    pub(crate) fn reveals_inline(&self, index: usize) -> bool {
        self.inline.binary_search(&index).is_ok()
    }

    pub(crate) fn open_block(&self) -> Option<usize> {
        self.open_block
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
        .is_none_or(|addon| !addon.reveal_requires_focus || (addon.focused && !addon.reading.on))
}

/// Whether the source at the selections shows right now.
pub(crate) fn selections_open_source(editor: &Editor) -> bool {
    let is_version = editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.version_of.is_some());
    reveals_source(editor) && !keeps_page_drawn(editor) && !is_reading(editor) && !is_version
}

pub(crate) fn reveal_signature(
    editor: &Editor,
    markers: &MarkerSet,
    applied_blocks: &[AppliedBlock],
    snapshot: &MultiBufferSnapshot,
) -> RevealSignature {
    let reveals_source = reveals_source(editor);
    let addon = editor.addon::<LivePreviewAddon>();
    let sheet = addon.and_then(|addon| addon.sheet.clone());
    let selected_by_command = addon
        .and_then(|addon| {
            addon
                .source_for_command
                .before_property_selection
                .as_deref()
        })
        .is_some_and(|before| before != editor.selections.disjoint_anchors());
    let (rows, offsets) = if selections_open_source(editor) {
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
                BlockRenderKind::Image { .. } | BlockRenderKind::Frontmatter => {
                    let start = block.range.start.to_offset(snapshot).0;
                    let end = block.range.end.to_offset(snapshot).0;
                    let inside = |at| start < at && at < end;
                    offsets.iter().any(|selection| {
                        if matches!(block.kind, BlockRenderKind::Image { .. }) {
                            return selection.is_empty() && inside(selection.start);
                        }
                        // A press beside a property needs the card until mouse-up opens the field.
                        if editor.has_pending_selection() && editor.aimed_press().is_some() {
                            return false;
                        }
                        if inside(selection.start) {
                            return true;
                        }
                        // A save can clear the reveal cache and Undo can replace the markers.
                        // Keep a drag on the source the reader actually sees at column zero.
                        let source_showing = || {
                            !applied_blocks.iter().any(|drawn| {
                                matches!(drawn.kind, BlockRenderKind::Frontmatter)
                                    && drawn.range.start.to_offset(snapshot).0 == start
                            })
                        };
                        if selection.is_empty() {
                            return editor.has_pending_selection()
                                && (selection.start == start || selection.start == end)
                                && source_showing();
                        }
                        // Vim can turn a search hit into a character selection directly.
                        let modal_selection = editor.use_modal_editing()
                            && !editor.input_enabled()
                            && !editor.selections.line_mode();
                        inside(selection.end)
                            && (editor.selection_is_from_search()
                                || (!editor.has_pending_selection()
                                    && (offsets.len() > 1 || modal_selection))
                                || MultiBufferOffset(selection.end).to_point(snapshot).row
                                    > block.range.start.to_point(snapshot).row
                                || source_showing()
                                || selected_by_command)
                    }) || addon
                        .and_then(|addon| addon.source_revealed.as_ref())
                        .is_some_and(|source| {
                            on_selected_row(source) && on_selected_row(&block.range)
                        })
                }
                _ => on_selected_row(&block.range),
            })
            .map(|(index, _)| index)
            .collect(),
        source_revealed: addon
            .and_then(|addon| addon.source_revealed.clone())
            .map(|range| {
                let selected = on_selected_row(&range);
                (range, selected)
            }),
        open_block: open_row::open_block(editor, markers, snapshot),
    }
}

/// Whether the selections, having moved, need a pass of `apply_decorations`.
pub(crate) fn selections_need_a_pass(editor: &Editor, cx: &mut Context<Editor>) -> bool {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return false;
    };
    // Whatever took the markers away has cleared the page too.
    let Some(markers) = &addon.markers else {
        return false;
    };
    let Some(last_reveal) = &addon.last_reveal else {
        return true;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    if reveal_signature(editor, markers, &addon.applied_blocks, &snapshot) != *last_reveal {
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
    pub(crate) ink: FormulaInk,
    pub(crate) width_em: f32,
    pub(crate) height_em: f32,
    /// Where they are in the picture, which goes on behind the formula.
    pub(crate) numbers: Option<NumbersPlace>,
}

impl FormulaDrawing {
    pub(crate) fn size(
        &self,
        font_size: Pixels,
        look: Look,
        available: Pixels,
        cx: &App,
    ) -> Size<Pixels> {
        let em = font_size * look.formula_scale(cx);
        fit_display_math(
            gpui::size(em * self.width_em, em * self.height_em),
            available,
        )
    }

    pub(crate) fn element(
        &self,
        font_size: Pixels,
        look: Look,
        available: Pixels,
        color: Hsla,
        cx: &App,
    ) -> Svg {
        let size = self.size(font_size, look, available, cx);
        self.ink.element(color, cx).h(size.height).w(size.width)
    }
}

/// The last formula drawn for a display formula, shared by its marker and the
/// block that draws it.
pub(crate) type LastDrawing = Arc<parking_lot::Mutex<Option<FormulaDrawing>>>;

/// Hands what the note's display formulas last drew to the markers about to
/// replace them, and holds the formula being edited while it does not read as
/// one. A blank row ends the paragraph a formula has to be in, and a row that
/// starts with `=` or `-` can make a heading or a list of it, so adding a row
/// takes most formulas through such a state.
pub(crate) fn keep_formulas(markers: &mut MarkerSet, editor: &Editor, cx: &App) {
    let Some(old_markers) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.markers.clone())
    else {
        return;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let offsets =
        |range: &Range<Anchor>| range.start.to_offset(&snapshot)..range.end.to_offset(&snapshot);
    let is_formula = |block: &BlockMarker| matches!(block.kind, BlockRenderKind::Math { .. });

    let mut formulas = markers
        .blocks
        .iter_mut()
        .filter(|block| is_formula(block))
        .map(|block| (offsets(&block.range), &mut block.last_drawing))
        .collect::<HashMap<_, _>>();
    let mut unread = Vec::new();
    for old in old_markers.blocks.iter().filter(|block| is_formula(block)) {
        let rows = old.range.start.to_point(&snapshot)..old.range.end.to_point(&snapshot);
        // The rows of a deleted formula may belong to another one now.
        if rows.is_empty() {
            continue;
        }
        let rows = rows.start.row..=rows.end.row;
        let Some((range, source)) = formula_in_rows(rows.clone(), &snapshot) else {
            continue;
        };
        if let Some(last_drawing) = formulas.get_mut(&offsets(&range)) {
            **last_drawing = old.last_drawing.clone();
        } else {
            unread.push((old, rows, range, source));
        }
    }
    if unread.is_empty() {
        return;
    }

    let selected_rows = if reveals_source(editor) {
        selection_row_ranges(editor, &snapshot)
    } else {
        Vec::new()
    };
    let mut holding = false;
    for (old, rows, range, source) in unread {
        let held = old.held || rows_intersect(&selected_rows, *rows.start(), *rows.end());
        // The closing delimiter of a held formula can pair with the opening
        // one of the next, which undoes the formulas further down as well.
        if !held && !holding {
            continue;
        }
        let kept = offsets(&range);
        let inside_another_block = markers.blocks.iter().any(|block| {
            let block = offsets(&block.range);
            block.start <= kept.start && kept.end <= block.end
        });
        if inside_another_block {
            continue;
        }
        holding |= held;
        // What the rows read as meanwhile would restyle or conceal them.
        let overlaps = |range: &Range<Anchor>| {
            let range = offsets(range);
            range.start < kept.end && kept.start < range.end
        };
        markers.blocks.retain(|block| !overlaps(&block.range));
        markers.inline.retain(|marker| !overlaps(&marker.range));
        let index = markers
            .blocks
            .partition_point(|block| offsets(&block.range).start < kept.start);
        markers.blocks.insert(
            index,
            BlockMarker {
                range,
                height_estimate: old.height_estimate,
                kind: BlockRenderKind::Math { source },
                indent_columns: old.indent_columns,
                last_drawing: old.last_drawing.clone(),
                held,
            },
        );
    }
}

/// The formula written in these rows, with nothing but blank space around its
/// delimiters: its rows, and the LaTeX between the delimiters.
fn formula_in_rows(
    rows: RangeInclusive<u32>,
    snapshot: &MultiBufferSnapshot,
) -> Option<(Range<Anchor>, String)> {
    let row_end = |row| Point::new(row, snapshot.line_len(MultiBufferRow(row)));
    let start = Point::new(*rows.start(), 0);
    let text: String = snapshot
        .text_for_range(start..row_end(*rows.end()))
        .collect();
    let formula = text.trim();
    let source = [("$$", "$$"), ("\\[", "\\]")]
        .into_iter()
        .find_map(|(open, close)| {
            formula
                .strip_prefix(open)?
                .strip_suffix(close)
                .filter(|source| !source.contains(close))
        })?;

    let blank_before = text.len() - text.trim_start().len();
    let start = snapshot.point_to_offset(start);
    let first_row = (start + blank_before).to_point(snapshot).row;
    let last_row = (start + blank_before + formula.len())
        .to_point(snapshot)
        .row;
    let range =
        snapshot.anchor_before(Point::new(first_row, 0))..snapshot.anchor_after(row_end(last_row));
    Some((range, source.to_string()))
}

/// Whether the formula fails only because there is more to come, and the caret is where that
/// would be typed.
pub(crate) fn is_being_typed(
    entry: &MathEntry,
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    cx: &App,
) -> bool {
    let (MathEntry::Failed { message }, Some(editor)) = (entry, editor.upgrade()) else {
        return false;
    };
    let editor = editor.read(cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let end = range.end.to_offset(&snapshot);
    let caret = editor
        .selections
        .newest_anchor()
        .head()
        .to_offset(&snapshot);
    let behind: String = snapshot.text_for_range(caret.min(end)..end).collect();
    let behind = behind.trim_end();
    let Some(behind) = behind
        .strip_suffix("$$")
        .or_else(|| behind.strip_suffix("\\]"))
    else {
        return false;
    };
    // A lone backslash is a command about to be typed, whatever stands behind it.
    let backslashes = snapshot.reversed_chars_at(caret).take_while(|&c| c == '\\');
    // Behind the caret may stand what the editor typed ahead, and the end of an environment with
    // all that follows it.
    let signs = behind
        .split_once("\\end{")
        .map_or(behind, |(signs, _)| signs);
    // What the parser says when the input ran out or an argument is missing.
    let ran_out = [
        "end of input",
        "got 'EOF'",
        r"got '\end'",
        "size: 'EOF'",
        "Expected group",
        "Expected delimiter",
    ];
    backslashes.count() % 2 == 1
        || signs
            .chars()
            .all(|c| c.is_whitespace() || "})]".contains(c))
            && (ran_out.iter().any(|said| message.contains(said))
                || message.contains("Extra }") && signs.contains('}'))
}

/// What stays under the source of a display formula that is not typeset yet,
/// does not parse or is held: the last drawing, faded, and what is wrong with
/// the source.
pub(crate) fn unfinished_formula(
    last_drawing: Option<&FormulaDrawing>,
    entry: Option<&MathEntry>,
    font_size: Pixels,
    column: Pixels,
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
    let room = equation_numbers::room_for_formula(
        last_drawing.width_em,
        last_drawing.numbers,
        column,
        available,
    );
    let size = last_drawing.size(font_size, Look::Writing, room, cx);
    let selector = || "mdlp-math-last".into();
    let color = colors.editor_foreground;
    let (drawing, numbers) =
        last_drawing.in_column(size, column, Stand::MIDDLE, color, selector, cx);
    v_flex()
        .items_center()
        .max_w_full()
        .child(
            div()
                .debug_selector(|| "mdlp-math-unfinished".into())
                .opacity(0.5)
                .child(match numbers {
                    Some(numbers) => numbers.around(drawing),
                    None => drawing,
                }),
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
