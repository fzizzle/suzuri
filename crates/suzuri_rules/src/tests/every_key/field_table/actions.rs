//! How to interrupt a field, and type the next letters.

use super::*;

pub(super) async fn act(
    desk: &mut Desk,
    case: Case<'_>,
    expected: &mut String,
    other: Option<Entity<Editor>>,
    scroll: Option<i64>,
    faults: &mut Vec<String>,
) {
    let Case {
        note,
        way,
        place,
        kind,
        selector: field,
        ..
    } = case;
    let cell = kind == Cell;
    let name = kind == Name;
    match way {
        Click => {
            let at = on_words("Top.", desk);
            desk.cx.simulate_click(at, Default::default());
            desk.settle(300);
        }
        UndoCell => {
            desk.one_key("tab");
            desk.settle(150);
            desk.one_key("ctrl-z");
        }
        AddFromMenu | MenuCopy => {
            let at = desk.cx.debug_bounds(field).unwrap().center();
            let right = gpui::MouseButton::Right;
            desk.cx.simulate_mouse_down(at, right, Default::default());
            desk.cx.simulate_mouse_up(at, right, Default::default());
            desk.settle(200);
            if way == MenuCopy {
                desk.press_field("MENU_ITEM-Copy");
            } else {
                let row = desk.cx.debug_bounds("MENU_ITEM-Row").unwrap().center();
                desk.cx.simulate_mouse_move(row, None, Default::default());
                desk.settle(250);
                desk.press_field("MENU_ITEM-Add Below");
            }
        }
        Plus => desk.press_field("mdlp-add-row"),
        PasteCells => {
            let from = desk.cx.debug_bounds("mdlp-cell-1-1").unwrap().center();
            let to = desk.cx.debug_bounds("mdlp-cell-0-0").unwrap().center();
            let left = gpui::MouseButton::Left;
            desk.cx.simulate_mouse_down(from, left, Default::default());
            desk.settle(150);
            desk.cx.simulate_mouse_move(to, left, Default::default());
            desk.cx.simulate_mouse_up(to, left, Default::default());
            desk.settle(150);
            desk.cx.update(|_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string("u\tv\nw\ty".into()))
            });
            desk.one_key("ctrl-v");
            let pasted = note.replace("| 1 | 2 |\n|   | 3 |", "| u | v |\n| w | y |");
            assert_eq!(desk.see().text, pasted, "{place:?}");
        }
        EraseBelow => desk.one_key("escape"),
        HeadingBelow | FastLast | FastLong | FastAccent | FastUndo | FastBelow => {
            desk.one_key(if name { "shift-tab" } else { "enter" })
        }
        F7Below | Last | ShortRow => desk.one_key("f7"),
        FocusAway => {
            let other = other.expect("second pane");
            other.update_in(&mut desk.cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
            });
            if Some(desk.see().scroll) != scroll {
                faults.push(format!("{place:?}: the note scrolled on losing focus"));
            }
            desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
            });
        }
        Ask | Line | ReadTwice | TextBelow => {
            desk.one_key(match way {
                Ask => "shift-f7",
                Line | TextBelow => "ctrl-p",
                _ => "ctrl-e",
            });
            desk.settle(400);
            // Ctrl+P makes room in the page until Escape. The question floats above it.
            if way == Ask {
                if Some(desk.see().scroll) != scroll {
                    faults.push(format!("{place:?}: the note scrolled on asking"));
                }
                let row = desk.cx.debug_bounds(field).expect("the cell");
                let input = desk
                    .cx
                    .debug_bounds("mdlp-question-box")
                    .expect("the question");
                if input.bottom() > row.center().y || input.bottom() < row.top() - row.size.height {
                    faults.push(format!(
                        "{place:?}: the question at {input:?} left its row at {row:?}"
                    ));
                }
            }
            desk.one_key(if way == ReadTwice { "ctrl-e" } else { "escape" });
            desk.settle(300);
        }
        MenuOnCell | MenuOnPicture | MenuOnWords => {
            desk.settle(150);
            let at = match way {
                MenuOnCell => desk
                    .cx
                    .debug_bounds("mdlp-cell-0-1")
                    .expect("another cell")
                    .center(),
                MenuOnPicture => desk
                    .cx
                    .debug_bounds("MDLP-IMAGE-rod.png")
                    .expect("picture")
                    .center(),
                _ => on_words("Top.", desk),
            };
            let button = gpui::MouseButton::Right;
            desk.cx.simulate_mouse_down(at, button, Default::default());
            desk.cx.simulate_mouse_up(at, button, Default::default());
            desk.settle(400);
            if !desk
                .editor
                .read_with(&desk.cx, |editor, _| editor.has_mouse_context_menu())
            {
                faults.push(format!("{place:?} {way:?}: the menu closed"));
            }
            desk.one_key("escape");
            desk.settle(150);
        }
        CloseWindow | Quit => {
            close_window(desk, way).await;
            assert_eq!(
                file(&desk.fs).await.replace(": \n", ":\n"),
                expected.replace(": \n", ":\n")
            );
        }
        OtherExam | OtherPaper => {
            use super::controls::State;
            let state = if way == OtherExam {
                State::Exam
            } else {
                State::Paper
            };
            other
                .unwrap()
                .update_in(&mut desk.cx, |editor, window, cx| {
                    state.lay(editor, window, cx)
                });
            desk.settle(300);
            desk.editor.read_with(&desk.cx, |editor, _| {
                assert!(markdown_live_preview::is_partly_off_page(editor));
                assert_eq!(open_kind(editor), None);
            });
        }
        OtherSheet => sheet(other.unwrap(), desk),
        Exam => {
            desk.trigger(ToggleReadingMode);
            desk.trigger(suzuri_clock::AnExam);
            desk.one_key("enter");
            desk.settle(1000);
            assert!(
                desk.editor
                    .read_with(&desk.cx, |editor, _| suzuri_clock::is_under_way(editor))
            );
        }
        LateLock => {}
        FileLock => desk.editor.update(&mut desk.cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().unwrap();
            buffer.update(cx, |buffer, cx| {
                buffer.set_capability(language::Capability::ReadOnly, cx)
            });
        }),
        Lock => desk.editor.update(&mut desk.cx, |editor, cx| {
            editor.set_read_only(true);
            cx.notify();
        }),
        OtherField => desk.press_field(if cell {
            "mdlp-property-field-0"
        } else {
            "mdlp-cell-0-0"
        }),
        Split => desk.trigger(workspace::SplitRight::default()),
        Blur => blur(desk),
        DiskBefore => {}
        DiskWords | DiskRow | DiskBlock | DiskName => {
            desk.one_key("ctrl-s");
            desk.settle(300);
            let saved = file(&desk.fs).await;
            let target = match way {
                DiskName => "title:",
                DiskWords => "j",
                DiskRow => saved
                    .split_inclusive('\n')
                    .find(|line| line.contains('j'))
                    .unwrap(),
                _ if cell => &saved[saved.find('|').unwrap()..saved.find("\n\n##").unwrap()],
                _ => &saved[..saved.find("\n\nTop").unwrap()],
            };
            let replacement = match way {
                DiskName => "date:",
                DiskWords => "fresh",
                _ => "",
            };
            *expected = saved.replacen(target, replacement, 1);
            if way == DiskWords {
                desk.cx.deactivate_window();
            }
            on_the_disk(desk, expected).await;
            if way == DiskWords {
                desk.cx.update(|window, _| window.activate_window());
            } else {
                assert_eq!(
                    desk.editor
                        .read_with(&desk.cx, |editor, _| open_kind(editor)),
                    None
                );
                if way != DiskRow {
                    desk.one_key("ctrl-end");
                }
            }
        }
        OtherWords | OtherWordsEscape | RemoveRow | RemoveBlock => {
            let target = match way {
                OtherWords | OtherWordsEscape => "j",
                RemoveRow => expected
                    .split_inclusive('\n')
                    .find(|line| line.contains('j'))
                    .unwrap(),
                _ if cell => {
                    &expected[expected.find('|').unwrap()..expected.find("\n\n##").unwrap()]
                }
                _ => &expected[..expected.find("\n\nTop").unwrap()],
            };
            let replacement = if matches!(way, OtherWords | OtherWordsEscape) {
                "fresh"
            } else {
                ""
            };
            let start = MultiBufferOffset(expected.find(target).unwrap());
            desk.editor.update(&mut desk.cx, |editor, cx| {
                editor.buffer().update(cx, |buffer, cx| {
                    buffer.edit([(start..start + target.len(), replacement)], None, cx)
                });
            });
            *expected = expected.replacen(target, replacement, 1);
            if way == OtherWordsEscape {
                desk.settle(200);
                desk.one_key("y");
                desk.one_key("escape");
            } else if way != OtherWords {
                desk.settle(200);
                assert_eq!(
                    desk.editor
                        .read_with(&desk.cx, |editor, _| open_kind(editor)),
                    None
                );
                if way != RemoveRow {
                    desk.one_key("ctrl-end");
                }
            }
        }
        Duplicate | DuplicateColon | Separator | Hash | Dash | Unclosed => {
            desk.one_key("backspace");
            desk.cx.simulate_input(match way {
                Separator => "status:",
                DuplicateColon => "title:",
                Hash => "#idea",
                Dash => "- idea",
                Unclosed => r#""abc"#,
                _ => "title",
            });
            desk.one_key("enter");
            *expected = note.into();
        }
        ListClick | ListValue | ListF7 | ListF9 | ListRead | ListTab | ListEnter => {
            desk.one_key("backspace");
            for key in ["t", "a", "g", "s"] {
                desk.one_key(key);
            }
            desk.one_key(if way == ListTab { "tab" } else { "enter" });
            desk.settle(150);
            match way {
                ListClick | ListValue => {
                    desk.press_field(if way == ListClick {
                        "mdlp-cell-0-0"
                    } else {
                        "mdlp-property-field-1"
                    });
                    desk.one_key("end");
                }
                ListF7 => desk.one_key("f7"),
                ListF9 => desk.one_key("f9"),
                ListRead => {
                    desk.one_key("ctrl-e");
                    desk.settle(300);
                    desk.one_key("ctrl-e");
                }
                _ => {}
            }
            *expected = note.into();
        }
        Colon => {
            desk.cx.simulate_input(":b");
            desk.one_key("ctrl-s");
            desk.one_key("enter");
        }
        Read => desk.one_key("ctrl-e"),
        Sheet => desk.one_key("f7"),
        Source => desk.one_key("f9"),
        Tab => desk.one_key("tab"),
        BackTab => desk.one_key("shift-tab"),
        Enter => desk.one_key("enter"),
        Escape => desk.one_key("escape"),
        CloseTab => desk.one_key("ctrl-w"),
        Save => desk.one_key("ctrl-s"),
    }
}

