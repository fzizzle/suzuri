//! Formulas: set in the background, kept, and drawn as a block.

use crate::{
    LivePreviewAddon,
    aim::DrawnFormula,
    column::TextRoom,
    equation_numbers,
    formula_ink::FormulaInk,
    frame_wait, heights, number_check, open_row, page,
    reading::{self, measures::Measures, page::Look},
    reveal_source_on_mouse_down,
    still_page::{self, FormulaDrawing, LastDrawing},
};
use collections::{HashMap, HashSet};
use editor::{Editor, HighlightKey, display_map::RenderBlock};
use gpui::{
    App, AppContext as _, Context, ElementId, Empty, MouseButton, SharedString, WeakEntity, Window,
};
use math_render::{MathStyle, MathTheme, NumbersPlace, RowPlace};
use multi_buffer::Anchor;
use std::{collections::BTreeMap, ops::Range, sync::Arc};
use ui::prelude::*;

/// Key range for the line styles of rows holding tall inline math, one key per
/// row height. `LineStyleMap` gives a row shared by several keys the style of
/// the lowest, so the key counts down from the end of the range as the height
/// grows: the tallest formula on a row decides its height. The range sits
/// above the heading keys, so a heading keeps its own line style.
const MATH_LINE_STYLE_START: usize = 200;

const MATH_LINE_STYLE_END: usize = 1000;

const MATH_LINE_MAX_STEPS: usize = MATH_LINE_STYLE_END - MATH_LINE_STYLE_START;

/// Row heights are rounded up to this fraction of a row, which bounds the
/// number of keys.
const MATH_LINE_STEPS_PER_ROW: f32 = 8.0;

/// Space a formula keeps from the rows around it, split above and below, in
/// ems of the buffer font.
/// Without it, a `\frac` just shorter than the line fits by the measure and
/// still paints edge to edge against its neighbours. Kept below what grows a
/// row for a plain subscript such as `x_{ij}`, so prose keeps an even pitch.
const MATH_ROW_CLEARANCE_EM: f32 = 0.1;

