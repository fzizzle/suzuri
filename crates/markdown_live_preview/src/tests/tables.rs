//! A table selection belongs to the text that was selected, even between drawings.

use super::note_files::Vault;
use super::*;
use editor::{
    actions::{Backspace, Copy, ExpandAllDiffHunks},
    display_map::DisplayRow,
};
use gpui::Pixels;

const NOTE: &str = "top\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n| 5 | 6 |\n\nend\n";
const WITHOUT_SECOND: &str = "top\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n| 5 | 6 |\n\nend\n";

#[derive(Clone, Copy, Debug)]
enum Selected {
    Cells,
    Row,
    DeletedRow,
}

use Selected::*;

async fn select(cx: &mut TestAppContext, selected: Selected, cursor: &str) -> EditorTestContext {
    cx.update(|cx| cx.set_global(db::AppDatabase::test_new()));
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&NOTE.replace(cursor, &format!("{cursor}ˇ")));
    cx.run_until_parked();
    let center =
        |cx: &mut EditorTestContext, name| cx.debug_bounds(name).expect("on the page").center();
    let expected = match selected {
        Cells => {
            let from = center(&mut cx, "mdlp-cell-0-0");
            let to = center(&mut cx, "mdlp-cell-1-1");
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            "1\t2\n3\t4"
        }
        Row | DeletedRow => {
            let at = center(&mut cx, "mdlp-row-handle-1");
            cx.simulate_click(at, Modifiers::none());
            "3\t4"
        }
    };
    cx.dispatch_action(Copy);
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some(expected)
    );
    if matches!(selected, DeletedRow) {
        cx.dispatch_action(Backspace);
        assert_eq!(cx.buffer_text(), WITHOUT_SECOND);
    }
    cx
}

#[gpui::test]
async fn a_selection_changes_only_itself(cx: &mut TestAppContext) {
    let mut cx = select(cx, Row, "top").await;
    // The other view deletes the first row. The third is now where the mark was.
    let first = "| 1 | 2 |\n";
    let at = NOTE.find(first).expect("first row");
    cx.update_buffer(|buffer, cx| buffer.edit([(at..at + first.len(), "")], None, cx));
    cx.run_until_parked();
    cx.dispatch_action(Backspace);
    assert_eq!(cx.buffer_text(), NOTE.replace(first, ""));
}

