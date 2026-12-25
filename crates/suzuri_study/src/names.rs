//! The names of the signs of a row: which signs have one, what Tab goes through, where each name
//! stands under the row or over it, and the hairline that leads to it. All places are in pixels of
//! the screen.

// Until the names are laid out with it.
#[allow(dead_code)]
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

/// A name as it stands under the row.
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
        if label.places.iter().all(|place| in_a_term(place)) {
            continue;
        }
        things.push(Thing {
            entry: label.entry,
            is_term: false,
            signs: signs_of(label.entry),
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
        26. / deepest as f32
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
            let Some(&start) = foot.last() else {
                return Vec::new();
            };
            let mut corners = foot.clone();
            if way != 0 {
                let turn = from + direction * (12. + level as f32 * step) * unit;
                corners.push(point(start.x, turn));
                corners.push(point(center, turn));
                corners.push(point(center, end));
            } else {
                corners.push(point(start.x, end));
            }
            rounded(&corners, 9. * unit)
        })
        .collect();
    (lines, end)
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
}

impl Words {
    pub(crate) fn new(name: &Name, parts: impl Fn(&str) -> Vec<TextPart>) -> Self {
        let text = |words: &str| (!words.is_empty()).then(|| FormulaText::new(&parts(words)));
        Self {
            means: text(&name.means),
            sub: name.sub.as_deref().and_then(text),
            value: name.value.as_deref().and_then(text),
        }
    }

    pub(crate) fn texts(&self) -> impl Iterator<Item = &FormulaText> {
        [&self.means, &self.sub, &self.value].into_iter().flatten()
    }
}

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
    /// A figure that the names are not to lie on.
    pub(crate) figure: Option<Bounds<f32>>,
    pub(crate) scale: f32,
}

struct LaidLabel {
    bounds: Bounds<f32>,
    /// The part above the value, the same for all labels of a line.
    means_height: Pixels,
    /// The hairline to each place where the sign stands, the preferred one first.
    wires: Vec<(usize, Vec<Point<f32>>)>,
}

