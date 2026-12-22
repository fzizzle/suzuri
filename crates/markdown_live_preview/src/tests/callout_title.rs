use super::*;
use crate::callout_title::as_paragraph;
use gpui::EntityInputHandler as _;

fn bounds_of(selector: &'static str, cx: &mut EditorTestContext) -> gpui::Bounds<gpui::Pixels> {
    cx.cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not rendered"))
}

/// Where the text at `offset` is drawn.
fn text_bounds(
    editor: &Entity<Editor>,
    offset: usize,
    cx: &mut EditorTestContext,
) -> gpui::Bounds<gpui::Pixels> {
    editor.update_in(&mut cx.cx, |editor, window, cx| {
        let element_bounds = *editor.last_bounds().expect("the editor is drawn");
        editor
            .bounds_for_range(offset..offset, element_bounds, window, cx)
            .expect("the text has a position")
    })
}

fn assert_same_left(actual: gpui::Pixels, expected: gpui::Pixels, what: &str) {
    assert!(
        (actual - expected).abs() <= gpui::px(1.),
        "{what} starts at {actual:?}, not {expected:?}"
    );
}

#[gpui::test]
async fn test_callout_title_math_is_typeset(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for fold in ["-", "+", ""] {
        cx.set_state(&format!(
            "ˇplain line\n\n> [!note]{fold} Area $\\pi r^2$ of a disc\n> Body.\n"
        ));
        cx.executor().run_until_parked();

        let expected = MathKey {
            source: r"\pi r^2".into(),
            style: MathStyle::Inline,
        };
        cx.update_editor(|editor, _, cx| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            assert_eq!(addon.applied_blocks.len(), 1);
            assert!(addon.applied_blocks[0].math_keys == [expected.clone()]);
            assert!(addon.math_keys.contains(&expected));
            assert!(matches!(
                cx.global::<MathCache>().entries.get(&expected),
                Some(MathEntry::Ready { .. })
            ));
        });

        let before = bounds_of(
            r"mdlp-callout-title-Area $\pi r^2$ of a disc-piece-0",
            &mut cx,
        );
        let formula = bounds_of(
            r"mdlp-callout-title-Area $\pi r^2$ of a disc-piece-1",
            &mut cx,
        );
        let after = bounds_of(
            r"mdlp-callout-title-Area $\pi r^2$ of a disc-piece-2",
            &mut cx,
        );
        assert!(before.right() <= formula.left() && formula.right() <= after.left());
        assert!(
            (formula.center().y - after.center().y).abs() <= gpui::px(2.),
            "the formula {formula:?} is on the line of the text {after:?}"
        );
    }
}

#[gpui::test]
async fn test_a_folded_callout_takes_one_row(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    // The last three draw two to eight pixels taller than a line of text.
    for (title, selector) in [
        ("Plain", "mdlp-callout-title-Plain"),
        ("**Bold** `code`", "mdlp-callout-title-**Bold** `code`"),
        ("$x$ alone", "mdlp-callout-title-$x$ alone"),
        (
            r"Work $\int_a^b f\,dx$",
            r"mdlp-callout-title-Work $\int_a^b f\,dx$",
        ),
        (
            r"Square $\left(\frac{a}{b}\right)^2$",
            r"mdlp-callout-title-Square $\left(\frac{a}{b}\right)^2$",
        ),
        (
            r"Ratio $\frac{\sigma_1^2}{X_t^2}$",
            r"mdlp-callout-title-Ratio $\frac{\sigma_1^2}{X_t^2}$",
        ),
    ] {
        let source = format!("> [!note]- {title}\n> Hidden.\n> Hidden too.");
        assert_eq!(
            callout_height_estimate(&source, CalloutSyntax::Quote, true),
            1
        );
        cx.set_state(&format!("ˇplain line\n\n{source}\n\nafter"));
        cx.executor().run_until_parked();

        let (height, line_height) = first_block_height(&mut cx);
        let drawn = bounds_of(selector, &mut cx);
        assert_eq!(height, line_height, "{title} is drawn {drawn:?}");
        let editor = cx.editor.clone();
        let row_center = text_bounds(&editor, 0, &mut cx).center().y + line_height * 2.;
        assert!(
            (drawn.center().y - row_center).abs() <= gpui::px(1.),
            "{title} is centered at {:?} in a row centered at {row_center:?}",
            drawn.center().y
        );
    }

    cx.set_state("ˇplain line\n\n> [!note] Outer\n> > [!tip]- Inner\n> > Hidden.\n>\n> After.\n");
    let body = only_callout_body(&mut cx);
    let (height, line_height) = editor_first_block_height(&body, &mut cx.cx);
    assert_eq!(height, line_height, "a folded callout in another");
}

