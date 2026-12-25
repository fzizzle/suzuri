//! The line that asks how long an exam is.

use editor::{Editor, EditorEvent, actions::SelectAll};
use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, FontStyle, Render,
    Subscription, TextStyleRefinement, Window,
};
use markdown_live_preview::text_font;
use ui::prelude::*;
use workspace::ModalView;

use crate::{
    paint::{background, line_of_keys},
    time::{Length, next_in_words, read_length},
};

pub(crate) const PROMPT: &str = "suzuri-exam-prompt";

pub(crate) struct Prompt {
    note: Entity<Editor>,
    input: Entity<Editor>,
    begin: Box<dyn Fn(u32, &mut Window, &mut App)>,
    _subscription: Subscription,
}

impl Prompt {
    pub(crate) fn new(
        note: Entity<Editor>,
        proposal: &str,
        begin: impl Fn(u32, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = Editor::single_line(window, cx);
            input.set_text(proposal, window, cx);
            input.select_all(&SelectAll, window, cx);
            input
        });
        let subscription = cx.subscribe(&input, |_, _, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                cx.notify();
            }
        });
        Self {
            note,
            input,
            begin: Box::new(begin),
            _subscription: subscription,
        }
    }

    fn length(&self, cx: &App) -> Length {
        read_length(&self.input.read(cx).text(cx))
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Length::Minutes(minutes) = self.length(cx) {
            cx.emit(DismissEvent);
            (self.begin)(minutes, window, cx);
        }
    }

    fn cancel(&mut self, _: &menu::Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for Prompt {}

impl ModalView for Prompt {}

impl Focusable for Prompt {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for Prompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (font, font_size) = text_font(&self.note, cx);
        self.input.update(cx, |input, _| {
            input.set_text_style_refinement(TextStyleRefinement {
                font_family: Some(font.family.clone()),
                font_features: Some(font.features.clone()),
                font_fallbacks: font.fallbacks.clone(),
                font_weight: Some(font.weight),
                font_style: Some(FontStyle::Italic),
                font_size: Some((font_size * 1.3).into()),
                line_height: Some((font_size * 1.8).into()),
                ..TextStyleRefinement::default()
            });
        });
        let answer = match self.length(cx) {
            Length::Minutes(minutes) => format!(
                "{} **Enter** begins it, **Esc** gives the page back.",
                next_in_words(minutes)
            ),
            Length::TooShortOrLong => {
                "An exam here takes from five minutes to five hours.".to_string()
            }
            Length::Unclear => "How long is it? One hour, or 90 minutes.".to_string(),
        };
        v_flex()
            .debug_selector(|| PROMPT.into())
            .occlude()
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .w(rems(34.))
            .px_5()
            .py_4()
            .gap_1()
            .bg(background(cx))
            .border_1()
            .border_color(cx.theme().colors().border)
            .rounded_lg()
            .font(font)
            .text_size(font_size)
            .child(self.input.clone())
            .child(line_of_keys(&answer, cx))
    }
}
