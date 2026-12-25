//! The question of a line, beside it in the margin or at the foot of a page without one.

use gpui::{
    AnyElement, App, Bounds, InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels,
    Styled as _, Window, div, point, px, size,
};
use ui::prelude::FluentBuilder as _;

use super::{EDGE, Scene, UNDER_LINE, height_of};
use crate::reach::{moving::soft, within::Question};

/// Beside the text, as what a line leans on.
const LEAST_ROOM: Pixels = px(170.);
const WIDEST_QUESTION: Pixels = px(236.);
const TO_QUESTION: Pixels = px(34.);
const QUESTION_SIZE: f32 = 0.8;
const QUESTION_LINE: f32 = 1.42;
/// It comes down from so far.
const COMES_FROM: Pixels = px(64.);

impl Scene {
    /// And where it is.
    pub(super) fn question(
        &self,
        question: &Question,
        line: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, Bounds<Pixels>) {
        let page = self.measures.page;
        let share = self.shares.question;
        let away = 1. - soft(share);
        let text_right = self.column.left + self.column.width;
        let left = text_right.max(line.right()) + TO_QUESTION;
        let room = page.width - left - EDGE;
        let all = div()
            .debug_selector(|| "within-reach-question".into())
            .absolute();
        if room < LEAST_ROOM {
            // At the foot, or at the top if the line is there itself.
            let width = self.column.width.min(page.width - self.column.left - EDGE);
            let text = self.question_text(question, width, window, cx);
            let height = height_of(text, width, window, cx) + EDGE + UNDER_LINE;
            let is_at_foot = line.bottom() + EDGE < page.height - height;
            let hidden = (height + px(8.)) * away;
            let top = if is_at_foot {
                page.height - height + hidden
            } else {
                -hidden
            };
            let card = all
                .left_0()
                .top(top)
                .w_full()
                .h(height)
                .bg(self.colors.paper)
                .border_color(self.colors.border)
                .map(|this| match is_at_foot {
                    true => this.border_t_1(),
                    false => this.border_b_1(),
                })
                .pt(EDGE)
                .pl(self.column.left)
                .child(self.question_text(question, width, window, cx));
            let place = Bounds::new(point(px(0.), top), size(page.width, height));
            return (card.into_any_element(), place);
        }
        let width = room.min(WIDEST_QUESTION);
        let text = self.question_text(question, width, window, cx);
        let height = height_of(text, width, window, cx);
        let top = line
            .top()
            .min(page.height - height - EDGE)
            .max(EDGE * 2.)
            .round();
        let place = Bounds::new(point(left, top), size(width, height));
        let top = top - COMES_FROM * away;
        // It comes from further up in the note.
        let rope = div()
            .absolute()
            .left_0()
            .top_0()
            .w(px(1.))
            .h((top - px(8.)).max(px(0.)))
            .bg(self.colors.muted.opacity(0.6))
            .opacity((share * 3.).min(1.));
        let card = all
            .left(left)
            .top_0()
            .w(width)
            .h(place.bottom())
            .child(rope)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(top)
                    .opacity((soft(share) * 1.2 - 0.1).clamp(0., 1.))
                    .child(self.question_text(question, width, window, cx)),
            );
        (card.into_any_element(), place)
    }

    fn question_text(
        &self,
        question: &Question,
        width: Pixels,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let text_size = self.column.text_size(cx) * QUESTION_SIZE;
        let color = self.colors.text;
        div()
            .w(width)
            .child(self.small(&question.text, text_size, QUESTION_LINE, color, window, cx))
            .child(
                div()
                    .mt(px(8.))
                    .child(self.whence("the question, above".into(), cx)),
            )
            .into_any_element()
    }
}
