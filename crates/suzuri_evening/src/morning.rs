//! Shows where work stopped, in the page already laid out by the editor. The light there goes with
//! the first key. The words stay on the page like something written in it, until the reader puts
//! them away or writes in the note.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use chrono::{DateTime, Local, TimeDelta, Timelike as _};
use editor::{Addon, Editor, EditorEvent, TextOverlayContext, display_map::ToDisplayPoint as _};
use gpui::{
    AnyElement, App, Bounds, BoxShadow, ContentMask, Context, Corners, DispatchPhase, Entity,
    Focusable as _, IntoElement as _, MouseDownEvent, ParentElement as _, Pixels, Point,
    ScrollEvent, SharedString, Styled as _, Subscription, Task, WeakEntity, Window, canvas, fill,
    px,
};
use markdown_live_preview::{
    LayerElements, LayerOwner, PageLayer, Thing, book_step, evening_line_at, evening_line_bounds,
    hint_words, is_partly_off_page, set_page_layer, text_font, tinted_boxes,
};
use multi_buffer::{Anchor, ToPoint as _};
use theme::ActiveTheme as _;

use super::paper::{Hint, Words, ease, night_ground, paint_band, paint_night, placement};
use super::room::{self, Moves};

const ARRIVE: Duration = Duration::from_millis(550);
const HOLD: Duration = Duration::from_secs(2);
const FADE: Duration = Duration::from_millis(700);
const DISMISS: Duration = Duration::from_millis(120);
/// How often the page is moved to a line that is not on it, while its widgets are measured.
const MOST_TRIES: usize = 8;
/// The hour until which it is still the night of the day before.
const NIGHT_ENDS: u32 = 4;

pub(super) fn init(cx: &mut App) {
    cx.observe_new(|note: &mut Editor, window, cx: &mut Context<Editor>| {
        if !note.mode().is_full() {
            return;
        }
        let Some(window) = window else { return };
        let note = cx.entity();
        cx.subscribe_in(&note, window, |note, _, event, window, cx| {
            if matches!(event, EditorEvent::NotePlaceOpened) {
                open(note, window, cx);
            }
        })
        .detach();
        cx.defer_in(window, open);
    })
    .detach();
}

fn open(note: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(mut work) = note.take_opened_work() else {
        return;
    };
    if let Some(draft) = &work.draft {
        if super::still_writing(draft, cx) {
            return;
        }
        work.say_draft();
        note.set_note_work(work.clone(), window, cx);
    }
    let Some(spot) = &work.worked_on else { return };
    let text = note.buffer().read(cx).snapshot(cx);
    let found = spot.find_for_certain(&text);
    let at = if let Some(at) = found {
        at
    } else {
        let cursor = note.selections.newest_anchor().head().to_point(&text);
        if work.words.is_none() || !spot.same_line_at(cursor, &text) {
            return;
        }
        cursor
    };
    let morning = Morning {
        light: found.is_some(),
        words: work.words.unwrap_or_default().into(),
        when: work.worked_at.map(day_of_work),
        moves: Cell::new(Moves::AsOpened),
        ..Morning::new(text.anchor_before(at), cx)
    };
    lay(note, morning, window, cx);
}

/// Shows the words that were left last, also when they were put away since.
pub(super) fn call_back(note: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(left) = note.last_left_words(cx) else {
        return;
    };
    let text = note.buffer().read(cx).snapshot(cx);
    let found = left.at.find_for_certain(&text);
    // Where that line is gone, they come to where it would be.
    let at = found.or_else(|| left.at.find(&text)).unwrap_or_default();
    let at = text.anchor_before(at);
    let morning = Morning {
        light: found.is_some(),
        words: left.words.into(),
        when: left.left_at.map(day_of_work),
        moves: Cell::new(Moves::Freely),
        ..Morning::new(at, cx)
    };
    room::give_back(note, cx);
    lay(note, morning, window, cx);
    go_to_line(note, at, Moves::Freely, window, cx);
}

