//! What is drawn while a row turns into the next: which piece of the row above becomes which
//! piece of the row, the way each takes, and the picture at a time.
//!
//! Only names tie two rows. A piece with the same name in both travels, one in only one of the
//! two leaves or comes, and everything without a name, the equals sign too, goes first with the
//! old row and comes last with the new one. Where it cannot be told what became what, the piece
//! fades. All places are in pixels of the screen, so that a sign is drawn from the same dots as
//! in the page's own picture of the formula.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash as _, Hasher as _},
    ops::Range,
    sync::Arc,
};

use gpui::{Bounds, Corners, Hsla, Pixels, Point, SharedString, point, px, size};
use math_render::{Area, Pieces, RowPlace};

/// Times in milliseconds from when the look opened, or turned to another row.
const COVER: Range<f32> = 0.0..120.;
const LIGHT: Range<f32> = 0.0..170.;
/// How long the row above takes to come down, and to appear once it is clear of itself.
const DOWN: f32 = 500.;
const APPEAR: f32 = 135.;
/// When the row begins to turn into the next.
const GO: f32 = 730.;
const OUT: Range<f32> = GO..GO + 150.;
const TRAVEL: Range<f32> = GO + 150.0..GO + 710.;
const NEW: Range<f32> = GO + 480.0..GO + 700.;
const IN: Range<f32> = GO + 710.0..GO + 890.;
/// The same when nothing travels.
const GIVEN_WAY: Range<f32> = GO + 150.0..GO + 380.;
/// And with the system asking for less motion.
const STILL_APPEAR: Range<f32> = 100.0..300.;
const STILL_GO: f32 = 600.;
const STILL_OUT: Range<f32> = STILL_GO..STILL_GO + 200.;
const STILL_IN: Range<f32> = STILL_GO + 200.0..STILL_GO + 400.;

/// The reason comes in while the row above is standing.
pub(crate) const WHY: Range<f32> = 615.0..832.;

/// How far `t` is through `during`, from 0 to 1.
pub(crate) fn ramp(t: f32, during: Range<f32>) -> f32 {
    ((t - during.start) / (during.end - during.start)).clamp(0., 1.)
}

pub(crate) fn quart_out(x: f32) -> f32 {
    1. - (1. - x).powi(4)
}

pub(crate) fn cubic_in_out(x: f32) -> f32 {
    if x < 0.5 {
        4. * x * x * x
    } else {
        1. - (-2. * x + 2.).powi(3) / 2.
    }
}

/// What a mark of the cut formula stands for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tie {
    /// The name it has in the second file.
    Name(String),
    /// A sign of the list that was found by its tokens: it has a name, and no part in a move.
    Sign,
    /// The relation a row is about.
    Equals,
    /// The words of the row that point to something it leans on.
    Cited,
}

/// A mark that the formula was cut at.
#[derive(Clone, Debug)]
pub(crate) struct Mark {
    pub(crate) tie: Tie,
    /// In the formula's LaTeX.
    pub(crate) range: Range<usize>,
    /// Its line in the list of the second file.
    pub(crate) entry: Option<usize>,
}

/// A formula cut at its marks.
pub(crate) struct Cut {
    pub(crate) pieces: Pieces,
    pub(crate) marks: Vec<Mark>,
    /// Where the lines are that the page has cut one row of the note into.
    pub(crate) lines: Vec<RowPlace>,
}

/// One of the two rows of a step, where the page has it.
#[derive(Clone)]
pub(crate) struct Side {
    pub(crate) cut: Arc<Cut>,
    /// Where the first dot of the page's picture of the formula is.
    pub(crate) origin: Point<f32>,
    pub(crate) per_em: f32,
    /// The box of the row.
    pub(crate) row: Bounds<f32>,
    /// Which signs are the row's.
    pub(crate) signs: Vec<usize>,
}

impl Side {
    /// A side of a picture that is drawn at `picture`, on a screen of `scale` pixels to a pixel
    /// of the layout.
    pub(crate) fn new(
        cut: Arc<Cut>,
        picture: Bounds<Pixels>,
        row: Bounds<Pixels>,
        row_index: usize,
        scale: f32,
    ) -> Self {
        let snap = |at: Pixels| round_half_toward_zero(at.as_f32() * scale);
        let (left, right) = (snap(picture.left()), snap(picture.right()));
        let (top, bottom) = (snap(picture.top()), snap(picture.bottom()));
        let pieces = &cut.pieces;
        let width = (right - left).max(1.);
        // As the window places the picture it makes of an SVG.
        let tile_height = (2. * width * (pieces.height_em + pieces.depth_em) / pieces.width_em)
            .floor()
            .max(1.);
        let origin = point(
            left,
            round_half_toward_zero((top + bottom) / 2. - tile_height / 4.),
        );
        let signs = (0..pieces.signs.len())
            .filter(|&sign| {
                if pieces.rows.is_empty() {
                    return true;
                }
                let area = pieces.signs[sign].area;
                let middle = (area.top_em + area.bottom_em) / 2.;
                pieces
                    .rows
                    .get(row_index)
                    .is_some_and(|row| (row.top_em..row.bottom_em).contains(&middle))
            })
            .collect();
        Self {
            origin,
            per_em: width / pieces.width_em,
            row: Bounds::from_corners(
                point(row.left().as_f32() * scale, row.top().as_f32() * scale),
                point(row.right().as_f32() * scale, row.bottom().as_f32() * scale),
            ),
            signs,
            cut,
        }
    }

    pub(crate) fn sign_box(&self, sign: usize) -> Bounds<f32> {
        let area = self.cut.pieces.signs[sign].area;
        let at = |x: f32, y: f32| {
            point(
                self.origin.x + x * self.per_em,
                self.origin.y + y * self.per_em,
            )
        };
        Bounds::from_corners(
            at(area.left_em, area.top_em),
            at(area.right_em, area.bottom_em),
        )
    }

