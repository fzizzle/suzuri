//! An exercise on its sheet, which may be longer than the window.

use std::time::Instant;

use gpui::{
    AnyElement, App, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, div,
    img, px,
};

use super::{Area, EDGE, FADE, Scene, width_of};
use crate::reach::within::{Scrolled, Sheet};

impl Scene {
    /// And how far it can be scrolled now. A long one opens at the question of the line, whose
    /// letter or number is `question`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn sheet(
        &self,
        sheet: &Sheet,
        question: Option<&str>,
        area: Area,
        mut scrolled: Scrolled,
        now: Instant,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, Scrolled) {
        let measures = self.measures;
        let (place, picture) = (&sheet.place, &sheet.picture);
        let scale = measures.page_width / (place.right - place.left).max(1.);
        let exercise = scale * picture.end;
        let height = scale * picture.height;
        let page = area.size.height;
        let pages = (picture.pieces.first(), picture.pieces.last());
        let whence = match pages {
            (Some(first), Some(last)) if first.page != last.page => {
                format!("Exercise sheet, pages {}–{}", first.page + 1, last.page + 1)
            }
            (first, _) => {
                let first = first.map_or(0, |piece| piece.page);
                format!("Exercise sheet, page {}", first + 1)
            }
        };
        let whence = SharedString::from(whence);
        let whence_width = width_of(
            self.whence(whence.clone(), cx).into_any_element(),
            window,
            cx,
        );
        let whence_height = self.column.text_size(cx) * 0.7 * 1.4;
        // It stands beside the heading, or over it if that is too long.
        let heading_end = scale * (place.heading_right - place.left);
        let is_beside = heading_end + EDGE + whence_width < measures.page_width;
        let over = if is_beside {
            px(0.)
        } else {
            whence_height + px(6.)
        };
        let highest = if measures.is_narrow {
            area.line + over
        } else {
            EDGE + over
        };
        let too_long = f32::from(highest + exercise + FADE - page).max(0.);
        let top = if measures.is_narrow || too_long > 0. {
            highest
        } else {
            // The middle of the exercise is at the line, as long as its heading can be read.
            let middle = (area.line + area.line_height / 2.).clamp(page * 0.44, page * 0.5);
            (middle - exercise / 2.).max(highest)
        };
        let top = top.round();
        // The question stands at the height of the line.
        let at_question = question
            .and_then(|name| picture.questions.iter().find(|(other, _)| other == name))
            .map_or(0., |(_, question)| {
                f32::from(top + scale * *question - area.line)
            });
        scrolled.limits = (0., too_long);
        scrolled.start = at_question.clamp(0., too_long).round();
        let at = scrolled.at(now);
        let top = top - px(at);
        let whence_top = if is_beside {
            top + scale * picture.heading - whence_height / 2.
        } else {
            top - over
        };
        let left = area.left;
        let paper = self.colors.raised;
        let drawn = div()
            .size_full()
            .relative()
            .bg(paper)
            .children(picture.pieces.iter().map(|piece| {
                img(piece.image.clone())
                    .absolute()
                    .left(left)
                    .top(top + scale * piece.top)
                    .w(measures.page_width)
                    .h(scale * piece.height)
            }))
            // The next exercise is there, but it is not the one.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(top + exercise)
                    .w_full()
                    .h((height - exercise).max(px(0.)))
                    .bg(paper.opacity(1. - markdown_live_preview::Excerpt::DIMMED)),
            )
            .child(
                div()
                    .absolute()
                    .left(left + measures.page_width - whence_width)
                    .top(whence_top)
                    .child(self.whence(whence, cx)),
            )
            .children(self.fades(paper, [at > 0., top + height > page]))
            .into_any_element();
        (drawn, scrolled)
    }
}
