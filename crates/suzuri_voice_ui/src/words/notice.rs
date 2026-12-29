//! A notice strip at the foot of the page and its clickable actions.

use std::time::Instant;

use editor::{Editor, TextOverlayContext};
use gpui::{
    AnyElement, App, AvailableSpace, Div, Entity, FocusHandle, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Pixels, Role, ScrollHandle, Stateful,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, accesskit, div,
    prelude::FluentBuilder as _, px,
};
use markdown_live_preview::text_column;
use ui::{ActiveTheme as _, h_flex, v_flex};
use util::ResultExt as _;

use super::{
    ABOVE_ACTIONS, ABOVE_CONTENT, AROUND_CHOSEN, BELOW_CONTENT, BETWEEN_ACTIONS, Fade, NOTICE,
    RULE, SAID_LINE, SAID_SIZE, SENTENCE_LINE, SENTENCE_SIZE, hidden_by, strip,
};
use crate::{
    TalkView,
    sentences::{NoticeAction, StripNotice},
    strip_keys::StripKeys,
};

/// A notice with what drawing it needs.
pub(crate) struct NoticeStrip {
    pub(crate) scroll: Option<ScrollHandle>,
    pub(crate) notice: StripNotice,
    pub(crate) fade: Fade,
}

impl NoticeStrip {
    pub(crate) fn draw(
        &self,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        now: Instant,
        voice_color: Option<Hsla>,
        keys: &StripKeys,
        view: &WeakEntity<TalkView>,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, Pixels) {
        let column = text_column(page, note, window, cx);
        let content = |window: &Window, cx: &App| {
            let height = page.text_bounds.size.height;
            let most_height = if self.scroll.is_some() {
                height / 2. - hidden_by(px(0.))
            } else {
                height - ABOVE_CONTENT - BELOW_CONTENT - RULE
            };
            let content = self.content(column.width, keys, view, window, cx);
            content.max_h(most_height.max(px(0.))).into_any_element()
        };
        let height = div()
            .font(column.font(cx))
            .child(content(window, cx))
            .into_any_element()
            .layout_as_root(AvailableSpace::min_size(), window, cx)
            .height;
        // How far a download is would be read out ten times a second.
        let texts = [
            (
                "sentence",
                self.notice.sentence.clone(),
                accesskit::Live::Polite,
            ),
            (
                "detail",
                self.notice.detail.clone().unwrap_or_default(),
                accesskit::Live::Off,
            ),
        ];
        let shown = self.fade.shown(now, cx);
        let done = self.notice.progress.zip(voice_color);
        let content = content(window, cx);
        let name = if self.scroll.is_some() {
            "unsent-strip"
        } else {
            NOTICE
        };
        let strip = strip(name, texts, page, column, shown, done, content, cx);
        (strip.into_any_element(), hidden_by(height))
    }

    fn content(
        &self,
        width: Pixels,
        keys: &StripKeys,
        view: &WeakEntity<TalkView>,
        window: &Window,
        cx: &App,
    ) -> Div {
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        let colors = cx.theme().colors();
        let detail = self.notice.detail.clone();
        let sentence = div()
            .text_size(font_size * SENTENCE_SIZE)
            .line_height(font_size * SENTENCE_LINE)
            .text_color(colors.text)
            .child(self.notice.sentence.clone());
        if let Some(scroll) = &self.scroll {
            let focus = keys.handle(Some(NoticeAction::Copy), window);
            return v_flex()
                .w(width)
                .child(
                    h_flex()
                        .flex_none()
                        .justify_between()
                        .gap_x(BETWEEN_ACTIONS)
                        .child(sentence.min_w_0().flex_1().whitespace_normal())
                        .child(draw_action(NoticeAction::Copy, focus, view, window, cx)),
                )
                .child(
                    div()
                        .id("unsent")
                        .mt(ABOVE_ACTIONS)
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .debug_selector(|| "unsent-text".into())
                                .text_size(font_size * SAID_SIZE)
                                .line_height(font_size * SAID_LINE)
                                .text_color(colors.text_muted)
                                .children(detail),
                        ),
                );
        }
        // Beside a size there is room for the one thing to do.
        let has_own_row = self.notice.progress.is_none();
        let below = (detail.is_some() || !self.notice.actions.is_empty()).then(|| {
            h_flex()
                .flex_wrap()
                .items_baseline()
                .mt(ABOVE_ACTIONS)
                .gap_x(BETWEEN_ACTIONS)
                .text_size(font_size * SAID_SIZE)
                .line_height(font_size * SAID_LINE)
                .children(detail.map(|detail| {
                    div()
                        .when(has_own_row, |this| this.w_full())
                        .text_color(colors.text_muted)
                        .child(detail)
                }))
                .children(self.notice.actions.iter().map(|action| {
                    let focus = keys.handle(Some(*action), window);
                    draw_action(*action, focus, view, window, cx)
                }))
        });
        v_flex()
            // What is chosen has a border around it.
            .w(width + AROUND_CHOSEN)
            .ml(-AROUND_CHOSEN)
            .pl(AROUND_CHOSEN)
            .overflow_hidden()
            .child(sentence)
            .children(below)
    }
}

/// `focus` is there only while the strip has the keyboard, because a click would
/// take it from the note otherwise.
fn draw_action(
    action: NoticeAction,
    focus: Option<&FocusHandle>,
    view: &WeakEntity<TalkView>,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let view = view.clone();
    let colors = cx.theme().colors();
    let color = colors.text_accent;
    let is_chosen = focus.is_some_and(|focus| focus.is_focused(window));
    div()
        .id(action.label())
        .debug_selector(|| action.label().into())
        .role(Role::Button)
        .aria_label(action.label())
        .when_some(focus, |this, focus| this.track_focus(focus))
        .relative()
        .flex_none()
        .cursor_pointer()
        .text_color(color)
        .underline()
        .text_decoration_color(color.opacity(0.45))
        .hover(|style| style.underline().text_decoration_color(color))
        .on_click(move |_, window, cx| {
            view.update(cx, |view, cx| view.press(action, window, cx))
                .log_err();
        })
        .child(action.label())
        .when(is_chosen, |this| {
            this.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(-AROUND_CHOSEN)
                    .right(-AROUND_CHOSEN)
                    .rounded_sm()
                    .border_2()
                    .border_color(colors.border_focused),
            )
        })
}
