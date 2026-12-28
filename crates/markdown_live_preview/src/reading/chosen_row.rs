//! One row of a page can be chosen, with a click. The keys then mean that row, wherever the pointer
//! is, and a thin line at its left shows which it is. Without one they mean the row under the
//! pointer, if that has moved since the last key, and the same line shows it faintly.
//!
//! Everything that acts on a row asks [`row_meant`] first, so that all of it means the same one.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use collections::HashMap;
use editor::{Editor, EditorEvent, TextOverlayContext};
use gpui::{
    App, Bounds, Context, DispatchPhase, Entity, Global, IntoElement as _, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Styled as _,
    Subscription, Task, WeakEntity, Window, WindowId, canvas, fill, point, px, size,
};
use multi_buffer::{Anchor, MultiBufferSnapshot};
use theme::ActiveTheme as _;

use super::{behaviour, is_reading, place};
use crate::{
    LivePreviewAddon,
    covered::is_partly_off_page,
    is_a_click,
    page::{Page, RowLinePlace, Thing},
    page_layer::{
        self, LayerElements, LayerOwner, PageLayer, RowLine, has_page_layer, note_editors,
        set_page_layer,
    },
};

const WIDTH: Pixels = px(2.);
/// Between the line and its row.
const GAP: Pixels = px(8.);
/// Where the page has no room for more.
const LEAST_GAP: Pixels = px(3.);
/// How far the pointer may slip in a click.
/// A pointer that rests shows its row for this long.
const RESTS: Duration = Duration::from_secs(3);
/// A row that was chosen out of sight has so many frames to come into sight.
const FRAMES_TO_COME: usize = 12;

/// A row that a key acts on.
#[derive(Clone, Debug)]
pub struct RowMeant {
    pub row: Thing,
    pub by: MeantBy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeantBy {
    /// It was chosen.
    Choice,
    /// Nothing is chosen, and the pointer has come to it since the last key.
    Pointer,
}

impl MeantBy {
    fn strength(self) -> f32 {
        match self {
            Self::Choice => 1.,
            Self::Pointer => 0.35,
        }
    }

    fn comes(self) -> Duration {
        Duration::from_millis(match self {
            Self::Choice => 120,
            Self::Pointer => 80,
        })
    }

    fn goes(self) -> Duration {
        Duration::from_millis(match self {
            Self::Choice => 120,
            Self::Pointer => 200,
        })
    }
}

/// What a note knows of its rows while it is read.
#[derive(Default)]
pub(crate) struct ChosenRow {
    chosen: Option<Chosen>,
    /// Esc lets go of the row. It can still be asked about until the page moves.
    last: Option<Thing>,
    press: Option<Press>,
    /// Stays until the next press, for what listens to the button being let go.
    was_pressed_when_chosen: bool,
    /// Where the pointer is while it is on the page, with nothing in front of it. The page itself
    /// cannot be asked: it says no for as long as a key was the last thing that happened.
    pub(super) pointer: Option<Point<Pixels>>,
    pointed: Option<Pointed>,
    /// Whether the next frame looks at what is under the pointer.
    is_look_due: bool,
    lines: Vec<Line>,
    #[cfg(test)]
    pub(crate) looks: usize,
    /// The lines of the last frame, and how much of the colour they had.
    #[cfg(test)]
    pub(crate) painted: Vec<(Bounds<Pixels>, f32)>,
}

struct Chosen {
    row: Thing,
    /// What it says, by which it is known again after an edit.
    text: String,
    sight: Sight,
    /// Where the page stood when the row was last in sight.
    scrolled: f64,
    /// The arrows moved the page last, on their way to the next row.
    is_by_arrows: bool,
}

#[derive(Clone, Copy)]
enum Sight {
    /// It holds this place, and the page is on its way there.
    Coming {
        at: Anchor,
        frames_left: usize,
    },
    In,
    Out,
}

struct Press {
    at: Point<Pixels>,
    row: Option<Thing>,
    /// Not the second one of a double click.
    is_first: bool,
}

/// How the page goes to a row that is cut by its edge.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    AtOnce,
    Glides,
    /// With a line to spare, for what comes after the row.
    GlidesPast,
}

