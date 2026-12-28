//! The names of the signs of a row: which signs have one, what Tab goes through, where each name
//! stands under the row or over it, and the hairline that leads to it. All places are in pixels of
//! the screen.

mod arrange;
pub(crate) mod colours;
mod label;
mod layout;
pub(crate) mod ways;

use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    time::Duration,
};

use gpui::{
    App, Bounds, Corners, Div, Font, Hsla, Pixels, Point, SharedString, Styled as _, Window, point,
    px,
};
use markdown_live_preview::{TextColumn, TintedBox};

pub(crate) use arrange::{Room, Slot, arrange, between_letters, foot, settle, wires};
use colours::Colour;
use label::{Look, flat_label, label};
pub(crate) use label::{Words, measure, said};
pub(crate) use layout::letters_of;
use layout::{Bench, OneSide, around, lines_of, other_rows, overlap};
use ways::straight;

use crate::{
    moves::{Side, Sprite, Stroke, logical, mix, part_of, quart_out, ramp},
    paint::{self, Hole},
};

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

impl Laid {
    /// How far from the letters of a line of text a hairline stops, and how much of it is to be
    /// seen at least on each side of them.
    const STOP: f32 = 2.;
    const SEEN: f32 = 3.;
    /// How much of it there should be between a line of text and the name.
    const TO_NAME: [f32; 2] = [7., 4.];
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
        let targets = targets(side, &parts, &labels, 4. * unit);
        let pieces = pieces(side, &parts);
        let entries = parts.labels.iter().map(|label| label.entry);
        let places = colours::places_behind(&entries.collect::<Vec<_>>(), |entry| {
            words.get(&entry).is_some_and(|words| words.is_agents)
        });
        Self {
            parts,
            labels,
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
