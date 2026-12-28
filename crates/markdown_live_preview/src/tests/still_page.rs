//! The page stays still: selection changes that reveal nothing do no work, line
//! breaks do not rewrap the note, and a formula keeps its last drawing.

use super::*;
use editor::{RowExt as _, display_map::DisplayRow};

fn decoration_passes(cx: &mut EditorTestContext) -> usize {
    cx.update_editor(|editor, _, _| {
        editor
            .addon::<LivePreviewAddon>()
            .expect("live preview")
            .decoration_passes
    })
}

fn move_to(cx: &mut EditorTestContext, row: u32, column: u32) {
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(row, column)..Point::new(row, column)]);
        });
    });
    cx.executor().run_until_parked();
}

/// Widgets on screen, rather than those live preview believes it applied.
fn mounted_blocks(cx: &mut EditorTestContext) -> usize {
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        snapshot
            .blocks_in_range(DisplayRow(0)..snapshot.max_point().row().next_row())
            .count()
    })
}

#[gpui::test]
async fn test_moving_within_plain_text_skips_the_pass(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("# Title\n\nplˇain words\nmore **bold** text\n\n| a | b |\n| - | - |\n\nend");
    cx.executor().run_until_parked();
    let text = cx.display_text();
    let passes = decoration_passes(&mut cx);
    for (row, column) in [(2, 5), (3, 0), (3, 4), (3, 14), (1, 0), (8, 3), (4, 0)] {
        move_to(&mut cx, row, column);
        assert_eq!(decoration_passes(&mut cx), passes, "at {row}:{column}");
        assert_eq!(cx.display_text(), text, "at {row}:{column}");
    }
}

#[gpui::test]
async fn test_moving_without_a_preview_skips_the_pass(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("plain **bˇold**\nend");
    cx.executor().run_until_parked();
    cx.dispatch_action(ToggleLivePreview);
    cx.executor().run_until_parked();
    let passes = decoration_passes(&mut cx);
    move_to(&mut cx, 1, 1);
    move_to(&mut cx, 0, 10);
    assert_eq!(decoration_passes(&mut cx), passes);
    assert_eq!(cx.display_text(), cx.buffer_text());
}

#[gpui::test]
async fn test_moving_into_a_mark_still_reveals(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("# Title\n\nplˇain words\nmore **bold** text\n\n> quote\n> more\n\nend");
    cx.executor().run_until_parked();
    let rendered = cx.display_text();
    let mut passes = decoration_passes(&mut cx);

    // Into each construct, along inside it without another pass, and out.
    for (inside, further, source) in [
        ((3, 7), (3, 10), "**bold**"),
        ((0, 0), (0, 4), "# Title"),
        ((5, 1), (6, 2), "> quote"),
    ] {
        move_to(&mut cx, inside.0, inside.1);
        passes += 1;
        assert!(cx.display_text().contains(source), "{source} is revealed");
        assert_eq!(decoration_passes(&mut cx), passes, "into {source}");

        move_to(&mut cx, further.0, further.1);
        assert!(cx.display_text().contains(source), "{source} stays");
        assert_eq!(decoration_passes(&mut cx), passes, "inside {source}");

        move_to(&mut cx, 2, 2);
        passes += 1;
        assert_eq!(cx.display_text(), rendered, "{source} is hidden again");
        assert_eq!(decoration_passes(&mut cx), passes, "out of {source}");
    }
}

#[gpui::test]
async fn test_moving_from_mark_to_mark_reveals_each(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("*onˇe* and *two*");
    cx.executor().run_until_parked();
    assert_eq!(cx.display_text(), "*one* and two");
    move_to(&mut cx, 0, 13);
    assert_eq!(cx.display_text(), "one and *two*");
}

