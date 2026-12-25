//! Values on their way. Each goes from where it is now, so that the next key
//! can turn any of them round.

use std::time::{Duration, Instant};

/// Less than this of a thing is not seen, so another can take its place.
pub const UNSEEN: f32 = 0.04;

#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f32,
    to: f32,
    begins: Instant,
    lasts: Duration,
    /// At one pace, for what makes its own way out of it.
    is_even: bool,
}

impl Tween {
    pub fn still(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            begins: now,
            lasts: Duration::ZERO,
            is_even: false,
        }
    }

    pub fn at(&self, now: Instant) -> f32 {
        let gone = now.saturating_duration_since(self.begins);
        if gone >= self.lasts && now >= self.begins {
            return self.to;
        }
        let gone = gone.as_secs_f32() / self.lasts.as_secs_f32().max(f32::EPSILON);
        let way = if self.is_even {
            gone
        } else {
            part(gone, 0., 1.)
        };
        self.from + (self.to - self.from) * way
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    /// Does nothing when it is on its way there already.
    pub fn go(&mut self, to: f32, begins: Instant, lasts: Duration, now: Instant) {
        if self.to != to {
            *self = Self {
                from: self.at(now),
                to,
                begins,
                lasts,
                is_even: false,
            };
        }
    }

    pub fn go_evenly(&mut self, to: f32, lasts: Duration, now: Instant) {
        self.go(to, now, lasts, now);
        self.is_even = true;
    }

    pub fn begins(&self) -> Instant {
        self.begins
    }

    pub fn ends(&self) -> Instant {
        self.begins + self.lasts
    }

    pub fn moves(&self, now: Instant) -> bool {
        self.from != self.to && now < self.ends()
    }
}

/// The part of `whole` between `from` and `to`, as 0 to 1, gently at its end.
pub fn part(whole: f32, from: f32, to: f32) -> f32 {
    let rest = 1. - ((whole - from) / (to - from)).clamp(0., 1.);
    1. - rest * rest * rest
}
