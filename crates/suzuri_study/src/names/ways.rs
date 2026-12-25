//! The ways of the hairlines from the signs of a row out of it: straight where nothing stands
//! between a sign and the edge of the row, or else around what does. None comes so near to a sign
//! or to another line that it could be taken for one of theirs. All places are in pixels of the
//! screen, and `unit` is one pixel where the note's text is 19 pixels large.

use gpui::{Bounds, Point, point};
use math_render::EDGE_EM;

use crate::moves::Side;

/// From the sign outwards; the last point is at the edge of the row.
pub(crate) type Way = Vec<Point<f32>>;

/// How far from its sign a line starts.
const START: f32 = 2.;
/// How far a line that goes round leads away from its sign before it turns, if there is room for
/// that: without it the lines beside a fraction look like the bars of an absolute value.
const LEAD: f32 = 3.5;
/// What a straight line keeps from the ink of other signs, and one that goes round.
const PAST: f32 = 1.;
const AROUND: f32 = 3.;
/// What two lines keep from each other.
pub(crate) const APART: f32 = 5.;
/// How far past the ends of the row a line may go round.
const OUTSIDE: f32 = 12.;
/// How finely places for a line are tried.
const STEP: f32 = 0.5;
/// At which part of the height of a sign a line may leave it to the side.
const HEIGHTS: [f32; 3] = [0.5, 0.75, 0.25];
/// Rounding is no reason to give up a way.
const NEARLY: f32 = 0.001;

/// Where the ink of a sign is, without the margin that its picture has.
pub(crate) fn ink_of(side: &Side, sign: usize) -> Bounds<f32> {
    side.sign_box(sign).dilate(-(EDGE_EM as f32) * side.per_em)
}

/// How far two boxes are from each other, 0 where they touch.
fn between(a: &Bounds<f32>, b: &Bounds<f32>) -> f32 {
    let across = (b.left() - a.right()).max(a.left() - b.right()).max(0.);
    let down = (b.top() - a.bottom()).max(a.top() - b.bottom()).max(0.);
    across.hypot(down)
}

/// The box of a line that goes straight across or straight down.
fn stretch(from: Point<f32>, to: Point<f32>) -> Bounds<f32> {
    Bounds::from_corners(
        point(from.x.min(to.x), from.y.min(to.y)),
        point(from.x.max(to.x), from.y.max(to.y)),
    )
}

/// The ink that the lines from a place have to do with.
struct Around {
    own: Vec<Bounds<f32>>,
    /// Around all of its own ink.
    all: Bounds<f32>,
    others: Vec<Bounds<f32>>,
    /// The upper and lower lines of frames, which a line may cross.
    frames: Vec<Bounds<f32>>,
    row: Bounds<f32>,
    is_above: bool,
    unit: f32,
}

