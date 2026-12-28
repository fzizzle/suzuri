//! Placing label slots along a row and routing hairlines from signs to labels.

use std::ops::Range;

use gpui::{Bounds, Point, point};

use super::ways;
use crate::moves::{Side, rounded};

/// Where the hairline of a place leaves the row, from its own side of it outwards: straight from
/// the middle of the sign, or past whatever stands between it and the edge of the row.
pub(crate) fn foot(side: &Side, place: &[usize], is_above: bool, unit: f32) -> Vec<Point<f32>> {
    let Some(around) = side.box_of(place) else {
        return Vec::new();
    };
    let gap = 2. * unit;
    let others = side
        .signs
        .iter()
        .filter(|sign| !place.contains(sign))
        .map(|&sign| side.sign_box(sign))
        // Those on the way out.
        .filter(|other| {
            if is_above {
                other.top() < around.top()
            } else {
                other.bottom() > around.bottom()
            }
        })
        .collect::<Vec<_>>();
    let center = around.center();
    let start = if is_above {
        around.top() - gap
    } else {
        around.bottom() + gap
    };
    let is_in_the_way = |x: f32| {
        others
            .iter()
            .filter(|other| other.left() < x && x < other.right())
            .map(|other| other.left())
            .reduce(f32::min)
    };
    let Some(mut beside) = is_in_the_way(center.x) else {
        return vec![point(center.x, start)];
    };
    // Out to the left of the sign, and down past all that stands under it.
    let mut x = beside.min(around.left()) - 3. * unit;
    while let Some(more) = is_in_the_way(x) {
        beside = more;
        x = beside - 3. * unit;
    }
    vec![point(around.left() - unit, center.y), point(x, center.y)]
}

/// Where a label goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Slot {
    /// Of its middle.
    pub(crate) center: f32,
    pub(crate) width: f32,
    /// 0 for the line next to the row, 1 for the one beyond it.
    pub(crate) line: usize,
}

/// The measures a line of labels is made to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Room {
    /// The column of the note's text.
    pub(crate) column: (f32, f32),
    /// As far as labels may reach on both sides.
    pub(crate) edges: (f32, f32),
    pub(crate) widest: f32,
    pub(crate) narrowest: f32,
    pub(crate) gap: f32,
}

/// Puts labels side by side in the order of their signs, each as near its own as the others
/// allow, or in even columns where that fits. A second line is only made where one does not hold
/// them. `anchors` are where the hairlines start, `natural` how wide each label would be.
pub(crate) fn arrange(anchors: &[f32], natural: &[f32], room: Room) -> Vec<Slot> {
    let count = anchors.len();
    let mut widths = natural
        .iter()
        .map(|width| width.min(room.widest))
        .collect::<Vec<_>>();
    if count == 0 {
        return Vec::new();
    }
    let (low, high) = room.edges;
    let gaps = room.gap * (count - 1) as f32;
    let available = high - low;
    if widths.iter().sum::<f32>() + gaps > available {
        let each = (available - gaps) / count as f32;
        if each >= room.narrowest {
            widths.iter_mut().for_each(|width| *width = width.min(each));
        }
    }
    let total = widths.iter().sum::<f32>() + gaps;
    if total <= available + 0.5 {
        let (start, end) = room.column;
        let column = end - start;
        let widest = widths.iter().copied().fold(0., f32::max);
        // The even columns have to end inside the edges too.
        let fits = start + column * 0.105 - widest / 2. >= low - 0.5
            && start + column * 0.895 + widest / 2. <= high + 0.5;
        let is_spread = count > 2 && widest + room.gap < 0.79 * column / (count - 1) as f32;
        let centers = if is_spread && fits {
            (0..count)
                .map(|index| start + column * (0.105 + 0.79 * index as f32 / (count - 1) as f32))
                .collect()
        } else {
            settle(anchors, &widths, room)
        };
        return centers
            .into_iter()
            .zip(widths)
            .map(|(center, width)| Slot {
                center,
                width,
                line: 0,
            })
            .collect();
    }
    // Two lines, each label over the gap between two of the other line, so that the hairlines of
    // the outer line pass between those of the inner. Each may be as wide as two places less a
    // gap, and the first and the last still end at the edges.
    let each = (2. * available - room.gap * (count - 1) as f32) / (count + 1) as f32;
    let spacing = (available - each) / (count - 1).max(1) as f32;
    natural
        .iter()
        .enumerate()
        .map(|(index, natural)| Slot {
            center: low + each / 2. + spacing * index as f32,
            width: natural.min(room.widest).min(each),
            line: index % 2,
        })
        .collect()
}

/// The centres nearest to `anchors` at which labels of these widths neither overlap nor leave the
/// edges.
pub(crate) fn settle(anchors: &[f32], widths: &[f32], room: Room) -> Vec<f32> {
    // Where each begins when they stand side by side from nought.
    let mut offsets = Vec::with_capacity(widths.len());
    let mut total = 0.;
    for width in widths {
        offsets.push(total + width / 2.);
        total += width + room.gap;
    }
    total -= room.gap;
    // Neighbours that would have to pass each other move together.
    let mut pools: Vec<(f32, usize)> = Vec::new();
    for (anchor, offset) in anchors.iter().zip(&offsets) {
        pools.push((anchor - offset, 1));
        while let [.., (before, many), (last, count)] = pools.as_slice()
            && before / *many as f32 > last / *count as f32
        {
            let merged = (before + last, many + count);
            pools.truncate(pools.len() - 2);
            pools.push(merged);
        }
    }
    let (low, high) = room.edges;
    pools
        .into_iter()
        .flat_map(|(sum, count)| {
            let start = (sum / count as f32).min(high - total).max(low);
            std::iter::repeat_n(start, count)
        })
        .zip(offsets)
        .map(|(start, offset)| start + offset)
        .collect()
}

