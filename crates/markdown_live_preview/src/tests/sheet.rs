use super::*;
use crate::sheet::{Sheet, covered_from, lay_sheet, uncover_next};
use editor::{
    SelectionEffects,
    actions::{
        Cancel, CutToEndOfLine, Delete, DeleteLine, DeleteToEndOfLine, DeleteToNextWordEnd,
        DuplicateLineDown, JoinLines, KillRingCut, MoveLeft, MoveLineDown, MoveRight, MoveToEnd,
        MoveToEndOfLine, NewlineBelow, SelectAll, SelectToEnd, Undo, UnfoldAll,
    },
    movement,
};
use zed_actions::editor::{MoveDown, MoveUp};

const NOTE: &str = indoc::indoc! {r"
    Firstˇ line
    of the opening.

    ## Heading

    - pear
      - stem
    - plum

    ```
    let code = 1;
    ```

    Tall $\dfrac{a}{b}$ and `mono` end.
"};

const DERIVATION: &str = indoc::indoc! {r"
    Beforeˇ

    $$
    \begin{aligned}
    a &= b \\
      &= \frac{c}{d} \\[4pt]
      &= e
    \end{aligned}
    $$

    After
"};

fn press(cx: &mut EditorTestContext, action: impl gpui::Action) {
    cx.dispatch_action(action);
    cx.executor().run_until_parked();
}

async fn open(note: &str, cx: &mut TestAppContext) -> EditorTestContext {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(note);
    cx.executor().run_until_parked();
    cx
}

fn sheet(cx: &mut EditorTestContext) -> Option<Sheet> {
    cx.update_editor(|editor, _, _| editor.addon::<LivePreviewAddon>().unwrap().sheet.clone())
}

fn shown_rows(cx: &mut EditorTestContext) -> Option<usize> {
    sheet(cx).and_then(|sheet| sheet.shown_rows)
}

fn cursor(cx: &mut EditorTestContext) -> Point {
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        editor.selections.newest_anchor().head().to_point(&snapshot)
    })
}

/// The LaTeX of the only display formula, as drawn, with its size.
fn drawn_formula(cx: &mut EditorTestContext) -> (SharedString, [f32; 3]) {
    cx.update_editor(|editor, _, cx| {
        let addon = editor.addon::<LivePreviewAddon>().unwrap();
        let mut keys = addon
            .applied_blocks
            .iter()
            .flat_map(|block| &block.math_keys);
        let key = keys.next().expect("a formula is drawn").clone();
        assert!(keys.next().is_none());
        match cx.global::<MathCache>().entries.get(&key) {
            Some(MathEntry::Ready {
                baseline_fraction,
                width_em,
                height_em,
                ..
            }) => (key.source, [*baseline_fraction, *width_em, *height_em]),
            _ => panic!("the formula is not typeset"),
        }
    })
}

#[gpui::test]
async fn test_the_sheet_covers_everything_below(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    assert!(cx.display_text().contains("plum"));
    let styles = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| {
            let heading = HighlightKey::MarkdownLivePreview(HEADING_STYLE_BASE + 2);
            let styled_heading = editor.text_highlights(heading, cx).is_some();
            let addon = editor.addon::<LivePreviewAddon>().unwrap();
            (styled_heading, addon.math_line_styles.len())
        })
    };
    assert_eq!(styles(&mut cx), (true, 1));

    press(&mut cx, ToggleSheet);
    // Not even an empty line shows that there is more.
    assert_eq!(cx.display_text(), "First line\nof the opening.");
    assert_eq!(applied_block_count(&mut cx), 0);
    assert_eq!(styles(&mut cx), (false, 0));
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        assert_eq!(snapshot.visual_y_for_row(2.0), 2.0);
    });

    press(&mut cx, ToggleSheet);
    assert_eq!(sheet(&mut cx), None);
    assert!(cx.display_text().contains("plum"));
    assert_eq!(applied_block_count(&mut cx), 1);
    assert_eq!(styles(&mut cx), (true, 1));
}

#[gpui::test]
async fn test_down_uncovers_one_piece(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    press(&mut cx, ToggleSheet);

    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx).row, 1, "there was a line to move to");
    assert_eq!(cx.display_text(), "First line\nof the opening.");

    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx), Point::new(3, 0));
    assert_eq!(cx.display_text(), "First line\nof the opening.\n\nHeading");

    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx), Point::new(5, 0));
    assert!(cx.display_text().ends_with("stem"));

    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx).row, 6);
    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx), Point::new(7, 0));
    assert!(cx.display_text().ends_with("plum"));
    assert_eq!(applied_block_count(&mut cx), 0);

    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx), Point::new(9, 0));
    assert_eq!(applied_block_count(&mut cx), 1);
    assert!(!cx.display_text().contains("Tall"));
    assert!(sheet(&mut cx).is_some());

    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx), Point::new(13, 0));
    assert!(cx.display_text().contains("mono"));
    assert_eq!(sheet(&mut cx), None, "nothing is left to cover");
}

#[gpui::test]
async fn test_down_uncovers_one_row_of_a_derivation(cx: &mut TestAppContext) {
    let mut cx = open(DERIVATION, cx).await;
    let (whole, _) = drawn_formula(&mut cx);
    press(&mut cx, ToggleSheet);
    assert_eq!(cx.display_text(), "Before");

    press(&mut cx, MoveDown);
    assert_eq!(shown_rows(&mut cx), Some(1));
    assert_eq!(cursor(&mut cx), Point::new(2, 0));
    let (first, _) = drawn_formula(&mut cx);
    assert_eq!(first.matches(r"\phantom").count(), 2, "{first}");

    press(&mut cx, MoveDown);
    assert_eq!(shown_rows(&mut cx), Some(2));
    assert_eq!(cursor(&mut cx), Point::new(5, 2));
    let (second, _) = drawn_formula(&mut cx);
    assert_eq!(second.matches(r"\phantom").count(), 1, "{second}");

    press(&mut cx, MoveDown);
    assert_eq!(shown_rows(&mut cx), None);
    assert_eq!(cursor(&mut cx), Point::new(6, 2));
    assert_eq!(drawn_formula(&mut cx).0, whole);
    assert!(!cx.display_text().contains("After"));

    press(&mut cx, MoveDown);
    assert!(cx.display_text().contains("After"));
    assert_eq!(sheet(&mut cx), None);
}