/// The row under the pointer that is shown.
struct Pointed {
    row: Thing,
    /// Where nothing else can be under the pointer, if there is such a place.
    area: Option<Bounds<Pixels>>,
    moved_at: Instant,
    _rest: Task<()>,
}

/// A line that comes, stands or goes.
struct Line {
    row: Thing,
    by: MeantBy,
    from: f32,
    to: f32,
    began: Instant,
    takes: Duration,
}

impl Line {
    fn strength(&self, now: Instant) -> f32 {
        if !self.is_moving(now) {
            return self.to;
        }
        let elapsed = now.saturating_duration_since(self.began).as_secs_f32();
        self.from + (self.to - self.from) * elapsed / self.takes.as_secs_f32()
    }

    fn is_moving(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.began) < self.takes
    }
}

impl ChosenRow {
    /// Has the line of `wanted` come, and all others go.
    fn aim(
        &mut self,
        wanted: Option<&RowMeant>,
        is_at_once: bool,
        now: Instant,
        snapshot: &MultiBufferSnapshot,
    ) {
        let takes = |time: Duration| if is_at_once { Duration::ZERO } else { time };
        let mut is_there = false;
        for line in &mut self.lines {
            let meant = wanted.filter(|meant| meant.row.is_same(&line.row, snapshot));
            is_there |= meant.is_some();
            let to = meant.map_or(0., |meant| meant.by.strength());
            if line.to != to {
                line.from = line.strength(now);
                line.to = to;
                line.began = now;
                line.takes = takes(meant.map_or(line.by.goes(), |meant| meant.by.comes()));
            }
            if let Some(meant) = meant {
                line.by = meant.by;
            }
        }
        if let Some(meant) = wanted
            && !is_there
        {
            self.lines.push(Line {
                row: meant.row.clone(),
                by: meant.by,
                from: 0.,
                to: meant.by.strength(),
                began: now,
                takes: takes(meant.by.comes()),
            });
        }
        self.lines
            .retain(|line| line.to > 0. || line.is_moving(now));
    }
}

/// The pointer at the last key.
struct LastKey {
    pointer: Point<Pixels>,
    /// Since the key before.
    had_moved: bool,
    /// What the key does is still going on.
    is_pressed: bool,
}

#[derive(Default)]
struct LastKeys(HashMap<WindowId, LastKey>);

impl Global for LastKeys {}

pub(crate) fn init(cx: &mut App) {
    cx.intercept_keystrokes(|_, window, cx| {
        let pointer = window.mouse_position();
        let window = window.window_handle().window_id();
        let keys = &mut cx.default_global::<LastKeys>().0;
        let had_moved = keys.get(&window).is_none_or(|last| last.pointer != pointer);
        keys.insert(
            window,
            LastKey {
                pointer,
                had_moved,
                is_pressed: true,
            },
        );
        // After all that the key does.
        cx.defer(move |cx| {
            if let Some(last) = cx.default_global::<LastKeys>().0.get_mut(&window) {
                last.is_pressed = false;
            }
            for editor in note_editors(cx) {
                let shows = editor
                    .read(cx)
                    .addon::<LivePreviewAddon>()
                    .is_some_and(|addon| {
                        addon.reading.window == Some(window)
                            && addon.reading.chosen_row.pointed.is_some()
                    });
                if shows {
                    editor.update(cx, forget_pointed);
                }
            }
        });
    })
    .detach();
}

/// Whether the pointer, which is at `pointer`, has moved since the last key. To what a key does that
/// is the key before it.
fn has_pointer_moved(pointer: Point<Pixels>, window: &Window, cx: &App) -> bool {
    let last = cx
        .try_global::<LastKeys>()
        .and_then(|keys| keys.0.get(&window.window_handle().window_id()));
    last.is_none_or(|last| {
        if last.is_pressed {
            last.had_moved
        } else {
            last.pointer != pointer
        }
    })
}

