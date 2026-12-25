//! The numbers of display formulas. On a line of its own a formula stands in the middle of the
//! column, as it would without a number, and the number at the right edge of the column.

use gpui::{Div, Hsla, Size, svg};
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
                    .top_0()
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

/// The width of a formula, of the space before its number and of the number.
pub(crate) fn least_width_em(width_em: f32, numbers: NumbersPlace) -> f32 {
    // Both parts have a margin, which is a part of the space.
    let gap = (NUMBER_GAP_EM - 2. * EDGE_EM) as f32;
    width_em + gap + numbers.right_em - numbers.left_em
}

/// [`FormulaDrawing::available`], for what has only the measures of a formula.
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

impl FormulaDrawing {
    /// How wide the formula alone can be in a column that has `available` for one without a number.
    pub(crate) fn available(&self, column: Pixels, available: Pixels) -> Pixels {
        room_for_formula(self.width_em, self.numbers, column, available)
    }

    /// The formula in this size, and its numbers.
    pub(crate) fn in_column(
        &self,
        size: Size<Pixels>,
        column: Pixels,
        color: Hsla,
        selector: impl FnOnce() -> String + 'static,
    ) -> (AnyElement, Option<NumbersAtEdge>) {
        let em = |length: f32| size.width * (length / self.width_em);
        let picture = |width_em| {
            let picture = svg().data(&self.svg).text_color(color);
            picture.h(size.height).w(em(width_em))
        };
        let Some(place) = self.numbers else {
            let formula = picture(self.width_em).debug_selector(selector);
            return (formula.into_any_element(), None);
        };
        let part = |left_em: f32, right_em: f32| {
            let picture = picture(place.right_em).absolute().top_0();
            div()
                .relative()
                .overflow_hidden()
                .h(size.height)
                .w(em(right_em - left_em))
                .child(picture.left(-em(left_em)))
        };
        let in_the_middle = (column - size.width) / 2.;
        let formula_left = formula_left(column, size.width, self.width_em, place);
        let left = column - em(place.right_em - place.left_em) - formula_left;
        let numbers = NumbersAtEdge {
            place,
            left,
            left_em: left / em(1.),
            shift: in_the_middle - formula_left,
            drawing: part(place.left_em, place.right_em),
        };
        let formula = part(0., self.width_em).debug_selector(selector);
        (formula.into_any_element(), Some(numbers))
    }
}
