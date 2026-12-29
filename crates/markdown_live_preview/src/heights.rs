//! How high the formulas and the other widgets of a note are, before they are drawn. Without that a
//! formula counts as two rows until it comes on the screen, and in a long derivation a chapter
//! further down can be hundreds of lines from where it is said to be.
//!
//! A finished formula already has dimensions. Other widgets report their natural
//! size in the same space in which the editor will draw them.
//!
//! The way of a height, from the start of a frame:
//! 1. The editor calls [`before_layout`], in its prepaint. The editor of a box is called by the
//!    block around it, which has to know its height ([`BlockSpace::prepare_body`]).
//! 2. [`refresh_page`] and [`refresh`] run when what a height depends on has changed. They ask
//!    `pages::sizes` for the drawings, and [`changed_pages`] does when their shapes arrive.
//! 3. `prepare::prepare` goes over the blocks around the screen. `Pass::rows` takes the height the
//!    editor's map has, or measures the block.
//! 4. `Editor::set_block_heights_ahead` puts the new ones in that map, the only place they are kept.
//!
//! A block that turns out otherwise as it is drawn has the height it was drawn with for the rest of
//! the frame (`Settling::take_drawn` in the editor).

mod pages;
mod prepare;
pub(crate) use pages::{changed_pages, pages_arrived};

use std::{any::TypeId, ops::Range, time::Duration};

