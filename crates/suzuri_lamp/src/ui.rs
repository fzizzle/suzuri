//! The hairline at the foot of the page and the straight-edge horizon overlay.

use gpui::{
    AnyElement, App, Background, Bounds, Div, Entity, InteractiveElement as _, IntoElement as _,
    KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Styled as _, Window, canvas, deferred, div, fill,
    linear_color_stop, linear_gradient, point, px, relative,
};
use workspace::Workspace;

use crate::{
    CancelLamp, KeepLight,
    color::{DAY_EDGE, NIGHT_EDGE},
    lamp::LampController,
};

const FOOT_HEIGHT: Pixels = px(54.0);
const FADE_HEIGHT: Pixels = px(28.0);
const DUSK_BAND: Pixels = px(170.0);

/// Wraps the workspace root `Div` with the lamp's horizon and hairline overlays
/// ONLY while the lamp is open or animating. When closed and idle, adds nothing.
pub(crate) fn render_overlay(
    mut root: Div,
    lamp: Entity<LampController>,
    _workspace: &Workspace,
    window: &mut Window,
    cx: &App,
) -> Div {
    let controller = lamp.read(cx);
    let is_open = controller.is_open();
    let is_dragging = controller.is_dragging();
    let has_horizon = controller.horizon().is_some();

    if !is_open && !has_horizon {
        return root;
    }

    if is_dragging {
        root = root
            .on_mouse_move({
                let lamp = lamp.clone();
                move |event: &MouseMoveEvent, window, cx| {
                    if event.pressed_button == Some(MouseButton::Left) {
                        lamp.update(cx, |controller, cx| {
                            if let Some(target_u) = controller.u_for_x(event.position.x) {
                                controller.drag_to(target_u, window, cx);
                            }
                        });
                    }
                }
            })
            .on_mouse_up(MouseButton::Left, {
                let lamp = lamp.clone();
                move |_: &MouseUpEvent, window, cx| {
                    let entity = lamp.clone();
                    lamp.update(cx, |controller, cx| controller.end_drag(entity, window, cx));
                }
            })
            .on_mouse_up_out(MouseButton::Left, {
                let lamp = lamp.clone();
                move |_: &MouseUpEvent, window, cx| {
                    let entity = lamp.clone();
                    lamp.update(cx, |controller, cx| controller.end_drag(entity, window, cx));
                }
            });
    }

    if has_horizon {
        root = root.child(deferred(render_horizon(lamp.clone())).with_priority(9));
    }

    if is_open {
        root = root.child(deferred(render_hairline(lamp, window, cx)).with_priority(10));
    }

    root
}

/// Paints the held page on one side of the straight horizontal horizon edge,
/// with soft dusk bands on both sides so both halves remain calm and readable.
fn render_horizon(lamp: Entity<LampController>) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |_bounds, (), window, cx| {
            let controller = lamp.read(cx);
            let Some(horizon) = controller.horizon() else {
                return;
            };
            let light = controller.light();
            let q = ((controller.position() - DAY_EDGE) / (NIGHT_EDGE - DAY_EDGE)).clamp(0.0, 1.0);
            let page = window.viewport_size();
            let horizon_y = page.height * (1.0 - q);

            let above = Bounds::from_corners(point(px(0.0), px(0.0)), point(page.width, horizon_y));
            let below =
                Bounds::from_corners(point(px(0.0), horizon_y), point(page.width, page.height));
            window.paint_held_page(
                &horizon.held,
                if horizon.drawn_dark { above } else { below },
            );

            let dusk = |angle: f32, color: gpui::Hsla, alpha: f32| -> Background {
                linear_gradient(
                    angle,
                    linear_color_stop(color.opacity(0.0), 0.0),
                    linear_color_stop(color.opacity(alpha), 1.0),
                )
            };

            let mut upper = above;
            upper.origin.y = horizon_y - DUSK_BAND;
            upper.size.height = DUSK_BAND;

            let mut lower = below;
            lower.size.height = DUSK_BAND;

            // Fade each side's dusk edge toward the straight horizon line.
            window.paint_quad(fill(upper, dusk(180.0, light.day.edge, 0.28)));
            window.paint_quad(fill(lower, dusk(0.0, light.night.edge, 0.32)));
        },
    )
    .absolute()
    .inset_0()
    .size_full()
    .into_any_element()
}

