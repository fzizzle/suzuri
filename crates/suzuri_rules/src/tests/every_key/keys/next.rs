//! A transition and the next input in a single update, or with a drawing between them.
use super::super::{key_changes::Finish, *};
use Next::*;
use State::*;
use gpui::{App, EntityInputHandler as _, MouseButton::Left, Pixels, Point, Window};

#[derive(Debug, PartialEq, Clone, Copy)]
enum State {
    Text,
    Cell,
    Value,
    Name,
    Cells,
    Row,
    Away,
    Waiting,
    AfterCell,
    AfterRow,
    AfterEscape,
    AfterCancel,
    AfterUndo,
    AfterCut,
    AfterClear,
    AfterPaste,
    AfterMenu,
    AfterSecondClick,
}
#[derive(Debug, PartialEq, Clone, Copy)]
enum Next {
    Letter,
    Accent,
    Paste,
    Enter,
    Backspace,
    Arrow,
    Click,
}

const NOTE: &str = "---\ntitle: Rods\n---\n\nHere is the cursor.\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n\nEnd.\n";
const ROWS: &str = "| 1 | 2 |\n| 3 | 4 |";

impl State {
    fn has_cursor(self) -> bool {
        !matches!(
            self,
            Row | Cells | Away | AfterClear | AfterCut | AfterPaste
        )
    }
}

pub(super) fn cursors(window: &Window, cx: &App) -> usize {
    use theme::ActiveTheme as _;
    let cursor = cx.theme().players().local().cursor;
    window
        .painted_quads()
        .iter()
        .filter(|quad| {
            quad.background == cursor.into()
                && quad.bounds.size.width.0 <= 3. * window.scale_factor()
                && quad.bounds.size.height.0 > 6. * window.scale_factor()
        })
        .count()
}

fn focused(window: &Window, cx: &App) -> Entity<Editor> {
    cx.global::<Editors>()
        .0
        .borrow()
        .iter()
        .filter_map(WeakEntity::upgrade)
        .find(|e| e.focus_handle(cx).is_focused(window))
        .expect("an editor has focus")
}

