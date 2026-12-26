//! The names of the signs of a row: which signs have one, what Tab goes through, where each name
//! stands under the row or over it, and the hairline that leads to it. All places are in pixels of
//! the screen.

pub(crate) mod colours;
mod space;
pub(crate) mod ways;

use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    time::Duration,
};

use gpui::{
    App, AvailableSpace, Bounds, Corners, Div, Font, Hsla, IntoElement as _, ParentElement as _,
    Pixels, Point, SharedString, Styled as _, Window, div, point, prelude::FluentBuilder as _, px,
    size,
};
use markdown_live_preview::{FormulaText, TextColumn, TextPart, TintedBox};

use crate::{
    Name,
    moves::{Side, Sprite, Stroke, logical, mix, part_of, quart_out, ramp, rounded},
    paint::{self, Hole},
};
use colours::Colour;
use ways::{Way, straight, ways};

/// A name as it stands under the row or over it.
#[derive(Debug, PartialEq)]
pub(crate) struct Label {
    /// Its line in the list of the second file.
    pub(crate) entry: usize,
    /// Where its sign stands, from left to right, each time with the signs of one mark.
    pub(crate) places: Vec<Vec<usize>>,
}

/// What Tab goes to: a sign with a name, or a term that holds several.
#[derive(Debug, PartialEq)]
pub(crate) struct Thing {
    pub(crate) entry: usize,
    /// A name for a piece that holds other named signs.
    pub(crate) is_term: bool,
    /// All of its signs, wherever it stands.
    pub(crate) signs: Vec<usize>,
    /// Which of the labels speak of it.
    pub(crate) labels: Vec<usize>,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Parts {
    pub(crate) labels: Vec<Label>,
    /// From left to right, line by line.
    pub(crate) things: Vec<Thing>,
}

/// The named signs of the row of `side`. A name that was given to a piece holding other named
/// signs is that of a term: it has no label of its own, and is meant as a whole.
pub(crate) fn parts(side: &Side, is_given: impl Fn(usize) -> bool) -> Parts {
    // For each line of the list, the signs at each mark that carries it.
    let mut marked: BTreeMap<usize, BTreeMap<usize, Vec<usize>>> = BTreeMap::new();
    for &sign in &side.signs {
        for mark in side.marks_around(sign) {
            if let Some(entry) = side.cut.marks[mark].entry {
                marked
                    .entry(entry)
                    .or_default()
                    .entry(mark)
                    .or_default()
                    .push(sign);
            }
        }
    }
    let signs_of = |entry: usize| {
        marked
            .get(&entry)
            .into_iter()
            .flat_map(BTreeMap::values)
            .flatten()
            .copied()
            .collect::<Vec<_>>()
    };
    let left = |signs: &[usize]| side.box_of(signs).map_or(0., |around| around.left());
    let holds = |term: usize, other: usize| {
        let all = signs_of(term);
        term != other
            && marked.get(&other).is_some_and(|places| {
                places
                    .values()
                    .any(|place| place.len() < all.len() && place.iter().all(|s| all.contains(s)))
            })
    };
    let terms = marked
        .keys()
        .copied()
        .filter(|&term| is_given(term) && marked.keys().any(|&other| holds(term, other)))
        .collect::<Vec<_>>();

    let mut labels = marked
        .iter()
        .filter(|(entry, _)| !terms.contains(entry))
        .map(|(&entry, places)| {
            let mut places = places.values().cloned().collect::<Vec<_>>();
            places.sort_by(|a, b| left(a).total_cmp(&left(b)));
            Label { entry, places }
        })
        .collect::<Vec<_>>();
    labels.sort_by(|a, b| {
        let first = |label: &Label| label.places.first().map_or(0., |place| left(place));
        first(a).total_cmp(&first(b))
    });

    let mut things = terms
        .iter()
        .map(|&entry| {
            let signs = signs_of(entry);
            let inside = |label: &Label| {
                label
                    .places
                    .iter()
                    .any(|place| place.iter().all(|sign| signs.contains(sign)))
            };
            Thing {
                entry,
                is_term: true,
                labels: (0..labels.len())
                    .filter(|&label| inside(&labels[label]))
                    .collect(),
                signs,
            }
        })
        .collect::<Vec<_>>();
    let in_a_term = |place: &[usize]| {
        terms.iter().any(|&term| {
            let signs = signs_of(term);
            place.iter().all(|sign| signs.contains(sign))
        })
    };
    for (index, label) in labels.iter().enumerate() {
        // An occurrence inside a term belongs to that term even if the same sign stands alone
        // elsewhere. Only the free occurrences take a turn of their own.
        let signs = label
            .places
            .iter()
            .filter(|place| !in_a_term(place))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        if signs.is_empty() {
            continue;
        }
        things.push(Thing {
            entry: label.entry,
            is_term: false,
            signs,
            labels: vec![index],
        });
    }
    // In the order in which the row is read, also where the page has cut it.
    let line = |signs: &[usize]| signs.iter().map(|&sign| side.line_of(sign)).min();
    things.sort_by(|a, b| {
        let lines = line(&a.signs).cmp(&line(&b.signs));
        lines.then(left(&a.signs).total_cmp(&left(&b.signs)))
    });
    Parts { labels, things }
}

/// Leaves out the names that have nothing to say under the row. A thing without words is still one
/// if it has a part of a figure.
pub(crate) fn keep(
    parts: &mut Parts,
    has_words: impl Fn(usize) -> bool,
    has_part: impl Fn(usize) -> bool,
) {
    let mut places = Vec::new();
    let mut kept = 0;
    parts.labels.retain(|label| {
        let is_kept = has_words(label.entry);
        places.push(is_kept.then_some(kept));
        kept += usize::from(is_kept);
        is_kept
    });
    parts
        .things
        .retain(|thing| has_words(thing.entry) || has_part(thing.entry));
    for thing in &mut parts.things {
        thing.labels = thing
            .labels
            .iter()
            .filter_map(|&label| places.get(label).copied().flatten())
            .collect();
    }
}

/// What Tab does next while a row is looked at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Next {
    /// The thing of this row with this number is meant.
    Thing(usize),
    /// On to the next row.
    Row,
}

