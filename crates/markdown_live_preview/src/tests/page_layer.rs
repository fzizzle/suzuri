use std::cell::{Cell, RefCell};

use super::*;
use crate::{
    FormulaText, LayerElements, PageLayer, TextPart, display_formula,
    question_strip::{Strip, show_asked_again},
    set_layer_formulas, set_page_layer, text_column,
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
    /// At least.
    height: Cell<Pixels>,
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
            height: Cell::new(px(40.)),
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
                    .min_h(self.height.get())
                    .child(
                        div()
                            .debug_selector(|| WORDS.into())
                            .w(self.width)
                            .child(self.text.render(column, color, px(5.), cx)),
                    )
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
        set_page_layer(editor, Some(layer.clone()), cx);
        set_layer_formulas(editor, &[&layer.text], &display, cx);
    });
    draw(cx);
    layer
}

fn detach(cx: &mut EditorTestContext) {
    cx.update_editor(|editor, _, cx| set_page_layer(editor, None, cx));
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
async fn test_the_layers_words_stand_on_the_question_asked_again(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    ask_again(FLUX_ROW, &mut cx);
    let before = bounds(STRIP, &mut cx);

    let layer = attach(TestLayer::new(0), &mut cx);
    assert_eq!(bounds(STRIP, &mut cx), before);
    let foot = bounds(FOOT, &mut cx);
    assert_eq!(foot.bottom(), before.top());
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
    cx.update_editor(|editor, _, cx| set_page_layer(editor, Some(layer.clone()), cx));
    draw(&mut cx);
    assert!(cx.cx.debug_bounds(LATEX).is_some());
    assert_eq!(cx.cx.debug_bounds(FORMULA), None);

    cx.update_editor(|editor, _, cx| {
        set_layer_formulas(editor, &[&layer.text], &[r"\frac{a}{b}".into()], cx);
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
        set_layer_formulas(editor, &[], &[r"\frac{a}{b}".into()], cx);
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
        set_page_layer(body, Some(Rc::new(TestLayer::new(0))), cx);
        set_layer_formulas(body, &[], &["x".into()], cx);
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

/// Eighty lines, and a layer that is higher than the lines the editor keeps below the cursor.
async fn open_long_note(cx: &mut TestAppContext) -> EditorTestContext {
    let lines = (0..80)
        .map(|index| format!("Line {index}."))
        .collect::<Vec<_>>();
    open(&format!("ˇ{}", lines.join("\n")), cx).await
}

fn high_layer() -> TestLayer {
    TestLayer {
        height: Cell::new(px(160.)),
        ..TestLayer::new(0)
    }
}

/// Where the line of the cursor is, and where the text that can be seen ends.
fn cursor_and_foot(cx: &mut EditorTestContext) -> (Range<Pixels>, Pixels) {
    let foot = bounds(FOOT, cx).top();
    let cursor = cx.update_editor(|editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let cursor = editor.selections.newest_anchor().head();
        editor
            .window_y_of_text(cursor, &map, window, cx)
            .expect("the note is drawn")
    });
    (cursor, foot)
}

#[track_caller]
fn assert_cursor_above_foot(cx: &mut EditorTestContext) {
    let top = page(cx).top();
    let (cursor, foot) = cursor_and_foot(cx);
    assert!(
        cursor.start >= top - px(1.) && cursor.end <= foot + px(1.),
        "{cursor:?} between {top:?} and {foot:?}"
    );
}

#[gpui::test]
async fn test_the_cursor_is_not_under_a_layer(cx: &mut TestAppContext) {
    let mut cx = open_long_note(cx).await;
    attach(high_layer(), &mut cx);

    // From line to line, and to the end, where there may be no room below the text.
    for _ in 0..40 {
        press(&mut cx, zed_actions::editor::MoveDown);
        assert_cursor_above_foot(&mut cx);
    }
    for scroll_beyond_last_line in [
        settings::ScrollBeyondLastLine::OnePage,
        settings::ScrollBeyondLastLine::VerticalScrollMargin,
        settings::ScrollBeyondLastLine::Off,
    ] {
        cx.update(|_, cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.editor.scroll_beyond_last_line = Some(scroll_beyond_last_line);
                });
            });
        });
        press(&mut cx, editor::actions::MoveToBeginning);
        press(&mut cx, editor::actions::MoveToEnd);
        assert_cursor_above_foot(&mut cx);
        cx.update_editor(|editor, window, cx| editor.insert("\nmore", window, cx));
        draw(&mut cx);
        assert_cursor_above_foot(&mut cx);
    }
}

