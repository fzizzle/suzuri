use pretty_assertions::assert_eq;

use super::*;
use crate::names::ways::{APART, Way, are_apart, ink_of, straight, ways};

/// Each with the signs that have a name, from left to right.
const ROWS: [(&str, &[&str]); 8] = [
    (r"R = \frac{qL}{2}", &["R", "q", "L"]),
    (r"I = \frac{b h^3}{12} = 7", &["I", "b", "h"]),
    (r"w = \frac{q L^3 x}{24}", &["w", "q", "L", "x"]),
    (r"a = \frac{b}{c d e}", &["a", "b", "c", "d", "e"]),
    (r"a = \frac{b}{\frac{c}{d}}", &["a", "b", "c", "d"]),
    (
        r"a = \frac{b}{c} + \frac{d}{e} - \frac{f}{g}",
        &["a", "b", "c", "d", "e", "f", "g"],
    ),
    (r"v = \sqrt{\frac{a}{b}}", &["v", "a", "b"]),
    (r"x_i = y_{ij} + z^{n}", &["x", "i", "y", "ij", "z", "n"]),
];

const SCALE: f32 = 2.;
const UNIT: f32 = SCALE;

/// The row of a formula of its own at the size of a note, and the signs of each of its names. A
/// name is looked for after the one before it, so that the letters of a command are not taken.
fn row_of(latex: &str, names: &[&str]) -> (Side, Vec<Vec<usize>>) {
    let mut from = 0;
    let marks = names
        .iter()
        .map(|name| {
            let is_in_a_command = |at: usize| {
                let command = latex[..at].rfind('\\');
                command.is_some_and(|command| {
                    let between = &latex[command + 1..at];
                    between.chars().all(|letter| letter.is_ascii_alphabetic())
                })
            };
            let start = (from..latex.len())
                .find(|&at| latex[at..].starts_with(name) && !is_in_a_command(at))
                .expect("the name is in the formula");
            from = start + name.len();
            Mark {
                tie: Tie::Name((*name).into()),
                range: start..from,
                entry: None,
            }
        })
        .collect::<Vec<_>>();
    let count = marks.len();
    let cut = Arc::new(look::cut(latex, true, marks).expect("the formula is cut"));
    assert_eq!(cut.marks.len(), count, "{latex}");
    let em = px(19.);
    let picture = Bounds::new(
        point(px(40.), px(60.)),
        size(
            em * cut.pieces.width_em,
            em * (cut.pieces.height_em + cut.pieces.depth_em),
        ),
    );
    let side = Side::new(cut, picture, picture, 0, SCALE);
    let places = (0..count)
        .map(|mark| {
            let is_in = |sign: &usize| side.marks_around(*sign).any(|one| one == mark);
            side.signs.iter().copied().filter(is_in).collect()
        })
        .collect::<Vec<Vec<usize>>>();
    assert!(places.iter().all(|place| !place.is_empty()), "{latex}");
    (side, places)
}

fn ways_of(side: &Side, places: &[Vec<usize>], is_above: bool) -> Vec<Option<Way>> {
    let places = places.iter().map(Vec::as_slice).collect::<Vec<_>>();
    ways(side, &places, is_above, UNIT)
}

/// How far a line is from a box.
fn from_box(way: &[Point<f32>], ink: Bounds<f32>) -> f32 {
    way.windows(2)
        .map(|pair| {
            let line = Bounds::from_corners(
                point(pair[0].x.min(pair[1].x), pair[0].y.min(pair[1].y)),
                point(pair[0].x.max(pair[1].x), pair[0].y.max(pair[1].y)),
            );
            let across = (ink.left() - line.right()).max(line.left() - ink.right());
            let down = (ink.top() - line.bottom()).max(line.top() - ink.bottom());
            across.max(0.).hypot(down.max(0.))
        })
        .fold(f32::MAX, f32::min)
}

fn lines_of_move(above: &Side, target: &Side) -> Vec<Vec<Point<f32>>> {
    move_paths(above, target, false)
}

fn move_paths(above: &Side, target: &Side, has_text: bool) -> Vec<Vec<Point<f32>>> {
    let plan = Plan::new(
        above,
        target,
        false,
        false,
        has_text,
        SCALE,
        f32::MIN..f32::MAX,
    );
    let colors = Colors {
        ink: gpui::black(),
        lit: gpui::red(),
        above_paper: gpui::white(),
        target_paper: gpui::white(),
    };
    plan.strokes(5000., false, colors)
        .into_iter()
        .filter_map(|stroke| match stroke {
            Stroke::Line { points, .. } => Some(points),
            _ => None,
        })
        .collect()
}

