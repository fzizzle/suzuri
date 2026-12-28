use std::cell::{Cell, RefCell};

use super::*;
use crate::{
    formula_text::{FormulaText, TextPart, display_formula, set_layer_formulas},
    page_layer::{LayerElements, LayerOwner, PageLayer, covered_foot, set_page_layer, text_column},
    question_strip::{Strip, show_asked_again},
};
use editor::{SelectionEffects, TextOverlayContext, actions::Cancel};
use gpui::{Bounds, px};

const STRIP: &str = "mdlp-question-strip";
const OVER_PAGE: &str = "test-over-page";
const FOOT: &str = "test-foot";
const FORMULA: &str = "mdlp-layer-formula";
const LATEX: &str = "mdlp-layer-latex";
const WORDS: &str = "test-words";

const NOTE: &str = indoc::indoc! {r"
    ˇThe plate cools.

    So the flux goes to 0.

    Then it is still.
"};
const FLUX_ROW: u32 = 2;

struct TestLayer {
    draws: Cell<bool>,
    /// How many presses of Escape put something away.
    to_dismiss: Cell<usize>,
    presses: Cell<usize>,
    text: FormulaText,
    formula: RefCell<Option<SharedString>>,
    width: Pixels,
}

impl TestLayer {
    fn new(to_dismiss: usize) -> Self {
        Self {
            draws: Cell::new(true),
            to_dismiss: Cell::new(to_dismiss),
            presses: Cell::new(0),
            text: FormulaText::new(&[]),
            formula: RefCell::new(None),
            width: px(300.),
        }
    }
}

impl PageLayer for TestLayer {
    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        if !self.draws.get() {
            return LayerElements::default();
        }
        let column = text_column(page, editor, window, cx);
        let color = gpui::black();
        LayerElements {
            over_page: Some(
                div()
                    .debug_selector(|| OVER_PAGE.into())
                    .ml(column.left)
                    .w(px(2.))
                    .h(px(20.))
                    .into_any_element(),
            ),
            foot: Some(
                v_flex()
                    .debug_selector(|| FOOT.into())
                    .w_full()
                    .min_h(px(40.))
                    .child(div().debug_selector(|| WORDS.into()).w(self.width).child(
                        self.text.render(
                            column,
                            &column.font(cx),
                            window.text_style().font_size.to_pixels(window.rem_size()),
                            color,
                            px(5.),
                            window,
                            cx,
                        ),
                    ))
                    .children(self.formula.borrow().as_ref().map(|latex| {
                        div()
                            .w(self.width)
                            .child(display_formula(latex, column, color))
                    }))
                    .into_any_element(),
            ),
        }
    }

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        self.presses.set(self.presses.get() + 1);
        let to_dismiss = self.to_dismiss.get();
        if to_dismiss == 1 {
            self.draws.set(false);
        }
        self.to_dismiss.set(to_dismiss.saturating_sub(1));
        to_dismiss > 0
    }
}

async fn open(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(note);
    draw(&mut cx);
    cx
}

fn draw(cx: &mut EditorTestContext) {
    cx.executor().run_until_parked();
    cx.cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.executor().run_until_parked();
}

fn press(cx: &mut EditorTestContext, action: impl gpui::Action) {
    cx.dispatch_action(action);
    draw(cx);
}

fn attach(layer: TestLayer, cx: &mut EditorTestContext) -> Rc<TestLayer> {
    let layer = Rc::new(layer);
    cx.update_editor(|editor, _, cx| {
        let display = layer.formula.borrow().iter().cloned().collect::<Vec<_>>();
        set_page_layer(editor, LayerOwner::Voice, Some(layer.clone()), cx);
        set_layer_formulas(editor, LayerOwner::Voice, &[&layer.text], &display, cx);
    });
    draw(cx);
    layer
}

fn detach(cx: &mut EditorTestContext) {
    cx.update_editor(|editor, _, cx| set_page_layer(editor, LayerOwner::Voice, None, cx));
    draw(cx);
}

fn ask_again(row: u32, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let line_text = snapshot
            .text()
            .lines()
            .nth(row as usize)
            .expect("the row is in the note")
            .to_string();
        let strip = Strip::AskedAgain {
            question: "why?".into(),
            line: snapshot.anchor_after(Point::new(row, 0)),
            line_text: line_text.into(),
        };
        show_asked_again(editor, Some(strip), cx);
    });
    draw(cx);
}

fn has_sheet(cx: &mut EditorTestContext) -> bool {
    cx.update_editor(|editor, _, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon.sheet.is_some()
    })
}

fn bounds(selector: &'static str, cx: &mut EditorTestContext) -> Bounds<Pixels> {
    cx.cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
}

fn page(cx: &mut EditorTestContext) -> Bounds<Pixels> {
    cx.update_editor(|editor, _, _| *editor.last_bounds().expect("drawn"))
}

/// Where the text of each row starts, with how far the page is scrolled.
fn text_places(cx: &mut EditorTestContext) -> (Vec<Option<gpui::Point<Pixels>>>, f64) {
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let places = (0..=snapshot.max_point().row().0)
            .map(|row| {
                let start = editor::DisplayPoint::new(editor::display_map::DisplayRow(row), 0);
                editor.display_to_pixel_point(start, &snapshot, window, cx)
            })
            .collect();
        (places, editor.scroll_position(cx).y)
    })
}

