//! Undo and Redo that go on from an open cell to what was done in the note before.

use super::beside::{note_text, type_text};
use super::column::{bounds, draw, open};
use super::note_files::Vault;
use super::table_keys::{NOTE, act, active_text, click, drag_over_cells, put_cursor};
use super::*;
use editor::actions::{Redo, Tab, Undo};

/// What is in the open cell, after a step the note has to be like `note`.
#[track_caller]
fn assert_cell(vault: &mut Vault, note: &str, cell: &str) {
    assert_eq!(note_text(vault), note);
    assert_eq!(active_text(vault).as_deref(), Some(cell), "{note}");
}

/// Undo or Redo until nothing changes.
fn all_steps(vault: &mut Vault, is_back: bool) {
    for _ in 0..200 {
        let before = (note_text(vault), active_text(vault));
        if is_back {
            act(vault, Undo);
        } else {
            act(vault, Redo);
        }
        if (note_text(vault), active_text(vault)) == before {
            return;
        }
    }
    panic!("the steps do not end");
}

#[track_caller]
fn assert_in_window(vault: &mut Vault, selector: &'static str) {
    let place = bounds(vault, selector);
    let page = vault.editor.read_with(vault.cx, |editor, _| {
        *editor.last_bounds().expect("the note is drawn")
    });
    assert!(
        page.top() <= place.top() && place.bottom() <= page.bottom(),
        "{selector} {place:?} {page:?}"
    );
}

#[gpui::test]
async fn undo_in_a_new_row_goes_on_to_the_steps_before_it(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    let written = NOTE.replace("| 1 |", "| 1x |");
    click(&mut vault, "mdlp-cell-0-0");
    type_text(&mut vault, "x");
    click(&mut vault, "mdlp-add-row");
    let with_row = note_text(&mut vault);
    type_text(&mut vault, "n");
    let all = note_text(&mut vault);
    assert_ne!(all, with_row);

    act(&mut vault, Undo);
    assert_cell(&mut vault, &with_row, "");
    act(&mut vault, Undo);
    assert_cell(&mut vault, &written, "3");
    act(&mut vault, Undo);
    assert_cell(&mut vault, NOTE, "1");
    act(&mut vault, Undo);
    assert_cell(&mut vault, NOTE, "1");

    act(&mut vault, Redo);
    assert_cell(&mut vault, &written, "1x");
    act(&mut vault, Redo);
    assert_cell(&mut vault, &with_row, "");
    act(&mut vault, Redo);
    assert_cell(&mut vault, &all, "n");
    act(&mut vault, Redo);
    assert_cell(&mut vault, &all, "n");
}

#[gpui::test]
async fn undo_in_the_next_cell_goes_back_to_the_one_before(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    click(&mut vault, "mdlp-cell-0-0");
    type_text(&mut vault, "x");
    act(&mut vault, Tab);
    assert_eq!(active_text(&mut vault).as_deref(), Some("2"));
    act(&mut vault, Undo);
    assert_cell(&mut vault, NOTE, "1");
    act(&mut vault, Redo);
    assert_cell(&mut vault, &NOTE.replace("| 1 |", "| 1x |"), "1x");
    // The cursor is where one goes on writing.
    type_text(&mut vault, "y");
    assert_cell(&mut vault, &NOTE.replace("| 1 |", "| 1xy |"), "1xy");
}