#[gpui::test]
async fn test_a_layer_moves_the_text_only_from_under_itself(cx: &mut TestAppContext) {
    let mut cx = open_long_note(cx).await;
    let scrolled =
        |cx: &mut EditorTestContext| cx.update_editor(|editor, _, cx| editor.scroll_position(cx).y);
    let put_cursor = |cx: &mut EditorTestContext, row: u32| {
        cx.update_editor(|editor, window, cx| {
            let place = Point::new(row, 0)..Point::new(row, 0);
            editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges([place]);
            });
        });
        draw(cx);
    };
    let scroll_to = |cx: &mut EditorTestContext, row: f64| {
        cx.update_editor(|editor, window, cx| {
            editor.set_scroll_position(gpui::point(0., row), window, cx);
        });
        draw(cx);
    };

    // Where it does not come to the cursor, nothing moves.
    scroll_to(&mut cx, 20.);
    put_cursor(&mut cx, 22);
    attach(high_layer(), &mut cx);
    assert_eq!(scrolled(&mut cx), 20.);
    detach(&mut cx);

    // On the last line that is seen.
    let visible = cx.update_editor(|editor, _, _| editor.visible_line_count().expect("drawn"));
    put_cursor(&mut cx, 20 + visible as u32 - 1);
    assert_eq!(scrolled(&mut cx), 20.);
    let layer = attach(high_layer(), &mut cx);
    assert!(scrolled(&mut cx) > 20.);
    assert_cursor_above_foot(&mut cx);

    // Who has scrolled the cursor under it, or out of sight, stays there.
    for row in [20., 0., 60.] {
        scroll_to(&mut cx, row);
        for _ in 0..3 {
            draw(&mut cx);
        }
        assert_eq!(scrolled(&mut cx), row);
        // The words go on to another line meanwhile.
        layer.height.set(px(200.));
        for _ in 0..3 {
            draw(&mut cx);
        }
        assert_eq!(scrolled(&mut cx), row, "the layer has grown");
        layer.height.set(px(160.));
        draw(&mut cx);
    }
    for row in [0., 60.] {
        layer.draws.set(false);
        scroll_to(&mut cx, row);
        layer.draws.set(true);
        draw(&mut cx);
        draw(&mut cx);
        assert_eq!(scrolled(&mut cx), row);
    }
}

#[gpui::test]
async fn test_a_layer_that_grows_moves_the_cursor_it_reaches(cx: &mut TestAppContext) {
    let mut cx = open_long_note(cx).await;
    let layer = attach(TestLayer::new(0), &mut cx);
    // The lowest line that is above it. It goes on to be that when the text has moved.
    for _ in 0..40 {
        press(&mut cx, zed_actions::editor::MoveDown);
    }
    for height in [80., 120., 160., 200., 240.] {
        layer.height.set(px(height));
        draw(&mut cx);
        draw(&mut cx);
        assert_cursor_above_foot(&mut cx);
    }
}

#[gpui::test]
async fn test_no_part_of_a_heading_with_the_cursor_is_under_a_layer(cx: &mut TestAppContext) {
    let above = "Line.\n".repeat(80);
    let below = "\nLine.".repeat(80);
    let mut cx = open(&format!("{above}\n# ˇHeading\n{below}"), cx).await;
    let heading = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let place = editor.selections.newest_anchor().head();
            let first = map.buffer_snapshot().anchor_before(MultiBufferOffset(0));
            let line = editor
                .window_y_of_text(first, &map, window, cx)
                .expect("the note is drawn");
            let heading = editor
                .window_y_of_text(place, &map, window, cx)
                .expect("the note is drawn");
            (heading, line.end - line.start)
        })
    };

    // The heading ends where the page does.
    cx.update_editor(|editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., 0.), window, cx);
    });
    draw(&mut cx);
    let page_end = page(&mut cx).bottom();
    let (place, line_height) = heading(&mut cx);
    assert!(place.end - place.start > line_height + px(4.), "{place:?}");
    let rows = f64::from((place.end - page_end) / line_height);
    cx.update_editor(|editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., rows), window, cx);
    });
    draw(&mut cx);
    let (place, _) = heading(&mut cx);
    assert!((place.end - page_end).abs() < px(2.), "{place:?}");

    // Lower than what a heading is higher than a line.
    let layer = TestLayer::new(0);
    layer.height.set(px(4.));
    attach(layer, &mut cx);
    draw(&mut cx);
    let (place, _) = heading(&mut cx);
    let foot = bounds(FOOT, &mut cx);
    assert!(foot.size.height < px(8.), "{foot:?}");
    assert!(place.end <= foot.top() + px(1.), "{place:?} {foot:?}");
}