#[gpui::test]
async fn a_gap_in_the_drawing_gives_no_key_away(cx: &mut TestAppContext) {
    let mut wrong = Vec::new();
    let empty = NOTE.replace("| 1 | 2 |\n| 3 | 4 |", "|  |  |\n|  |  |");
    let typed = empty.replacen("|  |", "| x |", 1);
    let longer = NOTE.replace("| 5 | 6 |", "| 5 | 6 |\n| 7 | 8 |");
    let source = NOTE.replace("| a |", "| ax |");
    let erased = NOTE.replace("| a |", "|  |");
    for (selected, stage, letter, backspace) in [
        (Cells, "drawing", typed.as_str(), empty.as_str()),
        (Row, "drawing", NOTE, WITHOUT_SECOND),
        (Cells, "outside edit", &longer, &longer),
        (Row, "outside edit", &longer, &longer),
        (Cells, "just cleared", &typed, &empty),
        (Cells, "source", &source, &erased),
        (Row, "source", &source, &erased),
    ] {
        for (key, expected) in [("x", letter), ("backspace", backspace)] {
            let mut cx = select(cx, selected, if stage == "drawing" { "top" } else { "| a" }).await;
            if stage == "just cleared" {
                // Clearing leaves the cells selected. Draw before the background parse.
                cx.update_buffer(|buffer, _| buffer.set_sync_parse_timeout(None));
                cx.cx
                    .update(|window, cx| window.dispatch_action(Backspace.boxed_clone(), cx));
                assert_eq!(cx.buffer_text(), empty);
            }
            cx.update_editor(|editor, _, cx| {
                if stage == "drawing" {
                    // apply_decorations takes the blocks out while it draws their replacements.
                    editor
                        .addon_mut::<LivePreviewAddon>()
                        .expect("a note")
                        .applied_blocks
                        .clear();
                    return;
                }
                if stage == "outside edit" {
                    // Another view adds a row. A pass at the cursor can still draw the
                    // previous marks before either the edit or the new parse is reported.
                    let at = NOTE.find("\n\nend").expect("end of table");
                    editor.buffer().update(cx, |buffer, cx| {
                        buffer.edit(
                            [(MultiBufferOffset(at)..MultiBufferOffset(at), "\n| 7 | 8 |")],
                            None,
                            cx,
                        );
                    });
                }
                // Show source with the cursor already there, so no cursor motion ends the selection.
                let addon = editor.addon_mut::<LivePreviewAddon>().expect("a note");
                addon.source_revealed =
                    Some(addon.applied_blocks.first().expect("table").range.clone());
                apply_decorations(editor, cx);
                assert!(
                    editor
                        .addon::<LivePreviewAddon>()
                        .expect("a note")
                        .applied_blocks
                        .is_empty()
                );
            });
            if key == "x" {
                cx.simulate_input("x");
            } else {
                cx.dispatch_action(Backspace);
            }
            let actual = cx.buffer_text();
            if actual != expected {
                wrong.push(format!(
                    "{selected:?}, {stage}, {key}: {actual:?}, expected {expected:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
async fn without_marks_the_cursor_has_the_keys(cx: &mut TestAppContext) {
    let mut wrong = Vec::new();
    for selected in [Cells, Row, DeletedRow] {
        for diff in [false, true] {
            let mut cx = select(cx, selected, "top").await;
            let note = if matches!(selected, DeletedRow) {
                WITHOUT_SECOND
            } else {
                NOTE
            };
            if diff {
                cx.set_head_text(&note.replace("end", "old end"));
                cx.dispatch_action(ExpandAllDiffHunks);
                assert!(cx.display_text().contains("old end"));
            } else {
                cx.dispatch_action(ToggleLivePreview);
            }
            assert!(cx.display_text().contains("| a | b |"));
            cx.simulate_input("x");
            let actual = cx.buffer_snapshot().text();
            let expected = if matches!(selected, DeletedRow) {
                note.replace("\nend", "x\nend")
            } else {
                note.replace("top", "topx")
            };
            if actual != expected {
                wrong.push(format!("{selected:?}, diff {diff}: {actual:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What the page drew: each row of the note's own text, and each cell of a table, which has no
/// words of its own here.
pub(super) struct Drawn {
    pub words: String,
    pub top: Pixels,
    pub bottom: Pixels,
    pub kind: DrawnKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum DrawnKind {
    Line,
    /// By row and column. The first row is the header.
    Cell(usize, usize),
}

macro_rules! row {
    ($row:literal) => {
        row!($row 0 1 2 3 4 5 6 7)
    };
    ($row:literal $($column:literal)*) => {
        [$(concat!("mdlp-cell-", $row, "-", $column)),*]
    };
}

/// The selector of each cell, by row and column. The first row is the header.
pub(super) const CELLS: [[&str; 8]; 10] = [
    row!("h"),
    row!("0"),
    row!("1"),
    row!("2"),
    row!("3"),
    row!("4"),
    row!("5"),
    row!("6"),
    row!("7"),
    row!("8"),
];

/// Of a table, the cells in `CELLS` are looked for.
pub(super) fn drawn(vault: &mut Vault) -> Vec<Drawn> {
    let mut drawn = vault.editor.read_with(vault.cx, |editor, _| {
        let text = editor.drawn_text().expect("the note was drawn");
        let rows = text.visible_rows();
        let rows = (rows.start.0..rows.end.0).map(DisplayRow);
        let rows = rows.filter(|row| !text.snapshot().is_block_line(*row));
        rows.map(|row| {
            let height = text.height_of_row(row);
            Drawn {
                words: text.snapshot().line(row),
                top: height.start,
                bottom: height.end,
                kind: DrawnKind::Line,
            }
        })
        .collect::<Vec<_>>()
    });
    for (row, selectors) in CELLS.iter().enumerate() {
        for (column, selector) in selectors.iter().enumerate() {
            drawn.extend(vault.cx.debug_bounds(selector).map(|bounds| Drawn {
                words: String::new(),
                top: bounds.top(),
                bottom: bounds.bottom(),
                kind: DrawnKind::Cell(row, column),
            }));
        }
    }
    drawn
}

mod undo;