pub(super) fn next_letters(
    desk: &mut Desk,
    place: Place,
    way: Way,
    scroll: Option<i64>,
    expected: &mut String,
    faults: &mut Vec<String>,
) {
    if matches!(way, CloseWindow | Quit | OtherExam | OtherPaper) {
        return;
    }
    if way == LateLock {
        // A last key arrives before the lock notification reaches the field.
        desk.editor
            .update(&mut desk.cx, |editor, _| editor.set_read_only(true));
    }
    if way == ShortRow {
        desk.one_key("space");
    }
    if matches!(way, FastLast | FastLong | FastUndo | FastAccent | FastBelow) {
        // Let the entire word arrive before the first letter can be parsed.
        desk.editor.update(&mut desk.cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().expect("one note");
            buffer.update(cx, |buffer, _| buffer.set_sync_parse_timeout(None));
        });
        if way == FastAccent {
            use gpui::EntityInputHandler as _;
            let marked = if place == Field(Cell) { "´" } else { "e" };
            desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                editor.replace_and_mark_text_in_range(None, marked, None, window, cx);
                editor.replace_text_in_range(None, "é", window, cx);
            });
            desk.cx.simulate_input("lan");
        } else {
            if way == FastUndo {
                desk.editor.update(&mut desk.cx, |editor, cx| {
                    editor.finalize_last_transaction(cx)
                });
                desk.one_key("h");
                desk.one_key("ctrl-z");
            }
            desk.cx.simulate_input("hello");
        }
    } else if way == EraseBelow {
        desk.one_key("a");
        desk.one_key("b");
        desk.one_key("backspace");
    } else {
        desk.one_key("z");
        if scroll.is_some() && Some(desk.see().scroll) == scroll {
            faults.push(format!(
                "{place:?} {way:?}: the first letter stayed off screen"
            ));
        }
        desk.one_key("x");
    }
    if way == LateLock {
        for key in ["enter", "f7", "f9", "ctrl-e"] {
            desk.one_key(key);
            let pending = desk.see();
            assert_eq!(pending.text, *expected, "{place:?} {key}");
            assert!(
                pending
                    .field
                    .as_ref()
                    .is_some_and(|(text, _)| text.ends_with("jzx")),
                "{place:?} {key} {:?}",
                pending.field
            );
            assert!(
                pending.covered.is_none() && pending.in_sight,
                "{place:?} {key} {pending:?}"
            );
            desk.cx.update(|window, cx| {
                assert!(
                    !markdown_live_preview::reading::is_window_reading(
                        window.window_handle().window_id(),
                        cx
                    ),
                    "{place:?} {key}"
                );
            });
        }
        // Opening another field must first get the last letters out of this one.
        if place == Field(Cell) {
            desk.press_field("mdlp-property-field-0");
            let pending = desk.see();
            assert!(
                pending.field.is_some_and(|(text, _)| text == "1jzx"),
                "the other field took the keys"
            );
        }
        desk.editor.update(&mut desk.cx, |editor, cx| {
            editor.set_read_only(false);
            cx.notify();
        });
        desk.one_key("enter");
        *expected = expected.replacen("j", "jzx", 1);
    }
}
