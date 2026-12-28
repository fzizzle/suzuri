//! How a formula with an open row is drawn, and what the mouse does there.
//!
//! The rows nobody touched are strips of the picture from before. The open row, and each that was
//! open, is a picture of its own on the same axis. A key so draws one row and not all of them.

use std::{cell::Cell, ops::Range, rc::Rc, time::Instant};

use editor::{Editor, SelectionEffects, display_map::BlockContext, scroll::Autoscroll};
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, Focusable as _, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ShapedLine, SharedString, Svg, TextAlign, TextRun, WeakEntity,
    Window, canvas, point, px, size,
};
use math_render::{DrawnRow, EDGE_EM, NumbersPlace, RowKind, RowPlace};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use settings::Settings as _;
use theme_settings::ThemeSettings;
use ui::prelude::*;
use util::ResultExt as _;

use super::{OpenFormula, PlaceInNote, Row, nearest_row, only_row};
use crate::{
    LivePreviewAddon,
    column::TextRoom,
    equation_numbers::{formula_left, least_width_em, room_for_formula},
    formula_ink::FormulaInk,
    formulas::{MathCache, MathEntry, fit_display_math, writing_padding},
    page,
    reading::page::Look,
};

/// Beside the size of the text.
const SOURCE_SIZE: f32 = 0.72;
const SOURCE_LINE_HEIGHT: f32 = 1.4;
/// Between the row and its source.
const SOURCE_GAP_EM: f32 = 0.12;
/// Between that and what is drawn in the next row.
const GAP_BELOW_SOURCE_EM: f32 = 0.32;
/// How far below the baseline a row reaches at least.
const DESCENT_EM: f32 = 0.22;
const CURSOR_WIDTH: Pixels = px(2.);

/// In seconds.
const SOURCE_COMES: f32 = 0.26;
const SOURCE_GOES: f32 = 0.16;
const CURSOR_GLIDES: f32 = 0.09;
const ROWS_SETTLE: f32 = 0.3;
/// Nearer than this a press that moves is still a press.
const DRAG_STARTS: f32 = 4.;

/// What moves in a drawing, and where it was drawn last.
pub(super) struct Motion {
    /// The cursor and the source below it, from the top left of the block.
    pub(super) cursor: Option<Bounds<Pixels>>,
    /// How far to the right it is in the text of the page.
    pub(super) cursor_in_text: Option<Pixels>,
    /// The cursor was moved without the page following it, which it can once it is drawn.
    pub(super) scrolls_to_cursor: bool,
    /// It was closed, and the picture of the whole is where the rows are.
    pub(super) is_done: bool,
    source_came: Instant,
    /// Left, top and bottom of the cursor in em.
    caret: Option<Glide<3>>,
    /// The top of every row in em, by where the row is written.
    tops: Vec<(Anchor, Glide<1>)>,
    settles_since: Option<Instant>,
    /// Pictures that are no longer drawn, or no longer in this size.
    pub(super) thrown_away: Vec<SharedString>,
    /// In the window.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    placed: Option<Placed>,
    is_frame_asked_for: Rc<Cell<bool>>,
}

impl Motion {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            cursor: None,
            cursor_in_text: None,
            scrolls_to_cursor: false,
            is_done: false,
            source_came: now,
            caret: None,
            tops: Vec::new(),
            settles_since: None,
            thrown_away: Vec::new(),
            bounds: Rc::default(),
            placed: None,
            is_frame_asked_for: Rc::default(),
        }
    }

    /// Another row is open from now on.
    pub(super) fn open_source(&mut self, now: Instant) {
        self.source_came = now;
        self.settles_since = None;
        self.is_done = false;
    }

    pub(super) fn throw_away(&mut self, pictures: Option<RowPictures>) {
        self.thrown_away
            .extend(pictures.into_iter().flat_map(|pictures| pictures.paths()));
    }

    pub(super) fn take_thrown_away(&mut self) -> Vec<SharedString> {
        std::mem::take(&mut self.thrown_away)
    }
}

/// Lengths on their way to where they belong.
struct Glide<const N: usize> {
    from: [f32; N],
    to: [f32; N],
    since: Instant,
    lasts: f32,
}

impl<const N: usize> Glide<N> {
    fn resting(at: [f32; N], now: Instant) -> Self {
        Self {
            from: at,
            to: at,
            since: now,
            lasts: 0.,
        }
    }

    fn turn_to(&mut self, to: [f32; N], lasts: f32, clock: &mut Clock) {
        if self.to != to {
            self.from = self.at(clock);
            self.to = to;
            self.since = clock.now;
            self.lasts = lasts;
        }
    }

    fn at(&self, clock: &mut Clock) -> [f32; N] {
        if self.from == self.to {
            return self.to;
        }
        let part = clock.part(self.since, self.lasts);
        std::array::from_fn(|index| self.from[index] + (self.to[index] - self.from[index]) * part)
    }
}

