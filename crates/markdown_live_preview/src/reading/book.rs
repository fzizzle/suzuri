//! A derivation set like a page of a book: the equals signs of all its steps stand under each
//! other, and the reason for a step stands to the right of it, on its line and in quieter ink.
//!
//! What is a step, and what is not
//!
//! A step is a formula on its own with the paragraph right above it, its reason. Two steps or more
//! that follow each other with nothing in between are a derivation. A paragraph is the reason of
//! the formula below it only when all of this holds:
//!
//! - It is one paragraph of the note itself: not in a list, a callout, a quote or a table, without
//!   a picture, a link to another note, a footnote, a citation, a comment or a forced line break.
//!   It can be written over up to four lines. The page keeps such a soft line break, so each of
//!   these lines stands in the column of the reasons, and the formula beside all of them.
//! - It is short, no more than [`LONGEST_REASON`] letters, and says one thing: one sentence, after
//!   a label in bold such as **Step 2.** or **Step 2, solve for the force.** if it has one, or the
//!   same with "part" or "case", or in French "étape", "partie" or "cas". Nothing
//!   else in it is bold, as a definition is.
//! - The mark of an answer that was kept, a footnote whose name begins with `sz-ask-`, does not
//!   count: not against it being a reason, nor for its length, its end or its label.
//! - It leads on to the formula: it has such a label, or ends with a colon, a comma or no mark at
//!   all. A whole sentence with its full stop leads on only when it stands on the line right above
//!   the formula, or tells what is done, as "Divide both sides by two." does, in English or in
//!   French.
//!
//! The formula has to have a sign such as `=` that is certain to be found in the drawing. A formula
//! without a number that the note has in a box, `\boxed`, or that has a row in one, is a result. It joins the
//! derivation right above it without a reason of its own, and is drawn larger instead of in its
//! box. Numbered results and boxes around just part of a row keep their frames.
//!
//! How a step is set
//!
//! It takes the first of these that is no higher than the paragraph above the formula was: the
//! reason beside the formula; the same with the formula cut at its equals signs, if it is too wide
//! for that; the reason above the formula, as in a narrow window. A step that has no such way stays
//! as it was. Nothing is set before all formulas of the derivation are typeset.
//!
//! The number of a formula, its `\tag`, is at the right edge of the column whatever the form is, and
//! two em from the formula and from what stands beside that, or the form does not fit. That of a
//! formula that is cut is on its last row.
//!
//! The reason stays text of the editor, which only stands in from the left. The formula is still
//! the block that stands for its source, and is drawn up into the room beside that text.

use std::{cmp::Ordering, ops::Range, sync::Arc};

use collections::HashMap;
use editor::{
    Editor, HighlightKey,
    display_map::{RowsId, ToDisplayPoint as _},
};
use gpui::{
    App, Context, HighlightStyle, LineFragment, LineWrapperHandle, Pixels, SharedString,
    WeakEntity, Window, px,
};
use math_render::{FirstRow, MathStyle, NumbersPlace, Redrawn};
use multi_buffer::{Anchor, MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use parking_lot::Mutex;
use text::Point;
use theme::ActiveTheme as _;

use super::{
    is_reading,
    measures::Measures,
    page::{Look, space_width},
    place,
};
use crate::{
    LivePreviewAddon,
    blocks::apply_decorations,
    equation_numbers,
    formulas::{
        InlineMathLayout, MathCache, MathEntry, MathKey, fit_display_math, render_math_entry,
    },
    markers::{BlockMarker, BlockRenderKind, InlineKind, MarkerSet},
    page_layer::OffPage,
};

/// The quiet ink of the reasons. See [`super::page::DONE`].
pub(crate) const REASON: usize = 13;
const LONGEST_REASON: usize = 140;
const LONGEST_SENTENCE: usize = 100;
/// Where the reasons of a derivation can begin, as a share of the column. It is the one that takes
/// the least height, and the first of those that take the same.
const REASONS_FROM: [f32; 3] = [0.66, 0.6, 0.54];
/// The least width of a column that has the reasons beside the formulas, in ems of the text.
const LEAST_COLUMN: f32 = 30.;
/// How much of its place a formula may have before its sign, so that one of them does not push all
/// the others to the right.
const FURTHEST_AXIS: f32 = 0.45;
/// How large a result is drawn, the first of these that has room.
const RESULT_SCALES: [f32; 4] = [1.32, 1.2, 1.1, 1.];
/// What such a sentence begins with tells what is done to get the formula.
const DOING: &[&str] = &[
    "add",
    "apply",
    "cancel",
    "collect",
    "combine",
    "differentiate",
    "divide",
    "eliminate",
    "evaluate",
    "expand",
    "factor",
    "insert",
    "integrate",
    "isolate",
    "move",
    "multiply",
    "rearrange",
    "replace",
    "simplify",
    "solve",
    "square",
    "substitute",
    "subtract",
    "sum",
    "take",
    "use",
];
/// The same in French, besides "on" with a verb, as in "On divise par deux."
const DOING_IN_FRENCH: &[&str] = &[
    "additionner",
    "appliquer",
    "diviser",
    "développer",
    "dériver",
    "éliminer",
    "factoriser",
    "insérer",
    "intégrer",
    "isoler",
    "multiplier",
    "remplacer",
    "résoudre",
    "simplifier",
    "soustraire",
    "utiliser",
];
/// After "on" in English, as in "On the left nothing changes."
const AFTER_ENGLISH_ON: &[&str] = &[
    "an", "both", "each", "its", "one", "that", "the", "these", "this",
];

/// What a label counts, before its number.
const STEP_WORDS: &[&str] = &["step", "part", "case", "étape", "etape", "partie", "cas"];

/// Words with a full stop that ends no sentence, as in "Eq. 3".
const SHORT: &[&str] = &[
    "approx", "cf", "e.g", "eq", "eqs", "fig", "i.e", "no", "sec", "vs",
];

/// How the derivations of a note are set. Empty while the note is written.
#[derive(Default)]
pub(crate) struct Book {
    /// In the order of the note.
    steps: Vec<Step>,
    room: Option<Room>,
    /// What is known of the formulas of the note, by their source.
    drawings: HashMap<SharedString, Drawing>,
    /// The same of the formulas that were cut into rows to see whether they fit. `None` for one
    /// that could not be typeset.
    cuts: HashMap<SharedString, Option<Drawing>>,
    /// Each formula that is not drawn as it is written, as it is written and as it is drawn. The
    /// cache is asked to keep both, so that neither has to be typeset when the note changes between
    /// being read and being written.
    both: Vec<MathKey>,
    /// What this was worked out for, if no pass has used it yet.
    is_new_for: Option<Arc<MarkerSet>>,
    /// How far each formula was below the first line of its reason in the page that was drawn last,
    /// in lines.
    distances: Mutex<Option<(RowsId, HashMap<Anchor, f64>)>>,
    /// The page that was drawn last before the reasons stood in as they do now. How far its
    /// formulas were from their reasons says nothing any more.
    rows_before: Option<RowsId>,
}

/// A formula that is not drawn as any other is.
#[derive(Clone, Debug, PartialEq)]
struct Step {
    formula: Anchor,
    /// The lines of its reason, from the start of the first to the end of the last.
    reason: Option<Range<Anchor>>,
    /// Where each line of the reason after the first one starts.
    later_lines: Vec<Anchor>,
    /// Where the quiet ink of the reason begins: after a label that says what is done.
    quiet_from: Option<Anchor>,
    form: Form,
    /// What is drawn instead of the source: without its box, or cut into rows.
    drawn: Option<Arc<Redrawn>>,
    /// Beside the size of other formulas.
    scale: f32,
}

impl Step {
    fn quiet(&self) -> Option<Range<Anchor>> {
        Some(self.quiet_from?..self.reason.as_ref()?.end)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    /// The reason stands to the right of the formula.
    Beside {
        /// How far the reason stands in.
        spaces: u32,
        /// From the left of the text to the formula.
        left: Pixels,
        /// From the top of the reason's first line, so that both have one baseline.
        top: Pixels,
        height: Pixels,
        /// How many rows the reason takes.
        rows: usize,
        /// How much of it is below the reason.
        below: Pixels,
        follows_beside: bool,
    },
    /// The reason stands above the formula.
    Under { left: Pixels, height: Pixels },
    /// In the middle, where it was. Only a result without its box.
    Middle,
}

/// Where a formula is drawn that does not stand in the middle of its block.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Placed {
    /// From the left of the text.
    pub(crate) left: Pixels,
    /// From the top of the block, and how high the block is. `None` for a formula that stands in
    /// its block as any other.
    pub(crate) beside: Option<(Pixels, Pixels)>,
}

/// What the lines are laid out in.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Room {
    measures: Measures,
    width: Pixels,
    /// Of formulas.
    em: Pixels,
    /// From the top of a line to its baseline.
    baseline: Pixels,
    space: Pixels,
    /// Whether the marks of kept answers take room in the reasons.
    counts_marks: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Drawing {
    width_em: f32,
    height_em: f32,
    first_row: Arc<FirstRow>,
    numbers: Option<NumbersPlace>,
}

/// A formula with a paragraph that is its reason, or without one if it is a result.
struct Candidate<'a> {
    marker: &'a BlockMarker,
    reason: Option<Reason>,
    /// Whether nothing is between it and the formula above.
    goes_on: bool,
    is_result: bool,
}

