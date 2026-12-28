//! The right edge of a page as the edge of a book: a fine leaf every few pixels, the names of the
//! chapters, and two strokes for what is in the window among them. It is there while the page
//! moves and while the mouse is on it, and then it goes. Under the mouse it is thumbed through.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use editor::{Editor, TextOverlayContext};
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, DispatchPhase, Entity, Hitbox, HitboxBehavior,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta,
    ScrollEvent, Subscription, Task, TouchPhase, Window, canvas, div, fill, linear_color_stop,
    linear_gradient, point, prelude::*, px, size,
};
use multi_buffer::Anchor;
use theme::ActiveTheme as _;

use super::{
    behaviour::scrolled,
    is_note, is_reading,
    journey::{self, Covered, Pace, Purpose, Spot, Travel, bound_for},
    light::{self, Light},
    names::{Name, Names},
    place::line_height,
    screens::{BeginsWith, NEAR, Screens, screens, y_of},
    settling::{CHAPTER_REACH, Catch, Movement, SCREEN_REACH, caught, comes_in_whole},
};
use crate::{
    LivePreviewAddon, is_a_click,
    page_layer::{self, text_column},
};

/// How long the edge takes to come and to go.
const COMES: Duration = Duration::from_millis(260);
const GOES: Duration = Duration::from_millis(320);
/// The mouse can take hold of an edge that is there by this share.
const THERE: f32 = 0.4;
/// It comes from this far beside the page.
const SLIDES: Pixels = px(14.);
/// It stays this long after the page has come to rest, and longer when that is at a name.
pub(super) const STAYS: Duration = Duration::from_millis(450);
const STAYS_AT_NAME: Duration = Duration::from_millis(850);
/// Under a mouse that lies still.
const STAYS_UNDER_MOUSE: Duration = Duration::from_millis(2400);
const LEFT_BY_MOUSE: Duration = Duration::from_millis(300);
/// The mouse only passes over it when it is gone again after this.
const PASSES: Duration = Duration::from_millis(80);

/// A page is let go when it was not moved for this long, unless the system tells it.
const PAUSE: Duration = Duration::from_millis(240);
/// The system has told that the fingers left. A page that was pushed may still run on.
const AFTER_FINGERS: Duration = Duration::from_millis(50);
/// The fingers lie still, and do not leave.
const FINGERS_LIE: Duration = Duration::from_millis(1200);
/// The last push does not run on into the movement of a key.
const HUSH: Duration = Duration::from_millis(300);
/// The window has another size once it was not changed for this long.
const SIZE_SETTLES: Duration = Duration::from_millis(120);

const TO_NAME: Duration = Duration::from_millis(700);
const BACK: Duration = Duration::from_millis(300);
const AFTER_THUMB: Duration = Duration::from_millis(160);

const LEAF: Pixels = px(20.);
const NARROW_LEAF: Pixels = px(13.);
/// How much longer the mark of a chapter is.
const MARK: Pixels = px(26.);
const NARROW_MARK: Pixels = px(5.);
/// The lower of the two strokes.
const LOWER_STROKE: Pixels = px(5.);
/// Where the mouse takes hold of the edge, if that much is free beside the text.
const GRIP: Pixels = px(46.);
/// How near the mark of a chapter the edge is let go to come to it.
const AT_MARK: Pixels = px(5.);
/// The name in a narrow window, on a line of its own at the foot.
const NAME_LINE: Pixels = px(43.);

/// A shorter note is seen as a whole.
const LEAST_SCREENS: f64 = 1.5;

/// The edge of a note, and what moves its page.
#[derive(Default)]
pub(super) struct Edge {
    pub(super) screens: Option<Screens>,
    pub(super) begin_with: Vec<BeginsWith>,
    pub(super) travel: Travel,
    /// What of the page belonged to other screens when it was drawn last.
    covered: Option<Covered>,
    /// The part of a line left at the foot. The pointer can bring it back.
    pub(super) trimmed: Option<Bounds<Pixels>>,
    pub(super) light: Option<Light>,
    names: Option<Names>,
    shown: Shown,
    hand: Option<Hand>,
    press: Option<Press>,
    is_under_mouse: bool,
    /// Where the mouse was when the edge went from under it. Only a new movement brings it back.
    mouse_left_at: Option<Point<Pixels>>,
    /// The chapter the page came to, which may begin in the middle of the window.
    came_to: Option<usize>,
    /// Whether the system tells when the fingers leave the touchpad.
    fingers_tell: bool,
    hushed_until: Option<Instant>,
    /// Waits for the page to be let go.
    rest: Option<Task<()>>,
    /// Waits to show or hide the edge.
    wait: Option<Task<()>>,
    has_asked_for_frame: bool,
    /// The height and the width of the page and the height of its lines when it was drawn last.
    size: Option<[Pixels; 3]>,
    /// Where the page is while it stands on a whole screen, beside the line that this begins with.
    pub(super) stands_on: Option<Spot>,
    /// The page stood on one before its size changed, and will again.
    stands_again: Option<(Spot, Option<Task<()>>)>,
}

/// How much of the edge is there.
#[derive(Default)]
struct Shown {
    from: f32,
    is_wanted: bool,
    since: Option<Instant>,
    is_at_once: bool,
}

impl Shown {
    fn turn(&mut self, is_wanted: bool, cx: &App) {
        if self.is_wanted == is_wanted {
            return;
        }
        let now = cx.background_executor().now();
        *self = Self {
            from: self.value(now),
            is_wanted,
            since: Some(now),
            is_at_once: cx.reduce_motion(),
        };
    }

