use super::*;
use crate::comments::without_comments;
use editor::{
    MultiBufferOffset,
    actions::{SelectAllMatches, SelectNext},
};

/// What the reader sees of `state`, with `ˇ` for the cursor.
async fn shown(state: &str, cx: &mut EditorTestContext) -> String {
    cx.set_state(state);
    cx.executor().run_until_parked();
    cx.display_text()
}

#[gpui::test]
async fn test_comments_are_hidden_until_touched(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    pretty_assertions::assert_eq!(
        shown(
            indoc::indoc! {"
                ˇplain line
                one %%check this%% two
                # Title %%rename%%
                a %%first
                second%% b
            "},
            &mut cx
        )
        .await,
        indoc::indoc! {"
            plain line
            one  two
            Title 
            a  b
        "}
    );

    let display = shown("one %%cheˇck **this**%% two %%not this%%\n", &mut cx).await;
    assert_eq!(display, "one %%check **this**%% two \n");
}

#[gpui::test]
async fn test_a_comment_over_several_lines_leaves_no_gap(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let comment = indoc::indoc! {"
        %%
        # Old title

        - a **point** with $x$

        | a | b |
        | - | - |
        | 1 | 2 |

        > a quote
        %%
    "};
    let note = |before: &str, after: &str| format!("{before}{comment}{after}");

    assert_eq!(
        shown(&note("ˇabove\n", "below\n"), &mut cx).await,
        "above\nbelow\n"
    );
    assert_eq!(applied_block_count(&mut cx), 0, "nothing in it is drawn");

    // On the last line there is no line below to join.
    let at_end = note("ˇabove\n", "");
    assert_eq!(shown(at_end.trim_end(), &mut cx).await, "above");

    // Comments under each other leave no line between them either.
    assert_eq!(
        shown("ˇabove\n%%one%%\n%%two%% %%three%%\nbelow\n", &mut cx).await,
        "above\nbelow\n"
    );

    let touched = note("above\n", "below\n").replacen("Old title", "Old ˇtitle", 1);
    assert_eq!(
        shown(&touched, &mut cx).await,
        note("above\n", "below\n"),
        "a touched comment shows its source as it is written"
    );
}

#[gpui::test]
async fn test_a_comment_beside_widgets_keeps_them(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let rows = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| {
            let snapshot = editor.display_snapshot(cx);
            (0..=snapshot.max_point().row().0)
                .filter(|row| !snapshot.is_block_line(editor::display_map::DisplayRow(*row)))
                .count()
        })
    };
    shown(
        "ˇabove\n\n$$\nx\n$$\n%%note%%\n\n| a |\n| - |\n| 1 |\n",
        &mut cx,
    )
    .await;
    assert_eq!(applied_block_count(&mut cx), 2);
    let with_comment = rows(&mut cx);
    shown("ˇabove\n\n$$\nx\n$$\n\n| a |\n| - |\n| 1 |\n", &mut cx).await;
    assert_eq!(with_comment, rows(&mut cx));
}

/// The source each widget is drawn from.
fn widget_sources(cx: &mut EditorTestContext) -> Vec<String> {
    cx.update_editor(|editor, _, _| {
        let addon = editor
            .addon::<LivePreviewAddon>()
            .expect("live preview is attached");
        addon
            .applied_blocks
            .iter()
            .map(|block| match block.kind {
                BlockRenderKind::Rule => format!("rule {}", block.source),
                _ => block.source.clone(),
            })
            .collect()
    })
}

#[gpui::test]
async fn test_a_rule_under_a_comment_stays_a_rule(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for hidden in ["%%todo%%", "%%\ntodo\n%%", "%%\n\ntodo\n%%", "^name"] {
        shown(&format!("ˇabove\n\n{hidden}\n---\n\nbelow\n"), &mut cx).await;
        assert_eq!(widget_sources(&mut cx), ["rule ---"], "{hidden:?}");
    }
    // Neither a rule nor a heading.
    assert_eq!(
        shown("ˇabove\n\n%%todo%%\n===\n", &mut cx).await,
        "above\n\n===\n"
    );
    assert_eq!(applied_block_count(&mut cx), 0);
}

#[gpui::test]
async fn test_widgets_drawn_from_source_leave_out_comments(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for (source, drawn) in [
        ("<div>a</div>\n%%note%%", "<div>a</div>"),
        // A blank line in its place would end the HTML.
        ("<div>\n%%note%%\n</div>", "<div>\n</div>"),
        ("Title ^name\n---", "Title \n---"),
        ("Title\n%%note%%\n---", "Title\n---"),
    ] {
        shown(&format!("ˇabove\n\n{source}\n\nbelow\n"), &mut cx).await;
        let sources = widget_sources(&mut cx);
        assert_eq!(sources.len(), 1, "{source:?}");
        assert_eq!(sources[0].trim_end(), drawn.trim_end());
    }

    // A click after the comment still lands on the character clicked.
    shown("ˇabove\n\n<div>\n%%note%%\nab</div>\n", &mut cx).await;
    let range = cx.update_editor(|editor, _, _| {
        let addon = editor
            .addon::<LivePreviewAddon>()
            .expect("live preview is attached");
        addon.applied_blocks[0].range.clone()
    });
    let editor = cx.editor.downgrade();
    cx.update(|window, cx| {
        reveal_at_source_index(&editor, &range, "<div>\na".len(), 0, window, cx)
    });
    cx.assert_editor_state("above\n\n<div>\n%%note%%\naˇb</div>\n");
}

#[gpui::test]
async fn test_a_widget_can_have_an_id_or_a_comment_beside_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for line in [
        "$$\nx\n$$ ^eq",
        "$$\nx\n$$ %%todo%%",
        "%%todo%% $$x$$ %%todo%% ^eq",
        "\\[\nx\n\\] ^eq",
        "![[fig.png]] %%todo%%",
        "![a figure](fig.png) ^fig",
        "![[#Section]] %%todo%%",
    ] {
        shown(&format!("ˇabove\n\n{line}\n\n# Section\n"), &mut cx).await;
        assert_eq!(applied_block_count(&mut cx), 1, "{line:?}");
    }
    for line in ["$$x$$ text ^eq", "$$x$$^eq", "$$x$$ %%todo"] {
        shown(&format!("ˇabove\n\n{line}\n"), &mut cx).await;
        assert_eq!(applied_block_count(&mut cx), 0, "{line:?}");
    }
}

