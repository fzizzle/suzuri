//! How high the formulas and the other widgets of a note are, before they are drawn. Without that a
//! formula counts as two rows until it comes on the screen, and in a long derivation a chapter
//! further down can be hundreds of lines from where it is said to be.
//!
//! The height of a formula follows from how it was typeset. Whatever else has text in it is laid
//! out once by the editor, unseen (see [`Editor::measure_blocks_ahead`]). Pictures, pages of a PDF
//! and diagrams know their rows from elsewhere.

use std::{any::TypeId, ops::Range, time::Duration};

use collections::{HashMap, HashSet};
use editor::{
    BlockSpace, Editor, RowExt as _,
    display_map::{BlockId, CustomBlockId},
};
use gpui::{App, Context, Entity, Pixels, Subscription, Task, WeakEntity, Window, px, size};
use markdown::Markdown;
use math_render::NumbersPlace;
use multi_buffer::{Anchor, MultiBufferSnapshot, ToOffset as _, ToPoint as _};

use crate::{
    LivePreviewAddon, LivePreviewFoldTag,
    blocks::AppliedBlock,
    diagram_tab,
    equation_numbers::room_for_formula,
    formulas::{
        InlineMathLayout, MathCache, MathEntry, MathKey, fit_display_math, writing_padding,
    },
    markers::BlockRenderKind,
    reading::{
        book::{self, BlockHeight},
        measures::Measures,
        page::{Look, room_above, stands_in},
    },
};

/// The lines with these formulas are wrapped anew at once. One formula can be in all the lines of a
/// course.
const WIDTHS_AT_ONCE: usize = 64;
const BETWEEN_WIDTHS: Duration = Duration::from_millis(16);

/// What the heights depend on besides the note. They are worked out again when it changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Setting {
    look: Look,
    text_size: Pixels,
    line_height: Pixels,
    formula_scale: f32,
    /// The width of an m.
    em: Pixels,
    /// Of the text.
    width: Pixels,
    beside_formula: (Pixels, Pixels),
    scale_factor: f32,
}

#[derive(Default)]
pub(crate) struct Heights {
    /// `None` until the note is laid out for the first time.
    setting: Option<Setting>,
    /// What the editor was told, in rows.
    given: HashMap<CustomBlockId, f64>,
    /// What the editor was told of the formulas in lines.
    widths: HashMap<Range<Anchor>, Pixels>,
    /// Tells it the rest of them.
    more_widths: Option<Task<()>>,
    /// How often formulas were typeset since all of them were.
    batches: usize,
    /// The blocks the editor has measured or will measure.
    asked: HashSet<CustomBlockId>,
    /// The cells of tables that are to be measured once these are read.
    cells: Vec<(Entity<Markdown>, Subscription)>,
}

#[cfg(test)]
impl Heights {
    pub(crate) fn is_untouched(&self) -> bool {
        self.setting.is_none() && self.given.is_empty() && self.asked.is_empty()
    }
}

impl Setting {
    fn of(editor: &Editor, space: BlockSpace, window: &Window, cx: &App) -> Self {
        let look = Look::of(editor);
        let line_height = space.line_height;
        Self {
            look,
            text_size: space.style.text.font_size.to_pixels(window.rem_size()),
            line_height,
            formula_scale: look.formula_scale(cx),
            em: space.em_width,
            width: space.margins.text_width(),
            beside_formula: match look {
                Look::Writing => {
                    let padding = writing_padding(line_height);
                    (padding, padding)
                }
                Look::Reading => Measures::new(cx).beside_formula(),
            },
            scale_factor: window.scale_factor(),
        }
    }

    /// The layout has every length in whole pixels of the screen.
    fn snap(&self, length: Pixels) -> Pixels {
        let pixels = f32::from(length) * self.scale_factor;
        px((pixels.abs() - 0.5).ceil().copysign(pixels) / self.scale_factor)
    }

    /// A formula that is set as a step of a derivation, in rows.
    fn step(&self, height: BlockHeight, room_above: f32) -> f64 {
        let (above, below) = self.beside_formula;
        let room_above = self.line_height * room_above;
        let parts = match height {
            BlockHeight::Whole(height) => [room_above, height, px(0.), px(0.)],
            BlockHeight::Formula(height) => [room_above, above, height, below],
        };
        let height = parts
            .into_iter()
            .fold(px(0.), |height, part| height + self.snap(part));
        f64::from(height / self.line_height).max(0.001)
    }