impl Around {
    fn new(side: &Side, place: &[usize], is_above: bool, unit: f32) -> Option<Self> {
        let own = place
            .iter()
            .map(|&sign| ink_of(side, sign))
            .collect::<Vec<_>>();
        let all = own.iter().copied().reduce(|all, one| all.union(&one))?;
        let signs = || side.signs.iter().filter(|sign| !place.contains(sign));
        let inks = signs().map(|&sign| ink_of(side, sign)).collect::<Vec<_>>();
        let mut around = Self {
            own,
            all,
            others: Vec::new(),
            frames: Vec::new(),
            row: side.box_of(&side.signs)?,
            is_above,
            unit,
        };
        for (sign, ink) in signs().zip(&inks) {
            // The stroke through a sign, or the ground under it, does not shut it in.
            let is_struck = side.cut.pieces.signs[*sign]
                .element
                .contains(r#"fill="none""#);
            let is_over_all = ink.contains(&all.origin) && ink.contains(&all.bottom_right());
            if is_over_all || is_struck && ink.contains(&all.center()) {
                continue;
            }
            if is_of_a_frame(ink, &inks, unit) {
                around.frames.push(*ink);
            } else {
                around.others.push(*ink);
            }
        }
        Some(around)
    }

    fn edge(&self) -> f32 {
        if self.is_above {
            self.row.top()
        } else {
            self.row.bottom()
        }
    }

    /// The way straight out of the row at `x`.
    fn straight_at(&self, x: f32) -> Option<Way> {
        let over = self
            .own
            .iter()
            .filter(|ink| ink.left() <= x && x <= ink.right());
        let (start, end) = if self.is_above {
            let start = over.map(|ink| ink.top()).reduce(f32::min)? - START * self.unit;
            (start, self.edge().min(start))
        } else {
            let start = over.map(|ink| ink.bottom()).reduce(f32::max)? + START * self.unit;
            (start, self.edge().max(start))
        };
        let way = vec![point(x, start), point(x, end)];
        let line = stretch(way[0], way[1]);
        let is_clear = |ink: &Bounds<f32>| between(&line, ink) >= PAST * self.unit - NEARLY;
        self.others.iter().all(is_clear).then_some(way)
    }

    /// From where straight lines can go, from left to right.
    fn straights(&self) -> Vec<f32> {
        let half = self.all.size.width / 2.;
        let step = (STEP * self.unit).max(half / 40.);
        let steps = (half / step).floor() as i32;
        (-steps..=steps)
            .map(|at| self.all.center().x + at as f32 * step)
            .filter(|x| self.straight_at(*x).is_some())
            .collect()
    }

    /// The nearest way out beside the sign, on one side of it, that keeps clear of those `given`
    /// and has its lead.
    fn round(&self, is_right: bool, given: &[Option<Way>]) -> Option<Way> {
        let unit = self.unit;
        let direction = if is_right { 1. } else { -1. };
        let (start, last) = if is_right {
            (self.all.right(), self.row.right())
        } else {
            (self.all.left(), self.row.left())
        };
        let start = start + direction * START * unit;
        let last = last + direction * OUTSIDE * unit;
        let steps = ((last - start) * direction / (STEP * unit)).floor().max(0.) as usize;
        let is_clear =
            |line: Bounds<f32>, ink: &Bounds<f32>| between(&line, ink) >= AROUND * unit - NEARLY;
        HEIGHTS.iter().find_map(|height| {
            let y = self.all.top() + height * self.all.size.height;
            let from = point(start, y);
            let corner = |step: usize| point(start + direction * STEP * unit * step as f32, y);
            let is_level_clear = |step: &usize| {
                let line = stretch(from, corner(*step));
                let mut inks = self.others.iter().chain(&self.frames);
                inks.all(|ink| is_clear(line, ink))
            };
            let clear = (0..=steps).take_while(is_level_clear).count();
            let lead = ((LEAD / STEP) as usize + 1).min(clear);
            (0..lead).rev().chain(lead..clear).find_map(|step| {
                let (corner, out) = (corner(step), point(corner(step).x, self.edge()));
                let line = stretch(corner, out);
                let way = vec![from, corner, out];
                let is_free = between(&line, &self.all) >= AROUND * unit - NEARLY
                    && self.others.iter().all(|ink| is_clear(line, ink))
                    && given
                        .iter()
                        .flatten()
                        .all(|other| are_apart(&way, other, APART * unit - NEARLY));
                is_free.then_some(way)
            })
        })
    }
}

/// Whether `ink` is the upper or the lower line of a frame: one that has an upright at each end.
fn is_of_a_frame(ink: &Bounds<f32>, inks: &[Bounds<f32>], unit: f32) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() < 0.5 * unit;
    let is_upright = |other: &&Bounds<f32>| {
        other.size.height > 2. * ink.size.height
            && other.size.width < 0.5 * ink.size.width
            && other.top() <= ink.top() + 0.5 * unit
            && other.bottom() >= ink.bottom() - 0.5 * unit
    };
    let mut uprights = inks.iter().filter(is_upright);
    ink.size.width > 2. * ink.size.height
        && uprights.clone().any(|one| near(one.left(), ink.left()))
        && uprights.any(|one| near(one.right(), ink.right()))
}

/// A place from which a line can go straight out of the row on this side.
pub(crate) fn straight(side: &Side, place: &[usize], is_above: bool, unit: f32) -> Option<Way> {
    let around = Around::new(side, place, is_above, unit)?;
    let middle = around.all.center().x;
    let nearest = around
        .straights()
        .into_iter()
        .min_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs()))?;
    around.straight_at(nearest)
}

