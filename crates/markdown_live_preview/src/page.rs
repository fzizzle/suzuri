//! What a note is made of, and where on screen each of it is.
//!
//! A frame only records where the note's widgets are drawn. Everything else is
//! worked out when something is asked for: finding a thing reads the whole
//! note, while [`bounds_of`] looks only at what is on screen.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use collections::HashMap;
use editor::{
    DisplayPoint, DrawnText, DrawnWords, Editor,
    display_map::{BlockContext, BlockId, CustomBlockId, DisplayRow, ToDisplayPoint as _},
};
use gpui::{
    AnyElement, App, Bounds, Edges, ElementId, Entity, EntityId, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, LayoutId, Pixels, Point, SharedString, Styled as _,
    WeakEntity, Window, canvas, point, px, size,
};
use math_render::{Redrawn, RowPlace};
use multi_buffer::{
    Anchor, MultiBufferOffset, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use parking_lot::Mutex;
use text::Bias;

use crate::{
    LivePreviewAddon,
    blocks::AppliedBlock,
    callout_block::{CalloutParent, toggle_callout},
    callout_text::{
        CalloutSyntax, callout_body, plain_quote_body, quarto_callout_body, quote_line_prefix_len,
    },
    formulas::{MATH_LAYOUT_EM, MathCache, MathEntry},
    markers::{BlockMarker, BlockRenderKind},
    note_files,
    pictures::IMAGE_BORDER,
    property_card::parse_frontmatter_properties,
    reading::{
        self, chosen_row, is_reading, marks_result, measures::Measures, page::background,
        selected_on_page,
    },
    sheet::{list_marker, pieces},
    tables::cell_math_ranges,
    title_press,
};

/// The highest line that is left out at the foot of a page rather than cut, by the height of the
/// page.
const MOST_LEFT_OUT: f32 = 0.2;

/// Something in a note that can be talked about and pointed at. It keeps to its
/// text when the note is edited, and what is typed right at its start or end
/// joins it, blank lines and new paragraphs too. A paragraph or a row that
/// should stay the only one is found again after an edit with
/// [`thing_containing`] on `range.start..range.start`.
#[derive(Clone, Debug)]
pub struct Thing {
    /// Where it is written in the note, without the blank lines around it.
    pub range: Range<Anchor>,
    pub kind: ThingKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThingKind {
    /// A paragraph, a list item with what is nested under it, or several of
    /// these in a row.
    Text,
    Heading,
    /// A formula on lines of its own.
    Formula,
    /// One row of such a formula, counted from 0 and without the empty ones.
    /// The number is from when it was found: rows added above do not change it.
    FormulaRow {
        index: usize,
    },
    Picture,
    Table,
    Other,
}

impl Thing {
    /// Whether both are the same place in the note. One of them may have been
    /// found before an edit and the other after it.
    pub fn is_same(&self, other: &Thing, snapshot: &MultiBufferSnapshot) -> bool {
        let is_same_kind = match (self.kind, other.kind) {
            (ThingKind::FormulaRow { .. }, ThingKind::FormulaRow { .. }) => true,
            (kind, other_kind) => kind == other_kind,
        };
        if !is_same_kind
            || self.range.start.to_offset(snapshot) != other.range.start.to_offset(snapshot)
        {
            return false;
        }
        let end = self.range.end.to_offset(snapshot);
        let other_end = other.range.end.to_offset(snapshot);
        // A space typed at the end belongs to a thing found before that.
        snapshot
            .text_for_range(end.min(other_end)..end.max(other_end))
            .all(|text| text.trim().is_empty())
    }
}

/// What is drawn at a position in the window, or `None` between two things.
pub fn thing_at(editor: &Entity<Editor>, position: Point<Pixels>, cx: &App) -> Option<Thing> {
    let page = Page::new(editor, cx)?;
    if !page.drawn.as_ref()?.bounds().contains(&position) {
        return None;
    }
    page.thing_at(position)
}

/// What is drawn nearest to a height in the window. A derivation is one thing
/// here, because a height that nobody chose does not mean one of its rows.
pub fn thing_nearest(editor: &Entity<Editor>, window_y: Pixels, cx: &App) -> Option<Thing> {
    let page = Page::new(editor, cx)?;
    page.things_on_screen()
        .into_iter()
        .filter_map(|thing| {
            let bounds = page.visible_bounds(&thing)?;
            let distance = (bounds.top() - window_y)
                .max(window_y - bounds.bottom())
                .max(px(0.));
            // The reason beside a formula is as near as that is.
            let book = &page.addon.reading.book;
            let is_reason = thing.kind == ThingKind::Text
                && book.is_beside_formula(&thing.range.start, &page.snapshot);
            Some((thing, distance, is_reason))
        })
        .min_by_key(|(_, distance, is_reason)| (*distance, *is_reason))
        .map(|(thing, _, _)| thing)
}

/// All that was drawn, each with the part of it that is in sight. A derivation is there row by row.
pub fn things_on_page(editor: &Entity<Editor>, cx: &App) -> Vec<(Thing, Bounds<Pixels>)> {
    let Some(page) = Page::new(editor, cx) else {
        return Vec::new();
    };
    let things = page.things_on_screen().into_iter();
    things
        .filter_map(|thing| {
            let bounds = page.visible_bounds(&thing)?;
            Some((thing, bounds))
        })
        .chain(page.rules())
        .collect()
}

/// What the reader is at: the selected picture, else the table with the
/// selected cell, else what the cursor is in or the selection covers. A note
/// that is read shows no cursor, so there it is the chosen row, or what is selected
/// or was just found. `None` when that is not on screen.
pub fn thing_of_attention(editor: &Entity<Editor>, cx: &mut App) -> Option<Thing> {
    if let Some(row) = chosen_row(editor.read(cx))
        && bounds_of(editor, row, cx).is_some()
    {
        return Some(row.clone());
    }
    let selected = editor.update(cx, |editor, cx| selected_on_page(editor, cx));
    let page = Page::new(editor, cx)?;
    if is_reading(editor.read(cx)) && selected.is_none() && !marks_result(editor.read(cx)) {
        return None;
    }
    let addon = page.addon;
    let picture = addon.selected_image.as_ref();
    let table = addon
        .open_cell()
        .map(|cell| &cell.cell_range)
        .or_else(|| crate::keys::table(editor.read(cx)).map(|(range, _)| range));
    let selection = match selected {
        Some(range) => {
            page.snapshot.anchor_after(range.start)..page.snapshot.anchor_before(range.end)
        }
        None => editor.read(cx).selections.newest_anchor().range(),
    };
    // What was selected may have been deleted since.
    [
        (picture, Some(ThingKind::Picture)),
        (table, Some(ThingKind::Table)),
        (Some(&selection), None),
    ]
    .into_iter()
    .find_map(|(range, kind)| {
        let thing = page.containing(page.offsets(range?))?;
        let is_expected = kind.is_none_or(|kind| kind == thing.kind);
        (is_expected && page.visible_bounds(&thing).is_some()).then_some(thing)
    })
}

/// The last paragraph above the sheet, the one being attended to, or the one at reading height.
pub fn evening_line(editor: &Entity<Editor>, cx: &mut App) -> Option<Thing> {
    // The evening shows one line over all else, and what covers a part of the note keeps the keys.
    if crate::page_layer::is_partly_off_page(editor.read(cx)) {
        return None;
    }
    evening_line_as_drawn(editor, cx)
}

/// The same for the evening itself, which can already have the page. Inside
/// [`PageLayer::draw`](crate::PageLayer::draw) it is about that frame.
pub fn evening_line_as_drawn(editor: &Entity<Editor>, cx: &mut App) -> Option<Thing> {
    let attention = thing_of_attention(editor, cx);
    let note = editor.read(cx);
    let page = Page::new(editor, cx)?;
    if let Some(sheet) = &page.addon.sheet {
        return page.last_line_before(sheet.from.to_offset(&page.snapshot).0);
    }

    let head = note.selections.newest_anchor().head();
    let offset = head.to_offset(&page.snapshot).0;
    // Not what the edge covers.
    let attention = attention.filter(|thing| {
        page.visible_bounds(thing)
            .zip(page.seen())
            .is_some_and(|(bounds, seen)| bounds.intersects(&seen))
    });
    if let Some(thing) = attention.or_else(|| {
        (!is_reading(note))
            .then(|| page.containing(offset..offset))
            .flatten()
    }) {
        let range = page.offsets(&thing.range);
        let at = offset.clamp(range.start, range.end);
        return Some(page.paragraph(thing, at, None));
    }

    let bounds = page.drawn.as_ref()?.bounds();
    let eye = bounds.top() + bounds.size.height * 0.455;
    let Some(thing) = thing_nearest(editor, eye, cx) else {
        return Some(page.thing(offset..offset, ThingKind::Text));
    };
    let bounds = page.visible_bounds(&thing)?;
    let y = eye.clamp(bounds.top(), bounds.bottom() - px(0.5));
    let offset = thing.range.start.to_offset(&page.snapshot).0;
    Some(page.paragraph(thing, offset, Some(y)))
}

/// The paragraph at a saved source position, using the current layout of the note.
pub fn evening_line_at(editor: &Entity<Editor>, at: Anchor, cx: &App) -> Option<Thing> {
    let page = Page::new(editor, cx)?;
    if page.is_covered(&at) || crate::page_layer::is_partly_off_page(editor.read(cx)) {
        return None;
    }
    let offset = at.to_offset(&page.snapshot).0;
    let thing = if page.block_around(&(offset..offset)).is_some() {
        page.containing(offset..offset)?
    } else {
        let row = at.to_point(&page.snapshot).row;
        let edge = |column| text::Point::new(row, column).to_offset(&page.snapshot).0;
        let start = edge(0);
        let end = edge(page.snapshot.line_len(MultiBufferRow(row)));
        page.thing(start..end, ThingKind::Text)
    };
    Some(page.paragraph(thing, offset, None))
}

/// Like `bounds_of`, with the whole drawn formula kept when a row was chosen, and down to the end of
/// a text even when that is below the page.
pub fn evening_line_bounds(
    editor: &Entity<Editor>,
    line: &Thing,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let page = Page::new(editor, cx)?;
    let line = page.whole_formula(line.clone());
    if let Some(mut bounds) = page.visible_bounds_with(&line, true) {
        if line.kind == ThingKind::Text
            && let Some(bottom) = page.bottom_of_text(&line)
        {
            bounds.size.height = bounds.size.height.max(bottom - bounds.top());
        }
        return Some(bounds);
    }
    if !page.offsets(&line.range).is_empty() {
        return None;
    }
    let drawn = page.drawn.as_ref()?;
    let row = line.range.start.to_display_point(drawn.snapshot()).row();
    let mut bounds = drawn.row_bounds(row)?.intersect(&drawn.bounds());
    bounds.size.width = px(1.);
    Some(bounds)
}

/// Where the paragraph around `at` ends, in the note and in the window. `None` when that is no
/// text, as in a heading or in a formula that is open.
pub(crate) fn end_of_paragraph(
    editor: &Entity<Editor>,
    at: Anchor,
    cx: &App,
) -> Option<(Anchor, Pixels)> {
    let page = Page::new(editor, cx)?;
    let at = at.to_offset(&page.snapshot).0;
    let text = page.containing(at..at)?;
    if text.kind != ThingKind::Text {
        return None;
    }
    let text = page.paragraph(text, at, None);
    Some((text.range.end, page.bottom_of_text(&text)?))
}

/// The editor that draws what is at `at`, and that place in it. What is written in a callout has an
/// editor of its own, and only there the lines below a place can be moved.
pub fn drawn_in(editor: &Entity<Editor>, at: Anchor, cx: &App) -> (Entity<Editor>, Anchor) {
    let inside = Page::new(editor, cx).and_then(|page| {
        let offset = at.to_offset(&page.snapshot).0;
        let place = page.thing(offset..offset, ThingKind::Text);
        let (body, inside) = page.in_body(&place)?;
        Some((body.page.drawn_by?.upgrade()?, inside.range.start))
    });
    match inside {
        Some((body, at)) => drawn_in(&body, at, cx),
        None => (editor.clone(), at),
    }
}

/// Does what a click at `position` does in the note if the title of a callout is there, for a layer
/// that has the clicks of the page. `None` if there is no title that opens or closes one.
pub fn toggle_callout_at(
    editor: &Entity<Editor>,
    position: Point<Pixels>,
    window: &Window,
    cx: &mut App,
) -> Option<()> {
    let page = Page::new(editor, cx)?;
    let is_there = |place: &BlockPlace| place.whole.is_some_and(|it| it.contains(&position));
    let (block, _) = page.drawn_blocks().find(|(_, place)| is_there(place))?;
    if let Some(Body { page: body, .. }) = page.body_around(&page.offsets(&block.range))
        && body.drawn.as_ref()?.bounds().top() <= position.y
    {
        return toggle_callout_at(&body.drawn_by?.upgrade()?, position, window, cx);
    }
    if !matches!(block.kind, BlockRenderKind::Callout { collapse, .. } if collapse.is_some()) {
        return None;
    }
    let (range, collapsed) = (block.range.clone(), block.collapsed);
    toggle_callout(&editor.downgrade(), &range, collapsed, window, cx);
    Some(())
}

/// A step of a derivation set like a book, as it was drawn last.
#[derive(Clone, Copy, Debug)]
pub struct BookStep {
    /// Its reason and its formula.
    pub bounds: Bounds<Pixels>,
    /// Where the next thing on the page begins, if it is on the page.
    pub next_top: Option<Pixels>,
    /// In its formula: room that is opened in the page under this is under all of the step.
    pub formula: Anchor,
}

/// The step of a book that `line` belongs to, if it is one.
pub fn book_step(editor: &Entity<Editor>, line: &Thing, cx: &App) -> Option<BookStep> {
    let page = Page::new(editor, cx)?;
    let line = page.whole_formula(line.clone());
    let book = &page.addon.reading.book;
    let (reason, formula) = book.step_around(&line.range.start, &page.snapshot)?;
    let (bounds, formula_end) = page.step_bounds(&reason, formula)?;
    let after = MultiBufferOffset(formula_end).to_point(&page.snapshot).row + 1;
    let next_top = (after..=page.snapshot.max_row().0)
        .filter(|row| !page.snapshot.is_line_blank(MultiBufferRow(*row)))
        // Some lines show nothing.
        .take(8)
        .find_map(|row| {
            let start = text::Point::new(row, 0).to_offset(&page.snapshot).0;
            let end = text::Point::new(row, page.snapshot.line_len(MultiBufferRow(row)))
                .to_offset(&page.snapshot)
                .0;
            let thing = page.containing(start..end)?;
            // The formula of a step can be drawn higher than its reason.
            let step = book
                .step_around(&thing.range.start, &page.snapshot)
                .and_then(|(reason, formula)| page.step_bounds(&reason, formula));
            let next = step.map(|(bounds, _)| bounds);
            Some(next.or_else(|| page.visible_bounds(&thing))?.top())
        });
    Some(BookStep {
        bounds,
        next_top: next_top.map(|top| top.max(bounds.bottom())),
        formula,
    })
}

/// The smallest thing that holds all of `range`, or the things it runs over as
/// one. It need not be on screen, but of a callout that is out of sight or open
/// as text only the paragraphs are told apart, and a collapsed one is one
/// thing. `None` for what the sheet covers.
pub fn thing_containing(editor: &Entity<Editor>, range: Range<Anchor>, cx: &App) -> Option<Thing> {
    let page = Page::new(editor, cx)?;
    page.containing(page.offsets(&range))
}

/// Where a thing is drawn in the window, cut off at the edges of the text area and
/// at a question pinned to the top of it.
/// `None` when it is not drawn. This is cheap enough for every frame, and
/// inside [`PageLayer::draw`](crate::PageLayer::draw) it is about that frame.
pub fn bounds_of(editor: &Entity<Editor>, thing: &Thing, cx: &App) -> Option<Bounds<Pixels>> {
    Page::new(editor, cx)?.visible_bounds(thing)
}

/// A formula on lines of its own, where it was drawn last, for a layer that draws it again in
/// pieces.
#[derive(Clone, Debug)]
pub struct FormulaOnPage {
    /// The whole of it in the note, fences and all.
    pub range: Range<Anchor>,
    /// The LaTeX it was typeset from.
    pub source: SharedString,
    /// The LaTeX of the note.
    pub written: SharedString,
    /// Where that is in `source`, when a derivation that is set like a page of a book has the
    /// formula cut into rows or without its box.
    pub redrawn: Option<Arc<Redrawn>>,
    /// Its picture, with what of it is out of sight. The picture is `width_em` by `height_em`,
    /// and was typeset at `typeset_em` units to the em.
    pub picture: Bounds<Pixels>,
    pub width_em: f32,
    pub height_em: f32,
    pub typeset_em: f32,
    /// Where its rows are in the picture, when it has several that can be told apart. They are the
    /// rows of the note: one that was cut only on the page is still one.
    pub rows: Arc<[RowPlace]>,
    /// How many of those rows the sheet leaves showing.
    pub rows_shown: usize,
    /// What is behind it: the page, or the fill of the callout it is in.
    pub paper: Hsla,
    /// The part of the window in which the note is seen.
    pub seen: Bounds<Pixels>,
}

/// A box of its own colour behind a part of a page, such as that of a callout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TintedBox {
    pub bounds: Bounds<Pixels>,
    /// As it looks, not as it is laid over the page.
    pub color: Hsla,
    pub corner: Pixels,
}

/// The formulas on lines of their own that were drawn last, those in callouts and quotes too, in
/// the order of the note. Like [`bounds_of`] this looks only at what is on screen.
pub fn formulas_on_page(editor: &Entity<Editor>, cx: &App) -> Vec<FormulaOnPage> {
    let Some(page) = Page::new(editor, cx) else {
        return Vec::new();
    };
    let Some(seen) = page.seen() else {
        return Vec::new();
    };
    let mut formulas = page.formulas(&editor.downgrade(), seen);
    formulas.sort_by(|a, b| a.range.start.cmp(&b.range.start, &page.snapshot));
    formulas
}

/// An SVG shown as a picture on lines of its own, where it was drawn last, for a layer that
/// draws a part of it again on top.
#[derive(Clone, Debug)]
pub struct FigureOnPage {
    pub file: Arc<Path>,
    /// The picture itself, with what of it is out of sight.
    pub picture: Bounds<Pixels>,
    /// The part of the window in which the note is seen.
    pub seen: Bounds<Pixels>,
}

/// The figures that were drawn last, those in callouts and quotes too. Photos are not among them.
pub fn figures_on_page(editor: &Entity<Editor>, cx: &App) -> Vec<FigureOnPage> {
    let Some(page) = Page::new(editor, cx) else {
        return Vec::new();
    };
    let Some(seen) = page.seen() else {
        return Vec::new();
    };
    page.figures(seen)
}

/// Words of a note on one row of the page, where they were drawn last, for a layer that paints
/// them once more in another colour.
#[derive(Clone, Debug)]
pub struct TextOnPage {
    pub words: DrawnWords,
    /// What is behind them: the page, or the fill of the callout they are in.
    pub paper: Hsla,
}

/// What is written in `range`, row by row, in a callout or a quote too. What a widget stands in
/// for is left out, and so are the rows out of sight.
pub fn text_on_page(editor: &Entity<Editor>, range: &Range<Anchor>, cx: &App) -> Vec<TextOnPage> {
    let Some(page) = Page::new(editor, cx) else {
        return Vec::new();
    };
    let Some(seen) = page.seen() else {
        return Vec::new();
    };
    let mut rows = page.text(&editor.downgrade(), range);
    rows.retain(|row| {
        let bounds = row.words.bounds;
        bounds.bottom() > seen.top() && bounds.top() < seen.bottom()
    });
    rows
}

/// The part of the window in which the note is seen: without what a question at its top, a bar at
/// its foot and the covers of other screens hide.
pub fn page_in_sight(editor: &Entity<Editor>, cx: &App) -> Option<Bounds<Pixels>> {
    Page::new(editor, cx)?.seen()
}

/// How far above `y`, a height in the window, the line begins that a page ending there would cut:
/// a line of text, a row of a table or of a formula, also in a callout. `None` where it would cut
/// no line, and where so much would have to be left out that it is better cut: a figure, or a
/// formula that takes a good part of the page.
pub fn line_cut_at(editor: &Entity<Editor>, y: Pixels, cx: &App) -> Option<Pixels> {
    let page = Page::new(editor, cx)?;
    let line = page.line_at(y)?;
    let most = page.drawn.as_ref()?.bounds().size.height * MOST_LEFT_OUT;
    let is_cut = line.start < y - px(1.) && y + px(1.) < line.end;
    (is_cut && line.end - line.start <= most).then(|| y - line.start)
}

/// Where the last thing written in `range` ends, from the top of the window and without the space
/// under it. `None` when that was not drawn.
pub fn drawn_end(editor: &Entity<Editor>, range: &Range<Anchor>, cx: &App) -> Option<Pixels> {
    let page = Page::new(editor, cx)?;
    page.end_of(page.without_space(page.offsets(range)).end)
}

/// The tinted boxes that were drawn last, an outer one before those in it. Where other screens
/// cover the page, only what is in sight of them.
pub fn tinted_boxes(editor: &Entity<Editor>, cx: &App) -> Vec<TintedBox> {
    let Some(addon) = editor.read(cx).addon::<LivePreviewAddon>() else {
        return Vec::new();
    };
    let mut boxes = addon.places.lock().drawn.boxes.clone();
    if reading::covered(addon) != [px(0.); 2]
        && let Some(seen) = page_in_sight(editor, cx)
    {
        boxes.retain_mut(|tinted| {
            tinted.bounds = tinted.bounds.intersect(&seen);
            tinted.bounds.size.height > px(0.) && tinted.bounds.size.width > px(0.)
        });
    }
    boxes
}

/// Goes into a tinted box, over all of it, and records where the box is drawn. `editor` draws the
/// box, and `fill` is what the box lays over what is behind it.
pub(crate) fn tinted_box(
    editor: &WeakEntity<Editor>,
    fill: Hsla,
    corner: Pixels,
    cx: &App,
) -> Option<AnyElement> {
    let places = editor
        .upgrade()?
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .places
        .clone();
    let color = background(editor, cx).blend(fill);
    let record = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| {
        places.lock().drawing.boxes.push(TintedBox {
            bounds,
            color,
            corner,
        });
    };
    let place = canvas(record, |_, _, _, _| {}).absolute().inset_0();
    Some(place.into_any_element())
}

/// Where the widgets of a note were drawn.
#[derive(Default)]
pub(crate) struct Places {
    /// The frame that is being drawn.
    drawing: FramePlaces,
    /// The last whole one. Clicks and commands come between frames.
    drawn: FramePlaces,
}

impl Places {
    #[cfg(test)]
    pub(crate) fn block_counts(&self) -> (usize, usize) {
        (self.drawing.blocks.len(), self.drawn.blocks.len())
    }
}

/// Has every look-up from here on be about the frame that is being drawn. Call
/// it once in each, when all of the note's widgets have their places.
pub(crate) fn finish_frame(editor: &Entity<Editor>, cx: &App) {
    let Some(addon) = editor.read(cx).addon::<LivePreviewAddon>() else {
        return;
    };
    let mut places = addon.places.lock();
    let places = &mut *places;
    std::mem::swap(&mut places.drawing, &mut places.drawn);
    places.drawing.blocks.clear();
    places.drawing.table_rows.clear();
    places.drawing.bodies.clear();
    places.drawing.boxes.clear();
}

#[derive(Default)]
struct FramePlaces {
    /// By the editor that draws the block, which has ids of its own.
    blocks: HashMap<(EntityId, CustomBlockId), BlockPlace>,
    /// From the top of the window, by the block of the table and the number of
    /// the row, of which the header is the first.
    table_rows: HashMap<(EntityId, CustomBlockId, usize), Range<Pixels>>,
    /// The editors that draw the text of the callouts, quotes and embeds on
    /// screen, by the editor that each of them is in. A page asks for its own
    /// alone, so that it never reads itself, which can be in an update. Nothing
    /// may ask for the page of an outer editor while one of its bodies is.
    bodies: HashMap<EntityId, Vec<WeakEntity<Editor>>>,
    boxes: Vec<TintedBox>,
}

#[derive(Clone, Copy, Default)]
struct BlockPlace {
    /// From where the block's text starts, so without the gutter.
    whole: Option<Bounds<Pixels>>,
    /// The formula, picture or table in it, without the space around it.
    ink: Option<Bounds<Pixels>>,
    /// The ink is a formula with an open row, as wide as the text and with other heights.
    has_open_row: bool,
}

enum Part {
    Whole {
        /// From the left of the block to where its text starts.
        text_left: Pixels,
    },
    Ink {
        /// What of the element is around the thing itself.
        around: Edges<Pixels>,
    },
    OpenRow,
    /// The active field itself has no index.
    Table {
        index: Option<usize>,
        editor: WeakEntity<Editor>,
    },
}

/// Records where a block is drawn.
pub(crate) fn placed_block(
    editor: &WeakEntity<Editor>,
    indent_columns: u32,
    child: AnyElement,
    block: &BlockContext,
) -> AnyElement {
    let text_left = block.margins.gutter.full_width() + block.em_width * indent_columns as f32;
    let part = Part::Whole { text_left };
    placed(editor, part, child, block.block_id, block.app)
}

/// Records that the body of a callout, a quote or an embed is drawn in `outer`.
pub(crate) fn record_body(places: &Mutex<Places>, outer: EntityId, body: &Entity<Editor>) {
    let mut places = places.lock();
    let bodies = places.drawing.bodies.entry(outer).or_default();
    bodies.push(body.downgrade());
}

/// The editors that drew the text of callouts, quotes and embedded notes last, by the editor that
/// each was drawn in.
pub(crate) fn drawn_bodies(note: &Editor) -> HashMap<EntityId, Vec<WeakEntity<Editor>>> {
    note.addon::<LivePreviewAddon>()
        .map(|addon| addon.places.lock().drawn.bodies.clone())
        .unwrap_or_default()
}

/// Whether `body` is on the page of the note that `addon` is of, or of one of its bodies. Any other
/// still says where it was when it was drawn last.
pub(crate) fn is_drawn(addon: &LivePreviewAddon, body: &Entity<Editor>) -> bool {
    let places = addon.places.lock();
    let mut bodies = places.drawn.bodies.values().flatten();
    bodies.any(|drawn| drawn.entity_id() == body.entity_id())
}

/// Records where the formula, picture or table of a block is drawn, which can
/// begin further in than the text.
pub(crate) fn placed_ink(
    editor: &WeakEntity<Editor>,
    child: AnyElement,
    block_id: BlockId,
    cx: &App,
) -> AnyElement {
    placed_ink_within(editor, Edges::default(), child, block_id, cx)
}

/// The same for a formula while a row of it is open.
pub(crate) fn placed_open_row(
    editor: &WeakEntity<Editor>,
    child: AnyElement,
    block_id: BlockId,
    cx: &App,
) -> AnyElement {
    placed(editor, Part::OpenRow, child, block_id, cx)
}

/// The same, for an element that has handles or buttons `around` that.
pub(crate) fn placed_ink_within(
    editor: &WeakEntity<Editor>,
    around: Edges<Pixels>,
    child: AnyElement,
    block_id: BlockId,
    cx: &App,
) -> AnyElement {
    placed(editor, Part::Ink { around }, child, block_id, cx)
}

/// Goes into a row of a table or of the properties, over all of it, and records
/// where the row is drawn. The header of a table is the first one.
pub(crate) fn table_row_place(
    editor: &WeakEntity<Editor>,
    index: usize,
    block_id: BlockId,
    cx: &App,
) -> Option<AnyElement> {
    let part = Part::Table {
        index: Some(index),
        editor: editor.clone(),
    };
    let child = gpui::div().absolute().inset_0().into_any_element();
    Some(placed(editor, part, child, block_id, cx))
}

/// Give the editor its own measured bounds. A single cell can be much
/// shorter than another cell in its row.
pub(super) fn placed_field(
    editor: &WeakEntity<Editor>,
    field: Entity<Editor>,
    block: &BlockContext,
) -> AnyElement {
    let part = Part::Table {
        index: None,
        editor: editor.clone(),
    };
    placed(
        editor,
        part,
        field.into_any_element(),
        block.block_id,
        block.app,
    )
}

/// Where a row of a table was drawn last, from the top of the window.
pub(crate) fn drawn_table_row(
    editor: EntityId,
    addon: &LivePreviewAddon,
    table: CustomBlockId,
    index: usize,
) -> Option<Range<Pixels>> {
    let places = addon.places.lock();
    places
        .drawn
        .table_rows
        .get(&(editor, table, index))
        .cloned()
}

/// Where a block was drawn last.
pub(crate) fn drawn_block(
    editor: EntityId,
    addon: &LivePreviewAddon,
    block: CustomBlockId,
) -> Option<Bounds<Pixels>> {
    let places = addon.places.lock();
    places.drawn.blocks.get(&(editor, block))?.whole
}

/// The start or the end of the line that a widget draws at the height `y` of the window, or of the
/// one nearest to it.
pub(crate) fn end_of_line(
    editor_id: EntityId,
    editor: &Editor,
    widget: &AppliedBlock,
    y: Pixels,
    is_start: bool,
    cx: &App,
) -> Option<text::Point> {
    Some(Page::of(editor_id, editor, cx)?.end_of_line(widget, y, is_start))
}

/// Where the text of a callout or a quote was drawn last, which has an editor of its own.
pub(crate) fn drawn_body(
    editor_id: EntityId,
    editor: &Editor,
    widget: &AppliedBlock,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let page = Page::of(editor_id, editor, cx)?;
    let body = page.body_around(&page.offsets(&widget.range))?;
    Some(body.page.drawn?.bounds())
}

/// Where the formula, picture or table of a block was drawn last.
pub(crate) fn drawn_ink(
    editor: EntityId,
    addon: &LivePreviewAddon,
    block: CustomBlockId,
) -> Option<Bounds<Pixels>> {
    let places = addon.places.lock();
    places.drawn.blocks.get(&(editor, block))?.ink
}

/// Where the row of a formula with the text at `position` was drawn last, from the top of the
/// window, or all of the formula when it has no rows to tell apart.
pub(crate) fn drawn_formula_row(
    editor_id: EntityId,
    editor: &Editor,
    formula: &AppliedBlock,
    position: text::Point,
    cx: &App,
) -> Option<Range<Pixels>> {
    let page = Page::of(editor_id, editor, cx)?;
    let place = page.place(formula)?;
    let offset = position.to_offset(&page.snapshot).0;
    let row = page
        .formula_rows(formula)
        .and_then(|rows| rows.at(offset, place.ink?));
    // The block of a formula that is beside its reason is only what is below that.
    let book = &page.addon.reading.book;
    let is_beside = book.beside(&formula.range.start, &page.snapshot).is_some();
    let whole = if is_beside { place.ink } else { place.whole };
    let bounds = row.or(whole)?;
    Some(bounds.top()..bounds.bottom())
}

fn placed(
    editor: &WeakEntity<Editor>,
    part: Part,
    child: AnyElement,
    block_id: BlockId,
    cx: &App,
) -> AnyElement {
    let places = editor.upgrade().and_then(|editor| {
        let addon = editor.read(cx).addon::<LivePreviewAddon>()?;
        Some(addon.places.clone())
    });
    let (Some(places), BlockId::Custom(block_id)) = (places, block_id) else {
        return child;
    };
    Placed {
        places,
        key: (editor.entity_id(), block_id),
        part,
        child,
    }
    .into_any_element()
}

/// Draws its child as if it were not there.
struct Placed {
    places: Arc<Mutex<Places>>,
    key: (EntityId, CustomBlockId),
    part: Part,
    child: AnyElement,
}

impl gpui::Element for Placed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout = self.child.request_layout(window, cx);
        if let Part::Table { index, editor } = &self.part
            && let Some(editor) = editor.upgrade()
            && editor.read(cx).is_measuring_ahead()
            && let Some(addon) = editor.read(cx).addon::<LivePreviewAddon>()
        {
            addon.heights.table.borrow_mut().push((*index, layout));
        }
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        mut bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        {
            let mut places = self.places.lock();
            let place = places.drawing.blocks.entry(self.key).or_default();
            match self.part {
                Part::Table { index, .. } => {
                    if let Some(index) = index {
                        places.drawing.table_rows.insert(
                            (self.key.0, self.key.1, index),
                            bounds.top()..bounds.bottom(),
                        );
                    }
                }
                Part::Whole { text_left } => {
                    bounds.origin.x += text_left;
                    bounds.size.width = (bounds.size.width - text_left).max(px(0.));
                    place.whole = Some(bounds);
                }
                Part::Ink { around } => {
                    bounds.origin += point(around.left, around.top);
                    bounds.size.width -= around.left + around.right;
                    bounds.size.height -= around.top + around.bottom;
                    place.ink = Some(bounds);
                }
                Part::OpenRow => {
                    place.ink = Some(bounds);
                    place.has_open_row = true;
                }
            }
        }
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// The same row as in the drawing, relative to the measured block.
pub(crate) fn measured_formula_row(
    addon: &LivePreviewAddon,
    block: &AppliedBlock,
    position: text::Point,
    snapshot: &MultiBufferSnapshot,
    height: Pixels,
    cx: &App,
) -> Range<Pixels> {
    let Some(rows) = FormulaRows::of(block, snapshot, cx) else {
        return px(0.)..height;
    };
    let ink = addon.heights.formula_ink(
        block.block_id,
        height,
        rows.width_em,
        rows.height_em,
        rows.numbers,
    );
    ink.and_then(|ink| rows.at(position.to_offset(snapshot).0, ink))
        .map_or(px(0.)..height, |bounds| bounds.top()..bounds.bottom())
}

/// A row of a formula, in the note and in the drawing.
struct FormulaRow {
    range: Range<usize>,
    /// From the top left of the formula.
    place: RowPlace,
}

/// The rows of a formula, with what they are measured in.
struct FormulaRows {
    rows: Vec<FormulaRow>,
    /// How many of them the sheet leaves showing.
    shown: usize,
    width_em: f32,
    height_em: f32,
    numbers: Option<math_render::NumbersPlace>,
}

impl FormulaRows {
    fn of(applied: &AppliedBlock, snapshot: &MultiBufferSnapshot, cx: &App) -> Option<Self> {
        let BlockRenderKind::Math { source } = &applied.kind else {
            return None;
        };
        let key = applied.math_keys.first()?;
        let Some(MathEntry::Ready {
            rows,
            width_em,
            height_em,
            numbers,
            ..
        }) = cx.try_global::<MathCache>()?.entries.get(key)
        else {
            return None;
        };
        let source_start =
            applied.range.start.to_offset(snapshot).0 + applied.source.find(source.as_str())?;
        let starts = math_render::row_starts(source);
        if starts.len() < 2 || starts.len() != rows.len() {
            return None;
        }
        // Rows are only told where theirs is the only environment, so the last
        // one to close is it.
        let ends = starts
            .iter()
            .skip(1)
            .copied()
            .chain([source.rfind(r"\end").unwrap_or(source.len())]);
        let rows = starts
            .iter()
            .zip(ends)
            .zip(rows.iter())
            .map(|((start, end), place)| {
                let written = source.get(*start..end).unwrap_or_default().trim_end();
                let start = source_start + start;
                FormulaRow {
                    range: start..start + written.len(),
                    place: *place,
                }
            })
            .collect::<Vec<_>>();
        Some(Self {
            shown: rows.len(),
            rows,
            width_em: *width_em,
            height_em: *height_em,
            numbers: *numbers,
        })
    }

    fn at(&self, offset: usize, ink: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        self.bounds(
            self.rows
                .iter()
                .rposition(|row| row.range.start <= offset)?,
            ink,
        )
    }

    fn bounds(&self, index: usize, ink: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        self.rows
            .get(..self.shown)?
            .get(index)
            .map(|row| self.bounds_of(row, ink))
    }

    /// Also of one that the sheet covers.
    fn bounds_of(&self, row: &FormulaRow, ink: Bounds<Pixels>) -> Bounds<Pixels> {
        let place = row.place;
        let em = ink.size.width / self.width_em.max(0.01);
        let left = em * place.left_em;
        Bounds::new(
            ink.origin + point(left, em * place.top_em),
            size(
                (ink.size.width - left).max(px(0.)),
                em * (place.bottom_em - place.top_em),
            ),
        )
    }
}

/// A row of a formula, as something in the note.
struct RowOfFormula {
    row: Thing,
    /// Unless the formula is out of sight.
    bounds: Option<Bounds<Pixels>>,
    /// Whether the sheet leaves it showing.
    is_shown: bool,
}

/// Where the line beside a row that can be chosen has its place.
pub(crate) struct RowLinePlace {
    /// What is in sight of the row. A text begins where its column does.
    pub row: Bounds<Pixels>,
    pub page_left: Pixels,
    /// Where the reason ends that stands before a formula.
    pub reason_right: Option<Pixels>,
}

/// An editor's text with its widgets, as it is now and as it was drawn last.
pub(crate) struct Page<'a> {
    editor_id: EntityId,
    addon: &'a LivePreviewAddon,
    snapshot: MultiBufferSnapshot,
    drawn: Option<DrawnText>,
    /// Known for the body of a callout or a quote.
    drawn_by: Option<WeakEntity<Editor>>,
    cx: &'a App,
}

