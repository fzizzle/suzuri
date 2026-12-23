//! The words at the foot of the page: what the student said, in italics, and
//! what Claude is saying. They cover the page and move none of it.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use editor::{SoftWrap, TextOverlayContext};
use gpui::{
    AnyElement, App, Font, FontStyle, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, accesskit, canvas, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px,
};
use markdown_live_preview::{FormulaText, TextPart, display_formula, note_font, text_column};
use ui::{ActiveTheme as _, v_flex};

use crate::timings::{WORDS_APPEAR, WORDS_LEAVE};

pub(crate) const STRIP: &str = "suzuri-voice-words";
pub(crate) const SAID: &str = "suzuri-voice-said";
pub(crate) const SENTENCE: &str = "suzuri-voice-sentence";
pub(crate) const FORMULAS: &str = "suzuri-voice-formulas";

/// From here on the formulas have a place of their own beside the text.
const WIDE_PAGE: Pixels = px(1000.);
const BESIDE_TEXT: Pixels = px(48.);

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
    /// The height of the tallest words of this answer and the width of the page
    /// they were drawn on, so that nothing hops while it goes on.
    tallest: Rc<Cell<Pixels>>,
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
            tallest: Rc::default(),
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
                strip.tallest = before.tallest;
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
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let page_size = page.text_bounds.size;
        if self.page_width != page_size.width {
            self.page_width = page_size.width;
            self.tallest = Rc::default();
        }
        let shown = if cx.reduce_motion() {
            1.
        } else {
            self.fade.at(now)
        };
        let column = text_column(page, soft_wrap, window, cx);
        let overhang = RULE_OVERHANG.min(column.left);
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
                    .child(self.content(page, column.width, window, cx)),
            )
            .into_any_element()
    }

    fn content(
        &self,
        page: &TextOverlayContext,
        width: Pixels,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        let colors = cx.theme().colors();
        let sentence_line = font_size * SENTENCE_LINE;
        let sentence_lines = if self.words.stays {
            ANSWER_LINES
        } else {
            SENTENCE_LINES
        };
        let most_height =
            font_size * MOST_HEIGHT + sentence_line * (sentence_lines - SENTENCE_LINES);

        let said = (!self.said.is_empty()).then(|| {
            let size = font_size * SAID_SIZE;
            let line = font_size * SAID_LINE;
            let font = Font {
                style: FontStyle::Italic,
                ..note_font(cx)
            };
            div()
                .debug_selector(|| SAID.into())
                .flex_none()
                .max_h(line * SAID_LINES)
                .overflow_hidden()
                .italic()
                .text_size(size)
                .line_height(line)
                .child(
                    self.said
                        .render(colors.text_muted, space(&font, size, window), cx),
                )
        });
        let sentence = (!self.sentence.is_empty()).then(|| {
            let size = font_size * SENTENCE_SIZE;
            div()
                .id((SENTENCE, self.number))
                .debug_selector(|| SENTENCE.into())
                .flex_none()
                .max_h(sentence_line * sentence_lines)
                .map(|this| {
                    // This is the only place where a written answer stands.
                    if self.words.stays {
                        this.overflow_y_scroll()
                    } else {
                        this.overflow_hidden()
                    }
                })
                .text_size(size)
                .line_height(sentence_line)
                .child(
                    self.sentence
                        .render(colors.text, space(&note_font(cx), size, window), cx),
                )
        });
        let formulas = (!self.words.formulas.is_empty()).then(|| {
            v_flex()
                .debug_selector(|| FORMULAS.into())
                .overflow_hidden()
                .gap(px(8.))
                .text_size(font_size * FORMULA_SIZE)
                .children(
                    self.words
                        .formulas
                        .iter()
                        .map(|latex| display_formula(latex, colors.text, window, cx)),
                )
        });

        let tallest = self.tallest.clone();
        let measure = canvas(
            move |bounds, _, _| tallest.set(tallest.get().max(bounds.size.height)),
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let content = div()
            .relative()
            .flex()
            .w(width)
            .min_h(self.tallest.get())
            .max_h(most_height.min(page.text_bounds.size.height / 2.))
            .overflow_hidden();
        let content = if page.text_bounds.size.width > WIDE_PAGE {
            content
                .gap(BESIDE_TEXT)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .children(said)
                        .children(sentence),
                )
                .children(formulas.map(|formulas| {
                    formulas
                        .flex_none()
                        .self_center()
                        .items_end()
                        .max_w(width / 2.)
                }))
        } else {
            content
                .flex_col()
                .gap(px(4.))
                .children(said)
                // They give way when there is no room for everything.
                .children(
                    formulas.map(|formulas| formulas.w_full().min_h_0().py(px(4.)).items_center()),
                )
                .children(sentence)
        };
        content.child(measure).into_any_element()
    }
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
    use gpui::{Bounds, Entity, TestAppContext, VisualTestContext, point, size};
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
