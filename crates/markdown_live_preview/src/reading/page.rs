//! What a page being read looks like: how its text is set, the room between its parts, and how
//! far its lists stand in.
//!
//! The rows of the note stay as they are. A [`Plan`] gives every blank line the height of the room
//! the finished page has there, and finds other places for room where there is no blank line. It is
//! worked out in one pass over the note.

use std::ops::Range;

use collections::{HashMap, HashSet};
use editor::{
    Editor, FoldPlaceholder, HighlightKey,
    display_map::{
        BlockContext, BlockId, Concealment, CustomBlockId, EditorMargins, LineStyle, RenderBlock,
        RowSpace,
    },
};
use gpui::{
    AnyElement, App, Context, Font, FontWeight, HighlightStyle, Hsla, Pixels, SharedString,
    StrikethroughStyle, TextStyleRefinement, WeakEntity, relative,
};
use multi_buffer::{Anchor, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use settings::Settings as _;
use text::Point;
use theme_settings::ThemeSettings;
use ui::{prelude::*, utils::calculate_contrast_ratio};

use super::{
    book::Book,
    callout, is_reading,
    marks::{self, Mark},
    measures::{self, HEADING_WEIGHT, Measures},
};
use crate::{
    LivePreviewAddon,
    blocks::AppliedBlock,
    callout_block::callout_parent,
    column::{self, TextRoom},
    extraction::Extraction,
    markers::{BlockRenderKind, MarkerSet},
    note_style::{
        HeadingMetrics, MarkdownHeadingStyle, heading_metrics, heading_visual_rows, note_font,
    },
    page_layer::OffPage,
    sheet::Sheet,
};

/// The keys below 12 are the text's own, and a line takes the height of its lowest key.
pub(crate) const DONE: usize = 12;
const FIRST_GAP: usize = 107;
const LAST_GAP: usize = 198;
/// Of a blank line that gives no room. A row cannot be without height.
const NO_ROOM: f32 = 0.001;

/// Which of the two ways a note is set in: the editor's settings, or the measures of reading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Look {
    Writing,
    Reading,
}

impl Look {
    pub(crate) fn of(editor: &Editor) -> Self {
        if is_reading(editor) {
            Self::Reading
        } else {
            Self::Writing
        }
    }

    pub(crate) fn of_weak(editor: &WeakEntity<Editor>, cx: &App) -> Self {
        editor
            .upgrade()
            .map_or(Self::Writing, |editor| Self::of(editor.read(cx)))
    }

    pub(crate) fn is_reading(self) -> bool {
        self == Self::Reading
    }

    /// Tells a placeholder of one look from the same of the other.
    pub(crate) fn content_key(self, key: u64) -> u64 {
        match self {
            Self::Writing => key,
            Self::Reading => key.rotate_left(1) ^ 0x5ead,
        }
    }

    pub(crate) fn font(self, cx: &App) -> Font {
        match self {
            Self::Writing => note_font(cx),
            Self::Reading => Font {
                family: measures::font_family(cx),
                ..ThemeSettings::get_global(cx).ui_font.clone()
            },
        }
    }

    pub(crate) fn text_size(self, cx: &App) -> Pixels {
        match self {
            Self::Writing => ThemeSettings::get_global(cx).buffer_font_size(cx),
            Self::Reading => Measures::new(cx).text_size(),
        }
    }

    /// As a multiple of the text size.
    pub(crate) fn line_height(self, cx: &App) -> f32 {
        match self {
            Self::Writing => ThemeSettings::get_global(cx).line_height(),
            Self::Reading => Measures::new(cx).relative_line_height(),
        }
    }

    /// The size of a formula beside the text around it.
    pub(crate) fn formula_scale(self, cx: &App) -> f32 {
        measures::formula_scale(&self.font(cx), cx)
    }

    /// The weight of a table's header cells in this view.
    pub(crate) fn table_header_weight(self) -> FontWeight {
        match self {
            Self::Writing => FontWeight::BOLD,
            Self::Reading => measures::TABLE_HEADER_WEIGHT,
        }
    }

    pub(crate) fn text_style(self, cx: &App) -> TextStyleRefinement {
        let font = self.font(cx);
        TextStyleRefinement {
            font_family: Some(font.family),
            font_features: Some(font.features),
            font_fallbacks: font.fallbacks,
            font_size: Some(self.text_size(cx).into()),
            font_weight: Some(font.weight),
            line_height: Some(relative(self.line_height(cx))),
            ..Default::default()
        }
    }

