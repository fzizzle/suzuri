//! The note under the line: the room that opens in it, and how it was before.

use std::{cell::Cell, ops::Range, rc::Rc};

use editor::{DisplayPoint, Editor, SelectionEffects, display_map::ToDisplayPoint as _};
use gpui::{App, Bounds, Entity, Focusable as _, Pixels, Window, px};
use markdown_live_preview::{
    MeantBy, TextColumn, bounds_of, choose_row, chosen_row, drawn_column, drawn_line,
    reading::is_reading, row_meant, thing_nearest, thing_of_attention,
};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};
use text::Bias;

/// How far under the top of the page the text ends that the line stands under.
const ABOVE: Pixels = px(64.);
/// In rows. The line never opens the page by less, as no room at all would mean to whoever lent it
/// that it is gone for good.
const LEAST_ROOM: f32 = 0.001;

pub struct OpenPage {
    pub note: Entity<Editor>,
    /// In the last row of the text that the line stands under.
    pub anchor: Anchor,
    /// Where "cover" begins covering after: the start of the chosen row, else `anchor`.
    pub cover_from: Anchor,
    /// The row that was chosen when the line opened, given back on closing unless covered.
    chosen: Option<Range<Anchor>>,
    scrolled: gpui::Point<f64>,
    /// Room that was open in the page already, as under a paragraph in two versions. Noted when
    /// the line first opens its own, as the other may still be on its way until then. None before.
    lent: Cell<Option<Option<(Anchor, f32)>>>,
    /// The text as it was when the line was opened.
    edits: usize,
    /// Where the row was, from the top of the window.
    pub y_before: Pixels,
    /// Where it goes to.
    pub y_open: Pixels,
    /// Whether a wish that is kept laid the text out anew, so that the scroll position from before
    /// is another place now.
    pub is_laid_out_anew: bool,
    /// The animation changes only this coordinate, not the scroll request.
    at: Rc<Cell<Pixels>>,
}

impl OpenPage {
    /// Finds the place where one is: the chosen row, what is written, or what stands in the upper
    /// half of the window.
    pub fn new(note: &Entity<Editor>, window: &Window, cx: &mut App) -> Option<Self> {
        let page = note.read(cx).drawn_text()?.bounds();
        let chosen = row_meant(note, window, cx)
            .filter(|meant| meant.by == MeantBy::Choice)
            .map(|meant| meant.row);
        let thing = if is_reading(note.read(cx)) {
            chosen
                .clone()
                .or_else(|| thing_nearest(note, page.top() + page.size.height * 0.4, cx))
        } else {
            thing_of_attention(note, cx)
                .or_else(|| thing_nearest(note, page.top() + page.size.height * 0.4, cx))
        };
        let end = thing
            .filter(|thing| bounds_of(note, thing, cx).is_some())
            .map(|thing| thing.range.end)
            .unwrap_or_else(|| note.read(cx).selections.newest_anchor().head());
        let anchor = row_with_room(note, end, page, window, cx);
        let cover_from = chosen.as_ref().map_or(anchor, |row| row.range.start);
        let line = drawn_line(note, anchor, window, cx)?;
        let y_open = (page.top() + ABOVE - line.size.height).min(line.top());
        Some(Self {
            anchor,
            cover_from,
            chosen: chosen.map(|row| row.range),
            scrolled: note.update(cx, |note, cx| note.scroll_position(cx)),
            lent: Cell::new(None),
            edits: edits_of(note, cx),
            y_before: line.top(),
            y_open,
            is_laid_out_anew: false,
            at: Self::track(note, anchor, line.top(), cx),
            note: note.clone(),
        })
    }

    pub fn is_read(&self, cx: &App) -> bool {
        is_reading(self.note.read(cx))
    }

    pub fn has_choice(&self) -> bool {
        self.chosen.is_some()
    }

    pub fn forget_choice(&mut self) {
        self.chosen = None;
    }

    pub fn bounds(&self, cx: &App) -> Option<Bounds<Pixels>> {
        Some(self.note.read(cx).drawn_text()?.bounds())
    }

    pub fn column(&self, window: &Window, cx: &App) -> Option<TextColumn> {
        drawn_column(&self.note, window, cx)
    }

    /// Where the row ends that the line stands under.
    pub fn line_bottom(&self, window: &Window, cx: &mut App) -> Option<Pixels> {
        Some(drawn_line(&self.note, self.anchor, window, cx)?.bottom())
    }

    /// Opens the page by `height`, with the row at `y`.
    pub fn open(&self, height: Pixels, y: Pixels, window: &Window, cx: &mut App) {
        let anchor = self.anchor;
        // The editor style can still be that of the previous look.
        let Some(column) = self.column(window, cx) else {
            return;
        };
        let row = column.line_height(cx);
        self.note.update(cx, |note, cx| {
            if self.lent.get().is_none() {
                self.lent.set(Some(note.opening(cx)));
            }
            note.set_opening(Some((anchor, (height / row).max(LEAST_ROOM))), cx);
            self.at.set(y);
        });
    }

