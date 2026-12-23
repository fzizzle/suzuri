//! The words at the foot of the page: what the student said, in italics, and
//! what Claude is saying. They cover the page and move none of it.

use std::time::{Duration, Instant};

use editor::{SoftWrap, TextOverlayContext};
use gpui::{
    AnyElement, App, AvailableSpace, Div, Font, FontStyle, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Pixels, Role, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, Window, accesskit, div, linear_color_stop,
    linear_gradient, prelude::FluentBuilder as _, px, size,
};
use markdown_live_preview::{FormulaText, TextPart, display_formula, note_font, text_column};
use ui::{ActiveTheme as _, v_flex};

use crate::timings::{WORDS_APPEAR, WORDS_LEAVE};

pub(crate) const STRIP: &str = "suzuri-voice-words";
pub(crate) const SAID: &str = "suzuri-voice-said";
pub(crate) const SENTENCE: &str = "suzuri-voice-sentence";
/// All of the sentence, also what is scrolled out of sight.
const SENTENCE_TEXT: &str = "suzuri-voice-sentence-text";
pub(crate) const FORMULAS: &str = "suzuri-voice-formulas";

/// From here on the formulas have a place of their own beside the text.
const WIDE_PAGE: Pixels = px(1000.);
const BESIDE_TEXT: Pixels = px(48.);
const BETWEEN: Pixels = px(4.);
const BETWEEN_FORMULAS: Pixels = px(8.);
/// Above and below formulas that have text on both sides.
const AROUND_FORMULAS: Pixels = px(4.);

const RULE: Pixels = px(1.);
/// How far the rule sticks out on the left.
const RULE_OVERHANG: Pixels = px(5.);
const GRADIENT: Pixels = px(40.);
const RISE: Pixels = px(6.);

// All in shares of the note's font size.
const SAID_SIZE: f32 = 0.9;
const SAID_LINE: f32 = 1.43;
const SENTENCE_SIZE: f32 = 1.1;
const SENTENCE_LINE: f32 = 1.62;
/// Formulas are drawn at 1.21 of the text around them, which makes 1.29.
const FORMULA_SIZE: f32 = 1.066;
const MOST_HEIGHT: f32 = 10.3;

const SAID_LINES: f32 = 3.;
const SENTENCE_LINES: f32 = 3.;
const ANSWER_LINES: f32 = 5.;

/// Smaller than this a formula is hard to read, and is left out instead.
const LEAST_FORMULA_SCALE: f32 = 0.7;
/// Heights are added up from parts that are each rounded.
const ROUNDING: Pixels = px(0.5);

/// What is said about the note, split into words and formulas and already cut
/// where it was interrupted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words {
    pub said: Vec<TextPart>,
    pub sentence: Vec<TextPart>,
    /// LaTeX of what is written down besides.
    pub formulas: Vec<SharedString>,
    /// The sentence was interrupted.
    pub cut: bool,
    /// A written answer, there until the next question.
    pub stays: bool,
}

impl Words {
    fn is_empty(&self) -> bool {
        self.said.is_empty() && self.sentence.is_empty() && self.formulas.is_empty()
    }

    /// Whether these are about the same question as those before them.
    fn go_on_from(&self, before: &Words) -> bool {
        self.said == before.said && (self.cut || !self.sentence.is_empty())
    }
}

/// The words with what drawing them needs.
pub(crate) struct WordStrip {
    words: Words,
    said: FormulaText,
    sentence: FormulaText,
    /// Tells a sentence from the one before it, which may have been scrolled.
    number: usize,
    fade: Fade,
    /// How high these words are drawn. That changes when their formulas have
    /// been typeset.
    height: Pixels,
    /// The height of the tallest words before these in the same answer, and the
    /// width of the page they were drawn on, so that nothing hops while it goes
    /// on.
    tallest: Pixels,
    page_width: Pixels,
}

struct Fade {
    from: f32,
    to: f32,
    since: Instant,
    takes: Duration,
}

impl Fade {
    fn at(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.since);
        let left = 1. - elapsed.as_secs_f32() / self.takes.as_secs_f32();
        self.to + (self.from - self.to) * left.max(0.).powi(3)
    }

    fn is_over(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) >= self.takes
    }
}

impl WordStrip {
    /// The words in place of the ones before them, which may be on their way
    /// out. Nothing when there is nothing to read.
    pub(crate) fn new(mut words: Words, before: Option<Self>, now: Instant) -> Option<Self> {
        if words.is_empty() {
            return None;
        }
        if words.cut && !words.sentence.is_empty() {
            words.sentence.push(TextPart::Text(" —".into()));
        }
        let mut strip = Self {
            said: FormulaText::new(&words.said),
            sentence: FormulaText::new(&words.sentence),
            words,
            number: 0,
            fade: Fade {
                from: 0.,
                to: 1.,
                since: now,
                takes: WORDS_APPEAR,
            },
            height: px(0.),
            tallest: px(0.),
            page_width: px(0.),
        };
        if let Some(before) = before {
            strip.number = before.number + 1;
            if before.is_leaving() {
                strip.fade.from = before.fade.at(now);
            } else {
                strip.fade = before.fade;
            }
            if strip.words.go_on_from(&before.words) {
                strip.tallest = before.tallest.max(before.height);
                strip.page_width = before.page_width;
            }
        }
        Some(strip)
    }