impl<'a> Page<'a> {
    fn new(editor: &Entity<Editor>, cx: &'a App) -> Option<Self> {
        Self::of(editor.entity_id(), editor.read(cx), cx)
    }

    /// For an editor that is being updated, which cannot be read through its entity.
    pub(crate) fn of(editor_id: EntityId, editor: &'a Editor, cx: &'a App) -> Option<Self> {
        Some(Self {
            editor_id,
            addon: editor.addon::<LivePreviewAddon>()?,
            snapshot: editor.buffer().read(cx).snapshot(cx),
            drawn: editor.drawn_text(),
            drawn_by: None,
            cx,
        })
    }

    fn offsets(&self, range: &Range<Anchor>) -> Range<usize> {
        range.start.to_offset(&self.snapshot).0..range.end.to_offset(&self.snapshot).0
    }

    fn thing(&self, range: Range<usize>, kind: ThingKind) -> Thing {
        Thing {
            range: self.snapshot.anchor_before(MultiBufferOffset(range.start))
                ..self.snapshot.anchor_after(MultiBufferOffset(range.end)),
            kind,
        }
    }

    fn source(&self, range: Range<usize>) -> String {
        self.snapshot
            .text_for_range(MultiBufferOffset(range.start)..MultiBufferOffset(range.end))
            .collect()
    }