/// How far along everything is in the frame that is drawn.
struct Clock {
    now: Instant,
    is_still: bool,
    /// Whether another frame is needed after this one.
    is_running: bool,
}

impl Clock {
    /// From 0 to 1, fast at first.
    fn part(&mut self, since: Instant, lasts: f32) -> f32 {
        let passed = self.now.saturating_duration_since(since).as_secs_f32();
        if self.is_still || passed >= lasts {
            return 1.;
        }
        self.is_running = true;
        1. - (1. - passed / lasts).powi(3)
    }
}

/// The open row, or one that was open, as it was drawn last.
pub(super) struct RowPictures {
    drawing: Rc<DrawnRow>,
    lit: Option<Range<usize>>,
    rest: FormulaInk,
    lit_sign: Option<FormulaInk>,
}

impl RowPictures {
    fn new(drawing: Rc<DrawnRow>, lit: Option<Range<usize>>) -> Self {
        let (rest, lit_sign) = drawing.ink(lit.clone());
        Self {
            drawing,
            lit,
            rest: rest.into(),
            lit_sign: lit_sign.map(|sign| FormulaInk::new(sign, None)),
        }
    }

    pub(super) fn paths(&self) -> Vec<SharedString> {
        std::iter::once(&self.rest)
            .chain(&self.lit_sign)
            .flat_map(FormulaInk::paths)
            .collect()
    }
}

/// How far a row reaches from its baseline, in em. What is above it is less than 0.
#[derive(Clone, Copy)]
struct Reach {
    top: f32,
    bottom: f32,
    ink_top: f32,
    ink_bottom: f32,
}

impl Reach {
    fn of(row: &Row, places: &[RowPlace]) -> Self {
        if let Some(drawing) = &row.drawing {
            return Self {
                top: drawing.top_em,
                bottom: drawing.bottom_em,
                ink_top: drawing.ink_top_em,
                ink_bottom: drawing.ink_bottom_em,
            };
        }
        // One that nothing was ever drawn of is as high as another.
        row.place
            .and_then(|place| places.get(place))
            .or(places.first())
            .map_or(
                Self {
                    top: -0.85,
                    bottom: 0.65,
                    ink_top: -0.7,
                    ink_bottom: DESCENT_EM,
                },
                |place| Self {
                    top: place.top_em - place.baseline_em,
                    bottom: place.bottom_em - place.baseline_em,
                    ink_top: place.ink_top_em - place.baseline_em,
                    ink_bottom: place.ink_bottom_em - place.baseline_em,
                },
            )
    }

    fn source_top(&self) -> f32 {
        self.ink_bottom.max(DESCENT_EM) + SOURCE_GAP_EM
    }

    /// By how much what follows has to go down for the source to have room.
    fn growth(&self, next: Option<&Self>, source_height: f32) -> f32 {
        let needed = self.source_top() + source_height;
        let free = match next {
            Some(next) => self.bottom - next.top + next.ink_top - GAP_BELOW_SOURCE_EM,
            None => self.bottom,
        };
        (needed - free).max(0.)
    }
}

/// Where a formula is on the page when it is drawn as a whole.
struct WholePlace {
    left: Pixels,
    top: Pixels,
    em: Pixels,
    height: Pixels,
}

impl WholePlace {
    /// The same as what `render_math_block` comes to.
    fn new(
        width_em: f32,
        height_em: f32,
        numbers: Option<NumbersPlace>,
        page: &Page,
        window: &Window,
    ) -> Self {
        let Page {
            em,
            available,
            line_height,
            ..
        } = *page;
        let full = size(em * width_em, em * height_em);
        let room = room_for_formula(width_em, numbers, page.column(), available);
        let fitted = fit_display_math(full, room);
        // GPUI snaps the picture and its padding separately. Report that natural
        // height even during the glide. The editor centres it in whole lines.
        let padding = window.pixel_snap(writing_padding(line_height));
        let height = window.pixel_snap(fitted.height) + padding * 2.;
        let allocated = line_height
            * editor::block_rows(height, line_height, window.scale_factor(), false) as f32;
        let em = if full.width > Pixels::ZERO {
            em * (fitted.width / full.width)
        } else {
            em
        };
        let left = match numbers {
            Some(numbers) => {
                formula_left(page.column(), fitted.width, width_em, numbers) - page.padding
            }
            None => (available - fitted.width) / 2.,
        };
        Self {
            left,
            top: (allocated - fitted.height) / 2.,
            em,
            height,
        }
    }
}

fn whole_lines(height: Pixels, line_height: Pixels) -> Pixels {
    // Lengths that were added up can be a hair over.
    line_height * (height / line_height - 0.01).ceil().max(1.)
}

/// Where all of it was drawn last, for the mouse. From the left and the top of the drawing.
struct Placed {
    left: Pixels,
    top: Pixels,
    em: Pixels,
    /// Top, bottom and baseline in em.
    rows: Vec<(f32, f32, f32)>,
    source: Option<PlacedSource>,
}

