use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use editor::{
    Editor, TextOverlayContext,
    display_map::{DisplayRow, ToDisplayPoint as _},
};
use gpui::{
    AnyElement, App, Bounds, DispatchPhase, Entity, Hsla, InteractiveElement as _,
    IntoElement as _, MouseDownEvent, ParentElement as _, Pixels, Point, SharedString, Size,
    Styled as _, Subscription, Window, canvas, div, fill, linear_color_stop, linear_gradient,
    point, px, size,
};
use markdown_live_preview::{
    LayerElements, PageLayer, Thing, evening_line_bounds, text_column, text_font,
};
use theme::ActiveTheme as _;

const GAP: Pixels = px(13.);
const INSET: Pixels = px(3.);

#[derive(Clone, Copy)]
pub(super) enum Scene {
    Ask,
    Wash {
        pen: f32,
        dusk: f32,
        cross_fade: bool,
    },
}

#[derive(Clone, Copy)]
struct Placement {
    page: Bounds<Pixels>,
    line: Bounds<Pixels>,
    words: Bounds<Pixels>,
}

pub(super) struct Paper {
    pub line: Thing,
    place: Cell<Option<Placement>>,
    pen_from: Cell<Option<Pixels>>,
    face: RefCell<Option<(gpui::Font, Pixels)>>,
    tried_scroll: Cell<Option<Size<Pixels>>>,
    active: Rc<Cell<bool>>,
    original_scroll: Point<f64>,
    resting_words: Rc<RefCell<Option<SharedString>>>,
    dawn_keys: RefCell<Option<Subscription>>,
}

impl Paper {
    pub fn new(line: Thing, original_scroll: Point<f64>) -> Self {
        Self {
            line,
            place: Cell::new(None),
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

    pub fn put_page_back(
        &self,
        note: &mut Editor,
        window: &mut Window,
        cx: &mut gpui::Context<Editor>,
    ) {
        if self.tried_scroll.get().is_some() {
            note.set_scroll_position(self.original_scroll, window, cx);
        }
    }

    pub fn leave_words(&self, words: SharedString, window: &Window, cx: &mut App) {
        self.stop();
        self.resting_words.replace(Some(words));
        let words = Rc::downgrade(&self.resting_words);
        let id = window.window_handle();
        self.dawn_keys
            .replace(Some(cx.intercept_keystrokes(move |_, window, _| {
                if window.window_handle() == id
                    && let Some(words) = words.upgrade()
                    && words.take().is_some()
                {
                    window.refresh();
                }
            })));
    }

    pub fn prepaint(
        &self,
        scene: Scene,
        words: SharedString,
        input: Option<Entity<Editor>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Frame> {
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let colors = cx.theme().colors();
        let ground = colors.editor_background;
        let ink = colors.editor_foreground;
        let accent = colors.text_accent;
        let place = self.place.get();
        let mut element = None;
        if let Some(place) = place {
            match (scene, input) {
                (Scene::Ask, Some(input)) => {
                    let mut field = div()
                        .size_full()
                        .bg(ground)
                        .occlude()
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(input.clone())
                        .into_any_element();
                    field.prepaint_as_root(place.words.origin, place.words.size.into(), window, cx);
                    self.pen_from.set(
                        input
                            .read(cx)
                            .drawn_text()
                            .and_then(|text| text.row_bounds(DisplayRow(0)))
                            .map(|line| line.right()),
                    );
                    element = Some(field);
                }
                (
                    Scene::Wash {
                        dusk, cross_fade, ..
                    },
                    _,
                ) if !words.is_empty() => {
                    let dusk = ease(dusk);
                    let night = night_ground(ground, ink);
                    let light_page = ground.l > ink.l;
                    let aperture = expanding_pool(place, dusk, cross_fade);
                    let in_pool = aperture.contains(&place.words.origin);
                    let amount = if in_pool {
                        pool_shade(light_page) * dusk
                    } else {
                        dusk
                    };
                    let background = mix(ground, night, amount);
                    let text = if light_page && background.l < 0.46 {
                        ground
                    } else {
                        ink
                    };
                    let (font, size) = self.face.borrow().clone()?;
                    let mut words = words_on_page(words, background, text, font, size);
                    words.prepaint_as_root(place.words.origin, place.words.size.into(), window, cx);
                    element = Some(words);
                }
                _ => {}
            }
        }
        Some(Frame {
            scene,
            viewport,
            place,
            ground,
            ink,
            accent,
            element,
            pen_from: self.pen_from.get(),
        })
    }

    fn keep_visible(
        &self,
        page: &TextOverlayContext,
        visible: bool,
        note: &Entity<Editor>,
        window: &Window,
    ) {
        if visible || self.tried_scroll.get() == Some(page.text_bounds.size) {
            return;
        }
        self.tried_scroll.set(Some(page.text_bounds.size));
        let note = note.downgrade();
        let line = self.line.range.start;
        let room = f64::from(page.text_bounds.size.height / page.line_height);
        let active = self.active.clone();
        window.on_next_frame(move |window, cx| {
            if active.get()
                && let Some(note) = note.upgrade()
            {
                note.update(cx, |note, cx| {
                    let map = note.display_snapshot(cx);
                    let row = f64::from(line.to_display_point(&map).row().0);
                    let top =
                        map.row_for_visual_y((map.visual_y_for_row(row) - room * 0.38).max(0.));
                    let mut scroll = note.scroll_position(cx);
                    scroll.y = top;
                    note.set_scroll_position(scroll, window, cx);
                });
            }
        });
    }
}

impl PageLayer for Paper {
    fn draw(
        &self,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        let resting = self.resting_words.borrow().clone();
        if !self.active.get() && resting.is_none() {
            self.dawn_keys.take();
            return LayerElements::default();
        }
        let column = text_column(page, note, window, cx);
        let (font, font_size) = text_font(note, cx);
        self.face.replace(Some((font.clone(), font_size)));
        let height = font_size * 1.28;
        let bounds = page.text_bounds;
        let line = evening_line_bounds(note, &self.line, cx);
        let fits = line.is_some_and(|line| {
            line.top() > bounds.top() && line.bottom() + GAP + height <= bounds.bottom()
        });
        if self.active.get() {
            self.keep_visible(page, fits, note, window);
        }
        let place = line.map(|line| {
            let right = (bounds.left() + column.left + column.width).min(bounds.right() - INSET);
            let left = line
                .left()
                .min((right - font_size * 12.).max(bounds.left() + INSET));
            let top = (line.bottom() + GAP).min((bounds.bottom() - height).max(bounds.top()));
            Placement {
                page: bounds,
                line: line.intersect(&bounds),
                words: Bounds::new(point(left, top), size((right - left).max(px(0.)), height)),
            }
        });
        self.place.set(place);
        let Some((words, place)) = resting.zip(place) else {
            return LayerElements::default();
        };
        let colors = cx.theme().colors();
        let element = words_on_page(
            words,
            colors.editor_background,
            colors.editor_foreground,
            font,
            font_size,
        );
        let words = self.resting_words.clone();
        LayerElements {
            over_page: Some(
                div()
                    .size_full()
                    .child(
                        div()
                            .absolute()
                            .left(place.words.left() - bounds.left())
                            .top(place.words.top() - bounds.top())
                            .w(place.words.size.width)
                            .child(element),
                    )
                    .child(canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            window.on_mouse_event(move |_: &MouseDownEvent, phase, window, _| {
                                if phase == DispatchPhase::Capture && words.take().is_some() {
                                    window.refresh();
                                }
                            });
                        },
                    ))
                    .into_any_element(),
            ),
            foot: None,
        }
    }

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        false
    }
}