    pub(crate) fn heading(self, level: u8, cx: &App) -> HeadingMetrics {
        if self == Self::Writing {
            return heading_metrics(Some(level), cx);
        }
        let measures = Measures::new(cx);
        HeadingMetrics {
            text: MarkdownHeadingStyle {
                font_size: Measures::heading_scale(level),
                font_weight: HEADING_WEIGHT,
            },
            font_size: measures.text_size() * Measures::heading_scale(level),
            content_line_height: measures.heading_line_height(level),
        }
    }

    /// How tall a heading's line is, as `LineStyle` takes it.
    pub(crate) fn heading_rows(self, level: u8, cx: &App) -> f32 {
        match self {
            Self::Writing => heading_visual_rows(Some(level), cx),
            Self::Reading => {
                let measures = Measures::new(cx);
                measures.in_rows(measures.heading_line_height(level))
            }
        }
    }

    pub(crate) fn heading_color(self, level: u8, cx: &App) -> Hsla {
        let colors = cx.theme().colors();
        match self {
            Self::Writing if level == 6 => colors.text_muted,
            Self::Writing => colors.text,
            Self::Reading => cx
                .theme()
                .syntax()
                .style_for_name("title")
                .and_then(|style| style.color)
                .unwrap_or(colors.text),
        }
    }
}

/// What is behind the text of `editor`. On a page the box of a callout has a colour of its own.
pub(crate) fn background(editor: &WeakEntity<Editor>, cx: &App) -> Hsla {
    let Some(parent) = callout_parent(editor, cx) else {
        return cx.theme().colors().editor_background;
    };
    let around = background(&parent.editor, cx);
    match parent.kind {
        Some(kind) if parent.reading => around.blend(callout::fill(kind, cx)),
        _ => around,
    }
}

/// The least contrast between a thin line and the page under it for the line to be seen. A line
/// below it cannot be told from the page on a dark or a light paper.
pub(crate) const LINE_CONTRAST: f32 = 1.23;

/// The colour of a table's thin lines. Some themes hide theirs, and then a table is a heap of
/// words. On the fill of a callout those of the page would hide as well.
pub(crate) fn line_color(editor: &WeakEntity<Editor>, cx: &App) -> Hsla {
    let colors = cx.theme().colors();
    let (preferred, other) = match Look::of_weak(editor, cx) {
        Look::Writing => (colors.border_variant, colors.border),
        Look::Reading => (colors.border, colors.border_variant),
    };
    first_seen_line(editor, [preferred, other], cx)
}

/// The colour of an embed's frame, in both views.
pub(crate) fn embed_line_color(editor: &WeakEntity<Editor>, cx: &App) -> Hsla {
    let colors = cx.theme().colors();
    first_seen_line(editor, [colors.border, colors.border_variant], cx)
}

fn first_seen_line(editor: &WeakEntity<Editor>, lines: [Hsla; 2], cx: &App) -> Hsla {
    let is_body = editor
        .upgrade()
        .and_then(|editor| {
            Some(
                editor
                    .read(cx)
                    .addon::<LivePreviewAddon>()?
                    .callout
                    .is_some(),
            )
        })
        .unwrap_or(false);
    let muted = cx.theme().colors().text_muted.opacity(0.25);
    if is_body {
        return muted;
    }
    let page = background(editor, cx);
    lines
        .into_iter()
        .find(|color| is_seen(*color, page))
        .unwrap_or(muted)
}

pub(crate) fn is_seen(color: Hsla, background: Hsla) -> bool {
    calculate_contrast_ratio(background.blend(color), background) >= LINE_CONTRAST
}

/// What [`refresh`](super::refresh) has put on an editor.
#[derive(Default)]
pub(crate) struct PageState {
    /// The measures the text is set by, while it is.
    measures: Option<Measures>,
    /// How many keys from [`FIRST_GAP`] on are in use.
    gap_keys: usize,
    insets: HashMap<CustomBlockId, Inset>,
    /// The room above the first line while the note is written, in rows.
    above_title: f32,
}

