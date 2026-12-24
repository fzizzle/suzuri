//! The mouse can be ahead of the page: a press shows and hides source, which
//! moves the rows, and the next event is there before the next paint.

use super::{before_edit::set_note, *};
use gpui::{InputEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
use std::collections::VecDeque;

/// The comment is shown at first. Once the cursor leaves it, every row below it
/// moves up, and the empty line gets to where the long one is painted.
const NOTE: &str = "aa\n%%secˇret%%\nbb\n\na long line\n\ncc";

type Step = Box<dyn FnOnce(&mut Window, &mut App)>;

/// Each step comes after all the effects of the one before. The page is not
/// painted again until the last one is done.
fn before_the_next_paint(steps: impl IntoIterator<Item = Step>, cx: &mut EditorTestContext) {
    fn run(mut steps: VecDeque<Step>, window: &mut Window, cx: &mut App) {
        if let Some(step) = steps.pop_front() {
            step(window, cx);
            window.defer(cx, move |window, cx| run(steps, window, cx));
        }
    }
    let steps = steps.into_iter().collect();
    cx.update(|window, cx| run(steps, window, cx));
    cx.executor().run_until_parked();
}

fn event(event: impl InputEvent) -> Step {
    let event = event.to_platform_input();
    Box::new(move |window, cx| {
        window.dispatch_event(event, cx);
    })
}

fn press(
    position: gpui::Point<Pixels>,
    button: MouseButton,
    click_count: usize,
    modifiers: Modifiers,
) -> Step {
    event(MouseDownEvent {
        position,
        button,
        click_count,
        modifiers,
        first_mouse: false,
    })
}

fn drag_to(position: gpui::Point<Pixels>, modifiers: Modifiers) -> Step {
    event(MouseMoveEvent {
        position,
        pressed_button: Some(MouseButton::Left),
        modifiers,
    })
}

fn release(position: gpui::Point<Pixels>, button: MouseButton, modifiers: Modifiers) -> Step {
    event(MouseUpEvent {
        position,
        button,
        click_count: 1,
        modifiers,
    })
}

/// Moves the cursor to the first line, away from the comment.
fn leave_the_comment(cx: &mut EditorTestContext) -> Step {
    let editor = cx.editor.clone();
    Box::new(move |window, cx| {
        editor.update(cx, |editor, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(0)]);
            });
        });
    })
}

fn insert_lines_at_the_top(cx: &mut EditorTestContext) -> Step {
    let editor = cx.editor.clone();
    Box::new(move |_, cx| {
        editor.update(cx, |editor, cx| {
            let buffer = editor.buffer().clone();
            buffer.update(cx, |buffer, cx| {
                buffer.edit(
                    [(MultiBufferOffset(0)..MultiBufferOffset(0), "new\nnew\n")],
                    None,
                    cx,
                );
            });
        });
    })
}

/// Just to the right of the place the cursor is at in `note`.
fn place(note: &str, cx: &mut EditorTestContext) -> gpui::Point<Pixels> {
    cx.pixel_position(note) + gpui::point(px(1.), px(0.))
}

fn in_the_long_line(cx: &mut EditorTestContext) -> gpui::Point<Pixels> {
    place("aa\n%%secret%%\nbb\n\na loˇng line\n\ncc", cx)
}

/// A note stands in a column while nothing is shown in the gutter, and its text starts elsewhere.
fn put_in_column(is_in_column: bool, cx: &mut EditorTestContext) {
    cx.update_editor(|editor, _, cx| {
        editor.set_show_gutter(!is_in_column, cx);
        assert_eq!(editor.page_column(cx).is_some(), is_in_column);
    });
}

#[gpui::test]
async fn test_a_drag_before_the_paint_ends_where_the_pointer_is(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let none = Modifiers::none();
    for is_in_column in [false, true] {
        put_in_column(is_in_column, &mut cx);
        set_note(NOTE, true, &mut cx);
        let start = place("ˇaa\n%%secret%%\nbb\n\na long line\n\ncc", &mut cx);
        let inside = in_the_long_line(&mut cx);
        let past_the_end = place("aa\n%%secret%%\nbb\n\na long lineˇ\n\ncc", &mut cx)
            + gpui::point(px(60.), px(0.));

        for (to, click_count, selected) in [
            (inside, 1, "«aa\n%%secret%%\nbb\n\na loˇ»ng line\n\ncc"),
            (
                past_the_end,
                1,
                "«aa\n%%secret%%\nbb\n\na long lineˇ»\n\ncc",
            ),
            (inside, 2, "«aa\n%%secret%%\nbb\n\na longˇ» line\n\ncc"),
            (inside, 3, "«aa\n%%secret%%\nbb\n\na long line\nˇ»\ncc"),
        ] {
            set_note(NOTE, true, &mut cx);
            let steps = [
                press(start, MouseButton::Left, click_count, none),
                drag_to(to, none),
            ];
            before_the_next_paint(steps, &mut cx);
            cx.assert_editor_state(selected);
        }
    }
}

