use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use editor::{Editor, TextOverlayContext, display_map::ToDisplayPoint as _};
use gpui::{
    AnyElement, App, AvailableSpace, BorderStyle, Bounds, ContentMask, DispatchPhase, Entity, Font,
    FontStyle, Hsla, InteractiveElement as _, IntoElement as _, MouseDownEvent, ParentElement as _,
    Pixels, Point, ScrollEvent, SharedString, Size, Styled as _, Subscription, TextAlign, TextRun,
    WeakEntity, Window, WrappedLine, canvas, div, fill, linear_color_stop, linear_gradient, point,
    px, quad, size, transparent_black,
};
use markdown_live_preview::{
    BookStep, LayerElements, PageLayer, Thing, TintedBox, book_step, evening_line_as_drawn,
    evening_line_bounds, hint_words, note_font, sheet_is_laid, text_column, text_font,
    tinted_boxes,
};
use multi_buffer::ToOffset as _;
use theme::ActiveTheme as _;
use util::ResultExt as _;

use crate::room;

pub(super) const GAP: Pixels = px(10.);
const INSET: Pixels = px(3.);
const BAND_FADE: Pixels = px(40.);
const CORNER: Pixels = px(16.);
/// Between the words and what is said under them about the keys.
const HINT_GAP: Pixels = px(8.);
const HINT_SIZE: Pixels = px(15.);
const HINT_ROW: Pixels = px(20.);
const HINT_BETWEEN: Pixels = px(14.);
/// The least width of a margin that takes words, in ems of the text.
const MARGIN_EMS: f32 = 12.;

#[derive(Clone, Copy)]
pub(super) enum Scene {
    Ask,
    Wash {
        pen: f32,
        dusk: f32,
        cross_fade: bool,
    },
}

/// How wide the two things are that the hint says.
#[derive(Clone, Copy)]
struct Hint([Pixels; 2]);

impl Hint {
    fn words(cx: &App) -> [String; 2] {
        let key = |name| ui::text_for_keystroke(&Default::default(), name, cx);
        [
            format!("{} ends the evening here.", key("enter")),
            format!("{} goes back to the note.", key("escape")),
        ]
    }

