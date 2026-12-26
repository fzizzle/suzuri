//! Shows where work stopped, in the page already laid out by the editor.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use chrono::{DateTime, Local, TimeDelta, Timelike as _};
use editor::{Editor, EditorEvent, TextOverlayContext};
use gpui::{
    App, BoxShadow, ContentMask, Context, Corners, DispatchPhase, Entity, Focusable as _,
    IntoElement as _, MouseDownEvent, Pixels, ScrollEvent, SharedString, Styled as _, Subscription,
    Task, Window, canvas, fill, point, px,
};
use markdown_live_preview::{
    LayerElements, LayerOwner, PageLayer, Thing, book_step, evening_line_at, evening_line_bounds,
    set_page_layer, text_font, tinted_boxes,
};
use multi_buffer::{Anchor, ToPoint as _};
use theme::ActiveTheme as _;

use super::paper::{Words, ease, night_ground, paint_band, paint_night, placement};
use super::room;

const ARRIVE: Duration = Duration::from_millis(550);
const HOLD: Duration = Duration::from_secs(2);
const FADE: Duration = Duration::from_millis(700);
const DISMISS: Duration = Duration::from_millis(120);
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
    let Some(work) = note.take_opened_work() else {
        return;
    };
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
    let morning = Rc::new(Morning {
        at: text.anchor_before(at),
        light: found.is_some(),
        words: work.words.unwrap_or_default().into(),
        when: work
            .worked_at
            .map(|time| date_label(time, SystemTime::now()).into()),
        life: Rc::new(Life {
            state: Cell::new(State::Waiting),
            hold: RefCell::default(),
        }),
        tried_first_frame: Cell::new(false),
        line: RefCell::default(),
        listeners: RefCell::default(),
    });
    let focus = note.focus_handle(cx);
    let weak = Rc::downgrade(&morning.life);
    let window_id = window.window_handle();
    let held = cx.weak_entity();
    let key = cx.intercept_keystrokes(move |_, window, cx| {
        if window.window_handle() == window_id
            && focus.contains_focused(window, cx)
            && let Some(state) = weak.upgrade()
        {
            dismiss(&state, window, cx);
            // At once: what the key opens may want the room in the page.
            held.update(cx, room::give_back).ok();
        }
    });
    morning.listeners.borrow_mut().push(key);
    if let Some(workspace) = note.workspace() {
        let weak = Rc::downgrade(&morning.life);
        let id = cx.entity_id();
        morning.listeners.borrow_mut().push(cx.subscribe(
            &workspace,
            move |_, workspace, event, cx| {
                if matches!(event, workspace::Event::ActiveItemChanged)
                    && workspace
                        .read(cx)
                        .active_item_as::<Editor>(cx)
                        .is_none_or(|active| active.entity_id() != id)
                    && let Some(state) = weak.upgrade()
                    && state.state.get() != State::Waiting
                {
                    state.finish();
                }
            },
        ));
    }
    set_page_layer(note, LayerOwner::Evening, Some(morning), cx);
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Waiting,
    Showing(Instant),
    Leaving { at: Instant, light: f32, paper: f32 },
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
            Self::Leaving { at, light, paper } => {
                let elapsed = now.saturating_duration_since(at);
                let remaining = 1. - progress(elapsed, DISMISS);
                Frame {
                    light: light * remaining,
                    paper: paper * remaining,
                    words: remaining,
                    next_frame: elapsed < DISMISS,
                    ..Frame::default()
                }
            }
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
}

impl Life {
    fn finish(&self) {
        self.state.set(State::Done);
        self.hold.take();
    }
}

fn dismiss(life: &Life, window: &mut Window, cx: &App) {
    let now = cx.background_executor().now();
    match life.state.get() {
        State::Waiting => life.finish(),
        State::Showing(_) => {
            let frame = life.state.get().frame(now);
            life.hold.take();
            life.state.set(State::Leaving {
                at: now,
                light: frame.light,
                paper: frame.paper,
            });
            window.refresh();
        }
        State::Leaving { .. } | State::Done => {}
    }
}

struct Morning {
    at: Anchor,
    light: bool,
    words: SharedString,
    when: Option<SharedString>,
    life: Rc<Life>,
    tried_first_frame: Cell<bool>,
    line: RefCell<Option<Thing>>,
    listeners: RefCell<Vec<Subscription>>,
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
        if self.life.state.get() == State::Done {
            room::give_back_soon(note, window, cx);
            self.listeners.borrow_mut().clear();
            return LayerElements::default();
        }
        if self.life.state.get() == State::Waiting {
            // Inactive tabs do not lay out the note. Cache the line once it is drawn.
            let line = evening_line_at(note, self.at, cx);
            if line
                .as_ref()
                .and_then(|line| evening_line_bounds(note, line, cx))
                .is_none()
            {
                // A widget can still be on its way at the first layout.
                if self.tried_first_frame.replace(true) {
                    self.life.finish();
                    self.listeners.borrow_mut().clear();
                } else {
                    window.request_animation_frame();
                }
                return LayerElements::default();
            }
            self.line.replace(line);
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
        let has_words = frame.words > 0. && !self.words.is_empty();
        if !frame.next_frame && frame.until_fade.is_none() && !has_words {
            room::give_back_soon(note, window, cx);
            self.life.finish();
            self.listeners.borrow_mut().clear();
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
        let shown = has_words.then(|| {
            place.set_words(false, |place| {
                let words = Words::shape(
                    self.words.clone(),
                    place,
                    font.clone(),
                    size,
                    ink.opacity(frame.words * 0.88),
                    window,
                );
                let date = self.when.as_ref().map(|date| {
                    Words::shape(
                        date.clone(),
                        place,
                        font.clone(),
                        size * 0.72,
                        ink.opacity(frame.words * 0.58),
                        window,
                    )
                });
                let height = words.height() + date.as_ref().map_or(px(0.), Words::height);
                ((words, date), height)
            })
        });
        let (words, date) = shown.flatten().unwrap_or_default();
        if !matches!(state, State::Showing(_)) {
            room::give_back_soon(note, window, cx);
        } else if has_words
            && place.wants_room()
            && let Some(line) = self.line.borrow().as_ref()
        {
            let life = Rc::downgrade(&self.life);
            let is_wanted = move || {
                life.upgrade()
                    .is_some_and(|life| matches!(life.state.get(), State::Showing(_)))
            };
            let height = place.field.size.height;
            room::make(note, line, place.step, height, is_wanted, window, cx);
        }
        let state = self.life.clone();

        LayerElements {
            over_page: Some(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| {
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
                                if let Some(date) = &date {
                                    date.paint(
                                        place.field.origin + point(px(0.), words.height()),
                                        window,
                                        cx,
                                    );
                                }
                            }
                        });
                        let click = state.clone();
                        window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                dismiss(&click, window, cx);
                            }
                        });
                        window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                dismiss(&state, window, cx);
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

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        // The keystroke interceptor also sees Escape, before the original action.
        false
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