struct Reason {
    rows: Range<u32>,
    quiet_from: usize,
    /// What is seen of each line of the note.
    lines: Vec<Vec<Piece>>,
    /// Whether a formula in it makes its line higher than others.
    is_high: bool,
    /// Whether all the formulas in it are typeset.
    is_ready: bool,
}

impl Reason {
    fn fits_beside(&self, available: Pixels) -> bool {
        // Wrapping can move an inline formula to the next row but cannot split it.
        !self.is_high
            && self.lines.iter().flatten().all(|piece| match piece {
                Piece::Drawn(width) => *width <= available,
                Piece::Text(_) | Piece::Mark(_) => true,
            })
    }
}

enum Piece {
    Text(String),
    /// A formula.
    Drawn(Pixels),
    /// The mark of a kept answer. It takes room, but says nothing.
    Mark(Pixels),
}

/// What a formula or a mark counts as among the bytes of a reason.
const DRAWN_LEN: usize = 3;

/// The part of a line that is in one row.
fn part(line: &[Piece], range: Range<usize>) -> Vec<Piece> {
    let mut start = 0;
    let pieces = line.iter().filter_map(|piece| {
        let len = match piece {
            Piece::Text(text) => text.len(),
            Piece::Drawn(_) | Piece::Mark(_) => DRAWN_LEN,
        };
        let from = range.start.clamp(start, start + len) - start;
        let to = range.end.clamp(start, start + len) - start;
        start += len;
        match piece {
            Piece::Text(text) => text.get(from..to).map(|text| Piece::Text(text.into())),
            Piece::Drawn(width) => (from < to).then_some(Piece::Drawn(*width)),
            Piece::Mark(width) => (from < to).then_some(Piece::Mark(*width)),
        }
    });
    pieces.collect()
}

/// Without the marks that stand alone, as the colon after a space in French.
fn words_of(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric))
}

/// Whether the bold text at the start of a paragraph is the label of a step.
fn is_label(text: &str) -> bool {
    let mut words = words_of(text);
    let is_number = |word: &str| {
        let word = word.trim_matches(['(', ')', '.', ',', ':']);
        !word.is_empty() && word.len() <= 3 && word.chars().all(|sign| sign.is_alphanumeric())
    };
    match (words.next(), words.next()) {
        (Some(word), Some(number)) => {
            let word = word.to_lowercase();
            STEP_WORDS.contains(&word.as_str()) && is_number(number)
        }
        (Some(number), None) => is_number(number),
        _ => false,
    }
}

/// The rule in words is at the top of this file. `text` is what is seen of a paragraph, with a sign
/// for each formula, and `label` how much of it is a label.
fn leads_on(text: &str, label: usize, is_right_above: bool) -> bool {
    let text = text.trim_end();
    if text.chars().count() > LONGEST_REASON {
        return false;
    }
    let sentence = text[label.min(text.len())..].trim_start();
    let has_label = label > 0;
    if sentence.is_empty() {
        return has_label;
    }
    let is_end = |(index, sign): (usize, char)| {
        let rest = &sentence[index + sign.len_utf8()..];
        let begins_anew = rest.starts_with(' ')
            && rest
                .trim_start()
                .chars()
                .next()
                .is_some_and(|sign| !sign.is_lowercase());
        let word = sentence[..index].rsplit([' ', '(']).next();
        let is_short_for = word.is_some_and(|word| SHORT.contains(&word.to_lowercase().as_str()));
        matches!(sign, '.' | '!' | '?') && begins_anew && !is_short_for
    };
    if sentence.char_indices().any(is_end) {
        return false;
    }
    match sentence.chars().last() {
        Some('?' | '!') => false,
        Some('.') => {
            let sentence_in_lowercase = sentence.to_lowercase();
            let mut words = sentence_in_lowercase.split(|sign: char| !sign.is_alphabetic());
            let first = words.next().unwrap_or_default();
            let is_french_on = first == "on"
                && words
                    .next()
                    .is_some_and(|next| !next.is_empty() && !AFTER_ENGLISH_ON.contains(&next));
            has_label
                || is_french_on
                || DOING.contains(&first)
                || DOING_IN_FRENCH.contains(&first)
                || (is_right_above && sentence.chars().count() <= LONGEST_SENTENCE)
        }
        _ => true,
    }
}

impl Room {
    fn of(editor: &Editor, cx: &App) -> Option<Self> {
        let measures = Measures::new(cx);
        let look = Look::Reading;
        let width = crate::heights::reading_width(editor)?;
        let text_size = measures.text_size();
        let text_system = cx.text_system();
        let font = text_system.resolve_font(&look.font(cx));
        let ascent = text_system.ascent(font, text_size);
        let descent = text_system.descent(font, text_size).abs();
        Some(Self {
            measures,
            width,
            em: text_size * look.formula_scale(cx),
            baseline: (measures.line_height() - ascent - descent) / 2. + ascent,
            space: space_width(text_size, cx).max(px(0.5)),
            counts_marks: true,
        })
    }

    /// How far the reasons stand in, and the width they leave to the formulas. `None` in a narrow
    /// column.
    fn beside(&self, share: f32) -> Option<(u32, Pixels)> {
        let text_size = self.measures.text_size();
        let spaces = (self.width * share / self.space).round();
        let left = self.space * spaces;
        (self.width >= text_size * LEAST_COLUMN).then(|| (spaces as u32, left - text_size))
    }

    /// How many rows the text of a reason takes that stands in by so many spaces.
    fn rows(&self, reason: &Reason, spaces: u32, wrapper: &mut LineWrapperHandle) -> usize {
        let lines = reason.lines.iter();
        lines
            .map(|line| 1 + self.breaks(line, spaces, self.width, wrapper).len())
            .sum()
    }

