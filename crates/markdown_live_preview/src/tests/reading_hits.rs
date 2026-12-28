//! What is found on a page is brought into view, also where it is in the middle of something that
//! is drawn as a whole, and what a search starts with.

use super::note_files::Vault;
use super::reading_behaviour::{
    active, frames, open_result, press, put_cursor, read, switch, y_of,
};
use super::*;

/// Where the page is on the screen.
fn page(vault: &mut Vault) -> Range<f32> {
    let bounds = active(vault).read_with(vault.cx, |editor, _| {
        *editor.last_bounds().expect("the note is drawn")
    });
    f32::from(bounds.top())..f32::from(bounds.bottom())
}

/// Goes to the only place `words` are at, as Enter in the search does.
pub(super) fn go_to(vault: &mut Vault, words: &str) {
    active(vault).update_in(vault.cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let start = snapshot.text().find(words).expect("in the note");
        let found = snapshot.anchor_before(MultiBufferOffset(start))
            ..snapshot.anchor_after(MultiBufferOffset(start + words.len()));
        let matches = [found];
        editor.update_matches(&matches, Some(0), Default::default(), window, cx);
        editor.activate_match(0, &matches, Default::default(), window, cx);
    });
    frames(vault);
}

/// Where a row of the only table is, counted without its header.
fn table_row(vault: &mut Vault, row: usize) -> Range<f32> {
    let cell = Box::leak(format!("mdlp-cell-{row}-0").into_boxed_str());
    let bounds = vault.cx.debug_bounds(cell);
    let bounds = bounds.unwrap_or_else(|| panic!("row {row} is drawn"));
    f32::from(bounds.top())..f32::from(bounds.bottom())
}

#[track_caller]
fn assert_in_view(vault: &mut Vault, line: Range<f32>, what: &str) {
    let page = page(vault);
    assert!(
        line.start >= page.start - 1. && line.end <= page.end + 1.,
        "{what} is at {line:?} of {page:?}"
    );
}

fn paragraphs(count: usize) -> String {
    (0..count)
        .map(|index| format!("para{index:03}\n\n"))
        .collect()
}

#[gpui::test]
async fn test_a_hit_in_a_table_is_brought_into_view(cx: &mut TestAppContext) {
    // Cells of several lines, so that the rows are not all as high.
    let long = "many words that take more than one line ".repeat(6);
    let rows = (0..40)
        .map(|row| {
            let second = if row % 3 == 0 { long.as_str() } else { "short" };
            format!("| cell{row:03} | {second} |\n")
        })
        .collect::<String>();
    let table = format!("| first | second |\n| --- | --- |\n{rows}");
    let note = format!("{}{table}\n{}", paragraphs(8), paragraphs(40));
    let files = [
        ("Other.md", "words\n"),
        ("Note.md", &note),
        ("Listed.md", &note),
    ];
    let mut vault = read(cx, &files, "Note.md").await;
    switch(&mut vault);
    for row in [25, 39, 0] {
        editor::page_counts::take();
        go_to(&mut vault, &format!("cell{row:03}"));
        let line = table_row(&mut vault, row);
        assert_in_view(&mut vault, line, &format!("row {row}"));
        let counts = editor::page_counts::take()[&vault.editor.entity_id()];
        assert_eq!(counts.late_moves, 0, "row {row}, {counts:?}");
    }
    go_to(&mut vault, "first");
    let header = vault.cx.debug_bounds("mdlp-cell-h-0");
    let header = header.expect("the header is drawn");
    let line = f32::from(header.top())..f32::from(header.bottom());
    assert_in_view(&mut vault, line, "the header");

    for row in [25, 39] {
        open_result(&mut vault, "Listed.md", &format!("cell{row:03}")).await;
        let line = table_row(&mut vault, row);
        assert_in_view(&mut vault, line, &format!("row {row} of the list"));
    }
}