#[gpui::test]
async fn test_the_question_asked_again_waits_for_the_foot(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    ask_again(FLUX_ROW, &mut cx);
    let before = bounds(STRIP, &mut cx);

    let layer = attach(TestLayer::new(0), &mut cx);
    assert_eq!(cx.cx.debug_bounds(STRIP), None);
    let foot = bounds(FOOT, &mut cx);
    assert_eq!(foot.bottom(), before.bottom());
    assert_eq!((foot.left(), foot.right()), (before.left(), before.right()));
    let page = page(&mut cx);
    let line = bounds(OVER_PAGE, &mut cx);
    assert_eq!(line.top(), page.top());
    assert!(line.left() > page.left(), "it starts where the text does");

    layer.draws.set(false);
    draw(&mut cx);
    assert_eq!(cx.cx.debug_bounds(FOOT), None);
    assert_eq!(bounds(STRIP, &mut cx), before);

    detach(&mut cx);
    assert_eq!(bounds(STRIP, &mut cx), before);
}

#[gpui::test]
async fn test_the_pinned_question_stays_at_the_top_with_a_layer(cx: &mut TestAppContext) {
    let work = "working\n".repeat(60);
    let note = format!("## Exercise 1\n\nFind it.\n\n### Step\n{work}ˇlast\n{work}");
    let mut cx = open(&note, cx).await;
    cx.dispatch_action(crate::question_strip::TogglePinnedQuestion);
    cx.update_editor(|editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., 20.), window, cx);
    });
    draw(&mut cx);
    let before = bounds(STRIP, &mut cx);

    attach(TestLayer::new(0), &mut cx);
    assert_eq!(bounds(STRIP, &mut cx), before);
    let page = page(&mut cx);
    assert_eq!(before.top(), page.top());
    assert_eq!(bounds(FOOT, &mut cx).bottom(), page.bottom());

    // A click still gets to the question.
    click_debug_element(&mut cx, STRIP);
    draw(&mut cx);
    let cursor = cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        editor.selections.newest::<Point>(&snapshot).head()
    });
    assert_eq!(cursor, Point::new(0, 0));
}

#[gpui::test]
async fn test_a_layer_does_not_move_the_text(cx: &mut TestAppContext) {
    let mut cx = open(&format!("{NOTE}\n{}", "more\n\n".repeat(60)), cx).await;
    let before = text_places(&mut cx);
    assert!(before.0.iter().flatten().count() > 5);
    attach(TestLayer::new(0), &mut cx);
    assert_eq!(text_places(&mut cx), before);
    detach(&mut cx);
    assert_eq!(text_places(&mut cx), before);
}

#[gpui::test]
async fn test_escape_closes_the_layer_first(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    ask_again(FLUX_ROW, &mut cx);
    press(&mut cx, ToggleSheet);
    assert!(has_sheet(&mut cx));
    let layer = attach(TestLayer::new(1), &mut cx);

    press(&mut cx, Cancel);
    assert_eq!((layer.presses.get(), layer.to_dismiss.get()), (1, 0));
    assert!(cx.cx.debug_bounds(STRIP).is_some());
    assert!(has_sheet(&mut cx));
    press(&mut cx, Cancel);
    assert_eq!(cx.cx.debug_bounds(STRIP), None);
    assert!(!has_sheet(&mut cx), "it was laid for the question");

    press(&mut cx, ToggleSheet);
    assert!(has_sheet(&mut cx));
    layer.draws.set(true);
    layer.to_dismiss.set(1);
    press(&mut cx, Cancel);
    assert!(has_sheet(&mut cx));
    press(&mut cx, Cancel);
    assert!(!has_sheet(&mut cx));
}

#[gpui::test]
async fn test_escape_closes_a_menu_before_the_layer(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    let layer = attach(TestLayer::new(1), &mut cx);
    let word = Point::new(0, 0)..Point::new(0, 3);
    let cursors = [0, FLUX_ROW].map(|row| Point::new(row, 0)..Point::new(row, 0));
    for ranges in [vec![word], cursors.to_vec()] {
        cx.update_editor(|editor, window, cx| {
            editor.change_selections(SelectionEffects::default(), window, cx, |selections| {
                selections.select_ranges(ranges);
            });
        });
        press(&mut cx, Cancel);
        cx.update_editor(|editor, _, cx| {
            let snapshot = editor.display_snapshot(cx);
            assert_eq!(editor.selections.count(), 1);
            assert!(!editor.has_non_empty_selection(&snapshot));
        });
    }

    cx.update_editor(|editor, window, cx| {
        let snippet = editor::actions::InsertSnippet {
            language: None,
            name: None,
            snippet: Some("x$1y$2".into()),
        };
        editor.insert_snippet_at_selections(&snippet, window, cx);
    });
    press(&mut cx, Cancel);
    assert_eq!(layer.presses.get(), 0);
    press(&mut cx, Cancel);
    assert_eq!((layer.presses.get(), layer.to_dismiss.get()), (1, 0));
}

