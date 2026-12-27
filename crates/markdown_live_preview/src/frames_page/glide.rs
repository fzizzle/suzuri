//! Between two settings: which of their shapes are the same one further on,
//! and where it is on the way. What does not go together, or would go too far,
//! is shown as in the nearest setting, so that a jump looks like a jump.

use std::borrow::Cow;

use super::{
    diagram::{Diagram, Kind, Shape},
    geometry::{Arc, Command, place},
};

/// How far a shape may move from one setting to the next, in units of the
/// canvas, before it counts as a jump.
const LONGEST_MOVE: f32 = 24.;
/// Stands for a shape that has no partner in the next setting.
pub(super) const ALONE: u16 = u16::MAX;
/// Beyond so many pairs of shapes, which no drawing has, only those at the
/// same place in both lists are looked at.
const MAX_COMPARED: usize = 250_000;

/// A place on the slider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Between {
    /// The real setting whose numbers and labels are shown.
    pub(crate) nearest: usize,
    /// The setting on the other side, and how much of the way to it.
    pub(crate) toward: Option<(usize, f32)>,
}

impl Between {
    /// `position` counts settings: 2.25 is a quarter of the way from the third
    /// to the fourth.
    pub(crate) fn at(diagram: &Diagram, position: f32) -> Self {
        /// Closer than this, nothing moves by a visible amount.
        const RESTS: f32 = 1e-3;
        let nearest = diagram.nearest(position);
        let amount = position - nearest as f32;
        let other = if amount > 0. {
            nearest + 1
        } else {
            nearest.wrapping_sub(1)
        };
        let is_between = amount.abs() > RESTS && other < diagram.setting_count();
        Self {
            nearest,
            toward: is_between.then_some((other, amount.abs())),
        }
    }
}

/// The shapes to draw at a place on the slider, with their numbers there.
pub(crate) fn shapes_at(diagram: &Diagram, between: Between) -> Vec<(&Shape, Cow<'_, [f32]>)> {
    let partners = between
        .toward
        .map(|(other, _)| partners_of(diagram, between.nearest, other))
        .unwrap_or_default();
    diagram
        .placed(between.nearest)
        .iter()
        .enumerate()
        .filter_map(|(index, id)| {
            let shape = diagram.shape(*id)?;
            let numbers = diagram.numbers(shape);
            let moved = between.toward.and_then(|(_, amount)| {
                let partner = partners.get(index).copied().filter(|other| other != id)?;
                let other = diagram.shape(partner)?;
                Some(blend(
                    diagram.commands(shape),
                    numbers,
                    diagram.numbers(other),
                    amount,
                ))
            });
            Some((shape, moved.map_or(Cow::Borrowed(numbers), Cow::Owned)))
        })
        .collect()
}

/// For each shape of a setting, the same one in the setting before or after it.
/// A shape on its own is its own partner.
fn partners_of(diagram: &Diagram, setting: usize, other: usize) -> Vec<u32> {
    let mut partners = diagram.placed(setting).to_vec();
    let others = diagram.placed(other);
    if other > setting {
        for (partner, index) in partners.iter_mut().zip(diagram.partners(setting)) {
            if let Some(other) = others.get(*index as usize) {
                *partner = *other;
            }
        }
    } else {
        for (other, index) in others.iter().zip(diagram.partners(other)) {
            if let Some(partner) = partners.get_mut(*index as usize) {
                *partner = *other;
            }
        }
    }
    partners
}

fn blend(commands: &[Command], from: &[f32], to: &[f32], amount: f32) -> Vec<f32> {
    let mut numbers = from
        .iter()
        .zip(to)
        .map(|(from, to)| from + (to - from) * amount)
        .collect::<Vec<_>>();
    let mut start = 0;
    for command in commands {
        if *command == Command::Arc {
            const TURN: usize = 4;
            const START: usize = 5;
            for index in [start + TURN, start + START] {
                if let (Some(from), Some(to), Some(number)) =
                    (from.get(index), to.get(index), numbers.get_mut(index))
                {
                    *number = from + shortest_turn(*from, *to) * amount;
                }
            }
        }
        start += command.number_count();
    }
    numbers
}

/// Two angles are never more than half a turn apart.
fn shortest_turn(from: f32, to: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (to - from + PI).rem_euclid(TAU) - PI
}

/// For each setting except the last, the partners its shapes have in the next.
pub(super) fn pair_settings(diagram: &Diagram) -> Vec<u16> {
    let mut partners = Vec::new();
    for setting in 0..diagram.setting_count() {
        partners.extend(pair(
            diagram,
            diagram.placed(setting),
            diagram.placed(setting + 1),
        ));
    }
    partners
}

