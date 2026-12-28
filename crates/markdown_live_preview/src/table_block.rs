//! A table as it is drawn, and what is dragged in it.

use crate::{
    LivePreviewAddon,
    aim::{DrawnFormula, OnFormulaPress},
    callout_block::refocus_main_editor,
    callout_title, cell_text,
    cells::{
        TableStructuralChange, TableUnitSelection, add_and_edit, apply_table_structural_change,
        clear_cell_press, extend_cell_selection, middle_click_text, record_drag_source,
        set_drop_boundary, start_cell_edit, write_in_cell,
    },
    column::{self, TextRoom},
    field_source::{self, Asks, refusal},
    formulas::{
        InlineMathLayout, MathCache, MathEntry, MathKey, at_editor_font_size, math_source_fallback,
    },
    keys::{self, KeysAt},
    let_go::is_a_click,
    level_text,
    links::open_rendered_link,
    note_menu,
    note_style::block_markdown_style,
    number_check, page,
    pictures::{EmptyDragPreview, resolve_image_source},
    reading::{
        self,
        measures::{Measures, TABLE_HEADER_WEIGHT},
        page::Look,
    },
    table_scroll,
    tables::{CellAlignment, TableBoundary, TableStructure, TableUnit, fresh_table_at},
};
use collections::HashMap;
use editor::{Editor, display_map::RenderBlock};
use gpui::{
    App, AppContext as _, Edges, ElementId, Entity, Focusable as _, FontWeight, Hsla, MouseButton,
    RetainAllImageCache, SharedString, WeakEntity, Window, rems,
};
use markdown::{Markdown, MarkdownElement, MarkdownStyle};
use multi_buffer::{Anchor, ToOffset as _};
use pdf_viewer::lamp_pictures;
use std::{ops::Range, path::PathBuf, rc::Rc, sync::Arc};
use ui::prelude::*;
use util::ResultExt as _;

/// Payload for dragging a row handle to reorder rows within one table.
/// Table identity is an anchor resolved at drop time: the payload and the
/// drop target are captured on different frames, so raw offsets diverge as
/// soon as anything edits the buffer.
struct TableRowDrag {
    table_start: Anchor,
    row: usize,
}

/// Payload for dragging a column handle to reorder columns within one table.
struct TableColumnDrag {
    table_start: Anchor,
    column: usize,
}

/// A table column's measured size in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct TableColumnMetrics {
    /// The width the column takes when the table fits the editor: its longest
    /// cell, capped so one long cell cannot claim the whole row.
    pub(super) natural: f32,
    /// The narrowest the column can get without breaking a word: its longest
    /// run of characters with no line-break opportunity.
    pub(super) word: f32,
    /// The same, with short units and pairs of words held together. It is only
    /// kept where all columns have room for it.
    pub(super) minimum: f32,
    /// The uncapped length of its longest cell, which decides how much of the
    /// spare width the column gets when the table has to shrink.
    pub(super) length: f32,
}

const MAX_TABLE_COLUMN_CHARACTERS: f32 = 60.;

impl TableColumnMetrics {
    /// Makes room for the measured text of one more cell of the column.
    pub(super) fn take_in_widths(&mut self, widths: callout_title::TextWidths) {
        self.natural = self.natural.max(f32::from(widths.line));
        self.length = self.length.max(f32::from(widths.line));
        self.minimum = self.minimum.max(f32::from(widths.held));
        self.word = self.word.max(f32::from(widths.word));
    }
}

/// The stretches of `text` that cannot wrap, without the space around them.
///
/// Uses the segmenter GPUI's line wrapper breaks lines with, so a column this
/// wide is the narrowest that wraps without splitting a word. Whitespace alone
/// would not do: text without spaces, such as Chinese, breaks between
/// characters, and would otherwise count as one word that pins its column.
pub(super) fn words(text: &str) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut start = 0;
    for end in icu_segmenter::LineSegmenter::new_for_non_complex_scripts(Default::default())
        .segment_str(text)
    {
        if let Some(word) = text.get(start..end)
            && !word.trim().is_empty()
        {
            let first = start + word.len() - word.trim_start().len();
            words.push(first..first + word.trim().len());
        }
        start = end;
    }
    words
}

/// How far a table stands from the left of the text. It stands in the middle, but stays where it is
/// while a cell of it is open: it gets wider with what is typed, and would move at each letter.
fn left_of_table(
    editor: &WeakEntity<Editor>,
    table: &Range<Anchor>,
    is_open: bool,
    in_the_middle: Pixels,
    cx: &App,
) -> Pixels {
    let kept = editor.upgrade().and_then(|editor| {
        let addon = editor.read(cx).addon::<LivePreviewAddon>()?;
        Some(addon.open_table_left.clone())
    });
    let Some(kept) = kept else {
        return in_the_middle;
    };
    let before = kept
        .get()
        .filter(|(start, _)| *start == table.start)
        .map(|(_, left)| left);
    if is_open {
        let left = before.unwrap_or(in_the_middle);
        kept.set(Some((table.start, left)));
        left
    } else {
        if before.is_some() {
            kept.set(None);
        }
        in_the_middle
    }
}

/// The stretches of `text` that should not wrap while there is room.
///
/// Short units with a slash or a space — such as `(kg/m³)`, `(W/m K)` or
/// `W/m² K` — stay whole so a table column does not strand `m³)` or `K` on a
/// line of its own while there is room.
pub(super) fn unbreakable_runs(text: &str) -> Vec<Range<usize>> {
    const MAX_SLASH_RUN_CHARS: usize = 16;
    const MAX_UNIT_RUN_CHARS: usize = 12;
    const MAX_UNIT_FACTOR_CHARS: usize = 4;

    // Keep short slash-joined tokens such as `kg/m³` and `W/m²` together.
    let mut joined: Vec<Range<usize>> = Vec::new();
    for run in words(text) {
        if let Some(previous) = joined.last_mut()
            && text.get(previous.end..run.start) == Some("")
            && let Some(left) = text.get(previous.clone())
            && left.ends_with('/')
            && !left.contains("://")
            && text
                .get(previous.start..run.end)
                .is_some_and(|whole| whole.chars().count() <= MAX_SLASH_RUN_CHARS)
        {
            previous.end = run.end;
        } else {
            joined.push(run);
        }
    }

    // Keep short compound units across a single space, such as `(W/m K)` or `W/m² K`.
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(joined.len());
    for run in joined {
        if let Some(previous) = merged.last_mut()
            && text.get(previous.end..run.start) == Some(" ")
            && let (Some(left), Some(right), Some(whole)) = (
                text.get(previous.clone()),
                text.get(run.clone()),
                text.get(previous.start..run.end),
            )
            && whole.chars().count() <= MAX_UNIT_RUN_CHARS
        {
            let opens_paren = left.matches('(').count() > left.matches(')').count();
            let slash_unit_with_factor = left.contains('/')
                && !left.contains("://")
                && right.chars().count() <= MAX_UNIT_FACTOR_CHARS;
            if opens_paren || slash_unit_with_factor {
                previous.end = run.end;
                continue;
            }
        }
        merged.push(run);
    }
    merged
}

