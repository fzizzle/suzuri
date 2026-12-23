//! The line beside whatever the student and Claude are looking at. It bends
//! while the microphone hears something, and is still otherwise.

use std::time::{Duration, Instant};

use gpui::{Bounds, Hsla, LineCap, PathBuilder, PathStyle, Pixels, Point, StrokeOptions, Window};
use gpui::{point, px};
use markdown_live_preview::ThingKind;
use util::ResultExt as _;

use crate::timings::{LINE_APPEARS, LINE_LEAVES, LINE_MOVES, THINKING_PASS, THINKING_PASSES};

const WIDTH: Pixels = px(2.25);
/// Shows that something is heard when nothing may move.
const HEARING_WIDTH: Pixels = px(3.5);

const GAP: Pixels = px(16.);
const NARROW_GAP: Pixels = px(10.);
/// With less room than this beside the thing, the line keeps closer to it.
const NARROW_ROOM: Pixels = px(24.);
/// What stays free between the line and the edge, or the thing.
const CLEARANCE: Pixels = px(1.);

const MOST_BEND: Pixels = px(9.);
const MOST_BEND_NARROW: Pixels = px(5.);
const MOST_BEND_FLAT: Pixels = px(11.);
const MOST_BEND_OF_LENGTH: f32 = 0.16;

/// How much of the way to the microphone's level is gone at each step.
const LEVEL_STEP: f32 = 0.35;
const LEAST_LEVEL: f32 = 0.01;

const THINKING_OPACITY: f32 = 0.32;
const BRIGHT_LENGTH: Pixels = px(16.);
const BRIGHT_LENGTH_FLAT: Pixels = px(46.);
const MOST_BRIGHT_OF_LENGTH: f32 = 0.4;

const DASHES: [Pixels; 2] = [px(5.), px(8.)];

/// What the line says about the talk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineLook {
    Listening,
    Hearing,
    Thinking,
    Speaking,
    CannotHear,
}

/// Where the line lies when it is at rest, in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinePlace {
    /// The upper end, or the left one of a line that lies flat.
    pub start: Point<Pixels>,
    pub end: Point<Pixels>,
    /// How far an upright line may bend, below zero to the left.
    pub most_bend: Pixels,
}

impl LinePlace {
    /// Upright, to the left of a thing drawn at `bounds`, with `room` between
    /// the thing and the edge of the text area. Nothing is seen left of `edge`.
    pub fn beside(bounds: Bounds<Pixels>, kind: ThingKind, room: Pixels, edge: Pixels) -> Self {
        let is_narrow = room < NARROW_ROOM;
        let (gap, most_bend) = if is_narrow {
            (NARROW_GAP, MOST_BEND_NARROW)
        } else {
            (GAP, MOST_BEND)
        };
        let inset = match kind {
            ThingKind::Formula | ThingKind::FormulaRow { .. } => px(4.),
            ThingKind::Picture => px(0.),
            ThingKind::Text | ThingKind::Heading | ThingKind::Table | ThingKind::Other => px(5.),
        };
        // Scrolling can leave a sliver of the thing.
        let inset = inset.min(bounds.size.height / 4.);
        let half_width = WIDTH / 2.;
        // Without a gutter the text begins closer to the edge than the gap. The
        // line does not come back over a thing that is itself scrolled past it.
        let closest_to_edge = (edge + half_width + CLEARANCE).min(bounds.left() - WIDTH);
        let x = (bounds.left() - gap).max(closest_to_edge);
        let room_left = x - half_width - edge;
        let room_right = bounds.left() - x - half_width - CLEARANCE;
        let most_bend = if room_left >= most_bend.min(room_right) {
            -most_bend.min(room_left)
        } else {
            most_bend.min(room_right)
        };
        Self {
            start: point(x, bounds.top() + inset),
            end: point(x, bounds.bottom() - inset),
            most_bend,
        }
    }
}

/// What to paint now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineDrawing {
    pub start: Point<Pixels>,
    /// Of the quadratic curve from `start` to `end`.
    pub control: Point<Pixels>,
    pub end: Point<Pixels>,
    pub width: Pixels,
    pub opacity: f32,
    pub is_broken: bool,
    /// The part of the curve that is not dimmed, from and to these shares of it.
    pub bright: Option<(f32, f32)>,
}

