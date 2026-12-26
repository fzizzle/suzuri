//! What stands on the page around a formula that is looked at. For the names of its signs some of it
//! steps aside, and each piece only as a whole.

use markdown_live_preview::{ThingKind, things_on_page};
use multi_buffer::{Anchor, MultiBufferSnapshot, ToOffset as _};

use super::{
    leans::{on_screen, rows_of_text},
    *,
};
use crate::names::{Group, letters_of};

/// What stands on the page around a formula.
pub(super) struct OnPage {
    pub(super) groups: Vec<Group>,
    pub(super) formulas: Vec<Bounds<f32>>,
    /// The lines of the reason of the formula, if that stands over it.
    pub(super) lead: Vec<Bounds<f32>>,
}

/// The paragraphs, the headings, the other formulas, the pictures and the tables, in pixels of the
/// screen, without the formula that is drawn at `picture`. Each goes or stays as a whole: a
/// paragraph with all of its lines, and a formula with its number and its reason. `edge` is where
/// a line of text ends.
pub(super) fn on_page(
    editor: &Entity<Editor>,
    picture: Bounds<Pixels>,
    edge: Pixels,
    scale: f32,
    cx: &App,
) -> OnPage {
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let boxes = tinted_boxes(editor, cx);
    let formulas = formulas_on_page(editor, cx);
    // Only what is not the formula itself is told of it.
    let mut of_formulas = formulas
        .iter()
        .map(|other| {
            let mut group = Group::default();
            if other.picture != picture {
                let number = number_of(other, other.picture, &boxes, edge);
                let parts = [other.picture].into_iter().chain(number);
                group.extend(parts.map(|part| vec![on_screen(part, scale)]));
            }
            group
        })
        .collect::<Vec<_>>();
    let mut groups = Vec::new();
    let mut lead = Vec::new();
    for (thing, bounds) in things_on_page(editor, cx) {
        let lines = || {
            let range =
                thing.range.start.to_offset(&snapshot).0..thing.range.end.to_offset(&snapshot).0;
            let lines = rows_of_text(editor, &range, cx).into_iter();
            let lines = lines
                .map(|line| letters_of(on_screen(line.words.bounds, scale)))
                .collect::<Vec<_>>();
            if lines.is_empty() {
                vec![on_screen(bounds, scale)]
            } else {
                lines
            }
        };
        match thing.kind {
            ThingKind::Formula | ThingKind::FormulaRow { .. } => {}
            ThingKind::Text => {
                let lines = lines();
                let told = formulas
                    .iter()
                    .position(|formula| is_reason_of(&thing.range, &formula.range, &snapshot));
                match told {
                    Some(at) if formulas[at].picture != picture => of_formulas[at].push(lines),
                    Some(_) if bounds.bottom() <= picture.top() + bounds.size.height / 2. => {
                        lead = lines;
                    }
                    _ => groups.push(vec![lines]),
                }
            }
            // A heading is seldom as wide as the page.
            ThingKind::Heading => groups.push(vec![lines()]),
            ThingKind::Picture | ThingKind::Table | ThingKind::Other => {
                groups.push(vec![vec![on_screen(bounds, scale)]]);
            }
        }
    }
    groups.extend(of_formulas.into_iter().filter(|group| !group.is_empty()));
    let formulas = formulas
        .iter()
        .filter(|other| other.picture != picture)
        .map(|other| on_screen(other.picture, scale))
        .collect();
    OnPage {
        groups,
        lead,
        formulas,
    }
}

/// Whether a paragraph says how a formula comes about: it ends in a colon, and the formula is the
/// next thing.
fn is_reason_of(
    text: &Range<Anchor>,
    formula: &Range<Anchor>,
    snapshot: &MultiBufferSnapshot,
) -> bool {
    let start = text.start.to_offset(snapshot);
    let (end, next) = (
        text.end.to_offset(snapshot),
        formula.start.to_offset(snapshot),
    );
    if end > next || next.0 - start.0 > LONGEST {
        return false;
    }
    let between = snapshot.text_for_range(end..next).collect::<String>();
    // In a callout each line begins with its mark.
    if !between
        .chars()
        .all(|sign| sign.is_whitespace() || sign == '>')
    {
        return false;
    }
    let text = snapshot.text_for_range(start..end).collect::<String>();
    text.trim_end_matches(|sign: char| sign.is_whitespace() || matches!(sign, '*' | '_' | '>'))
        .ends_with(':')
}

/// How far in the note a reason may begin before its formula.
const LONGEST: usize = 2000;

/// Where the number of a `row` is, which stands at the `edge` of the text or of its box, away from
/// the picture of the formula.
fn number_of(
    drawn: &FormulaOnPage,
    row: Bounds<Pixels>,
    boxes: &[TintedBox],
    edge: Pixels,
) -> Option<Bounds<Pixels>> {
    let holding = boxes
        .iter()
        .rev()
        .find(|one| one.bounds.contains(&row.center()));
    let edge = holding.map_or(edge, |one| one.bounds.right());
    let left = edge - NUMBER * (drawn.picture.size.height / drawn.height_em);
    (drawn.source.contains(r"\tag") && left > row.right())
        .then(|| Bounds::from_corners(point(left, row.top()), point(edge, row.bottom())))
}

/// How wide a number is with its brackets, in shares of the size of its formula.
const NUMBER: f32 = 3.;

/// Where the rows of a formula are that has several, each with the place of its number.
pub(super) fn rows_of(
    drawn: &FormulaOnPage,
    boxes: &[TintedBox],
    edge: Pixels,
) -> impl Iterator<Item = (Bounds<Pixels>, Option<Bounds<Pixels>>)> {
    let picture = drawn.picture;
    let em = picture.size.width / drawn.width_em;
    drawn.rows.iter().map(move |row| {
        let row = Bounds::from_corners(
            point(picture.left(), picture.top() + em * row.top_em),
            point(picture.right(), picture.top() + em * row.bottom_em),
        );
        (row, number_of(drawn, row, boxes, edge))
    })
}