/// Leaves the words of this evening on the page.
pub(super) fn rest(note: &mut Editor, line: &Thing, window: &mut Window, cx: &mut Context<Editor>) {
    let words = note.note_work(cx).words.unwrap_or_default();
    let morning = Morning {
        words: words.into(),
        line: RefCell::new(Some(line.clone())),
        moves: Cell::new(Moves::Freely),
        ..Morning::new(line.range.start, cx)
    };
    morning.life.state.set(State::Resting);
    lay(note, morning, window, cx);
}

/// What rests on the page of a note, for as long as it does.
struct OnPage(Resting);
pub(super) type Resting = Rc<Morning>;

impl Addon for OnPage {
    fn to_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub(super) fn resting(note: &Editor) -> Option<Resting> {
    let resting = &note.addon::<OnPage>()?.0;
    (resting.has_words() && resting.life.state.get() != State::Done).then(|| resting.clone())
}

pub(super) fn put_back(note: &mut Editor, resting: Option<Resting>, cx: &mut Context<Editor>) {
    let layer = resting
        .filter(|resting| resting.life.state.get() != State::Done)
        .map(|resting| resting as Rc<dyn PageLayer>);
    if layer.is_none() {
        note.unregister_addon::<OnPage>();
    }
    set_page_layer(note, LayerOwner::Evening, layer, cx);
}

fn lay(note: &mut Editor, morning: Morning, window: &mut Window, cx: &mut Context<Editor>) {
    let morning = Rc::new(morning);
    let focus = note.focus_handle(cx);
    let weak = Rc::downgrade(&morning);
    let window_id = window.window_handle();
    let held = cx.weak_entity();
    let key = cx.intercept_keystrokes(move |_, window, cx| {
        if window.window_handle() == window_id
            && focus.contains_focused(window, cx)
            && let Some(morning) = weak.upgrade()
        {
            morning.end_light(window, cx);
            if !morning.has_words() {
                // At once: what the key opens may want the room in the page.
                held.update(cx, room::give_back).ok();
            }
        }
    });
    morning.listeners.borrow_mut().push(key);

    let weak = Rc::downgrade(&morning);
    let is_kept = note.note_work(cx).words.is_some();
    let edited = cx.subscribe_in(&cx.entity(), window, move |note, _, event, window, cx| {
        let is_read = match event {
            EditorEvent::Edited { .. } => true,
            // In another view of the note.
            EditorEvent::BufferEdited => is_kept && note.note_work(cx).words.is_none(),
            _ => return,
        };
        if is_read && let Some(morning) = weak.upgrade() {
            morning.end_words(window, cx);
            cx.notify();
        }
    });
    morning.listeners.borrow_mut().push(edited);

    if let Some(workspace) = note.workspace() {
        let weak = Rc::downgrade(&morning);
        let id = cx.entity_id();
        morning.listeners.borrow_mut().push(cx.subscribe(
            &workspace,
            move |_, workspace, event, cx| {
                if matches!(event, workspace::Event::ActiveItemChanged)
                    && workspace
                        .read(cx)
                        .active_item_as::<Editor>(cx)
                        .is_none_or(|active| active.entity_id() != id)
                    && let Some(morning) = weak.upgrade()
                    && morning.life.state.get() != State::Waiting
                {
                    morning.go_dark();
                }
            },
        ));
    }
    note.register_addon(OnPage(morning.clone()));
    set_page_layer(note, LayerOwner::Evening, Some(morning), cx);
}

/// Moves the page to where a line stands at reading height.
fn go_to_line(
    note: &mut Editor,
    at: Anchor,
    moves: Moves,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let Some(bounds) = note.last_bounds().copied() else {
        return;
    };
    let line_height = note.style(cx).text.line_height_in_pixels(window.rem_size());
    let map = note.display_snapshot(cx);
    let row = f64::from(at.to_display_point(&map).row().0);
    let above = f64::from(bounds.size.height / line_height) * 0.38;
    let top = map.visual_y_for_row(note.scroll_position(cx).y);
    moves.go_down(map.visual_y_for_row(row) - above - top, note, window, cx);
}

fn day_of_work(when: SystemTime) -> SharedString {
    date_label(when, SystemTime::now()).into()
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Waiting,
    Showing(Instant),
    /// The light goes, and the words with it when they were put away.
    Leaving {
        at: Instant,
        light: f32,
        paper: f32,
        takes_words: bool,
    },
    /// Nothing but the words is there.
    Resting,
    Done,
}

#[derive(Default)]
struct Frame {
    light: f32,
    paper: f32,
    words: f32,
    next_frame: bool,
    until_fade: Option<Duration>,
}

impl State {
    fn frame(self, now: Instant) -> Frame {
        match self {
            Self::Waiting => Self::Showing(now).frame(now),
            Self::Showing(start) => {
                let elapsed = now.saturating_duration_since(start);
                Frame {
                    light: 1. - progress(elapsed.saturating_sub(ARRIVE + HOLD), FADE),
                    paper: 1. - progress(elapsed, ARRIVE),
                    words: 1.,
                    next_frame: elapsed < ARRIVE
                        || (ARRIVE + HOLD..ARRIVE + HOLD + FADE).contains(&elapsed),
                    until_fade: (ARRIVE..ARRIVE + HOLD)
                        .contains(&elapsed)
                        .then(|| (ARRIVE + HOLD).saturating_sub(elapsed)),
                }
            }
            Self::Leaving {
                at,
                light,
                paper,
                takes_words,
            } => {
                let elapsed = now.saturating_duration_since(at);
                let remaining = 1. - progress(elapsed, DISMISS);
                Frame {
                    light: light * remaining,
                    paper: paper * remaining,
                    words: if takes_words { remaining } else { 1. },
                    next_frame: elapsed < DISMISS,
                    ..Frame::default()
                }
            }
            Self::Resting => Frame {
                words: 1.,
                ..Frame::default()
            },
            Self::Done => Frame::default(),
        }
    }
}

fn progress(elapsed: Duration, duration: Duration) -> f32 {
    ease((elapsed.as_secs_f32() / duration.as_secs_f32()).min(1.))
}

struct Life {
    state: Cell<State>,
    hold: RefCell<Option<Task<()>>>,
    /// Where the words that put them away were drawn last, in the window.
    way_out: Cell<Option<Bounds<Pixels>>>,
}

impl Life {
    fn finish(&self) {
        self.state.set(State::Done);
        self.hold.take();
        self.way_out.take();
    }

