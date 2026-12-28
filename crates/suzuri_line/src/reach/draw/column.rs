//! The blocks of a page under each other, in another measure than their note has, and a formula that
//! may be broken.

use gpui::{
    AnyElement, App, Div, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, Styled as _, Transformation, Window, div, linear_color_stop, linear_gradient, px, size,
    svg,
};
use markdown_live_preview::{
    TextColumn, quote_inset,
    reading::{callout_fill, measures},
};
use ui::prelude::FluentBuilder as _;

use super::{FADE, Scene};
use crate::reach::{
    pages::{Around, Piece},
    typeset::{Row, Typeset},
};

/// The second row of a broken formula begins further in. In em of the formula.
const INDENT: f32 = 1.1;
const BETWEEN_ROWS: f32 = 0.42;

pub(super) struct DrawnFormula {
    pub(super) element: AnyElement,
    pub(super) places: Vec<RowPlace>,
    pub(super) em: Pixels,
    /// Where it begins.
    pub(super) left: Pixels,
    pub(super) first_row: Pixels,
    pub(super) height: Pixels,
}

pub(super) struct RowPlace {
    pub(super) left: Pixels,
    pub(super) top: Pixels,
    pub(super) row: Row,
}

impl Scene {
    fn measures_of_text(&self, cx: &App) -> measures::Measures {
        measures::Measures::at_size(self.column.text_size(cx), cx)
    }

    /// From the left and right edge of the column to the text inside `around`.
    pub(super) fn insets(&self, around: &[Around], window: &Window, cx: &App) -> (Pixels, Pixels) {
        let callout = self.measures_of_text(cx).callout_inset();
        let quote = quote_inset(window, cx);
        around
            .iter()
            .fold((px(0.), px(0.)), |(left, right), item| match item {
                Around::Callout(_) => (left + callout, right + callout),
                Around::Quote => (left + quote, right),
            })
    }

    /// Lines of a page that are cut by its edge look like a mistake. Where nothing is cut there is
    /// no fade.
    pub(super) fn fades(&self, paper: Hsla, is_cut: [bool; 2]) -> impl Iterator<Item = Div> {
        let clear = paper.opacity(0.);
        let fade = |angle: f32| {
            let from = linear_color_stop(paper, 0.);
            let to = linear_color_stop(clear, 1.);
            div()
                .absolute()
                .left_0()
                .w_full()
                .h(FADE)
                .bg(linear_gradient(angle, from, to))
        };
        let fades = [fade(180.).top_0(), fade(0.).bottom_0()];
        let fades = fades.into_iter().zip(is_cut);
        fades.filter_map(|(fade, is_cut)| is_cut.then_some(fade))
    }

    /// Room before the moving line, the grounds of its boxes, and where the next excerpt starts.
    pub(super) fn band(
        &self,
        around: &[Around],
        below: &[&Piece],
        height: Pixels,
        formula: bool,
        window: &Window,
        cx: &App,
    ) -> (Pixels, Option<Div>, Pixels) {
        let measures = self.measures_of_text(cx);
        let callout_inset = measures.callout_inset();
        let quote = quote_inset(window, cx);
        let (mut left, mut right) = (px(0.), px(0.));
        let mut callouts = Vec::new();
        for item in around {
            match item {
                Around::Callout(kind) => {
                    callouts.push((callouts.len(), kind, left, right));
                    left += callout_inset;
                    right += callout_inset;
                }
                Around::Quote => left += quote,
            }
        }
        if callouts.is_empty() {
            let (above, under) = if formula {
                measures.beside_formula()
            } else {
                Default::default()
            };
            return (measures.between_paragraphs() + above, None, height + under);
        };
        // Each box holds the line, or what it holds of the inner one, over its own edge.
        let goes_on = below.first().map_or(0, |piece| piece.excerpt.open_top);
        let mut end = height + measures.between_paragraphs();
        let mut grounds = Vec::new();
        for (level, callout, left, right) in callouts.into_iter().rev() {
            let is_closed = level >= goes_on;
            if is_closed {
                end += measures.callout_edge();
            }
            let ground = div()
                .debug_selector(move || format!("within-reach-box-{level}"))
                .absolute()
                .top_0()
                .left(left)
                .right(right)
                .h(end)
                .bg(callout_fill(callout, cx))
                .when(is_closed, |this| this.rounded_b(measures.callout_corner()));
            grounds.push(ground);
            if is_closed && level > 0 {
                end += measures.between_paragraphs();
            }
        }
        let grounds = div().h(end).children(grounds.into_iter().rev());
        (px(0.), Some(grounds), end)
    }