/// The chosen row, while any of it is in sight or the page is on its way to it. Works inside an
/// update of the editor.
pub fn chosen_row(editor: &Editor) -> Option<&Thing> {
    let addon = editor
        .addon::<LivePreviewAddon>()
        .filter(|addon| addon.reading.on)?;
    let chosen = addon.reading.chosen_row.chosen.as_ref()?;
    let is_shown = !matches!(chosen.sight, Sight::Out) && !is_partly_off_page(editor);
    is_shown.then_some(&chosen.row)
}

/// The row a key means now. `None`: nothing is chosen and nothing is pointed at, and the caller goes
/// by its own rule. `Some` is final: where there is nothing to do with that row, nothing is done
/// with another.
///
/// The editor must not be in an update: ask before `editor.update`, and hand the row in.
pub fn row_meant(editor: &Entity<Editor>, window: &Window, cx: &App) -> Option<RowMeant> {
    let note = editor.read(cx);
    if let Some(row) = chosen_row(note) {
        return Some(RowMeant {
            row: row.clone(),
            by: MeantBy::Choice,
        });
    }
    if !is_reading(note) || is_partly_off_page(note) {
        return None;
    }
    let pointer = note
        .addon::<LivePreviewAddon>()?
        .reading
        .chosen_row
        .pointer?;
    if pointer != window.mouse_position() || !has_pointer_moved(pointer, window, cx) {
        return None;
    }
    let row = Page::of(editor.entity_id(), note, cx)?.row_at(pointer)?;
    Some(RowMeant {
        row,
        by: MeantBy::Pointer,
    })
}

/// Space and ? can return to a row after Esc until the page moves.
pub fn row_for_study(editor: &Entity<Editor>, window: &Window, cx: &App) -> Option<RowMeant> {
    row_meant(editor, window, cx).or_else(|| {
        let note = editor.read(cx);
        if !is_reading(note) || is_partly_off_page(note) {
            return None;
        }
        let row = note
            .addon::<LivePreviewAddon>()?
            .reading
            .chosen_row
            .last
            .as_ref()?;
        Page::of(editor.entity_id(), note, cx)?.row_line_place(row)?;
        Some(RowMeant {
            row: row.clone(),
            by: MeantBy::Choice,
        })
    })
}

/// With no choice, pointer or explanation, look near the middle.
pub fn default_study_row(editor: &Entity<Editor>, cx: &App) -> Option<Thing> {
    let note = editor.read(cx);
    if !is_reading(note) || is_partly_off_page(note) {
        return None;
    }
    Page::of(editor.entity_id(), note, cx)?.study_row()
}

/// Chooses the row that holds the start of `range`, and brings all of it into sight, at once if it
/// is on the page and else within a few frames. False, and nothing changes, where there is no row
/// that can be chosen.
pub fn choose_row(
    editor: &Entity<Editor>,
    range: std::ops::Range<Anchor>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    editor.update(cx, |editor, cx| {
        if !is_reading(editor) || is_partly_off_page(editor) {
            return false;
        }
        let page = Page::of(cx.entity_id(), editor, cx);
        let Some(row) = page.and_then(|page| page.row_holding(&range.start)) else {
            return false;
        };
        choose(editor, row, Way::AtOnce, window, cx);
        true
    })
}

/// True if a row was let go.
pub fn let_go_of_row(editor: &mut Editor, cx: &mut Context<Editor>) -> bool {
    let was_chosen = state(editor).is_some_and(|state| state.chosen.take().is_some());
    if was_chosen {
        cx.notify();
    }
    was_chosen
}

/// Whether the press that is being released now was on the row that was chosen before it.
pub fn was_pressed_when_chosen(editor: &Editor) -> bool {
    editor
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.reading.chosen_row.was_pressed_when_chosen)
}