#[gpui::test]
async fn test_the_sheet_is_laid_after_the_row_the_cursor_is_in(cx: &mut TestAppContext) {
    let mut cx = open(DERIVATION, cx).await;
    for (row, column, shown) in [
        (2, 0, Some(1)),
        (4, 8, Some(1)),
        (5, 0, Some(2)),
        (6, 4, None),
        (8, 2, None),
        (9, 0, None),
    ] {
        cx.update_editor(|editor, window, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let below = snapshot.anchor_before(Point::new(row, column));
            lay_sheet(editor, below, window, cx);
        });
        assert_eq!(shown_rows(&mut cx), shown, "at {row}:{column}");
        assert_eq!(applied_block_count(&mut cx), 1);
        assert!(!cx.display_text().contains("After"));
    }
    // Under the last piece there is nothing to cover.
    press(&mut cx, Cancel);
    cx.set_state("one\n\ntwoˇ\n\n");
    cx.executor().run_until_parked();
    press(&mut cx, ToggleSheet);
    assert_eq!(sheet(&mut cx), None);
}

#[gpui::test]
async fn test_uncovered_rows_do_not_move(cx: &mut TestAppContext) {
    let mut cx = open(DERIVATION, cx).await;
    let (_, whole) = drawn_formula(&mut cx);
    let (whole_height, _) = first_block_height(&mut cx);
    press(&mut cx, ToggleSheet);
    for _ in 0..3 {
        press(&mut cx, MoveDown);
        let (source, covered) = drawn_formula(&mut cx);
        for (whole, covered) in whole.into_iter().zip(covered) {
            assert!((whole - covered).abs() < 1e-4, "{source}");
        }
        assert_eq!(first_block_height(&mut cx).0, whole_height);
        // The LaTeX is never on screen, not even while the next row is
        // being typeset.
        assert!(!cx.display_text().contains("aligned"));
    }
}

#[gpui::test]
async fn test_the_sheet_keeps_formulas_drawn_under_the_cursor(cx: &mut TestAppContext) {
    let mut cx = open(
        "An $xˇ^2$ here\nand **bold**\n\n$$ a = b $$\n\n> quoted\n> text\n\nlast",
        cx,
    )
    .await;
    assert!(cx.display_text().contains("$x^2$"));
    press(&mut cx, ToggleSheet);
    assert!(!cx.display_text().contains('$'), "{}", cx.display_text());
    // The lines of a paragraph stay as they are written.
    assert!(cx.display_text().ends_with("here\nand bold"));

    for (blocks, row) in [(0, 1), (1, 3), (2, 5)] {
        press(&mut cx, MoveDown);
        assert_eq!(cursor(&mut cx).row, row);
        assert_eq!(applied_block_count(&mut cx), blocks);
        assert!(!cx.display_text().contains('$'), "{}", cx.display_text());
        assert!(!cx.display_text().contains("quoted"));
    }
    // Moving about among them opens none either.
    press(&mut cx, MoveUp);
    assert_eq!(applied_block_count(&mut cx), 2);
    press(&mut cx, MoveDown);
    assert_eq!(applied_block_count(&mut cx), 2);
    assert!(!cx.display_text().contains("quoted"));

    press(&mut cx, Cancel);
    assert!(cx.display_text().contains("quoted"));
}

#[gpui::test]
async fn test_typing_lifts_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open("oneˇ two\n\nthree\n\nfour", cx).await;
    press(&mut cx, ToggleSheet);
    assert!(sheet(&mut cx).is_some());
    // The end of the last line showing is not the end of the note.
    press(&mut cx, MoveToEndOfLine::default());
    cx.update_editor(|editor, window, cx| editor.handle_input("!", window, cx));
    cx.executor().run_until_parked();
    assert_eq!(sheet(&mut cx), None);
    cx.assert_editor_state("one two!ˇ\n\nthree\n\nfour");
    assert_eq!(cx.display_text(), cx.buffer_text());
}

#[gpui::test]
async fn test_undo_and_an_edit_lift_the_sheet_and_a_reload_does_not(cx: &mut TestAppContext) {
    let mut cx = open("oneˇ\n\ntwo", cx).await;
    cx.update_editor(|editor, window, cx| editor.handle_input("!", window, cx));
    press(&mut cx, ToggleSheet);
    assert!(sheet(&mut cx).is_some());
    press(&mut cx, Undo);
    assert_eq!(sheet(&mut cx), None);
    assert_eq!(cx.display_text(), "one\n\ntwo");

    press(&mut cx, ToggleSheet);
    assert!(sheet(&mut cx).is_some());
    cx.update_buffer(|buffer, cx| {
        buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
    });
    cx.executor().run_until_parked();
    assert!(sheet(&mut cx).is_some());
    assert!(!cx.display_text().contains("two"));
    press(&mut cx, ToggleSheet);
    assert_eq!(sheet(&mut cx), None);

    // A change that no command of this editor made.
    press(&mut cx, ToggleSheet);
    assert!(sheet(&mut cx).is_some());
    cx.update_buffer(|buffer, cx| buffer.edit([(0..0, "zero ")], None, cx));
    cx.executor().run_until_parked();
    assert_eq!(sheet(&mut cx), None);
    assert_eq!(cx.display_text(), "zero one\n\ntwo");
}

/// The cursor is heard of before the edit is.
#[gpui::test]
async fn test_undo_on_covered_text_lifts_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open("one\n\ntwoˇ\n\nthree", cx).await;
    cx.update_editor(|editor, window, cx| editor.handle_input("!", window, cx));
    cx.executor().run_until_parked();
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([Point::zero()..Point::zero()])
        });
    });
    press(&mut cx, ToggleSheet);
    assert!(sheet(&mut cx).is_some());
    assert_eq!(cx.display_text(), "one");
    press(&mut cx, Undo);
    assert_eq!(sheet(&mut cx), None);
    assert_eq!(cx.display_text(), "one\n\ntwo\n\nthree");
}

