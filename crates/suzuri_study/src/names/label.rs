//! Typesetting, building, and measuring sign name labels.

use gpui::{
    App, AvailableSpace, Div, Font, Hsla, IntoElement as _, ParentElement as _, Pixels,
    Styled as _, Window, div, prelude::FluentBuilder as _, size,
};
use markdown_live_preview::{FormulaText, TextColumn, TextPart};

use crate::Name;

/// The words of one line of the list, typeset.
pub(crate) struct Words {
    pub(super) means: Option<FormulaText>,
    pub(super) sub: Option<FormulaText>,
    value: Option<FormulaText>,
    /// The agent said it, and not the note.
    pub(crate) is_agents: bool,
}

impl Words {
    pub(crate) fn new(name: &Name, parts: impl Fn(&str) -> Vec<TextPart>) -> Self {
        let text = |words: &str| (!words.is_empty()).then(|| FormulaText::new(&parts(words)));
        Self {
            means: text(&name.means),
            sub: name.sub.as_deref().and_then(text),
            value: name.value.as_deref().and_then(text),
            is_agents: name.is_agents,
        }
    }

    pub(crate) fn texts(&self) -> impl Iterator<Item = &FormulaText> {
        [&self.means, &self.sub, &self.value].into_iter().flatten()
    }
}

/// What a label is drawn with.
#[derive(Clone, Copy)]
pub(super) struct Look<'a> {
    pub(super) font: &'a Font,
    pub(super) size: Pixels,
    pub(super) column: TextColumn,
    pub(super) ink: Hsla,
    pub(super) quiet: Hsla,
}

/// The element of one label, `width` wide if that is given, with its value directly under its words.
pub(super) fn label(
    words: &Words,
    look: Look,
    width: Option<Pixels>,
    window: &Window,
    cx: &App,
) -> Div {
    let Look {
        font,
        size,
        column,
        ink,
        quiet,
    } = look;
    let slanted = words.is_agents.then(|| font.clone().italic());
    let font = slanted.as_ref().unwrap_or(font);
    let text = |words: &FormulaText, size: Pixels, color: Hsla| {
        div()
            .when_some(slanted.clone(), |text, slanted| text.font(slanted))
            .text_size(size)
            .line_height(size * 1.27)
            .child(words.render_centred(column, font, size, color, size * 0.27, window, cx))
    };
    let head = div()
        .flex()
        .flex_col()
        .children(words.means.as_ref().map(|means| text(means, size, ink)))
        .children(words.sub.as_ref().map(|sub| text(sub, size * 0.86, quiet)));
    div()
        .flex()
        .flex_col()
        .when_some(width, |label, width| label.w(width))
        .child(head)
        .children(words.value.as_ref().map(|value| {
            // As tall as a line also when it is a formula, or the values of two equally
            // long names would not stand at one height.
            text(value, size, quiet)
                .mt(size * 0.15)
                .line_height(size * 1.8)
                .min_h(size * 1.8)
                .flex()
                .flex_col()
                .justify_center()
        }))
}

/// The element of one label in a single line.
pub(super) fn flat_label(
    words: &Words,
    look: Look,
    has_value: bool,
    window: &Window,
    cx: &App,
) -> Div {
    let slanted = words.is_agents.then(|| look.font.clone().italic());
    let font = slanted.as_ref().unwrap_or(look.font);
    let size = look.size;
    let text = |words: &FormulaText, color: Hsla| {
        let words = words.render_centred(look.column, font, size, color, size * 0.27, window, cx);
        div().flex_none().child(words)
    };
    let value = words.value.as_ref().filter(|_| has_value);
    div()
        .flex()
        .justify_center()
        .gap(size * 0.5)
        .whitespace_nowrap()
        .when_some(slanted.clone(), |label, slanted| label.font(slanted))
        .text_size(size)
        .line_height(size * 1.27)
        .children(
            words
                .means
                .as_ref()
                .or(words.sub.as_ref())
                .map(|words| text(words, look.ink)),
        )
        .children(value.map(|value| text(value, look.quiet)))
}

/// What a figure says of the thing that is meant: its value, and of a term also what it means.
pub(crate) fn said(
    words: &Words,
    is_term: bool,
    font: &Font,
    size: Pixels,
    column: TextColumn,
    color: Hsla,
    window: &Window,
    cx: &App,
) -> Option<Div> {
    let means = words.means.as_ref().filter(|_| is_term);
    let texts = means.into_iter().chain(&words.value).collect::<Vec<_>>();
    if texts.is_empty() {
        return None;
    }
    let comma = (texts.len() > 1).then(|| div().pr(size * 0.3).child(","));
    let mut texts = texts.into_iter().map(|text| {
        div().child(text.render_centred(column, font, size, color, size * 0.27, window, cx))
    });
    Some(
        div()
            .flex()
            .whitespace_nowrap()
            .font(font.clone())
            .text_size(size)
            .line_height(size * 1.27)
            .text_color(color)
            .children(texts.next())
            .children(comma)
            .children(texts),
    )
}

pub(crate) fn measure(
    element: Div,
    width: Option<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Size<Pixels> {
    let width = width.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite);
    element
        .into_any_element()
        .layout_as_root(size(width, AvailableSpace::MinContent), window, cx)
}
