//! Room in the page under the line, for what is written there, so that it lies on no other line.
//! It is open while the words are there.

use std::collections::HashMap;

use editor::{Editor, display_map::ToDisplayPoint as _};
use gpui::{App, Entity, EntityId, Global, Pixels, Window, px};
use markdown_live_preview::{BookStep, Thing, ThingKind};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};

/// Between the words and what comes after them.
const AFTER: Pixels = px(18.);

#[derive(Default)]
struct Rooms(HashMap<EntityId, Room>);

impl Global for Rooms {}

struct Room {
    ours: (Anchor, f32),
    /// Of `ours`, as it was asked for.
    height: Pixels,
    /// What was open in the page before, as under a paragraph in two versions.
    before: Option<(Anchor, f32)>,
}

pub(super) fn is_made(note: &Entity<Editor>, cx: &App) -> bool {
    cx.try_global::<Rooms>()
        .is_some_and(|rooms| rooms.0.contains_key(&note.entity_id()))
}

/// Opens the page for words `height` high under `line`, or under all of its `step` on a page set
/// like a book. It does so on the next frame, as the page is being drawn now; `is_wanted` says then
/// whether the words are still there.
pub(super) fn make(
    note: &Entity<Editor>,
    line: &Thing,
    step: Option<BookStep>,
    height: Pixels,
    is_wanted: impl FnOnce() -> bool + 'static,
    window: &Window,
    cx: &App,
) {
    let text = note.read(cx).buffer().read(cx).snapshot(cx);
    let below = step.map_or_else(
        || {
            // In the last row of the line: its end can be the start of the next one.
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
    let height = height + super::paper::GAP + AFTER;
    let editor = note.read(cx);
    let is_open = cx.try_global::<Rooms>().is_some_and(|rooms| {
        rooms.0.get(&note.entity_id()).is_some_and(|room| {
            room.height == height && room.ours.0 == below && editor.opening(cx) == Some(room.ours)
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
    window.on_next_frame(move |window, cx| {
        let Some(note) = note.upgrade() else {
            return;
        };
        if !is_wanted() {
            return;
        }
        note.update(cx, |note, cx| {
            let row = note.style(cx).text.line_height_in_pixels(window.rem_size());
            let ours = (below, height / row);
            let before = note.opening(cx);
            let id = cx.entity_id();
            let rooms = cx.default_global::<Rooms>();
            let room = rooms.0.entry(id).or_insert(Room {
                ours,
                height,
                before,
            });
            room.ours = ours;
            room.height = height;
            note.set_opening(Some(ours), cx);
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
    if let Some(room) = room
        && note.opening(cx) == Some(room.ours)
    {
        note.set_opening(room.before, cx);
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