    fn is_covered(&self, start: &Anchor) -> bool {
        self.addon
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.covers(start, &self.snapshot))
    }

    fn markers(&self) -> &'a [BlockMarker] {
        self.addon
            .markers
            .as_ref()
            .map_or(&[], |markers| &markers.blocks)
    }

    /// The block that holds all of `range`, or the smaller of two that meet where it is empty. The
    /// blocks are in the order of the note and none lies in another, so only the last two that
    /// start before it can: no walk over all of them.
    fn block_around(&self, range: &Range<usize>) -> Option<(&'a BlockMarker, Range<usize>)> {
        let markers = self.markers();
        let end = markers.partition_point(|marker| {
            marker.range.start.to_offset(&self.snapshot).0 <= range.start
        });
        markers[end.saturating_sub(2)..end]
            .iter()
            .map(|marker| (marker, self.offsets(&marker.range)))
            .filter(|(_, block)| range.end <= block.end)
            .min_by_key(|(_, block)| block.len())
    }

    /// What the note is split into, each with the blank lines after it, and
    /// where its text is.
    fn pieces(&self) -> Vec<(Range<usize>, Range<usize>)> {
        let text = self.snapshot.text();
        let blocks = self
            .markers()
            .iter()
            .map(|marker| self.offsets(&marker.range))
            .collect::<Vec<_>>();
        let mut pieces = pieces(&text, &blocks);
        // The sheet has frontmatter go with what is under it.
        if let Some(first) = pieces.first_mut()
            && let Some(marker) = self.markers().first()
            && matches!(marker.kind, BlockRenderKind::Frontmatter)
            && let Some(frontmatter) = blocks.first()
            && first.contains(&frontmatter.end)
        {
            first.start = frontmatter.end;
            pieces.insert(0, frontmatter.clone());
        }
        pieces
            .into_iter()
            .filter_map(|piece| {
                let written = text.get(piece.clone())?;
                let start = piece.end - written.trim_start().len();
                let end = piece.start + written.trim_end().len();
                (start < end).then_some((piece, start..end))
            })
            .collect()
    }

    /// The smallest thing that holds all of `range`.
    fn containing(&self, range: Range<usize>) -> Option<Thing> {
        self.thing_around(range)
            .filter(|thing| !self.is_covered(&thing.range.start))
    }

    fn thing_around(&self, range: Range<usize>) -> Option<Thing> {
        let range = self.without_space(range);
        if let Some((marker, block)) = self.block_around(&range) {
            if let Some(thing) = self
                .body_around(&block)
                .and_then(|body| body.thing_outside(body.page.containing(body.range(&range)?)?))
            {
                return Some(thing);
            }
            let rows = self
                .applied_block(marker)
                .and_then(|applied| self.formula_rows(applied));
            if let Some(rows) = rows
                && let Some(index) = row_around(&range, &rows.rows)
            {
                return (index < rows.shown)
                    .then(|| self.thing(rows.rows[index].range.clone(), row_kind(index)));
            }
            // The title and what closes a callout are none of its paragraphs.
            let paragraphs = self.paragraphs_inside(marker, &block);
            if let (Some((first, _)), Some((_, last))) = (paragraphs.first(), paragraphs.last())
                && first.start <= range.start
                && (range.is_empty() || range.end <= last.end)
                && let Some(text) = run_over(&paragraphs, &range)
            {
                return Some(self.thing(text, ThingKind::Text));
            }
            return Some(self.thing(block, kind_of(&marker.kind)));
        }

        let covered_from = self
            .addon
            .sheet
            .as_ref()
            .map_or(self.snapshot.len().0, |sheet| {
                sheet.from.to_offset(&self.snapshot).0
            });
        let text = run_over(&self.pieces(), &(range.start..range.end.min(covered_from)))?;
        Some(self.thing(text, ThingKind::Text))
    }

    /// The paragraphs of a callout or quote as they are written in the note,
    /// each from the start of its first line, and where its text is. None for a
    /// collapsed one, which shows only its title.
    fn paragraphs_inside(
        &self,
        marker: &BlockMarker,
        block: &Range<usize>,
    ) -> Vec<(Range<usize>, Range<usize>)> {
        if !matches!(
            marker.kind,
            BlockRenderKind::Quote | BlockRenderKind::Callout { .. }
        ) || self
            .applied_block(marker)
            .is_some_and(|applied| applied.collapsed)
        {
            return Vec::new();
        }
        let source = self.source(block.clone());
        let (first_row, body) = match &marker.kind {
            BlockRenderKind::Callout {
                syntax: CalloutSyntax::QuartoDiv { title_from_heading },
                ..
            } => quarto_callout_body(&source, *title_from_heading),
            BlockRenderKind::Callout { .. } => (1, callout_body(&source)),
            _ => plain_quote_body(&source, marker.indent_columns),
        };
        let first_row = MultiBufferOffset(block.start).to_point(&self.snapshot).row + first_row;

        let mut paragraphs: Vec<(Range<usize>, Range<usize>)> = Vec::new();
        let mut after_blank = true;
        for (row, line) in (first_row..).zip(body.lines()) {
            if line.trim().is_empty() {
                after_blank = true;
                continue;
            }
            let row_start = text::Point::new(row, 0).to_offset(&self.snapshot).0;
            let row_end = row_start + self.snapshot.line_len(MultiBufferRow(row)) as usize;
            let end = row_end - (line.len() - line.trim_end().len());
            match paragraphs.last_mut().filter(|_| !after_blank) {
                Some((piece, text)) => {
                    piece.end = end;
                    text.end = end;
                }
                None => {
                    let start = row_end - line.trim_start().len();
                    paragraphs.push((row_start..end, start..end));
                }
            }
            after_blank = false;
        }
        paragraphs
    }

    /// A range without the space around it. An empty one goes to the text after
    /// it on its line, because the indentation of a row belongs to that row.
    fn without_space(&self, range: Range<usize>) -> Range<usize> {
        let text = self.source(range.clone());
        let written = text.trim();
        if !written.is_empty() {
            let start = range.end - text.trim_start().len();
            return start..start + written.len();
        }
        let space = self
            .snapshot
            .chars_at(MultiBufferOffset(range.start))
            .take_while(|character| matches!(character, ' ' | '\t'))
            .count();
        range.start + space..range.start + space
    }

    fn applied_block(&self, marker: &BlockMarker) -> Option<&'a AppliedBlock> {
        let block = self.offsets(&marker.range);
        self.addon
            .applied_blocks
            .iter()
            .find(|applied| applied.kind == marker.kind && self.offsets(&applied.range) == block)
    }

    /// The rows of a derivation that is drawn with all of them, or `None` for
    /// anything else.
    fn formula_rows(&self, applied: &AppliedBlock) -> Option<FormulaRows> {
        if applied.held || self.place(applied).is_some_and(|place| place.has_open_row) {
            return None;
        }
        let mut rows = FormulaRows::of(applied, &self.snapshot, self.cx)?;
        if let Some(shown) = self
            .addon
            .sheet
            .as_ref()
            .filter(|sheet| {
                sheet.from.to_offset(&self.snapshot) == applied.range.end.to_offset(&self.snapshot)
            })
            .and_then(|sheet| sheet.shown_rows)
        {
            rows.shown = shown;
        }
        Some(rows)
    }

    /// See [`text_on_page`]. `editor` draws this page.
    fn text(&self, editor: &WeakEntity<Editor>, range: &Range<Anchor>) -> Vec<TextOnPage> {
        if self.is_covered(&range.start) {
            return Vec::new();
        }
        let offsets = self.offsets(range);
        let body = self.drawn_bodies().find(|body| {
            let block = self.offsets(&body.parent.range);
            block.start <= offsets.start && offsets.end <= block.end
        });
        if let Some(body) = body {
            let inside = body.range(&offsets).zip(body.page.drawn_by.clone());
            return inside.map_or_else(Vec::new, |(range, drawn_by)| {
                let range = body.page.thing(range, ThingKind::Text).range;
                body.page.text(&drawn_by, &range)
            });
        }
        let Some(drawn) = &self.drawn else {
            return Vec::new();
        };
        let snapshot = drawn.snapshot();
        let buffer = snapshot.buffer_snapshot();
        // Text typed since is not drawn yet.
        if !range.start.is_valid(buffer) || !range.end.is_valid(buffer) {
            return Vec::new();
        }
        let start = range.start.to_offset(buffer).to_display_point(snapshot);
        let end = range.end.to_offset(buffer).to_display_point(snapshot);
        let paper = background(editor, self.cx);
        drawn
            .words(start..end)
            .into_iter()
            .map(|words| TextOnPage { words, paper })
            .collect()
    }

    /// The text area without what a question at its top, a bar at its foot and the covers of other
    /// screens hide.
    fn seen(&self) -> Option<Bounds<Pixels>> {
        let mut seen = self.drawn.as_ref()?.bounds();
        let [above, below] = reading::covered(self.addon);
        let top = self.addon.question_strip.covered().max(above);
        let top = top.min(seen.size.height);
        seen.origin.y += top;
        seen.size.height -= top;
        let foot = self.addon.covered_foot.get() + below;
        seen.size.height -= foot.min(seen.size.height);
        Some(seen)
    }

    fn figures(&self, seen: Bounds<Pixels>) -> Vec<FigureOnPage> {
        let mut figures = self
            .drawn_blocks()
            .filter_map(|(applied, place)| {
                let BlockRenderKind::Image { .. } = &applied.kind else {
                    return None;
                };
                if applied.held || self.is_covered(&applied.range.start) {
                    return None;
                }
                let Some(note_files::Lookup::Found(file)) = &applied.image_file else {
                    return None;
                };
                let is_figure = file
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"));
                // Inside the frame that is there for a selected picture.
                let around = place.ink?;
                is_figure.then(|| FigureOnPage {
                    file: file.as_path().into(),
                    picture: Bounds::from_corners(
                        around.origin + point(IMAGE_BORDER, IMAGE_BORDER),
                        around.bottom_right() - point(IMAGE_BORDER, IMAGE_BORDER),
                    ),
                    seen,
                })
            })
            .collect::<Vec<_>>();
        for body in self.drawn_bodies() {
            figures.extend(body.page.figures(seen));
        }
        figures
    }

    /// See [`formulas_on_page`]. `editor` draws this page.
    fn formulas(&self, editor: &WeakEntity<Editor>, seen: Bounds<Pixels>) -> Vec<FormulaOnPage> {
        let paper = background(editor, self.cx);
        let mut formulas = self
            .drawn_blocks()
            .filter_map(|(applied, place)| {
                let BlockRenderKind::Math { source: written } = &applied.kind else {
                    return None;
                };
                if applied.held || self.is_covered(&applied.range.start) {
                    return None;
                }
                let key = applied.math_keys.first()?;
                let Some(MathEntry::Ready {
                    width_em,
                    height_em,
                    rows,
                    ..
                }) = self.cx.try_global::<MathCache>()?.entries.get(key)
                else {
                    return None;
                };
                let redrawn = self
                    .addon
                    .reading
                    .book
                    .drawn(&applied.range.start, &self.snapshot)
                    .filter(|redrawn| redrawn.source == key.source)
                    .cloned();
                let is_one_row = math_render::row_count(written) < 2;
                let rows = if redrawn.is_some() && is_one_row {
                    Arc::default()
                } else {
                    rows.clone()
                };
                let rows_shown = self
                    .formula_rows(applied)
                    .map_or(rows.len(), |rows| rows.shown);
                Some(FormulaOnPage {
                    range: applied.range.clone(),
                    source: key.source.clone(),
                    written: written.clone().into(),
                    redrawn,
                    picture: place.ink?,
                    width_em: *width_em,
                    height_em: *height_em,
                    typeset_em: MATH_LAYOUT_EM,
                    rows,
                    rows_shown,
                    paper,
                    seen,
                })
            })
            .collect::<Vec<_>>();
        for body in self.drawn_bodies() {
            let Some(drawn_by) = body.page.drawn_by.clone() else {
                continue;
            };
            formulas.extend(body.page.formulas(&drawn_by, seen).into_iter().filter_map(
                |mut formula| {
                    let thing = body.thing_outside(Thing {
                        range: formula.range,
                        kind: ThingKind::Formula,
                    })?;
                    formula.range = thing.range;
                    Some(formula)
                },
            ));
        }
        formulas
    }

    /// See [`end_of_line`].
    fn end_of_line(&self, applied: &AppliedBlock, y: Pixels, is_start: bool) -> text::Point {
        let place = self
            .body_around(&self.offsets(&applied.range))
            .and_then(|body| body.end_of_row(y, is_start));
        if let Some(place) = place {
            return place;
        }
        let row = self.row_in_widget(applied, y);
        let start = applied.range.start.to_point(&self.snapshot);
        // A letter before the marks of a callout, or between them and its title, would undo it.
        if is_start
            && row == start.row
            && matches!(applied.kind, BlockRenderKind::Callout { .. })
            && let Some(place) = before_title(&self.snapshot, &applied.range)
        {
            return place;
        }
        let line_len = self.snapshot.line_len(MultiBufferRow(row));
        if !is_start {
            return text::Point::new(row, line_len);
        }
        let line: String = self
            .snapshot
            .text_for_range(text::Point::new(row, 0)..text::Point::new(row, line_len))
            .collect();
        let first_sign = match &applied.kind {
            // A callout that has no place for a title.
            BlockRenderKind::Callout { .. } if row == start.row => line.len(),
            BlockRenderKind::Callout { .. } | BlockRenderKind::Quote => {
                quote_line_prefix_len(&line, applied.indent_columns)
            }
            _ => line.len() - line.trim_start().len(),
        };
        text::Point::new(row, first_sign as u32).max(start)
    }

    fn row_in_widget(&self, applied: &AppliedBlock, y: Pixels) -> u32 {
        let start = applied.range.start.to_point(&self.snapshot).row;
        let end = applied.range.end.to_point(&self.snapshot);
        let end = if end.column == 0 && end.row > start {
            end.row - 1
        } else {
            end.row
        };
        // A folded callout is its title alone.
        if applied.collapsed {
            return start;
        }
        // The two `$$` of a formula have lines of their own, and what is typed goes between them.
        let (first, last) = match applied.kind {
            BlockRenderKind::Math { .. } if end > start + 1 => (start + 1, end - 1),
            _ => (start, end),
        };
        let index = self.nearest_table_row(applied, y);
        let row = match &applied.kind {
            BlockRenderKind::Table(_) => index.map(|index| match index {
                0 => start,
                // Below the header is the line that is not drawn.
                _ => start + 1 + index as u32,
            }),
            BlockRenderKind::Frontmatter => index.and_then(|index| {
                let source = self.source(self.offsets(&applied.range));
                let property = parse_frontmatter_properties(&source)
                    .into_iter()
                    .nth(index)?;
                let before = &source[..property.value_span.start];
                Some(start + before.matches('\n').count() as u32)
            }),
            _ => None,
        };
        let row = row.or_else(|| {
            let whole = self.place(applied)?.whole?;
            let part = (y - whole.top()) / whole.size.height.max(px(1.));
            Some(first + (part.max(0.) * (last + 1 - first) as f32) as u32)
        });
        row.map_or(first, |row| row.clamp(first, last))
    }

    /// Which row of a table, or of the properties, is drawn nearest to a height.
    fn nearest_table_row(&self, applied: &AppliedBlock, y: Pixels) -> Option<usize> {
        let rows = (0..).map_while(|index| {
            drawn_table_row(self.editor_id, self.addon, applied.block_id, index)
        });
        let mut nearest = None;
        for (index, row) in rows.enumerate() {
            nearest = Some(index);
            if y < row.end {
                break;
            }
        }
        nearest
    }

    /// From where to where in the window the line goes that was drawn at the height `y`. A widget
    /// without lines counts as one, but a figure does not.
    pub(crate) fn line_at(&self, y: Pixels) -> Option<Range<Pixels>> {
        let rows = |bounds: Bounds<Pixels>| bounds.top()..bounds.bottom();
        let drawn = self.drawn.as_ref()?;
        if let Some(line) = drawn.row_at(y).and_then(|row| drawn.row_bounds(row)) {
            return Some(rows(line));
        }
        let (applied, place) = self.drawn_blocks().find(|(_, place)| {
            let bounds = place.whole.or(place.ink);
            bounds.is_some_and(|bounds| rows(bounds).contains(&y))
        })?;
        match &applied.kind {
            BlockRenderKind::Image { .. }
            | BlockRenderKind::Svg
            | BlockRenderKind::PdfPage { .. }
            | BlockRenderKind::SliderPage(_)
            | BlockRenderKind::Embed { .. } => None,
            BlockRenderKind::Table(_) | BlockRenderKind::Frontmatter => {
                let row = self.nearest_table_row(applied, y)?;
                drawn_table_row(self.editor_id, self.addon, applied.block_id, row)
            }
            BlockRenderKind::Math { .. } => {
                let ink = place.ink?;
                match self.formula_rows(applied) {
                    Some(formula) => (0..formula.shown)
                        .filter_map(|index| formula.bounds(index, ink))
                        .map(rows)
                        .find(|row| row.contains(&y)),
                    None => Some(rows(ink)),
                }
            }
            _ => {
                let whole = rows(place.whole?);
                let Some(body) = self.body_around(&self.offsets(&applied.range)) else {
                    return Some(whole);
                };
                let text = body.page.drawn.as_ref()?.bounds().top();
                // The title is above the body.
                if y < text {
                    return Some(whole.start..text);
                }
                body.page.line_at(y)
            }
        }
    }

    /// Where what is written at `offset` was drawn to end, from the top of the window.
    fn end_of(&self, offset: usize) -> Option<Pixels> {
        let holds = |range: &Range<Anchor>| {
            let range = self.offsets(range);
            range.start <= offset && offset <= range.end
        };
        let body = self.drawn_bodies().find(|body| holds(&body.parent.range));
        if let Some(body) = body {
            return body.page.end_of(body.range(&(offset..offset))?.end);
        }
        let widget = self
            .drawn_blocks()
            .find(|(applied, _)| holds(&applied.range));
        if let Some((_, place)) = widget {
            return Some(place.ink.or(place.whole)?.bottom());
        }
        let drawn = self.drawn.as_ref()?;
        let map = drawn.snapshot();
        let buffer = map.buffer_snapshot();
        let position = buffer.clip_offset(MultiBufferOffset(offset), Bias::Left);
        let row = position.to_display_point(map).row();
        Some(drawn.row_bounds(row)?.bottom())
    }

    fn place(&self, applied: &AppliedBlock) -> Option<BlockPlace> {
        self.addon
            .places
            .lock()
            .drawn
            .blocks
            .get(&(self.editor_id, applied.block_id))
            .copied()
    }

    /// The lines across the page that part the text.
    fn rules(&self) -> impl Iterator<Item = (Thing, Bounds<Pixels>)> {
        self.drawn_blocks().filter_map(|(applied, place)| {
            let is_rule = matches!(applied.kind, BlockRenderKind::Rule);
            let bounds = place.ink.or(place.whole).filter(|_| is_rule)?;
            let range = applied.range.clone();
            Some((
                Thing {
                    range,
                    kind: ThingKind::Other,
                },
                bounds,
            ))
        })
    }

    /// The widgets that were drawn, which are few, also in a long note.
    fn drawn_blocks(&self) -> impl Iterator<Item = (&'a AppliedBlock, BlockPlace)> {
        self.addon
            .applied_blocks
            .iter()
            .filter_map(|applied| Some((applied, self.place(applied)?)))
    }

    /// The whole PDFs of which something is in sight, from top to bottom.
    pub(crate) fn pdfs_in_sight(&self) -> Vec<PdfInSight> {
        let Some(seen) = self.seen() else {
            return Vec::new();
        };
        let own = self.drawn_blocks().filter_map(|(applied, place)| {
            if !matches!(
                applied.kind,
                BlockRenderKind::PdfPage {
                    whole_file: true,
                    ..
                }
            ) || self.is_covered(&applied.range.start)
            {
                return None;
            }
            let Some(note_files::Lookup::Found(path)) = &applied.image_file else {
                return None;
            };
            let ink = place.ink?;
            let visible_height = ink.intersect(&seen).size.height;
            (visible_height > px(0.5)).then(|| PdfInSight {
                path: path.clone(),
                hidden_above: seen.top() - ink.top(),
                visible_height,
            })
        });
        let inside = self
            .drawn_bodies()
            .flat_map(|body| body.page.pdfs_in_sight());
        own.chain(inside).collect()
    }

    /// The drawn body with the text of the callout or quote that is written in
    /// `block`. An embed has none, because its text is in no place of the note.
    fn body_around(&self, block: &Range<usize>) -> Option<Body<'a>> {
        self.drawn_bodies()
            .find(|body| self.offsets(&body.parent.range) == *block)
    }

    /// The callouts and quotes that are written in this page, as they were drawn.
    fn drawn_bodies(&self) -> impl Iterator<Item = Body<'a>> {
        let places = self.addon.places.lock();
        let bodies = places.drawn.bodies.get(&self.editor_id).cloned();
        drop(places);
        bodies.unwrap_or_default().into_iter().filter_map(|body| {
            let mut page = Page::new(&body.upgrade()?, self.cx)?;
            page.drawn_by = Some(body);
            let parent = page.addon.callout.as_ref()?;
            parent.edits_parent().then(|| Body {
                parent,
                parent_snapshot: self.snapshot.clone(),
                page,
            })
        })
    }

    /// The formula at a position in the window that is beside its reason, on rows of text.
    fn formula_beside_text(&self, position: Point<Pixels>) -> Option<&'a AppliedBlock> {
        let book = &self.addon.reading.book;
        self.drawn_blocks()
            .find(|(applied, place)| {
                place.ink.is_some_and(|ink| ink.contains(&position))
                    && book.beside(&applied.range.start, &self.snapshot).is_some()
            })
            .map(|(applied, _)| applied)
    }

    fn thing_at(&self, position: Point<Pixels>) -> Option<Thing> {
        let y = position.y;
        let drawn = self.drawn.as_ref()?;
        if let Some(formula) = self.formula_beside_text(position)
            && !self.is_covered(&formula.range.start)
        {
            let whole = || Some(self.thing(self.offsets(&formula.range), ThingKind::Formula));
            return self.formula_row_at(formula, y).unwrap_or_else(whole);
        }
        let row = drawn.row_at(y)?;
        let is_block = drawn.snapshot().is_block_line(row);
        let offset = self.offset_of_row(row)?;
        if !is_block {
            let line = MultiBufferOffset(offset).to_point(&self.snapshot).row;
            if self.snapshot.is_line_blank(MultiBufferRow(line))
                && self.block_around(&(offset..offset)).is_none()
            {
                return None;
            }
            return self.containing(offset..offset);
        }

        let (marker, block) = self.block_around(&(offset..offset))?;
        if self.is_covered(&marker.range.start) {
            return None;
        }
        if let Some(thing) = self
            .body_around(&block)
            .and_then(|body| body.thing_outside(body.page.thing_at(position)?))
        {
            return Some(thing);
        }
        let applied = self.applied_block(marker);
        applied
            .and_then(|applied| self.formula_row_at(applied, y))
            .unwrap_or_else(|| Some(self.thing(block, kind_of(&marker.kind))))
    }

    /// The row of a formula that is drawn at the height `y`, if it has rows to tell apart. There
    /// is nothing where the sheet covers it.
    fn formula_row_at(&self, applied: &AppliedBlock, y: Pixels) -> Option<Option<Thing>> {
        let ink = self.place(applied)?.ink?;
        let rows = self.formula_rows(applied)?;
        let em = ink.size.width / rows.width_em.max(0.01);
        let index = rows.rows.iter().position(|row| {
            let top = ink.top() + em * row.place.top_em;
            (top..ink.top() + em * row.place.bottom_em).contains(&y)
        })?;
        let row = &rows.rows[index];
        Some((index < rows.shown).then(|| self.thing(row.range.clone(), row_kind(index))))
    }

    /// Where the text of a display row starts in the note as it is now.
    fn offset_of_row(&self, row: DisplayRow) -> Option<usize> {
        let snapshot = self.drawn.as_ref()?.snapshot();
        // What is hidden in front of a line can be lines of its own, and those
        // of a widget all come to its first one.
        let bias = if snapshot.is_block_line(row) {
            Bias::Left
        } else {
            Bias::Right
        };
        let point = snapshot.display_point_to_point(DisplayPoint::new(row, 0), bias);
        // The note may have been edited since it was drawn.
        let anchor = snapshot.buffer_snapshot().anchor_after(point);
        Some(anchor.to_offset(&self.snapshot).0)
    }

    /// The things with a part in the rows that were drawn, but for the rules,
    /// which are nothing to talk about.
    fn things_on_screen(&self) -> Vec<Thing> {
        let Some(drawn) = &self.drawn else {
            return Vec::new();
        };
        let rows = drawn.visible_rows();
        let last_row =
            DisplayRow(rows.end.0.saturating_sub(1)).min(drawn.snapshot().max_point().row());
        let (Some(first), Some(last)) =
            (self.offset_of_row(rows.start), self.offset_of_row(last_row))
        else {
            return Vec::new();
        };
        self.pieces()
            .into_iter()
            .filter(|(_, text)| first <= text.end && text.start <= last)
            .flat_map(|(_, text)| {
                let Some((marker, block)) = self.block_around(&text) else {
                    return vec![self.thing(text, ThingKind::Text)];
                };
                if matches!(marker.kind, BlockRenderKind::Rule) {
                    return Vec::new();
                }
                let mut inside = self
                    .body_around(&block)
                    .into_iter()
                    .flat_map(|body| {
                        let things = body.page.things_on_screen();
                        things
                            .into_iter()
                            .filter_map(move |thing| body.thing_outside(thing))
                    })
                    .collect::<Vec<_>>();
                if inside.is_empty() {
                    inside = self
                        .paragraphs_inside(marker, &block)
                        .into_iter()
                        .map(|(_, text)| self.thing(text, ThingKind::Text))
                        .filter(|thing| self.visible_bounds(thing).is_some())
                        .collect();
                }
                // Its title may be all of it on screen.
                if inside.is_empty() {
                    vec![self.thing(block, kind_of(&marker.kind))]
                } else {
                    inside
                }
            })
            .filter(|thing| !self.is_covered(&thing.range.start))
            .collect()
    }

    /// The row that can be chosen at a position in the window: one of a formula, or a text with a
    /// formula in it. `None` beside the column.
    pub(crate) fn row_at(&self, position: Point<Pixels>) -> Option<Thing> {
        let drawn = self.drawn.as_ref()?;
        let left = drawn.text_left();
        let width = Measures::new(self.cx)
            .column()
            .text_width(drawn.bounds().size.width);
        if !(left..left + width).contains(&position.x) || !self.seen()?.contains(&position) {
            return None;
        }
        let thing = self.thing_at(position)?;
        if thing.kind != ThingKind::Formula {
            return self.can_be_chosen(&thing).then_some(thing);
        }
        // Between two of its rows, or in the space around it.
        let nearest = self
            .rows_of(&thing)
            .into_iter()
            .filter_map(|row| {
                let bounds = row.bounds?;
                let distance = (bounds.top() - position.y).max(position.y - bounds.bottom());
                Some((distance, row))
            })
            .min_by_key(|(distance, _)| *distance);
        match nearest {
            Some((_, nearest)) => nearest.is_shown.then_some(nearest.row),
            None => Some(thing),
        }
    }

    /// The row that can be chosen and holds this place of the note. It need not be on screen, but
    /// see [`thing_containing`].
    pub(crate) fn row_holding(&self, position: &Anchor) -> Option<Thing> {
        let offset = position.to_offset(&self.snapshot).0;
        let thing = self.containing(offset..offset)?;
        if thing.kind != ThingKind::Formula {
            return self.can_be_chosen(&thing).then_some(thing);
        }
        // Before the first of its rows.
        let first = self.rows_of(&thing).into_iter().next();
        Some(first.map_or(thing, |first| first.row))
    }

    fn can_be_chosen(&self, thing: &Thing) -> bool {
        match thing.kind {
            ThingKind::Formula | ThingKind::FormulaRow { .. } => true,
            ThingKind::Text => !cell_math_ranges(&self.text_of(thing)).is_empty(),
            _ => false,
        }
    }

    /// What is written in it, without the space around that.
    pub(crate) fn text_of(&self, thing: &Thing) -> String {
        self.source(self.offsets(&thing.range)).trim().to_string()
    }

    /// The rows of a formula if they can be told apart, also those that the sheet covers.
    fn rows_of(&self, formula: &Thing) -> Vec<RowOfFormula> {
        if let Some((body, formula)) = self.in_body(formula) {
            return body
                .page
                .rows_of(&formula)
                .into_iter()
                .filter_map(|row| {
                    Some(RowOfFormula {
                        row: body.thing_outside(row.row)?,
                        ..row
                    })
                })
                .collect();
        }
        let Some((applied, rows)) = self
            .formula_around(&formula.range)
            .and_then(|applied| Some((applied, self.formula_rows(applied)?)))
        else {
            return Vec::new();
        };
        let ink = self.place(applied).and_then(|place| place.ink);
        rows.rows
            .iter()
            .enumerate()
            .map(|(index, row)| RowOfFormula {
                row: self.thing(row.range.clone(), row_kind(index)),
                bounds: ink.map(|ink| rows.bounds_of(row, ink)),
                is_shown: index < rows.shown,
            })
            .collect()
    }

    /// The drawn formula that holds all of `range`.
    fn formula_around(&self, range: &Range<Anchor>) -> Option<&'a AppliedBlock> {
        let range = self.offsets(range);
        self.addon.applied_blocks.iter().find(|applied| {
            let block = self.offsets(&applied.range);
            matches!(applied.kind, BlockRenderKind::Math { .. })
                && block.start <= range.start
                && range.end <= block.end
        })
    }

    /// The drawn callout or quote that `thing` is a part of, and what it is there.
    fn in_body(&self, thing: &Thing) -> Option<(Body<'a>, Thing)> {
        let range = self.offsets(&thing.range);
        let body = self.drawn_bodies().find(|body| {
            let block = self.offsets(&body.parent.range);
            block.start <= range.start && range.end <= block.end && block != range
        })?;
        let inside = body.thing_inside(thing)?;
        Some((body, inside))
    }

    fn rows_on_screen(&self) -> impl Iterator<Item = (Thing, Bounds<Pixels>)> {
        self.things_on_screen()
            .into_iter()
            .flat_map(|thing| match thing.kind {
                ThingKind::Formula => self.shown_rows_of(thing),
                ThingKind::Text => {
                    let inside = self.formulas_in(&thing);
                    let inside = inside
                        .into_iter()
                        .flat_map(|thing| self.shown_rows_of(thing));
                    let own = self.can_be_chosen(&thing).then_some(thing);
                    own.into_iter().chain(inside).collect()
                }
                _ => Vec::new(),
            })
            .filter_map(|row| self.row_line_place(&row).map(|place| (row, place.row)))
    }

    pub(crate) fn study_row(&self) -> Option<Thing> {
        let middle = self.seen()?.center().y;
        self.rows_on_screen()
            .min_by_key(|(row, bounds)| {
                (
                    row.kind == ThingKind::Text,
                    (bounds.center().y - middle).abs(),
                )
            })
            .map(|(row, _)| row)
    }

    /// Without a starting point, take the first or last row in sight.
    pub(crate) fn next_row_on_screen(
        &self,
        position: Option<&Anchor>,
        forward: bool,
    ) -> Option<Thing> {
        let start_of = |thing: &Thing| thing.range.start.to_offset(&self.snapshot);
        let from = position.map(|position| position.to_offset(&self.snapshot));
        let rows = self.rows_on_screen().map(|(row, _)| row);
        if forward {
            rows.filter(|row| from.is_none_or(|from| start_of(row) > from))
                .min_by_key(start_of)
        } else {
            rows.filter(|row| from.is_none_or(|from| start_of(row) < from))
                .max_by_key(start_of)
        }
    }

    fn shown_rows_of(&self, formula: Thing) -> Vec<Thing> {
        let rows = self.rows_of(&formula);
        if rows.is_empty() {
            return vec![formula];
        }
        rows.into_iter()
            .filter(|row| row.is_shown)
            .map(|row| row.row)
            .collect()
    }

    /// The formulas on lines of their own that are a part of a text, as under an item of a list.
    fn formulas_in(&self, text: &Thing) -> Vec<Thing> {
        if let Some((body, text)) = self.in_body(text) {
            let inside = body.page.formulas_in(&text).into_iter();
            return inside
                .filter_map(|formula| body.thing_outside(formula))
                .collect();
        }
        let text = self.offsets(&text.range);
        self.markers()
            .iter()
            .filter(|marker| matches!(marker.kind, BlockRenderKind::Math { .. }))
            .map(|marker| self.offsets(&marker.range))
            .filter(|formula| text.start <= formula.start && formula.end <= text.end)
            .map(|formula| self.thing(formula, ThingKind::Formula))
            .filter(|formula| !self.is_covered(&formula.range.start))
            .collect()
    }

    /// Where the pointer can be on nothing but this row, if there is such a place.
    pub(crate) fn area_of_row(&self, row: &Thing) -> Option<Bounds<Pixels>> {
        let is_shared = row.kind == ThingKind::Text
            && (self.is_beside_formula(row) || !self.formulas_in(row).is_empty());
        if is_shared {
            return None;
        }
        Some(self.row_line_place(row)?.row)
    }

    fn is_beside_formula(&self, text: &Thing) -> bool {
        match self.in_body(text) {
            Some((body, text)) => body.page.is_beside_formula(&text),
            None => {
                let book = &self.addon.reading.book;
                book.is_beside_formula(&text.range.start, &self.snapshot)
            }
        }
    }

    /// `None` while nothing of the row is in sight.
    pub(crate) fn row_line_place(&self, row: &Thing) -> Option<RowLinePlace> {
        let seen = self.seen()?;
        let mut bounds = self.visible_bounds(row)?.intersect(&seen);
        if bounds.size.height <= px(0.5) {
            return None;
        }
        // The reason beside a formula has its line right beside it too, not beyond the formula.
        if row.kind == ThingKind::Text && !self.is_beside_formula(row) {
            let left = self.column_left(row)?;
            bounds.size.width = (bounds.right() - left).max(px(0.));
            bounds.origin.x = left;
        }
        Some(RowLinePlace {
            row: bounds,
            page_left: seen.left(),
            reason_right: self.reason_before(row, bounds),
        })
    }

    fn column_left(&self, text: &Thing) -> Option<Pixels> {
        match self.in_body(text) {
            Some((body, text)) => body.page.column_left(&text),
            None => Some(self.drawn.as_ref()?.text_left()),
        }
    }

    /// Where the reason at the left of a formula ends, at the height of `bounds`.
    fn reason_before(&self, row: &Thing, bounds: Bounds<Pixels>) -> Option<Pixels> {
        if row.kind == ThingKind::Text {
            return None;
        }
        if let Some((body, row)) = self.in_body(row) {
            return body.page.reason_before(&row, bounds);
        }
        let formula = self.formula_around(&row.range)?.range.start;
        let reason = self.addon.reading.book.beside(&formula, &self.snapshot)?;
        let reason = self.text_bounds(reason)?;
        let is_beside = reason.top() < bounds.bottom()
            && bounds.top() < reason.bottom()
            && reason.right() <= bounds.left();
        is_beside.then(|| reason.right())
    }

    /// From where to where a formula or a row of one is drawn, with what of it is out of sight.
    /// `None` for a text.
    pub(crate) fn height_of_formula(&self, row: &Thing) -> Option<Range<Pixels>> {
        if row.kind == ThingKind::Text {
            return None;
        }
        if let Some((body, row)) = self.in_body(row) {
            return body.page.height_of_formula(&row);
        }
        let bounds = match row.kind {
            ThingKind::FormulaRow { .. } => self.row_bounds(&row.range),
            _ => self.whole_bounds(&row.range),
        }?;
        Some(bounds.top()..bounds.bottom())
    }

    fn last_line_before(&self, end: usize) -> Option<Thing> {
        let (_, text) = self
            .pieces()
            .into_iter()
            .rev()
            .find(|(_, text)| text.start < end)?;
        if let Some((marker, block)) = self.block_around(&text) {
            if let Some(body) = self.body_around(&block)
                && let Some(line) = body.page.last_line_before(body.page.snapshot.len().0)
            {
                return body.thing_outside(line);
            }
            return Some(self.thing(block, kind_of(&marker.kind)));
        }

        let end = MultiBufferOffset(text.end.min(end));
        let last = self.snapshot.reversed_chars_at(end).next()?;
        let thing = self.thing(text, ThingKind::Text);
        Some(self.paragraph(thing, end.0 - last.len_utf8(), None))
    }

    /// Of a text, the paragraph with `at` in it, or with what is drawn at `y`. A list item can have
    /// formulas and items of its own inside it, and those are none of its paragraphs.
    fn paragraph(&self, thing: Thing, at: usize, y: Option<Pixels>) -> Thing {
        if thing.kind != ThingKind::Text {
            return thing;
        }
        let range = self.offsets(&thing.range);
        if let Some(body) = self.drawn_bodies().find(|body| {
            let outer = self.offsets(&body.parent.range);
            outer.start <= range.start && range.end <= outer.end && outer != range
        }) && let Some(inside) = body.thing_inside(&thing)
        {
            let at = body
                .range(&(at..at))
                .map_or_else(|| body.page.offsets(&inside.range).start, |at| at.start);
            return body
                .thing_outside(body.page.paragraph(inside, at, y))
                .unwrap_or(thing);
        }

        let at = y
            .and_then(|y| self.offset_of_row(self.drawn.as_ref()?.row_at(y)?))
            .unwrap_or(at)
            .clamp(range.start, range.end);
        let row_of = |offset| MultiBufferOffset(offset).to_point(&self.snapshot).row;
        let line = |row| {
            let end = text::Point::new(row, self.snapshot.line_len(MultiBufferRow(row)));
            text::Point::new(row, 0).to_offset(&self.snapshot).0..end.to_offset(&self.snapshot).0
        };
        let goes_on_at = |row| {
            let above = line(row - 1);
            let line = line(row);
            let is_text = |line: &Range<usize>| {
                !self.source(line.clone()).trim().is_empty() && self.block_around(line).is_none()
            };
            is_text(&above) && is_text(&line) && list_marker(&self.source(line)).is_none()
        };
        let mut first = row_of(at);
        // A formula in a list item is no text, and what is under it is opened in another way.
        let here = self.without_space(line(first));
        if let Some((_, block)) = self.block_around(&here)
            && block != range
            && range.start <= block.start
            && block.end <= range.end
            && let Some(inside) = self.containing(here)
        {
            return inside;
        }
        while first > row_of(range.start) && goes_on_at(first) {
            first -= 1;
        }
        let mut last = row_of(at);
        while last < row_of(range.end) && goes_on_at(last + 1) {
            last += 1;
        }
        let start = range.start.max(line(first).start);
        let end = range.end.min(line(last).end);
        if start < end {
            self.thing(start..end, ThingKind::Text)
        } else {
            thing
        }
    }

    /// Where a text ends in the window, also when that is below what is visible.
    fn bottom_of_text(&self, text: &Thing) -> Option<Pixels> {
        if let Some((body, inside)) = self.in_body(text) {
            return body.page.bottom_of_text(&inside);
        }
        let drawn = self.drawn.as_ref()?;
        let map = drawn.snapshot();
        let row = text.range.end.to_display_point(map).row();
        (!map.is_block_line(row)).then(|| drawn.height_of_row(row).end)
    }

    /// What a step of a book takes of the page, and where its formula ends in the note.
    fn step_bounds(
        &self,
        reason: &Range<Anchor>,
        formula: Anchor,
    ) -> Option<(Bounds<Pixels>, usize)> {
        let start = formula.to_offset(&self.snapshot).0;
        let block = self
            .markers()
            .iter()
            .map(|marker| self.offsets(&marker.range))
            .find(|block| block.start == start)?;
        let end = block.end;
        let parts = [
            self.thing(self.offsets(reason), ThingKind::Text),
            self.thing(block, ThingKind::Formula),
        ];
        let bounds = parts
            .iter()
            .filter_map(|part| self.visible_bounds(part))
            .reduce(|all, part| all.union(&part))?;
        Some((bounds, end))
    }

    fn whole_formula(&self, line: Thing) -> Thing {
        if !matches!(line.kind, ThingKind::FormulaRow { .. }) {
            return line;
        }
        let range = self.offsets(&line.range);
        if let Some(body) = self.drawn_bodies().find(|body| {
            let outer = self.offsets(&body.parent.range);
            outer.start <= range.start && range.end <= outer.end
        }) && let Some(inside) = body.thing_inside(&line)
            && let Some(whole) = body.thing_outside(body.page.whole_formula(inside))
        {
            return whole;
        }
        if let Some((marker, block)) = self.block_around(&range)
            && matches!(marker.kind, BlockRenderKind::Math { .. })
        {
            return self.thing(block, ThingKind::Formula);
        }
        line
    }

    pub(crate) fn visible_bounds(&self, thing: &Thing) -> Option<Bounds<Pixels>> {
        self.visible_bounds_with(thing, false)
    }

    fn visible_bounds_with(&self, thing: &Thing, with_list_mark: bool) -> Option<Bounds<Pixels>> {
        if self.is_covered(&thing.range.start) {
            return None;
        }
        let range = self.offsets(&thing.range);
        let body = self.drawn_bodies().find(|body| {
            let block = self.offsets(&body.parent.range);
            block.start <= range.start && range.end <= block.end && block != range
        });
        let bounds = match (body, thing.kind) {
            (Some(body), _) => body
                .page
                .visible_bounds_with(&body.thing_inside(thing)?, with_list_mark),
            (None, ThingKind::FormulaRow { .. }) => self.row_bounds(&thing.range),
            (None, ThingKind::Text) if with_list_mark => self
                .whole_bounds(&thing.range)
                .map(|bounds| self.with_list_mark(thing, bounds)),
            (None, _) => self.whole_bounds(&thing.range),
        }?;
        let mut seen = self.drawn.as_ref()?.bounds();
        let covered = self.addon.question_strip.covered().min(seen.size.height);
        seen.origin.y += covered;
        seen.size.height -= covered;
        let visible = bounds.intersect(&seen);
        // Scrolling goes by whole pixels, so what is just out of sight can
        // still reach a fraction of one into it.
        (visible.size.height > px(0.5) && visible.size.width > px(0.)).then_some(visible)
    }

    fn with_list_mark(&self, thing: &Thing, mut bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let Some(drawn) = &self.drawn else {
            return bounds;
        };
        let map = drawn.snapshot();
        if let Some(markers) = &self.addon.markers
            && thing.range.start.is_valid(map.buffer_snapshot())
            && let row = thing.range.start.to_display_point(map).row()
            && markers
                .list_items
                .binary_search_by_key(&row, |item| item.words_start().to_display_point(map).row())
                .is_ok()
        {
            // The reading-mode bullet is a placeholder in the row's leading space.
            let left = drawn.text_left().min(bounds.left());
            bounds.size.width = bounds.right() - left;
            bounds.origin.x = left;
        }
        bounds
    }

    /// The row where it is written if the formula is open, else in the drawing.
    /// Which one it is in the drawing is told by its text, as rows may have been
    /// added above it, or at its end.
    fn row_bounds(&self, range: &Range<Anchor>) -> Option<Bounds<Pixels>> {
        self.text_bounds(range).or_else(|| {
            let row = self.offsets(range);
            let (applied, place) = self.drawn_blocks().find(|(applied, _)| {
                let block = self.offsets(&applied.range);
                matches!(applied.kind, BlockRenderKind::Math { .. })
                    && block.start <= row.start
                    && row.end <= block.end
            })?;
            let rows = self.formula_rows(applied)?;
            let ink = place.ink?;
            rows.rows
                .iter()
                .enumerate()
                .filter(|(_, drawn)| drawn.range.start < row.end && row.start < drawn.range.end)
                .filter_map(|(index, _)| rows.bounds(index, ink))
                .reduce(|bounds, other| bounds.union(&other))
        })
    }

    /// All that is written in `range`, and all widgets that stand in for a part
    /// of it or under it.
    fn whole_bounds(&self, range: &Range<Anchor>) -> Option<Bounds<Pixels>> {
        let offsets = self.offsets(range);
        self.drawn_blocks()
            .filter(|(applied, _)| {
                let block = self.offsets(&applied.range);
                offsets.start <= block.start && block.end <= offsets.end
            })
            .filter_map(|(applied, place)| {
                let mut bounds = place.ink.or(place.whole)?;
                // What the sheet covers of a derivation leaves its space blank.
                if let Some(rows) = self.formula_rows(applied)
                    && rows.shown < rows.rows.len()
                    && let Some(last) = rows
                        .shown
                        .checked_sub(1)
                        .and_then(|last| rows.bounds(last, bounds))
                {
                    bounds.size.height = last.bottom() - bounds.top();
                }
                Some(bounds)
            })
            .chain(self.text_bounds(range))
            .reduce(|bounds, other| bounds.union(&other))
    }

    /// The rows of text, leaving out what a widget stands in for.
    fn text_bounds(&self, range: &Range<Anchor>) -> Option<Bounds<Pixels>> {
        let drawn = self.drawn.as_ref()?;
        let snapshot = drawn.snapshot();
        let buffer = snapshot.buffer_snapshot();
        // Text typed since is not drawn yet.
        if !range.start.is_valid(buffer) || !range.end.is_valid(buffer) {
            return None;
        }
        let start = range.start.to_offset(buffer);
        let end = range.end.to_offset(buffer);
        let buffer_rows = start.to_point(buffer).row..=end.to_point(buffer).row;
        // Lines that are hidden whole come to the line they are hidden in.
        let is_hidden = snapshot.folds_in_range(start..end).any(|fold| {
            let fold_start = fold.range.start.to_point(buffer);
            let fold_end = fold.range.end.to_point(buffer);
            fold_start.to_offset(buffer) <= start
                && end <= fold_end.to_offset(buffer)
                && (fold_start.row < *buffer_rows.start() || *buffer_rows.end() < fold_end.row)
        });
        if is_hidden {
            return None;
        }
        let visible = drawn.visible_rows();
        let first = start.to_display_point(snapshot).row().max(visible.start);
        let last = end.to_display_point(snapshot).row();
        (first.0..visible.end.0.min(last.0 + 1))
            .filter_map(|row| drawn.row_bounds(DisplayRow(row)))
            .reduce(|bounds, other| bounds.union(&other))
    }
}