    fn time(&self, now: Instant) -> f32 {
        let takes = if self.is_wanted { COMES } else { GOES };
        match self.since {
            Some(since) if !self.is_at_once => {
                (now.saturating_duration_since(since).as_secs_f32() / takes.as_secs_f32()).min(1.)
            }
            _ => 1.,
        }
    }

    fn value(&self, now: Instant) -> f32 {
        let time = self.time(now);
        if self.is_wanted {
            self.from + (1. - self.from) * (1. - (1. - time).powi(2))
        } else {
            self.from * (1. - time.powi(2))
        }
    }

    fn is_moving(&self, now: Instant) -> bool {
        self.time(now) < 1.
    }
}

/// The page is held by the wheel, the fingers or the edge, until it is let go.
struct Hand {
    from: Spot,
    /// In pixels.
    furthest: f64,
    direction: f64,
}

enum Press {
    /// On an edge that was not there yet. A click only brings it, and a pull takes hold of it.
    OnMargin(Pixels),
    OnName(usize, Point<Pixels>),
    /// The edge is held, and the page goes with it.
    Thumb,
}

/// Escape puts the page back that is thumbed through, and the edge away.
pub(crate) fn register(editor: &mut Editor, cx: &mut Context<Editor>) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action::<editor::actions::Cancel>(move |_, window, cx| {
        let is_done = weak_editor
            .update(cx, |editor, cx| dismiss(editor, window, cx))
            .unwrap_or(false);
        if !is_done {
            cx.propagate();
        }
    })
}

fn state(editor: &mut Editor) -> Option<&mut Edge> {
    editor
        .addon_mut::<LivePreviewAddon>()
        .filter(|addon| addon.reading.on && is_note(addon))
        .map(|addon| &mut addon.reading.edge)
}

/// How much of the page is covered at its top and at its foot, because it belongs to other screens.
pub(crate) fn covered(addon: &LivePreviewAddon) -> [Pixels; 2] {
    with_trim(addon)
        .filter(|covered| addon.reading.on && covered.hides())
        .map_or([px(0.); 2], |covered| [covered.above, covered.below])
}

fn with_trim(addon: &LivePreviewAddon) -> Option<Covered> {
    let edge = &addon.reading.edge;
    let mut cover = edge.covered;
    if let Some(foot) = edge.trimmed
        && !addon
            .reading
            .chosen_row
            .pointer
            .is_some_and(|at| foot.contains(&at))
    {
        cover
            .get_or_insert(Covered {
                above: px(0.),
                below: px(0.),
                share: 1.,
            })
            .below += foot.size.height;
    }
    cover
}

pub(super) fn show(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if let Some(edge) = state(editor) {
        edge.shown.turn(true, cx);
        ask_for_frame(editor, window, cx);
    }
}

pub(super) fn hide(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if let Some(edge) = state(editor) {
        edge.wait = None;
        if edge.shown.is_wanted {
            edge.shown.turn(false, cx);
            ask_for_frame(editor, window, cx);
        }
    }
}

/// Hides the edge after a while, if nothing has moved the page by then.
pub(super) fn hide_after(
    editor: &mut Editor,
    delay: Duration,
    window: &Window,
    cx: &mut Context<Editor>,
) {
    let task = cx.spawn_in(window, async move |editor, cx| {
        cx.background_executor().timer(delay).await;
        editor
            .update_in(cx, |editor, window, cx| {
                let mouse = window.mouse_position();
                let Some(edge) = state(editor) else {
                    return;
                };
                if edge.hand.is_none()
                    && edge.press.is_none()
                    && edge
                        .travel
                        .purpose()
                        .is_none_or(|purpose| matches!(purpose, Purpose::Turn | Purpose::Back))
                {
                    edge.mouse_left_at = Some(mouse);
                    hide(editor, window, cx);
                }
            })
            .ok();
    });
    if let Some(edge) = state(editor) {
        edge.wait = Some(task);
    }
}

/// Moves on by a frame all that is under way. Frames are only asked for while something is.
pub(super) fn ask_for_frame(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(edge) = state(editor) else {
        return;
    };
    cx.notify();
    if !std::mem::replace(&mut edge.has_asked_for_frame, true) {
        cx.on_next_frame(window, |editor, window, cx| {
            let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
                return;
            };
            addon.reading.edge.has_asked_for_frame = false;
            if state(editor).is_none() {
                return;
            }
            let is_on_its_way = journey::advance(editor, cx);
            let is_shining = light::shine(editor, cx);
            let now = cx.background_executor().now();
            if is_on_its_way
                || is_shining
                || state(editor).is_some_and(|edge| edge.shown.is_moving(now))
            {
                ask_for_frame(editor, window, cx);
            }
            cx.notify();
        });
    }
}

/// Runs when the note starts or stops being read.
pub(super) fn changed(editor: &mut Editor, cx: &mut Context<Editor>) {
    light::turn_off(editor, cx);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        let has_asked_for_frame = addon.reading.edge.has_asked_for_frame;
        addon.reading.edge = Edge {
            has_asked_for_frame,
            ..Edge::default()
        };
    }
}

