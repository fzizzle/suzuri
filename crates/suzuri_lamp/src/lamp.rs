//! Where the lamp is, how it moves, and what the user has chosen.
//!
//! The lamp stands for one window, in which it is opened, but its light is the theme of all of
//! them. It only ever shows a theme that it worked out itself and never writes to the settings:
//! what was kept is remembered next to the theme it was kept with, and holds for as long as
//! that one is chosen.

use std::{cell::RefCell, rc::Rc, sync::Arc, time::Instant};

use db::kvp::KeyValueStore;
use gpui::{
    App, AppContext as _, Context, Dusk, Entity, FocusHandle, Global, HeldPage, Pixels,
    Subscription, Window, WindowId, px,
};
use pdf_viewer::lamp_pictures;
use serde::{Deserialize, Serialize};
use settings::{Settings as _, SettingsStore};
use theme::{Appearance, GlobalTheme, SystemAppearance, Theme};
use theme_settings::{ThemeSelection, ThemeSettings};
use util::ResultExt as _;

use crate::color::{
    DAY_EDGE, NIGHT, NIGHT_EDGE, NOON, STOPS, Side, ThemePair, nearest_stop, part_way,
};

const KEPT_KEY: &str = "suzuri_lamp";
/// How far from the horizon the dusk reaches.
const DUSK: Pixels = px(170.);
/// Longer frames than this, in seconds, slow the light down instead of making it jump.
const LONGEST_FRAME: f32 = 0.05;

pub struct Lamp {
    themes: ThemePair,
    /// What `themes` are made of.
    chosen: ThemeSelection,
    kept: Option<Kept>,
    /// Where the lamp is to stay, or `None` when it is out.
    lit: Option<f32>,
    open: Option<Open>,
    /// The window in which it moves.
    window: Option<WindowId>,
    pub(crate) at: f32,
    /// The stop it goes to, or the nearest one while it is moved by hand.
    goal: f32,
    motion: Option<Motion>,
    pub(crate) passage: Option<Passage>,
    /// The direction of the arrow that is down, and the stop it was pressed at.
    pressed: Option<(Direction, usize)>,
    /// Whether the key for it is down.
    shows_printed: bool,
    /// A PDF returns to white paper when the lamp goes out. A figure in a note
    /// has white paper only while the reader asks to see it as printed.
    printed: f32,
    card: f32,
    /// From 0 to 1, how much of the line at the foot is there.
    pub(crate) foot: f32,
    /// The theme it has set last.
    shone: Option<Arc<Theme>>,
    /// When the last frame was, while there is one to come.
    last_frame: Option<Instant>,
}

/// The light the user kept, for as long as this theme is chosen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    at: f32,
    theme: ThemeSelection,
}

struct Open {
    focus: FocusHandle,
    focused_before: Option<FocusHandle>,
    was: Option<f32>,
    _focus_lost: Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Direction {
    Lighter,
    Darker,
}

impl Direction {
    fn sign(self) -> f32 {
        match self {
            Self::Lighter => -1.,
            Self::Darker => 1.,
        }
    }

