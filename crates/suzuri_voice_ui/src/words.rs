//! The words at the foot of the page: what the student said, in italics, and
//! what Claude is saying, or a notice in their place. They cover the page and
//! move none of it.

mod notice;
#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use editor::{Editor, TextOverlayContext};
use gpui::{
    AnyElement, App, AvailableSpace, Div, Entity, FocusHandle, Font, FontStyle, Hsla,
    InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels, Role, ScrollHandle,
    SharedString, Size, Stateful, StatefulInteractiveElement as _, Styled as _, Window, accesskit,
    div, linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px, relative,
    size,
};
use markdown_live_preview::{
    FormulaSizes, FormulaText, TextColumn, TextPart, display_formula, formula_sizes, text_column,
};
use ui::{ActiveTheme as _, v_flex};

use crate::timings::{WORDS_APPEAR, WORDS_LEAVE};

pub(crate) use notice::NoticeStrip;

pub(crate) const STRIP: &str = "suzuri-voice-words";
pub(crate) const SAID: &str = "suzuri-voice-said";
pub(crate) const SENTENCE: &str = "suzuri-voice-sentence";
/// All of the sentence, also what is scrolled out of sight.
pub(crate) const SENTENCE_TEXT: &str = "suzuri-voice-sentence-text";
/// Where a written answer goes on out of sight.
const MORE: &str = "suzuri-voice-more";
pub(crate) const FORMULAS: &str = "suzuri-voice-formulas";
pub(crate) const NOTICE: &str = "suzuri-voice-notice";
const RULE_LINE: &str = "suzuri-voice-rule";
/// The part of the rule that shows how much of a download is done.
const RULE_DONE: &str = "suzuri-voice-rule-done";

/// From here on the formulas have a place of their own beside the text.
const WIDE_PAGE: Pixels = px(1000.);
const BESIDE_TEXT: Pixels = px(48.);
const BETWEEN: Pixels = px(4.);
const BETWEEN_FORMULAS: Pixels = px(8.);
/// Above and below formulas that have text on both sides.
const AROUND_FORMULAS: Pixels = px(4.);

pub(crate) const RULE: Pixels = px(1.);
/// How far the rule sticks out on the left.
pub(crate) const RULE_OVERHANG: Pixels = px(5.);
const RULE_DONE_HEIGHT: Pixels = px(2.);
const GRADIENT: Pixels = px(40.);
pub(crate) const ABOVE_CONTENT: Pixels = px(14.);
pub(crate) const BELOW_CONTENT: Pixels = px(20.);
/// Between a notice and what can be done about it.
const ABOVE_ACTIONS: Pixels = px(6.);
const AROUND_CHOSEN: Pixels = px(5.);
const BETWEEN_ACTIONS: Pixels = px(26.);
const RISE: Pixels = px(6.);

// All in shares of the note's font size.
pub(crate) const SAID_SIZE: f32 = 0.9;
pub(crate) const SAID_LINE: f32 = 1.43;
const SENTENCE_SIZE: f32 = 1.1;
const SENTENCE_LINE: f32 = 1.62;
const FORMULA_SIZE: f32 = 1.29;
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
    /// The sentence with its formulas as they are spoken, for somebody who does not
    /// see it.
    pub spoken: String,
    /// LaTeX of what is written down besides.
    pub formulas: Vec<SharedString>,
    /// The sentence was interrupted.
    pub cut: bool,
    /// A written answer, there until the next question.
    pub stays: bool,
}

impl Words {
    pub(crate) fn is_empty(&self) -> bool {
        self.said.is_empty() && self.sentence.is_empty() && self.formulas.is_empty()
    }