fn state(editor: &mut Editor) -> Option<&mut ChosenRow> {
    let addon = editor.addon_mut::<LivePreviewAddon>()?;
    Some(&mut addon.reading.chosen_row)
}

pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> [Subscription; 2] {
    let this = cx.entity();
    let weak_editor = cx.weak_entity();
    [
        cx.subscribe(&this, |editor, _, event: &EditorEvent, cx| match event {
            EditorEvent::BufferEdited => text_changed(editor, cx),
            EditorEvent::ScrollPositionChanged { .. } => {
                if let Some(state) = state(editor) {
                    state.last = None;
                }
                forget_pointed(editor, cx);
            }
            _ => {}
        }),
        editor.register_action_renderer(move |editor, window, _| {
            if is_reading(editor) {
                listen(&weak_editor, window);
            }
        }),
    ]
}

/// Before anything else hears of the mouse, and without keeping it from anything.
fn listen(editor: &WeakEntity<Editor>, window: &mut Window) {
    let pressed = editor.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && let Some(editor) = pressed.upgrade()
        {
            press(&editor, event, window, cx);
        }
    });
    let released = editor.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
            released
                .update(cx, |editor, cx| release(editor, event, window, cx))
                .ok();
        }
    });
    let moved = editor.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && let Some(editor) = moved.upgrade()
        {
            point_at(&editor, event, window, cx);
        }
    });
    let left = editor.clone();
    window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            left.update(cx, |editor, cx| {
                set_pointer(editor, None, cx);
                forget_pointed(editor, cx);
            })
            .ok();
        }
    });
}

/// Whether the pointer is on the page itself.
fn is_on_page(editor: &Editor, window: &Window) -> bool {
    editor
        .drawn_text()
        .is_some_and(|drawn| drawn.is_hovered(window))
}

/// Whether the rows have the mouse at `position`, and no layer over them.
fn has_mouse(editor: &Entity<Editor>, position: Point<Pixels>, cx: &App) -> bool {
    let note = editor.read(cx);
    page_layer::row_line(note, cx) == RowLine::Free
        && !page_layer::any_takes_click(note, position, cx)
}

fn press(editor: &Entity<Editor>, event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    let at = event.position;
    let is_on_page = is_on_page(editor.read(cx), window);
    let is_click = is_on_page
        && event.button == MouseButton::Left
        && !event.modifiers.modified()
        && !page_layer::any_takes_click(editor.read(cx), at, cx);
    // An answer may still hold the row here and close at this very click.
    let is_ours = is_click && page_layer::row_line(editor.read(cx), cx) != RowLine::Hidden;
    editor.update(cx, |editor, cx| {
        set_pointer(editor, is_on_page.then_some(at), cx);
        let row = is_click.then(|| row_at(editor, at, cx)).flatten();
        let was_chosen = row
            .as_ref()
            .zip(chosen_row(editor))
            .is_some_and(|(row, chosen)| {
                row.is_same(chosen, &editor.buffer().read(cx).snapshot(cx))
            });
        if let Some(state) = state(editor) {
            state.was_pressed_when_chosen = was_chosen;
            state.press = is_ours.then_some(Press {
                at,
                row,
                is_first: event.click_count == 1,
            });
        }
    });
}

fn release(
    editor: &mut Editor,
    event: &MouseUpEvent,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let Some(press) = state(editor).and_then(|state| state.press.take()) else {
        return;
    };
    let position = event.position;
    let clicked = is_a_click(MouseButton::Left, press.at, event);
    // An answer that holds the row closes at this same click: after every layer has heard it.
    cx.defer_in(window, move |editor, window, cx| {
        if page_layer::row_line(editor, cx) != RowLine::Free {
            return;
        }
        if !clicked {
            let_go_of_row(editor, cx);
        } else if press.is_first {
            match press.row {
                Some(row) => {
                    if row_at(editor, position, cx).is_some_and(|now| {
                        row.is_same(&now, &editor.buffer().read(cx).snapshot(cx))
                    }) {
                        choose(editor, row, Way::Glides, window, cx);
                    }
                }
                None => {
                    let_go_of_row(editor, cx);
                }
            }
        }
    });
}

