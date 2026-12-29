//! What each selection lets a command replace, and what travels through the clipboard.
use super::*;
use editor::actions::{Copy, Cut, Delete, MoveToEnd, Paste, SelectAll, SelectLeft, Undo};

const NOTE: &str = "top\n\n| a | b |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |\n\nend\n";
const CELLS: &str = "3\t4";
const SHEET: &str = "5\t6\r\n7\t8\r\n";
const WEB: &str = "x|y\tz\n\tw\n";
const BAR: &str = "a|b";

#[derive(Clone, Copy, Debug)]
enum Selection {
    Letters,
    Cell,
    Rectangle,
    Grid,
    Row,
    Column,
    Table,
    Prose,
    Across,
}

use Selection::*;

struct Case {
    selection: Selection,
    copied: &'static str,
    erased: &'static str,
    typed: &'static str,
    word: &'static str,
    cells: &'static str,
    sheet: &'static str,
    web: &'static str,
    bar: &'static str,
}

const CASES: &[Case] = &[
    Case {
        selection: Letters,
        copied: "2",
        erased: "top\n\n| a | b |\n| --- | --- |\n| 1 | x\\|y |\n| 3 | 4 |\n\nend\n",
        typed: "top\n\n| a | b |\n| --- | --- |\n| 1q | x\\|y |\n| 3 | 4 |\n\nend\n",
        word: "top\n\n| a | b |\n| --- | --- |\n| 1red | x\\|y |\n| 3 | 4 |\n\nend\n",
        cells: "top\n\n| a | b |\n| --- | --- |\n| 13\t4 | x\\|y |\n| 3 | 4 |\n\nend\n",
        sheet: "top\n\n| a | b |\n| --- | --- |\n| 15\t6 7\t8 | x\\|y |\n| 3 | 4 |\n\nend\n",
        web: "top\n\n| a | b |\n| --- | --- |\n| 1x\\|y\tz \tw | x\\|y |\n| 3 | 4 |\n\nend\n",
        bar: "top\n\n| a | b |\n| --- | --- |\n| 1a\\|b | x\\|y |\n| 3 | 4 |\n\nend\n",
    },
    Case {
        selection: Cell,
        copied: "12",
        erased: "top\n\n| a | b |\n| --- | --- |\n|  | x\\|y |\n| 3 | 4 |\n\nend\n",
        typed: "top\n\n| a | b |\n| --- | --- |\n| q | x\\|y |\n| 3 | 4 |\n\nend\n",
        word: "top\n\n| a | b |\n| --- | --- |\n| red | x\\|y |\n| 3 | 4 |\n\nend\n",
        cells: "top\n\n| a | b |\n| --- | --- |\n| 3\t4 | x\\|y |\n| 3 | 4 |\n\nend\n",
        sheet: "top\n\n| a | b |\n| --- | --- |\n| 5\t6 7\t8 | x\\|y |\n| 3 | 4 |\n\nend\n",
        web: "top\n\n| a | b |\n| --- | --- |\n| x\\|y\tz \tw | x\\|y |\n| 3 | 4 |\n\nend\n",
        bar: "top\n\n| a | b |\n| --- | --- |\n| a\\|b | x\\|y |\n| 3 | 4 |\n\nend\n",
    },
    Case {
        selection: Rectangle,
        copied: "12\tx|y\n3\t4",
        erased: "top\n\n| a | b |\n| --- | --- |\n|  |  |\n|  |  |\n\nend\n",
        typed: "top\n\n| a | b |\n| --- | --- |\n| q |  |\n|  |  |\n\nend\n",
        word: "top\n\n| a | b |\n| --- | --- |\n| red |  |\n|  |  |\n\nend\n",
        cells: "top\n\n| a | b |\n| --- | --- |\n| 3 | 4 |\n| 3 | 4 |\n\nend\n",
        sheet: "top\n\n| a | b |\n| --- | --- |\n| 5 | 6 |\n| 7 | 8 |\n\nend\n",
        web: "top\n\n| a | b |\n| --- | --- |\n| x\\|y | z |\n|  | w |\n\nend\n",
        bar: "top\n\n| a | b |\n| --- | --- |\n| a\\|b |  |\n|  |  |\n\nend\n",
    },
    Case {
        selection: Grid,
        copied: "a\tb\n12\tx|y\n3\t4",
        erased: "top\n\n|  |  |\n| --- | --- |\n|  |  |\n|  |  |\n\nend\n",
        typed: "top\n\n| q |  |\n| --- | --- |\n|  |  |\n|  |  |\n\nend\n",
        word: "top\n\n| red |  |\n| --- | --- |\n|  |  |\n|  |  |\n\nend\n",
        cells: "top\n\n| 3 | 4 |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |\n\nend\n",
        sheet: "top\n\n| 5 | 6 |\n| --- | --- |\n| 7 | 8 |\n| 3 | 4 |\n\nend\n",
        web: "top\n\n| x\\|y | z |\n| --- | --- |\n|  | w |\n| 3 | 4 |\n\nend\n",
        bar: "top\n\n| a\\|b |  |\n| --- | --- |\n|  |  |\n|  |  |\n\nend\n",
    },
    Case {
        selection: Row,
        copied: "12\tx|y",
        erased: "top\n\n| a | b |\n| --- | --- |\n| 3 | 4 |\n\nend\n",
        typed: NOTE,
        word: NOTE,
        cells: NOTE,
        sheet: NOTE,
        web: NOTE,
        bar: NOTE,
    },
    Case {
        selection: Column,
        copied: "b\nx|y\n4",
        erased: "top\n\n| a |\n| --- |\n| 12 |\n| 3 |\n\nend\n",
        typed: NOTE,
        word: NOTE,
        cells: NOTE,
        sheet: NOTE,
        web: NOTE,
        bar: NOTE,
    },
    Case {
        selection: Table,
        copied: "| a | b |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |",
        erased: "top\n\n\n\nend\n",
        typed: "top\n\nq\n\nend\n",
        word: "top\n\nred\n\nend\n",
        cells: "top\n\n3\t4\n\nend\n",
        sheet: "top\n\n5\t6\n7\t8\n\n\nend\n",
        web: "top\n\nx|y\tz\n\tw\n\n\nend\n",
        bar: "top\n\na|b\n\nend\n",
    },
    Case {
        selection: Prose,
        copied: "op",
        erased: "t\n\n| a | b |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |\n\nend\n",
        typed: "tq\n\n| a | b |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |\n\nend\n",
        word: "tred\n\n| a | b |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |\n\nend\n",
        cells: "t3\t4\n\n| a | b |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |\n\nend\n",
        sheet: "t5\t6\n7\t8\n\n\n| a | b |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |\n\nend\n",
        web: "tx|y\tz\n\tw\n\n\n| a | b |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |\n\nend\n",
        bar: "ta|b\n\n| a | b |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |\n\nend\n",
    },
    Case {
        selection: Across,
        copied: "op\n\n| a | b |\n| --- | --- |\n| 12 | x\\|y |\n| 3 | 4 |\n\ne",
        erased: "tnd\n",
        typed: "tqnd\n",
        word: "trednd\n",
        cells: "t3\t4nd\n",
        sheet: "t5\t6\n7\t8\nnd\n",
        web: "tx|y\tz\n\tw\nnd\n",
        bar: "ta|bnd\n",
    },
];