    pub(crate) fn stays(&self) -> bool {
        self.words.stays
    }

    pub(crate) fn leave(&mut self, now: Instant) {
        self.fade = Fade {
            from: self.fade.at(now),
            to: 0.,
            since: now,
            takes: WORDS_LEAVE,
        };
    }

    pub(crate) fn is_leaving(&self) -> bool {
        self.fade.to == 0.
    }

    /// The text with formulas in it, and the formulas on lines of their own.
    pub(crate) fn formulas(&self) -> (Vec<&FormulaText>, &[SharedString]) {
        (vec![&self.said, &self.sentence], &self.words.formulas)
    }

    pub(crate) fn needs_frame(&self, now: Instant, reduce_motion: bool) -> bool {
        !reduce_motion && !self.fade.is_over(now)
    }

    /// What is on the strip, for somebody who does not see it.
    pub(crate) fn read_aloud(&self) -> SharedString {
        let mut text = plain(&self.words.sentence);
        for formula in &self.words.formulas {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(formula);
        }
        text.into()
    }

    pub(crate) fn draw(
        &mut self,
        page: &TextOverlayContext,
        soft_wrap: SoftWrap,
        now: Instant,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let page_size = page.text_bounds.size;
        if self.page_width != page_size.width {
            self.page_width = page_size.width;
            self.tallest = px(0.);
        }
        let shown = if cx.reduce_motion() {
            1.
        } else {
            self.fade.at(now)
        };
        let column = text_column(page, soft_wrap, window, cx);
        let overhang = RULE_OVERHANG.min(column.left);
        let (content, height) = self.content(page, column.width, window, cx);
        self.height = height;
        let colors = cx.theme().colors();
        // A see-through theme must not let the page show through the strip.
        let background = Hsla {
            a: 1.,
            ..colors.editor_background
        };

        let sentence = self.read_aloud();
        let said = SharedString::from(plain(&self.words.said));
        div()
            .id(STRIP)
            .debug_selector(|| STRIP.into())
            .role(Role::Region)
            .aria_label("Talk")
            .a11y_synthetic_children(move |nodes| {
                for (key, text, live) in [
                    ("said", &said, accesskit::Live::Off),
                    // Read out when it changes, without the focus on it.
                    ("sentence", &sentence, accesskit::Live::Polite),
                ] {
                    if !text.is_empty() {
                        let mut node = accesskit::Node::new(Role::Label);
                        node.set_value(text.to_string());
                        node.set_live(live);
                        nodes.push_child(nodes.synthetic_node_id(key), node);
                    }
                }
            })
            .relative()
            .top(RISE * (1. - shown))
            .opacity(shown)
            .w(page_size.width)
            .pl(column.left - overhang)
            .bg(background)
            .block_mouse_except_scroll()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(-GRADIENT)
                    .h(GRADIENT)
                    .bg(linear_gradient(
                        0.,
                        linear_color_stop(background, 0.),
                        linear_color_stop(background.opacity(0.), 1.),
                    )),
            )
            .child(
                div()
                    .w(column.width + overhang)
                    .pl(overhang)
                    .pt(px(14.))
                    .pb(px(20.))
                    .border_t(RULE)
                    .border_color(colors.border_variant)
                    .font(note_font(cx))
                    .child(content),
            )
            .into_any_element()
    }

    /// The words in this width, and how high they are. The sentence has its
    /// rows first, then the formulas, then what was said. Whatever has to give
    /// way does so by whole rows and whole formulas, as half a formula can be
    /// read as another one.
    fn content(
        &self,
        page: &TextOverlayContext,
        width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, Pixels) {
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        let colors = cx.theme().colors();
        let (color, muted) = (colors.text, colors.text_muted);
        let font = note_font(cx);
        let stays = self.words.stays;
        let sentence = Passage {
            text: &self.sentence,
            has_formulas: has_formulas(&self.words.sentence),
            font: font.clone(),
            font_size: font_size * SENTENCE_SIZE,
            line: font_size * SENTENCE_LINE,
            most_rows: if stays { ANSWER_LINES } else { SENTENCE_LINES },
            color,
        };
        let said = Passage {
            text: &self.said,
            has_formulas: has_formulas(&self.words.said),
            font: Font {
                style: FontStyle::Italic,
                ..font
            },
            font_size: font_size * SAID_SIZE,
            line: font_size * SAID_LINE,
            most_rows: SAID_LINES,
            color: muted,
        };
        let most_height = (font_size * MOST_HEIGHT
            + sentence.line * (sentence.most_rows - SENTENCE_LINES))
            .min(page.text_bounds.size.height / 2.);
        let is_wide = page.text_bounds.size.width > WIDE_PAGE;

        let formula = Formula {
            font_size: font_size * FORMULA_SIZE,
            line: sentence.line,
            color,
        };
        let formula_width = if is_wide { width / 2. } else { width };
        let sizes = self
            .words
            .formulas
            .iter()
            .map(|latex| formula.size(latex, formula_width, window, cx))
            .collect::<Vec<_>>();

        let least_said = if self.said.is_empty() {
            px(0.)
        } else {
            said.tallest_row(window, cx) + BETWEEN
        };
        let (fitting, scale, text_width, mut sentence_rows);
        if is_wide {
            (fitting, scale) = fit_formulas(&sizes, most_height);
            text_width = sizes
                .iter()
                .take(fitting)
                .map(|size| size.width * scale)
                .max()
                .map_or(width, |beside| (width - BESIDE_TEXT - beside).max(px(0.)));
            sentence_rows = sentence.fit(text_width, most_height - least_said, window, cx);
        } else {
            text_width = width;
            sentence_rows = sentence.fit(text_width, most_height - least_said, window, cx);
            let taken = least_said + sentence_rows.shown + BETWEEN + AROUND_FORMULAS * 2.;
            (fitting, scale) = fit_formulas(&sizes, most_height - taken);
        }
        let mut formulas_height = stacked(&sizes[..fitting]) * scale;
        if fitting > 0 {
            formulas_height += BETWEEN_FORMULAS * (fitting - 1) as f32;
            if !is_wide {
                formulas_height += AROUND_FORMULAS * 2.;
            }
        }
        // What the formulas take from the text above and below them.
        let between_text = if is_wide || fitting == 0 {
            px(0.)
        } else {
            formulas_height + BETWEEN
        };

        // This is the only place where a written answer stands, so formulas
        // without room of their own are scrolled to, after its text.
        let after_sentence = if stays { fitting } else { sizes.len() };
        let after_sentence = self
            .words
            .formulas
            .iter()
            .zip(&sizes)
            .skip(after_sentence)
            .map(|(latex, size)| {
                let scale = (text_width / size.width.max(px(1.))).min(1.);
                (latex, *size, scale)
            })
            .collect::<Vec<_>>();
        if !after_sentence.is_empty() {
            sentence_rows.whole += after_sentence
                .iter()
                .map(|(_, size, scale)| size.height * *scale + BETWEEN_FORMULAS)
                .sum::<Pixels>();
            sentence_rows.shown = sentence_rows
                .whole
                .min(sentence_rows.line * sentence.most_rows)
                .min(most_height - least_said - between_text)
                .max(sentence_rows.line);
        }
        let has_sentence = sentence_rows.whole > px(0.);
        let sentence_height = if has_sentence {
            sentence_rows.shown + BETWEEN
        } else {
            px(0.)
        };
        let said_rows = said.fit(
            text_width,
            most_height - between_text - sentence_height,
            window,
            cx,
        );

        let said_element = (!self.said.is_empty()).then(|| {
            div()
                .debug_selector(|| SAID.into())
                .flex_none()
                .h(said_rows.shown)
                .overflow_hidden()
                .child(said.draw(said_rows.line, window, cx))
        });
        let sentence_element = has_sentence.then(|| {
            let is_scrolled = stays && sentence_rows.whole > sentence_rows.shown + ROUNDING;
            div()
                .id((SENTENCE, self.number))
                .debug_selector(|| SENTENCE.into())
                .flex_none()
                .h(sentence_rows.shown)
                .map(|this| {
                    if is_scrolled {
                        // The note under it would go along otherwise.
                        this.overflow_y_scroll()
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                    } else {
                        this.overflow_hidden()
                    }
                })
                .child(
                    div()
                        .debug_selector(|| SENTENCE_TEXT.into())
                        .child(sentence.draw(sentence_rows.line, window, cx))
                        .children(after_sentence.into_iter().map(|(latex, size, scale)| {
                            div()
                                .flex()
                                .justify_center()
                                .pt(BETWEEN_FORMULAS)
                                .child(formula.draw(latex, size, scale, window, cx))
                        })),
                )
        });
        let formulas_element = (fitting > 0).then(|| {
            v_flex()
                .debug_selector(|| FORMULAS.into())
                .flex_none()
                .h(formulas_height)
                .gap(BETWEEN_FORMULAS)
                .children(
                    self.words
                        .formulas
                        .iter()
                        .zip(&sizes)
                        .take(fitting)
                        .map(|(latex, size)| formula.draw(latex, *size, scale, window, cx)),
                )
        });

        let mut height = sentence_height + between_text;
        if self.said.is_empty() {
            height -= BETWEEN.min(height);
        } else {
            height += said_rows.shown;
        }
        if is_wide {
            height = height.max(formulas_height);
        }
        let height = height.max(self.tallest).min(most_height);
        let content = div().flex().w(width).h(height).overflow_hidden();
        let content = if is_wide {
            content
                .justify_between()
                .child(
                    v_flex()
                        .flex_none()
                        .w(text_width)
                        .gap(BETWEEN)
                        .children(said_element)
                        .children(sentence_element),
                )
                .children(formulas_element.map(|formulas| formulas.self_center().items_end()))
        } else {
            content
                .flex_col()
                .gap(BETWEEN)
                .children(said_element)
                .children(
                    formulas_element.map(|formulas| formulas.py(AROUND_FORMULAS).items_center()),
                )
                .children(sentence_element)
        };
        (content.into_any_element(), height)
    }
}