fn row_at(editor: &Editor, position: Point<Pixels>, cx: &Context<Editor>) -> Option<Thing> {
    if is_partly_off_page(editor) {
        return None;
    }
    Page::of(cx.entity_id(), editor, cx)?.row_at(position)
}

fn choose(
    editor: &mut Editor,
    row: Thing,
    way: Way,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let scrolled = editor.scroll_position(cx).y;
    let Some(page) = Page::of(cx.entity_id(), editor, cx) else {
        return;
    };
    let text = page.text_of(&row);
    // A row at the foot may be drawn but hidden to avoid showing half
    // a line. Scroll the rest of it into sight like any other cut row.
    let is_in_sight = page.row_line_place(&row).is_some()
        || editor
            .addon::<LivePreviewAddon>()
            .and_then(|addon| addon.reading.edge.trimmed)
            .is_some_and(|foot| {
                page.visible_bounds(&row)
                    .is_some_and(|bounds| foot.intersects(&bounds))
            });
    let range = row.range.clone();
    let sight = if is_in_sight {
        Sight::In
    } else {
        Sight::Coming {
            at: range.start,
            frames_left: FRAMES_TO_COME,
        }
    };
    let Some(state) = state(editor) else {
        return;
    };
    state.pointed = None;
    state.last = None;
    state.chosen = Some(Chosen {
        row: row.clone(),
        text,
        sight,
        scrolled,
        is_by_arrows: false,
    });
    hang(editor, cx);
    cx.notify();

    if !is_in_sight {
        place::bring_into_view(editor, range.start, window, cx);
        return;
    }
    super::uncover(editor, range, cx);
    let distance = place::past_edge_of_row(editor, &row, window, cx).unwrap_or_default();
    if distance == px(0.) {
        // It would go on and take the row along.
        behaviour::end_glide(editor);
        return;
    }
    let mut lines = f64::from(distance / place::line_height(editor, window, cx));
    if way == Way::GlidesPast {
        lines += lines.signum();
    }
    if way != Way::AtOnce {
        behaviour::glide_only(editor, lines, window, cx);
    } else {
        behaviour::stop(editor);
        super::edge::end_movement(editor, cx);
        behaviour::scroll_by_lines(editor, lines, window, cx);
    }
}

pub(super) fn begin(
    editor: &mut Editor,
    forward: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if chosen_row(editor).is_some()
        || is_partly_off_page(editor)
        || page_layer::row_line(editor, cx) != RowLine::Free
    {
        return false;
    }
    let Some(row) = Page::of(cx.entity_id(), editor, cx)
        .and_then(|page| page.next_row_on_screen(None, forward))
    else {
        return false;
    };
    choose(editor, row, Way::Glides, window, cx);
    true
}

/// Chooses the next row on the page, or the one before. False if none is chosen or there is no other
/// on the page: then the arrow does what it always does.
pub(super) fn step(
    editor: &mut Editor,
    forward: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    if !is_reading(editor) || is_partly_off_page(editor) {
        return false;
    }
    let is_free = page_layer::row_line(editor, cx) == RowLine::Free;
    let Some(chosen) = state(editor).and_then(|state| state.chosen.as_ref()) else {
        return false;
    };
    let chosen = chosen.row.range.start;
    let next = Page::of(cx.entity_id(), editor, cx)
        .filter(|_| is_free)
        .and_then(|page| page.next_row_on_screen(Some(&chosen), forward));
    if let Some(next) = next {
        choose(editor, next, Way::GlidesPast, window, cx);
        return true;
    }
    if let Some(chosen) = state(editor).and_then(|state| state.chosen.as_mut()) {
        chosen.is_by_arrows = true;
    }
    false
}