    pub(crate) fn push(&mut self, part: TextPart, spoken: &str) {
        self.sentence.push(part);
        self.spoken.push_str(spoken);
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
    pub(crate) fade: Fade,
    /// How high these words are drawn. That changes when their formulas have
    /// been typeset.
    height: Pixels,
    /// The height of the tallest words before these in the same answer, and the
    /// width of the page they were drawn on, so that nothing hops while it goes
    /// on.
    tallest: Pixels,
    page_width: Pixels,
    /// Measuring a long answer takes a while, and while the student speaks over
    /// it the page is drawn thirty times a second.
    layout: Option<(Surroundings, Layout)>,
    /// How far a written answer is scrolled.
    pub(crate) scroll: ScrollHandle,
    /// How often these words were laid out.
    #[cfg(test)]
    times_laid_out: usize,
}

/// All that a layout depends on besides the words.
#[derive(PartialEq)]
struct Surroundings {
    page: Size<Pixels>,
    /// The one that the words stand in.
    column: TextColumn,
    font: Font,
    font_size: Pixels,
    scale_factor: f32,
    formulas: FormulaSizes,
}

/// Where the words and formulas go.
struct Layout {
    /// The formulas have a place of their own beside the text.
    is_wide: bool,
    most_height: Pixels,
    text_width: Pixels,
    sentence: Rows,
    said: Rows,
    /// The size of each formula and how much smaller it is drawn.
    formulas: Vec<(Size<Pixels>, f32)>,
    /// So many of the formulas stand beside or above the sentence.
    fitting: usize,
    /// The formulas from this one on are scrolled to after the sentence.
    after_sentence: usize,
    formulas_height: Pixels,
    /// What the formulas take from the text above and below them.
    between_text: Pixels,
}

#[derive(Clone, Copy)]
pub(crate) struct Fade {
    from: f32,
    to: f32,
    since: Instant,
    takes: Duration,
}

impl Fade {
    /// For what comes in the place of `before`, which may be on its way out.
    pub(crate) fn in_place_of(before: Option<Self>, now: Instant) -> Self {
        let appears_from = |from| Self {
            from,
            to: 1.,
            since: now,
            takes: WORDS_APPEAR,
        };
        match before {
            None => appears_from(0.),
            Some(before) if before.is_leaving() => appears_from(before.at(now)),
            Some(before) => before,
        }
    }

    pub(crate) fn leave(&mut self, now: Instant) {
        *self = Self {
            from: self.at(now),
            to: 0.,
            since: now,
            takes: WORDS_LEAVE,
        };
    }

    pub(crate) fn is_leaving(&self) -> bool {
        self.to == 0.
    }

    pub(crate) fn needs_frame(&self, now: Instant, reduce_motion: bool) -> bool {
        !reduce_motion && now.saturating_duration_since(self.since) < self.takes
    }

    fn at(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.since);
        let left = 1. - elapsed.as_secs_f32() / self.takes.as_secs_f32();
        self.to + (self.from - self.to) * left.max(0.).powi(3)
    }

    fn shown(&self, now: Instant, cx: &App) -> f32 {
        if cx.reduce_motion() { 1. } else { self.at(now) }
    }
}

impl WordStrip {
    /// The words in place of the ones before them. Nothing when there is
    /// nothing to read.
    pub(crate) fn new(mut words: Words, before: Option<Self>, fade: Fade) -> Option<Self> {
        if words.is_empty() {
            return None;
        }
        if words.cut && !words.sentence.is_empty() {
            words.push(TextPart::Text(" —".into()), " —");
        }
        let mut strip = Self {
            said: FormulaText::new(&words.said),
            sentence: FormulaText::new(&words.sentence),
            words,
            number: 0,
            fade,
            height: px(0.),
            tallest: px(0.),
            page_width: px(0.),
            layout: None,
            scroll: ScrollHandle::new(),
            #[cfg(test)]
            times_laid_out: 0,
        };
        if let Some(before) = before {
            strip.number = before.number + 1;
            if strip.words.go_on_from(&before.words) {
                strip.tallest = before.tallest.max(before.height);
                strip.page_width = before.page_width;
            }
        }
        Some(strip)
    }

    pub(crate) fn words(&self) -> &Words {
        &self.words
    }

    pub(crate) fn stays(&self) -> bool {
        self.words.stays
    }

    /// Whether these are a written answer with more rows than there is room for.
    pub(crate) fn can_scroll(&self) -> bool {
        let layout = self.layout.as_ref();
        layout.is_some_and(|(_, layout)| self.stays() && layout.sentence.are_cut())
    }

    /// Scrolls as this key says. Returns whether it says so.
    pub(crate) fn scroll(&self, key: &str) -> bool {
        let Some((_, Layout { sentence: rows, .. })) = &self.layout else {
            return false;
        };
        scroll_by_key(&self.scroll, key, rows.line)
    }

    /// The text with formulas in it, and the formulas on lines of their own.
    pub(crate) fn formulas(&self) -> (Vec<&FormulaText>, &[SharedString]) {
        (vec![&self.said, &self.sentence], &self.words.formulas)
    }