    /// Where a line of a reason goes on in a new row, counted with the spaces before it.
    fn breaks(
        &self,
        line: &[Piece],
        spaces: u32,
        width: Pixels,
        wrapper: &mut LineWrapperHandle,
    ) -> Vec<usize> {
        let indentation = " ".repeat(spaces as usize);
        let fragments = std::iter::once(LineFragment::text(&indentation))
            .chain(line.iter().map(|piece| match piece {
                Piece::Text(text) => LineFragment::text(text),
                Piece::Drawn(width) => LineFragment::element(*width, DRAWN_LEN),
                Piece::Mark(width) => {
                    let width = if self.counts_marks { *width } else { px(0.) };
                    LineFragment::element(width, DRAWN_LEN)
                }
            }))
            .collect::<Vec<_>>();
        wrapper
            .wrap_line(&fragments, width, gpui::IndentAdjustment::SameIndent)
            .map(|boundary| boundary.ix)
            .collect()
    }

    /// Whether the number of a formula has room behind the reason that the formula stands beside.
    /// `line` is how far the number stands below the top of that.
    fn has_room_for_number(
        &self,
        numbers: NumbersPlace,
        line: Pixels,
        reason: &Reason,
        spaces: u32,
        wrapper: &mut LineWrapperHandle,
    ) -> bool {
        let line_height = self.measures.line_height();
        let mut row = 0;
        reason.lines.iter().all(|text| {
            let breaks = self.breaks(text, spaces, self.width, wrapper);
            let starts = std::iter::once(spaces as usize).chain(breaks.iter().copied());
            let ends = breaks.iter().copied().chain([usize::MAX]);
            starts.zip(ends).all(|(start, end)| {
                let apart = (self.baseline + line_height * row as f32 - line).abs();
                row += 1;
                let range = start - spaces as usize..end.saturating_sub(spaces as usize);
                apart >= line_height
                    || self
                        .breaks(
                            &part(text, range),
                            spaces,
                            self.beside_number(Some(numbers)),
                            wrapper,
                        )
                        .is_empty()
            })
        })
    }

    /// Of a formula as any other is drawn.
    fn height_in_the_middle(&self, drawing: &Drawing, em: Pixels) -> Pixels {
        let size = gpui::size(em * drawing.width_em, em * drawing.height_em);
        let available = self.in_the_middle(drawing.numbers, drawing.width_em);
        fit_display_math(size, available).height
    }

    /// How wide a formula can be that is drawn as any other is. A little less than there is.
    fn in_the_middle(&self, numbers: Option<NumbersPlace>, width_em: f32) -> Pixels {
        let available = self.width - self.measures.text_size() * 2.;
        equation_numbers::room_for_formula(width_em, numbers, self.width, available)
    }

    /// What is left of the column beside the number of a formula and the space before that.
    fn beside_number(&self, numbers: Option<NumbersPlace>) -> Pixels {
        self.width - self.em * numbers.map_or(0., equation_numbers::room_em)
    }
}

/// A way to draw a formula of a derivation.
struct Way {
    drawn: Option<Arc<Redrawn>>,
    drawing: Drawing,
    scale: f32,
}

impl Way {
    /// From the left of the formula to its first sign.
    fn axis(&self, room: &Room) -> Option<Pixels> {
        let first = self.drawing.first_row.relations.first()?;
        Some(room.em * self.scale * first.left_em)
    }

    fn size(&self, room: &Room) -> gpui::Size<Pixels> {
        let em = room.em * self.scale;
        gpui::size(em * self.drawing.width_em, em * self.drawing.height_em)
    }

    /// How far left it stands with its sign on the axis, if it has room there.
    fn left(&self, axis: Pixels, width: Pixels, room: &Room) -> Option<Pixels> {
        let left = axis - self.axis(room)?;
        let width = width.min(room.beside_number(self.drawing.numbers));
        (left > px(-0.5) && left + self.size(room).width <= width + px(0.5))
            .then(|| left.max(px(0.)))
    }

    /// Then it is drawn no larger: each number has to be level with its row.
    fn has_numbered_rows(&self) -> bool {
        self.drawing.numbers.is_some() && self.drawing.first_row.is_of_several
    }
}

/// The formula with a new row at each sign that would not fit any more.
fn cut(way: &Way, source: &str, axis: Pixels, width: Pixels, room: &Room) -> Option<Redrawn> {
    let width = width.min(room.beside_number(way.drawing.numbers));
    let em = room.em * way.scale;
    let relations = &way.drawing.first_row.relations;
    let mut row = *relations.first()?;
    let mut starts = vec![row.start];
    for (index, relation) in relations.iter().enumerate() {
        let end = relations
            .get(index + 1)
            .map_or(way.drawing.width_em, |next| next.left_em);
        if axis + em * (end - row.left_em) <= width {
            continue;
        }
        if relation.start != row.start {
            row = *relation;
            starts.push(row.start);
        }
        if axis + em * (end - row.left_em) > width {
            return None;
        }
    }
    (starts.len() > 1 && math_render::is_chain(source))
        .then(|| math_render::cut_at_relations(source, &starts))
        .flatten()
}

/// The formulas that are cut to see whether they fit.
struct Cuts {
    known: HashMap<SharedString, Option<Drawing>>,
    used: HashMap<SharedString, Option<Drawing>>,
    /// Those that were typeset for it.
    typeset: HashMap<SharedString, MathEntry>,
}

impl Cuts {
    /// Typesets it at once if it is not known. Else a page would be set, and set anew.
    fn drawing(&mut self, source: &SharedString) -> Option<Drawing> {
        if let Some(drawing) = self.used.get(source) {
            return drawing.clone();
        }
        let drawing = self.known.remove(source).unwrap_or_else(|| {
            let entry = render_math_entry(&display_key(source));
            let drawing = drawing_of(&entry);
            self.typeset.insert(source.clone(), entry);
            drawing
        });
        self.used.insert(source.clone(), drawing.clone());
        drawing
    }
}

impl Book {
    /// What the cache is to keep besides the formulas that are drawn.
    pub(crate) fn math_keys(&self) -> impl Iterator<Item = &MathKey> {
        self.both.iter()
    }

    fn step(&self, formula: &Anchor, snapshot: &MultiBufferSnapshot) -> Option<&Step> {
        let index = self
            .steps
            .binary_search_by(|step| step.formula.cmp(formula, snapshot))
            .ok()?;
        self.steps.get(index)
    }

    /// How far below the first line of its reason the block of a formula is, in lines. To look that
    /// up for every formula in every frame would be half of the time a frame takes. `None` if the
    /// page that was drawn last has other rows or was without it.
    fn distance(&self, step: &Step, editor: &Editor) -> Option<f64> {
        let drawn = editor.drawn_text()?;
        let map = &drawn.snapshot().display_snapshot;
        let mut distances = self.distances.lock();
        let rows_id = map.rows_id();
        if self.rows_before.as_ref() == Some(&rows_id) {
            return None;
        }
        let (_, distances) = match &mut *distances {
            Some(known) if known.0 == rows_id => known,
            known => known.insert((rows_id, HashMap::default())),
        };
        if let Some(distance) = distances.get(&step.formula) {
            return Some(*distance);
        }
        let line = super::screens::y_of(step.reason.as_ref()?.start, map);
        let row = step.formula.to_display_point(map).row();
        if !map.is_block_line(row) {
            return None;
        }
        let distance = map.visual_y_for_row(f64::from(row.0)) - line;
        distances.insert(step.formula, distance);
        Some(distance)
    }

