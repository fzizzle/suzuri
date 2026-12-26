//! What stands on the page around a formula that is looked at. For the names of its signs some of it
//! steps aside, and each piece only as a whole.

use markdown_live_preview::{ThingKind, things_on_page};
use multi_buffer::ToOffset as _;

use super::{
    leans::{on_screen, rows_of_text},
    *,
};
use crate::names::letters_of;

/// The paragraphs, the other formulas, the pictures and the tables, in pixels of the screen, without
/// the formula that is drawn at `picture`. Each goes or stays as a whole: a paragraph with all of
/// its lines. `edge` is where a line of text ends.
pub(super) fn on_page(
    editor: &Entity<Editor>,
    picture: Bounds<Pixels>,
    edge: Pixels,
    scale: f32,
    cx: &App,
) -> Vec<Vec<Bounds<f32>>> {
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let boxes = tinted_boxes(editor, cx);
    let formulas = formulas_on_page(editor, cx).into_iter();
    let mut pieces = formulas
        .filter(|other| other.picture != picture)
        .map(|other| {
            let number = number_of(&other, other.picture, &boxes, edge);
            let parts = [other.picture].into_iter().chain(number);
            parts.map(|part| on_screen(part, scale)).collect()
        })
        .collect::<Vec<Vec<_>>>();
    for (thing, bounds) in things_on_page(editor, cx) {
        match thing.kind {
            ThingKind::Formula | ThingKind::FormulaRow { .. } => {}
            ThingKind::Text => {
                let range = thing.range.start.to_offset(&snapshot).0
                    ..thing.range.end.to_offset(&snapshot).0;
                let lines = rows_of_text(editor, &range, cx).into_iter();
                let lines = lines
                    .map(|line| letters_of(on_screen(line.words.bounds, scale)))
                    .collect::<Vec<_>>();
                pieces.push(if lines.is_empty() {
                    vec![on_screen(bounds, scale)]
                } else {
                    lines
                });
            }
            ThingKind::Heading | ThingKind::Picture | ThingKind::Table | ThingKind::Other => {
                pieces.push(vec![on_screen(bounds, scale)]);
            }
        }
    }
    pieces
}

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
