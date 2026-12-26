//! Regression tests for signs and words in the drawing of a note.

use super::*;

pub(super) fn show(note: &str, cx: &mut EditorTestContext) {
    cx.set_state(&format!("ˇTop\n\n{note}\n\nEnd\n"));
    cx.executor().run_until_parked();
}

/// The sources of the formulas that are set, sorted, without the spaces around them.
pub(super) fn formulas_of(editor: &Entity<Editor>, cx: &mut EditorTestContext) -> Vec<String> {
    let mut formulas = editor.read_with(&cx.cx, |editor, _| {
        editor
            .addon::<LivePreviewAddon>()
            .expect("live preview")
            .math_keys
            .iter()
            .map(|key| key.source.trim().to_string())
            .collect::<Vec<_>>()
    });
    formulas.sort();
    formulas
}

pub(super) fn formulas(cx: &mut EditorTestContext) -> Vec<String> {
    let editor = cx.editor.clone();
    formulas_of(&editor, cx)
}

/// The text pieces of the only table: what is written, and the block it is drawn as.
pub(super) fn cell_blocks(cx: &mut EditorTestContext) -> Vec<(String, String)> {
    let mut cells = cx.update_editor(|editor, _, cx| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        let (_, cells) = addon.table_cells.first().expect("a table");
        cells
            .iter()
            .filter_map(|(place, piece)| {
                let piece = piece.read(cx);
                let block =
                    piece
                        .parsed_markdown()
                        .events
                        .iter()
                        .find_map(|(_, event)| match event {
                            markdown::parser::MarkdownEvent::Start(tag) => Some(format!("{tag:?}")),
                            markdown::parser::MarkdownEvent::Rule => Some("Rule".to_string()),
                            _ => None,
                        })?;
                Some((*place, piece.source().to_string(), block))
            })
            .collect::<Vec<_>>()
    });
    cells.sort_by_key(|(place, ..)| *place);
    cells
        .into_iter()
        .map(|(_, source, block)| (source, block))
        .collect()
}

