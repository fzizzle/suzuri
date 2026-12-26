//! The line at the foot of the page, and the horizon.

use gpui::{
    Action, App, Bounds, Context, CursorStyle, Div, Dusk, Entity, FontStyle, Hitbox,
    HitboxBehavior, Hsla, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, TextAlign, TextRun, Window, canvas, deferred, div, fill,
    linear_color_stop, linear_gradient, point, prelude::*, px, size,
};
use pdf_viewer::PdfViewer;
use util::ResultExt as _;
use workspace::Workspace;

use crate::{
    Darker, Dismiss, Keep, Lighter, ShowPrinted,
    color::{DAY_EDGE, NIGHT_EDGE, Side, part_way},
    lamp::{Direction, Lamp},
};
use markdown_live_preview::hint_words;

const FOOT: Pixels = px(72.);
/// Above the foot, where the page goes over into it.
const FADE: Pixels = px(24.);
/// From the line to the bottom.
const LINE: Pixels = px(45.);
/// Of the words under the line, from their top to the bottom.
const HINT: Pixels = px(28.);
/// From this width of the page on there is room for all of them.
const WIDE: Pixels = px(480.);
const WIDEST: Pixels = px(560.);
const TEXT_SIZE: Pixels = px(17.);
const MARK: gpui::Size<Pixels> = size(px(3.), px(15.));
/// How much is seen of the line where the light does not rest.
const NO_REST: f32 = 0.22;

/// Adds the lamp to a window while it is there.
pub(crate) fn render(
    root: Div,
    lamp: &Entity<Lamp>,
    workspace: &Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Div {
    let state = lamp.read(cx);
    if !state.is_in(window) {
        return root;
    }
    let (focus, foot) = (state.focus().cloned(), state.foot);
    let has_horizon = state.passage.is_some();
    // They have the colors of the page, which is of two colors while the horizon crosses it.
    let is_open = focus.is_some();
    let has_hint = is_open && !has_horizon;
    root.when(has_horizon, |root| {
        root.child(deferred(horizon(lamp.clone())).with_priority(9))
    })
    .when(focus.is_some() || foot > 0., |root| {
        let place = Place::of(workspace, window, cx);
        let foot = div()
            .absolute()
            .inset_0()
            .when_some(focus, |this, focus| {
                keys(this.track_focus(&focus), lamp.clone())
            })
            .child(foot_canvas(lamp.clone(), place, is_open))
            .when(has_hint, |this| {
                this.child(hint(lamp.clone(), &place, foot, window, cx))
            });
        root.child(deferred(foot).with_priority(10))
    })
}

fn keys(this: Div, lamp: Entity<Lamp>) -> Div {
    macro_rules! on {
        ($this:expr, $action:ty, $do:expr) => {{
            let lamp = lamp.clone();
            $this.on_action(move |_: &$action, window, cx| {
                lamp.update(cx, |lamp, cx| $do(lamp, window, cx));
            })
        }};
    }
    let this = this.key_context("Lamp");
    let this = on!(this, Lighter, |lamp: &mut Lamp, window, cx| {
        lamp.step(Direction::Lighter, window, cx)
    });
    let this = on!(this, Darker, |lamp: &mut Lamp, window, cx| {
        lamp.step(Direction::Darker, window, cx)
    });
    let this = on!(this, Keep, Lamp::keep);
    let this = on!(this, Dismiss, Lamp::dismiss);
    let this = on!(this, ShowPrinted, Lamp::show_printed);
    this.on_key_up(move |_, window, cx| {
        lamp.update(cx, |lamp, cx| lamp.release(window, cx));
    })
}

/// Says how to keep the light and how to leave the lamp, for the mouse too.
fn hint(
    lamp: Entity<Lamp>,
    place: &Place,
    shown: f32,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let foot = place.foot();
    let key = |action: &dyn Action, default: &str| {
        ui::text_for_action(action, window, cx)
            .unwrap_or_else(|| ui::text_for_keystroke(&Modifiers::default(), default, cx))
    };
    let (enter, escape) = (key(&Keep, "enter"), key(&Dismiss, "escape"));
    let (keep, leave) = if foot.size.width < WIDE {
        (format!("{enter} keeps it."), format!("{escape} goes back."))
    } else {
        (
            format!("{enter} keeps this light."),
            format!("{escape} goes back to the one before."),
        )
    };
    let keeping = lamp.clone();
    div()
        .absolute()
        .left(foot.left())
        .top(foot.bottom() - HINT)
        .w(foot.size.width)
        .flex()
        .justify_center()
        .gap(px(14.))
        .font(markdown_live_preview::note_font(cx))
        .text_size(px(15.))
        .line_height(px(20.))
        .whitespace_nowrap()
        .opacity(shown)
        .child(hint_words("lamp-keep", keep, cx, move |window, cx| {
            keeping.update(cx, |lamp, cx| lamp.keep(window, cx));
        }))
        .child(hint_words("lamp-leave", leave, cx, move |window, cx| {
            lamp.update(cx, |lamp, cx| lamp.dismiss(window, cx));
        }))
}

/// Holds the page before the horizon comes, and paints it on its side of it afterwards.
fn horizon(lamp: Entity<Lamp>) -> impl IntoElement {
    let paint = canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            let lamp = lamp.read(cx);
            let Some(passage) = &lamp.passage else {
                return;
            };
            let mut held = passage.held.borrow_mut();
            let Some(page) = &*held else {
                *held = Some(window.hold_page());
                return;
            };
            let holds_night = passage.holds_night();
            let page_size = window.viewport_size();
            let [above, below] = halves(page_size.height * lamp.horizon(), page_size);
            window.paint_dusk(lamp.dusk(!holds_night, window));
            window.paint_held_page(
                page,
                if holds_night { below } else { above },
                lamp.dusk(holds_night, window),
            );
        },
    );
    // What is held does not scroll, so the rest does not either.
    div()
        .absolute()
        .inset_0()
        .occlude()
        .child(paint.absolute().inset_0().size_full())
}