use collections::{HashMap, HashSet};
use editor::{BlockSpace, Editor, block_rows, display_map::CustomBlockId};
use gpui::{App, Context, Entity, Pixels, Subscription, Task, WeakEntity, Window, px, size};
use markdown::Markdown;
use math_render::NumbersPlace;
use multi_buffer::{Anchor, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use text::Point;

use crate::{
    LivePreviewAddon, LivePreviewFoldTag,
    blocks::AppliedBlock,
    equation_numbers::room_for_formula,
    field_source::{Asks, refusal},
    formulas::{
        InlineMathLayout, MathCache, MathEntry, MathKey, awaits_formulas, fit_display_math,
        writing_padding,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Pending,
    Ready,
    Failed,
}

/// What the heights depend on besides the note. They are worked out again when it changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Setting {
    look: Look,
    // A cover or a lock removes the last row of the property card.
    can_add_property: bool,
    controls: bool,
    font: gpui::FontId,
    rem: Pixels,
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
    /// Use the same token while measuring a body and while laying out the
    /// drawing. A root gets a fresh token before each scroll decision.
    pass: std::rc::Rc<()>,
    /// What was worked out from the formulas and pages alone, in rows.
    given: HashMap<CustomBlockId, f64>,
    /// What the editor was told of the formulas in lines.
    widths: HashMap<Range<Anchor>, Pixels>,
    /// Tells it the rest of them.
    more_widths: Option<Task<()>>,
    /// Identity of this body across changes of width and contents.
    version: prepare::VersionLink,
    inputs: HashMap<CustomBlockId, prepare::Inputs>,
    /// The blocks that need not be measured again. The page itself has their heights.
    measured: HashMap<CustomBlockId, prepare::Measured>,
    /// Those of `given` that the page is still to be told.
    install: HashMap<CustomBlockId, f64>,
    waiting: Vec<CustomBlockId>,
    pub(super) has_live_inputs: bool,
    /// Set by the loader used for the current intrinsic measurement only.
    resource: std::cell::Cell<Option<Status>>,
    /// The open row and its source, relative to the formula being measured.
    pub(super) open_row: std::cell::Cell<Option<Range<Pixels>>>,
    pub(super) table: std::cell::RefCell<Vec<(Option<usize>, gpui::LayoutId)>>,
    cells: Vec<Subscription>,
}

impl Heights {
    /// Ink relative to the block, before any hitbox exists.
    pub(crate) fn formula_ink(
        &self,
        id: CustomBlockId,
        height: Pixels,
        width_em: f32,
        height_em: f32,
        numbers: Option<NumbersPlace>,
    ) -> Option<gpui::Bounds<Pixels>> {
        let setting = self.setting?;
        let input = self.inputs.get(&id)?;
        let ink = setting.formula_height(width_em, height_em, numbers, input.left);
        let top = (height - ink + setting.beside_formula.0 - setting.beside_formula.1
            + setting.line_height * input.above)
            / 2.;
        Some(gpui::Bounds::new(
            gpui::point(px(0.), top),
            size(ink * (width_em / height_em), ink),
        ))
    }

    pub(crate) fn opening_changed(&self) {
        self.version.changed();
    }

    /// The numbered row of a table, or the field being edited in a block.
    pub(crate) fn measured_row(
        &self,
        block: CustomBlockId,
        index: Option<usize>,
    ) -> Option<Range<Pixels>> {
        self.measured.get(&block)?.rows.get(&index).cloned()
    }

    pub(crate) fn body(&self, block: CustomBlockId) -> Option<(Entity<Editor>, Pixels)> {
        self.measured.get(&block)?.body()
    }
}

#[cfg(test)]
impl Heights {
    pub(crate) fn is_untouched(&self) -> bool {
        self.setting.is_none() && self.given.is_empty() && self.inputs.is_empty()
    }

    /// Everything is worked out as if the note were laid out for the first time.
    pub(crate) fn forget(&mut self) {
        self.setting = None;
    }
}

impl Setting {
    fn of(editor: &Editor, space: BlockSpace, window: &Window, cx: &App) -> Self {
        let look = Look::of(editor);
        let line_height = space.line_height;
        Self {
            look,
            can_add_property: refusal(editor, Asks::Field, cx).is_none(),
            controls: refusal(editor, Asks::Control, cx).is_none(),
            font: window.text_system().resolve_font(&space.style.text.font()),
            rem: window.rem_size(),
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
        self.rows(&parts)
    }

    /// The height of a block that is drawn in these parts, in rows.
    fn rows(&self, parts: &[Pixels]) -> f64 {
        let height = parts
            .iter()
            .fold(px(0.), |height, part| height + self.snap(*part));
        let exact = self.look.is_reading();
        block_rows(height, self.line_height, self.scale_factor, exact)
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
        let ink = self.formula_height(width_em, height_em, numbers, stands_in);
        let (above, below) = self.beside_formula;
        self.rows(&[self.line_height * room_above, above, ink, below])
    }

    fn formula_height(
        &self,
        width_em: f32,
        height_em: f32,
        numbers: Option<NumbersPlace>,
        stands_in: Pixels,
    ) -> Pixels {
        let em = self.text_size * self.formula_scale;
        let column = (self.width - stands_in).max(self.em);
        let available = room_for_formula(width_em, numbers, column, column - self.em * 2.);
        fit_display_math(size(em * width_em, em * height_em), available).height
    }
}

pub(crate) fn is_measuring(editor: &WeakEntity<Editor>, cx: &App) -> bool {
    editor
        .upgrade()
        .is_some_and(|editor| editor.read(cx).is_measuring_ahead())
}

/// Only the renderer knows whether the dimensions came from a placeholder,
/// a successfully loaded resource, or the message for a failed load.
pub(crate) fn resource(editor: &WeakEntity<Editor>, status: Status, cx: &App) {
    if let Some(editor) = editor.upgrade()
        && editor.read(cx).is_measuring_ahead()
        && let Some(addon) = editor.read(cx).addon::<LivePreviewAddon>()
    {
        addon.heights.resource.set(Some(status));
    }
}

/// A file version or a page changed without replacing the widget. Pending
/// loads wake the view through their own cache. They never start a timer here.
pub(crate) fn invalidate(editor: &mut Editor, changed: impl Fn(&AppliedBlock) -> bool) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let heights = &mut addon.heights;
    let mut dirty = false;
    for block in addon.applied_blocks.iter().filter(|block| changed(block)) {
        let id = block.block_id;
        if heights.measured.remove(&id).is_some() {
            if heights.inputs.get(&id).is_some_and(|input| input.distant) {
                heights.waiting.push(id);
            }
            dirty = true;
        }
    }
    if dirty {
        heights.version.changed();
    }
}

fn table_contains(block: &AppliedBlock, at: Anchor, snapshot: &MultiBufferSnapshot) -> bool {
    if !matches!(block.kind, BlockRenderKind::Table(_))
        || !snapshot.can_resolve(&at)
        || !snapshot.can_resolve(&block.range.start)
        || !snapshot.can_resolve(&block.range.end)
    {
        return false;
    }
    let at = at.to_offset(snapshot);
    block.range.start.to_offset(snapshot) <= at && at <= block.range.end.to_offset(snapshot)
}

pub(crate) fn invalidate_table_at(editor: &mut Editor, at: Anchor, cx: &App) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let names: Vec<_> = editor.addon::<LivePreviewAddon>().map(|a| a.applied_blocks.iter().filter(|b| table_contains(b, at, &snapshot)).map(|b| (b.block_id, a.heights.measured.contains_key(&b.block_id))).collect()).unwrap_or_default();
    eprintln!("DBG invalidate_table_at at={:?} matches={:?}", at, names);
    invalidate(editor, |block| table_contains(block, at, &snapshot));
}