/// Something else than the arrows moves the page. A row that they have left behind is let go.
pub(super) fn moved_otherwise(editor: &mut Editor) {
    if let Some(chosen) = state(editor).and_then(|state| state.chosen.as_mut()) {
        chosen.is_by_arrows = false;
    }
}

fn set_pointer(editor: &mut Editor, at: Option<Point<Pixels>>, cx: &mut Context<Editor>) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let old = std::mem::replace(&mut addon.reading.chosen_row.pointer, at);
    if let Some(foot) = addon.reading.edge.trimmed {
        let over = |point: Point<Pixels>| foot.contains(&point);
        if old.is_some_and(over) != at.is_some_and(over) {
            cx.notify();
        }
    }
}

fn point_at(editor: &Entity<Editor>, event: &MouseMoveEvent, window: &mut Window, cx: &mut App) {
    let at = event.position;
    let is_on_page = is_on_page(editor.read(cx), window);
    let is_free = is_on_page && event.pressed_button.is_none() && has_mouse(editor, at, cx);
    editor.update(cx, |editor, cx| {
        set_pointer(editor, is_on_page.then_some(at), cx);
        let is_chosen = chosen_row(editor).is_some();
        let now = cx.background_executor().now();
        let Some(state) = state(editor) else {
            return;
        };
        if !is_free || is_chosen {
            forget_pointed(editor, cx);
            return;
        }
        if let Some(pointed) = &mut state.pointed
            && pointed.area.is_some_and(|area| area.contains(&at))
        {
            pointed.moved_at = now;
            return;
        }
        // Finding what is there reads the whole note.
        if !std::mem::replace(&mut state.is_look_due, true) {
            cx.on_next_frame(window, look);
        }
    });
}

/// Finds the row under the pointer, and shows it.
fn look(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let is_free = chosen_row(editor).is_none() && page_layer::row_line(editor, cx) == RowLine::Free;
    let Some(state) = state(editor) else {
        return;
    };
    state.is_look_due = false;
    let pointer = state.pointer.filter(|pointer| {
        is_free && *pointer == window.mouse_position() && has_pointer_moved(*pointer, window, cx)
    });
    #[cfg(test)]
    {
        state.looks += 1;
    }
    let row = pointer
        .filter(|_| is_reading(editor))
        .and_then(|pointer| row_at(editor, pointer, cx));
    let Some(row) = row else {
        forget_pointed(editor, cx);
        return;
    };
    let area = Page::of(cx.entity_id(), editor, cx).and_then(|page| page.area_of_row(&row));
    let pointed = Pointed {
        row,
        area,
        moved_at: cx.background_executor().now(),
        _rest: rest(cx),
    };
    if let Some(state) = self::state(editor) {
        state.pointed = Some(pointed);
    }
    hang(editor, cx);
    cx.notify();
}

/// Lets the row under the pointer be once that has rested for a while.
fn rest(cx: &mut Context<Editor>) -> Task<()> {
    cx.spawn(async move |editor, cx| {
        let mut left = RESTS;
        while !left.is_zero() {
            cx.background_executor().timer(left).await;
            let now = cx.background_executor().now();
            let rested = editor.read_with(cx, |editor, _| {
                let addon = editor.addon::<LivePreviewAddon>()?;
                let pointed = addon.reading.chosen_row.pointed.as_ref()?;
                Some(now.saturating_duration_since(pointed.moved_at))
            });
            let Some(rested) = rested.ok().flatten() else {
                return;
            };
            left = RESTS.saturating_sub(rested);
        }
        editor.update(cx, forget_pointed).ok();
    })
}

fn forget_pointed(editor: &mut Editor, cx: &mut Context<Editor>) {
    if state(editor).is_some_and(|state| state.pointed.take().is_some()) {
        cx.notify();
    }
}