/// Other lines of the note are on the page from here on, so what was covered of it and where it was
/// going say nothing any more.
pub(crate) fn forget_screens(editor: &mut Editor) {
    if let Some(edge) = state(editor) {
        edge.screens = None;
        edge.begin_with.clear();
        edge.travel = Travel::default();
        edge.covered = None;
        edge.trimmed = None;
        edge.stands_on = None;
        edge.stands_again = None;
    }
}

/// A key moves the page from here on, and what a hand has begun is over.
pub(super) fn end_movement(editor: &mut Editor, cx: &mut Context<Editor>) {
    light::turn_off(editor, cx);
    let now = cx.background_executor().now();
    if let Some(edge) = state(editor) {
        edge.hand = None;
        edge.press = None;
        edge.rest = None;
        edge.came_to = None;
        edge.hushed_until = Some(now + HUSH);
    }
}

/// A hand takes hold of the page, and what was on its way stops.
fn take(editor: &mut Editor, from: Spot, window: &mut Window, cx: &mut Context<Editor>) {
    light::turn_off(editor, cx);
    if let Some(edge) = state(editor) {
        edge.rest = None;
        edge.wait = None;
        edge.came_to = None;
        edge.mouse_left_at = None;
        edge.hand.get_or_insert(Hand {
            from,
            furthest: 0.,
            direction: 0.,
        });
        show(editor, window, cx);
    }
}

fn scrolls(
    editor: &mut Editor,
    event: &ScrollEvent,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let now = cx.background_executor().now();
    let Some(edge) = state(editor) else {
        return;
    };
    let is_moved = event.delta.pixel_delta(px(1.)).y != px(0.);
    let is_wheel = matches!(event.delta, ScrollDelta::Lines(_));
    let has_ended = !is_wheel && event.touch_phase == TouchPhase::Ended;
    let is_hushed = !is_wheel && edge.hushed_until.is_some_and(|until| now < until);
    if matches!(edge.press, Some(Press::Thumb)) || is_hushed && is_moved {
        cx.stop_propagation();
        return;
    }
    edge.fingers_tell |= has_ended;
    let fingers_tell = edge.fingers_tell;
    if !is_moved && edge.hand.is_none() {
        return;
    }
    let from = scrolled(editor, cx);
    // The editor scrolls after this.
    cx.defer_in(window, move |editor, window, cx| {
        let line_height = f64::from(line_height(editor, window, cx));
        let way = (scrolled(editor, cx) - from) * line_height;
        if way.abs() > 0.5 {
            super::behaviour::stop(editor);
            let map = editor.display_snapshot(cx);
            let to = from + way / line_height;
            let from = Spot::at(from, &map);
            take(editor, from, window, cx);
            let Some(edge) = state(editor) else {
                return;
            };
            if let Some(hand) = &mut edge.hand {
                let distance = (to - hand.from.y(&map)).abs() * line_height;
                hand.furthest = hand.furthest.max(distance);
                hand.direction = way.signum();
            }
        }
        let Some(edge) = state(editor).filter(|edge| edge.hand.is_some()) else {
            return;
        };
        let (pause, settles) = if is_wheel {
            (PAUSE, false)
        } else if has_ended {
            (AFTER_FINGERS, true)
        } else if fingers_tell && edge.rest.is_some() && !is_moved {
            return;
        } else if fingers_tell {
            (FINGERS_LIE, false)
        } else {
            (PAUSE, true)
        };
        let rest = cx.spawn_in(window, async move |editor, cx| {
            cx.background_executor().timer(pause).await;
            editor
                .update_in(cx, |editor, window, cx| {
                    if settles {
                        let_go(editor, None, window, cx);
                    } else {
                        if let Some(edge) = state(editor) {
                            edge.hand = None;
                        }
                        hide_after(editor, STAYS, window, cx);
                    }
                })
                .ok();
        });
        if let Some(edge) = state(editor) {
            edge.rest = Some(rest);
        }
    });
}

