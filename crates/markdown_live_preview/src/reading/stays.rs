//! The page stays where it is when a widget changes its height that the top of the page is in the
//! middle of, as a long callout or an embedded note. The editor keeps the line at the top in its
//! place, but such a widget is one line to it. Pictures, formulas and tables in it take their
//! heights when they are there, and what is read below them would go down.

use std::iter;

use editor::Editor;
use gpui::{App, Entity, Pixels, WeakEntity, Window, px};
use multi_buffer::Anchor;

use super::{behaviour, page::Look, place};
use crate::{LivePreviewAddon, page, question_strip};

/// What was at the top of the page in the last layout, when a widget draws it.
pub(super) struct TopInside {
    scrolled_to: ScrolledTo,
    edits: usize,
    look: Look,
    /// Draws the text.
    body: WeakEntity<Editor>,
    text: Anchor,
    y: Pixels,
}

/// Runs in each layout, after whatever else moves the page, which was laid out at `drawn_at`.
pub(super) fn hold_top(
    editor: &Entity<Editor>,
    drawn_at: ScrolledTo,
    window: &mut Window,
    cx: &mut App,
) {
    let before = editor.update(cx, |editor, _| {
        let addon = editor.addon_mut::<LivePreviewAddon>()?;
        addon.reading.top_inside.take()
    });
    // Otherwise it is known where that text is after the next layout.
    let is_drawn = scrolled_to(editor.read(cx), cx) == drawn_at;
    let mut top = before.filter(|top| is_drawn && top.is_same_page(editor.read(cx), cx));
    if let Some(top) = &mut top
        && let Some(y) = place::screen_y_in(&top.body, top.text, window, cx)
        && (y - top.y).abs() > px(1.)
    {
        editor.update(cx, |editor, cx| {
            let lines = (y - top.y) / place::line_height(editor, window, cx);
            let line = behaviour::scrolled(editor, cx) + f64::from(lines);
            behaviour::scroll_to_line(editor, line.max(0.), window, cx);
            // Another layout looks whether it is there now.
            top.scrolled_to = scrolled_to(editor, cx);
        });
    } else {
        top = is_drawn
            .then(|| TopInside::of(editor, window, cx))
            .flatten();
    }
    editor.update(cx, |editor, _| {
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            addon.reading.top_inside = top;
        }
    });
}

impl TopInside {
    fn of(editor: &Entity<Editor>, window: &Window, cx: &mut App) -> Option<Self> {
        let note = editor.read(cx);
        let bounds = note.last_bounds()?;
        let top = bounds.top() + question_strip::covered(note);
        let is_at_top = |body: &&WeakEntity<Editor>| {
            let bounds = body
                .upgrade()
                .and_then(|body| body.read(cx).last_bounds().copied());
            bounds.is_some_and(|bounds| bounds.top() < top && top < bounds.bottom())
        };
        let bodies = page::drawn_bodies(note);
        let body_in = |outer| bodies.get(&outer)?.iter().find(is_at_top);
        // One callout can stand in another.
        let innermost = iter::successors(body_in(editor.entity_id()), |body| {
            body_in(body.entity_id())
        });
        let body = innermost.last()?.clone();
        let text = place::first_text_in(&body, top, window, cx)?;
        // As it is asked for next time: a text can start lower than the widget that has it.
        let y = place::screen_y_in(&body, text, window, cx)?;
        let note = editor.read(cx);
        Some(Self {
            scrolled_to: scrolled_to(note, cx),
            edits: edits(note, cx),
            look: Look::of(note),
            body,
            text,
            y,
        })
    }

    /// Whether nobody has scrolled or written since.
    fn is_same_page(&self, note: &Editor, cx: &App) -> bool {
        self.scrolled_to == scrolled_to(note, cx)
            && self.edits == edits(note, cx)
            && self.look == Look::of(note)
            && !note.holds_line()
    }
}

/// The line at the top of the page, and how much of it is above that. It is the same for as long as
/// nobody scrolls, whatever becomes of the heights.
pub(super) type ScrolledTo = (Anchor, f64);

pub(super) fn scrolled_to(note: &Editor, cx: &App) -> ScrolledTo {
    let scroll = note.scroll_manager.shared_scroll_anchor(cx).scroll_anchor;
    (scroll.anchor, scroll.offset.y)
}

fn edits(note: &Editor, cx: &App) -> usize {
    note.buffer().read(cx).snapshot(cx).edit_count()
}