// Share the compiled grammars. Every row gets a new note, window and history.
struct Notes {
    registry: Arc<LanguageRegistry>,
    markdown: Arc<Language>,
}

impl Notes {
    fn new(cx: &mut TestAppContext) -> Self {
        init_test(cx);
        let registry = Arc::new(LanguageRegistry::test(cx.executor()));
        let markdown = language::markdown_lang();
        registry.add(markdown.clone());
        registry.add(markdown_inline_lang());
        Self { registry, markdown }
    }

    async fn open(&self, cx: &mut TestAppContext, note: &str) -> EditorTestContext {
        cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
        let project = Project::test(project::FakeFs::new(cx.executor()), [], cx).await;
        let editor = cx.add_window(|window, cx| {
            let buffer = cx.new(|cx| {
                let mut buffer = Buffer::local(note, cx);
                buffer.set_language_registry(self.registry.clone());
                buffer.set_language(Some(self.markdown.clone()), cx);
                buffer
            });
            let editor = Editor::for_buffer(buffer, Some(project), window, cx);
            window.focus(&editor.focus_handle(cx), cx);
            editor
        });
        cx.run_until_parked();
        EditorTestContext::for_editor(editor, cx).await
    }
}

fn click(cx: &mut EditorTestContext, handle: &'static str) {
    let at = cx.debug_bounds(handle).expect(handle).center();
    cx.simulate_click(at, Modifiers::none());
}

