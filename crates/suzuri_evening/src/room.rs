//! Room in the page under the line, for what is written there, so that it lies on no other line.
//! It is open while the words are there.

use std::collections::HashMap;

use editor::{Editor, display_map::ToDisplayPoint as _};
use gpui::{App, Entity, EntityId, Global, Pixels, WeakEntity, Window, px};
use markdown_live_preview::{Thing, ThingKind, drawn_in};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};

/// Between the words and what comes after them.
const AFTER: Pixels = px(18.);

#[derive(Default)]
struct Rooms(HashMap<EntityId, Room>);

impl Global for Rooms {}

struct Room {
    /// The editor that draws the line, which in a callout is not that of the note.
    drawn_in: WeakEntity<Editor>,
    ours: (Anchor, f32),
    /// Of `ours`, as it was asked for.
    height: Pixels,
    page_height: Pixels,
    /// What was open in the page before, as under a paragraph in two versions.
    before: Option<(Anchor, f32)>,
    /// The page was scrolled to bring the room into sight.
    has_moved: bool,
}

impl Room {
    fn close(&self, note: &mut Editor, cx: &mut gpui::Context<Editor>) {
        let close = |editor: &mut Editor, cx: &mut gpui::Context<Editor>| {
            if editor.opening(cx) == Some(self.ours) {
                editor.set_opening(self.before, cx);
            }
        };
        if self.drawn_in.entity_id() == cx.entity_id() {
            close(note, cx);
        } else {
            self.drawn_in.update(cx, close).ok();
        }
    }
}

/// How the page may move to bring the words into sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Moves {
    Freely,
    /// Only as long as nobody has moved it since the note was opened.
    AsOpened,
    Never,
}

impl Moves {
    /// Moves the page of `note` down by that many lines.
    pub(super) fn go_down(
        self,
        lines: f64,
        note: &mut Editor,
        window: &mut Window,
        cx: &mut gpui::Context<Editor>,
    ) {
        match self {
            Self::Freely => {
                let mut scroll = note.scroll_position(cx);
                let map = note.display_snapshot(cx);
                scroll.y = map.row_after_visual_offset(scroll.y, lines);
                note.set_scroll_position(scroll, window, cx);
            }
            // The reader may have scrolled since the words were measured.
            Self::AsOpened if note.is_as_opened(cx) => note.open_further_down(lines, window, cx),
            Self::AsOpened | Self::Never => {}
        }
    }
}

/// Whether something else has the room in the page now, as a question asked again under a
/// paragraph.
pub(super) fn is_taken(note: &Entity<Editor>, line: &Thing, cx: &App) -> bool {
    let room = cx
        .try_global::<Rooms>()
        .and_then(|rooms| rooms.0.get(&note.entity_id()));
    let opening = match room {
        Some(room) => {
            let opening = room
                .drawn_in
                .upgrade()
                .and_then(|editor| editor.read(cx).opening(cx));
            opening.filter(|opening| *opening != room.ours)
        }
        None => {
            let (holder, _) = drawn_in(note, line.range.end, cx);
            holder.read(cx).opening(cx)
        }
    };
    opening.is_some()
}

pub(super) fn is_made(note: &Entity<Editor>, cx: &App) -> bool {
    cx.try_global::<Rooms>()
        .is_some_and(|rooms| rooms.0.contains_key(&note.entity_id()))
}

/// Whether the page was scrolled for the words.
pub(super) fn has_moved(note: EntityId, cx: &App) -> bool {
    cx.try_global::<Rooms>()
        .and_then(|rooms| rooms.0.get(&note))
        .is_some_and(|room| room.has_moved)
}

/// How far the words go on below the page, as far as that can be helped: the line stays in sight.
pub(super) fn below_page(line: &Thing, place: super::paper::Placement) -> Pixels {
    let below = place.foot() + AFTER - place.page.bottom();
    // Of a paragraph longer than the page its end is in sight, with the words.
    if line.kind == ThingKind::Text {
        below
    } else {
        below.min(place.lit.top() - place.page.top())
    }
}