    /// In which of the lines of its row a sign is.
    pub(crate) fn line_of(&self, sign: usize) -> usize {
        let area = self.cut.pieces.signs[sign].area;
        let middle = (area.top_em + area.bottom_em) / 2.;
        let lines = &self.cut.lines;
        lines
            .iter()
            .position(|line| middle < line.bottom_em)
            .unwrap_or(lines.len().saturating_sub(1))
    }

    /// The relation that a line after the first begins with.
    fn start_of(&self, line: usize) -> Option<Bounds<f32>> {
        self.signs
            .iter()
            .filter(|&&sign| self.line_of(sign) == line)
            .map(|&sign| self.sign_box(sign))
            .min_by(|a, b| a.left().total_cmp(&b.left()))
    }

    pub(crate) fn box_of(&self, signs: &[usize]) -> Option<Bounds<f32>> {
        signs
            .iter()
            .map(|&sign| self.sign_box(sign))
            .reduce(|all, one| all.union(&one))
    }

    /// The marks around a sign, the innermost first.
    pub(crate) fn marks_around(&self, sign: usize) -> impl Iterator<Item = usize> {
        let marks = &self.cut.marks;
        let innermost = self.cut.pieces.signs[sign].mark;
        let mut around = innermost.map_or_else(Vec::new, |innermost| {
            let inner = marks[innermost].range.clone();
            (0..marks.len())
                .filter(|&mark| {
                    let outer = &marks[mark].range;
                    outer.start <= inner.start && inner.end <= outer.end
                })
                .collect::<Vec<_>>()
        });
        around.sort_by_key(|&mark| marks[mark].range.len());
        around.into_iter()
    }

    fn is_equals(&self, sign: usize) -> bool {
        self.cut.pieces.signs[sign]
            .mark
            .is_some_and(|mark| self.cut.marks[mark].tie == Tie::Equals)
    }

    /// The names written in this row.
    fn names(&self) -> BTreeSet<String> {
        self.signs
            .iter()
            .flat_map(|&sign| self.marks_around(sign))
            .filter_map(|mark| match &self.cut.marks[mark].tie {
                Tie::Name(name) => Some(name.clone()),
                Tie::Sign | Tie::Equals | Tie::Cited => None,
            })
            .collect()
    }
}

fn round_half_toward_zero(value: f32) -> f32 {
    if value >= 0. {
        (value - 0.5).ceil()
    } else {
        (value + 0.5).floor()
    }
}

/// A picture of some signs, which is where they are on the page when drawn at `place`.
#[derive(Clone, Debug)]
pub(crate) struct Sprite {
    pub(crate) name: SharedString,
    pub(crate) data: Arc<[u8]>,
    pub(crate) place: Bounds<f32>,
}

impl Sprite {
    pub(crate) fn new(side: &Side, signs: &[usize]) -> Option<Self> {
        let around = side.box_of(signs)?;
        let left = (around.left() - side.origin.x).floor() - 1.;
        let top = (around.top() - side.origin.y).floor() - 1.;
        let width = (around.right() - side.origin.x).ceil() + 1. - left;
        let height = (around.bottom() - side.origin.y).ceil() + 1. - top;
        let frame = Area {
            left_em: left / side.per_em,
            top_em: top / side.per_em,
            right_em: (left + width) / side.per_em,
            // The window cuts the height of its picture off to whole dots.
            bottom_em: (top + height + 0.01) / side.per_em,
        };
        let svg = side.cut.pieces.svg(signs, frame);
        let mut hasher = DefaultHasher::new();
        svg.hash(&mut hasher);
        Some(Self {
            name: format!("study-piece-{:016x}.svg", hasher.finish()).into(),
            data: svg.into_bytes().into(),
            place: Bounds::new(
                point(side.origin.x + left, side.origin.y + top),
                size(width, height),
            ),
        })
    }
}

/// How a piece gets from its place to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Straight,
    /// To the side first and then up or down, or the other way round.
    Legs {
        across_first: bool,
    },
    /// Straight, but lifted this far above its line, or dipped below it.
    Round(f32),
    /// There is no clear way: it fades here and comes there.
    Fade,
}

impl Way {
    /// How much of the way across and up or down is done at `e`, and the lift.
    fn at(self, e: f32) -> (f32, f32, f32) {
        match self {
            Way::Straight | Way::Fade => (e, e, 0.),
            Way::Legs { across_first: true } => (ramp(e, 0.0..0.62), ramp(e, 0.62..1.), 0.),
            Way::Legs {
                across_first: false,
            } => (ramp(e, 0.38..1.), ramp(e, 0.0..0.38), 0.),
            Way::Round(lift) => {
                let smooth = |x: f32| x * x * (3. - 2. * x);
                let raised = smooth(ramp(e, 0.0..0.3)) * (1. - smooth(ramp(e, 0.7..1.)));
                (ramp(e, 0.1..0.9), ramp(e, 0.1..0.9), lift * raised)
            }
        }
    }
}

struct Traveller {
    from: Sprite,
    /// What it has become, when that looks different.
    to: Option<Sprite>,
    /// From where it starts, under the row it came down to, to where it ends.
    by: Point<f32>,
    /// How much larger it ends than it began.
    grows: f32,
    /// It moved or changed, and not only along with the row.
    is_lit: bool,
    start: Bounds<f32>,
    end: Bounds<f32>,
    way: Way,
    /// It goes into another one, and is gone there.
    is_merged: bool,
}

impl Traveller {
    fn stands(&self) -> bool {
        self.to.is_none() && self.by.x.abs() <= 1. && self.by.y.abs() <= 1.
    }

