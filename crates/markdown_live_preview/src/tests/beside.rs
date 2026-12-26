//! A click beside what is drawn in place of text puts the cursor on the line it is next to, and
//! neither button ever writes over all of it.

use super::column::{bounds, draw, open};
use super::note_files::Vault;
use super::*;
use gpui::{MouseButton, Point, point, px};

const TABLE: &str = "| a | b |\n| - | - |\n| 1 | 2 |\n| 3 | 4 |";
const PROPERTIES: &str = "---\ntitle: One\ntags: [a, b]\nplace: Two\n---";
const CALLOUT: &str = "> [!note] Title\n> one\n>\n> three";

#[derive(Clone, Copy, Debug)]
enum Side {
    Left,
    Right,
}
use Side::{Left, Right};

/// Puts another note in the editor, with the cursor at its start.
pub(super) fn set_note(vault: &mut Vault, note: &str) {
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        window.activate_window();
        let focus_handle = editor.focus_handle(cx);
        window.focus(&focus_handle, cx);
        editor.set_text(note, window, cx);
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(0)]);
        });
    });
    draw(vault);
}

/// The note, with what is being written in a table or in the properties.
pub(super) fn finished_note(vault: &mut Vault) -> String {
    let note = vault.editor.update(vault.cx, |editor, cx| {
        commit_active_cell(editor, cx);
        commit_active_property(editor, cx);
        editor.text(cx)
    });
    draw(vault);
    note
}

pub(super) fn type_text(vault: &mut Vault, text: &str) {
    vault.cx.simulate_input(text);
    draw(vault);
}

fn middle_click(vault: &mut Vault, at: Point<Pixels>) {
    for press in [true, false] {
        if press {
            vault
                .cx
                .simulate_mouse_down(at, MouseButton::Middle, Modifiers::none());
        } else {
            vault
                .cx
                .simulate_mouse_up(at, MouseButton::Middle, Modifiers::none());
        }
        draw(vault);
    }
}

/// In the margin of the page, at a part of the height of the only widget in the note.
#[track_caller]
fn margin_beside(vault: &mut Vault, side: Side, part: f32) -> Point<Pixels> {
    let editor_id = vault.editor.entity_id();
    let (editor, widget) = vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
        let widget = addon.applied_blocks.first().expect("a widget is drawn");
        (
            *editor.last_bounds().expect("the note is drawn"),
            crate::page::drawn_block(editor_id, addon, widget.block_id)
                .expect("it is on the screen"),
        )
    });
    let x = match side {
        Left => editor.left() + px(20.),
        Right => editor.right() - px(40.),
    };
    point(x, widget.top() + widget.size.height * part)
}

#[gpui::test]
async fn test_a_letter_typed_after_a_click_beside_a_widget(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for (widget, side, part, expected) in [
        (
            TABLE,
            Left,
            0.8,
            "| a | b |\n| - | - |\n| 1 | 2 |\n| x3 | 4 |",
        ),
        (
            TABLE,
            Right,
            0.8,
            "| a | b |\n| - | - |\n| 1 | 2 |\n| 3 | 4x |",
        ),
        (
            TABLE,
            Right,
            0.05,
            "| a | bx |\n| - | - |\n| 1 | 2 |\n| 3 | 4 |",
        ),
        ("![shot](a.png)", Left, 0.5, "x![shot](a.png)"),
        ("![shot](a.png)", Right, 0.5, "![shot](a.png)x"),
        (CALLOUT, Left, 0.95, "> [!note] Title\n> one\n>\n> xthree"),
        (CALLOUT, Right, 0.95, "> [!note] Title\n> one\n>\n> threex"),
        (CALLOUT, Left, 0.05, "> [!note] xTitle\n> one\n>\n> three"),
        ("> one\n> two", Left, 0.05, "> xone\n> two"),
        ("> one\n> two", Right, 0.05, "> onex\n> two"),
        ("> one\n> two", Left, 0.95, "> one\n> xtwo"),
        ("> one\n> two", Right, 0.95, "> one\n> twox"),
        ("$$\na = b\n$$", Right, 0.5, "$$\na = bx\n$$"),
        ("---", Right, 0.5, "---x"),
    ] {
        set_note(&mut vault, &format!("top\n\n{widget}\n\nend\n"));
        let at = margin_beside(&mut vault, side, part);
        vault.cx.simulate_click(at, Modifiers::none());
        draw(&mut vault);
        type_text(&mut vault, "x");
        assert_eq!(
            finished_note(&mut vault),
            format!("top\n\n{expected}\n\nend\n"),
            "{side:?} of {widget:?} at {part}"
        );
    }
}