#[gpui::test]
async fn test_the_table_of_a_hit_that_is_seen_stays(cx: &mut TestAppContext) {
    let note = format!(
        "{}| first | second |\n| --- | --- |\n| one | two |\n| three | four |\n\n{}",
        paragraphs(6),
        paragraphs(40)
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    let before = table_row(&mut vault, 1);
    assert_in_view(&mut vault, before.clone(), "the table");
    go_to(&mut vault, "three");
    assert_eq!(table_row(&mut vault, 1), before);
}

#[gpui::test]
async fn test_a_hit_in_code_is_brought_into_view(cx: &mut TestAppContext) {
    let lines = (0..90)
        .map(|line| format!("let line{line:03} = 1;\n"))
        .collect::<String>();
    let note = format!("{}```rust\n{lines}```\n\n{}", paragraphs(8), paragraphs(40));
    let files = [
        ("Other.md", "words\n"),
        ("Note.md", &note),
        ("Listed.md", &note),
    ];
    let mut vault = read(cx, &files, "Note.md").await;
    switch(&mut vault);
    // Where a line is drawn, by the block it is in: all lines are as high, with the same space
    // above the first as below the last.
    let line_at = |vault: &mut Vault, line: usize| {
        let block = vault
            .cx
            .debug_bounds("markdown_code_block_0")
            .expect("the code is drawn");
        let editor = active(vault);
        let (computed, height) = editor.update_in(vault.cx, |editor, window, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let words = format!("line{line:03}");
            let place = snapshot.text().find(&words).expect("in the note");
            let place = snapshot.anchor_before(MultiBufferOffset(place));
            let y = crate::reading::screen_y(editor, place, window, cx).expect("the line is drawn");
            (f32::from(y.start)..f32::from(y.end), y.end - y.start)
        });
        let space = (block.size.height - height * 90.) / 2.;
        let drawn = f32::from(block.top() + space + height * line as f32);
        assert!(
            (computed.start - drawn).abs() < 2.,
            "line {line} is at {computed:?}, not {drawn}"
        );
        computed
    };
    for line in [60, 89, 0, 61] {
        go_to(&mut vault, &format!("line{line:03}"));
        let place = line_at(&mut vault, line);
        assert_in_view(&mut vault, place, &format!("line {line}"));
    }
    for line in [60, 89, 1] {
        open_result(&mut vault, "Listed.md", &format!("line{line:03}")).await;
        let place = line_at(&mut vault, line);
        assert_in_view(&mut vault, place, &format!("line {line} of the list"));
    }
}