    /// Its box part of the way there.
    fn at(&self, e: f32) -> Bounds<f32> {
        let (across, down, lift) = self.way.at(e);
        let middle = |a: f32, b: f32, x: f32| a + (b - a) * x;
        let (start, end) = (self.start.center(), self.end.center());
        let width = middle(self.start.size.width, self.end.size.width, e);
        let height = middle(self.start.size.height, self.end.size.height, e);
        Bounds::new(
            point(
                middle(start.x, end.x, across) - width / 2.,
                middle(start.y, end.y, down) + lift - height / 2.,
            ),
            size(width, height),
        )
    }
}

/// Everything that is drawn for one step, as long as the page does not move.
pub(crate) struct Plan {
    /// How far the row above comes down.
    down: Point<f32>,
    /// When it is clear of the row it left.
    appears: f32,
    above_cover: Bounds<f32>,
    target_cover: Bounds<f32>,
    /// The row above where it stands: what is lit, and the rest.
    above_lit: Option<Sprite>,
    above_rest: Option<Sprite>,
    /// All of the copy, for when nothing has happened to it yet.
    copy_lit: Option<Sprite>,
    copy_rest: Option<Sprite>,
    /// The parts of the copy that go first.
    leaving: Option<Sprite>,
    plain_out: Option<Sprite>,
    travellers: Vec<Traveller>,
    /// The parts of the row that come.
    new: Option<Sprite>,
    plain_in: Option<Sprite>,
    /// The row as it ends: what stays lit while the look is open, and the rest.
    row_lit: Option<Sprite>,
    row_rest: Option<Sprite>,
    row_cover: Bounds<f32>,
    trails: Vec<Vec<Point<f32>>>,
    /// Nothing travels: the row above gives way to the row.
    fades: bool,
}

/// The colours a plan is drawn in.
#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub(crate) ink: Hsla,
    pub(crate) lit: Hsla,
    /// Behind each of the two rows.
    pub(crate) above_paper: Hsla,
    pub(crate) target_paper: Hsla,
}

/// One thing to paint.
#[derive(Clone, Debug)]
pub(crate) enum Stroke {
    Fill {
        bounds: Bounds<f32>,
        color: Hsla,
        corners: Corners<f32>,
    },
    Sign {
        sprite: Sprite,
        /// From where the sprite belongs, in whole pixels.
        offset: Point<f32>,
        /// Around its middle.
        scale: f32,
        color: Hsla,
    },
    /// A hairline through these points.
    Line {
        points: Vec<Point<f32>>,
        color: Hsla,
    },
}

pub(crate) fn mix(from: Hsla, to: Hsla, how_much: f32) -> Hsla {
    if how_much <= 0. {
        return from;
    }
    if how_much >= 1. {
        return to;
    }
    let (a, b) = (from.to_rgb(), to.to_rgb());
    let channel = |a: f32, b: f32| a + (b - a) * how_much;
    gpui::Rgba {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: channel(a.a, b.a),
    }
    .into()
}

