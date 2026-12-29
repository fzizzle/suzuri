//! Solving label placement above and below a formula row around text, boxes, and other rows.

use std::collections::HashMap;

use gpui::{App, Bounds, Point, Window, point, px, size};

use super::{
    Aside, Form, Group, Laid, LaidLabel, LaidSide, Parts, Thing,
    arrange::{Room, Slot, arrange, wire, wires},
    label::{Look, Words, flat_label, label, measure},
    straight_of,
    ways::{self, Way, straight, ways},
};
use crate::{moves::Side, paint};

/// What the names on one side of a row are laid out with.
#[derive(Clone, Copy)]
pub(super) struct Bench<'a> {
    pub(super) side: &'a Side,
    pub(super) parts: &'a Parts,
    pub(super) words: &'a HashMap<usize, Words>,
    pub(super) look: Look<'a>,
    /// How wide each label would be.
    pub(super) natural: &'a [f32],
    pub(super) room: Room,
    pub(super) row: Bounds<f32>,
    /// Whether a name is one line, with or without its value.
    pub(super) flat: Option<bool>,
    /// What is written at the height of the row, where a page is set like a book. All of it stays
    /// or all of it steps aside.
    pub(super) reasons: &'a [Bounds<f32>],
    /// The reason that stands over the row, if the names over it are to begin beyond that.
    pub(super) lead: Option<Bounds<f32>>,
    /// How much further out than they have to the names under the row and those over it begin.
    pub(super) further: [f32; 2],
    /// The boxes that the row is in, the outer one first, with their corners.
    pub(super) holding: &'a [(Bounds<f32>, f32)],
    pub(super) unit: f32,
    pub(super) scale: f32,
}

/// The letters of a row of text do not fill it.
pub(crate) fn letters_of(text: Bounds<f32>) -> Bounds<f32> {
    let air = text.size.height * 0.12;
    Bounds::from_corners(
        point(text.left(), text.top() + air),
        point(text.right(), text.bottom() - air),
    )
}

/// The other rows of the formula, each as high as its signs are, and as its number may be.
pub(super) fn other_rows(
    side: &Side,
    rows: &[(Bounds<f32>, Option<Bounds<f32>>)],
    unit: f32,
) -> Vec<Group> {
    let signs = (0..side.cut.pieces.signs.len())
        .filter(|sign| !side.signs.contains(sign))
        .map(|sign| side.sign_box(sign))
        .collect::<Vec<_>>();
    let of_row = |row: &Bounds<f32>| {
        let middle = Bounds::from_corners(
            point(row.left(), row.center().y - 9. * unit),
            point(row.right(), row.center().y + 9. * unit),
        );
        signs
            .iter()
            .filter(|sign| (row.top()..row.bottom()).contains(&sign.center().y))
            .fold(middle, |all, sign| all.union(sign))
    };
    let others = rows
        .iter()
        .filter(|(row, _)| !row.contains(&side.row.center()));
    others
        .map(|(row, number)| {
            let parts = [of_row(row)].into_iter().chain(*number);
            parts.map(|part| vec![part]).collect()
        })
        .collect()
}

/// How tall some labels are, side by side.
struct Block {
    heights: Vec<f32>,
    tallest: [f32; 2],
}

/// How far to the side of the middle of a name its line may end.
const NEAR: f32 = 12.;
/// The room between two lines of labels.
const BETWEEN: f32 = 8.;

impl Block {
    fn deep(&self, unit: f32) -> f32 {
        let [first, second] = self.tallest;
        let second = if second > 0. {
            BETWEEN * unit + second
        } else {
            0.
        };
        first + second
    }
}

/// Labels that are laid out on one side of the row, each with its place in [`Parts::labels`].
pub(super) struct OneSide {
    pub(super) is_above: bool,
    pub(super) labels: Vec<(usize, LaidLabel)>,
    pub(super) has_two_lines: bool,
    /// Where the last of them ends.
    far: f32,
    /// How far from the row the last of them ends.
    pub(super) reach: f32,
}

/// What is around all of these.
pub(super) fn around(all: &[Bounds<f32>]) -> Option<Bounds<f32>> {
    all.iter().copied().reduce(|all, one| all.union(&one))
}

