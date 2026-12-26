//! A row of which several terms are struck, each for a reason of its own. The row opens where it
//! stands, and every reason hangs over its term at once, on a thin rope from the top of the page.
//!
//! The pieces of the row only move apart where the row has air already, so that no fraction and
//! no bracket is torn, and only as far as the reasons need. When the reasons do not fit side by
//! side they come one at a time, as they do for any other line.
//!
//! At last the term that is not struck lights up, here and in the formula that follows, if the
//! file gives it the same name in both.

use gpui::prelude::FluentBuilder as _;

use super::{
    leans::{CardLook, SIZES, leans_at, on_screen, side_of, signs_of},
    *,
};
use crate::{
    Lean, Place, Shown,
    moves::{logical, mix, part_of},
    names::Room,
    paint::Growth,
};

/// Times in milliseconds from when all of it was asked for.
const OPENS: Range<f32> = 30.0..390.;
const COVERS: Range<f32> = 0.0..140.;
/// When the first reason comes, how much later each next one does, and how long it takes.
const FIRST: f32 = 90.;
const EACH: f32 = 32.;
const COMES: f32 = 300.;
/// The two ropes of a reason, after it has begun to come.
const UPPER: Range<f32> = 40.0..260.;
const LOWER: Range<f32> = 90.0..270.;
/// How long what is left takes to light up, once the last reason is there.
const LIGHTS: f32 = 300.;

/// How much of the ink is left of a term that is struck.
const STRUCK: f32 = 0.62;
/// Between two parts of a row that can move apart, in em. TeX leaves more around a sign such as
/// `+`, and less anywhere else.
const AIR: f32 = 0.17;
/// A term may even reach a little over the sign beside it, unless that is a bracket.
const AIR_OF_A_TERM: f32 = -0.1;
/// On more lines than this a reason is no short one any more.
const MOST_LINES: f32 = 5.;

/// Which way a term is struck.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stroked {
    Up,
    Down,
    Both,
}

/// A term with a line through it, in a formula's LaTeX.
#[derive(Clone, Debug, PartialEq)]
struct Cancel {
    /// The command with what it strikes.
    body: Range<usize>,
    /// With a power or an index behind it, which may be the number of its reason.
    all: Range<usize>,
    /// What stands at the tip of an arrow through it, without its braces.
    reason: Option<Range<usize>>,
    way: Stroked,
}

/// The length of the argument of a command, with the white space before it.
fn argument(text: &str) -> Option<usize> {
    let words = text.trim_start();
    let before = text.len() - words.len();
    let mut signs = words.char_indices();
    let length = match signs.next()?.1 {
        '{' => {
            let mut depth = 1;
            let mut is_escaped = false;
            signs.find_map(|(at, sign)| {
                match sign {
                    _ if is_escaped => is_escaped = false,
                    '\\' => is_escaped = true,
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then_some(at + 1)
            })?
        }
        '\\' => {
            let letters = words[1..].bytes().take_while(u8::is_ascii_alphabetic);
            match letters.count() {
                0 => 1 + words[1..].chars().next()?.len_utf8(),
                letters => 1 + letters,
            }
        }
        '}' | '&' => return None,
        sign => sign.len_utf8(),
    };
    Some(before + length)
}

/// What is in an argument, without the white space and the braces around it.
fn inside(source: &str, argument: Range<usize>) -> Option<Range<usize>> {
    let text = source.get(argument.clone())?.trim();
    let has_braces = text.starts_with('{');
    let text = if has_braces {
        text.get(1..text.len() - 1)?
    } else {
        text
    };
    let words = text.trim();
    let start = argument.end - usize::from(has_braces) - text.trim_start().len();
    (!words.is_empty()).then(|| start..start + words.len())
}

fn cancels(source: &str) -> Vec<Cancel> {
    let mut found = Vec::new();
    for (at, _) in source.match_indices('\\') {
        let rest = &source[at..];
        let command = [
            (r"\cancel", Stroked::Up),
            (r"\cancelto", Stroked::Up),
            (r"\bcancel", Stroked::Down),
            (r"\xcancel", Stroked::Both),
        ]
        .into_iter()
        .find(|(command, _)| {
            rest.strip_prefix(command)
                .is_some_and(|after| !after.starts_with(|sign: char| sign.is_ascii_alphabetic()))
        });
        let Some((command, way)) = command else {
            continue;
        };
        let mut start = at + command.len();
        let mut reason = None;
        if command == r"\cancelto" {
            let Some(length) = argument(&source[start..]) else {
                continue;
            };
            reason = inside(source, start..start + length);
            start += length;
        }
        let Some(length) = argument(&source[start..]) else {
            continue;
        };
        let body = at..start + length;
        let mut end = body.end;
        while let Some(script) = source[end..].trim_start().strip_prefix(['^', '_']) {
            let Some(length) = argument(script) else {
                break;
            };
            end = source.len() - script.len() + length;
        }
        found.push(Cancel {
            all: at..end,
            body,
            reason,
            way,
        });
    }
    found
}

/// Where the rope of a reason ends at a piece.
#[derive(Clone, Debug, PartialEq)]
enum End {
    /// At the end of the line through it.
    Tip(Stroked),
    /// At these words, which stand over the term: ranges in the note, as all here. From below it
    /// ends at the line all the same.
    Words(Range<usize>, Stroked),
    Middle,
}

/// A piece of the row that a reason belongs to.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    range: Range<usize>,
    end: End,
}

/// The terms of a row that are struck, in the note.
fn cancels_of(formula: &Formula, row: usize) -> Vec<Cancel> {
    let Some(row) = formula.rows.get(row) else {
        return Vec::new();
    };
    cancels(&formula.source)
        .into_iter()
        .map(|cancel| Cancel {
            body: formula.in_note(&cancel.body),
            all: formula.in_note(&cancel.all),
            reason: cancel.reason.map(|reason| formula.in_note(&reason)),
            way: cancel.way,
        })
        .filter(|cancel| row.range.start <= cancel.body.start && cancel.body.end <= row.range.end)
        .collect()
}