impl Plan {
    /// `leaves_left_unsaid`: the row begins with its equals sign, so what stands left of it in
    /// the row above stays there. `fades`: nothing may travel. `has_text_between`: something of
    /// the note stands between the two rows. `room`: from where to where the row above may reach.
    pub(crate) fn new(
        above: &Side,
        target: &Side,
        leaves_left_unsaid: bool,
        fades: bool,
        has_text_between: bool,
        scale: f32,
        room: Range<f32>,
    ) -> Self {
        let equals_of = |side: &Side| {
            side.signs
                .iter()
                .copied()
                .filter(|&sign| side.is_equals(sign))
                .collect::<Vec<_>>()
        };
        let above_equals = equals_of(above);
        let target_equals = equals_of(target);
        let above_axis = above.box_of(&above_equals);
        let target_axis = target.box_of(&target_equals);

        let copied = match above_axis {
            Some(axis) if leaves_left_unsaid => above
                .signs
                .iter()
                .copied()
                .filter(|&sign| above.sign_box(sign).right() > axis.left())
                .collect(),
            _ => above.signs.clone(),
        };

        // Where each sign goes: with the innermost piece around it that has its name in both
        // rows, or else with what leaves or comes.
        let above_names = above.names();
        let target_names = target.names();
        let travels = |name: &str| {
            !fades && name != "new" && above_names.contains(name) && target_names.contains(name)
        };
        let sort = |side: &Side, signs: &[usize]| {
            let mut instances: BTreeMap<String, BTreeMap<usize, Vec<usize>>> = BTreeMap::new();
            let mut named = Vec::new();
            let mut plain = Vec::new();
            for &sign in signs {
                let name_of = |mark: usize| match &side.cut.marks[mark].tie {
                    Tie::Name(name) => Some((name.clone(), mark)),
                    Tie::Sign | Tie::Equals | Tie::Cited => None,
                };
                let mut names = side.marks_around(sign).filter_map(name_of).peekable();
                let is_named = names.peek().is_some();
                match names.find(|(name, _)| travels(name)) {
                    Some((name, mark)) => instances
                        .entry(name)
                        .or_default()
                        .entry(mark)
                        .or_default()
                        .push(sign),
                    None if is_named => named.push(sign),
                    None => plain.push(sign),
                }
            }
            (instances, named, plain)
        };
        let (from_instances, leaving, mut plain_out) = sort(above, &copied);
        let (mut to_instances, new, mut plain_in) = sort(target, &target.signs);

        // Which becomes which: as many as there were, one that parts, or several that meet.
        let mut pairs = Vec::new();
        let left_to_right = |side: &Side, instances: BTreeMap<usize, Vec<usize>>| {
            let mut instances = instances.into_values().collect::<Vec<_>>();
            instances.sort_by(|a, b| {
                let left = |signs: &Vec<usize>| side.box_of(signs).map_or(0., |b| b.left());
                left(a).total_cmp(&left(b))
            });
            instances
        };
        for (name, from) in from_instances {
            let from = left_to_right(above, from);
            let to = to_instances.remove(&name).unwrap_or_default();
            let to = left_to_right(target, to);
            let is_told = from.len() == to.len() || from.len() == 1 || to.len() == 1;
            // What cannot be told only fades, like what has no name.
            if to.is_empty() || !is_told {
                plain_out.extend(from.into_iter().flatten());
                plain_in.extend(to.into_iter().flatten());
                continue;
            }
            for index in 0..from.len().max(to.len()) {
                let mut a = from[index.min(from.len() - 1)].clone();
                let mut b = to[index.min(to.len() - 1)].clone();
                // When 1/k becomes k, only k crosses over. The bar and
                // the one leave with the other signs that disappear.
                if from.len() == 1 && to.len() == 1 {
                    keep_single_sign(above, &mut a, target, &b, &mut plain_out);
                    keep_single_sign(target, &mut b, above, &a, &mut plain_in);
                }
                let is_merged = index > 0 && to.len() == 1 && from.len() > 1;
                pairs.push((name.clone(), a, b, is_merged));
            }
        }
        plain_in.extend(
            to_instances
                .into_values()
                .flat_map(BTreeMap::into_values)
                .flatten(),
        );

        let down = how_far_down(
            above,
            target,
            above_axis,
            target_axis,
            &copied,
            &pairs,
            room,
        );
        let are_moves = moved(above, target, above_axis, target_axis, &pairs);

        let looks = |side: &Side, signs: &[usize]| {
            let mut looks = signs
                .iter()
                .map(|&sign| side.cut.pieces.signs[sign].look)
                .collect::<Vec<_>>();
            looks.sort_unstable();
            looks
        };
        let mut travellers = Vec::new();
        // A marked factor that leaves matters as much as a new one. But
        // among unpaired signs, adding, dropping or changing a name alone
        // tells us nothing. Keep those quiet if the same ink remains.
        let mut difference = BTreeMap::new();
        for (side, marked, plain, change) in [
            (above, &leaving, &plain_out, -1),
            (target, &new, &plain_in, 1),
        ] {
            for &sign in marked.iter().chain(plain) {
                *difference
                    .entry(side.cut.pieces.signs[sign].look)
                    .or_insert(0) += change;
            }
        }
        let changed = |side: &Side, marked: Vec<usize>, plain: &mut Vec<usize>| {
            let (lit, quiet): (Vec<_>, Vec<_>) = marked
                .into_iter()
                .partition(|&sign| !fades && difference[&side.cut.pieces.signs[sign].look] != 0);
            plain.extend(quiet);
            lit
        };
        let leaving = changed(above, leaving, &mut plain_out);
        let new = changed(target, new, &mut plain_in);
        let mut lit_above = leaving.clone();
        let mut lit_row = new.clone();
        let mut moves = Vec::new();
        for ((_, a, b, is_merged), &is_move) in pairs.iter().zip(&are_moves) {
            let (Some(from), Some(start), Some(end)) =
                (Sprite::new(above, a), above.box_of(a), target.box_of(b))
            else {
                continue;
            };
            let start = start + down;
            let looks_same = looks(above, a) == looks(target, b);
            let is_same = looks_same && (above.per_em - target.per_em).abs() < 0.01;
            let to = if is_same {
                None
            } else {
                Sprite::new(target, b)
            };
            let grows = if a.len() == b.len() && !is_same {
                (end.size.height / start.size.height.max(1.)).clamp(0.5, 2.)
            } else {
                1.
            };
            let by = end.center() - start.center();
            // What is only carried along with the row is not lit, nor what is a little larger there:
            // no two formulas are of quite the same size once they are on the dots of the screen.
            let is_lit = is_move || !looks_same;
            let traveller = Traveller {
                is_lit,
                from,
                to,
                by: point(by.x.round(), by.y.round()),
                grows,
                start,
                end,
                way: Way::Straight,
                is_merged: *is_merged,
            };
            if is_lit && !traveller.stands() {
                lit_above.extend(a.iter().copied());
                lit_row.extend(b.iter().copied());
            }
            if is_move {
                moves.push((a.clone(), b.clone()));
            }
            travellers.push(traveller);
        }
        // Every sign that stays where it is while a piece is on its way, outside the row.
        let obstacles = [above, target]
            .into_iter()
            .flat_map(|side| {
                let is_of_target =
                    Arc::ptr_eq(&side.cut, &target.cut) && side.origin == target.origin;
                (0..side.cut.pieces.signs.len())
                    .filter(move |sign| !(is_of_target && target.signs.contains(sign)))
                    .map(|sign| side.sign_box(sign))
            })
            .collect::<Vec<_>>();
        find_ways(&mut travellers, &obstacles, above.per_em);

        // A hook in the text would have no sign at its upper end.
        let trails = if has_text_between {
            Vec::new()
        } else {
            trails(above, target, &moves, scale)
        };

        for signs in [&mut lit_above, &mut lit_row] {
            signs.sort_unstable();
            signs.dedup();
        }
        let without = |signs: &[usize], these: &[usize]| {
            signs
                .iter()
                .copied()
                .filter(|sign| !these.contains(sign))
                .collect::<Vec<_>>()
        };
        let cover = |around: Option<Bounds<f32>>| {
            around.map_or_else(Bounds::default, |around| {
                Bounds::from_corners(
                    point(around.left().floor() - 1., around.top().floor()),
                    point(around.right().ceil() + 1., around.bottom().ceil()),
                )
            })
        };
        // Paper under the row, and under the row above where it comes to stand.
        let under_copy = above
            .box_of(&copied)
            .map(|copy| Bounds::new(copy.origin + down, copy.size));
        let under_target = match (target.box_of(&target.signs), under_copy) {
            (Some(row), Some(copy)) => Some(row.union(&copy)),
            (row, copy) => row.or(copy),
        };
        let clear = above
            .box_of(&copied)
            .map_or(0., |copy| (copy.size.height + 3.) / down.y.abs().max(1.))
            .min(0.86);
        Self {
            down,
            appears: DOWN * (1. - (1. - clear).powf(0.25)),
            above_cover: cover(above.box_of(&above.signs)),
            target_cover: cover(under_target),
            above_lit: Sprite::new(above, &lit_above),
            above_rest: Sprite::new(above, &without(&above.signs, &lit_above)),
            copy_lit: Sprite::new(above, &lit_above),
            copy_rest: Sprite::new(above, &without(&copied, &lit_above)),
            leaving: Sprite::new(above, &leaving),
            plain_out: Sprite::new(above, &plain_out),
            travellers,
            new: Sprite::new(target, &new),
            plain_in: Sprite::new(target, &plain_in),
            row_lit: Sprite::new(target, &lit_row),
            row_rest: Sprite::new(target, &without(&target.signs, &lit_row)),
            row_cover: cover(target.box_of(&target.signs)),
            trails,
            fades,
        }
    }