fn select(cx: &mut EditorTestContext, selection: Selection) {
    match selection {
        Letters | Cell => {
            click(cx, "mdlp-cell-0-0");
            if matches!(selection, Letters) {
                cx.dispatch_action(MoveToEnd);
                cx.dispatch_action(SelectLeft);
            } else {
                cx.dispatch_action(SelectAll);
            }
        }
        Rectangle | Grid => {
            let first = if matches!(selection, Grid) {
                "mdlp-cell-h-0"
            } else {
                "mdlp-cell-0-0"
            };
            let from = cx.debug_bounds(first).unwrap().center();
            let to = cx.debug_bounds("mdlp-cell-1-1").unwrap().center();
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        }
        Row => click(cx, "mdlp-row-handle-0"),
        Column => click(cx, "mdlp-column-handle-1"),
        Table => {
            cx.set_selections_state(&NOTE.replace("| a", "«| a").replace("4 |", "4 |ˇ»"));
        }
        Prose => {
            cx.set_selections_state(&NOTE.replace("top", "t«opˇ»"));
        }
        Across => {
            cx.set_selections_state(&NOTE.replace("top", "t«op").replace("end", "eˇ»nd"));
        }
    }
    cx.run_until_parked();
}

fn clipboard(cx: &gpui::VisualTestContext) -> Option<String> {
    cx.read_from_clipboard()?.text()
}

#[derive(Clone, Copy, Debug)]
enum Key {
    Cut,
    Copy,
    Paste,
    Delete,
    Type,
}