    /// A frame of the animation can change the goal but cannot bring the
    /// line back if another action has taken over the page.
    pub fn track(
        note: &Entity<Editor>,
        anchor: Anchor,
        y: Pixels,
        cx: &mut App,
    ) -> Rc<Cell<Pixels>> {
        let at = Rc::new(Cell::new(y));
        let goal = at.clone();
        note.update(cx, |note, cx| {
            note.hold_measured::<OpenPage>(anchor, cx, move |editor, page, cx| {
                let top = editor
                    .text_span(anchor, None, page.map, page.line_height, page.window, cx)
                    .start;
                Some(top - page.lines(goal.get() - page.bounds.top()).max(0.))
            });
        });
        at
    }

    pub fn follow(&mut self, cx: &mut App) {
        self.is_laid_out_anew = true;
        self.at = Self::track(&self.note, self.anchor, self.at.get(), cx);
    }

    pub fn close(&self, cx: &mut App) {
        self.note.update(cx, |note, cx| note.set_opening(None, cx));
    }

    /// As it was when the line was opened.
    pub fn put_back(&self, window: &mut Window, cx: &mut App) {
        // Whoever had the room has no use for it once the text is another one.
        let is_same_text = edits_of(&self.note, cx) == self.edits;
        self.note.update(cx, |note, cx| {
            // A line that never opened the page has nothing to give back.
            if let Some(lent) = self.lent.get() {
                note.set_opening(lent.filter(|_| is_same_text), cx);
            }
            if self.is_laid_out_anew {
                note.hold_page_at(Some((self.anchor, self.y_before)), false, cx);
            } else {
                note.set_scroll_position(self.scrolled, window, cx);
            }
        });
        if is_same_text
            && let Some(range) = &self.chosen
            && chosen_row(self.note.read(cx)).is_none()
        {
            choose_row(&self.note, range.clone(), window, cx);
            if !self.is_laid_out_anew {
                self.note.update(cx, |note, cx| {
                    note.set_scroll_position(self.scrolled, window, cx);
                });
            }
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        let focus = self.note.focus_handle(cx);
        window.focus(&focus, cx);
    }
}

fn edits_of(note: &Entity<Editor>, cx: &App) -> usize {
    note.read(cx).buffer().read(cx).read(cx).edit_count()
}

/// The row at `end`, or the nearest one that no widget takes up, where the page can open: under
/// the widget, or above one that goes on for too long.
fn row_with_room(
    note: &Entity<Editor>,
    end: Anchor,
    page: Bounds<Pixels>,
    window: &Window,
    cx: &mut App,
) -> Anchor {
    let map = note.update(cx, |note, cx| note.display_snapshot(cx));
    let row = end.to_display_point(&map).row();
    if !map.is_block_line(row) {
        return end;
    }
    let last = map.max_point().row();
    let anchor_in = |row| map.display_point_to_anchor(DisplayPoint::new(row, 0), Bias::Left);
    let mut below = row;
    while below < last && map.is_block_line(below) {
        below.0 += 1;
    }
    let is_in_view = |anchor: Anchor, cx: &mut App| {
        drawn_line(note, anchor, window, cx).is_some_and(|line| {
            line.top() >= page.top() && line.bottom() < page.top() + page.size.height * 0.75
        })
    };
    let below = (!map.is_block_line(below)).then(|| anchor_in(below));
    if let Some(below) = below
        && is_in_view(below, cx)
    {
        return below;
    }
    let mut above = row;
    while above.0 > 0 && map.is_block_line(above) {
        above.0 -= 1;
    }
    let above = (!map.is_block_line(above)).then(|| anchor_in(above));
    above
        .filter(|above| is_in_view(*above, cx))
        .or(below)
        .unwrap_or(end)
}

/// The place so far before the words that were found, for the heading over them.
pub fn before(note: &Entity<Editor>, words: Anchor, back: usize, cx: &App) -> Anchor {
    let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
    let at = MultiBufferOffset(words.to_offset(&snapshot).0.saturating_sub(back));
    snapshot.anchor_after(snapshot.clip_offset(at, Bias::Left))
}

/// Finds in the note, as it is now, what was found in its file, and puts the cursor there. Gives
/// where it is, for as long as it was not changed.
pub fn go_to(
    note: &Entity<Editor>,
    source: &str,
    start: usize,
    record_history: bool,
    window: &mut Window,
    cx: &mut App,
) -> Range<Anchor> {
    note.update(cx, |note, cx| {
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let text = snapshot.text();
        // What is before it may have been changed since the file was read.
        let start = text
            .match_indices(source)
            .map(|(offset, _)| offset)
            .min_by_key(|offset| offset.abs_diff(start))
            .unwrap_or_else(|| text.floor_char_boundary(start));
        let end = text.floor_char_boundary(start + source.len());
        let range = snapshot.anchor_after(MultiBufferOffset(start))
            ..snapshot.anchor_before(MultiBufferOffset(end));
        note.change_selections(
            SelectionEffects::no_scroll()
                .nav_history(record_history)
                .unfold(),
            window,
            cx,
            |all| all.select_anchor_ranges([range.start..range.start]),
        );
        debug_assert!(range.start.to_offset(&snapshot) <= range.end.to_offset(&snapshot));
        range
    })
}