/// Sets the text of `editor`, if it is being read.
pub(crate) fn set_text(editor: &mut Editor, cx: &mut Context<Editor>) -> Typesetting {
    let is_read = is_reading(editor);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return Typesetting::Unchanged;
    };
    if !is_read {
        return match addon.reading.page.measures.take() {
            Some(_) => Typesetting::Ended,
            None => Typesetting::Unchanged,
        };
    }
    let measures = Measures::new(cx);
    addon.reading.page.measures = Some(measures);
    // The body of a callout has its text set where it is drawn.
    if addon.callout.is_none() {
        editor.set_text_style_refinement(Look::Reading.text_style(cx));
        cx.notify();
    }
    Typesetting::Reading
}

/// The room above a widget, in rows, that is part of its height.
pub(crate) fn room_above(editor: &Editor, block: CustomBlockId) -> f32 {
    editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.reading.page.insets.get(&block))
        .map_or(0., |inset| inset.above)
}

/// How far a widget stands in from the left of the text. `em` is the width of an m.
pub(crate) fn stands_in(editor: &Editor, block: &AppliedBlock, em: Pixels, cx: &App) -> Pixels {
    let reading = editor
        .addon::<LivePreviewAddon>()
        .map(|addon| &addon.reading)
        .filter(|reading| reading.on);
    let Some(reading) = reading else {
        return em * block.indent_columns as f32;
    };
    match reading.page.insets.get(&block.block_id) {
        Some(inset) if inset.depth > 0 => {
            let text_size = Look::Reading.text_size(cx);
            space_width(text_size, cx) * indentation_spaces(inset.depth, cx) as f32
        }
        _ => gpui::px(0.),
    }
}

pub(crate) enum Typesetting {
    /// The editor is being written in, as before.
    Unchanged,
    /// It was read until now, and needs its own text style back.
    Ended,
    Reading,
}

/// Runs when `editor` starts or stops being read.
pub(super) fn changed(editor: &mut Editor, reading: bool, cx: &mut Context<Editor>) {
    editor.set_exact_block_heights(reading, cx);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.reading.page.above_title = 0.;
        // The exact heights were just emptied, so the boxes tell theirs again in the next layout.
        addon.heights.forget();
    }
    if reading {
        return;
    }
    editor.set_row_spaces(Vec::new(), cx);
    editor.clear_highlights(HighlightKey::MarkdownLivePreview(DONE), cx);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.reading.page.insets.clear();
    let gap_keys = std::mem::take(&mut addon.reading.page.gap_keys);
    for index in 0..gap_keys {
        editor.clear_highlights(HighlightKey::MarkdownLivePreview(FIRST_GAP + index), cx);
    }
}

/// Puts the first line of a note that is written at the height it has on the page, so that it does
/// not stand under the edge of the window, nor move when the note is read.
pub(crate) fn set_room_above_title(
    editor: &mut Editor,
    markers: Option<&MarkerSet>,
    cx: &mut Context<Editor>,
) {
    if is_reading(editor) {
        return;
    }
    let is_body = editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.callout.is_some());
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let above = markers
        .filter(|_| editor.page_column(cx).is_some() && !is_body)
        .and_then(|markers| room_above_title(markers, &snapshot, cx))
        .unwrap_or(0.);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if std::mem::replace(&mut addon.reading.page.above_title, above) == above {
        return;
    }
    let space = RowSpace { above, below: 0. };
    editor.set_row_spaces(vec![(Anchor::Min..Anchor::Min, space)], cx);
}

/// In rows. `None` when the note does not begin with text.
fn room_above_title(markers: &MarkerSet, snapshot: &MultiBufferSnapshot, cx: &App) -> Option<f32> {
    // A note without any text gets its first line soon, which should not move down then.
    let last_row = snapshot.max_point().row;
    if snapshot.is_line_blank(MultiBufferRow(0))
        && (1..=last_row).any(|row| !snapshot.is_line_blank(MultiBufferRow(row)))
    {
        return None;
    }
    let measures = Measures::new(cx);
    let row = (Look::Writing.text_size(cx) * Look::Writing.line_height(cx)).round();
    let first_block = markers
        .blocks
        .iter()
        .find(|block| block.range.start.to_point(snapshot).row == 0);
    let (on_page, written) = match first_block.map(|block| &block.kind) {
        Some(BlockRenderKind::Heading { level }) => (
            measures.heading_line_height(*level),
            row * Look::Writing.heading_rows(*level, cx),
        ),
        Some(_) => return None,
        None => (measures.line_height(), row),
    };
    // Both lines have their text in the middle.
    let above = measures.above_first_line() + (on_page - written) / 2.;
    Some((above.round() / row).max(0.))
}

