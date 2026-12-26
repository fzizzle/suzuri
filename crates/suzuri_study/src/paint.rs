//! Puts the strokes of a look on the screen: the page dims, and the pieces are drawn.

use gpui::{
    App, Bounds, Corners, Hsla, PathBuilder, Pixels, Point, ScaledPixels, TransformationMatrix,
    Window, fill, point, px, size,
};
use markdown_live_preview::TintedBox;
use util::ResultExt as _;

use crate::moves::{Stroke, logical};

/// How much a row is dimmed that nothing is looked at in.
pub(crate) const PAGE_DIM: f32 = 0.58;
/// The other rows of the two formulas, a little less.
pub(crate) const ROW_DIM: f32 = 0.38;

/// How much the page is dimmed, from top to bottom: the bands that differ from [`PAGE_DIM`], in
/// pixels of the screen. Where two overlap, the less dimmed counts.
#[derive(Clone, Debug, Default)]
pub(crate) struct Bands(pub(crate) Vec<(f32, f32, f32)>);

impl Bands {
    pub(crate) fn at(&self, y: f32) -> f32 {
        self.0
            .iter()
            .filter(|(top, bottom, _)| (*top..*bottom).contains(&y))
            .map(|(_, _, dim)| *dim)
            .fold(PAGE_DIM, f32::min)
    }

    /// The one that counts for something that is written over several heights and is dimmed as a
    /// whole: the least of them.
    pub(crate) fn over(&self, lines: &[Bounds<f32>]) -> f32 {
        self.0
            .iter()
            .filter(|(top, bottom, _)| {
                let mut lines = lines.iter();
                lines.any(|line| line.top() < *bottom && line.bottom() > *top)
            })
            .map(|(_, _, dim)| *dim)
            .fold(PAGE_DIM, f32::min)
    }
}

/// A part of the page that is dimmed as a whole, also where the bands around it change.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Even {
    pub(crate) bounds: Bounds<f32>,
    /// What it is dimmed by with the bands before and with those after.
    pub(crate) before: f32,
    pub(crate) after: f32,
}

/// A part of the page that stays as it is, such as a figure.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hole {
    /// In whole pixels of the screen.
    pub(crate) bounds: Bounds<f32>,
    /// How much of the dimming is still on it, while it comes clear.
    pub(crate) left: f32,
}

/// A tinted box in pixels of the screen, with its colour and the radius of its corners.
pub(crate) fn on_screen(boxes: &[TintedBox], scale: f32) -> Vec<(Bounds<f32>, Hsla, f32)> {
    boxes
        .iter()
        .map(|tinted| {
            let at = |value: Pixels| (value.as_f32() * scale).round();
            let bounds = Bounds::from_corners(
                point(at(tinted.bounds.left()), at(tinted.bounds.top())),
                point(at(tinted.bounds.right()), at(tinted.bounds.bottom())),
            );
            (bounds, tinted.color, tinted.corner.as_f32() * scale)
        })
        .collect()
}

fn edges(from: f32, to: f32, more: impl Iterator<Item = f32>) -> Vec<f32> {
    let mut edges = more
        .map(f32::round)
        .filter(|edge| *edge > from && *edge < to)
        .chain([from, to])
        .collect::<Vec<_>>();
    edges.sort_by(f32::total_cmp);
    edges.dedup();
    edges
}