    /// What is covered until then.
    pub(crate) fn reach(&self) -> Bounds<f32> {
        self.target_cover
    }

    /// When the shapes are those of the row itself.
    pub(crate) fn landed(&self, is_still: bool) -> f32 {
        if is_still {
            STILL_IN.end
        } else if self.fades {
            GIVEN_WAY.end
        } else {
            IN.end
        }
    }

    pub(crate) fn sprite_names(&self) -> impl Iterator<Item = &SharedString> {
        [
            &self.above_lit,
            &self.above_rest,
            &self.copy_lit,
            &self.copy_rest,
            &self.leaving,
            &self.plain_out,
            &self.new,
            &self.plain_in,
            &self.row_lit,
            &self.row_rest,
        ]
        .into_iter()
        .flatten()
        .chain(
            self.travellers.iter().flat_map(|traveller| {
                std::iter::once(&traveller.from).chain(traveller.to.as_ref())
            }),
        )
        .map(|sprite| &sprite.name)
    }

    /// The picture at `t`. `is_still`: the system asks for less motion.
    pub(crate) fn strokes(&self, t: f32, is_still: bool, colors: Colors) -> Vec<Stroke> {
        let mut strokes = Vec::new();
        if t < 0. {
            return strokes;
        }
        let ink = colors.ink;
        let lit = |how_much: f32| mix(colors.ink, colors.lit, how_much);
        let draw = |strokes: &mut Vec<Stroke>,
                    sprite: &Option<Sprite>,
                    offset: Point<f32>,
                    color: Hsla,
                    opacity: f32| {
            if let Some(sprite) = sprite
                && opacity > 0.
            {
                strokes.push(Stroke::Sign {
                    sprite: sprite.clone(),
                    offset,
                    scale: 1.,
                    color: color.opacity(opacity),
                });
            }
        };
        let here = point(0., 0.);
        let light = ramp(t, LIGHT);
        let is_landed = t >= self.landed(is_still);

        // Once landed, the row is drawn over only where something of it stays lit.
        let is_covered = !is_landed || self.row_lit.is_some();
        if is_covered {
            strokes.push(Stroke::Fill {
                corners: Corners::default(),
                bounds: if is_landed {
                    self.row_cover
                } else {
                    self.target_cover
                },
                color: colors.target_paper.opacity(ramp(t, COVER)),
            });
        }
        // The row above is drawn again where something of it is lit, or the paper under the row
        // may reach into it.
        if is_covered || self.above_lit.is_some() {
            strokes.push(Stroke::Fill {
                corners: Corners::default(),
                bounds: self.above_cover,
                color: colors.above_paper,
            });
            draw(&mut strokes, &self.above_rest, here, ink, 1.);
            draw(&mut strokes, &self.above_lit, here, lit(light), 1.);
        }
        let drawn = match (is_still, self.fades) {
            (true, _) => ramp(t, STILL_GO..STILL_GO + 1.),
            (false, true) => 0.,
            (false, false) => cubic_in_out(ramp(t, TRAVEL)),
        };
        if drawn > 0. {
            for trail in &self.trails {
                strokes.push(Stroke::Line {
                    points: part_of(trail, drawn),
                    color: colors.lit,
                });
            }
        }
        if is_landed {
            if is_covered {
                draw(&mut strokes, &self.row_rest, here, ink, 1.);
                draw(&mut strokes, &self.row_lit, here, lit(1.), 1.);
            }
            return strokes;
        }

        let (go, out, plain_in) = if is_still {
            (STILL_GO, STILL_OUT, STILL_IN)
        } else if self.fades {
            (GO, OUT, GIVEN_WAY)
        } else {
            (GO, OUT, IN)
        };
        let appears = if is_still {
            ramp(t, STILL_APPEAR)
        } else {
            ramp(t, self.appears..self.appears + APPEAR)
        };
        let come = if is_still {
            1.
        } else {
            quart_out(ramp(t, 0.0..DOWN))
        };
        let offset = point((self.down.x * come).round(), (self.down.y * come).round());
        if t < go {
            draw(&mut strokes, &self.copy_rest, offset, ink, appears);
            draw(&mut strokes, &self.copy_lit, offset, lit(light), appears);
            return strokes;
        }

        let gone = 1. - ramp(t, out);
        let arrived = ramp(t, plain_in);
        draw(&mut strokes, &self.plain_out, self.down, ink, gone);
        draw(&mut strokes, &self.leaving, self.down, colors.lit, gone);
        if is_still || self.fades {
            // The row above gives way to the row, all of it at once.
            for traveller in &self.travellers {
                let from = Some(traveller.from.clone());
                let light = if traveller.is_lit { 1. } else { 0. };
                draw(&mut strokes, &from, self.down, lit(light), gone);
            }
            draw(&mut strokes, &self.row_rest, here, ink, arrived);
            draw(&mut strokes, &self.row_lit, here, lit(1.), arrived);
            return strokes;
        }
        let e = cubic_in_out(ramp(t, TRAVEL));
        for traveller in &self.travellers {
            let light = if traveller.is_lit { 1. } else { 0. };
            self.draw_traveller(&mut strokes, traveller, t, e, colors, light);
        }
        draw(&mut strokes, &self.new, here, lit(1.), ramp(t, NEW));
        draw(&mut strokes, &self.plain_in, here, ink, arrived);
        strokes
    }