/// A PDF that a note shows without naming one of its pages.
pub(crate) struct PdfInSight {
    pub path: PathBuf,
    /// How much of the page is over the top of the note, or less than nothing.
    pub hidden_above: Pixels,
    pub visible_height: Pixels,
}

/// The place before what is written as the title of the callout in `range`.
fn before_title(snapshot: &MultiBufferSnapshot, range: &Range<Anchor>) -> Option<text::Point> {
    let start = range.start.to_offset(snapshot);
    let source: String = snapshot
        .text_for_range(start..range.end.to_offset(snapshot))
        .collect();
    let at = title_press::title_start(&source)?;
    Some(MultiBufferOffset(start.0 + at).to_point(snapshot))
}

/// The text of a callout or a quote, which an editor of its own draws from a
/// copy of what the note has.
struct Body<'a> {
    page: Page<'a>,
    parent: &'a CalloutParent,
    parent_snapshot: MultiBufferSnapshot,
}

impl Body<'_> {
    /// The start or the end of the row drawn at a height of the window, in the editor that the body
    /// is in. Lines of the source can go on in one row.
    fn end_of_row(&self, y: Pixels, is_start: bool) -> Option<text::Point> {
        let drawn = self.page.drawn.as_ref()?;
        let text = drawn.bounds();
        // The title of a callout is above its body. A quote has none, only room left over.
        if y < text.top() && self.parent.is_callout() {
            if is_start && let Some(place) = before_title(&self.parent_snapshot, &self.parent.range)
            {
                return Some(place);
            }
            let row = self.parent.range.start.to_point(&self.parent_snapshot).row;
            let line_len = self.parent_snapshot.line_len(MultiBufferRow(row));
            return Some(text::Point::new(row, line_len));
        }
        let row = drawn.row_at(y.min(text.bottom() - px(1.)))?;
        let offset = self.page.offset_of_row(row)?;
        let snapshot = drawn.snapshot();
        let place = if snapshot.is_block_line(row) {
            let widget = self.page.addon.applied_blocks.iter().find(|applied| {
                let range = self.page.offsets(&applied.range);
                !applied.below && range.start <= offset && offset <= range.end
            })?;
            self.page.end_of_line(widget, y, is_start)
        } else if is_start {
            MultiBufferOffset(offset).to_point(&self.page.snapshot)
        } else {
            let end = DisplayPoint::new(row, snapshot.line_len(row));
            let end = snapshot.display_point_to_point(end, Bias::Left);
            // The body may have been edited since it was drawn.
            let end = snapshot.buffer_snapshot().anchor_before(end);
            end.to_point(&self.page.snapshot)
        };
        Some(self.parent.position(place, &self.parent_snapshot))
    }

    /// Where the body has a range of the editor that the body is in.
    fn range(&self, outside: &Range<usize>) -> Option<Range<usize>> {
        let snapshot = &self.page.snapshot;
        let position = |outside: usize| {
            let outside = MultiBufferOffset(outside).to_point(&self.parent_snapshot);
            let inside = self.parent.body_position(outside, &self.parent_snapshot)?;
            // The note may have been edited since the body was made from it.
            (inside.row <= snapshot.max_point().row).then(|| {
                snapshot
                    .clip_point(inside, Bias::Left)
                    .to_offset(snapshot)
                    .0
            })
        };
        Some(position(outside.start)?..position(outside.end)?)
    }

    fn thing_inside(&self, outside: &Thing) -> Option<Thing> {
        let range = outside.range.start.to_offset(&self.parent_snapshot).0
            ..outside.range.end.to_offset(&self.parent_snapshot).0;
        Some(self.page.thing(self.range(&range)?, outside.kind))
    }

    /// The same thing in the editor that the body is in.
    fn thing_outside(&self, inside: Thing) -> Option<Thing> {
        let position = |anchor: Anchor| {
            let position = self
                .parent
                .position(anchor.to_point(&self.page.snapshot), &self.parent_snapshot);
            position.to_offset(&self.parent_snapshot)
        };
        let start = position(inside.range.start);
        let end = position(inside.range.end);
        (start < end).then(|| Thing {
            range: self.parent_snapshot.anchor_before(start)
                ..self.parent_snapshot.anchor_after(end),
            kind: inside.kind,
        })
    }
}