/// Lays over `area` the paper that is there, on a tinted box the colour of the box, as strongly as
/// `strength` says for each height. `heights` are where that changes. What is `even` has a strength
/// of its own.
fn over(
    area: Bounds<f32>,
    heights: impl Iterator<Item = f32>,
    strength: impl Fn(f32) -> f32,
    boxes: &[(Bounds<f32>, Hsla)],
    page: Hsla,
    holes: &[Hole],
    even: &[(Bounds<f32>, f32)],
) -> Vec<Stroke> {
    let (left, right) = (area.left().floor(), area.right().ceil());
    let (top, bottom) = (area.top().floor(), area.bottom().ceil());
    let cuts = || {
        boxes
            .iter()
            .map(|(bounds, _)| *bounds)
            .chain(holes.iter().map(|hole| hole.bounds))
            .chain(even.iter().map(|(bounds, _)| *bounds))
    };
    let rows = edges(
        top,
        bottom,
        heights.chain(cuts().flat_map(|b| [b.top(), b.bottom()])),
    );
    let columns = edges(left, right, cuts().flat_map(|b| [b.left(), b.right()]));
    let mut fills = Vec::new();
    for row in rows.windows(2) {
        let middle = (row[0] + row[1]) / 2.;
        let strength = strength(middle);
        for column in columns.windows(2) {
            let center = point((column[0] + column[1]) / 2., middle);
            // The inner of two boxes is told after the outer.
            let paper = boxes
                .iter()
                .rev()
                .find(|(bounds, _)| bounds.contains(&center))
                .map_or(page, |(_, color)| *color);
            let left = holes
                .iter()
                .filter(|hole| hole.bounds.contains(&center))
                .map(|hole| hole.left)
                .fold(1., f32::min);
            let own = even.iter().find(|(bounds, _)| bounds.contains(&center));
            let strength = own.map_or(strength, |(_, own)| *own) * left;
            if strength <= 0. {
                continue;
            }
            fills.push(Stroke::Fill {
                corners: Corners::default(),
                bounds: Bounds::from_corners(point(column[0], row[0]), point(column[1], row[1])),
                color: paper.opacity(strength),
            });
        }
    }
    fills
}

/// The fills that dim the text area, part way from the bands `before` to the bands `after`. On a
/// tinted box the dimming is in the colour of the box.
pub(crate) fn dim(
    area: Bounds<f32>,
    before: &Bands,
    after: &Bands,
    turned: f32,
    presence: f32,
    boxes: &[TintedBox],
    scale: f32,
    page: Hsla,
    holes: &[Hole],
    even: &[Even],
) -> Vec<Stroke> {
    let heights = before
        .0
        .iter()
        .chain(&after.0)
        .flat_map(|(top, bottom, _)| [*top, *bottom]);
    let between = |before: f32, after: f32| (before + (after - before) * turned) * presence;
    let strength = |y: f32| between(before.at(y), after.at(y));
    let even = even
        .iter()
        .map(|one| (one.bounds, between(one.before, one.after)))
        .collect::<Vec<_>>();
    let boxes = on_screen(boxes, scale)
        .into_iter()
        .map(|(bounds, color, _)| (bounds, color))
        .collect::<Vec<_>>();
    over(area, heights, strength, &boxes, page, holes, &even)
}

/// How the tinted boxes around a row make room for what is put below it, or above it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Growth {
    /// A point of the row. All in pixels of the screen.
    pub(crate) row: Point<f32>,
    /// How far the ground of the innermost box has to reach.
    pub(crate) foot: f32,
    pub(crate) is_above: bool,
    /// How much of the way there it is.
    pub(crate) grown: f32,
    /// The most that a box around another keeps between their ends.
    pub(crate) margin: f32,
    /// How far out something in the boxes reaches that stays in sight.
    pub(crate) stays: f32,
}

/// Where the ends of the boxes that hold a row come to for something that ends at `foot`. `ends` are
/// where they are, told from the outer to the inner, and `way` is 1 downwards and -1 upwards.
pub(crate) fn grown_ends(ends: &[f32], foot: f32, way: f32, margin: f32) -> Vec<f32> {
    let further = |a: f32, b: f32| if (a - b) * way > 0. { a } else { b };
    let Some(&inner) = ends.last() else {
        return Vec::new();
    };
    let reached = further(foot.round(), inner);
    let of_box = |&own: &f32| {
        let kept = ((own - inner) * way).clamp(0., margin);
        further(reached + way * kept, own)
    };
    ends.iter().map(of_box).collect()
}