#[gpui::test]
async fn test_escape_closes_the_layer_over_a_cursor_that_nobody_sees(cx: &mut TestAppContext) {
    let note = "ˇ---\nlang: en\n---\nBefore\n\n$$\n\\frac{a}{b}\n$$\n\nAfter\n";
    let mut cx = open(note, cx).await;
    let is_widened = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| {
            let snapshot = editor.display_snapshot(cx);
            editor.has_non_empty_selection(&snapshot)
        })
    };

    // In the properties, which stay drawn in writing too.
    for _ in 0..2 {
        assert!(is_widened(&mut cx));
        let layer = attach(TestLayer::new(1), &mut cx);
        press(&mut cx, Cancel);
        assert_eq!(layer.to_dismiss.get(), 0);
        ask_again(3, &mut cx);
        assert!(cx.cx.debug_bounds(STRIP).is_some());
        press(&mut cx, Cancel);
        assert_eq!(cx.cx.debug_bounds(STRIP), None);
        press(&mut cx, crate::reading::ToggleReadingMode);
    }

    // On a page, where a click on a formula selects all of its source.
    press(&mut cx, crate::reading::ToggleReadingMode);
    let formula = Point::new(5, 0)..Point::new(7, 2);
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(SelectionEffects::default(), window, cx, |selections| {
            selections.select_ranges([formula]);
        });
    });
    draw(&mut cx);
    assert!(is_widened(&mut cx));
    let layer = attach(TestLayer::new(1), &mut cx);
    press(&mut cx, Cancel);
    assert_eq!(layer.to_dismiss.get(), 0);
}

#[gpui::test]
async fn test_escape_passes_on_when_the_layer_has_nothing(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    press(&mut cx, ToggleSheet);
    let layer = attach(TestLayer::new(0), &mut cx);
    press(&mut cx, Cancel);
    assert_eq!(layer.presses.get(), 1);
    assert!(!has_sheet(&mut cx));
}

fn asks_for(latex: &str, cx: &mut EditorTestContext) -> bool {
    cx.update_editor(|editor, _, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon.math_keys.iter().any(|key| key.source == latex)
    })
}

#[gpui::test]
async fn test_a_layers_formula_is_typeset_and_kept(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    let layer = Rc::new(TestLayer {
        text: FormulaText::new(&[
            TextPart::Text("so ".into()),
            TextPart::Formula("q = 0".into()),
        ]),
        formula: RefCell::new(Some(r"\frac{a}{b}".into())),
        ..TestLayer::new(0)
    });
    cx.update_editor(|editor, _, cx| {
        set_page_layer(editor, LayerOwner::Voice, Some(layer.clone()), cx);
    });
    draw(&mut cx);
    assert!(cx.cx.debug_bounds(LATEX).is_some());
    assert_eq!(cx.cx.debug_bounds(FORMULA), None);

    cx.update_editor(|editor, _, cx| {
        set_layer_formulas(
            editor,
            LayerOwner::Voice,
            &[&layer.text],
            &[r"\frac{a}{b}".into()],
            cx,
        );
    });
    draw(&mut cx);
    let size = bounds(FORMULA, &mut cx).size;
    assert!(size.height > size.width, "{size:?}");
    assert_eq!(cx.cx.debug_bounds(LATEX), None);

    cx.update_editor(|editor, window, cx| editor.insert("New. ", window, cx));
    draw(&mut cx);
    assert_eq!(bounds(FORMULA, &mut cx).size, size);
    assert!(asks_for("q = 0", &mut cx));
    // The source has no formulas of its own, but the layer still has.
    press(&mut cx, ToggleLivePreview);
    assert_eq!(bounds(FORMULA, &mut cx).size, size);
    press(&mut cx, ToggleLivePreview);

    // A new set takes the place of the last one, and none is left behind.
    cx.update_editor(|editor, _, cx| {
        set_layer_formulas(editor, LayerOwner::Voice, &[], &[r"\frac{a}{b}".into()], cx);
        recompute(editor, cx);
    });
    draw(&mut cx);
    assert!(!asks_for("q = 0", &mut cx));
    assert!(asks_for(r"\frac{a}{b}", &mut cx));
    detach(&mut cx);
    cx.update_editor(|editor, _, cx| recompute(editor, cx));
    assert!(!asks_for(r"\frac{a}{b}", &mut cx));
}

#[gpui::test]
async fn test_a_layers_wide_formula_is_drawn_smaller(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    let latex = "a + b + c + d + e + f + g + h + i + j";
    let sizes = [px(1000.), px(120.)].map(|width| {
        attach(
            TestLayer {
                formula: RefCell::new(Some(latex.into())),
                width,
                ..TestLayer::new(0)
            },
            &mut cx,
        );
        bounds(FORMULA, &mut cx).size
    });
    let [whole, narrow] = sizes;
    assert!(
        whole.width > px(120.) && whole.width < px(1000.),
        "{sizes:?}"
    );
    assert_eq!(narrow.width, px(120.));
    let ratio = |size: gpui::Size<Pixels>| size.width / size.height;
    assert!((ratio(whole) / ratio(narrow) - 1.).abs() < 0.1, "{sizes:?}");
}

/// Each word as text, with formulas between `<` and `>`.
fn drawn(text: &FormulaText) -> Vec<String> {
    use crate::question_strip::Piece;
    text.words
        .iter()
        .map(|word| {
            word.iter()
                .map(|piece| match piece {
                    Piece::Text { text, .. } => text.to_string(),
                    Piece::Math(key) => format!("<{}>", key.source),
                })
                .collect()
        })
        .collect()
}

#[test]
fn test_dollars_and_stars_in_text_parts_stay_as_they_are() {
    let text = |parts: &[TextPart]| drawn(&FormulaText::new(parts));
    for plain in [
        "costs $3 and $5",
        "a*b*c",
        "1. **so** `x`",
        "[[a]] \u{e000}",
    ] {
        let words = plain.split(' ').collect::<Vec<_>>();
        assert_eq!(text(&[TextPart::Text(plain.into())]), words, "{plain}");
    }
    assert_eq!(
        text(&[
            TextPart::Text("The force (".into()),
            TextPart::Formula(" F ".into()),
            TextPart::Text("), then".into()),
            TextPart::Text(" ".into()),
            TextPart::Formula("m a".into()),
        ]),
        ["The", "force", "(<F>),", "then", "<m a>"]
    );
    assert!(FormulaText::new(&[]).is_empty());
    assert!(
        FormulaText::new(&[TextPart::Text(" ".into()), TextPart::Formula("".into())]).is_empty()
    );
}