    /// What is drawn for the formula at this place instead of its source.
    pub(crate) fn drawn(
        &self,
        formula: &Anchor,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<&Arc<Redrawn>> {
        self.step(formula, snapshot)?.drawn.as_ref()
    }

    pub(crate) fn scale(&self, formula: &Anchor, snapshot: &MultiBufferSnapshot) -> f32 {
        self.step(formula, snapshot).map_or(1., |step| step.scale)
    }

    /// The lines of the reason that this formula is drawn beside.
    pub(crate) fn beside(
        &self,
        formula: &Anchor,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<&Range<Anchor>> {
        let step = self.step(formula, snapshot)?;
        matches!(step.form, Form::Beside { .. })
            .then_some(step.reason.as_ref())
            .flatten()
    }

    fn reason_at(&self, position: &Anchor, snapshot: &MultiBufferSnapshot) -> Option<&Step> {
        // The reason of a step is between the formula before and its own.
        let index = self
            .steps
            .partition_point(|step| step.formula.cmp(position, snapshot) != Ordering::Greater);
        self.steps.get(index).filter(|step| {
            step.reason.as_ref().is_some_and(|reason| {
                reason.start.cmp(position, snapshot) != Ordering::Greater
                    && reason.end.cmp(position, snapshot) != Ordering::Less
            })
        })
    }

    /// The reason and the formula of the step that holds this place.
    pub(crate) fn step_around(
        &self,
        position: &Anchor,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<(Range<Anchor>, Anchor)> {
        let step = self.reason_at(position, snapshot).or_else(|| {
            let offset = position.to_offset(snapshot);
            self.steps
                .iter()
                .find(|step| step.formula.to_offset(snapshot) == offset)
        })?;
        Some((step.reason.clone()?, step.formula))
    }

    /// Whether a formula is drawn beside the text at this place.
    pub(crate) fn is_beside_formula(
        &self,
        position: &Anchor,
        snapshot: &MultiBufferSnapshot,
    ) -> bool {
        self.reason_at(position, snapshot)
            .is_some_and(|step| matches!(step.form, Form::Beside { .. }))
    }

    /// The rooms above lines and formulas that are other than anywhere else on a page, by the line.
    pub(super) fn rooms(&self, snapshot: &MultiBufferSnapshot) -> HashMap<u32, StepRoom> {
        let mut rooms = HashMap::default();
        for step in &self.steps {
            let Some(room) = &self.room else {
                break;
            };
            let Some(reason) = &step.reason else {
                continue;
            };
            let reason = reason.start.to_point(snapshot).row;
            let formula = step.formula.to_point(snapshot).row;
            match step.form {
                Form::Beside {
                    top,
                    follows_beside,
                    ..
                } => {
                    let above = StepRoom {
                        apart: follows_beside.then(|| room.measures.between_steps()),
                        above: (-top).max(px(0.)),
                    };
                    rooms.insert(reason, above);
                    rooms.insert(formula, StepRoom::NONE);
                }
                Form::Under { .. } => {
                    let near = StepRoom {
                        apart: Some(room.measures.below_reason()),
                        above: px(0.),
                    };
                    rooms.insert(formula, near);
                }
                Form::Middle => {}
            }
        }
        rooms
    }

    /// How high the block of this formula is without the room above it, unless it is one like any
    /// other.
    pub(crate) fn block_height(
        &self,
        formula: &Anchor,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<BlockHeight> {
        match self.step(formula, snapshot)?.form {
            Form::Beside { below, .. } => Some(BlockHeight::Whole(below)),
            Form::Under { height, .. } => Some(BlockHeight::Formula(height)),
            Form::Middle => None,
        }
    }

    /// Works out how the derivations of the note are set.
    fn new(
        editor: &Editor,
        markers: &MarkerSet,
        mut drawings: HashMap<SharedString, Drawing>,
        cuts: &mut Cuts,
        snapshot: &MultiBufferSnapshot,
        cx: &mut App,
    ) -> Self {
        let sources = markers
            .blocks
            .iter()
            .filter_map(|marker| match &marker.kind {
                BlockRenderKind::Math { source } if !marker.held => {
                    let source = SharedString::from(source.clone());
                    let plain = math_render::unnumbered_result(&source).map(|plain| plain.source);
                    let boxed = plain.is_some().then(|| source.clone());
                    Some((plain.unwrap_or(source), boxed))
                }
                _ => None,
            })
            .collect::<HashMap<_, _>>();
        drawings.retain(|source, _| sources.contains_key(source));
        if let Some(cache) = cx.try_global::<MathCache>() {
            let typeset = |source: &SharedString| {
                let entry = cache.entries.get(&display_key(source))?;
                drawing_of(entry)
            };
            for (source, boxed) in sources {
                if drawings.contains_key(&source) {
                    continue;
                }
                let drawing = typeset(&source).or_else(|| {
                    // It was written until now, or it would be typeset without the box.
                    typeset(&boxed?)?;
                    cuts.drawing(&source)
                });
                drawings.extend(drawing.map(|drawing| (source, drawing)));
            }
        }
        let mut book = Self {
            steps: Vec::new(),
            room: Room::of(editor, cx),
            drawings,
            ..Self::default()
        };
        let off_page = OffPage::new(editor, snapshot);
        let candidates = candidates(markers, &off_page, snapshot, cx);
        let mut rest = candidates.as_slice();
        while !rest.is_empty() {
            let len = 1 + rest[1..]
                .iter()
                .take_while(|candidate| candidate.goes_on)
                .count();
            let (derivation, after) = rest.split_at(len);
            rest = after;
            let set = (derivation.len() > 1)
                .then(|| book.set(derivation, cuts, snapshot, cx))
                .flatten();
            let set = set.unwrap_or_default();
            // An unnumbered result loses its box wherever it stands.
            for candidate in derivation.iter().filter(|candidate| candidate.is_result) {
                if !set
                    .iter()
                    .any(|step| step.formula == candidate.marker.range.start)
                {
                    book.steps.extend(book.result_in_the_middle(candidate));
                }
            }
            book.steps.extend(set);
            // Results that were left out come before what was set after them.
            book.steps
                .sort_by(|left, right| left.formula.cmp(&right.formula, snapshot));
        }
        for marker in &markers.blocks {
            if let BlockRenderKind::Math { source } = &marker.kind
                && let Some(drawn) = book.drawn(&marker.range.start, snapshot)
            {
                let written = SharedString::from(source.clone());
                let keys = [&written, &drawn.source].map(display_key);
                book.both.extend(keys);
            }
        }
        book.cuts = std::mem::take(&mut cuts.used);
        book
    }

    /// `None` until its formula is typeset.
    fn way(&self, candidate: &Candidate) -> Option<Way> {
        let BlockRenderKind::Math { source } = &candidate.marker.kind else {
            return None;
        };
        let plain = candidate
            .is_result
            .then(|| math_render::unnumbered_result(source).map(Arc::new))
            .flatten();
        let source = plain.as_ref().map_or_else(
            || SharedString::from(source.clone()),
            |plain| plain.source.clone(),
        );
        Some(Way {
            drawing: self.drawings.get(&source)?.clone(),
            drawn: plain,
            scale: 1.,
        })
    }

    /// Larger as far as its box was higher.
    fn result_in_the_middle(&self, candidate: &Candidate) -> Option<Step> {
        let BlockRenderKind::Math { source } = &candidate.marker.kind else {
            return None;
        };
        let scale = self
            .room
            .zip(self.way(candidate))
            .and_then(|(room, way)| {
                let before = room.height_in_the_middle(&boxed(&way.drawing), room.em);
                RESULT_SCALES.into_iter().find(|scale| {
                    let width_em = way.drawing.width_em * *scale;
                    room.em * *scale * way.drawing.height_em <= before
                        && room.em * width_em <= room.in_the_middle(way.drawing.numbers, width_em)
                        && (*scale == 1. || !way.has_numbered_rows())
                })
            })
            .unwrap_or(1.);
        Some(Step {
            formula: candidate.marker.range.start,
            reason: None,
            later_lines: Vec::new(),
            quiet_from: None,
            form: Form::Middle,
            drawn: math_render::unnumbered_result(source).map(Arc::new),
            scale,
        })
    }

    /// `None` when it stays as it is, or cannot be told yet.
    fn set(
        &self,
        derivation: &[Candidate],
        cuts: &mut Cuts,
        snapshot: &MultiBufferSnapshot,
        cx: &App,
    ) -> Option<Vec<Step>> {
        let room = self.room?;
        let is_ready = |candidate: &Candidate| {
            let reason = candidate.reason.as_ref();
            reason.is_none_or(|reason| reason.is_ready)
        };
        if !derivation.iter().all(is_ready) {
            return None;
        }
        let ways = derivation
            .iter()
            .map(|candidate| self.way(candidate))
            .collect::<Option<Vec<_>>>()?;
        let columns = REASONS_FROM
            .into_iter()
            .map(|share| room.beside(share))
            .filter(Option::is_some)
            .collect::<Vec<_>>();
        let columns = if columns.is_empty() {
            vec![None]
        } else {
            columns
        };
        // Where the reasons begin is chosen as if no answer had been kept, so that keeping one
        // does not move them.
        let has_marks = derivation
            .iter()
            .filter_map(|candidate| candidate.reason.as_ref())
            .flat_map(|reason| reason.lines.iter().flatten())
            .any(|piece| matches!(piece, Piece::Mark(_)));
        let unmarked = Room {
            counts_marks: false,
            ..room
        };
        let mut lowest: Option<(Pixels, Option<(u32, Pixels)>, Vec<Step>)> = None;
        for columns in columns {
            let set = unmarked.set(derivation, &ways, columns, cuts, snapshot, cx);
            if let Some((height, steps)) = set
                && lowest
                    .as_ref()
                    .is_none_or(|(lowest, ..)| height < *lowest - px(1.))
            {
                lowest = Some((height, columns, steps));
            }
        }
        let (_, columns, steps) = lowest?;
        if has_marks {
            let set = room.set(derivation, &ways, columns, cuts, snapshot, cx);
            return set.map(|(_, steps)| steps);
        }
        Some(steps)
    }
}

/// The formula as it is with its box.
fn boxed(drawing: &Drawing) -> Drawing {
    Drawing {
        width_em: drawing.width_em + 2. * math_render::BOX_EM,
        height_em: drawing.height_em + 2. * math_render::BOX_EM,
        ..drawing.clone()
    }
}

impl Room {
    /// The steps and the height of all of them, with the reasons at one place.
    fn set(
        &self,
        derivation: &[Candidate],
        ways: &[Way],
        columns: Option<(u32, Pixels)>,
        cuts: &mut Cuts,
        snapshot: &MultiBufferSnapshot,
        cx: &App,
    ) -> Option<(Pixels, Vec<Step>)> {
        let place = columns.map_or(self.width, |(_, place)| place);
        // Largest first, for a result.
        let scales = |candidate: &Candidate| -> &[f32] {
            if candidate.is_result {
                &RESULT_SCALES
            } else {
                &[1.]
            }
        };
        let axis = derivation
            .iter()
            .zip(ways)
            .filter_map(|(candidate, way)| {
                let first = way.axis(self)?;
                scales(candidate)
                    .iter()
                    .map(|scale| first * *scale)
                    .find(|first| *first <= place * FURTHEST_AXIS)
            })
            .max()?;

        let mut wrapper = cx
            .text_system()
            .line_wrapper(Look::Reading.font(cx), self.measures.text_size());
        let mut steps: Vec<Step> = Vec::new();
        let mut height = px(0.);
        for (index, (candidate, way)) in derivation.iter().zip(ways).enumerate() {
            let follows_beside = index > 0
                && steps.last().is_some_and(|step| {
                    matches!(step.form, Form::Beside { .. })
                        && step.formula == derivation[index - 1].marker.range.start
                });
            let (step_height, step) = self.step(
                candidate,
                way,
                scales(candidate),
                axis,
                columns,
                follows_beside,
                cuts,
                snapshot,
                &mut wrapper,
            );
            height += step_height;
            steps.extend(step);
        }
        (steps.len() > 1).then_some((height, steps))
    }

    /// The first form of a step that has room and is no higher than what is there without it, and
    /// the height of that.
    #[allow(clippy::too_many_arguments)]
    fn step(
        &self,
        candidate: &Candidate,
        way: &Way,
        scales: &[f32],
        axis: Pixels,
        columns: Option<(u32, Pixels)>,
        follows_beside: bool,
        cuts: &mut Cuts,
        snapshot: &MultiBufferSnapshot,
        wrapper: &mut LineWrapperHandle,
    ) -> (Pixels, Option<Step>) {
        let line_height = self.measures.line_height();
        let (above, below) = self.measures.beside_formula();
        let around = above + below;
        let as_written = if candidate.is_result {
            boxed(&way.drawing)
        } else {
            way.drawing.clone()
        };
        let formula_before = self.height_in_the_middle(&as_written, self.em);
        let rows_before = candidate
            .reason
            .as_ref()
            .map_or(0, |reason| self.rows(reason, 0, wrapper));
        let around_formula = self.measures.around_formula();
        let before = line_height * rows_before as f32
            + around_formula * if rows_before > 0 { 2. } else { 1. }
            + around
            + formula_before;
        if way.drawing.first_row.relations.is_empty() {
            return (before, None);
        }
        let step = |form, way: &Way| Step {
            formula: candidate.marker.range.start,
            reason: candidate.reason.as_ref().map(|reason| {
                let end = reason.rows.end - 1;
                snapshot.anchor_before(Point::new(reason.rows.start, 0))
                    ..snapshot.anchor_after(Point::new(end, snapshot.line_len(MultiBufferRow(end))))
            }),
            later_lines: candidate.reason.as_ref().map_or_else(Vec::new, |reason| {
                let later = reason.rows.start + 1..reason.rows.end;
                later
                    .map(|row| snapshot.anchor_before(Point::new(row, 0)))
                    .collect()
            }),
            quiet_from: candidate.reason.as_ref().map(|reason| {
                snapshot.anchor_before(multi_buffer::MultiBufferOffset(reason.quiet_from))
            }),
            form,
            drawn: way.drawn.clone(),
            scale: way.scale,
        };
        let source = match (&way.drawn, &candidate.marker.kind) {
            (Some(drawn), _) => drawn.source.as_ref(),
            (None, BlockRenderKind::Math { source }) => source,
            _ => "",
        };
        let scaled = scales
            .iter()
            .map(|scale| Way {
                drawn: way.drawn.clone(),
                drawing: way.drawing.clone(),
                scale: *scale,
            })
            .filter(|way| way.scale == 1. || !way.has_numbered_rows())
            .collect::<Vec<_>>();
        let mut cut_ways = |width: Pixels| {
            scaled
                .iter()
                .filter_map(|way| {
                    let cut = cut(way, source, axis, width, self)?;
                    let cut = match &way.drawn {
                        Some(plain) => plain.then(&cut),
                        None => cut,
                    };
                    Some(Way {
                        drawing: cuts.drawing(&cut.source)?,
                        drawn: Some(Arc::new(cut)),
                        scale: way.scale,
                    })
                })
                .collect::<Vec<_>>()
        };

        if let Some((reason, (spaces, place))) = candidate.reason.as_ref().zip(columns)
            && reason.fits_beside(self.width - self.space * spaces as f32)
        {
            let rows = self.rows(reason, spaces, wrapper);
            let gap = if follows_beside {
                self.measures.between_steps()
            } else {
                around_formula
            };
            let mut beside = |way: &Way| {
                let left = way.left(axis, place, self)?;
                let height = way.size(self).height;
                let first_baseline = self.em * way.scale * way.drawing.first_row.baseline_em;
                let top = self.baseline - first_baseline;
                if let Some(numbers) = way.drawing.numbers {
                    let line = top + self.em * way.scale * numbers.baseline_em;
                    if !self.has_room_for_number(numbers, line, reason, spaces, wrapper) {
                        return None;
                    }
                }
                let text = line_height * rows as f32;
                let below = (top + height - text).max(px(0.));
                let form = Form::Beside {
                    spaces,
                    left,
                    top,
                    height,
                    rows,
                    below,
                    follows_beside,
                };
                let height = gap + (-top).max(px(0.)) + text + below;
                (height <= before).then_some((height, form))
            };
            let mut form = |ways: &[Way]| {
                ways.iter()
                    .find_map(|way| beside(way).map(|(height, form)| (height, step(form, way))))
            };
            let set = form(&scaled).or_else(|| form(&cut_ways(place)));
            if let Some((height, step)) = set {
                return (height, Some(step));
            }
        }

        let nearer = if candidate.reason.is_some() {
            around_formula - self.measures.below_reason()
        } else {
            px(0.)
        };
        let under = |ways: &[Way]| {
            ways.iter().find_map(|way| {
                let left = way.left(axis, self.width, self)?;
                let height = way.size(self).height;
                (height <= formula_before + nearer).then(|| {
                    let step = step(Form::Under { left, height }, way);
                    (before - formula_before - nearer + height, Some(step))
                })
            })
        };
        under(&scaled)
            .or_else(|| under(&cut_ways(self.width)))
            .unwrap_or((before, None))
    }
}

/// What the block of a formula takes.
#[derive(Clone, Copy, Debug)]
pub(crate) enum BlockHeight {
    Whole(Pixels),
    /// With the room that is beside any formula.
    Formula(Pixels),
}

/// The room above a line of the note.
#[derive(Clone, Copy, Debug)]
pub(super) struct StepRoom {
    /// From what is above, if not as anywhere else.
    pub(super) apart: Option<Pixels>,
    /// In addition, for a formula that is drawn higher than the line it stands on.
    pub(super) above: Pixels,
}

impl StepRoom {
    const NONE: Self = Self {
        apart: Some(px(0.)),
        above: px(0.),
    };
}

fn display_key(source: &SharedString) -> MathKey {
    MathKey {
        source: source.clone(),
        style: MathStyle::Display,
    }
}

fn drawing_of(entry: &MathEntry) -> Option<Drawing> {
    match entry {
        MathEntry::Ready {
            width_em,
            height_em,
            first_row,
            numbers,
            ..
        } => Some(Drawing {
            width_em: *width_em,
            height_em: *height_em,
            first_row: first_row.clone(),
            numbers: *numbers,
        }),
        _ => None,
    }
}

/// The formulas that are steps, or could be if there were more of them.
fn candidates<'a>(
    markers: &'a MarkerSet,
    off_page: &'a OffPage,
    snapshot: &MultiBufferSnapshot,
    cx: &App,
) -> Vec<Candidate<'a>> {
    let paragraphs = Paragraphs::new(markers, off_page, snapshot);
    let mut candidates: Vec<Candidate> = Vec::new();
    // The last row of the formula above, if it is a candidate.
    let mut above = None;
    // The first row that no block above has.
    let mut free_from = 0;
    for marker in &markers.blocks {
        let start = marker.range.start.to_point(snapshot);
        let end = marker.range.end.to_point(snapshot);
        let from = std::mem::replace(&mut free_from, end.row + 1);
        let last = above.take();
        let BlockRenderKind::Math { source } = &marker.kind else {
            continue;
        };
        if marker.held || marker.indent_columns > 0 || paragraphs.is_in_list(start.row) {
            continue;
        }
        // An exam keeps it from the reader, and nothing is to be drawn for it.
        let range =
            marker.range.start.to_offset(snapshot).0..marker.range.end.to_offset(snapshot).0;
        if off_page.overlaps(&range) {
            continue;
        }
        let is_result = math_render::unnumbered_result(source).is_some();
        let is_blank = |row: &u32| snapshot.is_line_blank(MultiBufferRow(*row));
        let text_end = (from..start.row).rev().find(|row| !is_blank(row));
        let (reason, first_row) = match text_end {
            Some(last_row) => {
                let first_row = (from..last_row)
                    .rev()
                    .find(is_blank)
                    .map_or(from, |row| row + 1);
                let is_right_above = last_row + 1 == start.row;
                let rows = first_row..last_row + 1;
                let reason = paragraphs.reason(rows, is_right_above, snapshot, cx);
                (reason, first_row)
            }
            None => (None, start.row),
        };
        if reason.is_none() && !is_result {
            continue;
        }
        above = Some(end.row);
        // Without a reason it only goes on from a formula if there is no text in between.
        let goes_on = last.is_some_and(|last: u32| {
            (reason.is_some() || text_end.is_none())
                && (last + 1..first_row).all(|row| is_blank(&row))
        });
        candidates.push(Candidate {
            marker,
            reason,
            goes_on,
            is_result,
        });
    }
    candidates
}

/// What is in the lines of the note besides text, by where it starts.
struct Paragraphs<'a> {
    inline: Vec<(Range<usize>, &'a InlineKind)>,
    bold: Vec<Range<usize>>,
    /// Rows.
    lists: Vec<Range<u32>>,
    hidden: Vec<Range<usize>>,
    off_page: &'a OffPage,
}

/// Those that overlap `range`, of ranges in order.
fn within<'b, T>(
    all: &'b [T],
    range_of: impl Fn(&T) -> &Range<usize>,
    range: &Range<usize>,
) -> &'b [T] {
    let start = all.partition_point(|one| range_of(one).end <= range.start);
    let rest = &all[start..];
    &rest[..rest.partition_point(|one| range_of(one).start < range.end)]
}