/// What is written in the tasks that are done.
pub(crate) fn done_tasks(
    markers: &MarkerSet,
    snapshot: &MultiBufferSnapshot,
) -> Vec<Range<Anchor>> {
    markers
        .list_items
        .iter()
        .enumerate()
        .filter(|(_, item)| matches!(item.mark, Mark::Task { checked: true, .. }))
        .map(|(index, item)| {
            // The items in it are done or not on their own.
            let nested = markers
                .list_items
                .get(index + 1)
                .map(|next| next.marker.start)
                .filter(|start| start.cmp(&item.range.end, snapshot).is_lt());
            item.marker.end..nested.unwrap_or(item.range.end)
        })
        .collect()
}

/// Mutes and strikes the text of the tasks that are done. What is drawn in it, as formulas and
/// links are, has a line of its own.
pub(crate) fn mark_done_tasks(editor: &mut Editor, markers: &MarkerSet, cx: &mut Context<Editor>) {
    if !is_reading(editor) {
        return;
    }
    let key = HighlightKey::MarkdownLivePreview(DONE);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let ranges = done_tasks(markers, &snapshot);
    if ranges.is_empty() {
        editor.clear_highlights(key, cx);
        return;
    }
    let muted = cx.theme().colors().text_muted;
    editor.highlight_text(
        key,
        ranges,
        HighlightStyle {
            color: Some(muted),
            strikethrough: Some(StrikethroughStyle {
                thickness: gpui::px(1.),
                color: Some(muted),
            }),
            ..Default::default()
        },
        cx,
    );
}

/// An item of a list, as the page needs it.
#[derive(Clone)]
pub(crate) struct ListItem {
    range: Range<Anchor>,
    /// From the start of the line to the item's text.
    marker: Range<Anchor>,
    mark: Mark,
    /// How many items it is in, counting itself.
    depth: usize,
}

impl ListItem {
    pub(crate) fn whole(&self) -> &Range<Anchor> {
        &self.range
    }

    pub(crate) fn words_start(&self) -> Anchor {
        self.marker.end
    }
}

impl Extraction<'_> {
    pub(crate) fn list_item(&mut self, node: tree_sitter::Node) {
        let mut marker = None;
        let mut task = None;
        for child in (0..node.child_count()).filter_map(|index| node.child(index)) {
            match child.kind() {
                "task_list_marker_checked" => task = Some((child, true)),
                "task_list_marker_unchecked" => task = Some((child, false)),
                kind if kind.starts_with("list_marker_") => marker = Some(child),
                _ => {}
            }
        }
        let Some(marker) = marker else {
            return;
        };
        let written = self.text.get(marker.byte_range()).unwrap_or_default();
        let marker_start = marker.start_byte() + written.len() - written.trim_start().len();
        let line_start = self
            .text
            .get(..marker_start)
            .and_then(|before| before.rfind('\n'))
            .map_or(0, |newline| newline + 1);
        let is_first_on_its_line = self
            .text
            .get(line_start..marker_start)
            .is_some_and(|before| before.trim().is_empty());
        let start = if is_first_on_its_line {
            line_start
        } else {
            marker_start
        };
        let mark_end = task.map_or(marker.end_byte(), |(task, _)| task.end_byte());
        let spaces = self.text.get(mark_end..).map_or(0, |rest| {
            rest.len() - rest.trim_start_matches([' ', '\t']).len()
        });
        let end = mark_end + spaces;
        let mark = match task {
            Some((task, checked)) => Mark::Task {
                checked,
                range: self.anchor_range(task.byte_range()),
            },
            None if matches!(marker.kind(), "list_marker_dot" | "list_marker_parenthesis") => {
                Mark::Number(SharedString::from(written.trim().to_string()))
            }
            None => Mark::Bullet,
        };
        let mut depth = 1;
        let mut ancestor = node.parent();
        while let Some(node) = ancestor {
            depth += usize::from(node.kind() == "list_item");
            ancestor = node.parent();
        }
        let item_end = self
            .text
            .get(node.byte_range())
            .map_or(end, |text| node.start_byte() + text.trim_end().len())
            .max(end);
        self.list_items.push(ListItem {
            range: self.anchor_range(start..item_end),
            marker: self.anchor_range(start..end),
            mark,
            depth,
        });
    }
}

