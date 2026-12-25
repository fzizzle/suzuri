//! Something that moves from one number to another, quickly at first.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct Glide {
    from: f32,
    to: f32,
    start: Instant,
    lasts: Duration,
}

impl Glide {
    pub fn at(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            start: now,
            lasts: Duration::ZERO,
        }
    }

    /// Goes on from where it is. `lasts` is zero for those who want no motion.
    pub fn go(&mut self, to: f32, now: Instant, lasts: Duration) {
        self.go_after(Duration::ZERO, to, now, lasts);
    }

    pub fn go_after(&mut self, wait: Duration, to: f32, now: Instant, lasts: Duration) {
        *self = Self {
            from: self.value(now),
            to,
            start: now
                + if lasts.is_zero() {
                    Duration::ZERO
                } else {
                    wait
                },
            lasts,
        };
    }

    /// It gets to another place in the same time.
    pub fn turn_to(&mut self, to: f32) {
        self.to = to;
    }

    pub fn goal(&self) -> f32 {
        self.to
    }

    pub fn value(&self, now: Instant) -> f32 {
        if self.is_over(now) {
            return self.to;
        }
        let passed = now.saturating_duration_since(self.start).as_secs_f32();
        let left = 1. - passed / self.lasts.as_secs_f32();
        self.from + (self.to - self.from) * (1. - left.powi(4))
    }

    pub fn is_over(&self, now: Instant) -> bool {
        now >= self.start + self.lasts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_glide_starts_quickly_and_turns_round_where_it_is() {
        let start = Instant::now();
        let second = Duration::from_secs(1);
        let mut glide = Glide::at(0., start);
        glide.go(100., start, second);
        assert_eq!(glide.value(start), 0.);
        let half = start + second / 2;
        assert!(glide.value(half) > 90.);
        let before = glide.value(half);
        glide.go(0., half, second);
        assert_eq!(glide.value(half), before);
        assert_eq!(glide.value(half + second), 0.);
        assert!(glide.is_over(half + second));
        glide.go(50., half, Duration::ZERO);
        assert_eq!(glide.value(half), 50.);
    }
}