/// The pieces of a row that something it leans on belongs to: those with its name, and the words
/// that point to it. Where such a piece is struck, all of the struck term is meant.
fn pieces_of(lean: &Lean, formula: &Formula, row: usize) -> Vec<Piece> {
    let Some(read) = formula.rows.get(row) else {
        return Vec::new();
    };
    let named = read
        .marks
        .iter()
        .filter(|mark| !mark.found && lean.pieces.contains(&mark.name))
        .map(|mark| mark.range.clone());
    let cancels = cancels_of(formula, row);
    let mut pieces: Vec<Piece> = Vec::new();
    for range in named.chain(lean.cited.iter().cloned()) {
        if range.start < read.range.start || read.range.end < range.end {
            continue;
        }
        let holds =
            |cancel: &&Cancel| cancel.all.start <= range.start && range.end <= cancel.all.end;
        let around = cancels.iter().filter(holds);
        let piece = match around.min_by_key(|cancel| cancel.all.len()) {
            Some(cancel) => {
                let is_reason = range.start >= cancel.body.end
                    || cancel.reason.as_ref().is_some_and(|reason| {
                        reason.start <= range.start && range.end <= reason.end
                    });
                Piece {
                    range: cancel.all.clone(),
                    end: if is_reason {
                        End::Words(range, cancel.way)
                    } else {
                        End::Tip(cancel.way)
                    },
                }
            }
            None => Piece {
                range,
                end: End::Middle,
            },
        };
        if !pieces.iter().any(|other| other.range == piece.range) {
            pieces.push(piece);
        }
    }
    pieces
}

/// The things that a row leans on with a piece of it, if there are several: they come together.
pub(super) fn together(study: &Study, line: Line) -> Vec<usize> {
    let Some((at, formula)) = line
        .row()
        .and_then(|at| Some((at, study.formulas.get(at.formula)?)))
    else {
        return Vec::new();
    };
    let mut leans = leans_at(study, line);
    leans.retain(|&lean| {
        let lean = study.leans.get(lean);
        lean.is_some_and(|lean| !pieces_of(lean, formula, at.row).is_empty())
    });
    if leans.len() < 2 {
        leans.clear();
    }
    leans
}

/// What a formula is cut at besides the words that point somewhere, so that such a row can open.
pub(super) fn cut_at(study: &Study, formula: usize) -> Vec<Range<usize>> {
    let Some(read) = study.formulas.get(formula) else {
        return Vec::new();
    };
    let mut ranges = Vec::new();
    for row in 0..read.rows.len() {
        let line = Line::Row(RowAt { formula, row });
        let leans = together(study, line);
        if leans.is_empty() {
            continue;
        }
        let leans = leans.iter().filter_map(|lean| study.leans.get(*lean));
        ranges.extend(
            leans
                .flat_map(|lean| pieces_of(lean, read, row))
                .map(|piece| piece.range),
        );
        for cancel in cancels_of(read, row) {
            ranges.extend([cancel.all, cancel.body]);
            ranges.extend(cancel.reason);
        }
    }
    ranges
}

/// What is left of a row without its struck terms: the pieces that stand under the same name in
/// what follows it, the next row or the next formula. Ranges in the note.
#[derive(Debug, PartialEq)]
struct Remainder {
    here: Vec<Range<usize>>,
    next: RowAt,
    there: Vec<Range<usize>>,
}

/// The rows that follow a row: the next of its formula, or else those of the next one in `$$`.
fn rows_after(study: &Study, at: RowAt) -> Vec<RowAt> {
    let rows = |formula: usize, from: usize| {
        let read = study.formulas.get(formula).into_iter();
        read.flat_map(|read| read.rows.iter().enumerate())
            .skip(from)
            .filter(|(_, row)| !row.range.is_empty())
            .map(move |(row, _)| RowAt { formula, row })
    };
    if let Some(next) = rows(at.formula, at.row + 1).next() {
        return vec![next];
    }
    let next = (at.formula + 1..study.formulas.len()).find(|&next| study.formulas[next].display);
    next.map_or_else(Vec::new, |next| rows(next, 0).collect())
}

impl Remainder {
    fn new(study: &Study, at: RowAt, reasons: &[Reason]) -> Option<Self> {
        // What came from outside is another thing in each row, and a number is only the tool's
        // name for all that stays the same.
        let is_written = |mark: &&crate::Mark| {
            !mark.found
                && mark.name != "new"
                && !mark.name.starts_with(|sign: char| sign.is_ascii_digit())
        };
        let formula = study.formulas.get(at.formula)?;
        let gone = cancels_of(formula, at.row)
            .into_iter()
            .map(|cancel| cancel.all)
            .chain(
                reasons
                    .iter()
                    .flat_map(|reason| reason.pieces.iter().map(|piece| piece.range.clone())),
            )
            .collect::<Vec<_>>();
        let marks = formula.rows.get(at.row)?.marks.iter();
        let left = marks
            .filter(is_written)
            .filter(|mark| {
                let is_in = |gone: &Range<usize>| {
                    gone.start <= mark.range.start && mark.range.end <= gone.end
                };
                !gone.iter().any(is_in)
            })
            .collect::<Vec<_>>();
        rows_after(study, at).into_iter().find_map(|next| {
            let marks = &study.formulas.get(next.formula)?.rows.get(next.row)?.marks;
            let there = marks
                .iter()
                .filter(is_written)
                .filter(|mark| left.iter().any(|left| left.name == mark.name))
                .collect::<Vec<_>>();
            let here = left
                .iter()
                .filter(|left| there.iter().any(|mark| left.name == mark.name))
                .map(|mark| mark.range.clone())
                .collect::<Vec<_>>();
            (!here.is_empty()).then(|| Self {
                here,
                next,
                there: there.into_iter().map(|mark| mark.range.clone()).collect(),
            })
        })
    }
}

/// Why a term goes: the number, what it is called, and the short formula that says it.
struct Reason {
    from: Place,
    pieces: Vec<Piece>,
    number: Option<FormulaText>,
    name: Option<FormulaText>,
    says: Option<FormulaText>,
    /// It has no name, and is said in the words of the note.
    is_plain: bool,
}

/// The bold words at the start of a text, and its last formula that states something.
fn head_and_formula(text: &str) -> (Option<&str>, Option<&str>) {
    let head = ["**", "__"].into_iter().find_map(|mark| {
        let (head, _) = text.strip_prefix(mark)?.split_once(mark)?;
        Some(head.trim_end_matches(['.', ':', ',']))
    });
    let states = |latex: &&str| {
        latex.contains(['=', '<', '>'])
            || [r"\approx", r"\ll", r"\gg", r"\le", r"\ge", r"\ne", r"\to"]
                .iter()
                .any(|relation| latex.contains(relation))
    };
    let formulas = text.split('$').skip(1).step_by(2);
    (head, formulas.filter(states).last())
}

