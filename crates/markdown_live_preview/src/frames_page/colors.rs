//! The colors of a drawing on the note's own background.
//!
//! The paper becomes the background. If the drawing was made for a light page
//! and the note is dark, or the other way around, every other color keeps its
//! hue and trades its distance from the paper for the same one from the
//! background, so that what stood out still does. One rule for all colors:
//! nothing here knows which ones the drawings are made with.

use gpui::{Hsla, rgb};
use theme::{Oklch, hsla_to_oklch, oklch_to_hsla};

use super::diagram::{Color, Diagram};

/// How light the ink of a light page is, and that of a dark one: what is as
/// dark, or as light, becomes the color of the note's text in lightness.
const DARK_INK: f32 = 0.3;
const LIGHT_INK: f32 = 0.97;
/// On a dark background the eye tells the shades next to it less well apart
/// than on a light one. Below 1, this moves the pale fills and thin guides of a
/// light page further from it.
const LIFT: f32 = 0.7;
/// Pale fills need more color to be told from grey when they are dark.
const TINT: f32 = 1.7;
const MOST_CHROMA_ON_DARK: f32 = 0.125;
const MOST_CHROMA_ON_LIGHT: f32 = 0.18;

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
                turn_over(to_hsla(*color), paper, note.l, ink.l)
            }
        })
        .collect()
}

fn to_hsla(color: Color) -> Hsla {
    rgb(color.0).into()
}

fn turn_over(color: Hsla, paper: f32, background: f32, text: f32) -> Hsla {
    let color = hsla_to_oklch(color);
    let to_dark = background < text;
    let ink = if to_dark { DARK_INK } else { LIGHT_INK };
    let distance = ((paper - color.l) / (paper - ink)).clamp(0., 1.);
    let (distance, chroma) = if to_dark {
        (
            distance.powf(LIFT),
            (color.chroma * tint(distance)).min(MOST_CHROMA_ON_DARK),
        )
    } else {
        let distance = distance.powf(1. / LIFT);
        (
            distance,
            (color.chroma / tint(distance)).min(MOST_CHROMA_ON_LIGHT),
        )
    };
    in_gamut(Oklch {
        l: background + (text - background) * distance,
        chroma,
        hue: color.hue,
    })
}

fn tint(distance: f32) -> f32 {
    1. + TINT * (1. - distance).powi(2)
}

/// The color with as much of its chroma as a screen can show at its lightness.
/// Cutting off what it cannot would change the hue.
fn in_gamut(color: Oklch) -> Hsla {
    let is_shown = |chroma: f32| {
        let shown = hsla_to_oklch(oklch_to_hsla(Oklch { chroma, ..color }, 1.));
        (shown.l - color.l).abs() < 0.004 && (shown.chroma - chroma).abs() < 0.004
    };
    let (mut shown, mut tried) = (0., color.chroma);
    if is_shown(tried) {
        shown = tried;
    } else {
        for _ in 0..8 {
            let middle = (shown + tried) / 2.;
            if is_shown(middle) {
                shown = middle;
            } else {
                tried = middle;
            }
        }
    }
    oklch_to_hsla(
        Oklch {
            chroma: shown,
            ..color
        },
        1.,
    )
}