/// To the editor all the covered text is on the last line showing.
#[gpui::test]
async fn test_editing_commands_do_not_reach_under_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open("ˇ", cx).await;
    let commands: Vec<Box<dyn gpui::Action>> = vec![
        Box::new(Delete),
        Box::new(DeleteLine),
        Box::new(DeleteToEndOfLine),
        Box::new(DeleteToNextWordEnd::default()),
        Box::new(CutToEndOfLine::default()),
        Box::new(KillRingCut),
        Box::new(DuplicateLineDown),
        Box::new(MoveLineDown),
        Box::new(JoinLines),
        Box::new(NewlineBelow),
    ];
    for note in ["one ˇtwo\n\nthree\n\nfour", "one twoˇ\n\nthree\n\nfour"] {
        for command in &commands {
            let mut run = |covered: bool| {
                cx.set_state(note);
                cx.executor().run_until_parked();
                if covered {
                    press(&mut cx, ToggleSheet);
                    assert!(sheet(&mut cx).is_some());
                }
                cx.update(|window, cx| window.dispatch_action(command.boxed_clone(), cx));
                cx.executor().run_until_parked();
                assert_eq!(sheet(&mut cx), None);
                (cx.buffer_text(), cursor(&mut cx))
            };
            let expected = run(false);
            assert_eq!(run(true), expected, "{} in {note:?}", command.name());
        }
    }
}

/// Vim's commands and the mouse edit without an editor action.
#[gpui::test]
async fn test_transactions_do_not_reach_under_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open("one ˇtwo\n\nthree\n\nfour", cx).await;
    press(&mut cx, ToggleSheet);
    cx.update_editor(|editor, window, cx| {
        editor.transact(window, cx, |editor, window, cx| {
            editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.move_with(&mut |map, selection| {
                    let end = movement::line_end(map, selection.head(), false);
                    selection.set_head(end, text::SelectionGoal::None);
                });
            });
            editor.insert("", window, cx);
        });
    });
    cx.executor().run_until_parked();
    cx.assert_editor_state("one ˇ\n\nthree\n\nfour");
    assert_eq!(sheet(&mut cx), None);

    // A paste where the pointer is, past the end of the last line showing.
    press(&mut cx, ToggleSheet);
    cx.update_editor(|editor, window, cx| {
        let end = editor.buffer().read(cx).snapshot(cx).len();
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([end..end]);
        });
        editor.insert("2", window, cx);
    });
    cx.executor().run_until_parked();
    cx.assert_editor_state("one 2ˇ\n\nthree\n\nfour");
}

#[gpui::test]
async fn test_escape_lifts_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    let before = cx.display_text();
    press(&mut cx, ToggleSheet);
    assert_ne!(cx.display_text(), before);
    press(&mut cx, Cancel);
    assert_eq!(sheet(&mut cx), None);
    assert_eq!(cx.display_text(), before);
    assert_eq!(cursor(&mut cx), Point::new(0, 5));
}

#[gpui::test]
async fn test_the_sheet_leaves_folds_alone(cx: &mut TestAppContext) {
    let mut cx = open("topˇ\n\nalpha\n\nbeta\n\ngamma\n\ndelta", cx).await;
    cx.update_editor(|editor, window, cx| {
        editor.fold_ranges(vec![Point::new(4, 0)..Point::new(6, 5)], false, window, cx);
    });
    let folds = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| {
            let snapshot = editor.display_snapshot(cx);
            let buffer = snapshot.buffer_snapshot();
            snapshot
                .folds_in_range(MultiBufferOffset(0)..buffer.len())
                .map(|fold| fold.range.start.to_point(buffer)..fold.range.end.to_point(buffer))
                .collect::<Vec<_>>()
        })
    };
    let folded = folds(&mut cx);
    assert_eq!(folded, [Point::new(4, 0)..Point::new(6, 5)]);

    press(&mut cx, ToggleSheet);
    assert_eq!(cx.display_text(), "top");
    assert_eq!(folds(&mut cx), folded);
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        assert!(!snapshot.fold_snapshot().is_line_folded(MultiBufferRow(0)));
    });

    press(&mut cx, MoveDown);
    assert_eq!(cx.display_text(), "top\n\nalpha");
    // What the reader folded away is not a stop of its own.
    press(&mut cx, MoveDown);
    assert_eq!(cx.display_text(), "top\n\nalpha\n\n⋯\n\ndelta");
    assert_eq!(cursor(&mut cx), Point::new(8, 0));
    assert_eq!(folds(&mut cx), folded);

    cx.set_state("oneˇ\n\ntwo");
    cx.executor().run_until_parked();
    press(&mut cx, ToggleSheet);
    press(&mut cx, UnfoldAll);
    assert_eq!(cx.display_text(), "one");
}

#[gpui::test]
async fn test_the_sheet_never_changes_the_text(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    for note in [NOTE, DERIVATION] {
        cx.set_state(note);
        cx.executor().run_until_parked();
        let state = |cx: &mut EditorTestContext| {
            cx.buffer(|buffer, _| (buffer.text(), buffer.version(), buffer.is_dirty()))
        };
        let before = state(&mut cx);
        press(&mut cx, ToggleSheet);
        assert!(sheet(&mut cx).is_some());
        for _ in 0..10 {
            press(&mut cx, MoveDown);
        }
        assert_eq!(sheet(&mut cx), None);
        press(&mut cx, MoveUp);
        press(&mut cx, ToggleSheet);
        press(&mut cx, Cancel);
        assert_eq!(state(&mut cx), before);
    }
}

fn covered(cx: &mut EditorTestContext) -> Option<Point> {
    cx.update_editor(|editor, _, cx| covered_from(editor, cx))
}

#[gpui::test]
async fn test_covered_from_is_none_without_a_sheet(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    assert_eq!(covered(&mut cx), None);
}

#[gpui::test]
async fn test_covered_from_is_the_first_covered_line(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    press(&mut cx, ToggleSheet);
    // The heading, not the blank line above it.
    assert_eq!(covered(&mut cx), Some(Point::new(3, 0)));
}

#[gpui::test]
async fn test_covered_from_reaches_into_a_derivation(cx: &mut TestAppContext) {
    let mut cx = open(DERIVATION, cx).await;
    press(&mut cx, ToggleSheet);
    for expected in [
        Point::new(2, 0),
        Point::new(5, 2),
        Point::new(6, 2),
        Point::new(10, 0),
    ] {
        assert_eq!(covered(&mut cx), Some(expected));
        press(&mut cx, MoveDown);
    }
    assert_eq!(sheet(&mut cx), None);
    assert_eq!(covered(&mut cx), None);

    press(&mut cx, MoveUp);
    press(&mut cx, ToggleSheet);
    assert!(covered(&mut cx).is_some());
    press(&mut cx, Cancel);
    assert_eq!(covered(&mut cx), None);
}