    pub(super) fn excerpts(
        pieces: &[&Piece],
        under: Pixels,
        column: TextColumn,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        div()
            .w(column.width)
            .flex()
            .flex_col()
            .pb(under)
            .children(pieces.iter().filter_map(|piece| {
                let body = piece.body.get()?.as_ref()?;
                let start = piece.range.start;
                Some(
                    body.draw(column.width, window, cx)
                        .debug_selector(move || format!("within-reach-piece-{start}"))
                        .flex_none()
                        .opacity(piece.excerpt.opacity()),
                )
            }))
    }

    // --- A formula that may be broken ---

    pub(super) fn formula(&self, typeset: &Typeset, width: Pixels, cx: &App) -> DrawnFormula {
        let em = self.column.formula_em(cx);
        let is_whole = typeset.broken.is_none() || em * typeset.whole.width <= width;
        let rows = match &typeset.broken {
            Some([first, second]) if !is_whole => vec![(first, 0.), (second, INDENT)],
            _ => vec![(&typeset.whole, 0.)],
        };
        let widest = rows
            .iter()
            .map(|(row, indent)| row.width + indent)
            .fold(0.1, f32::max);
        let em = em.min(width / widest);
        // As in the note, a short formula stands in the middle.
        let left = if is_whole {
            ((width - em * widest) / 2.).max(px(0.)).round()
        } else {
            px(0.)
        };
        let mut top = px(0.);
        let mut places = Vec::new();
        for (row, indent) in rows {
            places.push(RowPlace {
                left: left + em * indent,
                top,
                row: row.clone(),
            });
            top += em * (row.height + BETWEEN_ROWS);
        }
        let height = top - em * BETWEEN_ROWS;
        let first_row = places.first().map_or(height, |place| em * place.row.height);
        let element = div()
            .relative()
            .w(width)
            .h(height)
            .children(places.iter().map(|place| {
                let row = self.row(&place.row, em, em, 1.);
                row.left(place.left).top(place.top)
            }))
            .into_any_element();
        DrawnFormula {
            element,
            places,
            em,
            left,
            first_row,
            height,
        }
    }

    /// A row with `em`, whose pictures are made for `made_for`: while it changes its size they are
    /// not made anew for each frame. Its parts have as much of their colours as `hue` says.
    pub(super) fn row(&self, row: &Row, em: Pixels, made_for: Pixels, hue: f32) -> Div {
        let (width, height) = (em * row.width, em * row.height);
        let made = size(made_for * row.width, made_for * row.height);
        let scale = em / made_for;
        div()
            .absolute()
            .w(width)
            .h(height)
            .children(row.drawings.iter().map(|(drawing, part)| {
                let color = self.colors.part(*part).opacity(hue);
                svg()
                    .data(drawing)
                    .absolute()
                    .left((width - made.width) / 2.)
                    .top((height - made.height) / 2.)
                    .w(made.width)
                    .h(made.height)
                    .when((scale - 1.).abs() > 1e-3, |this| {
                        this.with_transformation(Transformation::scale(size(scale, scale)))
                    })
                    .text_color(self.colors.text.blend(color))
            }))
    }
}
