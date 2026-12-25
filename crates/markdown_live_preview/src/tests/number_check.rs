use super::*;
use crate::sheet::uncover_next;
use gpui::{Bounds, px};
use pretty_assertions::assert_eq;

fn set_number_check(enabled: bool, cx: &mut EditorTestContext) {
    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |content| {
                content
                    .markdown_live_preview
                    .get_or_insert_default()
                    .number_check = Some(enabled);
            });
        });
    });
    cx.executor().run_until_parked();
}

fn mismatch_line(state: &str, cx: &mut EditorTestContext) -> Option<Bounds<Pixels>> {
    cx.set_state(state);
    cx.executor().run_until_parked();
    cx.cx.debug_bounds("mdlp-number-mismatch")
}

fn mismatches(cx: &mut EditorTestContext) -> Vec<SharedString> {
    cx.update(|_, cx| {
        cx.global::<MathCache>()
            .entries
            .values()
            .filter_map(|entry| match entry {
                MathEntry::Ready {
                    number_mismatch, ..
                } => number_mismatch.clone(),
                _ => None,
            })
            .collect()
    })
}

#[gpui::test]
async fn test_a_wrong_sum_is_underlined(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_number_check(true, &mut cx);

    for right in [
        "ˇtext\n\nso $250 \\times 2 = 500$ here",
        "ˇtext\n\n$$\n250 \\times 2 = 500\n$$\n",
        "ˇtext\n\n| $250 \\times 2 = 500$ | b |\n| --- | --- |\n| c | d |\n",
    ] {
        assert_eq!(mismatch_line(right, &mut cx), None, "{right}");
        let wrong = right.replace("500", "480");
        let line = mismatch_line(&wrong, &mut cx).unwrap_or_else(|| panic!("no line for {wrong}"));
        assert!(
            line.size.width > px(50.) && line.size.height > px(5.),
            "the line runs under the whole formula of {wrong}: {line:?}"
        );
    }
    // The inline formula, which the table shares, and the display one.
    assert_eq!(
        mismatches(&mut cx),
        ["Left 500, right 480", "Left 500, right 480"]
    );
}

#[gpui::test]
async fn test_a_wrong_sum_moves_nothing(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇtext\n\n| $2 + 2 = 6$ | b |\n| --- | --- |\n| c | d |\n");
    cx.executor().run_until_parked();
    let formula = |cx: &mut EditorTestContext| cx.cx.debug_bounds("mdlp-cell-h-0-piece-0");
    let without_line = formula(&mut cx).expect("the formula is drawn");
    set_number_check(true, &mut cx);
    let line = cx
        .cx
        .debug_bounds("mdlp-number-mismatch")
        .expect("the formula is wrong");
    assert_eq!(formula(&mut cx), Some(without_line));
    assert_eq!(line.origin, without_line.origin);
    assert_eq!(line.size.width, without_line.size.width);
}

#[gpui::test]
async fn test_no_line_while_editing_the_formula(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_number_check(true, &mut cx);

    assert_eq!(mismatch_line("text\n\nso $2 + 2ˇ = 6$ here", &mut cx), None);
    assert!(mismatch_line("textˇ\n\nso $2 + 2 = 6$ here", &mut cx).is_some());

    // The drawing of a display formula stays below its source.
    assert_eq!(mismatch_line("text\n\n$$\n2 + 2ˇ = 6\n$$\n", &mut cx), None);
    assert_eq!(applied_block_count(&mut cx), 1);
    assert_eq!(mismatches(&mut cx).len(), 2, "both formulas are worked out");
    assert!(mismatch_line("textˇ\n\n$$\n2 + 2 = 6\n$$\n", &mut cx).is_some());
}

#[gpui::test]
async fn test_the_number_check_is_off_by_default(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let note = "ˇtext\n\nso $2 + 2 = 6$ here";
    assert_eq!(mismatch_line(note, &mut cx), None);

    // Turning it on needs no edit.
    set_number_check(true, &mut cx);
    assert!(cx.cx.debug_bounds("mdlp-number-mismatch").is_some());
    set_number_check(false, &mut cx);
    assert_eq!(cx.cx.debug_bounds("mdlp-number-mismatch"), None);
}