/// Opens the page for the words under `line`, or under all of its step on a page set
/// like a book. It does so on the next frame, as the page is being drawn now; `is_wanted` says then
/// whether the words are still there.
pub(super) fn make(
    note: &Entity<Editor>,
    line: &Thing,
    place: super::paper::Placement,
    moves: Moves,
    is_wanted: impl FnOnce() -> bool + 'static,
    window: &Window,
    cx: &App,
) {
    let step = place.step;
    let below = step.map_or_else(
        || {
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
        },
        |step| step.formula,
    );
    let (holder, below) = drawn_in(note, below, cx);
    let height = place.foot() - place.field.top() + super::paper::GAP + AFTER;
    let page_height = place.page.size.height;
    let overflow = below_page(line, place);
    let editor = holder.read(cx);
    let is_open = cx.try_global::<Rooms>().is_some_and(|rooms| {
        rooms.0.get(&note.entity_id()).is_some_and(|room| {
            room.height == height
                && room.drawn_in == holder
                && room.page_height == page_height
                && room.ours.0 == below
                && editor.opening(cx) == Some(room.ours)
        })
    });
    // Under a widget that has the line inside it, the room would be for nothing.
    let is_in_a_widget = step.is_none()
        && line.kind == ThingKind::Text
        && editor.drawn_text().is_some_and(|drawn| {
            let map = drawn.snapshot();
            map.is_block_line(below.to_display_point(map).row())
        });
    // While nothing changes, nothing is drawn.
    if is_open || is_in_a_widget {
        return;
    }
    let note = note.downgrade();
    let holder = holder.downgrade();
    window.on_next_frame(move |window, cx| {
        let Some((note, holder)) = note.upgrade().zip(holder.upgrade()) else {
            return;
        };
        if !is_wanted() {
            return;
        }
        let id = note.entity_id();
        let is_elsewhere = cx
            .try_global::<Rooms>()
            .and_then(|rooms| rooms.0.get(&id))
            .is_some_and(|room| room.drawn_in != holder);
        let has_moved = has_moved(id, cx);
        if is_elsewhere {
            note.update(cx, give_back);
        }
        holder.update(cx, |editor, cx| {
            let row = editor
                .style(cx)
                .text
                .line_height_in_pixels(window.rem_size());
            let ours = (below, height / row);
            let before = editor.opening(cx);
            let drawn_in = cx.weak_entity();
            let rooms = cx.default_global::<Rooms>();
            let room = rooms.0.entry(id).or_insert(Room {
                drawn_in,
                ours,
                height,
                page_height,
                before,
                has_moved,
            });
            room.ours = ours;
            room.height = height;
            room.page_height = page_height;
            room.has_moved |= overflow > px(0.) && moves == Moves::Freely;
            editor.set_opening(Some(ours), cx);
        });
        note.update(cx, |note, cx| {
            let row = note.style(cx).text.line_height_in_pixels(window.rem_size());
            // At the foot of the page, bring the new space into sight too.
            if overflow > px(0.) {
                moves.go_down(f64::from(overflow / row), note, window, cx);
            }
        });
    });
}

/// The page is as it was before the words, unless somebody else has opened it since.
pub(super) fn give_back(note: &mut Editor, cx: &mut gpui::Context<Editor>) {
    let id = cx.entity_id();
    let room = cx
        .try_global::<Rooms>()
        .is_some_and(|rooms| rooms.0.contains_key(&id))
        .then(|| cx.global_mut::<Rooms>().0.remove(&id))
        .flatten();
    if let Some(room) = room {
        room.close(note, cx);
    }
}

/// The same, while the page is being drawn.
pub(super) fn give_back_soon(note: &Entity<Editor>, window: &Window, cx: &App) {
    if !is_made(note, cx) {
        return;
    }
    let note = note.downgrade();
    window.on_next_frame(move |_, cx| {
        note.update(cx, give_back).ok();
    });
}