/// The page comes to rest: at the chapter it was let go at, or at what is near.
fn let_go(editor: &mut Editor, at: Option<usize>, window: &mut Window, cx: &mut Context<Editor>) {
    let y = bound_for(editor, cx);
    let lines = f64::from(line_height(editor, window, cx));
    let map = editor.display_snapshot(cx);
    let Some(edge) = state(editor) else {
        return;
    };
    edge.rest = None;
    edge.press = None;
    let hand = edge.hand.take();
    // A note that is seen nearly as a whole has no edge, and stays where it is.
    let Some(chapters) = edge.names.as_ref().map(|names| {
        let chapters = names.chapters.iter();
        chapters
            .map(|chapter| y_of(chapter.at, &map))
            .collect::<Vec<_>>()
    }) else {
        return hide(editor, window, cx);
    };
    let Some(screens) = screens(editor, y, window, cx) else {
        return;
    };
    let screen_of = |chapter: usize| screens.containing(chapters[chapter]);

    let mut chapter = at;
    let mut screen = at.map(screen_of);
    let mut between = None;
    if at.is_none()
        && let Some(hand) = hand
    {
        let movement = Movement {
            from: hand.from.y(&map) * lines,
            to: y * lines,
            furthest: hand.furthest,
            direction: hand.direction,
        };
        let of_screen = |index: usize, reach| Catch {
            y: screens.list[index].scroll * lines,
            reach,
        };
        let catches = (0..chapters.len())
            .map(|chapter| of_screen(screen_of(chapter), CHAPTER_REACH))
            .chain((0..screens.list.len()).map(|index| of_screen(index, SCREEN_REACH)))
            .collect::<Vec<_>>();
        match caught(movement, &catches) {
            Some(index) if index < chapters.len() => {
                chapter = Some(index);
                screen = Some(screen_of(index));
            }
            Some(index) => screen = Some(index - chapters.len()),
            None => {
                between = screens.figures.iter().find_map(|whole| {
                    comes_in_whole(movement, whole.map(|position| position * lines))
                });
            }
        }
    }
    // The mark of a chapter leads where its name does.
    let named = at
        .and_then(|chapter| screens.chapter_at(chapters[chapter]))
        .map(|named| named.scroll);
    let to = match (named, screen, between) {
        (Some(named), ..) => named,
        (None, Some(screen), _) => screens.list[screen].scroll,
        (None, None, Some(position)) => position / lines,
        (None, None, None) => y,
    };
    let from = scrolled(editor, cx);
    let way = Duration::from_secs_f64((to - from).abs() * lines / 520.);
    let takes = (Duration::from_millis(260) + way).min(Duration::from_millis(600));
    if let Some(edge) = state(editor) {
        edge.came_to = chapter;
    }
    if let Some(heading) = chapter.and_then(|chapter| chapter_at(editor, chapter)) {
        light::turn_on(editor, heading, takes, window, cx);
    }
    let (pace, purpose) = (Pace::Out, Purpose::Settle);
    if let Some(chapter) = at.filter(|_| named.is_some()) {
        journey::go_to_chapter(editor, chapters[chapter], takes, pace, purpose, window, cx);
    } else if let Some(screen) = screen {
        journey::go_to_screen(editor, screen, takes, pace, purpose, window, cx);
    } else if between.is_some() {
        let to = Spot::at(to, &map);
        journey::go_to(editor, to, takes, pace, purpose, window, cx);
    }
    let stays = if chapter.is_some() {
        STAYS_AT_NAME
    } else {
        STAYS
    };
    hide_after(editor, takes + stays, window, cx);
}

fn go_to_name(editor: &mut Editor, chapter: usize, window: &mut Window, cx: &mut Context<Editor>) {
    let y = bound_for(editor, cx);
    let map = editor.display_snapshot(cx);
    let home = Spot::at(y, &map);
    let Some(at) = chapter_at(editor, chapter) else {
        return;
    };
    let heading = y_of(at, &map);
    let Some(screen) = screens(editor, y, window, cx).map(|screens| screens.containing(heading))
    else {
        return;
    };
    end_movement(editor, cx);
    if let Some(edge) = state(editor) {
        edge.came_to = Some(chapter);
    }
    show(editor, window, cx);
    light::turn_on(editor, at, TO_NAME, window, cx);
    let (pace, purpose) = (Pace::InOut, Purpose::Name);
    if !journey::go_to_chapter(editor, heading, TO_NAME, pace, purpose, window, cx) {
        // Its heading is folded away.
        journey::go_to_screen(editor, screen, TO_NAME, pace, purpose, window, cx);
    }
    journey::set_home(editor, home);
    hide_after(editor, TO_NAME + TO_NAME, window, cx);
}

fn chapter_at(editor: &mut Editor, chapter: usize) -> Option<Anchor> {
    let names = state(editor)?.names.as_ref()?;
    Some(names.chapters.get(chapter)?.at)
}

/// Returns whether there was anything to put away.
fn dismiss(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let Some(edge) = state(editor) else {
        return false;
    };
    let is_thumbed = matches!(edge.press, Some(Press::Thumb));
    let home = match &edge.hand {
        Some(hand) if is_thumbed => Some(hand.from),
        _ => edge.travel.home(),
    };
    let is_moving = edge.hand.is_some() || edge.travel.purpose() == Some(Purpose::Settle);
    if !edge.shown.is_wanted && !is_moving && home.is_none() {
        return false;
    }
    end_movement(editor, cx);
    hide(editor, window, cx);
    if let Some(home) = home {
        journey::go_to(editor, home, BACK, Pace::Out, Purpose::Back, window, cx);
    } else if is_moving {
        super::behaviour::stop(editor);
    }
    true
}

/// The page is where the thumb is: at the mark of a chapter it is where that leads, and between
/// two marks it runs evenly from one to the other.
fn thumb(editor: &mut Editor, at: Pixels, window: &mut Window, cx: &mut Context<Editor>) {
    let map = editor.display_snapshot(cx);
    let Some(edge) = state(editor) else {
        return;
    };
    let (Some(names), Some(screens)) = (&edge.names, &edge.screens) else {
        return;
    };
    let last = screens.list.last().map_or(0., |screen| screen.scroll);
    let mut above = (names.leaves.start, 0.);
    let mut below = (names.leaves.end, last);
    for chapter in &names.chapters {
        let heading = y_of(chapter.at, &map);
        let leads_to = screens
            .chapter_at(heading)
            .unwrap_or_else(|| &screens.list[screens.containing(heading)]);
        let stop = (chapter.mark, leads_to.scroll);
        if stop.0 <= at {
            above = stop;
        } else {
            below = stop;
            break;
        }
    }
    let share = ((at - above.0) / (below.0 - above.0).max(px(0.1))).clamp(0., 1.);
    // A last chapter can be led to further down than the last screen begins.
    let y = above.1 + (below.1 - above.1).max(0.) * f64::from(share);
    edge.came_to = names
        .chapters
        .iter()
        .rposition(|chapter| chapter.mark <= at + px(3.));
    let to = Spot::at(y, &map);
    journey::go_to(
        editor,
        to,
        AFTER_THUMB,
        Pace::Out,
        Purpose::Thumb,
        window,
        cx,
    );
}