impl LineDrawing {
    pub fn paint(&self, color: Hsla, window: &mut Window) {
        self.stroke(0., 1., color.opacity(self.opacity), window);
        if let Some((from, to)) = self.bright {
            self.stroke(from, to, color, window);
        }
    }

    fn stroke(&self, from: f32, to: f32, color: Hsla, window: &mut Window) {
        let mut path =
            PathBuilder::stroke(self.width).with_style(PathStyle::Stroke(StrokeOptions {
                line_width: self.width.into(),
                line_cap: LineCap::Round,
                ..StrokeOptions::default()
            }));
        if self.is_broken {
            path = path.dash_array(&DASHES);
        }
        path.move_to(self.blend(from, from));
        path.curve_to(self.blend(to, to), self.blend(from, to));
        // A line that has just begun to grow has no length and no outline.
        if let Some(path) = path.build().log_err() {
            window.paint_path(path, color);
        }
    }

    /// A point of the curve when both shares are the same, else what bends the
    /// part of the curve between them.
    fn blend(&self, first: f32, second: f32) -> Point<Pixels> {
        self.start * ((1. - first) * (1. - second))
            + self.control * (first * (1. - second) + second * (1. - first))
            + self.end * (first * second)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    Nowhere,
    At(LinePlace),
    /// The thing it lies beside is scrolled away.
    OutOfSight,
    Leaving(LinePlace),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Ends {
    start: Point<Pixels>,
    end: Point<Pixels>,
    opacity: f32,
}

/// On its way from where it was.
#[derive(Clone, Copy, Debug)]
struct Motion {
    /// `None` when it was not there and grows.
    from: Option<Ends>,
    since: Instant,
    takes: Duration,
}

/// The line without a window: it is told where to lie and what the microphone
/// hears, and says what to paint.
#[derive(Debug)]
pub struct Line {
    look: Option<LineLook>,
    thinking_since: Option<Instant>,
    spot: Spot,
    motion: Option<Motion>,
    level: f32,
    shown_level: f32,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            look: None,
            thinking_since: None,
            spot: Spot::Nowhere,
            motion: None,
            level: 0.,
            shown_level: 0.,
        }
    }
}

impl Line {
    pub fn look(&self) -> Option<LineLook> {
        self.look
    }

    /// Without a look the line leaves.
    pub fn set_look(&mut self, look: Option<LineLook>, now: Instant) {
        if self.look == look {
            return;
        }
        self.look = look;
        self.thinking_since = (look == Some(LineLook::Thinking)).then_some(now);
        match look {
            None => self.leave(now),
            Some(LineLook::CannotHear) => self.level = 0.,
            Some(_) => {}
        }
    }

    /// The thing it lies beside is drawn here in this frame, or is out of sight
    /// with `None`. The line goes along with it at once, and travels only to
    /// another thing.
    pub fn lie_at(&mut self, place: Option<LinePlace>, is_another_thing: bool, now: Instant) {
        let Some(place) = place else {
            self.spot = Spot::OutOfSight;
            self.motion = None;
            return;
        };
        if is_another_thing || matches!(self.spot, Spot::Nowhere | Spot::Leaving(_)) {
            let from = self.ends(now);
            self.motion = Some(Motion {
                from,
                since: now,
                takes: if from.is_some() {
                    LINE_MOVES
                } else {
                    LINE_APPEARS
                },
            });
        }
        self.spot = Spot::At(place);
    }

    fn leave(&mut self, now: Instant) {
        let from = self.ends(now);
        self.level = 0.;
        self.shown_level = 0.;
        match (self.spot, from) {
            (Spot::At(place), Some(_)) => {
                self.spot = Spot::Leaving(place);
                self.motion = Some(Motion {
                    from,
                    since: now,
                    takes: LINE_LEAVES,
                });
            }
            (Spot::Leaving(_), _) => {}
            _ => {
                self.spot = Spot::Nowhere;
                self.motion = None;
            }
        }
    }

    /// Takes it off the page at once. The look stays, for the page it comes
    /// back on.
    pub fn forget_page(&mut self) {
        *self = Self {
            look: self.look,
            thinking_since: self.thinking_since,
            ..Self::default()
        };
    }