/// Pairs shapes in their order, so that as many as possible go on as little
/// moved as possible: where an arrow is missing in one setting, the others
/// still find their own.
fn pair(diagram: &Diagram, from: &[u32], to: &[u32]) -> Vec<u16> {
    let mut partners = vec![ALONE; from.len()];
    let first = from.iter().zip(to).take_while(|(a, b)| a == b).count();
    let last = from
        .iter()
        .rev()
        .zip(to.iter().rev())
        .take(from.len().min(to.len()) - first)
        .take_while(|(a, b)| a == b)
        .count();
    for index in 0..first {
        partners[index] = index as u16;
    }
    for index in 0..last {
        partners[from.len() - 1 - index] = (to.len() - 1 - index) as u16;
    }
    let from = &from[first..from.len() - last];
    let to = &to[first..to.len() - last];

    if from.len() * to.len() > MAX_COMPARED {
        for (index, (a, b)) in from.iter().zip(to).enumerate() {
            if closeness(diagram, *a, *b).is_some() {
                partners[first + index] = (first + index) as u16;
            }
        }
        return partners;
    }

    // The best total for the shapes from here to the end of both lists.
    let width = to.len() + 1;
    let mut best = vec![0_f32; (from.len() + 1) * width];
    let mut pairs = vec![None; from.len() * width];
    for (row, a) in from.iter().enumerate().rev() {
        for (column, b) in to.iter().enumerate().rev() {
            let cell = row * width + column;
            let close = closeness(diagram, *a, *b);
            let paired = close.map_or(f32::MIN, |close| close + best[cell + width + 1]);
            let unpaired = best[cell + 1].max(best[cell + width]);
            best[cell] = paired.max(unpaired);
            pairs[cell] = (paired >= unpaired).then_some(close).flatten();
        }
    }
    let (mut row, mut column) = (0, 0);
    while row < from.len() && column < to.len() {
        let cell = row * width + column;
        if pairs[cell].is_some() {
            partners[first + row] = (first + column) as u16;
            row += 1;
            column += 1;
        } else if best[cell + width] >= best[cell + 1] {
            row += 1;
        } else {
            column += 1;
        }
    }
    partners
}

/// From 1 for a shape that may be the same one far on to 2 for one that has not
/// moved, or `None` if it is another shape.
fn closeness(diagram: &Diagram, from: u32, to: u32) -> Option<f32> {
    if from == to {
        return Some(2.);
    }
    let (from, to) = (diagram.shape(from)?, diagram.shape(to)?);
    let has_same_form = match (from.kind, to.kind) {
        // What a label says may change on the way, as a number does.
        (Kind::Text(_), Kind::Text(_)) | (Kind::MoreText(_), Kind::MoreText(_)) => true,
        (from, to) => from == to,
    };
    if !has_same_form || from.paint != to.paint {
        return None;
    }
    let distance = longest_move(
        from.kind,
        diagram.commands(from),
        diagram.numbers(from),
        diagram.numbers(to),
    );
    let says_the_same = if from.kind == to.kind { 0.5 } else { 0. };
    (distance <= LONGEST_MOVE).then(|| 1. + says_the_same + 0.5 * (1. - distance / LONGEST_MOVE))
}

/// How far any point of a shape goes from one setting to the next.
fn longest_move(kind: Kind, commands: &[Command], from: &[f32], to: &[f32]) -> f32 {
    match (kind, from, to) {
        (
            Kind::Rectangle,
            &[x, y, width, height, ..],
            &[other_x, other_y, other_width, other_height, ..],
        ) => [
            place(x, y).distance(place(other_x, other_y)),
            place(x + width, y + height)
                .distance(place(other_x + other_width, other_y + other_height)),
        ]
        .into_iter()
        .fold(0., f32::max),
        (Kind::Ellipse, &[x, y, across, down], &[other_x, other_y, other_across, other_down]) => {
            place(x, y).distance(place(other_x, other_y))
                + (other_across - across).abs().max((other_down - down).abs())
        }
        (Kind::Text(_) | Kind::MoreText(_), &[x, y], &[other_x, other_y]) => {
            place(x, y).distance(place(other_x, other_y))
        }
        (Kind::Path(_), from, to) => {
            let mut longest: f32 = 0.;
            let mut start = 0;
            for command in commands {
                let end = start + command.number_count();
                let (Some(from), Some(to)) = (from.get(start..end), to.get(start..end)) else {
                    return f32::INFINITY;
                };
                longest = longest.max(longest_command_move(from, to));
                start = end;
            }
            longest
        }
        _ => f32::INFINITY,
    }
}

fn longest_command_move(from: &[f32], to: &[f32]) -> f32 {
    if let (Ok(from), Ok(to)) = (<[f32; 7]>::try_from(from), <[f32; 7]>::try_from(to)) {
        // The centers of flat arcs can be far apart when the arcs are not, but
        // on the way the arc would leave the place where both are.
        let (from, to) = (Arc::from_numbers(from), Arc::from_numbers(to));
        return [0., 0.5, 1.]
            .into_iter()
            .map(|part| from.at(part).distance(to.at(part)))
            .fold(from.center.distance(to.center), f32::max);
    }
    from.chunks_exact(2)
        .zip(to.chunks_exact(2))
        .map(|pair| match pair {
            (&[x, y], &[other_x, other_y]) => place(x, y).distance(place(other_x, other_y)),
            _ => f32::INFINITY,
        })
        .fold(0., f32::max)
}