/// A way for each place on one side of the row, in the order given; `None` where there is no clear
/// one. Those that can go straight out come first. Of the others the outer ones go round on their
/// own side of the row.
pub(crate) fn ways(
    side: &Side,
    places: &[&[usize]],
    is_above: bool,
    unit: f32,
) -> Vec<Option<Way>> {
    let around = places
        .iter()
        .map(|place| Around::new(side, place, is_above, unit))
        .collect::<Vec<_>>();
    let middle = |at: usize| around[at].as_ref().map_or(0., |one| one.all.center().x);
    let mut order = (0..places.len()).collect::<Vec<_>>();
    order.sort_by(|&a, &b| middle(a).total_cmp(&middle(b)));

    let mut ways = vec![None; places.len()];
    let free = order
        .iter()
        .map(|&at| {
            let straights = around[at].as_ref().map_or_else(Vec::new, Around::straights);
            (middle(at), straights)
        })
        .collect::<Vec<_>>();
    for (&at, x) in order.iter().zip(spread(&free, APART * unit)) {
        ways[at] = x.and_then(|x| around[at].as_ref()?.straight_at(x));
    }

    let mut left = order
        .into_iter()
        .filter(|&at| ways[at].is_none())
        .collect::<Vec<_>>();
    // From the two ends of the row inwards.
    if left.len() > 1
        && let Some(last) = left.pop()
    {
        left.insert(1, last);
    }
    for (index, at) in left.into_iter().enumerate() {
        let Some(around) = &around[at] else {
            continue;
        };
        let is_last = index == 1;
        let way = around
            .round(is_last, &ways)
            .or_else(|| around.round(!is_last, &ways));
        ways[at] = way;
    }
    ways
}

/// One of the free places for each, `least` from one another and together as near to the middles as
/// can be. `free` holds the middle and the free places of each, from left to right. One is left out
/// when there is no other way.
fn spread(free: &[(f32, Vec<f32>)], least: f32) -> Vec<Option<f32>> {
    const LEFT_OUT: f32 = 1e6;
    struct Found {
        last: f32,
        cost: f32,
        chosen: Vec<Option<f32>>,
    }
    let best = |found: &[Found], before: f32| {
        found
            .iter()
            .filter(|one| one.last <= before)
            .min_by(|a, b| a.cost.total_cmp(&b.cost))
            .map(|one| (one.cost, one.chosen.clone()))
    };
    let mut found = vec![Found {
        last: f32::MIN,
        cost: 0.,
        chosen: Vec::new(),
    }];
    for (middle, places) in free {
        let mut next = places
            .iter()
            .filter_map(|&x| {
                let (cost, mut chosen) = best(&found, x - least + NEARLY)?;
                chosen.push(Some(x));
                Some(Found {
                    last: x,
                    cost: cost + (x - middle).powi(2),
                    chosen,
                })
            })
            .collect::<Vec<_>>();
        next.extend(found.into_iter().map(|mut one| {
            one.cost += LEFT_OUT;
            one.chosen.push(None);
            one
        }));
        found = next;
    }
    best(&found, f32::MAX).map_or_else(Vec::new, |(_, chosen)| chosen)
}

/// Whether two lines keep at least `least` from each other everywhere.
pub(crate) fn are_apart(a: &[Point<f32>], b: &[Point<f32>], least: f32) -> bool {
    // A line of one point is that point.
    let parts = |line: &[Point<f32>]| match line {
        [only] => vec![(*only, *only)],
        _ => line.windows(2).map(|pair| (pair[0], pair[1])).collect(),
    };
    let others = parts(b);
    parts(a).into_iter().all(|one| {
        others
            .iter()
            .all(|other| from_line_to_line(one, *other) >= least)
    })
}

type Stretch = (Point<f32>, Point<f32>);

fn from_line_to_line(a: Stretch, b: Stretch) -> f32 {
    // On which side of a line a point is.
    let turn = |(from, to): Stretch, at: Point<f32>| {
        (to.x - from.x) * (at.y - from.y) - (to.y - from.y) * (at.x - from.x)
    };
    let parts = |line: Stretch, other: Stretch| turn(line, other.0) * turn(line, other.1) < 0.;
    if parts(a, b) && parts(b, a) {
        return 0.;
    }
    [
        from_line_to_point(a, b.0),
        from_line_to_point(a, b.1),
        from_line_to_point(b, a.0),
        from_line_to_point(b, a.1),
    ]
    .into_iter()
    .fold(f32::MAX, f32::min)
}

fn from_line_to_point((from, to): Stretch, at: Point<f32>) -> f32 {
    let (across, down) = (to.x - from.x, to.y - from.y);
    let length = across * across + down * down;
    let share = if length > 0. {
        (((at.x - from.x) * across + (at.y - from.y) * down) / length).clamp(0., 1.)
    } else {
        0.
    };
    (from.x + across * share - at.x).hypot(from.y + down * share - at.y)
}