#[gpui::test]
async fn test_words_go_on_to_the_next_row(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    let heights = [px(1000.), px(100.)].map(|width| {
        attach(
            TestLayer {
                text: FormulaText::new(&[TextPart::Text("one two three four five six".into())]),
                width,
                ..TestLayer::new(0)
            },
            &mut cx,
        );
        bounds(WORDS, &mut cx).size.height
    });
    assert!(heights[1] >= heights[0] * 2., "{heights:?}");
}

#[gpui::test]
async fn test_a_callout_body_has_no_layer(cx: &mut TestAppContext) {
    let mut cx = open("ˇintro\n\n> [!note] One\n> text\n", cx).await;
    let editor = cx.editor.clone();
    let bodies = callout_body_editors(&editor, &mut cx.cx);
    assert_eq!(bodies.len(), 1);
    bodies[0].update(&mut cx.cx, |body, cx| {
        set_page_layer(
            body,
            LayerOwner::Voice,
            Some(Rc::new(TestLayer::new(0))),
            cx,
        );
        set_layer_formulas(body, LayerOwner::Voice, &[], &["x".into()], cx);
        let addon = body.addon::<LivePreviewAddon>().expect("live preview");
        assert!(addon.page_layer.is_none());
        assert!(addon.layer_formulas.is_empty());
    });
    draw(&mut cx);
    assert_eq!(cx.cx.debug_bounds(FOOT), None);

    attach(TestLayer::new(0), &mut cx);
    assert_eq!(bounds(FOOT, &mut cx).bottom(), page(&mut cx).bottom());
}

#[gpui::test]
async fn test_the_end_of_a_page_is_not_under_a_layer(cx: &mut TestAppContext) {
    let note = (0..80)
        .map(|index| format!("Line {index}.\n\n"))
        .collect::<String>();
    let mut cx = open(&format!("ˇ{note}Last."), cx).await;
    press(&mut cx, crate::reading::ToggleReadingMode);
    attach(TestLayer::new(0), &mut cx);

    press(&mut cx, editor::actions::MoveToEnd);
    let foot = cx.cx.debug_bounds(FOOT).expect("the layer is drawn");
    let last = cx.update_editor(|editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let end = map
            .buffer_snapshot()
            .anchor_after(MultiBufferOffset(note.len()));
        editor
            .window_y_of_text(end, &map, window, cx)
            .expect("the note is drawn")
    });
    assert!((last.end - foot.top()).abs() < px(2.), "{last:?} {foot:?}");

    // Without the layer the page ends at its foot again.
    detach(&mut cx);
    press(&mut cx, editor::actions::MoveToBeginning);
    press(&mut cx, editor::actions::MoveToEnd);
    let last = cx.update_editor(|editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let end = map
            .buffer_snapshot()
            .anchor_after(MultiBufferOffset(note.len()));
        editor
            .window_y_of_text(end, &map, window, cx)
            .expect("the note is drawn")
    });
    assert!((last.end - foot.bottom()).abs() < px(2.), "{last:?}");
}

#[gpui::test]
async fn test_a_match_is_not_left_under_a_layer(cx: &mut TestAppContext) {
    let note = (0..80)
        .map(|index| format!("Line {index}.\n\n"))
        .collect::<String>();
    let mut cx = open(&format!("ˇ{note}"), cx).await;
    press(&mut cx, crate::reading::ToggleReadingMode);
    let layer = TestLayer {
        text: FormulaText::new(&[TextPart::Text("many words ".repeat(60).into())]),
        ..TestLayer::new(0)
    };
    attach(layer, &mut cx);
    let foot = bounds(FOOT, &mut cx);
    // The editor itself keeps a match clear of the edge of the page.
    assert!(foot.size.height > px(200.), "{foot:?}");
    let place_of = |index: usize, cx: &mut EditorTestContext| {
        let start = note.find(&format!("Line {index}.")).expect("in the note");
        let start = MultiBufferOffset(start);
        cx.update_editor(|editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let start = map.buffer_snapshot().anchor_after(start);
            let place = editor.window_y_of_text(start, &map, window, cx);
            place.expect("the note is drawn")
        })
    };
    let covered = (0..80)
        .find(|index| place_of(*index, &mut cx).end > foot.top() + px(5.))
        .expect("the page goes on");
    assert!(place_of(covered, &mut cx).start < foot.bottom());

    let start = note.find(&format!("Line {covered}.")).expect("in the note");
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let found = snapshot.anchor_before(MultiBufferOffset(start))
            ..snapshot.anchor_after(MultiBufferOffset(start + 4));
        let matches = [found];
        editor.update_matches(&matches, Some(0), Default::default(), window, cx);
        editor.activate_match(0, &matches, Default::default(), window, cx);
    });
    for _ in 0..5 {
        cx.cx.update(|window, cx| window.simulate_next_frame(cx));
        draw(&mut cx);
    }
    let found = place_of(covered, &mut cx);
    assert!(found.end < foot.top(), "{found:?} {foot:?}");
}