/// The fills that hide `areas`, on one side of a row, under the paper that is there. The boxes that
/// hold the row of `growth` reach on as far as it says, each with its own corner; those around it
/// keep around it.
pub(crate) fn cover(
    areas: &[Bounds<f32>],
    boxes: &[TintedBox],
    scale: f32,
    page: Hsla,
    strength: f32,
    hole: Option<Hole>,
    growth: Growth,
) -> Vec<Stroke> {
    let Growth {
        row,
        foot,
        is_above,
        grown,
        margin,
        stays,
    } = growth;
    // Downwards is forwards, unless the room is made above.
    let way = if is_above { -1. } else { 1. };
    let end = |bounds: &Bounds<f32>| {
        if is_above {
            bounds.top()
        } else {
            bounds.bottom()
        }
    };
    let further = |a: f32, b: f32| if (a - b) * way > 0. { a } else { b };
    let reach = areas.iter().map(end).reduce(further);
    let mut boxes = on_screen(boxes, scale);
    // Told from the outer to the inner.
    let holding = (0..boxes.len())
        .filter(|&at| boxes[at].0.contains(&row))
        .collect::<Vec<_>>();
    let mut grounds = Vec::new();
    let ends = holding.iter().map(|&at| end(&boxes[at].0));
    let ends = grown_ends(&ends.collect::<Vec<_>>(), foot, way, margin);
    for (&at, new) in holding.iter().zip(ends) {
        let (bounds, color, corner) = &mut boxes[at];
        let own = end(bounds);
        let is_reached = reach.is_none_or(|reach| (reach - (own - way * 2. * *corner)) * way > 0.);
        if new == own && !is_reached {
            // Its end stays as the page has it, with what stands there.
            continue;
        }
        let new = (own + (new - own) * grown).round();
        // The corner is painted round over the paper around, so the box stops short of it.
        let short = new - way * (2. * *corner);
        let short = further(short, stays);
        let short = if (short - new) * way > 0. { new } else { short };
        let radius = *corner;
        let corners = if is_above {
            Corners {
                top_left: radius,
                top_right: radius,
                ..Corners::default()
            }
        } else {
            Corners {
                bottom_left: radius,
                bottom_right: radius,
                ..Corners::default()
            }
        };
        grounds.push(Stroke::Fill {
            bounds: Bounds::from_corners(
                point(bounds.left(), short.min(new)),
                point(bounds.right(), short.max(new)),
            ),
            color: color.opacity(strength),
            corners,
        });
        let (top, bottom) = if is_above {
            (short, bounds.bottom())
        } else {
            (bounds.top(), short)
        };
        *bounds = Bounds::from_corners(point(bounds.left(), top), point(bounds.right(), bottom));
    }
    let flat = boxes
        .into_iter()
        .map(|(bounds, color, _)| (bounds, color))
        .collect::<Vec<_>>();
    let mut fills = Vec::new();
    for area in areas {
        let none = std::iter::empty();
        let more = over(*area, none, |_| strength, &flat, page, hole.as_slice(), &[]);
        fills.extend(more);
    }
    if strength > 0. {
        fills.extend(grounds);
    }
    fills
}

/// Paints strokes that are given in pixels of the screen.
pub(crate) fn paint(strokes: &[Stroke], window: &mut Window, cx: &mut App) {
    let scale = window.scale_factor();
    for stroke in strokes {
        match stroke {
            Stroke::Fill {
                bounds,
                color,
                corners,
            } => {
                let radii = corners.map(|radius| px(radius / scale));
                window.paint_quad(fill(logical(*bounds, scale), *color).corner_radii(radii));
            }
            Stroke::Sign {
                sprite,
                offset,
                scale: grown,
                color,
            } => {
                let moved = Bounds::new(sprite.place.origin + *offset, sprite.place.size);
                let transformation = if (grown - 1.).abs() < 0.001 {
                    TransformationMatrix::unit()
                } else {
                    let middle = moved.center();
                    let there = point(ScaledPixels(middle.x), ScaledPixels(middle.y));
                    let back = point(ScaledPixels(-middle.x), ScaledPixels(-middle.y));
                    TransformationMatrix::unit()
                        .translate(there)
                        .scale(size(*grown, *grown))
                        .translate(back)
                };
                window
                    .paint_svg(
                        logical(moved, scale),
                        sprite.name.clone(),
                        Some(&sprite.data),
                        transformation,
                        *color,
                        cx,
                    )
                    .log_err();
            }
            Stroke::Line { points, color } => {
                let at = |p: &Point<f32>| point(px(p.x / scale), px(p.y / scale));
                let Some((first, rest)) = points.split_first() else {
                    continue;
                };
                if rest.is_empty() {
                    continue;
                }
                let mut path = PathBuilder::stroke(px(1.1));
                path.move_to(at(first));
                for point in rest {
                    path.line_to(at(point));
                }
                if let Some(path) = path.build().log_err() {
                    window.paint_path(path, *color);
                }
            }
        }
    }
}