#[gpui::test]
async fn undo_brings_back_the_cells_that_were_typed_over(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    vault.editor.update(vault.cx, |editor, cx| {
        editor.buffer().update(cx, |buffer, cx| {
            buffer.set_group_interval(std::time::Duration::from_secs(5), cx)
        });
    });
    drag_over_cells(&mut vault);
    type_text(&mut vault, "word");
    let typed = "top\n\n| a | b |\n| - | - |\n| word |  |\n|  |  |\n\nend\n";
    assert_cell(&mut vault, typed, "word");
    act(&mut vault, Undo);
    assert_cell(&mut vault, NOTE, "1");
    act(&mut vault, Redo);
    assert_cell(&mut vault, typed, "word");
    act(&mut vault, Undo);
    act(&mut vault, editor::actions::Cancel);
    assert_eq!(note_text(&mut vault), NOTE);

    // Replacing a rectangle twice with the same letter adds no second step.
    for _ in 0..2 {
        drag_over_cells(&mut vault);
        type_text(&mut vault, "b");
        assert_cell(&mut vault, &typed.replace("word", "b"), "b");
    }
    act(&mut vault, Undo);
    assert_cell(&mut vault, NOTE, "1");
}

/// Redo after a letter was taken away with Backspace has nothing to bring back.
#[gpui::test]
async fn redo_in_a_cell_that_was_written_in_stays_there(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    click(&mut vault, "mdlp-cell-0-0");
    type_text(&mut vault, "x");
    act(&mut vault, editor::actions::Backspace);
    act(&mut vault, Redo);
    assert_cell(&mut vault, NOTE, "1");
}

/// A step far from the table is shown where it was, on the way back and on.
#[gpui::test]
async fn a_step_out_of_sight_is_shown(cx: &mut TestAppContext) {
    let lines = "words of a line\n\n".repeat(80);
    let note = NOTE.replacen("top\n\n", &format!("top\n\n{lines}"), 1);
    let mut vault = open(cx, &note).await;
    put_cursor(&mut vault, 3);
    type_text(&mut vault, "Q");
    let with_letter = note.replacen("top", "topQ", 1);
    put_cursor(&mut vault, with_letter.len() - 2);
    click(&mut vault, "mdlp-cell-0-0");
    type_text(&mut vault, "x");
    act(&mut vault, Undo);
    assert_cell(&mut vault, &with_letter, "1");

    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), note);
    assert_eq!(active_text(&mut vault), None);
    let scrolled = |vault: &mut Vault| {
        vault
            .editor
            .update(vault.cx, |editor, cx| editor.scroll_position(cx).y)
    };
    assert_eq!(scrolled(&mut vault), 0.);

    act(&mut vault, Redo);
    assert_eq!(note_text(&mut vault), with_letter);
    act(&mut vault, Redo);
    assert_eq!(
        note_text(&mut vault),
        with_letter.replace("| 1 |", "| 1x |")
    );
    assert_in_window(&mut vault, "mdlp-cell-0-0");

    // And back, with the cursor still at the top.
    put_cursor(&mut vault, 0);
    assert_eq!(scrolled(&mut vault), 0.);
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), with_letter);
    assert_in_window(&mut vault, "mdlp-cell-0-0");
}

/// A letter typed after a step outside the tables goes where that step was.
#[gpui::test]
async fn the_cursor_follows_a_step_outside_the_table(cx: &mut TestAppContext) {
    let mut vault = open(cx, NOTE).await;
    put_cursor(&mut vault, NOTE.len() - 1);
    type_text(&mut vault, "Q");
    click(&mut vault, "mdlp-cell-0-0");
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), NOTE);
    type_text(&mut vault, "Z");
    assert_eq!(note_text(&mut vault), NOTE.replace("end", "endZ"));
}

/// Of a table that is taller than the window the changed cell is shown.
#[gpui::test]
async fn a_step_in_a_long_table_shows_the_cell(cx: &mut TestAppContext) {
    let rows = (0..90).map(|row| format!("| r{row} | 2 |\n"));
    let note = format!(
        "top\n\n| a | b |\n| - | - |\n{}\nend\n",
        rows.collect::<String>()
    );
    let mut vault = open(cx, &note).await;
    let last = note.len() - 1;
    put_cursor(&mut vault, last);
    click(&mut vault, "mdlp-cell-88-0");
    type_text(&mut vault, "x");
    let written = note.replace("| r88 |", "| r88x |");
    assert_cell(&mut vault, &written, "r88x");
    put_cursor(&mut vault, 0);
    click(&mut vault, "mdlp-cell-0-0");
    act(&mut vault, Undo);
    assert_cell(&mut vault, &note, "r88");
    draw(&mut vault);
    assert_in_window(&mut vault, "mdlp-cell-88-0");
}

