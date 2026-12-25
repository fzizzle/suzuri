//! Values on their way. Each goes from where it is now, so that the next key
//! can turn any of them round.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Tween {
    from: f32,
    to: f32,
    begins: Instant,
    lasts: Duration,
}

impl Tween {
    pub fn still(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            begins: now,
            lasts: Duration::ZERO,
        }
    }

    pub fn at(&self, now: Instant) -> f32 {
        let gone = now.saturating_duration_since(self.begins);
        if gone >= self.lasts && now >= self.begins {
            return self.to;
        }
        let gone = gone.as_secs_f32() / self.lasts.as_secs_f32().max(f32::EPSILON);
        self.from + (self.to - self.from) * gently(gone)
    }

    /// Does nothing when it is on its way there already.
    pub fn go(&mut self, to: f32, begins: Instant, lasts: Duration, now: Instant) {
        if self.to != to {
            *self = Self {
                from: self.at(now),
                to,
                begins,
                lasts,
            };
        }
    }

    pub fn moves(&self, now: Instant) -> bool {
        self.from != self.to && now < self.begins + self.lasts
    }
}

/// From 0 to 1, slower at the end.
pub(crate) fn gently(part: f32) -> f32 {
    let rest = 1. - part.clamp(0., 1.);
    1. - rest * rest * rest
}