    fn are_words_wanted(&self) -> bool {
        !matches!(
            self.state.get(),
            State::Done
                | State::Leaving {
                    takes_words: true,
                    ..
                }
        )
    }
}

pub(super) struct Morning {
    note: WeakEntity<Editor>,
    at: Anchor,
    light: bool,
    words: SharedString,
    when: Option<SharedString>,
    life: Rc<Life>,
    tries: Cell<usize>,
    /// Until the reader does something.
    moves: Cell<Moves>,
    line: RefCell<Option<Thing>>,
    listeners: RefCell<Vec<Subscription>>,
}

impl Morning {
    fn new(at: Anchor, cx: &Context<Editor>) -> Self {
        Self {
            note: cx.weak_entity(),
            at,
            light: false,
            words: SharedString::default(),
            when: None,
            life: Rc::new(Life {
                state: Cell::new(State::Waiting),
                hold: RefCell::default(),
                way_out: Cell::new(None),
            }),
            tries: Cell::new(0),
            moves: Cell::new(Moves::Never),
            line: RefCell::default(),
            listeners: RefCell::default(),
        }
    }

    fn has_words(&self) -> bool {
        !self.words.is_empty()
    }

    /// The same without its light, or nothing where it has no words.
    fn go_dark(&self) {
        self.moves.set(Moves::Never);
        if !self.has_words() {
            self.life.finish();
        } else if self.life.are_words_wanted() {
            self.life.hold.take();
            self.life.state.set(State::Resting);
        }
    }

    fn leave(&self, takes_words: bool, window: &mut Window, cx: &App) {
        let now = cx.background_executor().now();
        let frame = self.life.state.get().frame(now);
        self.life.hold.take();
        self.life.state.set(State::Leaving {
            at: now,
            light: if self.light { frame.light } else { 0. },
            paper: if self.light { frame.paper } else { 0. },
            takes_words,
        });
        window.refresh();
    }