/// Text on the strip, of which only so many rows are shown.
struct Passage<'a> {
    text: &'a FormulaText,
    has_formulas: bool,
    font: Font,
    font_size: Pixels,
    line: Pixels,
    most_rows: f32,
    color: Hsla,
}

/// How a passage is laid out.
struct Rows {
    line: Pixels,
    /// The height of all of it.
    whole: Pixels,
    shown: Pixels,
}

impl Passage<'_> {
    fn draw(&self, line: Pixels, window: &Window, cx: &App) -> Div {
        let word_gap = space(&self.font, self.font_size, window);
        div()
            .font(self.font.clone())
            .text_size(self.font_size)
            .line_height(line)
            .child(self.text.render(self.color, word_gap, cx))
    }

    fn height(
        &self,
        line: Pixels,
        width: AvailableSpace,
        window: &mut Window,
        cx: &mut App,
    ) -> Pixels {
        if self.text.is_empty() {
            return px(0.);
        }
        self.draw(line, window, cx)
            .into_any_element()
            .layout_as_root(size(width, AvailableSpace::MaxContent), window, cx)
            .height
    }

    /// A row with a fraction in it is taller than one of plain words.
    fn tallest_row(&self, window: &mut Window, cx: &mut App) -> Pixels {
        if !self.has_formulas {
            return self.line;
        }
        // With no end to the width all of it stands in one row.
        self.height(self.line, AvailableSpace::MaxContent, window, cx)
            .max(self.line)
    }

    fn fit(&self, width: Pixels, room: Pixels, window: &mut Window, cx: &mut App) -> Rows {
        let row = self.tallest_row(window, cx);
        let most = room.min(row * self.most_rows) + ROUNDING;
        let whole = self.height(self.line, width.into(), window, cx);
        if whole <= most {
            return Rows {
                line: self.line,
                whole,
                shown: whole,
            };
        }
        // With all rows as high as the tallest, it can end between two of them.
        let whole = if row > self.line {
            self.height(row, width.into(), window, cx)
        } else {
            whole
        };
        Rows {
            line: row,
            whole,
            shown: whole.min(row * (most / row).floor().max(1.)),
        }
    }
}

