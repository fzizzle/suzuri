//! The colors of a drawing on the note's own background.
//!
//! The paper becomes the background. If the drawing was made for a light page
//! and the note is dark, or the other way around, every other color keeps its
//! hue and trades its distance from the paper for the same one from the
//! background, so that what stood out still does. One rule for all colors:
//! nothing here knows which ones the drawings are made with.

use gpui::{Hsla, rgb};
use theme::hsla_to_oklch;

use super::diagram::{Color, Diagram};

/// The colors of the diagram in their order, for a note with this background
/// and text.
pub(crate) fn note_colors(diagram: &Diagram, background: Hsla, text: Hsla) -> Vec<Hsla> {
    let paper = hsla_to_oklch(to_hsla(diagram.paper)).l;
    let note = hsla_to_oklch(background);
    let ink = hsla_to_oklch(text);
    let is_dark_drawing = paper < 0.5;
    let is_dark_note = note.l < ink.l;
    diagram
        .colors
        .iter()
        .map(|color| {
            if *color == diagram.paper {
                background
            } else if is_dark_drawing == is_dark_note {
                to_hsla(*color)
            } else {
                suzuri_ink::turned(to_hsla(*color), paper, note.l, ink.l)
            }
        })
        .collect()
}

fn to_hsla(color: Color) -> Hsla {
    rgb(color.0).into()
}