/// The order of Tab: through the things of a row one after the other, and then to the next row.
/// `lit` is the one that is meant now.
pub(crate) fn after(lit: Option<usize>, things: usize) -> Next {
    let next = lit.map_or(0, |lit| lit + 1);
    if next < things {
        Next::Thing(next)
    } else {
        Next::Row
    }
}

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
fn wire(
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

/// How long the paper under the names takes to cover what stands there.
const COVER: Range<f32> = 0.0..160.;
/// When the first hairline begins to grow, how much later each next one does, and how long it
/// takes.
const WIRE: f32 = 160.;
const EACH: f32 = 40.;
const GROWS: f32 = 400.;
/// How long after its hairline began a name appears.
const WORDS: f32 = 200.;
const APPEARS: f32 = 260.;
/// How long the light takes to go from one name to the next.
pub(crate) const TURNS: Duration = Duration::from_millis(260);
/// How much is left of a name that is not meant.
const QUIET: f32 = 0.42;
/// And of a sign that is not meant.
const ASIDE: f32 = 0.6;
/// With the system asking for less motion, all of it comes in this time.
const STILL: Range<f32> = 0.0..200.;

/// When nothing of `labels` names changes any more, in milliseconds after they were asked for.
pub(crate) fn landed(labels: usize, is_still: bool) -> f32 {
    if is_still {
        STILL.end
    } else {
        WIRE + EACH * labels.min(6) as f32 + WORDS + APPEARS
    }
}

/// The words of one line of the list, typeset.
pub(crate) struct Words {
    means: Option<FormulaText>,
    sub: Option<FormulaText>,
    value: Option<FormulaText>,
    /// The agent said it, and not the note.
    pub(crate) is_agents: bool,
}

impl Words {
    pub(crate) fn new(name: &Name, parts: impl Fn(&str) -> Vec<TextPart>) -> Self {
        let text = |words: &str| (!words.is_empty()).then(|| FormulaText::new(&parts(words)));
        Self {
            means: text(&name.means),
            sub: name.sub.as_deref().and_then(text),
            value: name.value.as_deref().and_then(text),
            is_agents: name.is_agents,
        }
    }

    pub(crate) fn texts(&self) -> impl Iterator<Item = &FormulaText> {
        [&self.means, &self.sub, &self.value].into_iter().flatten()
    }
}

/// The lines of text beside a formula that belong together, such as those of a reason.
#[derive(Clone, Debug)]
pub(crate) struct Passage(pub(crate) Vec<Bounds<f32>>);

impl Passage {
    /// Whether one of its lines stands at the height of this row of the formula.
    pub(crate) fn is_at(&self, row: Bounds<f32>) -> bool {
        self.0.iter().any(|text| {
            let letters = letters_of(*text);
            letters.top() < row.bottom() && letters.bottom() > row.top()
        })
    }

    pub(crate) fn around(&self) -> Option<Bounds<f32>> {
        self.0.iter().copied().reduce(|all, one| all.union(&one))
    }
}

/// What stays or steps aside together, such as a formula with its number and its reason: the lines
/// of each part.
pub(crate) type Group = Vec<Vec<Bounds<f32>>>;

/// What a look at names is laid out from.
pub(crate) struct Setting<'a> {
    pub(crate) side: &'a Side,
    pub(crate) parts: Parts,
    pub(crate) words: &'a HashMap<usize, Words>,
    pub(crate) column: TextColumn,
    /// The tinted boxes of the page, an outer one before those in it.
    pub(crate) boxes: &'a [TintedBox],
    pub(crate) font: Font,
    /// Of the note's text.
    pub(crate) note_size: Pixels,
    /// The text area of the page, and what of it is in sight.
    pub(crate) area: Bounds<f32>,
    pub(crate) seen: Bounds<f32>,
    /// What is written to the left and the right of the formula.
    pub(crate) beside: &'a [Passage],
    /// A figure that the names are not to lie on.
    pub(crate) figure: Option<Bounds<f32>>,
    /// The lines of the reason of the formula, if that stands over it.
    pub(crate) lead: &'a [Bounds<f32>],
    /// What else stands on the page, each only there as a whole: paragraphs with their lines,
    /// formulas, pictures, tables.
    pub(crate) around: &'a [Group],
    /// The other formulas among those groups.
    pub(crate) formulas: &'a [Bounds<f32>],
    /// The rows of the formula, and where the number of each is if it stands away from it.
    pub(crate) rows: &'a [(Bounds<f32>, Option<Bounds<f32>>)],
    pub(crate) scale: f32,
}

#[derive(Clone)]
struct LaidLabel {
    is_above: bool,
    bounds: Bounds<f32>,
    form: Form,
    /// The hairline to each place where the sign stands and can be reached from the side of its
    /// name, the one that is there at rest first.
    wires: Vec<(usize, Vec<Point<f32>>)>,
}