#[gpui::test]
async fn test_a_sign_in_a_cell_is_drawn_as_that_sign(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let mut wrong = Vec::new();
    for cell in [
        "+",
        "-",
        "*",
        "- 5",
        "+ 3",
        "> 4",
        "#",
        "---",
        "2)",
        "2. second",
        "$a$ - $b$",
        "$a$ + $b$",
        "$a$ > $b$",
        "**$a$** - loss",
        "1<br>$a$<br>- 2",
    ] {
        show(
            &format!("| x | y |\n| --- | --- |\n| x | {cell} |"),
            &mut cx,
        );
        let blocks = cell_blocks(&mut cx);
        assert!(blocks.len() >= 3, "{cell}: {blocks:?}");
        wrong.extend(
            blocks
                .into_iter()
                .filter(|(_, block)| block != "Paragraph")
                .map(|(piece, block)| format!("{cell:?}: {piece:?} is drawn as {block}")),
        );
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[gpui::test]
async fn test_an_escaped_bar_in_a_table_formula_is_one_bar(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show(
        "| what | formula |\n| --- | --- |\n| given | $P(A\\|B)$ |\n| size | $\\|x\\| = 1$ |",
        &mut cx,
    );
    assert_eq!(formulas(&mut cx), ["P(A|B)", "|x| = 1"]);
}

#[gpui::test]
async fn test_double_brackets_in_a_table_formula_stay(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show("| jump |\n| --- |\n| $[[u]] = 0$ |", &mut cx);
    assert_eq!(formulas(&mut cx), ["[[u]] = 0"]);
}

#[gpui::test]
async fn test_double_brackets_in_a_title_formula_stay(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show("> [!note] The jump $[[u]] = 0$\n> Body.", &mut cx);
    assert_eq!(formulas(&mut cx), ["[[u]] = 0"]);
}

#[gpui::test]
async fn test_a_line_of_a_display_formula_may_begin_with_a_sign(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let mut wrong = Vec::new();
    for formula in [
        "a = b\n+ c\n- d",
        "a = b\n* c",
        "x\n> 0",
        "\\begin{aligned}\na &= b \\\\\n- c &= d\n\\end{aligned}",
        "\\begin{cases}\nx & y \\\\\n- z & w\n\\end{cases}",
        "n =\n1. 5",
        "a\n=\nb",
        "a\n-\nb",
    ] {
        for (open, close) in [("$$", "$$"), (r"\[", r"\]")] {
            let note = format!("{open}\n{formula}\n{close}");
            show(&note, &mut cx);
            let drawn = formulas(&mut cx);
            if drawn != [formula] {
                let page = cx.display_text();
                wrong.push(format!("{note:?}: drawn {drawn:?}, page {page:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[gpui::test]
async fn test_a_callout_formula_may_have_a_line_with_a_sign(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show("> [!note] Sum\n> $$\n> a = b\n> - c\n> $$", &mut cx);
    let body = only_callout_body(&mut cx);
    assert_eq!(formulas_of(&body, &mut cx), ["a = b\n- c"]);
}

#[gpui::test]
async fn test_money_before_a_formula_leaves_the_formula_drawn(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let mut wrong = Vec::new();
    for (note, expected) in [
        ("I paid $5 and the rule $x=1$ holds.", &["x=1"][..]),
        ("I paid $5 and $10 today.", &[]),
        ("I paid $5 then $u$ and `$v$`.", &["u"]),
        ("I paid $5 then $x$ and $y$ and $z$.", &["x", "y", "z"]),
        ("It costs $5. Then $x=1$ and $y=2$ hold.", &["x=1", "y=2"]),
    ] {
        show(note, &mut cx);
        let drawn = formulas(&mut cx);
        if drawn != expected {
            wrong.push(format!("{note}: drawn {drawn:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[gpui::test]
async fn test_a_bar_in_a_formula_of_a_short_row(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show(
        "| a | b | c |\n| --- | --- | --- |\n| $P(A|B)$ | x |\n| $|x|$ | $|y|$ |",
        &mut cx,
    );
    assert_eq!(formulas(&mut cx), ["P(A|B)", "|x|", "|y|"]);
}

#[gpui::test]
async fn test_equal_signs_in_formulas_mark_no_words(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show("Either $a==b$ and never $c==d$ holds.", &mut cx);
    let marked = cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        extract_markers(editor, cx)
            .expect("markers")
            .highlights
            .iter()
            .map(|range| {
                snapshot
                    .text_for_range(range.start..range.end)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(marked, Vec::<String>::new());
    show("==Compare $a==b$ here==", &mut cx);
    let page = cx.display_text();
    assert!(
        page.contains("Compare ") && page.contains(" here") && !page.contains("=="),
        "{page:?}"
    );
}

#[gpui::test]
async fn test_reading_shows_an_escaped_sign_without_its_backslash(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show(r"It is \$5, 5\% and 2\*3. Code: `\*`.", &mut cx);
    let source = cx.buffer_text();
    assert!(cx.display_text().contains(r"\$5"));
    cx.dispatch_action(crate::reading::ToggleReadingMode);
    cx.executor().run_until_parked();
    let page = cx.display_text();
    assert!(
        page.contains(r"It is $5, 5% and 2*3. Code: \*."),
        "{page:?}"
    );
    assert_eq!(cx.buffer_text(), source);
}

#[gpui::test]
async fn test_reading_shows_a_link_and_a_mark_in_a_heading(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show("## The ==first== [[Other note|law]] [^1]", &mut cx);
    cx.dispatch_action(crate::reading::ToggleReadingMode);
    cx.executor().run_until_parked();
    let page = cx.display_text();
    assert!(page.contains("The first law"), "{page:?}");
    assert!(!page.contains("[^1]"), "{page:?}");
    cx.update_editor(|editor, _, cx| {
        let markers = extract_markers(editor, cx).expect("markers");
        assert_eq!(markers.highlights.len(), 1);
        assert!(
            markers
                .inline
                .iter()
                .any(|marker| matches!(marker.kind, InlineKind::Footnote { .. }))
        );
    });
}

#[gpui::test]
#[ignore = "timing depends on other work on the machine"]
async fn test_the_work_of_one_key_grows_with_the_note(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let mut seconds = Vec::new();
    for paragraphs in [100, 400] {
        let part = "Words \\(x_1\\) and `code` [[link]] ==mark== #tag [^1] [@key] here.\n\n";
        show(&part.repeat(paragraphs), &mut cx);
        // The quickest of three, so that other work on the computer counts less.
        let quickest = (0..3)
            .map(|_| {
                cx.update_editor(|editor, _, cx| {
                    let start = std::time::Instant::now();
                    assert!(extract_markers(editor, cx).is_some());
                    start.elapsed().as_secs_f32()
                })
            })
            .fold(f32::INFINITY, f32::min);
        seconds.push(quickest);
    }
    // Four times the note is four times the work, and not sixteen times.
    eprintln!("times {seconds:?}");
    let growth = seconds[1] / seconds[0];
    assert!(
        growth < 8.,
        "{growth} times the work for four times the note: {seconds:?}"
    );
}

#[gpui::test]
async fn deleting_a_column_keeps_the_formula_in_a_short_row(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show(
        "| a | b | c |\n| --- | --- | --- |\n| $P(A|B)$ | x |\n| $5 | $10 | $15 |",
        &mut cx,
    );
    cx.update_editor(|editor, _, cx| {
        let table = extract_markers(editor, cx)
            .expect("markers")
            .blocks
            .iter()
            .find(|block| matches!(block.kind, BlockRenderKind::Table(_)))
            .expect("table")
            .range
            .clone();
        apply_table_structural_change(editor, &table, TableStructuralChange::DeleteColumn(1), cx);
    });
    let text = cx.buffer_text();
    assert!(text.contains("| $P(A|B)$ |   |"), "{text}");
    assert!(text.contains("| $5 | $15 |"), "{text}");
}

#[test]
fn prices_in_adjacent_cells_stay_apart() {
    for row in ["| $5 | $10 |", "| $5 | US$ |", "| $5|$10 |"] {
        assert_eq!(split_table_row_text(row, 3).0.len(), 2, "{row}");
    }
}

#[gpui::test]
async fn display_math_does_not_cross_a_blank_line_or_literal_block(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for note in [
        "$$\na\n+ b\n\nc\n$$",
        "$$\na\n+ b\n\n## Next\n\n- Words",
        "~~~\n$$\na\n+ b\n$$\n~~~",
        "    $$\n    a\n    + b\n    $$",
        "%%\n$$\na\n+ b\n$$\n%%",
        "<div>\n$$\na\n+ b\n$$\n</div>",
        "<!--\n$$\na\n+ b\n$$\n-->",
        "Cost $5\n+ $10\n- $3",
        "$$\na\n~~~\n$$\n~~~",
        "~~~\n$$\n~~~\n+ b\n$$",
    ] {
        show(note, &mut cx);
        assert!(
            formulas(&mut cx).is_empty(),
            "{note}: {:?}",
            formulas(&mut cx)
        );
    }
    cx.set_state("ˇ---\ntitle: Sum\nvalue: |\n  $$\n  a\n  + b\n  $$\n---\n\nText\n");
    cx.executor().run_until_parked();
    assert!(formulas(&mut cx).is_empty());
}

#[gpui::test]
async fn an_opening_pair_of_dollars_leaves_the_following_text_in_place(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇ\n\nThe next words.\n\n## Next\n\n$$\nx\n$$\n");
    cx.executor().run_until_parked();
    let before = cx.display_text();
    cx.cx.simulate_input("$$");
    cx.executor().run_until_parked();
    assert_eq!(cx.display_text(), "$$".to_string() + &before);
    assert_eq!(formulas(&mut cx), ["x"]);
}

#[gpui::test]
async fn a_display_formula_in_a_list_keeps_its_signs(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show("- First\n  $$\n  x\n  + y\n  $$\n- Second", &mut cx);
    let drawn = formulas(&mut cx);
    assert_eq!(drawn.len(), 1);
    assert_eq!(
        drawn[0].lines().map(str::trim).collect::<Vec<_>>(),
        ["x", "+ y"]
    );
    cx.update_editor(|editor, _, cx| {
        let markers = extract_markers(editor, cx).expect("markers");
        assert_eq!(markers.list_items.len(), 2);
    });
}

#[gpui::test]
async fn links_in_a_drawing_before_code_stay_in_the_drawing(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show(
        "An <svg><text>[[inside]]</text></svg> then `one` and `two` and [[outside]].",
        &mut cx,
    );
    cx.update_editor(|editor, _, cx| {
        let markers = extract_markers(editor, cx).expect("markers");
        let labels: Vec<_> = markers
            .inline
            .iter()
            .filter_map(|marker| match &marker.kind {
                InlineKind::Link { label, .. } => Some(label.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(labels, ["outside"]);
    });
}

#[gpui::test]
async fn the_backslash_that_ends_a_line_is_not_read(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    show("One\\\ntwo \\* three", &mut cx);
    assert!(cx.display_text().contains("One\\\ntwo \\* three"));
    cx.dispatch_action(crate::reading::ToggleReadingMode);
    cx.executor().run_until_parked();
    assert!(
        cx.display_text().contains("One\ntwo * three"),
        "{}",
        cx.display_text()
    );
}