#[gpui::test]
async fn test_selections_stay_out_from_under_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open("oneˇ\n\ntwo\n\nthree", cx).await;
    press(&mut cx, ToggleSheet);
    press(&mut cx, SelectAll);
    cx.assert_editor_state("«oneˇ»\n\ntwo\n\nthree");
    press(&mut cx, MoveToEnd);
    cx.assert_editor_state("oneˇ\n\ntwo\n\nthree");
    assert!(sheet(&mut cx).is_some());

    // A jump asks to see where it goes.
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(2, 1)..Point::new(2, 1)]);
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(sheet(&mut cx), None);
    cx.assert_editor_state("one\n\ntˇwo\n\nthree");
}

/// The selection is read before the sheet lifts.
#[gpui::test]
async fn test_a_match_at_the_end_of_the_covered_text_lifts_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open("| a |\n| - |\n\noneˇ\n\nlast", cx).await;
    press(&mut cx, ToggleSheet);
    assert!(!cx.display_text().contains("last"));
    assert_eq!(applied_block_count(&mut cx), 1);
    let last_word = Point::new(5, 0)..Point::new(5, 4);
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([last_word.clone()]);
        });
        let snapshot = editor.display_snapshot(cx);
        let selected = editor.selections.newest::<Point>(&snapshot);
        assert_eq!(selected.range(), last_word);
    });
    cx.executor().run_until_parked();
    assert_eq!(sheet(&mut cx), None);
    cx.assert_editor_state("| a |\n| - |\n\none\n\n«lastˇ»");
}

#[gpui::test]
async fn test_a_jump_to_a_covered_row_lifts_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open(DERIVATION, cx).await;
    press(&mut cx, ToggleSheet);
    press(&mut cx, MoveDown);
    press(&mut cx, MoveDown);
    assert_eq!(shown_rows(&mut cx), Some(2));
    // Moving about on the formula is no jump.
    press(&mut cx, MoveToEndOfLine::default());
    press(&mut cx, MoveLeft);
    press(&mut cx, MoveRight);
    press(&mut cx, MoveRight);
    press(&mut cx, MoveLeft);
    press(&mut cx, MoveUp);
    press(&mut cx, SelectToEnd);
    press(&mut cx, MoveToEnd);
    press(&mut cx, MoveLeft);
    assert_eq!(shown_rows(&mut cx), Some(2));

    for (row, lifts) in [(5, false), (6, true)] {
        cx.update_editor(|editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([Point::new(row, 5)..Point::new(row, 6)]);
            });
        });
        cx.executor().run_until_parked();
        assert_eq!(sheet(&mut cx).is_none(), lifts, "to row {row}");
    }
}

/// Uncovering what live preview hides whole would be a press that shows
/// nothing.
#[gpui::test]
async fn test_hidden_text_is_not_a_stop(cx: &mut TestAppContext) {
    let note = indoc::indoc! {"
        oneˇ

        %%hidden%%

        %%
        hidden

        too
        %%

        two

        ^hidden

        $$ x $$
        ^hidden-2

        %%also hidden%% ^hidden-3
    "};
    let mut cx = open(note, cx).await;
    press(&mut cx, ToggleSheet);
    assert_eq!(cx.display_text(), "one");
    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx), Point::new(10, 0));
    assert!(!cx.display_text().contains("hidden"));
    assert!(cx.display_text().ends_with("two"));

    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx), Point::new(14, 0));
    assert_eq!(applied_block_count(&mut cx), 1);
    assert_eq!(sheet(&mut cx), None, "nothing that shows is left to cover");
    assert!(!cx.display_text().contains("hidden"));

    press(&mut cx, ToggleSheet);
    assert_eq!(sheet(&mut cx), None);
}

/// An id on a line of its own names the paragraph right above it.
#[gpui::test]
async fn test_hidden_lines_leave_no_empty_row_at_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open(
        "one ˇtwo\n^first\n\nthree\n%%note%%\n^second\n\nfour\n^third",
        cx,
    )
    .await;
    press(&mut cx, ToggleSheet);
    assert_eq!(cx.display_text(), "one two");
    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx), Point::new(3, 0));
    assert!(
        cx.display_text().ends_with("three"),
        "{}",
        cx.display_text()
    );
    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx), Point::new(7, 0));
    assert!(cx.display_text().ends_with("four"), "{}", cx.display_text());
    assert_eq!(sheet(&mut cx), None);
}

/// Lays the sheet from the first line of `note` and uncovers all of it.
fn uncover_all(note: &str, cx: &mut EditorTestContext) {
    cx.set_state(note);
    cx.executor().run_until_parked();
    press(cx, ToggleSheet);
    assert!(sheet(cx).is_some());
    for _ in 0..10 {
        if sheet(cx).is_none() {
            break;
        }
        press(cx, MoveDown);
    }
    assert_eq!(sheet(cx), None);
}

/// What is on the page: its text, and each widget with whether it stands in for
/// its source.
fn page(cx: &mut EditorTestContext) -> (String, Vec<(String, bool)>) {
    let widgets = cx.update_editor(|editor, _, _| {
        let addon = editor.addon::<LivePreviewAddon>().unwrap();
        let blocks = addon.applied_blocks.iter();
        blocks
            .map(|block| (block.source.clone(), !block.below))
            .collect()
    });
    (cx.display_text(), widgets)
}

fn set_cursor(cx: &mut EditorTestContext, point: Point) {
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([point..point]);
        });
    });
    cx.executor().run_until_parked();
}

const LAST_PIECES: [&str; 8] = [
    "$$ a = b $$",
    "$$\n\\begin{aligned}\na &= b \\\\\n  &= c\n\\end{aligned}\n$$",
    "> [!note] Last\n> body",
    "> quoted\n> text",
    "| a | b |\n| - | - |\n| c | d |",
    "![[figure.png]]",
    "## Last heading",
    "**Bold** and $x$ in the last line.",
];