#[gpui::test]
async fn test_going_to_the_same_hit_again_stays_there(cx: &mut TestAppContext) {
    let lines = (0..80)
        .map(|line| format!("> line{line:03} of the box\n>\n"))
        .collect::<String>();
    let note = format!(
        "{}> [!note] Tall\n{lines}\n{}",
        paragraphs(8),
        paragraphs(40)
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    go_to(&mut vault, "line060");
    let first = y_of(&mut vault, "line060");
    assert_in_view(&mut vault, first..first + 20., "the first time");
    for time in 2..4 {
        go_to(&mut vault, "line060");
        let y = y_of(&mut vault, "line060");
        assert_in_view(&mut vault, y..y + 20., &format!("time {time}"));
    }
    press(&mut vault, "end");
    go_to(&mut vault, "line060");
    let y = y_of(&mut vault, "line060");
    assert_in_view(&mut vault, y..y + 20., "after scrolling away");
}

fn to_search(vault: &mut Vault) -> String {
    active(vault).update_in(vault.cx, |editor, window, cx| {
        editor.query_suggestion(None, window, cx)
    })
}

fn select(vault: &mut Vault, editor: &Entity<Editor>, words: &str) {
    editor.update_in(vault.cx, |editor, window, cx| {
        let start = editor.text(cx).find(words).expect("in the note");
        let range = MultiBufferOffset(start)..MultiBufferOffset(start + words.len());
        editor.change_selections(
            editor::SelectionEffects::no_scroll(),
            window,
            cx,
            |selections| selections.select_ranges([range]),
        );
    });
    frames(vault);
}

#[gpui::test]
async fn test_a_search_starts_with_what_is_selected(cx: &mut TestAppContext) {
    let formula = "$$\n\\frac{a}{b}\n$$";
    let note = format!(
        "---\nlang: en\n---\nplain words here\n\n{formula}\n\n> [!note] Box\n> the velocity of it\n\nend\n"
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    let editor = active(&mut vault);

    // Writing, with the cursor in the properties, in a word and in a selection.
    put_cursor(&mut vault, 0);
    assert_eq!(to_search(&mut vault), "");
    select(&mut vault, &editor, "words here");
    assert_eq!(to_search(&mut vault), "words here");
    put_cursor(&mut vault, 3);
    assert_eq!(to_search(&mut vault), "plain");
    select(&mut vault, &editor, "words");
    editor.update(vault.cx, |editor, _| editor.selections.set_line_mode(true));
    assert_eq!(to_search(&mut vault), "plain words here");
    editor.update(vault.cx, |editor, _| editor.selections.set_line_mode(false));

    // On a page nobody sees the cursor.
    put_cursor(&mut vault, 0);
    switch(&mut vault);
    assert_eq!(to_search(&mut vault), "");
    select(&mut vault, &editor, "words here");
    assert_eq!(to_search(&mut vault), "words here");
    select(&mut vault, &editor, formula);
    assert_eq!(to_search(&mut vault), "");
    // What the last search has found in a callout.
    select(&mut vault, &editor, "velocity");
    assert_eq!(to_search(&mut vault), "velocity");

    put_cursor(&mut vault, 3);
    let bodies = callout_body_editors(&editor, vault.cx);
    assert_eq!(bodies.len(), 1, "the callout is drawn");
    select(&mut vault, &bodies[0], "velocity of");
    assert_eq!(to_search(&mut vault), "velocity of");
}

#[gpui::test]
async fn test_a_hit_in_a_tall_formula_is_brought_into_view(cx: &mut TestAppContext) {
    // One that fits on the page, and one that does not.
    for rows in [8, 40] {
        let formula = |letter: &str, mark: &str| {
            let rows = (0..rows)
                .map(|row| format!("{mark}{letter}_{{{row:03}}} &= {row} \\\\\n"))
                .collect::<String>();
            format!("\n{mark}\\begin{{aligned}}\n{rows}{mark}\\end{{aligned}}\n{mark}")
        };
        let note = format!(
            "{}$${}$$\n\n{}> [!note] Box\n> $${}$$\n\n{}",
            paragraphs(30),
            formula("a", ""),
            paragraphs(30),
            formula("b", "> "),
            paragraphs(40)
        );
        let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
        switch(&mut vault);
        for letter in ["a", "b"] {
            let selector = format!("mdlp-formula-{}", formula(letter, ""));
            let selector: &'static str = Box::leak(selector.into_boxed_str());
            let row_at = |vault: &mut Vault, row: usize| {
                let drawn = vault.cx.debug_bounds(selector);
                let drawn = drawn.unwrap_or_else(|| panic!("{letter} of {rows} is drawn"));
                let height = f32::from(drawn.size.height) / rows as f32;
                let top = f32::from(drawn.top()) + height * row as f32;
                top..top + height
            };
            go_to(&mut vault, &format!("{letter}_{{000}}"));
            let first = row_at(&mut vault, 0);
            assert_in_view(&mut vault, first, &format!("the first row of {letter}"));

            // Until only the first rows can be seen, at the foot of the page. A press of the key
            // moves it by three lines.
            for _ in 0..60 {
                let foot = page(&mut vault).end;
                if row_at(&mut vault, 0).start > foot - 120. {
                    break;
                }
                press(&mut vault, "up");
            }
            let (first, last) = (row_at(&mut vault, 0), row_at(&mut vault, rows - 1));
            assert_in_view(
                &mut vault,
                first,
                &format!("still the first row of {letter}"),
            );
            assert!(last.end > page(&mut vault).end, "{last:?} is not seen yet");

            for row in [rows - 1, 0, rows / 2] {
                go_to(&mut vault, &format!("{letter}_{{{row:03}}}"));
                let place = row_at(&mut vault, row);
                assert_in_view(
                    &mut vault,
                    place,
                    &format!("row {row} of {rows} of {letter}"),
                );
            }
        }
    }
}

#[gpui::test]
async fn a_search_hit_among_unbroken_callout_lines(cx: &mut TestAppContext) {
    let lines = (0..100)
        .map(|i| format!("> line{i:03} in the box\n"))
        .collect::<String>();
    let note = format!(
        "{}> [!note] Tall\n{lines}\n{}",
        paragraphs(10),
        paragraphs(30)
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    switch(&mut vault);
    for word in ["line083", "line001", "line099", "line045"] {
        go_to(&mut vault, word);
        let y = y_of(&mut vault, word);
        assert_in_view(&mut vault, y..y + 20., word);
    }
}