#[gpui::test]
async fn test_a_turned_page_passes_nothing_under_a_layer(cx: &mut TestAppContext) {
    // The page is there at once.
    cx.update(|cx| cx.set_reduce_motion(true));
    let note = (0..120)
        .map(|index| format!("Line {index}.\n\n"))
        .collect::<String>();
    let mut cx = open(&format!("ˇ{note}"), cx).await;
    press(&mut cx, crate::reading::ToggleReadingMode);
    let layer = TestLayer {
        text: FormulaText::new(&[TextPart::Text("many words ".repeat(60).into())]),
        ..TestLayer::new(0)
    };
    attach(layer, &mut cx);
    let foot = bounds(FOOT, &mut cx);
    assert!(foot.size.height > px(200.), "{foot:?}");
    let page = page(&mut cx);
    // The first and the last line that can be read in full.
    let lines_read = |cx: &mut EditorTestContext| {
        draw(cx);
        cx.update_editor(|editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let mut read = (0..120).filter(|index| {
                let start = note.find(&format!("Line {index}.")).expect("in the note");
                let start = map.buffer_snapshot().anchor_after(MultiBufferOffset(start));
                let place = editor.window_y_of_text(start, &map, window, cx);
                place.is_some_and(|y| y.start >= page.top() && y.end <= foot.top())
            });
            let first = read.next().expect("a line is on the page");
            (first, read.last().unwrap_or(first))
        })
    };

    let (first, last) = lines_read(&mut cx);
    assert_eq!(first, 0);
    press(&mut cx, editor::actions::MovePageDown::default());
    let (next_first, next_last) = lines_read(&mut cx);
    assert!(next_first <= last + 1, "{last}, then {next_first}");
    assert!(next_last > last, "the page was turned");
    press(&mut cx, editor::actions::MovePageDown::default());
    let (later_first, _) = lines_read(&mut cx);
    assert!(
        later_first <= next_last + 1,
        "{next_last}, then {later_first}"
    );
    press(&mut cx, editor::actions::MovePageUp::default());
    let (_, before_last) = lines_read(&mut cx);
    assert!(
        before_last + 1 >= later_first,
        "{later_first}, then {before_last}"
    );
}

#[gpui::test]
async fn test_a_turned_page_leaves_out_a_question_asked_again_once(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let note = (0..120)
        .map(|index| format!("Line {index}.\n\n"))
        .collect::<String>();
    let mut cx = open(&format!("ˇ{note}"), cx).await;
    press(&mut cx, crate::reading::ToggleReadingMode);
    ask_again(2, &mut cx);
    let covered = bounds(STRIP, &mut cx).size.height;
    let page = page(&mut cx);
    let top_of_note = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let place = editor.window_y_of_text(Anchor::Min, &map, window, cx);
            place.expect("the note is drawn").start
        })
    };
    let before = top_of_note(&mut cx);

    press(&mut cx, editor::actions::MovePageDown::default());
    let moved = before - top_of_note(&mut cx);
    let seen = page.size.height - covered;
    assert!(moved < seen && moved > seen - px(120.), "{moved} of {seen}");
    press(&mut cx, editor::actions::MovePageUp::default());
    let back = before - top_of_note(&mut cx);
    assert!(back.abs() < px(2.), "{back} from where it was");
}

/// Presses Down until the sheet is moved, and returns where the last line that shows is then.
fn uncover(cx: &mut EditorTestContext) -> Range<Pixels> {
    let covered_from = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, _| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            addon.sheet.as_ref().map(|sheet| sheet.from)
        })
    };
    let before = covered_from(cx).expect("the sheet is laid");
    for _ in 0..200 {
        press(cx, zed_actions::editor::MoveDown);
        let Some(from) = covered_from(cx) else {
            panic!("the note is over");
        };
        if from != before {
            return cx.update_editor(|editor, window, cx| {
                let map = editor.display_snapshot(cx);
                let place = editor.window_y_of_text(from, &map, window, cx);
                place.expect("the note is drawn")
            });
        }
    }
    panic!("nothing was uncovered");
}

#[gpui::test]
async fn test_what_is_uncovered_on_a_page_is_not_under_a_layer(cx: &mut TestAppContext) {
    let note = (0..80)
        .map(|index| format!("Line {index}.\n\n"))
        .collect::<String>();
    let mut cx = open(&format!("ˇ{note}"), cx).await;
    press(&mut cx, crate::reading::ToggleReadingMode);
    let layer = TestLayer {
        text: FormulaText::new(&[TextPart::Text("many words ".repeat(60).into())]),
        ..TestLayer::new(0)
    };
    attach(layer, &mut cx);
    let foot = bounds(FOOT, &mut cx);
    assert!(foot.size.height > px(200.), "{foot:?}");
    press(&mut cx, ToggleSheet);
    assert!(has_sheet(&mut cx));
    let mut lowest = px(0.);
    for _ in 0..40 {
        let last = uncover(&mut cx);
        assert!(last.end <= foot.top() + px(1.), "{last:?} under {foot:?}");
        lowest = lowest.max(last.end);
    }
    assert!(foot.top() - lowest < px(60.), "it got down to the layer");
}

