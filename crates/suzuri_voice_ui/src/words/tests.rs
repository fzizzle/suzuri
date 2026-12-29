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
    cx.update(|_, cx| cx.bind_keys([gpui::KeyBinding::new("f6", workspace::FocusNextPart, None)]));
    let text = long_sentence().repeat(6);
    desk.update_view(cx, |view, _, cx| {
        view.show_unsent(std::slice::from_ref(&text), cx)
    });
    wait(10_000, cx);
    let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn").bounds());
    let strip = bounds("unsent-strip", cx);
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
        still_recognising: false,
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
