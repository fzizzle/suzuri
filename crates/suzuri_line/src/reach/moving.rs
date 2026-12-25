//! What comes beside a line and goes again, each at its own pace. Everything can turn round where
//! it is.

use std::time::{Duration, Instant};

use super::within::Thing;

/// How long each takes to come. It goes a little faster.
const ASIDE: f32 = 0.42;
const PAGE: f32 = 0.34;
const QUESTION: f32 = 0.32;
/// The note begins to make room before the first page comes into it.
const BEFORE_PAGE: f32 = 0.1;

/// From 0 to 1 and back, at a steady pace.
#[derive(Clone, Copy, Debug)]
struct Way {
    from: f32,
    to: f32,
    start: Instant,
    /// For the whole way, in seconds. 0 for those who want no motion.
    lasts: f32,
}

impl Way {
    fn at(&self, now: Instant) -> f32 {
        if self.lasts <= 0. {
            return self.to;
        }
        let gone = now.saturating_duration_since(self.start).as_secs_f32() / self.lasts;
        if self.to > self.from {
            (self.from + gone).min(self.to)
        } else {
            (self.from - gone).max(self.to)
        }
    }

    fn go(&mut self, to: f32, wait: f32, lasts: f32, now: Instant) {
        let from = self.at(now);
        if self.to == to && lasts > 0. {
            return;
        }
        *self = Self {
            from,
            to,
            start: now + Duration::from_secs_f32(if from == to { 0. } else { wait }),
            lasts,
        };
    }

    fn end(&self) -> Instant {
        self.start + Duration::from_secs_f32(self.lasts * (self.to - self.from).abs())
    }
}

/// How far everything is, from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shares {
    /// The note to its narrow place.
    pub aside: f32,
    pub question: f32,
    pub book: f32,
    pub sheet: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Moves {
    aside: Way,
    question: Way,
    book: Way,
    sheet: Way,
}

impl Moves {
    pub fn new(now: Instant) -> Self {
        let nowhere = Way {
            from: 0.,
            to: 0.,
            start: now,
            lasts: 0.,
        };
        Self {
            aside: nowhere,
            question: nowhere,
            book: nowhere,
            sheet: nowhere,
        }
    }

    pub fn at(&self, now: Instant) -> Shares {
        Shares {
            aside: self.aside.at(now),
            question: self.question.at(now),
            book: self.book.at(now),
            sheet: self.sheet.at(now),
        }
    }

    /// When all of it is where it goes to.
    pub fn end(&self) -> Instant {
        let ways = [self.aside, self.question, self.book, self.sheet];
        ways.iter()
            .map(Way::end)
            .fold(self.aside.start, Instant::max)
    }

    pub fn show(&mut self, thing: Option<Thing>, is_still: bool, now: Instant) {
        let pace = |lasts: f32| if is_still { 0. } else { lasts };
        let is_page = matches!(thing, Some(Thing::Book | Thing::Sheet));
        let is_first = self.book.at(now) == 0. && self.sheet.at(now) == 0.;
        if is_page {
            self.aside.go(1., 0., pace(ASIDE), now);
        } else {
            self.aside.go(0., 0., pace(ASIDE / 1.2), now);
        }
        match thing {
            Some(Thing::Question) => self.question.go(1., 0., pace(QUESTION), now),
            Some(_) => self.question.go(0., 0., pace(QUESTION / 3.), now),
            None => self.question.go(0., 0., pace(QUESTION / 1.6), now),
        }
        for (own, way) in [
            (Thing::Book, &mut self.book),
            (Thing::Sheet, &mut self.sheet),
        ] {
            if thing == Some(own) {
                way.go(
                    1.,
                    if is_first { pace(BEFORE_PAGE) } else { 0. },
                    pace(PAGE),
                    now,
                );
            } else if own == Thing::Book && thing == Some(Thing::Sheet) {
                // It lies there until the sheet is over it.
                way.go(0., pace(PAGE), pace(PAGE / 3.), now);
            } else {
                way.go(0., 0., pace(PAGE / 1.3), now);
            }
        }
    }
}

/// How far a part of a way is, that begins and ends somewhere on it.
pub fn part(share: f32, begins: f32, ends: f32) -> f32 {
    ((share - begins) / (ends - begins)).clamp(0., 1.)
}

/// Quickly at first.
pub fn soft(share: f32) -> f32 {
    1. - (1. - share).powi(4)
}

/// Slowly at first and at the end.
pub fn both(share: f32) -> f32 {
    if share < 0.5 {
        4. * share.powi(3)
    } else {
        1. - (2. - 2. * share).powi(3) / 2.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_page_comes_and_goes_back_from_where_it_is() {
        let start = Instant::now();
        let after = |milliseconds: u64| start + Duration::from_millis(milliseconds);
        let mut moves = Moves::new(start);
        assert_eq!(moves.at(start), Shares::default());
        moves.show(Some(Thing::Book), false, start);
        assert_eq!(moves.at(start), Shares::default());
        let early = moves.at(after(90));
        assert!(early.aside > 0.2 && early.book == 0., "{early:?}");
        let end = moves.end();
        assert!(after(439) < end && end < after(441));
        let there = moves.at(end);
        assert_eq!((there.aside, there.book), (1., 1.));

        // Halfway it turns round without a jump, and is gone sooner than it came.
        let half = after(250);
        let before = moves.at(half);
        moves.show(None, false, half);
        let turned = moves.at(half);
        assert!((turned.aside - before.aside).abs() < 1e-4);
        assert!((turned.book - before.book).abs() < 1e-4);
        assert!(moves.end() < after(500));
        assert_eq!(moves.at(moves.end()), Shares::default());
    }

    #[test]
    fn test_the_book_lies_there_until_the_sheet_is_over_it() {
        let start = Instant::now();
        let mut moves = Moves::new(start);
        moves.show(Some(Thing::Book), true, start);
        assert_eq!(moves.at(start).book, 1.);
        assert_eq!(moves.end(), start);
        moves.show(Some(Thing::Sheet), false, start);
        let there = start + Duration::from_secs_f32(PAGE);
        let shares = moves.at(there);
        assert!(shares.book > 0.99 && shares.sheet > 0.99, "{shares:?}");
        assert_eq!(moves.at(moves.end()).book, 0.);
        assert_eq!(moves.at(moves.end()).aside, 1.);
        // Without motion everything is there at once.
        moves.show(None, true, there);
        assert_eq!(moves.at(there), Shares::default());
    }
}