    fn draw_traveller(
        &self,
        strokes: &mut Vec<Stroke>,
        traveller: &Traveller,
        t: f32,
        e: f32,
        colors: Colors,
        light: f32,
    ) {
        let mut push = |sprite: &Sprite, offset: Point<f32>, scale: f32, light: f32, opacity| {
            if opacity > 0. {
                strokes.push(Stroke::Sign {
                    sprite: sprite.clone(),
                    offset: point(offset.x.round(), offset.y.round()),
                    scale,
                    color: mix(colors.ink, colors.lit, light).opacity(opacity),
                });
            }
        };
        if traveller.stands() {
            push(&traveller.from, self.down, 1., 0., 1.);
            return;
        }
        if traveller.way == Way::Fade {
            push(&traveller.from, self.down, 1., light, 1. - ramp(t, OUT));
            let come = traveller.to.as_ref().unwrap_or(&traveller.from);
            let offset = match traveller.to {
                Some(_) => point(0., 0.),
                None => self.down + traveller.by,
            };
            push(come, offset, 1., light, ramp(t, NEW));
            return;
        }
        let (across, down, lift) = traveller.way.at(e);
        let moved = point(traveller.by.x * across, traveller.by.y * down + lift);
        let left = if traveller.is_merged {
            1. - ramp(e, 0.75..1.)
        } else {
            1.
        };
        let scale = 1. + (traveller.grows - 1.) * e;
        match &traveller.to {
            None => push(&traveller.from, self.down + moved, scale, light, left),
            Some(to) => {
                let turned = ramp(e, 0.35..0.65);
                push(
                    &traveller.from,
                    self.down + moved,
                    scale,
                    light,
                    (1. - turned) * left,
                );
                push(
                    to,
                    moved - traveller.by,
                    scale / traveller.grows,
                    light,
                    turned * left,
                );
            }
        }
    }
}

/// How far the row above comes down: so that its equals sign comes to stand where that of the
/// row is, or else what both have, or else its middle. Where that would put a part of it out of
/// `room`, it comes straight down.
fn how_far_down(
    above: &Side,
    target: &Side,
    above_axis: Option<Bounds<f32>>,
    target_axis: Option<Bounds<f32>>,
    copied: &[usize],
    pairs: &[(String, Vec<usize>, Vec<usize>, bool)],
    room: Range<f32>,
) -> Point<f32> {
    let by = match (above_axis, target_axis) {
        (Some(above), Some(target)) => target.center() - above.center(),
        _ => {
            let paired = pairs.first().and_then(|(_, a, b, _)| {
                Some(target.box_of(b)?.center() - above.box_of(a)?.center())
            });
            paired.unwrap_or_else(|| {
                let middle = |side: &Side| {
                    side.box_of(&side.signs)
                        .map_or(side.row.center(), |signs| signs.center())
                };
                middle(target) - middle(above)
            })
        }
    };
    let mut by = point(by.x.round(), by.y.round());
    let is_out = above
        .box_of(copied)
        .is_some_and(|copy| copy.left() + by.x < room.start || copy.right() + by.x > room.end);
    if is_out {
        by.x = 0.;
    }
    // Under a tall neighbour it stands a hair lower, so that the two do not touch: a fraction
    // under a fraction, or a row taller than the one it came down to.
    let clear = 0.15 * above.per_em;
    let too_near = copied
        .iter()
        .flat_map(|&sign| {
            let mut there = above.sign_box(sign);
            there.origin = there.origin + by;
            above.signs.iter().filter_map(move |&other| {
                let other = above.sign_box(other);
                (other.left() < there.right() && there.left() < other.right())
                    .then(|| other.bottom() + clear - there.top())
            })
        })
        .fold(0., f32::max);
    if by.y > 0. {
        by.y += too_near.ceil();
    }
    by
}

/// How far on in its row a piece is, whether that is right of the relation, and its level.
type Standing = ((usize, f32), Option<bool>, Option<i32>);

/// Keep a single matching sign only when its place is unambiguous.
fn keep_single_sign(
    side: &Side,
    piece: &mut Vec<usize>,
    other: &Side,
    there: &[usize],
    rest: &mut Vec<usize>,
) {
    let [single] = there else { return };
    if piece.len() <= 1 {
        return;
    }
    let look = other.cut.pieces.signs[*single].look;
    let mut matching = piece
        .iter()
        .copied()
        .filter(|&i| side.cut.pieces.signs[i].look == look);
    if let Some(sign) = matching.next()
        && matching.next().is_none()
    {
        // Only strip a fraction around its factor. In a power the exponent
        // stands beside the base and is part of what changed.
        let middle = side.sign_box(sign).center();
        let stacked = piece.iter().any(|&other| {
            let there = side.sign_box(other);
            there.bottom() < middle.y && there.left() <= middle.x && middle.x <= there.right()
        });
        if !stacked {
            return;
        }
        rest.extend(piece.iter().copied().filter(|&i| i != sign));
        *piece = vec![sign];
    }
}