fn prepare(state: State, desk: &mut Desk, at: Point<Pixels>) -> Finish {
    let click =
        |desk: &mut Desk, name| Finish::Click(desk.cx.debug_bounds(name).expect(name).center());
    match state {
        Text => Finish::Click(at),
        Cell => click(desk, "mdlp-cell-0-0"),
        Value => click(desk, "mdlp-property-field-0"),
        Name => click(desk, "mdlp-add-property"),
        AfterMenu => {
            let at = desk.cx.debug_bounds("mdlp-cell-0-0").unwrap().center();
            desk.cx
                .simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
            desk.cx
                .simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
            desk.settle(200);
            assert!(
                desk.editor
                    .read_with(&desk.cx, |e, _| e.has_mouse_context_menu())
            );
            Finish::Key("escape")
        }
        AfterSecondClick => {
            desk.press_field("mdlp-row-handle-1");
            click(desk, "mdlp-row-handle-1")
        }
        AfterCancel => {
            desk.press_field("mdlp-cell-0-0");
            Finish::Key("escape")
        }
        AfterCell => {
            desk.press_field("mdlp-cell-0-0");
            Finish::Key("enter")
        }
        Row => click(desk, "mdlp-row-handle-1"),
        Cells | AfterEscape | AfterCut | AfterClear | AfterUndo | AfterPaste => {
            let from = desk.cx.debug_bounds("mdlp-cell-0-0").unwrap().center();
            let to = desk.cx.debug_bounds("mdlp-cell-1-1").unwrap().center();
            desk.cx.simulate_mouse_down(from, Left, Default::default());
            desk.cx.simulate_mouse_move(to, Left, Default::default());
            if state == Cells {
                Finish::Release(to)
            } else {
                desk.cx.simulate_mouse_up(to, Left, Default::default());
                desk.settle(200);
                match state {
                    AfterCut => Finish::Key(if cfg!(target_os = "macos") {
                        "cmd-x"
                    } else {
                        "ctrl-x"
                    }),
                    AfterClear => Finish::Key("backspace"),
                    AfterUndo => {
                        desk.one_key("backspace");
                        assert!(desk.see().text.contains("|  |  |"));
                        Finish::Key(if cfg!(target_os = "macos") {
                            "cmd-z"
                        } else {
                            "ctrl-z"
                        })
                    }
                    AfterPaste => {
                        desk.cx.update(|_, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string("5\t6\n7\t8".into()))
                        });
                        Finish::Key(if cfg!(target_os = "macos") {
                            "cmd-v"
                        } else {
                            "ctrl-v"
                        })
                    }
                    _ => Finish::Key("escape"),
                }
            }
        }
        AfterRow => {
            desk.press_field("mdlp-row-handle-1");
            Finish::Key("backspace")
        }
        Away => {
            desk.press_field("mdlp-row-handle-1");
            let start = MultiBufferOffset(NOTE.find("3 |").unwrap());
            desk.editor.update(&mut desk.cx, |editor, cx| {
                editor
                    .buffer()
                    .update(cx, |b, cx| b.edit([(start..start + 1usize, "9")], None, cx))
            });
            desk.settle(200);
            Finish::Key("escape")
        }
        Waiting => {
            desk.press_field("mdlp-cell-0-0");
            let field = desk.focused_input().unwrap();
            desk.cx.update(|window, cx| {
                let start = MultiBufferOffset(NOTE.find("1 |").unwrap());
                desk.editor.update(cx, |editor, cx| {
                    editor
                        .buffer()
                        .update(cx, |b, cx| b.edit([(start..start + 1usize, "9")], None, cx))
                });
                field.update(cx, |e, cx| e.insert("w", window, cx));
            });
            desk.settle(200);
            assert_eq!(field.read_with(&desk.cx, |e, cx| e.text(cx)), "1w");
            Finish::Click(at)
        }
    }
}

fn expected(state: State, next: Next, old: usize) -> String {
    let mut note = match state {
        AfterClear | AfterCut => NOTE.replace(ROWS, "|  |  |\n|  |  |"),
        AfterPaste => NOTE.replace(ROWS, "| 5 | 6 |\n| 7 | 8 |"),
        Away => NOTE.replace("| 3 |", "| 9 |"),
        Waiting => NOTE.replace("| 1 |", "| 9 |"),
        AfterRow => NOTE.replace("| 3 | 4 |\n", ""),
        _ => NOTE.into(),
    };
    let input = match next {
        Letter | Click | Arrow => "z",
        Accent => "é",
        Paste => "pasted",
        Enter => "\n",
        Backspace => "",
    };
    if next == Click {
        note.insert(old, 'z');
        return note;
    }
    match state {
        Text | Waiting => {
            if next == Backspace {
                note.remove(old - 1);
            } else {
                if next == Enter && note[old..].starts_with(' ') {
                    note.remove(old);
                }
                note.insert_str(old + usize::from(next == Arrow), input);
            }
            note
        }
        AfterCell | AfterRow | AfterEscape | AfterMenu | AfterUndo | AfterSecondClick
        | AfterCancel => match next {
            Backspace => note.replace("\n\nEnd.", "\nEnd."),
            Enter => note.replace("\n\nEnd.", "\n\n\nEnd."),
            Arrow => note.replace("End.", "zEnd."),
            _ => note.replace("\n\nEnd.", &format!("\n\n{input}\n\nEnd.")),
        },
        Row | Cells | Away | AfterClear | AfterCut | AfterPaste if next == Arrow => {
            note.insert(old + 1, 'z');
            note
        }
        Row if next == Backspace => note.replace("| 3 | 4 |\n", ""),
        Cells | AfterClear | AfterCut | AfterPaste if next != Enter => {
            let start = note.find("| --- | --- |\n").unwrap() + "| --- | --- |\n".len();
            let end = note.find("\n\nEnd.").unwrap();
            note.replace_range(start..end, &format!("| {input} |  |\n|  |  |"));
            note
        }
        Row | Cells | Away | AfterClear | AfterCut | AfterPaste => note,
        Cell | Value | Name if next == Enter => note,
        Cell if next == Arrow => note.replace("| 2 |", "| z2 |"),
        Cell => note.replace(
            "| 1 |",
            &format!("| {}{input} |", if next == Backspace { "" } else { "1" }),
        ),
        Value => note.replace(
            "Rods",
            &format!("{}{input}", if next == Backspace { "Rod" } else { "Rods" }),
        ),
        Name if next == Backspace => note,
        Name => note.replace("Rods\n", &format!("Rods\n{input}: \n")),
    }
}