#[gpui::test]
async fn test_a_heading_under_a_comment_keeps_its_style(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let style = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| {
            editor
                .display_snapshot(cx)
                .line_style_for_row(editor::display_map::DisplayRow(1))
        })
    };
    shown("ˇabove\n# Title\n", &mut cx).await;
    let alone = style(&mut cx);
    assert!(alone.is_some());
    assert_eq!(
        shown("ˇabove\n%%note%%\n# Title\n", &mut cx).await,
        "above\nTitle\n"
    );
    assert_eq!(style(&mut cx), alone);
}

#[gpui::test]
async fn test_moving_down_onto_a_hidden_comment_reveals_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let hidden = shown("above\nˇ\n%%note%%\n\nbelow\n", &mut cx).await;
    assert_eq!(hidden, "above\n\n\nbelow\n");
    cx.dispatch_action(zed_actions::editor::MoveDown);
    cx.executor().run_until_parked();
    assert_eq!(cx.display_text(), "above\n\n%%note%%\n\nbelow\n");
    cx.assert_editor_state("above\n\nˇ%%note%%\n\nbelow\n");
}

#[gpui::test]
async fn test_percent_signs_in_code_and_math_stay(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let note = indoc::indoc! {"
        ---
        title: a %%b%% c
        ---

        ˇplain line

        `a %%b%% c`

        ```
        %%b%%
        ```

            %%indented%%

        $a %%b%% c$

        $$
        a %%b%% c
        $$

        \\(a %%b%% c\\)
    "};
    shown(note, &mut cx).await;
    let hidden = hidden_texts(&mut cx);
    assert!(!hidden.iter().any(|text| text.contains("%%")), "{hidden:?}");

    assert_eq!(
        shown("ˇx\n\n%%\n```\n%% in code\n```\n%%\ny\n", &mut cx).await,
        "x\n\ny\n"
    );
    // A mark in code does not end a comment that began before it.
    assert_eq!(
        shown("ˇx\n\na %%b `%%` c%% d\n", &mut cx).await,
        "x\n\na  d\n"
    );
}

#[gpui::test]
async fn test_an_unclosed_comment_hides_nothing(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for note in [
        "plain line\n\na %%b c\n\n**d**\n",
        "plain line\n\n%%\nnot closed\n",
    ] {
        shown(&format!("ˇ{note}"), &mut cx).await;
        let hidden = hidden_texts(&mut cx);
        assert!(!hidden.iter().any(|text| text.contains('%')), "{hidden:?}");
    }

    // Percentages in a table and in the text after it are no pair.
    shown(
        "ˇplain line\n\n| a |\n| - |\n| 50%% |\n\nkept 40%% of it\n",
        &mut cx,
    )
    .await;
    assert_eq!(applied_block_count(&mut cx), 1);
    assert!(cx.display_text().contains("kept 40%% of it"));
}

#[gpui::test]
async fn test_block_ids_are_hidden_until_touched(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    assert_eq!(
        shown(
            indoc::indoc! {"
                ˇplain line
                a paragraph ^first-1
                x^2 and `code ^two` stay
                so does a ^caret in a line

                alone on its line

                ^third

                below
            "},
            &mut cx
        )
        .await,
        indoc::indoc! {"
            plain line
            a paragraph 
            x^2 and code ^two stay
            so does a ^caret in a line

            alone on its line


            below
        "}
    );
    assert_eq!(
        shown("a paragraph ^firˇst\n", &mut cx).await,
        "a paragraph ^first\n"
    );
}

/// A match can start inside hidden lines and end where they do. The selection
/// is read before the page is worked out again, so they are still hidden then.
#[gpui::test]
async fn test_a_match_at_the_end_of_hidden_lines_can_be_selected(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for (note, query) in [
        ("tˇop\n\n| a |\n| - |\n\nbb\n^name", "name"),
        ("tˇop\n\n![[p.png]]\n\nbb\n^name", "name"),
        ("tˇop\n\n> [!note] t\n> more\n\nbb\n^name", "name"),
        ("tˇop\n\nbb\n^name\n| a |\n| - |\n", "name"),
        ("tˇop\n\n| a |\n| - |\n\nbb\n%%secret%%", "secret%%"),
        ("tˇop\n\n| a |\n| - |\n\nbb\n%%one\n\ntwo%%", "two%%"),
    ] {
        let display = shown(note, &mut cx).await;
        assert!(!display.contains(query), "{note:?} shows {display:?}");
        assert!(applied_block_count(&mut cx) > 0, "{note:?}");
        cx.update_editor(|editor, window, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let start = snapshot.text().rfind(query).expect("a match");
            let range = MultiBufferOffset(start)..MultiBufferOffset(start + query.len());
            let matches = [snapshot.anchor_after(range.start)..snapshot.anchor_before(range.end)];
            editor.activate_match(0, &matches, SearchToken::default(), window, cx);
            let selected = editor
                .selections
                .newest::<MultiBufferOffset>(&editor.display_snapshot(cx));
            assert_eq!(selected.range(), range, "{note:?}");
        });
        cx.executor().run_until_parked();
        assert!(cx.display_text().contains(query), "{note:?}");
    }
}

#[gpui::test]
async fn test_more_matches_are_added_at_the_end_of_hidden_lines(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    shown("«nameˇ» x\n\n| a |\n| - |\n\nbb\n^name", &mut cx).await;
    cx.dispatch_action(SelectNext::default());
    cx.executor().run_until_parked();
    cx.assert_editor_state("«nameˇ» x\n\n| a |\n| - |\n\nbb\n^«nameˇ»");

    shown("\n%%é😀%%\n![a](a.png)\nˇ%%a%% %%b%%", &mut cx).await;
    cx.dispatch_action(SelectAllMatches);
    cx.executor().run_until_parked();
    cx.assert_editor_state("\n«%%ˇ»é😀«%%ˇ»\n![a](a.png)\n«%%ˇ»a«%%ˇ» «%%ˇ»b«%%ˇ»");
}

#[test]
fn test_table_cells_leave_out_comments() {
    assert_eq!(without_comments("12 %%check%% mm"), "12  mm");
    assert_eq!(without_comments("`%%a%%` 5%%"), "`%%a%%` 5%%");
}

/// The source behind everything hidden but not drawn as something else.
fn hidden_texts(cx: &mut EditorTestContext) -> Vec<String> {
    cx.update_editor(|editor, _, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        extract_markers(editor, cx)
            .expect("markdown buffer should produce markers")
            .inline
            .iter()
            .filter(|marker| matches!(marker.kind, InlineKind::Hide { .. }))
            .map(|marker| snapshot.text_for_range(marker.range.clone()).collect())
            .collect()
    })
}
