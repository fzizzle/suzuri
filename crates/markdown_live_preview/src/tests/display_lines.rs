//! Formulas on lines of their own, while they are written and when they are done.

use super::drawing_faults::{formulas, formulas_of, show};
use super::*;

/// The formulas, without the space at the ends of their lines.
fn drawn(cx: &mut EditorTestContext) -> Vec<String> {
    formulas(cx)
        .iter()
        .map(|formula| trimmed(formula))
        .collect()
}

fn trimmed(formula: &str) -> String {
    formula
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The words under each kind of block, but not where formulas are.
fn blocks(cx: &mut EditorTestContext) -> Vec<String> {
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        extract_markers(editor, cx)
            .expect("markers")
            .blocks
            .iter()
            .filter(|block| !matches!(block.kind, BlockRenderKind::Math { .. }))
            .map(|block| snapshot.text_for_range(block.range.clone()).collect())
            .collect()
    })
}

#[gpui::test]
async fn words_may_stand_beside_the_dollars(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let mut wrong = Vec::new();
    for (note, expected) in [
        ("$$a = b\n+ c$$", "a = b\n+ c"),
        ("$$ a = b\n- c\n$$", "a = b\n- c"),
        ("$$\na\n- c$$", "a\n- c"),
        (
            "$$\\begin{cases}\n- c \\\\\n+ d\n\\end{cases}$$",
            "\\begin{cases}\n- c \\\\\n+ d\n\\end{cases}",
        ),
        ("- $$\n  a\n  + b\n  $$\n- next", "a\n+ b"),
        ("1. one\n   - $$ a\n     - b $$\n2. two", "a\n- b"),
        ("$$\na\n+ b\n$$ {#eq-sum}", "a\n+ b"),
    ] {
        show(note, &mut cx);
        let formulas = drawn(&mut cx);
        if formulas != [expected] {
            wrong.push(format!("{note:?}: {formulas:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    show("> Words\n>\n> - $$\n>   a\n>   + b\n>   $$", &mut cx);
    let body = only_callout_body(&mut cx);
    let formulas = formulas_of(&body, &mut cx);
    assert_eq!(
        formulas
            .iter()
            .map(|formula| trimmed(formula))
            .collect::<Vec<_>>(),
        ["a\n+ b"]
    );
}

#[gpui::test]
async fn dollars_in_other_places_open_nothing(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for note in [
        "$$\nWords.\n> $$\n> More words.",
        "$$\nWords.\n\n> [!note] T\n> $$",
        "Text \\$$\n+ b\n$$",
        "%%\n\n$$\na\n+ b\n$$\n\n%%",
    ] {
        show(note, &mut cx);
        assert_eq!(drawn(&mut cx), Vec::<String>::new(), "{note}");
    }
}

/// Types a formula into a note, sign by sign: what was drawn stays drawn, and nothing else is.
#[gpui::test]
async fn a_formula_being_written_changes_nothing_around_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let mut wrong = Vec::new();
    for note in [
        "Before.\n\nˇ\n\nWords.\n\n$$\nx\n+ y\n$$\n\nLast.",
        "Before.\nˇ\nSome words.\n$$\nx\n+ y\n$$\nMore words.\n$$\nz\n$$\n\nLast.",
        "ˇ\n# Title\nWords.\n$$\nz\n$$",
        "Words.\n$$\nz\n$$\nˇ\nSome more words.",
        "Words.\n$$\nz\n$$\nˇ",
        "Words ˇ and more $x$ and $y$\nand $$z$$ here.",
        "ˇ\n| a | b |\n| - | - |\n| 1 | 2 |\n\n$$\nx\n$$",
        "- one\n- ˇ\n- two\n\n$$\nz\n$$",
    ] {
        cx.set_state(note);
        cx.executor().run_until_parked();
        let before = (drawn(&mut cx), blocks(&mut cx));
        for key in ["$", "$", "\n", "a", "\n", "+", " ", "b", "\n", "$"] {
            cx.cx.simulate_input(key);
            cx.executor().run_until_parked();
            let now = (drawn(&mut cx), blocks(&mut cx));
            if now != before {
                wrong.push(format!("{:?}: {now:?}", cx.buffer_text()));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[gpui::test]
async fn a_table_right_below_a_formula_is_a_table(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let table = "| x | y |\n| - | - |\n| 1 | $|z|$ |";
    for formula in [
        "$$\na\n$$",
        "$$\na\n+ b\n$$",
        "$$\na\n1. b\n$$",
        "$$\na\n+ b\n$$\nWords.",
    ] {
        show(
            &format!("{formula}\n{table}\n\n$$\nc\n$$\n{table}"),
            &mut cx,
        );
        assert_eq!(blocks(&mut cx), [table, table], "{formula}");
    }
    show("$$\na\n+ b\n$$\n```\n| x | y |\n| - | - |\n```", &mut cx);
    assert_eq!(blocks(&mut cx).len(), 1);
}

#[gpui::test]
async fn a_marked_run_of_words_may_hold_a_formula(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for note in [
        "It is ==the $x$ rule== here.",
        r"It is ==the \(x\) rule== here.",
        "I paid $5 for ==the $x$ rule== here.",
        r"It is ==the \(a==b\) rule== here.",
    ] {
        show(note, &mut cx);
        let marked = cx.update_editor(|editor, _, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            extract_markers(editor, cx)
                .expect("markers")
                .highlights
                .iter()
                .map(|range| snapshot.text_for_range(range.clone()).collect::<String>())
                .collect::<Vec<_>>()
        });
        assert_eq!(marked.len(), 1, "{note}");
        assert!(
            marked[0].starts_with("the") && marked[0].ends_with("rule"),
            "{marked:?}"
        );
    }
}