#[gpui::test]
async fn a_step_in_another_table_opens_its_cell(cx: &mut TestAppContext) {
    let note = format!("{NOTE}\n| c | d |\n| - | - |\n| 5 | 6 |\n\nlast\n");
    let mut vault = open(cx, &note).await;
    click(&mut vault, "mdlp-cell-0-0");
    let first = active_text(&mut vault).expect("a cell is open");
    type_text(&mut vault, "x");
    let written = note_text(&mut vault);
    // Both tables have a cell of that name, so the other one is opened by its place.
    let other = if first == "1" { "| 5 |" } else { "| 1 |" };
    let cell = vault.editor.read_with(vault.cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let at = MultiBufferOffset(written.find(other).expect("row") + 2);
        snapshot.anchor_before(at)..snapshot.anchor_after(at)
    });
    let weak = vault.editor.downgrade();
    vault
        .cx
        .update(|window, cx| start_cell_edit(weak, cell, None, window, cx));
    draw(&mut vault);
    assert_eq!(active_text(&mut vault).as_deref(), Some(&other[2..3]));
    act(&mut vault, Undo);
    assert_cell(&mut vault, &note, &first);
    act(&mut vault, Redo);
    assert_cell(&mut vault, &written, &format!("{first}x"));
}

/// A step in the properties leaves them drawn, and no letter breaks them.
#[gpui::test]
async fn a_step_in_the_properties_leaves_them_whole(cx: &mut TestAppContext) {
    let note = format!("---\ntitle: One\n---\n\n{NOTE}");
    let mut vault = open(cx, &note).await;
    click(&mut vault, "mdlp-property-field-0");
    type_text(&mut vault, "A");
    click(&mut vault, "mdlp-cell-0-0");
    assert_ne!(note_text(&mut vault), note);
    act(&mut vault, Undo);
    assert_eq!(note_text(&mut vault), note);
    bounds(&mut vault, "mdlp-property-field-0");
    type_text(&mut vault, "Z");
    assert_eq!(
        note_text(&mut vault),
        note.replacen("---\n\ntop", "---\nZ\n\ntop", 1)
    );
}

/// Many changes to a table are all taken back from a cell, and all brought back.
#[gpui::test]
async fn all_steps_go_back_and_on_from_a_cell(cx: &mut TestAppContext) {
    use rand::{Rng as _, SeedableRng as _};
    let mut wrong = Vec::new();
    for seed in 0..6 {
        let mut random = rand::rngs::StdRng::seed_from_u64(seed);
        let mut vault = open(cx, NOTE).await;
        let mut done = Vec::new();
        click(&mut vault, "mdlp-cell-0-0");
        for _ in 0..12 {
            let step = random.random_range(0..8);
            done.push(step);
            match step {
                0 => click(&mut vault, "mdlp-add-row"),
                1 => click(&mut vault, "mdlp-add-column"),
                2 | 3 => type_text(&mut vault, "a"),
                4 => act(&mut vault, Tab),
                5 => act(&mut vault, editor::actions::Backtab),
                6 => {
                    drag_over_cells(&mut vault);
                    type_text(&mut vault, "b");
                }
                _ => {
                    act(&mut vault, editor::actions::Newline);
                    click(&mut vault, "mdlp-cell-1-0");
                }
            }
        }
        let all = note_text(&mut vault);
        all_steps(&mut vault, true);
        let first = note_text(&mut vault);
        let is_open = active_text(&mut vault).is_some();
        all_steps(&mut vault, false);
        let last = note_text(&mut vault);
        if first != NOTE || last != all || !is_open || active_text(&mut vault).is_none() {
            wrong.push((seed, done, all, first, last));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