/// Grows each row holding an inline formula that, with its clearance, is
/// taller than the line, such as a fraction or a matrix, so the formula does
/// not paint over or against the rows around it.
pub(super) fn apply_math_line_styles(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let look = Look::of(editor);
    // Every term of the ratio scales with the font size, so the settings'
    // size serves the minimap too, which shares this display map.
    let font_size = look.text_size(cx);
    let line_height = font_size * look.line_height(cx);
    let clearance = match look {
        Look::Writing => font_size * MATH_ROW_CLEARANCE_EM,
        // A fraction that fits a line leaves the lines of a page even.
        Look::Reading => gpui::px(0.),
    };
    let mut desired: BTreeMap<usize, Vec<Range<Anchor>>> = BTreeMap::new();
    if let Some(cache) = cx.try_global::<MathCache>() {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        for formula in &addon.inline_math {
            let Some(MathEntry::Ready {
                baseline_fraction,
                width_em,
                height_em,
                ..
            }) = cache.entries.get(&formula.key)
            else {
                if let Some(key) = formula.style_while_typed(&addon.math_line_styles, &snapshot) {
                    desired.entry(key).or_default().push(formula.range.clone());
                }
                continue;
            };
            let layout = InlineMathLayout::new(
                *baseline_fraction,
                *width_em,
                *height_em,
                font_size,
                look,
                cx,
            );
            let rows = (layout.typeset_height() + clearance) / line_height;
            if !rows.is_finite() || rows <= 1.0 {
                continue;
            }
            let steps = ((rows * MATH_LINE_STEPS_PER_ROW).ceil() as usize).min(MATH_LINE_MAX_STEPS);
            desired
                .entry(MATH_LINE_STYLE_END - steps)
                .or_default()
                .push(formula.range.clone());
        }
    }
    if desired == addon.math_line_styles {
        return;
    }
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let previous = std::mem::replace(&mut addon.math_line_styles, desired.clone());
    for key in previous.keys() {
        if !desired.contains_key(key) {
            editor.clear_highlights(HighlightKey::MarkdownLivePreview(*key), cx);
        }
    }
    for (key, ranges) in desired {
        let steps = MATH_LINE_STYLE_END - key;
        editor.style_lines(
            HighlightKey::MarkdownLivePreview(key),
            ranges,
            editor::display_map::LineStyle {
                font_scale: 1.0,
                line_height: steps as f32 / MATH_LINE_STEPS_PER_ROW,
            },
            cx,
        );
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct MathKey {
    pub(super) source: SharedString,
    pub(super) style: MathStyle,
}

pub(super) enum MathEntry {
    /// A background render is in flight; callers show the LaTeX source.
    Pending,
    Ready {
        /// The formula as SVG documents, which gpui rasterizes at the size it is
        /// actually drawn.
        ink: FormulaInk,
        /// Fraction of the formula's height that sits below the text baseline.
        baseline_fraction: f32,
        /// Width of the formula in ems, used to size the element so it takes
        /// exactly the space the glyphs occupy.
        width_em: f32,
        height_em: f32,
        /// What each side of an equals sign gives, when they are numbers that
        /// disagree. Kept whatever the setting says, so that turning the
        /// number check on needs no new render.
        number_mismatch: Option<SharedString>,
        /// Names its commands that are not known here, which stand in it in code letters.
        unknown: Option<SharedString>,
        /// Where its rows are, if they can be told.
        rows: Arc<[RowPlace]>,
        /// Where its first row has its baseline and its equals signs.
        first_row: Arc<math_render::FirstRow>,
        /// Its numbers are in the picture too, but not in `width_em`.
        numbers: Option<NumbersPlace>,
    },
    /// The formula does not parse. Callers keep showing the source, which is
    /// also what the user needs to see in order to fix it, marked with the
    /// renderer's message.
    Failed { message: SharedString },
}

/// Typeset formulas, keyed by content.
///
/// This is a global rather than per-editor state because rendering depends
/// only on [`MathKey`], and because the placeholder closure that reads it
/// receives just an `&mut App`.
#[derive(Default)]
pub(super) struct MathCache {
    pub(super) entries: HashMap<MathKey, MathEntry>,
    pub(super) readers: HashMap<MathKey, Vec<WeakEntity<Editor>>>,
    pub(super) queue: std::collections::VecDeque<MathKey>,
    pub(super) running: bool,
    pub(super) inactive: HashMap<MathKey, (u64, usize)>,
    pub(super) by_age: BTreeMap<u64, MathKey>,
    last_used: u64,
    pub(super) inactive_bytes: usize,
}

impl gpui::Global for MathCache {}

/// Em size, in SVG user units, the formula's outlines are laid out in.
///
/// It sets only the coordinate scale of the vector document — `svg()` hands
/// the outlines to gpui, which rasterizes them at whatever size the element is
/// drawn — so any value works. It stays well above 1 so the emitted path
/// coordinates keep their precision.
pub(super) const MATH_LAYOUT_EM: f32 = 64.0;

// This only bounds the reusable payload after the last editor lets go.
// Visible formulas must stay available to the render closures.
pub(super) const INACTIVE_MATH_BYTES: usize = 8 * 1024 * 1024;

pub(super) const INACTIVE_MATH_COUNT: usize = 1024;

/// How many formulas are typeset before the editors hear of it.
const MATH_BATCH: usize = 32;

impl MathCache {
    pub(super) fn retire(&mut self, key: &MathKey) {
        let bytes = key.source.len()
            + match self.entries.get(key) {
                Some(MathEntry::Ready { ink, .. }) => ink.len(),
                Some(MathEntry::Failed { message }) => message.len(),
                // The queue and the completion path discard abandoned jobs.
                Some(MathEntry::Pending) | None => return,
            };
        self.last_used += 1;
        self.inactive.insert(key.clone(), (self.last_used, bytes));
        self.by_age.insert(self.last_used, key.clone());
        self.inactive_bytes += bytes;
        while self.inactive_bytes > INACTIVE_MATH_BYTES || self.inactive.len() > INACTIVE_MATH_COUNT
        {
            let Some((_, oldest)) = self.by_age.pop_first() else {
                break;
            };
            if let Some((_, bytes)) = self.inactive.remove(&oldest) {
                self.inactive_bytes -= bytes;
                self.entries.remove(&oldest);
            }
        }
    }

    pub(super) fn unsubscribe(&mut self, key: &MathKey, editor: &WeakEntity<Editor>) {
        if let Some(readers) = self.readers.get_mut(key) {
            readers.retain(|reader| reader != editor);
            if readers.is_empty() {
                self.readers.remove(key);
                self.retire(key);
            }
        }
    }

    pub(super) fn subscribe(&mut self, key: &MathKey, editor: &WeakEntity<Editor>) {
        if let Some((age, bytes)) = self.inactive.remove(key) {
            self.by_age.remove(&age);
            self.inactive_bytes -= bytes;
        }
        self.readers
            .entry(key.clone())
            .or_default()
            .push(editor.clone());
        self.entries.entry(key.clone()).or_insert_with(|| {
            self.queue.push_back(key.clone());
            MathEntry::Pending
        });
    }

    pub(super) fn take_batch(&mut self) -> Vec<MathKey> {
        let mut batch = Vec::new();
        while batch.len() < MATH_BATCH {
            let Some(key) = self.queue.pop_front() else {
                break;
            };
            // A fast edit or close can retire a formula before it runs.
            if self.readers.contains_key(&key) {
                batch.push(key);
            } else {
                self.entries.remove(&key);
            }
        }
        batch
    }
}

/// Has the formulas of `keys` typeset in the background, and lets go of those before.
pub(super) fn update_math_requests(
    editor: &mut Editor,
    keys: HashSet<MathKey>,
    cx: &mut Context<Editor>,
) {
    if request_math(editor, keys, cx) {
        start_math_worker(cx);
    }
}

/// The same, for a pass over the note. The frame waits for a few formulas, as for one that is being
/// written. Returns whether some of them are there now, which the pass has not counted on.
pub(super) fn request_math_for_frame(
    editor: &mut Editor,
    keys: HashSet<MathKey>,
    cx: &mut Context<Editor>,
) -> bool {
    if !request_math(editor, keys, cx) {
        return false;
    }
    let cache = cx.global_mut::<MathCache>();
    if cache.queue.len() > MATH_BATCH {
        start_math_worker(cx);
        return false;
    }
    // Nobody else waits for these: no worker was running, so the queue was empty.
    let batch = cache.take_batch();
    let typeset = frame_wait::wait(cx, |time, cx| {
        let results = typeset(batch, cx);
        cx.foreground_executor().block_with_timeout(time, results)
    });
    match typeset {
        Ok(results) => {
            let cache = cx.global_mut::<MathCache>();
            cache.running = false;
            cache.entries.extend(results);
            true
        }
        Err(results) => {
            cx.spawn(async move |_, cx| {
                let results = results.await;
                cx.update(|cx| {
                    finish_math_batch(results, cx);
                    start_math_worker(cx);
                });
            })
            .detach();
            false
        }
    }
}

/// Returns whether there are new ones and no worker to typeset them. The caller sees to them.
fn request_math(editor: &mut Editor, keys: HashSet<MathKey>, cx: &mut Context<Editor>) -> bool {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return false;
    };
    if keys == addon.math_keys {
        return false;
    }
    let owner = cx.weak_entity();
    let cache = cx.default_global::<MathCache>();
    for key in addon.math_keys.difference(&keys) {
        cache.unsubscribe(key, &owner);
    }
    for key in keys.difference(&addon.math_keys) {
        cache.subscribe(key, &owner);
    }
    addon.math_keys = keys;
    if cache.running || cache.queue.is_empty() {
        return false;
    }
    cache.running = true;
    true
}

// Bound both the number of tasks and the work per foreground update.
// Finishing a batch wakes each interested editor once, even when it
// contains many formulas. No window needs to be active to drain the queue.
pub(super) fn start_math_worker(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let batch = cx.update(|cx| {
                sort_math_queue(cx);
                let cache = cx.global_mut::<MathCache>();
                let batch = cache.take_batch();
                cache.running = !batch.is_empty();
                (!batch.is_empty()).then(|| typeset(batch, cx))
            });
            let Some(batch) = batch else {
                break;
            };
            let results = batch.await;
            cx.update(|cx| finish_math_batch(results, cx));
        }
    })
    .detach();
}