/// How the parts of a name stand.
#[derive(Clone, Copy)]
enum Form {
    /// The value under the words.
    Tall,
    /// All in one line, where there is no room for more.
    Flat { has_value: bool },
}

/// A side of the row that has names.
struct LaidSide {
    is_above: bool,
    /// What steps aside on that side of the row is under these.
    covers: Vec<Bounds<f32>>,
    /// How far out something reaches that stays beside them: the row, or its reason.
    stays: f32,
}

/// What the names on both sides of a row do to the rest of the page.
struct Aside {
    sides: Vec<LaidSide>,
    /// What steps aside, and the lines of all that stays.
    gone: Vec<Bounds<f32>>,
    stays: Vec<Bounds<f32>>,
}

/// Signs of the row that are always drawn alike.
struct Piece {
    sprite: Sprite,
    /// The name whose colour they have.
    label: Option<usize>,
    /// The things that they belong to.
    things: Vec<usize>,
}

/// Names that are laid out, for as long as the page does not move.
pub(crate) struct Laid {
    pub(crate) parts: Parts,
    labels: Vec<LaidLabel>,
    /// On a crowded page the names share a place. Point or Tab to change it.
    one_at_a_time: bool,
    /// For each thing the hairline of each label while that thing is meant, as an index into the
    /// lines of the label.
    lines: Vec<Vec<Option<usize>>>,
    sides: Vec<LaidSide>,
    /// Around the lines of text that stay, where no hairline is drawn.
    letters: Vec<Bounds<f32>>,
    /// Around the signs of the row.
    row: Bounds<f32>,
    /// Where a thing can be meant with the mouse: its signs, the smallest first, then the whole of
    /// a term, then the names.
    pub(crate) targets: Vec<(Bounds<f32>, usize)>,
    /// All signs of the row.
    pieces: Vec<Piece>,
    /// For each label its place in the eight colours.
    places: Vec<usize>,
    name_size: Pixels,
    column: TextColumn,
    font: Font,
    unit: f32,
    scale: f32,
}

/// Which thing is meant, which was before, and how far the light has gone over.
#[derive(Clone, Copy)]
pub(crate) struct Light {
    pub(crate) lit: Option<usize>,
    pub(crate) before: Option<usize>,
    pub(crate) turned: f32,
}