#[gpui::test]
async fn test_up_through_a_quote_restores_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("above\n\n> one\n> two\n\nbeˇlow\nlast");
    cx.executor().run_until_parked();
    let rendered = cx.display_text();
    assert_eq!(mounted_blocks(&mut cx), 1);

    for _ in 0..5 {
        cx.dispatch_action(zed_actions::editor::MoveUp);
        cx.executor().run_until_parked();
    }
    cx.assert_editor_state("abˇove\n\n> one\n> two\n\nbelow\nlast");
    assert_eq!(mounted_blocks(&mut cx), 1);
    assert_eq!(cx.display_text(), rendered);

    // A motion by lines takes away every quote ahead, including those it stops
    // short of, where the selection reveals no more than it did before.
    move_to(&mut cx, 6, 0);
    cx.update_editor(|editor, window, cx| {
        reveal_editable_blocks_toward(editor, true, cx);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(5, 0)..Point::new(5, 0)]);
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(mounted_blocks(&mut cx), 1);
    assert_eq!(cx.display_text(), rendered);
}

#[gpui::test]
async fn test_a_widget_taken_away_by_unfolding_returns(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("above\n\n| ˇa | b |\n| - | - |\n| c | d |\n\nbelow");
    cx.executor().run_until_parked();
    assert_eq!(mounted_blocks(&mut cx), 1);

    // As when a search lands on a match in the table the cursor is in.
    cx.update_editor(|editor, window, cx| {
        editor.unfold_ranges(&[Point::new(4, 2)..Point::new(4, 3)], false, false, cx);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(4, 2)..Point::new(4, 3)]);
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(mounted_blocks(&mut cx), 1);
}

#[gpui::test]
async fn test_leaving_an_opened_table_closes_it_for_good(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("above\n\n| a | b |\n| - | - |\n| c | d |\n\nbeˇlow");
    cx.executor().run_until_parked();
    // What the table's `</>` button does.
    cx.update_editor(|editor, window, cx| {
        let addon = editor
            .addon_mut::<LivePreviewAddon>()
            .expect("live preview");
        let range = addon.applied_blocks[0].range.clone();
        addon.source_revealed = Some(range);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(2, 0)..Point::new(2, 0)]);
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(mounted_blocks(&mut cx), 0);
    move_to(&mut cx, 4, 2);
    assert_eq!(mounted_blocks(&mut cx), 0, "still open further down");
    move_to(&mut cx, 0, 0);
    assert_eq!(mounted_blocks(&mut cx), 1);
    move_to(&mut cx, 3, 0);
    assert_eq!(
        mounted_blocks(&mut cx),
        1,
        "the cursor alone does not open it"
    );
}

#[gpui::test]
async fn test_enter_around_headings_keeps_the_wrapping(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let words = "words that go on for long enough to wrap ".repeat(8);
    let note = format!("# One {words}\n\nbody {words}\n\n## Two {words}\n\n### Three (x)\n\nend");
    cx.set_state(&format!("ˇ{note}"));
    cx.executor().run_until_parked();
    let rewraps = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| editor.display_map.read(cx).rewrap_count(cx))
    };
    let before = rewraps(&mut cx);

    for (name, row, column) in [
        ("in the text above", 2, 10),
        ("before a heading", 5, 0),
        ("after a heading", 8, 13),
        ("before the first heading", 0, 0),
    ] {
        move_to(&mut cx, row, column);
        cx.dispatch_action(editor::actions::Newline);
        cx.executor().run_until_parked();
        assert_eq!(rewraps(&mut cx), before, "{name}");
    }

    // The rows wrap as they do in a note opened with this text.
    move_to(&mut cx, 11, 0);
    let edited = cx.display_text();
    let text = cx.buffer_text();
    cx.set_state("ˇ");
    cx.executor().run_until_parked();
    cx.set_state(&format!("{text}ˇ"));
    cx.executor().run_until_parked();
    pretty_assertions::assert_eq!(cx.display_text(), edited);
}

/// What the cache holds for the note's only display formula.
fn formula_key(cx: &mut EditorTestContext) -> MathKey {
    cx.update_editor(|editor, _, _| {
        editor
            .addon::<LivePreviewAddon>()
            .expect("live preview")
            .applied_blocks
            .iter()
            .find_map(|block| match &block.kind {
                BlockRenderKind::Math { source } => Some(MathKey {
                    source: SharedString::from(source.clone()),
                    style: MathStyle::Display,
                }),
                _ => None,
            })
            .expect("a display formula")
    })
}

fn formula_failed(cx: &mut EditorTestContext) -> bool {
    let key = formula_key(cx);
    cx.update(|_, cx| {
        matches!(
            cx.global::<MathCache>().entries.get(&key),
            Some(MathEntry::Failed { .. })
        )
    })
}