/// Column widths for a table that has `available` width to lay out in.
///
/// A table that fits keeps every column at its natural width. One that does
/// not is shrunk the way a browser shrinks it: each column keeps its longest
/// word, and its units whole if all columns can, and the width left over goes to the columns in proportion to how
/// much text they hold, so all of them wrap instead of only the ones over the
/// natural cap. Only when the longest words alone do not fit does the table
/// stay wider than `available`, for its container to scroll.
pub(super) fn fit_table_column_widths(
    metrics: &[TableColumnMetrics],
    available: gpui::Pixels,
    column_width: impl Fn(f32) -> gpui::Pixels,
) -> Vec<gpui::Pixels> {
    let natural: Vec<gpui::Pixels> = metrics
        .iter()
        .map(|column| column_width(column.natural))
        .collect();
    let natural_total = natural
        .iter()
        .fold(gpui::px(0.), |total, width| total + *width);
    if natural_total <= available {
        return natural;
    }
    let least_widths = |least: fn(&TableColumnMetrics) -> f32| {
        let widths: Vec<gpui::Pixels> = metrics
            .iter()
            .map(|column| column_width(least(column)))
            .collect();
        let total = widths
            .iter()
            .fold(gpui::px(0.), |total, width| total + *width);
        (widths, total)
    };
    let (mut widths, mut minimum_total) = least_widths(|column| column.minimum);
    if minimum_total > available {
        (widths, minimum_total) = least_widths(|column| column.word);
    }
    if minimum_total >= available {
        return widths;
    }

    let mut spare = available - minimum_total;
    let mut growing: Vec<usize> = (0..metrics.len())
        .filter(|&index| natural[index] > widths[index])
        .collect();
    // A column never grows past its natural width, so one whose share would
    // take it there is settled at that width and the rest is shared again.
    while !growing.is_empty() {
        let share = |index: usize| (metrics[index].length - metrics[index].minimum).max(1.);
        let total_share: f32 = growing.iter().map(|&index| share(index)).sum();
        let settled: Vec<usize> = growing
            .iter()
            .copied()
            .filter(|&index| widths[index] + spare * (share(index) / total_share) >= natural[index])
            .collect();
        if settled.is_empty() {
            for &index in &growing {
                // Rounded down so the columns never add up to a fraction more
                // than `available`, which would leave the table scrollable.
                widths[index] = (widths[index] + spare * (share(index) / total_share)).floor();
            }
            // What the rounding left, so that the table ends where the text does.
            let total = widths
                .iter()
                .fold(gpui::px(0.), |total, width| total + *width);
            if let Some(width) = growing.last().and_then(|&index| widths.get_mut(index)) {
                *width += (available - total).floor().max(gpui::px(0.));
            }
            break;
        }
        for &index in &settled {
            spare -= natural[index] - widths[index];
            widths[index] = natural[index];
        }
        growing.retain(|index| !settled.contains(index));
    }
    widths
}

/// The style of a cell's text with the alignment of its column. A Markdown
/// element takes its alignment from the style, not from the box around it, so
/// only this puts the lines of a text that wraps where the column asks.
pub(super) fn aligned(style: &MarkdownStyle, alignment: CellAlignment) -> MarkdownStyle {
    let mut style = style.clone();
    style.base_text_style.text_align = alignment.side();
    style
}

/// A table's block as it was on the page, when a new one takes its place.
pub(super) struct RemovedTable {
    pub(super) rows: usize,
    /// Its height in rows, as the page measured it.
    pub(super) measured: u32,
    /// The height it was first drawn at, before it was measured.
    pub(super) estimate: u32,
}

/// The Markdown of the texts in one table's cells: the data row (`None` for the
/// header), the column, and the index of the piece in the cell.
pub(super) type TableCells = HashMap<(Option<usize>, usize, usize), Entity<Markdown>>;

/// What a table cell draws: its Markdown runs and the formulas between them.
pub(super) enum CellPiece {
    Text {
        markdown: Entity<Markdown>,
        space_before: bool,
        space_after: bool,
        /// Such as the bracket before a formula.
        is_only_signs: bool,
    },
    Math {
        key: MathKey,
        /// Where the link leads that it is in the text of.
        link: Option<SharedString>,
        /// Whether it is within `==…==`.
        marked: bool,
    },
    /// What follows begins a new line.
    Break,
}

impl CellPiece {
    /// Whether no line may begin with this piece, as it is a formula and the bracket before it is
    /// `before`, or the other way round.
    fn holds_to(&self, before: &CellPiece) -> bool {
        match (before, self) {
            (
                Self::Text {
                    space_after,
                    is_only_signs,
                    ..
                },
                Self::Math { .. },
            ) => *is_only_signs && !space_after,
            (
                Self::Math { .. },
                Self::Text {
                    space_before,
                    is_only_signs,
                    ..
                },
            ) => *is_only_signs && !space_before,
            _ => false,
        }
    }

    /// Whether there is a space between the piece at `index` and the next one. It goes with this
    /// piece, so that a line which the next one begins does not stand in.
    fn is_space_after(pieces: &[Self], index: usize) -> bool {
        let Some(next) = pieces.get(index + 1) else {
            return false;
        };
        matches!(
            pieces.get(index),
            Some(Self::Text {
                space_after: true,
                ..
            })
        ) || matches!(
            next,
            Self::Text {
                space_before: true,
                ..
            }
        )
    }
}

pub(super) fn render_cell_pieces(
    cell_id: SharedString,
    look: Look,
    space: gpui::AbsoluteLength,
    pieces: &[CellPiece],
    on_formula_press: OnFormulaPress,
    math_color: Hsla,
    alignment: CellAlignment,
    editor: &WeakEntity<Editor>,
    markdown_element: &dyn Fn(&Entity<Markdown>) -> AnyElement,
) -> AnyElement {
    // `min_w_0` is load-bearing: as a flex item the markdown container would
    // otherwise take its min-content width, which for text measured without a
    // definite width is the whole unwrapped line. The cell itself still
    // shrinks to its column share, so long content spills over the border
    // instead of wrapping.
    if let [CellPiece::Text { markdown, .. }] = pieces {
        return div()
            .min_w_0()
            .child(markdown_element(markdown))
            .into_any_element();
    }
    let has_breaks = pieces.iter().any(|piece| matches!(piece, CellPiece::Break));
    let mut items: Vec<Vec<AnyElement>> = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        let begins_line = index
            .checked_sub(1)
            .and_then(|before| pieces.get(before))
            .is_none_or(|before| matches!(before, CellPiece::Break));
        let has_space = CellPiece::is_space_after(pieces, index);
        let element = match piece {
            // As wide as the cell, it takes a row of the pieces to itself, and what follows
            // goes below. One at the start or after another one is an empty line.
            CellPiece::Break => div()
                .w_full()
                .when(begins_line, |this| this.child(" "))
                .into_any_element(),
            CellPiece::Text { markdown, .. } => div()
                .debug_selector({
                    let cell_id = cell_id.clone();
                    move || format!("{cell_id}-piece-{index}")
                })
                .min_w_0()
                .when(has_space, |this| this.mr(space))
                .child(markdown_element(markdown))
                .into_any_element(),
            CellPiece::Math { key, link, marked } => {
                let key = key.clone();
                let piece_id = SharedString::from(format!("{cell_id}-piece-{index}"));
                let on_formula_press = on_formula_press.clone();
                let index_among_same = pieces
                        .iter()
                        .take(index)
                        .filter(|piece| matches!(piece, CellPiece::Math { key: other, .. } if *other == key))
                        .count();
                let around_id = piece_id.clone();
                let formula = at_editor_font_size(move |font_size, cx| {
                    match cx
                        .try_global::<MathCache>()
                        .and_then(|cache| cache.entries.get(&key))
                    {
                        Some(MathEntry::Ready {
                            ink,
                            baseline_fraction,
                            width_em,
                            height_em,
                            number_mismatch,
                            unknown,
                            ..
                        }) => {
                            let line_id = ElementId::Name(piece_id.clone());
                            // The row centers its pieces, as the editor
                            // centers inline elements in a line, so the
                            // placeholder's padding puts the formula's
                            // baseline on the text's here too.
                            let layout = InlineMathLayout::new(
                                *baseline_fraction,
                                *width_em,
                                *height_em,
                                font_size,
                                look,
                                cx,
                            );
                            let formula = DrawnFormula::new(key.clone(), *width_em, *height_em);
                            let selector = formula.selector();
                            div()
                                .debug_selector(move || piece_id.to_string())
                                .relative()
                                .flex_none()
                                .h(layout.element_height())
                                .w(layout.width)
                                .pt(layout.pad_top)
                                .pb(layout.pad_bottom)
                                .on_children_prepainted(formula.follow())
                                .on_any_mouse_down(move |event, window, cx| {
                                    on_formula_press(&formula, index_among_same, event, window, cx)
                                })
                                .child(
                                    ink.element(math_color, cx)
                                        .debug_selector(selector)
                                        .h(layout.height)
                                        .w(layout.width),
                                )
                                .children(number_check::unknown_word(
                                    line_id.clone(),
                                    unknown.as_ref().filter(|_| !look.is_reading()),
                                    layout.pad_top + layout.height,
                                ))
                                .children(number_check::mismatch_line(
                                    line_id,
                                    number_mismatch.as_ref(),
                                    layout.pad_top + layout.height,
                                    cx,
                                ))
                                .into_any_element()
                        }
                        entry => math_source_fallback(
                            ElementId::Name(piece_id),
                            format!("${}$", key.source).into(),
                            entry,
                            font_size,
                            look,
                            cx,
                        ),
                    }
                })
                .into_any_element();
                let formula =
                    cell_text::formula_in_text(formula, around_id, link.clone(), *marked, editor);
                div()
                    .flex_none()
                    .when(has_space, |this| this.mr(space))
                    .child(formula)
                    .into_any_element()
            }
        };
        // A formula is less tall than a line of text. Where a cell has more lines than one,
        // what begins a line goes with a sign that takes no width, as one item, so that
        // the line is as tall as one of text.
        let element = if !has_breaks || !begins_line || matches!(piece, CellPiece::Break) {
            element
        } else {
            h_flex()
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child("\u{200b}"),
                )
                .child(element)
                .into_any_element()
        };
        let before = index.checked_sub(1).and_then(|before| pieces.get(before));
        match items.last_mut() {
            Some(item) if before.is_some_and(|before| piece.holds_to(before)) => item.push(element),
            _ => items.push(vec![element]),
        }
    }
    h_flex()
        .min_w_0()
        .flex_wrap()
        // The rows of pieces that wrap stand where the cell's text does.
        .map(|this| match alignment {
            CellAlignment::Center => this.justify_center(),
            CellAlignment::Right => this.justify_end(),
            _ => this,
        })
        .children(items.into_iter().map(|mut item| match item.len() {
            1 => item.remove(0),
            _ => h_flex().flex_none().children(item).into_any_element(),
        }))
        .into_any_element()
}