fn halves(horizon: Pixels, page: gpui::Size<Pixels>) -> [Bounds<Pixels>; 2] {
    [
        Bounds::from_corners(point(px(0.), px(0.)), point(page.width, horizon)),
        Bounds::from_corners(point(px(0.), horizon), point(page.width, page.height)),
    ]
}

/// What the foot stands at the bottom of.
#[derive(Clone, Copy)]
struct Place {
    bounds: Bounds<Pixels>,
    is_desk: bool,
}

impl Place {
    fn of(workspace: &Workspace, window: &Window, cx: &App) -> Self {
        let item = workspace.active_item(cx);
        if let Some(viewer) = item.as_ref().and_then(|item| item.act_as::<PdfViewer>(cx)) {
            return Self {
                bounds: viewer.read(cx).desk_bounds(),
                is_desk: true,
            };
        }
        let editor = item.and_then(|item| item.act_as::<editor::Editor>(cx));
        let bounds = editor
            .and_then(|editor| editor.read(cx).last_bounds().copied())
            .or_else(|| workspace.bounding_box_for_pane(workspace.active_pane()))
            .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
        Self {
            bounds,
            is_desk: false,
        }
    }

    /// The ground of the foot at a height, as the page has it there.
    fn ground(&self, side: &Side, dusk: Option<Dusk>, y: Pixels) -> Hsla {
        let ground = if self.is_desk {
            PdfViewer::canvas_color(side.ground)
        } else {
            side.ground
        };
        let Some(dusk) = dusk else {
            return ground;
        };
        let part = 1. - (y - dusk.edge) / dusk.reach;
        part_way(ground, dusk.color, part.clamp(0., 1.))
    }

    fn foot(&self) -> Bounds<Pixels> {
        let mut foot = self.bounds;
        foot.origin.y = foot.bottom() - FOOT;
        foot.size.height = FOOT;
        foot
    }

    /// The line with its two words.
    fn rail(&self) -> Bounds<Pixels> {
        let foot = self.foot();
        let width = (foot.size.width - px(88.)).min(WIDEST).max(px(0.));
        let left = foot.center().x - width / 2.;
        Bounds::new(point(left, foot.bottom() - LINE), size(width, px(1.)))
    }
}

struct Words {
    night: gpui::ShapedLine,
    noon: gpui::ShapedLine,
}

impl Words {
    fn new(color: Hsla, window: &Window, cx: &App) -> Self {
        let mut font = markdown_live_preview::note_font(cx);
        font.style = FontStyle::Italic;
        let shape = |word: &'static str| {
            let run = TextRun {
                len: word.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let text = window.text_system();
            text.shape_line(word.into(), TEXT_SIZE, &[run], None)
        };
        Self {
            night: shape("night"),
            noon: shape("noon"),
        }
    }

    /// The part of the rail between the words, on which the light moves.
    fn track(&self, rail: Bounds<Pixels>) -> Bounds<Pixels> {
        let gap = px(16.);
        let mut track = rail;
        track.origin.x += self.night.width() + gap;
        track.size.width -= self.night.width() + self.noon.width() + gap * 2.;
        track.size.width = track.size.width.max(px(1.));
        track
    }
}