fn type_text(cx: &mut EditorTestContext, text: &str) {
    cx.update_editor(|editor, window, cx| editor.insert(text, window, cx));
    cx.executor().run_until_parked();
}

fn draws(cx: &mut EditorTestContext, selector: &'static str) -> bool {
    cx.cx.debug_bounds(selector).is_some()
}

#[gpui::test]
async fn test_an_unfinished_equation_keeps_its_last_drawing(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("above\n\n$$\n\\sum_{i=1}^{n} \\frac{a}{b}ˇ\n$$\n\nbelow");
    cx.executor().run_until_parked();
    assert!(!draws(&mut cx, "mdlp-math-unfinished"));
    let (good_height, line_height) = first_block_height(&mut cx);
    assert!(
        good_height > line_height,
        "a formula taller than an empty block"
    );

    type_text(&mut cx, " + }");
    assert!(formula_failed(&mut cx));
    assert!(draws(&mut cx, "mdlp-math-unfinished"));
    let error = cx.cx.debug_bounds("mdlp-math-error").expect("the error");
    assert!(error.size.height <= line_height, "one line: {error:?}");
    let (failed_height, _) = first_block_height(&mut cx);
    assert!(
        failed_height >= good_height && failed_height <= good_height + line_height * 2.,
        "{good_height:?} became {failed_height:?}"
    );

    // A second bad state still falls back to the last good one.
    type_text(&mut cx, "x");
    assert!(formula_failed(&mut cx));
    assert!(draws(&mut cx, "mdlp-math-unfinished"));

    // Before the renderer has answered there is no error to show.
    let key = formula_key(&mut cx);
    cx.update_editor(|_, _, cx| {
        cx.global_mut::<MathCache>()
            .entries
            .insert(key, MathEntry::Pending);
        cx.notify();
    });
    cx.executor().run_until_parked();
    assert!(draws(&mut cx, "mdlp-math-unfinished"));
    assert!(!draws(&mut cx, "mdlp-math-error"));
    assert_eq!(first_block_height(&mut cx).0, good_height);
}

/// Types a key sequence in which only the first and last states are formulas,
/// checking that the drawing stays and nothing below it moves up.
fn assert_drawing_survives(cx: &mut EditorTestContext, name: &str, keys: &[&str]) {
    let (good_height, line_height) = first_block_height(cx);
    assert!(good_height > line_height * 1.5, "{name}: a tall formula");
    for key in keys {
        if *key == "\n" {
            cx.dispatch_action(editor::actions::Newline);
            cx.executor().run_until_parked();
        } else {
            type_text(cx, key);
        }
        let text = cx.buffer_text();
        assert!(draws(cx, "mdlp-math-unfinished"), "{name}: {text}");
        let height = first_block_height(cx).0;
        assert!(
            height >= good_height && height <= good_height + line_height * 2.,
            "{name}: {good_height:?} became {height:?} at {text}"
        );
    }
}

#[gpui::test]
async fn test_adding_a_row_to_an_equation_keeps_its_drawing(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for (name, note, keys) in [
        (
            "a row",
            "above\n\n$$\na = \\frac{1}{2}ˇ\n$$\n\nbelow",
            &["\n", "\\frac{"][..],
        ),
        (
            "in brackets",
            "above\n\n\\[\na = \\frac{1}{2}ˇ\n\\]\n\nbelow",
            &["\n", "\\frac{"],
        ),
        (
            "a row that reads as an underline",
            "above\n\n$$\na = \\frac{1}{2}ˇ\n$$\n\nbelow",
            &["\n", "= \\frac{"],
        ),
        (
            "while unfinished",
            "above\n\n$$\na = \\frac{1}{2}ˇ\n$$\n\nbelow",
            &[" + \\frac{", "\n"],
        ),
        (
            "the body again",
            "above\n\n$$\n«a = \\frac{1}{2}ˇ»\n$$\n\nbelow",
            &["", "\\frac{"],
        ),
    ] {
        cx.set_state(note);
        cx.executor().run_until_parked();
        assert_drawing_survives(&mut cx, name, keys);
    }

    type_text(&mut cx, "3}{4}");
    assert!(!formula_failed(&mut cx));
    assert!(!draws(&mut cx, "mdlp-math-unfinished"));
}