struct PlacedSource {
    left: Pixels,
    top: Pixels,
    height: Pixels,
    line: ShapedLine,
}

/// Draws the formula at `range`, if it has an open row or is still closing.
pub(crate) fn draw(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    indent_columns: u32,
    block_cx: &mut BlockContext,
) -> Option<AnyElement> {
    let (note, place) = PlaceInNote::find(editor, range, block_cx.app)?;
    let entity = note.upgrade()?;
    let is_in_callout = note != *editor;
    let range = &place.range;
    let room = TextRoom::of(indent_columns, block_cx);
    let line_height = block_cx.line_height;
    let padding = block_cx.em_width;
    let block_id = block_cx.block_id;
    let text_width = room.width.max(padding);
    let available = (text_width - padding * 2.).max(px(1.));
    let window = &mut *block_cx.window;
    let cx = &mut *block_cx.app;

    let snapshot = entity.read(cx).buffer().read(cx).snapshot(cx);
    let start = range.start.to_offset(&snapshot);
    entity
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .open_row
        .at(start, &snapshot)
        .filter(|formula| !formula.motion.borrow().is_done)?;
    let measuring = crate::heights::is_measuring(editor, cx);
    let is_cursor_shown =
        !measuring && entity.update(cx, |editor, cx| editor.show_local_cursors(window, cx));

    let mut clock = Clock {
        now: cx.background_executor().now(),
        is_still: cx.reduce_motion(),
        is_running: false,
    };
    let cx = &*cx;
    let formula = entity
        .read(cx)
        .addon::<LivePreviewAddon>()?
        .open_row
        .at(start, &snapshot)?;
    let look = Look::of_weak(editor, cx);
    let page = Page {
        em: look.text_size(cx) * look.formula_scale(cx),
        text_size: look.text_size(cx),
        available,
        line_height,
        padding,
        block_left: room.left,
        indent: padding * indent_columns as f32,
        is_cursor_shown,
        snapshot: &snapshot,
    };
    let drawing = formula.draw(&page, &mut clock, measuring, window, cx);
    if measuring {
        let (_, height) = drawing?;
        return Some(div().h(height).into_any_element());
    }

    let mut motion = formula.motion.borrow_mut();
    let drawn_at = motion.bounds.get();
    if is_in_callout && let Some(cursor) = &mut motion.cursor {
        // The block of the note is the callout.
        let widget = place.widget.start.to_offset(&snapshot);
        let drawn = entity
            .read(cx)
            .addon::<LivePreviewAddon>()
            .and_then(|addon| {
                let block = addon
                    .applied_blocks
                    .iter()
                    .find(|block| block.range.start.to_offset(&snapshot) == widget)?;
                page::drawn_block(entity.entity_id(), addon, block.block_id)
            });
        if let Some((callout, formula)) = drawn.zip(drawn_at) {
            cursor.origin += formula.origin - callout.origin;
            cursor.origin.x -= room.left;
        }
    }
    let Some((content, height)) = drawing else {
        motion.is_done = true;
        return None;
    };
    let thrown_away = motion.take_thrown_away();
    if !thrown_away.is_empty() {
        window.drop_svgs(&thrown_away);
    }
    let is_scrolling = std::mem::take(&mut motion.scrolls_to_cursor);
    if (clock.is_running || is_scrolling) && !motion.is_frame_asked_for.replace(true) {
        let is_asked_for = motion.is_frame_asked_for.clone();
        let note = note.clone();
        window.on_next_frame(move |_, cx| {
            is_asked_for.set(false);
            note.update(cx, |editor, cx| {
                if is_scrolling {
                    editor.request_autoscroll(Autoscroll::fit(), cx);
                }
                cx.notify();
            })
            // The note was closed.
            .ok();
        });
    } else if is_scrolling {
        motion.scrolls_to_cursor = true;
    }

    let bounds = motion.bounds.clone();
    let content = div()
        .debug_selector(|| "open-row".into())
        .relative()
        .flex_none()
        .w(text_width)
        .min_h(height)
        .h_full()
        .overflow_hidden()
        .cursor(CursorStyle::IBeam)
        .child(
            canvas(move |drawn, _, _| bounds.set(Some(drawn)), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .children(content)
        .on_mouse_down(MouseButton::Left, {
            let (note, range) = (note.clone(), range.clone());
            move |event, window, cx| {
                if window.default_prevented() {
                    return;
                }
                note.update(cx, |editor, cx| press(editor, &range, event, window, cx))
                    .log_err();
            }
        })
        .on_mouse_move({
            let range = range.clone();
            move |event, window, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    note.update(cx, |editor, cx| drag(editor, &range, event, window, cx))
                        .log_err();
                }
            }
        })
        .into_any_element();
    let content = page::placed_open_row(editor, content, block_id, cx);
    Some(
        div()
            .w(room.left + text_width)
            .h_full()
            .pl(room.left)
            .child(content)
            .into_any_element(),
    )
}