impl Reason {
    fn new(lean: &Lean, pieces: Vec<Piece>, formula: &Formula) -> Self {
        // The words that point there are the number of a thing that has none itself.
        let cited = lean
            .cited
            .iter()
            .filter_map(|cited| formula.source.get(formula.in_source(cited)));
        let number = lean
            .number
            .as_ref()
            .map(|number| format!("({number})"))
            .or_else(|| {
                let mut cited = cited;
                cited
                    .find(|cited| {
                        cited.len() <= 6 && cited.starts_with('(') && cited.ends_with(')')
                    })
                    .map(str::to_string)
            });
        let formula = |latex: &str| {
            // One that stands in rows is no short formula.
            let is_short = !latex.contains(r"\begin");
            is_short
                .then(|| FormulaText::new(&[TextPart::Formula(latex.trim().to_string().into())]))
        };
        let (head, says, text) = match &lean.shown {
            Shown::Formula(latex) => (None, formula(latex), None),
            Shown::Text(text) => {
                let (head, says) = head_and_formula(text);
                (head, says.and_then(formula), Some(text))
            }
        };
        let name = lean.name.as_deref().or(head);
        let is_plain = name.is_none();
        Self {
            from: lean.from.clone(),
            pieces,
            number: number.map(|number| FormulaText::new(&[TextPart::Text(number.into())])),
            name: name
                .map(|name| FormulaText::new(&parts(name)))
                .or_else(|| text.map(|text| FormulaText::from_markdown(text))),
            // Its formula is among those words.
            says: says.filter(|_| !is_plain || text.is_none()),
            is_plain,
        }
    }

    fn texts(&self) -> impl Iterator<Item = &FormulaText> {
        [&self.number, &self.name, &self.says].into_iter().flatten()
    }

    fn name_size(share: f32, look: &CardLook) -> Pixels {
        look.note_size * (0.78 * share)
    }

    fn element(&self, kind: Said, opacity: f32, look: &CardLook, window: &Window, cx: &App) -> Div {
        let size = Self::name_size(kind.share, look);
        let text = |text: &FormulaText, font: &Font, size: Pixels, color: Hsla| {
            let color = color.opacity(opacity);
            div()
                .text_size(size)
                .line_height(size * 1.27)
                .child(text.render_centred(look.column, font, size, color, size * 0.25, window, cx))
        };
        let bold = if self.is_plain {
            look.font.clone()
        } else {
            look.font.clone().bold()
        };
        let number = self.number.as_ref().filter(|_| kind.shows.number);
        let name = self.name.as_ref().filter(|_| kind.shows.name);
        let says = self.says.as_ref().filter(|_| kind.shows.says);
        div()
            .flex()
            .flex_col()
            .when_some(kind.width, |reason, width| reason.w(width))
            .children(number.map(|number| text(number, &look.font, size * 0.8, look.quiet)))
            .children(name.map(|name| text(name, &bold, size, look.words)))
            .children(says.map(|says| {
                // Those with a fraction and those without are as tall, so that the names of all
                // stand on one line.
                text(says, &look.font, size * 0.96, look.words)
                    .mt(size * 0.15)
                    .min_h(size * 1.8)
                    .flex()
                    .flex_col()
                    .justify_center()
            }))
    }
}

/// What of a reason is said. A long formula is left out.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shows {
    number: bool,
    name: bool,
    says: bool,
}

/// How a reason is said.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Said {
    share: f32,
    shows: Shows,
    width: Option<Pixels>,
}

/// A reason that hangs over its piece, or over several that stand side by side.
struct Hanging {
    /// In [`Struck::reasons`].
    reason: usize,
    said: Said,
    bounds: Bounds<f32>,
    /// Where across it the ropes are.
    hung_at: f32,
    /// From the reason to its piece; for several, first to the bracket over them.
    ropes: Vec<Vec<Point<f32>>>,
}

/// A part of the row that moves as one.
struct Part {
    ink: Option<Sprite>,
    struck: Option<Sprite>,
    /// What lights up at last.
    remains: Option<Sprite>,
    by: f32,
}

/// All of it, laid out for as long as the page does not move.
struct Laid {
    hanging: Vec<Hanging>,
    parts: Vec<Part>,
    is_above: bool,
    /// Around the signs of the row, with the paper behind them.
    row: Bounds<f32>,
    paper: Hsla,
    /// What makes way for the reasons.
    cover: Bounds<f32>,
    unit: f32,
}

impl Laid {
    /// Whether something of the row lights up at last.
    fn has_rest(&self) -> bool {
        self.parts.iter().any(|part| part.remains.is_some())
    }
}

#[derive(PartialEq)]
struct LaidFor {
    picture: Bounds<Pixels>,
    seen: Bounds<Pixels>,
    text: Bounds<Pixels>,
    scale: u32,
    formulas: FormulaSizes,
}

pub(super) struct Struck {
    at: RowAt,
    /// In [`Study::leans`].
    leans: Vec<usize>,
    reasons: Vec<Reason>,
    remainder: Option<Remainder>,
    laid: Option<(LaidFor, Option<Laid>)>,
    /// When it was drawn first.
    since: Option<Instant>,
    /// Since Tab went on to what the row leans on besides.
    left: Option<Instant>,
}

/// What of a struck row is put on the page.
#[derive(Default)]
pub(super) struct Drawn {
    pub(super) strokes: Vec<Stroke>,
    pub(super) reasons: Vec<(Div, Bounds<Pixels>)>,
    /// How far what is left is lit.
    pub(super) lit: f32,
    pub(super) is_moving: bool,
}

impl Struck {
    pub(super) fn new(study: &Study, line: Line) -> Option<Self> {
        let at = line.row()?;
        let formula = study.formulas.get(at.formula)?;
        let leans = together(study, line);
        let mut reasons: Vec<Reason> = Vec::new();
        for lean in leans.iter().filter_map(|lean| study.leans.get(*lean)) {
            let pieces = pieces_of(lean, formula, at.row);
            match reasons.iter_mut().find(|reason| reason.from == lean.from) {
                Some(reason) => reason.pieces.extend(pieces),
                None => reasons.push(Reason::new(lean, pieces, formula)),
            }
        }
        (!leans.is_empty()).then(|| Self {
            at,
            leans,
            remainder: Remainder::new(study, at, &reasons),
            reasons,
            laid: None,
            since: None,
            left: None,
        })
    }

    pub(super) fn texts(&self) -> impl Iterator<Item = &FormulaText> {
        self.reasons.iter().flat_map(Reason::texts)
    }

    pub(super) fn holds(&self, lean: usize) -> bool {
        self.leans.contains(&lean)
    }

    /// Whether the reasons fit side by side; `None` until that can be told.
    pub(super) fn fits(&self) -> Option<bool> {
        self.laid.as_ref().map(|(_, laid)| laid.is_some())
    }

    /// The row that follows, where what is left stands once more.
    pub(super) fn next(&self) -> Option<RowAt> {
        self.remainder.as_ref().map(|remainder| remainder.next)
    }