/// How formulas on lines of their own are drawn.
struct Formula {
    font_size: Pixels,
    line: Pixels,
    color: Hsla,
}

impl Formula {
    fn at_scale(&self, latex: &SharedString, scale: f32, window: &Window, cx: &App) -> Div {
        div()
            .flex_none()
            .text_size(self.font_size * scale)
            .line_height(self.line * scale)
            .child(display_formula(latex, self.color, window, cx))
    }

    /// Its size where it may be so wide.
    fn size(
        &self,
        latex: &SharedString,
        most_width: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> Size<Pixels> {
        let size = self
            .at_scale(latex, 1., window, cx)
            .font(note_font(cx))
            .max_w(most_width)
            .into_any_element()
            .layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
        // One that is still LaTeX would wrap for want of part of a pixel.
        size.map(|side| side.ceil())
    }

    fn draw(
        &self,
        latex: &SharedString,
        size: Size<Pixels>,
        scale: f32,
        window: &Window,
        cx: &App,
    ) -> Div {
        self.at_scale(latex, scale, window, cx)
            .w(size.width * scale)
            .h(size.height * scale)
    }
}

/// How many of these formulas find room above each other, and how much smaller
/// they have to be for it.
fn fit_formulas(sizes: &[Size<Pixels>], room: Pixels) -> (usize, f32) {
    (1..=sizes.len())
        .rev()
        .find_map(|count| {
            let room = room - BETWEEN_FORMULAS * (count - 1) as f32;
            let height = stacked(&sizes[..count]).max(px(1.));
            let scale = (room / height).min(1.);
            (scale >= LEAST_FORMULA_SCALE).then_some((count, scale))
        })
        .unwrap_or((0, 1.))
}

fn stacked(sizes: &[Size<Pixels>]) -> Pixels {
    sizes.iter().map(|size| size.height).sum()
}

fn has_formulas(parts: &[TextPart]) -> bool {
    parts
        .iter()
        .any(|part| matches!(part, TextPart::Formula(_)))
}

fn space(font: &Font, size: Pixels, window: &Window) -> Pixels {
    let font_id = window.text_system().resolve_font(font);
    window.text_system().layout_width(font_id, size, ' ')
}

fn plain(parts: &[TextPart]) -> String {
    parts
        .iter()
        .map(|part| match part {
            TextPart::Text(text) | TextPart::Formula(text) => text.as_ref(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::{Bounds, Entity, Point, TestAppContext, VisualTestContext, point, size};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{
        tests::{TestDesk, draw, set_user_settings},
        timings::WORDS_STAY,
    };

    fn text(text: &str) -> Vec<TextPart> {
        vec![TextPart::Text(text.to_string().into())]
    }

    fn words(said: &str, sentence: &str) -> Words {
        Words {
            said: text(said),
            sentence: text(sentence),
            ..Words::default()
        }
    }

    fn long_sentence() -> String {
        "The load bends the beam and the beam resists. ".repeat(12)
    }

    const DEFLECTION: &str = r"\delta = \frac{P L^3}{48 E I}";

    fn with_formula() -> Words {
        Words {
            formulas: vec![DEFLECTION.into()],
            ..words("Why is it cubed?", "One length comes from the moment.")
        }
    }

    /// A talk about a long note, in a window that is wide enough for a formula
    /// beside the text.
    async fn talk(cx: &mut TestAppContext) -> (TestDesk, Entity<Editor>, &mut VisualTestContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        cx.simulate_resize(size(px(1200.), px(800.)));
        let note = (0..120)
            .map(|number| format!("Paragraph {number}.\n\n"))
            .collect::<String>();
        let note = desk.open_text("Made up.md", &note, cx).await;
        desk.start(&note, cx);
        (desk, note, cx)
    }

    fn show(words: Words, desk: &TestDesk, cx: &mut VisualTestContext) {
        desk.update_view(cx, |view, _, cx| view.show_words(words, cx));
        // Formulas are typeset after they are first shown.
        draw(cx);
    }

    fn finish(desk: &TestDesk, cx: &mut VisualTestContext) {
        desk.update_view(cx, |view, _, cx| view.words_finished(cx));
    }

    fn wait(milliseconds: u64, cx: &mut VisualTestContext) {
        cx.executor()
            .advance_clock(Duration::from_millis(milliseconds));
        draw(cx);
    }

    fn bounds(selector: &'static str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"))
    }

    fn sentence(desk: &TestDesk, cx: &mut VisualTestContext) -> Option<String> {
        cx.read(|cx| {
            let words = desk.view.read(cx).words.as_ref()?;
            Some(words.read_aloud().to_string())
        })
    }

    fn shown(desk: &TestDesk, cx: &mut VisualTestContext) -> f32 {
        cx.read(|cx| {
            let now = cx.background_executor().now();
            let words = desk.view.read(cx).words.as_ref();
            words.map_or(0., |words| words.fade.at(now))
        })
    }

    fn frames(cx: &mut VisualTestContext) -> usize {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let frames = window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
            frames
        })
    }

    #[gpui::test]
    async fn test_a_sentence_appears_whole_and_the_next_replaces_it(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        assert_eq!(cx.debug_bounds(STRIP), None);
        show(words("Why?", "Because it bends."), &desk, cx);
        assert_eq!(sentence(&desk, cx).as_deref(), Some("Because it bends."));
        assert!(shown(&desk, cx) < 0.1, "it fades in");
        wait(160, cx);
        assert_eq!(shown(&desk, cx), 1.);

        show(words("Why?", "And it is long."), &desk, cx);
        assert_eq!(sentence(&desk, cx).as_deref(), Some("And it is long."));
        assert_eq!(shown(&desk, cx), 1., "the strip was there already");
        frames(cx);
        assert_eq!(frames(cx), 0);
    }

    #[gpui::test]
    async fn test_the_words_leave_six_seconds_after_the_last(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        show(words("Why?", "Because it bends."), &desk, cx);
        wait(20_000, cx);
        assert_eq!(shown(&desk, cx), 1., "it may still be spoken");
        finish(&desk, cx);
        wait(5_900, cx);
        assert_eq!(shown(&desk, cx), 1.);
        wait(100, cx);
        wait(110, cx);
        assert!((0.01..0.9).contains(&shown(&desk, cx)), "it fades out");
        assert!(cx.debug_bounds(STRIP).is_some());
        wait(110, cx);
        assert_eq!(cx.debug_bounds(STRIP), None);
        frames(cx);
        assert_eq!(frames(cx), 0);
    }

    #[gpui::test]
    async fn test_new_words_keep_the_strip_open(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        show(words("Why?", "Because it bends."), &desk, cx);
        finish(&desk, cx);
        wait(5_000, cx);
        show(words("Why?", "And it is long."), &desk, cx);
        wait(5_000, cx);
        assert_eq!(shown(&desk, cx), 1.);

        // Also when they come while it is on its way out.
        finish(&desk, cx);
        wait(6_000, cx);
        wait(100, cx);
        let half_gone = shown(&desk, cx);
        assert!(half_gone < 1.);
        show(words("And then?", "It breaks."), &desk, cx);
        assert_eq!(shown(&desk, cx), half_gone, "it comes back from there");
        wait(1_000, cx);
        assert_eq!(shown(&desk, cx), 1.);
        assert_eq!(sentence(&desk, cx).as_deref(), Some("It breaks."));
    }

    #[gpui::test]
    async fn test_the_strip_keeps_its_tallest_height_during_an_answer(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        show(words("Why?", "Yes."), &desk, cx);
        let low = bounds(STRIP, cx).size.height;
        show(words("Why?", &long_sentence()), &desk, cx);
        let tall = bounds(STRIP, cx).size.height;
        assert!(tall > low + px(20.), "{tall} and {low}");
        show(words("Why?", "Yes."), &desk, cx);
        draw(cx);
        assert_eq!(bounds(STRIP, cx).size.height, tall);
        let nothing_heard = Words {
            sentence: Vec::new(),
            cut: true,
            ..words("Why?", "")
        };
        show(nothing_heard, &desk, cx);
        assert_eq!(bounds(STRIP, cx).size.height, tall);

        show(words("And then?", "Yes."), &desk, cx);
        assert_eq!(bounds(STRIP, cx).size.height, low);
    }

    #[gpui::test]
    async fn test_the_strip_covers_and_does_not_push(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        cx.update(|window, cx| {
            note.update(cx, |note, cx| {
                note.set_scroll_position(point(0., 7.), window, cx);
            });
        });
        draw(cx);
        let places = |cx: &mut VisualTestContext| {
            note.update(cx, |note, cx| {
                let drawn = note.drawn_text().expect("drawn");
                let rows = drawn.visible_rows();
                let rows = (rows.start.0..rows.end.0)
                    .map(|row| drawn.row_bounds(editor::display_map::DisplayRow(row)))
                    .collect::<Vec<_>>();
                (rows, note.scroll_position(cx))
            })
        };
        let before = places(cx);
        show(words("Why?", &long_sentence()), &desk, cx);
        wait(160, cx);
        assert_eq!(places(cx), before);

        let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn").bounds());
        let strip = bounds(STRIP, cx);
        assert!((strip.bottom() - page.bottom()).abs() < px(0.1));
        assert!((strip.left() - page.left()).abs() < px(0.1));

        // A click on the words is none in the note under them.
        let cursor = |cx: &mut VisualTestContext| {
            note.read_with(cx, |note, _| note.selections.newest_anchor().head())
        };
        let cursor_before = cursor(cx);
        cx.simulate_click(strip.center(), gpui::Modifiers::none());
        draw(cx);
        assert_eq!(cursor(cx), cursor_before);
        assert_eq!(places(cx), before);
    }

    #[gpui::test]
    async fn test_an_interrupted_sentence_ends_in_a_dash(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        let cut = Words {
            cut: true,
            ..words("Why?", "Because it")
        };
        show(cut, &desk, cx);
        assert_eq!(sentence(&desk, cx).as_deref(), Some("Because it —"));
        let nothing_heard = Words {
            said: text("Why?"),
            cut: true,
            ..Words::default()
        };
        show(nothing_heard, &desk, cx);
        assert_eq!(sentence(&desk, cx).as_deref(), Some(""));
        assert_eq!(cx.debug_bounds(SENTENCE), None);
    }

    #[gpui::test]
    async fn test_a_formula_stands_right_when_wide_and_below_when_narrow(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        show(with_formula(), &desk, cx);
        assert_eq!(cx.debug_bounds("mdlp-layer-latex"), None, "it is typeset");
        let (said, sentence) = (bounds(SAID, cx), bounds(SENTENCE, cx));
        let formula = bounds("mdlp-layer-formula", cx);
        assert_eq!(said.left(), sentence.left());
        assert!(said.bottom() <= sentence.top());
        assert!(formula.left() >= sentence.right() + BESIDE_TEXT - px(1.));
        assert!(formula.right() <= bounds(STRIP, cx).right());

        cx.simulate_resize(size(px(700.), px(800.)));
        draw(cx);
        let (said, sentence) = (bounds(SAID, cx), bounds(SENTENCE, cx));
        let formula = bounds("mdlp-layer-formula", cx);
        assert!(said.bottom() <= formula.top() && formula.bottom() <= sentence.top());
        let middle = (formula.center().x - sentence.center().x).abs();
        assert!(middle < px(2.), "{middle} from the middle");
        assert!(bounds(STRIP, cx).size.height <= px(250.));
    }

    #[gpui::test]
    async fn test_a_narrow_strip_stays_low_and_keeps_the_sentence(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        cx.simulate_resize(size(px(700.), px(800.)));
        let crowded = Words {
            formulas: vec![DEFLECTION.into(); 3],
            ..words(&long_sentence(), &long_sentence())
        };
        show(crowded, &desk, cx);
        let strip = bounds(STRIP, cx);
        assert!(strip.size.height <= px(250.), "{}", strip.size.height);
        let sentence = bounds(SENTENCE, cx);
        assert!(sentence.bottom() <= strip.bottom());
        assert!(sentence.size.height > px(40.));
    }

    fn wheel(over: Point<Pixels>, by: Pixels, cx: &mut VisualTestContext) {
        cx.simulate_mouse_move(over, None, gpui::Modifiers::none());
        cx.simulate_event(gpui::ScrollEvent {
            position: over,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), by)),
            ..Default::default()
        });
        draw(cx);
    }

    #[gpui::test]
    async fn test_scrolling_a_written_answer_leaves_the_note(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        let scrolled =
            |cx: &mut VisualTestContext| note.update(cx, |note, cx| note.scroll_position(cx)).y;
        let written = |sentence: &str| Words {
            stays: true,
            ..words("Why?", sentence)
        };
        show(written(&long_sentence().repeat(3)), &desk, cx);
        wait(160, cx);
        let answer = bounds(SENTENCE, cx);
        let text = bounds(SENTENCE_TEXT, cx);
        assert!(text.size.height > answer.size.height + px(60.));
        wheel(answer.center(), px(-60.), cx);
        assert_eq!(bounds(SENTENCE_TEXT, cx).top(), text.top() - px(60.));
        assert_eq!(scrolled(cx), 0.);
        // Nor does the note take over at the end of the answer.
        wheel(answer.center(), px(-6000.), cx);
        wheel(answer.center(), px(-60.), cx);
        let end = bounds(SENTENCE_TEXT, cx).bottom();
        assert!((end - answer.bottom()).abs() < px(1.));
        assert_eq!(scrolled(cx), 0.);

        // An answer that is all there has no use for the wheel.
        show(written("Because it bends."), &desk, cx);
        wheel(bounds(SENTENCE, cx).center(), px(-60.), cx);
        assert!(scrolled(cx) > 0.);
    }

    /// As many words as fill about this many rows at 700 px.
    fn rows_of_text(rows: usize) -> String {
        "The load bends the beam and the beam resists it with all of its height. ".repeat(rows)
    }

    #[test]
    fn test_formulas_get_smaller_before_they_are_left_out() {
        let tall = |height: f32| size(px(100.), px(height));
        assert_eq!(fit_formulas(&[], px(100.)), (0, 1.));
        assert_eq!(fit_formulas(&[tall(40.)], px(40.)), (1, 1.));
        assert_eq!(fit_formulas(&[tall(40.)], px(30.)), (1, 0.75));
        assert_eq!(fit_formulas(&[tall(40.)], px(20.)), (0, 1.));
        assert_eq!(fit_formulas(&[tall(40.), tall(40.)], px(88.)), (2, 1.));
        assert_eq!(fit_formulas(&[tall(40.), tall(40.)], px(68.)), (2, 0.75));
        assert_eq!(fit_formulas(&[tall(40.), tall(40.)], px(48.)), (1, 1.));
        assert_eq!(fit_formulas(&[tall(40.)], px(-8.)), (0, 1.));
    }

    #[gpui::test]
    async fn test_a_formula_is_never_cut(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        cx.simulate_resize(size(px(700.), px(800.)));
        show(with_formula(), &desk, cx);
        let alone = bounds("mdlp-layer-formula", cx).size;
        assert!(alone.height > px(20.));
        for said in 1..=4 {
            for sentence in 1..=4 {
                let crowded = Words {
                    formulas: vec![DEFLECTION.into()],
                    ..words(&rows_of_text(said), &rows_of_text(sentence))
                };
                show(crowded, &desk, cx);
                let formula = bounds("mdlp-layer-formula", cx);
                let shape = formula.size.width / formula.size.height;
                assert!(
                    (shape - alone.width / alone.height).abs() < 0.1,
                    "{formula:?} is squeezed with {said} and {sentence} rows"
                );
                assert!(formula.size.height > alone.height * 0.69);
                let place = bounds(FORMULAS, cx);
                assert!(
                    place.top() <= formula.top() && formula.bottom() <= place.bottom(),
                    "{formula:?} is cut by {place:?}"
                );
                assert!(bounds(SAID, cx).bottom() <= place.top());
                let sentence = bounds(SENTENCE, cx);
                assert!(place.bottom() <= sentence.top());
                assert!(sentence.bottom() <= bounds(STRIP, cx).bottom());
            }
        }
    }

    #[gpui::test]
    async fn test_a_formula_too_tall_for_the_strip_is_not_cut(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        let rows = |rows: usize| {
            let rows = vec![r"a &= \frac{b}{c}"; rows].join(r" \\ ");
            SharedString::from(format!(r"\begin{{aligned}} {rows} \end{{aligned}}"))
        };
        for width in [1200., 700.] {
            cx.simulate_resize(size(px(width), px(800.)));
            for count in [3, 12] {
                let tall = Words {
                    formulas: vec![rows(count)],
                    ..words("Why?", "It is written down.")
                };
                show(tall.clone(), &desk, cx);
                let strip = bounds(STRIP, cx);
                if let Some(formula) = cx.debug_bounds("mdlp-layer-formula") {
                    assert!(
                        strip.top() <= formula.top() && formula.bottom() <= strip.bottom(),
                        "{count} rows at {width}"
                    );
                }

                // A written answer can be scrolled to it.
                show(
                    Words {
                        stays: true,
                        ..tall
                    },
                    &desk,
                    cx,
                );
                wait(160, cx);
                if count == 12 {
                    let answer = bounds(SENTENCE, cx);
                    let formula = bounds("mdlp-layer-formula", cx);
                    assert!(formula.bottom() > answer.bottom() + px(20.));
                    wheel(answer.center(), px(-6000.), cx);
                    let formula = bounds("mdlp-layer-formula", cx);
                    assert!((formula.bottom() - answer.bottom()).abs() < px(1.));
                }
            }
        }
    }

    #[gpui::test]
    async fn test_untypeset_formulas_leave_no_empty_space(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        let mut answer = words("Why?", "It grows with ");
        for name in ["a", "b", "c"] {
            let latex =
                format!(r"\frac{{P_{{\mathrm{{{name}}}}} L_{{\mathrm{{{name}}}}}^3}}{{48 E I}}");
            answer.sentence.push(TextPart::Formula(latex.into()));
            answer.sentence.push(TextPart::Text(" and with ".into()));
        }
        answer.formulas = vec![r"\delta_{\max} = \frac{P L^3}{48 E I}".into()];
        show(answer.clone(), &desk, cx);
        let first = bounds(STRIP, cx).size.height;
        show(words("And then?", "Yes."), &desk, cx);
        // Now they are typeset from the first frame on.
        show(answer, &desk, cx);
        assert_eq!(first, bounds(STRIP, cx).size.height);
    }

    #[gpui::test]
    async fn test_the_strip_gets_lower_with_the_page(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        let answer = Words {
            stays: true,
            ..words(&long_sentence(), &long_sentence().repeat(3))
        };
        show(answer, &desk, cx);
        let before = bounds(STRIP, cx).size.height;
        for height in [320., 220.] {
            cx.simulate_resize(size(px(1200.), px(height)));
            draw(cx);
            let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn").bounds());
            let strip = bounds(STRIP, cx);
            let padding = px(35.);
            assert!(strip.size.height < before);
            assert!(
                strip.size.height <= page.size.height / 2. + padding,
                "{} of {}",
                strip.size.height,
                page.size.height
            );
            assert!(strip.top() >= page.top());
            assert!(bounds(SENTENCE, cx).bottom() <= strip.bottom());
        }
        cx.simulate_resize(size(px(1200.), px(800.)));
        draw(cx);
        assert_eq!(bounds(STRIP, cx).size.height, before);
    }

    #[gpui::test]
    async fn test_rows_with_fractions_are_shown_whole(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        cx.simulate_resize(size(px(700.), px(800.)));
        show(words(&rows_of_text(5), &rows_of_text(5)), &desk, cx);
        let plain = (
            bounds(SAID, cx).size.height,
            bounds(SENTENCE, cx).size.height,
        );
        let fractions = |count: usize| {
            (0..count)
                .flat_map(|_| {
                    [
                        TextPart::Text("The load bends the beam by ".into()),
                        TextPart::Formula(r"\frac{P L^3}{48 E I}".into()),
                        TextPart::Text(" and the beam holds. ".into()),
                    ]
                })
                .collect::<Vec<_>>()
        };
        let mut three_rows = false;
        for count in 1..8 {
            let spoken = Words {
                said: text("Why?"),
                sentence: fractions(count),
                ..Words::default()
            };
            show(spoken, &desk, cx);
            let shown = bounds(SENTENCE, cx).size.height;
            let whole = bounds(SENTENCE_TEXT, cx).size.height;
            // Rows are of one height here, as each has a fraction in it.
            if whole > plain.1 && whole < plain.1 * 1.3 {
                three_rows = true;
                assert!((shown - whole).abs() < px(0.6), "{shown} of {whole}");
            }
            assert!(shown < plain.1 * 1.3, "three rows at most");
        }
        assert!(three_rows, "none had three rows");

        let asked = Words {
            said: fractions(8),
            sentence: text("Yes."),
            ..Words::default()
        };
        show(asked, &desk, cx);
        assert!(bounds(SAID, cx).size.height > plain.0 + px(2.));
    }

    #[gpui::test]
    async fn test_the_words_stand_on_the_question_asked_again(cx: &mut TestAppContext) {
        const ASKED: &str = "mdlp-question-strip";
        let (desk, cx) = TestDesk::new(cx).await;
        cx.update(|_, cx| cx.set_global(db::AppDatabase::test_new()));
        let path = std::path::Path::new(util::path!("/notes")).join("Asked.md");
        let asked = cx.update(|_, cx| {
            let database = db::AppDatabase::global(cx).clone();
            async move {
                database
                    .write(move |connection| {
                        connection.exec_bound::<String>(
                            "INSERT INTO suzuri_asked_lines(
                                abs_path, question, line, previous_line, heading, row, due_at
                            ) VALUES (?, 'why?', 'The plate cools.', '', '', 0, 0)",
                        )?(path.to_string_lossy().into_owned())
                    })
                    .await
            }
        });
        asked.await.expect("the question is written down");
        let note = desk.open_text("Asked.md", "The plate cools.\n", cx).await;
        let before = bounds(ASKED, cx);
        desk.start(&note, cx);
        show(words("Why?", "Because it bends."), &desk, cx);
        wait(160, cx);
        assert_eq!(bounds(ASKED, cx), before);
        assert_eq!(bounds(STRIP, cx).bottom(), before.top());
    }

    #[gpui::test]
    async fn test_reduced_motion_changes_words_at_once(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        cx.update(|_, cx| cx.set_reduce_motion(true));
        frames(cx);
        show(words("Why?", "Because it bends."), &desk, cx);
        let strip = bounds(STRIP, cx);
        assert_eq!(frames(cx), 0);
        wait(1_000, cx);
        assert_eq!(bounds(STRIP, cx), strip, "it does not rise");
        finish(&desk, cx);
        cx.executor().advance_clock(WORDS_STAY);
        draw(cx);
        assert_eq!(cx.debug_bounds(STRIP), None);
        assert_eq!(frames(cx), 0);
    }

    #[gpui::test]
    async fn test_the_strip_has_a_name_and_text_for_a_screen_reader(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        cx.simulate_accessibility_activation();
        let mut spoken = words("Why?", "It grows with ");
        spoken.sentence.push(TextPart::Formula("L^3".into()));
        show(spoken, &desk, cx);
        let nodes = cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("there is a tree");
        for part in ["Region", "Talk", "Why?", "It grows with L^3"] {
            assert!(nodes.contains(part), "{part} is not in {nodes}");
        }
    }

    #[gpui::test]
    async fn test_quiet_shows_the_whole_answer_until_the_next_question(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        show(words("Why?", &long_sentence().repeat(3)), &desk, cx);
        let spoken = bounds(SENTENCE, cx).size.height;
        let answer = Words {
            stays: true,
            ..words("Why?", &long_sentence().repeat(3))
        };
        show(answer, &desk, cx);
        let written = bounds(SENTENCE, cx).size.height;
        assert!(
            (written / spoken - 5. / 3.).abs() < 0.01,
            "five lines, not three"
        );
        finish(&desk, cx);
        wait(60_000, cx);
        assert_eq!(shown(&desk, cx), 1.);
        frames(cx);
        assert_eq!(frames(cx), 0);

        show(words("And then?", ""), &desk, cx);
        finish(&desk, cx);
        wait(6_000, cx);
        wait(220, cx);
        assert_eq!(cx.debug_bounds(STRIP), None);
    }

    #[gpui::test]
    async fn test_the_words_go_with_the_talk(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        show(with_formula(), &desk, cx);
        set_user_settings(serde_json::json!({ "disable_ai": true }), cx);
        assert_eq!(cx.debug_bounds(STRIP), None);
        assert_eq!(sentence(&desk, cx), None);
    }
}