    /// What the microphone hears, from 0 to 1.
    pub fn set_level(&mut self, level: f32) {
        let can_hear = !matches!(self.look, None | Some(LineLook::CannotHear));
        self.level = if can_hear { level.clamp(0., 1.) } else { 0. };
    }

    /// Whether the line has to be moved along with the level.
    pub fn follows_level(&self) -> bool {
        self.level >= LEAST_LEVEL || self.shown_level > 0.
    }

    /// Goes a part of the way to the level.
    pub fn step_level(&mut self) {
        self.shown_level += (self.level - self.shown_level) * LEVEL_STEP;
        if self.shown_level < LEAST_LEVEL {
            self.shown_level = 0.;
        }
    }

    fn ends(&self, now: Instant) -> Option<Ends> {
        let (goal, grows_from) = match self.spot {
            Spot::Nowhere | Spot::OutOfSight => return None,
            Spot::At(LinePlace { start, end, .. }) => {
                let goal = Ends {
                    start,
                    end,
                    opacity: 1.,
                };
                (goal, Ends { end: start, ..goal })
            }
            Spot::Leaving(LinePlace { start, end, .. }) => {
                let middle = (start + end) * 0.5;
                let goal = Ends {
                    start: middle,
                    end: middle,
                    opacity: 0.,
                };
                (goal, goal)
            }
        };
        let Some(motion) = self.motion.filter(|motion| !motion.is_over(now)) else {
            return matches!(self.spot, Spot::At(_)).then_some(goal);
        };
        let from = motion.from.unwrap_or(grows_from);
        let done = ease_out(motion.done(now));
        Some(Ends {
            start: from.start + (goal.start - from.start) * done,
            end: from.end + (goal.end - from.end) * done,
            opacity: from.opacity + (goal.opacity - from.opacity) * done,
        })
    }

    pub fn at(&self, now: Instant, reduce_motion: bool) -> Option<LineDrawing> {
        let place = match self.spot {
            Spot::At(place) => place,
            Spot::Leaving(place) if !reduce_motion => place,
            _ => return None,
        };
        let ends = if reduce_motion {
            Ends {
                start: place.start,
                end: place.end,
                opacity: 1.,
            }
        } else {
            self.ends(now)?
        };
        let across = ends.end - ends.start;
        let length = across.x.as_f32().hypot(across.y.as_f32());
        let is_flat = across.x.abs() > across.y.abs();

        let most_bend = if is_flat {
            MOST_BEND_FLAT
        } else {
            place.most_bend
        };
        let level = if reduce_motion { 0. } else { self.shown_level };
        let most_of_length = px(length * MOST_BEND_OF_LENGTH);
        let bend = (most_bend * level).clamp(-most_of_length, most_of_length);
        // The curve gets half as far as the point that bends it.
        let aside = if is_flat {
            point(px(0.), bend * 2.)
        } else {
            point(bend * 2., px(0.))
        };
        let control = (ends.start + ends.end) * 0.5 + aside;

        let hears = self.look == Some(LineLook::Hearing);
        let is_thinking = self.look == Some(LineLook::Thinking);
        Some(LineDrawing {
            start: ends.start,
            control,
            end: ends.end,
            width: if reduce_motion && hears {
                HEARING_WIDTH
            } else {
                WIDTH
            },
            opacity: ends.opacity * if is_thinking { THINKING_OPACITY } else { 1. },
            is_broken: self.look == Some(LineLook::CannotHear),
            bright: self.pass(now, reduce_motion).map(|pass| {
                let most = if is_flat {
                    BRIGHT_LENGTH_FLAT
                } else {
                    BRIGHT_LENGTH
                };
                let share = (most.as_f32() / length.max(1.)).min(MOST_BRIGHT_OF_LENGTH);
                let from = ease_in_out(pass) * (1. - share);
                (from, from + share)
            }),
        })
    }

    /// How far the bright piece is on its way along the line. With reduced
    /// motion it stands in the middle.
    fn pass(&self, now: Instant, reduce_motion: bool) -> Option<f32> {
        let since = self.thinking_since?;
        if reduce_motion {
            return Some(0.5);
        }
        let passes =
            now.saturating_duration_since(since).as_secs_f32() / THINKING_PASS.as_secs_f32();
        (passes < THINKING_PASSES as f32).then(|| passes.fract())
    }