fn row_kind(index: usize) -> ThingKind {
    ThingKind::FormulaRow { index }
}

fn kind_of(kind: &BlockRenderKind) -> ThingKind {
    match kind {
        BlockRenderKind::Heading { .. } => ThingKind::Heading,
        BlockRenderKind::Math { .. } => ThingKind::Formula,
        BlockRenderKind::Image { .. }
        | BlockRenderKind::Svg
        | BlockRenderKind::PdfPage { .. }
        | BlockRenderKind::SliderPage(_) => ThingKind::Picture,
        BlockRenderKind::Table(_) => ThingKind::Table,
        BlockRenderKind::Markdown
        | BlockRenderKind::Quote
        | BlockRenderKind::Rule
        | BlockRenderKind::Frontmatter
        | BlockRenderKind::Embed { .. }
        | BlockRenderKind::Callout { .. }
        | BlockRenderKind::References { .. } => ThingKind::Other,
    }
}

/// Where the text is of the pieces that `range` runs over. One that is in none
/// of them goes to the piece before it, or to the first.
fn run_over(pieces: &[(Range<usize>, Range<usize>)], range: &Range<usize>) -> Option<Range<usize>> {
    let first = pieces
        .partition_point(|(piece, _)| piece.start <= range.start)
        .saturating_sub(1);
    let (_, start) = pieces.get(first)?;
    let end = pieces[first..]
        .iter()
        .take_while(|(_, text)| text.start < range.end)
        .last()
        .map_or(start.end, |(_, text)| text.end);
    Some(start.start..end)
}

/// The row that all of `range` is in. What closes the formula after the last
/// one may be in the range too.
fn row_around(range: &Range<usize>, rows: &[FormulaRow]) -> Option<usize> {
    let index = rows
        .partition_point(|row| row.range.start <= range.start)
        .checked_sub(1)?;
    let is_last = index + 1 == rows.len();
    let starts_inside = range.start <= rows[index].range.end;
    let ends_inside = rows
        .get(index + 1)
        .is_none_or(|next| range.end <= next.range.start);
    (ends_inside && (starts_inside || !is_last)).then_some(index)
}