/// What the page gives the drawing.
struct Page<'a> {
    em: Pixels,
    text_size: Pixels,
    available: Pixels,
    line_height: Pixels,
    padding: Pixels,
    block_left: Pixels,
    indent: Pixels,
    is_cursor_shown: bool,
    snapshot: &'a MultiBufferSnapshot,
}

impl Page<'_> {
    /// The width of the text, at whose right edge the number of a formula stands.
    fn column(&self) -> Pixels {
        self.available + self.padding * 2.
    }
}

impl OpenFormula {
    /// The pieces, and how high all of it is. `None` once the picture of the whole can take over.
    fn draw(
        &self,
        page: &Page,
        clock: &mut Clock,
        measuring: bool,
        window: &mut Window,
        cx: &App,
    ) -> Option<(Vec<AnyElement>, Pixels)> {
        let motion = &mut *self.motion.borrow_mut();
        let is_open = self.is_open();
        let whole = self.whole(page, window, cx);
        if !is_open && matches!(whole, Whole::Failed) {
            return None;
        }

        let base = WholePlace::new(
            self.base.width_em,
            self.base.height_em,
            self.base.numbers,
            page,
            window,
        );
        // Where the formula is does not change, as long as every row has room there.
        let drawn = || {
            self.rows
                .iter()
                .filter_map(|row| Some((row.x_em, row.drawing.as_ref()?.width_em)))
        };
        let first = drawn().map(|(x, _)| x).fold(0., f32::min);
        let last = drawn()
            .map(|(x, width)| x + width)
            .fold(self.base.width_em, f32::max);
        let mut em = base.em.min(page.available / (last - first).max(0.1));
        // What a number and the space before it need behind the widest row.
        let beside = self
            .base
            .numbers
            .map(|numbers| least_width_em(self.base.width_em, numbers) - self.base.width_em);
        if let Some(beside) = beside {
            em = em.min(page.column() / (last - first + beside).max(0.1));
        }
        let left = (page.available - em * self.base.width_em) / 2.;
        let mut left = left.min(page.available - em * last).max(em * -first) + page.padding;
        if let Some(beside) = beside {
            left = left
                .min(page.column() - em * (last + beside))
                .max(em * -first);
        }
        let top = base.top;

        let source_size = page.text_size * SOURCE_SIZE;
        let source_height = (source_size * SOURCE_LINE_HEIGHT).round();
        let source_height_em = source_height / em;
        let reaches = self
            .rows
            .iter()
            .map(|row| Reach::of(row, &self.base.places))
            .collect::<Vec<_>>();
        let growth = |row: usize| {
            reaches.get(row).map_or(0., |reach| {
                reach.growth(reaches.get(row + 1), source_height_em)
            })
        };
        let first_top = self.base.places.first().map_or(0., |place| place.top_em);
        let mut y = first_top;
        let mut closed_tops = Vec::with_capacity(self.rows.len());
        for reach in &reaches {
            closed_tops.push(y);
            y += reach.bottom - reach.top;
        }
        let mut bottom = y + EDGE_EM as f32;
        if is_open {
            // The same whichever row is open, so that going from one to the next moves nothing on
            // the page.
            bottom += (0..self.rows.len()).map(growth).fold(0., f32::max);
        }
        let height = whole_lines(
            top + em * bottom + top.min(writing_padding(page.line_height)),
            page.line_height,
        );
        let height = match &whole {
            Whole::Ready { place, .. } if !is_open => place.height,
            _ => height,
        };

        if measuring {
            return Some((Vec::new(), height));
        }
        let old_tops = std::mem::take(&mut motion.tops);
        let is_first_frame = old_tops.is_empty();
        let mut old_tops = old_tops
            .into_iter()
            .map(|(anchor, glide)| (anchor.to_offset(page.snapshot), glide))
            .collect::<Vec<_>>();
        let grown = if is_open { growth(self.open) } else { 0. };
        for (index, (row, closed_top)) in self.rows.iter().zip(&closed_tops).enumerate() {
            let target = closed_top + if index > self.open { grown } else { 0. };
            let written_at = row.text_start.to_offset(page.snapshot);
            let old = old_tops
                .iter()
                .position(|(offset, _)| *offset == written_at)
                .map(|index| old_tops.swap_remove(index).1);
            let mut glide = old.unwrap_or_else(|| {
                let at = if is_first_frame { *closed_top } else { target };
                Glide::resting([at], clock.now)
            });
            glide.turn_to([target], ROWS_SETTLE, clock);
            motion.tops.push((row.text_start, glide));
        }
        let tops = motion
            .tops
            .iter()
            .map(|(_, glide)| glide.at(clock)[0])
            .collect::<Vec<_>>();

        // A closed one goes to where the picture of the whole has its rows.
        let mut settles = 0.;
        if !is_open && let Whole::Ready { .. } = &whole {
            let since = *motion.settles_since.get_or_insert(clock.now);
            settles = clock.part(since, ROWS_SETTLE);
        }
        let shift = |index: usize, top_px: Pixels| -> Option<Point<Pixels>> {
            let Whole::Ready { place, rows } = &whole else {
                return None;
            };
            let target = rows.get(index).filter(|_| rows.len() == self.rows.len())?;
            let row = &self.rows[index];
            let x_em = match (
                &row.drawing,
                row.place.and_then(|at| self.base.places.get(at)),
            ) {
                (Some(drawing), _) => match self.kind {
                    RowKind::Aligned => row.x_em + drawing.axis_em,
                    _ => row.x_em + drawing.left_em,
                },
                (None, Some(old)) => match self.kind {
                    RowKind::Aligned => old.axis_em,
                    _ => old.left_em,
                },
                _ => return None,
            };
            let target_x = match self.kind {
                RowKind::Aligned => target.axis_em,
                RowKind::Gathered => target.left_em,
                // The margin is what a single formula has on its left.
                RowKind::Single => match &row.drawing {
                    Some(drawing) => drawing.left_em,
                    None => target.left_em,
                },
            };
            Some(
                point(
                    page.padding + place.left + place.em * target_x - (left + em * x_em),
                    place.top + place.em * target.baseline_em - (top_px + em * -reaches[index].top),
                ) * settles,
            )
        };

        let colors = cx.theme().colors();
        let unwritten = self.unwritten_row(page.snapshot);
        let is_selected = self.tail != self.head;
        let selected = self.tail.min(self.head)..self.tail.max(self.head);
        let open_row = self.rows.get(self.open)?;
        let lit = (is_open && !is_selected && unwritten != Some(self.open))
            .then(|| open_row.certain_drawing()?.sign_before(self.head))
            .flatten();

        let mut content = Vec::new();
        let mut strips = Vec::<(Bounds<f32>, Point<Pixels>)>::new();
        let mut number_strips = Vec::<(Bounds<f32>, Point<Pixels>)>::new();
        let mut placed_rows = Vec::with_capacity(self.rows.len());
        let local = cx.theme().players().local();
        for (index, row) in self.rows.iter().enumerate() {
            let reach = reaches[index];
            let row_top = tops[index];
            let baseline = row_top - reach.top;
            placed_rows.push((row_top, row_top + reach.bottom - reach.top, baseline));
            let shift = shift(index, top + em * row_top).unwrap_or_default();
            let left = left + shift.x;
            let baseline = top + em * baseline + shift.y;
            let place = row.place.and_then(|place| self.base.places.get(place));

            // The number of an equation is only in the picture of the whole.
            if let Some(numbers) = self.base.numbers
                && let Some((number, place)) = row.place.zip(place)
            {
                let [from, to] = self.cuts(number);
                let width = numbers.right_em - numbers.left_em;
                number_strips.push((
                    Bounds::new(point(numbers.left_em, from), size(width, to - from)),
                    point(
                        page.column() - em * width,
                        baseline - em * (place.baseline_em - from),
                    ),
                ));
            }

            let Some(drawing) = &row.drawing else {
                if let Some((number, place)) = row.place.zip(place) {
                    let [from, to] = self.cuts(number);
                    let at = point(left, baseline - em * (place.baseline_em - from));
                    // Rows that stand to each other as they did are one strip.
                    match strips.last_mut() {
                        Some((part, first))
                            if part.bottom() == from && {
                                let expected = first.y + em * part.size.height;
                                first.x == at.x && (expected - at.y).abs() < px(0.1)
                            } =>
                        {
                            part.size.height = to - part.origin.y;
                        }
                        _ => strips.push((
                            Bounds::new(point(0., from), size(self.base.width_em, to - from)),
                            at,
                        )),
                    }
                }
                continue;
            };
            let is_row_open = index == self.open;
            let selected_area =
                (is_row_open && is_open && is_selected && row.is_drawn_as_written())
                    .then(|| drawing.area_of(selected.clone()))
                    .flatten();
            if let Some([from, above, to, below]) = selected_area {
                content.push(
                    div()
                        .debug_selector(|| "open-row-selection".into())
                        .absolute()
                        .left(left + em * (row.x_em + from - 0.05))
                        .top(baseline + em * (above - 0.08))
                        .w(em * (to - from + 0.1))
                        .h(em * (below - above + 0.16))
                        .rounded_xs()
                        .bg(local.selection)
                        .into_any_element(),
                );
            }

            let row_lit = lit.clone().filter(|_| is_row_open);
            let mut pictures = row.pictures.borrow_mut();
            let is_current = pictures.as_ref().is_some_and(|pictures| {
                Rc::ptr_eq(&pictures.drawing, drawing) && pictures.lit == row_lit
            });
            if !is_current {
                let old = pictures.replace(RowPictures::new(drawing.clone(), row_lit));
                motion.throw_away(old);
            }
            // Muted ink cannot be read on a selection.
            let color = if unwritten == Some(index) && selected_area.is_none() {
                colors.text_muted
            } else {
                colors.editor_foreground
            };
            if let Some(pictures) = pictures.as_ref() {
                let layers = std::iter::once((&pictures.rest, color)).chain(
                    pictures
                        .lit_sign
                        .iter()
                        .map(|sign| (sign, colors.text_accent)),
                );
                for (ink, color) in layers {
                    content.push(
                        ink.element(color, cx)
                            .absolute()
                            .left(left + em * row.x_em)
                            .top(baseline + em * drawing.picture_top_em)
                            .w(em * drawing.width_em)
                            .h(em * (drawing.picture_bottom_em - drawing.picture_top_em))
                            .into_any_element(),
                    );
                }
            }
        }
        let picture_width_em = self
            .base
            .numbers
            .map_or(self.base.width_em, |numbers| numbers.right_em);
        let full = size(picture_width_em, self.base.height_em);
        let color = colors.editor_foreground;
        content.extend(strips.into_iter().map(|(part, at)| {
            strip(self.base.ink.element(color, cx), full, part, at, em).into_any_element()
        }));
        content.extend(number_strips.into_iter().map(|(part, at)| {
            strip(self.base.ink.element(color, cx), full, part, at, em)
                .debug_selector(|| "open-row-number".into())
                .into_any_element()
        }));

        let (_, _, baseline) = *placed_rows.get(self.open)?;
        let reach = reaches[self.open];
        let caret = open_row
            .certain_drawing()
            .and_then(|drawing| drawing.caret(self.head));
        // Where the row is going, or the cursor would follow it later than the row itself.
        let caret_target = caret.map(|caret| {
            let baseline = motion.tops[self.open].1.to[0] - reach.top;
            [
                open_row.x_em + caret.x_em,
                baseline + caret.top_em,
                baseline + caret.bottom_em,
            ]
        });
        if is_open && let Some(target) = caret_target {
            match &mut motion.caret {
                Some(glide) => glide.turn_to(target, CURSOR_GLIDES, clock),
                None => motion.caret = Some(Glide::resting(target, clock.now)),
            }
        }
        let shown_caret = motion.caret.as_ref().map(|glide| glide.at(clock));
        let caret_x = left
            + em * shown_caret.map_or(
                match self.axis_em {
                    axis if axis > 0. => axis,
                    _ => self.base.width_em / 2.,
                },
                |[x, ..]| x,
            );

        // The source below the row.
        let part = match self.closed_at {
            None => clock.part(motion.source_came, SOURCE_COMES),
            Some(closed_at) => 1. - clock.part(closed_at, SOURCE_GOES),
        };
        let mut placed_source = None;
        if is_open || part > 0. {
            let line = self.source_line(
                open_row,
                source_size,
                lit.as_ref(),
                (is_open && is_selected).then_some(&selected),
                window,
                cx,
            );
            let widest = page.padding + page.available - line.width();
            let source_left = (caret_x - line.x_for_index(self.head))
                .max(page.padding.min(widest))
                .min(page.padding.max(widest));
            let slide = if is_open { px(-10.) } else { px(-8.) } * (1. - part);
            let source_top = top + em * (baseline + reach.source_top());
            let text_height = source_height;
            let (painted, line_width) = (line.clone(), line.width());
            let has_background = is_open && is_selected;
            content.push(
                div()
                    .debug_selector(|| "open-row-source".into())
                    .absolute()
                    .left(source_left)
                    .top(source_top + slide)
                    .w(line_width.max(px(1.)))
                    .h(source_height)
                    .opacity(part)
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, cx| {
                                let align = TextAlign::Left;
                                if has_background {
                                    painted
                                        .paint_background(
                                            bounds.origin,
                                            text_height,
                                            align,
                                            None,
                                            window,
                                            cx,
                                        )
                                        .log_err();
                                }
                                painted
                                    .paint(bounds.origin, text_height, align, None, window, cx)
                                    .log_err();
                            },
                        )
                        .size_full(),
                    )
                    .into_any_element(),
            );
            if is_open {
                if page.is_cursor_shown {
                    content.push(
                        div()
                            .debug_selector(|| "open-row-source-caret".into())
                            .absolute()
                            .left(
                                (source_left + line.x_for_index(self.head) - CURSOR_WIDTH / 2.)
                                    .round(),
                            )
                            .top(source_top + slide + px(1.))
                            .w(CURSOR_WIDTH)
                            .h(source_height - px(2.))
                            .rounded(CURSOR_WIDTH / 2.)
                            .bg(local.cursor)
                            .into_any_element(),
                    );
                }
                // All of the row, so that what is put up beside the cursor does not cover it.
                let row_top = baseline + reach.ink_top;
                let cursor_top = top
                    + em * caret_target.map_or(row_top, |[_, caret_top, _]| caret_top.min(row_top));
                motion.cursor_in_text = Some(page.indent + caret_x);
                motion.cursor = Some(Bounds::new(
                    point(page.block_left + caret_x, cursor_top),
                    size(
                        CURSOR_WIDTH,
                        (source_top + source_height - cursor_top).max(px(1.)),
                    ),
                ));
                placed_source = Some(PlacedSource {
                    left: source_left,
                    top: source_top,
                    height: source_height,
                    line,
                });
            }
        }
        if is_open
            && page.is_cursor_shown
            && caret_target.is_some()
            && let Some([_, above, below]) = shown_caret
        {
            content.push(
                div()
                    .debug_selector(|| "open-row-caret".into())
                    .absolute()
                    .left((caret_x - CURSOR_WIDTH / 2.).round())
                    .top(top + em * above)
                    .w(CURSOR_WIDTH)
                    .h(em * (below - above))
                    .rounded(CURSOR_WIDTH / 2.)
                    .bg(local.cursor)
                    .into_any_element(),
            );
        }
        if motion.placed.as_ref().is_some_and(|placed| placed.em != em) {
            // The window keeps a picture once for every size it was drawn in.
            motion.thrown_away.extend(self.base.ink.paths());
            for row in &self.rows {
                if let Some(pictures) = row.pictures.borrow().as_ref() {
                    motion.thrown_away.extend(pictures.paths());
                }
            }
        }
        motion.placed = Some(Placed {
            left,
            top,
            em,
            rows: placed_rows,
            source: placed_source,
        });

        // Everything is where the picture of the whole has it, and that can take over.
        if matches!(whole, Whole::Ready { .. }) && !clock.is_running {
            return None;
        }
        Some((content, height))
    }

    /// The formula as it is written now, as one picture.
    fn whole(&self, page: &Page, window: &Window, cx: &App) -> Whole {
        if self.is_open() {
            return Whole::Pending;
        }
        let entry = cx
            .try_global::<MathCache>()
            .and_then(|cache| cache.entries.get(&self.key(page.snapshot)));
        match entry {
            Some(MathEntry::Ready {
                width_em,
                height_em,
                baseline_fraction,
                rows,
                numbers,
                ..
            }) => {
                let rows = if self.kind == RowKind::Single {
                    vec![only_row(*width_em, *height_em, *baseline_fraction)]
                } else {
                    rows.to_vec()
                };
                Whole::Ready {
                    place: WholePlace::new(*width_em, *height_em, *numbers, page, window),
                    rows,
                }
            }
            Some(MathEntry::Failed { .. }) => Whole::Failed,
            _ => Whole::Pending,
        }
    }

    /// From where to where the picture of the whole is cut for one row: in the middle between
    /// what is drawn in it and in the next.
    fn cuts(&self, number: usize) -> [f32; 2] {
        let places = &self.base.places;
        let between = |above: usize| {
            let (above, below) = (places.get(above)?, places.get(above + 1)?);
            Some((above.ink_bottom_em + below.ink_top_em) / 2.)
        };
        [
            number.checked_sub(1).and_then(between).unwrap_or(0.),
            between(number).unwrap_or(self.base.height_em),
        ]
    }

    fn source_line(
        &self,
        row: &Row,
        font_size: Pixels,
        lit: Option<&Range<usize>>,
        selected: Option<&Range<usize>>,
        window: &Window,
        cx: &App,
    ) -> ShapedLine {
        // The same length, and all of it on one line.
        let text = row.text.replace(['\n', '\t', '\r'], " ");
        let colors = cx.theme().colors();
        let mut edges = vec![0, text.len()];
        for range in lit.into_iter().chain(selected) {
            edges.extend([range.start.min(text.len()), range.end.min(text.len())]);
        }
        edges.sort_unstable();
        edges.dedup();
        let contains = |range: Option<&Range<usize>>, at: usize| {
            range.is_some_and(|range| range.contains(&at))
        };
        let runs = edges
            .windows(2)
            .map(|edge| TextRun {
                len: edge[1] - edge[0],
                font: ThemeSettings::get_global(cx).buffer_font.clone(),
                color: if contains(lit, edge[0]) {
                    colors.text_accent
                } else if contains(selected, edge[0]) {
                    colors.editor_foreground
                } else {
                    colors.text_muted
                },
                background_color: contains(selected, edge[0])
                    .then(|| cx.theme().players().local().selection),
                underline: None,
                strikethrough: None,
            })
            .collect::<Vec<_>>();
        window
            .text_system()
            .shape_line(text.into(), font_size, &runs, None)
    }

    /// Which row and which place in its text is at a point of the window.
    fn at_point(&self, position: Point<Pixels>, only_open_row: bool) -> Option<(usize, usize)> {
        let motion = self.motion.borrow();
        let placed = motion.placed.as_ref()?;
        let at = position - motion.bounds.get()?.origin;
        if let Some(source) = &placed.source
            && source.top <= at.y
            && at.y < source.top + source.height
        {
            let row = self.rows.get(self.open)?;
            let offset = source.line.closest_index_for_x(at.x - source.left);
            return Some((
                self.open,
                row.text.floor_char_boundary(offset.min(row.text.len())),
            ));
        }
        let x = (at.x - placed.left) / placed.em;
        let y = (at.y - placed.top) / placed.em;
        let index = if only_open_row {
            self.open
        } else {
            nearest_row(
                placed.rows.iter().map(|(top, bottom, _)| (*top, *bottom)),
                y,
            )?
        };
        let (_, _, baseline) = placed.rows.get(index)?;
        let offset = self
            .drawing_of(index)
            .filter(|(drawing, _)| drawing.is_certain)
            .and_then(|(drawing, left)| drawing.offset_at(x - left, y - baseline));
        // Where a sign is not known for certain, the cursor goes to the start of the row.
        Some((index, offset.unwrap_or(0)))
    }
}