fn grab(editor: &mut Editor, at: Pixels, window: &mut Window, cx: &mut Context<Editor>) {
    let y = bound_for(editor, cx);
    let home = Spot::at(y, &editor.display_snapshot(cx));
    // Where the marks lead. While the edge is held that stays as it is.
    if screens(editor, y, window, cx).is_none() {
        return;
    }
    if let Some(edge) = state(editor) {
        edge.hand = None;
        edge.press = Some(Press::Thumb);
    }
    take(editor, home, window, cx);
    thumb(editor, at, window, cx);
}

fn presses(
    editor: &mut Editor,
    at: Pixels,
    name: Option<usize>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let now = cx.background_executor().now();
    let Some(edge) = state(editor) else {
        return;
    };
    edge.mouse_left_at = None;
    if let Some(name) = name {
        edge.press = Some(Press::OnName(name, window.mouse_position()));
    } else if edge.shown.value(now) > THERE {
        grab(editor, at, window, cx);
    } else {
        edge.press = Some(Press::OnMargin(at));
        show(editor, window, cx);
    }
}

fn releases(
    editor: &mut Editor,
    at: Pixels,
    name: Option<(usize, &MouseUpEvent)>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let mouse = window.mouse_position();
    let Some(edge) = state(editor) else {
        return;
    };
    match edge.press.take() {
        Some(Press::Thumb) => {
            edge.mouse_left_at = Some(mouse);
            if let Some(hand) = &mut edge.hand {
                // It was put there, and not pushed.
                hand.furthest = f64::MAX;
                hand.direction = 0.;
            }
            let mark = edge
                .names
                .as_ref()
                .and_then(|names| names.mark_at(at, AT_MARK));
            let_go(editor, mark, window, cx);
        }
        Some(Press::OnName(pressed, down))
            if name.is_some_and(|(id, up)| {
                id == pressed && is_a_click(MouseButton::Left, down, up)
            }) =>
        {
            go_to_name(editor, pressed, window, cx);
        }
        Some(_) => hide_after(editor, STAYS_UNDER_MOUSE, window, cx),
        None => {}
    }
}

fn mouse_moves(editor: &mut Editor, is_over: bool, window: &mut Window, cx: &mut Context<Editor>) {
    let mouse = window.mouse_position();
    let Some(edge) = state(editor) else {
        return;
    };
    if is_over {
        if let Some(left_at) = edge.mouse_left_at {
            let moved = mouse - left_at;
            if moved.x.abs().max(moved.y.abs()) < px(8.) {
                return;
            }
        }
        edge.mouse_left_at = None;
        if edge.is_under_mouse {
            if !edge.shown.is_wanted && edge.wait.is_some() {
                // It is about to come.
                return;
            }
            show(editor, window, cx);
            hide_after(editor, STAYS_UNDER_MOUSE, window, cx);
            return;
        }
        edge.is_under_mouse = true;
        edge.wait = Some(cx.spawn_in(window, async move |editor, cx| {
            cx.background_executor().timer(PASSES).await;
            editor
                .update_in(cx, |editor, window, cx| {
                    show(editor, window, cx);
                    hide_after(editor, STAYS_UNDER_MOUSE, window, cx);
                })
                .ok();
        }));
    } else if std::mem::take(&mut edge.is_under_mouse) {
        if edge.shown.is_wanted {
            hide_after(editor, LEFT_BY_MOUSE, window, cx);
        } else {
            edge.wait = None;
        }
    }
}

/// The page has another size. Once that is settled it stands on a whole screen again, if it did,
/// with the line that this one began with.
fn follow_size(editor: &mut Editor, size: [Pixels; 3], window: &Window, cx: &mut Context<Editor>) {
    let map = editor.display_snapshot(cx);
    let y = scrolled(editor, cx);
    let inside = editor.remembers_body_line() || editor.held_by::<super::place::Place>();
    let Some(edge) = state(editor) else {
        return;
    };
    let before = edge.size.replace(size);
    if before.is_none() || before == Some(size) {
        edge.stands_on = edge
            .stands_on
            .filter(|spot| (spot.y(&map) - y).abs() < NEAR);
        return;
    }
    // A line inside a box already has a more precise place than the
    // start of the screen containing the whole box.
    if let Some(spot) = edge.stands_on.take().filter(|_| y > 0. && !inside) {
        edge.stands_again.get_or_insert((spot.of_line(&map), None));
    }
    // What was covered belongs to the page as it was.
    edge.travel = Travel::default();
    edge.begin_with.clear();
    let Some((_, task)) = &mut edge.stands_again else {
        return;
    };
    *task = Some(cx.spawn_in(window, async move |editor, cx| {
        cx.background_executor().timer(SIZE_SETTLES).await;
        editor
            .update_in(cx, |editor, window, cx| {
                let Some((start, _)) = state(editor).and_then(|edge| edge.stands_again.take())
                else {
                    return;
                };
                let y = start.y(&editor.display_snapshot(cx));
                let Some(index) =
                    screens(editor, y, window, cx).map(|screens| screens.containing(y))
                else {
                    return;
                };
                let (pace, purpose) = (Pace::Out, Purpose::Turn);
                journey::go_to_screen(editor, index, Duration::ZERO, pace, purpose, window, cx);
            })
            .ok();
    }));
}

