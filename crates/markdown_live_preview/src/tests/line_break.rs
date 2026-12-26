//! `<br>` begins a new line.

use super::reading_page::{assert_near, place_of};
use super::*;
use crate::reading::ToggleReadingMode;
use editor::display_map::DisplayRow;
use gpui::{EntityInputHandler as _, Pixels, Point};

/// A note with the cursor on its first line, wrapped as a note is.
async fn written(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    let mut cx = markdown_test_context(cx).await;
    cx.cx.simulate_resize(gpui::size(px(1000.), px(3000.)));
    cx.update_editor(|editor, _, cx| {
        editor.set_soft_wrap_mode(language::language_settings::SoftWrap::EditorWidth, cx)
    });
    cx.set_state(&format!("ˇ{note}"));
    cx.executor().run_until_parked();
    cx
}

fn read_it(cx: &mut EditorTestContext) {
    cx.dispatch_action(ToggleReadingMode);
    cx.executor().run_until_parked();
}

fn move_to(text: &str, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, window, cx| {
        let offset = editor.text(cx).find(text).expect("in the note");
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(offset)..MultiBufferOffset(offset)]);
        });
    });
    cx.executor().run_until_parked();
}

fn rows(cx: &mut EditorTestContext) -> u32 {
    cx.update_editor(|editor, _, cx| editor.display_snapshot(cx).max_point().row().0 + 1)
}

fn height_of_row(text: &str, cx: &mut EditorTestContext) -> Option<f32> {
    cx.update_editor(|editor, _, cx| {
        let offset = editor.text(cx).find(text).expect("in the note");
        let display = editor.display_snapshot(cx);
        let row = MultiBufferOffset(offset).to_display_point(&display).row();
        display
            .line_style_for_row(row)
            .map(|style| style.line_height)
    })
}

fn breaks_found(cx: &mut EditorTestContext) -> usize {
    cx.update_editor(|editor, _, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
        addon.markers.as_ref().map_or(0, |markers| {
            markers
                .inline
                .iter()
                .filter(|marker| matches!(marker.kind, InlineKind::LineBreak { .. }))
                .count()
        })
    })
}

/// `second` stands one row below `first` and begins where that does.
#[track_caller]
fn assert_under(first: &str, second: &str, cx: &mut EditorTestContext) {
    let (first_place, second_place) = (place_of(first, cx), place_of(second, cx));
    assert_near(second_place.x, f32::from(first_place.x), second);
    assert!(
        second_place.y > first_place.y + px(10.) && second_place.y < first_place.y + px(40.),
        "{second} at {second_place:?} is not the row below {first} at {first_place:?}"
    );
}

#[gpui::test]
async fn test_br_begins_a_new_line(cx: &mut TestAppContext) {
    let note = "top\n\none<br>two\n\nsix<br/>ten\n\nred<br />tan\n\nbig<BR>bog";
    let mut cx = written(note, cx).await;
    let text = cx.display_text();
    for rows in ["one\ntwo", "six\nten", "red\ntan", "big\nbog"] {
        assert!(text.contains(rows), "{rows:?} is not in {text:?}");
    }
    for (first, second) in [
        ("one", "two"),
        ("six", "ten"),
        ("red", "tan"),
        ("big", "bog"),
    ] {
        assert_under(first, second, &mut cx);
    }

    read_it(&mut cx);
    let text = cx.display_text();
    assert!(!text.to_lowercase().contains("<br"), "{text:?}");
    for (first, second) in [
        ("one", "two"),
        ("six", "ten"),
        ("red", "tan"),
        ("big", "bog"),
    ] {
        assert_under(first, second, &mut cx);
    }
}