    fn end_light(&self, window: &mut Window, cx: &App) {
        self.moves.set(Moves::Never);
        match self.life.state.get() {
            State::Waiting => self.go_dark(),
            State::Showing(_) => self.leave(!self.has_words(), window, cx),
            State::Leaving { .. } | State::Resting | State::Done => {}
        }
    }

    fn end_words(&self, window: &mut Window, cx: &App) {
        self.moves.set(Moves::Never);
        self.life.way_out.take();
        if self.life.state.get() == State::Waiting {
            self.life.finish();
        } else if self.life.are_words_wanted() {
            self.leave(true, window, cx);
        }
    }

    /// Whether the page is still to be moved to where the line and the words are.
    fn moves_now(&self, note: &Editor, cx: &App) -> bool {
        if self.moves.get() == Moves::AsOpened && !note.is_as_opened(cx) {
            self.moves.set(Moves::Never);
        }
        self.moves.get() != Moves::Never
    }

    fn draw_hint(&self, note: &Entity<Editor>, opacity: f32, cx: &App) -> AnyElement {
        let row = Hint::row(note, cx);
        let note = note.downgrade();
        row.opacity(opacity)
            .text_color(cx.theme().colors().text_muted)
            .children(self.when.clone())
            .child(hint_words(
                "evening-words-away",
                way_out(cx),
                cx,
                move |window, cx| put_away(&note, window, cx),
            ))
            .into_any_element()
    }

    /// Whether that is a click on the words that say how to put these away.
    fn takes(&self, position: Point<Pixels>) -> bool {
        let way_out = self.life.way_out.get();
        way_out.is_some_and(|way_out| way_out.contains(&position))
    }