    fn next(self, stop: usize) -> usize {
        match self {
            Self::Lighter => stop.saturating_sub(1),
            Self::Darker => (stop + 1).min(STOPS.len() - 1),
        }
    }
}

/// How the light moves. All times are in seconds.
#[derive(Clone, Copy, Debug)]
enum Motion {
    Glide {
        from: f32,
        to: f32,
        passed: f32,
        lasts: f32,
        ease: Ease,
    },
    /// For as long as an arrow is held.
    Held(Direction),
    /// The same with reduced motion: from stop to stop.
    Beats(Direction, f32),
    /// With the mouse. Taken beside the mark, the mark comes to the hand first.
    Hand {
        from: f32,
        to: f32,
        part: f32,
        offset: f32,
    },
}

#[derive(Clone, Copy, Debug)]
enum Ease {
    InOut,
    Out,
}

impl Ease {
    fn at(self, part: f32) -> f32 {
        let left = 1. - part;
        match self {
            Self::InOut if part < 0.5 => 2. * part * part,
            Self::InOut => 1. - 2. * left * left,
            Self::Out => 1. - left * left,
        }
    }
}

/// The way between light and dark ground, on which both are to be seen.
pub(crate) struct Passage {
    /// The edge it was entered from. The page as it was there is held.
    entered: f32,
    pub(crate) held: Rc<RefCell<Option<HeldPage>>>,
    /// Whether the window has the theme of the other edge by now, rather than still being
    /// painted once more to be held.
    is_under_way: bool,
}

impl Passage {
    pub(crate) fn holds_night(&self) -> bool {
        self.entered == NIGHT_EDGE
    }
}

struct GlobalLamp(Entity<Lamp>);

impl Global for GlobalLamp {}

impl Lamp {
    /// Makes the lamp, as it was left the last time.
    pub(crate) fn init(cx: &mut App) -> Entity<Self> {
        let lamp = cx.new(|cx| {
            cx.observe_global::<SettingsStore>(Self::follow_theme)
                .detach();
            cx.observe_global::<GlobalTheme>(Self::follow_theme)
                .detach();
            let lamp = cx.weak_entity();
            cx.on_window_closed(move |cx, window| {
                lamp.update(cx, |lamp, cx| {
                    if lamp.window == Some(window) {
                        lamp.arrive(cx);
                    }
                })
                .ok();
            })
            .detach();
            let mut lamp = Self {
                themes: ThemePair::from_settings(cx),
                chosen: ThemeSettings::get_global(cx).theme.clone(),
                kept: read_kept(cx),
                lit: None,
                open: None,
                window: None,
                at: NOON,
                goal: NOON,
                motion: None,
                passage: None,
                pressed: None,
                shows_printed: false,
                printed: 0.,
                card: 0.,
                foot: 0.,
                shone: None,
                last_frame: None,
            };
            lamp.light_what_was_kept(cx);
            lamp
        });
        cx.set_global(GlobalLamp(lamp.clone()));
        lamp
    }

    pub fn global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalLamp>().map(|lamp| lamp.0.clone())
    }

    pub(crate) fn is_in(&self, window: &Window) -> bool {
        self.window == Some(window.window_handle().window_id())
    }

    /// The focus of the open lamp.
    pub(crate) fn focus(&self) -> Option<&FocusHandle> {
        self.open.as_ref().map(|open| &open.focus)
    }

    pub(crate) fn side(&self, is_night: bool) -> Side {
        self.themes.side_at(is_night, self.at)
    }

    /// Where the horizon is, as a part of the height of the window from the top. Night comes up
    /// from below.
    pub(crate) fn horizon(&self) -> f32 {
        1. - ((self.at - DAY_EDGE) / (NIGHT_EDGE - DAY_EDGE)).clamp(0., 1.)
    }

    /// The dusk on one side of the horizon. It comes with the horizon and goes with it.
    pub(crate) fn dusk(&self, is_night: bool, window: &Window) -> Dusk {
        let Side { ground, edge, .. } = self.side(is_night);
        let horizon = self.horizon();
        let since = if is_night { horizon } else { 1. - horizon };
        let part = (since / 0.14).min(1.);
        Dusk {
            color: part_way(ground, edge, part * part * (3. - 2. * part)),
            edge: window.viewport_size().height * horizon,
            reach: if is_night { DUSK } else { -DUSK },
        }
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = window.window_handle().window_id();
        if self.window.is_some_and(|window| window != id) {
            self.arrive(cx);
        }
        if let Some(focus) = self.focus().cloned() {
            window.focus(&focus, cx);
            return;
        }
        if self.shone.is_none() {
            self.themes = ThemePair::from_settings(cx);
            self.at = self.home(cx);
            self.goal = self.at;
            self.printed = self.printed_goal(cx);
        }
        let focused_before = window.focused(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let focus_lost = cx.on_focus_out(&focus, window, |lamp, _, window, cx| {
            if window.is_window_active() {
                lamp.close_and_keep(window, cx);
            } else {
                lamp.release(window, cx);
            }
        });
        self.window = Some(id);
        self.open = Some(Open {
            focus,
            focused_before,
            was: self.lit,
            _focus_lost: focus_lost,
        });
        self.shine(cx);
        self.wake(window, cx);
    }

    /// One stop further, and on without a stop when the key does not come up.
    pub fn step(&mut self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            return;
        }
        if let Some((pressed, _)) = self.pressed
            && pressed == direction
        {
            let is_held = matches!(self.motion, Some(Motion::Held(_) | Motion::Beats(..)));
            if !is_held {
                self.motion = Some(if cx.reduce_motion() {
                    Motion::Beats(direction, 0.)
                } else {
                    Motion::Held(direction)
                });
                self.wake(window, cx);
            }
            return;
        }
        let from = nearest_stop(self.goal);
        self.pressed = Some((direction, from));
        let to = STOPS[direction.next(from)];
        let far = (to - self.at).abs();
        let is_through = (to < NIGHT_EDGE) != (self.at < NIGHT_EDGE);
        let lasts = if is_through { 1.5 } else { 0.55 + 1.2 * far };
        self.glide(to, lasts, Ease::InOut, window, cx);
    }

