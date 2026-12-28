//! What a click does in the page: it turns, opens or uncovers. A drag does none of it, and neither
//! does a press.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, DispatchPhase, EntityId, Global, MouseDownEvent, MouseUpEvent, Pixels, Point,
    Window, px,
};

/// A drag that ends on what it began on is a click to the window, and none to the reader. Four
/// pixels are the slip of a hand. Only where the mouse went down and where it came up count, so a
/// drag that goes away and comes back is a click. That is meant: a click knows no more, and
/// following the mouse in between is not worth its state.
pub fn is_a_click(down: Point<Pixels>, up: Point<Pixels>) -> bool {
    (up - down).magnitude() <= f64::from(px(4.))
}

/// A key or a tap has not moved.
pub(crate) fn ended_where_it_began(click: &ClickEvent) -> bool {
    match click {
        ClickEvent::Mouse(click) => is_a_click(click.down.position, click.up.position),
        ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => true,
    }
}

/// Makes a click handler of `act`: it runs if letting go of the mouse was a click, and what lies
/// below hears of neither.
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
        let found = pressed(event.position, window, cx);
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
        if is_a_click(down, event.position)
            && at(event.position, window, cx).is_some_and(|(now, _)| now == what)
        {
            act(what, event.position, window, cx);
        }
    });
}