/// Names that are laid out, for as long as the page does not move.
pub(crate) struct Laid {
    pub(crate) parts: Parts,
    labels: Vec<LaidLabel>,
    is_above: bool,
    /// What stands below the row, or above it, is under this.
    cover: Bounds<f32>,
    /// Around the signs of the row.
    row: Bounds<f32>,
    /// Where a thing can be meant with the mouse: its signs, the smallest first, then the whole of
    /// a term, then the names.
    pub(crate) targets: Vec<(Bounds<f32>, usize)>,
    /// Of each thing: the rest of the row, and its own signs.
    sprites: Vec<(Option<Sprite>, Option<Sprite>)>,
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

#[derive(Clone, Copy)]
pub(crate) struct Inks {
    pub(crate) ink: Hsla,
    pub(crate) lit: Hsla,
    pub(crate) words: Hsla,
    pub(crate) quiet_words: Hsla,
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

/// The element of one label, `width` wide if that is given. `value_at`: how far down its value
/// stands; `None` leaves it out.
fn label(
    words: &Words,
    look: Look,
    width: Option<Pixels>,
    value_at: Option<Pixels>,
    window: &Window,
    cx: &App,
) -> Div {
    let Look {
        font,
        size,
        column,
        ink,
        quiet,
    } = look;
    let text = |words: &FormulaText, size: Pixels, color: Hsla| {
        div()
            .text_size(size)
            .line_height(size * 1.27)
            .child(words.render_centred(column, font, size, color, size * 0.27, window, cx))
    };
    let head = div()
        .flex()
        .flex_col()
        .children(words.means.as_ref().map(|means| text(means, size, ink)))
        .children(words.sub.as_ref().map(|sub| text(sub, size * 0.86, quiet)))
        .when_some(value_at, |head, height| head.min_h(height));
    div()
        .flex()
        .flex_col()
        .when_some(width, |label, width| label.w(width))
        .child(head)
        .children(
            words
                .value
                .as_ref()
                .filter(|_| value_at.is_some())
                .map(|value| {
                    text(value, size, quiet)
                        .mt(size * 0.15)
                        .line_height(size * 1.8)
                }),
        )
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

impl Laid {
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
            figure,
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
                    let element = label(words, look, None, Some(px(0.)), window, cx);
                    (measure(element, None, window, cx).width.as_f32() * scale).ceil() + 1.
                })
            })
            .collect::<Vec<_>>();
        // As a first guess each under the middle of its first place.
        let middle = |signs: &[usize]| side.box_of(signs).map_or(0., |b| b.center().x);
        let anchors = parts
            .labels
            .iter()
            .map(|label| label.places.first().map_or(0., |place| middle(place)))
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
        let slots = arrange(&anchors, &natural, room);

        // How tall each is at its width, and the values of a line on one line.
        let mut heads = [px(0.); 2];
        let widths = slots
            .iter()
            .map(|slot| px(slot.width / scale))
            .collect::<Vec<_>>();
        for ((one, slot), &width) in parts.labels.iter().zip(&slots).zip(&widths) {
            if let Some(words) = words.get(&one.entry) {
                let element = label(words, look, Some(width), None, window, cx);
                let height = measure(element, Some(width), window, cx).height;
                heads[slot.line] = heads[slot.line].max(height);
            }
        }
        let heights = parts
            .labels
            .iter()
            .zip(&slots)
            .zip(&widths)
            .map(|((one, slot), &width)| {
                words.get(&one.entry).map_or(0., |words| {
                    let head = Some(heads[slot.line]);
                    let element = label(words, look, Some(width), head, window, cx);
                    measure(element, Some(width), window, cx).height.as_f32() * scale
                })
            })
            .collect::<Vec<_>>();
        let tallest = [0, 1].map(|line| {
            slots
                .iter()
                .zip(&heights)
                .filter(|(slot, _)| slot.line == line)
                .map(|(_, height)| *height)
                .fold(0., f32::max)
        });
        let between = 8. * unit;
        let block = 61. * unit
            + tallest[0]
            + if tallest[1] > 0. {
                between + tallest[1]
            } else {
                0.
            };
        // Under the row, unless only over it is there room.
        let below = figure.filter(|figure| figure.top() >= row.bottom());
        let above = figure.filter(|figure| figure.bottom() <= row.top());
        let under = below.map_or(seen.bottom(), |figure| figure.top()) - row.bottom();
        let over = row.top() - above.map_or(seen.top(), |figure| figure.bottom());
        let is_above = block > under && over > under;
        let direction = if is_above { -1. } else { 1. };
        let edge = if is_above { row.top() } else { row.bottom() } + direction * 3. * unit;

        let feet_of = |places: &[Vec<usize>]| {
            places
                .iter()
                .map(|place| foot(side, place, is_above, unit))
                .collect::<Vec<_>>()
        };
        let all_feet = parts
            .labels
            .iter()
            .map(|label| feet_of(&label.places))
            .collect::<Vec<_>>();
        // The first place from which the line goes straight out, or else the first.
        let preferred = all_feet
            .iter()
            .map(|feet| feet.iter().position(|foot| foot.len() == 1).unwrap_or(0))
            .collect::<Vec<_>>();
        let feet = all_feet
            .iter()
            .zip(&preferred)
            .map(|(feet, &place)| feet.get(place).cloned().unwrap_or_default())
            .collect::<Vec<_>>();
        // With the feet known, nearer to them.
        let anchors = feet
            .iter()
            .map(|foot| foot.last().map_or(0., |point| point.x))
            .collect::<Vec<_>>();
        let slots = if slots.iter().any(|slot| slot.line > 0) {
            slots
        } else {
            let nearer = arrange(&anchors, &natural, room);
            nearer
                .into_iter()
                .zip(slots)
                .map(|(new, old)| Slot {
                    center: new.center.round(),
                    width: old.width,
                    ..new
                })
                .collect()
        };
        let centers = slots.iter().map(|slot| slot.center).collect::<Vec<_>>();
        let (lines, end) = wires(&feet, &centers, edge, direction, unit);
        // Where each line of labels begins, going out from the row.
        let first = end + direction * 5. * unit;
        let second = first + direction * (tallest[0] + between);

        let mut far = first;
        let labels = slots
            .iter()
            .zip(&heights)
            .enumerate()
            .map(|(index, (slot, &height))| {
                let near = if slot.line == 0 { first } else { second };
                let top = if is_above { near - height } else { near };
                far = if is_above {
                    far.min(top)
                } else {
                    far.max(top + height)
                };
                let mut wires_to = vec![(preferred[index], lines[index].clone())];
                for (place, other) in all_feet[index].iter().enumerate() {
                    if place == preferred[index] {
                        continue;
                    }
                    let mut others = feet.clone();
                    others[index] = other.clone();
                    let (mut lines, _) = wires(&others, &centers, edge, direction, unit);
                    wires_to.push((place, lines.swap_remove(index)));
                }
                if slot.line == 1 {
                    for (_, wire) in &mut wires_to {
                        wire.push(point(slot.center, near - direction * 5. * unit));
                    }
                }
                LaidLabel {
                    bounds: Bounds::new(
                        point((slot.center - slot.width / 2.).round(), top.round()),
                        size(slot.width.round(), height),
                    ),
                    means_height: heads[slot.line],
                    wires: wires_to,
                }
            })
            .collect::<Vec<_>>();

        // All that stands on that side of the row steps aside, and whole lines of it. The number
        // of the row is none of its signs, but it is in the box of the row.
        let cover = if is_above {
            Bounds::from_corners(
                point(area.left(), seen.top().min(far - 6. * unit)),
                point(area.right(), (row.top() - unit).min(side.row.top()).floor()),
            )
        } else {
            Bounds::from_corners(
                point(
                    area.left(),
                    (row.bottom() + unit).max(side.row.bottom()).ceil(),
                ),
                point(area.right(), seen.bottom().max(far + 6. * unit)),
            )
        };
        let targets = targets(side, &parts, &labels, 4. * unit);
        let sprites = parts
            .things
            .iter()
            .map(|thing| {
                let rest = side
                    .signs
                    .iter()
                    .copied()
                    .filter(|sign| !thing.signs.contains(sign))
                    .collect::<Vec<_>>();
                (Sprite::new(side, &rest), Sprite::new(side, &thing.signs))
            })
            .collect();
        Self {
            parts,
            labels,
            is_above,
            cover,
            row,
            targets,
            sprites,
            name_size,
            column,
            font,
            unit,
            scale,
        }
    }

    pub(crate) fn sprite_names(&self) -> impl Iterator<Item = &SharedString> {
        self.sprites
            .iter()
            .flat_map(|(rest, lit)| [rest, lit])
            .flatten()
            .map(|sprite| &sprite.name)
    }

    /// How much of a name is left, going from the thing that was meant to the one that is.
    fn share_of(&self, label: usize, light: Light, left_of_quiet: f32) -> f32 {
        let at = |lit: Option<usize>| {
            let is_meant = lit
                .and_then(|lit| self.parts.things.get(lit))
                .is_none_or(|thing| thing.labels.contains(&label));
            if is_meant { 1. } else { left_of_quiet }
        };
        let before = at(light.before);
        before + (at(light.lit) - before) * light.turned
    }

    /// The paper over what stands aside, the lit signs and the hairlines, `t` milliseconds after
    /// the names were asked for.
    pub(crate) fn strokes(
        &self,
        t: f32,
        is_still: bool,
        light: Light,
        inks: Inks,
        boxes: &[TintedBox],
        page: Hsla,
        clear: Option<Hole>,
    ) -> Vec<Stroke> {
        let covered = ramp(t, if is_still { STILL } else { COVER });
        // The ground of the boxes around the row goes on under the last name, or over it.
        let ends = self.labels.iter().map(|label| label.bounds);
        let foot = if self.is_above {
            ends.map(|bounds| bounds.top())
                .fold(self.row.top(), f32::min)
                - 10. * self.unit
        } else {
            ends.map(|bounds| bounds.bottom())
                .fold(self.row.bottom(), f32::max)
                + 10. * self.unit
        };
        let growth = paint::Growth {
            row: self.row.center(),
            foot,
            is_above: self.is_above,
            grown: if is_still { 1. } else { covered },
            margin: 16. * self.unit,
        };
        let mut strokes = paint::cover(self.cover, boxes, self.scale, page, covered, clear, growth);
        let meant = |lit: Option<usize>| lit.and_then(|lit| self.parts.things.get(lit));
        if let Some((rest, lit)) = light.lit.and_then(|lit| self.sprites.get(lit)) {
            strokes.push(Stroke::Fill {
                corners: Corners::default(),
                bounds: self.row.dilate(1.),
                color: inks.paper,
            });
            let color = mix(inks.ink, inks.lit, light.turned);
            for (sprite, color) in [(rest, inks.ink), (lit, color)] {
                if let Some(sprite) = sprite {
                    strokes.push(Stroke::Sign {
                        sprite: sprite.clone(),
                        offset: point(0., 0.),
                        scale: 1.,
                        color,
                    });
                }
            }
        }
        for (index, label) in self.labels.iter().enumerate() {
            let shown = self.share_of(index, light, 0.);
            // To the place that is meant, where the sign stands more than once.
            let places = &self.parts.labels[index].places;
            let wire = meant(light.lit)
                .and_then(|thing| {
                    label.wires.iter().find(|(place, _)| {
                        places[*place].iter().all(|sign| thing.signs.contains(sign))
                    })
                })
                .or_else(|| label.wires.first());
            let Some((_, wire)) = wire else {
                continue;
            };
            let start = WIRE + EACH * index.min(6) as f32;
            let (grown, shown) = if is_still {
                (1., shown * ramp(t, STILL))
            } else {
                (cubic_in_out(ramp(t, start..start + GROWS)), shown)
            };
            if grown > 0. && shown > 0. {
                let color = if light.lit.is_some() {
                    mix(inks.quiet_words, inks.lit, light.turned)
                } else {
                    inks.quiet_words
                };
                strokes.push(Stroke::Line {
                    points: part_of(wire, grown),
                    color: color.opacity(shown),
                });
            }
        }
        strokes
    }

    /// The labels, each with where it goes, in pixels of the layout.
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
    ) -> Vec<(Bounds<Pixels>, Div)> {
        self.labels
            .iter()
            .zip(&self.parts.labels)
            .enumerate()
            .filter_map(|(index, (laid, label_of))| {
                let start = WIRE + EACH * index.min(6) as f32 + WORDS;
                let (appeared, slide) = if is_still {
                    (ramp(t, STILL), 0.)
                } else {
                    let come = quart_out(ramp(t, start..start + APPEARS));
                    let from = if self.is_above { 5. } else { -5. };
                    (ramp(t, start..start + APPEARS), from * (1. - come))
                };
                let opacity = appeared * presence * self.share_of(index, light, QUIET);
                if opacity <= 0. {
                    return None;
                }
                let words = words.get(&label_of.entry)?;
                let mut bounds = logical(laid.bounds, self.scale);
                bounds.origin.y += px(slide * self.unit / self.scale);
                let look = Look {
                    font: &self.font,
                    size: self.name_size,
                    column: self.column,
                    ink: inks.words.opacity(opacity),
                    quiet: inks.quiet_words.opacity(opacity),
                };
                let value_at = Some(laid.means_height);
                let element = label(words, look, Some(bounds.size.width), value_at, window, cx);
                Some((bounds, element))
            })
            .collect()
    }

    /// Where the labels are once they have come, in pixels of the layout.
    pub(crate) fn places(&self) -> impl Iterator<Item = Bounds<Pixels>> {
        self.labels
            .iter()
            .map(|label| logical(label.bounds, self.scale))
    }
}

fn cubic_in_out(x: f32) -> f32 {
    if x < 0.5 {
        4. * x * x * x
    } else {
        1. - (-2. * x + 2.).powi(3) / 2.
    }
}