    /// As `render_math_block` draws it, in rows.
    fn formula(
        &self,
        width_em: f32,
        height_em: f32,
        numbers: Option<NumbersPlace>,
        room_above: f32,
        stands_in: Pixels,
    ) -> f64 {
        let em = self.text_size * self.formula_scale;
        let column = (self.width - stands_in).max(self.em);
        let available = room_for_formula(width_em, numbers, column, column - self.em * 2.);
        let formula = fit_display_math(size(em * width_em, em * height_em), available);
        let (above, below) = self.beside_formula;
        let height = [self.line_height * room_above, above, formula.height, below]
            .into_iter()
            .fold(px(0.), |height, part| height + self.snap(part));
        f64::from(height / self.line_height).max(0.001)
    }
}

/// The first place where the width and style of this view are both known.
pub(crate) fn before_layout(
    editor: &Entity<Editor>,
    space: BlockSpace,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let note = editor.read(cx);
    let Some(addon) = note.addon::<LivePreviewAddon>() else {
        return false;
    };
    if (addon.applied_blocks.is_empty() && addon.inline_math.is_empty())
        || (space.viewport.is_some() && addon.callout.is_some())
    {
        return false;
    }
    let setting = Setting::of(note, space, window, cx);
    if addon.heights.setting == Some(setting) {
        return false;
    }
    editor.update(cx, |editor, cx| {
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.heights = Heights {
                setting: Some(setting),
                ..Heights::default()
            };
            refresh_page(editor, cx);
        }
    });
    true
}

/// Some formulas of the note were typeset, all of them if `is_last`. The editor hears of it after
/// one batch, two, four and so on, since each time all that is further down is laid out anew.
pub(crate) fn batch_was_typeset(editor: &mut Editor, is_last: bool, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let batches = &mut addon.heights.batches;
    *batches += 1;
    let is_time = batches.is_power_of_two();
    if is_last {
        *batches = 0;
    }
    // A derivation is set when all its formulas are typeset. The page is laid out anew for that, so
    // once for all of them.
    if is_last {
        refresh_page(editor, cx);
    } else if is_time {
        refresh(editor, cx);
    }
}

/// The same once formulas were typeset, which a derivation is set by.
pub(crate) fn refresh_page(editor: &mut Editor, cx: &mut Context<Editor>) {
    // A pass over the note ends with the heights.
    if !book::refresh(editor, cx) {
        refresh(editor, cx);
    }
}

/// Tells the editor what is known of the heights and widths now. Runs when the note has other
/// widgets, and when formulas were typeset.
pub(crate) fn refresh(editor: &mut Editor, cx: &mut Context<Editor>) {
    set_widths(editor, cx);

    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    // The note may have changed to the other look since it was laid out.
    let look = Look::of(editor);
    let Some(setting) = addon.heights.setting.filter(|known| known.look == look) else {
        return;
    };
    if addon.applied_blocks.is_empty() {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let cache = cx.try_global::<MathCache>();
    let entry = |key: &MathKey| cache?.entries.get(key);
    let known = &addon.heights;
    let mut given = HashMap::default();
    let mut asked = HashSet::default();
    let mut to_measure = Vec::new();
    let mut cells = Vec::new();
    for block in &addon.applied_blocks {
        let id = block.block_id;
        // It shows its source while it is typed.
        if block.held {
            continue;
        }
        if let BlockRenderKind::Math { .. } = block.kind {
            match block.math_keys.first().and_then(entry) {
                Some(MathEntry::Ready {
                    width_em,
                    height_em,
                    numbers,
                    ..
                }) => {
                    let stands_in = stands_in(editor, block, setting.em, cx);
                    let room_above = room_above(editor, id);
                    let book = &addon.reading.book;
                    let start = &block.range.start;
                    let height = match book.block_height(start, &snapshot) {
                        Some(height) => setting.step(height, room_above),
                        None => {
                            let scale = book.scale(start, &snapshot);
                            let (width_em, height_em) = (width_em * scale, height_em * scale);
                            setting.formula(width_em, height_em, *numbers, room_above, stands_in)
                        }
                    };
                    given.insert(id, height);
                    continue;
                }
                // Its source is drawn.
                Some(MathEntry::Failed { .. }) => {}
                Some(MathEntry::Pending) | None => continue,
            }
        } else if !can_be_measured(block) {
            continue;
        }
        if known.asked.contains(&id) {
            asked.insert(id);
            continue;
        }
        let is_typeset = block
            .math_keys
            .iter()
            .all(|key| !matches!(entry(key), Some(MathEntry::Pending) | None));
        if !is_typeset {
            continue;
        }
        let unread = unread_cells(addon, block, &snapshot, cx);
        if unread.is_empty() {
            asked.insert(id);
            to_measure.push(id);
        } else {
            cells.extend(unread);
        }
    }
    let new = given
        .iter()
        .filter(|(id, height)| known.given.get(id) != Some(height))
        .map(|(id, height)| (*id, *height))
        .collect::<HashMap<_, _>>();

    let cells = cells
        .into_iter()
        .map(|cell| {
            let subscription = cx.observe(&cell, |editor, _, cx| cell_was_read(editor, cx));
            (cell, subscription)
        })
        .collect();
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.heights.given = given;
        addon.heights.asked = asked;
        addon.heights.cells = cells;
    }
    if !new.is_empty() {
        editor.set_block_heights_ahead(new, cx);
    }
    if !to_measure.is_empty() {
        editor.measure_blocks_ahead(to_measure, cx);
    }
}