    /// What is on the strip, for somebody who does not see it.
    pub(crate) fn read_aloud(&self) -> SharedString {
        let mut text = self.words.spoken.clone();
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
        note: &Entity<Editor>,
        now: Instant,
        focus: Option<&FocusHandle>,
        window: &mut Window,
        cx: &mut App,
    ) -> (AnyElement, Pixels) {
        let page_size = page.text_bounds.size;
        if self.page_width != page_size.width {
            self.page_width = page_size.width;
            self.tallest = px(0.);
        }
        let column = text_column(page, note, window, cx);
        let surroundings = self.surroundings(page_size, column, window, cx);
        let layout = match self.layout.take() {
            Some((before, layout)) if before == surroundings => layout,
            _ => {
                #[cfg(test)]
                {
                    self.times_laid_out += 1;
                }
                self.lay_out(&surroundings, window, cx)
            }
        };
        let (content, height) = self.content(&surroundings, &layout, focus, window, cx);
        self.layout = Some((surroundings, layout));
        self.height = height;
        let texts = [
            (
                "said",
                SharedString::from(plain(&self.words.said)),
                accesskit::Live::Off,
            ),
            // Read out when it changes, without the focus on it.
            ("sentence", self.read_aloud(), accesskit::Live::Polite),
        ];
        let shown = self.fade.shown(now, cx);
        // The rule shows that the keyboard is here.
        let done = focus.map(|_| (1., cx.theme().colors().border_focused));
        let strip = strip(STRIP, texts, page, column, shown, done, content, cx);
        (strip.into_any_element(), hidden_by(height))
    }

    fn surroundings(
        &self,
        page: Size<Pixels>,
        column: TextColumn,
        window: &Window,
        cx: &App,
    ) -> Surroundings {
        let (texts, formulas) = self.formulas();
        Surroundings {
            page,
            column,
            font: column.font(cx),
            font_size: window.text_style().font_size.to_pixels(window.rem_size()),
            scale_factor: window.scale_factor(),
            formulas: formula_sizes(&texts, formulas, cx),
        }
    }

