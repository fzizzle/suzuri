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
            if [first, second].iter().any(|cell| *cell == "$") {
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