#[gpui::test]
async fn test_a_letter_typed_after_a_click_beside_the_properties(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for (side, line, expected) in [
        (Left, 0, "---\ntitle: xOne\ntags: [a, b]\nplace: Two\n---"),
        (Right, 2, "---\ntitle: One\ntags: [a, b]\nplace: Twox\n---"),
        // A list is written in its source.
        (Right, 1, "---\ntitle: One\ntags: [a, b]x\nplace: Two\n---"),
    ] {
        set_note(&mut vault, &format!("{PROPERTIES}\n\nend\n"));
        let at = margin_beside(&mut vault, side, 0.25 + 0.2 * line as f32);
        vault.cx.simulate_click(at, Modifiers::none());
        draw(&mut vault);
        type_text(&mut vault, "x");
        assert_eq!(
            finished_note(&mut vault),
            format!("{expected}\n\nend\n"),
            "{side:?} of line {line}"
        );
    }
}

/// Without a line break at the end of the note, no line is there to click on.
#[gpui::test]
async fn test_a_letter_typed_after_a_click_below_the_last_widget(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for (note, typed) in [
        (format!("top\n\n{TABLE}"), "\n\nx"),
        (format!("top\n\n{CALLOUT}"), "x"),
        ("top\n\n![shot](a.png)".to_string(), "x"),
    ] {
        set_note(&mut vault, &note);
        let at = margin_beside(&mut vault, Left, 1.) + point(px(300.), px(100.));
        vault.cx.simulate_click(at, Modifiers::none());
        draw(&mut vault);
        type_text(&mut vault, "x");
        assert_eq!(finished_note(&mut vault), format!("{note}{typed}"));
    }
}

#[gpui::test]
async fn test_a_letter_typed_after_a_click_on_a_picture(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, "top\n\n![shot](a.png)\n\nend\n");
    let picture = bounds(&mut vault, "MDLP-IMAGE-a.png").center();
    vault.cx.simulate_click(picture, Modifiers::none());
    draw(&mut vault);
    let is_selected = vault.editor.read_with(vault.cx, |editor, _| {
        editor
            .addon::<LivePreviewAddon>()
            .is_some_and(|addon| addon.selected_image.is_some())
    });
    assert!(is_selected, "a click selects the picture");
    type_text(&mut vault, "x");
    assert_eq!(finished_note(&mut vault), "top\n\n![shot](a.png)x\n\nend\n");
}

/// A picture stands in place of its line, so the cursor on that line is drawn beside it.
#[gpui::test]
async fn test_the_cursor_is_seen_beside_a_picture(cx: &mut TestAppContext) {
    const CURSOR: &str = "mdlp-picture-cursor";
    let mut vault = open(cx, "").await;
    for (side, typed) in [
        (Some(Left), "x![shot](a.png)"),
        (Some(Right), "![shot](a.png)x"),
        (None, "![shot](a.png)x"),
    ] {
        set_note(&mut vault, "top\n\n![shot](a.png)\n\nend\n");
        assert_eq!(vault.cx.debug_bounds(CURSOR), None);
        let picture = bounds(&mut vault, "MDLP-IMAGE-a.png");
        let at = match side {
            Some(side) => margin_beside(&mut vault, side, 0.5),
            None => picture.center(),
        };
        vault.cx.simulate_click(at, Modifiers::none());
        draw(&mut vault);
        let cursor = bounds(&mut vault, CURSOR);
        assert!(cursor.size.width >= px(1.) && cursor.size.height >= px(10.));
        assert!(picture.top() <= cursor.top() && cursor.bottom() <= picture.bottom());
        if matches!(side, Some(Left)) {
            assert!(
                (cursor.right() - picture.left()).abs() < px(3.),
                "{cursor:?}"
            );
        } else {
            assert!(
                (cursor.left() - picture.right()).abs() < px(3.),
                "{cursor:?}"
            );
        }
        type_text(&mut vault, "x");
        assert_eq!(
            finished_note(&mut vault),
            format!("top\n\n{typed}\n\nend\n")
        );
        // The line itself is there now, with the cursor in it.
        assert_eq!(vault.cx.debug_bounds(CURSOR), None);
    }

    // Selected text needs none, and a page that is read has no cursor.
    set_note(&mut vault, "![shot](a.png)\n\nend\n");
    assert!(vault.cx.debug_bounds(CURSOR).is_some());
    vault.editor.update_in(vault.cx, |editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([MultiBufferOffset(0)..MultiBufferOffset(18)]);
        });
    });
    draw(&mut vault);
    assert_eq!(vault.cx.debug_bounds(CURSOR), None);
    set_note(&mut vault, "![shot](a.png)\n\nend\n");
    vault.cx.dispatch_action(crate::reading::ToggleReadingMode);
    draw(&mut vault);
    let is_reading = vault
        .editor
        .read_with(vault.cx, |editor, _| crate::reading::is_reading(editor));
    assert!(is_reading);
    assert_eq!(vault.cx.debug_bounds(CURSOR), None);
}