fn foot_canvas(lamp: Entity<Lamp>, place: Place, is_open: bool) -> impl IntoElement {
    canvas(
        move |_, window, _| {
            // A click on the page changes nothing while the light is looked for.
            if is_open {
                window.insert_hitbox(place.bounds, HitboxBehavior::BlockMouseExceptScroll);
            }
            // Nothing that the foot covers can be clicked through it.
            let foot = window.insert_hitbox(place.foot(), HitboxBehavior::BlockMouse);
            let mut line = place.rail();
            line.origin.y -= px(18.);
            line.size.height = px(36.);
            (foot, window.insert_hitbox(line, HitboxBehavior::BlockMouse))
        },
        move |_, (_, line), window, cx| {
            let state = lamp.read(cx);
            let page_size = window.viewport_size();
            let halves = halves(page_size.height * state.horizon(), page_size);
            let has_horizon = state.passage.is_some();
            let (at, shown) = (state.at, state.foot);
            let sides = [false, true].map(|is_night| {
                let dusk = has_horizon.then(|| state.dusk(is_night, window));
                (state.side(is_night), dusk)
            });
            for ((side, dusk), half) in sides.into_iter().zip(halves) {
                if half.size.height <= px(0.) {
                    continue;
                }
                let mask = gpui::ContentMask { bounds: half };
                window.with_content_mask(Some(mask), |window| {
                    paint_foot(&place, &side, dusk, at, shown, window, cx);
                });
            }
            let track = Words::new(Hsla::default(), window, cx).track(place.rail());
            if lamp.read(cx).focus().is_some() {
                window.set_cursor_style(CursorStyle::ResizeLeftRight, &line);
                mouse(lamp, line, track, window);
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn paint_foot(
    place: &Place,
    side: &Side,
    dusk: Option<Dusk>,
    at: f32,
    shown: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let foot = place.foot();
    let ground = |y: Pixels| place.ground(side, dusk, y).opacity(shown);
    let mut fade = foot;
    fade.origin.y -= FADE;
    fade.size.height = FADE;
    let down = |from: Hsla, to: Hsla| {
        linear_gradient(180., linear_color_stop(from, 0.), linear_color_stop(to, 1.))
    };
    let top = ground(fade.top()).opacity(0.);
    window.paint_quad(fill(fade, down(top, ground(foot.top()))));
    window.paint_quad(fill(foot, down(ground(foot.top()), ground(foot.bottom()))));

    let ink = side.text.opacity(shown);
    let rail = place.rail();
    let words = Words::new(ink, window, cx);
    let track = words.track(rail);
    let height = px(26.);
    let y = rail.top() - height / 2.;
    let noon = rail.right() - words.noon.width();
    for (word, x) in [(&words.night, rail.left()), (&words.noon, noon)] {
        word.paint(point(x, y), height, TextAlign::Left, None, window, cx)
            .log_err();
    }

    // One line, that is only fainter where there is no rest.
    let x = |at: f32| track.left() + track.size.width * (1. - at);
    for (from, to, opacity) in [
        (1., NIGHT_EDGE, 1.),
        (NIGHT_EDGE, DAY_EDGE, NO_REST),
        (DAY_EDGE, 0., 1.),
    ] {
        let part = Bounds::from_corners(
            point(x(from), rail.top()),
            point(x(to), rail.top() + px(1.)),
        );
        window.paint_quad(fill(part, ink.opacity(opacity)));
    }
    let middle = point(x(at), rail.top() + px(0.5));
    let mark = Bounds::new(middle - point(MARK.width / 2., MARK.height / 2.), MARK);
    window.paint_quad(fill(mark, side.mark.opacity(shown)).corner_radii(MARK.width / 2.));
}

fn mouse(lamp: Entity<Lamp>, line: Hitbox, track: Bounds<Pixels>, window: &mut Window) {
    let place = move |x: Pixels| 1. - (x - track.left()) / track.size.width;
    let taken = lamp.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if !phase.bubble() || event.button != MouseButton::Left || !line.is_hovered(window) {
            return;
        }
        // The line keeps the focus.
        window.prevent_default();
        cx.stop_propagation();
        taken.update(cx, |lamp, cx| {
            let mark = track.left() + track.size.width * (1. - lamp.at);
            let is_on_mark = (event.position.x - mark).abs() <= px(12.);
            lamp.take(place(event.position.x), is_on_mark, window, cx);
        });
    });
    let dragged = lamp.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase.capture() && event.dragging() {
            dragged.update(cx, |lamp, cx| {
                lamp.drag(place(event.position.x), window, cx)
            });
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase.capture() && event.button == MouseButton::Left {
            lamp.update(cx, |lamp, cx| lamp.drop_light(window, cx));
        }
    });
}
