// SUZURI: Exercise concealed heading source through real Vim input and the live-preview addon.
use super::VimTestContext;
use crate::state::Mode;
use editor::ToPoint as _;

async fn markdown_context(cx: &mut gpui::TestAppContext, text: &str) -> VimTestContext {
    VimTestContext::init(cx);
    cx.update(markdown_live_preview::init);
    let mut context = VimTestContext::new_markdown_with_rust(cx).await;
    context.update_workspace(|workspace, _, cx| {
        workspace
            .project()
            .read(cx)
            .languages()
            .add(std::sync::Arc::new(language::Language::new(
                language::LanguageConfig {
                    name: "Markdown-Inline".into(),
                    hidden: true,
                    ..Default::default()
                },
                Some(tree_sitter_md::INLINE_LANGUAGE.into()),
            )));
    });
    context.set_state(text, Mode::Normal);
    context.executor().run_until_parked();
    context
}

#[gpui::test]
async fn test_native_heading_delete_previous_line(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    assert_eq!(cx.display_text(), "above\nHeading\nbody");
    cx.simulate_keystrokes("d d");
    assert_eq!(cx.buffer_text(), "## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_delete_blank_previous_line(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇ\n## Heading\nbody").await;
    cx.simulate_keystrokes("d d");
    assert_eq!(cx.buffer_text(), "## Heading\nbody");
    cx.simulate_keystrokes("u");
    assert_eq!(cx.buffer_text(), "\n## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_counted_delete(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇone\ntwo\n## Heading\nbody").await;
    cx.simulate_keystrokes("2 d d");
    assert_eq!(cx.buffer_text(), "## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_visual_line_delete(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("shift-v d");
    assert_eq!(cx.buffer_text(), "## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_yank_and_paste(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("j y y p");
    assert_eq!(cx.buffer_text(), "above\n## Heading\n## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_change_previous_line(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("c c r e p l a c e escape");
    assert_eq!(cx.buffer_text(), "replace\n## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_delete_and_paste(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("j d d shift-p");
    assert_eq!(cx.buffer_text(), "above\n## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_join_and_undo(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("shift-j");
    assert_eq!(cx.buffer_text(), "above ## Heading\nbody");
    cx.simulate_keystrokes("u");
    assert_eq!(cx.buffer_text(), "above\n## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_insert_line_above(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("j shift-o n e w escape");
    assert_eq!(cx.buffer_text(), "above\nnew\n## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_delete_all_levels(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇ").await;
    for level in 1..=6 {
        let prefix = "#".repeat(level);
        cx.set_state(&format!("ˇ\n{prefix} Heading\nbody"), Mode::Normal);
        cx.executor().run_until_parked();
        cx.simulate_keystrokes("d d");
        assert_eq!(cx.buffer_text(), format!("{prefix} Heading\nbody"));
        cx.executor().run_until_parked();
        cx.update_editor(|editor, _, cx| {
            assert!(
                editor
                    .display_snapshot(cx)
                    .line_style_for_row(editor::display_map::DisplayRow(0))
                    .is_some(),
                "heading lost typography after dd"
            );
        });
    }
}

#[gpui::test]
async fn test_native_heading_delete_through_heading(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Remove\n## Keep\nbody").await;
    cx.simulate_keystrokes("2 d d");
    assert_eq!(cx.buffer_text(), "## Keep\nbody");
    cx.simulate_keystrokes("u");
    assert_eq!(cx.buffer_text(), "above\n## Remove\n## Keep\nbody");
}

#[gpui::test]
async fn test_native_heading_visual_delete_through_heading(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Remove\n## Keep\nbody").await;
    cx.simulate_keystrokes("shift-v j d");
    assert_eq!(cx.buffer_text(), "## Keep\nbody");
}

#[gpui::test]
async fn test_native_heading_delete_before_eof_heading(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading").await;
    cx.simulate_keystrokes("d d");
    assert_eq!(cx.buffer_text(), "## Heading");
}

#[gpui::test]
async fn test_native_heading_forward_delete_newline(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇ\n## Heading\nbody").await;
    cx.simulate_keystrokes("i delete escape");
    assert_eq!(cx.buffer_text(), "## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_delete_and_redo(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("d d u ctrl-r");
    assert_eq!(cx.buffer_text(), "## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_delete_with_other_fold(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nfold start\nfold end\nafter").await;
    cx.update_editor(|editor, window, cx| {
        editor.fold_ranges(
            vec![language::Point::new(2, 0)..language::Point::new(3, 8)],
            false,
            window,
            cx,
        );
    });
    cx.simulate_keystrokes("d d");
    assert_eq!(cx.buffer_text(), "## Heading\nfold start\nfold end\nafter");
}

#[gpui::test]
async fn test_native_heading_delete_before_wrapped_heading(cx: &mut gpui::TestAppContext) {
    let heading = "heading words ".repeat(30);
    let mut cx = markdown_context(cx, &format!("ˇabove\n## {heading}\nbody")).await;
    cx.update_editor(|editor, _, cx| {
        editor.set_soft_wrap();
        cx.notify();
    });
    cx.executor().run_until_parked();
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        assert!(
            snapshot
                .point_to_display_point(language::Point::new(2, 0), editor::Bias::Left)
                .row()
                .0
                > 2,
            "the heading must actually soft-wrap"
        );
    });
    cx.simulate_keystrokes("d d");
    assert_eq!(cx.buffer_text(), format!("## {heading}\nbody"));
}

#[gpui::test]
async fn test_native_heading_change_through_heading(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Remove\n## Keep\nbody").await;
    cx.simulate_keystrokes("2 c c n e w escape");
    assert_eq!(cx.buffer_text(), "new\n## Keep\nbody");
}

#[gpui::test]
async fn test_native_heading_yank_through_heading(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("2 y y shift-p");
    assert_eq!(
        cx.buffer_text(),
        "above\n## Heading\nabove\n## Heading\nbody"
    );
}

#[gpui::test]
async fn test_native_heading_search_yank_and_paste(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("/ H e a d i n g enter");
    cx.executor().run_until_parked();
    assert_eq!(cx.display_text(), "above\nHeading\nbody");
    cx.simulate_keystrokes("y y p");
    assert_eq!(cx.buffer_text(), "above\n## Heading\n## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_search_delete_and_paste(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("/ H e a d i n g enter");
    cx.executor().run_until_parked();
    cx.simulate_keystrokes("d d shift-p");
    assert_eq!(cx.buffer_text(), "above\n## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_search_change_line(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("/ H e a d i n g enter");
    cx.executor().run_until_parked();
    cx.simulate_keystrokes("c c n e w escape");
    assert_eq!(cx.buffer_text(), "above\nnew\nbody");
}

#[gpui::test]
async fn test_native_heading_search_change_with_other_fold(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nfold start\nfold end\nafter").await;
    cx.update_editor(|editor, window, cx| {
        editor.fold_ranges(
            vec![language::Point::new(2, 0)..language::Point::new(3, 8)],
            false,
            window,
            cx,
        );
    });
    cx.simulate_keystrokes("/ H e a d i n g enter");
    cx.executor().run_until_parked();
    cx.simulate_keystrokes("c c n e w escape");
    assert_eq!(cx.buffer_text(), "above\nnew\nfold start\nfold end\nafter");
}

#[gpui::test]
async fn test_native_heading_unicode_and_inline_markup(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## **άλφα** мир 🌿\nbody").await;
    assert_eq!(cx.display_text(), "above\nάλφα мир 🌿\nbody");
    cx.simulate_keystrokes("d d");
    assert_eq!(cx.buffer_text(), "## **άλφα** мир 🌿\nbody");
    cx.simulate_keystrokes("u");
    assert_eq!(cx.buffer_text(), "above\n## **άλφα** мир 🌿\nbody");
}

#[gpui::test]
async fn test_native_heading_search_visual_yank(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("/ H e a d i n g enter");
    cx.executor().run_until_parked();
    cx.simulate_keystrokes("shift-v y p");
    assert_eq!(cx.buffer_text(), "above\n## Heading\n## Heading\nbody");
}

#[gpui::test]
async fn test_native_heading_search_visual_change(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇabove\n## Heading\nbody").await;
    cx.simulate_keystrokes("/ H e a d i n g enter");
    cx.executor().run_until_parked();
    cx.simulate_keystrokes("shift-v c n e w escape");
    assert_eq!(cx.buffer_text(), "above\nnew\nbody");
}

#[gpui::test]
async fn test_block_quote_delete_preceding_blank_line(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(
        cx,
        "Before\nˇ\n> Quoted paragraph\n>\n> Attribution\n\nAfter",
    )
    .await;
    cx.simulate_keystrokes("d d");
    assert_eq!(
        cx.buffer_text(),
        "Before\n> Quoted paragraph\n>\n> Attribution\n\nAfter"
    );
}

#[gpui::test]
async fn test_block_quote_enter_from_below(cx: &mut gpui::TestAppContext) {
    let text = "Before\n\n> text\n>\n>\n>\n> line\nˇ\nAfter";
    let mut cx = markdown_context(cx, text).await;
    for (keys, expected_row) in [
        ("k", 6),
        ("g k", 6),
        ("up", 6),
        ("2 k", 5),
        ("shift-v k", 6),
    ] {
        cx.set_state(text, Mode::Normal);
        cx.executor().run_until_parked();
        cx.simulate_keystrokes(keys);
        cx.executor().run_until_parked();
        let row = cx.update_editor(|editor, _, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor
                .selections
                .newest_anchor()
                .head()
                .to_point(&snapshot)
                .row
        });
        assert_eq!(
            row, expected_row,
            "motion {keys} must enter at the requested source row"
        );
    }
}

#[gpui::test]
async fn test_commonmark_quote_boundary_editing(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇ").await;
    for quote in [
        ">",
        ">\n>\n>",
        "> text\n>",
        "> text\n> line",
        "> text\n>\n> line",
        "> text\n> \n> line",
        "> text\n>\n>\n>\n> line",
        "> text\n\n> line",
        "> text\n>> nested",
        "> text\n>>",
        "> text\n\n>",
        ">\n>text",
    ] {
        let original = format!("Before\n\n{quote}\n\nAfter");
        for (state, keys, expected_row) in [
            (format!("Before\nˇ\n{quote}\n\nAfter"), "j", 2),
            (
                format!("Before\n\n{quote}\nˇ\nAfter"),
                "k",
                1 + quote.lines().count() as u32,
            ),
        ] {
            cx.set_state(&state, Mode::Normal);
            cx.executor().run_until_parked();
            cx.simulate_keystrokes(keys);
            let row = cx.update_editor(|editor, _, cx| {
                editor
                    .selections
                    .newest_anchor()
                    .head()
                    .to_point(&editor.buffer().read(cx).snapshot(cx))
                    .row
            });
            assert_eq!(row, expected_row, "{keys} into {quote:?}");
            assert_eq!(cx.buffer_text(), original);
            cx.simulate_keystrokes(if keys == "j" { "k" } else { "j" });
            let row = cx.update_editor(|editor, _, cx| {
                editor
                    .selections
                    .newest_anchor()
                    .head()
                    .to_point(&editor.buffer().read(cx).snapshot(cx))
                    .row
            });
            assert_eq!(
                row,
                if keys == "j" {
                    1
                } else {
                    2 + quote.lines().count() as u32
                },
                "leave {quote:?}"
            );
            assert_eq!(cx.buffer_text(), original);
        }
        for (state, expected) in [
            (
                format!("Before\nˇ\n{quote}\n\nAfter"),
                format!("Before\n{quote}\n\nAfter"),
            ),
            (
                format!("Before\n\n{quote}\nˇ\nAfter"),
                format!("Before\n\n{quote}\nAfter"),
            ),
        ] {
            cx.set_state(&state, Mode::Normal);
            cx.executor().run_until_parked();
            cx.simulate_keystrokes("d d");
            assert_eq!(cx.buffer_text(), expected, "dd adjacent to {quote:?}");
            cx.simulate_keystrokes("u");
            assert_eq!(cx.buffer_text(), original, "undo beside {quote:?}");
        }
    }
}

#[gpui::test]
async fn test_quote_linewise_boundaries_preserve_source(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇ").await;
    for quote in [">", "> first\n>\n> last", "> first\n>> nested"] {
        let state = format!("Before\nˇremove\n{quote}\n\nAfter");
        for (keys, replacement) in [("c c n e w escape", "new"), ("y y p", "remove\nremove")] {
            cx.set_state(&state, Mode::Normal);
            cx.executor().run_until_parked();
            cx.simulate_keystrokes(keys);
            assert_eq!(
                cx.buffer_text(),
                format!("Before\n{replacement}\n{quote}\n\nAfter"),
                "{keys} beside {quote:?}"
            );
        }
        cx.set_state(&state, Mode::Normal);
        cx.executor().run_until_parked();
        cx.simulate_keystrokes("shift-v d");
        assert_eq!(
            cx.buffer_text(),
            format!("Before\n{quote}\n\nAfter"),
            "visual-line delete beside {quote:?}"
        );
        cx.set_state(&state, Mode::Normal);
        cx.executor().run_until_parked();
        cx.simulate_keystrokes("2 d d");
        let remaining = quote
            .split_once('\n')
            .map_or(String::new(), |(_, rest)| format!("{rest}\n"));
        assert_eq!(
            cx.buffer_text(),
            format!("Before\n{remaining}\nAfter"),
            "counted delete beside {quote:?}"
        );
        cx.set_state(&state, Mode::Normal);
        cx.executor().run_until_parked();
        cx.simulate_keystrokes("j shift-v k d");
        assert_eq!(
            cx.buffer_text(),
            format!("Before\n{remaining}\nAfter"),
            "reversed visual-line delete beside {quote:?}"
        );
    }
}

/// The note after each of `cases`: where it starts, the keys, and what is
/// left.
async fn assert_edits(cases: &[(&str, &str, &str)], cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇ").await;
    let mut wrong = Vec::new();
    for (state, keys, expected) in cases {
        cx.set_state(state, Mode::Normal);
        cx.executor().run_until_parked();
        cx.simulate_keystrokes(keys);
        cx.executor().run_until_parked();
        let text = cx.buffer_text();
        if text != *expected {
            wrong.push(format!("{keys} in {state:?}: {text:?}, not {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// All of a widget is one place on the page, and so is the line break above
/// or below the lines that go.
#[gpui::test]
async fn test_lines_beside_a_widget_go_without_it(cx: &mut gpui::TestAppContext) {
    const CODE: &str = "aa\none\n```\ncode\n```\nˇafter";
    const CALLOUT: &str = "aa\n\n> [!note] t\n> more\nˇ\nafter";
    assert_edits(
        &[
            (CODE, "d d", "aa\none\n```\ncode\n```"),
            (CODE, "shift-v d", "aa\none\n```\ncode\n```"),
            (CODE, "d shift-g", "aa\none\n```\ncode\n```"),
            (CODE, "x", "aa\none\n```\ncode\n```\nfter"),
            (CALLOUT, "d shift-g", "aa\n\n> [!note] t\n> more"),
            (CALLOUT, "d b", "aa\n\n> [!note] t\n> \n\nafter"),
            (CALLOUT, "d d", "aa\n\n> [!note] t\n> more\nafter"),
            (
                "ˇaa\n> [!note] t\n> more\n\nafter\nend",
                "d d",
                "> [!note] t\n> more\n\nafter\nend",
            ),
            (
                "ˇaa\n> [!note] t\n> more\n\nafter\nend",
                "y y shift-p",
                "aa\naa\n> [!note] t\n> more\n\nafter\nend",
            ),
            // The paragraph goes on in the callout.
            (
                "ˇaa\n> [!note] t\n> more\n\nafter\nend",
                "c i p x escape",
                "x\n\nafter\nend",
            ),
        ],
        cx,
    )
    .await;
}

/// The widget is the next row on the page, so a motion that lands on it takes
/// all of it.
#[gpui::test]
async fn test_a_motion_onto_a_widget_takes_all_of_it(cx: &mut gpui::TestAppContext) {
    const ABOVE_CALLOUT: &str = "ˇaa\n> [!note] t\n> more\n\nafter\nend";
    const ABOVE_FORMULA: &str = "aa\nˇone\n$$\nx\n$$\nafter\nend\n";
    const BELOW_FORMULA: &str = "aa\none\n$$\nx\n$$\nˇafter\nend\n";
    assert_edits(
        &[
            (ABOVE_CALLOUT, "c j x escape", "x\n\nafter\nend"),
            (ABOVE_CALLOUT, "d j", "\nafter\nend"),
            (
                ABOVE_CALLOUT,
                "d j shift-p",
                "aa\n> [!note] t\n> more\n\nafter\nend",
            ),
            (
                ABOVE_CALLOUT,
                "y j shift-p",
                "aa\n> [!note] t\n> more\naa\n> [!note] t\n> more\n\nafter\nend",
            ),
            (ABOVE_FORMULA, "2 c c x escape", "aa\nx\nafter\nend\n"),
            (ABOVE_FORMULA, "2 d d", "aa\nafter\nend\n"),
            (ABOVE_FORMULA, "d j", "aa\nafter\nend\n"),
            (
                ABOVE_FORMULA,
                "d j shift-p",
                "aa\none\n$$\nx\n$$\nafter\nend\n",
            ),
            (BELOW_FORMULA, "d k", "aa\none\nend\n"),
            (
                "aa\n\nˇ| a |\n| - |\n| 1 |\n\nend\n",
                "d d",
                "aa\n\n\nend\n",
            ),
        ],
        cx,
    )
    .await;
}

#[gpui::test]
async fn test_a_motion_past_a_hidden_comment_leaves_it(cx: &mut gpui::TestAppContext) {
    assert_edits(
        &[
            (
                "one\ntwo\n%%secret%%\n\nthree\nfour\nˇ\nfive\n",
                "d {",
                "one\ntwo\n%%secret%%\n\nfive\n",
            ),
            (
                "one\ntwo\n%%secret%%\nthree\nfour\nfiveˇ\nsix\n",
                "3 d d",
                "one\ntwo\n%%secret%%\nthree\nfour",
            ),
            (
                "ˇone\ntwo\nthree\nfour\n%%secret%%\nfive\n",
                "4 d d",
                "%%secret%%\nfive\n",
            ),
        ],
        cx,
    )
    .await;
}

fn set_drawn(is_drawn: bool, cx: &mut VimTestContext) {
    cx.update_global(|store: &mut settings::SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings
                .markdown_live_preview
                .get_or_insert_default()
                .enabled = Some(is_drawn);
        });
    });
}

/// The note after `keys`, and what a paste would write.
fn edited(state: &str, keys: &str, cx: &mut VimTestContext) -> (String, Option<String>) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("clip".into()));
    cx.set_state(state, Mode::Normal);
    cx.executor().run_until_parked();
    // Two spaces are a pause, in which a search finds its matches.
    for keys in keys.split("  ") {
        cx.simulate_keystrokes(keys);
    }
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    (cx.buffer_text(), copied)
}

/// All of `keys` do to all of `states` what they do with the preview off.
async fn assert_edits_match_the_source(
    states: &[impl AsRef<str>],
    keys: &[&str],
    cx: &mut gpui::TestAppContext,
) {
    let mut cx = markdown_context(cx, "ˇ").await;
    // All of one kind first, so that the preview is switched only once.
    let [expected, drawn] = [false, true].map(|is_drawn| {
        set_drawn(is_drawn, &mut cx);
        let mut edits = Vec::new();
        for state in states {
            for keys in keys {
                edits.push(edited(state.as_ref(), keys, &mut cx));
            }
        }
        edits
    });
    let rows = states
        .iter()
        .flat_map(|state| keys.iter().map(move |keys| (state.as_ref(), keys)));
    let wrong = rows
        .zip(expected.into_iter().zip(drawn))
        .filter(|(_, (expected, edited))| edited != expected)
        .map(|((state, keys), (expected, edited))| {
            format!("{keys} in {state:?}: {edited:?}, not {expected:?}")
        })
        .collect::<Vec<_>>();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const WIDGETS: [&str; 5] = [
    "![[p1.png]]",
    "| a | b |\n| - | - |\n| 1 | 2 |",
    "> [!note] t 1\n> more",
    "```\ncode 1\n```",
    "$$\nx 1\n$$",
];

/// On a blank line the character under the cursor is the line break, and all
/// of the widget below is where it ends.
#[gpui::test]
async fn test_selecting_a_blank_line_leaves_the_widget_below(cx: &mut gpui::TestAppContext) {
    let states = WIDGETS[..3]
        .iter()
        .map(|widget| format!("a\nˇ\n{widget}\n\nend"))
        .collect::<Vec<_>>();
    assert_edits_match_the_source(
        &states,
        &[
            "shift-v d",
            "shift-v y",
            "shift-v p",
            "shift-v >",
            "shift-v ctrl-a",
            "shift-v shift-u",
            "shift-v k d",
            "v d",
            "v y",
            "v ~",
        ],
        cx,
    )
    .await;
}

/// These work out what they change before they open a transaction.
#[gpui::test]
async fn test_selecting_a_line_break_leaves_the_widget_below(cx: &mut gpui::TestAppContext) {
    let states = WIDGETS[..3]
        .iter()
        .map(|widget| format!("wˇord 1\n{widget}\n\nend"))
        .collect::<Vec<_>>();
    assert_edits_match_the_source(
        &states,
        &[
            "v $ ~",
            "v $ shift-u",
            "v $ g ?",
            "v $ ctrl-a",
            "v $ y",
            "v $ d",
        ],
        cx,
    )
    .await;
}

/// What Vim takes in a note that is drawn is what it takes in its plain source,
/// for a selection that begins in a drawing.
#[gpui::test]
async fn test_vim_selects_the_same_text_from_a_drawing(cx: &mut gpui::TestAppContext) {
    let states = WIDGETS[..2]
        .iter()
        .flat_map(|widget| {
            let (first, rest) = widget.split_at(1);
            [format!("{first}ˇ{rest}\na"), format!("a\n\nˇ{widget}")]
        })
        .chain([WIDGETS[2], WIDGETS[4]].map(|widget| format!("a\nˇ{widget}")))
        .collect::<Vec<_>>();
    assert_edits_match_the_source(
        &states,
        &[
            "v ~",
            "v l d .",
            "v j d",
            "v k d",
            "v j k d",
            "v j k c escape",
            "v o l d",
            "ctrl-v j l d",
            "v $ d",
            "v l escape g v d",
        ],
        cx,
    )
    .await;
}

/// The same for one that goes into a drawing from above, also when several
/// commands run in one go. A `j` that lands on a table is a motion of its own:
/// it takes all of the table.
#[gpui::test]
async fn test_vim_selects_the_same_text_into_a_drawing(cx: &mut gpui::TestAppContext) {
    assert_edits_match_the_source(
        &[
            "aˇa cd\n![[p1.png]]\nend",
            "aˇa cd\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\nend",
        ],
        &[
            "v e e e d .",
            "ctrl-v e e e d .",
            "v j d",
            "v / 1  enter d",
            "v e e e escape g v d",
            "q q v e e e d q u @ q",
            "q q v j d q u @ q",
        ],
        cx,
    )
    .await;
}

/// To the reader a table that is drawn is one row, and `d d` takes all of it.
/// So does a selection of lines, which goes on below it with the next `j`.
#[gpui::test]
async fn test_a_line_selection_takes_a_drawn_table_whole(cx: &mut gpui::TestAppContext) {
    const ABOVE: &str = "aa\noˇne\n| a |\n| - |\n| 1 |\n\nafter\nend\n";
    const ON: &str = "aa\none\nˇ| a |\n| - |\n| 1 |\n\nafter\nend\n";
    const BELOW: &str = "aa\none\n| a |\n| - |\n| 1 |\nˇ\nafter\nend\n";
    assert_edits(
        &[
            (
                ABOVE,
                "shift-v d",
                "aa\n| a |\n| - |\n| 1 |\n\nafter\nend\n",
            ),
            (ABOVE, "shift-v j d", "aa\n\nafter\nend\n"),
            (ABOVE, "shift-v j j d", "aa\nafter\nend\n"),
            (
                ABOVE,
                "shift-v j k d",
                "aa\n| a |\n| - |\n| 1 |\n\nafter\nend\n",
            ),
            (ON, "shift-v d", "aa\none\n\nafter\nend\n"),
            (ON, "shift-v j d", "aa\none\nafter\nend\n"),
            (ON, "shift-v k d", "aa\n\nafter\nend\n"),
            (BELOW, "shift-v k d", "aa\none\nafter\nend\n"),
            (BELOW, "shift-v k k d", "aa\nafter\nend\n"),
        ],
        cx,
    )
    .await;
}

/// Selecting and copying are no edits, so what the sheet covers stays covered.
#[gpui::test]
async fn test_selecting_leaves_the_sheet_where_it_is(cx: &mut gpui::TestAppContext) {
    const NOTE: &str = "one\n%%secret%%\ntˇwo\n\nthree\n%%more%%\n\nfour";
    let mut cx = markdown_context(cx, NOTE).await;
    cx.dispatch_action(markdown_live_preview::ToggleSheet);
    cx.executor().run_until_parked();
    assert_eq!(cx.display_text(), "one\ntwo");
    for (keys, copied) in [
        ("v", None),
        ("$", None),
        ("escape", None),
        ("shift-v", None),
        ("y", Some("two\n")),
        // The page ends with this line.
        ("v $ y", Some("two")),
    ] {
        cx.simulate_keystrokes(keys);
        cx.executor().run_until_parked();
        assert_eq!(cx.display_text(), "one\ntwo", "after {keys}");
        if let Some(copied) = copied {
            let text = cx.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(text.as_deref(), Some(copied), "after {keys}");
        }
    }
    // The sheet lifts for an edit, and the comment is source all the same.
    cx.simulate_keystrokes("shift-v d");
    cx.executor().run_until_parked();
    assert_eq!(
        cx.buffer_text(),
        "one\n%%secret%%\n\nthree\n%%more%%\n\nfour"
    );
}

/// All the lines of a widget are one row, and the block has to get past it.
#[gpui::test]
async fn test_a_visual_block_goes_past_a_widget(cx: &mut gpui::TestAppContext) {
    let states = WIDGETS.map(|widget| format!("oˇne\n\n{widget}\n\ntwo\n\nend"));
    assert_edits_match_the_source(
        &states,
        &[
            "ctrl-v shift-g escape x",
            "ctrl-v } } } d",
            "ctrl-v shift-g d",
            "v shift-g ctrl-v d",
        ],
        cx,
    )
    .await;
}

/// Scrolling goes by what is drawn, so here the block has a widget to pass.
#[gpui::test]
async fn test_a_visual_block_scrolls_past_a_widget(cx: &mut gpui::TestAppContext) {
    let mut cx = markdown_context(cx, "ˇ").await;
    for widget in WIDGETS {
        cx.set_state(&format!("oˇne\n\n{widget}\n\ntwo\n\nend"), Mode::Normal);
        cx.executor().run_until_parked();
        cx.simulate_keystrokes("ctrl-v ctrl-d");
        cx.executor().run_until_parked();
        let last_row = cx.update_editor(|editor, _, cx| {
            let snapshot = editor.display_snapshot(cx);
            let selections = editor.selections.all::<language::Point>(&snapshot);
            selections.last().map(|selection| selection.end.row)
        });
        let widget_end = 2 + widget.lines().count() as u32;
        assert!(last_row > Some(widget_end), "{widget:?}: {last_row:?}");
        cx.simulate_keystrokes("escape");
    }
}

#[gpui::test]
async fn test_the_end_of_a_line_is_before_a_comment_on_the_last_one(cx: &mut gpui::TestAppContext) {
    assert_edits_match_the_source(
        &[
            "aa\nbˇb\n%%secret%%",
            "aa\nbˇb\n^name",
            "aa\nbˇb\n%%one\ntwo%%",
            "aa\nbˇb\n%%secret%%\n![[p.png]]\n",
        ],
        &[
            "shift-a x escape",
            "$ a x escape",
            "o x escape",
            "$ x",
            "v $ d",
            "shift-v d",
            "shift-d",
            "shift-c x escape",
        ],
        cx,
    )
    .await;
}

// SUZURI: Vim selects matches directly, without dispatching the editor's selection actions.
#[gpui::test]
async fn vim_matches_in_a_property_delimiter_show_before_the_edit(cx: &mut gpui::TestAppContext) {
    use editor::display_map::DisplayRow;

    let mut cx = markdown_context(cx, "ˇ").await;
    for (body, keys) in [
        ("ˇ---", "g l"),
        ("ˇ---", "v l l g l"),
        ("--ˇ-", "v g l"),
        ("ˇ---", "g shift-l"),
        ("ˇ---", "v l l 2 g shift-l"),
    ] {
        let state = format!("---\ntitle: One\ncourse: Statics\n---\nBody {body} text.\n");
        for edit in ["d", "c X escape"] {
            let [plain, drawn] = [false, true].map(|preview| {
                set_drawn(preview, &mut cx);
                cx.set_state(&state, Mode::Normal);
                cx.executor().run_until_parked();
                let card = cx.update_editor(|editor, _, cx| {
                    editor.display_snapshot(cx).is_block_line(DisplayRow(0))
                });
                assert_eq!(card, preview);
                cx.simulate_keystrokes(keys);
                cx.executor().run_until_parked();
                let ranges = cx.update_editor(|editor, _, cx| {
                    assert!(
                        !editor.display_snapshot(cx).is_block_line(DisplayRow(0)),
                        "{body} {keys}"
                    );
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    editor
                        .selections
                        .disjoint_anchors()
                        .iter()
                        .map(|selection| {
                            selection.start.to_point(&snapshot)..selection.end.to_point(&snapshot)
                        })
                        .collect::<Vec<_>>()
                });
                assert!(cx.display_text().contains("title: One"), "{body} {keys}");
                assert!(ranges.len() >= 2, "{body} {keys}");
                cx.simulate_keystrokes(edit);
                cx.executor().run_until_parked();
                (ranges, cx.buffer_text())
            });
            assert_eq!(drawn, plain, "{body} {keys} {edit}");
        }
    }
}

// SUZURI: Anchor each delimiter search at the start of the buffer so the closing one cannot win.
#[gpui::test]
async fn vim_search_selection_at_opening_properties(cx: &mut gpui::TestAppContext) {
    use editor::display_map::DisplayRow;
    use language::Point;

    let mut cx = markdown_context(cx, "ˇ").await;
    let state = "---\ntitle: One\ncourse: Statics\n---\nˇBody text.\n";
    let note = state.replace('ˇ', "");
    for preview in [false, true] {
        set_drawn(preview, &mut cx);
        for (query, target, row) in [
            ("z z z", "", 0),
            ("\\ A -", "-", 0),
            ("\\ A - -", "--", 0),
            ("\\ A - - -", "---", 0),
            ("t i t l e", "title", 1),
        ] {
            for keys in ["g n", "g shift-n"] {
                for (edit, replacement) in [("d", ""), ("c X escape", "X")] {
                    cx.set_state(state, Mode::Normal);
                    cx.executor().run_until_parked();
                    let card = cx.update_editor(|editor, _, cx| {
                        editor.display_snapshot(cx).is_block_line(DisplayRow(0))
                    });
                    assert_eq!(card, preview);
                    cx.simulate_keystrokes(&format!("/ {query} enter"));
                    cx.executor().run_until_parked();
                    let found = cx.workspace(|workspace, _, cx| {
                        workspace
                            .active_pane()
                            .read(cx)
                            .toolbar()
                            .read(cx)
                            .item_of_type::<search::BufferSearchBar>()
                            .expect("search bar")
                            .read(cx)
                            .has_active_match()
                    });
                    assert_eq!(found, !target.is_empty(), "{query}");
                    cx.simulate_keystrokes(keys);
                    cx.executor().run_until_parked();
                    let range = cx.update_editor(|editor, _, cx| {
                        if found {
                            assert!(
                                !editor.display_snapshot(cx).is_block_line(DisplayRow(0)),
                                "{query} {keys}"
                            );
                        }
                        let snapshot = editor.buffer().read(cx).snapshot(cx);
                        assert_eq!(editor.selections.count(), 1);
                        let selection = editor.selections.newest_anchor();
                        selection.start.to_point(&snapshot)..selection.end.to_point(&snapshot)
                    });
                    if !found {
                        assert!(range.is_empty());
                        assert_eq!(cx.buffer_text(), note);
                        continue;
                    }
                    assert_eq!(
                        range,
                        Point::new(row, 0)..Point::new(row, target.len() as u32),
                        "{query} {keys}"
                    );
                    assert!(cx.display_text().contains("title: One"), "{query} {keys}");
                    cx.simulate_keystrokes(edit);
                    cx.executor().run_until_parked();
                    assert_eq!(
                        cx.buffer_text(),
                        note.replacen(target, replacement, 1),
                        "{query} {keys} {edit}"
                    );
                }
            }
        }
    }
}

// SUZURI: Finish the search and draw the page before selecting its match.
#[gpui::test]
async fn vim_search_selection_on_a_drawn_card(cx: &mut gpui::TestAppContext) {
    use editor::display_map::DisplayRow;
    use language::Point;

    fn settle(cx: &mut VimTestContext) {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        cx.executor().run_until_parked();
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.executor().run_until_parked();
    }

    fn press(cx: &mut VimTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        settle(cx);
    }

    let mut cx = markdown_context(cx, "ˇ").await;
    let state = "ˇ---\ntitle: One\ncourse: Statics\n---\nBody --- text.\n";
    let note = state.replace('ˇ', "");
    for preview in [true, false] {
        set_drawn(preview, &mut cx);
        for (search, target, close, motion, edit) in [
            ("\\ A - - -", "---", false, "n", "c X escape"),
            ("\\ A - - -", "---", false, "n", "d"),
            ("\\ A - - -", "---", false, "n", "y"),
            ("\\ A - - -", "---", true, "n", "d"),
            ("\\ A - - -", "---", false, "shift-n", "d"),
            ("t e x t", "text", false, "n", "c X escape"),
        ] {
            cx.set_state(state, Mode::Normal);
            settle(&mut cx);
            press(&mut cx, "escape 5 shift-g 0 f -");
            cx.update_editor(|editor, _, cx| {
                let map = editor.display_snapshot(cx);
                assert_eq!(map.is_block_line(DisplayRow(0)), preview);
                let caret = editor.selections.newest_anchor().head();
                assert_eq!(caret.to_point(map.buffer_snapshot()), Point::new(4, 5));
            });
            press(&mut cx, "/");
            press(&mut cx, search);
            press(&mut cx, "enter");
            if close {
                press(&mut cx, "/");
                press(&mut cx, "escape");
            }
            assert_eq!(cx.mode(), Mode::Normal, "{search} after Enter");
            press(&mut cx, "g");
            press(&mut cx, motion);
            assert_eq!(cx.mode(), Mode::Visual);
            if target == "---" {
                assert!(cx.display_text().contains("title: One"));
            }
            cx.update_editor(|editor, _, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let range = editor.selections.newest_anchor().range();
                assert_eq!(snapshot.text_for_range(range).collect::<String>(), target);
            });
            press(&mut cx, edit);
            if edit == "y" {
                let copied = cx.read_from_clipboard().and_then(|item| item.text());
                assert_eq!(copied.as_deref(), Some(target));
            } else {
                let replacement = if edit == "d" { "" } else { "X" };
                assert_eq!(cx.buffer_text(), note.replacen(target, replacement, 1));
                press(&mut cx, "u");
            }
            assert_eq!(cx.buffer_text(), note);
        }
    }
}