#[gpui::test]
async fn test_callout_title_aligns_with_text(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for fold in ["-", "+", ""] {
        cx.set_state(&format!(
            "ˇplain line\n\n> [!note]{fold} Aligned\n> Body text.\n"
        ));
        cx.executor().run_until_parked();
        let editor = cx.editor.clone();
        let text = text_bounds(&editor, 0, &mut cx).left();
        assert_same_left(
            bounds_of("mdlp-callout-title-Aligned", &mut cx).left(),
            text,
            "the title",
        );
        if fold != "-" {
            let body = only_callout_body(&mut cx);
            assert_same_left(text_bounds(&body, 0, &mut cx).left(), text, "the body");
        }
    }
}

#[gpui::test]
fn test_only_warnings_keep_colour(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        let colors = cx.theme().colors().clone();
        let status = cx.theme().status().clone();
        for kind in [
            CalloutKind::Note,
            CalloutKind::Abstract,
            CalloutKind::Todo,
            CalloutKind::Tip,
            CalloutKind::Success,
            CalloutKind::Question,
            CalloutKind::Example,
            CalloutKind::Quote,
        ] {
            assert_eq!(kind.title_color(false, cx), colors.editor_foreground);
            assert_eq!(kind.title_color(true, cx), colors.text_muted);
            assert!(!kind.is_alert(), "{kind:?} is quiet when folded");
        }
        for (kind, color) in [
            (CalloutKind::Warning, status.warning),
            (CalloutKind::Failure, status.error),
            (CalloutKind::Danger, status.error),
        ] {
            assert_eq!(kind.title_color(false, cx), color);
            assert_eq!(kind.title_color(true, cx), color);
            assert!(kind.is_alert(), "{kind:?} stays bold when folded");
        }
    });
}