fn text_changed(editor: &mut Editor, cx: &mut Context<Editor>) {
    forget_pointed(editor, cx);
    if let Some(state) = state(editor) {
        state.last = None;
    }
    let Some(chosen) = state(editor).and_then(|state| state.chosen.as_ref()) else {
        return;
    };
    let (row, text) = (chosen.row.clone(), chosen.text.clone());
    let is_same =
        Page::of(cx.entity_id(), editor, cx).is_some_and(|page| page.text_of(&row) == text);
    if !is_same {
        let_go_of_row(editor, cx);
    }
}

/// A sheet was laid: it may lie on the row.
pub(crate) fn follow_sheet(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(row) = state(editor)
        .and_then(|state| state.chosen.as_ref())
        .map(|chosen| chosen.row.range.start)
    else {
        return;
    };
    let is_covered =
        Page::of(cx.entity_id(), editor, cx).is_none_or(|page| page.row_holding(&row).is_none());
    if is_covered {
        let_go_of_row(editor, cx);
    }
}

/// The note begins or ends to be read.
pub(super) fn changed(editor: &mut Editor, cx: &mut Context<Editor>) {
    if let Some(state) = state(editor) {
        *state = ChosenRow {
            // The frame is still asked for.
            is_look_due: state.is_look_due,
            ..ChosenRow::default()
        };
    }
    if has_page_layer(editor, LayerOwner::Row) {
        set_page_layer(editor, LayerOwner::Row, None, cx);
    }
}

/// Hung on a note only while there is something to draw.
struct RowLayer(WeakEntity<Editor>);

fn hang(editor: &mut Editor, cx: &mut Context<Editor>) {
    if !has_page_layer(editor, LayerOwner::Row) {
        let layer = Rc::new(RowLayer(cx.weak_entity()));
        set_page_layer(editor, LayerOwner::Row, Some(layer), cx);
    }
}

fn take_down(editor: &mut Editor, cx: &mut Context<Editor>) {
    let is_over = state(editor).is_none_or(|state| {
        state.chosen.is_none() && state.pointed.is_none() && state.lines.is_empty()
    });
    if is_over && has_page_layer(editor, LayerOwner::Row) {
        set_page_layer(editor, LayerOwner::Row, None, cx);
    }
}

impl PageLayer for RowLayer {
    fn draw(
        &self,
        _: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        let lines = editor.update(cx, |editor, cx| lines(editor, window, cx));
        if lines.is_empty() {
            return LayerElements::default();
        }
        let color = cx.theme().colors().text_accent;
        let painting = canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                for (line, strength) in lines {
                    let line = fill(line, color.opacity(strength));
                    window.paint_quad(line.corner_radii(WIDTH / 2.));
                }
            },
        );
        LayerElements {
            over_page: Some(painting.size_full().into_any_element()),
            foot: None,
        }
    }

    fn dismiss(&self, _: &mut Window, cx: &mut App) -> bool {
        self.0
            .update(cx, |editor, cx| {
                let last = chosen_row(editor).cloned();
                let was_shown = last.is_some();
                if let Some(state) = state(editor) {
                    state.last = last;
                }
                let_go_of_row(editor, cx);
                was_shown
            })
            .unwrap_or(false)
    }
}