enum Whole {
    Pending,
    Ready {
        place: WholePlace,
        rows: Vec<RowPlace>,
    },
    Failed,
}

/// A part of a picture, whose left top is drawn `at`.
fn strip(
    picture: Svg,
    full: gpui::Size<f32>,
    part: Bounds<f32>,
    at: Point<Pixels>,
    em: Pixels,
) -> Div {
    div()
        .absolute()
        .left(at.x)
        .top(at.y)
        .w(em * part.size.width)
        .h(em * part.size.height)
        .overflow_hidden()
        .child(
            picture
                .absolute()
                .left(em * -part.origin.x)
                .top(em * -part.origin.y)
                .w(em * full.width)
                .h(em * full.height),
        )
}

fn formula_at<'a>(
    editor: &'a mut Editor,
    range: &Range<Anchor>,
    snapshot: &MultiBufferSnapshot,
) -> Option<&'a mut OpenFormula> {
    let start = range.start.to_offset(snapshot);
    editor
        .addon_mut::<LivePreviewAddon>()?
        .open_row
        .formulas
        .iter_mut()
        .find(|formula| formula.range.start.to_offset(snapshot) == start)
}

fn press(
    editor: &mut Editor,
    range: &Range<Anchor>,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let modifiers = event.modifiers;
    if modifiers.modified() && !(modifiers.shift && modifiers.number_of_modifiers() == 1) {
        return;
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(formula) = formula_at(editor, range, &snapshot) else {
        return;
    };
    let Some((row, offset)) = formula.at_point(event.position, false) else {
        return;
    };
    let head = formula.offset_in_note(row, offset, &snapshot);
    let (tail, head) = match event.click_count {
        1 if modifiers.shift => (
            formula.offset_in_note(formula.open, formula.tail, &snapshot),
            head,
        ),
        1 => (head, head),
        2 => {
            let sign = formula
                .drawing_of(row)
                .and_then(|(drawing, _)| drawing.sign_at(offset));
            match sign {
                Some(sign) => (
                    formula.offset_in_note(row, sign.start, &snapshot),
                    formula.offset_in_note(row, sign.end, &snapshot),
                ),
                None => (head, head),
            }
        }
        _ => (
            formula.offset_in_note(row, 0, &snapshot),
            formula.offset_in_note(row, usize::MAX, &snapshot),
        ),
    };
    formula.pressed_at = (event.click_count == 1).then_some(event.position);
    window.focus(&editor.focus_handle(cx), cx);
    select(editor, tail, head, window, cx);
    window.prevent_default();
    cx.stop_propagation();
}

/// Selects in the row the button went down in.
fn drag(
    editor: &mut Editor,
    range: &Range<Anchor>,
    event: &MouseMoveEvent,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(formula) = formula_at(editor, range, &snapshot) else {
        return;
    };
    let Some(pressed_at) = formula.pressed_at.filter(|_| formula.is_open()) else {
        return;
    };
    let moved = event.position - pressed_at;
    let is_near = moved.x.abs() < px(DRAG_STARTS) && moved.y.abs() < px(DRAG_STARTS);
    if is_near && formula.tail == formula.head {
        return;
    }
    let Some((row, offset)) = formula.at_point(event.position, true) else {
        return;
    };
    if offset == formula.head {
        return;
    }
    let tail = formula.offset_in_note(row, formula.tail, &snapshot);
    let head = formula.offset_in_note(row, offset, &snapshot);
    select(editor, tail, head, window, cx);
}

fn select(
    editor: &mut Editor,
    tail: usize,
    head: usize,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    // The page stays, since what was pressed is on it.
    editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
        selections.select_ranges([MultiBufferOffset(tail)..MultiBufferOffset(head)]);
    });
}
