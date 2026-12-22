//! SUZURI: lets another crate draw one element over the top of an editor's text.

use std::rc::Rc;

use gpui::{AnyElement, App, Bounds, Context, Entity, Pixels, Window, px};

use crate::{Editor, display_map::DisplayRow, element::PositionMap};

/// What an overlay may need to know about the text under it.
pub struct TextOverlayContext {
    /// The visible text area: below sticky headers, left of the scrollbar and minimap.
    pub text_bounds: Bounds<Pixels>,
    /// From the left of `text_bounds` to where a line of text starts.
    pub margin: Pixels,
    pub line_height: Pixels,
    /// The first visible display row, with the part of it that is scrolled away.
    pub top_row: f64,
    /// The top of the highest visible cursor's row, from the top of `text_bounds`. Negative
    /// when that row is partly scrolled away, `None` when no cursor is visible.
    pub cursor_y: Option<Pixels>,
}

/// Builds the element to draw at the top left of the text, or `None` for nothing.
/// Called on every layout of the editor.
pub type TextOverlay = Rc<dyn Fn(&TextOverlayContext, &mut Window, &mut App) -> Option<AnyElement>>;

impl Editor {
    /// Draws an element over the top of the text, without moving the text.
    pub fn set_text_overlay(&mut self, overlay: Option<TextOverlay>, cx: &mut Context<Self>) {
        self.text_overlay = overlay;
        cx.notify();
    }
}

/// Runs once the text is laid out, so an overlay can neither move the text nor have its
/// hitbox covered by the text's.
pub(crate) fn prepaint_text_overlay(
    editor: &Entity<Editor>,
    position_map: &PositionMap,
    sticky_header_height: Pixels,
    right_margin: Pixels,
    cursor_rows: impl Iterator<Item = DisplayRow>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let overlay = editor.read(cx).text_overlay.clone()?;
    let snapshot = &position_map.snapshot;
    let line_height = position_map.line_height;
    let scroll_row = position_map.scroll_position.y;

    let mut text_bounds = position_map.text_hitbox.bounds;
    text_bounds.origin.y += sticky_header_height;
    text_bounds.size.height = (text_bounds.size.height - sticky_header_height).max(Pixels::ZERO);
    text_bounds.size.width = (text_bounds.size.width - right_margin).max(Pixels::ZERO);

    let row_y = |row: u32| {
        snapshot.visual_viewport_y(f64::from(row), scroll_row, line_height) - sticky_header_height
    };
    // The scroll position is snapped to whole pixels, so a row scrolled just out of view can
    // still reach a tiny fraction of a pixel into it.
    let cursor_y = cursor_rows
        .filter(|row| row_y(row.0 + 1) > px(0.5) && row_y(row.0) < text_bounds.size.height)
        .min()
        .map(|row| row_y(row.0));

    let context = TextOverlayContext {
        text_bounds,
        margin: position_map.content_origin.x - text_bounds.origin.x,
        line_height,
        top_row: snapshot
            .row_after_visual_offset(scroll_row, f64::from(sticky_header_height / line_height)),
        cursor_y,
    };
    let mut element = overlay(&context, window, cx)?;
    element.prepaint_as_root(text_bounds.origin, text_bounds.size.into(), window, cx);
    Some(element)
}