#[gpui::test]
async fn test_a_tall_piece_is_not_uncovered_under_the_question(cx: &mut TestAppContext) {
    let lines = (0..60)
        .map(|index| format!("Line {index}.\n\n"))
        .collect::<String>();
    let tall = "many words of one answer ".repeat(400);
    let note = format!("## Exercise 1\n\nFind it.\n\n### Step\n\n{lines}{tall}\n\nEnd.\n\nLast.\n");
    let mut cx = open(&format!("ˇ{note}"), cx).await;
    cx.update_editor(|editor, window, cx| {
        editor.set_soft_wrap_mode(SoftWrap::EditorWidth, cx);
        let end = MultiBufferOffset(note.find("Line 59.").expect("in the note"));
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([end..end]);
        });
    });
    cx.dispatch_action(crate::question_strip::TogglePinnedQuestion);
    draw(&mut cx);
    press(&mut cx, ToggleSheet);
    assert!(has_sheet(&mut cx));
    press(&mut cx, crate::reading::ToggleReadingMode);
    uncover(&mut cx);
    let strip = bounds(STRIP, &mut cx);
    let tall = cx.update_editor(|editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let start = MultiBufferOffset(note.find("many words").expect("in the note"));
        let start = map.buffer_snapshot().anchor_after(start);
        let place = editor.window_y_of_text(start, &map, window, cx);
        place.expect("the note is drawn")
    });
    assert!(
        tall.start >= strip.bottom() - px(1.),
        "{tall:?} under {strip:?}"
    );
    assert!(
        tall.start < strip.bottom() + px(60.),
        "{tall:?} is at the top"
    );
}

/// A layer with a mark of its own, over the page and at its foot, that tells a
/// shared log when it is painted and when Escape reaches it.
struct Marked {
    name: &'static str,
    foot_height: Pixels,
    rests: Cell<bool>,
    to_dismiss: Cell<usize>,
    painted: Rc<RefCell<Vec<&'static str>>>,
    asked: Rc<RefCell<Vec<&'static str>>>,
}

impl PageLayer for Marked {
    fn draw(
        &self,
        _: &TextOverlayContext,
        _: &Entity<Editor>,
        _: &mut Window,
        _: &mut App,
    ) -> LayerElements {
        if self.to_dismiss.get() == 0 {
            return LayerElements::default();
        }
        let name = self.name;
        let painted = self.painted.clone();
        let over_page = gpui::canvas(
            |_, _, _| {},
            move |_, _, _, _| painted.borrow_mut().push(name),
        );
        LayerElements {
            over_page: Some(over_page.size_full().into_any_element()),
            foot: Some(
                div()
                    .debug_selector(move || name.into())
                    .w_full()
                    .h(self.foot_height)
                    .into_any_element(),
            ),
        }
    }

    fn foot_changed(&self, covered: bool, _: &mut Window, _: &mut App) {
        self.rests.set(covered);
    }

    fn dismiss(&self, _: &mut Window, _: &mut App) -> bool {
        if self.to_dismiss.get() == 0 {
            return false;
        }
        self.asked.borrow_mut().push(self.name);
        let to_dismiss = self.to_dismiss.get();
        self.to_dismiss.set(to_dismiss.saturating_sub(1));
        to_dismiss > 0
    }
}

const STUDY: &str = "test-study";
const VOICE: &str = "test-voice";

struct Both {
    study: Rc<Marked>,
    voice: Rc<Marked>,
    painted: Rc<RefCell<Vec<&'static str>>>,
    asked: Rc<RefCell<Vec<&'static str>>>,
}

fn hang(owner: LayerOwner, layer: Option<Rc<Marked>>, cx: &mut EditorTestContext) {
    let layer = layer.map(|layer| layer as Rc<dyn PageLayer>);
    cx.update_editor(|editor, _, cx| set_page_layer(editor, owner, layer, cx));
    draw(cx);
}

/// The order of painting the page differs from that of opening the tools.
fn attach_both(to_dismiss: usize, cx: &mut EditorTestContext) -> Both {
    let painted = Rc::new(RefCell::new(Vec::new()));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let marked = |name, foot_height| {
        Rc::new(Marked {
            name,
            foot_height,
            rests: Cell::new(false),
            to_dismiss: Cell::new(to_dismiss),
            painted: painted.clone(),
            asked: asked.clone(),
        })
    };
    let study = marked(STUDY, px(30.));
    let voice = marked(VOICE, px(50.));
    hang(LayerOwner::Voice, Some(voice.clone()), cx);
    hang(LayerOwner::Study, Some(study.clone()), cx);
    Both {
        study,
        voice,
        painted,
        asked,
    }
}

fn covered(cx: &mut EditorTestContext) -> Pixels {
    cx.update_editor(|editor, _, _| covered_foot(editor))
}

#[gpui::test]
async fn test_two_layers_lie_in_the_order_of_their_owners(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    let both = attach_both(1, &mut cx);
    both.painted.borrow_mut().clear();
    draw(&mut cx);
    let painted = both.painted.borrow().clone();
    assert!(!painted.is_empty());
    assert!(
        painted.chunks(2).all(|drawing| drawing == [STUDY, VOICE]),
        "{painted:?}"
    );

    let page = page(&mut cx);
    let study = bounds(STUDY, &mut cx);
    assert_eq!(study.bottom(), page.bottom());
    assert_eq!(cx.cx.debug_bounds(VOICE), None);
    assert_eq!(covered(&mut cx), px(30.));
    ask_again(FLUX_ROW, &mut cx);
    assert_eq!(cx.cx.debug_bounds(STRIP), None);
    assert_eq!(bounds(STUDY, &mut cx), study);
}

