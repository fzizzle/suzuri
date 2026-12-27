use editor::Editor;
use gpui::App;
use multi_buffer::Anchor;

/// The line at the top of the page, and how much of it is above that. It is the same for as long as
/// nobody scrolls, whatever becomes of the heights.
pub(super) type ScrolledTo = (Anchor, f64);

pub(super) fn scrolled_to(note: &Editor, cx: &App) -> ScrolledTo {
    let scroll = note.scroll_manager.shared_scroll_anchor(cx).scroll_anchor;
    (scroll.anchor, scroll.offset.y)
}