fn is_parsing(editor: &Editor, cx: &App) -> bool {
    editor
        .buffer()
        .read(cx)
        .as_singleton()
        .is_some_and(|buffer| buffer.read(cx).is_parsing())
}

/// Whether nothing is on its way that can still change the height of a box. Until then its editor
/// is kept, to tell when it is there, and nobody relies on the height without it. If these two were
/// ever answered differently, the box would be made and read anew for each frame.
pub(crate) fn is_settled(editor: &Editor, cx: &App) -> bool {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return true;
    };
    let heights = &addon.heights;
    !is_parsing(editor, cx)
        && !editor.display_map.read(cx).is_rewrapping(cx)
        && !awaits_formulas(addon, cx)
        && heights.inputs.values().all(|input| {
            input.cells.is_empty()
                && input.page != Some(Status::Pending)
                && input.link != Some(Status::Pending)
        })
        && heights.measured.values().all(prepare::Measured::is_final)
}

/// A reparse can change a text line inside a box without replacing any widget.
pub(crate) fn reparsed(editor: &Editor) {
    if let Some(addon) = editor.addon::<LivePreviewAddon>() {
        addon.heights.version.reparsed();
    }
}

/// The first place where the width and style of this view are both known.
pub(crate) fn before_layout(
    editor: &Entity<Editor>,
    space: BlockSpace,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if editor
        .read(cx)
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.sheet_hint.is_some())
    {
        crate::page_layer::measure_hint(editor, space, window, cx);
    }
    let note = editor.read(cx);
    let Some(addon) = note.addon::<LivePreviewAddon>() else {
        return false;
    };
    if space.viewport.is_some() && addon.callout.is_some() {
        return false;
    }
    if addon.applied_blocks.is_empty() && addon.inline_math.is_empty() {
        return false;
    }
    let setting = Setting::of(note, space, window, cx);
    let changed = addon.heights.setting != Some(setting);
    let pass = addon
        .callout
        .as_ref()
        .and_then(|parent| parent.editor.upgrade())
        .and_then(|parent| {
            parent
                .read(cx)
                .addon::<LivePreviewAddon>()
                .map(|a| a.heights.pass.clone())
        })
        .unwrap_or_default();
    if !changed && std::rc::Rc::ptr_eq(&pass, &addon.heights.pass) {
        return false;
    }
    let more = addon.heights.more_widths.is_some();
    if !addon.callout_bodies.is_empty() {
        let cache = addon.body_cache.clone();
        crate::CalloutBodyCache::after_frame(&cache, window, cx);
    }
    editor.update(cx, |editor, cx| {
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            if changed {
                addon.heights = Heights {
                    setting: Some(setting),
                    pass,
                    version: addon.heights.version.clone(),
                    ..Heights::default()
                };
                refresh_page(editor, cx);
            } else {
                addon.heights.pass = pass;
                if more {
                    set_widths(editor, cx);
                }
            }
        }
    });
    prepare::prepare(editor, space, window, cx) || changed || more
}