#[gpui::test]
async fn test_br_in_a_list_goes_on_under_the_words(cx: &mut TestAppContext) {
    let note = "top\n\n- bullet first<br>bullet second\n- plain\n\n1. number first<br> number second\n\
        2. [ ] task first<br>task second\n  - nested first<br>nested second";
    let mut cx = written(note, cx).await;
    let items = [
        ("bullet first", "bullet second"),
        ("number first", "number second"),
        ("task first", "task second"),
        ("nested first", "nested second"),
    ];
    for (first, second) in items {
        assert_under(first, second, &mut cx);
    }
    read_it(&mut cx);
    for (first, second) in items {
        assert_under(first, second, &mut cx);
    }
}

#[gpui::test]
async fn test_br_in_a_box(cx: &mut TestAppContext) {
    let after_the_box = |note: &str| format!("top\n\n> [!note] Box\n> - {note}\n\nafter the box");
    let mut cx = written(&after_the_box("item words"), cx).await;
    let _ = only_callout_body(&mut cx);
    let one_row = place_of("after", &mut cx).y;

    cx.set_state(&format!("ˇ{}", after_the_box("item<br>$x = 0$ words")));
    cx.executor().run_until_parked();
    let body = only_callout_body(&mut cx);
    let places = body.update(&mut cx.cx, |body, cx| {
        let text = body.text(cx);
        let display = body.display_snapshot(cx);
        ["item", "$x", "words"].map(|sought| {
            let offset = text.find(sought).expect("in the box");
            MultiBufferOffset(offset).to_display_point(&display).row()
        })
    });
    assert_eq!(places, [DisplayRow(0), DisplayRow(1), DisplayRow(1)]);
    // The box is as high as its rows.
    let _ = only_callout_body(&mut cx);
    let two_rows = place_of("after", &mut cx).y;
    assert!(
        two_rows > one_row + px(15.),
        "{two_rows:?} against {one_row:?}"
    );
}

#[gpui::test]
async fn test_br_before_the_end_of_a_line_breaks_once(cx: &mut TestAppContext) {
    let note = "top\n\none<br>\ntwo\n\nbelow\n\nsix<br><br>ten";
    let mut cx = written(note, cx).await;
    let text = cx.display_text();
    assert!(text.contains("one\ntwo\n\nbelow"), "{text:?}");
    assert!(text.contains("six\n\nten"), "{text:?}");

    read_it(&mut cx);
    let y = |text: &str, cx: &mut EditorTestContext| place_of(text, cx).y;
    let row = y("two", &mut cx) - y("one", &mut cx);
    assert_near(row, 24., "one row");
    assert_near(y("below", &mut cx) - y("two", &mut cx), 40., "a paragraph");
    assert_near(y("ten", &mut cx) - y("six", &mut cx), 48., "an empty row");
}

/// Such a line is HTML of its own, which the `markdown` crate draws.
#[gpui::test]
async fn test_br_alone_is_one_empty_line(cx: &mut TestAppContext) {
    let distance = |cx: &mut EditorTestContext| place_of("two", cx).y - place_of("one", cx).y;
    let mut cx = written("one\n\n<br>\n\ntwo", cx).await;
    read_it(&mut cx);
    let text = cx.display_text();
    assert!(!text.contains("<br>"), "{text:?}");
    let room = distance(&mut cx);
    assert!(
        room > px(40.) && room < px(100.),
        "one empty line between two paragraphs, not {room:?}"
    );
}

#[gpui::test]
async fn test_the_mark_shows_on_the_line_being_edited(cx: &mut TestAppContext) {
    let note = "top\n\none<br> two\nthree<br>\n- item<br>more\n\nbelow";
    let mut cx = written(note, cx).await;
    let places = |cx: &mut EditorTestContext| -> (u32, Vec<Point<Pixels>>) {
        let places = ["one", "three", "more", "below"].map(|text| place_of(text, cx));
        (rows(cx), places.to_vec())
    };
    let elsewhere = places(&mut cx);
    assert!(!cx.display_text().contains("<br>"));

    move_to("one", &mut cx);
    let text = cx.display_text();
    assert!(text.contains("one<br>\n two"), "{text:?}");
    assert!(!text.contains("three<br>"), "{text:?}");
    assert_eq!(places(&mut cx), elsewhere);

    move_to("three", &mut cx);
    let text = cx.display_text();
    assert!(text.contains("three<br>\n"), "{text:?}");
    assert!(!text.contains("one<br>"), "{text:?}");
    assert_eq!(places(&mut cx), elsewhere);

    move_to("item", &mut cx);
    let text = cx.display_text();
    assert!(text.contains("item<br>\n"), "{text:?}");
    assert_eq!(places(&mut cx), elsewhere);

    move_to("top", &mut cx);
    assert!(!cx.display_text().contains("<br>"));
    assert_eq!(places(&mut cx), elsewhere);
}