#[gpui::test]
async fn test_a_held_equation_is_source_until_the_cursor_returns(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("above\n\n$$\na = \\frac{1}{2}ˇ\n$$\n\nbelow");
    cx.executor().run_until_parked();
    cx.dispatch_action(editor::actions::Newline);
    cx.executor().run_until_parked();
    assert_eq!(mounted_blocks(&mut cx), 1);

    move_to(&mut cx, 7, 0);
    assert_eq!(mounted_blocks(&mut cx), 0, "it does not read as a formula");
    assert_eq!(cx.display_text(), cx.buffer_text());
    type_text(&mut cx, "far ");
    assert_eq!(mounted_blocks(&mut cx), 0);

    move_to(&mut cx, 4, 0);
    assert!(draws(&mut cx, "mdlp-math-unfinished"));
    type_text(&mut cx, "= \\frac{");
    assert!(formula_failed(&mut cx));
    assert!(draws(&mut cx, "mdlp-math-unfinished"));

    // Taken apart, it is a formula no more.
    cx.set_state("$$\na = b\n$ˇ$\n\nbelow");
    cx.executor().run_until_parked();
    assert_eq!(mounted_blocks(&mut cx), 1);
    cx.dispatch_action(editor::actions::Backspace);
    cx.executor().run_until_parked();
    assert_eq!(mounted_blocks(&mut cx), 0);
}

#[gpui::test]
async fn test_a_row_added_to_an_equation_leaves_the_next_one_alone(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    // One paragraph, where a blank row pairs the delimiters differently.
    cx.set_state("$$\na = \\frac{1}{2}ˇ\n$$\ntext\n$$\nb = c\n$$\nbelow");
    cx.executor().run_until_parked();
    let formulas = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            let mut formulas = addon
                .applied_blocks
                .iter()
                .map(|block| {
                    let rows = block.range.start.to_point(&snapshot).row
                        ..block.range.end.to_point(&snapshot).row;
                    (rows.start, rows.end, block.below)
                })
                .collect::<Vec<_>>();
            formulas.sort();
            formulas
        })
    };
    assert_eq!(formulas(&mut cx), [(0, 2, true), (4, 6, false)]);
    cx.dispatch_action(editor::actions::Newline);
    cx.executor().run_until_parked();
    assert_eq!(formulas(&mut cx), [(0, 3, true), (5, 7, false)]);
    type_text(&mut cx, "+ d");
    type_text(&mut cx, " = 1");
    assert_eq!(formulas(&mut cx), [(0, 3, true), (5, 7, false)]);
}

#[gpui::test]
async fn test_a_line_break_before_an_unfinished_equation_keeps_its_drawing(
    cx: &mut TestAppContext,
) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("above\n\n$$\na = \\frac{1}{2}ˇ\n$$\n\nbelow");
    cx.executor().run_until_parked();
    type_text(&mut cx, " + }");
    let (height, _) = first_block_height(&mut cx);
    move_to(&mut cx, 2, 0);
    cx.dispatch_action(editor::actions::Newline);
    cx.executor().run_until_parked();
    assert!(cx.buffer_text().starts_with("above\n\n\n$$"));
    assert!(draws(&mut cx, "mdlp-math-unfinished"));
    assert!(draws(&mut cx, "mdlp-math-error"));
    assert_eq!(first_block_height(&mut cx).0, height);
}

#[gpui::test]
async fn test_a_repaired_equation_drops_the_error(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("above\n\n$$\na = bˇ\n$$\n\nbelow");
    cx.executor().run_until_parked();
    type_text(&mut cx, " + }");
    assert!(draws(&mut cx, "mdlp-math-error"));
    cx.dispatch_action(editor::actions::Backspace);
    cx.executor().run_until_parked();
    assert!(!formula_failed(&mut cx));
    assert!(!draws(&mut cx, "mdlp-math-unfinished"));
    assert!(!draws(&mut cx, "mdlp-math-error"));
}