/// What decides the room around a part of the page.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Paragraph,
    /// The first line of an item, or one that begins a new paragraph in it.
    Item {
        is_start: bool,
    },
    Heading,
    Formula,
    Table,
    Rule,
    /// Code, quotes and pictures.
    Block,
    /// Callouts, properties and embedded notes, which a heading stands as close to as to another
    /// heading.
    Box,
}

/// `is_apart` says that there is a blank line in between.
fn room_between(above: Option<Part>, below: Part, is_apart: bool, measures: &Measures) -> Pixels {
    let Some(above) = above else {
        return measures.above_first_line();
    };
    let room = match (above, below) {
        (Part::Rule, _) | (_, Part::Rule) => measures.around_rule(),
        (Part::Item { .. }, Part::Item { is_start: true }) if !is_apart => {
            measures.between_list_items()
        }
        (Part::Heading | Part::Box, Part::Heading) => measures.below_heading(),
        (_, Part::Heading) => measures.above_heading(),
        (Part::Heading, _) => measures.below_heading(),
        (Part::Formula, _) | (_, Part::Formula) => measures.around_formula(),
        _ => measures.between_paragraphs(),
    };
    let tables = [above, below]
        .into_iter()
        .filter(|part| *part == Part::Table)
        .count();
    room + measures.beside_table() * tables as f32
}

/// Where a block stands beyond its own place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Inset {
    /// Room above, in rows, where there is no blank line to give it.
    above: f32,
    /// How many list items the block is in.
    depth: usize,
    /// Whether it is a comment, which is not on the page.
    is_nothing: bool,
}

struct Indentation {
    range: Range<Anchor>,
    depth: usize,
    mark: Option<Mark>,
}

#[derive(Default)]
pub(crate) struct Plan {
    /// The blank lines and their heights in rows.
    blank_lines: Vec<(Range<Anchor>, f32)>,
    spaces: Vec<(Range<Anchor>, RowSpace)>,
    indentations: Vec<Indentation>,
    /// By the offset each block starts at.
    insets: HashMap<usize, Inset>,
}

