//! Room in the page under a line, for what stands there for a while, so that it lies on no other
//! line. The page is held for it, so that the line and the room are both in sight.

use std::{cell::RefCell, rc::Rc};

use editor::{
    Editor, MeasuredPage,
    display_map::{DisplayRow, ToDisplayPoint as _},
};
use gpui::{App, Context, Entity, Pixels, WeakEntity, Window};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};

use crate::{
    page::{BookStep, Thing, ThingKind, drawn_in},
    page_layer, question_strip,
    reading::line_height,
};

/// Shared by all that show the same words, one after the other.
#[derive(Clone, Default)]
pub struct LentRoom(Rc<RefCell<Option<Lent>>>);

#[derive(Clone)]
struct Lent {
    /// The editor that draws the line, which in a callout is not that of the note.
    drawn_in: WeakEntity<Editor>,
    /// Where the line begins in it.
    start: Anchor,
    ours: (Anchor, Pixels),
    /// What was open in the page before, as under a paragraph in two versions.
    before: Option<(Anchor, Pixels)>,
}

impl LentRoom {
    pub fn is_open(&self) -> bool {
        self.0.borrow().is_some()
    }

    /// The same room for other words, which can take it to another line.
    pub fn for_others(&self) -> Self {
        Self(Rc::new(RefCell::new(self.0.borrow().clone())))
    }

    /// Whether something else has the room in the page now, as a question asked again under a
    /// paragraph.
    pub fn is_taken(&self, note: &Entity<Editor>, line: &Thing, cx: &App) -> bool {
        match &*self.0.borrow() {
            Some(lent) => lent.drawn_in.upgrade().is_some_and(|editor| {
                let opening = editor.read(cx).opening(cx);
                opening.is_some_and(|opening| opening != lent.ours)
            }),
            None => {
                let (editor, _) = drawn_in(note, line.range.end, cx);
                editor.read(cx).opening(cx).is_some()
            }
        }
    }

    /// Whether [`Self::open`] would change anything.
    pub fn is_wanted(
        &self,
        note: &Entity<Editor>,
        line: &Thing,
        step: Option<BookStep>,
        height: Pixels,
        cx: &App,
    ) -> bool {
        let (editor, below) = drawn_in(note, end_of(note, line, step, cx), cx);
        let drawn = editor.read(cx);
        let is_open = self.0.borrow().as_ref().is_some_and(|lent| {
            lent.drawn_in == editor
                && lent.ours == (below, height)
                && drawn.opening(cx) == Some(lent.ours)
        });
        // Under a widget that has the line inside it, the room would be for nothing.
        let is_in_a_widget = step.is_none()
            && line.kind == ThingKind::Text
            && drawn.drawn_text().is_some_and(|drawn| {
                let map = drawn.snapshot();
                map.is_block_line(below.to_display_point(map).row())
            });
        !is_open && !is_in_a_widget
    }

    /// Opens the page under `line`, or under all of its step on a page set like a book. Not while
    /// the page is being drawn.
    pub fn open(
        &self,
        note: &Entity<Editor>,
        line: &Thing,
        step: Option<BookStep>,
        height: Pixels,
        cx: &mut App,
    ) {
        let (editor, below) = drawn_in(note, end_of(note, line, step, cx), cx);
        let (_, start) = drawn_in(note, line.range.start, cx);
        let is_elsewhere = self
            .0
            .borrow()
            .as_ref()
            .is_some_and(|lent| lent.drawn_in != editor);
        if is_elsewhere {
            note.update(cx, |note, cx| self.close(note, cx));
        }
        let before = match &*self.0.borrow() {
            Some(lent) => lent.before,
            None => editor.read(cx).opening(cx),
        };
        let ours = (below, height);
        self.0.replace(Some(Lent {
            drawn_in: editor.downgrade(),
            start,
            ours,
            before,
        }));
        editor.update(cx, |editor, cx| editor.set_opening(Some(ours), cx));
    }

    /// The page is as it was before, unless somebody else has opened it since.
    pub fn close(&self, note: &mut Editor, cx: &mut Context<Editor>) {
        if let Some(lent) = self.0.take() {
            lent.change(note, Some(lent.ours), lent.before, cx);
        }
    }

    /// The room is where it was before others took it, who have closed it since.
    pub fn open_again(&self, note: &mut Editor, cx: &mut Context<Editor>) {
        if let Some(lent) = &*self.0.borrow() {
            lent.change(note, lent.before, Some(lent.ours), cx);
        }
    }