    fn measure(window: &Window, cx: &App) -> Self {
        Self(Self::words(cx).map(|words| {
            let run = TextRun {
                len: words.len(),
                font: note_font(cx),
                color: transparent_black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let system = window.text_system();
            system
                .shape_line(words.into(), HINT_SIZE, &[run], None)
                .width
        }))
    }

    fn height(self, width: Pixels) -> Pixels {
        let [end, back] = self.0;
        let rows = if end + HINT_BETWEEN + back <= width {
            1.
        } else {
            2.
        };
        HINT_GAP + HINT_ROW * rows
    }

    fn draw(evening: WeakEntity<super::Evening>, cx: &App) -> AnyElement {
        let [end, back] = Self::words(cx);
        let leaving = evening.clone();
        div()
            .flex()
            .flex_wrap()
            .w_full()
            .gap_x(HINT_BETWEEN)
            .font(note_font(cx))
            .text_size(HINT_SIZE)
            .line_height(HINT_ROW)
            .child(hint_words("evening-end", end, cx, move |window, cx| {
                evening
                    .update(cx, |evening, cx| {
                        evening.confirm(window, cx);
                        cx.notify();
                    })
                    .ok();
            }))
            .child(hint_words("evening-back", back, cx, move |_, cx| {
                leaving.update(cx, |_, cx| cx.emit(gpui::DismissEvent)).ok();
            }))
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Placement {
    pub(super) page: Bounds<Pixels>,
    pub(super) line: Bounds<Pixels>,
    pub(super) field: Bounds<Pixels>,
    column_left: Pixels,
    column_right: Pixels,
    ground: Hsla,
    tint: Option<TintedBox>,
    has_sheet: bool,
    /// Room was opened in the page for the words.
    has_room: bool,
    /// The line, and with it all of its step on a page set like a book.
    pub(super) lit: Bounds<Pixels>,
    /// Set for a line of such a step, of which the words cover nothing.
    pub(super) step: Option<BookStep>,
    /// The page must open below the step for the words.
    is_over_the_page: bool,
    em: Pixels,
    /// What is said under the words. Its room is kept when it has gone, so that the page is still.
    hint: Option<Hint>,
}

impl Placement {
    /// Whether the page is to be opened for the words. On a page set like a book they stand in a
    /// free place if there is one.
    pub(super) fn wants_room(self) -> bool {
        self.step.is_none() || self.is_over_the_page || self.has_room
    }

    /// Where the words end, with what is said under them.
    pub(super) fn foot(self) -> Pixels {
        let hint = self.hint;
        self.field.bottom() + hint.map_or(px(0.), |hint| hint.height(self.field.size.width))
    }

    pub(super) fn pen(self) -> Bounds<Pixels> {
        let end = self.line.left() - px(10.);
        let length = px(21.).min((end - self.page.left() + px(12.)).max(px(8.)));
        Bounds::new(
            point(end - length, self.line.bottom()),
            size(length, px(2.)),
        )
    }

    fn patch(self, words: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
        let light = self.lit.union(&self.pen()).union(&words);
        let mut patch = box_at(
            light.left() - px(28.),
            light.top() - px(18.),
            light.right() + px(28.),
            light.bottom() + px(18.),
        );
        if let Some(next) = self.step.and_then(|step| step.next_top) {
            // The dimming begins with what is next, not in the middle of it.
            patch.size.height = next.max(words.bottom()) - patch.top();
        }
        snap(patch.intersect(&self.page), window)
    }

    /// What the night of the morning leaves as it is, `spread` around it.
    pub(super) fn hole(self, spread: Pixels) -> Bounds<Pixels> {
        let mut hole = self.lit.dilate(spread);
        if let Some(next) = self.step.and_then(|step| step.next_top) {
            hole.size.height = next - hole.top();
        }
        hole
    }

    /// A step can leave room below or beside it. Otherwise open the page below it,
    /// both while typing and when the same words are shown again.
    pub(super) fn set_words<T>(&mut self, mut shape: impl FnMut(&Self) -> (T, Pixels)) -> T {
        let Some(step) = self.step else {
            let (words, height) = shape(self);
            self.field.size.height = height;
            return words;
        };
        self.field.origin.y = self.lit.bottom() + GAP;
        let below = self.field;
        let (words, height) = shape(self);
        self.field.size.height = height;
        if self.foot() <= step.next_top.unwrap_or(self.page.bottom()) {
            return words;
        }
        let left = self.column_right + GAP;
        let width = self.page.right() - INSET - left;
        if width >= self.em * MARGIN_EMS {
            self.field = Bounds::new(point(left, self.line.top()), size(width, height));
            let (words, height) = shape(self);
            self.field.size.height = height;
            if self.foot() <= self.page.bottom() {
                return words;
            }
        }
        self.field = below;
        self.field.size.height = height;
        self.is_over_the_page = true;
        words
    }
}

pub(super) struct Paper {
    note: WeakEntity<Editor>,
    line: RefCell<Thing>,
    /// The line was looked for on the page as this evening shows it. What was drawn before that
    /// can have been pushed apart, as by the line in which good night was said.
    line_is_settled: Cell<bool>,
    line_removed: Cell<bool>,
    place: Cell<Option<Placement>>,
    boxes: RefCell<Vec<TintedBox>>,
    pen_from: Cell<Option<Point<Pixels>>>,
    face: RefCell<Option<(Font, Pixels)>>,
    tried_scroll: Cell<Option<Size<Pixels>>>,
    active: Rc<Cell<bool>>,
    original_scroll: Point<f64>,
    resting_words: Rc<RefCell<Option<SharedString>>>,
    dawn_keys: RefCell<Option<Subscription>>,
}

impl Paper {
    pub fn new(note: &Entity<Editor>, line: Thing, original_scroll: Point<f64>) -> Self {
        Self {
            note: note.downgrade(),
            line: RefCell::new(line),
            line_is_settled: Cell::new(false),
            line_removed: Cell::new(false),
            place: Cell::new(None),
            boxes: RefCell::default(),
            pen_from: Cell::new(None),
            face: RefCell::default(),
            tried_scroll: Cell::new(None),
            active: Rc::new(Cell::new(true)),
            original_scroll,
            resting_words: Rc::default(),
            dawn_keys: RefCell::default(),
        }
    }

    pub fn stop(&self) {
        self.active.set(false);
    }

    pub fn line(&self) -> Option<Thing> {
        (!self.line_removed.get()).then(|| self.line.borrow().clone())
    }

    /// From now on it stays the line that it is.
    pub fn settle_line(&self) {
        self.line_is_settled.set(true);
    }

    pub fn note_edited(&self, note: &Entity<Editor>, cx: &App) {
        self.tried_scroll.set(None);
        let text = note.read(cx).buffer().read(cx).snapshot(cx);
        let range = self.line.borrow().range.clone();
        let start = range.start.to_offset(&text);
        let end = range.end.to_offset(&text);
        if start >= end
            || (!range.start.is_valid(&text) && !range.end.is_valid(&text))
            || text
                .text_for_range(start..end)
                .all(|part| part.trim().is_empty())
        {
            self.line_removed.set(true);
            self.place.set(None);
        }
    }

    pub fn put_page_back(
        &self,
        note: &mut Editor,
        window: &mut Window,
        cx: &mut gpui::Context<Editor>,
    ) {
        if self.tried_scroll.get().is_some() || room::has_moved(cx.entity_id(), cx) {
            note.set_scroll_position(self.original_scroll, window, cx);
        }
    }

    pub fn leave_words(&self, words: SharedString, window: &Window, cx: &mut App) {
        self.stop();
        self.resting_words.replace(Some(words));
        let words = Rc::downgrade(&self.resting_words);
        let note = self.note.clone();
        let id = window.window_handle();
        self.dawn_keys
            .replace(Some(cx.intercept_keystrokes(move |_, window, cx| {
                if window.window_handle() == id
                    && let Some(words) = words.upgrade()
                    && words.take().is_some()
                {
                    // At once: what the key opens may want the room in the page.
                    note.update(cx, room::give_back).ok();
                    window.refresh();
                }
            })));
    }

    pub fn prepaint(
        &self,
        scene: Scene,
        words: SharedString,
        input: Option<Entity<Editor>>,
        evening: WeakEntity<super::Evening>,
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        let viewport = Bounds::new(Point::default(), window.viewport_size());
        let colors = cx.theme().colors();
        let ground = colors.editor_background;
        let ink = colors.editor_foreground;
        let accent = colors.text_accent;
        let mut frame = Frame {
            scene,
            viewport,
            place: None,
            ground,
            boxes: self.boxes.borrow().clone(),
            night: night_ground(ground, ink),
            light_page: ground.l > ink.l,
            accent,
            field: None,
            hint: None,
            words: Words::default(),
            pen_from: self.pen_from.get(),
        };
        if let Some(mut place) = self.place.get()
            && let Some((font, font_size)) = self.face.borrow().clone()
        {
            place.hint = Some(Hint::measure(window, cx));
            if let Some(input) = input {
                let written = input.read(cx).text(cx);
                let shown = if written.is_empty() {
                    SharedString::from(super::QUESTION)
                } else {
                    written.into()
                };
                place.set_words(|place| {
                    let words =
                        Words::shape(shown.clone(), place, font.clone(), font_size, ink, window);
                    ((), words.height().max(font_size * 1.28))
                });
                let mut field = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .occlude()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(input.clone())
                    .into_any_element();
                place.field.size.height = field
                    .layout_as_root(
                        size(
                            AvailableSpace::Definite(place.field.size.width),
                            AvailableSpace::MaxContent,
                        ),
                        window,
                        cx,
                    )
                    .height;
                field.prepaint_at(place.field.origin, window, cx);
                let mut hint = Hint::draw(evening, cx);
                hint.layout_as_root(
                    size(
                        AvailableSpace::Definite(place.field.size.width),
                        AvailableSpace::MaxContent,
                    ),
                    window,
                    cx,
                );
                let under = point(place.field.left(), place.field.bottom() + HINT_GAP);
                hint.prepaint_at(under, window, cx);
                frame.hint = Some(hint);
                // On a page set like a book the words stand in a free place, if there is one.
                if let Some(note) = self.note.upgrade()
                    && place.wants_room()
                {
                    let active = self.active.clone();
                    let is_wanted = move || active.get();
                    let line = self.line.borrow().clone();
                    room::make(&note, &line, place, is_wanted, window, cx);
                }
                if let Some(text) = input.read(cx).drawn_text() {
                    let caret = input
                        .read(cx)
                        .selections
                        .newest_anchor()
                        .head()
                        .to_display_point(text.snapshot());
                    if let Some(row) = text.row_bounds(caret.row()) {
                        self.pen_from.set(Some(point(row.right(), row.top())));
                    }
                }
                frame.field = Some(field);
            } else {
                frame.words = place.set_words(|place| {
                    let words =
                        Words::shape(words.clone(), place, font.clone(), font_size, ink, window);
                    let height = words.height();
                    (words, height)
                });
            }
            frame.place = Some(place);
        }
        frame
    }

    /// Returns whether the page is about to move.
    fn keep_visible(
        &self,
        page: &TextOverlayContext,
        line: Option<Bounds<Pixels>>,
        note: &Entity<Editor>,
        window: &Window,
        cx: &App,
    ) -> bool {
        if self.line_removed.get()
            // Once it is drawn, the room for the words takes care of the lower edge.
            || line.is_some_and(|line| line.top() > page.text_bounds.top())
            || line.is_some() && room::has_moved(note.entity_id(), cx)
            || self.tried_scroll.get() == Some(page.text_bounds.size)
        {
            return false;
        }
        self.tried_scroll.set(Some(page.text_bounds.size));
        let note = note.downgrade();
        let start = self.line.borrow().range.start;
        let room = f64::from(page.text_bounds.size.height / page.line_height);
        // Of a paragraph that is partly in sight, only what is missing comes back, and not under a
        // pinned question.
        let above = if line.is_some() { 4. } else { room * 0.38 };
        let active = self.active.clone();
        window.on_next_frame(move |window, cx| {
            if active.get()
                && let Some(note) = note.upgrade()
            {
                note.update(cx, |note, cx| {
                    let map = note.display_snapshot(cx);
                    let row = f64::from(start.to_display_point(&map).row().0);
                    let top = map.row_for_visual_y((map.visual_y_for_row(row) - above).max(0.));
                    let mut scroll = note.scroll_position(cx);
                    scroll.y = top;
                    note.set_scroll_position(scroll, window, cx);
                });
            }
        });
        true
    }
}

impl PageLayer for Paper {
    // At dawn the words can stay, but the sheet no longer hides the page.
    fn keeps_from_view(&self, _: &Editor) -> bool {
        self.active.get()
    }

    fn draw(
        &self,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        let resting = self.resting_words.borrow().clone();
        if self.line_removed.get() || (!self.active.get() && resting.is_none()) {
            room::give_back_soon(note, window, cx);
            self.place.set(None);
            self.dawn_keys.take();
            return LayerElements::default();
        }
        let (font, font_size) = text_font(note, cx);
        self.face.replace(Some((font.clone(), font_size)));
        if !self.line_is_settled.replace(true)
            && let Some(line) = evening_line_as_drawn(note, cx)
        {
            self.line.replace(line);
        }
        let thing = self.line.borrow().clone();
        let line = evening_line_bounds(note, &thing, cx);
        if self.active.get() && self.keep_visible(page, line, note, window, cx) {
            // Room for the words is made where the line comes to stand.
            self.place.set(None);
            return LayerElements::default();
        }
        let boxes = tinted_boxes(note, cx);
        let step = book_step(note, &thing, cx);
        let place = line
            .map(|line| placement(page, line, step, note, &boxes, &font, font_size, window, cx));
        self.place.set(place);
        self.boxes.replace(boxes);
        let Some((words, mut place)) = resting.zip(place) else {
            return LayerElements::default();
        };
        place.hint = Some(Hint::measure(window, cx));
        let ink = cx.theme().colors().editor_foreground;
        let layout = place.set_words(|place| {
            let layout = Words::shape(words.clone(), place, font.clone(), font_size, ink, window);
            let height = layout.height();
            (layout, height)
        });
        if place.wants_room() {
            let resting = Rc::downgrade(&self.resting_words);
            let is_wanted = move || {
                resting
                    .upgrade()
                    .is_some_and(|words| words.borrow().is_some())
            };
            room::make(note, &thing, place, is_wanted, window, cx);
        }
        let words = self.resting_words.clone();
        LayerElements {
            over_page: Some(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| {
                        paint_band(place, 1., window);
                        layout.paint(place.field.origin, window, cx);
                        let on_click = words.clone();
                        window.on_mouse_event(move |_: &MouseDownEvent, phase, window, _| {
                            clear_on_hand(&on_click, phase, window);
                        });
                        window.on_mouse_event(move |_: &ScrollEvent, phase, window, _| {
                            clear_on_hand(&words, phase, window);
                        });
                    },
                )
                .size_full()
                .into_any_element(),
            ),
            foot: None,
        }
    }

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        false
    }
}

pub(super) fn placement(
    page: &TextOverlayContext,
    line: Bounds<Pixels>,
    step: Option<BookStep>,
    note: &Entity<Editor>,
    boxes: &[TintedBox],
    font: &Font,
    font_size: Pixels,
    window: &Window,
    cx: &App,
) -> Placement {
    let column = text_column(page, note, window, cx);
    let bounds = page.text_bounds;
    let column_left = bounds.left() + column.left;
    let right = (column_left + column.width).min(bounds.right() - INSET);
    let em = window
        .text_system()
        .em_layout_width(window.text_system().resolve_font(font), font_size);
    let left = line.left().min(right - em * 28.).max(column_left);
    let tint = boxes
        .iter()
        .rfind(|tinted| tinted.bounds.contains(&line.center()))
        .copied();
    Placement {
        page: bounds,
        line: line.intersect(&bounds),
        field: Bounds::new(
            point(left, line.bottom() + GAP),
            size((right - left).max(px(1.)), font_size * 1.28),
        ),
        column_left,
        column_right: column_left + column.width,
        lit: step
            .map_or(line, |step| line.union(&step.bounds))
            .intersect(&bounds),
        step,
        is_over_the_page: false,
        em,
        hint: None,
        ground: tint.map_or_else(|| cx.theme().colors().editor_background, |tint| tint.color),
        tint,
        has_sheet: sheet_is_laid(note.read(cx)),
        has_room: room::is_made(note, cx),
    }
}

fn clear_on_hand(words: &RefCell<Option<SharedString>>, phase: DispatchPhase, window: &mut Window) {
    if phase == DispatchPhase::Capture && words.take().is_some() {
        window.refresh();
    }
}

#[derive(Default)]
pub(super) struct Words {
    lines: Vec<WrappedLine>,
    line_height: Pixels,
}

impl Words {
    pub(super) fn shape(
        text: SharedString,
        place: &Placement,
        mut font: Font,
        size: Pixels,
        ink: Hsla,
        window: &Window,
    ) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        font.style = FontStyle::Italic;
        let text_system = window.text_system();
        let em = text_system
            .em_width(text_system.resolve_font(&font), size)
            .log_err()
            .unwrap_or(size);
        let runs = [TextRun {
            len: text.len(),
            font,
            color: ink,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
        let lines = window.text_system().shape_text(
            text,
            size,
            &runs,
            Some((place.field.size.width - 2 * em).max(px(1.))),
            None,
        );
        Self {
            lines: lines.log_err().unwrap_or_default().into_vec(),
            line_height: size * 1.28,
        }
    }

    pub(super) fn height(&self) -> Pixels {
        self.lines
            .iter()
            .map(|line| line.size(self.line_height).height)
            .sum()
    }

    fn bounds(&self, origin: Point<Pixels>) -> Bounds<Pixels> {
        let width = self
            .lines
            .iter()
            .map(|line| line.width())
            .max()
            .unwrap_or(px(0.));
        Bounds::new(origin, size(width, self.height()))
    }

    pub(super) fn paint(&self, mut origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        for line in &self.lines {
            line.paint(origin, self.line_height, TextAlign::Left, None, window, cx)
                .log_err();
            origin.y += line.size(self.line_height).height;
        }
    }
}

pub(super) struct Frame {
    scene: Scene,
    viewport: Bounds<Pixels>,
    place: Option<Placement>,
    ground: Hsla,
    boxes: Vec<TintedBox>,
    night: Hsla,
    light_page: bool,
    accent: Hsla,
    field: Option<AnyElement>,
    hint: Option<AnyElement>,
    words: Words,
    pen_from: Option<Point<Pixels>>,
}

impl Frame {
    pub fn paint(&mut self, window: &mut Window, cx: &mut App) {
        let Some(place) = self.place else {
            if let Scene::Wash { dusk, .. } = self.scene {
                window.paint_quad(fill(self.viewport, self.night.opacity(ease(dusk))));
            }
            return;
        };
        match self.scene {
            Scene::Ask => {
                paint_band(place, 1., window);
                if let Some(field) = &mut self.field {
                    field.paint(window, cx);
                }
                if let Some(hint) = &mut self.hint {
                    hint.paint(window, cx);
                }
            }
            Scene::Wash {
                pen,
                dusk,
                cross_fade,
            } => {
                let dusk = ease(dusk);
                let patch = place.patch(self.words.bounds(place.field.origin), window);
                let feather = if cross_fade {
                    px(22.)
                } else {
                    px(22.) + px(198.) * (1. - dusk)
                };
                if !place.has_sheet && !self.words.lines.is_empty() {
                    paint_band(place, 1., window);
                }
                if dusk > 0. {
                    self.paint_plates(place, dusk, window);
                }
                self.words.paint(place.field.origin, window, cx);
                paint_pen(
                    place,
                    self.pen_from,
                    pen,
                    dusk,
                    cross_fade,
                    self.accent,
                    window,
                );
                if dusk > 0. {
                    if self.light_page {
                        window.paint_quad(fill(self.viewport, self.night.opacity(dusk * 0.10)));
                    }
                    paint_night(self.viewport, patch, feather, self.night, dusk, window);
                }
            }
        }
    }
    fn paint_plates(&self, place: Placement, dusk: f32, window: &mut Window) {
        let line = snap(place.lit, window);
        for plate in around(self.viewport, line) {
            if plate.is_empty() {
                continue;
            }
            window.paint_quad(fill(plate, self.ground.opacity(dusk)));
            window.with_content_mask(Some(ContentMask { bounds: plate }), |window| {
                for tinted in &self.boxes {
                    if !plate.intersect(&tinted.bounds).is_empty() {
                        window.paint_quad(
                            fill(tinted.bounds, tinted.color.opacity(dusk))
                                .corner_radii(tinted.corner),
                        );
                    }
                }
            });
        }
    }
}

pub(super) fn ease(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

fn box_at(left: Pixels, top: Pixels, right: Pixels, bottom: Pixels) -> Bounds<Pixels> {
    Bounds::from_corners(point(left, top), point(right, bottom))
}

fn snap(bounds: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
    let scale = window.scale_factor();
    let snap = |value: Pixels| (value * scale).round() / scale;
    box_at(
        snap(bounds.left()),
        snap(bounds.top()),
        snap(bounds.right()),
        snap(bounds.bottom()),
    )
}

pub(super) fn night_ground(ground: Hsla, ink: Hsla) -> Hsla {
    if ground.l > ink.l {
        Hsla {
            l: (ink.l * 0.62).clamp(0.075, 0.19),
            a: 1.,
            ..ink
        }
    } else {
        Hsla {
            l: ground.l * 0.63,
            a: 1.,
            ..ground
        }
    }
}

pub(super) fn paint_band(place: Placement, opacity: f32, window: &mut Window) {
    // With room of their own the words need nothing dimmed under them.
    if place.has_room && place.step.is_none() {
        return;
    }
    let (top, bottom, right) = match place.step {
        // All of the step stays clear, and what is dimmed begins with what is next.
        Some(step) => {
            let top = place.lit.bottom();
            let next = step.next_top.unwrap_or(top);
            if place.is_over_the_page {
                // Behind all of the words, also where the page ends right below the step.
                (
                    top.min(place.field.top()),
                    next.max(place.foot()),
                    place.column_right,
                )
            } else {
                (top, next, place.column_right)
            }
        }
        None => (place.line.bottom(), place.foot(), place.field.right()),
    };
    let bottom = bottom.min(place.page.bottom());
    let left = place.column_left - INSET;
    let right = right + INSET;
    let ground = place.ground.opacity(opacity);
    let paint = |window: &mut Window, strip: Bounds<Pixels>, background: gpui::Background| {
        if let Some(tint) = place.tint {
            // Paint the original silhouette through the strip to preserve the callout's corners.
            let bounds = strip.intersect(&tint.bounds);
            if !bounds.is_empty() {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    window.paint_quad(fill(tint.bounds, background).corner_radii(tint.corner));
                });
            }
        } else {
            window.paint_quad(fill(strip, background));
        }
    };
    if bottom > top {
        paint(window, box_at(left, top, right, bottom), ground.into());
    }
    if !place.has_sheet {
        let end = (bottom + BAND_FADE).min(place.page.bottom());
        let visible_end = place.tint.map_or(end, |tint| end.min(tint.bounds.bottom()));
        if visible_end > bottom {
            let at = |y: Pixels| {
                place.tint.map_or((y - bottom) / (end - bottom), |tint| {
                    (y - tint.bounds.top()) / tint.bounds.size.height
                })
            };
            let remaining = (end - visible_end) / (end - bottom);
            paint(
                window,
                box_at(left, bottom, right, visible_end),
                linear_gradient(
                    180.,
                    linear_color_stop(ground, at(bottom)),
                    linear_color_stop(ground.opacity(remaining), at(visible_end)),
                ),
            );
        }
    }
}

fn around(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> [Bounds<Pixels>; 4] {
    [
        box_at(outer.left(), outer.top(), outer.right(), inner.top()),
        box_at(outer.left(), inner.bottom(), outer.right(), outer.bottom()),
        box_at(outer.left(), inner.top(), inner.left(), inner.bottom()),
        box_at(inner.right(), inner.top(), outer.right(), inner.bottom()),
    ]
}

pub(super) fn paint_night(
    viewport: Bounds<Pixels>,
    patch: Bounds<Pixels>,
    feather: Pixels,
    night: Hsla,
    dusk: f32,
    window: &mut Window,
) {
    let scale = window.scale_factor();
    let device_width = (feather * scale).round();
    let steps = usize::from(device_width).clamp(1, 36);
    let diagonal = f32::from(viewport.size.width).hypot(f32::from(viewport.size.height));
    let width = px((diagonal * scale).ceil() / scale);
    // Each cutout adds only the difference in opacity. Adjacent contours share
    // the same painted ground even at their antialiased corners.
    let mut previous = 0.;
    for step in 0..steps {
        let fraction = step as f32 / steps as f32;
        let offset = (device_width * fraction).round() / scale;
        let coverage = dusk * ease((step + 1) as f32 / steps as f32);
        let opacity = (coverage - previous) / (1. - previous);
        previous = coverage;
        window.paint_quad(quad(
            snap(patch.dilate(width + offset), window),
            CORNER + width + offset,
            transparent_black(),
            width,
            night.opacity(opacity),
            BorderStyle::Solid,
        ));
    }
}

fn paint_pen(
    place: Placement,
    from: Option<Point<Pixels>>,
    progress: f32,
    dusk: f32,
    cross_fade: bool,
    ink: Hsla,
    window: &mut Window,
) {
    let pen = place.pen();
    let foot = place.field.bottom() + px(4.);
    let from = from.unwrap_or(place.field.origin);
    let drop = ease((progress / 0.18).min(1.));
    let slide = ease(((progress - 0.18) / 0.44).clamp(0., 1.));
    let rise = ease(((progress - 0.62) / 0.23).clamp(0., 1.));
    let lie = ease(((progress - 0.78) / 0.22).clamp(0., 1.));
    let x = from.x + (pen.left() - from.x) * slide;
    // The pen goes beneath the words before it crosses to the margin.
    let below_words = from.y + (foot - from.y) * drop;
    let y = below_words + (pen.top() - below_words) * rise;
    let width = px(2.) + (pen.size.width - px(2.)) * lie;
    let stroke = px(16.) * (1. - drop) + px(11.) * drop;
    let height = stroke * (1. - lie) + pen.size.height * lie;
    let alpha = if cross_fade { dusk } else { 1. };
    window.paint_quad(fill(
        Bounds::new(point(x, y), size(width, height)),
        ink.opacity(alpha),
    ));
}