impl Plan {
    /// `joins_lines` says that the lines of a paragraph are drawn as one.
    pub(crate) fn new(
        markers: &MarkerSet,
        book: &Book,
        sheet: Option<&Sheet>,
        off_page: &OffPage,
        editor: &Editor,
        joins_lines: bool,
        snapshot: &MultiBufferSnapshot,
        cx: &App,
    ) -> Self {
        let measures = Measures::new(cx);
        let addon = editor.addon::<LivePreviewAddon>();
        let excerpt = addon.and_then(|addon| addon.excerpt);
        let is_body = addon.is_some_and(|addon| addon.callout.is_some())
            || excerpt.is_some_and(|part| part.open_top > 0);
        let step_rooms = book.rooms(snapshot);
        let rows_of = |range: &Range<Anchor>| {
            range.start.to_point(snapshot).row..range.end.to_point(snapshot).row
        };
        let line = |row: u32| {
            let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
            snapshot.anchor_before(Point::new(row, 0))..snapshot.anchor_after(end)
        };
        let joined_rows = if joins_lines {
            let breaks = markers.soft_breaks.iter();
            breaks.map(|range| rows_of(range).end).collect()
        } else {
            HashSet::default()
        };
        let hidden = markers.hidden_offsets(snapshot);
        let covered_from = sheet.map(|sheet| sheet.first_covered(snapshot));
        let mut blocks = markers.blocks.iter().peekable();
        let mut items = markers
            .list_items
            .iter()
            .map(|item| (rows_of(&item.range), item))
            .peekable();
        let mut open_items: Vec<(u32, usize)> = Vec::new();

        let mut pictures: HashMap<u32, Vec<Range<usize>>> = HashMap::default();
        for picture in &markers.pictures {
            let offsets =
                picture.range.start.to_offset(snapshot).0..picture.range.end.to_offset(snapshot).0;
            pictures
                .entry(rows_of(&picture.range).start)
                .or_default()
                .push(offsets);
        }
        // Whether the paragraph has pictures, which are under it.
        let mut has_pictures = false;

        let mut plan = Self::default();
        // The part above, and its last row when that is text.
        let mut above: Option<(Part, Option<u32>)> = None;
        let mut blank_rows: Vec<u32> = Vec::new();
        // They are on one row with what follows them: a blank line, or text that gives the row its
        // height.
        let mut hidden_rows: Vec<u32> = Vec::new();
        let mut is_line_above = false;
        let mut offset = 0;
        let mut skip_to = 0;
        let text = snapshot.text();
        for (row, text) in text.split('\n').enumerate() {
            let row = row as u32;
            let start = offset;
            offset += text.len() + 1;
            if covered_from.is_some_and(|covered| start >= covered) {
                break;
            }
            if off_page.has(start) {
                continue;
            }
            let mut starts_item = false;
            while let Some((rows, item)) = items.next_if(|(rows, _)| rows.start <= row) {
                if rows.start == row {
                    open_items.retain(|(last_row, _)| *last_row >= row);
                    open_items.push((rows.end, item.depth));
                    if row >= skip_to {
                        starts_item = true;
                        plan.indentations.push(Indentation {
                            range: item.marker.clone(),
                            depth: item.depth,
                            mark: Some(item.mark.clone()),
                        });
                    }
                }
            }
            open_items.retain(|(last_row, _)| *last_row >= row);
            let depth = open_items.last().map_or(0, |(_, depth)| *depth);
            if row < skip_to {
                continue;
            }

            while blocks
                .next_if(|block| rows_of(&block.range).end < row)
                .is_some()
            {}
            let block = blocks.next_if(|block| rows_of(&block.range).start <= row);
            let is_heading =
                block.is_some_and(|block| matches!(block.kind, BlockRenderKind::Heading { .. }));
            if block.is_none() {
                if text.trim().is_empty() {
                    blank_rows.append(&mut hidden_rows);
                    blank_rows.push(row);
                    is_line_above = false;
                    continue;
                }
                let end = start + text.len();
                let hidden = hidden.get(hidden.partition_point(|hidden| hidden.end < end));
                if hidden.is_some_and(|hidden| hidden.start <= start) {
                    hidden_rows.push(row);
                    continue;
                }
            }

            if let Some(block) = block
                && is_comment(block, snapshot)
            {
                let nothing = Inset {
                    is_nothing: true,
                    ..Inset::default()
                };
                plan.insets
                    .insert(block.range.start.to_offset(snapshot).0, nothing);
                is_line_above = false;
                skip_to = rows_of(&block.range).end + 1;
                continue;
            }

            hidden_rows.clear();
            let part = match block {
                Some(block) => part_of(&block.kind, block, snapshot),
                None if starts_item => Part::Item { is_start: true },
                None if depth > 0 => Part::Item { is_start: false },
                None => Part::Paragraph,
            };
            // The next line of the same paragraph.
            let goes_on = is_line_above
                && block.is_none()
                && !starts_item
                && (!has_pictures || joined_rows.contains(&row));
            let step_room = step_rooms.get(&row);
            let room = if goes_on || (is_body && above.is_none()) {
                0.0
            } else {
                let room = step_room.and_then(|room| room.apart).unwrap_or_else(|| {
                    room_between(
                        above
                            .map(|(part, _)| part)
                            .or(excerpt.map(|_| Part::Paragraph)),
                        part,
                        !blank_rows.is_empty(),
                        &measures,
                    )
                });
                measures.in_rows(room)
            };
            let mut room_on_line = step_room.map_or(0.0, |room| measures.in_rows(room.above));
            let is_text = block.is_none() || is_heading;
            let mut inset = Inset {
                depth,
                ..Inset::default()
            };
            let mut blank_rows = blank_rows.drain(..);
            if let Some(blank_row) = blank_rows.next() {
                plan.blank_lines.push((line(blank_row), room.max(NO_ROOM)));
                plan.blank_lines
                    .extend(blank_rows.map(|row| (line(row), NO_ROOM)));
            } else if room > 0.0 {
                match above {
                    _ if is_text => room_on_line += room,
                    Some((_, Some(text_row))) => plan.spaces.push((
                        line(text_row),
                        RowSpace {
                            above: 0.0,
                            below: room,
                        },
                    )),
                    _ => inset.above = room,
                }
            }
            if room_on_line > 0.0 {
                let space = RowSpace {
                    above: room_on_line,
                    below: 0.0,
                };
                plan.spaces.push((line(row), space));
            }

            if block.is_none() && !starts_item && depth > 0 && !joined_rows.contains(&row) {
                let indentation = text.len() - text.trim_start().len();
                if indentation > 0 {
                    plan.indentations.push(Indentation {
                        range: snapshot.anchor_before(Point::new(row, 0))
                            ..snapshot.anchor_after(Point::new(row, indentation as u32)),
                        depth,
                        mark: None,
                    });
                }
            }

            let pictures = pictures.get(&row).map_or(&[][..], Vec::as_slice);
            has_pictures = !pictures.is_empty() || (goes_on && has_pictures);
            // Without anything else, the line has no height of its own.
            let is_line_empty = !pictures.is_empty()
                && !goes_on
                && !starts_item
                && !joined_rows.contains(&(row + 1))
                && is_blank_beside(text, start, pictures);
            if is_line_empty {
                plan.blank_lines.push((line(row), NO_ROOM));
            }
            for (index, picture) in pictures.iter().enumerate() {
                let room = room_between(Some(part), Part::Block, false, &measures);
                let is_first = index == 0 && is_line_empty;
                let inset = Inset {
                    above: if is_first {
                        0.0
                    } else {
                        measures.in_rows(room)
                    },
                    depth,
                    ..Inset::default()
                };
                plan.insets.insert(picture.start, inset);
            }

            above = Some(if has_pictures {
                (Part::Block, None)
            } else {
                (part, is_text.then_some(row))
            });
            is_line_above = block.is_none();
            if let Some(block) = block
                && !is_heading
            {
                plan.insets
                    .insert(block.range.start.to_offset(snapshot).0, inset);
                skip_to = rows_of(&block.range).end + 1;
            }
        }
        plan.blank_lines
            .extend(blank_rows.into_iter().map(|row| (line(row), NO_ROOM)));
        plan
    }

