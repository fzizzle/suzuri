use super::*;
use crate::callout_title::{
    Marks, TitleContent, TitlePiece, as_paragraph, title_pieces, title_words,
};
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

/// Where each piece of a title with formulas is drawn.
fn piece_bounds(title: &str, cx: &mut EditorTestContext) -> Vec<gpui::Bounds<gpui::Pixels>> {
    (0..)
        .map_while(|index| {
            let selector = format!("mdlp-callout-title-{title}-piece-{index}");
            cx.cx.debug_bounds(selector.leak())
        })
        .collect()
}

#[gpui::test]
async fn test_a_long_folded_title_is_cut_to_one_row(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.cx
        .simulate_resize(gpui::size(gpui::px(500.), gpui::px(1080.)));
    let long = "the only solution of the heat equation with fixed ends and a given start";
    for title in [
        format!("Show that this is {long}"),
        format!("Show that $u$ is {long}"),
        format!("Is {long}, called $u$ here, so that $u + v$ is another one"),
        format!("[Show](https://example.com) that this is {long}"),
        r"Short $\dfrac{a}{b}$".to_string(),
        r"Short $\begin{pmatrix} a & b \\ c & d \\ e & f \end{pmatrix}$ one".to_string(),
        "$x + y$ ".repeat(40).trim().to_string(),
        "unbroken".repeat(20),
    ] {
        cx.set_state(&format!(
            "ˇplain line\n\n> [!note]- {title}\n> Hidden.\n\nafter"
        ));
        cx.executor().run_until_parked();
        let (height, line_height) = first_block_height(&mut cx);
        assert_eq!(height, line_height, "{title}");

        let row = bounds_of(format!("mdlp-callout-title-{title}").leak(), &mut cx);
        // The triangle and the gap before it.
        let end = row.right() - gpui::px(18.);
        let pieces = piece_bounds(&title, &mut cx);
        for piece in &pieces {
            assert!(
                piece.top() >= row.top() - gpui::px(1.)
                    && piece.bottom() <= row.bottom() + gpui::px(1.)
                    && piece.right() <= end + gpui::px(1.),
                "{title}: {piece:?} is in the row {row:?}"
            );
        }
        if !title.starts_with("Short") {
            // Text is cut at any letter, and a formula is left out whole.
            let last = pieces.last().expect("the title is drawn");
            assert!(
                last.right() >= end - gpui::px(60.),
                "{title}: {last:?} fills the row {row:?}"
            );
        }
    }

    // The nested title has a side line, and a narrower editor of its own.
    cx.set_state(&format!(
        "ˇplain line\n\n> [!note] Outer\n> > [!tip]- Show $u$ is {long}\n> > Hidden.\n>\n> After.\n"
    ));
    let body = only_callout_body(&mut cx);
    let (height, line_height) = editor_first_block_height(&body, &mut cx.cx);
    assert_eq!(height, line_height, "a folded callout in another");
}

#[gpui::test]
async fn test_a_long_title_with_a_formula_flows_like_text(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.cx
        .simulate_resize(gpui::size(gpui::px(500.), gpui::px(1080.)));
    let long = "is the only solution of the heat equation with fixed ends and a given start";
    let mut height = |title: &str| {
        cx.set_state(&format!("ˇplain line\n\n> [!note] {title}\n\nafter"));
        cx.executor().run_until_parked();
        (first_block_height(&mut cx).0, piece_bounds(title, &mut cx))
    };
    let (plain, _) = height(&format!("Show that u {long}"));
    let (typeset, pieces) = height(&format!("Show that $u$, {long}"));
    assert_eq!(typeset, plain, "the formula adds no row");

    let first_row = pieces[0].center().y;
    let on_first_row = pieces
        .iter()
        .filter(|piece| (piece.center().y - first_row).abs() <= gpui::px(2.))
        .count();
    // "Show ", "that ", the formula, ", " and then the text after it.
    assert!(on_first_row > 5, "the text goes on after the formula");
    assert!(
        on_first_row < pieces.len(),
        "the title is too long for a row"
    );
}