impl Light {
    /// Goes from what `at` says of the thing that was meant to what it says of the one that is.
    fn goes(self, at: impl Fn(Option<usize>) -> f32) -> f32 {
        let before = at(self.before);
        before + (at(self.lit) - before) * self.turned
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Inks {
    pub(crate) ink: Hsla,
    /// Of a term in a figure, which has no colour of its own.
    pub(crate) lit: Hsla,
    /// Behind the row, which the colours of the names are made for.
    pub(crate) paper: Hsla,
}

/// What a label is drawn with.
#[derive(Clone, Copy)]
struct Look<'a> {
    font: &'a Font,
    size: Pixels,
    column: TextColumn,
    ink: Hsla,
    quiet: Hsla,
}

/// The element of one label, `width` wide if that is given, with its value directly under its words.
fn label(words: &Words, look: Look, width: Option<Pixels>, window: &Window, cx: &App) -> Div {
    let Look {
        font,
        size,
        column,
        ink,
        quiet,
    } = look;
    let slanted = words.is_agents.then(|| font.clone().italic());
    let font = slanted.as_ref().unwrap_or(font);
    let text = |words: &FormulaText, size: Pixels, color: Hsla| {
        div()
            .when_some(slanted.clone(), |text, slanted| text.font(slanted))
            .text_size(size)
            .line_height(size * 1.27)
            .child(words.render_centred(column, font, size, color, size * 0.27, window, cx))
    };
    let head = div()
        .flex()
        .flex_col()
        .children(words.means.as_ref().map(|means| text(means, size, ink)))
        .children(words.sub.as_ref().map(|sub| text(sub, size * 0.86, quiet)));
    div()
        .flex()
        .flex_col()
        .when_some(width, |label, width| label.w(width))
        .child(head)
        .children(words.value.as_ref().map(|value| {
            // As tall as a line also when it is a formula, or the values of two equally
            // long names would not stand at one height.
            text(value, size, quiet)
                .mt(size * 0.15)
                .line_height(size * 1.8)
                .min_h(size * 1.8)
                .flex()
                .flex_col()
                .justify_center()
        }))
}

/// The element of one label in a single line.
fn flat_label(words: &Words, look: Look, has_value: bool, window: &Window, cx: &App) -> Div {
    let slanted = words.is_agents.then(|| look.font.clone().italic());
    let font = slanted.as_ref().unwrap_or(look.font);
    let size = look.size;
    let text = |words: &FormulaText, color: Hsla| {
        let words = words.render_centred(look.column, font, size, color, size * 0.27, window, cx);
        div().flex_none().child(words)
    };
    let value = words.value.as_ref().filter(|_| has_value);
    div()
        .flex()
        .justify_center()
        .gap(size * 0.5)
        .whitespace_nowrap()
        .when_some(slanted.clone(), |label, slanted| label.font(slanted))
        .text_size(size)
        .line_height(size * 1.27)
        .children(
            words
                .means
                .as_ref()
                .or(words.sub.as_ref())
                .map(|words| text(words, look.ink)),
        )
        .children(value.map(|value| text(value, look.quiet)))
}

/// What a figure says of the thing that is meant: its value, and of a term also what it means.
pub(crate) fn said(
    words: &Words,
    is_term: bool,
    font: &Font,
    size: Pixels,
    column: TextColumn,
    color: Hsla,
    window: &Window,
    cx: &App,
) -> Option<Div> {
    let means = words.means.as_ref().filter(|_| is_term);
    let texts = means.into_iter().chain(&words.value).collect::<Vec<_>>();
    if texts.is_empty() {
        return None;
    }
    let comma = (texts.len() > 1).then(|| div().pr(size * 0.3).child(","));
    let mut texts = texts.into_iter().map(|text| {
        div().child(text.render_centred(column, font, size, color, size * 0.27, window, cx))
    });
    Some(
        div()
            .flex()
            .whitespace_nowrap()
            .font(font.clone())
            .text_size(size)
            .line_height(size * 1.27)
            .text_color(color)
            .children(texts.next())
            .children(comma)
            .children(texts),
    )
}

pub(crate) fn measure(
    element: Div,
    width: Option<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Size<Pixels> {
    let width = width.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite);
    element
        .into_any_element()
        .layout_as_root(size(width, AvailableSpace::MinContent), window, cx)
}

fn area(bounds: &Bounds<f32>) -> f32 {
    bounds.size.width * bounds.size.height
}

/// See [`Laid::pieces`]. A sign inside two names belongs to the smaller one.
fn pieces(side: &Side, parts: &Parts) -> Vec<Piece> {
    let label_of = |sign: usize| {
        let labels = parts.labels.iter().enumerate();
        labels
            .flat_map(|(label, one)| one.places.iter().map(move |place| (label, place)))
            .filter(|(_, place)| place.contains(&sign))
            .min_by_key(|(_, place)| place.len())
            .map(|(label, _)| label)
    };
    let mut alike: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for &sign in &side.signs {
        let things = parts.things.iter().enumerate();
        let things = things
            .filter(|(_, thing)| thing.signs.contains(&sign))
            .map(|(thing, _)| thing)
            .collect::<Vec<_>>();
        alike
            .entry((label_of(sign), things))
            .or_default()
            .push(sign);
    }
    alike
        .into_iter()
        .filter_map(|((label, things), signs)| {
            Some(Piece {
                sprite: Sprite::new(side, &signs)?,
                label,
                things,
            })
        })
        .collect()
}

/// See [`Laid::targets`]. `margin` is how near is near enough.
fn targets(
    side: &Side,
    parts: &Parts,
    labels: &[LaidLabel],
    margin: f32,
) -> Vec<(Bounds<f32>, usize)> {
    let mut targets = parts
        .things
        .iter()
        .enumerate()
        .flat_map(|(thing, one)| {
            one.signs
                .iter()
                .map(move |&sign| (side.sign_box(sign).dilate(margin), thing))
        })
        .collect::<Vec<_>>();
    targets.sort_by(|a, b| area(&a.0).total_cmp(&area(&b.0)));
    targets.extend(
        parts
            .things
            .iter()
            .enumerate()
            .filter(|(_, one)| one.is_term)
            .filter_map(|(thing, one)| Some((side.box_of(&one.signs)?.dilate(margin), thing))),
    );
    // A name means its sign, or else the first term that it is in.
    targets.extend(labels.iter().enumerate().filter_map(|(label, one)| {
        let speaks = |term: bool| {
            parts
                .things
                .iter()
                .position(|thing| thing.is_term == term && thing.labels.contains(&label))
        };
        Some((one.bounds, speaks(false).or_else(|| speaks(true))?))
    }));
    targets
}

/// The first place of a label from which a line goes straight out of the row on this side.
fn straight_of(side: &Side, label: &Label, is_above: bool, unit: f32) -> Option<usize> {
    let mut places = label.places.iter();
    places.position(|place| straight(side, place, is_above, unit).is_some())
}

/// What the names on one side of a row are laid out with.
#[derive(Clone, Copy)]
struct Bench<'a> {
    side: &'a Side,
    parts: &'a Parts,
    words: &'a HashMap<usize, Words>,
    look: Look<'a>,
    /// How wide each label would be.
    natural: &'a [f32],
    room: Room,
    row: Bounds<f32>,
    /// Whether a name is one line, with or without its value.
    flat: Option<bool>,
    /// What is written at the height of the row, where a page is set like a book. All of it stays
    /// or all of it steps aside.
    reasons: &'a [Bounds<f32>],
    /// The reason that stands over the row, if the names over it are to begin beyond that.
    lead: Option<Bounds<f32>>,
    /// How much further out than they have to the names under the row and those over it begin.
    further: [f32; 2],
    /// The boxes that the row is in, the outer one first, with their corners.
    holding: &'a [(Bounds<f32>, f32)],
    unit: f32,
    scale: f32,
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
fn other_rows(side: &Side, rows: &[(Bounds<f32>, Option<Bounds<f32>>)], unit: f32) -> Vec<Group> {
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
struct OneSide {
    is_above: bool,
    labels: Vec<(usize, LaidLabel)>,
    has_two_lines: bool,
    /// Where the last of them ends.
    far: f32,
    /// How far from the row the last of them ends.
    reach: f32,
}

/// What is around all of these.
fn around(all: &[Bounds<f32>]) -> Option<Bounds<f32>> {
    all.iter().copied().reduce(|all, one| all.union(&one))
}

/// Whether two places have more in common than an edge.
fn overlap(a: &Bounds<f32>, b: &Bounds<f32>) -> bool {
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
    fn is_reason_free(&self, sides: &[OneSide]) -> bool {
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
    fn is_wide_enough(&self, sides: &[OneSide]) -> bool {
        let mut labels = sides.iter().flat_map(|side| &side.labels);
        labels.all(|(label, laid)| {
            laid.bounds.size.width + 1. >= self.natural[*label].min(self.room.narrowest)
        })
    }

    /// The same with names only where the reason leaves room for them, if it does.
    fn beside_the_reason(&self) -> Option<Self> {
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
    fn lay_all(&self, under: f32, over: f32, window: &mut Window, cx: &mut App) -> Vec<OneSide> {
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
    fn taken_by(&self, sides: &[OneSide], air: f32) -> (Vec<Bounds<f32>>, Vec<Bounds<f32>>) {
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
    fn covers(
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
    fn missing(&self, side: &OneSide, stays: &[Bounds<f32>], least: f32) -> f32 {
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
fn lines_of(parts: &Parts, thing: &Thing, labels: &[LaidLabel], unit: f32) -> Vec<Option<usize>> {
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

impl Laid {
    /// How far from the letters of a line of text a hairline stops, and how much of it is to be
    /// seen at least on each side of them.
    const STOP: f32 = 2.;
    const SEEN: f32 = 9.;
    /// How much of it there should be between a line of text and the name.
    const TO_NAME: [f32; 2] = [12., Self::SEEN];
    /// How far the ground of a box goes on past the last name in it.
    const FOOT: f32 = 10.;
    /// What stands nearer than this over or under a name steps aside too. Its letters do
    /// not fill it, so they are further away.
    const AIR: f32 = 2.;
    /// The same for a box that has grown for it, and for the reason that is read with the row.
    const CLEAR: f32 = 8.;
    /// The same to the left and the right of a name, and all around a hairline.
    const BESIDE: f32 = 6.;
    const ALONG: f32 = 3.;
    /// The most that a box around another keeps between their ends.
    const MARGIN: f32 = 16.;

    pub(crate) fn new(setting: Setting, window: &mut Window, cx: &mut App) -> Self {
        let Setting {
            side,
            parts,
            words,
            column,
            boxes,
            font,
            note_size,
            area,
            seen,
            beside,
            figure,
            lead,
            around,
            formulas,
            rows,
            scale,
        } = setting;
        let unit = note_size.as_f32() * scale / 19.;
        let name_size = note_size * 0.88;
        let black = gpui::black();
        let look = Look {
            font: &font,
            size: name_size,
            column,
            ink: black,
            quiet: black,
        };
        let row = side.box_of(&side.signs).unwrap_or(side.row);

        let natural = parts
            .labels
            .iter()
            .map(|one| {
                words.get(&one.entry).map_or(0., |words| {
                    let element = label(words, look, None, window, cx);
                    (measure(element, None, window, cx).width.as_f32() * scale).ceil() + 1.
                })
            })
            .collect::<Vec<_>>();
        let pad = 8. * unit;
        // Names stay between the sides of a box that their row is in.
        let (left, right) = paint::on_screen(boxes, scale)
            .iter()
            .rev()
            .find(|(bounds, ..)| bounds.contains(&row.center()))
            .map_or((area.left(), area.right()), |(bounds, ..)| {
                (bounds.left(), bounds.right())
            });
        let start = area.left() + column.left.as_f32() * scale;
        let end = area.left() + (column.left + column.width).as_f32() * scale;
        let room = Room {
            column: (start.max(left), end.min(right)),
            edges: (
                (start - 40. * unit).max(left + pad),
                (end + 40. * unit).min(right - pad),
            ),
            widest: 8.5 * name_size.as_f32() * scale,
            narrowest: 5.5 * name_size.as_f32() * scale,
            gap: 18. * unit,
        };
        // A look at a row of a book takes the reason beside it as one thing. That of the next
        // formula can begin as high, and goes with its own.
        let is_of_another = |text: &Passage| {
            let mut with_more = around.iter().filter(|group| group.len() > 1).flatten();
            with_more.any(|part| {
                let mut lines = text.0.iter();
                lines.any(|line| part.iter().any(|one| line.contains(&one.center())))
            })
        };
        let (at_the_row, others): (Vec<_>, Vec<_>) = beside
            .iter()
            .partition(|text| text.is_at(side.row) && !is_of_another(text));
        let mut around = around.to_vec();
        around.extend(others.iter().map(|text| {
            let letters = text.0.iter().map(|line| letters_of(*line));
            vec![letters.collect::<Vec<_>>()]
        }));
        let mut others = other_rows(side, rows, unit);
        // The reason over a formula stands over its first row.
        let mut lead = lead;
        let is_first = rows
            .iter()
            .all(|(row, _)| row.center().y >= side.row.center().y - 1.);
        if !is_first && let Some(first) = others.first_mut() {
            first.push(lead.to_vec());
            lead = &[];
        }
        around.extend(others);
        let (holding, whole): (Vec<_>, Vec<_>) = paint::on_screen(boxes, scale)
            .into_iter()
            .map(|(bounds, _, corner)| (bounds, corner))
            .partition(|(bounds, _)| bounds.contains(&row.center()));
        // The words of a box go with its colour.
        around.extend(whole.iter().map(|(bounds, _)| vec![vec![*bounds]]));
        let reasons = at_the_row.into_iter().flat_map(|text| &text.0);
        let reasons = reasons.copied().collect::<Vec<_>>();
        // A figure that the names speak of stays.
        around.retain(|group| {
            !group.iter().flatten().any(|part| {
                reasons.iter().any(|text| part.contains(&text.center()))
                    || figure.is_some_and(|figure| figure.intersects(part))
            })
        });
        // The title of a box stands over all that is told of what is in it.
        let titles = holding.iter().filter_map(|(bounds, corner)| {
            let inside = around.iter().flatten().flatten().chain(lead);
            let inside = inside.chain(&reasons).chain([&side.row]);
            let first = inside
                .filter(|part| bounds.contains(&part.center()))
                .map(|part| part.top())
                .fold(bounds.bottom(), f32::min);
            let title = Bounds::from_corners(
                point(bounds.left(), bounds.top() + 2. * corner),
                point(bounds.right(), first - 4. * unit),
            );
            (title.size.height > 8. * unit).then(|| vec![vec![title]])
        });
        let titles = titles.collect::<Vec<_>>();
        around.extend(titles);
        let bench = Bench {
            side,
            parts: &parts,
            words,
            look,
            natural: &natural,
            room,
            row,
            flat: None,
            reasons: &reasons,
            lead: None,
            further: [0.; 2],
            holding: &holding,
            unit,
            scale,
        };

        let below = figure.filter(|figure| figure.top() >= row.bottom());
        let above = figure.filter(|figure| figure.bottom() <= row.top());
        let under = below.map_or(seen.bottom(), |figure| figure.top()) - row.bottom();
        let over = row.top() - above.map_or(seen.top(), |figure| figure.bottom());
        let mut laid_sides = bench.lay_all(under, over, window, cx);
        let mut is_reason_free = bench.is_reason_free(&laid_sides);
        let mut laid_with = bench;
        let fits = |sides: &[OneSide]| {
            sides.iter().all(|side| {
                let depth = if side.is_above { over } else { under };
                side.reach + 6. * unit <= depth
            })
        };
        // It can stay if the names stand closer together. If not, it steps aside for them.
        if !is_reason_free && let Some(bench) = bench.beside_the_reason() {
            let closer = bench.lay_all(under, over, window, cx);
            let has_room = !closer.iter().any(|side| side.has_two_lines)
                || fits(&closer) && bench.is_wide_enough(&closer);
            if has_room && bench.is_reason_free(&closer) {
                laid_sides = closer;
                laid_with = bench;
                is_reason_free = true;
            }
        }
        // A reason over the row stays too: the names that would lie on it begin beyond it.
        let is_on_the_lead = |sides: &[OneSide], lead: &[Bounds<f32>]| {
            let (_, taken) = bench.taken_by(sides, Laid::CLEAR);
            lead.iter()
                .any(|line| taken.iter().any(|taken| overlap(taken, line)))
        };
        if is_on_the_lead(&laid_sides, lead) {
            let beyond = Bench {
                lead: self::around(lead),
                ..bench
            };
            let laid = beyond.lay_all(under, over, window, cx);
            if fits(&laid) && !is_on_the_lead(&laid, lead) {
                laid_sides = laid;
                laid_with = beyond;
            } else {
                around.push(vec![lead.to_vec()]);
                lead = &[];
            }
        }
        // A hairline goes on over the colour of a box, and stops only at the lines in it.
        let aside = |sides: &[OneSide]| {
            let mut aside = bench.covers(sides, is_reason_free, lead, &around);
            let is_box = |one: &Bounds<f32>| whole.iter().any(|(bounds, _)| bounds == one);
            aside.stays.retain(|one| !is_box(one));
            aside
        };
        let mut now = aside(&laid_sides);
        // Where a line of text that stays hides the end of a hairline, the names begin a little
        // further out, if nothing else has to go for that.
        let is_above = |sides: &[OneSide]| {
            let labels = sides.iter().flat_map(|side| &side.labels);
            let mut labels = labels
                .map(|(index, label)| (*index, label.is_above))
                .collect::<Vec<_>>();
            labels.sort_unstable();
            labels
        };
        for (is_over, least) in [false, true]
            .into_iter()
            .flat_map(|is_over| Self::TO_NAME.map(|least| (is_over, least * unit)))
        {
            let side = laid_sides.iter().find(|side| side.is_above == is_over);
            let missing = side.map_or(0., |side| laid_with.missing(side, &now.stays, least));
            if missing <= 0. {
                continue;
            }
            let mut with = laid_with;
            with.further[usize::from(is_over)] += missing.ceil();
            let further = with.lay_all(under, over, window, cx);
            if !fits(&further)
                || is_above(&further) != is_above(&laid_sides)
                || is_reason_free && !bench.is_reason_free(&further)
                || is_on_the_lead(&further, lead)
            {
                continue;
            }
            let then = aside(&further);
            if then.gone.iter().all(|gone| now.gone.contains(gone)) {
                (laid_sides, laid_with, now) = (further, with, then);
            }
        }
        let mut one_at_a_time = false;
        let mut neighbours = rows
            .iter()
            .map(|(row, _)| row)
            .filter(|row| !row.contains(&side.row.center()))
            .chain(formulas);
        if neighbours.any(|row| now.gone.iter().any(|part| overlap(row, part))) {
            // Keep the working on the page, including each step's reason.
            let mut stays = around
                .iter()
                .flatten()
                .flatten()
                .copied()
                .collect::<Vec<_>>();
            stays.extend_from_slice(lead);
            stays.extend_from_slice(&reasons);
            stays.extend(figure);
            one_at_a_time = bench.clear_of_work(&mut laid_sides, seen, &stays, window, cx);
            now.sides.clear();
            now.stays = stays;
        }
        let Aside { sides, stays, .. } = now;
        let letters = stays.iter().map(|text| text.dilate(Self::STOP * unit));
        let letters = letters.collect();
        let mut laid = vec![None; parts.labels.len()];
        for (index, label) in laid_sides.into_iter().flat_map(|side| side.labels) {
            laid[index] = Some(label);
        }
        let labels = laid.into_iter().flatten().collect::<Vec<_>>();
        let things = parts.things.iter();
        let lines = things
            .map(|thing| lines_of(&parts, thing, &labels, unit))
            .collect();
        let pointed = if one_at_a_time { &[][..] } else { &labels };
        let targets = targets(side, &parts, pointed, 4. * unit);
        let pieces = pieces(side, &parts);
        let entries = parts.labels.iter().map(|label| label.entry);
        let places = colours::places_behind(&entries.collect::<Vec<_>>(), |entry| {
            words.get(&entry).is_some_and(|words| words.is_agents)
        });
        Self {
            parts,
            labels,
            one_at_a_time,
            lines,
            sides,
            letters,
            row,
            targets,
            pieces,
            places,
            name_size,
            column,
            font,
            unit,
            scale,
        }
    }

    pub(crate) fn sprite_names(&self) -> impl Iterator<Item = &SharedString> {
        self.pieces.iter().map(|piece| &piece.sprite.name)
    }

    /// The colour of each name on this paper.
    fn colours(&self, paper: Hsla) -> Vec<Colour> {
        let places = self.places.iter();
        places.map(|&place| colours::on(place, paper)).collect()
    }

    /// The colour in which a figure shows a thing: that of its name, and a term has none.
    pub(crate) fn colour_of(&self, thing: Option<usize>, inks: Inks) -> Hsla {
        let thing = thing.and_then(|thing| self.parts.things.get(thing));
        thing
            .filter(|thing| !thing.is_term)
            .and_then(|thing| self.places.get(*thing.labels.first()?))
            .map_or(inks.lit, |&place| colours::on(place, inks.paper).full)
    }

    /// How much of a name is left, going from the thing that was meant to the one that is.
    fn share_of(&self, label: usize, light: Light, left_of_quiet: f32) -> f32 {
        light.goes(|lit| {
            let is_meant = lit
                .and_then(|lit| self.parts.things.get(lit))
                .is_none_or(|thing| thing.labels.contains(&label));
            if is_meant { 1. } else { left_of_quiet }
        })
    }

    /// The signs of the row in the colours of their names, on paper that covers those of the page.
    /// The dots are the same, so at a `presence` of nought it looks as if nothing were there.
    /// `strength` is how much of all this has come.
    pub(crate) fn row(
        &self,
        t: f32,
        is_still: bool,
        light: Light,
        inks: Inks,
        presence: f32,
        strength: f32,
    ) -> Vec<Stroke> {
        let come = ramp(t, if is_still { STILL } else { COVER }) * presence;
        let colours = self.colours(inks.paper);
        let ground = Stroke::Fill {
            corners: Corners::default(),
            bounds: self.row.dilate(1.),
            color: inks.paper.opacity(strength),
        };
        let signs = self.pieces.iter().map(|piece| {
            let share = light.goes(|lit| match lit {
                Some(lit) if !piece.things.contains(&lit) => ASIDE,
                _ => 1.,
            });
            let share = 1. - (1. - share) * presence;
            let colour = piece.label.and_then(|label| colours.get(label));
            let color = colour.map_or(inks.ink, |colour| mix(inks.ink, colour.full, come));
            Stroke::Sign {
                sprite: piece.sprite.clone(),
                offset: point(0., 0.),
                scale: 1.,
                color: color.opacity(share * strength),
            }
        });
        std::iter::once(ground).chain(signs).collect()
    }

    /// The paper over what stands aside, `t` milliseconds after the names were asked for. It goes
    /// under [`Self::row`].
    pub(crate) fn covers(
        &self,
        t: f32,
        is_still: bool,
        boxes: &[TintedBox],
        page: Hsla,
        clear: Option<Hole>,
    ) -> Vec<Stroke> {
        let covered = ramp(t, if is_still { STILL } else { COVER });
        // What a box says steps aside with its colour. Only the boxes that hold the row stay, and
        // those of the figure.
        let kept = [
            Some(self.row.center()),
            clear.map(|hole| hole.bounds.center()),
        ];
        let boxes = boxes
            .iter()
            .filter(|one| {
                let mut kept = kept.iter().flatten();
                kept.any(|at| one.bounds.contains(&at.map(|value| px(value / self.scale))))
            })
            .copied()
            .collect::<Vec<_>>();
        let mut strokes = Vec::new();
        for side in &self.sides {
            // The ground of the boxes around the row goes on under the last name, or over it.
            let here = self
                .labels
                .iter()
                .filter(|one| one.is_above == side.is_above);
            let ends = here.map(|label| label.bounds);
            let foot = if side.is_above {
                ends.map(|bounds| bounds.top())
                    .fold(self.row.top(), f32::min)
                    - Self::FOOT * self.unit
            } else {
                ends.map(|bounds| bounds.bottom())
                    .fold(self.row.bottom(), f32::max)
                    + Self::FOOT * self.unit
            };
            let growth = paint::Growth {
                row: self.row.center(),
                foot,
                is_above: side.is_above,
                grown: if is_still { 1. } else { covered },
                margin: Self::MARGIN * self.unit,
                stays: side.stays,
            };
            strokes.extend(paint::cover(
                &side.covers,
                &boxes,
                self.scale,
                page,
                covered,
                clear,
                growth,
            ));
        }
        strokes
    }

    /// How much is left of something of the page that is drawn over it once more, such as the words
    /// of a reason: nothing where it steps aside for the names.
    pub(crate) fn left_of(&self, place: Bounds<f32>, t: f32, is_still: bool) -> f32 {
        let mut covers = self.sides.iter().flat_map(|side| &side.covers);
        if covers.any(|cover| cover.contains(&place.center())) {
            1. - ramp(t, if is_still { STILL } else { COVER })
        } else {
            1.
        }
    }

    /// The hairlines.
    pub(crate) fn wires(&self, t: f32, is_still: bool, light: Light, inks: Inks) -> Vec<Stroke> {
        let mut strokes = Vec::new();
        let colours = self.colours(inks.paper);
        // What is meant, then what was before: that fades with the lines that it had.
        let things = light.lit.map(|lit| [Some(lit), light.before]);
        let things = things.into_iter().flatten().flatten();
        let things = things.filter(|thing| *thing < self.lines.len());
        for (index, label) in self.labels.iter().enumerate() {
            let shown = self.share_of(index, light, 0.);
            let wire = match things
                .clone()
                .find(|thing| self.parts.things[*thing].labels.contains(&index))
            {
                Some(thing) => self.lines[thing][index].and_then(|line| label.wires.get(line)),
                None => label.wires.first(),
            };
            let (Some((_, wire)), Some(colour)) = (wire, colours.get(index)) else {
                continue;
            };
            let start = WIRE + EACH * index.min(6) as f32;
            let (grown, shown) = if is_still {
                (1., shown * ramp(t, STILL))
            } else {
                (cubic_in_out(ramp(t, start..start + GROWS)), shown)
            };
            if grown > 0. && shown > 0. {
                let least = Self::SEEN * self.unit;
                let pieces = between_letters(&part_of(wire, grown), &self.letters, least);
                strokes.extend(pieces.into_iter().map(|points| Stroke::Line {
                    points,
                    color: colour.full.opacity(shown),
                }));
            }
        }
        strokes
    }

    fn shown(&self, index: usize, light: Light) -> bool {
        if !self.one_at_a_time {
            return true;
        }
        let name = light
            .lit
            .and_then(|lit| self.parts.things.get(lit))
            .and_then(|thing| thing.labels.first())
            .copied()
            .unwrap_or(0);
        index == name && self.labels[index].bounds.size.height > 0.
    }

    /// The labels, each with where it goes, in pixels of the layout, and its colour.
    pub(crate) fn words(
        &self,
        t: f32,
        is_still: bool,
        light: Light,
        inks: Inks,
        presence: f32,
        words: &HashMap<usize, Words>,
        window: &Window,
        cx: &App,
    ) -> Vec<(Bounds<Pixels>, Div, Hsla)> {
        let colours = self.colours(inks.paper);
        self.labels
            .iter()
            .zip(&self.parts.labels)
            .enumerate()
            .filter_map(|(index, (laid, label_of))| {
                if !self.shown(index, light) {
                    return None;
                }
                let start = WIRE + EACH * index.min(6) as f32 + WORDS;
                let (appeared, slide) = if is_still {
                    (ramp(t, STILL), 0.)
                } else {
                    let come = quart_out(ramp(t, start..start + APPEARS));
                    let from = if laid.is_above { 5. } else { -5. };
                    (ramp(t, start..start + APPEARS), from * (1. - come))
                };
                let opacity = appeared * presence * self.share_of(index, light, QUIET);
                if opacity <= 0. {
                    return None;
                }
                let words = words.get(&label_of.entry)?;
                let colour = colours.get(index)?;
                let mut bounds = logical(laid.bounds, self.scale);
                bounds.origin.y += px(slide * self.unit / self.scale);
                let look = Look {
                    font: &self.font,
                    size: self.name_size,
                    column: self.column,
                    ink: colour.full.opacity(opacity),
                    quiet: colour.quieter.opacity(opacity),
                };
                let width = bounds.size.width;
                let element = match laid.form {
                    Form::Tall => label(words, look, Some(width), window, cx),
                    Form::Flat { has_value } => {
                        flat_label(words, look, has_value, window, cx).w(width)
                    }
                };
                Some((bounds, element, look.ink))
            })
            .collect()
    }

    /// Where the labels are once they have come, in pixels of the layout.
    pub(crate) fn places(&self, light: Light) -> impl Iterator<Item = Bounds<Pixels>> {
        self.labels
            .iter()
            .enumerate()
            .filter(move |(index, _)| self.shown(*index, light))
            .map(|(_, label)| logical(label.bounds, self.scale))
    }
}

fn cubic_in_out(x: f32) -> f32 {
    if x < 0.5 {
        4. * x * x * x
    } else {
        1. - (-2. * x + 2.).powi(3) / 2.
    }
}

#[test]
fn no_short_stroke_is_left_above_a_heading() {
    // Two lines run up from their signs, under a heading, to the names above it.
    let heading = Bounds::new(point(0., 20.), size(100., 24.));
    for left in [4., 8.] {
        let wire = [point(24., 68.), point(24., 20. - left)];
        let pieces = between_letters(&wire, &[heading], Laid::SEEN);
        assert_eq!(pieces.len(), 1, "{pieces:?}");
        assert_eq!(pieces[0][0], wire[0]);
    }
}