    /// The marks and the indentation of lists, in boxes as wide as they stand in.
    pub(crate) fn conceal(
        &self,
        concealments: &mut Vec<Concealment>,
        editor: &WeakEntity<Editor>,
        cx: &App,
    ) {
        concealments.extend(self.indentations.iter().map(|indentation| {
            let spaces = indentation_spaces(indentation.depth, cx);
            let (placeholder, content_key): (FoldPlaceholder, u64) =
                marks::placeholder(indentation.mark.clone(), spaces, editor.clone());
            Concealment {
                range: indentation.range.clone(),
                placeholder,
                content_key,
            }
        }));
    }

    pub(crate) fn apply(self, editor: &mut Editor, cx: &mut Context<Editor>) {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let mut heights: Vec<(f32, Vec<Range<Anchor>>)> = Vec::new();
        for (range, height) in self.blank_lines {
            match heights.iter_mut().find(|(known, _)| *known == height) {
                Some((_, ranges)) => ranges.push(range),
                None => heights.push((height, vec![range])),
            }
        }
        heights.truncate(LAST_GAP - FIRST_GAP);
        let gap_keys = heights.len();
        let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
            return;
        };
        let unused = gap_keys..std::mem::replace(&mut addon.reading.page.gap_keys, gap_keys);
        addon.reading.page.insets = addon
            .applied_blocks
            .iter()
            .filter_map(|block| {
                let start = block.range.start.to_offset(&snapshot).0;
                Some((block.block_id, *self.insets.get(&start)?))
            })
            .collect();
        for index in unused {
            editor.clear_highlights(HighlightKey::MarkdownLivePreview(FIRST_GAP + index), cx);
        }
        let styles = heights
            .into_iter()
            .enumerate()
            .map(|(index, (line_height, ranges))| {
                let style = LineStyle {
                    font_scale: 1.0,
                    line_height,
                };
                (
                    HighlightKey::MarkdownLivePreview(FIRST_GAP + index),
                    ranges,
                    style,
                )
            })
            .collect::<Vec<_>>();
        editor.display_map.update(cx, |display_map, cx| {
            display_map.style_line_sets(styles, cx);
        });
        editor.set_row_spaces(self.spaces, cx);
    }
}

/// Whether the line at `start` has nothing but `pictures`.
fn is_blank_beside(line: &str, start: usize, pictures: &[Range<usize>]) -> bool {
    line.char_indices().all(|(index, character)| {
        let offset = start + index;
        character.is_whitespace() || pictures.iter().any(|picture| picture.contains(&offset))
    })
}

fn is_comment(block: &crate::markers::BlockMarker, snapshot: &MultiBufferSnapshot) -> bool {
    if !matches!(block.kind, BlockRenderKind::Markdown) {
        return false;
    }
    let text: String = snapshot.text_for_range(block.range.clone()).collect();
    text.trim()
        .strip_prefix("<!--")
        .and_then(|text| text.strip_suffix("-->"))
        .is_some_and(|comment| !comment.contains("-->"))
}