async fn check(cx: &mut TestAppContext, states: &[State]) {
    init(false, cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |s| s.editor.cursor_blink = Some(false))
        })
    });
    let mut errors = vec![];
    let mut previous: Option<Desk> = None;
    for &state in states {
        for wait in [false, true] {
            for next in [Letter, Accent, Paste, Enter, Backspace, Arrow, Click] {
                let case = format!("{state:?}-{next:?}-{wait}");
                let mut desk = if let Some(mut desk) = previous.take() {
                    desk.reset_field_note(NOTE);
                    desk
                } else {
                    open_in(NOTE, &format!("{case}.md"), cx, Desk::settle).await
                };
                let at = on_words("Here", &mut desk);
                desk.cx.simulate_click(at, Default::default());
                let old = desk.see().selections[0].start;
                assert!(
                    (NOTE.find("Here").unwrap() + 1..NOTE.find("cursor.").unwrap() + 6)
                        .contains(&old)
                );
                let event = prepare(state, &mut desk, at);
                let waiting = desk.focused_input();
                let note = desk.editor.clone();
                let mut send = |window: &mut Window, cx: &mut App| {
                    if wait && next == Letter {
                        let count = cursors(window, cx);
                        if count != usize::from(state.has_cursor()) {
                            errors.push(format!("{case} {count} cursors"));
                        }
                    }
                    let key =
                        |key, window: &mut Window, cx: &mut App| Finish::Key(key).send(window, cx);
                    if next == Paste {
                        cx.write_to_clipboard(ClipboardItem::new_string("pasted".into()));
                    }
                    match next {
                        Letter => key("z", window, cx),
                        Enter => key("enter", window, cx),
                        Backspace => key("backspace", window, cx),
                        Paste => key(
                            if cfg!(target_os = "macos") {
                                "cmd-v"
                            } else {
                                "ctrl-v"
                            },
                            window,
                            cx,
                        ),
                        Arrow => {
                            key("right", window, cx);
                            key("z", window, cx);
                        }
                        Click => {
                            Finish::Click(at).send(window, cx);
                            key("z", window, cx);
                        }
                        Accent => {
                            let input = focused(window, cx);
                            let before = note.read(cx).text(cx);
                            input.update(cx, |e, cx| {
                                e.replace_and_mark_text_in_range(None, "e", None, window, cx)
                            });
                            if input != note || !state.has_cursor() {
                                assert_eq!(note.read(cx).text(cx), before, "{case} composing");
                            }
                            if !wait {
                                input.update(cx, |e, cx| {
                                    e.replace_text_in_range(None, "é", window, cx)
                                });
                            }
                        }
                    }
                };
                // Leaving the update reports a new editor to observe_new
                // and returns focus from a dismissed menu. No frame yet.
                if wait
                    || state == AfterMenu
                    || next == Accent && matches!(state, Cell | Value | Name)
                {
                    desk.cx.update(|window, cx| event.send(window, cx));
                    if wait {
                        desk.settle(200);
                    }
                    desk.cx.update(send);
                } else {
                    desk.cx.update(|window, cx| {
                        event.send(window, cx);
                        send(window, cx)
                    });
                }
                if wait && next == Accent {
                    let composing = desk.see();
                    if matches!(state, Cell | Value | Name) && composing.text != NOTE {
                        errors.push(format!("{case} leaked marked text {:?}", composing.text));
                    }
                    desk.cx.update(|window, cx| {
                        focused(window, cx)
                            .update(cx, |e, cx| e.replace_text_in_range(None, "é", window, cx))
                    });
                }
                let seen = desk.see();
                let expected = expected(state, next, old);
                if seen.text != expected {
                    errors.push(format!("{case} got {:?}, wanted {:?}", seen.text, expected));
                }
                if !matches!(next, Click | Enter | Arrow) && matches!(state, Cell | Value | Name) {
                    let before = match state {
                        Cell => "1",
                        Value => "Rods",
                        Name => "",
                        _ => unreachable!(),
                    };
                    let mut words = before.to_string();
                    match next {
                        Backspace => {
                            words.pop();
                        }
                        Letter => words.push('z'),
                        Accent => words.push('é'),
                        Paste => words.push_str("pasted"),
                        _ => unreachable!(),
                    }
                    assert_eq!(seen.field.as_ref().map(|(s, _)| s), Some(&words), "{case}");
                }
                if state == Waiting {
                    assert_eq!(
                        waiting.unwrap().read_with(&desk.cx, |e, cx| e.text(cx)),
                        "1w",
                        "{case}"
                    );
                    desk.cx.update(|window, _| window.remove_window());
                } else {
                    previous = Some(desk);
                }
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

mod the_next_key_acts_where_the_keys_are {
    use super::*;
    #[gpui::test]
    async fn in_the_note(cx: &mut TestAppContext) {
        check(cx, &[Text, AfterCell, AfterRow, AfterEscape]).await;
    }
    #[gpui::test]
    async fn after_leaving_a_table(cx: &mut TestAppContext) {
        check(cx, &[AfterCancel, AfterSecondClick, AfterMenu, AfterUndo]).await;
    }
    #[gpui::test]
    async fn after_changing_cells(cx: &mut TestAppContext) {
        check(cx, &[AfterCut, AfterClear, AfterPaste]).await;
    }
    #[gpui::test]
    async fn in_a_field(cx: &mut TestAppContext) {
        check(cx, &[Cell, Value, Name]).await;
    }
    #[gpui::test]
    async fn with_a_selection(cx: &mut TestAppContext) {
        check(cx, &[Cells, Row, Away]).await;
    }
    #[gpui::test]
    async fn while_a_field_waits(cx: &mut TestAppContext) {
        check(cx, &[Waiting]).await;
    }

    #[gpui::test]
    async fn leaving_a_cell_after_typing(cx: &mut TestAppContext) {
        init(false, cx);
        let note = NOTE.replace("Here is the cursor.", "Force $F = 6$ here.");
        for (key, cell) in [("enter", "4x"), ("escape", "4")] {
            let mut desk = open_in(&note, &format!("leave-{key}.md"), cx, Desk::settle).await;
            let at = note.find('6').unwrap();
            desk.select(&[at..at]);
            desk.press_field("mdlp-cell-1-1");
            desk.one_key("x");
            desk.one_key(key);
            assert!(desk.see().field.is_none(), "{key}");
            desk.one_key("z");
            assert_eq!(
                desk.look().text,
                note.replace("| 3 | 4 |", &format!("| 3 | {cell} |"))
                    .replace("\n\nEnd.", "\n\nz\n\nEnd."),
                "{key}"
            );
            desk.cx.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    async fn tab_at_the_end_of_a_table(cx: &mut TestAppContext) {
        init(false, cx);
        let note = NOTE.replace("Here is the cursor.", "Force $F = 6$ here.");
        for (name, note) in [
            ("before-prose", note.as_str()),
            ("at-eof", note.trim_end_matches("\n\nEnd.\n")),
        ] {
            let mut desk = open_in(note, &format!("{name}.md"), cx, Desk::settle).await;
            let at = note.find('6').unwrap();
            desk.select(&[at..at]);
            desk.press_field("mdlp-cell-1-0");
            let steps = [
                ("tab", Some("4")),
                ("a", Some("4a")),
                ("tab", Some("")),
                ("ctrl-z", Some("4a")),
                ("tab", Some("")),
                ("9", Some("9")),
            ];
            let finish = [("tab", Some("")), ("1", Some("1")), ("0", Some("10"))];
            let (finish, tail) = if name == "at-eof" {
                (&[][..], "| 9 |   |\n\nz")
            } else {
                (&finish[..], "| 9 | 10 |\n\nz\n\nEnd.\n")
            };
            for (key, field) in steps
                .into_iter()
                .chain(finish.iter().copied())
                .chain([("enter", None)])
            {
                desk.one_key(key);
                assert_eq!(
                    desk.look().field.as_ref().map(|(text, _)| text.as_str()),
                    field,
                    "{name} {key}"
                );
            }
            desk.one_key("z");
            assert_eq!(
                desk.look().text,
                format!("{}| 3 | 4a |\n{tail}", note.split("| 3 |").next().unwrap()),
                "{name}"
            );
            desk.cx.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    async fn backtab_through_the_first_cell(cx: &mut TestAppContext) {
        init(false, cx);
        let note = NOTE.replace("Here is the cursor.", "Force $F = 6$ here.");
        let mut desk = open(&note, cx).await;
        let at = note.find('6').unwrap();
        desk.select(&[at..at]);
        desk.press_field("mdlp-cell-0-0");
        for (key, field) in [
            ("tab", "2"),
            ("shift-tab", "1"),
            ("shift-tab", "b"),
            ("shift-tab", "a"),
            ("shift-tab", "a"),
        ] {
            desk.one_key(key);
            assert_eq!(desk.look().field.unwrap().0, field, "{key}");
        }
        assert_eq!(desk.see().text, note);
        desk.one_key("z");
        assert_eq!(desk.look().text, note.replace("| a |", "| az |"));
    }

    #[gpui::test]
    async fn a_gap_in_a_table_row(cx: &mut TestAppContext) {
        init(false, cx);
        let note = "| a | b | c |\n| --- | --- | --- |\n| 1 |\n| 2 | 3 | 4 |\n\nEnd.\n";
        for (cell, initial, steps, row) in [
            (
                "mdlp-cell-0-0",
                "1",
                [("tab", Some("2")), ("shift-tab", Some("1"))],
                "| 1 |",
            ),
            (
                "mdlp-cell-0-2",
                "",
                [("x", Some("x")), ("enter", None)],
                "| 1 |   | x |",
            ),
        ] {
            let mut desk = open_in(note, &format!("{cell}.md"), cx, Desk::settle).await;
            desk.press_field(cell);
            assert_eq!(desk.see().field.unwrap().0, initial, "{cell}");
            for (key, field) in steps {
                desk.one_key(key);
                assert_eq!(
                    desk.look().field.as_ref().map(|(text, _)| text.as_str()),
                    field,
                    "{cell} {key}"
                );
            }
            assert_eq!(desk.see().text, note.replace("| 1 |", row), "{cell}");
            desk.cx.update(|window, _| window.remove_window());
        }
    }

    #[gpui::test]
    async fn typing_in_an_added_row_or_column(cx: &mut TestAppContext) {
        init(false, cx);
        let note = NOTE
            .replace("Here is the cursor.", "Force $F = 6$ here.")
            .replace("| 1 | 2 |", "| 1 | $2$ |");
        for (from, old_cell) in [("note", "4"), ("formula", "4"), ("written cell", "4α")] {
            for control in ["mdlp-add-row", "mdlp-add-column"] {
                let case = format!("{from}-{control}");
                let mut desk = open_in(&note, &format!("{case}.md"), cx, Desk::settle).await;
                if from == "formula" {
                    let formula = note.find('6').unwrap();
                    desk.select(&[formula..formula]);
                    desk.press_field("mdlp-cell-0-1");
                    desk.editor.update(&mut desk.cx, |editor, cx| {
                        let buffer = editor.buffer().read(cx).as_singleton().unwrap();
                        buffer.update(cx, |buffer, _| buffer.set_sync_parse_timeout(None));
                    });
                } else if from == "written cell" {
                    desk.press_field("mdlp-cell-1-1");
                    desk.cx.simulate_input("α");
                }
                desk.press_field(control);
                assert_eq!(desk.see().field.unwrap().0, "", "{case}");
                desk.one_key("z");
                let wanted = if control == "mdlp-add-row" {
                    desk.one_key("tab");
                    desk.one_key("w");
                    note.replace("| 3 | 4 |", &format!("| 3 | {old_cell} |\n| z | w |"))
                } else {
                    note.replace("| a | b |", "| a | b | z |")
                        .replace("| --- | --- |", "| --- | --- | --- |")
                        .replace("| 1 | $2$ |", "| 1 | $2$ |   |")
                        .replace("| 3 | 4 |", &format!("| 3 | {old_cell} |   |"))
                };
                assert_eq!(desk.look().text, wanted, "{case}");
                desk.cx.update(|window, _| window.remove_window());
            }
        }
    }
}

/// An input method can finish by removing just the mark, without replacing
/// the text. A save also has to see the last spelling, even before a blur.
#[gpui::test]
async fn the_last_marked_letter_agrees_with_the_file(cx: &mut TestAppContext) {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum End {
        Unmark,
        Save,
        Escape,
        ClickAway,
    }
    init(false, cx);
    let mut faults = vec![];
    let mut desk = open_note(NOTE, cx, Desk::settle).await;
    for (selector, marked, expected) in [
        ("mdlp-cell-0-0", "1é", NOTE.replace("| 1 |", "| 1é |")),
        (
            "mdlp-property-field-0",
            "Rodsé",
            NOTE.replace("Rods", "Rodsé"),
        ),
        (
            "mdlp-add-property",
            "é",
            NOTE.replace("Rods\n", "Rods\né: \n"),
        ),
    ] {
        for end in [End::Unmark, End::Save, End::Escape, End::ClickAway] {
            desk.reset_field_note(NOTE);
            let at = on_words("Here", &mut desk);
            desk.press_field(selector);
            let input = desk.focused_input().unwrap();
            input.update_in(&mut desk.cx, |editor, window, cx| {
                editor.replace_and_mark_text_in_range(None, "é", None, window, cx);
            });
            let composing = desk.see();
            assert_eq!(composing.text, NOTE);
            assert_eq!(composing.field.unwrap().0, marked);
            match end {
                End::Unmark => input.update_in(&mut desk.cx, |editor, window, cx| {
                    editor.unmark_text(window, cx)
                }),
                End::Save => desk.one_key("ctrl-s"),
                End::Escape => desk.one_key("escape"),
                End::ClickAway => desk.cx.simulate_click(at, Default::default()),
            };
            let wanted = if end == End::Escape { NOTE } else { &expected };
            let after = desk.see();
            if after.text.replace(": \n", ":\n") != wanted.replace(": \n", ":\n")
                || after
                    .field
                    .as_ref()
                    .is_some_and(|(text, _)| text != marked || end == End::Escape)
            {
                faults.push(format!(
                    "{selector} {end:?} field {:?}, note {:?}",
                    after.field, after.text
                ));
            }
            if end != End::Save {
                desk.one_key("ctrl-s");
            }
            desk.settle(1800);
            let saved = file(&desk.fs).await;
            if saved != wanted.replace(": \n", ":\n") {
                faults.push(format!("{selector} {end:?} file {saved:?}"));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