/// The current measure of a reading page, including a freshly created body.
pub(crate) fn reading_width(editor: &Editor) -> Option<Pixels> {
    let setting = editor.addon::<LivePreviewAddon>()?.heights.setting?;
    setting.look.is_reading().then_some(setting.width)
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
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let look = Look::of(editor);
    let Some(setting) = addon.heights.setting.filter(|known| known.look == look) else {
        return;
    };
    set_widths(editor, cx);
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let pages = pages::sizes(editor, addon, setting, cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let cache = cx.try_global::<MathCache>();
    let entry = |key: &MathKey| cache?.entries.get(key);
    let known = &addon.heights;
    let mut given = HashMap::default();
    let mut inputs = HashMap::default();
    let mut cells = Vec::new();
    for block in &addon.applied_blocks {
        let id = block.block_id;
        let above = room_above(editor, id);
        let left = stands_in(editor, block, setting.em, cx);
        let mut live = block.is_open || block.held;
        if let BlockRenderKind::Math { .. } = block.kind
            && !live
            && !block.below
        {
            match block.math_keys.first().and_then(entry) {
                Some(MathEntry::Ready {
                    width_em,
                    height_em,
                    numbers,
                    ..
                }) => {
                    let stands_in = left;
                    let room_above = above;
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
                }
                Some(MathEntry::Failed { .. } | MathEntry::Pending) | None => {}
            }
        }
        let unread = unread_cells(addon, block, &snapshot, cx);
        let formulas = block
            .math_keys
            .iter()
            .map(|key| match entry(key) {
                Some(MathEntry::Ready { .. }) => Status::Ready,
                Some(MathEntry::Failed { .. }) => Status::Failed,
                Some(MathEntry::Pending) | None => Status::Pending,
            })
            .collect();
        let pending_cells = unread.iter().map(|cell| cell.entity_id()).collect();
        cells.extend(unread.into_iter().map(|cell| (id, cell)));
        let page = pages.get(&id).map(|(rows, status)| {
            given.insert(id, *rows);
            *status
        });
        use crate::{embeds::EmbedState, note_files::Lookup};
        let section = match block.embed.as_deref() {
            Some(EmbedState::OwnSection { body }) => Some(body.clone()),
            _ => None,
        };
        let link = match block.embed.as_deref() {
            Some(EmbedState::Loading) => Some(Status::Pending),
            Some(
                EmbedState::Missing
                | EmbedState::MissingSection
                | EmbedState::MissingBlock
                | EmbedState::Unreadable
                | EmbedState::Recursive { .. },
            ) => Some(Status::Failed),
            Some(EmbedState::Ready { .. } | EmbedState::OwnSection { .. }) => Some(Status::Ready),
            Some(EmbedState::Covered { .. }) => None,
            None => block.image_file.as_ref().map(|file| match file {
                Lookup::Found(_) => Status::Ready,
                Lookup::Missing => Status::Failed,
                Lookup::Searching => Status::Pending,
            }),
        };
        // An inline picture belongs to the Markdown renderer. It can finish
        // loading or be replaced without changing the table or its cell text.
        let inline_picture = matches!(
            block.kind,
            BlockRenderKind::Markdown | BlockRenderKind::Table(_)
        ) && (block.source.contains("<img") || block.source.contains("!["));
        let distant = !inline_picture && can_be_measured(block);
        live |= inline_picture;
        live |= match &block.kind {
            BlockRenderKind::Frontmatter => addon.open_property().is_some(),
            BlockRenderKind::Table(_) => addon
                .open_cell()
                .is_some_and(|cell| table_contains(block, cell.cell_range.start, &snapshot)),
            BlockRenderKind::Math { .. } => block.below,
            BlockRenderKind::Image { destination, .. } => destination
                .as_deref()
                .is_none_or(|url| url.starts_with("https://") || url.starts_with("http://")),
            _ => false,
        };
        inputs.insert(
            id,
            prepare::Inputs {
                above,
                left,
                live,
                distant,
                formulas,
                cells: pending_cells,
                page,
                link,
                section,
            },
        );
    }
    let install = given
        .iter()
        .filter(|(id, height)| known.given.get(id) != Some(height))
        .map(|(id, height)| (*id, *height))
        .collect::<Vec<_>>();
    let cells = cells
        .into_iter()
        .map(|(id, cell)| {
            cx.observe(&cell, move |editor, cell, cx| {
                if !cell.read(cx).is_parsing()
                    && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
                    && let Some(input) = addon.heights.inputs.get_mut(&id)
                    && let Some(at) = input.cells.iter().position(|key| *key == cell.entity_id())
                {
                    input.cells.remove(at);
                    let heights = &mut addon.heights;
                    if heights.measured.remove(&id).is_some() {
                        heights.waiting.push(id);
                    }
                    heights.version.changed();
                    cx.notify();
                }
            })
        })
        .collect();
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let known = &mut addon.heights;
    if known.inputs != inputs || known.given != given {
        known.version.changed();
    }
    known.measured.retain(|id, _| {
        inputs
            .get(id)
            .is_some_and(|input| !input.live && known.inputs.get(id) == Some(input))
    });
    known.waiting = inputs
        .iter()
        .filter(|(id, input)| input.distant && !input.live && !known.measured.contains_key(id))
        .map(|(id, _)| *id)
        .collect();
    known.install.retain(|id, _| given.contains_key(id));
    known.install.extend(install);
    known.given = given;
    known.inputs = inputs;
    known.cells = cells;
}

/// Whether the block can be laid out without loading or drawing anything for it.
fn can_be_measured(block: &AppliedBlock) -> bool {
    match &block.kind {
        BlockRenderKind::Markdown
        | BlockRenderKind::Table(_)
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
    // Bodies have to know every line before the containing block can be sized.
    // In a note finish the visible lines and their reserve before limiting distant work.
    let only_some = addon.callout.is_none() && new.len() > WIDTHS_AT_ONCE;
    let more_widths = only_some
        .then(|| {
            use editor::display_map::ToDisplayPoint as _;
            let map = editor.display_snapshot(cx);
            let top = editor.scroll_position(cx).y;
            let at = editor.block_destination(&map).unwrap_or(top);
            let buffer = map.buffer_snapshot();
            // A line is wrapped as one, so a formula far up in it moves the words that I see.
            let distance = |range: &Range<Anchor>| {
                let line = MultiBufferRow(range.start.to_point(buffer).row);
                let end = Point::new(line.0, buffer.line_len(line));
                let row = |place: Point| f64::from(place.to_display_point(&map).row().0);
                let (first, last) = (row(Point::new(line.0, 0)), row(end));
                let from = |place: f64| (first - place).max(place - last).max(0.);
                from(top).min(from(at)) as u32
            };
            new.sort_by_cached_key(|(range, _)| distance(range));
            let screens = (editor.visible_line_count().unwrap_or_default() * 3.).ceil() as u32;
            let nearby = new.partition_point(|(range, _)| distance(range) <= screens);
            let keep = nearby.max(WIDTHS_AT_ONCE);
            let more = keep < new.len();
            for (range, _) in new.drain(keep..) {
                widths.remove(&range);
            }
            more.then(|| {
                cx.spawn(async move |editor, cx| {
                    cx.background_executor().timer(BETWEEN_WIDTHS).await;
                    editor.update(cx, set_widths).ok();
                })
            })
        })
        .flatten();
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        if addon.heights.widths != widths {
            addon.heights.version.changed();
        }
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