fn part_of(
    kind: &BlockRenderKind,
    block: &crate::markers::BlockMarker,
    snapshot: &MultiBufferSnapshot,
) -> Part {
    match kind {
        BlockRenderKind::Heading { .. } | BlockRenderKind::References { .. } => Part::Heading,
        BlockRenderKind::Math { .. } => Part::Formula,
        BlockRenderKind::Table(_) => Part::Table,
        BlockRenderKind::Rule => Part::Rule,
        BlockRenderKind::Callout { .. }
        | BlockRenderKind::Embed { .. }
        | BlockRenderKind::Frontmatter => Part::Box,
        BlockRenderKind::Markdown => {
            // A heading underlined with `===` or `---` is drawn as a block.
            let end = block.range.end.to_point(snapshot);
            let last_line: String = snapshot
                .text_for_range(Point::new(end.row, 0)..end)
                .collect();
            let last_line = last_line.trim();
            let is_underline = !last_line.is_empty()
                && (last_line.bytes().all(|byte| byte == b'=')
                    || last_line.bytes().all(|byte| byte == b'-'));
            if is_underline {
                Part::Heading
            } else {
                Part::Block
            }
        }
        BlockRenderKind::Quote
        | BlockRenderKind::Image { .. }
        | BlockRenderKind::Svg
        | BlockRenderKind::PdfPage { .. }
        | BlockRenderKind::SliderPage(_) => Part::Block,
    }
}

/// How far text inside `depth` list items stands in, in spaces of the page's font. The rows a line
/// is wrapped to can only stand in by whole spaces.
fn indentation_spaces(depth: usize, cx: &App) -> usize {
    let measures = Measures::new(cx);
    let space = space_width(measures.text_size(), cx);
    (measures.list_indent(depth) / space).round().max(2.0) as usize
}

pub(crate) fn space_width(font_size: Pixels, cx: &App) -> Pixels {
    let text_system = cx.text_system();
    let font_id = text_system.resolve_font(&Look::Reading.font(cx));
    text_system.layout_width(font_id, font_size, ' ')
}

/// Draws a block of the note, on a page being read with its room and as far in as the list it is
/// in.
pub(crate) fn draw_block(
    render: &RenderBlock,
    editor: &WeakEntity<Editor>,
    indent_columns: u32,
    block_cx: &mut BlockContext,
) -> AnyElement {
    let inset = editor.upgrade().and_then(|editor| {
        let reading = &editor
            .read(block_cx.app)
            .addon::<LivePreviewAddon>()?
            .reading;
        let inset = match block_cx.block_id {
            BlockId::Custom(id) => reading.page.insets.get(&id).copied(),
            _ => None,
        };
        reading.on.then(|| inset.unwrap_or_default())
    });
    if inset.is_some_and(|inset| inset.is_nothing) {
        return div().into_any_element();
    }
    let max_width = if column::current(editor, block_cx.app).is_some() {
        let end_of_column = TextRoom::of(0, block_cx).right();
        block_cx.max_width.min(end_of_column)
    } else {
        block_cx.max_width
    };
    let text_size = Look::Reading.text_size(block_cx.app);
    let mut margins: EditorMargins = *block_cx.margins;
    if let Some(inset) = inset {
        let spaces = if inset.depth > 0 {
            indentation_spaces(inset.depth, block_cx.app)
        } else {
            0
        };
        // The block adds the indentation of its source.
        margins.gutter.margin += space_width(text_size, block_cx.app) * spaces as f32
            - block_cx.em_width * indent_columns as f32;
    }
    let mut inner = BlockContext {
        window: &mut *block_cx.window,
        app: &mut *block_cx.app,
        anchor_x: block_cx.anchor_x,
        max_width,
        margins: &margins,
        em_width: block_cx.em_width,
        line_height: block_cx.line_height,
        block_id: block_cx.block_id,
        height: block_cx.height,
        selected: block_cx.selected,
        editor_style: block_cx.editor_style,
        indent_guide_padding: block_cx.indent_guide_padding,
    };
    let child = render(&mut inner);
    // Within the room above, and at the indentation of the page.
    let child = crate::page::placed_block(editor, indent_columns, child, &inner);
    let Some(inset) = inset else {
        return child;
    };
    let look = Look::Reading;
    div()
        .pt(block_cx.line_height * inset.above)
        .font(look.font(block_cx.app))
        .text_size(text_size)
        .line_height(relative(look.line_height(block_cx.app)))
        .child(child)
        .into_any_element()
}