/// Whether two places have more in common than an edge.
pub(super) fn overlap(a: &Bounds<f32>, b: &Bounds<f32>) -> bool {
    let shared = a.intersect(b);
    shared.size.width > 0.5 && shared.size.height > 0.5
}

/// How far one thing on the page may reach into what stands over or under it. What is hidden of
/// one of them ends in the middle of that.
fn little_of(a: &Bounds<f32>, b: &Bounds<f32>) -> f32 {
    a.size.height.min(b.size.height) / 4.
}

/// Whether one thing on the page lies on another, so that neither can go alone.
fn lies_on(a: &Bounds<f32>, b: &Bounds<f32>) -> bool {
    overlap(a, b) && a.intersect(b).size.height > little_of(a, b)
}

impl Bench<'_> {
    fn natural_of(&self, labels: &[usize]) -> Vec<f32> {
        labels.iter().map(|&label| self.natural[label]).collect()
    }

    fn middle_of(&self, label: usize, place: usize) -> f32 {
        let signs = self.parts.labels[label].places.get(place);
        let around = signs.and_then(|signs| self.side.box_of(signs));
        around.map_or(0., |around| around.center().x)
    }

    /// Where these labels go when their hairlines come out of the row at `anchors`.
    fn slots(&self, labels: &[usize], anchors: &[f32]) -> Vec<Slot> {
        arrange(anchors, &self.natural_of(labels), self.room)
    }

    /// How tall each is at its width.
    fn block(&self, labels: &[usize], window: &mut Window, cx: &mut App) -> Block {
        // How wide each is does not depend on where it goes.
        let anchors = labels
            .iter()
            .map(|&label| self.middle_of(label, 0))
            .collect::<Vec<_>>();
        let slots = self.slots(labels, &anchors);
        if let Some(has_value) = self.flat {
            let height = |label: &usize| {
                let words = self.words.get(&self.parts.labels[*label].entry);
                words.map_or(0., |words| {
                    let element = flat_label(words, self.look, has_value, window, cx);
                    measure(element, None, window, cx).height.as_f32() * self.scale
                })
            };
            let heights = labels.iter().map(height).collect::<Vec<_>>();
            let tallest = heights.iter().copied().fold(0., f32::max);
            return Block {
                heights,
                tallest: [tallest, 0.],
            };
        }
        let mut height = |label: usize, slot: &Slot| {
            let entry = self.parts.labels[label].entry;
            self.words.get(&entry).map_or(0., |words| {
                let width = Some(px(slot.width / self.scale));
                let element = self::label(words, self.look, width, window, cx);
                measure(element, width, window, cx).height.as_f32() * self.scale
            })
        };
        let heights = labels
            .iter()
            .zip(&slots)
            .map(|(&label, slot)| height(label, slot))
            .collect::<Vec<_>>();
        let tallest = [0, 1].map(|line| {
            slots
                .iter()
                .zip(&heights)
                .filter(|(slot, _)| slot.line == line)
                .map(|(_, height)| *height)
                .fold(0., f32::max)
        });
        Block { heights, tallest }
    }

    /// To which place of each label its hairline goes, and the way there. A place from which it
    /// goes straight out comes before the others.
    fn ways(&self, labels: &[usize], is_above: bool) -> Vec<(usize, Option<Way>)> {
        let places_of = |label: usize| &self.parts.labels[label].places;
        let mut chosen = labels
            .iter()
            .map(|&label| {
                let name = &self.parts.labels[label];
                // The lines of a term are seen together. Lay them out together too, even if
                // one of its signs also stands alone. Its own line is then the only one lit.
                if name.places.len() > 1 {
                    for term in &self.parts.things {
                        if !term.is_term || !term.labels.contains(&label) {
                            continue;
                        }
                        let place = name.places.iter().position(|place| {
                            place.iter().all(|sign| term.signs.contains(sign))
                                && straight(self.side, place, is_above, self.unit).is_some()
                        });
                        if let Some(place) = place {
                            return place;
                        }
                    }
                }
                straight_of(self.side, name, is_above, self.unit).unwrap_or(0)
            })
            .collect::<Vec<_>>();
        let find = |chosen: &[usize]| {
            let places = labels
                .iter()
                .zip(chosen)
                .filter_map(|(&label, &place)| Some(places_of(label).get(place)?.as_slice()))
                .collect::<Vec<_>>();
            ways(self.side, &places, is_above, self.unit)
        };
        let count = |ways: &[Option<Way>]| ways.iter().flatten().count();
        let mut ways = find(&chosen);
        for (index, &label) in labels.iter().enumerate() {
            for place in 0..places_of(label).len() {
                if ways[index].is_some() {
                    break;
                }
                let before = std::mem::replace(&mut chosen[index], place);
                let found = find(&chosen);
                if count(&found) > count(&ways) {
                    ways = found;
                } else {
                    chosen[index] = before;
                }
            }
        }
        chosen.into_iter().zip(ways).collect()
    }

    /// From where on what stands on this side of the row steps aside. The number of the row is
    /// none of its signs, but it is in the box of the row.
    fn edge(&self, is_above: bool) -> f32 {
        let (row, around) = (self.row, self.side.row);
        if is_above {
            (row.top() - self.unit).min(around.top()).floor()
        } else {
            (row.bottom() + self.unit).max(around.bottom()).ceil()
        }
    }

    /// Whether these names leave what is written beside the row free.
    pub(super) fn is_reason_free(&self, sides: &[OneSide]) -> bool {
        let mut labels = sides
            .iter()
            .flat_map(|side| side.labels.iter().map(|(_, label)| label));
        labels.all(|label| {
            self.reasons.iter().all(|text| {
                let around = text.dilate(4. * self.unit);
                let corners = [
                    around.origin,
                    around.top_right(),
                    around.bottom_right(),
                    around.bottom_left(),
                    around.origin,
                ];
                let mut wires = label.wires.iter();
                !label.bounds.intersects(&around)
                    && wires.all(|(_, wire)| {
                        ways::are_apart(wire, &corners, 1.)
                            && !wire.iter().any(|at| around.contains(at))
                    })
            })
        })
    }

    /// Whether no name is squeezed into less than it needs.
    pub(super) fn is_wide_enough(&self, sides: &[OneSide]) -> bool {
        let mut labels = sides.iter().flat_map(|side| &side.labels);
        labels.all(|(label, laid)| {
            laid.bounds.size.width + 1. >= self.natural[*label].min(self.room.narrowest)
        })
    }

    /// The same with names only where the reason leaves room for them, if it does.
    pub(super) fn beside_the_reason(&self) -> Option<Self> {
        let mut room = self.room;
        let gap = room.gap;
        for text in self.reasons {
            if text.center().x < self.row.center().x {
                let left = text.right() + gap;
                room.edges.0 = room.edges.0.max(left);
                room.column.0 = room.column.0.max(left);
            } else {
                let right = text.left() - gap;
                room.edges.1 = room.edges.1.min(right);
                room.column.1 = room.column.1.min(right);
            }
        }
        let has_room = room.edges.1 - room.edges.0 >= room.narrowest;
        has_room.then_some(Self { room, ..*self })
    }

    /// All names, on the side of the row where there is room for them. A sign that is shut in on
    /// that side has its name on the other one, if it can be reached from there. `under` and
    /// `over` are how much room there is.
    pub(super) fn lay_all(
        &self,
        under: f32,
        over: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<OneSide> {
        let (parts, unit) = (self.parts, self.unit);
        let all = (0..parts.labels.len()).collect::<Vec<_>>();
        // Under the row, unless only over it is there room for all.
        let block = 61. * unit + self.block(&all, window, cx).deep(unit);
        let is_above = block > under && over > under;
        let (main, other): (Vec<_>, Vec<_>) = all.iter().partition(|&&label| {
            let is_open = |is_above: bool| {
                straight_of(self.side, &parts.labels[label], is_above, unit).is_some()
            };
            is_open(is_above) || !is_open(!is_above)
        });
        let room = if is_above { under } else { over };
        let fits = |side: &OneSide| side.reach + 6. * unit <= room;
        let other_side = (!other.is_empty())
            .then(|| self.lay(&other, !is_above, window, cx))
            .filter(fits)
            .or_else(|| {
                let mut flat = [true, false].into_iter();
                flat.find_map(|has_value| {
                    let side = self.lay_flat(&other, !is_above, has_value, window, cx);
                    side.filter(fits)
                })
            });
        let labels = if other_side.is_some() { &main } else { &all };
        let main_side = (!labels.is_empty()).then(|| self.lay(labels, is_above, window, cx));

        // Two lines of long names can run off the page even on the deeper side. Share the
        // names that have a straight way out on either side, leaving fractions as they are.
        let depth = if is_above { over } else { under };
        if main_side
            .as_ref()
            .is_some_and(|side| side.reach + 6. * unit > depth)
            && other.len() < all.len() / 2
        {
            let initial = other.len();
            let mut across = other;
            let mut here = Vec::new();
            for label in main {
                if across.len() < all.len() / 2
                    && straight_of(self.side, &parts.labels[label], !is_above, unit).is_some()
                {
                    across.push(label);
                } else {
                    here.push(label);
                }
            }
            if across.len() > initial {
                let second = self.lay(&across, !is_above, window, cx);
                if fits(&second) {
                    let first = self.lay(&here, is_above, window, cx);
                    if first.reach + 6. * unit <= depth {
                        return vec![first, second];
                    }
                }
            }
        }
        [main_side, other_side].into_iter().flatten().collect()
    }

    /// These labels on one side of the row, each in a single line, if they stand side by side
    /// like that. It is for where the room is too low.
    fn lay_flat(
        &self,
        labels: &[usize],
        is_above: bool,
        has_value: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<OneSide> {
        if labels.is_empty() {
            return None;
        }
        // A value on its own cannot be left out to save room.
        for &label in labels {
            let words = self.words.get(&self.parts.labels[label].entry)?;
            if !has_value && words.means.is_none() && words.sub.is_none() {
                return None;
            }
        }
        let entries = self.parts.labels.iter().map(|label| label.entry);
        let natural = entries
            .map(|entry| {
                self.words.get(&entry).map_or(0., |words| {
                    let element = flat_label(words, self.look, has_value, window, cx);
                    (measure(element, None, window, cx).width.as_f32() * self.scale).ceil() + 1.
                })
            })
            .collect::<Vec<_>>();
        // A single label also has to fit. In two lines it would still be the only one on
        // the first line, with its words running past both ends of the slot.
        let gaps = self.room.gap * (labels.len() - 1) as f32;
        let width = labels.iter().map(|&label| natural[label]).sum::<f32>() + gaps;
        if width > self.room.edges.1 - self.room.edges.0 {
            return None;
        }
        let bench = Bench {
            natural: &natural,
            room: Room {
                widest: f32::MAX,
                narrowest: f32::MAX,
                ..self.room
            },
            flat: Some(has_value),
            ..*self
        };
        Some(bench.lay(labels, is_above, window, cx))
    }

    /// The paper right under these names, and where nothing else can stay for them: around a name,
    /// under a box that grows, and along a hairline that runs beside a line of text. One that only
    /// goes across a line hides nothing of it. `air` is how near to a name something may stand.
    pub(super) fn taken_by(
        &self,
        sides: &[OneSide],
        air: f32,
    ) -> (Vec<Bounds<f32>>, Vec<Bounds<f32>>) {
        let unit = self.unit;
        let (mut paper, mut taken) = (Vec::new(), Vec::new());
        for side in sides {
            let edge = self.edge(side.is_above);
            for (_, label) in &side.labels {
                let name = label.bounds;
                paper.push(name.dilate(Laid::AIR * unit));
                let air = point(Laid::BESIDE * unit, air * unit);
                taken.push(Bounds::from_corners(
                    name.origin - air,
                    name.bottom_right() + air,
                ));
                let wires = label.wires.iter().flat_map(|(_, wire)| wire.windows(2));
                let along = wires
                    .filter(|ends| (ends[0].x - ends[1].x).abs() > (ends[0].y - ends[1].y).abs());
                taken.extend(along.map(|ends| {
                    let along = Bounds::from_corners(
                        point(ends[0].x.min(ends[1].x), ends[0].y.min(ends[1].y)),
                        point(ends[0].x.max(ends[1].x), ends[0].y.max(ends[1].y)),
                    );
                    let along = along.dilate(Laid::ALONG * unit);
                    // What stands on the other side of the row is not in its way.
                    let (top, bottom) = if side.is_above {
                        (along.top(), along.bottom().min(edge))
                    } else {
                        (along.top().max(edge), along.bottom())
                    };
                    Bounds::from_corners(
                        point(along.left(), top.min(bottom)),
                        point(along.right(), bottom),
                    )
                }));
            }
            for (ground, reach) in self.grown(side) {
                paper.push(ground);
                taken.push(reach);
            }
        }
        (paper, taken)
    }

    /// What steps aside for these names, side by side with them: only what a name, its hairline or
    /// a box that grows for them would touch, and that as a whole. The rest stays, or nobody would
    /// know any more where on the page this is. `lead` is the reason over the row, if it stays.
    pub(super) fn covers(
        &self,
        sides: &[OneSide],
        is_reason_free: bool,
        lead: &[Bounds<f32>],
        groups: &[Group],
    ) -> Aside {
        let (mut covers, mut taken) = self.taken_by(sides, Laid::AIR);
        // What goes takes with it what it lies on.
        let mut going = Vec::new();
        let mut staying = groups.iter().collect::<Vec<_>>();
        if !is_reason_free {
            going.extend_from_slice(self.reasons);
        }
        let mut from = 0;
        loop {
            let new = &going[from..];
            let (touched, others): (Vec<_>, Vec<_>) = staying.into_iter().partition(|group| {
                let mut parts = group.iter().flatten();
                parts.any(|part| {
                    taken.iter().any(|taken| overlap(taken, part))
                        || new.iter().any(|gone| lies_on(gone, part))
                })
            });
            staying = others;
            taken.clear();
            from = going.len();
            if touched.is_empty() {
                break;
            }
            let parts = touched.into_iter().flatten();
            going.extend(parts.filter_map(|part| around(part)));
        }

        let mut kept = staying
            .into_iter()
            .flatten()
            .flatten()
            .chain(lead)
            .copied()
            .collect::<Vec<_>>();
        let stays = kept.clone();
        kept.push(self.side.row);
        if is_reason_free {
            kept.extend(self.reasons);
        }
        covers.extend(going.iter().map(|piece| self.cover_of(*piece, &kept)));

        let sides = sides.iter().map(|side| {
            let edge = self.edge(side.is_above);
            let reasons = self.reasons.iter().filter(|_| is_reason_free).chain(lead);
            LaidSide {
                is_above: side.is_above,
                covers: Vec::new(),
                stays: if side.is_above {
                    reasons.map(|text| text.top()).fold(edge, f32::min)
                } else {
                    reasons.map(|text| text.bottom()).fold(edge, f32::max)
                },
            }
        });
        let mut laid = sides.collect::<Vec<_>>();
        for cover in covers {
            let is_above = cover.center().y < self.row.center().y;
            let here = laid.iter().position(|side| side.is_above == is_above);
            if let Some(side) = laid.get_mut(here.unwrap_or(0)) {
                side.covers.push(cover);
            }
        }
        Aside {
            sides: laid,
            gone: going,
            stays,
        }
    }

    /// The boxes around the row that reach on for these names: what of the page each comes to lie
    /// on, and up to where something would be too near to it.
    fn grown(&self, side: &OneSide) -> Vec<(Bounds<f32>, Bounds<f32>)> {
        let way = if side.is_above { -1. } else { 1. };
        let end = |(bounds, _): &(Bounds<f32>, f32)| {
            if side.is_above {
                bounds.top()
            } else {
                bounds.bottom()
            }
        };
        let ends = self.holding.iter().map(end).collect::<Vec<_>>();
        let foot = side.far + way * Laid::FOOT * self.unit;
        let grown = paint::grown_ends(&ends, foot, way, Laid::MARGIN * self.unit);
        let boxes = self.holding.iter().zip(ends).zip(grown);
        boxes
            .filter(|((_, own), new)| (new - own) * way > 0.)
            .map(|(((bounds, corner), own), new)| {
                let from_to = |from: f32, to: f32| {
                    Bounds::from_corners(
                        point(bounds.left(), from.min(to)),
                        point(bounds.right(), from.max(to)),
                    )
                };
                // Its corners are painted anew.
                (
                    from_to(own - way * 2. * corner, new),
                    from_to(own, new + way * Laid::CLEAR * self.unit),
                )
            })
            .collect()
    }

    /// The paper over a piece of the page. Letters and signs can reach a little over what they are
    /// said to take, and to the left of a paragraph its mark in a list can stand. It leaves alone
    /// what is `kept`.
    fn cover_of(&self, piece: Bounds<f32>, kept: &[Bounds<f32>]) -> Bounds<f32> {
        let little = 3. * self.unit;
        let half = |gaps: &mut dyn Iterator<Item = f32>, most: f32| {
            gaps.fold(most, |most, gap| most.min(gap / 2.))
        };
        let near = |other: &&Bounds<f32>| {
            other.left() < piece.right() + little && other.right() > piece.left() - little
        };
        let mut over = kept
            .iter()
            .filter(near)
            .map(|one| (piece.top() - one.bottom(), little_of(&piece, one)))
            .filter(|(gap, into)| *gap >= -into)
            .map(|(gap, _)| gap);
        let mut under = kept
            .iter()
            .filter(near)
            .map(|one| (one.top() - piece.bottom(), little_of(&piece, one)))
            .filter(|(gap, into)| *gap >= -into)
            .map(|(gap, _)| gap);
        let top = piece.top() - half(&mut over, little);
        let bottom = piece.bottom() + half(&mut under, little);
        let beside = |other: &&Bounds<f32>| other.top() < bottom && other.bottom() > top;
        let mut before = kept
            .iter()
            .filter(beside)
            .map(|one| piece.left() - one.right())
            .filter(|gap| *gap >= 0.);
        let mut after = kept
            .iter()
            .filter(beside)
            .map(|one| one.left() - piece.right())
            .filter(|gap| *gap >= 0.);
        let mark = piece.left() - self.room.column.0 + little;
        let left = piece.left() - half(&mut before, mark.max(little));
        let right = piece.right() + half(&mut after, little);
        Bounds::from_corners(
            point(left.floor(), top.floor()),
            point(right.ceil(), bottom.ceil()),
        )
    }

    /// How much further out the names of a side would have to begin, so that between them and a
    /// line of text at least `least` is to be seen of each hairline.
    pub(super) fn missing(&self, side: &OneSide, stays: &[Bounds<f32>], least: f32) -> f32 {
        let way = if side.is_above { -1. } else { 1. };
        let wires = side.labels.iter().flat_map(|(_, label)| &label.wires);
        let ends = wires.filter_map(|(_, wire)| wire.last());
        ends.flat_map(|end| {
            let texts = stays.iter().map(|text| text.dilate(Laid::STOP * self.unit));
            texts.filter_map(move |text| {
                let (near, far) = if side.is_above {
                    (text.bottom(), text.top())
                } else {
                    (text.top(), text.bottom())
                };
                let is_crossed = text.left() < end.x
                    && end.x < text.right()
                    && (end.y - near) * way > 0.
                    // What is on the other side of the row is not in its way.
                    && (near - self.row.center().y) * way > 0.;
                is_crossed.then(|| least - (end.y - far) * way)
            })
        })
        .fold(0., f32::max)
    }

    /// Puts these labels on one side of the row.
    fn lay(&self, labels: &[usize], is_above: bool, window: &mut Window, cx: &mut App) -> OneSide {
        let unit = self.unit;
        let direction = if is_above { -1. } else { 1. };
        let row_end = if is_above {
            self.row.top()
        } else {
            self.row.bottom()
        };
        // The names begin beyond the reason over the row.
        let from = match self.lead {
            Some(lead) if is_above => lead.top().min(row_end),
            _ => row_end,
        };
        // The line beside a chosen row spans its full height, including
        // the space below a fraction. Turn outside it as the names fade.
        let edge = from + direction * 3. * unit;
        let edge = if is_above {
            edge.min(self.side.row.top())
        } else {
            edge.max(self.side.row.bottom())
        };

        // In the order in which the hairlines come out of the row. A name without one goes under
        // its sign.
        let mut feet = labels
            .iter()
            .zip(self.ways(labels, is_above))
            .map(|(&label, (place, way))| {
                let last = way.as_ref().and_then(|way| way.last()).map(|end| end.x);
                let anchor = last.unwrap_or_else(|| self.middle_of(label, place));
                (label, place, anchor, way.unwrap_or_default())
            })
            .collect::<Vec<_>>();
        feet.sort_by(|a, b| a.2.total_cmp(&b.2));
        let labels = feet.iter().map(|foot| foot.0).collect::<Vec<_>>();
        let anchors = feet.iter().map(|foot| foot.2).collect::<Vec<_>>();
        let block = self.block(&labels, window, cx);
        let mut slots = self.slots(&labels, &anchors);
        if slots.iter().all(|slot| slot.line == 0) {
            for slot in &mut slots {
                slot.center = slot.center.round();
            }
        }
        // A line goes straight down to a name that is only a little to the side of it.
        let hangs_at = |slot: &Slot, x: f32| {
            let is_near = slot.line == 0 && (slot.center - x).abs() < NEAR * unit;
            if is_near { x } else { slot.center }
        };
        let ends = slots.iter().zip(&anchors);
        let centers = ends.map(|(slot, &x)| hangs_at(slot, x)).collect::<Vec<_>>();
        let starts = feet.iter().map(|foot| foot.3.clone()).collect::<Vec<_>>();
        let (mut lines, end) = wires(&starts, &centers, edge, direction, unit);
        let end = end + direction * self.further[usize::from(is_above)];
        for last in lines.iter_mut().filter_map(|line| line.last_mut()) {
            last.y = end;
        }
        // Where each line of labels begins, going out from the row.
        let first = end + direction * 5. * unit;
        let second = first + direction * (block.tallest[0] + BETWEEN * unit);

        let mut far = first;
        let mut laid = Vec::new();
        for (index, (slot, line)) in slots.iter().zip(lines).enumerate() {
            let (label, chosen, ..) = feet[index];
            let height = block.heights[index];
            let near = if slot.line == 0 { first } else { second };
            let top = if is_above { near - height } else { near };
            far = if is_above {
                far.min(top)
            } else {
                far.max(top + height)
            };
            // Each of the other lines is there alone.
            let alone = |place: &[usize]| {
                let foot = ways(self.side, &[place], is_above, unit).pop()??;
                let x = foot.last()?.x;
                let center = hangs_at(slot, x);
                let turn = (center != x).then_some(edge + direction * 12. * unit);
                Some(wire(&foot, center, turn, end, unit))
            };
            let places = self.parts.labels[label].places.iter().enumerate();
            let others = places
                .filter(|(place, _)| *place != chosen)
                .filter_map(|(place, signs)| Some((place, alone(signs)?)));
            let mut wires = vec![(chosen, line)];
            wires.extend(others);
            wires.retain(|(_, wire)| !wire.is_empty());
            if slot.line == 1 {
                for (_, wire) in &mut wires {
                    wire.push(point(slot.center, near - direction * 5. * unit));
                }
            }
            let bounds = Bounds::new(
                point((slot.center - slot.width / 2.).round(), top.round()),
                size(slot.width.round(), height),
            );
            laid.push((
                label,
                LaidLabel {
                    is_above,
                    bounds,
                    form: self
                        .flat
                        .map_or(Form::Tall, |has_value| Form::Flat { has_value }),
                    wires,
                },
            ));
        }

        OneSide {
            is_above,
            labels: laid,
            has_two_lines: slots.iter().any(|slot| slot.line == 1),
            far,
            reach: (far - row_end).abs(),
        }
    }
}

/// The hairline of each label while a thing is meant: to the place that is meant, where the sign
/// stands more than once. Only the first lines were laid out together, and another term can
/// reverse two signs. Then the names keep their colours, but a line that would cross another one
/// is left out.
pub(super) fn lines_of(
    parts: &Parts,
    thing: &Thing,
    labels: &[LaidLabel],
    unit: f32,
) -> Vec<Option<usize>> {
    let mut lines = vec![None; labels.len()];
    let mut lit: Vec<&Vec<Point<f32>>> = Vec::new();
    let mut has_other_line = false;
    for &index in &thing.labels {
        let Some(label) = labels.get(index) else {
            continue;
        };
        let places = &parts.labels[index].places;
        let is_meant = |place: usize| places[place].iter().all(|sign| thing.signs.contains(sign));
        let mut wires = label.wires.iter().enumerate();
        let Some((line, (_, wire))) = wires.find(|(_, (place, _))| is_meant(*place)) else {
            continue;
        };
        let is_other_line = line > 0;
        let is_crossed =
            |other: &&Vec<Point<f32>>| !ways::are_apart(wire, other, ways::APART * unit);
        if (is_other_line || has_other_line) && lit.iter().any(is_crossed) {
            continue;
        }
        has_other_line |= is_other_line;
        lit.push(wire);
        lines[index] = Some(line);
    }
    lines
}