impl<'a> Paragraphs<'a> {
    fn new(markers: &'a MarkerSet, off_page: &'a OffPage, snapshot: &MultiBufferSnapshot) -> Self {
        let offsets = |range: &Range<Anchor>| {
            range.start.to_offset(snapshot).0..range.end.to_offset(snapshot).0
        };
        let mut inline = markers
            .inline
            .iter()
            .map(|marker| (offsets(&marker.range), &marker.kind))
            .collect::<Vec<_>>();
        inline.sort_by_key(|(range, _)| range.start);
        let mut bold = markers.bold.iter().map(offsets).collect::<Vec<_>>();
        bold.sort_by_key(|range| range.start);
        Self {
            inline,
            bold,
            lists: markers
                .list_items
                .iter()
                .map(|item| {
                    let range = item.whole();
                    range.start.to_point(snapshot).row..range.end.to_point(snapshot).row + 1
                })
                .collect(),
            hidden: markers.hidden_offsets(snapshot),
            off_page,
        }
    }

    fn is_in_list(&self, row: u32) -> bool {
        let before = self.lists.partition_point(|rows| rows.start <= row);
        // An item is after the one it is in.
        self.lists[..before]
            .iter()
            .rev()
            .take(16)
            .any(|rows| rows.contains(&row))
    }