#[gpui::test]
async fn test_escape_reaches_the_top_layer_first(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    press(&mut cx, ToggleSheet);
    let both = attach_both(1, &mut cx);

    press(&mut cx, Cancel);
    assert_eq!(*both.asked.borrow(), [STUDY]);
    assert_eq!(both.voice.to_dismiss.get(), 1);
    assert!(has_sheet(&mut cx));

    both.asked.borrow_mut().clear();
    press(&mut cx, Cancel);
    assert_eq!(*both.asked.borrow(), [VOICE]);
    assert_eq!(both.voice.to_dismiss.get(), 0);
    assert!(has_sheet(&mut cx));

    both.asked.borrow_mut().clear();
    press(&mut cx, Cancel);
    assert!(both.asked.borrow().is_empty());
    assert!(!has_sheet(&mut cx), "neither layer had anything left");

    // What the reader is in the middle of still comes before both.
    both.voice.to_dismiss.set(1);
    both.asked.borrow_mut().clear();
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(SelectionEffects::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(0, 0)..Point::new(0, 3)]);
        });
    });
    press(&mut cx, Cancel);
    assert!(both.asked.borrow().is_empty());
    assert_eq!(both.voice.to_dismiss.get(), 1);
}

#[gpui::test]
async fn test_taking_one_layer_away_leaves_the_other(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    let both = attach_both(1, &mut cx);
    let bottom = page(&mut cx).bottom();

    hang(LayerOwner::Study, None, &mut cx);
    assert_eq!(cx.cx.debug_bounds(STUDY), None);
    assert_eq!(bounds(VOICE, &mut cx).bottom(), bottom);
    assert_eq!(covered(&mut cx), px(50.));
    press(&mut cx, Cancel);
    assert_eq!(*both.asked.borrow(), [VOICE]);

    hang(LayerOwner::Study, Some(both.study.clone()), &mut cx);
    hang(LayerOwner::Voice, None, &mut cx);
    assert_eq!(cx.cx.debug_bounds(VOICE), None);
    assert_eq!(bounds(STUDY, &mut cx).bottom(), bottom);
    assert_eq!(covered(&mut cx), px(30.));
    both.asked.borrow_mut().clear();
    press(&mut cx, Cancel);
    assert_eq!(*both.asked.borrow(), [STUDY]);

    hang(LayerOwner::Study, None, &mut cx);
    assert_eq!(cx.cx.debug_bounds(STUDY), None);
    assert_eq!(covered(&mut cx), px(0.));
}

#[gpui::test]
async fn test_each_layer_has_its_own_formulas(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    attach_both(0, &mut cx);
    let ask_for = |owner, formulas: &[&str], cx: &mut EditorTestContext| {
        let formulas = formulas
            .iter()
            .map(|latex| SharedString::from(latex.to_string()))
            .collect::<Vec<_>>();
        cx.update_editor(|editor, _, cx| {
            set_layer_formulas(editor, owner, &[], &formulas, cx);
            recompute(editor, cx);
        });
        draw(cx);
    };

    ask_for(LayerOwner::Study, &["s = 1", "q = 0"], &mut cx);
    ask_for(LayerOwner::Voice, &["v = 2", "q = 0"], &mut cx);
    for latex in ["s = 1", "v = 2", "q = 0"] {
        assert!(asks_for(latex, &mut cx), "{latex}");
    }

    // The one that both asked for stays while one of them wants it.
    ask_for(LayerOwner::Voice, &["w = 3"], &mut cx);
    assert!(!asks_for("v = 2", &mut cx));
    for latex in ["s = 1", "q = 0", "w = 3"] {
        assert!(asks_for(latex, &mut cx), "{latex}");
    }

    hang(LayerOwner::Study, None, &mut cx);
    cx.update_editor(|editor, _, cx| recompute(editor, cx));
    assert!(!asks_for("s = 1", &mut cx));
    assert!(!asks_for("q = 0", &mut cx));
    assert!(asks_for("w = 3", &mut cx));
}

#[gpui::test]
async fn test_a_layer_can_keep_a_part_of_the_note_off_the_page(cx: &mut TestAppContext) {
    let note = indoc::indoc! {"
        ˇ# Plates

        > [!note] Asked
        > Why does it cool?
        >
        > > [!note]- Told
        > > It loses heat.

        ## Data

        | Part | Size |
        | --- | --- |
        | Edge | 12 |

        The end.
    "};
    let mut cx = open(note, cx).await;
    cx.dispatch_action(crate::reading::ToggleReadingMode);
    draw(&mut cx);
    let bodies = |cx: &mut EditorTestContext| -> String {
        let editor = cx.editor.clone();
        callout_body_editors(&editor, &mut cx.cx)
            .iter()
            .map(|body| body.read_with(&cx.cx.cx, |body, cx| body.text(cx)))
            .collect()
    };
    let text = cx.buffer_text();
    let page = cx.display_text();
    let body = bodies(&mut cx);
    assert!(page.contains("Data") && page.contains("The end."));
    assert!(body.contains("Why") && body.contains("It loses heat."));

    let hide = |ranges: &[Range<usize>], cx: &mut EditorTestContext| {
        cx.update_editor(|editor, window, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let anchors = |range: &Range<usize>| {
                snapshot.anchor_before(MultiBufferOffset(range.start))
                    ..snapshot.anchor_after(MultiBufferOffset(range.end))
            };
            let hidden = ranges.iter().map(anchors).collect();
            crate::lay_cover(
                editor,
                crate::CoverOf::Exam,
                crate::Cover::parts(hidden, vec![]),
                window,
                cx,
            );
        });
        draw(cx);
    };
    let at = |words: &str| text.find(words).expect("in the note");
    let hidden = [0..at("> [!note] Asked"), at("> > [!note]")..at("The end.")];
    hide(&hidden, &mut cx);
    let shown = cx.display_text();
    assert!(shown.contains("The end."));
    assert!(!shown.contains("Plates") && !shown.contains("Data") && !shown.contains("Edge"));
    let shown = bodies(&mut cx);
    assert!(shown.contains("Why") && !shown.contains("heat"), "{shown}");

    hide(&[], &mut cx);
    assert_eq!(cx.display_text(), page);
    assert_eq!(bodies(&mut cx), body);
    assert_eq!(cx.buffer_text(), text);
}