    /// Moves the page on the next frame, as it is being drawn now.
    fn move_soon(
        &self,
        window: &Window,
        act: impl FnOnce(&mut Editor, Moves, &mut Window, &mut Context<Editor>) + 'static,
    ) {
        let (note, life, moves) = (self.note.clone(), self.life.clone(), self.moves.get());
        window.on_next_frame(move |window, cx| {
            note.update(cx, |note, cx| {
                let is_moved = moves == Moves::AsOpened && !note.is_as_opened(cx);
                if !is_moved && matches!(life.state.get(), State::Waiting | State::Showing(_)) {
                    act(note, moves, window, cx);
                    cx.notify();
                }
            })
            .ok();
        });
    }
}

fn way_out(cx: &App) -> String {
    let key = ui::text_for_keystroke(&Default::default(), "escape", cx);
    format!("{key} puts this away.")
}

/// Takes the words off the page and out of what waits for the next opening.
fn put_away(note: &WeakEntity<Editor>, window: &mut Window, cx: &mut App) {
    note.update(cx, |note, cx| {
        note.put_evening_words_away(window, cx);
        if let Some(resting) = resting(note) {
            resting.end_words(window, cx);
        }
        cx.notify();
    })
    .ok();
}

impl PageLayer for Morning {
    fn draw(
        &self,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        let now = cx.background_executor().now();
        self.life.way_out.take();
        if self.life.state.get() == State::Done {
            room::give_back_soon(note, window, cx);
            self.listeners.borrow_mut().clear();
            return LayerElements::default();
        }
        let is_waiting = self.life.state.get() == State::Waiting;
        // Nothing of the evening is over an exam, or over the stand.
        if self.has_words() && is_partly_off_page(note.read(cx)) {
            room::give_back_soon(note, window, cx);
            return LayerElements::default();
        }
        if self.line.borrow().is_none() {
            self.line.replace(evening_line_at(note, self.at, cx));
        }
        let bounds = self
            .line
            .borrow()
            .as_ref()
            .and_then(|line| evening_line_bounds(note, line, cx));
        if bounds.is_none() {
            let has_line = self.line.borrow().is_some();
            // A formula is a line of its own only once it is drawn.
            if is_waiting {
                self.line.take();
            }
            let tries = self.tries.get();
            if has_line
                && self.has_words()
                && tries < MOST_TRIES
                && (is_waiting || matches!(self.life.state.get(), State::Showing(_)))
                && self.moves_now(note.read(cx), cx)
            {
                self.tries.set(tries + 1);
                let at = self.at;
                self.move_soon(window, move |note, moves, window, cx| {
                    go_to_line(note, at, moves, window, cx);
                });
            } else if is_waiting && tries == 0 {
                // Inactive tabs do not lay out the note, and a widget can still be on its way at
                // the first layout.
                self.tries.set(1);
                window.request_animation_frame();
            } else if is_waiting {
                self.go_dark();
            }
            return LayerElements::default();
        }
        if is_waiting {
            self.life.state.set(State::Showing(now));
        }
        let state = self.life.state.get();
        let mut frame = state.frame(now);
        if !self.light {
            frame.light = 0.;
            frame.paper = 0.;
            if matches!(state, State::Showing(_)) {
                frame.next_frame = false;
                frame.until_fade = None;
            }
        }
        let is_taken = self
            .line
            .borrow()
            .as_ref()
            .is_some_and(|line| room::is_taken(note, line, cx));
        let has_words = frame.words > 0. && self.has_words() && !is_taken;
        if !frame.next_frame && frame.until_fade.is_none() && !has_words {
            if !(self.has_words() && self.life.are_words_wanted()) {
                room::give_back_soon(note, window, cx);
                self.life.finish();
                self.listeners.borrow_mut().clear();
            }
            return LayerElements::default();
        }
        if frame.next_frame {
            window.request_animation_frame();
        } else if let Some(wait) = frame.until_fade
            && self.life.hold.borrow().is_none()
        {
            let window = window.window_handle();
            let timer = cx.background_executor().timer(wait);
            let task = cx.spawn(async move |cx| {
                timer.await;
                window.update(cx, |_, window, _| window.refresh()).ok();
            });
            self.life.hold.replace(Some(task));
        }
        let Some((line, step)) = self.line.borrow().as_ref().and_then(|line| {
            let bounds = evening_line_bounds(note, line, cx)?;
            Some((bounds, book_step(note, line, cx)))
        }) else {
            return LayerElements::default();
        };
        let colors = cx.theme().colors();
        let ink = colors.editor_foreground;
        let ground = colors.editor_background;
        let accent = colors.text_accent;
        let night = night_ground(ground, ink);
        let reduce_motion = cx.reduce_motion();
        let (font, size) = text_font(note, cx);
        let boxes = tinted_boxes(note, cx);
        let mut place = placement(page, line, step, note, &boxes, &font, size, window, cx);
        let words = has_words.then(|| {
            let said = [
                self.when
                    .as_ref()
                    .map(SharedString::to_string)
                    .unwrap_or_default(),
                way_out(cx),
            ];
            place.hint = Some(Hint::of(said, note, window, cx));
            place.set_words(|place| {
                let words = Words::shape(
                    self.words.clone(),
                    place,
                    font.clone(),
                    size,
                    ink.opacity(frame.words * 0.88),
                    window,
                );
                let height = words.height();
                (words, height)
            })
        });
        let words = words.unwrap_or_default();
        if !self.life.are_words_wanted() {
            room::give_back_soon(note, window, cx);
        } else if has_words
            && place.wants_room()
            && let Some(line) = self.line.borrow().as_ref()
        {
            // The widgets above are still being measured, which moves the words.
            let below = room::below_page(line, place);
            if room::is_made(note, cx)
                && below > px(1.)
                && matches!(state, State::Showing(at) if now - at < ARRIVE + HOLD)
                && self.moves_now(note.read(cx), cx)
            {
                let lines = f64::from(below / page.line_height);
                self.move_soon(window, move |note, moves, window, cx| {
                    moves.go_down(lines, note, window, cx);
                });
            }
            let moves = self.moves.get();
            let life = Rc::downgrade(&self.life);
            let is_wanted = move || life.upgrade().is_some_and(|life| life.are_words_wanted());
            room::make(note, line, place, moves, is_wanted, window, cx);
        }
        let is_way_out = has_words && self.life.are_words_wanted();
        let end_of_hint = place.end_of_hint().filter(|_| is_way_out);
        self.life.way_out.set(end_of_hint);
        let hint = has_words.then(|| self.draw_hint(note, frame.words, cx));
        let morning = note
            .read(cx)
            .addon::<OnPage>()
            .map(|on_page| on_page.0.clone());

        LayerElements {
            over_page: Some(
                canvas(
                    move |_, window, cx| {
                        let mut hint = hint?;
                        place.prepaint_hint(&mut hint, window, cx);
                        Some(hint)
                    },
                    move |_, hint, window, cx| {
                        let pen = place.pen();
                        let bounds = place.page.union(&pen);
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            if has_words {
                                paint_band(place, frame.words, window);
                            }
                            if frame.paper > 0. {
                                let amount =
                                    frame.paper * if ground.l > ink.l { 0.085 } else { 0.18 };
                                if reduce_motion {
                                    window.paint_quad(fill(place.page, night.opacity(amount)));
                                } else {
                                    let spread =
                                        px(10.) + place.page.size.height * (1. - frame.paper);
                                    paint_night(
                                        place.page,
                                        place.hole(spread),
                                        px(76.),
                                        night,
                                        amount,
                                        window,
                                    );
                                }
                            }
                            if frame.light > 0. {
                                paint_light(place.line, accent, frame.light, window);
                                window.paint_quad(fill(pen, accent.opacity(frame.light * 0.85)));
                            }
                            if has_words {
                                words.paint(place.field.origin, window, cx);
                                if let Some(mut hint) = hint {
                                    hint.paint(window, cx);
                                }
                            }
                        });
                        let Some(morning) = morning else { return };
                        let click = morning.clone();
                        window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                click.end_light(window, cx);
                            }
                        });
                        window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                morning.end_light(window, cx);
                            }
                        });
                    },
                )
                .size_full()
                .into_any_element(),
            ),
            foot: None,
        }
    }

    fn rests_on_page(&self) -> bool {
        true
    }

    fn takes_click(&self, position: Point<Pixels>, _: &App) -> bool {
        self.takes(position)
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        // Only what the reader sees.
        let is_seen = self.life.way_out.get().is_some();
        if is_seen {
            put_away(&self.note, window, cx);
        }
        is_seen
    }
}