    pub fn show_printed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_some() && !self.shows_printed {
            self.shows_printed = true;
            self.wake(window, cx);
        }
    }

    /// A key came up, or can no longer be seen to.
    pub(crate) fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shows_printed = false;
        let pressed = self.pressed.take();
        match self.motion {
            Some(Motion::Beats(..)) => self.motion = None,
            Some(Motion::Held(direction)) => {
                // The nearest stop, but never none.
                let first = pressed.map(|(_, from)| direction.next(from));
                let nearest = nearest_stop(self.at);
                let stop = match direction {
                    Direction::Lighter => nearest.min(first.unwrap_or(nearest)),
                    Direction::Darker => nearest.max(first.unwrap_or(nearest)),
                };
                self.settle(STOPS[stop], window, cx);
            }
            _ => {}
        }
        self.wake(window, cx);
    }

    /// The mouse takes the light at a place of the line, on the mark itself or beside it.
    pub(crate) fn take(
        &mut self,
        place: f32,
        is_on_mark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open.is_none() {
            return;
        }
        self.pressed = None;
        let offset = if is_on_mark { self.at - place } else { 0. };
        self.motion = Some(Motion::Hand {
            from: self.at,
            to: self.at,
            part: if is_on_mark { 1. } else { 0. },
            offset,
        });
        self.drag(place, window, cx);
    }

    pub(crate) fn drag(&mut self, place: f32, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Motion::Hand {
            to, offset, part, ..
        }) = &mut self.motion
        {
            *to = (place + *offset).clamp(0., 1.);
            self.goal = STOPS[nearest_stop(*to)];
            if cx.reduce_motion() {
                *part = 1.;
                if (DAY_EDGE..NIGHT_EDGE).contains(to) {
                    *to = self.goal;
                }
            }
            self.wake(window, cx);
        }
    }

    pub(crate) fn drop_light(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Motion::Hand { .. }) = self.motion {
            let lasts = (0.28 + 2.2 * (self.goal - self.at).abs()).min(1.3);
            self.glide(self.goal, lasts, Ease::Out, window, cx);
        }
    }

    /// Leaves the light as it is, for the next time too.
    pub fn keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused_before = self.open.as_ref().map(|open| open.focused_before.clone());
        self.close_and_keep(window, cx);
        if let Some(focus) = focused_before.flatten() {
            window.focus(&focus, cx);
        }
    }

    fn close_and_keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.take().is_none() {
            return;
        }
        self.keep_goal(cx);
        self.pressed = None;
        self.shows_printed = false;
        if !matches!(self.motion, Some(Motion::Glide { .. })) {
            self.settle(self.goal, window, cx);
        }
        self.wake(window, cx);
    }

    fn keep_goal(&mut self, cx: &mut Context<Self>) {
        // The light theme as it is needs no lamp, and may go on following the system.
        let is_out = self.goal == NOON && self.home(cx) == NOON;
        self.lit = (!is_out).then_some(self.goal);
        self.kept = self.lit.map(|at| Kept {
            at,
            theme: self.chosen.clone(),
        });
        write_kept(self.kept.as_ref(), cx);
    }

    /// Goes back to how it was when the lamp was opened.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.take() else {
            return;
        };
        self.lit = open.was;
        self.pressed = None;
        self.shows_printed = false;
        let to = self.lit.unwrap_or_else(|| self.home(cx));
        let lasts = 0.3 + 1.6 * (to - self.at).abs();
        self.glide(to, lasts, Ease::InOut, window, cx);
        if let Some(focus) = open.focused_before {
            window.focus(&focus, cx);
        }
    }

    fn settle(&mut self, to: f32, window: &mut Window, cx: &mut Context<Self>) {
        let lasts = 0.2 + 4. * (to - self.at).abs();
        self.glide(to, lasts, Ease::Out, window, cx);
    }

    fn glide(
        &mut self,
        to: f32,
        lasts: f32,
        ease: Ease,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.goal = to;
        self.motion = None;
        if cx.reduce_motion() {
            self.jump(to, cx);
        } else if self.at != to || self.passage.is_some() {
            self.motion = Some(Motion::Glide {
                from: self.at,
                to,
                passed: 0.,
                lasts,
                ease,
            });
        }
        self.wake(window, cx);
    }

    /// Goes there without anything in between.
    fn jump(&mut self, to: f32, cx: &mut Context<Self>) {
        self.passage = None;
        self.at = to;
        self.shine(cx);
    }

    /// Whether there is anything to paint in the next frame that is not there yet.
    pub(crate) fn is_moving(&self, cx: &App) -> bool {
        let moves = match self.motion {
            None => false,
            Some(Motion::Hand { to, part, .. }) => part < 1. || self.at != to,
            Some(_) => true,
        };
        moves
            || self.printed != self.printed_goal(cx)
            || self.card != self.card_goal()
            || self.foot != self.foot_goal()
    }

    fn foot_goal(&self) -> f32 {
        if self.open.is_some() { 1. } else { 0. }
    }

    fn card_goal(&self) -> f32 {
        if self.shows_printed { 1. } else { 0. }
    }

    /// Without the lamp a sheet is as printed, at night too.
    fn printed_goal(&self, cx: &App) -> f32 {
        let goes_out = self.open.is_none() && self.lit.is_none();
        if self.shows_printed || goes_out && self.home(cx) == NIGHT {
            1.
        } else {
            0.
        }
    }

    fn wake(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.refresh();
        if self.last_frame.is_none() {
            self.last_frame = Some(cx.background_executor().now());
            cx.on_next_frame(window, Self::frame);
        }
    }

    fn frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(last) = self.last_frame.take() else {
            return;
        };
        let passed = now.saturating_duration_since(last).as_secs_f32();
        let passed = passed.min(LONGEST_FRAME);
        let is_plain = cx.reduce_motion();
        let towards = |value: f32, goal: f32, lasts: f32| {
            if is_plain {
                return goal;
            }
            let step = passed / lasts;
            value + (goal - value).clamp(-step, step)
        };
        let foot_goal = self.foot_goal();
        let foot_lasts = if foot_goal > 0. { 0.26 } else { 0.2 };
        self.foot = towards(self.foot, foot_goal, foot_lasts);
        let fade = |from, to| towards(from, to, if to > 0. { 0.22 } else { 0.26 });
        let printed = fade(self.printed, self.printed_goal(cx));
        let card = fade(self.card, self.card_goal());
        if self.printed != printed || self.card != card {
            self.printed = printed;
            self.card = card;
            self.light_pictures(cx);
            cx.refresh_windows();
        }
        self.move_light(passed, cx);
        window.refresh();
        if self.is_moving(cx) {
            self.last_frame = Some(now);
            cx.on_next_frame(window, Self::frame);
        } else if self.open.is_none() {
            self.rest(cx);
        }
    }

    fn move_light(&mut self, passed: f32, cx: &mut Context<Self>) {
        let next = match &mut self.motion {
            None => return,
            Some(Motion::Glide {
                from,
                to,
                passed: so_far,
                lasts,
                ease,
            }) => {
                *so_far += passed;
                let part = (*so_far / *lasts).min(1.);
                // Without the rounding of the sum, so that it arrives.
                if part == 1. {
                    *to
                } else {
                    *from + (*to - *from) * ease.at(part)
                }
            }
            Some(Motion::Held(direction)) => {
                let sign = direction.sign();
                let ahead = self.at + sign * 0.001;
                let is_passage = DAY_EDGE < ahead && ahead < NIGHT_EDGE;
                let whole = if is_passage { 9.6 } else { 5.4 };
                (self.at + sign * passed / whole).clamp(0., 1.)
            }
            Some(Motion::Beats(direction, since)) => {
                *since += passed;
                if *since >= 0.5 {
                    *since = 0.;
                    self.goal = STOPS[direction.next(nearest_stop(self.goal))];
                    self.jump(self.goal, cx);
                }
                return;
            }
            Some(Motion::Hand { from, to, part, .. }) => {
                *part = (*part + passed / 0.25).min(1.);
                let left = 1. - *part;
                if *part == 1. {
                    *to
                } else {
                    *from + (*to - *from) * (1. - left * left * left)
                }
            }
        };
        if cx.reduce_motion() {
            self.jump(next, cx);
        } else {
            self.advance(next, cx);
        }
        match self.motion {
            Some(Motion::Glide { to, .. }) if self.at == to && next == to => self.motion = None,
            Some(Motion::Held(direction)) => {
                self.goal = STOPS[nearest_stop(self.at)];
                let end = if direction == Direction::Darker {
                    1.
                } else {
                    0.
                };
                if self.at == end {
                    self.motion = None;
                }
            }
            _ => {}
        }
    }

    /// Goes towards a place, though never past an edge of the passage within one frame: there
    /// the page has to be painted once as it is, to be held or to be let go.
    fn advance(&mut self, next: f32, cx: &mut Context<Self>) {
        if let Some(passage) = &mut self.passage {
            if next <= DAY_EDGE || next >= NIGHT_EDGE {
                self.passage = None;
                self.at = next.clamp(DAY_EDGE, NIGHT_EDGE);
                self.shine(cx);
            } else {
                self.at = next;
                if !passage.is_under_way {
                    passage.is_under_way = true;
                    self.shine(cx);
                }
            }
            return;
        }
        let entered = if self.at <= DAY_EDGE && next > DAY_EDGE {
            Some(DAY_EDGE)
        } else if self.at >= NIGHT_EDGE && next < NIGHT_EDGE {
            Some(NIGHT_EDGE)
        } else {
            None
        };
        if let Some(entered) = entered {
            self.passage = Some(Passage {
                entered,
                held: Rc::default(),
                is_under_way: false,
            });
        }
        let next = entered.unwrap_or(next);
        if self.at != next {
            self.at = next;
            self.shine(cx);
        }
    }

    /// The place whose theme the window has.
    fn shown_at(&self) -> f32 {
        match &self.passage {
            Some(passage) if passage.is_under_way != passage.holds_night() => NIGHT_EDGE,
            Some(_) => DAY_EDGE,
            None => self.at,
        }
    }

    fn shine(&mut self, cx: &mut Context<Self>) {
        let theme = self.themes.theme_at(self.shown_at());
        self.shone = Some(theme.clone());
        if !Arc::ptr_eq(GlobalTheme::theme(cx), &theme) {
            GlobalTheme::update_theme(cx, theme);
        }
        self.light_pictures(cx);
        cx.refresh_windows();
    }

    fn light_pictures(&self, cx: &mut Context<Self>) {
        let both = self.open.is_some() || self.motion.is_some();
        let mut light = self.themes.pictures_at(self.shown_at(), self.printed, both);
        light.card.a = self.card;
        lamp_pictures::set_light(Some(light), cx);
    }

    /// Nothing moves any more and the lamp is closed.
    fn rest(&mut self, cx: &mut Context<Self>) {
        self.window = None;
        if self.lit.is_some() {
            self.light_pictures(cx);
        } else {
            self.put_out(cx);
        }
    }

    fn put_out(&mut self, cx: &mut Context<Self>) {
        lamp_pictures::set_light(None, cx);
        if let Some(shone) = self.shone.take()
            && Arc::ptr_eq(&shone, GlobalTheme::theme(cx))
        {
            theme_settings::reload_theme(cx);
        }
    }

    /// Ends at once what there is no window for any more.
    fn arrive(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            self.keep_goal(cx);
        }
        self.stop_moving();
        self.at = self.lit.unwrap_or_else(|| self.home(cx));
        self.goal = self.at;
        if self.lit.is_some() {
            self.shine(cx);
        }
        self.rest(cx);
    }

    fn stop_moving(&mut self) {
        self.motion = None;
        self.passage = None;
        self.pressed = None;
        self.shows_printed = false;
        self.printed = 0.;
        self.card = 0.;
        self.foot = 0.;
        self.last_frame = None;
    }

    /// Where the theme of the settings is.
    fn home(&self, cx: &App) -> f32 {
        let system = SystemAppearance::global(cx).0;
        let name = ThemeSettings::get_global(cx).theme.name(system).0;
        let is_night = if self.themes.night.name.as_ref() == name.as_ref() {
            true
        } else if self.themes.day.name.as_ref() == name.as_ref() {
            false
        } else {
            system == Appearance::Dark
        };
        if is_night { NIGHT } else { NOON }
    }

    /// A theme that is chosen in the ordinary way wins over the lamp, also while it is only
    /// looked at in the list. When the old one comes back, so does the light.
    fn follow_theme(&mut self, cx: &mut Context<Self>) {
        let chosen = ThemeSettings::get_global(cx).theme.clone();
        let is_other = |kept: &Kept| kept.theme != chosen;
        if self.kept.as_ref().is_some_and(is_other) && theme_in_file(cx) == Some(chosen.clone()) {
            self.kept = None;
            write_kept(None, cx);
        }
        if chosen != self.chosen {
            self.chosen = chosen;
            self.themes = ThemePair::from_settings(cx);
            self.open = None;
            self.window = None;
            self.stop_moving();
            self.light_what_was_kept(cx);
        } else if let Some(shone) = &self.shone
            && !Arc::ptr_eq(shone, GlobalTheme::theme(cx))
        {
            // Read again, or changed in its details.
            self.themes = ThemePair::from_settings(cx);
            self.shine(cx);
        }
    }

    fn light_what_was_kept(&mut self, cx: &mut Context<Self>) {
        let kept = self.kept.as_ref();
        self.lit = kept
            .filter(|kept| kept.theme == self.chosen)
            .map(|kept| STOPS[nearest_stop(kept.at)]);
        if let Some(at) = self.lit {
            self.at = at;
            self.goal = at;
            self.shine(cx);
        } else {
            self.put_out(cx);
        }
    }
}