/// The stand takes a formula that was typeset for it and draws all of its picture.
#[gpui::test]
async fn test_a_kept_formula_is_as_wide_as_its_picture(cx: &mut TestAppContext) {
    let mut cx = open("ˇWords.\n", cx).await;
    let plain = r"v = \frac{d}{t}";
    let numbered = r"v = \frac{d}{t} \tag{7}";
    cx.update_editor(|editor, _, cx| {
        let display = [plain.into(), numbered.into()];
        set_layer_formulas(editor, LayerOwner::Stand, &[], &display, cx);
    });
    draw(&mut cx);
    let width = |latex: &str, cx: &mut EditorTestContext| {
        let formula = cx.update(|_, cx| crate::formula_text::cached_display_formula(latex, cx));
        formula.expect("it is typeset").width_em
    };
    let (plain, numbered) = (width(plain, &mut cx), width(numbered, &mut cx));
    assert!(numbered > plain + 2., "{numbered} and {plain}");
}

/// A question asked again belongs to the page. A file notice waits for every
/// tool the reader opened. Otherwise the most recent one has the foot.
#[gpui::test]
async fn only_one_thing_at_the_foot_and_one_escape(cx: &mut TestAppContext) {
    use LayerOwner::{Asked, Evening, Exam, Paper, Stand, Study, TwoVersions, Voice};
    let owners = [
        Study,
        Asked,
        Exam,
        Paper,
        Stand,
        Voice,
        TwoVersions,
        Evening,
    ]
    .map(Some);
    let owners = || owners.into_iter().chain([None]);
    let mut cx = open(NOTE, cx).await;
    let mut faults = vec![];
    for first in owners() {
        for second in owners() {
            if first == second {
                continue;
            }
            let asked = Rc::new(RefCell::new(Vec::new()));
            let painted = Rc::new(RefCell::new(Vec::new()));
            let mut open = |owner, name, height| {
                let Some(owner) = owner else {
                    ask_again(FLUX_ROW, &mut cx);
                    return STRIP;
                };
                let layer = Rc::new(Marked {
                    name,
                    foot_height: px(height),
                    rests: Cell::new(false),
                    to_dismiss: Cell::new(1),
                    painted: painted.clone(),
                    asked: asked.clone(),
                });
                hang(owner, Some(layer), &mut cx);
                name
            };
            let one = open(first, "first", 30.);
            painted.borrow_mut().clear();
            let two = open(second, "second", 50.);
            let visible = |cx: &mut EditorTestContext| {
                let bottom = page(cx).bottom();
                [one, two]
                    .into_iter()
                    .filter_map(|name| {
                        let bounds = cx.cx.debug_bounds(name)?;
                        if bounds.bottom() != bottom {
                            return Some("stacked");
                        }
                        Some(name)
                    })
                    .collect::<Vec<_>>()
            };
            let (top, below) =
                if second.is_none() || (second == Some(TwoVersions) && first.is_some()) {
                    (one, Some(two))
                } else {
                    (two, (!matches!(first, Some(Study | Asked))).then_some(one))
                };
            if below.is_none() && painted.borrow().contains(&one) {
                faults.push(format!(
                    "{first:?} then {second:?}: covered words still painted"
                ));
            }
            let before = visible(&mut cx);
            asked.borrow_mut().clear();
            press(&mut cx, Cancel);
            let after = visible(&mut cx);
            if before != [top] || after != below.as_slice() || *asked.borrow() != [top] {
                faults.push(format!(
                    "{first:?} then {second:?}: {before:?}, Escape {:?}, {after:?}",
                    asked.borrow()
                ));
            }
            for owner in [first, second] {
                if let Some(owner) = owner {
                    hang(owner, None, &mut cx);
                } else {
                    cx.update_editor(|editor, _, cx| show_asked_again(editor, None, cx));
                    draw(&mut cx);
                }
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn the_foot_returns_to_a_new_tool_even_without_a_drawing_between(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    let layer = |name| {
        Rc::new(Marked {
            name,
            foot_height: px(32.),
            rests: Cell::new(false),
            to_dismiss: Cell::new(1),
            painted: Default::default(),
            asked: Default::default(),
        })
    };
    let first = layer("first talk");
    hang(LayerOwner::Voice, Some(first.clone()), &mut cx);
    let stand = layer("stand");
    hang(LayerOwner::Stand, Some(stand.clone()), &mut cx);
    assert!(first.rests.get());
    cx.update_editor(|editor, _, cx| {
        set_page_layer(editor, LayerOwner::Voice, None, cx);
        set_page_layer(editor, LayerOwner::Voice, Some(layer("new talk")), cx);
    });
    draw(&mut cx);
    assert!(cx.cx.debug_bounds("new talk").is_some());
    assert!(cx.cx.debug_bounds("stand").is_none());
    assert!(stand.rests.get());

    // A tool can stay attached to the note when it has finished.
    stand.to_dismiss.set(0);
    draw(&mut cx);
    assert!(!stand.rests.get());
}