#[gpui::test]
async fn test_the_last_piece_stays_drawn(cx: &mut TestAppContext) {
    let mut cx = open("ˇ", cx).await;
    for piece in LAST_PIECES {
        for end in ["", "\n\n"] {
            let note = format!("topˇ\n\n{piece}{end}");
            cx.set_state(&note);
            cx.executor().run_until_parked();
            let drawn = page(&mut cx);

            uncover_all(&note, &mut cx);
            let on_piece = cursor(&mut cx);
            assert!(on_piece.row >= 2, "{piece}");
            assert_eq!(page(&mut cx), drawn, "{piece}");

            // Neither key has a sheet to lift or anything to cover.
            press(&mut cx, Cancel);
            press(&mut cx, ToggleSheet);
            assert_eq!(sheet(&mut cx), None, "{piece}");
            assert_eq!(page(&mut cx), drawn, "{piece}");

            // Setting the cursor where it is already is what a click does.
            set_cursor(&mut cx, on_piece);
            let opened = page(&mut cx);
            let opens_at_the_cursor = !piece.starts_with(['|', '!']);
            assert_eq!(opened != drawn, opens_at_the_cursor, "{piece}");

            // From here on the page is as it would be had there been no sheet.
            set_cursor(&mut cx, Point::new(0, 0));
            assert_eq!(page(&mut cx), drawn, "{piece}");
            set_cursor(&mut cx, on_piece);
            assert_eq!(page(&mut cx), opened, "{piece}");
        }
    }
}

#[gpui::test]
async fn test_moving_on_the_last_piece_opens_it(cx: &mut TestAppContext) {
    let mut cx = open("ˇ", cx).await;
    let note = "topˇ\n\n**Bold** and $x$";
    uncover_all(note, &mut cx);
    assert_eq!(cx.display_text(), "top\n\nBold and ⋯");
    press(&mut cx, MoveRight);
    assert_eq!(cx.display_text(), "top\n\n**Bold** and ⋯");
    // The same cursor in the same place, but it was moved there.
    press(&mut cx, MoveLeft);
    assert_eq!(cursor(&mut cx), Point::new(2, 0));
    assert_eq!(cx.display_text(), "top\n\n**Bold** and ⋯");

    // Down goes on to the second line of a quote, as it always does.
    uncover_all("topˇ\n\n> quoted\n> text", &mut cx);
    assert_eq!(applied_block_count(&mut cx), 1);
    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx).row, 3);
    assert!(cx.display_text().ends_with("> quoted\n> text"));

    // Leaving a formula upwards leaves it drawn.
    uncover_all("topˇ\n\n$$\na\n$$\n", &mut cx);
    let drawn = page(&mut cx);
    press(&mut cx, MoveUp);
    assert!(cursor(&mut cx).row < 2);
    assert_eq!(page(&mut cx), drawn);
}

/// Without a sheet too, and only for as long as the cursor is not moved.
#[gpui::test]
async fn test_the_formula_with_the_cursor_can_be_kept_drawn(cx: &mut TestAppContext) {
    let mut cx = open("ˇ", cx).await;
    cx.set_state("topˇ\n\n$$\na\n$$\n");
    cx.executor().run_until_parked();
    let drawn = page(&mut cx);
    set_cursor(&mut cx, Point::new(3, 0));
    let opened = page(&mut cx);
    assert_ne!(opened, drawn);
    cx.update_editor(|editor, _, cx| crate::sheet::keep_drawn_at_cursor(editor, cx));
    assert_eq!(page(&mut cx), drawn);
    set_cursor(&mut cx, Point::new(3, 0));
    assert_eq!(page(&mut cx), opened);
}

#[gpui::test]
async fn test_clicking_the_last_piece_opens_it(cx: &mut TestAppContext) {
    let mut cx = open("ˇ", cx).await;
    for (piece, selector) in [
        ("> [!note] Last\n> body", "mdlp-callout-title-Last"),
        ("> quoted\n> text", "mdlp-prose-block"),
    ] {
        uncover_all(&format!("topˇ\n\n{piece}\n"), &mut cx);
        assert_eq!(applied_block_count(&mut cx), 1);
        click_debug_element(&mut cx, selector);
        assert_eq!(applied_block_count(&mut cx), 0, "{piece}");
        assert!(cx.display_text().contains(piece));
    }
}

/// To the editor all of a widget is on one line.
#[gpui::test]
async fn test_editing_the_last_piece_edits_its_source(cx: &mut TestAppContext) {
    let mut cx = open("ˇ", cx).await;
    let commands: Vec<Box<dyn gpui::Action>> = vec![
        Box::new(Delete),
        Box::new(DeleteLine),
        Box::new(DeleteToEndOfLine),
        Box::new(DuplicateLineDown),
        Box::new(JoinLines),
        Box::new(NewlineBelow),
    ];
    for piece in ["$$\na = b\n$$", "> quoted\n> text"] {
        for command in &commands {
            let mut run = |covered: bool| {
                let note = format!("topˇ\n\n{piece}\n");
                if covered {
                    uncover_all(&note, &mut cx);
                } else {
                    cx.set_state(&note);
                    cx.executor().run_until_parked();
                    set_cursor(&mut cx, Point::new(2, 0));
                }
                cx.update(|window, cx| window.dispatch_action(command.boxed_clone(), cx));
                cx.executor().run_until_parked();
                (cx.buffer_text(), cursor(&mut cx), page(&mut cx))
            };
            let expected = run(false);
            assert_eq!(run(true), expected, "{} in {piece:?}", command.name());
        }
    }

    // An edit that leaves the cursor alone.
    uncover_all("topˇ\n\n> quoted\n> text", &mut cx);
    cx.update_buffer(|buffer, cx| buffer.edit([(0..0, "the ")], None, cx));
    cx.executor().run_until_parked();
    assert!(cx.display_text().ends_with("> quoted\n> text"));
}

/// Nothing shows when what is left is folded away, so what does stays drawn.
#[gpui::test]
async fn test_uncovering_only_a_fold_opens_nothing(cx: &mut TestAppContext) {
    let mut cx = open("topˇ\n\n> quoted\n> text\n\ngamma\n\ndelta", cx).await;
    cx.update_editor(|editor, window, cx| {
        editor.fold_ranges(vec![Point::new(5, 0)..Point::new(7, 5)], false, window, cx);
    });
    press(&mut cx, ToggleSheet);
    press(&mut cx, MoveDown);
    assert_eq!(cursor(&mut cx), Point::new(2, 0));
    press(&mut cx, MoveDown);
    assert_eq!(sheet(&mut cx), None);
    assert_eq!(applied_block_count(&mut cx), 1);
    assert!(!cx.display_text().contains("quoted"));
}