/// Which pieces moved, and were not only carried along as the row closed up or made room: those
/// that crossed the equals sign, went into or out of a power or a fraction, or changed places. Where
/// the page has cut a row, a piece is where it would be in one line.
fn moved(
    above: &Side,
    target: &Side,
    above_axis: Option<Bounds<f32>>,
    target_axis: Option<Bounds<f32>>,
    pairs: &[(String, Vec<usize>, Vec<usize>, bool)],
) -> Vec<bool> {
    let place = |side: &Side, axis: Option<Bounds<f32>>, signs: &[usize]| {
        let around = side.box_of(signs)?.center();
        let line = signs.first().map_or(0, |&sign| side.line_of(sign));
        let is_further = line > 0;
        let axis = axis.map(|axis| {
            let start = side.start_of(line).filter(|_| is_further);
            start.unwrap_or(axis).center()
        });
        let is_right = axis.map(|axis| is_further || around.x > axis.x);
        // Above the line of the row, on it or below it.
        let level = axis.map(|axis| {
            let off = (around.y - axis.y) / side.per_em;
            if off < -0.3 {
                -1
            } else if off > 0.3 {
                1
            } else {
                0
            }
        });
        Some(((line, around.x), is_right, level))
    };
    let places = pairs
        .iter()
        .map(|(_, a, b, _)| Some((place(above, above_axis, a)?, place(target, target_axis, b)?)))
        .collect::<Vec<_>>();
    let changed = |(from, to): &(Standing, Standing)| from.1 != to.1 || from.2 != to.2;
    places
        .iter()
        .map(|mine| {
            mine.is_some_and(|mine| {
                changed(&mine)
                    || places.iter().flatten().any(|other| {
                        let before = mine.0.0.partial_cmp(&other.0.0);
                        let after = mine.1.0.partial_cmp(&other.1.0);
                        !changed(other)
                            && before.is_some_and(|order| after == Some(order.reverse()))
                            && before != after
                    })
            })
        })
        .collect()
}

/// Gives each piece a way that goes through no sign: straight if that is clear, one direction
/// after the other into or out of a power, or else over or under what stands there.
fn find_ways(travellers: &mut [Traveller], obstacles: &[Bounds<f32>], per_em: f32) {
    let distance = |traveller: &Traveller| traveller.by.x.hypot(traveller.by.y);
    let mut order = (0..travellers.len()).collect::<Vec<_>>();
    order.sort_by(|&a, &b| distance(&travellers[a]).total_cmp(&distance(&travellers[b])));
    let mut settled: Vec<usize> = Vec::new();
    for index in order {
        if travellers[index].stands() {
            settled.push(index);
            continue;
        }
        let traveller = &travellers[index];
        let by = traveller.by;
        let lift = traveller.start.size.height.max(traveller.end.size.height);
        let mut ways = Vec::new();
        if by.x.abs() > 0.2 * per_em && by.y.abs() > 0.2 * per_em {
            // Up into a power: across first. Down out of one: down first.
            ways.push(Way::Legs {
                across_first: by.y < 0.,
            });
            ways.push(Way::Legs {
                across_first: by.y >= 0.,
            });
        }
        ways.push(Way::Straight);
        // Out of its line by as little as keeps it clear, over before under at the same
        // distance: more would take it into the words above or below the formula.
        for tenths in 5..=24 {
            let off = lift * tenths as f32 / 10.;
            ways.extend([Way::Round(-off), Way::Round(off)]);
        }
        // What touches it where it starts or ends is beside it, not in its way.
        let ends = [shrunk(traveller.start), shrunk(traveller.end)];
        let in_the_way = obstacles
            .iter()
            .map(|&sign| shrunk(sign))
            .filter(|sign| !ends.iter().any(|end| end.intersects(sign)))
            .map(|sign| with_air(sign, per_em))
            .collect::<Vec<_>>();
        let way = ways.into_iter().find(|&way| {
            (1..48).all(|step| {
                let e = step as f32 / 48.;
                let mine = shrunk(at_with(traveller, way, e));
                !in_the_way.iter().any(|sign| mine.intersects(sign))
                    && settled.iter().all(|&other| {
                        travellers[other].way == Way::Fade
                            || !mine.intersects(&with_air(shrunk(travellers[other].at(e)), per_em))
                    })
            })
        });
        travellers[index].way = way.unwrap_or(Way::Fade);
        settled.push(index);
    }
}

fn at_with(traveller: &Traveller, way: Way, e: f32) -> Bounds<f32> {
    let (across, down, lift) = way.at(e);
    let (start, end) = (traveller.start.center(), traveller.end.center());
    let width =
        traveller.start.size.width + (traveller.end.size.width - traveller.start.size.width) * e;
    let height =
        traveller.start.size.height + (traveller.end.size.height - traveller.start.size.height) * e;
    Bounds::new(
        point(
            start.x + (end.x - start.x) * across - width / 2.,
            start.y + (end.y - start.y) * down + lift - height / 2.,
        ),
        size(width, height),
    )
}

/// Some air, above and below, between a travelling piece and what it passes.
fn with_air(bounds: Bounds<f32>, per_em: f32) -> Bounds<f32> {
    Bounds::new(
        bounds.origin - point(0., 0.16 * per_em),
        size(bounds.size.width, bounds.size.height + 0.32 * per_em),
    )
}

/// Boxes include the margin of the picture, so side by side they may touch a little. Above one
/// another they may not, or a piece would graze the one it passes.
fn shrunk(bounds: Bounds<f32>) -> Bounds<f32> {
    let x = (bounds.size.width * 0.08).min(1.5);
    let y = 0.25;
    Bounds::new(
        bounds.origin + point(x, y),
        size(bounds.size.width - 2. * x, bounds.size.height - 2. * y),
    )
}