/// The handles of the columns stand in one above the table, and the button that adds a row in one
/// below it, so that there is as much room above as below.
const TABLE_STRIP_HEIGHT: gpui::Pixels = gpui::px(16.);

/// Of the buttons to the right of it.
const TABLE_BUTTONS_WIDTH: gpui::Pixels = gpui::px(22.);

/// Cached shaped pixel widths of a table's columns while writing, so a
/// proportional font does not wrap a short unit because `'0'` is narrower than
/// `W` or `m`.
#[derive(Default)]
struct WritingTableColumns(
    parking_lot::Mutex<Option<((SharedString, gpui::Pixels, usize), Vec<TableColumnMetrics>)>>,
);

impl WritingTableColumns {
    fn get<'a>(
        &self,
        rows: impl Iterator<Item = &'a Vec<Vec<CellPiece>>> + Clone,
        window: &Window,
        cx: &App,
    ) -> Vec<TableColumnMetrics> {
        let setting = (
            Look::Writing.font(cx).family,
            Look::Writing.text_size(cx),
            rows.clone()
                .flatten()
                .flatten()
                .filter(|piece| match piece {
                    CellPiece::Math { key, .. } => cx
                        .try_global::<MathCache>()
                        .and_then(|cache| cache.entries.get(key))
                        .is_some_and(|entry| matches!(entry, MathEntry::Ready { .. })),
                    _ => false,
                })
                .count(),
        );
        let mut known = self.0.lock();
        if let Some((known_setting, columns)) = &*known
            && *known_setting == setting
        {
            return columns.clone();
        }
        let space = window.rem_size() * 0.3;
        let mut columns: Vec<TableColumnMetrics> = Vec::new();
        for (row_index, row) in rows.enumerate() {
            for (index, pieces) in row.iter().enumerate() {
                let widths = cell_widths(pieces, Look::Writing, row_index == 0, space, window, cx);
                if columns.len() == index {
                    columns.push(TableColumnMetrics::default());
                }
                if let Some(column) = columns.get_mut(index) {
                    column.take_in_widths(widths);
                }
            }
        }
        *known = Some((setting, columns.clone()));
        columns
    }
}

/// The widths of a cell's text, in which `space` stands between two pieces.
pub(super) fn cell_widths(
    pieces: &[CellPiece],
    look: Look,
    is_header: bool,
    space: Pixels,
    window: &Window,
    cx: &App,
) -> callout_title::TextWidths {
    let mut line = px(0.);
    let mut widest = callout_title::TextWidths::default();
    // What a line cannot break in, such as a formula and its bracket.
    let mut run = callout_title::TextWidths::default();
    for (index, piece) in pieces.iter().enumerate() {
        let source = match piece {
            // Each line counts by itself.
            CellPiece::Break => {
                line = px(0.);
                continue;
            }
            CellPiece::Text { markdown, .. } => markdown.read(cx).source().clone(),
            CellPiece::Math { key, .. } => format!("${}$", key.source).into(),
        };
        let widths = callout_title::text_widths(look, &source, is_header, window, cx);
        // The space behind it stays where the next piece has a line to itself.
        let space_after = match CellPiece::is_space_after(pieces, index) {
            true => space,
            false => px(0.),
        };
        line += widths.line + space_after;
        let before = index.checked_sub(1).and_then(|before| pieces.get(before));
        if !before.is_some_and(|before| piece.holds_to(before)) {
            run = callout_title::TextWidths::default();
        }
        run.held += widths.held + space_after;
        run.word += widths.word + space_after;
        widest.line = widest.line.max(line);
        widest.held = widest.held.max(run.held);
        widest.word = widest.word.max(run.word);
    }
    // Give a short group such as a sign and its unit, or a list of
    // signs, one line while all columns have room for it.
    if widest.line <= look.text_size(cx) * 8.
        && pieces
            .iter()
            .any(|piece| matches!(piece, CellPiece::Math { .. }))
    {
        widest.held = widest.line;
    }
    widest
}

