//! The place in the formula book, with a name at each part of its formula.

use std::{rc::Rc, time::Instant};

use gpui::{
    AnyElement, App, ImageSource, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, Styled as _, StyledImage as _, Window, div, img, px,
};
use markdown_live_preview::paint_figure;

use super::{Area, EDGE, Laid, Scene, height_of, width_of};
use crate::reach::{
    pages::{BookPage, Line},
    typeset::Typeset,
    within::Scrolled,
};

/// What a part of a formula is called, beside the text, and its bracket.
const NAME_SIZE: f32 = 0.76;
const NAME_LINE: f32 = 1.25;
const BRACKET: Pixels = px(5.);
const TO_BRACKET: Pixels = px(5.);
const TO_NAME: Pixels = px(4.);
const BETWEEN_NAMES: Pixels = px(14.);

struct NamedSpan {
    part: usize,
    row: usize,
    is_over: bool,
    left: Pixels,
    right: Pixels,
}

impl Scene {
    /// And how far it can be scrolled now.
    pub(super) fn book(
        &self,
        book: &BookPage,
        picture: Option<ImageSource>,
        area: Area,
        mut scrolled: Scrolled,
        now: Instant,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, Scrolled) {
        let measures = self.measures;
        let column = self.in_width(measures.page_width);
        let of_place = book.callout.as_ref();
        let inset = self.inset(of_place, cx);
        let place_width = column.width - inset * 2.;
        let (place, over) = match (picture, &book.place) {
            (Some(picture), _) => (self.picture(picture, place_width, window, cx), px(0.)),
            (None, Line::Formula(typeset)) => {
                self.named_formula(book, typeset, place_width, window, cx)
            }
            (None, Line::Piece(piece)) => {
                let ink = self.ink(self.colors.text);
                let column = self.in_width(place_width);
                let drawn = |window: &Window, cx: &App| piece.render(column, ink, window, cx);
                let height = height_of(drawn(window, cx), place_width, window, cx);
                let laid = Laid {
                    element: drawn(window, cx),
                    height,
                };
                (laid, px(0.))
            }
        };
        // With little room the page begins with the name of the place.
        let above = book.above.iter();
        let above = above.filter(|piece| piece.is_lit || !measures.is_narrow);
        let above = above.collect::<Vec<_>>();
        let below = book.below.iter().collect::<Vec<_>>();
        let gap = column.text_size(cx) * if over > px(0.) { 0.5 } else { 0.8 };
        let draw_above = |window: &Window, cx: &App| {
            self.stack(&above, (None, of_place), gap, column, window, cx)
                .into_any_element()
        };
        let draw_below = |window: &Window, cx: &App| {
            self.stack(&below, (of_place, None), px(0.), column, window, cx)
                .into_any_element()
        };
        let above_height = height_of(draw_above(window, cx), column.width, window, cx);
        // It is only needed to know where the page ends, and stays the same.
        let below_height = match scrolled.below {
            Some((width, height)) if width == column.width => height,
            _ => height_of(draw_below(window, cx), column.width, window, cx),
        };
        scrolled.below = Some((column.width, below_height));
        let (band, under) = self.band(of_place, &below, place.height, cx);

        let page = area.size.height;
        let top = if measures.is_narrow {
            let first_gap = column.text_size(cx) * 1.4;
            if above_height + place.height < measures.page.height * 0.6 {
                above_height - first_gap + area.line
            } else {
                area.line + EDGE
            }
        } else {
            // The same formula at the same height, but never at the very edge, where neither its
            // name nor what comes after it could be read.
            let highest = (above_height + EDGE).min(page * 0.4) + over;
            let lowest = (page * 0.55).max(highest);
            area.line.clamp(highest, lowest) - over
        };
        let top = top.round();
        let first = f32::from(top - above_height - EDGE).min(0.);
        let last = f32::from(top + under + below_height + EDGE - page).max(0.);
        scrolled.limits = (first, last);
        scrolled.start = 0.;
        let at = scrolled.at(now);
        let top = top - px(at);
        let left = area.left;
        let whence = div()
            .absolute()
            .right(area.size.width - left - measures.page_width)
            .top(top)
            .child(self.whence(book.whence.clone(), cx));
        let drawn = div()
            .size_full()
            .relative()
            .bg(self.colors.paper)
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(top - above_height)
                    .child(draw_above(window, cx)),
            )
            .children(band.map(|band| band.absolute().left(left).top(top).w(column.width)))
            .child(
                div()
                    .absolute()
                    .left(left + inset)
                    .top(top)
                    .w(place_width)
                    .child(place.element),
            )
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(top + under)
                    .child(draw_below(window, cx)),
            )
            .children(self.fades(self.colors.paper, [at > first, at < last]))
            .child(whence)
            .into_any_element();
        (drawn, scrolled)
    }

    /// The formula that the book keeps as a picture, as large as the page would have it.
    fn picture(
        &self,
        source: ImageSource,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Laid {
        let drawn = || {
            let picture = img(source.clone())
                .id("within-reach-book-picture")
                .paint_as(Rc::new(paint_figure))
                .max_w(width);
            div()
                .debug_selector(|| "within-reach-book-picture".into())
                .w(width)
                .child(picture)
        };
        let height = height_of(drawn().into_any_element(), width, window, cx);
        Laid {
            element: drawn().into_any_element(),
            height,
        }
    }

    /// The formula of the book with a bracket for each of its parts, and what that is called. And
    /// how far under the top of it the formula itself begins.
    fn named_formula(
        &self,
        book: &BookPage,
        typeset: &Typeset,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> (Laid, Pixels) {
        let formula = self.formula(typeset, width, cx);
        // In the book it stands at the left, where the names have room.
        let shift = formula.left;
        let text_size = self.column.text_size(cx) * NAME_SIZE;
        let name_height = (text_size * NAME_LINE).round();
        let mut named = Vec::new();
        for (index, place) in formula.places.iter().enumerate() {
            for span in &place.row.spans {
                let left = place.left - shift + formula.em * span.left;
                named.push(NamedSpan {
                    part: span.part,
                    row: index,
                    is_over: span.is_before,
                    left,
                    right: left + formula.em * (span.right - span.left),
                });
            }
        }
        // Names that do not fit beside each other go under each other.
        let mut ends: [Vec<Pixels>; 2] = Default::default();
        let mut names = Vec::new();
        for span in named {
            let Some(text) = book.parts.get(span.part) else {
                continue;
            };
            let color = self.colors.part(Some(span.part));
            let drawn = |window: &Window, cx: &App| {
                self.small(text, text_size, NAME_LINE, color, window, cx)
                    .whitespace_nowrap()
            };
            let name_width = width_of(drawn(window, cx).into_any_element(), window, cx);
            let left = span.left.min(width - name_width).max(px(0.));
            let ends = &mut ends[usize::from(span.is_over)];
            let level = ends
                .iter()
                .position(|end| *end + BETWEEN_NAMES <= left)
                .unwrap_or(ends.len());
            if level == ends.len() {
                ends.push(px(0.));
            }
            ends[level] = left + name_width;
            names.push((span, left, level, drawn(window, cx)));
        }
        let around = |levels: usize| {
            if levels == 0 {
                px(0.)
            } else {
                TO_BRACKET + BRACKET + TO_NAME + name_height * levels as f32
            }
        };
        let (under, over) = (around(ends[0].len()), around(ends[1].len()));
        let height = over + formula.height + under;
        let mut all = div().relative().w(width).h(height).child(
            div()
                .absolute()
                .left(-shift)
                .top(over)
                .child(formula.element),
        );
        for (span, left, level, name) in names {
            let level = name_height * level as f32;
            let color = self.colors.part(Some(span.part));
            let row_end = formula
                .places
                .get(span.row)
                .map_or(formula.height, |place| {
                    place.top + formula.em * place.row.height
                });
            let bracket = div()
                .absolute()
                .left(span.left)
                .w(span.right - span.left)
                .h(BRACKET)
                .border_color(color.opacity(0.7))
                .border_l_1()
                .border_r_1();
            let name = div().absolute().left(left).child(name);
            all = if span.is_over {
                let bracket_top = over - TO_BRACKET - BRACKET;
                all.child(bracket.top(bracket_top).border_t_1())
                    .child(name.top(bracket_top - TO_NAME - name_height - level))
            } else {
                let bracket_top = over + row_end + TO_BRACKET;
                all.child(bracket.top(bracket_top).border_b_1())
                    .child(name.top(bracket_top + BRACKET + TO_NAME + level))
            };
        }
        let laid = Laid {
            element: all.into_any_element(),
            height,
        };
        (laid, over)
    }
}