/// Whether the block can be laid out without loading or drawing anything for it.
fn can_be_measured(block: &AppliedBlock) -> bool {
    match &block.kind {
        BlockRenderKind::Markdown => {
            diagram_tab::mermaid_diagram_source(&block.source).is_none()
                && !block.source.contains("<img")
                && !block.source.contains("![")
        }
        BlockRenderKind::Table(_)
        | BlockRenderKind::Callout { .. }
        | BlockRenderKind::Quote
        | BlockRenderKind::Embed { .. }
        | BlockRenderKind::References { .. }
        | BlockRenderKind::Frontmatter
        | BlockRenderKind::Rule => true,
        BlockRenderKind::Heading { .. }
        | BlockRenderKind::Math { .. }
        | BlockRenderKind::Image { .. }
        | BlockRenderKind::Svg
        | BlockRenderKind::PdfPage { .. }
        | BlockRenderKind::SliderPage(_) => false,
    }
}

/// The cells of a table are empty until their Markdown is parsed.
fn unread_cells(
    addon: &LivePreviewAddon,
    block: &AppliedBlock,
    snapshot: &MultiBufferSnapshot,
    cx: &App,
) -> Vec<Entity<Markdown>> {
    if !matches!(block.kind, BlockRenderKind::Table(_)) {
        return Vec::new();
    }
    let table = block.range.start.to_offset(snapshot);
    addon
        .table_cells
        .iter()
        .filter(|(start, _)| start.to_offset(snapshot) == table)
        .flat_map(|(_, cells)| cells.values())
        .filter(|cell| cell.read(cx).is_parsing())
        .cloned()
        .collect()
}

fn cell_was_read(editor: &mut Editor, cx: &mut Context<Editor>) {
    let is_ready = editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
        let mut cells = addon.heights.cells.iter();
        cells.all(|(cell, _)| !cell.read(cx).is_parsing())
    });
    if is_ready {
        refresh(editor, cx);
    }
}

/// The body of the callout that starts at `start` has all of its formulas now, which makes the
/// callout higher than it was when it was measured.
pub(crate) fn body_was_typeset(outer: &WeakEntity<Editor>, start: Anchor, cx: &mut App) {
    let around = outer
        .update(cx, |outer, cx| {
            let snapshot = outer.buffer().read(cx).snapshot(cx);
            let start = start.to_offset(&snapshot);
            let addon = outer.addon_mut::<LivePreviewAddon>()?;
            let block = addon
                .applied_blocks
                .iter()
                .find(|block| block.range.start.to_offset(&snapshot) == start)?
                .block_id;
            addon.heights.asked.remove(&block);
            let around = addon
                .callout
                .as_ref()
                .map(|parent| (parent.editor.clone(), parent.range.start));
            refresh(outer, cx);
            around
        })
        .ok()
        .flatten();
    if let Some((outer, start)) = around {
        body_was_typeset(&outer, start, cx);
    }
}