#[test]
fn a_move_leaves_the_ink_clear_even_between_close_rows() {
    let (above, _) = row_of(r"a + \frac{X}{p} + b", &["a", "b"]);
    let (mut target, _) = row_of(r"b + \frac{R}{z} + a", &["b", "a"]);
    let bottom = above.box_of(&above.signs).expect("upper").bottom();
    let top = target.box_of(&target.signs).expect("lower").top();
    for gap in [-2., 2., 16., 40.] {
        target.origin.y = above.origin.y + bottom - top + gap;
        let lines = lines_of_move(&above, &target);
        if gap >= 16. {
            assert!(!lines.is_empty());
        }
        for line in lines {
            for side in [&above, &target] {
                for &sign in &side.signs {
                    let distance = from_box(&line, ink_of(side, sign));
                    assert!(distance >= 1.5 * UNIT, "{gap} leaves {distance} pixels");
                }
            }
        }
    }
}

#[test]
fn several_moves_never_share_a_line() {
    let (above, _) = row_of("a + b + c + d", &["a", "b", "c", "d"]);
    let (mut target, _) = row_of("d + c + b + a", &["d", "c", "b", "a"]);
    target.origin.y += 85.;
    let lines = lines_of_move(&above, &target);
    for (index, line) in lines.iter().enumerate() {
        for other in &lines[..index] {
            assert!(
                are_apart(line, other, APART * UNIT),
                "{} paths overlap",
                lines.len()
            );
        }
    }
}

#[test]
fn separate_moves_can_both_be_followed() {
    let (above, _) = row_of("a + b + c + d", &["a", "b", "c", "d"]);
    let (mut target, _) = row_of("b + a + d + c", &["b", "a", "d", "c"]);
    target.origin.y += 85.;
    assert_eq!(lines_of_move(&above, &target).len(), 2);
}

#[test]
fn no_hook_hangs_in_the_text_between_formulas() {
    let (above, _) = row_of("a + b", &["a", "b"]);
    let (mut target, _) = row_of("b + a", &["b", "a"]);
    target.origin.y += 230.;
    assert!(move_paths(&above, &target, true).is_empty());
}

#[test]
fn no_way_touches_a_sign() {
    for (latex, names) in ROWS {
        let (side, places) = row_of(latex, names);
        for is_above in [false, true] {
            let found = ways_of(&side, &places, is_above);
            for ((name, place), way) in names.iter().zip(&places).zip(found) {
                let Some(way) = way else { continue };
                let least = if way.len() == 2 { 1. } else { 3. };
                for &sign in side.signs.iter().filter(|sign| !place.contains(sign)) {
                    let gap = from_box(&way, ink_of(&side, sign)) / UNIT;
                    assert!(gap > least - 0.01, "{latex} {name} {is_above}: {gap}");
                }
                let row = side.box_of(&side.signs).expect("a row");
                let end = way.last().expect("an end").y;
                let is_out = if is_above {
                    end <= row.top()
                } else {
                    end >= row.bottom()
                };
                assert!(is_out, "{latex} {name} {is_above}: it ends in the row");
            }
        }
    }
}

#[test]
fn no_two_ways_touch() {
    for (latex, names) in ROWS {
        let (side, places) = row_of(latex, names);
        for is_above in [false, true] {
            let found = ways_of(&side, &places, is_above);
            for (index, way) in found.iter().enumerate() {
                for (other, later) in found.iter().enumerate().skip(index + 1) {
                    let (Some(way), Some(later)) = (way, later) else {
                        continue;
                    };
                    assert!(
                        are_apart(way, later, (APART - 0.1) * UNIT),
                        "{latex} {is_above}: {} at {way:?} and {} at {later:?}",
                        names[index],
                        names[other]
                    );
                }
            }
        }
    }
}

