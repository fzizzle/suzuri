//! State machine, persistence, horizon transition, and motion for "The lamp".

use std::{
    cell::Cell,
    sync::Arc,
    time::{Duration, Instant},
};

use db::kvp::KeyValueStore;
use gpui::{
    App, AppContext as _, Bounds, Entity, FocusHandle, Global, HeldPage, Pixels, Size, Window,
};
use pdf_viewer::lamp_pictures;
use serde::{Deserialize, Serialize};
use settings::Settings as _;
use theme::{Appearance, GlobalTheme, Theme};
use theme_settings::ThemeSettings;
use util::ResultExt as _;

use crate::color::{
    DAY_EDGE, DEEP_NIGHT, LampLight, NIGHT_EDGE, NIGHT_USUAL, NOON, STOPS, ThemePair, nearest_stop,
    nearest_stop_index,
};

const KVP_KEY: &str = "suzuri_lamp_state";
const PRINTED_FADE_SECS: f32 = 0.22;
const REDUCED_MOTION_BEAT: Duration = Duration::from_millis(450);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SavedLamp {
    u: f32,
    theme_signature: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ease {
    InOut,
    Out,
}

impl Ease {
    fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::InOut => t * t * (3.0 - 2.0 * t),
            Self::Out => 1.0 - (1.0 - t) * (1.0 - t),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CloseOutcome {
    Keep(f32),
    Revert(Option<f32>),
}

enum Motion {
    Glide {
        from: f32,
        to: f32,
        started: Instant,
        duration: Duration,
        ease: Ease,
        close_on_finish: Option<CloseOutcome>,
    },
    HoldGlide {
        direction: i8,
        from_stop: usize,
        last_tick: Instant,
    },
    ReducedMotionBeat {
        direction: i8,
        next_step_at: Instant,
    },
}

pub(crate) struct HorizonState {
    pub held: HeldPage,
    /// True when the live window underneath is drawn on the night side (`u >= 0.5`).
    pub drawn_dark: bool,
    pub viewport: Size<Pixels>,
    pub scale_factor: f32,
}

/// Global lamp controller shared across all windows.
pub struct LampController {
    themes: ThemePair,
    theme_signature: String,
    /// The lamp position currently kept (`None` when the lamp is inactive / yielded to settings).
    active_u: Option<f32>,
    /// Whether the lamp hairline and `"Lamp"` key context are currently open.
    open: bool,
    /// Current continuous position in `0.0..=1.0`.
    u: f32,
    /// Current target stop in `STOPS`.
    goal: f32,
    /// Kept state before the lamp was opened (restored on Esc).
    was: Option<f32>,
    was_u: f32,
    /// Space held: `0.0` = lamp adapted, `1.0` = as printed on white paper.
    printed: f32,
    printed_goal: f32,
    printed_tick: Option<Instant>,
    space_held: bool,
    /// Mouse drag state on the hairline track.
    dragging: bool,
    track_bounds: Cell<Bounds<Pixels>>,
    /// Stop index where the current arrow press began (so short holds settle cleanly).
    press_start_stop: usize,
    motion: Option<Motion>,
    horizon: Option<HorizonState>,
    /// Last `Arc<Theme>` applied by the lamp so our `GlobalTheme` observer can tell
    /// our own updates apart from an ordinary theme choice.
    last_applied_theme: Option<Arc<Theme>>,
    /// Whether a `window.on_next_frame` tick is currently queued.
    frame_scheduled: bool,
    /// Focus handle for the lamp overlay while open, and what had focus before.
    focus_handle: Option<FocusHandle>,
    previous_focus: Option<FocusHandle>,
    /// Tracks whether `apply_visual` last applied a dark side (`u >= 0.5`).
    drawn_dark: bool,
}

pub(crate) struct GlobalLamp(pub Entity<LampController>);
impl Global for GlobalLamp {}

impl LampController {
    pub(crate) fn new(cx: &mut App) -> Self {
        let themes = ThemePair::from_settings(cx);
        let theme_signature = current_theme_signature(cx);
        let initial_dark = GlobalTheme::theme(cx).appearance() == Appearance::Dark;
        let initial_u = if initial_dark { NIGHT_USUAL } else { NOON };
        Self {
            themes,
            theme_signature,
            active_u: None,
            open: false,
            u: initial_u,
            goal: initial_u,
            was: None,
            was_u: initial_u,
            printed: 0.0,
            printed_goal: 0.0,
            printed_tick: None,
            space_held: false,
            dragging: false,
            track_bounds: Cell::new(Bounds::default()),
            press_start_stop: nearest_stop_index(initial_u),
            motion: None,
            horizon: None,
            last_applied_theme: None,
            frame_scheduled: false,
            focus_handle: None,
            previous_focus: None,
            drawn_dark: initial_dark,
        }
    }

    /// Restores the saved lamp position from `KeyValueStore` if it matches the
    /// user's current theme settings.
    pub fn restore_from_storage(&mut self, cx: &mut App) {
        let Some(saved) = read_saved_lamp(cx) else {
            return;
        };
        let current_sig = current_theme_signature(cx);
        if saved.theme_signature != current_sig {
            delete_saved_lamp(cx);
            return;
        }
        let u = nearest_stop(saved.u);
        self.themes = ThemePair::from_settings(cx);
        self.theme_signature = current_sig;
        self.active_u = Some(u);
        self.u = u;
        self.goal = u;
        self.was = Some(u);
        self.was_u = u;
        self.drawn_dark = u >= NIGHT_EDGE - 1e-4;
        self.apply_visual(u, 0.0, cx);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub(crate) fn set_track_bounds(&self, bounds: Bounds<Pixels>) {
        self.track_bounds.set(bounds);
    }

    pub(crate) fn u_for_x(&self, x: Pixels) -> Option<f32> {
        let bounds = self.track_bounds.get();
        let width = f32::from(bounds.size.width);
        if width <= 1.0 {
            return None;
        }
        let frac = (f32::from(x - bounds.left()) / width).clamp(0.0, 1.0);
        Some((1.0 - frac).clamp(0.0, 1.0))
    }

    pub fn position(&self) -> f32 {
        self.u
    }

    pub fn goal(&self) -> f32 {
        self.goal
    }

    pub fn active_position(&self) -> Option<f32> {
        self.active_u
    }

    pub fn is_showing_printed(&self) -> bool {
        self.printed > 0.0 || self.space_held
    }

    pub fn is_in_passage(&self) -> bool {
        self.horizon.is_some() || (self.u > DAY_EDGE + 1e-4 && self.u < NIGHT_EDGE - 1e-4)
    }

    pub fn is_animating(&self) -> bool {
        self.motion.is_some() || (self.printed - self.printed_goal).abs() > 1e-4
    }

    pub fn has_scheduled_frame(&self) -> bool {
        self.frame_scheduled
    }

    pub(crate) fn schedule_tick(&mut self, entity: Entity<Self>, window: &mut Window) {
        if self.frame_scheduled || !self.is_animating() {
            return;
        }
        self.frame_scheduled = true;
        window.on_next_frame(move |window, cx| {
            let entity_clone = entity.clone();
            entity.update(cx, |controller, cx| {
                controller.frame_scheduled = false;
                controller.tick(entity_clone, window, cx);
            });
        });
    }

    pub fn light(&self) -> LampLight {
        self.themes.light(self.u)
    }

    pub(crate) fn horizon(&self) -> Option<&HorizonState> {
        self.horizon.as_ref()
    }

    pub(crate) fn focus_handle(&self) -> Option<&FocusHandle> {
        self.focus_handle.as_ref()
    }

    /// Opens the lamp hairline and gives it keyboard focus (or closes/re-focuses if already open).
    pub fn open(&mut self, window: &mut Window, cx: &mut App) {
        if self.open {
            if let Some(handle) = &self.focus_handle {
                window.focus(handle, cx);
            }
            window.refresh();
            return;
        }
        self.themes = ThemePair::from_settings(cx);
        self.theme_signature = current_theme_signature(cx);

        let start_u = self.active_u.unwrap_or_else(|| {
            if GlobalTheme::theme(cx).appearance() == Appearance::Dark {
                NIGHT_USUAL
            } else {
                NOON
            }
        });

        self.was = self.active_u;
        self.was_u = start_u;
        if self.motion.is_none() && self.horizon.is_none() {
            self.u = start_u;
            self.goal = start_u;
            self.drawn_dark = start_u >= NIGHT_EDGE - 1e-4;
        }
        self.open = true;
        self.space_held = false;
        self.printed = 0.0;
        self.printed_goal = 0.0;
        self.printed_tick = None;
        self.dragging = false;

        self.previous_focus = window.focused(cx);
        let handle = cx.focus_handle();
        window.focus(&handle, cx);
        self.focus_handle = Some(handle);
        window.refresh();
    }

    /// Called when Up or Down is pressed (`direction = -1` for lighter/Up, `+1` for darker/Down).
    pub fn arrow_down(
        &mut self,
        entity: Entity<Self>,
        direction: i8,
        is_held: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !self.open {
            return;
        }
        let now = cx.background_executor().now();
        if is_held {
            if cx.reduce_motion() {
                if !matches!(self.motion, Some(Motion::ReducedMotionBeat { direction: d, .. }) if d == direction)
                {
                    self.step_stop(entity.clone(), direction, window, cx);
                    self.motion = Some(Motion::ReducedMotionBeat {
                        direction,
                        next_step_at: now + REDUCED_MOTION_BEAT,
                    });
                    self.schedule_tick(entity, window);
                }
            } else if !matches!(self.motion, Some(Motion::HoldGlide { direction: d, .. }) if d == direction)
            {
                let from_stop = self.press_start_stop;
                self.motion = Some(Motion::HoldGlide {
                    direction,
                    from_stop,
                    last_tick: now,
                });
                self.goal = if direction > 0 { DEEP_NIGHT } else { NOON };
                self.schedule_tick(entity, window);
            }
            return;
        }

        // Single press: remember starting stop and step one stop in `direction`.
        self.press_start_stop = nearest_stop_index(self.goal);
        self.step_stop(entity, direction, window, cx);
    }

    /// Called when Up or Down is released.
    pub fn arrow_up(
        &mut self,
        entity: Entity<Self>,
        direction: i8,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !self.open {
            return;
        }
        match self.motion {
            Some(Motion::HoldGlide {
                direction: active_dir,
                from_stop,
                ..
            }) if active_dir == direction => {
                let mut target_index = nearest_stop_index(self.u);
                if direction > 0 {
                    target_index = target_index.max((from_stop + 1).min(STOPS.len() - 1));
                } else {
                    target_index = target_index.min(from_stop.saturating_sub(1));
                }
                let target = STOPS[target_index];
                let duration = Duration::from_secs_f32(0.18 + 2.0 * (target - self.u).abs());
                self.start_glide(entity, target, duration, Ease::Out, None, window, cx);
            }
            Some(Motion::ReducedMotionBeat {
                direction: active_dir,
                ..
            }) if active_dir == direction => {
                self.motion = None;
            }
            _ => {}
        }
    }

    /// Steps one resting stop in `direction` (`-1` lighter, `+1` darker).
    pub fn step_stop(
        &mut self,
        entity: Entity<Self>,
        direction: i8,
        window: &mut Window,
        cx: &mut App,
    ) {
        let current_index = nearest_stop_index(self.goal);
        let next_index = if direction > 0 {
            (current_index + 1).min(STOPS.len() - 1)
        } else {
            current_index.saturating_sub(1)
        };
        if next_index == current_index && (self.u - self.goal).abs() < 1e-4 {
            return;
        }
        let target = STOPS[next_index];
        if cx.reduce_motion() {
            self.jump_plain(target, cx);
            window.refresh();
            return;
        }
        let crosses_passage = (self.u < NIGHT_EDGE - 1e-4) != (target < NIGHT_EDGE - 1e-4);
        let duration = if crosses_passage {
            Duration::from_secs_f32(0.85)
        } else {
            Duration::from_secs_f32(0.28 + 0.9 * (target - self.u).abs())
        };
        self.start_glide(entity, target, duration, Ease::InOut, None, window, cx);
    }

    /// Space pressed while lamp is open: show sheet and figure as printed.
    pub fn space_down(&mut self, entity: Entity<Self>, window: &mut Window, cx: &mut App) {
        if !self.open || self.space_held {
            return;
        }
        self.space_held = true;
        self.printed_goal = 1.0;
        if cx.reduce_motion() {
            self.printed = 1.0;
            self.printed_tick = None;
            self.apply_pictures_only(cx);
            window.refresh();
        } else {
            self.printed_tick = Some(cx.background_executor().now());
            self.schedule_tick(entity, window);
        }
    }

    /// Space released: return sheet and figure to the lamp's light.
    pub fn space_up(&mut self, entity: Entity<Self>, window: &mut Window, cx: &mut App) {
        if !self.space_held && self.printed_goal == 0.0 {
            return;
        }
        self.space_held = false;
        self.printed_goal = 0.0;
        if cx.reduce_motion() {
            self.printed = 0.0;
            self.printed_tick = None;
            self.apply_pictures_only(cx);
            window.refresh();
        } else {
            self.printed_tick = Some(cx.background_executor().now());
            self.schedule_tick(entity, window);
        }
    }

    /// Begins or updates dragging the light mark along the hairline (`u` in `0.0..=1.0`).
    pub fn drag_to(&mut self, target_u: f32, window: &mut Window, cx: &mut App) {
        if !self.open {
            return;
        }
        self.dragging = true;
        self.motion = None;
        let target_u = target_u.clamp(NOON, DEEP_NIGHT);
        self.goal = nearest_stop(target_u);
        self.move_to_u(target_u, window, cx);
        window.refresh();
    }

    /// Releases a drag and settles onto the nearest valid resting stop.
    pub fn end_drag(&mut self, entity: Entity<Self>, window: &mut Window, cx: &mut App) {
        if !self.dragging {
            return;
        }
        self.dragging = false;
        let target = nearest_stop(self.u);
        if cx.reduce_motion() {
            self.jump_plain(target, cx);
            window.refresh();
            return;
        }
        let duration = Duration::from_secs_f32((0.2 + 1.6 * (target - self.u).abs()).min(0.8));
        self.start_glide(entity, target, duration, Ease::Out, None, window, cx);
    }

    /// Enter: keep the light at its target stop, persist outside settings.json, and close.
    pub fn keep(&mut self, entity: Entity<Self>, window: &mut Window, cx: &mut App) {
        if !self.open {
            return;
        }
        let target = nearest_stop(if self.dragging { self.u } else { self.goal });
        let was_printed = self.printed > 0.0;
        self.dragging = false;
        self.space_held = false;
        self.printed = 0.0;
        self.printed_goal = 0.0;
        self.printed_tick = None;
        self.open = false;
        self.restore_focus(window, cx);
        if was_printed {
            self.apply_pictures_only(cx);
        }

        if cx.reduce_motion() || ((self.u - target).abs() < 1e-4 && self.horizon.is_none()) {
            self.finish_keep(target, cx);
            window.refresh();
        } else {
            let duration = Duration::from_secs_f32((0.2 + 1.4 * (target - self.u).abs()).min(0.7));
            self.start_glide(
                entity,
                target,
                duration,
                Ease::Out,
                Some(CloseOutcome::Keep(target)),
                window,
                cx,
            );
        }
    }

    /// Escape: restore what was before opening the lamp, from any point including mid-passage.
    pub fn cancel(&mut self, entity: Entity<Self>, window: &mut Window, cx: &mut App) {
        if !self.open {
            return;
        }
        let was = self.was;
        let was_u = self.was_u;
        let was_printed = self.printed > 0.0;
        self.dragging = false;
        self.space_held = false;
        self.printed = 0.0;
        self.printed_goal = 0.0;
        self.printed_tick = None;
        self.open = false;
        self.restore_focus(window, cx);
        if was_printed {
            self.apply_pictures_only(cx);
        }

        if cx.reduce_motion() || ((self.u - was_u).abs() < 1e-4 && self.horizon.is_none()) {
            self.finish_revert(was, was_u, cx);
            window.refresh();
        } else {
            let duration = Duration::from_secs_f32((0.24 + 1.2 * (was_u - self.u).abs()).min(0.95));
            self.start_glide(
                entity,
                was_u,
                duration,
                Ease::InOut,
                Some(CloseOutcome::Revert(was)),
                window,
                cx,
            );
        }
    }

    /// Advances any active glide, hold-glide, printed fade, or horizon sweep by one frame.
    /// Does nothing and schedules no frame when idle.
    pub fn tick(&mut self, entity: Entity<Self>, window: &mut Window, cx: &mut App) {
        let now = cx.background_executor().now();

        // Drop held page safely if viewport changed mid-passage.
        if let Some(horizon) = &self.horizon
            && (horizon.viewport != window.viewport_size()
                || (horizon.scale_factor - window.scale_factor()).abs() > 1e-4)
        {
            self.horizon = None;
        }

        // Advance Space ("as printed") fade.
        if (self.printed - self.printed_goal).abs() > 1e-4 {
            let dt = self.printed_tick.replace(now).map_or(0.016, |last| {
                now.saturating_duration_since(last).as_secs_f32().min(0.05)
            });
            let step = dt / PRINTED_FADE_SECS;
            if self.printed < self.printed_goal {
                self.printed = (self.printed + step).min(self.printed_goal);
            } else {
                self.printed = (self.printed - step).max(self.printed_goal);
            }
            self.apply_pictures_only(cx);
            if (self.printed - self.printed_goal).abs() <= 1e-4 {
                self.printed = self.printed_goal;
                self.printed_tick = None;
            }
        }

        // Advance lamp position motion.
        let mut finished_outcome = None;
        let mut next_u = None;
        let mut clear_motion = false;
        let mut reduced_step = None;

        if let Some(motion) = &mut self.motion {
            match motion {
                Motion::Glide {
                    from,
                    to,
                    started,
                    duration,
                    ease,
                    close_on_finish,
                } => {
                    let frac = if duration.is_zero() {
                        1.0
                    } else {
                        (now.saturating_duration_since(*started).as_secs_f32()
                            / duration.as_secs_f32())
                        .min(1.0)
                    };
                    let u = *from + (*to - *from) * ease.apply(frac);
                    next_u = Some(u);
                    if frac >= 1.0 {
                        finished_outcome = *close_on_finish;
                        clear_motion = true;
                    }
                }
                Motion::HoldGlide {
                    direction,
                    last_tick,
                    ..
                } => {
                    let dt = now
                        .saturating_duration_since(*last_tick)
                        .as_secs_f32()
                        .min(0.05);
                    *last_tick = now;
                    // Slower through the passage so the horizon crosses at an unhurried pace.
                    let speed = if self.u > DAY_EDGE && self.u < NIGHT_EDGE {
                        1.0 / 3.8
                    } else {
                        1.0 / 2.2
                    };
                    let u = (self.u + f32::from(*direction) * dt * speed).clamp(NOON, DEEP_NIGHT);
                    next_u = Some(u);
                    if (*direction > 0 && u >= DEEP_NIGHT) || (*direction < 0 && u <= NOON) {
                        clear_motion = true;
                    }
                }
                Motion::ReducedMotionBeat {
                    direction,
                    next_step_at,
                } => {
                    if now >= *next_step_at {
                        *next_step_at = now + REDUCED_MOTION_BEAT;
                        reduced_step = Some(*direction);
                    }
                }
            }
        }

        if clear_motion {
            self.motion = None;
        }
        if let Some(dir) = reduced_step {
            self.step_stop(entity.clone(), dir, window, cx);
        }
        if let Some(u) = next_u {
            self.move_to_u(u, window, cx);
        }
        if let Some(outcome) = finished_outcome {
            match outcome {
                CloseOutcome::Keep(u) => self.finish_keep(u, cx),
                CloseOutcome::Revert(was) => {
                    let was_u = was.unwrap_or(self.was_u);
                    self.finish_revert(was, was_u, cx);
                }
            }
        }

        if self.is_animating() {
            self.schedule_tick(entity, window);
        }
    }

    /// Called when the user selects a theme via settings or Theme Selector.
    /// Ordinary theme selection always wins over the lamp.
    pub fn on_settings_changed(&mut self, cx: &mut App) {
        let sig = current_theme_signature(cx);
        if sig == self.theme_signature {
            return;
        }
        self.theme_signature = sig;
        self.themes = ThemePair::from_settings(cx);
        self.yield_to_ordinary_theme(cx);
    }

    /// Called when `GlobalTheme` changes; ignores our own updates and yields to external ones.
    pub fn on_global_theme_changed(&mut self, cx: &mut App) {
        if self
            .last_applied_theme
            .as_ref()
            .is_some_and(|applied| Arc::ptr_eq(applied, GlobalTheme::theme(cx)))
        {
            return;
        }
        self.themes = ThemePair::from_settings(cx);
        self.theme_signature = current_theme_signature(cx);
        self.yield_to_ordinary_theme(cx);
    }

    fn yield_to_ordinary_theme(&mut self, cx: &mut App) {
        self.active_u = None;
        self.open = false;
        self.motion = None;
        self.horizon = None;
        self.dragging = false;
        self.space_held = false;
        self.printed = 0.0;
        self.printed_goal = 0.0;
        self.printed_tick = None;
        self.last_applied_theme = None;
        self.focus_handle = None;
        self.previous_focus = None;
        let is_dark = GlobalTheme::theme(cx).appearance() == Appearance::Dark;
        self.drawn_dark = is_dark;
        self.u = if is_dark { NIGHT_USUAL } else { NOON };
        self.goal = self.u;
        self.was = None;
        self.was_u = self.u;
        lamp_pictures::set_state(None, cx);
        delete_saved_lamp(cx);
    }

    fn start_glide(
        &mut self,
        entity: Entity<Self>,
        to: f32,
        duration: Duration,
        ease: Ease,
        close_on_finish: Option<CloseOutcome>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.goal = to;
        if cx.reduce_motion() {
            self.motion = None;
            match close_on_finish {
                Some(CloseOutcome::Keep(u)) => self.finish_keep(u, cx),
                Some(CloseOutcome::Revert(was)) => self.finish_revert(was, to, cx),
                None => self.jump_plain(to, cx),
            }
            window.refresh();
            return;
        }
        self.motion = Some(Motion::Glide {
            from: self.u,
            to,
            started: cx.background_executor().now(),
            duration,
            ease,
            close_on_finish,
        });
        self.schedule_tick(entity, window);
    }

    fn jump_plain(&mut self, target: f32, cx: &mut App) {
        self.motion = None;
        self.horizon = None;
        self.u = target;
        self.goal = target;
        self.drawn_dark = target >= NIGHT_EDGE - 1e-4;
        self.apply_visual(target, self.printed, cx);
    }

    fn move_to_u(&mut self, next_u: f32, window: &mut Window, cx: &mut App) {
        let next_u = next_u.clamp(NOON, DEEP_NIGHT);
        let in_passage = next_u > DAY_EDGE + 1e-4 && next_u < NIGHT_EDGE - 1e-4;

        if cx.reduce_motion() {
            self.horizon = None;
            let snapped = if in_passage {
                if next_u >= self.u {
                    NIGHT_EDGE
                } else {
                    DAY_EDGE
                }
            } else {
                next_u
            };
            self.u = snapped;
            self.drawn_dark = snapped >= NIGHT_EDGE - 1e-4;
            self.apply_visual(snapped, self.printed, cx);
            return;
        }

        if in_passage {
            if self.horizon.is_none() {
                // Capture the page as painted on the side we are leaving, then draw the other side underneath.
                let entering_from_day = !self.drawn_dark;
                let held = window.hold_page();
                self.horizon = Some(HorizonState {
                    held,
                    drawn_dark: entering_from_day,
                    viewport: window.viewport_size(),
                    scale_factor: window.scale_factor(),
                });
                self.drawn_dark = entering_from_day;
                let live_u = if entering_from_day {
                    NIGHT_EDGE
                } else {
                    DAY_EDGE
                };
                self.apply_visual(live_u, self.printed, cx);
            }
            self.u = next_u;
            window.refresh();
            return;
        }

        // Outside the passage: finish any active horizon sweep cleanly.
        let _ = self.horizon.take();
        let target_dark = next_u >= NIGHT_EDGE - 1e-4;
        self.u = next_u;
        self.drawn_dark = target_dark;
        self.apply_visual(next_u, self.printed, cx);
    }

    fn finish_keep(&mut self, target: f32, cx: &mut App) {
        let target = nearest_stop(target);
        self.motion = None;
        self.horizon = None;
        self.u = target;
        self.goal = target;
        self.active_u = Some(target);
        self.was = Some(target);
        self.was_u = target;
        self.drawn_dark = target >= NIGHT_EDGE - 1e-4;
        self.apply_visual(target, 0.0, cx);
        write_saved_lamp(
            SavedLamp {
                u: target,
                theme_signature: self.theme_signature.clone(),
            },
            cx,
        );
    }

    fn finish_revert(&mut self, was: Option<f32>, was_u: f32, cx: &mut App) {
        self.motion = None;
        self.horizon = None;
        self.active_u = was;
        self.u = was_u;
        self.goal = was_u;
        self.drawn_dark = was_u >= NIGHT_EDGE - 1e-4;
        match was {
            Some(saved_u) => self.apply_visual(saved_u, 0.0, cx),
            None => {
                // Restore the exact original user theme and turn lamp picture mapping off.
                let original = if self.drawn_dark {
                    self.themes.night.clone()
                } else {
                    self.themes.day.clone()
                };
                self.set_theme_from_lamp(original, cx);
                lamp_pictures::set_state(None, cx);
                cx.refresh_windows();
            }
        }
    }

    fn apply_visual(&mut self, u: f32, printed: f32, cx: &mut App) {
        let theme = self.themes.theme_at(u);
        self.set_theme_from_lamp(theme, cx);
        let picture_state = self.themes.picture_state(u, printed);
        lamp_pictures::set_state(Some(picture_state), cx);
        cx.refresh_windows();
    }

    fn apply_pictures_only(&mut self, cx: &mut App) {
        let live_u = if let Some(horizon) = &self.horizon {
            if horizon.drawn_dark {
                NIGHT_EDGE
            } else {
                DAY_EDGE
            }
        } else {
            self.u
        };
        let picture_state = self.themes.picture_state(live_u, self.printed);
        lamp_pictures::set_state(Some(picture_state), cx);
        cx.refresh_windows();
    }

    fn set_theme_from_lamp(&mut self, theme: Arc<Theme>, cx: &mut App) {
        self.last_applied_theme = Some(theme.clone());
        if !Arc::ptr_eq(&theme, GlobalTheme::theme(cx)) {
            GlobalTheme::update_theme(cx, theme);
        }
    }

    fn restore_focus(&mut self, window: &mut Window, cx: &mut App) {
        self.focus_handle = None;
        if let Some(previous) = self.previous_focus.take() {
            window.focus(&previous, cx);
        }
    }
}

fn current_theme_signature(cx: &App) -> String {
    let settings = ThemeSettings::get_global(cx);
    format!(
        "{:?}|{:?}|{:?}",
        settings.theme, settings.experimental_theme_overrides, settings.theme_overrides
    )
}

fn read_saved_lamp(cx: &App) -> Option<SavedLamp> {
    let raw = KeyValueStore::global(cx)
        .read_kvp(KVP_KEY)
        .log_err()
        .flatten()?;
    serde_json::from_str(&raw).log_err()
}

fn write_saved_lamp(saved: SavedLamp, cx: &mut App) {
    let Some(json) = serde_json::to_string(&saved).log_err() else {
        return;
    };
    let kvp = KeyValueStore::global(cx);
    db::write_and_log(cx, move || async move {
        kvp.write_kvp(KVP_KEY.to_string(), json).await
    });
}

fn delete_saved_lamp(cx: &mut App) {
    let kvp = KeyValueStore::global(cx);
    db::write_and_log(cx, move || async move {
        kvp.delete_kvp(KVP_KEY.to_string()).await
    });
}