/// A hairline from under each piece that moved to above where it now is.
fn trails(
    above: &Side,
    target: &Side,
    moves: &[(Vec<usize>, Vec<usize>)],
    scale: f32,
) -> Vec<Vec<Point<f32>>> {
    use crate::names::ways::{APART, are_apart};
    let mut trails: Vec<Vec<Point<f32>>> = Vec::new();
    for (a, b) in moves {
        let (Some(from), Some(to)) = (above.box_of(a), target.box_of(b)) else {
            continue;
        };
        // Pieces that went together have one line.
        // Where the page has cut a row, a line would go through the other part of it.
        let is_behind = |side: &Side, signs: &[usize], around: Bounds<f32>, order: Ordering| {
            let line = signs.first().map_or(0, |&sign| side.line_of(sign));
            side.signs.iter().any(|&sign| {
                let other = side.sign_box(sign);
                side.line_of(sign).cmp(&line) == order
                    && other.left() < around.right()
                    && other.right() > around.left()
            })
        };
        if is_behind(above, a, from, Ordering::Greater) || is_behind(target, b, to, Ordering::Less)
        {
            continue;
        }
        let column = |side: &Side, around: Bounds<f32>| {
            side.signs
                .iter()
                .map(|&sign| side.sign_box(sign))
                .filter(|sign| sign.left() < around.right() && sign.right() > around.left())
                .fold(around, |all, sign| all.union(&sign))
        };
        let gap = (above.per_em / 12.).max(2.);
        let start = point(from.center().x, column(above, from).bottom() + gap);
        let end = point(to.center().x, column(target, to).top() - gap);
        let highest = target
            .box_of(&target.signs)
            .map_or(end.y, |signs| signs.top() - 2.);
        // A group can have an empty middle, or a fraction bar between
        // the sign and the gap. A line must point to a sign of its own.
        let reaches = |side: &Side, signs: &[usize], tip: Point<f32>| {
            signs.iter().any(|&sign| {
                let area = side.sign_box(sign);
                area.left() <= tip.x
                    && tip.x <= area.right()
                    && (area.top() - tip.y).max(tip.y - area.bottom()) <= gap + scale
            })
        };
        if !reaches(above, a, start) || !reaches(target, b, end) {
            continue;
        }
        let lowest = above
            .box_of(&above.signs)
            .map_or(start.y, |signs| signs.bottom() + 2.);
        let run = ((lowest + highest) / 2.).clamp(start.y.min(end.y), end.y.max(start.y));
        let points = rounded(&[start, point(start.x, run), point(end.x, run), end], 10.);
        // The middle of a narrow gap may still pass through a fraction,
        // especially where the line turns. Check the rounded path too.
        let touches = [above, target].into_iter().any(|side| {
            let clearance = (side.per_em / 19.).max(1.);
            side.signs.iter().any(|&sign| {
                let ink = side.sign_box(sign).dilate(clearance);
                points.windows(2).any(|pair| {
                    let [a, b] = [pair[0], pair[1]];
                    Bounds::from_corners(
                        point(a.x.min(b.x), a.y.min(b.y)),
                        point(a.x.max(b.x), a.y.max(b.y)),
                    )
                    .intersects(&ink)
                })
            })
        });
        if !touches
            && trails
                .iter()
                .all(|other| are_apart(other, &points, APART * scale))
        {
            trails.push(points);
        }
    }
    trails
}

/// The points of a line through `corners`, with each corner rounded by up to `radius`.
pub(crate) fn rounded(corners: &[Point<f32>], radius: f32) -> Vec<Point<f32>> {
    let mut points = Vec::new();
    let Some((&first, rest)) = corners.split_first() else {
        return points;
    };
    points.push(first);
    let length = |a: Point<f32>, b: Point<f32>| (b.x - a.x).hypot(b.y - a.y);
    let toward = |a: Point<f32>, b: Point<f32>, far: f32| {
        let share = far / length(a, b).max(0.001);
        point(a.x + (b.x - a.x) * share, a.y + (b.y - a.y) * share)
    };
    let mut before = first;
    // What the corner before has of the way to this one.
    let mut taken = 0.;
    for (&corner, &after) in rest.iter().zip(rest.iter().skip(1)) {
        let radius = (length(before, corner) - taken)
            .min(length(corner, after) / 2.)
            .min(radius);
        let (from, to) = (
            toward(corner, before, radius),
            toward(corner, after, radius),
        );
        for step in 0..=8 {
            let e = step as f32 / 8.;
            let lerp =
                |a: Point<f32>, b: Point<f32>| point(a.x + (b.x - a.x) * e, a.y + (b.y - a.y) * e);
            points.push(lerp(lerp(from, corner), lerp(corner, to)));
        }
        before = corner;
        taken = radius;
    }
    if let Some(&last) = rest.last() {
        points.push(last);
    }
    points
}

/// The first `share` of a line, by its length.
pub(crate) fn part_of(points: &[Point<f32>], share: f32) -> Vec<Point<f32>> {
    let length = |pair: &[Point<f32>]| (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y);
    let total: f32 = points.windows(2).map(length).sum();
    let mut left = total * share.clamp(0., 1.);
    let mut part = points.first().map_or_else(Vec::new, |&first| vec![first]);
    for pair in points.windows(2) {
        let long = length(pair);
        if long >= left {
            let along = left / long.max(0.001);
            part.push(point(
                pair[0].x + (pair[1].x - pair[0].x) * along,
                pair[0].y + (pair[1].y - pair[0].y) * along,
            ));
            break;
        }
        left -= long;
        part.push(pair[1]);
    }
    part
}

/// Pixels of the screen as the layout counts them.
pub(crate) fn logical(bounds: Bounds<f32>, scale: f32) -> Bounds<Pixels> {
    bounds.map(|value| px(value / scale))
}