#[test]
fn each_way_starts_at_its_own_sign() {
    for (latex, names) in ROWS {
        let (side, places) = row_of(latex, names);
        for is_above in [false, true] {
            let found = ways_of(&side, &places, is_above);
            for ((name, place), way) in names.iter().zip(&places).zip(found) {
                let Some(way) = way else { continue };
                let start = [way[0], way[0]];
                let nearest = |is_own: bool| {
                    side.signs
                        .iter()
                        .filter(|sign| place.contains(sign) == is_own)
                        .map(|&sign| from_box(&start, ink_of(&side, sign)) / UNIT)
                        .fold(f32::MAX, f32::min)
                };
                let (own, other) = (nearest(true), nearest(false));
                assert!(
                    own < 3.5 && own < other + 0.01,
                    "{latex} {name} {is_above}: {own} from its own and {other} from another"
                );
            }
        }
    }
}

#[test]
fn two_signs_of_a_numerator_leave_on_two_sides() {
    let (latex, names) = ROWS[1];
    let (side, places) = row_of(latex, names);
    let found = ways_of(&side, &places, false);
    let end = |at: usize| {
        let way = found[at].as_ref().expect("a way");
        way.last().expect("an end").x
    };
    let ink = |at: usize| ink_of(&side, places[at][0]);
    assert!(end(1) < ink(1).left(), "b goes left");
    // Each leads away from its sign first, or they would look like bars around it.
    for at in [1, 2] {
        let way = found[at].as_ref().expect("a way");
        assert!((way[1].x - way[0].x).abs() > 2.5 * UNIT, "{way:?}");
    }
    assert!(end(2) > ink(2).right(), "h goes right");
    // The line of h leaves it under the 3.
    let start = found[2].as_ref().expect("a way")[0];
    assert!(start.y > ink(2).center().y);
}

#[test]
fn a_sign_under_a_root_or_in_a_frame_has_a_way() {
    let is_straight = |side: &Side, place: &[usize], is_above: bool| {
        straight(side, place, is_above, UNIT).is_some()
    };
    let (latex, names) = ROWS[6];
    let (side, places) = row_of(latex, names);
    assert!(is_straight(&side, &places[2], false), "b in {latex}");
    assert!(ways_of(&side, &places, false)[1].is_some(), "a in {latex}");

    let (latex, names) = ROWS[7];
    let (side, places) = row_of(latex, names);
    let boxed = r"\boxed{R = q L}";
    let (frame, framed) = row_of(boxed, &["R", "q", "L"]);
    for (latex, side, places) in [(latex, side, places), (boxed, frame, framed)] {
        assert!(
            places.iter().all(|place| is_straight(&side, place, false)),
            "{latex}"
        );
        let found = ways_of(&side, &places, false);
        assert!(found.iter().all(Option::is_some), "{latex}: {found:?}");
    }

    let struck = r"y = \cancel{x} + z";
    let (side, places) = row_of(struck, &["y", "x", "z"]);
    let found = ways_of(&side, &places, false);
    assert!(found.iter().all(Option::is_some), "{struck}: {found:?}");
}

#[test]
fn a_sign_shut_in_has_no_way() {
    let (latex, names) = ROWS[2];
    let (side, places) = row_of(latex, names);
    let has_way = |is_above: bool| {
        let found = ways_of(&side, &places, is_above);
        found.iter().map(Option::is_some).collect::<Vec<_>>()
    };
    assert_eq!(has_way(false), [true, true, false, true]);
    assert_eq!(has_way(true), [true; 4]);
    for place in &places[1..] {
        assert!(straight(&side, place, true, UNIT).is_some());
        assert!(straight(&side, place, false, UNIT).is_none());
    }
}

/// How much room a line has in the narrowest places, so that what it keeps clear can be kept.
#[test]
fn a_line_has_room_beside_a_fraction() {
    for (latex, names) in &ROWS[..2] {
        let (side, _) = row_of(latex, names);
        let inks = side
            .signs
            .iter()
            .map(|&sign| ink_of(&side, sign))
            .collect::<Vec<_>>();
        // The widest that is no higher than a hairline.
        let bar = inks
            .iter()
            .filter(|ink| ink.size.height < 2.5 * UNIT)
            .max_by(|a, b| a.size.width.total_cmp(&b.size.width))
            .expect("a bar");
        let before = inks
            .iter()
            .filter(|ink| ink.right() < bar.left())
            .map(|ink| bar.left() - ink.right())
            .reduce(f32::min);
        let after = inks
            .iter()
            .filter(|ink| ink.left() > bar.right())
            .map(|ink| ink.left() - bar.right())
            .reduce(f32::min);
        for gap in [before, after].into_iter().flatten() {
            assert!(gap / UNIT > 7., "{latex}: {}", gap / UNIT);
        }
    }
}