#[gpui::test]
async fn test_covered_formulas_stay_typeset(cx: &mut TestAppContext) {
    let mut cx = open(
        "topˇ\n\nAn $x^2$ here.\n\n$$ a = b $$\n\n| $c$ | d |\n| - | - |\n| e | f |\n",
        cx,
    )
    .await;
    let unused = |cx: &mut EditorTestContext| {
        cx.update(|_, cx| {
            let cache = cx.global::<MathCache>();
            assert!(cache.entries.len() >= 3);
            cache.inactive.len()
        })
    };
    assert_eq!(unused(&mut cx), 0);
    press(&mut cx, ToggleSheet);
    assert!(sheet(&mut cx).is_some());
    assert_eq!(unused(&mut cx), 0, "the cache may drop unused formulas");
}

#[gpui::test]
async fn test_uncovering_scrolls_only_as_far_as_the_piece_and_hint_need(cx: &mut TestAppContext) {
    let paragraph = "line\n".repeat(6);
    let derivation = format!(
        "$$\n\\begin{{aligned}}\n{}\\end{{aligned}}\n$$\n",
        "a &= \\frac{b}{c} \\\\\n".repeat(4)
    );
    let mut cx = open(
        &format!("topˇ\n\n{paragraph}\n{paragraph}\n{derivation}\n{paragraph}\nend"),
        cx,
    )
    .await;
    cx.cx
        .simulate_resize(gpui::size(gpui::px(800.), gpui::px(300.)));
    cx.executor().run_until_parked();
    press(&mut cx, ToggleSheet);

    let mut scrolls = 0;
    while sheet(&mut cx).is_some() {
        let scrolled = |cx: &mut EditorTestContext| {
            cx.update_editor(|editor, _, cx| {
                let position = editor.scroll_position(cx).y;
                editor.display_snapshot(cx).visual_y_for_row(position)
            })
        };
        let before = scrolled(&mut cx);
        cx.update_editor(|editor, window, cx| assert!(uncover_next(editor, window, cx)));
        for _ in 0..3 {
            cx.executor().run_until_parked();
            cx.cx.update(|window, cx| window.simulate_next_frame(cx));
        }
        cx.executor().run_until_parked();
        let after = scrolled(&mut cx);
        let (bottom, visible) = cx.update_editor(|editor, _, cx| {
            let snapshot = editor.display_snapshot(cx);
            let rows = f64::from(snapshot.max_point().row().0) + 1.0;
            (
                snapshot.visual_y_for_row(rows),
                editor.visible_line_count().expect("the note was drawn"),
            )
        });
        assert!(visible > 7.0 && visible < 20.0, "{visible} lines show");
        let hint = cx.cx.debug_bounds("sheet-hint");
        assert_eq!(hint.is_some(), sheet(&mut cx).is_some());
        let extra = cx.update_editor(|editor, window, cx| {
            let line = editor
                .style(cx)
                .text
                .line_height_in_pixels(window.rem_size());
            hint.map_or(0., |hint| f64::from(hint.size.height / line))
        });
        let needed = before.max(bottom + extra - visible);
        assert!(
            (after - needed).abs() < 0.1,
            "scrolled from {before} to {after} instead of {needed}"
        );
        scrolls += usize::from(after != before);
    }
    assert!(scrolls > 1);
}

#[gpui::test]
async fn test_a_drag_over_the_sheet_does_not_show_more(cx: &mut TestAppContext) {
    let mut cx = open(NOTE, cx).await;
    press(&mut cx, ToggleSheet);
    cx.cx.update(|window, cx| window.draw(cx).clear(cx));
    let hint = cx.cx.debug_bounds("sheet-hint").expect("the sheet");
    let at = gpui::point(hint.center().x, hint.bottom() + px(30.));
    let before = sheet(&mut cx);
    let none = gpui::Modifiers::none();
    for (slip, shows_more) in [(px(60.), false), (px(3.), true)] {
        let to = at + gpui::point(slip, px(0.));
        cx.cx.simulate_mouse_down(at, gpui::MouseButton::Left, none);
        cx.cx
            .simulate_mouse_move(to, Some(gpui::MouseButton::Left), none);
        cx.cx.simulate_mouse_up(to, gpui::MouseButton::Left, none);
        cx.executor().run_until_parked();
        assert_eq!(sheet(&mut cx) != before, shows_more, "{slip:?}");
    }
}

#[gpui::test]
async fn test_only_a_rendered_page_can_be_covered(cx: &mut TestAppContext) {
    let mut cx = open("oneˇ\n\ntwo", cx).await;
    let available = |cx: &mut EditorTestContext| {
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.is_action_available(&ToggleSheet, cx)
        })
    };
    assert!(available(&mut cx));
    press(&mut cx, ToggleSheet);
    assert!(sheet(&mut cx).is_some());
    press(&mut cx, ToggleLivePreview);
    assert_eq!(sheet(&mut cx), None);
    assert_eq!(cx.display_text(), "one\n\ntwo");
    assert!(!available(&mut cx));
}

/// Vim types the text of an insertion again without the keyboard.
#[gpui::test]
async fn test_a_repeated_insertion_does_not_reach_under_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open("oneˇ\n\ntwo\n\nthree", cx).await;
    press(&mut cx, ToggleSheet);
    cx.update_editor(|editor, window, cx| {
        let end = editor.buffer().read(cx).snapshot(cx).len();
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([end..end]);
        });
        editor.replay_insert_event("!", None, window, cx);
    });
    cx.executor().run_until_parked();
    cx.assert_editor_state("one!ˇ\n\ntwo\n\nthree");
}