    /// The same with the pieces of it that light up, while it is in sight and not covered.
    pub(super) fn next_in_sight(&self, layout: &Page) -> Option<(RowAt, &[Range<usize>])> {
        let laid = self.laid.as_ref()?.1.as_ref()?;
        let remainder = self.remainder.as_ref()?;
        let is_seen = laid.is_above && laid.has_rest() && layout.is_in_sight(remainder.next);
        is_seen.then_some((remainder.next, remainder.there.as_slice()))
    }

    /// How much of it is there still, after Tab went on.
    pub(super) fn stays(&self, now: Instant) -> f32 {
        self.left.map_or(1., |left| {
            1. - ramp(milliseconds(now, left), 0.0..FORMER.as_secs_f32() * 1000.)
        })
    }

    pub(super) fn leave(&mut self, now: Instant) {
        self.left = Some(now);
    }

    pub(super) fn is_left(&self) -> bool {
        self.left.is_some()
    }

    pub(super) fn is_gone(&self, now: Instant) -> bool {
        self.left
            .is_some_and(|left| now.saturating_duration_since(left) >= FORMER)
    }

    /// Lays it out again if anything of the page has changed.
    pub(super) fn lay_out(
        &mut self,
        study: &Study,
        cuts: &HashMap<usize, Cutting>,
        layout: &Page,
        text: Bounds<Pixels>,
        boxes: &[TintedBox],
        look: &CardLook,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(place) = layout.rows.get(&self.at) else {
            return;
        };
        let Some(drawn) = layout.formulas.get(place.formula) else {
            return;
        };
        let texts = self.texts().collect::<Vec<_>>();
        let laid_for = LaidFor {
            picture: drawn.picture,
            seen: layout.seen,
            text,
            scale: window.scale_factor().to_bits(),
            formulas: formula_sizes(&texts, &[], cx),
        };
        let is_laid = self
            .laid
            .as_ref()
            .is_some_and(|(made, _)| *made == laid_for);
        // Nothing is cut when the page does not show what the file was read from.
        let is_cut = !cuts.contains_key(&self.at.formula)
            || cut_of(cuts, self.at.formula, &drawn.source).is_some();
        if is_laid || !is_cut || !laid_for.formulas.are_known() {
            return;
        }
        let scale = window.scale_factor();
        let side = side_of(cuts, layout, self.at, scale);
        let formula = study.formulas.get(self.at.formula);
        let laid = side.zip(formula).and_then(|((side, paper), formula)| {
            // What is cut off at the side of its page cannot open.
            let is_whole = drawn.picture.left() >= drawn.seen.left() - px(1.)
                && drawn.picture.right() <= drawn.seen.right() + px(1.);
            let remains = self.remainder.as_ref().map(|remainder| &*remainder.here);
            let row = Row::new(
                &side,
                self.at.row,
                formula,
                drawn,
                &self.reasons,
                remains.unwrap_or_default(),
            )?;
            let page = Around {
                text: on_screen(text, scale),
                seen: on_screen(layout.seen, scale),
                box_: paint::on_screen(boxes, scale)
                    .into_iter()
                    .rev()
                    .map(|(bounds, ..)| bounds)
                    .find(|bounds| bounds.contains(&row.bounds.center())),
                scale,
            };
            is_whole
                .then(|| {
                    // Below only when there is no room above, where they do not cover what is read
                    // next. Rather a little smaller, with every reason right over its piece, than
                    // larger with ropes that go sideways.
                    let mut ways = [(true, true), (true, false), (false, true), (false, false)]
                        .into_iter()
                        .flat_map(|way| SIZES.map(|share| (share, way)));
                    ways.find_map(|(share, way)| {
                        self.fit(share, way, &row, &side, paper, &page, look, window, cx)
                    })
                })
                .flatten()
        });
        self.laid = Some((laid_for, laid));
    }

