//! What stands on the page around a formula that is looked at. For the names of its signs some of it
//! steps aside, and each piece only as a whole.

use markdown_live_preview::{ThingKind, things_on_page};
use multi_buffer::ToOffset as _;

use super::{
    leans::{on_screen, rows_of_text},
    *,
};
use crate::names::letters_of;

/// The lines of text, the other formulas, the pictures and the tables, in pixels of the screen,
/// without the formula that is drawn at `picture`.
pub(super) fn on_page(
    editor: &Entity<Editor>,
    picture: Bounds<Pixels>,
    scale: f32,
    cx: &App,
) -> Vec<Bounds<f32>> {
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let formulas = formulas_on_page(editor, cx)
        .into_iter()
        .map(|drawn| drawn.picture)
        .filter(|other| *other != picture);
    let mut pieces = formulas.collect::<Vec<_>>();
    for (thing, bounds) in things_on_page(editor, cx) {
        match thing.kind {
            ThingKind::Formula | ThingKind::FormulaRow { .. } => {}
            ThingKind::Text => {
                let range = thing.range.start.to_offset(&snapshot).0
                    ..thing.range.end.to_offset(&snapshot).0;
                let lines = rows_of_text(editor, &range, cx);
                let lines = lines.into_iter().map(|line| line.words.bounds);
                let letters = lines.map(|line| {
                    let letters = letters_of(line.map(|value| value.as_f32()));
                    letters.map(px)
                });
                let before = pieces.len();
                pieces.extend(letters);
                // One that is nothing but formulas has no letters.
                if pieces.len() == before {
                    pieces.push(bounds);
                }
            }
            ThingKind::Heading | ThingKind::Picture | ThingKind::Table | ThingKind::Other => {
                pieces.push(bounds);
            }
        }
    }
    pieces
        .into_iter()
        .map(|piece| on_screen(piece, scale))
        .collect()
}

/// Where the rows of a formula are that has several.
pub(super) fn rows_of(drawn: &FormulaOnPage) -> impl Iterator<Item = Bounds<Pixels>> {
    let picture = drawn.picture;
    let em = picture.size.width / drawn.width_em;
    drawn.rows.iter().map(move |row| {
        Bounds::from_corners(
            point(picture.left(), picture.top() + em * row.top_em),
            point(picture.right(), picture.top() + em * row.bottom_em),
        )
    })
}