/// An equation that does not read as one for now shows its source, which has no
/// rows to cover.
#[gpui::test]
async fn test_the_sheet_is_laid_after_a_held_equation(cx: &mut TestAppContext) {
    let mut cx = open(&DERIVATION.replace('ˇ', "").replacen(r"\\", r"\\ˇ", 1), cx).await;
    press(&mut cx, editor::actions::Newline);
    press(&mut cx, ToggleSheet);
    assert!(sheet(&mut cx).is_some());
    assert_eq!(shown_rows(&mut cx), None);
    let page = cx.display_text();
    assert!(page.contains("&= e") && !page.contains("After"), "{page}");

    while cursor(&mut cx).row < 9 {
        let before = cursor(&mut cx);
        press(&mut cx, MoveDown);
        assert_ne!(cursor(&mut cx), before);
        assert!(sheet(&mut cx).is_some(), "at {before:?}");
    }
    assert!(!cx.display_text().contains("After"));
}

/// The equation as it was drawn last stays under its source while that does
/// not parse, and not the one with its later rows covered.
#[gpui::test]
async fn test_typing_in_a_covered_derivation_keeps_all_of_its_drawing(cx: &mut TestAppContext) {
    let mut cx = open(
        &DERIVATION.replace('ˇ', "").replacen(r" \\", r"ˇ \\", 1),
        cx,
    )
    .await;
    // With plain source the drawing below it must keep even the previously covered rows.
    source_rows(&mut cx);
    let drawing = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, _| {
            let markers = editor.addon::<LivePreviewAddon>().unwrap().markers.clone();
            let markers = markers.expect("live preview");
            let formula = markers
                .blocks
                .iter()
                .find(|block| matches!(block.kind, BlockRenderKind::Math { .. }))
                .expect("the formula");
            let drawing = formula.last_drawing.lock();
            drawing
                .as_ref()
                .expect("it was drawn")
                .ink
                .text_svg()
                .clone()
        })
    };
    let whole = drawing(&mut cx);
    press(&mut cx, ToggleSheet);
    assert_eq!(shown_rows(&mut cx), Some(1));
    cx.simulate_input("^");
    assert_eq!(sheet(&mut cx), None);
    assert!(cx.cx.debug_bounds("mdlp-math-unfinished").is_some());
    assert!(drawing(&mut cx) == whole, "its rows are missing");
}

/// A figure is read and decoded in the background, and has its height only
/// then.
#[gpui::test]
async fn test_a_figure_that_loads_late_is_scrolled_into_view(cx: &mut TestAppContext) {
    let figure = r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="400"><rect width="300" height="400"/></svg>"#;
    let note = format!("{}![[figure.svg]]\n\nafter\n", "text\n\n".repeat(60));
    let vault = super::note_files::Vault::open(
        cx,
        &[("Note.md", &note), ("figure.svg", figure)],
        "Note.md",
        "",
    )
    .await;
    let (editor, cx) = (vault.editor, vault.cx);
    cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(700.)));
    cx.run_until_parked();
    let below_the_page = |cx: &mut gpui::VisualTestContext| {
        editor.update(cx, |editor, cx| {
            let position = editor.scroll_position(cx).y;
            let snapshot = editor.display_snapshot(cx);
            let end = snapshot.visual_y_for_row(f64::from(snapshot.max_point().row().0) + 1.0);
            let shown = editor.visible_line_count().expect("the note was drawn");
            end - snapshot.visual_y_for_row(position) - shown
        })
    };
    let height = |cx: &mut gpui::VisualTestContext| {
        editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let block = &editor.addon::<LivePreviewAddon>().unwrap().applied_blocks[0];
            snapshot
                .block_for_id(BlockId::Custom(block.block_id))
                .map_or(0, |block| block.height())
        })
    };

    let uncover = |cx: &mut gpui::VisualTestContext| {
        editor.update_in(cx, |editor, window, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let last_line = snapshot.anchor_before(Point::new(118, 0));
            lay_sheet(editor, last_line, window, cx);
            assert!(uncover_next(editor, window, cx));
        });
        // The frames that come before the file has been read.
        for _ in 0..3 {
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    };
    uncover(cx);
    let absent = height(cx);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
    assert!(height(cx) > absent + 5, "the figure was there already");
    assert!(below_the_page(cx) < 0.1, "{} rows", below_the_page(cx));
}

/// Only the piece itself growing is a reason to scroll.
#[gpui::test]
async fn test_opening_a_callout_above_the_piece_does_not_scroll(cx: &mut TestAppContext) {
    let hints = "> - hint\n".repeat(40);
    let note =
        format!("start\n\n> [!tip]- Hint\n{hints}\none\n\ntwoˇ\n\nthree\n\nmore\n\nand more\n");
    for pieces in [1, 3] {
        let mut cx = open(&note, cx).await;
        press(&mut cx, ToggleSheet);
        for _ in 0..pieces {
            press(&mut cx, MoveDown);
            cx.cx.update(|window, cx| window.draw(cx).clear(cx));
        }
        assert_eq!(sheet(&mut cx).is_some(), pieces == 1);
        click_debug_element(&mut cx, "mdlp-callout-title-Hint");
        for _ in 0..3 {
            cx.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            cx.executor().run_until_parked();
        }
        assert_eq!(callout_collapse_states(&mut cx), [false]);
        let scrolled = cx.update_editor(|editor, _, cx| editor.scroll_position(cx).y);
        assert_eq!(scrolled, 0., "after {pieces} pieces");
    }
}

