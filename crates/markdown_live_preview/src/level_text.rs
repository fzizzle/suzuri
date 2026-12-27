//! Text beside other text in an element of its own: the pieces of a callout's title, of a cell of
//! a table and of the pinned question, between which formulas stand.
//!
//! As in the rows of the editor, each piece finds its baseline from the fonts in it, and a bold
//! one can stand higher than its neighbours. These pieces are moved to the baseline that a piece
//! in the note's own font has, which is also the one formulas are put on.

use gpui::{AnyElement, App, Font, FontStyle, FontWeight, IntoElement as _, Pixels, TextRun, px};
use ui::prelude::*;

use crate::{
    callout_title::{Marks, TitleContent, title_pieces},
    note_style::inline_code_font_family,
    reading::page::Look,
};

/// How far `text`, set in `fonts`, has to move down to be on the baseline of the note's font.
fn distance(
    text: &str,
    fonts: &[Font],
    font_size: Pixels,
    look: Look,
    window: &Window,
    cx: &App,
) -> Pixels {
    let text_system = window.text_system();
    let measure = |font: &Font| {
        let font_id = text_system.resolve_font(font);
        let ascent = text_system.ascent(font_id, font_size);
        // The sign differs between the platforms.
        (ascent, text_system.descent(font_id, font_size).abs())
    };
    let mut lines = fonts.iter().map(measure).collect::<Vec<_>>();
    // A letter that the font lacks, such as a small figure, comes from a font only shaping finds.
    if !text.is_ascii()
        && let Some(font) = fonts.first()
        && let Some(line) = text.lines().next()
    {
        let run = TextRun {
            len: line.len(),
            font: font.clone(),
            ..TextRun::default()
        };
        let line = text_system.layout_line(line, font_size, &[run], None);
        lines.push((line.ascent, line.descent));
    }
    let (ascent, descent) = lines
        .into_iter()
        .reduce(|(ascent, descent), line| (ascent.max(line.0), descent.max(line.1)))
        .unwrap_or_default();
    let (note_ascent, note_descent) = measure(&look.font(cx));
    ((note_ascent - note_descent) - (ascent - descent)) / 2.
}

/// Draws `piece`, which is `text` in `fonts`, on the baseline of the note's font.
pub(crate) fn on_baseline(
    piece: AnyElement,
    text: &str,
    fonts: &[Font],
    font_size: Pixels,
    look: Look,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let distance = distance(text, fonts, font_size, look, window, cx);
    if distance.abs() < px(0.01) {
        return piece;
    }
    div()
        .relative()
        .top(distance)
        .min_w_0()
        .child(piece)
        .into_any_element()
}

/// The font of a piece with `marks` in text of the font `base`.
pub(crate) fn font_with(base: &Font, marks: Marks, look: Look, cx: &App) -> Font {
    let mut font = base.clone();
    if marks.bold {
        font.weight = FontWeight::BOLD;
    }
    if marks.italic {
        font.style = FontStyle::Italic;
    }
    if marks.code
        && let Some(family) = inline_code_font_family(look, cx)
    {
        font.family = family.into();
    }
    font
}

/// The fonts of `source`, a line of Markdown in text of the font `base`.
pub(crate) fn fonts_of(source: &str, base: &Font, look: Look, cx: &App) -> Vec<Font> {
    if !source.contains(['*', '_', '`']) {
        return vec![base.clone()];
    }
    title_pieces(source)
        .into_iter()
        .filter_map(|piece| match piece.content {
            TitleContent::Text { runs, .. } => Some(runs),
            TitleContent::Math { .. } => None,
        })
        .flatten()
        .map(|(_, marks)| font_with(base, marks, look, cx))
        .collect()
}