#[gpui::test]
async fn test_a_nested_callout_has_a_side_line(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(indoc::indoc! {"
        ˇplain line

        > [!note] Outer
        > > [!tip] Inner
        > > Text.

        > [!summary] Formulas
        > Text.
    "});
    let editor = cx.editor.clone();
    callout_body_editors(&editor, &mut cx.cx);

    // The line is one pixel, with twelve between it and the text.
    let text = text_bounds(&editor, 0, &mut cx).left();
    for (selector, inset) in [
        ("mdlp-callout-title-Outer", 0.),
        ("mdlp-callout-title-Inner", 13.),
        ("mdlp-callout-title-Formulas", 13.),
    ] {
        assert_same_left(
            bounds_of(selector, &mut cx).left(),
            text + gpui::px(inset),
            selector,
        );
    }
    for kind in [CalloutKind::Note, CalloutKind::Warning, CalloutKind::Quote] {
        assert!(!kind.has_side_line());
    }
}

#[gpui::test]
async fn test_quarto_callouts_look_like_the_others(cx: &mut TestAppContext) {
    let (editor, _fs, cx) = markdown_vault_test_context(
        cx,
        &[(
            "Paper.qmd",
            indoc::indoc! {r#"
                Intro line.

                ::: {.callout-note collapse="true" title="Folded $x$"}
                Hidden.
                :::

                :::: {.callout-note title="Outer"}
                ::: {.callout-tip title="Inner"}
                Text.
                :::
                ::::
            "#},
        )],
        "Paper.qmd",
    )
    .await;
    callout_body_editors(&editor, cx);

    let (height, line_height) = editor_first_block_height(&editor, cx);
    assert_eq!(height, line_height);
    let left = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} was not rendered"))
            .left()
    };
    let folded = left("mdlp-callout-title-Folded $x$", cx);
    assert_same_left(left("mdlp-callout-title-Outer", cx), folded, "the title");
    assert_same_left(
        left("mdlp-callout-title-Inner", cx),
        folded + gpui::px(13.),
        "the nested title",
    );
}

#[gpui::test]
async fn test_callout_title_draws_inline_markdown(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let mut width = |state: &str, selector: &'static str| {
        cx.set_state(state);
        cx.executor().run_until_parked();
        bounds_of(selector, &mut cx).size.width
    };
    let plain = width(
        "ˇplain line\n\n> [!note] Key result $x$\n",
        "mdlp-callout-title-Key result $x$-piece-0",
    );
    let marked = width(
        "ˇplain line\n\n> [!note] **Key** `result` $x$\n",
        "mdlp-callout-title-**Key** `result` $x$-piece-0",
    );
    let linked = width(
        "ˇplain line\n\n> [!note] [[Other|Key]] result $x$\n",
        "mdlp-callout-title-[[Other|Key]] result $x$-piece-0",
    );
    for (what, drawn) in [("the emphasis", marked), ("the link", linked)] {
        assert!(
            (drawn - plain).abs() <= gpui::px(1.),
            "{what} is drawn {drawn:?} wide and its text is {plain:?}"
        );
    }
}

#[test]
fn test_title_text_opens_no_block() {
    for text in ["**Key** result", "*a* - b", "3 **parts**", "`x`"] {
        assert_eq!(as_paragraph(text), text);
    }
    for (text, escaped) in [
        ("- *why*", r"\- *why*"),
        ("+ *b*", r"\+ *b*"),
        ("2. **Second** step", r"2\. **Second** step"),
        ("10) *x*", r"10\) *x*"),
        ("# *Heading*", r"\# *Heading*"),
        ("> *quote*", r"\> *quote*"),
        ("***", r"\***"),
        ("[a]: *b*", r"\[a]: *b*"),
    ] {
        assert_eq!(as_paragraph(text), escaped);
    }
}

#[gpui::test]
async fn test_clicking_a_callout_title_with_a_link(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let click = |x: f32, selector: &'static str, cx: &mut EditorTestContext| {
        let title = bounds_of(selector, cx);
        let position = gpui::point(title.left() + gpui::px(x), title.center().y);
        cx.cx
            .simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
        cx.cx
            .simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
        cx.executor().run_until_parked();
    };

    // The link opens without folding the callout, and the text beside it folds.
    let foldable = "mdlp-callout-title-[site](https://example.com) and more words";
    cx.set_state("ˇplain line\n\n> [!note]+ [site](https://example.com) and more words\n> Body.\n");
    cx.executor().run_until_parked();
    assert_eq!(callout_collapse_states(&mut cx), [false]);
    click(5., foldable, &mut cx);
    assert_eq!(cx.cx.opened_url().as_deref(), Some("https://example.com"));
    assert_eq!(callout_collapse_states(&mut cx), [false]);
    click(100., foldable, &mut cx);
    assert_eq!(callout_collapse_states(&mut cx), [true]);
    click(100., foldable, &mut cx);
    assert_eq!(callout_collapse_states(&mut cx), [false]);

    // A title that cannot fold reveals its source, as its body does.
    cx.set_state("ˇplain line\n\n> [!note] [site](https://example.com) and more words\n");
    cx.executor().run_until_parked();
    click(100., foldable, &mut cx);
    assert!(
        cx.display_text().contains("> [!note]"),
        "{}",
        cx.display_text()
    );
}