pub(super) fn render_table_block(
    structure: TableStructure,
    header_markdown: Vec<Vec<CellPiece>>,
    rows_markdown: Vec<Vec<Vec<CellPiece>>>,
    editor: WeakEntity<Editor>,
    table_range: Range<Anchor>,
    indent_columns: u32,
    base_directory: Option<PathBuf>,
    image_cache: Entity<RetainAllImageCache>,
    drawing_cache: Entity<suzuri_ink::DrawingCache>,
) -> RenderBlock {
    let known_columns = reading::table::KnownColumns::default();
    let writing_columns = WritingTableColumns::default();
    let across = table_scroll::Across::default();
    Arc::new(move |block_cx| {
        let look = Look::of_weak(&editor, block_cx.app);
        let measures = look.is_reading().then(|| Measures::new(block_cx.app));
        let style = {
            let mut style = block_markdown_style(look, block_cx.window, block_cx.app);
            style.height_is_multiple_of_line_height = true;
            if let Some(measures) = &measures {
                let line_height = gpui::relative(measures.tight_line_height());
                style.base_text_style.line_height = line_height;
                style.container_style.text.line_height = Some(line_height);
                style.paragraph_line_height = line_height;
            }
            style
        };
        let header_style = measures.is_some().then(|| {
            let mut style = style.clone();
            style.base_text_style.font_weight = TABLE_HEADER_WEIGHT;
            style.container_style.text.font_weight = Some(TABLE_HEADER_WEIGHT);
            style
        });
        // A table wider than the text scrolls inside the block: replace
        // blocks never extend the editor's own scroll range, so content past
        // the viewport would be unreachable.
        let room = TextRoom::of(&editor, indent_columns, block_cx);
        let editable = !look.is_reading()
            && editor.upgrade().is_some_and(|editor| {
                refusal(editor.read(block_cx.app), Asks::Control, block_cx.app).is_none()
            });
        let colors = block_cx.app.theme().colors().clone();
        let style_of_rows = style;
        let text_pressed = Rc::new(std::cell::Cell::new(false));
        let pressed_sign = Rc::new(std::cell::Cell::new(None));
        // What a right click is on, for the menu of its cell.
        let right_clicked = Rc::new(std::cell::Cell::new(None));
        let on_formula_press: OnFormulaPress = Rc::new({
            let pressed_sign = pressed_sign.clone();
            let right_clicked = right_clicked.clone();
            move |formula, index, event, _, _| match event.button {
                MouseButton::Left => pressed_sign.set(formula.pressed(index, event)),
                MouseButton::Right => {
                    right_clicked.set(Some(note_menu::Thing::drawn_formula(formula.source())))
                }
                _ => {}
            }
        });
        let is_read = look.is_reading();
        let cell_markdown_element = |markdown: &Entity<Markdown>, style: &MarkdownStyle| {
            let editor = editor.clone();
            let text_pressed = text_pressed.clone();
            let right_clicked = right_clicked.clone();
            let pressed_markdown = markdown.clone();
            let base_directory = base_directory.clone();
            let image_cache = image_cache.clone();
            let drawing_cache = drawing_cache.clone();
            let element = MarkdownElement::new(markdown.clone(), style.clone())
                .image_resolver(move |destination, _cx| {
                    resolve_image_source(
                        destination,
                        base_directory.as_deref(),
                        &image_cache,
                        &drawing_cache,
                    )
                })
                .paint_images_as(Rc::new(lamp_pictures::paint_figure))
                .filter_link_click(|down, up| {
                    down.button == MouseButton::Left && is_a_click(down.button, down.position, up)
                })
                .on_url_click(move |url, window, cx| {
                    open_rendered_link(&editor, &url, None, window, cx)
                })
                // Reported only for a press off any link. Blocking it keeps
                // the markdown from taking focus for a selection; the cell's
                // own press handler opens the cell editor instead.
                .on_source_click(move |_, _, _, _| {
                    text_pressed.set(!is_read);
                    !is_read
                });
            div()
                .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                    let link = pressed_markdown.read(cx).context_menu_link();
                    right_clicked.set(link.map(|url| note_menu::Thing::drawn_link(url)));
                })
                .child(element)
                .into_any_element()
        };

        let (active_range, active_editor) = editor
            .upgrade()
            .and_then(|entity| {
                let editor_ref = entity.read(block_cx.app);
                let snapshot = editor_ref
                    .buffer()
                    .read(block_cx.app)
                    .snapshot(block_cx.app);
                editor_ref
                    .addon::<LivePreviewAddon>()
                    .and_then(LivePreviewAddon::open_cell)
                    .map(|cell| {
                        (
                            Some(
                                cell.cell_range.start.to_offset(&snapshot).0
                                    ..cell.cell_range.end.to_offset(&snapshot).0,
                            ),
                            Some(cell.editor.clone()),
                        )
                    })
            })
            .unwrap_or((None, None));
        let resolved = editor.upgrade().map(|entity| {
            entity
                .read(block_cx.app)
                .buffer()
                .read(block_cx.app)
                .snapshot(block_cx.app)
        });
        let selected_cells =
            editor
                .upgrade()
                .zip(resolved.as_ref())
                .and_then(|(entity, snapshot)| {
                    let selection = keys::selected_cells(entity.read(block_cx.app))?;
                    (selection.table_range.start.to_offset(snapshot)
                        == table_range.start.to_offset(snapshot))
                    .then(|| (selection.grid_rows(), selection.columns()))
                });
        let (selected_unit, drag_source_unit, drop_boundary) = editor
            .upgrade()
            .zip(resolved.as_ref())
            .and_then(|(entity, snapshot)| {
                let addon = entity.read(block_cx.app).addon::<LivePreviewAddon>()?;
                let table_start = table_range.start.to_offset(snapshot);
                let unit_in_this_table = |selection: Option<&TableUnitSelection>| {
                    selection
                        .filter(|selection| {
                            selection.table_range.start.to_offset(snapshot) == table_start
                        })
                        .map(|selection| selection.unit)
                };
                let dragging = block_cx.app.has_active_drag();
                let boundary = addon
                    .drop_boundary
                    .as_ref()
                    .filter(|(range, _)| range.start.to_offset(snapshot) == table_start)
                    .map(|(_, boundary)| *boundary)
                    .filter(|_| dragging);
                Some((
                    unit_in_this_table(keys::selected_unit(entity.read(block_cx.app))),
                    unit_in_this_table(addon.drag_source.as_ref()).filter(|_| dragging),
                    boundary,
                ))
            })
            .unwrap_or((None, None, None));

        // Fixed per-column widths keep every row's cells aligned without
        // flex growth: growing distributed leftover space equally, which
        // ballooned short columns whenever the block was wider than the
        // table's content.
        // A cap on a long paragraph, in the font of the page.
        let character_width = {
            let font = look.font(block_cx.app);
            let font_size = look.text_size(block_cx.app);
            let text_system = block_cx.window.text_system();
            let font_id = text_system.resolve_font(&font);
            text_system
                .ch_advance(font_id, font_size)
                .log_err()
                .unwrap_or(block_cx.em_width)
        };
        // `px_2` on both sides, plus the cell border and rounding slack.
        let cell_padding = block_cx.window.rem_size() + gpui::px(6.);
        let column_width =
            move |characters: f32| (character_width * characters + cell_padding).max(gpui::px(48.));
        // The handles hang into the margin, where there is one.
        let handle_width = if editable {
            gpui::px(14.).min(room.left - block_cx.margins.gutter.width)
        } else {
            gpui::px(0.)
        };
        // What is being written in a cell is not in the note yet, so its
        // column is made as wide as that text asks, not the saved one.
        let mut active_column: Option<(usize, bool, String)> = None;
        if let (Some(snapshot), Some(active), Some(active_editor)) =
            (&resolved, &active_range, &active_editor)
        {
            let found = std::iter::once(&structure.header)
                .chain(&structure.rows)
                .enumerate()
                .find_map(|(row_index, cells)| {
                    cells
                        .iter()
                        .position(|cell| {
                            let start = cell.start.to_offset(snapshot).0;
                            let end = cell.end.to_offset(snapshot).0;
                            *active == (start..end)
                        })
                        .map(|column| (column, row_index == 0))
                });
            if let Some((column_index, is_header)) = found {
                let text = active_editor.read(block_cx.app).text(block_cx.app);
                active_column = Some((column_index, is_header, text));
            }
        }
        let editing = active_column
            .as_ref()
            .zip(active_editor.as_ref())
            .map(|((column, _, _), cell)| (*column, cell.entity_id()));
        let mut column_widths = match &measures {
            None => {
                // Only the drawn pieces need room. Counting the source too
                // would make even a short fraction as wide as its LaTeX.
                let mut columns = writing_columns.get(
                    std::iter::once(&header_markdown).chain(&rows_markdown),
                    block_cx.window,
                    block_cx.app,
                );
                if let Some((index, is_header, text)) = active_column
                    && let Some(column) = columns.get_mut(index)
                {
                    // This cell alone shows the Markdown itself. Leave room
                    // for the source where it fits, or let the editor wrap it.
                    let mut font = look.font(block_cx.app);
                    if is_header {
                        font.weight = FontWeight::BOLD;
                    }
                    let size = look.text_size(block_cx.app);
                    for line in text.lines() {
                        let run = gpui::TextRun {
                            len: line.len(),
                            font: font.clone(),
                            ..Default::default()
                        };
                        let line = block_cx.window.text_system().shape_line(
                            line.to_owned().into(),
                            size,
                            &[run],
                            None,
                        );
                        column.take_in_widths(callout_title::TextWidths {
                            line: line.width().ceil(),
                            ..Default::default()
                        });
                    }
                }
                let max_width = f32::from(character_width * MAX_TABLE_COLUMN_CHARACTERS);
                for column in &mut columns {
                    // A long line of words can wrap. A single formula cannot.
                    column.natural = column.natural.min(max_width).max(column.word);
                    column.minimum = column.minimum.min(column.natural);
                }
                fit_table_column_widths(&columns, room.width, |content| {
                    (gpui::px(content) + cell_padding).max(gpui::px(48.))
                })
            }
            Some(measures) => {
                let columns = known_columns.get(
                    std::iter::once(&header_markdown).chain(&rows_markdown),
                    block_cx.window,
                    block_cx.app,
                );
                let (padding, _) = measures.cell_padding();
                // The first column has a line on both of its sides.
                let edge = gpui::px(1.);
                fit_table_column_widths(&columns, room.width - edge, |content| {
                    (gpui::px(content) + padding * 2. + edge).max(measures.least_table_column())
                })
            }
        };
        // Layout snaps each cell separately. Add those same widths when
        // finding the far edge and the cell the cursor has reached.
        for width in &mut column_widths {
            *width = block_cx.window.pixel_snap(*width);
        }
        let fallback_column_width = column_width(8.);
        let mut table_width = column_widths
            .iter()
            .fold(gpui::px(0.), |total, width| total + *width)
            + gpui::px(if look.is_reading() { 1. } else { 0. });
        // If only the last padding and border would be hidden, bring the
        // frame in without taking any space from the text.
        let padding = measures.as_ref().map_or_else(
            || block_cx.window.rem_size() / 2.,
            |measures| measures.cell_padding().0,
        );
        let excess = (table_width - room.width).ceil();
        let mut last_padding = padding;
        if excess > px(0.)
            && excess <= padding + px(1.)
            && let Some(last) = column_widths.last_mut()
        {
            *last -= excess;
            table_width -= excess;
            last_padding -= excess / 2.;
        }
        // The grid needs its explicit content width: fixed-width cells only
        // overflow their rows visually, so without it the scroll container
        // measures no overflow and refuses to scroll.
        let grid_width = handle_width + table_width;
        let free = (room.width - table_width).max(gpui::px(0.));
        let is_open =
            resolved
                .as_ref()
                .zip(active_range.as_ref())
                .is_some_and(|(snapshot, active)| {
                    (table_range.start.to_offset(snapshot).0
                        ..=table_range.end.to_offset(snapshot).0)
                        .contains(&active.start)
                });
        let in_the_middle = (free / 2.).floor();
        let table_left = room.left
            + left_of_table(&editor, &table_range, is_open, in_the_middle, block_cx.app).min(free);

        let space: gpui::AbsoluteLength = match look {
            Look::Writing => rems(0.3).into(),
            Look::Reading => {
                let text_size = look.text_size(block_cx.app);
                reading::page::space_width(text_size, block_cx.app).into()
            }
        };

        let render_cell = |cell_range: &Range<Anchor>,
                           pieces: &[CellPiece],
                           column: usize,
                           data_row: Option<usize>| {
            let is_header = data_row.is_none();
            let unit_covers_cell = |unit: Option<TableUnit>| match unit {
                Some(TableUnit::Row(row)) => data_row == Some(row),
                Some(TableUnit::Column(unit_column)) => column == unit_column,
                None => false,
            };
            let in_selected_unit = unit_covers_cell(selected_unit);
            let grid_row = data_row.map_or(0, |row| row + 1);
            let position = (grid_row, column);
            // Which outer edges of the selected rectangle this cell sits on.
            let selection_edges = selected_cells
                .as_ref()
                .filter(|(rows, columns)| rows.contains(&grid_row) && columns.contains(&column))
                .map(|(rows, columns)| {
                    (
                        grid_row == *rows.start(),
                        column == *columns.end(),
                        grid_row == *rows.end(),
                        column == *columns.start(),
                    )
                });
            // The dragged unit gets the tint only: recoloring its borders
            // reads as a second insertion line.
            let is_drag_source_cell = unit_covers_cell(drag_source_unit);
            // Full-height line exactly on the insertion boundary. Boundary b
            // draws on the left edge of column b; the end boundary draws on
            // the right edge of the last column.
            let column_insertion = match (drag_source_unit, drop_boundary) {
                (Some(TableUnit::Column(_)), Some(TableBoundary::Column(boundary))) => {
                    if boundary == column {
                        Some(false)
                    } else if boundary == structure.header.len()
                        && column + 1 == structure.header.len()
                    {
                        Some(true)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            let mut width = column_widths
                .get(column)
                .copied()
                .unwrap_or(fallback_column_width);
            if look.is_reading() && column == 0 {
                width += gpui::px(1.);
            }
            let is_active = match (&resolved, &active_range) {
                (Some(snapshot), Some(active)) => {
                    let start = cell_range.start.to_offset(snapshot).0;
                    let end = cell_range.end.to_offset(snapshot).0;
                    *active == (start..end)
                }
                _ => false,
            };
            let alignment = structure
                .alignments
                .get(column)
                .copied()
                .unwrap_or(CellAlignment::None);

            let is_sentinel = cell_range.start == Anchor::Min && cell_range.end == Anchor::Min;
            let mut cell = div()
                .id((
                    "mdlp-table-cell",
                    position.0 * structure.header.len() + column,
                ))
                .debug_selector(|| {
                    format!(
                        "mdlp-cell-{}-{column}",
                        data_row
                            .map(|row| row.to_string())
                            .unwrap_or_else(|| "h".into())
                    )
                })
                .flex_none()
                .w(width)
                .px(if column + 1 == column_widths.len() {
                    last_padding
                } else {
                    padding
                })
                .map(|this| match &measures {
                    None => this.py_1().min_h(block_cx.line_height + gpui::px(10.)),
                    Some(measures) => this
                        .py(measures.cell_padding().1)
                        .line_height(gpui::relative(measures.tight_line_height())),
                })
                .border_r_1()
                .border_b_1()
                .when(column == 0, |this| this.border_l_1())
                .when(is_header, |this| this.border_t_1())
                .border_color(if look.is_reading() {
                    reading::page::line_color(&editor, block_cx.app)
                } else {
                    colors.border_variant
                })
                .flex()
                .items_center()
                .map(|this| match alignment {
                    CellAlignment::Center => this.justify_center(),
                    CellAlignment::Right => this.justify_end(),
                    _ => this,
                })
                .when(is_header, |this| match look {
                    Look::Writing => this
                        .bg(colors.elevated_surface_background)
                        .font_weight(FontWeight::BOLD),
                    Look::Reading => this.font_weight(TABLE_HEADER_WEIGHT),
                })
                .when(in_selected_unit, |this| {
                    this.bg(colors.element_selected)
                        .border_color(colors.border_focused)
                })
                .when(is_drag_source_cell, |this| this.bg(colors.element_selected))
                .when_some(selection_edges, |this, (top, right, bottom, left)| {
                    // Overlay, not the cell's own borders, which draw only
                    // the right and bottom grid lines.
                    let outline = div()
                        .absolute()
                        .top(gpui::px(-1.))
                        .bottom(gpui::px(-1.))
                        .left(gpui::px(-1.))
                        .right(gpui::px(-1.))
                        .border_color(colors.border_focused)
                        .when(top, |outline| outline.border_t_2())
                        .when(right, |outline| outline.border_r_2())
                        .when(bottom, |outline| outline.border_b_2())
                        .when(left, |outline| outline.border_l_2());
                    this.relative().bg(colors.element_selected).child(outline)
                })
                .when_some(column_insertion, |this, after| {
                    // Overlay, not a border: borders recolor the cell's own
                    // grid lines and shift layout; an absolute bar draws one
                    // continuous line on the boundary.
                    let bar = div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .w(gpui::px(3.))
                        .bg(colors.border_focused);
                    this.relative().child(if after {
                        bar.right(gpui::px(-2.))
                    } else {
                        bar.left(gpui::px(-2.))
                    })
                })
                .when(editable, |this| {
                    this.capture_any_mouse_down({
                        let weak = editor.clone();
                        let cell_table_range = table_range.clone();
                        move |event, _, cx| {
                            if event.button != MouseButton::Left {
                                return;
                            }
                            weak.update(cx, |editor, _| {
                                if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                                    addon.cell_press = Some((cell_table_range.clone(), position));
                                }
                            })
                            .log_err();
                        }
                    })
                    .on_mouse_move({
                        let weak = editor.clone();
                        let cell_table_range = table_range.clone();
                        move |event, window, cx| {
                            if event.pressed_button != Some(MouseButton::Left) {
                                return;
                            }
                            extend_cell_selection(&weak, &cell_table_range, position, window, cx);
                        }
                    })
                    .on_drag_move::<TableColumnDrag>({
                        let weak = editor.clone();
                        let cell_table_range = table_range.clone();
                        move |event, _, cx| {
                            if !event.bounds.contains(&event.event.position) {
                                return;
                            }
                            if event.drag(cx).table_start != cell_table_range.start {
                                return;
                            }
                            // Pointer-side precision: the near half of a column
                            // targets the boundary before it, the far half after.
                            let after = event.event.position.x > event.bounds.center().x;
                            let boundary = TableBoundary::Column(column + usize::from(after));
                            set_drop_boundary(&weak, &cell_table_range, boundary, cx);
                        }
                    })
                });

            let menu_place = note_menu::PlaceInTable {
                table: table_range.clone(),
                part: note_menu::PartOfTable::Cell(position),
            };
            if is_active && let Some(active_editor) = active_editor.clone() {
                let menu_editor = editor.clone();
                let menu_range = cell_range.clone();
                cell = cell
                    // The cell has a menu of its own as an editor, which knows of no table.
                    .capture_any_mouse_down(move |event, window, cx| {
                        if event.button != MouseButton::Right {
                            return;
                        }
                        let place = menu_place.clone();
                        note_menu::open_for_cell(
                            &menu_editor,
                            &menu_range,
                            place,
                            None,
                            event,
                            window,
                            cx,
                        );
                    })
                    .child(div().w_full().child(active_editor));
            } else if is_sentinel {
                // Clicking a cell the source omitted first rewrites the table
                // in normalized form so the cell exists to edit.
                let weak = editor.clone();
                let normalize_range = table_range.clone();
                let menu_editor = editor.clone();
                let menu_range = table_range.start..table_range.start;
                cell = cell
                    .cursor_text()
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        let place = menu_place.clone();
                        note_menu::open_for_cell(
                            &menu_editor,
                            &menu_range,
                            place,
                            None,
                            event,
                            window,
                            cx,
                        );
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        if !editable {
                            let table = normalize_range.clone();
                            start_cell_edit(weak.clone(), table, None, window, cx);
                            return;
                        }
                        let missing = weak
                            .update(cx, |editor, cx| {
                                let (_, table) = fresh_table_at(editor, &normalize_range, cx)?;
                                if *table.cell_at(position)? != (Anchor::Min..Anchor::Min) {
                                    return None;
                                }
                                apply_table_structural_change(
                                    editor,
                                    &normalize_range,
                                    TableStructuralChange::Normalize,
                                    cx,
                                )
                                .then_some(())?;
                                let (_, table) = fresh_table_at(editor, &normalize_range, cx)?;
                                table.cell_at(position).cloned()
                            })
                            .log_err()
                            .flatten();
                        if let Some(cell) = missing {
                            start_cell_edit(weak.clone(), cell, None, window, cx);
                        }
                    });
            } else {
                let weak = editor.clone();
                let cell_range = cell_range.clone();
                let menu_editor = editor.clone();
                let menu_range = cell_range.clone();
                let right_clicked = right_clicked.clone();
                let paste_editor = editor.clone();
                let paste_range = cell_range.clone();
                cell = cell
                    .when(editable, |this| {
                        this.on_aux_click(move |click, window, cx| {
                            let gpui::ClickEvent::Mouse(click) = click else {
                                return;
                            };
                            if click.down.button != MouseButton::Middle
                                || !is_a_click(click.down.button, click.down.position, &click.up)
                            {
                                return;
                            }
                            // Pressed in the text, it has been selecting there.
                            let is_selecting = paste_editor
                                .read_with(cx, |editor, _| editor.has_pending_selection())
                                .unwrap_or(true);
                            if !is_selecting && let Some(text) = middle_click_text(cx) {
                                cx.stop_propagation();
                                let cell = paste_range.clone();
                                write_in_cell(&paste_editor, cell, &text, window, cx);
                            }
                        })
                    })
                    // `min_w_0` is load-bearing: as a flex item the markdown
                    // container would otherwise take its min-content width,
                    // which for text measured without a definite width is the
                    // whole unwrapped line. The cell itself still shrinks to
                    // its column share, so long content spills over the border
                    // instead of wrapping.
                    .child(reading::marked(
                        render_cell_pieces(
                            format!(
                                "mdlp-cell-{}-{column}",
                                data_row
                                    .map(|row| row.to_string())
                                    .unwrap_or_else(|| "h".into())
                            )
                            .into(),
                            look,
                            space,
                            pieces,
                            on_formula_press.clone(),
                            colors.editor_foreground,
                            alignment,
                            &editor,
                            &|markdown| {
                                let style = header_style.as_ref().filter(|_| is_header);
                                let style = aligned(style.unwrap_or(&style_of_rows), alignment);
                                let style = &style;
                                let cx = &*block_cx.app;
                                let mut font = look.font(cx);
                                if is_header {
                                    font.weight = match look {
                                        Look::Writing => FontWeight::BOLD,
                                        Look::Reading => TABLE_HEADER_WEIGHT,
                                    };
                                }
                                let source = markdown.read(cx).source();
                                level_text::on_baseline(
                                    cell_markdown_element(markdown, style).into_any_element(),
                                    source,
                                    &level_text::fonts_of(source, &font, look, cx),
                                    look.text_size(cx),
                                    look,
                                    block_cx.window,
                                    cx,
                                )
                            },
                        ),
                        &editor,
                        &cell_range,
                        block_cx.app,
                    ))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        let drawn = right_clicked.take();
                        note_menu::open_for_cell(
                            &menu_editor,
                            &menu_range,
                            menu_place.clone(),
                            drawn,
                            event,
                            window,
                            cx,
                        );
                    })
                    .on_mouse_down(MouseButton::Left, {
                        let text_pressed = text_pressed.clone();
                        let pressed_sign = pressed_sign.clone();
                        move |_, window, cx| {
                            cx.stop_propagation();
                            let pressed = pressed_sign.take();
                            // The cell's markdown sees the press first and
                            // claims any press on its text. One it did not
                            // report as plain text landed on a link, which it
                            // opens on release, so the cell stays rendered.
                            let pressed_plain_text = text_pressed.replace(false);
                            if window.default_prevented() && !pressed_plain_text {
                                return;
                            }
                            start_cell_edit(weak.clone(), cell_range.clone(), pressed, window, cx);
                        }
                    });
            }
            cell
        };

        let record_press = |unit| {
            let start = table_range.start;
            let weak = editor.clone();
            move |event: &gpui::MouseDownEvent, _: &mut Window, cx: &mut App| {
                // Record only — no notify. A re-render here would tear down
                // the per-frame listeners that arm the drag gesture.
                let position = event.position;
                weak.update(cx, |editor, _| {
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        addon.handle_press = Some((start, unit, position));
                    }
                })
                .log_err();
            }
        };
        let select_unit = |unit: TableUnit| {
            let weak = editor.clone();
            let unit_table_range = table_range.clone();
            move |event: &gpui::MouseUpEvent, window: &mut Window, cx: &mut App| {
                weak.update(cx, |editor, cx| {
                    let Some((start, pressed, at)) = editor
                        .addon_mut::<LivePreviewAddon>()
                        .and_then(|addon| addon.handle_press.take())
                    else {
                        return;
                    };
                    if start != unit_table_range.start
                        || pressed != unit
                        || !is_a_click(MouseButton::Left, at, event)
                    {
                        return;
                    }
                    if field_source::leave(editor, field_source::Exit::Move, cx).is_none() {
                        return;
                    }
                    // The table swallows mouse downs, so nothing else gives
                    // the main editor focus for Copy/Cut/Delete to reach it.
                    refocus_main_editor(editor, window, cx);
                    let selection =
                        TableUnitSelection::new(editor, unit_table_range.clone(), unit, cx);
                    let already = keys::selected_unit(editor).is_some_and(|selected| {
                        selected.unit == unit
                            && selected.table_range.start == unit_table_range.start
                    });
                    // The first click of two has selected it.
                    if already && event.click_count == 1 {
                        keys::clear_selection(editor, window, cx);
                    } else {
                        keys::set(editor, KeysAt::Unit(selection), cx);
                    }
                    cx.notify();
                })
                .log_err();
            }
        };
        let open_unit_menu = |unit: TableUnit| {
            let weak = editor.clone();
            let table = table_range.clone();
            let place = match unit {
                TableUnit::Row(row) => structure.rows.get(row).and_then(|cells| cells.first()),
                TableUnit::Column(column) => structure.header.get(column),
            };
            let place = place
                .filter(|cell| **cell != (Anchor::Min..Anchor::Min))
                .cloned()
                .unwrap_or(table.start..table.start);
            move |event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut App| {
                let part = note_menu::PlaceInTable {
                    table: table.clone(),
                    part: note_menu::PartOfTable::Unit(unit),
                };
                note_menu::open_for_cell(&weak, &place, part, None, event, window, cx);
            }
        };
        let handle_pill = |selected: bool| {
            div()
                .rounded_sm()
                .bg(if selected {
                    colors.border_focused
                } else {
                    colors.element_hover
                })
                .when(!selected, |this| {
                    this.opacity(0.)
                        .group_hover("mdlp-table", |this| this.opacity(1.))
                })
        };

        let mut grid = v_flex().flex_none().w(grid_width);
        if editable {
            // Column handles.
            grid = grid.child(h_flex().child(div().w(handle_width)).children(
                structure.header.iter().enumerate().map(|(column, _)| {
                    let width = column_widths
                        .get(column)
                        .copied()
                        .unwrap_or(fallback_column_width);
                    let selected = selected_unit == Some(TableUnit::Column(column));
                    div()
                        .id(("mdlp-column-handle", column))
                        .debug_selector(|| format!("mdlp-column-handle-{column}"))
                        .flex_none()
                        .w(width)
                        .h(TABLE_STRIP_HEIGHT)
                        .px_2()
                        .cursor_pointer()
                        .child(
                            handle_pill(selected)
                                .w_full()
                                .h(gpui::px(4.))
                                .mt(gpui::px(9.)),
                        )
                        .on_mouse_down(MouseButton::Left, record_press(TableUnit::Column(column)))
                        .on_mouse_up(MouseButton::Left, select_unit(TableUnit::Column(column)))
                        .on_mouse_down(
                            MouseButton::Right,
                            open_unit_menu(TableUnit::Column(column)),
                        )
                        .on_drag_move::<TableColumnDrag>({
                            let weak = editor.clone();
                            let strip_table_range = table_range.clone();
                            move |event, _, cx| {
                                if !event.bounds.contains(&event.event.position) {
                                    return;
                                }
                                if event.drag(cx).table_start != strip_table_range.start {
                                    return;
                                }
                                let after = event.event.position.x > event.bounds.center().x;
                                let boundary = TableBoundary::Column(column + usize::from(after));
                                set_drop_boundary(&weak, &strip_table_range, boundary, cx);
                            }
                        })
                        .on_drag(
                            TableColumnDrag {
                                table_start: table_range.start,
                                column,
                            },
                            {
                                let weak = editor.clone();
                                let drag_table_range = table_range.clone();
                                move |_, _, _, cx| {
                                    record_drag_source(
                                        &weak,
                                        &drag_table_range,
                                        TableUnit::Column(column),
                                        cx,
                                    );
                                    cx.new(|_| EmptyDragPreview)
                                }
                            },
                        )
                }),
            ));
        }
        let row_handle = |data_row: Option<usize>| {
            let container = div().w(handle_width).py_1().pr(gpui::px(4.)).flex();
            match data_row {
                None => container.into_any_element(),
                Some(row_index) => {
                    let selected = selected_unit == Some(TableUnit::Row(row_index));
                    container
                        .id(("mdlp-row-handle", row_index))
                        .debug_selector(|| format!("mdlp-row-handle-{row_index}"))
                        .cursor_pointer()
                        .child(handle_pill(selected).w(gpui::px(4.)).h_full())
                        .on_mouse_down(MouseButton::Left, record_press(TableUnit::Row(row_index)))
                        .on_mouse_up(MouseButton::Left, select_unit(TableUnit::Row(row_index)))
                        .on_mouse_down(
                            MouseButton::Right,
                            open_unit_menu(TableUnit::Row(row_index)),
                        )
                        .on_drag(
                            TableRowDrag {
                                table_start: table_range.start,
                                row: row_index,
                            },
                            {
                                let weak = editor.clone();
                                let drag_table_range = table_range.clone();
                                move |_, _, _, cx| {
                                    record_drag_source(
                                        &weak,
                                        &drag_table_range,
                                        TableUnit::Row(row_index),
                                        cx,
                                    );
                                    cx.new(|_| EmptyDragPreview)
                                }
                            },
                        )
                        .into_any_element()
                }
            }
        };
        let rows_len = structure.rows.len();
        let row_track_drag = |data_row: Option<usize>| {
            let weak = editor.clone();
            let row_table_range = table_range.clone();
            move |event: &gpui::DragMoveEvent<TableRowDrag>, _: &mut Window, cx: &mut App| {
                if !event.bounds.contains(&event.event.position) {
                    return;
                }
                if event.drag(cx).table_start != row_table_range.start {
                    return;
                }
                // Rows can only land below the header, so the header always
                // targets boundary 0; data rows use pointer-side precision.
                let boundary = match data_row {
                    None => 0,
                    Some(row) => {
                        let after = event.event.position.y > event.bounds.center().y;
                        row + usize::from(after)
                    }
                };
                set_drop_boundary(&weak, &row_table_range, TableBoundary::Row(boundary), cx);
            }
        };
        // Boundary b sits above data row b; b == 0 is the header's bottom
        // edge and b == rows_len the last row's bottom edge. `Some(true)`
        // draws at the container's bottom, `Some(false)` at its top.
        let row_insertion = |data_row: Option<usize>| {
            let boundary = match (drag_source_unit, drop_boundary) {
                (Some(TableUnit::Row(_)), Some(TableBoundary::Row(boundary))) => boundary,
                _ => return None,
            };
            match data_row {
                None => (boundary == 0).then_some(true),
                Some(row) => {
                    if boundary == row && row > 0 {
                        Some(false)
                    } else if boundary == rows_len && row + 1 == rows_len {
                        Some(true)
                    } else {
                        None
                    }
                }
            }
        };
        let accent = colors.border_focused;
        let with_place = |row: gpui::Div, index: usize| {
            let place = page::table_row_place(&editor, index, block_cx.block_id, block_cx.app);
            row.relative().children(place)
        };
        grid =
            grid.child(
                h_flex()
                    .items_stretch()
                    .map(|row| with_place(row, 0))
                    .when_some(row_insertion(None), |this, after| {
                        let bar = div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .h(gpui::px(3.))
                            .bg(accent);
                        this.relative().child(if after {
                            bar.bottom(gpui::px(-2.))
                        } else {
                            bar.top(gpui::px(-2.))
                        })
                    })
                    .when(editable, |this| {
                        this.on_drag_move::<TableRowDrag>(row_track_drag(None))
                            .child(row_handle(None))
                    })
                    .child(h_flex().items_stretch().children(
                        header_markdown.iter().enumerate().map(|(column, pieces)| {
                            let empty = Range {
                                start: Anchor::Min,
                                end: Anchor::Min,
                            };
                            let range = structure.header.get(column).unwrap_or(&empty);
                            render_cell(range, pieces, column, None)
                        }),
                    )),
            );
        for (row_index, row_markdown) in rows_markdown.iter().enumerate() {
            grid =
                grid.child(
                    h_flex()
                        .items_stretch()
                        .map(|row| with_place(row, row_index + 1))
                        .when_some(row_insertion(Some(row_index)), |this, after| {
                            let bar = div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .h(gpui::px(3.))
                                .bg(accent);
                            this.relative().child(if after {
                                bar.bottom(gpui::px(-2.))
                            } else {
                                bar.top(gpui::px(-2.))
                            })
                        })
                        .when(editable, |this| {
                            this.on_drag_move::<TableRowDrag>(row_track_drag(Some(row_index)))
                                .child(row_handle(Some(row_index)))
                        })
                        .child(h_flex().items_stretch().children(
                            row_markdown.iter().enumerate().map(|(column, pieces)| {
                                let empty = Range {
                                    start: Anchor::Min,
                                    end: Anchor::Min,
                                };
                                let range = structure
                                    .rows
                                    .get(row_index)
                                    .and_then(|row| row.get(column))
                                    .unwrap_or(&empty);
                                render_cell(range, pieces, column, Some(row_index))
                            }),
                        )),
                );
        }

        let add_column_editor = editor.clone();
        let add_column_range = table_range.clone();
        let add_row_editor = editor.clone();
        let add_row_range = table_range.clone();
        let reveal_source_editor = editor.clone();
        let reveal_source_range = table_range.clone();

        let unit_button =
            |id: &'static str, icon: IconName, action: Option<TableStructuralChange>| {
                let weak = editor.clone();
                let action_range = table_range.clone();
                let enabled = action.is_some();
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .px_1()
                    .py_0p5()
                    .rounded_sm()
                    .child(Icon::new(icon).size(IconSize::XSmall).color(if enabled {
                        Color::Muted
                    } else {
                        Color::Disabled
                    }))
                    .when_some(action, move |this, change| {
                        this.cursor_pointer()
                            .hover(|this| this.bg(colors.element_hover))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                weak.update(cx, |editor, cx| {
                                    crate::cells::delete_unit(
                                        editor,
                                        &action_range,
                                        change,
                                        window,
                                        cx,
                                    );
                                })
                                .log_err();
                            })
                    })
            };
        // Beside the table and not above it, or the table would move under the
        // pointer, and the second click of two would be on the button.
        let delete_button = selected_unit.map(|unit| {
            let rows_len = structure.rows.len();
            let columns_len = structure.header.len();
            let delete = match unit {
                TableUnit::Row(row) => {
                    (row < rows_len).then_some(TableStructuralChange::DeleteRow(row))
                }
                TableUnit::Column(column) => (columns_len > 1 && column < columns_len)
                    .then_some(TableStructuralChange::DeleteColumn(column)),
            };
            h_flex()
                .h(gpui::px(22.))
                .justify_center()
                .child(unit_button("mdlp-unit-delete", IconName::Trash, delete))
        });

        let apply_boundary_drop = |weak: WeakEntity<Editor>,
                                   container_table_range: Range<Anchor>,
                                   from_unit: TableUnit| {
            move |cx: &mut App| {
                weak.update(cx, |editor, cx| {
                    let Some(boundary) = editor
                        .addon::<LivePreviewAddon>()
                        .and_then(|addon| addon.drop_boundary.as_ref())
                        .filter(|(range, _)| range.start == container_table_range.start)
                        .map(|(_, boundary)| *boundary)
                    else {
                        return;
                    };
                    // Even an insertion above the dragged row can change which row it is.
                    let source = editor
                        .addon::<LivePreviewAddon>()
                        .and_then(|addon| addon.drag_source.as_ref());
                    if !source.is_some_and(|source| {
                        source.unit == from_unit
                            && source.table_range.start == container_table_range.start
                            && source.edits == editor.buffer().read(cx).read(cx).edit_count()
                    }) {
                        return;
                    }
                    // Boundary b means "insert before index b". Removing the
                    // source first shifts later indices down by one; the two
                    // boundaries flanking the source are no-ops.
                    let move_to = |from: usize, boundary: usize| {
                        if boundary == from || boundary == from + 1 {
                            None
                        } else if boundary > from {
                            Some(boundary - 1)
                        } else {
                            Some(boundary)
                        }
                    };
                    let (change, unit) = match (from_unit, boundary) {
                        (TableUnit::Row(from), TableBoundary::Row(boundary)) => {
                            match move_to(from, boundary) {
                                Some(to) => (
                                    TableStructuralChange::MoveRow { from, to },
                                    TableUnit::Row(to),
                                ),
                                None => return,
                            }
                        }
                        (TableUnit::Column(from), TableBoundary::Column(boundary)) => {
                            match move_to(from, boundary) {
                                Some(to) => (
                                    TableStructuralChange::MoveColumn { from, to },
                                    TableUnit::Column(to),
                                ),
                                None => return,
                            }
                        }
                        _ => return,
                    };
                    if !apply_table_structural_change(editor, &container_table_range, change, cx) {
                        return;
                    }
                    let selection =
                        TableUnitSelection::new(editor, container_table_range.clone(), unit, cx);
                    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
                        addon.drag_source = None;
                        addon.drop_boundary = None;
                    }
                    keys::set(editor, KeysAt::Unit(selection), cx);
                    cx.notify();
                })
                .log_err();
            }
        };
        let container_row_drop = {
            let weak = editor.clone();
            let container_table_range = table_range.clone();
            move |drag: &TableRowDrag, _: &mut Window, cx: &mut App| {
                if drag.table_start != container_table_range.start {
                    return;
                }
                apply_boundary_drop(
                    weak.clone(),
                    container_table_range.clone(),
                    TableUnit::Row(drag.row),
                )(cx);
            }
        };
        let container_column_drop = {
            let weak = editor.clone();
            let container_table_range = table_range.clone();
            move |drag: &TableColumnDrag, _: &mut Window, cx: &mut App| {
                if drag.table_start != container_table_range.start {
                    return;
                }
                apply_boundary_drop(
                    weak.clone(),
                    container_table_range.clone(),
                    TableUnit::Column(drag.column),
                )(cx);
            }
        };

        // The new cell already has the keys, but a background parse can
        // leave the old grid on screen for a frame. Keep the cell's focus
        // here until it can draw itself, or the workspace returns it to
        // the cursor in the note.
        let waiting = active_editor.as_ref().filter(|_| {
            editing.is_none()
                && resolved
                    .as_ref()
                    .zip(active_range.as_ref())
                    .is_some_and(|(snapshot, active)| {
                        table_range.start.to_offset(snapshot).0 <= active.start
                            && active.end <= table_range.end.to_offset(snapshot).0
                    })
        });
        let table = v_flex()
            .when_some(waiting, |this, cell| {
                this.track_focus(&cell.focus_handle(block_cx.app))
            })
            // The buttons to its right hang into the margin.
            .flex_none()
            .group("mdlp-table")
            .when(editable, |this| {
                this.on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .capture_any_mouse_up({
                    let weak = editor.clone();
                    move |_, _, cx| clear_cell_press(&weak, cx)
                })
                .on_mouse_up_out(MouseButton::Left, {
                    let weak = editor.clone();
                    move |_, _, cx| clear_cell_press(&weak, cx)
                })
                .on_drop::<TableRowDrag>(container_row_drop)
                .on_drop::<TableColumnDrag>(container_column_drop)
            })
            .child(
                h_flex()
                    .items_stretch()
                    .child(across.view(
                        grid,
                        block_cx.block_id.into(),
                        handle_width + room.width.min(table_width),
                        grid_width,
                        editing.and_then(|(column, id)| {
                            let width = *column_widths.get(column)?;
                            let left =
                                handle_width + column_widths[..column].iter().sum::<Pixels>();
                            Some((id, left..left + width))
                        }),
                        reading::page::background(&editor, block_cx.app),
                    ))
                    .when(editable, |this| {
                        this.child(
                            v_flex()
                                .w(TABLE_BUTTONS_WIDTH)
                                .child(
                                    // Reveal the table's markdown source.
                                    div()
                                        .id("mdlp-table-source")
                                        .h(gpui::px(22.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_color(colors.text_muted)
                                        .opacity(0.)
                                        .group_hover("mdlp-table", |this| this.opacity(0.7))
                                        .hover(|this| this.opacity(1.))
                                        .child(
                                            Icon::new(IconName::Code)
                                                .size(IconSize::XSmall)
                                                .color(Color::Muted),
                                        )
                                        .tooltip(ui::Tooltip::text("Edit table source"))
                                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                            cx.stop_propagation();
                                            reveal_source_editor
                                                .update(cx, |editor, cx| {
                                                    if let Some(addon) =
                                                        editor.addon_mut::<LivePreviewAddon>()
                                                    {
                                                        addon.source_revealed =
                                                            Some(reveal_source_range.clone());
                                                    }
                                                    let snapshot =
                                                        editor.buffer().read(cx).snapshot(cx);
                                                    let offset = reveal_source_range
                                                        .start
                                                        .to_offset(&snapshot);
                                                    editor.change_selections(
                                                        Default::default(),
                                                        window,
                                                        cx,
                                                        |selections| {
                                                            selections
                                                                .select_ranges([offset..offset]);
                                                        },
                                                    );
                                                })
                                                .log_err();
                                        }),
                                )
                                .children(delete_button)
                                .child(
                                    // Add column to the right.
                                    div()
                                        .id("mdlp-add-column")
                                        .debug_selector(|| "mdlp-add-column".into())
                                        .flex_grow(1.)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_color(colors.text_muted)
                                        .opacity(0.)
                                        .group_hover("mdlp-table", |this| this.opacity(0.7))
                                        .hover(|this| this.opacity(1.))
                                        .child("+")
                                        .tooltip(ui::Tooltip::text("Add column to the right"))
                                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                            cx.stop_propagation();
                                            // Else the note takes the keys from the new cell.
                                            window.prevent_default();
                                            add_and_edit(
                                                &add_column_editor,
                                                &add_column_range,
                                                TableStructuralChange::AddColumn,
                                                window,
                                                cx,
                                            );
                                        }),
                                ),
                        )
                    }),
            )
            .when(editable, |this| {
                this.child(
                    // Add row below.
                    div()
                        .id("mdlp-add-row")
                        .debug_selector(|| "mdlp-add-row".into())
                        .h(TABLE_STRIP_HEIGHT)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(colors.text_muted)
                        .opacity(0.)
                        .group_hover("mdlp-table", |this| this.opacity(0.7))
                        .hover(|this| this.opacity(1.))
                        .child("+")
                        .tooltip(ui::Tooltip::text("Add row below"))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            // Else the note takes the keys from the new cell.
                            window.prevent_default();
                            add_and_edit(
                                &add_row_editor,
                                &add_row_range,
                                TableStructuralChange::AddRow,
                                window,
                                cx,
                            );
                        }),
                )
            });

        let around = if editable {
            Edges {
                top: TABLE_STRIP_HEIGHT,
                right: TABLE_BUTTONS_WIDTH,
                bottom: TABLE_STRIP_HEIGHT,
                left: handle_width,
            }
        } else {
            Edges::default()
        };
        let table = page::placed_ink_within(
            &editor,
            around,
            table.into_any_element(),
            block_cx.block_id,
            block_cx.app,
        );
        // At its left edge, so that the table takes its content width and the
        // add-row strip hugs the grid.
        column::with_even_room()
            .items_start()
            .pl(table_left - handle_width)
            .w(block_cx.max_width)
            .child(table)
            .into_any_element()
    })
}