/// Coming back to where the cursor was is not uncovering the piece again.
#[gpui::test]
async fn test_a_piece_that_was_left_scrolls_nothing(cx: &mut TestAppContext) {
    for leaves in [false, true] {
        let mut cx = open("start\n\na\n\na\n\none\n\ntwoˇ\n\nthree", cx).await;
        press(&mut cx, ToggleSheet);
        press(&mut cx, MoveDown);
        assert_eq!(sheet(&mut cx), None);
        if leaves {
            press(&mut cx, MoveUp);
            press(&mut cx, MoveDown);
        }
        cx.update_editor(|editor, _, cx| {
            editor.buffer().update(cx, |buffer, cx| {
                let end = buffer.snapshot(cx).len();
                buffer.edit([(end..end, "\n\nmore".repeat(40))], None, cx);
            });
        });
        for _ in 0..3 {
            cx.executor().run_until_parked();
            cx.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        let scrolled = cx.update_editor(|editor, _, cx| editor.scroll_position(cx).y);
        assert_eq!(scrolled, 0., "{leaves}");
    }
}

/// Another program changes `from` into `to`, and the file is read again.
fn comes_in(cx: &mut EditorTestContext, from: &str, to: &str) {
    cx.update_buffer(|buffer, cx| {
        let at = buffer.text().find(from).expect("it is in the note");
        buffer.edit([(at..at + from.len(), to)], None, cx);
        buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
    });
    cx.executor().run_until_parked();
}

fn assert_covered(cx: &mut EditorTestContext, shown: &str) {
    assert!(sheet(cx).is_some(), "the sheet is gone");
    let page = cx.display_text();
    assert!(page.contains(shown), "{page}");
    assert!(!page.contains("secret"), "{page}");
}

#[gpui::test]
async fn test_text_from_elsewhere_leaves_the_sheet(cx: &mut TestAppContext) {
    let mut cx = open(
        "oneˇ\n\ntwo\n\nsecret three\n\nsecret four\n\nsecret five",
        cx,
    )
    .await;
    press(&mut cx, MoveDown);
    press(&mut cx, MoveDown);
    press(&mut cx, ToggleSheet);
    assert_covered(&mut cx, "two");

    // Far below, above, and in what is covered.
    comes_in(&mut cx, "secret five", "secret five\n\nsecret six");
    assert_covered(&mut cx, "two");
    comes_in(&mut cx, "one", "zero\n\none");
    assert_covered(&mut cx, "two");
    assert_eq!(covered(&mut cx).map(|point| point.row), Some(6));
    comes_in(&mut cx, "secret four", "secret 4\n\nsecret more");
    assert_covered(&mut cx, "two");
    // The line that it begins at goes.
    comes_in(&mut cx, "secret three\n\n", "");
    assert_covered(&mut cx, "two");
    assert_eq!(covered(&mut cx).map(|point| point.row), Some(6));
    // The last line that shows is written anew, and what was covered stands above it.
    comes_in(&mut cx, "two\n\nsecret 4", "secret 4\n\ntwice");
    assert_covered(&mut cx, "one");
    // All of it is written anew.
    cx.update_buffer(|buffer, cx| {
        buffer.set_text("one\n\nsecret five\n\nsecret six", cx);
        buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
    });
    cx.executor().run_until_parked();
    assert_covered(&mut cx, "one");
}

#[gpui::test]
async fn test_a_joined_change_and_a_sheet_put_aside(cx: &mut TestAppContext) {
    let mut cx = open("oneˇ\n\nsecret two\n\nsecret three", cx).await;
    press(&mut cx, ToggleSheet);
    // Joined into a page with words of one's own, so that it is not as the file is.
    let joined = |cx: &mut EditorTestContext, words: &str| {
        cx.update_buffer(|buffer, cx| {
            let end = buffer.len();
            buffer.edit([(end..end, words)], None, cx);
            crate::sheet::came_from_elsewhere(cx.entity_id(), buffer.version(), cx);
        });
        cx.executor().run_until_parked();
    };
    joined(&mut cx, "\n\nsecret four");
    assert_covered(&mut cx, "one");

    cx.update_editor(|editor, window, cx| crate::sheet::put_sheet_aside(editor, window, cx));
    cx.executor().run_until_parked();
    joined(&mut cx, "\n\nsecret five");
    comes_in(&mut cx, "one", "zero\n\none");
    cx.update_editor(|editor, window, cx| crate::sheet::lay_sheet_again(editor, window, cx));
    cx.executor().run_until_parked();
    assert_covered(&mut cx, "one");
    assert_eq!(covered(&mut cx).map(|point| point.row), Some(4));
}

#[gpui::test]
async fn test_a_formula_that_was_rewritten_is_covered_whole(cx: &mut TestAppContext) {
    let mut cx = open(DERIVATION, cx).await;
    press(&mut cx, ToggleSheet);
    press(&mut cx, MoveDown);
    let shown = |cx: &mut EditorTestContext| sheet(cx).and_then(|sheet| sheet.shown_rows);
    assert_eq!(shown(&mut cx), Some(1));
    comes_in(&mut cx, "Before", "Long before");
    assert_eq!(shown(&mut cx), Some(1));
    comes_in(&mut cx, "a &= b", "a &= g");
    assert_eq!(shown(&mut cx), None);
    assert!(sheet(&mut cx).is_some());
    assert!(!cx.display_text().contains("frac"), "{}", cx.display_text());
}

/// A program can empty a note and write it again a moment later.
#[gpui::test]
async fn test_a_note_emptied_for_a_moment_keeps_the_sheet(cx: &mut TestAppContext) {
    const NOTE: &str = "one\n\ntwo\n\nsecret three\n\nsecret four";
    let mut cx = open(&format!("ˇ{NOTE}"), cx).await;
    press(&mut cx, MoveDown);
    press(&mut cx, MoveDown);
    press(&mut cx, ToggleSheet);
    let laid = covered(&mut cx);
    let written = |cx: &mut EditorTestContext, text: &str| {
        cx.update_buffer(|buffer, cx| {
            buffer.set_text(text, cx);
            buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
        });
        cx.executor().run_until_parked();
    };
    for empty in ["", "\n\n"] {
        written(&mut cx, empty);
        assert!(!cx.display_text().contains("secret"));
        written(&mut cx, NOTE);
        assert_covered(&mut cx, "two");
        assert_eq!(covered(&mut cx), laid);
    }
    // What comes next is held against the text from before.
    written(&mut cx, "");
    written(&mut cx, &format!("zero\n\n{NOTE}"));
    assert_covered(&mut cx, "two");
    assert_eq!(covered(&mut cx).map(|point| point.row), Some(6));
}

#[gpui::test]
async fn a_sheet_keeps_the_lines_of_a_box_together(cx: &mut TestAppContext) {
    let mut cx = open(
        "Topˇ\n\n> [!note] Box\n> first\n> last $R=827$\n\nEnd\n",
        cx,
    )
    .await;
    press(&mut cx, ToggleSheet);
    assert_eq!(cx.display_text(), "Top");
    assert_eq!(applied_block_count(&mut cx), 0);
    press(&mut cx, MoveDown);
    let editor = cx.editor.clone();
    let bodies = callout_body_editors(&editor, &mut cx.cx);
    assert_eq!(bodies.len(), 1);
    let shown = bodies[0].update(&mut cx.cx, |body, cx| body.display_text(cx));
    assert!(shown.contains("first\nlast"), "{shown:?}");
    assert!(!cx.display_text().contains("End"));
}
