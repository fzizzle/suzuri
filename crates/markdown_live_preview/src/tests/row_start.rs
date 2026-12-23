//! A hidden comment or block id is on the row of the line below it, ahead of
//! that line's text, but it is not part of that line.

use super::{
    before_edit::{run_all, set_note},
    *,
};
use editor::{
    DisplayPoint,
    actions::{
        AddSelectionAbove, AddSelectionBelow, Backspace, Copy, Delete, DeleteToBeginningOfLine,
        HandleInput, MoveToBeginningOfLine, MoveToStartOfParagraph, SelectLine,
        SelectToBeginningOfLine, SelectToStartOfParagraph, SelectUp,
    },
    display_map::DisplayRow,
};
use gpui::{Action, MouseButton, MouseDownEvent, MouseUpEvent};
use zed_actions::editor::MoveUp;

const NOTES: [&str; 13] = [
    "aa\n%%secret%%\nonˇe\nbb",
    "aa\n%%secret%%\nˇone\nbb",
    "aa\n^name\nonˇe\nbb",
    "aa\n%%one%%\n%%two%% %%three%%\n^name\nonˇe\nbb",
    "aa\n%%one\ntwo%%\nonˇe\nbb",
    "aa\n%%one\n\ntwo%%\nonˇe\nbb",
    "%%secret%%\nonˇe\nbb",
    "aa\n![[p.png]]\n%%secret%%\nonˇe\nbb",
    "aa\n%%secret%%\nonˇe\n![[p.png]]\n\nbb",
    "aa\n%%secret%%\nonˇe\n%%more%%\n![[p.png]]\n\nbb",
    "aa\n%%secret%%\n  onˇe\nbb",
    "aa\n%%secret%%\n## onˇe\nbb",
    "aa\n%%secret%%\n- onˇe\nbb",
];