#[gpui::test]
async fn test_br_in_code_and_formulas_is_text(cx: &mut TestAppContext) {
    let note = "top\n\nin `a<br>b` code, $a<br>b$\n\n```\nc<br>d\n```\n\n%% e<br>f %%\n\n\
        | g<br>h | i |\n| --- | --- |\n| j | k |";
    let mut cx = written(note, cx).await;
    assert_eq!(breaks_found(&mut cx), 0);
    let text = cx.display_text();
    assert!(text.contains("a<br>b"), "{text:?}");
}

#[gpui::test]
async fn test_backspace_after_br_takes_one_sign(cx: &mut TestAppContext) {
    let mut cx = written("top\n\none<br>two", cx).await;
    move_to("two", &mut cx);
    cx.update_editor(|editor, window, cx| editor.backspace(&Default::default(), window, cx));
    cx.executor().run_until_parked();
    cx.assert_editor_state("top\n\none<brˇtwo");

    cx.set_state("top\n\none<br>ˇtwo");
    cx.executor().run_until_parked();
    cx.update_editor(|editor, window, cx| editor.insert("x", window, cx));
    cx.executor().run_until_parked();
    cx.assert_editor_state("top\n\none<br>xˇtwo");
    assert!(cx.display_text().contains("one<br>\nxtwo"));
}

#[gpui::test]
async fn test_a_formula_after_br_does_not_grow_the_row_above(cx: &mut TestAppContext) {
    let formula = r"$\begin{bmatrix} a \\ b \\ c \\ d \end{bmatrix}$";
    let note = format!("top\n\nabove<br>{formula} beside");
    let mut cx = written(&note, cx).await;
    for view in ["written", "read"] {
        assert_eq!(height_of_row("above", &mut cx), None, "{view}");
        assert!(
            height_of_row("beside", &mut cx).is_some_and(|height| height > 2.),
            "{view}"
        );
        read_it(&mut cx);
    }
}

