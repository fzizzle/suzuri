//! A click beside what is drawn in place of text puts the cursor on the line it is next to, and
//! neither button ever writes over all of it.

use super::column::{bounds, draw, open, resize, show_gutter, toggle_reading};
use super::note_files::Vault;
use super::*;
use gpui::{Bounds, MouseButton, Point, point, px};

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

/// The text of the note's buffer as it is now. An open field stays open.
pub(super) fn note_text(vault: &mut Vault) -> String {
    vault
        .editor
        .read_with(vault.cx, |editor, cx| editor.text(cx))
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

fn right_click(vault: &mut Vault, at: Point<Pixels>) {
    let button = MouseButton::Right;
    vault.cx.simulate_mouse_down(at, button, Modifiers::none());
    vault.cx.simulate_mouse_up(at, button, Modifiers::none());
    draw(vault);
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
    let mut wrong = Vec::new();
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
        ("> > a\n> >\n> > b", Left, 0.5, "> > a\n> >x\n> > b"),
        ("> > a\n> >\n> > b", Right, 0.5, "> > a\n> >x\n> > b"),
        ("> a\n> >\n> b", Left, 0.5, "> a\n> >x\n> b"),
        // A callout in a box has its title before the letter's place on the left.
        (
            "> > [!note] Title\n> > one",
            Left,
            0.05,
            "> > [!note] xTitle\n> > one",
        ),
        // A folded callout in a box is its title alone.
        (
            "> > [!note]- Title\n> > one\n> > two",
            Left,
            0.5,
            "> > [!note]- xTitle\n> > one\n> > two",
        ),
        (
            "> > [!note]- Title\n> > one\n> > two",
            Right,
            0.5,
            "> > [!note]- Titlex\n> > one\n> > two",
        ),
        // In the room that is left over above a quote.
        ("> # Head\n> two", Left, 0.001, "> x# Head\n> two"),
    ] {
        set_note(&mut vault, &format!("top\n\n{widget}\n\nend\n"));
        let at = margin_beside(&mut vault, side, part);
        vault.cx.simulate_click(at, Modifiers::none());
        draw(&mut vault);
        type_text(&mut vault, "x");
        let after = note_text(&mut vault);
        if after != format!("top\n\n{expected}\n\nend\n") {
            wrong.push(format!("{side:?} of {widget:?} at {part}: {after:?}"));
        }
    }

    // In the room that a quote leaves around its text, left of it.
    set_note(&mut vault, "top\n\n> one\n> two\n\nend\n");
    let quote = super::callout_body_editors(&vault.editor, vault.cx).remove(0);
    let text = quote.read_with(vault.cx, |editor, _| {
        editor.drawn_text().expect("the quote is drawn").bounds()
    });
    let at = point(text.left() - px(4.), text.bottom() - px(2.));
    vault.cx.simulate_click(at, Modifiers::none());
    draw(&mut vault);
    type_text(&mut vault, "x");
    let after = note_text(&mut vault);
    if after != "top\n\n> one\n> xtwo\n\nend\n" {
        wrong.push(format!("4 px left of a quote's text: {after:?}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The letter typed next goes between the two `$$`, high or low beside the formula, so that it
/// stays a formula.
#[gpui::test]
async fn test_a_formula_stands_after_a_press_beside_it(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    let mut wrong = Vec::new();
    for (head, mark) in [("", ""), ("", "> "), ("> [!note] Title\n", "> ")] {
        for lines in [&["a = b"][..], &["a = b", "c = d"]] {
            let rows: Vec<&str> = ["$$"]
                .into_iter()
                .chain(lines.iter().copied())
                .chain(["$$"])
                .collect();
            let formula = format!("{head}{mark}{}", rows.join(&format!("\n{mark}")));
            let note = format!("top\n\n{formula}\n\nend\n");
            let first = lines[0];
            let last = lines[lines.len() - 1];
            // On the page the formula takes a press left of it, and opens at its first line.
            let low_left = if mark.is_empty() { first } else { last };
            for (side, part, line, typed) in [
                (Left, 0.05, first, format!("x{first}")),
                (Left, 0.95, low_left, format!("x{low_left}")),
                (Right, 0.05, first, format!("{first}x")),
                (Right, 0.95, last, format!("{last}x")),
            ] {
                set_note(&mut vault, &note);
                let (whole, _) = drawn(&mut vault);
                let page = vault.editor.read_with(vault.cx, |editor, _| {
                    *editor.last_bounds().expect("the note is drawn")
                });
                let x = match side {
                    Left => page.left() + px(20.),
                    Right => page.right() - px(40.),
                };
                let at = point(x, whole.top() + whole.size.height * part);
                vault.cx.simulate_click(at, Modifiers::none());
                draw(&mut vault);
                type_text(&mut vault, "x");
                let after = note_text(&mut vault);
                if after != note.replacen(line, &typed, 1) {
                    wrong.push(format!("{side:?} of {formula:?} at {part}: {after:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn a_property_field_stays_visible_after_a_margin_click(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for menu in [true, false] {
        let note = format!("{PROPERTIES}\n\nend\n");
        set_note(&mut vault, &note);
        let at = margin_beside(&mut vault, Left, 0.25);
        if menu {
            right_click(&mut vault, at);
            vault.cx.dispatch_action(menu::Cancel);
        } else {
            vault
                .cx
                .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
            draw(&mut vault);
            bounds(&mut vault, "mdlp-property-field-0");
            vault
                .cx
                .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        }
        draw(&mut vault);
        bounds(&mut vault, "mdlp-property-field-0");
        type_text(&mut vault, "x");
        assert_eq!(
            note_text(&mut vault),
            note.replace("One", "xOne"),
            "menu={menu}"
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
            note_text(&mut vault),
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
        assert_eq!(note_text(&mut vault), format!("{note}{typed}"));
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
    assert_eq!(note_text(&mut vault), "top\n\n![shot](a.png)x\n\nend\n");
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
        assert_eq!(note_text(&mut vault), format!("top\n\n{typed}\n\nend\n"));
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

#[gpui::test]
async fn test_a_selected_drawing_stays_selected_under_its_menu(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    for (drawing, selector) in [
        (TABLE, "mdlp-cell-0-1"),
        ("![shot](a.png)", "MDLP-IMAGE-a.png"),
    ] {
        let note = format!("top\n\n{drawing}\n\nend");
        for selected in [drawing, note.as_str()] {
            for side in [Some(Left), Some(Right), None] {
                set_note(&mut vault, &note);
                let start = note.find(selected).expect("it is in the note");
                vault.editor.update_in(vault.cx, |editor, window, cx| {
                    let range = MultiBufferOffset(start)..MultiBufferOffset(start + selected.len());
                    editor.change_selections(Default::default(), window, cx, |selections| {
                        selections.select_ranges([range]);
                    });
                });
                draw(&mut vault);
                let at = match side {
                    Some(side) => margin_beside(&mut vault, side, 0.9),
                    None => bounds(&mut vault, selector).center(),
                };
                right_click(&mut vault, at);
                let copy = bounds(&mut vault, "MENU_ITEM-Copy").center();
                vault.cx.simulate_click(copy, Modifiers::none());
                draw(&mut vault);
                let copied = vault
                    .cx
                    .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
                assert_eq!(copied.as_deref(), Some(selected), "{side:?} of {drawing:?}");
                type_text(&mut vault, "z");
                assert_eq!(note_text(&mut vault), note.replace(selected, "z"));
            }
        }
    }
}

#[gpui::test]
async fn a_click_in_the_margin_ends_beside_the_same_row(cx: &mut TestAppContext) {
    let mut vault = open(cx, "").await;
    set_note(&mut vault, &format!("top\n\n{TABLE}\n\nend\n"));
    let x = margin_beside(&mut vault, Right, 0.8).x;
    let edge = vault.editor.read_with(vault.cx, |editor, _| {
        let addon = editor.addon::<LivePreviewAddon>().unwrap();
        crate::page::drawn_table_row(
            vault.editor.entity_id(),
            addon,
            addon.applied_blocks[0].block_id,
            1,
        )
        .unwrap()
        .end
    });
    let from = point(x, edge - px(1.));
    for (dx, dy, opens) in [(0., 2., false), (3., -3., false), (4., 0., true)] {
        let none = Modifiers::none();
        vault.cx.simulate_mouse_down(from, MouseButton::Left, none);
        vault
            .cx
            .simulate_mouse_up(from + point(px(dx), px(dy)), MouseButton::Left, none);
        draw(&mut vault);
        vault.editor.read_with(vault.cx, |editor, _| {
            assert_eq!(
                editor
                    .addon::<LivePreviewAddon>()
                    .unwrap()
                    .open_cell()
                    .is_some(),
                opens,
                "{dx} {dy}"
            );
        });
    }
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
        assert!(addon.open_cell().is_none());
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
        note_text(vault)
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
    assert_eq!(note_text(&mut vault), note);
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
            super::deleting::save_and_read(&mut vault).await,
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

/// What a drawing stands in. In all but the first an editor of its own draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Holder {
    Page,
    Quote,
    QuoteInQuote,
    Callout,
    CalloutInQuote,
    Embed,
    CalloutInEmbed,
    /// A quote in the reading view, where nothing is written.
    ReadQuote,
}

/// A drawing, and what it is when a letter `z` went to the start or the end of the line that the
/// press was beside: on the page, where a table and the properties are written in where they are
/// drawn, and in a quote or a callout, where the source of the drawing opens.
struct Drawing {
    source: &'static str,
    on_page: [&'static str; 2],
    /// `None` when nothing in a box is beside one line of it.
    in_box: Option<[&'static str; 2]>,
}

const DRAWINGS: [Drawing; 5] = [
    Drawing {
        source: "| a | b |\n| - | - |\n| 1 | 2 |",
        on_page: [
            "| a | b |\n| - | - |\n| z1 | 2 |",
            "| a | b |\n| - | - |\n| 1 | 2z |",
        ],
        in_box: Some([
            "| a | b |\n| - | - |\nz| 1 | 2 |",
            "| a | b |\n| - | - |\n| 1 | 2 |z",
        ]),
    },
    Drawing {
        source: "![](rod.png)",
        on_page: ["z![](rod.png)", "![](rod.png)z"],
        in_box: Some(["z![](rod.png)", "![](rod.png)z"]),
    },
    Drawing {
        source: "$$\na = b\n$$",
        on_page: ["$$\nza = b\n$$", "$$\na = bz\n$$"],
        in_box: Some(["$$\nza = b\n$$", "$$\na = bz\n$$"]),
    },
    // A diagram is as wide as the column, so only the margin of the page is beside it.
    Drawing {
        source: "```mermaid\nflowchart LR\n  A --> B\n```",
        on_page: [
            "```mermaid\nflowchart LR\n  zA --> B\n```",
            "```mermaid\nflowchart LR\n  A --> Bz\n```",
        ],
        in_box: None,
    },
    // The properties stand only in the first lines of the page. Elsewhere the same lines are
    // rules and text, so they are not put in a box or an embed.
    Drawing {
        source: "---\ntitle: One\n---",
        on_page: ["---\ntitle: zOne\n---", "---\ntitle: Onez\n---"],
        in_box: None,
    },
];

#[derive(Clone, Copy, Debug)]
enum Press {
    /// In the margin of the page.
    Margin(Side),
    /// Right beside what is drawn.
    Near(Side),
    On,
    Below,
    /// The right button at the same places, and its menu closed again.
    Menu(Side),
    MenuNear(Side),
    MenuOn,
    MenuBelow,
    /// From on it, or from beside it, to the first line of the note.
    DragOut,
    DragFromBeside,
    DragIn,
    MiddleOn,
    MiddleBeside,
}

const PRESSES: [Press; 17] = [
    Press::Margin(Left),
    Press::Margin(Right),
    Press::Near(Left),
    Press::Near(Right),
    Press::On,
    Press::Below,
    Press::Menu(Left),
    Press::Menu(Right),
    Press::MenuNear(Left),
    Press::MenuNear(Right),
    Press::MenuOn,
    Press::MenuBelow,
    Press::DragOut,
    Press::DragFromBeside,
    Press::DragIn,
    Press::MiddleOn,
    Press::MiddleBeside,
];

fn lines_in(holder: Holder, drawing: &str, index: usize) -> String {
    let quoted = |prefix: &str| {
        let lines = drawing.lines().map(|line| format!("{prefix}{line}"));
        lines.collect::<Vec<_>>().join("\n")
    };
    match holder {
        Holder::Page => drawing.to_string(),
        Holder::Quote | Holder::ReadQuote => quoted("> "),
        Holder::QuoteInQuote => quoted("> > "),
        Holder::Callout => format!("> [!note] Title\n{}", quoted("> ")),
        Holder::CalloutInQuote => format!("> > [!note] Title\n{}", quoted("> > ")),
        Holder::Embed | Holder::CalloutInEmbed => format!("![[other{index}#Part]]"),
    }
}

/// The editor of the note and those of the boxes in it, from the outside in.
fn drawn_editors(vault: &mut Vault) -> Vec<Entity<Editor>> {
    let mut editors = vec![vault.editor.clone()];
    let mut index = 0;
    while let Some(editor) = editors.get(index).cloned() {
        editors.extend(super::callout_body_editors(&editor, vault.cx));
        index += 1;
    }
    editors
}

/// The editor that draws the drawing, and where: its block and, in that, what is drawn.
#[track_caller]
pub(super) fn drawn(vault: &mut Vault) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let editors = drawn_editors(vault);
    let found = editors.iter().rev().find_map(|editor| {
        let id = editor.entity_id();
        editor.read_with(vault.cx, |editor, _| {
            let addon = editor.addon::<LivePreviewAddon>()?;
            let block = addon.applied_blocks.iter().find(|block| {
                !block.below
                    && !matches!(
                        block.kind,
                        BlockRenderKind::Callout { .. }
                            | BlockRenderKind::Quote
                            | BlockRenderKind::Embed { .. }
                    )
            })?;
            let whole = crate::page::drawn_block(id, addon, block.block_id)?;
            let ink = crate::page::drawn_ink(id, addon, block.block_id).unwrap_or(whole);
            Some((whole, ink))
        })
    });
    found.expect("the drawing is on the screen")
}

/// How many drawings stand in the note and in each box of it.
fn drawings(vault: &mut Vault) -> Vec<usize> {
    drawn_editors(vault)
        .iter()
        .map(|editor| {
            editor.read_with(vault.cx, |editor, _| {
                let addon = editor.addon::<LivePreviewAddon>().expect("it is a note");
                let blocks = addon.applied_blocks.iter();
                blocks.filter(|block| !block.below).count()
            })
        })
        .collect()
}

pub(super) fn drag(vault: &mut Vault, from: Point<Pixels>, to: Point<Pixels>) {
    let button = MouseButton::Left;
    vault
        .cx
        .simulate_mouse_down(from, button, Modifiers::none());
    draw(vault);
    vault.cx.simulate_mouse_move(to, button, Modifiers::none());
    draw(vault);
    vault.cx.simulate_mouse_up(to, button, Modifiers::none());
    draw(vault);
}

/// Each press on and beside each drawing: the app lives, and a letter typed after a press stands
/// once, on the line that a press beside the drawing was beside.
async fn press_by_each_drawing(holder: Holder, cx: &mut TestAppContext) {
    let is_embed = matches!(holder, Holder::Embed | Holder::CalloutInEmbed);
    let parts = DRAWINGS.map(|drawing| {
        let part = match holder {
            Holder::CalloutInEmbed => lines_in(Holder::Callout, drawing.source, 0),
            _ => drawing.source.to_string(),
        };
        format!("# Part\n\n{part}\n")
    });
    let files = [
        ("Note.md", ""),
        ("other0.md", parts[0].as_str()),
        ("other1.md", parts[1].as_str()),
        ("other2.md", parts[2].as_str()),
        ("other3.md", parts[3].as_str()),
        ("other4.md", parts[4].as_str()),
    ];
    let mut vault = Vault::open(cx, &files, "Note.md", "").await;
    show_gutter(&mut vault, false);
    resize(&mut vault, 900.);
    let mut wrong = Vec::new();
    for (index, drawing) in DRAWINGS.iter().enumerate() {
        let widget = lines_in(holder, drawing.source, index);
        let is_properties = drawing.source.starts_with("---") && holder == Holder::Page;
        let is_diagram = drawing.source.starts_with("```");
        let is_table = drawing.source.starts_with('|');
        if drawing.source.starts_with("---") && holder != Holder::Page {
            continue;
        }
        let mut after_left = None;
        for press in PRESSES {
            if is_diagram && matches!(press, Press::Near(_) | Press::MenuNear(_)) {
                continue;
            }
            let head = if is_properties { "" } else { "Text.\n\n" };
            let is_below = matches!(press, Press::Below | Press::MenuBelow);
            let note = if is_below && !is_properties {
                format!("{head}{widget}")
            } else {
                format!("{head}{widget}\n\nend\n")
            };
            // A panic ends the test, and this says in which row.
            eprintln!("{holder:?}, {press:?}: {note:?}");
            set_note(&mut vault, &note);
            draw(&mut vault);
            if holder == Holder::ReadQuote {
                toggle_reading(&mut vault);
            }
            let (whole, ink) = drawn(&mut vault);
            let page = vault.editor.read_with(vault.cx, |editor, _| {
                *editor.last_bounds().expect("the note is drawn")
            });
            // The last row of a table, else the middle.
            let y = ink.top() + ink.size.height * if is_table { 0.8 } else { 0.5 };
            // Not on the very middle of a sign, where a rounding decides which side of it is meant.
            let on = point(ink.center().x + px(3.), y);
            let at = match press {
                Press::Margin(Left) | Press::Menu(Left) => point(page.left() + px(20.), y),
                Press::Margin(Right) | Press::Menu(Right) => point(page.right() - px(40.), y),
                Press::Near(Left) | Press::MenuNear(Left) => point(ink.left() - px(40.), y),
                Press::Near(Right)
                | Press::MenuNear(Right)
                | Press::MiddleBeside
                | Press::DragFromBeside => point(ink.right() + px(40.), y),
                Press::Below | Press::MenuBelow => {
                    point(ink.left() + px(30.), whole.bottom() + px(120.))
                }
                Press::On | Press::MenuOn | Press::DragOut | Press::DragIn | Press::MiddleOn => on,
            };
            let outside = point(page.left() + px(60.), page.top() + px(10.));
            match press {
                Press::DragOut | Press::DragFromBeside | Press::DragIn => {
                    vault.cx.dispatch_action(editor::actions::MoveToEnd);
                    draw(&mut vault);
                    let (from, to) = if matches!(press, Press::DragIn) {
                        (outside, at)
                    } else {
                        (at, outside)
                    };
                    drag(&mut vault, from, to);
                }
                Press::MiddleOn | Press::MiddleBeside => {
                    // Only these have a primary selection for the middle button to paste.
                    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                    vault.cx.update(|_, cx| {
                        cx.write_to_primary(ClipboardItem::new_string("word".into()))
                    });
                    middle_click(&mut vault, at);
                }
                Press::Menu(_) | Press::MenuNear(_) | Press::MenuOn | Press::MenuBelow => {
                    let before = drawings(&mut vault);
                    right_click(&mut vault, at);
                    let under_menu = drawings(&mut vault);
                    if under_menu != before {
                        wrong.push(format!(
                            "{press:?} of {note:?}: {before:?} drawn, {under_menu:?} under the menu"
                        ));
                    }
                    // A box shows the menu of a picture or a formula in it itself.
                    let has_menu = drawn_editors(&mut vault).iter().any(|editor| {
                        editor.read_with(vault.cx, |editor, _| editor.has_mouse_context_menu())
                    });
                    if !has_menu {
                        wrong.push(format!("{press:?} of {note:?}: no menu"));
                    }
                    vault.cx.dispatch_action(menu::Cancel);
                    draw(&mut vault);
                }
                _ => {
                    vault.cx.simulate_click(at, Modifiers::none());
                    draw(&mut vault);
                }
            }
            if !matches!(press, Press::MiddleOn | Press::MiddleBeside) {
                type_text(&mut vault, "z");
            }
            let after = note_text(&mut vault);
            if holder == Holder::ReadQuote {
                toggle_reading(&mut vault);
                if after != note {
                    wrong.push(format!("{press:?} of {note:?}: {after:?}"));
                }
                continue;
            }

            // Once its menu is closed, the right button leaves the cursor where the left one does.
            // Beside a table of the page it stays outside, and opens no cell that was not open.
            if matches!(press, Press::On) {
                after_left = Some(after.clone());
            } else if matches!(press, Press::MenuOn)
                && !(is_table && holder == Holder::Page)
                && after_left.as_ref() != Some(&after)
            {
                wrong.push(format!(
                    "{press:?} of {note:?}: {after:?}, and with the left button {after_left:?}"
                ));
            }

            let side = match press {
                Press::Margin(side)
                | Press::Near(side)
                | Press::Menu(side)
                | Press::MenuNear(side) => Some(side),
                _ => None,
            };
            let line_beside = match side {
                None => None,
                // Nothing is written in an embed: the letter stands beside its line in the note.
                Some(side) if is_embed => Some(match (press, side) {
                    (Press::Margin(Right) | Press::Menu(Right), _) => format!("{widget}z"),
                    _ => format!("z{widget}"),
                }),
                Some(side) if holder == Holder::Page => {
                    Some(drawing.on_page[side as usize].to_string())
                }
                Some(side) => drawing
                    .in_box
                    .map(|in_box| lines_in(holder, in_box[side as usize], index)),
            };
            let expected = match (press, line_beside) {
                (_, Some(line)) => Some(note.replacen(&widget, &line, 1)),
                // What a note ends with has a line below it.
                _ if is_below && is_table && holder == Holder::Page => Some(format!("{note}\n\nz")),
                _ if is_below => Some(format!("{note}z")),
                _ => None,
            };
            let is_right = match expected {
                Some(expected) => after == expected,
                // Not twice. Where it may be pasted beside a drawing is not decided here.
                None if matches!(press, Press::MiddleOn | Press::MiddleBeside) => {
                    after.matches("word").count() <= 1
                }
                None => {
                    // The cursor was in the first line, and does not stay there.
                    let has_moved =
                        !matches!(press, Press::On | Press::MenuOn) || after.starts_with(head);
                    has_moved && after != note && after.matches('z').count() == 1
                }
            };
            if !is_right {
                wrong.push(format!("{press:?} of {note:?}: {after:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{holder:?}:\n{}", wrong.join("\n"));
}

#[gpui::test]
async fn test_a_press_by_a_drawing_on_the_page(cx: &mut TestAppContext) {
    press_by_each_drawing(Holder::Page, cx).await;
}

#[gpui::test]
async fn test_a_press_by_a_drawing_in_a_quote(cx: &mut TestAppContext) {
    press_by_each_drawing(Holder::Quote, cx).await;
}

#[gpui::test]
async fn test_a_press_by_a_drawing_in_a_quote_in_a_quote(cx: &mut TestAppContext) {
    press_by_each_drawing(Holder::QuoteInQuote, cx).await;
}

#[gpui::test]
async fn test_a_press_by_a_drawing_in_a_callout(cx: &mut TestAppContext) {
    press_by_each_drawing(Holder::Callout, cx).await;
}

#[gpui::test]
async fn test_a_press_by_a_drawing_in_a_callout_in_a_quote(cx: &mut TestAppContext) {
    press_by_each_drawing(Holder::CalloutInQuote, cx).await;
}

#[gpui::test]
async fn test_a_press_by_a_drawing_in_an_embed(cx: &mut TestAppContext) {
    press_by_each_drawing(Holder::Embed, cx).await;
}

#[gpui::test]
async fn test_a_press_by_a_drawing_in_a_callout_in_an_embed(cx: &mut TestAppContext) {
    press_by_each_drawing(Holder::CalloutInEmbed, cx).await;
}

#[gpui::test]
async fn test_a_press_by_a_drawing_that_is_read(cx: &mut TestAppContext) {
    press_by_each_drawing(Holder::ReadQuote, cx).await;
}