/// The same keys do the same to the note, and copy the same, as with the
/// preview off.
fn assert_same_as_off(notes: &[&str], keys: &[&[&dyn Action]], cx: &mut EditorTestContext) {
    let mut wrong = Vec::new();
    for note in notes {
        for keys in keys {
            let expected = run_all(note, keys, false, cx);
            let edited = run_all(note, keys, true, cx);
            if edited != expected {
                let names = keys.iter().map(|key| key.name()).collect::<Vec<_>>();
                wrong.push(format!(
                    "{names:?} in {note:?}: {edited:?} instead of {expected:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn test_a_line_starts_after_the_comment_above_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let home = &MoveToBeginningOfLine::default() as &dyn Action;
    let home_at_indent = &MoveToBeginningOfLine {
        stop_at_soft_wraps: true,
        stop_at_indent: true,
    } as &dyn Action;
    let select_home = &SelectToBeginningOfLine::default() as &dyn Action;
    let mut select_home_at_indent = SelectToBeginningOfLine::default();
    select_home_at_indent.stop_at_indent = true;
    let select_home_at_indent = &select_home_at_indent as &dyn Action;
    let typed = &HandleInput("x".into()) as &dyn Action;
    assert_same_as_off(
        &NOTES,
        &[
            &[home, typed],
            &[home, home, typed],
            &[home_at_indent, home_at_indent, typed],
            &[home_at_indent, home_at_indent, home_at_indent, typed],
            &[home, &SelectLine, &Backspace],
            &[select_home, &Backspace],
            &[select_home, &Copy],
            &[select_home_at_indent, select_home_at_indent, &Delete],
            &[&DeleteToBeginningOfLine::default()],
            &[&SelectLine, &Backspace],
            &[&SelectLine, &Copy],
            &[&SelectLine, &SelectLine, &Copy],
        ],
        &mut cx,
    );
}

#[gpui::test]
async fn test_a_paragraph_starts_after_the_comment_above_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    assert_same_as_off(
        &[
            "aa\n%%secret%%\n\nonˇe\nbb",
            "aa\n\n%%secret%%\nonˇe\nbb",
            "%%secret%%\n\nonˇe\nbb",
        ],
        &[
            &[&MoveToStartOfParagraph, &HandleInput("x".into())],
            &[&SelectToStartOfParagraph, &Backspace],
            &[&SelectToStartOfParagraph, &Copy],
        ],
        &mut cx,
    );
}

/// The row that the cursor comes to from below starts where its text does.
#[gpui::test]
async fn test_going_up_ends_after_the_comment_above_the_line(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let typed = &HandleInput("x".into()) as &dyn Action;
    assert_same_as_off(
        &[
            "aa\n%%secret%%\none\nˇbb",
            "aa\n^name\n\nˇbb",
            "aa\n%%one\n\ntwo%%\none\nˇbb",
            "%%secret%%\none\nˇbb",
            "![[p.png]]\n%%secret%%\none\nˇbb",
        ],
        &[
            &[&MoveUp, typed],
            &[&SelectUp, typed],
            &[&SelectUp, &Backspace],
            &[&SelectUp, &Copy],
            &[&AddSelectionAbove::default(), typed],
            &[
                &AddSelectionAbove {
                    skip_soft_wrap: true,
                },
                typed,
            ],
        ],
        &mut cx,
    );
    assert_same_as_off(
        &["aa\n%%secret%%\none\nbˇb", "aa\n%%secret%%\none\nbbˇ"],
        &[&[
            &AddSelectionAbove {
                skip_soft_wrap: true,
            },
            typed,
        ]],
        &mut cx,
    );
    assert_same_as_off(
        &["aa\n%%secret%%\nˇone\nbbbb", "aa\n%%secret%%\noˇne\nbbbb"],
        &[&[
            &AddSelectionBelow {
                skip_soft_wrap: true,
            },
            typed,
        ]],
        &mut cx,
    );
}

/// A step down from the line above still goes to the comment, and a step to
/// the left from the line below does.
#[gpui::test]
async fn test_a_comment_hidden_with_the_line_below_can_be_reached(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for (note, key) in [
        (
            "ˇaa\n%%secret%%\none\n",
            &zed_actions::editor::MoveDown as &dyn Action,
        ),
        ("aa\n%%secret%%\nˇone\n", &editor::actions::MoveLeft),
    ] {
        set_note(note, true, &mut cx);
        assert!(!cx.display_text().contains("secret"));
        cx.update(|window, cx| window.dispatch_action(key.boxed_clone(), cx));
        cx.executor().run_until_parked();
        cx.assert_editor_state("aa\nˇ%%secret%%\none\n");
        assert!(cx.display_text().contains("%%secret%%"));
    }
}

/// The middle of the row that shows `text`.
fn middle_of(text: &str, cx: &mut EditorTestContext) -> Pixels {
    let row = cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        let offset = snapshot
            .buffer_snapshot()
            .text()
            .find(text)
            .expect("the text is in the note");
        MultiBufferOffset(offset).to_display_point(&snapshot).row()
    });
    cx.pixel_position_for(DisplayPoint::new(row, 0)).y
}

/// Presses the button on the row that shows `from` and lets go on the one that
/// shows `to`. The pointer moves only if that is another place.
fn drag(
    from: (Pixels, &str),
    to: (Pixels, &str),
    click_count: usize,
    modifiers: Modifiers,
    cx: &mut EditorTestContext,
) {
    let position = gpui::point(from.0, middle_of(from.1, cx));
    press(position, click_count, modifiers, cx);
    let mut position = position;
    if from != to {
        position = gpui::point(to.0, middle_of(to.1, cx));
        cx.simulate_mouse_move(position, MouseButton::Left, modifiers);
        cx.executor().run_until_parked();
    }
    release(position, click_count, modifiers, cx);
}

fn press(
    position: gpui::Point<Pixels>,
    click_count: usize,
    modifiers: Modifiers,
    cx: &mut EditorTestContext,
) {
    cx.simulate_event(MouseDownEvent {
        position,
        modifiers,
        button: MouseButton::Left,
        click_count,
        first_mouse: false,
    });
    cx.executor().run_until_parked();
}

fn release(
    position: gpui::Point<Pixels>,
    click_count: usize,
    modifiers: Modifiers,
    cx: &mut EditorTestContext,
) {
    cx.simulate_event(MouseUpEvent {
        position,
        modifiers,
        button: MouseButton::Left,
        click_count,
    });
    cx.executor().run_until_parked();
}

/// Where the text of the lines starts, a place beside it that is still theirs,
/// and one over the line numbers. The cursor is on a line with nothing hidden.
fn left_edges(cx: &mut EditorTestContext) -> [Pixels; 3] {
    let start = cx.pixel_position_for(DisplayPoint::new(DisplayRow(0), 0)).x;
    [start + px(1.), start - px(2.), start - px(20.)]
}

#[gpui::test]
async fn test_a_click_left_of_a_line_leaves_the_comment_above_it(cx: &mut TestAppContext) {
    const NOTE: &str = "ˇaa\n%%secret%%\none\nbb\ncc";
    let mut cx = markdown_test_context(cx).await;
    let none = Modifiers::none();
    set_note(NOTE, true, &mut cx);
    let edges = left_edges(&mut cx);
    let [on_text, beside_text, over_gutter] = edges;

    for (x, click_count, selected) in [
        (on_text, 1, "aa\n%%secret%%\nˇone\nbb\ncc"),
        (beside_text, 1, "aa\n%%secret%%\nˇone\nbb\ncc"),
        (on_text, 3, "aa\n%%secret%%\n«one\nˇ»bb\ncc"),
        (beside_text, 3, "aa\n%%secret%%\n«one\nˇ»bb\ncc"),
        (over_gutter, 1, "aa\n%%secret%%\n«one\nˇ»bb\ncc"),
    ] {
        set_note(NOTE, true, &mut cx);
        drag((x, "one"), (x, "one"), click_count, none, &mut cx);
        cx.assert_editor_state(selected);
    }

    for (from, to, click_count, selected) in [
        ("one", "one", 1, "aa\n%%secret%%\nˇone\nbb\ncc"),
        ("one", "bb", 1, "aa\n%%secret%%\n«one\nˇ»bb\ncc"),
        ("bb", "one", 1, "aa\n%%secret%%\n«ˇone\n»bb\ncc"),
        ("one", "one", 3, "aa\n%%secret%%\n«one\nˇ»bb\ncc"),
        ("one", "bb", 3, "aa\n%%secret%%\n«one\nbb\nˇ»cc"),
        ("bb", "one", 3, "aa\n%%secret%%\n«ˇone\nbb\n»cc"),
        // From above, a selection ends with the line above the comment.
        ("aa", "one", 1, "«aa\nˇ»%%secret%%\none\nbb\ncc"),
    ] {
        for x in edges {
            set_note(NOTE, true, &mut cx);
            drag((beside_text, from), (x, to), click_count, none, &mut cx);
            cx.assert_editor_state(selected);
        }
    }

    for (note, selected) in [
        (
            "aa\n%%secret%%\none\nbˇb\ncc",
            "aa\n%%secret%%\n«ˇone\nb»b\ncc",
        ),
        (
            "aˇa\n%%secret%%\none\nbb\ncc",
            "a«a\nˇ»%%secret%%\none\nbb\ncc",
        ),
    ] {
        for x in [on_text, beside_text] {
            set_note(note, true, &mut cx);
            drag((x, "one"), (x, "one"), 1, Modifiers::shift(), &mut cx);
            cx.assert_editor_state(selected);
        }
    }
}

#[gpui::test]
async fn test_selecting_columns_leaves_the_comment_above_a_line(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let modifiers = cx.update(|_, cx| Modifiers {
        shift: true,
        ..Modifiers::secondary_key(cx)
    });
    set_note("ˇaa\n%%secret%%\none\nbbb\ncc", true, &mut cx);
    let [_, beside_text, over_gutter] = left_edges(&mut cx);
    let from = gpui::point(beside_text, middle_of("bbb", &mut cx));
    let to = gpui::point(over_gutter, middle_of("one", &mut cx));
    press(from, 1, modifiers, &mut cx);
    cx.simulate_mouse_move(to, MouseButton::Left, modifiers);
    cx.executor().run_until_parked();
    cx.assert_editor_state("aa\n%%secret%%\nˇone\nˇbbb\ncc");
}

/// The place a word or a line is selected to is on the line itself, whatever is
/// hidden above it.
#[gpui::test]
async fn test_words_and_lines_are_selected_past_a_hidden_comment(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let none = Modifiers::none();
    set_note("ˇaa\n%%secret%%\none\nbb", true, &mut cx);
    let [on_text, beside_text, _] = left_edges(&mut cx);
    for hidden in ["%%secret%%", "^name", "%%se\ncret%%"] {
        for (click_count, selected) in [
            (2, format!("«aa\n{hidden}\noneˇ»\nbb")),
            (3, format!("«aa\n{hidden}\none\nˇ»bb")),
        ] {
            for x in [on_text, beside_text] {
                set_note(&format!("ˇaa\n{hidden}\none\nbb"), true, &mut cx);
                drag((on_text, "aa"), (on_text, "aa"), click_count, none, &mut cx);
                drag((x, "one"), (x, "one"), 1, Modifiers::shift(), &mut cx);
                cx.assert_editor_state(&selected);
            }
        }
    }
}

/// The press can fold rows away above the place it is on. The columns start
/// from that place all the same.
#[gpui::test]
async fn test_columns_start_where_the_button_was_pressed(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let modifiers = cx.update(|_, cx| Modifiers {
        shift: true,
        ..Modifiers::secondary_key(cx)
    });
    set_note("ˇabcdef", true, &mut cx);
    let [_, beside_text, over_gutter] = left_edges(&mut cx);
    let column = |column, cx: &mut EditorTestContext| {
        cx.pixel_position_for(DisplayPoint::new(DisplayRow(0), column))
            .x
            + px(1.)
    };
    let start = column(0, &mut cx);
    let third = column(3, &mut cx);
    let second = column(2, &mut cx);
    let past_the_end = column(6, &mut cx) + px(40.);

    for (note, from, to, selected) in [
        (
            "%%aˇ\nb%%\ntwo\n%%c%%\nend",
            (beside_text, "end"),
            (past_the_end, "end"),
            "%%a\nb%%\ntwo\n%%c%%\n«endˇ»",
        ),
        (
            "%%aˇ\nb%%\ntwo\n%%c%%\nend",
            (over_gutter, "end"),
            (past_the_end, "end"),
            "%%a\nb%%\ntwo\n%%c%%\n«endˇ»",
        ),
        (
            "aa\n%%aˇ\nb%%\ntwo\n%%c%%\nend\nmore\nlast\nlast",
            (over_gutter, "end"),
            (past_the_end, "more"),
            "aa\n%%a\nb%%\ntwo\n%%c%%\n«endˇ»\n«moreˇ»\nlast\nlast",
        ),
        (
            "aa\n%%aˇ\nb%%\ntwo\nend\nmore\nlast\nlast",
            (beside_text, "end"),
            (second, "more"),
            "aa\n%%a\nb%%\ntwo\n«enˇ»d\n«moˇ»re\nlast\nlast",
        ),
        (
            "%%aˇ\nb%%\nend",
            (past_the_end, "end"),
            (start, "end"),
            "%%a\nb%%\n«ˇend»",
        ),
        (
            "aa\n%%aˇ\nb%%\ntwo\nend\nmore\nlast\nlast",
            (past_the_end, "end"),
            (start, "end"),
            "aa\n%%a\nb%%\ntwo\n«ˇend»\nmore\nlast\nlast",
        ),
        (
            "```\nˇlet a = 1;\n```\nend",
            (past_the_end, "end"),
            (start, "end"),
            "```\nlet a = 1;\n```\n«ˇend»",
        ),
        // The comment after the line shows once the cursor is at the end of it.
        (
            "ˇabcdef\nab\n%%secret%%",
            (third, "ab\n"),
            (start, "abcdef"),
            "«ˇabc»def\n«ˇab»\n%%secret%%",
        ),
        (
            "ˇabcdef\nab\n%%secret%%",
            (second, "ab\n"),
            (start, "abcdef"),
            "«ˇab»cdef\n«ˇab»\n%%secret%%",
        ),
    ] {
        for button in [MouseButton::Left, MouseButton::Middle] {
            // The middle button selects from the text only.
            if button == MouseButton::Middle && from.0 == over_gutter {
                continue;
            }
            set_note(note, true, &mut cx);
            let modifiers = match button {
                MouseButton::Left => modifiers,
                _ => Modifiers::none(),
            };
            let position = gpui::point(from.0, middle_of(from.1, &mut cx));
            cx.simulate_mouse_down(position, button, modifiers);
            cx.executor().run_until_parked();
            let position = gpui::point(to.0, middle_of(to.1, &mut cx));
            cx.simulate_mouse_move(position, button, modifiers);
            cx.executor().run_until_parked();
            cx.assert_editor_state(selected);
        }
    }
}

/// Letting go of the button keeps the lines that are selected as they are.
#[gpui::test]
async fn test_a_line_clicked_above_a_widget_goes_without_it(cx: &mut TestAppContext) {
    const NOTE: &str = "ˇaa\none\n![[p.png]]\n\nend";
    let mut cx = markdown_test_context(cx).await;
    let none = Modifiers::none();
    set_note(NOTE, true, &mut cx);
    let [on_text, _, over_gutter] = left_edges(&mut cx);
    for (x, click_count) in [(on_text, 3), (over_gutter, 1)] {
        set_note(NOTE, true, &mut cx);
        drag((x, "one"), (x, "one"), click_count, none, &mut cx);
        cx.dispatch_action(Backspace);
        assert_eq!(cx.buffer_text(), "aa\n![[p.png]]\n\nend");
    }
}