fn typeset(
    batch: Vec<MathKey>,
    cx: &App,
) -> impl Future<Output = Vec<(MathKey, MathEntry)>> + use<> {
    let tasks = batch
        .chunks(batch.len().div_ceil(4).max(1))
        .map(|chunk| {
            let keys = chunk.to_vec();
            cx.background_spawn(async move {
                keys.into_iter()
                    .map(|key| {
                        let entry = render_math_entry(&key);
                        (key, entry)
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect::<Vec<_>>();
    async move {
        let results = futures::future::join_all(tasks).await;
        results.into_iter().flatten().collect()
    }
}

pub(super) fn render_math_entry(key: &MathKey) -> MathEntry {
    // The alpha mask takes its color from the element, so one render serves
    // every theme.
    let theme = MathTheme {
        text_color: gpui::black(),
        font_size: MATH_LAYOUT_EM,
    };
    match math_render::render_to_svg(&key.source, key.style, &theme) {
        Ok(rendered) => MathEntry::Ready {
            unknown: (!rendered.unknown.is_empty())
                .then(|| format!("Not known here: {}", rendered.unknown.join(", ")).into()),
            baseline_fraction: rendered.baseline_fraction(),
            width_em: rendered.width_em,
            height_em: rendered.height_em + rendered.depth_em,
            rows: rendered.rows.into(),
            first_row: Arc::new(rendered.first_row),
            numbers: rendered.numbers,
            ink: FormulaInk::new(rendered.svg, rendered.colored),
            number_mismatch: math_render::check_numbers(&key.source)
                .map(|mismatch| mismatch.description().into()),
        },
        Err(error) => MathEntry::Failed {
            message: error.root_cause().to_string().into(),
        },
    }
}

pub(super) fn finish_math_batch(
    results: impl IntoIterator<Item = (MathKey, MathEntry)>,
    cx: &mut App,
) {
    let cache = cx.global_mut::<MathCache>();
    let mut affected = HashSet::default();
    for (key, entry) in results {
        if let Some(readers) = cache.readers.get(&key) {
            affected.extend(readers.iter().cloned());
            cache.entries.insert(key, entry);
        } else {
            cache.entries.remove(&key);
        }
    }
    let mut bodies = Vec::new();
    for reader in affected.iter().filter_map(WeakEntity::upgrade) {
        reading::hold_page(&reader, cx, |editor, cx| {
            apply_math_line_styles(editor, cx);
            cx.notify();
            let Some(addon) = editor.addon::<LivePreviewAddon>() else {
                return;
            };
            let is_last = !awaits_formulas(addon, cx);
            if is_last {
                let parent = addon.callout.as_ref();
                bodies.extend(parent.map(|parent| (parent.editor.clone(), parent.range.start)));
            }
            heights::batch_was_typeset(editor, is_last, cx);
        });
    }
    for (outer, start) in bodies {
        heights::body_was_typeset(&outer, start, cx);
    }
}

/// Whether formulas of the editor are still to be typeset.
pub(super) fn awaits_formulas(addon: &LivePreviewAddon, cx: &App) -> bool {
    cx.try_global::<MathCache>().is_some_and(|cache| {
        addon
            .math_keys
            .iter()
            .any(|key| matches!(cache.entries.get(key), Some(MathEntry::Pending)))
    })
}

/// Puts the formulas next to what is on the screen at the front of the queue. The reader can have
/// gone elsewhere since they were asked for.
fn sort_math_queue(cx: &mut App) {
    let Some(cache) = cx.try_global::<MathCache>() else {
        return;
    };
    // Whatever their order, these are typeset at once.
    if cache.queue.len() <= MATH_BATCH {
        return;
    }
    let readers = cache
        .queue
        .iter()
        .filter_map(|key| cache.readers.get(key))
        .flatten()
        .cloned()
        .collect::<HashSet<_>>();
    let mut distances: HashMap<MathKey, u32> = HashMap::default();
    for editor in readers.iter().filter_map(WeakEntity::upgrade) {
        let editor = editor.read(cx);
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        for (key, distance) in heights::distances(editor, &snapshot, cx) {
            match distances.get_mut(key) {
                Some(known) => *known = distance.min(*known),
                None => {
                    distances.insert(key.clone(), distance);
                }
            }
        }
    }
    cx.global_mut::<MathCache>()
        .queue
        .make_contiguous()
        .sort_by_cached_key(|key| distances.get(key).copied().unwrap_or(0));
}

/// Builds an inline placeholder at the font size of the editor painting it.
/// The minimap shares the main editor's display map, and so its
/// placeholders; a size read from settings draws minimap rows at full buffer
/// size, overlapping each other. Both editors push their own size as the
/// inherited text style while laying out and painting lines.
pub(super) fn at_editor_font_size(
    render: impl 'static + FnOnce(Pixels, &mut App) -> AnyElement,
) -> AtEditorFontSize {
    AtEditorFontSize {
        render: Some(Box::new(render)),
    }
}

pub(super) struct AtEditorFontSize {
    render: Option<Box<dyn FnOnce(Pixels, &mut App) -> AnyElement>>,
}

impl gpui::Element for AtEditorFontSize {
    type RequestLayoutState = Option<AnyElement>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        let mut child = match self.render.take() {
            Some(render) => render(font_size, cx),
            None => Empty.into_any_element(),
        };
        let layout_id = child.request_layout(window, cx);
        (layout_id, Some(child))
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = child {
            child.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = child {
            child.paint(window, cx);
        }
    }
}

/// The LaTeX source shown in place of a formula that is still rendering or
/// that failed to. A failure gets the editor's diagnostic styling and the
/// renderer's message on hover; left as plain text, it reads as a formula
/// that silently did not render, with no hint about why.
pub(super) fn math_source_fallback(
    id: impl Into<ElementId>,
    source: SharedString,
    entry: Option<&MathEntry>,
    font_size: Pixels,
    look: Look,
    cx: &App,
) -> AnyElement {
    let text = div()
        .font(look.font(cx))
        .text_size(font_size)
        .text_color(cx.theme().colors().editor_foreground)
        .child(source);
    match entry {
        Some(MathEntry::Failed { message }) => text
            .id(id)
            .text_decoration_1()
            .text_decoration_wavy()
            .text_decoration_color(cx.theme().status().error)
            .tooltip(ui::Tooltip::text(format!("Math error: {message}")))
            .into_any_element(),
        _ => text.into_any_element(),
    }
}

/// Geometry of a rendered inline formula, shared by the placeholder that draws
/// it and by the line style that makes its row tall enough to hold it.
pub(super) struct InlineMathLayout {
    pub(super) width: Pixels,
    pub(super) height: Pixels,
    pub(super) pad_top: Pixels,
    pub(super) pad_bottom: Pixels,
    /// The margin of the picture, top and bottom together, which only holds ink that reaches past
    /// the typeset formula.
    margin: Pixels,
    /// Where the line through the words beside it goes on, from the top of the element.
    pub(super) strike: Pixels,
}

impl InlineMathLayout {
    pub(super) fn new(
        baseline_fraction: f32,
        width_em: f32,
        height_em: f32,
        font_size: Pixels,
        look: Look,
        cx: &App,
    ) -> Self {
        let line_height = font_size * look.line_height(cx);
        let text_system = cx.text_system();
        let font_id = text_system.resolve_font(&look.font(cx));
        let ascent = text_system.ascent(font_id, font_size);
        // `TextSystem::descent` is negative on macOS (a signed offset below
        // the baseline), while the painted baseline's formula
        // (`gpui::paint_line`) works in magnitudes — feeding the signed value
        // into `baseline_offset` lands 2×descent too low, so compute the
        // baseline from magnitudes directly.
        let descent = text_system.descent(font_id, font_size).abs();
        let text_baseline = (line_height - ascent - descent) / 2.0 + ascent;

        let math_em = font_size * look.formula_scale(cx);
        let height = math_em * height_em;
        let width = math_em * width_em;
        // The editor centers inline elements in the line (element top lands at
        // `(line_height - height) / 2`), while text baselines sit at
        // `baseline_offset`. Shift the image by the difference so the
        // formula's baseline lands exactly on the text's. Text is centered in
        // the line too, so the shift does not depend on the line's height and
        // stays right on a row grown by `apply_math_line_styles`.
        let formula_ascent = height * (1.0 - baseline_fraction);
        let shift = text_baseline - (line_height - height) / 2.0 - formula_ascent;
        // The centering offsets a padded element by half its padding, so
        // doubling the needed shift as one-sided padding moves the image by
        // exactly `shift` without relying on inset positioning.
        let (pad_top, pad_bottom) = if shift >= gpui::px(0.) {
            (shift * 2.0, gpui::px(0.))
        } else {
            (gpui::px(0.), shift * -2.0)
        };
        // As `gpui::paint_line` places it.
        let text_strike = (ascent * 0.5 + text_baseline) * 0.5;
        let strike = text_strike - (line_height - height - pad_top - pad_bottom) / 2.0;
        Self {
            width,
            height,
            pad_top,
            pad_bottom,
            margin: math_em * (2.0 * math_render::EDGE_EM as f32),
            strike,
        }
    }

    pub(super) fn element_height(&self) -> Pixels {
        self.height + self.pad_top + self.pad_bottom
    }

    /// The height that decides whether a row must grow: that of the typeset formula, so that its
    /// margin does not grow a line that fitted before.
    pub(super) fn typeset_height(&self) -> Pixels {
        self.element_height() - self.margin
    }
}

/// Space above and below a displayed formula in the writing view.
pub(crate) fn writing_padding(line_height: Pixels) -> Pixels {
    line_height * 0.25
}

/// Renders display math as a centered formula.
///
/// In replace mode (`below == false`) the widget stands in for the source
/// lines, so while the render is pending — or permanently, if the LaTeX does
/// not parse — it shows the source text instead: the buffer content must
/// never disappear. In below mode the source lines are already visible above
/// the widget, so those states keep showing the last formula drawn there, and
/// nothing if there never was one.
pub(super) fn render_math_block(
    editor: WeakEntity<Editor>,
    range: Range<Anchor>,
    source: SharedString,
    below: bool,
    indent_columns: u32,
    last_drawing: LastDrawing,
    held: bool,
    is_covered: bool,
) -> RenderBlock {
    Arc::new(move |block_cx| {
        let editor = editor.clone();
        let start = range.start;
        let look = Look::of_weak(&editor, block_cx.app);
        // Reading places the whole formula at once, even if its editing row is still
        // closing. A row would also show what the sheet covers.
        if !below
            && !look.is_reading()
            && !is_covered
            && let Some(drawing) = open_row::draw(&editor, &range, indent_columns, block_cx)
        {
            return drawing;
        }
        let room = TextRoom::of(&editor, indent_columns, block_cx);
        let text_width = room.width.max(block_cx.em_width);
        let horizontal_padding = block_cx.em_width;
        let available_width = text_width - horizontal_padding * 2.0;
        let cx = &mut *block_cx.app;
        #[cfg(test)]
        if let Some(editor) = editor.upgrade()
            && let Some(addon) = editor.read(cx).addon::<LivePreviewAddon>()
        {
            addon
                .math_blocks_rendered
                .set(addon.math_blocks_rendered.get() + 1);
        }
        let (placed, scale) = if below {
            (None, 1.)
        } else {
            reading::book::placed(&editor, &start, block_cx.line_height, cx)
        };
        let font_size = look.text_size(cx) * scale;
        let available_width = if placed.is_some() {
            text_width
        } else {
            available_width
        };
        let text_color = cx.theme().colors().editor_foreground;
        let key = MathKey {
            source: source.clone(),
            style: MathStyle::Display,
        };

        let is_read = reading::is_read(&editor, cx);
        let mut drawn = None;
        let mut numbers_at_edge = None;
        let content = match cx
            .try_global::<MathCache>()
            .and_then(|cache| cache.entries.get(&key))
        {
            Some(MathEntry::Ready {
                ink,
                width_em,
                height_em,
                number_mismatch,
                unknown,
                numbers,
                ..
            }) if !held => {
                let drawing = FormulaDrawing {
                    ink: ink.clone(),
                    width_em: *width_em,
                    height_em: *height_em,
                    numbers: *numbers,
                };
                let formula = DrawnFormula::new(key.clone(), *width_em, *height_em);
                let available = equation_numbers::room_for_formula(
                    *width_em * scale,
                    *numbers,
                    text_width,
                    available_width,
                );
                let size = drawing.size(font_size, look, available, cx);
                let stand = equation_numbers::Stand {
                    left: placed.map(|placed| placed.left),
                    scale,
                };
                let (element, numbers) =
                    drawing.in_column(size, text_width, stand, text_color, formula.selector(), cx);
                let formula = formula.with_numbers(numbers.as_ref());
                numbers_at_edge = numbers;
                // Typing lifts the sheet, and then all of it was drawn last.
                if !is_covered {
                    *last_drawing.lock() = Some(drawing);
                }
                drawn = Some(formula.clone());
                div()
                    .debug_selector(|| "mdlp-math".into())
                    .relative()
                    .flex_none()
                    .on_children_prepainted(formula.follow())
                    .child(element)
                    // Below its own source the formula is still being written.
                    .children(number_check::unknown_word(
                        block_cx.block_id,
                        unknown.as_ref().filter(|_| !below && !is_read),
                        size.height,
                    ))
                    .children(number_check::mismatch_line(
                        block_cx.block_id,
                        number_mismatch.as_ref().filter(|_| !below && !is_read),
                        size.height,
                        cx,
                    ))
                    .into_any_element()
            }
            entry if below => still_page::unfinished_formula(
                last_drawing.lock().as_ref(),
                entry,
                font_size,
                text_width,
                available_width,
                cx,
            ),
            entry => div()
                .max_w_full()
                .child(math_source_fallback(
                    block_cx.block_id,
                    source.clone(),
                    entry,
                    font_size,
                    look,
                    cx,
                ))
                .into_any_element(),
        };
        let content = page::placed_ink(&editor, content, block_cx.block_id, cx);
        let content = reading::marked(content, &editor, &range, cx);
        // What reads the place of a formula takes its picture for all of it.
        let content = match numbers_at_edge {
            Some(numbers) => numbers.around(content),
            None => content,
        };
        let cx = &*cx;
        if let Some((top, height)) = placed.and_then(|placed| placed.beside) {
            // Beside the text above, so it has the presses that are on it, and no others.
            let left = room.left + placed.map_or(gpui::px(0.), |placed| placed.left);
            return div()
                .relative()
                .w(room.left + text_width)
                .h(height)
                .child(
                    div()
                        .absolute()
                        .left(left)
                        .top(top)
                        .on_mouse_down(MouseButton::Left, {
                            let editor = editor.clone();
                            move |event, _, cx| {
                                editor
                                    .update(cx, |editor, _| editor.aim_press(event.position, start))
                                    .ok();
                            }
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            reveal_source_on_mouse_down(editor, start),
                        )
                        .child(content),
                )
                .into_any_element();
        }
        div()
            .w(room.left + text_width)
            .pl(room.left + horizontal_padding)
            .pr(horizontal_padding)
            .map(|this| match look {
                Look::Writing => this.py(writing_padding(block_cx.line_height)),
                Look::Reading => {
                    let (above, below) = Measures::new(cx).beside_formula();
                    this.pt(above).pb(below)
                }
            })
            .flex()
            .map(|this| match placed {
                Some(placed) => this.pl(room.left + placed.left).pr_0(),
                None => this.justify_center(),
            })
            .items_center()
            .when_some(drawn.clone(), |this, formula| {
                let editor = editor.clone();
                let range = range.clone();
                this.on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    formula.aim(&editor, &range, event, window, cx)
                })
            })
            .when(!below, |this| {
                // In the middle of its rows. Below its own source it would move as it is written.
                this.h_full()
                    .cursor(reading::widget_cursor(&editor, cx))
                    .on_mouse_down(MouseButton::Left, {
                        let range = range.clone();
                        let source = source.clone();
                        let reveal_source = reveal_source_on_mouse_down(editor.clone(), start);
                        move |event, window, cx| {
                            let picture = drawn.as_ref().and_then(DrawnFormula::bounds);
                            let has_opened = picture.is_some_and(|picture| {
                                open_row::press_whole(
                                    &editor, &range, &source, picture, event, window, cx,
                                )
                            });
                            if !has_opened {
                                reveal_source(event, window, cx);
                            }
                        }
                    })
            })
            .child(content)
            .into_any_element()
    })
}

/// Shrinks a display formula, keeping its aspect ratio, to the width it is
/// centered in. A formula that is wider than the text area cannot be centered
/// in it: flex centering overflows both sides equally, so the left half lands
/// on the gutter and the right half past the viewport, where nothing can
/// scroll to it. A formula that fits is returned unchanged.
pub(super) fn fit_display_math(
    size: gpui::Size<gpui::Pixels>,
    available: gpui::Pixels,
) -> gpui::Size<gpui::Pixels> {
    if size.width <= available || size.width <= gpui::Pixels::ZERO {
        return size;
    }
    let scale = f32::from(available.max(gpui::Pixels::ZERO)) / f32::from(size.width);
    gpui::size(size.width * scale, size.height * scale)
}