/// Where the pieces of the cell in row `row` and column `column` stand.
#[track_caller]
fn piece(cx: &mut EditorTestContext, cell: &str, index: usize) -> gpui::Bounds<Pixels> {
    let selector: &'static str = format!("mdlp-cell-{cell}-piece-{index}").leak();
    cx.cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

#[gpui::test]
async fn test_br_before_a_formula_in_a_cell(cx: &mut TestAppContext) {
    let note = "top\n\n| A | B | C |\n| :-- | :-: | :-- |\n| text<br>$x$ | $y$<br>more words here | $u$<br/>$v$ |\n| one $z$ | two $w$ | `a<br>` $t$ |";
    let mut cx = written(note, cx).await;
    for view in ["written", "read"] {
        // The mark is between the two, as piece 1.
        for (cell, what) in [("0-0", "text, formula"), ("0-2", "two formulas")] {
            let (first, second) = (piece(&mut cx, cell, 0), piece(&mut cx, cell, 2));
            assert!(
                second.top() >= first.bottom() - px(1.),
                "{view}: {what}, {second:?} is not below {first:?}"
            );
            assert_near(second.left(), f32::from(first.left()), what);
        }
        let (formula, words) = (piece(&mut cx, "0-1", 0), piece(&mut cx, "0-1", 2));
        assert!(
            words.top() >= formula.bottom() - px(1.),
            "{view}: centred, {words:?} is not below {formula:?}"
        );
        assert_near(formula.center().x, f32::from(words.center().x), view);
        // A line that holds only a formula is as tall as a line of text, and no empty row
        // stands between two lines.
        let line = f32::from(piece(&mut cx, "0-0", 0).size.height);
        for cell in ["0-0", "0-2"] {
            let apart = piece(&mut cx, cell, 2).center().y - piece(&mut cx, cell, 0).center().y;
            assert_near(apart, line, view);
        }
        // Code keeps its letters and the formula beside it.
        let (code, beside) = (piece(&mut cx, "1-2", 0), piece(&mut cx, "1-2", 1));
        assert!(beside.left() >= code.right(), "{view}: {code:?} {beside:?}");
        read_it(&mut cx);
    }
}

#[gpui::test]
async fn test_a_cell_with_br_is_as_wide_as_its_longest_line(cx: &mut TestAppContext) {
    let widths = |note: &str, cx: &mut EditorTestContext| {
        cx.set_state(&format!("ˇ{note}"));
        cx.executor().run_until_parked();
        cx.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.executor().run_until_parked();
        cx.cx
            .debug_bounds("mdlp-cell-0-0")
            .expect("the cell is drawn")
            .size
            .width
    };
    let table = |cell: &str| format!("top\n\n| A | B |\n| --- | --- |\n| {cell} | x |");
    let mut cx = written("top", cx).await;
    read_it(&mut cx);
    let line = widths(&table("some words here $x$"), &mut cx);
    let broken = widths(
        &table("some words here $x$<br>some words here $x$"),
        &mut cx,
    );
    assert_near(broken, f32::from(line), "two lines of one width");
}

/// A comment and the id of a block are not on the page, so nothing follows such a mark, and the
/// end of the line of the file does its work.
#[gpui::test]
async fn test_br_before_only_a_comment_or_an_id_leaves_no_empty_row(cx: &mut TestAppContext) {
    let note = "top\n\none<br> %% a %%\ntwo<br> ^step\n\nthree<br> <!-- b -->\nfour<br> %% c %% ^end\n\
        five\n\n- six<br> %% d %%\n- seven";
    let mut cx = written(note, cx).await;
    for (view, row, paragraph, item) in [
        ("written", None, None, None),
        ("read", Some(24.), Some(40.), Some(26.5)),
    ] {
        let line = cx.update_editor(|editor, window, cx| {
            let line = editor
                .style(cx)
                .text
                .line_height_in_pixels(window.rem_size());
            f32::from(line)
        });
        let (row, paragraph, item) = (
            row.unwrap_or(line),
            paragraph.unwrap_or(line * 2.),
            item.unwrap_or(line),
        );
        for (above, below, room) in [
            ("one", "two", row),
            ("two", "three", paragraph),
            ("three", "four", row),
            ("four", "five", row),
            ("six", "seven", item),
        ] {
            let apart = place_of(below, &mut cx).y - place_of(above, &mut cx).y;
            assert_near(apart, room, &format!("{view}: {above} to {below}"));
        }
        read_it(&mut cx);
    }
}

/// A proportional font whose space is narrower than its digits, as in a serif face.
struct NarrowSpaceTextSystem(gpui::NoopTextSystem);

impl gpui::PlatformTextSystem for NarrowSpaceTextSystem {
    fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> anyhow::Result<()> {
        self.0.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.0.all_font_names()
    }

    fn font_id(&self, descriptor: &gpui::Font) -> anyhow::Result<gpui::FontId> {
        self.0.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: gpui::FontId) -> gpui::FontMetrics {
        self.0.font_metrics(font_id)
    }

    fn typographic_bounds(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> anyhow::Result<gpui::Bounds<f32>> {
        self.0.typographic_bounds(font_id, glyph_id)
    }

    fn advance(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> anyhow::Result<gpui::Size<f32>> {
        self.0.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: gpui::FontId, ch: char) -> Option<gpui::GlyphId> {
        self.0.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(
        &self,
        params: &gpui::RenderGlyphParams,
    ) -> anyhow::Result<gpui::Bounds<gpui::DevicePixels>> {
        self.0.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &gpui::RenderGlyphParams,
        raster_bounds: gpui::Bounds<gpui::DevicePixels>,
    ) -> anyhow::Result<(gpui::Size<gpui::DevicePixels>, Vec<u8>)> {
        self.0.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(
        &self,
        text: &str,
        font_size: gpui::Pixels,
        runs: &[gpui::FontRun],
    ) -> gpui::LineLayout {
        let mut layout = self.0.layout_line(text, font_size, runs);
        let width = layout.width;
        let mut shift = px(0.);
        for run in &mut layout.runs {
            let glyphs = run.glyphs.iter().cloned().collect::<Vec<_>>();
            let mut shaped = gpui::ShapedGlyphs::default();
            for (index, glyph) in glyphs.iter().enumerate() {
                let end = glyphs.get(index + 1).map_or(width, |next| next.position.x);
                let mut moved = glyph.clone();
                moved.position.x += shift;
                shaped.push(moved);
                if text.as_bytes().get(glyph.index) == Some(&b' ') {
                    shift -= (end - glyph.position.x) * 0.5;
                }
            }
            run.glyphs = shaped;
        }
        layout.width += shift;
        layout
    }

    fn recommended_rendering_mode(
        &self,
        font_id: gpui::FontId,
        font_size: gpui::Pixels,
    ) -> gpui::TextRenderingMode {
        self.0.recommended_rendering_mode(font_id, font_size)
    }
}

#[test]
fn test_line_after_br_in_numbered_item_aligns_in_writing_view() {
    let cx = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(NarrowSpaceTextSystem(gpui::NoopTextSystem)),
    );
    let mut test_cx = cx.clone();
    cx.foreground_executor().clone().block_test(async move {
        let note = "top\n\n\
            1. First item.<br>Inline continuation.\n\
            2. Second item,<br>\n   next line continuation.\n\
            3. Third item.";
        let mut cx = written(note, &mut test_cx).await;
        assert_under("First", "Inline", &mut cx);
        assert_under("Second", "next", &mut cx);
    });
}

/// Where `text` was last drawn from the left.
fn drawn_left(text: &str, cx: &mut EditorTestContext) -> f32 {
    cx.update_editor(|editor, window, cx| {
        let offset = editor.text(cx).find(text).expect("in the note");
        let bounds = *editor.last_bounds().expect("the editor is drawn");
        let place = editor
            .bounds_for_range(offset..offset + 1, bounds, window, cx)
            .expect("the text is on the screen");
        f32::from(place.left())
    })
}

/// Each line begins with a formula, whose place is that of the drawing itself.
#[gpui::test]
async fn test_the_cursor_does_not_move_the_lines_of_an_item(cx: &mut TestAppContext) {
    let note = "top\n\n10. $a$ ten<br>\n   $b$ short<br>\n     $c$ long\n\n\
        - [ ] $d$ task<br>\n  $e$ under\n\n\
        1. $f$ outer\n   - $g$ inner<br>\n    $h$ below\n\n   $i$ after\n\nend";
    let mut cx = written(note, cx).await;
    let pairs = [("a", "b"), ("a", "c"), ("d", "e"), ("g", "h"), ("f", "i")];
    let mut wrong = Vec::new();
    // The last place makes sure that a line the cursor has left is right as well.
    for cursor in [
        "top", "en<br>", "hort", "ong", "ask", "nder", "nner", "elow", "fter", "end",
    ] {
        move_to(cursor, &mut cx);
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let mut left = |formula: &str| {
            let selector = format!("mdlp-formula-{formula}").leak();
            let bounds = cx.cx.debug_bounds(selector).expect("the formula is drawn");
            f32::from(bounds.left())
        };
        for (words, line) in pairs {
            let (words_left, line_left) = (left(words), left(line));
            if (words_left - line_left).abs() >= 1. {
                wrong.push(format!(
                    "cursor at {cursor}: {line} at {line_left}, {words} at {words_left}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[gpui::test]
async fn test_code_in_a_list_keeps_its_indentation_in_writing(cx: &mut TestAppContext) {
    let note = "top\n\n- item\n\n      for x in y:\n          show(x)\n\nend";
    let mut cx = written(note, cx).await;
    for cursor in ["top", "show"] {
        move_to(cursor, &mut cx);
        let (outer, inner) = (drawn_left("for", &mut cx), drawn_left("show", &mut cx));
        assert!(
            inner > outer + 20.,
            "cursor at {cursor}: show at {inner}, for at {outer}"
        );
    }
}

/// The lines of a box are those of the note, as in a paragraph beside it, and not one line.
#[gpui::test]
async fn test_a_box_keeps_the_lines_of_its_text(cx: &mut TestAppContext) {
    for boxed in [
        "> [!note] Box\n> one\n> two\n",
        "> one\n> two\n",
        "> [!note] Box\n> > [!tip] Inner\n> > one\n> > two\n",
        "![[#Part]]\n\n# Part\n\none\ntwo\n",
    ] {
        let mut cx = written(&format!("top\n\n{boxed}\nafter\n"), &mut cx.clone()).await;
        let editor = cx.editor.clone();
        for view in ["writing", "reading"] {
            if view == "reading" {
                read_it(&mut cx);
            }
            let mut bodies = callout_body_editors(&editor, &mut cx.cx);
            for body in bodies.clone() {
                bodies.extend(callout_body_editors(&body, &mut cx.cx));
            }
            let shown = bodies
                .iter()
                .map(|body| body.update(&mut cx.cx, |body, cx| body.display_text(cx)))
                .collect::<Vec<_>>();
            assert!(
                shown.iter().any(|shown| shown.contains("one\ntwo")),
                "{view} {boxed:?}: {shown:?}"
            );
        }
    }
}

#[test]
fn test_each_line_of_a_box_has_a_row() {
    for (body, rows) in [
        ("one\ntwo\nthree", 3),
        ("one\n\ntwo\nthree", 4),
        // The end of the code and where a link goes are not drawn.
        ("```\na\nb\n```", 3),
        ("one\n[site]: https://example.com", 1),
    ] {
        assert_eq!(body_height_estimate(body, false), rows, "{body:?}");
        let quote = format!("> {}", body.replace('\n', "\n> "));
        assert_eq!(quote_height_estimate(&quote, 0), rows, "{quote:?}");
    }
}

#[gpui::test]
async fn mixed_callout_lines_stay_apart_in_both_views(cx: &mut TestAppContext) {
    let body = "first  \nsecond\nthird $x=y$\nfourth\n\n- alpha\n  beta\n\n```\none\ntwo\n```\n\n| H | J |\n| --- | --- |\n| 12 | 34 |\n\nlast\nfinish";
    let quoted = body.replace('\n', "\n> ");
    for prefix in ["> [!note] Box\n", ""] {
        let text = format!("top\n\n{prefix}> {quoted}\n\nafter\n");
        let mut cx = written(&text, &mut cx.clone()).await;
        let editor = cx.editor.clone();
        for view in ["writing", "reading"] {
            if view == "reading" {
                read_it(&mut cx);
            }
            let body = callout_body_editors(&editor, &mut cx.cx).remove(0);
            let mut last = px(0.);
            for word in [
                "first", "second", "third", "fourth", "alpha", "beta", "last", "finish",
            ] {
                let bounds = body.update_in(&mut cx.cx, |body, window, cx| {
                    let at = body.text(cx).find(word).expect("a word");
                    let bounds = *body.last_bounds().expect("a drawn box");
                    body.bounds_for_range(at..at + 1, bounds, window, cx)
                        .expect("place of the word")
                });
                assert!(
                    bounds.top() >= last - px(1.),
                    "{view} {word} {bounds:?} after {last:?}"
                );
                last = bounds.bottom();
            }
            assert_eq!(editor.read_with(&cx.cx, |editor, cx| editor.text(cx)), text);
        }
    }
}
