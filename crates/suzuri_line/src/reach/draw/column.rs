//! The blocks of a page under each other, in another measure than their note has, and a formula that
//! may be broken.

use gpui::{
    AnyElement, App, Div, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, Styled as _, Transformation, Window, div, linear_color_stop, linear_gradient, px, size,
    svg,
};
use markdown_live_preview::{
    TextColumn,
    reading::{CalloutLook, callout_look, measures},
};
use ui::prelude::FluentBuilder as _;

use super::{DIMMED, FADE, Scene};
use crate::reach::{
    pages::{Callout, Piece, PieceKind},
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

    /// From the edge of a callout to what is in it.
    pub(super) fn inset(&self, callout: Option<&Callout>, cx: &App) -> Pixels {
        callout.map_or(px(0.), |_| self.measures_of_text(cx).callout_inset())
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

    /// What is behind a line of a callout, and where under the top of the line the blocks after it
    /// begin.
    pub(super) fn band(
        &self,
        callout: Option<&Callout>,
        below: &[&Piece],
        height: Pixels,
        cx: &App,
    ) -> (Option<Div>, Pixels) {
        let Some(callout) = callout else {
            return (None, height);
        };
        let measures = self.measures_of_text(cx);
        let goes_on = below.first().and_then(|piece| piece.callout.as_ref()) == Some(callout);
        let height = if goes_on {
            height
        } else {
            height + under_callout(&measures)
        };
        let band = div()
            .h(height)
            .bg(callout_look(&callout.kind, cx).fill)
            .when(!goes_on, |this| this.rounded_b(measures.callout_corner()));
        (Some(band), height)
    }

    /// Blocks of a page under each other, with the space of the note between them, and each callout
    /// on its ground. `around` are the callouts that the line before them and the one after them
    /// stand in, and `under` is the space to that one.
    pub(super) fn stack(
        &self,
        pieces: &[&Piece],
        around: (Option<&Callout>, Option<&Callout>),
        under: Pixels,
        column: TextColumn,
        window: &Window,
        cx: &App,
    ) -> Div {
        let measures = self.measures_of_text(cx);
        let text_size = column.text_size(cx);
        let count = pieces.len();
        let mut stack = div().w(column.width).flex().flex_col();
        let mut first = 0;
        for group in pieces.chunk_by(|one, other| one.callout == other.callout) {
            let is_last = first + group.len() == count;
            let is_first = first == 0;
            first += group.len();
            let space_under = if is_last { under } else { px(0.) };
            let Some(callout) = group.first().and_then(|piece| piece.callout.as_ref()) else {
                stack = stack
                    .children(group.iter().map(|piece| {
                        let above = text_size * space_above(piece);
                        self.block(piece, None, column, window, cx).pt(above)
                    }))
                    .when(is_last, |this| this.pb(space_under));
                continue;
            };
            let look = callout_look(&callout.kind, cx);
            let comes_from = is_first && around.0 == Some(callout);
            let goes_on = is_last && around.1 == Some(callout);
            let inset = measures.callout_inset();
            let mut inner = column;
            inner.width = column.width - inset * 2.;
            let first_gap = group.first().map_or(0., |piece| space_above(piece));
            let ground = div()
                .flex_none()
                .px(inset)
                .bg(look.fill)
                .map(|this| match comes_from {
                    true => this,
                    false => this
                        .mt(text_size * first_gap)
                        .pt(measures.callout_edge())
                        .rounded_t(measures.callout_corner()),
                })
                .map(|this| match goes_on {
                    true => this.pb(space_under),
                    false => this
                        .pb(under_callout(&measures))
                        .rounded_b(measures.callout_corner()),
                })
                .children(group.iter().enumerate().map(|(index, piece)| {
                    let above = if index == 0 && !comes_from {
                        px(0.)
                    } else {
                        text_size * space_above(piece)
                    };
                    self.block(piece, Some(callout), inner, window, cx)
                        .pt(above)
                }));
            stack = stack
                .child(ground)
                .when(is_last && !goes_on, |this| this.pb(space_under));
        }
        stack
    }

    fn block(
        &self,
        piece: &Piece,
        callout: Option<&Callout>,
        column: TextColumn,
        window: &Window,
        cx: &App,
    ) -> Div {
        let measures = self.measures_of_text(cx);
        let title = callout.filter(|_| piece.kind == PieceKind::Title);
        let drawn = if let Some(callout) = title {
            let CalloutLook { color, icon, .. } = callout_look(&callout.kind, cx);
            let (size, gap) = (measures.callout_icon(), measures.callout_icon_to_title());
            let mut column = column;
            column.width -= size + gap;
            div()
                .flex()
                .items_start()
                .gap(gap)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(column.line_height(cx))
                        .child(icon.flex_none().size(size).text_color(color)),
                )
                .child(div().min_w_0().child(piece.piece.render(
                    column,
                    self.ink(color),
                    window,
                    cx,
                )))
                .into_any_element()
        } else {
            let ink = self.ink(self.colors.text);
            piece.piece.render(column, ink, window, cx)
        };
        let drawn = match &piece.kind {
            PieceKind::Heading(level, Some(number)) => {
                let (size, line_height) = column.heading_size(*level, cx);
                div()
                    .flex()
                    .items_start()
                    .gap(size * 0.45)
                    .child(
                        div()
                            .flex_none()
                            .font(column.font(cx))
                            .text_size(size)
                            .line_height(line_height)
                            .text_color(self.colors.muted)
                            .child(number.clone()),
                    )
                    .child(div().min_w_0().child(drawn))
                    .into_any_element()
            }
            _ => drawn,
        };
        let start = piece.range.start;
        div()
            .debug_selector(move || format!("within-reach-piece-{start}"))
            .flex_none()
            .when(!piece.is_lit, |this| this.opacity(DIMMED))
            .child(drawn)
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

/// From the last line of a callout to its edge.
fn under_callout(measures: &measures::Measures) -> Pixels {
    measures.between_paragraphs() + measures.callout_edge()
}

/// In sizes of the text.
fn space_above(piece: &Piece) -> f32 {
    match piece.kind {
        PieceKind::Heading(1 | 2, _) => 1.7,
        PieceKind::Heading(..) => 1.4,
        PieceKind::Item => 0.25,
        PieceKind::Formula | PieceKind::Title | PieceKind::Text => 1.,
    }
}