/// The hairlines from the feet of the signs to their labels, and how far from the row the labels
/// begin. A line that has to go sideways does so on a level of its own: those furthest out turn
/// first, so that no two cross. `from` is the edge of the row and `direction` 1 downwards.
pub(crate) fn wires(
    feet: &[Vec<Point<f32>>],
    centers: &[f32],
    from: f32,
    direction: f32,
    unit: f32,
) -> (Vec<Vec<Point<f32>>>, f32) {
    let way = feet
        .iter()
        .zip(centers)
        .map(|(foot, center)| {
            let x = foot.last().map_or(*center, |point| point.x);
            if (center - x).abs() < 4. * unit {
                0
            } else if *center < x {
                -1
            } else {
                1
            }
        })
        .collect::<Vec<i32>>();
    let level = way
        .iter()
        .enumerate()
        .map(|(index, side)| {
            let same = |other: &&i32| **other == *side;
            match side {
                -1 => way[..index].iter().filter(same).count(),
                1 => way[index + 1..].iter().filter(same).count(),
                _ => 0,
            }
        })
        .collect::<Vec<_>>();
    let deepest = level.iter().copied().max().unwrap_or(0);
    let step = if deepest > 2 {
        (26. / deepest as f32).max(ways::APART)
    } else {
        13.
    };
    let reach = if way.iter().any(|way| *way != 0) {
        30. + step * deepest.max(1) as f32
    } else {
        22.
    };
    let end = from + direction * reach * unit;
    let lines = feet
        .iter()
        .zip(centers)
        .zip(way.iter().zip(&level))
        .map(|((foot, &center), (&way, &level))| {
            let turn = from + direction * (12. + level as f32 * step) * unit;
            wire(foot, center, (way != 0).then_some(turn), end, unit)
        })
        .collect();
    (lines, end)
}

/// The hairline from a foot to `end`, over to `center` at the height of `turn` if it turns.
pub(super) fn wire(
    foot: &[Point<f32>],
    center: f32,
    turn: Option<f32>,
    end: f32,
    unit: f32,
) -> Vec<Point<f32>> {
    let Some(&start) = foot.last() else {
        return Vec::new();
    };
    let mut corners = foot.to_vec();
    // Where the foot ends it goes on as before. To round that off would take it back a little.
    if foot.iter().rev().nth(1).is_some_and(|at| at.x == start.x) {
        corners.pop();
    }
    if let Some(turn) = turn {
        corners.push(point(start.x, turn));
        corners.push(point(center, turn));
        corners.push(point(center, end));
    } else {
        corners.push(point(start.x, end));
    }
    rounded(&corners, 9. * unit)
}

/// The pieces of a hairline that are left where it goes across lines of text: it stops before
/// their letters and goes on after them. `least` is how long a piece has to be.
pub(crate) fn between_letters(
    line: &[Point<f32>],
    letters: &[Bounds<f32>],
    least: f32,
) -> Vec<Vec<Point<f32>>> {
    let mut pieces = vec![Vec::new()];
    for ends in line.windows(2) {
        let at = |share: f32| ends[0] + (ends[1] - ends[0]) * share;
        let hidden = letters.iter().filter_map(|text| inside(ends, text));
        let mut hidden = hidden.collect::<Vec<_>>();
        hidden.sort_by(|a, b| a.start.total_cmp(&b.start));
        // Up to where all is told of this stretch.
        let mut told = 0.;
        for hidden in hidden.into_iter().chain([1.0..1.0]) {
            if hidden.start > told
                && let Some(piece) = pieces.last_mut()
            {
                if piece.is_empty() {
                    piece.push(at(told));
                }
                piece.push(at(hidden.start));
            }
            if hidden.end > hidden.start {
                pieces.push(Vec::new());
            }
            told = hidden.end.max(told);
        }
    }
    pieces.retain(|piece| {
        let long = |ends: &[Point<f32>]| (ends[1].x - ends[0].x).hypot(ends[1].y - ends[0].y);
        piece.windows(2).map(long).sum::<f32>() >= least
    });
    pieces
}

/// Which share of the way between two points is inside a place.
fn inside(ends: &[Point<f32>], place: &Bounds<f32>) -> Option<Range<f32>> {
    let (mut start, mut end) = (0f32, 1f32);
    for (from, to, low, high) in [
        (ends[0].x, ends[1].x, place.left(), place.right()),
        (ends[0].y, ends[1].y, place.top(), place.bottom()),
    ] {
        let way = to - from;
        if way.abs() < 0.001 {
            if from <= low || from >= high {
                return None;
            }
            continue;
        }
        let (first, last) = ((low - from) / way, (high - from) / way);
        start = start.max(first.min(last));
        end = end.min(first.max(last));
    }
    (start < end).then_some(start..end)
}