/// The lines of this frame, and how much of the colour they have.
fn lines(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Vec<(Bounds<Pixels>, f32)> {
    see(editor, window, cx);
    let now = cx.background_executor().now();
    let is_at_once = cx.reduce_motion();
    let is_hidden = page_layer::row_line(editor, cx) == RowLine::Hidden;
    let chosen = chosen_row(editor).map(|row| RowMeant {
        row: row.clone(),
        by: MeantBy::Choice,
    });
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(state) = state(editor) else {
        return Vec::new();
    };
    let wanted = chosen.or_else(|| {
        let pointed = state.pointed.as_ref()?;
        Some(RowMeant {
            row: pointed.row.clone(),
            by: MeantBy::Pointer,
        })
    });
    // Two lines beside one row would be one too many.
    let is_shown_otherwise = wanted
        .as_ref()
        .is_some_and(|meant| page_layer::has_line_beside(editor, &meant.row.range, &snapshot, cx));
    let Some(state) = self::state(editor) else {
        return Vec::new();
    };
    if is_hidden || is_shown_otherwise {
        state.lines.clear();
    } else {
        state.aim(wanted.as_ref(), is_at_once, now, &snapshot);
    }
    if state.lines.iter().any(|line| line.is_moving(now)) {
        window.request_animation_frame();
    }
    let rows = state
        .lines
        .iter()
        .map(|line| (line.row.clone(), line.strength(now)))
        .collect::<Vec<_>>();
    if rows.is_empty() {
        let editor = cx.weak_entity();
        cx.defer(move |cx| {
            editor.update(cx, take_down).ok();
        });
    }
    let lines = Page::of(cx.entity_id(), editor, cx).map_or_else(Vec::new, |page| {
        rows.into_iter()
            .filter_map(|(row, strength)| {
                let line = line_beside(&page.row_line_place(&row)?, window);
                Some((line, strength))
            })
            .collect()
    });
    #[cfg(test)]
    if let Some(state) = self::state(editor) {
        state.painted = lines.clone();
    }
    lines
}

/// Looks whether the chosen row is in sight in this frame. One that has gone is let go, but for one
/// that the arrows have left behind on their way to the next, and while a layer that hides the line
/// has the page: it brings that back.
fn see(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let is_off_page = is_partly_off_page(editor);
    let scrolled = editor.scroll_position(cx).y;
    let Some((row, sight)) = state(editor)
        .and_then(|state| state.chosen.as_ref())
        .map(|chosen| (chosen.row.clone(), chosen.sight))
    else {
        return;
    };
    // While its line is hidden, and while an open question turns the page to another place and
    // back.
    let is_held = page_layer::row_line(editor, cx) != RowLine::Free;
    let Some(page) = Page::of(cx.entity_id(), editor, cx) else {
        return;
    };
    let is_seen = page.row_line_place(&row).is_some();
    // Of what is not drawn only the paragraphs are told apart.
    let found = match sight {
        Sight::Coming { at, .. } if is_seen => {
            page.row_holding(&at).map(|row| (page.text_of(&row), row))
        }
        _ => None,
    };
    let Some(state) = state(editor) else {
        return;
    };
    let Some(chosen) = state.chosen.as_mut() else {
        return;
    };
    let mut is_let_go = is_off_page;
    if is_off_page {
        // It is let go.
    } else if is_seen {
        chosen.sight = Sight::In;
        chosen.scrolled = scrolled;
        if let Some((text, row)) = found {
            chosen.row = row;
            chosen.text = text;
        }
    } else if let Sight::Coming { at, frames_left } = sight
        && let Some(frames_left) = frames_left.checked_sub(1)
    {
        chosen.sight = Sight::Coming { at, frames_left };
        window.request_animation_frame();
    } else if is_held || chosen.is_by_arrows || chosen.scrolled == scrolled {
        // Or it is only being typeset anew.
        chosen.sight = Sight::Out;
    } else {
        is_let_go = true;
    }
    if is_let_go {
        state.chosen = None;
        // Whoever goes by the row hears of it once this is drawn.
        cx.defer_in(window, |_, _, cx| cx.notify());
    }
}

fn line_beside(place: &RowLinePlace, window: &Window) -> Bounds<Pixels> {
    let row = place.row;
    let least = (row.left() - LEAST_GAP - WIDTH).max(place.page_left);
    let mut left = (row.left() - GAP - WIDTH).max(place.page_left).min(least);
    if let Some(reason) = place.reason_right
        && row.left() - reason < GAP * 2. + WIDTH
    {
        left = reason + (row.left() - reason - WIDTH) / 2.;
    }
    Bounds::new(
        point(window.pixel_snap(left), row.top()),
        size(WIDTH, row.size.height),
    )
}
