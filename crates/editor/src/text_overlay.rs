//! SUZURI: lets another crate draw one element over the top of an editor's text, and tells it
//! where that text is.

use std::{ops::Range, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FontId, GlyphId, Hsla, Pixels, Point, Window, point,
    px, size,
};
use util::ResultExt as _;

use crate::{
    DisplayPoint, Editor, EditorSnapshot, RowExt as _, display_map::DisplayRow,
    element::PositionMap,
};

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

    /// Where the text was drawn in the last frame, or `None` before the first one. Inside a
    /// [`TextOverlay`] it is where the text is drawn in this frame.
    pub fn drawn_text(&self) -> Option<DrawnText> {
        self.last_position_map.clone().map(DrawnText)
    }
}

/// An editor's text as it was laid out in one frame, in window coordinates.
#[derive(Clone)]
pub struct DrawnText(Rc<PositionMap>);

impl DrawnText {
    /// The text area, whether or not there is text in all of it.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.text_hitbox.bounds
    }

    /// Whether the pointer is on the text, with no menu or window in front of it.
    pub fn is_hovered(&self, window: &Window) -> bool {
        self.0.text_hitbox.is_hovered(window)
    }

    /// Where a line of text starts.
    pub fn text_left(&self) -> Pixels {
        self.0.content_origin.x - Pixels::from(self.0.scroll_pixel_position.x)
    }

    pub fn visible_rows(&self) -> Range<DisplayRow> {
        self.0.visible_row_range.clone()
    }

    /// From the first sign of a row to the end of its line. `None` for a row that is not
    /// visible or that a block takes up.
    pub fn row_bounds(&self, row: DisplayRow) -> Option<Bounds<Pixels>> {
        let map = &*self.0;
        let snapshot = &map.snapshot;
        let index = row.0.checked_sub(map.visible_row_range.start.0)?;
        let line = map.line_layouts.get(index as usize)?;
        if !map.visible_row_range.contains(&row) || snapshot.is_block_line(row) {
            return None;
        }
        let first_sign = line.x_for_index(self.indent(row));
        let height = self.height_of_row(row);
        let left = self.text_left() + line.alignment_offset(map.text_align, map.content_width);
        Some(Bounds::new(
            point(left + first_sign, height.start),
            size(line.width - first_sign, height.end - height.start),
        ))
    }

    /// From where to where the text of a row goes in the window, also above and below what is
    /// visible.
    pub fn height_of_row(&self, row: DisplayRow) -> Range<Pixels> {
        let map = &*self.0;
        let snapshot = &map.snapshot;
        let row_y = |row: DisplayRow| {
            let y =
                snapshot.visual_viewport_y(row.as_f64(), map.scroll_position.y, map.line_height);
            self.bounds().top() + y
        };
        let space = snapshot.row_space(row);
        row_y(row) + map.line_height * space.above
            ..row_y(row.next_row()) - map.line_height * space.below
    }

    /// How many bytes of a row stand before its first sign.
    fn indent(&self, row: DisplayRow) -> usize {
        let chunks = self.0.snapshot.text_chunks(row);
        chunks
            .flat_map(str::chars)
            .take_while(|character| *character != '\n' && character.is_whitespace())
            .map(char::len_utf8)
            .sum()
    }

    /// The row drawn at a height in the window. `None` outside the text area and below the
    /// last row.
    pub fn row_at(&self, y: Pixels) -> Option<DisplayRow> {
        let map = &*self.0;
        let bounds = self.bounds();
        if !(bounds.top()..bounds.bottom()).contains(&y) {
            return None;
        }
        let snapshot = &map.snapshot;
        let offset = f64::from((y - bounds.top()) / map.line_height);
        let row = snapshot.row_after_visual_offset(map.scroll_position.y, offset);
        let row = DisplayRow(row as u32);
        (row <= snapshot.max_point().row()).then_some(row)
    }

    /// What is written in `range`, row by row, for the rows that are visible. An overlay can
    /// paint it once more in another colour, in the very same place.
    pub fn words(&self, range: Range<DisplayPoint>) -> Vec<DrawnWords> {
        let map = &*self.0;
        let visible = &map.visible_row_range;
        let first = range.start.row().max(visible.start);
        let last = range.end.row().0.min(visible.end.0.saturating_sub(1));
        (first.0..=last)
            .map(DisplayRow)
            .filter(|row| !map.snapshot.is_block_line(*row))
            .filter_map(|row| {
                let line = map.line_layouts.get((row.0 - visible.start.0) as usize)?;
                let start = if row == range.start.row() {
                    range.start.column() as usize
                } else {
                    // Something else may be drawn where the line stands in.
                    self.indent(row)
                };
                let end = if row == range.end.row() {
                    range.end.column() as usize
                } else {
                    usize::MAX
                };
                let left =
                    self.text_left() + line.alignment_offset(map.text_align, map.content_width);
                let top = map.content_origin.y + map.text_y_for_row(row);
                line.drawn_words(start..end, point(left, top))
            })
            .collect()
    }

    pub fn snapshot(&self) -> &EditorSnapshot {
        &self.0.snapshot
    }
}

/// A part of one row of text, as it was drawn.
#[derive(Clone, Debug)]
pub struct DrawnWords {
    pub bounds: Bounds<Pixels>,
    /// From the top of the window.
    pub baseline: Pixels,
    pub(crate) glyphs: Vec<DrawnGlyph>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DrawnGlyph {
    pub(crate) origin: Point<Pixels>,
    pub(crate) font: FontId,
    pub(crate) glyph: GlyphId,
    pub(crate) size: Pixels,
}

impl DrawnWords {
    /// Paints the letters over themselves. Emoji and whatever else is no letter are left out.
    pub fn paint(&self, color: Hsla, window: &mut Window) {
        for glyph in &self.glyphs {
            window
                .paint_glyph(glyph.origin, glyph.font, glyph.glyph, glyph.size, color)
                .log_err();
        }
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
    #[cfg(any(test, feature = "test-support"))]
    let _after_layout = crate::page_counts::after_layout();
    let mut element = overlay(&context, window, cx)?;
    element.prepaint_as_root(text_bounds.origin, text_bounds.size.into(), window, cx);
    Some(element)
}
