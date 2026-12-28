//! What a click does where it turns the page or uncovers something. A drag is none.

use gpui::{App, ClickEvent, Window, px};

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

/// A drag that ends on what it began on is a click to the window, and none to the reader. Four
/// pixels are the slip of a hand. Only where the mouse went down and where it came up count, so a
/// drag that goes away and comes back is a click. That is meant: a click knows no more, and
/// following the mouse in between is not worth its state. A key or a tap has not moved.
fn ended_where_it_began(click: &ClickEvent) -> bool {
    match click {
        ClickEvent::Mouse(click) => {
            (click.up.position - click.down.position).magnitude() <= f64::from(px(4.))
        }
        ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => true,
    }
}
