//! Puts the strokes of a look on the screen: the page dims, and the pieces are drawn.

use gpui::{
    App, Bounds, Hsla, PathBuilder, Pixels, Point, ScaledPixels, TransformationMatrix, Window,
    fill, point, px, size,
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
}

/// A part of the page that stays as it is, such as a figure.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hole {
    /// In whole pixels of the screen.
    pub(crate) bounds: Bounds<f32>,
    /// How much of the dimming is still on it, while it comes clear.
    pub(crate) left: f32,
}

/// A tinted box in pixels of the screen.
fn on_screen(boxes: &[TintedBox], scale: f32) -> Vec<(Bounds<f32>, Hsla)> {
    boxes
        .iter()
        .map(|tinted| {
            let at = |value: Pixels| (value.as_f32() * scale).round();
            let bounds = Bounds::from_corners(
                point(at(tinted.bounds.left()), at(tinted.bounds.top())),
                point(at(tinted.bounds.right()), at(tinted.bounds.bottom())),
            );
            (bounds, tinted.color)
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
/// `strength` says for each height. `heights` are where that changes.
fn over(
    area: Bounds<f32>,
    heights: impl Iterator<Item = f32>,
    strength: impl Fn(f32) -> f32,
    boxes: &[(Bounds<f32>, Hsla)],
    page: Hsla,
    hole: Option<Hole>,
) -> Vec<Stroke> {
    let (left, right) = (area.left().floor(), area.right().ceil());
    let (top, bottom) = (area.top().floor(), area.bottom().ceil());
    let cuts = || {
        boxes
            .iter()
            .map(|(bounds, _)| *bounds)
            .chain(hole.map(|hole| hole.bounds))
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
        if strength <= 0. {
            continue;
        }
        for column in columns.windows(2) {
            let center = point((column[0] + column[1]) / 2., middle);
            // The inner of two boxes is told after the outer.
            let paper = boxes
                .iter()
                .rev()
                .find(|(bounds, _)| bounds.contains(&center))
                .map_or(page, |(_, color)| *color);
            let strength = match hole {
                Some(hole) if hole.bounds.contains(&center) => strength * hole.left,
                _ => strength,
            };
            if strength <= 0. {
                continue;
            }
            fills.push(Stroke::Fill {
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
    hole: Option<Hole>,
) -> Vec<Stroke> {
    let heights = before
        .0
        .iter()
        .chain(&after.0)
        .flat_map(|(top, bottom, _)| [*top, *bottom]);
    let strength = |y: f32| (before.at(y) + (after.at(y) - before.at(y)) * turned) * presence;
    let boxes = on_screen(boxes, scale);
    over(area, heights, strength, &boxes, page, hole)
}

/// The fills that hide `area` under the paper that is there.
pub(crate) fn cover(
    area: Bounds<f32>,
    boxes: &[TintedBox],
    scale: f32,
    page: Hsla,
    strength: f32,
    hole: Option<Hole>,
) -> Vec<Stroke> {
    let none = std::iter::empty();
    let boxes = on_screen(boxes, scale);
    over(area, none, |_| strength, &boxes, page, hole)
}

/// Paints strokes that are given in pixels of the screen.
pub(crate) fn paint(strokes: &[Stroke], window: &mut Window, cx: &mut App) {
    let scale = window.scale_factor();
    for stroke in strokes {
        match stroke {
            Stroke::Fill { bounds, color } => {
                window.paint_quad(fill(logical(*bounds, scale), *color));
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
