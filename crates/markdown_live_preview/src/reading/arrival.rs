//! The one way to take the page to where something is drawn. Where that is and how high the widgets
//! around it are is known only once the page is laid out, so whoever moves the page for it looks
//! again in each layout. The editor lays out anew what was moved, before the frame is shown (see
//! `settled_layout` in the editor): on the screen the page is there at once.

use std::rc::Rc;

use editor::Editor;
use gpui::{App, Context, Entity, Window};

use super::place;
use crate::{LivePreviewAddon, sheet};

/// A widget can be drawn from what a task has read, and is another height then.
const FRAMES: usize = 5;

type Act = Rc<dyn Fn(&Entity<Editor>, &mut Window, &mut App)>;

pub(super) struct Arrival {
    /// Of `NoteReading::movements`.
    movement: usize,
    act: Act,
    /// Where it had the page after the last layout.
    left_at: Option<ScrolledTo>,
}

/// Has `act` move the page in each layout of the next frames, unless the reader moves it meanwhile
/// or it is to be somewhere else. It has to leave a page alone that is where it should be.
pub fn arrive(
    editor: &mut Editor,
    window: &Window,
    cx: &mut Context<Editor>,
    act: impl Fn(&Entity<Editor>, &mut Window, &mut App) + 'static,
) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.reading.movements += 1;
    let movement = addon.reading.movements;
    addon.reading.arrival = Some(Arrival {
        movement,
        act: Rc::new(act),
        left_at: None,
    });
    editor.leave_opened_place();
    cx.notify();
    // The callbacks of a frame run before it is drawn.
    after_frames(FRAMES + 1, window, cx, move |editor| {
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
            let arrival = &mut addon.reading.arrival;
            arrival.take_if(|arrival| arrival.movement == movement);
        }
    });
}

/// The same, for what needs nothing but the editor.
pub(crate) fn arrive_with(
    editor: &mut Editor,
    window: &Window,
    cx: &mut Context<Editor>,
    act: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) {
    arrive(editor, window, cx, move |editor, window, cx| {
        editor.update(cx, |editor, cx| act(editor, window, cx));
    });
}

/// For `editor::Addon`: runs in every layout of a note, once it is known where all of it is drawn.
pub(crate) fn after_layout(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let drawn_at = scrolled_to(editor.read(cx), cx);
    sheet::keep_piece_in_view(editor, window, cx);
    let act = editor.read_with(cx, |editor, _| {
        let reading = &editor.addon::<LivePreviewAddon>()?.reading;
        let movements = reading.movements;
        let arrival = reading.arrival.as_ref();
        let current = arrival.filter(|arrival| arrival.movement == movements)?;
        Some(current.act.clone())
    });
    if let Some(act) = act {
        act(editor, window, cx);
    }
    if drawn_at == scrolled_to(editor.read(cx), cx) {
        place::remember_top(editor, window, cx);
    }
    editor.update(cx, |editor, cx| {
        let now = scrolled_to(editor, cx);
        if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
            && let Some(arrival) = &mut addon.reading.arrival
        {
            arrival.left_at = Some(now);
        }
    });
}

/// The page was scrolled. Unless that was in its layout, it is somewhere else by somebody's wish.
pub(super) fn page_scrolled(editor: &mut Editor, cx: &App) {
    let now = scrolled_to(editor, cx);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        let is_elsewhere = |arrival: &mut Arrival| arrival.left_at.is_some_and(|at| at != now);
        addon.reading.arrival.take_if(is_elsewhere);
    }
}

pub(super) fn after_frames(
    left: usize,
    window: &Window,
    cx: &mut Context<Editor>,
    act: impl FnOnce(&mut Editor) + 'static,
) {
    let editor = cx.weak_entity();
    window.on_next_frame(move |window, cx| {
        editor
            .update(cx, |editor, cx| match left {
                0 | 1 => act(editor),
                _ => after_frames(left - 1, window, cx, act),
            })
            .ok();
    });
}

pub(super) type ScrolledTo = (multi_buffer::Anchor, f64);

pub(super) fn scrolled_to(note: &Editor, cx: &App) -> ScrolledTo {
    let scroll = note.scroll_manager.shared_scroll_anchor(cx).scroll_anchor;
    (scroll.anchor, scroll.offset.y)
}