#[gpui::test]
async fn a_selection_changes_only_itself(cx: &mut TestAppContext) {
    let notes = Notes::new(cx);
    let mut wrong = Vec::new();
    for case in CASES {
        let selection = case.selection;
        for (key, text, after, copied) in [
            (Key::Cut, "red", case.erased, case.copied),
            (Key::Copy, "red", NOTE, case.copied),
            (Key::Delete, "red", case.erased, "red"),
            (Key::Type, "red", case.typed, "red"),
            (Key::Paste, "red", case.word, "red"),
            (Key::Paste, CELLS, case.cells, CELLS),
            (Key::Paste, SHEET, case.sheet, SHEET),
            (Key::Paste, WEB, case.web, WEB),
            (Key::Paste, BAR, case.bar, BAR),
        ] {
            let mut cx = notes.open(cx, NOTE).await;
            if text == CELLS {
                click(&mut cx, "mdlp-row-handle-1");
                cx.dispatch_action(Copy);
                assert_eq!(clipboard(&cx).as_deref(), Some(CELLS));
                click(&mut cx, "mdlp-row-handle-1");
            } else {
                cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
            }
            select(&mut cx, selection);
            match key {
                Key::Cut => cx.dispatch_action(Cut),
                Key::Copy => cx.dispatch_action(Copy),
                Key::Paste => cx.dispatch_action(Paste),
                Key::Delete => cx.dispatch_action(Delete),
                Key::Type => cx.simulate_input("q"),
            }
            let actual = cx.buffer_text();
            let found = clipboard(&cx);
            cx.dispatch_action(Undo);
            let undone = cx.buffer_text();
            if actual != after || found.as_deref() != Some(copied) || undone != NOTE {
                wrong.push(format!("{selection:?} / {key:?} / {text:?}: {actual:?} expected {after:?}, clipboard {found:?} expected {copied:?}, undo {undone:?}"));
            }
            cx.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn a_spreadsheet_needs_a_cell_to_start_in(cx: &mut TestAppContext) {
    use super::{
        beside::note_text,
        column::open,
        table_keys::{act, click},
    };

    let mut vault = open(cx, NOTE).await;
    vault
        .cx
        .write_to_clipboard(ClipboardItem::new_string(SHEET.into()));
    click(&mut vault, "mdlp-column-handle-1");
    act(&mut vault, Paste);
    assert_eq!(note_text(&mut vault), NOTE);
    let notices = vault.workspace.read_with(vault.cx, |workspace, _| {
        workspace.notification_views().len()
    });

    click(&mut vault, "mdlp-cell-0-0");
    act(&mut vault, Paste);
    assert_eq!(notices, 1);
    assert_eq!(
        note_text(&mut vault),
        "top\n\n| a | b |\n| --- | --- |\n| 5 | 6 |\n| 7 | 8 |\n\nend\n"
    );
    assert_eq!(clipboard(vault.cx).as_deref(), Some(SHEET));
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), NOTE);
}

/// In an open cell, lines whose tabs all come first are words; a tab after a word is a cell.
#[gpui::test]
async fn lines_of_indented_words_and_of_cells_in_a_cell(cx: &mut TestAppContext) {
    use super::{
        beside::note_text,
        column::open,
        table_keys::{act, click},
    };

    const WIDE: &str =
        "top\n\n| a | b | c |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n| 4 | 5 | 6 |\n\nend\n";
    let rows = |first: &str, second: &str| {
        WIDE.replace("| 1 | 2 | 3 |", first)
            .replace("| 4 | 5 | 6 |", second)
    };
    for (text, expected) in [
        (
            "\tfoo\n\tbar",
            rows("| 1\tfoo \tbar | 2 | 3 |", "| 4 | 5 | 6 |"),
        ),
        ("\tA\n\tB", rows("| 1\tA \tB | 2 | 3 |", "| 4 | 5 | 6 |")),
        ("a\tb\nc\td", rows("| a | b | 3 |", "| c | d | 6 |")),
        ("a\tb\n\tc", rows("| a | b | 3 |", "|  | c | 6 |")),
        ("\tA\tB\n\tC\tD", rows("|  | A | B |", "|  | C | D |")),
    ] {
        let mut vault = open(cx, WIDE).await;
        vault
            .cx
            .write_to_clipboard(ClipboardItem::new_string(text.into()));
        click(&mut vault, "mdlp-cell-0-0");
        act(&mut vault, MoveToEnd);
        act(&mut vault, Paste);
        assert_eq!(note_text(&mut vault), expected, "{text:?}");
    }
}

/// A table can grow. The next block can contain bars of its own.
#[gpui::test]
async fn pasting_at_the_edge(cx: &mut TestAppContext) {
    let notes = Notes::new(cx);
    for below in [
        "## Oils | Water",
        "> Heat | capacity",
        "- [ ] Read A | B",
        "1. See A | B",
    ] {
        let before = format!("top\n\n| a | b |\n| - | - |\n| 1 | 2 |\n| 3 | 4 |\n{below}\n");
        let after = format!(
            "top\n\n| a | b |   |\n| --- | --- | --- |\n| 1 | 2 |   |\n| 3 | 1 | 2 |\n|   | 3 | 4 |\n{below}\n"
        );
        let mut cx = notes.open(cx, &before).await;
        select(&mut cx, Rectangle);
        cx.dispatch_action(Copy);
        click(&mut cx, "mdlp-cell-1-1");
        cx.dispatch_action(Paste);
        assert_eq!(cx.buffer_text(), after);
        assert_eq!(clipboard(&cx).as_deref(), Some("1\t2\n3\t4"));
        cx.dispatch_action(Undo);
        assert_eq!(cx.buffer_text(), before);
        cx.cx.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
async fn an_edit_from_elsewhere_between_copy_and_paste(cx: &mut TestAppContext) {
    let notes = Notes::new(cx);
    const BEFORE: &str =
        "top\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n| 5 | 6 |\n\nend\n";
    const CHANGED: &str =
        "top\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n| new | 4 |\n| 5 | 6 |\n\nend\n";
    const SHIFTED: &str = "top\n\n| a | b |\n| --- | --- |\n| 3 | 4 |\n| 5 | 6 |\n\nend\n";
    let mut wrong = Vec::new();
    for (selected, after, copied) in [
        (Row, SHIFTED, "3\t4"),
        (Rectangle, CHANGED, "1\t2\n3\t4"),
        (Cell, CHANGED, "1\t2\n3\t4"),
    ] {
        let mut cx = notes.open(cx, BEFORE).await;
        if matches!(selected, Row) {
            click(&mut cx, "mdlp-row-handle-1");
        } else {
            select(&mut cx, Rectangle);
        }
        cx.dispatch_action(Copy);
        if matches!(selected, Cell) {
            click(&mut cx, "mdlp-cell-1-0");
        }
        let (from, to) = if matches!(selected, Row) {
            ("| 1 | 2 |\n", "")
        } else {
            ("3", "new")
        };
        cx.update_editor(|editor, window, cx| {
            let at = MultiBufferOffset(BEFORE.find(from).unwrap());
            editor.buffer().update(cx, |buffer, cx| {
                buffer.edit([(at..at + from.len(), to)], None, cx);
            });
            // A paste in the same turn, before the field hears of the edit.
            if matches!(selected, Cell) {
                assert!(copied_cells::paste_at_open_cell(editor, window, cx));
            }
        });
        cx.run_until_parked();
        match selected {
            Row => cx.dispatch_action(editor::actions::Backspace),
            Rectangle => cx.dispatch_action(Paste),
            _ => {}
        }
        let actual = cx.buffer_text();
        assert_eq!(clipboard(&cx).as_deref(), Some(copied));
        cx.dispatch_action(Undo);
        // Only the note can undo somebody else's edit.
        let undone = if matches!(selected, Cell) {
            CHANGED
        } else {
            BEFORE
        };
        if actual != after || cx.buffer_text() != undone {
            wrong.push(format!(
                "{selected:?} wrote {actual:?}, expected {after:?}, undo {:?}",
                cx.buffer_text()
            ));
        }
        cx.cx.update(|window, _| window.remove_window());
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
