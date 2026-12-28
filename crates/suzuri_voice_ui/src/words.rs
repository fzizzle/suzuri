//! The words at the foot of the page: what the student said, in italics, and
//! what Claude is saying, or a notice in their place. They cover the page and
//! move none of it.

use std::time::{Duration, Instant};

use editor::{Editor, TextOverlayContext};
use gpui::{
    AnyElement, App, AvailableSpace, Div, Entity, FocusHandle, Font, FontStyle, Hsla,
    InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels, Role, ScrollHandle,
    SharedString, Size, Stateful, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
    accesskit, div, linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px,
    relative, size,
};
use markdown_live_preview::{
    FormulaSizes, FormulaText, TextColumn, TextPart, display_formula, formula_sizes, text_column,
};
use ui::{ActiveTheme as _, h_flex, v_flex};
use util::ResultExt as _;

use crate::{
    TalkView,
    sentences::{NoticeAction, StripNotice},
    strip_keys::StripKeys,
    timings::{WORDS_APPEAR, WORDS_LEAVE},
};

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
        copy_index: Option<usize>,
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
            let index = copy_index.unwrap_or(0);
            let content = self.content(column.width, keys, index, view, window, cx);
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
        let name = if copy_index.is_some() {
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
        index: usize,
        view: &WeakEntity<TalkView>,
        window: &Window,
        cx: &App,
    ) -> Div {
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        let colors = cx.theme().colors();
        let detail = self.notice.detail.clone();
        let has_keyboard = keys.chosen(window).is_some();
        let sentence = div()
            .text_size(font_size * SENTENCE_SIZE)
            .line_height(font_size * SENTENCE_LINE)
            .text_color(colors.text)
            .child(self.notice.sentence.clone());
        if let Some(scroll) = &self.scroll {
            let focus = keys.handle(index);
            return v_flex()
                .w(width)
                .child(
                    h_flex()
                        .flex_none()
                        .justify_between()
                        .child(sentence)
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
                .children(
                    self.notice
                        .actions
                        .iter()
                        .enumerate()
                        .map(|(index, action)| {
                            let focus = has_keyboard.then(|| keys.handle(index)).flatten();
                            draw_action(*action, focus, view, window, cx)
                        }),
                )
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

#[cfg(test)]
mod tests {
    use editor::Editor;
    use gpui::{Bounds, Entity, Point, TestAppContext, VisualTestContext};
    use markdown_live_preview::reading::ToggleReadingMode;
    use pretty_assertions::assert_eq;

    use super::*;
    use suzuri_voice::{
        claude_code::INSTALL_PAGE,
        context::Summary,
        partner::ModelChoice,
        talk::{EndReason, Ending, Notice},
    };

    use crate::{
        UserRequest,
        line::LineLook,
        sentences::{Condition, notice},
        tests::{TestDesk, ask_about, draw, hide_gutter, set_user_settings},
        timings::WORDS_STAY,
    };

    fn text(text: &str) -> Vec<TextPart> {
        vec![TextPart::Text(text.to_string().into())]
    }

    fn words(said: &str, sentence: &str) -> Words {
        Words {
            said: text(said),
            sentence: text(sentence),
            spoken: sentence.to_string(),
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
    async fn test_the_words_stand_in_the_column_of_a_page(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        hide_gutter(cx);
        for mode in ["writing", "reading"] {
            show(words("Why?", &long_sentence()), &desk, cx);
            wait(160, cx);
            let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn"));
            let sentence = bounds(SENTENCE, cx);
            assert!(page.text_left() > page.bounds().left() + px(100.), "{mode}");
            assert!(
                (sentence.left() - page.text_left()).abs() < px(1.),
                "{mode}"
            );
            // As much room is left on the right of the column.
            let left = sentence.left() - page.bounds().left();
            let right = page.bounds().right() - sentence.right();
            assert!((left - right).abs() < px(1.), "{mode}: {left} and {right}");
            let strip = bounds(STRIP, cx);
            assert!((strip.left() - page.bounds().left()).abs() < px(0.1));
            cx.dispatch_action(ToggleReadingMode);
            draw(cx);
        }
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

    #[gpui::test]
    async fn test_a_long_written_answer_shows_that_it_goes_on(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        let written = |sentence: &str| Words {
            stays: true,
            ..words("Why?", sentence)
        };
        show(written(&long_sentence().repeat(3)), &desk, cx);
        wait(160, cx);
        let answer = bounds(SENTENCE, cx);
        let more = bounds(MORE, cx);
        assert_eq!(more.bottom(), answer.bottom());
        assert!(more.size.height < answer.size.height / 2.);
        wheel(answer.center(), px(-60.), cx);
        assert!(cx.debug_bounds(MORE).is_some());
        wheel(answer.center(), px(-6000.), cx);
        assert_eq!(cx.debug_bounds(MORE), None);

        show(written("Because it bends."), &desk, cx);
        assert_eq!(cx.debug_bounds(MORE), None);
        // What is spoken is not scrolled.
        show(words("Why?", &long_sentence().repeat(3)), &desk, cx);
        assert_eq!(cx.debug_bounds(MORE), None);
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
                        TextPart::Formula(r"\dfrac{P L^3}{48 E I}".into()),
                        TextPart::Text(" and the beam holds. ".into()),
                    ]
                })
                .collect::<Vec<_>>()
        };
        let mut row = px(0.);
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
            // All rows are as high as the first one, as each has a fraction in it.
            if count == 1 {
                row = whole;
                assert!(row > plain.1 / 3. + px(2.), "{row} is no taller than words");
            }
            if (whole - row * 3.).abs() < px(1.) {
                three_rows = true;
                assert!((shown - whole).abs() < px(0.6), "{shown} of {whole}");
            }
            assert!(shown < row * 3. + px(1.), "three rows at most");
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
    async fn test_the_words_replace_the_question_asked_again(cx: &mut TestAppContext) {
        const ASKED: &str = "mdlp-question-strip";
        let (desk, cx) = TestDesk::new(cx).await;
        ask_about("The plate cools.", "Asked.md", cx).await;
        let note = desk.open_text("Asked.md", "The plate cools.\n", cx).await;
        let before = bounds(ASKED, cx);
        desk.start(&note, cx);
        show(words("Why?", "Because it bends."), &desk, cx);
        wait(160, cx);
        assert!(cx.debug_bounds(ASKED).is_none());
        assert_eq!(bounds(STRIP, cx).bottom(), before.bottom());
        desk.update_view(cx, |view, _, cx| view.detach(cx));
        assert_eq!(bounds(ASKED, cx), before);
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
        spoken.push(TextPart::Formula("L^3".into()), "L cubed");
        show(spoken, &desk, cx);
        let nodes = cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("there is a tree");
        for part in ["Region", "Talk", "Why?", "It grows with L cubed"] {
            assert!(nodes.contains(part), "{part} is not in {nodes}");
        }
        assert!(!nodes.contains("L^3"), "{nodes}");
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
    async fn test_a_written_answer_is_laid_out_only_when_it_changes(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        set_user_settings(serde_json::json!({ "cursor_blink": false }), cx);
        let answer = |rounds: usize| Words {
            said: text("Why is it cubed?"),
            sentence: (0..rounds)
                .flat_map(|_| {
                    [
                        TextPart::Text("One length comes from the moment, and ".into()),
                        TextPart::Formula(r"\frac{L}{E I}".into()),
                        TextPart::Text(" from the bending. ".into()),
                    ]
                })
                .collect(),
            formulas: vec![DEFLECTION.into(), r"M = \frac{P L}{4}".into()],
            stays: true,
            ..Words::default()
        };
        let counts = |cx: &mut VisualTestContext| {
            desk.view.read_with(cx, |view, _| {
                let words = view.words.as_ref().expect("the answer stands there");
                (view.drawings, words.times_laid_out)
            })
        };
        // The student speaks, so the line is drawn again and again beside it.
        let speak = |cx: &mut VisualTestContext| {
            desk.update_view(cx, |view, _, cx| {
                view.set_look(Some(LineLook::Hearing), cx);
            });
            for tick in 0..100 {
                let level = if tick % 2 == 0 { 0.9 } else { 0.4 };
                desk.view.update(cx, |view, cx| view.set_level(level, cx));
                cx.executor().advance_clock(Duration::from_millis(33));
                cx.run_until_parked();
            }
        };

        show(answer(30), &desk, cx);
        wait(1_000, cx);
        assert_eq!(cx.debug_bounds("mdlp-layer-latex"), None, "it is typeset");
        let (drawn_before, laid_out_before) = counts(cx);
        speak(cx);
        let (drawn, laid_out) = counts(cx);
        assert!(drawn - drawn_before >= 90, "{}", drawn - drawn_before);
        assert_eq!(laid_out, laid_out_before);

        // Every other text and every other page is laid out once.
        show(answer(31), &desk, cx);
        assert_eq!(counts(cx).1, 1);
        let height = bounds(STRIP, cx).size.height;
        cx.simulate_resize(size(px(700.), px(800.)));
        draw(cx);
        assert_eq!(counts(cx).1, 2);
        assert_ne!(bounds(STRIP, cx).size.height, height);
        speak(cx);
        assert_eq!(counts(cx).1, 2);
    }

    #[gpui::test]
    async fn test_the_words_go_with_the_talk(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        show(with_formula(), &desk, cx);
        set_user_settings(serde_json::json!({ "disable_ai": true }), cx);
        assert_eq!(cx.debug_bounds(STRIP), None);
        assert_eq!(sentence(&desk, cx), None);
    }

    fn tell(condition: Condition, desk: &TestDesk, cx: &mut VisualTestContext) {
        let notice = notice(&condition, &ModelChoice::ClaudeByLength);
        desk.update_view(cx, |view, _, cx| view.show_notice(Some(notice), cx));
    }

    fn told(desk: &TestDesk, cx: &mut VisualTestContext) -> Option<String> {
        cx.read(|cx| {
            let strip = desk.view.read(cx).notice.as_ref()?;
            Some(strip.notice.sentence.to_string())
        })
    }

    fn offline() -> Condition {
        Condition::Talk(Notice::Offline { asks_later: true })
    }

    fn started() -> Condition {
        Condition::Started(Summary {
            title: "Exercise 2".into(),
            pictures: 1,
            notes: Vec::new(),
        })
    }

    fn downloading(done: u64) -> Condition {
        Condition::Downloading {
            done: done * 1_000_000,
            total: 460_000_000,
        }
    }

    fn files_missing() -> Condition {
        Condition::SpeechFilesMissing {
            bytes: 460_000_000,
            to: "Claude".into(),
        }
    }

    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let place = bounds(selector, cx).center();
        cx.simulate_click(place, gpui::Modifiers::none());
        draw(cx);
    }

    #[gpui::test]
    async fn test_a_notice_stands_alone_and_moves_nothing(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        let top = |cx: &mut VisualTestContext| {
            note.update(cx, |note, cx| {
                let drawn = note.drawn_text().expect("drawn");
                (
                    drawn.row_bounds(editor::display_map::DisplayRow(0)),
                    note.scroll_position(cx),
                )
            })
        };
        let before = top(cx);
        tell(files_missing(), &desk, cx);
        wait(160, cx);
        assert_eq!(top(cx), before);
        let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn").bounds());
        let strip = bounds(NOTICE, cx);
        assert!((strip.bottom() - page.bottom()).abs() < px(0.1));
        let (download, not_now) = (bounds("Download", cx), bounds("Not now", cx));
        assert_eq!(download.top(), not_now.top());
        assert!(download.right() + BETWEEN_ACTIONS <= not_now.left() + px(0.1));
        assert_eq!(cx.debug_bounds(RULE_DONE), None);
        frames(cx);
        assert_eq!(frames(cx), 0);

        desk.update_view(cx, |view, _, cx| view.show_notice(None, cx));
        wait(220, cx);
        assert_eq!(cx.debug_bounds(NOTICE), None);
        frames(cx);
        assert_eq!(frames(cx), 0);
    }

    #[gpui::test]
    async fn test_the_download_fills_the_rule(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        for done in [0, 115, 230, 460] {
            tell(downloading(done), &desk, cx);
            let rule = bounds(RULE_LINE, cx);
            let filled = bounds(RULE_DONE, cx);
            assert_eq!(filled.origin, rule.origin);
            assert_eq!(filled.size.height, px(2.));
            let share = filled.size.width / rule.size.width;
            assert!((share - done as f32 / 460.).abs() < 0.002, "{share}");
        }
    }

    #[gpui::test]
    async fn test_the_start_sentence_leaves_after_four_seconds_or_when_speech_begins(
        cx: &mut TestAppContext,
    ) {
        let (desk, _, cx) = talk(cx).await;
        let look = |look, cx: &mut VisualTestContext| {
            desk.update_view(cx, |view, _, cx| view.set_look(Some(look), cx))
        };
        look(LineLook::Listening, cx);
        tell(started(), &desk, cx);
        wait(3_900, cx);
        assert!(cx.debug_bounds(NOTICE).is_some());
        wait(100, cx);
        wait(220, cx);
        assert_eq!(cx.debug_bounds(NOTICE), None);

        tell(started(), &desk, cx);
        look(LineLook::Hearing, cx);
        wait(220, cx);
        assert_eq!(cx.debug_bounds(NOTICE), None);

        // What is wrong stays until the talk says that it is over.
        look(LineLook::Listening, cx);
        tell(offline(), &desk, cx);
        look(LineLook::Hearing, cx);
        wait(60_000, cx);
        assert!(cx.debug_bounds(NOTICE).is_some());
    }

    #[gpui::test]
    async fn the_unsent_words_can_be_read_and_copied(cx: &mut TestAppContext) {
        let (desk, note, cx) = talk(cx).await;
        cx.update(|_, cx| {
            cx.bind_keys([gpui::KeyBinding::new("f6", workspace::FocusNextPart, None)])
        });
        let text = long_sentence().repeat(6);
        tell(
            Condition::Ended(Ending {
                reason: EndReason::Asked,
                questions: 0,
                lasted: Duration::ZERO,
                not_sent: Some(text.clone()),
            }),
            &desk,
            cx,
        );
        wait(10_000, cx);
        let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn").bounds());
        let strip = bounds(NOTICE, cx);
        assert!(
            strip.size.height <= page.size.height / 2. + px(1.),
            "{strip:?} {page:?}"
        );
        let top = bounds("unsent-text", cx).top();
        wheel(strip.center(), px(-60.), cx);
        assert_eq!(bounds("unsent-text", cx).top(), top - px(60.));
        cx.simulate_keystrokes("f6 pagedown");
        draw(cx);
        assert!(bounds("unsent-text", cx).top() < top - px(60.));
        cx.simulate_keystrokes("end");
        draw(cx);
        assert!(bounds("unsent-text", cx).bottom() <= strip.bottom());
        assert_eq!(note.update(cx, |note, cx| note.scroll_position(cx)).y, 0.);
        cx.simulate_keystrokes("enter");
        assert_eq!(cx.read(|cx| cx.read_from_clipboard()?.text()), Some(text));
    }

    #[gpui::test]
    async fn test_the_end_sentence_leaves_after_eight_seconds(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        let ending = Ending {
            reason: EndReason::Asked,
            questions: 6,
            lasted: Duration::from_secs(300),
            not_sent: None,
        };
        tell(Condition::Ended(ending), &desk, cx);
        assert_eq!(
            told(&desk, cx).as_deref(),
            Some("Six questions in five minutes.")
        );
        wait(7_900, cx);
        assert!(cx.debug_bounds(NOTICE).is_some());
        wait(100, cx);
        wait(220, cx);
        assert_eq!(cx.debug_bounds(NOTICE), None);
        frames(cx);
        assert_eq!(frames(cx), 0);
    }

    #[gpui::test]
    async fn test_one_sentence_at_a_time(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        tell(started(), &desk, cx);
        wait(3_000, cx);
        tell(offline(), &desk, cx);
        wait(20_000, cx);
        assert!(
            told(&desk, cx).is_some_and(|sentence| sentence.starts_with("No internet.")),
            "the time of the one before does not count for it"
        );

        // Words and notices take each other's place, without a gap.
        show(words("Why?", "Because it bends."), &desk, cx);
        assert_eq!(cx.debug_bounds(NOTICE), None);
        assert_eq!(shown(&desk, cx), 1.);
        finish(&desk, cx);
        tell(offline(), &desk, cx);
        assert_eq!(cx.debug_bounds(STRIP), None);
        wait(20_000, cx);
        assert!(cx.debug_bounds(NOTICE).is_some());

        desk.update_view(cx, |view, _, cx| view.clear_words(cx));
        show(Words::default(), &desk, cx);
        wait(220, cx);
        assert!(cx.debug_bounds(NOTICE).is_some(), "it is no words");
    }

    #[gpui::test]
    async fn test_news_of_the_download_gives_way_and_comes_back(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        tell(downloading(100), &desk, cx);
        show(words("Why?", "Because it bends."), &desk, cx);
        tell(downloading(101), &desk, cx);
        assert_eq!(sentence(&desk, cx).as_deref(), Some("Because it bends."));
        assert_eq!(cx.debug_bounds(NOTICE), None);
        desk.update_view(cx, |view, _, cx| view.clear_words(cx));
        wait(220, cx);
        tell(downloading(102), &desk, cx);
        assert!(cx.debug_bounds(RULE_DONE).is_some());

        tell(Condition::Talk(Notice::Quiet), &desk, cx);
        tell(downloading(103), &desk, cx);
        assert_eq!(cx.debug_bounds(RULE_DONE), None);
        wait(6_000, cx);
        wait(220, cx);
        tell(downloading(104), &desk, cx);
        click("Stop", cx);
        assert_eq!(desk.requests(), [UserRequest::StopDownload]);
    }

    #[gpui::test]
    async fn test_an_action_sends_its_request(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        for (condition, action, request, leaves) in [
            (files_missing(), "Download", UserRequest::Download, true),
            (files_missing(), "Not now", UserRequest::End, true),
            (downloading(3), "Stop", UserRequest::StopDownload, true),
            (
                Condition::WhatIsSent {
                    to: "Claude".into(),
                },
                "Go on",
                UserRequest::Agree,
                true,
            ),
            (
                Condition::Talk(Notice::SignIn),
                "Sign in",
                UserRequest::SignIn,
                false,
            ),
        ] {
            tell(condition, &desk, cx);
            click(action, cx);
            assert_eq!(desk.requests(), [request]);
            if leaves {
                click(action, cx);
                assert_eq!(desk.requests(), [], "{action} is on its way out");
            }
            wait(220, cx);
            assert_eq!(cx.debug_bounds(NOTICE).is_none(), leaves, "{action}");
        }
    }

    #[gpui::test]
    async fn test_how_to_install_opens_the_page(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        tell(Condition::Talk(Notice::NotInstalled), &desk, cx);
        click("How to install it", cx);
        assert_eq!(cx.opened_url().as_deref(), Some(INSTALL_PAGE));
        assert_eq!(desk.requests(), []);
        assert!(cx.debug_bounds(NOTICE).is_some());
    }

    #[gpui::test]
    async fn test_what_can_be_done_is_in_reach_in_a_small_window(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        cx.simulate_resize(size(px(420.), px(400.)));
        tell(files_missing(), &desk, cx);
        wait(160, cx);
        let strip = bounds(NOTICE, cx);
        for action in ["Download", "Not now"] {
            let action = bounds(action, cx);
            assert!(action.right() <= strip.right() && action.bottom() <= strip.bottom());
        }
        assert!(strip.top() >= px(0.));
    }

    #[gpui::test]
    async fn test_a_notice_is_read_out(cx: &mut TestAppContext) {
        let (desk, _, cx) = talk(cx).await;
        cx.simulate_accessibility_activation();
        tell(files_missing(), &desk, cx);
        let nodes = cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("there is a tree");
        for part in ["460 MB, once.", "Your voice stays here.", "Not now"] {
            assert!(nodes.contains(part), "{part} is not in {nodes}");
        }
    }
}