    /// What is seen of the paragraph in these rows, if it is a reason.
    fn reason(
        &self,
        rows: Range<u32>,
        is_right_above: bool,
        snapshot: &MultiBufferSnapshot,
        cx: &App,
    ) -> Option<Reason> {
        // A sentence can be written over a few lines.
        if rows.len() > 4 || rows.clone().any(|row| self.is_in_list(row)) {
            return None;
        }
        let start = Point::new(rows.start, 0).to_offset(snapshot).0;
        let last = rows.end - 1;
        let end = Point::new(last, snapshot.line_len(MultiBufferRow(last)))
            .to_offset(snapshot)
            .0;
        if end - start > LONGEST_REASON * 6 {
            return None;
        }
        let range = start..end;
        let text = snapshot
            .text_for_range(
                multi_buffer::MultiBufferOffset(start)..multi_buffer::MultiBufferOffset(end),
            )
            .collect::<String>();
        let is_forced = |line: &str| line.ends_with("  ") || line.ends_with('\\');
        let mut lines = text.split('\n').collect::<Vec<_>>();
        lines.pop();
        // A later line that is a part of its own, such as a heading, does not stand in.
        let begins_a_part = |line: &str| line.trim_start().starts_with(['<', '|', '>', '#']);
        if lines.into_iter().any(is_forced)
            || text.split('\n').skip(1).any(begins_a_part)
            || text.starts_with([' ', '\t', '<', '|', '>', '#'])
            || text.starts_with("[^")
            || text.contains("![")
            || !within(&self.hidden, |range| range, &range).is_empty()
            || self.off_page.overlaps(&range)
        {
            return None;
        }

        let mut lines = vec![Vec::new()];
        let mut seen = String::new();
        let mut is_high = false;
        let mut is_ready = true;
        // Where the bold text at the very start ends in what is seen.
        let label = within(&self.bold, |range| range, &range);
        let label_end = match label {
            [] => None,
            [label] => Some(label.end),
            _ => return None,
        };
        let mut label = 0;
        let push = |from: usize, to: usize, seen: &mut String, lines: &mut Vec<Vec<Piece>>| {
            let Some(written) = text.get(from - start..to.max(from) - start) else {
                return;
            };
            for (index, mut words) in written.split('\n').enumerate() {
                if index > 0 {
                    // Read as one sentence, but drawn on a line of its own.
                    seen.push(' ');
                    words = words.trim_start();
                    lines.push(Vec::new());
                }
                seen.push_str(words);
                if let Some(line) = lines.last_mut() {
                    line.push(Piece::Text(words.into()));
                }
            }
        };
        let mut position = start;
        let measures = Measures::new(cx);
        for (marker, kind) in within(&self.inline, |(range, _)| range, &range) {
            if marker.start < position {
                // Signs that are hidden twice.
                position = position.max(marker.end);
                continue;
            }
            push(position, marker.start, &mut seen, &mut lines);
            position = marker.end;
            match kind {
                InlineKind::Hide { .. } => {}
                InlineKind::LineBreak { breaks, .. } => {
                    // A reason goes on below, as the text does.
                    if *breaks {
                        seen.push(' ');
                        lines.push(Vec::new());
                    }
                }
                InlineKind::Math { source, style } => {
                    let key = MathKey {
                        source: source.clone(),
                        style: *style,
                    };
                    let entry = cx
                        .try_global::<MathCache>()
                        .and_then(|cache| cache.entries.get(&key));
                    let (baseline_fraction, width_em, height_em) = match entry {
                        Some(MathEntry::Ready {
                            baseline_fraction,
                            width_em,
                            height_em,
                            ..
                        }) => (baseline_fraction, width_em, height_em),
                        // Its source is what is seen.
                        Some(MathEntry::Failed { .. }) => return None,
                        Some(MathEntry::Pending) | None => {
                            is_ready = false;
                            seen.push('x');
                            continue;
                        }
                    };
                    let layout = InlineMathLayout::new(
                        *baseline_fraction,
                        *width_em,
                        *height_em,
                        measures.text_size(),
                        Look::Reading,
                        cx,
                    );
                    is_high |= layout.typeset_height()
                        > measures.text_size() * measures.relative_line_height();
                    // As many letters as it is wide.
                    let letters = (width_em * 2.).ceil().max(1.) as usize;
                    seen.extend(std::iter::repeat_n('x', letters));
                    lines.last_mut()?.push(Piece::Drawn(layout.width));
                }
                InlineKind::Footnote {
                    label,
                    is_definition: false,
                } if label.starts_with("sz-ask-") => {
                    let name = label.replacen("sz-ask-", "?", 1);
                    let text_system = cx.text_system();
                    let font = text_system.resolve_font(&Look::Reading.font(cx));
                    // As it is drawn: the short name, smaller than the text.
                    let size = measures.text_size() * 0.75;
                    let width = name.chars().fold(px(0.), |width, sign| {
                        width
                            + text_system
                                .advance(font, size, sign)
                                .map_or(size / 2., |advance| advance.width)
                    });
                    lines.last_mut()?.push(Piece::Mark(width));
                }
                _ => return None,
            }
            if label_end.is_some_and(|end| marker.end >= end) && label == 0 {
                label = seen.len();
            }
        }
        push(position, end, &mut seen, &mut lines);
        let mut quiet_from = start;
        if let Some(label_end) = label_end {
            let label = seen.get(..label).filter(|label| is_label(label))?;
            if words_of(label).count() > 2 {
                quiet_from = label_end;
            }
        }
        leads_on(&seen, label, is_right_above).then_some(Reason {
            rows,
            quiet_from,
            lines,
            is_high,
            is_ready,
        })
    }
}