/// What the check says of the only display formula, as it is drawn.
fn drawn_mismatch(cx: &mut EditorTestContext) -> Option<SharedString> {
    cx.update_editor(|editor, _, cx| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        let [block] = addon.applied_blocks.as_slice() else {
            panic!("one formula is drawn");
        };
        match cx.global::<MathCache>().entries.get(&block.math_keys[0]) {
            Some(MathEntry::Ready {
                number_mismatch, ..
            }) => number_mismatch.clone(),
            _ => panic!("the formula is typeset"),
        }
    })
}

#[gpui::test]
async fn test_covered_rows_are_not_checked(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_number_check(true, &mut cx);
    // What is said once one row shows, then two, then three.
    for (rows, said) in [
        (
            r"F &= 2 \times 250 \\ &= 500 \\ &= 480",
            [None, None, Some("Left 500, right 480")],
        ),
        (
            r"F &= 2 \times 250 = 540 \\ &= 540 \\ &= 480",
            [Some("Left 500, right 540"); 3],
        ),
        // Right, but the first row alone would not be.
        (r"9 &= 2 + 3 \\ &\quad + 4 \\ &= 9", [None; 3]),
    ] {
        let note = format!("textˇ\n\n$$\n\\begin{{aligned}} {rows} \\end{{aligned}}\n$$\n\nend\n");
        cx.set_state(&note);
        cx.dispatch_action(ToggleSheet);
        cx.executor().run_until_parked();
        for said in said {
            cx.update_editor(|editor, window, cx| assert!(uncover_next(editor, window, cx)));
            cx.executor().run_until_parked();
            assert_eq!(drawn_mismatch(&mut cx).as_deref(), said, "{rows}");
            let line = cx.cx.debug_bounds("mdlp-number-mismatch");
            assert_eq!(line.is_some(), said.is_some(), "{rows}");
        }
    }
}

#[gpui::test]
async fn test_an_unknown_command_is_said_on_hovering_only_while_writing(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for note in [
        "ˇtext\n\nso $a + \\foo$ here",
        "ˇtext\n\n$$\na + \\foo\n$$\n",
        "ˇtext\n\n| $a + \\foo$ | b |\n| --- | --- |\n| c | d |\n",
    ] {
        cx.set_state(note);
        cx.executor().run_until_parked();
        assert!(
            cx.cx.debug_bounds("mdlp-unknown-command").is_some(),
            "{note}"
        );
        assert_eq!(cx.cx.debug_bounds("mdlp-number-mismatch"), None);
        cx.dispatch_action(crate::reading::ToggleReadingMode);
        cx.executor().run_until_parked();
        assert_eq!(cx.cx.debug_bounds("mdlp-unknown-command"), None, "{note}");
        cx.dispatch_action(crate::reading::ToggleReadingMode);
        cx.executor().run_until_parked();
    }
    let word = cx.update(|_, cx| {
        let mut words = cx
            .global::<MathCache>()
            .entries
            .values()
            .filter_map(|entry| match entry {
                MathEntry::Ready { unknown, .. } => unknown.clone(),
                _ => None,
            })
            .collect::<Vec<_>>();
        words.sort();
        words.dedup();
        words
    });
    assert_eq!(word, ["Not known here: \\foo"]);
}

#[gpui::test]
async fn test_a_formula_with_an_unknown_command_is_drawn(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇtext\n\n$$a + \\foo$$\n");
    cx.executor().run_until_parked();
    cx.update(|_, cx| {
        let entries = &cx.global::<MathCache>().entries;
        assert_eq!(entries.len(), 1);
        assert!(
            entries
                .values()
                .all(|entry| matches!(entry, MathEntry::Ready { .. }))
        );
    });
}