/// What is drawn over the page, under everything else that is: what covers other screens, and the
/// edge.
pub(crate) fn draw(
    entity: &Entity<Editor>,
    page: &TextOverlayContext,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    if !entity
        .read(cx)
        .addon::<LivePreviewAddon>()
        .is_some_and(|addon| addon.reading.on && is_note(addon))
    {
        return None;
    }
    let column = text_column(page, entity, window, cx);
    let beside_text = (page.text_bounds.size.width - column.left - column.width).max(px(0.));
    let foot = page_layer::covered_foot(entity.read(cx));
    let mut bounds = page.text_bounds;
    bounds.size.height = (bounds.size.height - foot).max(px(0.));
    let line_height = page.line_height;
    let layout = entity.update(cx, |editor, cx| {
        // The window's, whatever lies on its foot: a question there only covers, and the page
        // that stands on a screen stays where it is.
        let height = page.text_bounds.size.height;
        let size = [height, bounds.size.width, line_height];
        follow_size(editor, size, window, cx);
        let now = cx.background_executor().now();
        let map = editor.display_snapshot(cx);
        let y = scrolled(editor, cx);
        let height = f64::from(bounds.size.height / line_height);
        let end = map.visual_y_for_row(f64::from(map.max_point().row().0 + 1));
        journey::refresh_cover(editor, y, &map, window, cx);
        let ends_itself = page_layer::ends_the_page(editor);
        let edge = state(editor)?;
        let mut covered = edge
            .travel
            .covered(y, bounds.size.height, line_height, &map);
        if ends_itself && let Some(covered) = &mut covered {
            covered.below = px(0.);
        }
        // The lines inside a box or a table are known only after it
        // has been drawn. Finish above a cut line. The following page
        // repeats this much of the box so the line will be there whole.
        let settled = edge.travel.purpose().is_none() && (y == 0. || edge.stands_on.is_some());
        let mut trimmed = None;
        if settled && !ends_itself && foot == px(0.) {
            let foot = bounds.bottom() - covered.map_or(px(0.), |cover| cover.below);
            if let Some(page) = crate::page::Page::of(cx.entity_id(), editor, cx)
                && let Some(line) = page.line_at(foot)
                && line.start < foot - px(1.)
                && foot + px(1.) < line.end
                && foot - line.start <= line_height * super::screens::PARTS_SHARE as f32
            {
                let area = Bounds::new(
                    point(bounds.left(), line.start),
                    gpui::size(bounds.size.width, foot - line.start),
                );
                if !super::chosen_row::chosen_row(editor)
                    .and_then(|row| page.visible_bounds(row))
                    .is_some_and(|row| area.intersects(&row))
                {
                    trimmed = Some(area);
                }
            }
        }
        let edge = state(editor)?;
        edge.covered = covered;
        edge.trimmed = trimmed;
        let blocks_mouse = covered;
        let covered = with_trim(editor.addon::<LivePreviewAddon>()?);
        let edge = state(editor)?;
        let is_long = end > height * LEAST_SCREENS;
        let share = if is_long { edge.shown.value(now) } else { 0. };
        let came_to = edge.came_to;
        let is_held = matches!(edge.press, Some(Press::Thumb));
        let known = (share > 0.).then(|| edge.names.take());
        let names = known.and_then(|known| {
            let room = beside_text;
            Names::refresh(known, editor, &map, bounds.size, room, end, window, cx)
        });
        let edge = state(editor)?;
        if names.is_some() {
            edge.names = names;
        }
        let drawing = (share > 0.).then(|| {
            // What can be read, and not what is covered.
            let hidden = covered.map_or(0., |covered| {
                f64::from(covered.below / line_height) * f64::from(covered.share)
            });
            let first = y + super::screens::ABOVE.min(height / 12.);
            let last = (y + height - hidden).min(end);
            let names = edge.names.as_ref()?;
            let current = came_to.or_else(|| {
                let middle = y + height * 0.52;
                names
                    .chapters
                    .iter()
                    .rposition(|chapter| chapter.y <= middle)
            });
            Some(EdgeDrawing {
                share,
                upper: names.place(first),
                lower: names.beside_marks(names.place(last)),
                current,
                is_held,
                names: names.clone(),
            })
        });
        Some((covered, blocks_mouse, drawing.flatten(), is_long))
    });
    let (covered, blocks_mouse, drawing, is_long) = layout?;
    if covered.is_none() && !is_long {
        return None;
    }
    let grip = GRIP.min(beside_text);
    // The leaves go on behind the scroll bar.
    let beyond = entity.read(cx).last_bounds().map_or(px(0.), |editor| {
        (editor.right() - page.text_bounds.right()).max(px(0.))
    });
    let layer = |share: f32| div().absolute().inset_0().opacity(share);
    let edge = drawing.clone().map(|drawing| {
        layer(drawing.share)
            .debug_selector(|| "mdlp-page-edge".into())
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| drawing.paint(bounds, beyond, window, cx),
                )
                .size_full(),
            )
    });
    let name_line = drawing
        .clone()
        .filter(|drawing| drawing.name_line().is_some())
        .map(|drawing| {
            let [ground, name] = name_line_shares(drawing.share);
            let of_name = drawing.clone();
            let ground = layer(ground).child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| drawing.paint_ground_of_name(bounds, window, cx),
                )
                .size_full(),
            );
            let name = layer(name).child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, cx| of_name.paint_name_line(bounds, window, cx),
                )
                .size_full(),
            );
            [ground, name]
        });
    let weak_editor = entity.downgrade();
    let ground = canvas(
        move |_, window, _| {
            // Only the cut line gives way to the pointer. The part of
            // another page behind it still takes no presses.
            for area in blocks_mouse
                .filter(Covered::hides)
                .into_iter()
                .flat_map(|covered| covered.areas(bounds))
            {
                window.insert_hitbox(area, HitboxBehavior::BlockMouseExceptScroll);
            }
            is_long.then(|| hitboxes(drawing.as_ref(), bounds, grip, window))
        },
        move |_, hitboxes, window, cx| {
            paint_covers(covered, bounds, window, cx);
            if let Some((region, on_names)) = hitboxes {
                window.set_cursor_style(CursorStyle::Arrow, &region);
                for (_, name) in &on_names {
                    window.set_cursor_style(CursorStyle::PointingHand, name);
                }
                listen(weak_editor, bounds, grip, region, on_names, window);
            }
        },
    )
    .size_full();
    Some(
        div()
            .relative()
            .size_full()
            .child(ground)
            .children(edge)
            .children(name_line.into_iter().flatten())
            .into_any_element(),
    )
}