#[gpui::test]
async fn test_a_drag_goes_with_the_text_when_it_changes(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let none = Modifiers::none();
    set_note(NOTE, true, &mut cx);
    let start = place("aˇa\n%%secret%%\nbb\n\na long line\n\ncc", &mut cx);
    let inside = in_the_long_line(&mut cx);
    let steps = [
        press(start, MouseButton::Left, 1, none),
        insert_lines_at_the_top(&mut cx),
        drag_to(inside, none),
    ];
    before_the_next_paint(steps, &mut cx);
    cx.assert_editor_state("new\nnew\na«a\n%%secret%%\nbb\n\na loˇ»ng line\n\ncc");
}

/// A press that starts columns scrolls to them, and no drag counts before the
/// paint after that. The rows can still move later on.
#[gpui::test]
async fn test_columns_end_where_the_pointer_is(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let columns = cx.update(|_, cx| Modifiers {
        shift: true,
        ..Modifiers::secondary_key(cx)
    });
    const PAGE: &str = "ˇaa\nbb\n\na long line\n\ncc";
    for is_in_column in [false, true] {
        put_in_column(is_in_column, &mut cx);
        set_note(PAGE, true, &mut cx);
        let first = place("aˇa\nbb\n\na long line\n\ncc", &mut cx);
        let long = place("aa\nbb\n\naˇ long line\n\ncc", &mut cx);
        let inside_long = place("aa\nbb\n\na loˇng line\n\ncc", &mut cx);
        let past_the_first = gpui::point(inside_long.x, first.y);

        for (from, to, selected) in [
            (
                first,
                inside_long,
                "new\nnew\na«aˇ»\nb«bˇ»\n\na« loˇ»ng line\n\ncc",
            ),
            (
                long,
                past_the_first,
                "new\nnew\na«aˇ»\nb«bˇ»\n\na« loˇ»ng line\n\ncc",
            ),
        ] {
            set_note(PAGE, true, &mut cx);
            before_the_next_paint([press(from, MouseButton::Left, 1, columns)], &mut cx);
            let steps = [insert_lines_at_the_top(&mut cx), drag_to(to, columns)];
            before_the_next_paint(steps, &mut cx);
            cx.assert_editor_state(selected);
        }
    }
}

#[gpui::test]
async fn test_a_press_before_the_paint_is_where_the_pointer_is(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let none = Modifiers::none();
    set_note(NOTE, true, &mut cx);
    let inside = in_the_long_line(&mut cx);

    for (button, modifiers, selected) in [
        (
            MouseButton::Left,
            none,
            "aa\n%%secret%%\nbb\n\na loˇng line\n\ncc",
        ),
        (
            MouseButton::Left,
            Modifiers::shift(),
            "«aa\n%%secret%%\nbb\n\na loˇ»ng line\n\ncc",
        ),
        (
            MouseButton::Middle,
            none,
            "aa\n%%secret%%\nbb\n\na loˇng line\n\ncc",
        ),
        // The menu it opens has the focus, so this is the last one.
        (
            MouseButton::Right,
            none,
            "aa\n%%secret%%\nbb\n\na loˇng line\n\ncc",
        ),
    ] {
        set_note(NOTE, true, &mut cx);
        let steps = [
            leave_the_comment(&mut cx),
            press(inside, button, 1, modifiers),
        ];
        before_the_next_paint(steps, &mut cx);
        cx.assert_editor_state(selected);
    }
}

