//! Whether letting go of the mouse was a click.

use gpui::{ClickEvent, px};

/// A drag that ends on what it began on is a click to the window, and none to the reader. Four
/// pixels are the slip of a hand. A key or a tap has not moved.
pub fn ended_where_it_began(click: &ClickEvent) -> bool {
    match click {
        ClickEvent::Mouse(click) => {
            (click.up.position - click.down.position).magnitude() <= f64::from(px(4.))
        }
        ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => true,
    }
}