    /// Whether it looks different in the next frame, whatever the microphone
    /// hears.
    pub fn needs_frame(&self, now: Instant, reduce_motion: bool) -> bool {
        if reduce_motion || matches!(self.spot, Spot::Nowhere | Spot::OutOfSight) {
            return false;
        }
        let is_on_its_way = self.motion.is_some_and(|motion| !motion.is_over(now));
        is_on_its_way || self.pass(now, reduce_motion).is_some()
    }
}

impl Motion {
    fn done(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.since);
        elapsed.as_secs_f32() / self.takes.as_secs_f32()
    }

    fn is_over(&self, now: Instant) -> bool {
        self.done(now) >= 1.
    }
}

fn ease_out(done: f32) -> f32 {
    1. - (1. - done).powi(3)
}

fn ease_in_out(done: f32) -> f32 {
    if done < 0.5 {
        2. * done * done
    } else {
        1. - 2. * (1. - done).powi(2)
    }
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;

    const PARAGRAPH: Bounds<Pixels> = Bounds {
        origin: Point {
            x: px(100.),
            y: px(200.),
        },
        size: gpui::Size {
            width: px(400.),
            height: px(60.),
        },
    };
    const ROOM: Pixels = px(80.);
    const EDGE: Pixels = px(0.);

    fn upright(top: f32) -> LinePlace {
        LinePlace {
            start: point(px(84.), px(top)),
            end: point(px(84.), px(top + 100.)),
            most_bend: -MOST_BEND,
        }
    }

    /// At rest beside the first thing, with this look.
    fn line(look: LineLook, now: Instant) -> Line {
        let mut line = Line::default();
        line.set_look(Some(look), now);
        line.lie_at(Some(upright(200.)), true, now - LINE_APPEARS);
        line
    }

    fn hearing(place: LinePlace, now: Instant) -> LineDrawing {
        let mut line = line(LineLook::Hearing, now);
        line.lie_at(Some(place), false, now);
        line.set_level(1.);
        for _ in 0..50 {
            line.step_level();
        }
        line.at(now, false).expect("it is on the page")
    }

    fn drawn(line: &Line, now: Instant) -> LineDrawing {
        line.at(now, false).expect("it is on the page")
    }

    /// How far the middle of the line is from where a straight one has it.
    fn bend(line: &LineDrawing) -> Point<Pixels> {
        line.blend(0.5, 0.5) - (line.start + line.end) * 0.5
    }

    #[track_caller]
    fn assert_near(value: Pixels, expected: f32) {
        assert!(
            (value - px(expected)).abs() < px(0.05),
            "{value} for {expected}"
        );
    }

    fn after(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    #[test]
    fn a_paragraph_line_stands_sixteen_left_and_five_in() {
        for kind in [ThingKind::Text, ThingKind::Heading] {
            let place = LinePlace::beside(PARAGRAPH, kind, ROOM, EDGE);
            assert_eq!(place.start, point(px(84.), px(205.)));
            assert_eq!(place.end, point(px(84.), px(255.)));
        }
        let place = LinePlace::beside(PARAGRAPH, ThingKind::Picture, ROOM, EDGE);
        assert_eq!(place.start, point(px(84.), px(200.)));
        assert_eq!(place.end, point(px(84.), px(260.)));
    }

    #[test]
    fn a_formula_line_is_four_in() {
        for kind in [ThingKind::Formula, ThingKind::FormulaRow { index: 1 }] {
            let place = LinePlace::beside(PARAGRAPH, kind, ROOM, EDGE);
            assert_eq!(place.start, point(px(84.), px(204.)));
            assert_eq!(place.end, point(px(84.), px(256.)));
        }
    }

    #[test]
    fn the_ends_do_not_cross_beside_a_sliver() {
        let sliver = Bounds::new(PARAGRAPH.origin, size(px(400.), px(4.)));
        let place = LinePlace::beside(sliver, ThingKind::Text, ROOM, EDGE);
        assert!(place.start.y < place.end.y);
    }

    #[test]
    fn a_narrow_margin_uses_ten_and_bends_five_at_most() {
        let now = Instant::now();
        let place = LinePlace::beside(PARAGRAPH, ThingKind::Text, px(23.), EDGE);
        assert_eq!(place.start.x, px(90.));
        assert_near(bend(&hearing(place, now)).x, -5.);
        let place = LinePlace::beside(PARAGRAPH, ThingKind::Text, px(24.), EDGE);
        assert_eq!(place.start.x, px(84.));
    }

    #[test]
    fn a_line_without_a_margin_stays_in_sight_and_clear_of_the_text() {
        let now = Instant::now();
        let edge = PARAGRAPH.left() - px(8.);
        let place = LinePlace::beside(PARAGRAPH, ThingKind::Text, px(8.), edge);
        assert!(place.start.x - WIDTH / 2. >= edge);
        let bent = bend(&hearing(place, now)).x;
        assert!(bent > px(3.), "{bent} can be seen");
        assert!(place.start.x + bent + WIDTH / 2. < PARAGRAPH.left());
    }

    #[test]
    fn a_line_beside_what_is_scrolled_past_the_edge_is_not_seen() {
        let edge = PARAGRAPH.left() + px(30.);
        let place = LinePlace::beside(PARAGRAPH, ThingKind::Formula, px(-30.), edge);
        assert!(place.start.x < PARAGRAPH.left());
    }

    #[test]
    fn the_bend_is_at_most_sixteen_percent_of_the_length() {
        let now = Instant::now();
        let mut place = upright(200.);
        let bent = bend(&hearing(place, now));
        assert_near(bent.x, -9.);
        assert_near(bent.y, 0.);
        place.end.y = place.start.y + px(25.);
        assert_near(bend(&hearing(place, now)).x, -4.);
    }

    #[test]
    fn a_flat_line_sags() {
        let now = Instant::now();
        let place = LinePlace {
            start: point(px(100.), px(300.)),
            end: point(px(500.), px(300.)),
            most_bend: -MOST_BEND,
        };
        let bent = bend(&hearing(place, now));
        assert_near(bent.x, 0.);
        assert_near(bent.y, 11.);
    }

    #[test]
    fn the_level_settles_to_exactly_zero() {
        let now = Instant::now();
        let mut line = line(LineLook::Hearing, now);
        assert!(!line.follows_level());
        line.set_level(1.);
        assert!(line.follows_level());
        line.step_level();
        assert_near(bend(&drawn(&line, now)).x, -9. * 0.35);
        line.set_level(0.);
        let mut steps = 0;
        while line.follows_level() {
            line.step_level();
            steps += 1;
            assert!(steps < 30, "it never settles");
        }
        assert_eq!(bend(&drawn(&line, now)), Point::default());
    }

    #[test]
    fn a_line_that_cannot_hear_is_broken_and_straight() {
        let now = Instant::now();
        let mut line = line(LineLook::CannotHear, now);
        line.set_level(1.);
        assert!(!line.follows_level());
        assert!(drawn(&line, now).is_broken);
    }

    #[test]
    fn it_grows_from_its_top() {
        let now = Instant::now();
        let mut line = Line::default();
        line.set_look(Some(LineLook::Listening), now);
        line.lie_at(Some(upright(200.)), true, now);
        let first = drawn(&line, now);
        assert_eq!(
            (first.start, first.end),
            (upright(200.).start, upright(200.).start)
        );
        let half = drawn(&line, now + LINE_APPEARS / 2);
        assert_near(half.end.y, 287.5);
        assert!(line.needs_frame(now + LINE_APPEARS / 2, false));
        assert_eq!(drawn(&line, now + LINE_APPEARS).end, upright(200.).end);
        assert!(!line.needs_frame(now + LINE_APPEARS, false));
    }

    #[test]
    fn a_move_interrupted_starts_where_the_line_is() {
        let now = Instant::now();
        let mut line = line(LineLook::Listening, now);
        line.lie_at(Some(upright(400.)), true, now);
        let halfway = drawn(&line, now + after(150));
        assert_near(halfway.start.y, 375.);

        line.lie_at(Some(upright(100.)), true, now + after(150));
        assert_eq!(drawn(&line, now + after(150)), halfway);
        assert_near(drawn(&line, now + after(450)).start.y, 100.);

        // Also on its way out, and back in.
        line.set_look(None, now + after(450));
        let leaving = drawn(&line, now + after(500));
        assert!(leaving.opacity < 1. && leaving.start.y > px(100.) && leaving.end.y < px(200.));
        line.set_look(Some(LineLook::Listening), now + after(500));
        line.lie_at(Some(upright(100.)), false, now + after(500));
        assert_eq!(drawn(&line, now + after(500)), leaving);
        assert_eq!(drawn(&line, now + after(800)).opacity, 1.);
    }

    #[test]
    fn it_goes_along_with_its_thing_at_once() {
        let now = Instant::now();
        let mut line = line(LineLook::Listening, now);
        line.lie_at(Some(upright(180.)), false, now);
        assert_eq!(drawn(&line, now).start, upright(180.).start);
        line.lie_at(None, false, now);
        assert_eq!(line.at(now, false), None);
        line.lie_at(Some(upright(20.)), false, now);
        assert_eq!(drawn(&line, now).end, upright(20.).end);
        assert!(!line.needs_frame(now, false));
    }

    #[test]
    fn it_leaves_to_its_middle_and_is_gone() {
        let now = Instant::now();
        let mut line = line(LineLook::Listening, now);
        line.set_look(None, now);
        let last = drawn(&line, now + after(199));
        assert!(last.opacity < 0.01);
        assert_near(last.start.y, 250.);
        assert_near(last.end.y, 250.);
        assert_eq!(line.at(now + LINE_LEAVES, false), None);
        assert!(!line.needs_frame(now + LINE_LEAVES, false));
    }

    #[test]
    fn thinking_stops_after_eight_passes() {
        let now = Instant::now();
        let line = line(LineLook::Thinking, now);
        let first = drawn(&line, now);
        assert_eq!(first.opacity, THINKING_OPACITY);
        let (from, to) = first.bright.expect("a bright piece");
        assert_eq!(from, 0.);
        assert!((to - 0.16).abs() < 0.001, "16 of 100 pixels");
        let (from, to) = drawn(&line, now + after(1099))
            .bright
            .expect("a bright piece");
        assert!(from > 0.83 && to <= 1.001);

        let almost = now + THINKING_PASS * THINKING_PASSES - after(1);
        assert!(line.needs_frame(almost, false));
        let over = now + THINKING_PASS * THINKING_PASSES;
        assert!(!line.needs_frame(over, false));
        assert_eq!(drawn(&line, over).bright, None);
        assert_eq!(drawn(&line, over).opacity, THINKING_OPACITY);
    }

    #[test]
    fn a_short_line_has_a_short_bright_piece() {
        let now = Instant::now();
        let mut line = line(LineLook::Thinking, now);
        let mut place = upright(200.);
        place.end.y = place.start.y + px(20.);
        line.lie_at(Some(place), false, now);
        let (from, to) = drawn(&line, now).bright.expect("a bright piece");
        assert!((to - from - 0.4).abs() < 0.001);
    }

    #[test]
    fn reduced_motion_never_needs_a_frame() {
        let now = Instant::now();
        let mut line = Line::default();
        line.set_look(Some(LineLook::Hearing), now);
        line.lie_at(Some(upright(200.)), true, now);
        line.set_level(1.);
        line.step_level();
        let hearing = line.at(now, true).expect("it is on the page");
        assert_eq!(
            (hearing.start, hearing.end),
            (upright(200.).start, upright(200.).end)
        );
        assert_eq!(bend(&hearing), Point::default());
        assert_eq!(hearing.width, px(3.5));
        assert!(!line.needs_frame(now, true));

        line.set_look(Some(LineLook::Thinking), now);
        line.lie_at(Some(upright(400.)), true, now);
        let thinking = line.at(now, true).expect("it is on the page");
        assert_eq!(thinking.start, upright(400.).start);
        assert_eq!(thinking.width, px(2.25));
        assert_eq!(
            thinking.bright,
            line.at(now + after(500), true).and_then(|line| line.bright)
        );
        assert!(thinking.bright.is_some());
        assert!(!line.needs_frame(now, true));

        line.set_look(None, now);
        assert_eq!(line.at(now, true), None);
        assert!(!line.needs_frame(now, true));
    }
}
