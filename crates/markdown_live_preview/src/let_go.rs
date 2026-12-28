//! Actions in the page wait for the release, even when the press reserves the target.

use gpui::{
    App, ClickEvent, DispatchPhase, EntityId, Global, MouseButton, MouseDownEvent, MouseUpEvent,
    Pixels, Point, StatefulInteractiveElement, Window, px,
};
use std::rc::Rc;

/// Only the endpoints count. Leaving the target and returning to it is a click.
pub fn is_a_click(button: MouseButton, at: Point<Pixels>, up: &MouseUpEvent) -> bool {
    button == up.button && (up.position - at).magnitude() <= f64::from(px(4.))
}

pub(crate) fn ended_where_it_began(click: &ClickEvent) -> bool {
    match click {
        ClickEvent::Mouse(click) => is_a_click(click.down.button, click.down.position, &click.up),
        ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => true,
    }
}

/// GPUI keeps the press on the element by its ID. Claim a refused click too, or the
/// page underneath could turn on the same release.
pub trait PageClick: StatefulInteractiveElement {
    fn on_page_click(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(on_a_click(act))
    }
}
impl<T: StatefulInteractiveElement> PageClick for T {}

pub fn on_a_click(
    act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |click, window, cx| {
        cx.stop_propagation();
        if ended_where_it_began(click) {
            act(click, window, cx);
        }
    }
}

/// Where the mouse went down for one that hears it on the whole window, and on what.
struct Held<T>(Option<(EntityId, Point<Pixels>, T)>);

impl<T> Default for Held<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: 'static> Global for Held<T> {}

/// The same for what hears the mouse on the whole window, as `owner` is painted. `at` tells what
/// lies at a point, and whether a press there is kept from what lies below. `act` runs if letting
/// go was a click and the same still lies there.
pub fn on_a_click_in_window<T: PartialEq + 'static>(
    owner: EntityId,
    window: &mut Window,
    at: impl Fn(Point<Pixels>, &mut Window, &mut App) -> Option<(T, bool)> + 'static,
    act: impl Fn(T, Point<Pixels>, &mut Window, &mut App) + 'static,
) {
    let at = Rc::new(at);
    let pressed = at.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let found = (event.button == MouseButton::Left)
            .then(|| pressed(event.position, window, cx))
            .flatten();
        if found.as_ref().is_some_and(|(_, is_kept)| *is_kept) {
            cx.stop_propagation();
        }
        let held = &mut cx.default_global::<Held<T>>().0;
        *held = found.map(|(what, _)| (owner, event.position, what));
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let held = &mut cx.default_global::<Held<T>>().0;
        let Some((_, down, what)) = held.take_if(|(by, ..)| *by == owner) else {
            return;
        };
        if is_a_click(MouseButton::Left, down, event)
            && at(event.position, window, cx).is_some_and(|(now, _)| now == what)
        {
            act(what, event.position, window, cx);
        }
    });
}