    fn sentence_passage(&self, around: &Surroundings, cx: &App) -> Passage<'_> {
        Passage {
            text: &self.sentence,
            has_formulas: has_formulas(&self.words.sentence),
            column: around.column,
            font: around.font.clone(),
            font_size: around.font_size * SENTENCE_SIZE,
            line: around.font_size * SENTENCE_LINE,
            most_rows: if self.words.stays {
                ANSWER_LINES
            } else {
                SENTENCE_LINES
            },
            color: cx.theme().colors().text,
        }
    }

    fn said_passage(&self, around: &Surroundings, cx: &App) -> Passage<'_> {
        Passage {
            text: &self.said,
            has_formulas: has_formulas(&self.words.said),
            column: around.column,
            font: Font {
                style: FontStyle::Italic,
                ..around.font.clone()
            },
            font_size: around.font_size * SAID_SIZE,
            line: around.font_size * SAID_LINE,
            most_rows: SAID_LINES,
            color: cx.theme().colors().text_muted,
        }
    }

    /// Where everything goes. The sentence has its rows first, then the
    /// formulas, then what was said. Whatever has to give way does so by whole
    /// rows and whole formulas, as half a formula can be read as another one.
    fn lay_out(&self, around: &Surroundings, window: &mut Window, cx: &mut App) -> Layout {
        let width = around.column.width;
        let sentence = self.sentence_passage(around, cx);
        let said = self.said_passage(around, cx);
        let most_height = (around.font_size * MOST_HEIGHT
            + sentence.line * (sentence.most_rows - SENTENCE_LINES))
            .min(around.page.height / 2.);
        let is_wide = around.page.width > WIDE_PAGE;

        let formula = Formula::new(around, cx);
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
        let after_sentence = if self.words.stays {
            fitting
        } else {
            sizes.len()
        };
        let mut formulas = sizes
            .into_iter()
            .map(|size| (size, scale))
            .collect::<Vec<_>>();
        for (size, scale) in &mut formulas[after_sentence..] {
            *scale = (text_width / size.width.max(px(1.))).min(1.);
        }
        if after_sentence < formulas.len() {
            sentence_rows.whole += formulas[after_sentence..]
                .iter()
                .map(|(size, scale)| size.height * *scale + BETWEEN_FORMULAS)
                .sum::<Pixels>();
            sentence_rows.shown = sentence_rows
                .whole
                .min(sentence_rows.line * sentence.most_rows)
                .min(most_height - least_said - between_text)
                .max(sentence_rows.line);
        }
        let sentence_height = if sentence_rows.whole > px(0.) {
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
        Layout {
            is_wide,
            most_height,
            text_width,
            sentence: sentence_rows,
            said: said_rows,
            formulas,
            fitting,
            after_sentence,
            formulas_height,
            between_text,
        }
    }

    /// The words, and how high they are.
    fn content(
        &self,
        around: &Surroundings,
        layout: &Layout,
        focus: Option<&FocusHandle>,
        window: &Window,
        cx: &App,
    ) -> (AnyElement, Pixels) {
        let Layout {
            is_wide,
            most_height,
            text_width,
            sentence: sentence_rows,
            said: said_rows,
            formulas_height,
            between_text,
            ..
        } = layout;
        let (is_wide, text_width, formulas_height) = (*is_wide, *text_width, *formulas_height);
        let sentence = self.sentence_passage(around, cx);
        let said = self.said_passage(around, cx);
        let formula = Formula::new(around, cx);
        let formulas = self.words.formulas.iter().zip(&layout.formulas);
        let has_sentence = sentence_rows.whole > px(0.);

        let said_element = (!self.said.is_empty()).then(|| {
            div()
                .debug_selector(|| SAID.into())
                .flex_none()
                .h(said_rows.shown)
                .overflow_hidden()
                .child(said.draw(said_rows.line, window, cx))
        });
        let sentence_element = has_sentence.then(|| {
            let is_scrolled = self.words.stays && sentence_rows.are_cut();
            let left_below = sentence_rows.whole - sentence_rows.shown + self.scroll.offset().y;
            let rows = div()
                .id((SENTENCE, self.number))
                .debug_selector(|| SENTENCE.into())
                .h_full()
                .when_some(focus, |this, focus| this.track_focus(focus))
                .map(|this| {
                    if is_scrolled {
                        // The note under it would go along otherwise.
                        this.overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                    } else {
                        this.overflow_hidden()
                    }
                })
                .child(
                    div()
                        .debug_selector(|| SENTENCE_TEXT.into())
                        .child(sentence.draw(sentence_rows.line, window, cx))
                        .children(formulas.clone().skip(layout.after_sentence).map(
                            |(latex, (size, scale))| {
                                div()
                                    .flex()
                                    .justify_center()
                                    .pt(BETWEEN_FORMULAS)
                                    .child(formula.draw(latex, *size, *scale))
                            },
                        )),
                );
            div()
                .flex_none()
                .relative()
                .h(sentence_rows.shown)
                .child(rows)
                // Whole rows would look like the end of the answer.
                .when(is_scrolled && left_below > px(1.), |this| {
                    this.child(
                        fading_up(background(cx))
                            .debug_selector(|| MORE.into())
                            .bottom_0()
                            .h(sentence_rows.line),
                    )
                })
        });
        let formulas_element = (layout.fitting > 0).then(|| {
            v_flex()
                .debug_selector(|| FORMULAS.into())
                .flex_none()
                .h(formulas_height)
                .gap(BETWEEN_FORMULAS)
                .children(
                    formulas
                        .take(layout.fitting)
                        .map(|(latex, (size, scale))| formula.draw(latex, *size, *scale)),
                )
        });

        let mut height = *between_text;
        if has_sentence {
            height += sentence_rows.shown + BETWEEN;
        }
        if self.said.is_empty() {
            height -= BETWEEN.min(height);
        } else {
            height += said_rows.shown;
        }
        if is_wide {
            height = height.max(formulas_height);
        }
        let height = height.max(self.tallest).min(*most_height);
        let content = div()
            .flex()
            .w(around.column.width)
            .h(height)
            .overflow_hidden();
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

pub(crate) fn scroll_by_key(scroll: &ScrollHandle, key: &str, line: Pixels) -> bool {
    // The last row of a written answer fades out.
    let page = (scroll.bounds().size.height - line).max(line);
    let offset = scroll.offset();
    let least = -scroll.max_offset().y;
    let y = match key {
        "down" => offset.y - line,
        "up" => offset.y + line,
        "pagedown" => offset.y - page,
        "pageup" => offset.y + page,
        "home" => px(0.),
        "end" => least,
        _ => return false,
    };
    scroll.set_offset(point(offset.x, y.clamp(least, px(0.))));
    true
}

/// How much of the page is hidden by a strip with content of this height. The row
/// right above it is hardly to be read.
fn hidden_by(content: Pixels) -> Pixels {
    GRADIENT / 2. + RULE + ABOVE_CONTENT + content + BELOW_CONTENT
}

/// Lets what is under it be seen less and less towards its lower edge.
fn fading_up(background: Hsla) -> Div {
    div().absolute().left_0().right_0().bg(linear_gradient(
        0.,
        linear_color_stop(background, 0.),
        linear_color_stop(background.opacity(0.), 1.),
    ))
}

/// What everything at the foot of the page stands on. `texts` are for somebody
/// who does not see it, and `done` is a part of the rule in another colour.
fn strip(
    name: &'static str,
    texts: [(&'static str, SharedString, accesskit::Live); 2],
    page: &TextOverlayContext,
    column: TextColumn,
    shown: f32,
    done: Option<(f32, Hsla)>,
    content: AnyElement,
    cx: &App,
) -> Stateful<Div> {
    let overhang = RULE_OVERHANG.min(column.left);
    let colors = cx.theme().colors();
    let background = background(cx);
    div()
        .id(name)
        .debug_selector(|| name.into())
        .role(Role::Region)
        .aria_label("Talk")
        .a11y_synthetic_children(move |nodes| {
            for (key, text, live) in &texts {
                if !text.is_empty() {
                    let mut node = accesskit::Node::new(Role::Label);
                    node.set_value(text.to_string());
                    node.set_live(*live);
                    nodes.push_child(nodes.synthetic_node_id(*key), node);
                }
            }
        })
        .relative()
        .top(RISE * (1. - shown))
        .opacity(shown)
        .w(page.text_bounds.size.width)
        .pl(column.left - overhang)
        .bg(background)
        .block_mouse_except_scroll()
        .child(fading_up(background).top(-GRADIENT).h(GRADIENT))
        .child(
            div()
                .debug_selector(|| RULE_LINE.into())
                .relative()
                .w(column.width + overhang)
                .pl(overhang)
                .pt(ABOVE_CONTENT)
                .pb(BELOW_CONTENT)
                .border_t(RULE)
                .border_color(colors.border_variant)
                .font(column.font(cx))
                .children(done.map(|(share, color)| {
                    div()
                        .debug_selector(|| RULE_DONE.into())
                        .absolute()
                        .left_0()
                        .top(-RULE)
                        .w(relative(share))
                        .h(RULE_DONE_HEIGHT)
                        .bg(color)
                }))
                .child(content),
        )
}

/// A see-through theme must not let the page show through the strip.
pub(crate) fn background(cx: &App) -> Hsla {
    Hsla {
        a: 1.,
        ..cx.theme().colors().editor_background
    }
}

/// Text on the strip, of which only so many rows are shown.
struct Passage<'a> {
    text: &'a FormulaText,
    has_formulas: bool,
    column: TextColumn,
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

impl Rows {
    fn are_cut(&self) -> bool {
        self.whole > self.shown + ROUNDING
    }
}

impl Passage<'_> {
    fn draw(&self, line: Pixels, window: &Window, cx: &App) -> Div {
        let word_gap = space(&self.font, self.font_size, window);
        div()
            .font(self.font.clone())
            .text_size(self.font_size)
            .line_height(line)
            .child(self.text.render(
                self.column,
                &self.font,
                self.font_size,
                self.color,
                word_gap,
                window,
                cx,
            ))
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
    column: TextColumn,
    font_size: Pixels,
    line: Pixels,
    color: Hsla,
}

impl Formula {
    fn new(around: &Surroundings, cx: &App) -> Self {
        Self {
            column: around.column,
            font_size: around.font_size * FORMULA_SIZE,
            line: around.font_size * SENTENCE_LINE,
            color: cx.theme().colors().text,
        }
    }

    fn at_scale(&self, latex: &SharedString, scale: f32) -> Div {
        div()
            .flex_none()
            .text_size(self.font_size * scale)
            .line_height(self.line * scale)
            .child(display_formula(latex, self.column, self.color))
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
            .at_scale(latex, 1.)
            .font(self.column.font(cx))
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

    fn draw(&self, latex: &SharedString, size: Size<Pixels>, scale: f32) -> Div {
        self.at_scale(latex, scale)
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