/// Works out anew how the note is set, for a pass over its decorations.
pub(crate) fn update(editor: &mut Editor, markers: &Arc<MarkerSet>, cx: &mut Context<Editor>) {
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>()
        && let Some(known) = addon.reading.book.is_new_for.take()
        && Arc::ptr_eq(&known, markers)
        && addon.reading.on
    {
        return;
    }
    let book = work_out(editor, markers, cx);
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.reading.book = book;
    }
}

fn work_out(editor: &mut Editor, markers: &MarkerSet, cx: &mut Context<Editor>) -> Book {
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return Book::default();
    };
    // The body of a callout is laid out before its width is known.
    if addon.callout.is_some() || !super::settings(cx).set_like_a_book {
        return Book::default();
    }
    let known = &addon.reading.book;
    let (drawings, known_cuts) = (known.drawings.clone(), known.cuts.clone());
    if !addon.reading.on {
        // For the next time it is read.
        return Book {
            drawings,
            cuts: known_cuts,
            both: known.both.clone(),
            ..Book::default()
        };
    }
    let mut cuts = Cuts {
        known: known_cuts,
        used: HashMap::default(),
        typeset: HashMap::default(),
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let book = Book::new(editor, markers, drawings, &mut cuts, &snapshot, cx);
    keep_typeset(editor, &book, cuts.typeset, cx);
    book
}

/// Hands on to the cache what was typeset and is drawn. It is asked to keep it right away, because
/// what nobody asks for soon makes room for others.
fn keep_typeset(
    editor: &mut Editor,
    book: &Book,
    mut typeset: HashMap<SharedString, MathEntry>,
    cx: &mut Context<Editor>,
) {
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    let owner = cx.weak_entity();
    for key in &book.both {
        let Some(entry) = typeset.remove(&key.source) else {
            continue;
        };
        let cache = cx.default_global::<MathCache>();
        if !matches!(cache.entries.get(key), Some(MathEntry::Ready { .. })) {
            cache.entries.insert(key.clone(), entry);
        }
        if addon.math_keys.insert(key.clone()) {
            cache.subscribe(key, &owner);
        }
    }
}

/// Runs when formulas were typeset, or the page has another width. Returns whether the note was
/// decorated anew.
pub(crate) fn refresh(editor: &mut Editor, cx: &mut Context<Editor>) -> bool {
    if !is_reading(editor) {
        return false;
    }
    let Some(markers) = editor
        .addon::<LivePreviewAddon>()
        .and_then(|addon| addon.markers.clone())
    else {
        return false;
    };
    let mut book = work_out(editor, &markers, cx);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return false;
    };
    let before = &mut addon.reading.book;
    let is_same = before.steps == book.steps && (book.steps.is_empty() || before.room == book.room);
    // The page may not have been drawn since that was set.
    book.rows_before = before.rows_before.take();
    addon.reading.book = book;
    if !is_same {
        addon.reading.book.is_new_for = Some(markers);
        apply_decorations(editor, cx);
    }
    !is_same
}