/// Where the mouse takes hold of the edge, and the names with the numbers of their chapters.
fn hitboxes(
    drawing: Option<&EdgeDrawing>,
    page: Bounds<Pixels>,
    grip: Pixels,
    window: &mut Window,
) -> (Hitbox, Vec<(usize, Hitbox)>) {
    let mut width = grip;
    let mut on_names = Vec::new();
    if let Some(drawing) = drawing.filter(|drawing| drawing.share > THERE) {
        let names = &drawing.names;
        if !names.is_narrow {
            width = width.max(names.right + names.room);
            on_names.extend(
                names
                    .chapters
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| !names.are_too_many || drawing.current == Some(*index))
                    .filter_map(|(index, chapter)| Some((index, names.bounds_of(chapter, page)?))),
            );
        }
    }
    let region = Bounds::new(
        point(page.right() - width, page.top()),
        size(width, page.size.height),
    );
    let region = window.insert_hitbox(region, HitboxBehavior::BlockMouseExceptScroll);
    let on_names = on_names
        .into_iter()
        .map(|(index, bounds)| (index, window.insert_hitbox(bounds, HitboxBehavior::Normal)))
        .collect();
    (region, on_names)
}

fn paint_covers(covered: Option<Covered>, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) {
    let Some(covered) = covered else {
        return;
    };
    let color = cx.theme().colors().editor_background;
    for area in covered.areas(bounds) {
        window.paint_quad(fill(area, color.opacity(covered.share)));
    }
}

fn listen(
    editor: gpui::WeakEntity<Editor>,
    bounds: Bounds<Pixels>,
    grip: Pixels,
    region: Hitbox,
    on_names: Vec<(usize, Hitbox)>,
    window: &mut Window,
) {
    let name_under_mouse = std::rc::Rc::new(move |window: &Window| {
        on_names
            .iter()
            .find(|(_, name)| name.is_hovered(window))
            .map(|(index, _)| *index)
    });
    let is_on_grip = move |position: Point<Pixels>| position.x >= bounds.right() - grip;

    window.on_mouse_event({
        let editor = editor.clone();
        let region = region.clone();
        let name_under_mouse = name_under_mouse.clone();
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !region.is_hovered(window)
            {
                return;
            }
            let name = name_under_mouse(window);
            if name.is_none() && !is_on_grip(event.position) {
                return;
            }
            cx.stop_propagation();
            window.prevent_default();
            let at = event.position.y - bounds.top();
            editor
                .update(cx, |editor, cx| presses(editor, at, name, window, cx))
                .ok();
        }
    });
    window.on_mouse_event({
        let editor = editor.clone();
        move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let at = event.position.y - bounds.top();
            let is_over = event.pressed_button.is_none() && region.is_hovered(window);
            editor
                .update(cx, |editor, cx| {
                    let is_shown = state(editor).is_some_and(|edge| edge.shown.is_wanted);
                    let is_over = is_over && (is_shown || is_on_grip(event.position));
                    match state(editor).and_then(|edge| edge.press.as_ref()) {
                        Some(Press::Thumb) if event.dragging() => {
                            thumb(editor, at, window, cx);
                            cx.stop_propagation();
                        }
                        Some(Press::OnMargin(pressed)) if event.dragging() => {
                            if (at - *pressed).abs() > px(3.) {
                                grab(editor, at, window, cx);
                            }
                            cx.stop_propagation();
                        }
                        // The button came up outside of the window.
                        Some(_) if !event.dragging() => releases(editor, at, None, window, cx),
                        Some(_) => cx.stop_propagation(),
                        None => mouse_moves(editor, is_over, window, cx),
                    }
                })
                .ok();
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
            return;
        }
        let at = event.position.y - bounds.top();
        let name = name_under_mouse(window);
        editor
            .update(cx, |editor, cx| {
                if state(editor).is_some_and(|edge| edge.press.is_some()) {
                    releases(editor, at, name.map(|id| (id, event)), window, cx);
                    cx.stop_propagation();
                }
            })
            .ok();
    });
}