/// The body of the callout that starts at `start` turned out so many rows higher while it was laid
/// out. The callout around that one learns it in the same layout, and so on outwards. Otherwise
/// each of them would take a layout of its own.
pub(crate) fn body_has_grown(outer: &WeakEntity<Editor>, start: Anchor, rows: f64, cx: &mut App) {
    outer
        .update(cx, |outer, cx| {
            let map = outer.display_snapshot(cx);
            let snapshot = map.buffer_snapshot();
            let start = start.to_offset(snapshot);
            let addon = outer.addon::<LivePreviewAddon>()?;
            let mut blocks = addon.applied_blocks.iter();
            let block = blocks
                .find(|block| !block.below && block.range.start.to_offset(snapshot) == start)?
                .block_id;
            let top = outer.row_for_block(block, cx)?;
            let mut at_top = map.blocks_in_range(top..top.next_row());
            let (_, drawn) = at_top.find(|(_, drawn)| drawn.id() == BlockId::Custom(block))?;
            let end = f64::from(top.0 + drawn.height());
            let height = map.visual_y_for_row(end) - map.visual_y_for_row(f64::from(top.0));
            outer.set_block_heights_ahead(HashMap::from_iter([(block, height + rows)]), cx);
            Some(())
        })
        .ok();
}

/// Lines with formulas in them are wrapped where they will be wrapped when they are drawn. Until
/// then a formula is as wide as its source.
fn set_widths(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let (Some(setting), Some(cache)) = (addon.heights.setting, cx.try_global::<MathCache>()) else {
        return;
    };
    let mut widths = addon
        .inline_math
        .iter()
        .filter(|formula| !formula.shows_source)
        .filter_map(|formula| {
            let Some(MathEntry::Ready {
                baseline_fraction,
                width_em,
                height_em,
                ..
            }) = cache.entries.get(&formula.key)
            else {
                return None;
            };
            let layout = InlineMathLayout::new(
                *baseline_fraction,
                *width_em,
                *height_em,
                setting.text_size,
                setting.look,
                cx,
            );
            Some((formula.range.clone(), setting.snap(layout.width)))
        })
        .collect::<HashMap<_, _>>();
    let known = &addon.heights.widths;
    let mut new = widths
        .iter()
        .filter(|(range, width)| known.get(range) != Some(width))
        .map(|(range, width)| (range.clone(), *width))
        .collect::<Vec<_>>();
    let more_widths = (new.len() > WIDTHS_AT_ONCE).then(|| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let top = top_row(editor, &snapshot, cx);
        new.sort_by_cached_key(|(range, _)| range.start.to_point(&snapshot).row.abs_diff(top));
        for (range, _) in new.drain(WIDTHS_AT_ONCE..) {
            widths.remove(&range);
        }
        cx.spawn(async move |editor, cx| {
            cx.background_executor().timer(BETWEEN_WIDTHS).await;
            editor.update(cx, set_widths).ok();
        })
    });
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.heights.widths = widths;
        addon.heights.more_widths = more_widths;
    }
    if !new.is_empty() {
        editor.set_concealment_widths(TypeId::of::<LivePreviewFoldTag>(), &new, cx);
    }
}

fn top_row(editor: &Editor, snapshot: &MultiBufferSnapshot, cx: &App) -> u32 {
    editor
        .scroll_manager
        .scroll_anchor_entity()
        .read(cx)
        .scroll_anchor
        .top_row(snapshot)
}

/// How far each formula of a note is from the line at the top of the screen, in lines.
pub(crate) fn distances<'a>(
    editor: &'a Editor,
    snapshot: &'a MultiBufferSnapshot,
    cx: &App,
) -> impl Iterator<Item = (&'a MathKey, u32)> {
    let top = top_row(editor, snapshot, cx);
    let distance = move |range: &Range<Anchor>| range.start.to_point(snapshot).row.abs_diff(top);
    editor
        .addon::<LivePreviewAddon>()
        .into_iter()
        .flat_map(move |addon| {
            let in_text = addon
                .inline_math
                .iter()
                .map(move |formula| (&formula.key, distance(&formula.range)));
            let in_blocks = addon.applied_blocks.iter().flat_map(move |block| {
                let distance = distance(&block.range);
                block.math_keys.iter().map(move |key| (key, distance))
            });
            in_text.chain(in_blocks)
        })
}