/// Dragging from the margin still selects text, and opens no cell.
#[gpui::test]
async fn test_text_is_selected_from_beside_a_table(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, &format!("top\n\n{TABLE}\n\nend\n"));
    let from = margin_beside(&mut vault, Right, 0.8);
    let to = margin_beside(&mut vault, Left, 1.) + point(px(120.), px(60.));
    let button = MouseButton::Left;
    vault
        .cx
        .simulate_mouse_down(from, button, Modifiers::none());
    draw(&mut vault);
    vault.cx.simulate_mouse_move(to, button, Modifiers::none());
    draw(&mut vault);
    vault.cx.simulate_mouse_up(to, button, Modifiers::none());
    draw(&mut vault);
    vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
        assert!(addon.active_cell.is_none());
        let selection = editor.selections.newest_anchor();
        assert_ne!(selection.start, selection.end, "text is selected");
    });
}

/// With a key held, a press is not aimed anywhere, but a cursor has still selected nothing.
#[gpui::test]
async fn test_a_press_on_a_widget_that_nothing_takes_selects_none_of_it(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for widget in [TABLE, CALLOUT] {
        let note = format!("top\n\n{widget}\n\nend\n");
        set_note(&mut vault, &note);
        let at = margin_beside(&mut vault, Right, 0.8);
        vault.cx.simulate_click(at, Modifiers::alt());
        draw(&mut vault);
        vault.editor.read_with(vault.cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            for selection in editor.selections.disjoint_anchors() {
                assert_eq!(
                    selection.start.to_offset(&snapshot),
                    selection.end.to_offset(&snapshot),
                    "beside {widget:?}"
                );
            }
        });
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[gpui::test]
async fn test_the_middle_button_pastes_into_a_cell_and_over_no_widget(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let paste_at = |vault: &mut Vault, note: &str, at: &dyn Fn(&mut Vault) -> Point<Pixels>| {
        set_note(vault, note);
        vault
            .cx
            .update(|_, cx| cx.write_to_primary(ClipboardItem::new_string("word".into())));
        let at = at(vault);
        middle_click(vault, at);
        finished_note(vault)
    };

    let note = format!("top\n\n{TABLE}\n\nend\n");
    assert_eq!(
        paste_at(&mut vault, &note, &|vault| {
            bounds(vault, "mdlp-cell-0-1").center()
        }),
        note.replace("| 2 |", "| 2word |")
    );
    assert_eq!(
        paste_at(&mut vault, &note, &|vault| margin_beside(vault, Right, 0.8)),
        note
    );

    // The table of a callout is a copy of what the note has.
    let note = "top\n\n> [!note] Title\n> | a | b |\n> | - | - |\n> | 1 | 2 |\n\nend\n";
    assert_eq!(
        paste_at(&mut vault, note, &|vault| {
            bounds(vault, "mdlp-cell-0-1").center()
        }),
        note
    );

    let note = "top\n\n![shot](a.png)\n\nend\n";
    assert_eq!(
        paste_at(&mut vault, note, &|vault| {
            bounds(vault, "MDLP-IMAGE-a.png").center()
        }),
        note
    );

    let note = format!("{PROPERTIES}\n\nend\n");
    assert_eq!(
        paste_at(&mut vault, &note, &|vault| margin_beside(vault, Right, 0.5)),
        note
    );
}

/// Pressed in the text, the middle button selects there, and pastes nothing where it is let go.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[gpui::test]
async fn test_the_middle_button_let_go_over_a_cell_ends_its_selection(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let note = format!("top line\n\n{TABLE}\n\nend\n");
    set_note(&mut vault, &note);
    vault
        .cx
        .update(|_, cx| cx.write_to_primary(ClipboardItem::new_string("word".into())));
    let from = margin_beside(&mut vault, Left, 0.) + point(px(120.), px(-30.));
    let to = bounds(&mut vault, "mdlp-cell-0-1").center();
    let button = MouseButton::Middle;
    vault
        .cx
        .simulate_mouse_down(from, button, Modifiers::none());
    draw(&mut vault);
    vault.cx.simulate_mouse_move(to, button, Modifiers::none());
    vault.cx.simulate_mouse_up(to, button, Modifiers::none());
    draw(&mut vault);
    vault.editor.read_with(vault.cx, |editor, _| {
        assert!(!editor.has_pending_selection(), "the selection has ended");
    });
    assert_eq!(finished_note(&mut vault), note);
}

#[gpui::test]
async fn typing_after_home_begins_just_below_the_properties(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for rest in ["\n\nLast.\n", "\nLast.\n", "\n"] {
        set_note(&mut vault, &format!("{PROPERTIES}{rest}"));
        vault.cx.dispatch_action(editor::actions::MoveToBeginning);
        draw(&mut vault);
        type_text(&mut vault, "x");
        assert_eq!(
            super::before_edit::saved_note(&mut vault).await,
            format!("{PROPERTIES}\nx{rest}")
        );
        assert!(vault.editor.read_with(vault.cx, |editor, _| {
            editor
                .addon::<LivePreviewAddon>()
                .unwrap()
                .applied_blocks
                .iter()
                .any(|block| matches!(block.kind, BlockRenderKind::Frontmatter))
        }));
    }
}
