//! The numbers of display formulas. On a line of its own a formula stands in the middle of the
//! column, as it would without a number, and the number at the right edge of the column.

use gpui::{Div, Hsla, Size, px};
use math_render::{EDGE_EM, NUMBER_GAP_EM, NumbersPlace};
use ui::prelude::*;

use crate::still_page::FormulaDrawing;

/// The numbers of a formula, drawn apart from it.
pub(crate) struct NumbersAtEdge {
    place: NumbersPlace,
    /// From the left of the formula, in pixels and in em.
    left: Pixels,
    left_em: f32,
    /// How far the formula leaves the middle to make room.
    shift: Pixels,
    /// How far they go down to stand on the line of a larger formula.
    top: Pixels,
    drawing: Div,
}

impl NumbersAtEdge {
    /// `formula` with its numbers, for a box that puts it in the middle of the column. It has the
    /// size of the formula, so that it gets the same place.
    pub(crate) fn around(self, formula: AnyElement) -> AnyElement {
        div()
            .relative()
            .flex_none()
            .mr(self.shift * 2.)
            .child(formula)
            .child(
                self.drawing
                    .debug_selector(|| "mdlp-math-number".into())
                    .absolute()
                    .top(self.top)
                    .left(self.left),
            )
            .into_any_element()
    }

    /// Takes a place on the page to that in the picture, both in em from the left of the formula.
    pub(crate) fn in_picture(&self) -> impl Fn(f32) -> f32 + use<> {
        let (at_edge, in_picture) = (self.left_em, self.place.left_em);
        move |x| {
            if x < at_edge {
                x.min(in_picture - NUMBER_GAP_EM as f32 / 2.)
            } else {
                x - at_edge + in_picture
            }
        }
    }
}

/// How much of a column the numbers of a formula take, and the space before them, in em of the
/// other formulas.
pub(crate) fn room_em(numbers: NumbersPlace) -> f32 {
    // Both parts have a margin, which is a part of the space.
    let gap = (NUMBER_GAP_EM - 2. * EDGE_EM) as f32;
    gap + numbers.right_em - numbers.left_em
}

/// The width of a formula, of the space before its number and of the number.
pub(crate) fn least_width_em(width_em: f32, numbers: NumbersPlace) -> f32 {
    width_em + room_em(numbers)
}

/// How wide a formula alone can be in a column that has `available` for one without a number.
/// `width_em` is in em of the other formulas, also if it is drawn larger than those.
pub(crate) fn room_for_formula(
    width_em: f32,
    numbers: Option<NumbersPlace>,
    column: Pixels,
    available: Pixels,
) -> Pixels {
    numbers.map_or(available, |numbers| {
        column * (width_em / least_width_em(width_em, numbers))
    })
}

/// Where the left of a formula with a number is in its column, when it is drawn `width` wide.
pub(crate) fn formula_left(
    column: Pixels,
    width: Pixels,
    width_em: f32,
    numbers: NumbersPlace,
) -> Pixels {
    let em = width / width_em;
    ((column - width) / 2.).min(column - em * least_width_em(width_em, numbers))
}

/// Where a formula stands in its column.
#[derive(Clone, Copy)]
pub(crate) struct Stand {
    /// In the middle if `None`.
    pub(crate) left: Option<Pixels>,
    /// How much larger it is than other formulas. Its numbers are as large as any.
    pub(crate) scale: f32,
}

impl Stand {
    pub(crate) const MIDDLE: Self = Self {
        left: None,
        scale: 1.,
    };
}

impl FormulaDrawing {
    /// The formula in this size, and its numbers.
    pub(crate) fn in_column(
        &self,
        size: Size<Pixels>,
        column: Pixels,
        stand: Stand,
        color: Hsla,
        selector: impl FnOnce() -> String + 'static,
        cx: &App,
    ) -> (AnyElement, Option<NumbersAtEdge>) {
        let em = |length: f32| size.width * (length / self.width_em);
        let picture = |width_em, scale| {
            let picture = self.ink.element(color, cx);
            picture.h(size.height / scale).w(em(width_em) / scale)
        };
        let Some(place) = self.numbers else {
            let formula = picture(self.width_em, 1.).debug_selector(selector);
            return (formula.into_any_element(), None);
        };
        let part = |left_em: f32, right_em: f32, scale: f32| {
            let picture = picture(place.right_em, scale).absolute().top_0();
            div()
                .relative()
                .overflow_hidden()
                .h(size.height / scale)
                .w(em(right_em - left_em) / scale)
                .child(picture.left(-em(left_em) / scale))
        };
        let middle = (column - size.width) / 2.;
        let formula_left = stand.left.unwrap_or_else(|| {
            // In em of the other formulas, as the numbers are.
            formula_left(column, size.width, self.width_em * stand.scale, place)
        });
        let left = column - em(place.right_em - place.left_em) / stand.scale - formula_left;
        let numbers = NumbersAtEdge {
            place,
            left,
            left_em: left / em(1.),
            shift: if stand.left.is_some() {
                px(0.)
            } else {
                middle - formula_left
            },
            top: em(place.baseline_em) * (1. - 1. / stand.scale),
            drawing: part(place.left_em, place.right_em, stand.scale),
        };
        let formula = part(0., self.width_em, 1.).debug_selector(selector);
        (formula.into_any_element(), Some(numbers))
    }
}