/// Types key by key, so that the editor closes brackets as it does for a student, and finds no
/// message on the way.
fn type_without_a_message(cx: &mut EditorTestContext, note: &str, typed: &str) {
    cx.set_state(note);
    cx.executor().run_until_parked();
    for key in typed.chars() {
        cx.simulate_input(&key.to_string());
        cx.executor().run_until_parked();
        let text = cx.buffer_text();
        assert!(!draws(cx, "mdlp-math-error"), "{text}");
    }
}

#[gpui::test]
async fn test_a_formula_being_typed_is_not_called_wrong(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let own_line = "above\n\n$$\na = bˇ\n$$\n\nbelow";
    let aligned = "above\n\n$$\n\\begin{aligned}\na &= bˇ\n\\end{aligned}\n$$\n\nbelow";
    let one_line = "above\n\n$$a = bˇ$$\n\nbelow";
    for typed in [
        r" + \frac{x}{a}",
        r" + e^{-\frac{x}{a}}",
        r" + (\frac{x}{a})",
        r" + \left( \frac{x}{a} \right)",
        r" + \left[ x \right]",
        r" + \sqrt[3]{x}",
    ] {
        for note in [own_line, aligned, one_line] {
            type_without_a_message(&mut cx, note, typed);
        }
    }

    // Nor where it stops half way, until the caret leaves.
    for typed in [r" + z^", r" + \sqrt[3", r" + \left( x"] {
        type_without_a_message(&mut cx, own_line, typed);
        assert!(formula_failed(&mut cx), "{typed}");
        move_to(&mut cx, 3, 0);
        assert!(draws(&mut cx, "mdlp-math-error"), "{typed}");
        move_to(&mut cx, 0, 0);
        assert!(draws(&mut cx, "mdlp-math-wrong"), "{typed}");
    }

    // A mistake is told at once: with more of the formula behind the caret, and before
    // closing signs.
    for (note, typed) in [
        ("above\n\n$$\na = ˇ + c\n$$\n\nbelow", r"\left("),
        ("above\n\n$$\na = (ˇ)\n$$\n\nbelow", "x^2^3"),
        (aligned, "^2^3"),
        (aligned, " + }"),
    ] {
        cx.set_state(note);
        cx.executor().run_until_parked();
        type_text(&mut cx, typed);
        assert!(draws(&mut cx, "mdlp-math-error"), "{note} {typed}");
    }
}

#[gpui::test]
async fn test_an_equation_that_was_never_good_shows_nothing(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇ$$\na = b\n$$\n$$\n\\frac{\n$$\n\nbelow");
    cx.executor().run_until_parked();
    move_to(&mut cx, 4, 3);
    assert!(!draws(&mut cx, "mdlp-math-unfinished"));

    // Nor does it take over the drawing of a formula deleted from its place.
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(0, 0)..Point::new(3, 0)]);
        });
    });
    cx.executor().run_until_parked();
    type_text(&mut cx, "");
    assert_eq!(cx.buffer_text(), "$$\n\\frac{\n$$\n\nbelow");
    assert!(formula_failed(&mut cx));
    assert!(!draws(&mut cx, "mdlp-math-unfinished"));
}

/// Each pass over the page brings up more widgets, and one frame has only a few
/// passes.
#[gpui::test]
async fn test_a_page_of_widgets_lower_than_thought(cx: &mut TestAppContext) {
    const ROWS: u32 = 20;
    let mut cx = markdown_test_context(cx).await;
    let lines = (0..ROWS).map(|row| format!("line {row}\n"));
    cx.set_state(&format!("ˇ{}", lines.collect::<String>()));
    cx.executor().run_until_parked();
    cx.update_editor(|editor, _, cx| {
        let buffer = editor.buffer().read(cx).snapshot(cx);
        let blocks = (0..ROWS).map(|row| BlockProperties {
            placement: BlockPlacement::Below(buffer.anchor_before(Point::new(row, 0))),
            height: Some(200),
            style: BlockStyle::Flex,
            render: Arc::new(|_| div().into_any_element()),
            priority: 0,
        });
        editor.insert_blocks(blocks, None, cx);
    });
    cx.executor().run_until_parked();
    cx.update_editor(|editor, _, cx| {
        let last_row = editor.display_snapshot(cx).max_point().row();
        assert_eq!(last_row, DisplayRow(2 * ROWS));
    });
}