fn paint_light(
    line: gpui::Bounds<Pixels>,
    accent: gpui::Hsla,
    intensity: f32,
    window: &mut Window,
) {
    // The light follows the ink bounds even when the ink is drawn by a widget.
    let glow = BoxShadow::new(px(0.), px(0.), accent.opacity(intensity * 0.19))
        .blur_radius(px(13.))
        .spread_radius(px(3.));
    window.paint_drop_shadows(line, Corners::all(px(5.)), &[glow]);
}

fn date_label(when: SystemTime, now: SystemTime) -> String {
    let when = DateTime::<Local>::from(when);
    let now = DateTime::<Local>::from(now);
    let late = when.hour() >= 20 || when.hour() < NIGHT_ENDS;
    // What is done after midnight belongs to the day before.
    let day_of = |time: DateTime<Local>| {
        let is_night = time.hour() < NIGHT_ENDS;
        time.date_naive() - TimeDelta::days(is_night.into())
    };
    let day = day_of(when);
    match (day_of(now) - day).num_days() {
        0 => "today".into(),
        1 if late => "last night".into(),
        1 => "yesterday".into(),
        2..=6 if late => day.format("%A, late").to_string(),
        2..=6 => day.format("%A").to_string(),
        _ => day.format("%-d %B").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    #[test]
    fn work_after_midnight_belongs_to_the_night_before() {
        // The 25th of January 2030 is a Friday.
        let at = |day: u32, hour: u32| {
            let time = Local.with_ymd_and_hms(2030, 1, day, hour, 0, 0).earliest();
            SystemTime::from(time.expect("a time of that day"))
        };
        let said = [
            date_label(at(25, 1), at(25, 9)),
            date_label(at(24, 23), at(26, 9)),
            date_label(at(25, 1), at(26, 9)),
            date_label(at(25, 1), at(28, 9)),
        ];
        assert_eq!(
            said,
            [
                "last night",
                "Thursday, late",
                "Thursday, late",
                "Thursday, late"
            ]
        );
    }
}
