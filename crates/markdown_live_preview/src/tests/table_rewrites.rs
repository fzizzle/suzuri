//! What a change of a table leaves in the note.

use super::drawing_faults::{cell_blocks, formulas, show};
use super::*;
use rand::{Rng as _, rngs::StdRng};

const CELLS: [&str; 34] = [
    "a",
    "$5",
    "10$",
    "€3",
    "US$",
    "10 US$",
    "costs $5",
    "about 7$",
    "$1,200",
    "$1.2k",
    "$5 each",
    "$|x|$",
    "$P(A|B)$",
    "$P(A | B)$",
    r"$\{x | x > 0\}$",
    r"\(|x|\)",
    r"$a \| b$",
    r"`a\|b`",
    r"[[a\|b]]",
    r"\$5",
    "$x$",
    "$5$",
    "$$|x|$$",
    "**b**",
    r"x \| y",
    "$2 | n$",
    "$5 (10$)",
    "-$5",
    "$5-$6",
    "$5/month",
    "5 $",
    "~$5",
    "$|0\\rangle$",
    "$",
];

fn written_cells(row: &str, columns: usize) -> Vec<&str> {
    split_table_row_text(row, columns)
        .0
        .into_iter()
        .map(|range| row[range].trim())
        .collect()
}

#[test]
fn every_cell_is_read_as_it_is_written() {
    let mut wrong = Vec::new();
    for first in CELLS {
        for second in CELLS {
            for cells in [
                vec![first, second],
                vec![first, "a", second],
                vec!["a", first, second],
            ] {
                for columns in cells.len()..5 {
                    let row = format!("| {} |", cells.join(" | "));
                    if written_cells(&row, columns) != cells {
                        wrong.push(format!("{columns}: {row}"));
                    }
                }
            }
            // Without spaces a dollar alone is not clear.
            if [first, second].contains(&"$") {
                continue;
            }
            let row = format!("|{first}|{second}|");
            if written_cells(&row, 2) != [first, second] {
                wrong.push(row);
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} rows: {:#?}",
        wrong.len(),
        &wrong[..wrong.len().min(20)]
    );
}

#[test]
fn a_long_row_keeps_its_formulas() {
    for row in [
        "| $|x|$ | b | c |",
        "| b | $P(A | B)$ | $|x|$ |",
        "| $5 | $|x|$ | 7 |",
    ] {
        assert_eq!(written_cells(row, 2).len(), 3, "{row}");
    }
    assert_eq!(written_cells("| $5 | 10$ | yes |", 2), ["$5 | 10$", "yes"]);
}

fn change_table(cx: &mut EditorTestContext, change: TableStructuralChange) {
    cx.update_editor(|editor, _, cx| {
        let table = extract_markers(editor, cx)
            .expect("markers")
            .blocks
            .iter()
            .find(|block| matches!(block.kind, BlockRenderKind::Table(_)))
            .expect("table")
            .range
            .clone();
        apply_table_structural_change(editor, &table, change, cx);
    });
    cx.executor().run_until_parked();
}

/// Changes tables of made-up cells, and lists of cells in the same way.
#[gpui::test(iterations = 3)]
async fn a_change_moves_whole_cells_and_leaves_the_rest(
    cx: &mut TestAppContext,
    mut random: StdRng,
) {
    let mut cx = markdown_test_context(cx).await;
    for _ in 0..20 {
        let columns = random.random_range(2..5);
        let mut rows = Vec::new();
        for _ in 0..random.random_range(2..6) {
            let cells = random.random_range(1..=columns);
            let cells = (0..cells).map(|_| CELLS[random.random_range(0..CELLS.len())]);
            rows.push(cells.map(str::to_string).collect::<Vec<_>>());
        }
        let header = (0..columns)
            .map(|column| format!("h{column}"))
            .collect::<Vec<_>>();
        let (before, edge, after) = [
            ("Top $5 | x\n\n", "", "\n\nEnd | $5\n"),
            ("- item\n\n", "  ", "\n\n- next\n"),
            ("1. item\n   - inner\n\n", "     ", "\n   - next\n"),
        ][random.random_range(0..3)];
        let line = |cells: &[String]| {
            let cells = cells.iter().map(|cell| {
                if cell.is_empty() {
                    "  |".to_string()
                } else {
                    format!(" {cell} |")
                }
            });
            format!(
                "{edge}|{}",
                cells
                    .map(|cell| if cell == "  |" { "   |".into() } else { cell })
                    .collect::<String>()
            )
        };
        let note = |header: &[String], rows: &[Vec<String>]| {
            let marks = vec!["---".to_string(); header.len()];
            let lines = [line(header), line(&marks)]
                .into_iter()
                .chain(rows.iter().map(|row| line(row)));
            format!("{before}{}{after}", lines.collect::<Vec<_>>().join("\n"))
        };
        cx.set_state(&format!("ˇ{}", note(&header, &rows)));
        cx.executor().run_until_parked();

        let (from, to) = (
            random.random_range(0..rows.len()),
            random.random_range(0..rows.len()),
        );
        let (left, right) = (
            random.random_range(0..columns),
            random.random_range(0..columns),
        );
        let change = match random.random_range(0..10) {
            0 => TableStructuralChange::AddColumn,
            1 => TableStructuralChange::AddRow,
            2 => TableStructuralChange::MoveRow { from, to },
            3 => TableStructuralChange::MoveColumn {
                from: left,
                to: right,
            },
            4 => TableStructuralChange::DeleteRow(from),
            5 => TableStructuralChange::DeleteColumn(left),
            6 => TableStructuralChange::InsertRow(from),
            7 => TableStructuralChange::InsertColumn(left),
            8 => TableStructuralChange::Grow {
                rows: from + to,
                columns: left + right,
            },
            _ => TableStructuralChange::Normalize,
        };
        let old = note(&header, &rows);
        let mut grid = vec![header];
        grid.append(&mut rows);
        grid.iter_mut()
            .for_each(|row| row.resize(columns, String::new()));
        match change {
            TableStructuralChange::AddColumn => {
                grid.iter_mut().for_each(|row| row.push(String::new()))
            }
            TableStructuralChange::AddRow => grid.push(vec![String::new(); columns]),
            TableStructuralChange::MoveRow { from, to } => {
                let row = grid.remove(from + 1);
                grid.insert(to + 1, row);
            }
            TableStructuralChange::MoveColumn { from, to } => grid.iter_mut().for_each(|row| {
                let cell = row.remove(from);
                row.insert(to, cell);
            }),
            TableStructuralChange::DeleteRow(row) => {
                grid.remove(row + 1);
            }
            TableStructuralChange::DeleteColumn(column) => grid.iter_mut().for_each(|row| {
                row.remove(column);
            }),
            TableStructuralChange::InsertRow(row) => {
                grid.insert(row + 1, vec![String::new(); columns]);
            }
            TableStructuralChange::InsertColumn(column) => grid.iter_mut().for_each(|row| {
                row.insert(column, String::new());
            }),
            TableStructuralChange::Grow { rows, columns } => {
                let columns = columns.max(grid[0].len());
                grid.resize(grid.len().max(rows + 1), Vec::new());
                grid.iter_mut()
                    .for_each(|row| row.resize(columns, String::new()));
            }
            TableStructuralChange::Normalize => {}
        }
        change_table(&mut cx, change);
        assert_eq!(cx.buffer_text(), note(&grid[0], &grid[1..]), "{old}");
    }
}

#[gpui::test]
async fn a_table_in_the_line_of_a_list_mark_keeps_the_mark(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show(
        "- | a | b |\n  | --- | --- |\n  | 1 | $|x|$ |\n- next",
        &mut cx,
    );
    assert_eq!(cell_blocks(&mut cx).len(), 3);
    change_table(
        &mut cx,
        TableStructuralChange::MoveColumn { from: 0, to: 1 },
    );
    let text = cx.buffer_text();
    assert!(
        text.contains("- | b | a |\n  | --- | --- |\n  | $|x|$ | 1 |\n- next"),
        "{text}"
    );
}

#[gpui::test]
async fn a_tag_alone_in_a_cell_is_not_shown_as_words(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for cell in [
        "<br>",
        "<img src=\"a.png\">",
        "<!-- later -->",
        "<div>x</div>",
        "1<br><br>$a$",
    ] {
        show(
            &format!("| x | y |\n| --- | --- |\n| x | {cell} |"),
            &mut cx,
        );
        let shown = cell_blocks(&mut cx);
        assert!(
            shown.iter().all(|(source, _)| !source.contains('\\')),
            "{cell}: {shown:?}"
        );
    }
    for (cell, block) in [
        ("[n](https://example.com)", "Link"),
        ("**bold** word", "Strong"),
        ("`code`", "Code"),
        ("![p](p.png)", "Image"),
        ("![[p.png]]", ""),
        ("[[Note|words]]", "Link"),
        ("~~old~~", "Strikethrough"),
    ] {
        show(
            &format!(
                "| x | y |\n| --- | --- |\n| x | {} |",
                cell.replace('|', "\\|")
            ),
            &mut cx,
        );
        let drawn = cx.update_editor(|editor, _, cx| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            let (_, cells) = addon.table_cells.first().expect("a table");
            let piece = cells[&(Some(0), 1, 0)].read(cx);
            assert!(!piece.source().starts_with('\\'), "{}", piece.source());
            format!("{:?}", piece.parsed_markdown().events)
        });
        assert!(drawn.contains(block), "{cell}: {drawn}");
    }
}

#[gpui::test]
async fn emptying_the_first_cell_leaves_the_next_in_its_column(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇTop\n\na | b\n--- | ---\n1 | 2\n3 | 4\n");
    cx.executor().run_until_parked();
    let editor = cx.editor.clone();
    let cell = cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let (_, table) = parse_table_at(&snapshot, MultiBufferOffset(5)).expect("a table");
        table.rows[0][0].clone()
    });
    cx.cx
        .update(|window, cx| start_cell_edit(editor.downgrade(), cell, None, window, cx));
    cx.cx.run_until_parked();
    cx.update_editor(|editor, _, cx| {
        let field = active_cell_editor(editor).expect("an open cell");
        field.update(cx, |field, cx| {
            field.buffer().update(cx, |buffer, cx| {
                let end = buffer.len(cx);
                buffer.edit([(MultiBufferOffset(0)..end, "")], None, cx);
            });
        });
    });
    let text = cx.buffer_text();
    let row = text.lines().nth(4).expect("the row");
    assert_eq!(written_cells(row, 2), ["", "2"], "{text}");
    assert!(formulas(&mut cx).is_empty());
}

/// A cell with only a no-break space keeps it when a column is added.
#[gpui::test]
async fn a_no_break_space_survives_a_new_column(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇTop\n\n| a | b |\n| --- | --- |\n| \u{a0} | 2 |\n| 3 | 4 |\n");
    cx.executor().run_until_parked();
    change_table(&mut cx, TableStructuralChange::AddColumn);
    let text = cx.buffer_text();
    let row = text.lines().nth(4).expect("the row");
    assert!(row.starts_with("| \u{a0} |"), "{text}");
}