/// Has the reasons stand in, in quieter ink. Runs once the page has its rows.
pub(crate) fn apply(editor: &mut Editor, cx: &mut Context<Editor>) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(addon) = editor.addon::<LivePreviewAddon>() else {
        return;
    };
    let mut reasons = Vec::new();
    let mut indents = Vec::new();
    // A formula is drawn from the row below its reason, also when only the first line of that is in
    // the window.
    let mut rows_below = 0;
    for step in &addon.reading.book.steps {
        let Some(reason) = &step.reason else {
            continue;
        };
        let is_covered = addon
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.covers(&reason.start, &snapshot));
        if is_covered {
            break;
        }
        reasons.extend(step.quiet());
        if let Form::Beside { spaces, rows, .. } = step.form {
            let starts = std::iter::once(&reason.start).chain(&step.later_lines);
            indents.extend(starts.map(|start| (*start, spaces)));
            let end = reason.end.to_point(&snapshot).row;
            let blank = step.formula.to_point(&snapshot).row - end;
            rows_below = rows_below.max(rows as u32 + blank);
        }
    }
    editor.set_rows_drawn_below(rows_below);
    editor.set_line_indents(indents, cx);
    color(editor, reasons, cx);
    let rows_before = editor
        .drawn_text()
        .map(|drawn| drawn.snapshot().display_snapshot.rows_id());
    if let Some(addon) = editor.addon_mut::<LivePreviewAddon>() {
        addon.reading.book.rows_before = rows_before;
    }
}

fn color(editor: &mut Editor, reasons: Vec<Range<Anchor>>, cx: &mut Context<Editor>) {
    let key = HighlightKey::MarkdownLivePreview(REASON);
    if reasons.is_empty() {
        editor.clear_highlights(key, cx);
        return;
    }
    let style = HighlightStyle {
        color: Some(cx.theme().colors().text_muted),
        ..Default::default()
    };
    editor.highlight_text(key, reasons, style, cx);
}

/// Whether the text at this place is a reason, whose formulas are as quiet as it is.
pub(crate) fn is_quiet(editor: &WeakEntity<Editor>, position: &Anchor, cx: &App) -> bool {
    editor.upgrade().is_some_and(|editor| {
        let editor = editor.read(cx);
        editor
            .addon::<LivePreviewAddon>()
            .filter(|addon| !addon.reading.book.steps.is_empty())
            .is_some_and(|addon| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let step = addon.reading.book.reason_at(position, &snapshot);
                step.and_then(Step::quiet)
                    .is_some_and(|quiet| quiet.start.cmp(position, &snapshot) != Ordering::Greater)
            })
    })
}

/// Where the formula of a block is drawn, and how much larger than others. `None` for a place says
/// that it stands in the middle.
pub(crate) fn placed(
    editor: &WeakEntity<Editor>,
    formula: &Anchor,
    line_height: Pixels,
    cx: &App,
) -> (Option<Placed>, f32) {
    let Some(editor) = editor.upgrade() else {
        return (None, 1.);
    };
    let editor = editor.read(cx);
    let Some(book) = editor
        .addon::<LivePreviewAddon>()
        .map(|addon| &addon.reading.book)
        .filter(|book| !book.steps.is_empty())
    else {
        return (None, 1.);
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(step) = book.step(formula, &snapshot) else {
        return (None, 1.);
    };
    let placed = match &step.form {
        Form::Beside {
            left,
            top,
            below,
            rows,
            ..
        } => {
            // Follow the baseline of the drawn reason, keeping the space reserved by
            // block_height. A hidden row can add a fraction of a line to the distance
            // and round the same step to a different pixel on every layout.
            let lines = book.distance(step, editor).unwrap_or(*rows as f64);
            let top = *top - line_height * lines as f32;
            Some(Placed {
                left: *left,
                beside: Some((top, *below)),
            })
        }
        Form::Under { left, .. } => Some(Placed {
            left: *left,
            beside: None,
        }),
        Form::Middle => None,
    };
    (placed, step.scale)
}

pub(super) fn beside(
    editor: &Editor,
    formula: &Anchor,
    cx: &App,
) -> Option<(Anchor, Pixels, Pixels)> {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let addon = editor.addon::<LivePreviewAddon>()?;
    let step = addon.reading.book.step(formula, &snapshot)?;
    let Form::Beside { top, height, .. } = step.form else {
        return None;
    };
    Some((step.reason.as_ref()?.start, top, height))
}

/// Where a formula beside its reason is, from the top of the window. `None` for all others.
pub(super) fn window_y(
    editor: &mut Editor,
    formula: &Anchor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<Range<Pixels>> {
    let (line, top, height) = beside(editor, formula, cx)?;
    let map = editor.display_snapshot(cx);
    let line = editor.window_y_of_text(line, &map, window, cx)?;
    let top = line.start + top;
    Some(top..top + height.max(place::line_height(editor, window, cx)))
}

/// How far the formula of a step is above the first line of its reason, if it stands beside it.
pub(super) fn above_reason(
    book: &Book,
    formula: &Anchor,
    snapshot: &MultiBufferSnapshot,
) -> Option<(Point, Pixels)> {
    let step = book.step(formula, snapshot)?;
    let Form::Beside { top, .. } = step.form else {
        return None;
    };
    let reason = step.reason.as_ref()?.start.to_point(snapshot);
    Some((reason, (-top).max(px(0.))))
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// Of a step, as the tests see it: how it is set, and its sign from the left of the text.
    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct TestStep {
        pub(crate) line: u32,
        pub(crate) form: &'static str,
        pub(crate) axis: Option<f32>,
        pub(crate) drawn: Option<SharedString>,
        pub(crate) scale: f32,
        /// Whether only what follows the label is in quiet ink.
        pub(crate) quiet_from: bool,
    }

    pub(crate) fn steps(editor: &Editor, cx: &App) -> Vec<TestStep> {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let Some(addon) = editor.addon::<LivePreviewAddon>() else {
            return Vec::new();
        };
        let book = &addon.reading.book;
        let markers = addon.markers.as_ref().expect("the note is drawn");
        book.steps
            .iter()
            .map(|step| {
                let (form, left) = match step.form {
                    Form::Beside { left, .. } => ("beside", Some(left)),
                    Form::Under { left, .. } => ("under", Some(left)),
                    Form::Middle => ("middle", None),
                };
                let source = markers
                    .blocks
                    .iter()
                    .find(|block| block.range.start == step.formula)
                    .and_then(|block| match &block.kind {
                        BlockRenderKind::Math { source } => Some(source.clone()),
                        _ => None,
                    })
                    .expect("a step is a formula");
                let drawn = step.drawn.as_ref().map(|drawn| drawn.source.clone());
                let axis = left.zip(book.room).and_then(|(left, room)| {
                    let source = drawn.clone().unwrap_or(source.into());
                    let cache = cx.global::<MathCache>();
                    let drawing = drawing_of(cache.entries.get(&display_key(&source))?)?;
                    let sign = drawing.first_row.relations.first()?;
                    Some(f32::from(left + room.em * step.scale * sign.left_em))
                });
                TestStep {
                    line: step.formula.to_point(&snapshot).row,
                    form,
                    axis,
                    drawn,
                    scale: step.scale,
                    quiet_from: step.quiet_from.zip(step.reason.as_ref()).is_some_and(
                        |(quiet, reason)| {
                            quiet.to_offset(&snapshot) > reason.start.to_offset(&snapshot)
                        },
                    ),
                }
            })
            .collect()
    }
}