    /// All of it at this share of its best size, if it goes side by side there: above the row or
    /// below it, and with every reason right over its piece or not.
    fn fit(
        &self,
        share: f32,
        (is_above, is_over): (bool, bool),
        row: &Row,
        side: &Side,
        paper: Hsla,
        page: &Around,
        look: &CardLook,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Laid> {
        let scale = page.scale;
        let unit = look.note_size.as_f32() * scale / 19.;
        // They stay between the sides of a box that the row is in.
        let edges = page.box_.map_or(
            (
                page.text.left() + 12. * unit,
                page.text.right() - 12. * unit,
            ),
            |tinted| (tinted.left() + 8. * unit, tinted.right() - 8. * unit),
        );
        let gap = 14. * unit;
        let said = widths(
            &row.groups
                .iter()
                .filter_map(|group| self.reasons.get(group.reason))
                .collect::<Vec<_>>(),
            share,
            (edges.1 - edges.0) / scale,
            gap / scale,
            look,
            window,
            cx,
        )?;
        let widths = said
            .iter()
            .map(|said| {
                said.width
                    .map_or(0., |width| (width.as_f32() * scale).ceil())
            })
            .collect::<Vec<_>>();
        let heights = row
            .groups
            .iter()
            .zip(&said)
            .map(|(group, &said)| {
                self.reasons.get(group.reason).map_or(0., |reason| {
                    let element = reason.element(said, 1., look, window, cx);
                    names::measure(element, said.width, window, cx)
                        .height
                        .as_f32()
                        * scale
                })
            })
            .collect::<Vec<_>>();
        let tallest = heights.iter().copied().fold(0., f32::max);

        let direction = if is_above { -1. } else { 1. };
        let ends = row
            .groups
            .iter()
            .map(|group| {
                let ends = group.pieces.iter();
                ends.map(|piece| piece.end(side, is_above, unit))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let shifts = row.open(&ends, &widths, gap, edges)?;
        let ends = row
            .groups
            .iter()
            .zip(ends)
            .map(|(group, ends)| {
                let ends = ends.into_iter().zip(&group.pieces);
                ends.map(|(end, piece)| {
                    let by = shifts.get(piece.part).copied().unwrap_or(0.);
                    end.into_iter()
                        .map(|at| point(at.x + by, at.y))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();

        let edge = if is_above {
            row.bounds.top()
        } else {
            row.bounds.bottom()
        } + direction * 3. * unit;
        let bar = edge + direction * 7. * unit;
        let feet = ends
            .iter()
            .map(|ends| match ends.as_slice() {
                [end] => end.clone(),
                _ => vec![point(middle(ends), bar)],
            })
            .collect::<Vec<_>>();
        let anchors = feet
            .iter()
            .map(|foot| foot.last().map_or(0., |foot| foot.x))
            .collect::<Vec<_>>();
        let room = Room {
            column: edges,
            edges,
            widest: 0.,
            narrowest: 0.,
            gap,
        };
        let centers = names::settle(&anchors, &widths, room);
        // The rope goes straight past a reason that had to step aside a little.
        let hung_at = anchors
            .iter()
            .zip(centers.iter().zip(&widths))
            .map(|(anchor, (center, width))| {
                let reach = (width / 2. - 8. * unit).max(0.);
                anchor.clamp(center - reach, center + reach)
            })
            .collect::<Vec<_>>();
        let is_straight = |(at, anchor): (&f32, &f32)| (at - anchor).abs() < 1.;
        if is_over && !hung_at.iter().zip(&anchors).all(is_straight) {
            return None;
        }
        let (wires, end) = names::wires(&feet, &hung_at, edge, direction, unit);
        let near = end + direction * 5. * unit;
        let far = near + direction * (tallest + 12. * unit);
        if far < page.seen.top() || far > page.seen.bottom() {
            return None;
        }

        let hanging = (0..row.groups.len())
            .map(|index| {
                let (center, width, height) = (centers[index], widths[index], heights[index]);
                let top = if is_above { near - height } else { near };
                // It grows from the reason to the piece.
                let mut wire = wires[index].clone();
                wire.reverse();
                let mut ropes = vec![wire];
                if let [first, between @ .., last] = ends[index].as_slice() {
                    let over = |end: &Vec<Point<f32>>| {
                        let mut end = end.clone();
                        end.extend(end.last().map(|at| point(at.x, bar)));
                        end
                    };
                    let mut bracket = over(first);
                    bracket.extend(over(last).into_iter().rev());
                    ropes.push(bracket);
                    ropes.extend(between.iter().map(over));
                }
                Hanging {
                    reason: row.groups[index].reason,
                    said: said[index],
                    hung_at: hung_at[index],
                    bounds: Bounds::new(
                        point((center - width / 2.).round(), top.round()),
                        size(width, height),
                    ),
                    ropes,
                }
            })
            .collect();
        let cover = if is_above {
            Bounds::from_corners(
                point(page.text.left(), page.seen.top()),
                point(page.text.right(), (row.bounds.top() - unit).floor()),
            )
        } else {
            Bounds::from_corners(
                point(page.text.left(), (row.bounds.bottom() + unit).ceil()),
                point(page.text.right(), page.seen.bottom()),
            )
        };
        let parts = row.parts.iter().zip(&shifts).map(|(part, &by)| {
            let (struck, others): (Vec<_>, Vec<_>) = part
                .iter()
                .copied()
                .partition(|sign| row.struck.contains(sign));
            let (remains, ink): (Vec<_>, Vec<_>) = others
                .into_iter()
                .partition(|sign| row.remains.contains(sign));
            Part {
                ink: Sprite::new(side, &ink),
                struck: Sprite::new(side, &struck),
                remains: Sprite::new(side, &remains),
                by: by.round(),
            }
        });
        Some(Laid {
            hanging,
            parts: parts.collect(),
            is_above,
            row: row.bounds,
            paper,
            cover,
            unit,
        })
    }

    /// The row as far open as it is now, with its reasons. `presence` is that of the look.
    pub(super) fn draw(
        &mut self,
        presence: f32,
        is_leaving: bool,
        seen: Bounds<Pixels>,
        boxes: &[TintedBox],
        look: &CardLook,
        window: &Window,
        cx: &App,
    ) -> Drawn {
        let Some((_, Some(laid))) = &self.laid else {
            return Drawn::default();
        };
        let now = cx.background_executor().now();
        let is_still = cx.reduce_motion();
        let scale = window.scale_factor();
        let t = milliseconds(now, *self.since.get_or_insert(now));
        let presence = presence * self.stays(now);
        let coming = |during: Range<f32>| if is_still { 1. } else { ramp(t, during) };
        // It closes with the look, and is shut when that is gone.
        let open = match is_still {
            true if is_leaving || self.left.is_some() => 0.,
            true => 1.,
            false => quart_out(coming(OPENS)) * (1. - (1. - presence) * (1. - presence)),
        };
        let all_there = FIRST + EACH * laid.hanging.len().saturating_sub(1) as f32 + COMES;
        let (lit, end) = if laid.has_rest() {
            let end = all_there + LIGHTS;
            (coming(all_there..end) * presence, end)
        } else {
            (0., all_there)
        };
        let ink = cx.theme().colors().editor_foreground;
        let accent = cx.theme().colors().text_accent;
        let page = cx.theme().colors().editor_background;
        let covered = coming(COVERS) * presence;
        // The ground of a box around the row goes on over the reasons, or under them.
        let ends = laid.hanging.iter().map(|hanging| hanging.bounds);
        let foot = if laid.is_above {
            ends.map(|bounds| bounds.top())
                .fold(laid.row.top(), f32::min)
                - 10. * laid.unit
        } else {
            ends.map(|bounds| bounds.bottom())
                .fold(laid.row.bottom(), f32::max)
                + 10. * laid.unit
        };
        let growth = Growth {
            row: laid.row.center(),
            foot,
            is_above: laid.is_above,
            grown: covered,
            margin: 16. * laid.unit,
            stays: if laid.is_above {
                laid.cover.bottom()
            } else {
                laid.cover.top()
            },
        };
        let mut strokes = paint::cover(&[laid.cover], boxes, scale, page, covered, None, growth);
        strokes.push(Stroke::Fill {
            corners: Corners::default(),
            bounds: laid.row.dilate(1.),
            color: laid.paper,
        });
        for part in &laid.parts {
            let faint = mix(ink, laid.paper, (1. - STRUCK) * open);
            for (sprite, color) in [
                (&part.ink, ink),
                (&part.struck, faint),
                (&part.remains, mix(ink, accent, lit)),
            ] {
                strokes.extend(sprite.clone().map(|sprite| Stroke::Sign {
                    sprite,
                    offset: point((part.by * open).round(), 0.),
                    scale: 1.,
                    color,
                }));
            }
        }

        let mut reasons = Vec::new();
        for (index, hanging) in laid.hanging.iter().enumerate() {
            let begins = FIRST + EACH * index as f32;
            let after = |during: Range<f32>| coming(begins + during.start..begins + during.end);
            let come = quart_out(after(0.0..COMES));
            let quiet = look.quiet.opacity(0.75 * presence);
            let bounds = hanging.bounds;
            let top = on_screen(seen, scale).top();
            let foot = bounds.top() - 5. * laid.unit;
            if laid.is_above && foot - top > 6. * laid.unit {
                let x = hanging.hung_at;
                strokes.push(Stroke::Line {
                    points: vec![point(x, top), point(x, foot)],
                    color: quiet.opacity(after(UPPER)),
                });
            }
            let grown = after(LOWER);
            if grown > 0. {
                for rope in &hanging.ropes {
                    strokes.push(Stroke::Line {
                        points: part_of(rope, grown),
                        color: quiet,
                    });
                }
            }
            let Some(reason) = self.reasons.get(hanging.reason) else {
                continue;
            };
            let from = if laid.is_above { -52. } else { 28. };
            let mut bounds = logical(bounds, scale);
            bounds.origin.y += px(from * (1. - come));
            reasons.push((
                reason.element(hanging.said, come * presence, look, window, cx),
                bounds,
            ));
        }
        Drawn {
            strokes,
            reasons,
            lit,
            is_moving: self.left.is_some() || (!is_still && t < end),
        }
    }

    /// Where the reasons are once they have come, each with the place it is from.
    pub(super) fn places(&self, scale: f32) -> impl Iterator<Item = (Bounds<Pixels>, &Place)> {
        let laid = self.laid.iter().filter_map(|(_, laid)| laid.as_ref());
        laid.flat_map(|laid| &laid.hanging)
            .filter_map(move |hanging| {
                let from = &self.reasons.get(hanging.reason)?.from;
                Some((logical(hanging.bounds, scale), from))
            })
    }
}

/// The page around a row, in pixels of the screen.
struct Around {
    text: Bounds<f32>,
    seen: Bounds<f32>,
    /// The tinted box that the row stands in.
    box_: Option<Bounds<f32>>,
    scale: f32,
}

/// How wide each reason is, so that they go side by side: with its name on as few lines as there
/// is room for. `None` when there is not.
fn widths(
    reasons: &[&Reason],
    share: f32,
    available: f32,
    gap: f32,
    look: &CardLook,
    window: &mut Window,
    cx: &mut App,
) -> Option<Vec<Said>> {
    struct Width {
        name: f32,
        least: f32,
        lines: f32,
        has_formula: bool,
    }
    impl Width {
        fn on(&self, lines: f32) -> f32 {
            // Words do not fill their lines evenly.
            let air = if lines > 1. { 1.15 } else { 1. };
            (self.name / lines * air).max(self.least).ceil() + 1.
        }
    }
    let widest = 8.5 * Reason::name_size(share, look).as_f32();
    let mut all = Vec::new();
    for reason in reasons {
        let mut measure = |number: bool, name: bool, says: bool, width: AvailableSpace| {
            let said = Said {
                share,
                shows: Shows { number, name, says },
                width: None,
            };
            let mut element = reason
                .element(said, 1., look, window, cx)
                .into_any_element();
            element
                .layout_as_root(size(width, AvailableSpace::MinContent), window, cx)
                .width
                .as_f32()
        };
        let formula = measure(false, false, true, AvailableSpace::MaxContent);
        let has_formula = formula <= widest * 1.2;
        let number = measure(true, false, false, AvailableSpace::MaxContent);
        let word = measure(false, true, false, AvailableSpace::MinContent);
        let mut width = Width {
            name: measure(false, true, false, AvailableSpace::MaxContent),
            least: number.max(word).max(if has_formula { formula } else { 0. }),
            lines: 1.,
            has_formula,
        };
        while width.on(width.lines) > widest.max(width.least + 2.) {
            width.lines += 1.;
        }
        if width.lines > MOST_LINES {
            return None;
        }
        all.push(width);
    }
    loop {
        let total = all.iter().map(|width| width.on(width.lines)).sum::<f32>()
            + gap * all.len().saturating_sub(1) as f32;
        if total <= available {
            break;
        }
        // The widest that can be narrower gives way first.
        all.iter_mut()
            .filter(|width| width.lines < 4. && width.on(width.lines + 1.) < width.on(width.lines))
            .max_by(|a, b| a.on(a.lines).total_cmp(&b.on(b.lines)))?
            .lines += 1.;
    }
    Some(
        all.iter()
            .map(|width| Said {
                share,
                shows: Shows {
                    number: true,
                    name: true,
                    says: width.has_formula,
                },
                width: Some(px(width.on(width.lines))),
            })
            .collect(),
    )
}

/// The middle between the outermost of these ends.
fn middle(ends: &[Vec<Point<f32>>]) -> f32 {
    let x = |end: Option<&Vec<Point<f32>>>| end.and_then(|end| end.last()).map_or(0., |at| at.x);
    (x(ends.first()) + x(ends.last())) / 2.
}

/// A piece of a row as it is drawn.
struct Placed {
    /// In [`Row::parts`].
    part: usize,
    /// Where an arrow goes through it, only that.
    signs: Vec<usize>,
    /// The signs that the rope ends at instead, and the way the piece is struck.
    words: Option<Vec<usize>>,
    way: Option<Stroked>,
    is_arrow: bool,
}

impl Placed {
    /// Where a rope to it ends, from there outwards.
    fn end(&self, side: &Side, is_above: bool, unit: f32) -> Vec<Point<f32>> {
        if let Some(words) = self.words.as_ref().filter(|_| is_above) {
            return names::foot(side, words, is_above, unit);
        }
        let Some((way, around)) = self.way.zip(side.box_of(&self.signs)) else {
            return names::foot(side, &self.signs, is_above, unit);
        };
        let is_right = match way {
            Stroked::Up => is_above,
            Stroked::Down => !is_above,
            Stroked::Both => true,
        };
        if self.is_arrow && is_above {
            // On its head, away from the words that the tip points to.
            return vec![point(around.right() - 3. * unit, around.top())];
        }
        let x = if is_right {
            around.right() - unit
        } else {
            around.left() + unit
        };
        let y = if is_above {
            around.top() - unit
        } else {
            around.bottom() + unit
        };
        vec![point(x, y)]
    }
}

/// Pieces next to each other with the same reason.
struct Group {
    reason: usize,
    pieces: Vec<Placed>,
}

/// What stands where the row may open.
#[derive(Clone, Copy, PartialEq)]
enum Beside {
    Term,
    Bracket,
    Sign,
}

/// A row as it stands on the page, taken apart.
struct Row {
    bounds: Bounds<f32>,
    /// The signs that move as one, from left to right.
    parts: Vec<Vec<usize>>,
    /// Where each of them is, without the lines through it.
    spans: Vec<(f32, f32)>,
    struck: HashSet<usize>,
    /// The signs of what is left.
    remains: HashSet<usize>,
    /// From left to right.
    groups: Vec<Group>,
}

impl Row {
    /// `None` when a piece of a reason is not to be found in it, or when the page has cut it: its
    /// lines stand under each other, and a rope to a lower one would go through the first.
    fn new(
        side: &Side,
        row: usize,
        formula: &Formula,
        drawn: &FormulaOnPage,
        reasons: &[Reason],
        remains: &[Range<usize>],
    ) -> Option<Self> {
        if side.cut.lines.len() > 1 {
            return None;
        }
        let places = places_in(formula, drawn)?;
        let signs_in = |range: &Range<usize>| {
            let ranges = places(range);
            let signs = signs_of(side, |mark| ranges.contains(&mark.range));
            (!signs.is_empty()).then_some(signs)
        };
        let inner = |signs: &[usize]| {
            let around = side.box_of(signs)?;
            Some((around.left(), around.right()))
        };

        let mut struck = HashSet::new();
        let mut lines = HashSet::new();
        let mut spans = Vec::new();
        let mut in_terms = HashSet::new();
        let mut arrows = Vec::new();
        for cancel in cancels_of(formula, row) {
            let mut body = signs_in(&cancel.body)?;
            // What stands at the tip of an arrow is beyond it.
            let reason = cancel.reason.as_ref().and_then(signs_in);
            body.retain(|sign| !reason.iter().flatten().any(|other| other == sign));
            let all = signs_in(&cancel.all)?;
            struck.extend(all.iter().copied());
            in_terms.extend(all.iter().copied());
            // The line through a term is as large as all of it.
            let around = side.box_of(&body)?.size;
            let (line, rest): (Vec<_>, Vec<_>) = body.into_iter().partition(|&sign| {
                let one = side.sign_box(sign).size;
                one.width >= 0.93 * around.width && one.height >= 0.93 * around.height
            });
            if !rest.is_empty() {
                // A power behind it, or what stands at the tip, goes where the term goes.
                let term = all.into_iter().filter(|sign| !line.contains(sign));
                let span = inner(&term.collect::<Vec<_>>());
                spans.extend(span.map(|span| (span, Beside::Term)));
                lines.extend(line.iter().copied());
                if cancel.reason.is_some() && !line.is_empty() {
                    arrows.push((cancel.all, line));
                }
            }
        }
        let mut pieces = Vec::new();
        for (index, reason) in reasons.iter().enumerate() {
            for piece in &reason.pieces {
                let mut signs = signs_in(&piece.range)?;
                let body = signs.iter().copied().filter(|sign| !lines.contains(sign));
                let span = inner(&body.collect::<Vec<_>>())?;
                spans.push((span, Beside::Term));
                in_terms.extend(signs.iter().copied());
                let words = match &piece.end {
                    End::Words(words, _) => Some(signs_in(words)?),
                    End::Tip(_) | End::Middle => None,
                };
                let way = match piece.end {
                    End::Tip(way) | End::Words(_, way) => Some(way),
                    End::Middle => None,
                };
                let arrow = arrows.iter().find(|(term, _)| *term == piece.range);
                if let Some((_, arrow)) = arrow {
                    signs.clone_from(arrow);
                }
                pieces.push((
                    span,
                    index,
                    Placed {
                        part: 0,
                        signs,
                        words,
                        way,
                        is_arrow: arrow.is_some(),
                    },
                ));
            }
        }
        // The number of a reason over its term is a part of that.
        spans.extend(
            in_terms
                .iter()
                .filter(|sign| !lines.contains(*sign))
                .filter_map(|&sign| Some((inner(&[sign])?, Beside::Term))),
        );
        let remains = remains
            .iter()
            .filter_map(signs_in)
            .flatten()
            .filter(|sign| !in_terms.contains(sign))
            .collect();
        let others = side.signs.iter().filter(|sign| !in_terms.contains(*sign));
        spans.extend(others.filter_map(|&sign| {
            let around = side.sign_box(sign).size;
            let is_bracket = around.height > 2. * around.width && around.height > 0.9 * side.per_em;
            let beside = if is_bracket {
                Beside::Bracket
            } else {
                Beside::Sign
            };
            Some((inner(&[sign])?, beside))
        }));
        spans.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
        let mut joined: Vec<(f32, f32)> = Vec::new();
        let mut last_of = Beside::Sign;
        for ((left, right), beside) in spans {
            let is_by_a_term = [last_of, beside].contains(&Beside::Term)
                && ![last_of, beside].contains(&Beside::Bracket);
            let air = if is_by_a_term { AIR_OF_A_TERM } else { AIR };
            match joined.last_mut() {
                Some(last) if left - last.1 < air * side.per_em => {
                    if right > last.1 {
                        last.1 = right;
                        last_of = beside;
                    }
                }
                _ => {
                    joined.push((left, right));
                    last_of = beside;
                }
            }
        }
        let part_at = |x: f32| joined.iter().rposition(|span| span.0 <= x).unwrap_or(0);

        let mut parts = vec![Vec::new(); joined.len()];
        for &sign in &side.signs {
            // The line through a term is as wide as that on both sides of its middle.
            let part = part_at(side.sign_box(sign).center().x);
            parts.get_mut(part)?.push(sign);
        }
        pieces.sort_by(|(a, ..), (b, ..)| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
        let mut groups: Vec<Group> = Vec::new();
        for (span, reason, piece) in pieces {
            let piece = Placed {
                part: part_at((span.0 + span.1) / 2.),
                ..piece
            };
            match groups.last_mut() {
                Some(group) if group.reason == reason => group.pieces.push(piece),
                _ => groups.push(Group {
                    reason,
                    pieces: vec![piece],
                }),
            }
        }
        Some(Self {
            bounds: side.box_of(&side.signs)?,
            parts,
            spans: joined,
            struck,
            remains,
            groups,
        })
    }

    /// How far each part goes to the side, so that reasons of these widths have room over their
    /// pieces. The air between two of them is shared evenly by the places where the row can open.
    /// `None` when the row is wider than the page.
    fn open(
        &self,
        ends: &[Vec<Vec<Point<f32>>>],
        widths: &[f32],
        gap: f32,
        edges: (f32, f32),
    ) -> Option<Vec<f32>> {
        let mut air = vec![0.; self.spans.len()];
        for index in 1..self.groups.len() {
            let from = self.groups[index - 1].pieces.last()?.part;
            let to = self.groups[index].pieces.first()?.part;
            let lacking = (widths[index - 1] + widths[index]) / 2. + gap
                - (middle(&ends[index]) - middle(&ends[index - 1]));
            if lacking > 0. && to > from {
                let each = lacking / (to - from) as f32;
                air[from + 1..=to].iter_mut().for_each(|air| *air += each);
            }
        }
        let natural = self.bounds.size.width;
        let most = edges.1 - edges.0 - natural;
        let wanted = air.iter().sum::<f32>();
        if most < 0. {
            return None;
        }
        let share = if wanted > most { most / wanted } else { 1. };
        let grown = wanted * share;
        // It opens around its own middle, as far as the edges of the page let it.
        let left = (self.bounds.left() - grown / 2.)
            .min(edges.1 - natural - grown)
            .max(edges.0);
        let mut by = left - self.bounds.left();
        Some(
            air.into_iter()
                .map(|air| {
                    by += air * share;
                    by
                })
                .collect(),
        )
    }
}

impl NoteStudy {
    /// Whether a struck row is open with all its reasons, and which of them is at `position`.
    pub(super) fn reason_under(
        &self,
        position: Point<Pixels>,
        window: &Window,
    ) -> Option<Option<Place>> {
        let look = self.look.as_ref().filter(|look| look.opened.is_some())?;
        let struck = look.leaning.as_ref()?.struck()?;
        let mut places = struck.places(window.scale_factor());
        Some(
            places
                .find(|(bounds, _)| bounds.contains(&position))
                .map(|(_, from)| from.clone()),
        )
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_struck_term_ends_where_its_braces_do() {
        let source = r"\cancel{\frac{a}{b}} + \bcancel x^{(2)}_0 - \xcancel{\{ c}";
        let found = cancels(source)
            .into_iter()
            .map(|one| (&source[one.body], &source[one.all], one.way))
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [
                (
                    r"\cancel{\frac{a}{b}}",
                    r"\cancel{\frac{a}{b}}",
                    Stroked::Up
                ),
                (r"\bcancel x", r"\bcancel x^{(2)}_0", Stroked::Down),
                (r"\xcancel{\{ c}", r"\xcancel{\{ c}", Stroked::Both),
            ]
        );
        for (source, reason, body) in [
            (r"\cancelto{0}{x}", Some("0"), r"\cancelto{0}{x}"),
            (
                r"\cancelto{ (1) }{a_{b}}^2",
                Some("(1)"),
                r"\cancelto{ (1) }{a_{b}}",
            ),
            (r"\cancelto 0 x + y", Some("0"), r"\cancelto 0 x"),
            (r"\cancelto{}{x}", None, r"\cancelto{}{x}"),
        ] {
            let found = cancels(source);
            let [one] = found.as_slice() else {
                panic!("{source}: {found:?}");
            };
            assert_eq!(one.reason.clone().map(|reason| &source[reason]), reason);
            assert_eq!(&source[one.body.clone()], body);
            assert_eq!(one.way, Stroked::Up);
        }
        for source in [r"\cancelto{0}", r"\cancelto{0", r"\cancel{a"] {
            assert_eq!(cancels(source), []);
        }
    }

    #[test]
    fn a_reason_is_its_bold_words_and_the_formula_that_states_it() {
        let of = head_and_formula;
        assert_eq!(
            of("**Steady flow.** With $t$ nothing changes, $\\partial_t = 0$."),
            (Some("Steady flow"), Some("\\partial_t = 0"))
        );
        assert_eq!(of("The letter $t$ is time."), (None, None));
    }
    #[test]
    fn what_is_left_stands_under_its_name_in_what_follows() {
        let left = |rows: &[&str], reason: &str| {
            let plain = |row: &str| {
                let row = row.replace(['@', '}'], "");
                ["a{", "b{", "c{", "new{", "1{"]
                    .iter()
                    .fold(row, |row, name| row.replace(name, ""))
            };
            // Struck terms are written `!x`, those with an arrow `?x`, and each row is a formula of its own.
            let struck = |row: &str| row.replace('!', r"\cancel ").replace('?', r"\cancelto 0 ");
            let note = rows
                .iter()
                .map(|row| format!("$${}$$\n\nWith $x$:\n\n", struck(&plain(row))))
                .collect::<String>();
            let entries = rows
                .iter()
                .map(|row| serde_json::json!({"row": struck(row)}))
                .collect::<Vec<_>>();
            let file = serde_json::json!({"study": 1, "rows": entries}).to_string();
            let study = crate::read(&note, &file);
            let start = note.find(reason).expect("it is in the note");
            let reasons = [Reason {
                from: Place::Formula(0),
                pieces: vec![Piece {
                    range: start..start + reason.len(),
                    end: End::Middle,
                }],
                number: None,
                name: None,
                says: None,
                is_plain: false,
            }];
            let at = RowAt { formula: 0, row: 0 };
            let texts = |ranges: &[Range<usize>]| {
                let texts = ranges.iter().map(|range| note[range.clone()].to_string());
                texts.collect::<Vec<_>>().join(" ")
            };
            Remainder::new(&study, at, &reasons)
                .map(|left| (texts(&left.here), left.next.formula, texts(&left.there)))
        };
        let is = |here: &str, there: &str| Some((here.to_string(), 2, there.to_string()));
        // The formula in the sentence between is passed over.
        assert_eq!(left(&["r + @a{s} + !t", "@a{u} = 0"], "r"), is("s", "u"));
        // All with the name light, but for one that is struck.
        let row = "r + @a{s} + @a{v} + @a{!t}";
        assert_eq!(left(&[row, "@a{u} = 0"], "r"), is("s v", "u"));
        assert_eq!(
            left(&["r + @a{s} + @a{?t}", "@a{u} = 0"], "r"),
            is("s", "u")
        );
        // One that has a reason goes.
        assert_eq!(left(&["r + @a{s} + !t", "@a{u} = 0"], "s"), None);
        // Another name, one of the tool, and what came from outside.
        assert_eq!(left(&["r + @a{s} + !t", "@b{u} = 0"], "r"), None);
        assert_eq!(left(&["r + @1{s} + !t", "@1{s} = 0"], "r"), None);
        assert_eq!(left(&["r + @new{s} + !t", "@new{u} = 0"], "r"), None);
        // Only what follows directly counts.
        assert_eq!(left(&["r + @a{s} + !t", "p = q", "@a{u} = 0"], "r"), None);
    }

    #[test]
    fn the_next_row_of_a_formula_follows_before_the_next_formula() {
        let note = "$$\\begin{aligned} r + s &= 0 \\\\ u &= 0 \\end{aligned}$$\n\n$$w = 0$$\n";
        let study = |second: &str, third: &str| {
            let rows = serde_json::json!([
                {"row": r"\begin{aligned} r + @a{s} &= 0"},
                {"row": format!(r"{second} &= 0 \end{{aligned}}")},
                {"row": format!("{third} = 0")},
            ]);
            crate::read(
                note,
                &serde_json::json!({"study": 1, "rows": rows}).to_string(),
            )
        };
        let next = |study: &Study| {
            let left = Remainder::new(study, RowAt { formula: 0, row: 0 }, &[]);
            left.map(|left| left.next)
        };
        let row = RowAt { formula: 0, row: 1 };
        assert_eq!(next(&study("@a{u}", "@a{w}")), Some(row));
        assert_eq!(next(&study("u", "@a{w}")), None);
    }
}
