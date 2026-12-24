//! A diagram that plays: from where it stands to its last setting, back to the
//! first and so on, until someone stops it.
//!
//! It is moved while it is painted, by the time that has passed since the last
//! time. So one that is not painted, or waits for its window, costs nothing and
//! goes on later from where it was.

use std::time::{Duration, Instant};

use gpui::{Context, Subscription, Task, Window};

use super::{
    diagram::Diagram,
    speed::Speed,
    view::{DiagramView, GLIDE, Motion, last_setting},
};

/// One way through all settings, in seconds.
const ONE_WAY: f32 = 6.;
/// With fewer settings than this the time depends on how many there are.
const MANY_SETTINGS: usize = 30;
const FOR_EACH_SETTING: f32 = 0.2;
const SHORTEST_WAY: f32 = 2.;
const REST_AT_THE_ENDS: f32 = 0.3;
/// The screen may stop asking for frames without saying so, for instance while
/// something covers the window. That is not time in which it played.
const LONGEST_GAP: f32 = 0.25;

pub(super) struct Playing {
    /// Its line asked for it, and not the reader.
    pub(super) is_by_itself: bool,
    /// In settings, also between two when only real ones are shown.
    position: f32,
    is_onward: bool,
    /// Seconds left before it turns around.
    rest: f32,
    /// Since it was last moved.
    speed: Speed,
    /// When it was last moved, unless it waits.
    moved_at: Option<Instant>,
    /// For how many seconds from then nothing changes.
    still_for: f32,
    next_change: Option<Task<()>>,
    _activation: Subscription,
}

impl Playing {
    fn new(
        position: f32,
        diagram: &Diagram,
        speed: Speed,
        is_by_itself: bool,
        activation: Subscription,
    ) -> Self {
        Self {
            is_by_itself,
            position,
            is_onward: position < last_setting(diagram),
            rest: 0.,
            speed,
            moved_at: None,
            still_for: 0.,
            next_change: None,
            _activation: activation,
        }
    }

    pub(super) fn wait(&mut self) {
        self.moved_at = None;
        self.still_for = 0.;
        self.next_change = None;
    }

    /// Where to go on in a page that was read again and is now at `setting`.
    pub(super) fn settle(&mut self, setting: usize) -> f32 {
        if (self.position - setting as f32).abs() > 0.5 {
            self.position = setting as f32;
        }
        self.position
    }

    fn advance(&mut self, now: Instant, diagram: &Diagram) {
        let last = last_setting(diagram);
        let pace = self.pace(diagram);
        let mut left = self.moved_at.replace(now).map_or(0., |before| {
            let gap = now.duration_since(before).as_secs_f32();
            gap.min(self.still_for + LONGEST_GAP)
        });
        while left > 0. {
            if self.rest > 0. {
                let rested = left.min(self.rest);
                self.rest -= rested;
                left -= rested;
                continue;
            }
            let time_to_end = self.way_to_end(last) / pace;
            if left < time_to_end {
                let way = pace * left;
                self.position += if self.is_onward { way } else { -way };
                return;
            }
            left -= time_to_end;
            self.position = if self.is_onward { last } else { 0. };
            self.is_onward = !self.is_onward;
            self.rest = REST_AT_THE_ENDS;
        }
    }

    fn way_to_end(&self, last: f32) -> f32 {
        let way = if self.is_onward {
            last - self.position
        } else {
            self.position
        };
        way.max(0.)
    }

    /// Seconds until something is to be seen, if that is not the next frame.
    fn time_to_change(&self, diagram: &Diagram, only_real_settings: bool) -> Option<f32> {
        if self.rest > 0. {
            return Some(self.rest);
        }
        only_real_settings.then(|| {
            let shown = diagram.nearest(self.position) as f32;
            let to_next = if self.is_onward {
                shown + 0.5 - self.position
            } else {
                self.position - (shown - 0.5)
            };
            let way = to_next.min(self.way_to_end(last_setting(diagram)));
            // Right between two settings it is still on the one it came from.
            way.max(0.) / self.pace(diagram) + 0.001
        })
    }

    /// In settings for each second.
    fn pace(&self, diagram: &Diagram) -> f32 {
        ordinary_pace(diagram) * self.speed.factor()
    }
}

fn ordinary_pace(diagram: &Diagram) -> f32 {
    let count = diagram.setting_count();
    let one_way = if count < MANY_SETTINGS {
        (FOR_EACH_SETTING * count as f32).max(SHORTEST_WAY)
    } else {
        ONE_WAY
    };
    // There is always some way to go, or nothing would ever play.
    last_setting(diagram).max(1.) / one_way
}

impl DiagramView {
    pub(super) fn toggle_playing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.playing.is_some() {
            self.take_by_hand(cx);
            return;
        }
        self.start_playing(false, window, cx);
        if self.playing.is_none() {
            return;
        }
        let others = self
            .diagrams
            .update(cx, |diagrams, _| diagrams.all_views())
            // The note is being closed.
            .unwrap_or_default();
        let this = cx.entity();
        for other in others.iter().filter(|other| **other != this) {
            other.update(cx, |other, cx| other.stop_playing(cx));
        }
    }

    pub(super) fn start_playing(
        &mut self,
        is_by_itself: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(diagram) = self.diagram(cx).cloned() else {
            return;
        };
        if diagram.setting_count() < 2 {
            return;
        }
        let activation = cx.observe_window_activation(window, |_, _, cx| cx.notify());
        self.playing = Some(Playing::new(
            self.position(cx),
            &diagram,
            self.speed(cx),
            is_by_itself,
            activation,
        ));
        // Or it would play under a hand that still holds it and moves nothing.
        self.drag = None;
        cx.notify();
    }

    /// Has it come to rest on the nearest setting, if it plays.
    pub(super) fn stop_playing(&mut self, cx: &mut Context<Self>) {
        if self.playing.take().is_none() {
            return;
        }
        cx.notify();
        if let Some(diagram) = self.diagram(cx) {
            self.glide_to(self.setting(diagram), GLIDE, cx);
        }
    }

    /// Moves to where it is by now and sees to it that it is painted again when
    /// that has changed. Unseen, or in a window nobody works in, it waits.
    pub(super) fn play_on(
        &mut self,
        diagram: &Diagram,
        is_seen: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let speed = self.speed(cx);
        let Some(playing) = &mut self.playing else {
            return;
        };
        if !is_seen || !window.is_window_active() {
            playing.wait();
            return;
        }
        let now = cx.background_executor().now();
        let only_real_settings = cx.reduce_motion();
        playing.advance(now, diagram);
        playing.speed = speed;
        let setting = diagram.nearest(playing.position);
        let position = if only_real_settings {
            setting as f32
        } else {
            playing.position
        };
        let time_to_change = playing.time_to_change(diagram, only_real_settings);
        playing.still_for = time_to_change.unwrap_or(0.);
        playing.next_change = time_to_change.map(|seconds| {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs_f32(seconds))
                    .await;
                // It fails if the note was closed.
                this.update(cx, |_, cx| cx.notify()).ok();
            })
        });
        if playing.next_change.is_none() {
            window.request_animation_frame();
        }
        self.choose(setting, diagram);
        self.motion = Motion::resting(position, now);
    }
}

#[cfg(test)]
impl DiagramView {
    pub(crate) fn is_playing(&self) -> bool {
        self.playing.is_some()
    }
}