fn words_on_page(
    words: SharedString,
    ground: Hsla,
    ink: Hsla,
    font: gpui::Font,
    size: Pixels,
) -> AnyElement {
    div()
        .w_full()
        .overflow_hidden()
        .bg(ground)
        .font(font)
        .italic()
        .text_size(size)
        .line_height(size * 1.28)
        .text_color(ink)
        .child(words)
        .into_any_element()
}

pub(super) struct Frame {
    scene: Scene,
    viewport: Bounds<Pixels>,
    place: Option<Placement>,
    ground: Hsla,
    ink: Hsla,
    accent: Hsla,
    element: Option<AnyElement>,
    pen_from: Option<Pixels>,
}

impl Frame {
    pub fn paint(&mut self, window: &mut Window, cx: &mut App) {
        if let Scene::Wash {
            pen,
            dusk,
            cross_fade,
        } = self.scene
        {
            let dusk = ease(dusk);
            let night = night_ground(self.ground, self.ink);
            if let Some(place) = self.place {
                let opening = expanding_pool(place, dusk, cross_fade);
                let light_page = self.ground.l > self.ink.l;
                let tint = pool_shade(light_page) * dusk;
                let within = mix(self.ground, night, tint);
                shade(self.viewport, opening, night, within, dusk, tint, window);
                let accent = if light_page {
                    mix(self.accent, self.ground, dusk * 0.66)
                } else {
                    self.accent
                };
                paint_pen(place, self.pen_from, pen, dusk, cross_fade, accent, window);
            } else if dusk > 0. {
                window.paint_quad(fill(self.viewport, night.opacity(dusk)));
            }
        }
        if let Some(element) = &mut self.element {
            element.paint(window, cx);
        }
    }
}

fn ease(progress: f32) -> f32 {
    progress * progress * (3. - 2. * progress)
}