    /// Holds the page where it is, but for what it takes to have `line` in sight with the room
    /// under it. The page stands where it is then once that is no longer wanted.
    pub fn hold<T: 'static>(
        &self,
        note: &mut Editor,
        line: Thing,
        is_wanted: impl Fn() -> bool + 'static,
        window: &Window,
        cx: &mut Context<Editor>,
    ) {
        let room = self.clone();
        let start = line.range.start;
        note.hold_here(start, window, cx);
        note.also_show::<T>(start, cx, move |note, page, cx| {
            is_wanted().then(|| room.fit(note, &line, page, cx))
        });
    }

    fn fit(
        &self,
        note: &Editor,
        line: &Thing,
        page: &MeasuredPage,
        cx: &mut Context<Editor>,
    ) -> f64 {
        let span = |at, cx: &mut App| {
            note.text_span(at, None, page.map, page.line_height, page.window, cx)
        };
        let top = span(line.range.start, cx).start;
        let with_room = self.0.borrow().as_ref().and_then(|lent| {
            if lent.drawn_in.entity_id() == cx.entity_id() {
                return Some(lent.height(note, page.line_height, page.window, cx));
            }
            let height = |body: &mut Editor, cx: &mut Context<Editor>| {
                let line_height = line_height(body, page.window, cx);
                lent.height(body, line_height, page.window, cx)
            };
            lent.drawn_in.update(cx, height).ok()
        });
        let end = match with_room {
            Some(height) => top + page.lines(height),
            None => span(line.range.end, cx).end,
        };
        let row = page.map.row_for_visual_y(top);
        let above = question_strip::covered_at(note, row, page.line_height, cx);
        let below = page_layer::covered_foot(note);
        let height = page.lines(page.bounds.size.height);
        // At reading height when nothing of it is on the page.
        let is_far = end <= page.scrolled || page.scrolled + height <= top;
        let from = if is_far {
            top - height * 0.38
        } else {
            page.scrolled
        };
        // Of a paragraph longer than the page its end is in sight, with the words.
        let top = if line.kind == ThingKind::Text {
            top.max(end - height + page.lines(above + below))
        } else {
            top
        };
        page.fit_at(from, top..end, above, below)
    }
}

impl Lent {
    /// Not where the page is open for somebody else.
    fn change(
        &self,
        note: &mut Editor,
        from: Option<(Anchor, Pixels)>,
        to: Option<(Anchor, Pixels)>,
        cx: &mut Context<Editor>,
    ) {
        let change = |editor: &mut Editor, cx: &mut Context<Editor>| {
            if editor.opening(cx) == from {
                editor.set_opening(to, cx);
            }
        };
        if self.drawn_in.entity_id() == cx.entity_id() {
            change(note, cx);
        } else {
            self.drawn_in.update(cx, change).ok();
        }
    }

    /// From the top of the line to the end of the room.
    fn height(
        &self,
        editor: &Editor,
        line_height: Pixels,
        window: &Window,
        cx: &mut App,
    ) -> Pixels {
        let map = editor.display_snapshot(cx);
        let top = editor
            .text_span(self.start, None, &map, line_height, window, cx)
            .start;
        let row = self.ours.0.to_display_point(&map).row();
        let block = map
            .blocks_in_range(row..DisplayRow(row.0 + 1))
            .find(|(_, block)| block.height() > 0);
        let after = block.map_or(row.0 + 1, |(start, block)| start.0 + block.height());
        line_height * (map.visual_y_for_row(f64::from(after)) - top) as f32
    }
}

/// Where the page opens for words under `line`.
fn end_of(note: &Entity<Editor>, line: &Thing, step: Option<BookStep>, cx: &App) -> Anchor {
    if let Some(step) = step {
        return step.formula;
    }
    // After all of the paragraph, on however many rows the page has it now.
    if line.kind == ThingKind::Text {
        return line.range.end;
    }
    // Stay inside a block, even where it ends at the start of the next line.
    let text = note.read(cx).buffer().read(cx).snapshot(cx);
    let start = line.range.start.to_offset(&text).0;
    let end = line.range.end.to_offset(&text).0;
    let width = text
        .reversed_chars_at(MultiBufferOffset(end))
        .next()
        .map_or(0, char::len_utf8);
    text.anchor_after(MultiBufferOffset(end.saturating_sub(width).max(start)))
}