#[gpui::test]
async fn test_a_release_before_the_paint_is_where_the_pointer_is(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let follow_link = cx.update(|_, cx| Modifiers::secondary_key(cx));
    set_note(NOTE, true, &mut cx);
    let inside = in_the_long_line(&mut cx);
    let steps = [
        press(inside, MouseButton::Left, 1, follow_link),
        release(inside, MouseButton::Left, follow_link),
    ];
    before_the_next_paint(steps, &mut cx);
    cx.assert_editor_state("aa\n%%secret%%\nbb\n\na loˇng line\n\ncc");

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    {
        let none = Modifiers::none();
        set_note(NOTE, true, &mut cx);
        cx.update(|_, cx| cx.write_to_primary(gpui::ClipboardItem::new_string("pasted".into())));
        let steps = [
            press(inside, MouseButton::Middle, 1, none),
            release(inside, MouseButton::Middle, none),
        ];
        before_the_next_paint(steps, &mut cx);
        cx.assert_editor_state("aa\n%%secret%%\nbb\n\na lopastedˇng line\n\ncc");
    }
}

#[gpui::test]
async fn test_dragged_text_drops_where_the_pointer_is(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |content| {
                content
                    .editor
                    .drag_and_drop_selection
                    .get_or_insert_default()
                    .delay = Some(settings::DelayMs(0));
            });
        });
    });
    let none = Modifiers::none();
    set_note("aa «bbˇ»\n\na long line\n\ncc", true, &mut cx);
    let start = place("aa bˇb\n\na long line\n\ncc", &mut cx);
    let inside = place("aa bb\n\na loˇng line\n\ncc", &mut cx);
    before_the_next_paint([press(start, MouseButton::Left, 1, none)], &mut cx);
    before_the_next_paint([drag_to(inside, none)], &mut cx);
    let steps = [
        insert_lines_at_the_top(&mut cx),
        release(inside, MouseButton::Left, none),
    ];
    before_the_next_paint(steps, &mut cx);
    cx.assert_editor_state("new\nnew\naa \n\na lo«bbˇ»ng line\n\ncc");
}

/// A page finds the link under the pointer in the text of now, whose links the painted text may
/// not have yet.
#[gpui::test]
async fn test_a_link_on_a_page_that_has_changed_is_found(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let none = Modifiers::none();
    set_note("ˇsee https://example.org/a here\n\ncc", true, &mut cx);
    cx.dispatch_action(crate::reading::ToggleReadingMode);
    cx.executor().run_until_parked();
    let link = cx.update_editor(|editor, window, cx| {
        let map = editor.display_snapshot(cx);
        let y = editor.window_y_of_text(multi_buffer::Anchor::Min, &map, window, cx);
        let bounds = editor.last_bounds().expect("the page is drawn");
        let column = editor.page_column(cx).expect("a page has a column");
        let margin = (bounds.size.width - column.text_width(bounds.size.width)) / 2.;
        gpui::point(
            bounds.left() + margin + px(80.),
            y.expect("the text is drawn").start + px(8.),
        )
    });
    let editor = cx.editor.clone();
    let change_the_links: Step = Box::new(move |_, cx| {
        editor.update(cx, |editor, cx| {
            let buffer = editor.buffer().clone();
            buffer.update(cx, |buffer, cx| {
                let start = MultiBufferOffset(0)..MultiBufferOffset(0);
                buffer.edit([(start, "[**new**](b.md) and [^1]\n\n")], None, cx);
            });
            recompute(editor, cx);
        });
    });
    let steps = [
        change_the_links,
        event(MouseMoveEvent {
            position: link,
            pressed_button: None,
            modifiers: none,
        }),
        press(link, MouseButton::Left, 1, none),
        release(link, MouseButton::Left, none),
    ];
    before_the_next_paint(steps, &mut cx);
    assert_eq!(cx.cx.opened_url().as_deref(), Some("https://example.org/a"));
}

/// A drag does not count while the editor has yet to scroll to the cursor.
#[gpui::test]
async fn test_selected_text_let_go_elsewhere_before_a_drag_counts(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let none = Modifiers::none();
    const PAGE: &str = "aa «bbˇ»\n\na long line";
    set_note(PAGE, true, &mut cx);
    let start = place("aa bˇb\n\na long line", &mut cx);
    let inside = place("aa bb\n\na loˇng line", &mut cx);
    let editor = cx.editor.clone();
    let scroll_to_the_cursor: Step = Box::new(move |_, cx| {
        editor.update(cx, |editor, cx| {
            editor.request_autoscroll(editor::scroll::Autoscroll::newest(), cx)
        });
    });
    let steps = [
        press(start, MouseButton::Left, 1, none),
        scroll_to_the_cursor,
        drag_to(inside, none),
        release(inside, MouseButton::Left, none),
    ];
    before_the_next_paint(steps, &mut cx);
    cx.assert_editor_state("aa b«b\n\na loˇ»ng line");
}