fn mix(from: Hsla, to: Hsla, fraction: f32) -> Hsla {
    from.alpha(1.).blend(to.alpha(fraction))
}

fn night_ground(ground: Hsla, ink: Hsla) -> Hsla {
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

fn pool_shade(light_page: bool) -> f32 {
    if light_page { 0.62 } else { 0.32 }
}

fn expanding_pool(place: Placement, dusk: f32, cross_fade: bool) -> Bounds<Pixels> {
    let line = place.line;
    let openness = if cross_fade { 0. } else { 1. - dusk };
    let top = line.top() - INSET + (place.page.top() - line.top()) * openness;
    let bottom = line.bottom() + INSET + (place.page.bottom() - line.bottom()) * openness;
    let left = line.left() - INSET + (place.page.left() - line.left()) * openness;
    let right = line.right() + INSET + (place.page.right() - line.right()) * openness;
    Bounds::new(point(left, top), size(right - left, bottom - top))
}

fn shade(
    viewport: Bounds<Pixels>,
    opening: Bounds<Pixels>,
    night: Hsla,
    within: Hsla,
    dusk: f32,
    tint: f32,
    window: &mut Window,
) {
    if dusk <= 0. {
        return;
    }
    let opening = opening.intersect(&viewport);
    let dark = night.opacity(dusk);
    let edge = within.opacity(dusk);
    let soft = px(12.) + px(66.) * (1. - dusk);
    let (left, right, top, bottom) = (
        opening.left(),
        opening.right(),
        opening.top(),
        opening.bottom(),
    );
    let mut paint = |left, top, right, bottom, background: gpui::Background| {
        if right > left && bottom > top {
            let bounds = Bounds::new(point(left, top), size(right - left, bottom - top));
            window.paint_quad(fill(bounds, background));
        }
    };
    let fade = |angle, from, to| {
        linear_gradient(
            angle,
            linear_color_stop(from, 0.),
            linear_color_stop(to, 1.),
        )
    };
    let near_top = (top - soft).max(viewport.top());
    let near_bottom = (bottom + soft).min(viewport.bottom());
    let near_left = (left - soft).max(viewport.left());
    let near_right = (right + soft).min(viewport.right());

    paint(
        viewport.left(),
        viewport.top(),
        viewport.right(),
        near_top,
        dark.into(),
    );
    paint(
        viewport.left(),
        near_bottom,
        viewport.right(),
        viewport.bottom(),
        dark.into(),
    );
    paint(
        viewport.left(),
        near_top,
        near_left,
        near_bottom,
        dark.into(),
    );
    paint(
        near_right,
        near_top,
        viewport.right(),
        near_bottom,
        dark.into(),
    );
    paint(left, near_top, right, top, fade(180., dark, edge));
    paint(left, bottom, right, near_bottom, fade(180., edge, dark));
    paint(near_left, top, left, bottom, fade(90., dark, edge));
    paint(right, top, near_right, bottom, fade(90., edge, dark));
    paint(near_left, near_top, left, top, fade(135., dark, edge));
    paint(right, near_top, near_right, top, fade(225., dark, edge));
    paint(near_left, bottom, left, near_bottom, fade(45., dark, edge));
    paint(
        right,
        bottom,
        near_right,
        near_bottom,
        fade(315., dark, edge),
    );
    paint(left, top, right, bottom, night.opacity(tint).into());
}

fn paint_pen(
    place: Placement,
    from: Option<Pixels>,
    progress: f32,
    dusk: f32,
    cross_fade: bool,
    ink: Hsla,
    window: &mut Window,
) {
    let end = place.line.left() - px(10.);
    let length = px(21.).min((end - place.page.left() + px(12.)).max(px(8.)));
    let left = end - length;
    let rest = place.line.bottom() + px(2.);
    let foot = place.words.bottom() + px(4.);
    let from = from.unwrap_or(place.words.left());
    let drop = ease((progress / 0.18).min(1.));
    let slide = ease(((progress - 0.18) / 0.44).clamp(0., 1.));
    let rise = ease(((progress - 0.62) / 0.23).clamp(0., 1.));
    let lie = ease(((progress - 0.78) / 0.22).clamp(0., 1.));
    let x = from + (left - from) * slide;
    // The pen goes beneath the words before it crosses to the margin.
    let below_words = place.words.top() + (foot - place.words.top()) * drop;
    let y = below_words + (rest - px(2.) - below_words) * rise;
    let width = px(2.) + (length - px(2.)) * lie;
    let stroke = place.words.size.height * (1. - drop) + px(11.) * drop;
    let height = stroke * (1. - lie) + px(2.) * lie;
    let alpha = if cross_fade { dusk } else { 1. };
    window.paint_quad(fill(
        Bounds::new(point(x, y), size(width, height)),
        ink.opacity(alpha),
    ));
}