/// Tells the wheel and the touchpad apart, which the editor does not. Called while it is painted.
pub(crate) fn listen_to_scrolling(editor: &mut Editor, cx: &mut Context<Editor>) -> Subscription {
    let weak_editor = cx.weak_entity();
    editor.register_action_renderer(move |editor, window, _| {
        if !editor.addon::<LivePreviewAddon>().is_some_and(is_note) {
            return;
        }
        let weak_editor = weak_editor.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            weak_editor
                .update(cx, |editor, cx| {
                    let is_here = editor
                        .last_bounds()
                        .is_some_and(|bounds| bounds.contains(&event.position));
                    if is_here && is_reading(editor) {
                        scrolls(editor, event, window, cx);
                    } else if is_here
                        && event.delta.pixel_delta(px(1.)).y != px(0.)
                        && let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
                    {
                        // What a key has begun is over: the page is in the reader's hand.
                        addon.reading.movements += 1;
                    }
                })
                .ok();
        });
    })
}

/// How much is there of the ground under the name at the foot of a narrow window, and of the name,
/// when that much of the edge is there. The name waits until the ground hides the text of the page
/// and goes before it does, or the two would be read through each other.
pub(crate) fn name_line_shares(edge: f32) -> [f32; 2] {
    [(edge * 2.).min(1.), (edge * 2. - 1.).max(0.)]
}

/// The edge in one frame.
#[derive(Clone)]
struct EdgeDrawing {
    share: f32,
    /// The two strokes, from the top of the page.
    upper: Pixels,
    lower: Pixels,
    current: Option<usize>,
    is_held: bool,
    names: Names,
}

impl EdgeDrawing {
    fn paint(&self, bounds: Bounds<Pixels>, beyond: Pixels, window: &mut Window, cx: &mut App) {
        let colors = cx.theme().colors();
        let muted = colors.text_muted;
        let accent = colors.text_accent;
        let is_narrow = self.names.is_narrow;
        let slides = SLIDES * (1. - self.share);
        let leaf = if is_narrow { NARROW_LEAF } else { LEAF };
        let mark = leaf + if is_narrow { NARROW_MARK } else { MARK };
        let mut stroke = |at: Pixels, length: Pixels, width: Pixels, color: gpui::Hsla| {
            let origin = point(
                bounds.right() - length + slides,
                bounds.top() + at - width / 2.,
            );
            let size = size(length - slides + beyond, width);
            window.paint_quad(fill(Bounds::new(origin, size), color));
        };

        // They make way for the two strokes, and between those there are none.
        let clear_of = |at: Pixels, room: f32| ((f32::from(at) - room) / 1.6).clamp(0., 1.);
        let mut at = self.names.leaves.start;
        while at <= self.names.leaves.end + px(0.1) {
            let seen = clear_of((self.upper - at).max(at - self.lower), 1.);
            if seen > 0. {
                stroke(at, leaf, px(1.), muted.opacity(0.4 * seen));
            }
            at += self.names.leaf_gap;
        }
        for chapter in &self.names.chapters {
            let seen = clear_of((chapter.mark - self.upper).abs(), 0.8);
            if seen > 0. {
                stroke(chapter.mark, mark, px(1.), muted.opacity(0.8 * seen));
            }
        }
        let upper = if self.is_held { px(2.) } else { px(1.) };
        stroke(self.upper, mark, upper, accent);
        stroke(self.lower, leaf + LOWER_STROKE, px(1.), accent);

        if !is_narrow {
            for (index, chapter) in self.names.chapters.iter().enumerate() {
                let is_current = self.current == Some(index);
                if self.names.are_too_many && !is_current {
                    continue;
                }
                let color = if is_current { accent } else { muted };
                if let (Some(name), Some(place)) =
                    (&chapter.name, self.names.bounds_of(chapter, bounds))
                {
                    name.paint(place.origin, is_current, color, window, cx);
                }
            }
        }
    }

    /// The name of the chapter at hand, when there is no room for names beside the text.
    fn name_line(&self) -> Option<&Rc<Name>> {
        let current = self.current.filter(|_| self.names.is_narrow)?;
        self.names.chapters.get(current)?.name.as_ref()
    }

    fn paint_ground_of_name(&self, page: Bounds<Pixels>, window: &mut Window, cx: &App) {
        let background = cx.theme().colors().editor_background;
        let height = NAME_LINE.min(page.size.height);
        let line = Bounds::new(
            point(page.left(), page.bottom() - height),
            size(page.size.width, height),
        );
        let ground = linear_gradient(
            0.,
            linear_color_stop(background, 0.8),
            linear_color_stop(background.opacity(0.), 1.),
        );
        window.paint_quad(fill(line, ground));
    }

    fn paint_name_line(&self, page: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let Some(name) = self.name_line() else {
            return;
        };
        let accent = cx.theme().colors().text_accent;
        let origin = point(
            page.center().x - name.size.width / 2.,
            page.bottom() - px(9.) - name.size.height,
        );
        name.paint(origin, true, accent, window, cx);
    }
}

/// The middle of each name that is at the edge now, in the window.
#[cfg(test)]
pub(crate) fn test_names(editor: &Editor) -> Vec<(String, Point<Pixels>)> {
    let edge = &editor
        .addon::<LivePreviewAddon>()
        .expect("a note")
        .reading
        .edge;
    let names = edge.names.as_ref().expect("the edge was there");
    let page = editor.drawn_text().expect("the note is drawn").bounds();
    names
        .chapters
        .iter()
        .filter_map(|chapter| {
            let place = names.bounds_of(chapter, page)?.center();
            Some((chapter.title.clone(), place))
        })
        .collect()
}