/// Renders the calm hairline at the foot of the page:
/// `night ─────────|  ──── noon`
/// with a gap between `0.50` and `0.25` (the passage), drag interaction, and
/// the `"Lamp"` key context active only while open.
fn render_hairline(lamp: Entity<LampController>, window: &mut Window, cx: &App) -> AnyElement {
    let controller = lamp.read(cx);
    let light = controller.light();
    let u = controller.position();
    let focus_handle = controller.focus_handle().cloned();
    let viewport = window.viewport_size();
    let horizon_y = viewport.height * (1.0 - light.q);
    let foot_is_night =
        light.q >= 1.0 || (light.q > 0.0 && horizon_y < viewport.height - FOOT_HEIGHT * 0.5);
    let side = if foot_is_night { light.night } else { light.day };

    let note_font = markdown_live_preview::note_font(cx);
    let max_width = (viewport.width - px(48.0)).min(px(560.0)).max(px(200.0));
    let ground = side.ground;
    let muted = side.muted;
    let indicator = side.indicator;

    let track = div()
        .id("lamp-track")
        .relative()
        .flex_1()
        .h(px(28.0))
        .cursor_ew_resize()
        // Left hairline segment: deep night (1.0) to lighter night (0.50) -> 0%..50%.
        .child(
            div()
                .absolute()
                .top(px(13.5))
                .left_0()
                .w(relative(0.5))
                .h(px(1.0))
                .bg(muted.opacity(0.65)),
        )
        // Right hairline segment: shade (0.25) to noon (0.0) -> 75%..100%.
        .child(
            div()
                .absolute()
                .top(px(13.5))
                .left(relative(0.75))
                .w(relative(0.25))
                .h(px(1.0))
                .bg(muted.opacity(0.65)),
        )
        // Measure track bounds & paint the cyan light mark at (1 - u) * width.
        .child(
            canvas(
                {
                    let lamp = lamp.clone();
                    move |bounds, _, cx| lamp.read(cx).set_track_bounds(bounds)
                },
                move |bounds, (), window, _| {
                    let x = bounds.left() + bounds.size.width * (1.0 - u);
                    let mark = Bounds::new(
                        point(x - px(1.5), bounds.top() + px(6.5)),
                        gpui::size(px(3.0), px(15.0)),
                    );
                    window.paint_quad(fill(mark, indicator).corner_radii(px(1.5)));
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .on_mouse_down(MouseButton::Left, {
            let lamp = lamp.clone();
            move |event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                lamp.update(cx, |controller, cx| {
                    if let Some(target_u) = controller.u_for_x(event.position.x) {
                        controller.drag_to(target_u, window, cx);
                    }
                });
            }
        });

    let fade = linear_gradient(
        180.0,
        linear_color_stop(ground.opacity(0.0), 0.0),
        linear_color_stop(ground, 1.0),
    );

    let mut overlay = div()
        .id("lamp-overlay")
        .key_context("Lamp")
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .flex()
        .flex_col()
        .items_center()
        .on_action({
            let lamp = lamp.clone();
            move |_: &KeepLight, window, cx| {
                let entity = lamp.clone();
                lamp.update(cx, |controller, cx| controller.keep(entity, window, cx));
            }
        })
        .on_action({
            let lamp = lamp.clone();
            move |_: &CancelLamp, window, cx| {
                let entity = lamp.clone();
                lamp.update(cx, |controller, cx| controller.cancel(entity, window, cx));
            }
        })
        .on_key_down({
            let lamp = lamp.clone();
            move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let entity = lamp.clone();
                match event.keystroke.key.as_str() {
                    "up" => {
                        cx.stop_propagation();
                        lamp.update(cx, |controller, cx| {
                            controller.arrow_down(entity, -1, event.is_held, window, cx);
                        });
                    }
                    "down" => {
                        cx.stop_propagation();
                        lamp.update(cx, |controller, cx| {
                            controller.arrow_down(entity, 1, event.is_held, window, cx);
                        });
                    }
                    "space" => {
                        cx.stop_propagation();
                        if !event.is_held {
                            lamp.update(cx, |controller, cx| {
                                controller.space_down(entity, window, cx);
                            });
                        }
                    }
                    "enter" => {
                        cx.stop_propagation();
                        if !event.is_held {
                            lamp.update(cx, |controller, cx| controller.keep(entity, window, cx));
                        }
                    }
                    "escape" => {
                        cx.stop_propagation();
                        if !event.is_held {
                            lamp.update(cx, |controller, cx| controller.cancel(entity, window, cx));
                        }
                    }
                    _ => {}
                }
            }
        })
        .on_key_up({
            let lamp = lamp.clone();
            move |event: &KeyUpEvent, window, cx| {
                let entity = lamp.clone();
                match event.keystroke.key.as_str() {
                    "up" => {
                        cx.stop_propagation();
                        lamp.update(cx, |controller, cx| {
                            controller.arrow_up(entity, -1, window, cx);
                        });
                    }
                    "down" => {
                        cx.stop_propagation();
                        lamp.update(cx, |controller, cx| {
                            controller.arrow_up(entity, 1, window, cx);
                        });
                    }
                    "space" => {
                        cx.stop_propagation();
                        lamp.update(cx, |controller, cx| {
                            controller.space_up(entity, window, cx);
                        });
                    }
                    _ => {}
                }
            }
        })
        .on_mouse_move({
            let lamp = lamp.clone();
            move |event: &MouseMoveEvent, window, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    lamp.update(cx, |controller, cx| {
                        if let Some(target_u) = controller.u_for_x(event.position.x) {
                            controller.drag_to(target_u, window, cx);
                        }
                    });
                }
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let lamp = lamp.clone();
            move |_: &MouseUpEvent, window, cx| {
                let entity = lamp.clone();
                lamp.update(cx, |controller, cx| controller.end_drag(entity, window, cx));
            }
        })
        .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, window, cx| {
            let entity = lamp.clone();
            lamp.update(cx, |controller, cx| controller.end_drag(entity, window, cx));
        });

    if let Some(handle) = focus_handle {
        overlay = overlay.track_focus(&handle);
    }

    overlay
        .child(div().w_full().h(FADE_HEIGHT).bg(fade))
        .child(
            div()
                .w_full()
                .h(FOOT_HEIGHT)
                .bg(ground)
                .flex()
                .justify_center()
                .items_center()
                .child(
                    div()
                        .w(max_width)
                        .flex()
                        .items_center()
                        .gap(px(16.0))
                        .font(note_font)
                        .italic()
                        .text_size(px(17.0))
                        .text_color(muted)
                        .child("night")
                        .child(track)
                        .child("noon"),
                ),
        )
        .into_any_element()
}