/// The theme that the settings file says, whatever is shown for now.
fn theme_in_file(cx: &App) -> Option<ThemeSelection> {
    let store = cx.global::<SettingsStore>();
    let user = store.raw_user_settings();
    let theme = user
        .and_then(|user| user.content.theme.theme.clone())
        .or_else(|| store.raw_default_settings().theme.theme.clone())?;
    Some(theme.into())
}

fn read_kept(cx: &App) -> Option<Kept> {
    let kept = KeyValueStore::global(cx).read_kvp(KEPT_KEY).log_err()??;
    serde_json::from_str(&kept).log_err()
}

fn write_kept(kept: Option<&Kept>, cx: &App) {
    let store = KeyValueStore::global(cx);
    let kept = kept.and_then(|kept| serde_json::to_string(kept).log_err());
    db::write_and_log(cx, move || async move {
        match kept {
            Some(kept) => store.write_kvp(KEPT_KEY.into(), kept).await,
            None => store.delete_kvp(KEPT_KEY.into()).await,
        }
    });
}

#[cfg(test)]
impl Lamp {
    pub(crate) fn lit(&self) -> Option<f32> {
        self.lit
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Does nothing any more, as after the end of the app.
    pub(crate) fn end(&mut self) {
        self.kept = None;
        self.lit = None;
        self.shone = None;
    }
}