#[gpui::test]
async fn test_callout_title_draws_inline_markdown(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    // The formula is last, so it shows how wide the text before it is.
    let mut formula_left = |title: &str| {
        cx.set_state(&format!("ˇplain line\n\n> [!note] {title}\n"));
        cx.executor().run_until_parked();
        piece_bounds(title, &mut cx)
            .last()
            .expect("the title is drawn")
            .left()
    };
    let plain = formula_left("Key result $x$");
    for title in [
        "**Key** `result` $x$",
        "[[Other|Key]] result $x$",
        "**Key result $x$**",
        "*Key **result** $x$*",
    ] {
        let drawn = formula_left(title);
        assert!(
            (drawn - plain).abs() <= gpui::px(2.),
            "the formula of {title} is at {drawn:?}, and that of plain text at {plain:?}"
        );
    }
}

/// The block is built again on each fold, and must not show the link's
/// source, or nothing, until some later frame.
#[gpui::test]
async fn test_a_title_is_drawn_in_full_on_its_first_frame(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let title = "[[A rather long note name in a folder of its own|Key]] result $x$";
    cx.set_state(&format!("ˇplain line\n\n> [!note]+ {title}\n> Body.\n"));
    cx.executor().run_until_parked();
    let toggle = |collapsed: bool, cx: &mut EditorTestContext| {
        let editor = cx.editor.clone();
        cx.cx.update(|window, cx| {
            let range = editor.read_with(cx, |editor, _| {
                editor
                    .addon::<LivePreviewAddon>()
                    .expect("live preview is attached")
                    .applied_blocks[0]
                    .range
                    .clone()
            });
            toggle_callout(&editor.downgrade(), &range, collapsed, window, cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
    };
    let settled = piece_bounds(title, &mut cx);
    toggle(false, &mut cx);
    toggle(true, &mut cx);
    assert_eq!(piece_bounds(title, &mut cx), settled);
}

/// A formula as `$x$`, and each run of text after the marks it is drawn with.
fn outline(pieces: &[TitlePiece]) -> String {
    let mut outline = String::new();
    for piece in pieces {
        let link = if piece.link.is_some() { "link " } else { "" };
        match &piece.content {
            TitleContent::Math { key, .. } => outline.push_str(&format!("{link}${}$|", key.source)),
            TitleContent::Text { text, runs } => {
                for (range, marks) in runs {
                    let Marks {
                        bold,
                        italic,
                        struck,
                        code,
                        ..
                    } = *marks;
                    outline.push_str(link);
                    for (set, name) in [
                        (bold, "bold "),
                        (italic, "italic "),
                        (struck, "struck "),
                        (code, "code "),
                    ] {
                        outline.push_str(if set { name } else { "" });
                    }
                    outline.push_str(&format!("{:?}|", &text[range.clone()]));
                }
            }
        }
    }
    outline
}

#[test]
fn test_title_markdown_and_formulas() {
    for (title, expected) in [
        ("Plain", r#""Plain"|"#),
        ("a_b & c -- \"d\"", r#""a_b & c -- \"d\""|"#),
        ("**Key: $x$** end", r#"bold "Key: "|$x$|" end"|"#),
        (
            "**a *b* $x$** ~~c~~",
            r#"bold "a "|bold italic "b"|bold " "|$x$|" "|struck "c"|"#,
        ),
        (
            r"`$x$` and \(y\), $5 or $6",
            r#"code "$x$"|" and "|$y$|", $5 or $6"|"#,
        ),
        ("[a $x$](b) c", r#"link "a "|link $x$|" c"|"#),
        ("[[Note|a]] b", r#"link "a"|" b"|"#),
        (
            "at https://example.com/a_b now",
            r#""at "|link "https://example.com/a_b"|" now"|"#,
        ),
        ("a <b> c", r#""a "|"<b>"|" c"|"#),
    ] {
        assert_eq!(outline(&title_pieces(title)), expected, "{title}");
    }
}

#[test]
fn test_a_title_breaks_only_after_spaces() {
    let words: Vec<String> = title_words(title_pieces("Let **u**ni $u$, or  ($v$) `a b`."))
        .iter()
        .map(|word| outline(word))
        .collect();
    assert_eq!(
        words,
        [
            r#""Let "|"#,
            r#"bold "u"|"ni "|"#,
            r#"$u$|", "|"#,
            r#""or "|" "|"#,
            r#""("|$v$|") "|"#,
            r#"code "a "|"#,
            r#"code "b"|"."|"#,
        ]
    );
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

#[gpui::test]
async fn test_hidden_text_is_left_out_of_callout_titles(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let mut title = |line: &str| {
        cx.set_state(&format!("ˇplain line\n\n{line}\n> Body.\n"));
        cx.executor().run_until_parked();
        let title = cx.update_editor(|editor, _, _| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            match &addon.applied_blocks[0].kind {
                BlockRenderKind::Callout { title, .. } => title.clone(),
                _ => panic!("a callout is drawn"),
            }
        });
        bounds_of(format!("mdlp-callout-title-{title}").leak(), &mut cx);
        title
    };
    for fold in ["-", "+", ""] {
        for (written, shown) in [
            ("Work %%check%% done", "Work  done"),
            ("Work done ^work", "Work done"),
            ("%%first%% Work", "Work"),
            // The comment goes on in the body.
            ("Work %%check\n> this%% Rest.", "Work"),
            ("%%unnamed%%", "Note"),
            ("Keep `%%this%%` and x^2", "Keep `%%this%%` and x^2"),
            ("50%% of it", "50%% of it"),
        ] {
            assert_eq!(title(&format!("> [!note]{fold} {written}")), shown);
        }
    }
}

#[gpui::test]
async fn test_a_comment_goes_on_from_a_callout_title_into_its_body(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for (callout, shown) in [
        ("Work %%check\n> this%% Rest.", " Rest."),
        ("Work %%check\n> this\n> too%%\n> Rest.", "Rest."),
        ("Work %%check\n> %% Rest %%here%%.", " Rest ."),
        // The title is whole, or nothing in the body ends its comment.
        ("Work %%check%%\n> 50%% of it.", "50%% of it."),
        ("50%% done\n> Rest.", "Rest."),
    ] {
        cx.set_state(&format!("ˇplain line\n\n> [!note] {callout}\n"));
        cx.executor().run_until_parked();
        let body = only_callout_body(&mut cx);
        let drawn = body.update(&mut cx.cx, |body, cx| body.display_text(cx));
        // What is hidden at the start of a line leaves a character of no width.
        assert_eq!(drawn.replace('\u{200b}', ""), shown, "{callout}");
    }
}

#[gpui::test]
async fn test_hidden_text_is_left_out_of_quarto_titles(cx: &mut TestAppContext) {
    let (editor, _fs, cx) = markdown_vault_test_context(
        cx,
        &[(
            "Paper.qmd",
            "Intro line.\n\n::: {.callout-note}\n## Work %%check%% ^work\nBody.\n:::\n",
        )],
        "Paper.qmd",
    )
    .await;
    callout_body_editors(&editor, cx);
    assert!(cx.debug_bounds("mdlp-callout-title-Work").is_some());
}

/// Presses beside the character at `place` of what a piece shows, nearer to its left side, and
/// lets go once the source is drawn there instead.
fn click_in_piece(
    selector: String,
    place: usize,
    length: usize,
    button: MouseButton,
    cx: &mut EditorTestContext,
) {
    let piece = bounds_of(selector.leak(), cx);
    let across = (place as f32 + 0.2) / length as f32;
    click_at(
        gpui::point(piece.left() + piece.size.width * across, piece.center().y),
        button,
        cx,
    );
}

fn click_at(at: gpui::Point<gpui::Pixels>, button: MouseButton, cx: &mut EditorTestContext) {
    cx.cx.simulate_mouse_down(at, button, Modifiers::none());
    cx.executor().run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.cx.simulate_mouse_up(at, button, Modifiers::none());
    cx.executor().run_until_parked();
}

/// Shows a callout with this title and the cursor in the line above it.
fn show_title(title: &str, cx: &mut EditorTestContext) {
    cx.set_state(&format!("ˇtop\n\n> [!note]{title}\n> Body.\n"));
    cx.executor().run_until_parked();
}

#[gpui::test]
async fn test_a_click_in_a_title_puts_the_cursor_there(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for (title, piece, place, length, typed) in [
        ("A title here", 0, 5, 12, "A titQˇle here"),
        ("A title here", 0, 0, 12, "QˇA title here"),
        ("**Bold** words", 0, 2, 10, "**BoQˇld** words"),
        ("Case $n-e$ here", 3, 1, 4, "Case $n-e$ hQˇere"),
        ("Work %%check%% done", 0, 7, 10, "Work %%check%% dQˇone"),
    ] {
        show_title(&format!(" {title}"), &mut cx);
        let shown = title.replace("%%check%%", "");
        click_in_piece(
            format!("mdlp-callout-title-{shown}-piece-{piece}"),
            place,
            length,
            MouseButton::Left,
            &mut cx,
        );
        cx.update_editor(|editor, window, cx| editor.insert("Q", window, cx));
        cx.assert_editor_state(&format!("top\n\n> [!note] {typed}\n> Body.\n"));
    }
}

/// Before the `>` a letter would break the callout.
#[gpui::test]
async fn test_a_click_beside_a_title_goes_to_its_end(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for (title, selector) in [
        (" A title here", "mdlp-callout-title-A title here"),
        (" A **title**", "mdlp-callout-title-A **title**"),
        // Its kind stands there.
        ("", "mdlp-callout-title-Note"),
    ] {
        show_title(title, &mut cx);
        let row = bounds_of(selector, &mut cx);
        let at = row.center();
        click_at(at, MouseButton::Left, &mut cx);
        cx.assert_editor_state(&format!("top\n\n> [!note]{title}ˇ\n> Body.\n"));
    }
}

#[gpui::test]
async fn test_a_click_in_the_title_of_a_callout_in_another(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇtop\n\n> [!note] Outer\n> > [!tip] Inner one\n> > Text.\n");
    only_callout_body(&mut cx);
    click_in_piece(
        "mdlp-callout-title-Inner one-piece-0".to_string(),
        2,
        9,
        MouseButton::Left,
        &mut cx,
    );
    cx.assert_editor_state("top\n\n> [!note] Outer\n> > [!tip] Inˇner one\n> > Text.\n");
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[gpui::test]
async fn test_a_middle_click_pastes_into_the_title(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.update(|_, cx| cx.write_to_primary(gpui::ClipboardItem::new_string("pasted".into())));
    // One that folds does not do so with this button.
    for fold in ["", "+"] {
        show_title(&format!("{fold} A title here"), &mut cx);
        click_in_piece(
            "mdlp-callout-title-A title here-piece-0".to_string(),
            5,
            12,
            MouseButton::Middle,
            &mut cx,
        );
        cx.assert_editor_state(&format!(
            "top\n\n> [!note]{fold} A titpastedˇle here\n> Body.\n"
        ));
    }
}

/// Before the `>` of a line a letter would break the callout or the quote. The rows that a block
/// takes up are higher than what is drawn in them, and there is a margin on both sides.
#[gpui::test]
async fn test_no_click_on_a_callout_goes_before_its_marks(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for callout in [
        "> [!note] A title\n> one\n>\n> two\n",
        "> [!note]- A title\n> one\n",
        "> [!note] A title\n",
        "> one\n>\n> two\n",
    ] {
        let show = |cx: &mut EditorTestContext| {
            cx.set_state(&format!("ˇtop\n\n{callout}\nend\n"));
            let editor = cx.editor.clone();
            callout_body_editors(&editor, &mut cx.cx);
        };
        show(&mut cx);
        let (text, rows) = cx.update_editor(|editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let callout = map
                .buffer_snapshot()
                .anchor_after(MultiBufferOffset("top\n\n".len()));
            let rows = editor.window_y_of_text(callout, &map, window, cx);
            let drawn = editor.drawn_text().expect("the note is drawn");
            (drawn.bounds(), rows.expect("the callout is drawn"))
        });
        let across = [
            text.left() + gpui::px(1.),
            text.left() + gpui::px(150.),
            text.right() - gpui::px(40.),
        ];
        for x in across {
            let mut y = rows.start + gpui::px(1.);
            while y < rows.end {
                show(&mut cx);
                click_at(gpui::point(x, y), MouseButton::Left, &mut cx);
                let head = cx.update_editor(|editor, _, cx| {
                    let map = editor.display_snapshot(cx);
                    editor.selections.newest::<Point>(&map).head()
                });
                assert!(
                    head.row < 2 || head.column > 0,
                    "a click at {x:?}, {y:?} on {callout:?} goes to {head:?}"
                );
                y += gpui::px(3.);
            }
        }
    }
}

#[gpui::test]
async fn test_a_quarto_note_opened_alone_is_quarto(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = project::FakeFs::new(cx.executor());
    fs.insert_tree("/vault", serde_json::json!({ "Paper.qmd": "Text.\n" }))
        .await;
    let path = std::path::Path::new("/vault/Paper.qmd");
    let project = project::Project::test(fs, [path], cx).await;
    let buffer = project
        .update(cx, |project, cx| project.open_local_buffer(path, cx))
        .await
        .expect("the note opens");
    let (editor, cx) =
        cx.add_window_view(|window, cx| Editor::for_buffer(buffer, Some(project), window, cx));
    editor.read_with(cx, |editor, cx| assert!(is_quarto_editor(editor, cx)));
}
