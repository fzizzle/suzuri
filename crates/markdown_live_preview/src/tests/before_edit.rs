use super::*;
use editor::actions::{
    Backspace, Backtab, Copy, CopyAndTrim, Cut, CutToEndOfLine, Delete, DeleteLine,
    DeleteToBeginningOfLine, DeleteToEndOfLine, DeleteToNextSubwordEnd, DeleteToNextWordEnd,
    DeleteToPreviousSubwordStart, DeleteToPreviousWordStart, DuplicateLineDown, DuplicateLineUp,
    Fold, HandleInput, JoinLines, KillRingCut, MoveLineDown, MoveLineUp, MoveRight,
    MoveToEndOfLine, Newline, NewlineAbove, NewlineBelow, Paste, SelectLine, SelectToEndOfLine,
    Tab, ToggleBlockComments, Transpose,
};
use zed_actions::editor::MoveDown;

fn commands() -> Vec<Box<dyn gpui::Action>> {
    vec![
        Box::new(Backspace),
        Box::new(Delete),
        Box::new(DeleteToPreviousWordStart::default()),
        Box::new(DeleteToPreviousSubwordStart::default()),
        Box::new(DeleteToNextWordEnd::default()),
        Box::new(DeleteToNextSubwordEnd::default()),
        Box::new(DeleteToBeginningOfLine::default()),
        Box::new(DeleteToEndOfLine),
        Box::new(DeleteLine),
        Box::new(Cut),
        Box::new(CutToEndOfLine::default()),
        Box::new(KillRingCut),
        Box::new(DuplicateLineDown),
        Box::new(DuplicateLineUp),
        Box::new(MoveLineDown),
        Box::new(MoveLineUp),
        Box::new(JoinLines),
        Box::new(Newline),
        Box::new(NewlineAbove),
        Box::new(NewlineBelow),
        Box::new(Transpose),
    ]
}

/// The note after `command`, and what a paste would write.
fn run(
    note: &str,
    command: &dyn gpui::Action,
    is_drawn: bool,
    cx: &mut EditorTestContext,
) -> (String, Option<String>) {
    run_all(note, &[command], is_drawn, cx)
}

pub(super) fn run_all(
    note: &str,
    commands: &[&dyn gpui::Action],
    is_drawn: bool,
    cx: &mut EditorTestContext,
) -> (String, Option<String>) {
    set_note(note, is_drawn, cx);
    for command in commands {
        if let Some(HandleInput(text)) = command.as_any().downcast_ref() {
            cx.simulate_input(text);
        } else {
            cx.update(|window, cx| window.dispatch_action(command.boxed_clone(), cx));
        }
        cx.executor().run_until_parked();
    }
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    (cx.buffer_text(), copied)
}

pub(super) fn set_note(note: &str, is_drawn: bool, cx: &mut EditorTestContext) {
    cx.set_state("ˇ");
    cx.update_editor(|editor, _, cx| {
        let addon = editor
            .addon_mut::<LivePreviewAddon>()
            .expect("live preview");
        addon.enabled_override = Some(is_drawn);
        recompute(editor, cx);
    });
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("clip".into()));
    cx.set_state(note);
    cx.executor().run_until_parked();
}

/// Every command does to `notes` what it does to them with the preview off,
/// except `other`, which is meant to do more.
fn assert_edits_match_the_source(
    notes: &[&str],
    other: Option<&dyn gpui::Action>,
    cx: &mut EditorTestContext,
) {
    assert_same_as_in_the_source(notes, commands(), other, cx);
}

fn assert_same_as_in_the_source(
    notes: &[impl AsRef<str>],
    commands: Vec<Box<dyn gpui::Action>>,
    other: Option<&dyn gpui::Action>,
    cx: &mut EditorTestContext,
) {
    let mut wrong = Vec::new();
    for note in notes {
        let note = note.as_ref();
        for command in &commands {
            if other.is_some_and(|other| other.partial_eq(command.as_ref())) {
                continue;
            }
            let expected = run(note, command.as_ref(), false, cx);
            let edited = run(note, command.as_ref(), true, cx);
            if edited != expected {
                wrong.push(format!(
                    "{} in {note:?}: {edited:?} instead of {expected:?}",
                    command.name()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

enum At {
    Before,
    Inside,
    After,
}

/// Every command still edits source, except a deletion into hidden text.
fn check_edge(
    note: &str,
    at: At,
    commands: Vec<Box<dyn gpui::Action>>,
    cx: &mut EditorTestContext,
) {
    set_note(note, false, cx);
    let unchanged = cx.buffer_text();
    for command in commands {
        let action = command.as_any();
        let backward = action.is::<Backspace>()
            || action.is::<DeleteToBeginningOfLine>()
            || action.is::<DeleteToPreviousWordStart>()
            || action.is::<DeleteToPreviousSubwordStart>();
        let forward = action.is::<Delete>()
            || action.is::<DeleteToEndOfLine>()
            || action.is::<DeleteToNextWordEnd>()
            || action.is::<DeleteToNextSubwordEnd>();
        let protects = match at {
            At::Before => forward,
            At::Inside => backward || forward,
            At::After => backward,
        };
        let expected = if protects {
            (unchanged.clone(), Some("clip".into()))
        } else {
            run(note, command.as_ref(), false, cx)
        };
        assert_eq!(
            run(note, command.as_ref(), true, cx),
            expected,
            "{} in {note:?}",
            command.name()
        );
    }
}

/// To the editor a hidden line is on the row of the line beside it.
#[gpui::test]
async fn test_editing_beside_a_hidden_comment_leaves_it_alone(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    assert_edits_match_the_source(
        &[
            "aa\n%%secret%%\nˇone\nafter\n",
            "aa\n%%secret%%\nonˇe\nafter\n",
            "aa\n%%sec\n\nret%%\nˇone\nafter\n",
            "aa\n%%first%%\n%%second%%\nˇone\nafter\n",
            "aa\n%%secret%%\nˇ\nafter\n",
            "aa\n%%secret%%\n\nˇone\nafter\n",
            "aa\n\n%%secret%%\n\nˇone\nafter\n",
            "aaˇ\n%%secret%%\none\nafter\n",
            "aa\nonˇe\n%%secret%%",
            "aa\noneˇ\n%%secret%%",
            "aa\nonˇe\ntwo\n%%secret%%",
            "aa\n%%secret%%\none\ntwˇo\nafter\n",
            "aa %%secret%%\nˇone\nafter\n",
            "aaˇ\none ^name\n\n^other\n",
            "aa\nˇone\n%%secret%%\nbˇb\nafter\n",
        ],
        None,
        &mut cx,
    );
}

/// A line cut whole ends where the next one starts, and all of a widget is
/// there.
#[gpui::test]
async fn test_editing_above_a_widget_leaves_it_alone(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    assert_edits_match_the_source(
        &[
            "aa\nonˇe\n> [!note] t\n> more\n\nafter\n",
            "aa\nonˇe\n> quoted\n> more\n\nafter\n",
            "aa\nonˇe\n```\nlet a = 1;\n```\n\nafter\n",
            "aa\nonˇe\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\nafter\n",
            "aa\n\nˇ\n| a | b |\n| - | - |\n| 1 | 2 |\n\nafter\n",
            "aa\n\nˇ\n---\n\nafter\n",
            "aa\nonˇe\n$$\nx\n$$\n\nafter\n",
            "aa\n\nˇ\n![a](a.png)\n\nafter\n",
            "aa\n«one\nˇ»> [!note] t\n> more\n\nafter\n",
            "aa\n\n«one\n\nˇ»| a | b |\n| - | - |\n| 1 | 2 |\n\nafter\n",
            "aa\n\n«one\n\nˇ»![a](a.png)\n\nafter\n",
        ],
        // A line moves past all of a widget.
        Some(&MoveLineDown),
        &mut cx,
    );
    for note in [
        "aa\noneˇ\n> [!note] t\n> more\n\nafter\n",
        "aa\noneˇ\n```\nlet a = 1;\n```\n\nafter\n",
        "aa\noneˇ\n$$\nx\n$$\n\nafter\n",
    ] {
        let mut edits = commands();
        edits.retain(|command| !command.as_any().is::<MoveLineDown>());
        check_edge(note, At::Before, edits, &mut cx);
    }
}

/// What is shown for a command is hidden again after it, and typing beside a
/// comment does not flash it.
#[gpui::test]
async fn test_a_comment_is_hidden_again_after_an_edit(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("aa\n%%secret%%\noneˇ\nafter");
    cx.executor().run_until_parked();
    cx.simulate_keystrokes("x");
    cx.simulate_input("y");
    assert_eq!(cx.display_text(), "aa\nonexy\nafter");
    // Nothing to delete, so no edit and no other cursor follows.
    cx.set_state("ˇ\n%%secret%%\nafter");
    cx.executor().run_until_parked();
    cx.dispatch_action(Backspace);
    cx.executor().run_until_parked();
    assert_eq!(cx.display_text(), "\nafter");
}

/// Every kind of widget, each with blank lines around it where it is used.
const WIDGETS: [&str; 14] = [
    "> [!note] t\n> more",
    "> quoted\n> more",
    "```\nlet a = 1;\n```",
    "```mermaid\ngraph TD\nA-->B\n```",
    "$$\nx\n$$",
    "| a | b |\n| - | - |\n| 1 | 2 |",
    "![a](a.png)",
    "![[other]]",
    "---",
    "<!-- a\nb -->",
    "<div>\nx\n</div>",
    "::: {.callout-note}\nmore\n:::",
    "Title\n=====",
    "---\ntitle: x\n---",
];

/// The front matter has nothing above it.
fn with_text_above(widget: &str) -> String {
    if widget.starts_with("---\n") {
        widget.to_string()
    } else {
        format!("aa\n\n{widget}")
    }
}

/// All that edits, but for moving a line, which moves past all of a widget.
fn commands_beside_a_widget() -> Vec<Box<dyn gpui::Action>> {
    let mut commands = commands();
    commands
        .retain(|command| !command.partial_eq(&MoveLineUp) && !command.partial_eq(&MoveLineDown));
    commands.extend([
        Box::new(HandleInput("x".into())) as Box<dyn gpui::Action>,
        Box::new(Tab),
        Box::new(Backtab),
        Box::new(Paste),
        Box::new(Copy),
        Box::new(CopyAndTrim),
        Box::new(ToggleBlockComments),
        Box::new(markdown_writing::ToggleBold),
        Box::new(markdown_writing::ToggleHeading1),
    ]);
    commands
}

async fn context_with_formatting(cx: &mut TestAppContext) -> EditorTestContext {
    cx.update(markdown_writing::init);
    markdown_test_context(cx).await
}

/// The row above, or the line break at its end, is all of the widget to the
/// editor.
#[gpui::test]
async fn test_deleting_below_a_widget_leaves_it_alone(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let notes = WIDGETS
        .into_iter()
        .flat_map(|widget| {
            let above = with_text_above(widget);
            [
                format!("{above}\nˇ\nafter\n"),
                format!("{above}\nwordˇ after\n"),
                format!("{above}\nˇ\nafter «6ˇ»\n"),
            ]
        })
        .collect::<Vec<_>>();
    let mut commands = commands_that_delete_backwards();
    assert_same_as_in_the_source(&notes, commands, None, &mut cx);

    // The cursor just below the block is guarded. The other selection
    // must still delete exactly as it would in the source.
    let both = "<!-- a\nb -->\nˇ## Head «6ˇ»\n";
    let just_the_digit = "<!-- a\nb -->\n## Head «6ˇ»\n";
    let mut backward = commands_that_delete_backwards();
    let other = backward.split_off(4);
    for command in backward {
        assert_eq!(
            run(both, command.as_ref(), true, &mut cx),
            run(just_the_digit, command.as_ref(), false, &mut cx),
            "{}",
            command.name(),
        );
    }
    assert_same_as_in_the_source(&[both], other, None, &mut cx);

    // And the second time the cursor has only the line break before it.
    commands = commands_that_delete_backwards();
    commands.truncate(3);
    for command in commands {
        cx.set_state("$$\nx\n$$\nwordˇ after");
        cx.executor().run_until_parked();
        for _ in 0..2 {
            cx.update(|window, cx| window.dispatch_action(command.boxed_clone(), cx));
            cx.executor().run_until_parked();
        }
        assert_eq!(cx.buffer_text(), "$$\nx\n$$\n after", "{}", command.name());
    }
}

fn commands_that_delete_backwards() -> Vec<Box<dyn gpui::Action>> {
    vec![
        Box::new(DeleteToPreviousWordStart::default()),
        Box::new(DeleteToPreviousSubwordStart::default()),
        Box::new(DeleteToBeginningOfLine::default()),
        Box::new(Backspace),
        Box::new(Cut),
        Box::new(JoinLines),
    ]
}

#[gpui::test]
async fn test_editing_below_a_widget_leaves_it_alone(cx: &mut TestAppContext) {
    let mut cx = context_with_formatting(cx).await;
    let notes =
        [WIDGETS[0], WIDGETS[4], WIDGETS[5]].map(|widget| format!("aa\n\n{widget}\nˇ\nafter\n"));
    let (tables, others): (Vec<_>, Vec<_>) =
        notes.into_iter().partition(|note| note.contains("| - |"));
    assert_same_as_in_the_source(&others, commands_beside_a_widget(), None, &mut cx);

    // Text right under a table would be one more row of it, so it gets lines around it.
    let [table] = &tables[..] else {
        panic!("one of them is a table");
    };
    let letter = HandleInput("x".into());
    let mut commands = commands_beside_a_widget();
    commands.retain(|command| !command.partial_eq(&letter) && !command.partial_eq(&Paste));
    assert_same_as_in_the_source(&[table], commands, None, &mut cx);
    for (command, text) in [(&letter as &dyn gpui::Action, "x"), (&Paste, "clip")] {
        let (note, _) = run(table, command, true, &mut cx);
        assert_eq!(note, table.replace('ˇ', &format!("\n{text}\n")));
    }
}

/// With no line break after it, a line goes with the one above it.
#[gpui::test]
async fn test_editing_the_last_line_leaves_the_widget_above_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let notes = WIDGETS
        .into_iter()
        .flat_map(|widget| {
            let above = with_text_above(widget);
            [format!("{above}\nˇ"), format!("{above}\n\nlaˇst")]
        })
        .chain([
            "aa\n```\ncode\n```\nlaˇst".into(),
            "> quote\n- laˇst".into(),
        ])
        .collect::<Vec<_>>();
    let mut commands = commands_that_delete_backwards();
    commands.push(Box::new(DeleteLine));
    check_edge(
        "aa\n$$\nx\n$$\nˇafter",
        At::After,
        commands
            .iter()
            .map(|command| command.boxed_clone())
            .collect(),
        &mut cx,
    );
    assert_same_as_in_the_source(&notes, commands, None, &mut cx);
}

/// These stay drawn with the cursor on them.
#[gpui::test]
async fn test_editing_on_a_widget_edits_its_source(cx: &mut TestAppContext) {
    let mut cx = context_with_formatting(cx).await;
    for widget in [
        "| a | b |\n| - | - |\n| 1 | 2 |",
        "![a](a.png)",
        "---\ntitle: x\n---",
    ] {
        let above = with_text_above("");
        let above = if widget.starts_with("---\n") {
            ""
        } else {
            above.as_str()
        };
        let (start, end) = widget.split_at(widget.len() / 2);
        let inside = format!("{above}{start}ˇ{end}\n\nbb\n");
        if widget.starts_with("![") {
            // A cursor inside a picture link reveals the source for editing.
            set_note(&inside, true, &mut cx);
            cx.update_editor(|editor, _, _| {
                assert!(
                    editor
                        .addon::<LivePreviewAddon>()
                        .expect("a note")
                        .applied_blocks
                        .iter()
                        .all(|block| block.below)
                );
            });
            assert_same_as_in_the_source(&[inside], commands_beside_a_widget(), None, &mut cx);
        } else {
            check_edge(&inside, At::Inside, commands_beside_a_widget(), &mut cx);
        }
        for (note, at) in [
            (format!("{above}ˇ{widget}\n\nbb\n"), At::Before),
            (format!("{above}{widget}ˇ\n\nbb\n"), At::After),
            (format!("{above}{widget}ˇ"), At::After),
        ] {
            let mut commands = commands_beside_a_widget();
            // What is typed or pasted at either end gets a line of its own.
            if !widget.starts_with("![") {
                commands.retain(|command| {
                    !command.as_any().is::<HandleInput>() && !command.as_any().is::<Paste>()
                });
            }
            if widget.starts_with("---") && !note.ends_with('\n') {
                // Without a final line break the parser leaves these lines as text.
                set_note(&note, true, &mut cx);
                cx.update_editor(|editor, _, _| {
                    let addon = editor.addon::<LivePreviewAddon>().expect("a note");
                    assert!(
                        !addon
                            .applied_blocks
                            .iter()
                            .any(|block| matches!(block.kind, BlockRenderKind::Frontmatter))
                    );
                });
                assert_same_as_in_the_source(&[note], commands, None, &mut cx);
            } else {
                check_edge(&note, at, commands, &mut cx);
            }
        }
    }
}

#[gpui::test]
async fn test_formatting_above_a_widget_leaves_it_alone(cx: &mut TestAppContext) {
    let mut cx = context_with_formatting(cx).await;
    let notes = WIDGETS
        .into_iter()
        .filter(|widget| !widget.starts_with("---\n"))
        .flat_map(|widget| {
            [
                format!("aa\n\n«one\n\nˇ»{widget}\n\nafter\n"),
                format!("aa\n\nˇ\n{widget}\n\nafter\n"),
            ]
        })
        .collect::<Vec<_>>();
    let commands: Vec<Box<dyn gpui::Action>> = vec![
        Box::new(markdown_writing::ToggleBold),
        Box::new(markdown_writing::ToggleHeading1),
        Box::new(HandleInput("x".into())),
        Box::new(Copy),
        Box::new(CopyAndTrim),
        Box::new(ToggleBlockComments),
    ];
    assert_same_as_in_the_source(&notes, commands, None, &mut cx);
}

/// The cursor lands on the image as the last bracket is typed, or before that.
#[gpui::test]
async fn test_an_image_link_can_be_typed_and_pasted(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("a\n\nˇ");
    cx.executor().run_until_parked();
    for character in "![[p.png]]".chars() {
        cx.simulate_input(&character.to_string());
        cx.executor().run_until_parked();
    }
    assert_eq!(cx.buffer_text(), "a\n\n![[p.png]]");

    for source in ["![alt](pic.png)", "| a |\n| - |\n| 1 |"] {
        cx.set_state("a\n\nˇ");
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(source.into()));
        cx.dispatch_action(Paste);
        cx.executor().run_until_parked();
        cx.dispatch_action(Newline);
        cx.executor().run_until_parked();
        assert_eq!(cx.buffer_text(), format!("a\n\n{source}\n"));
    }

    cx.set_state("aˇ\n![alt](pic.png)\nb");
    cx.executor().run_until_parked();
    cx.dispatch_action(MoveDown);
    cx.executor().run_until_parked();
    cx.simulate_input("x");
    cx.executor().run_until_parked();
    let text = cx.buffer_text();
    assert_eq!(text.replacen('x', "", 1), "a\n![alt](pic.png)\nb");
}

/// A formula whose source shows has its drawing below that.
#[gpui::test]
async fn test_cutting_to_the_end_of_an_open_formula_joins_the_next_line(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    assert_edits_match_the_source(
        &["$$\nx\n$$ˇ\nafter", "$$ x_3 $$ˇ\n", "$$\nxˇ\n$$\nafter"],
        None,
        &mut cx,
    );
}

/// To the editor `>` closes a bracket, and what closes a fold goes on its row.
/// The quote was drawn over the folded line then, and was cut with it.
#[gpui::test]
async fn test_a_folded_line_shows_and_is_cut_without_the_widget_below(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for widget in ["> quote", "```\ncode\n```", "$$\nx\n$$"] {
        let after = format!("{widget}\n\nend");
        cx.set_state("ˇ");
        cx.set_state(&format!("ˇ- a\n  - b\n{after}"));
        cx.executor().run_until_parked();
        cx.dispatch_action(Fold);
        cx.executor().run_until_parked();
        assert!(cx.display_text().starts_with("- a⋯\n"), "{widget}");

        cx.dispatch_action(Cut);
        cx.executor().run_until_parked();
        let text = cx.buffer_text();
        assert!(text.ends_with(&after), "{text:?}");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some("- a\n"));
    }
}

/// A widget taken off the page for a command is the same one after it, so
/// that nothing is typeset, parsed or measured anew.
#[gpui::test]
async fn test_a_widget_beside_an_edit_is_not_drawn_anew(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("aa\n\n```\nlet a = 1;\n```\nwordˇ\n\n| a |\n| - |\n\nend");
    cx.executor().run_until_parked();
    let drawn = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, _, cx| {
            let snapshot = editor.display_snapshot(cx);
            let addon = editor.addon::<LivePreviewAddon>().unwrap();
            let mut blocks = addon
                .applied_blocks
                .iter()
                .map(|block| {
                    let on_page = snapshot
                        .block_for_id(BlockId::Custom(block.block_id))
                        .expect("on the page");
                    (Arc::as_ptr(&block.properties.render), on_page.height())
                })
                .collect::<Vec<_>>();
            blocks.sort_by_key(|(render, _)| render.addr());
            blocks
        })
    };
    let before = drawn(&mut cx);
    assert_eq!(before.len(), 2);
    for command in [
        Box::new(Newline) as Box<dyn gpui::Action>,
        Box::new(Backspace),
        Box::new(DeleteToPreviousWordStart::default()),
    ] {
        cx.update(|window, cx| window.dispatch_action(command, cx));
        // Nothing has been parsed yet.
        assert_eq!(drawn(&mut cx), before);
        cx.executor().run_until_parked();
        assert_eq!(drawn(&mut cx), before);
    }
    assert_eq!(
        cx.buffer_text(),
        "aa\n\n```\nlet a = 1;\n```\n\n\n| a |\n| - |\n\nend"
    );
}

/// What is hidden beside the cursor costs nothing while a word is typed.
#[gpui::test]
async fn test_editing_beside_a_hidden_comment_needs_no_more_passes(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let mut passes_after = |note: &str, press: &dyn Fn(&mut EditorTestContext)| {
        cx.set_state(note);
        cx.executor().run_until_parked();
        let passes = |cx: &mut EditorTestContext| {
            cx.update_editor(|editor, _, _| {
                let addon = editor.addon::<LivePreviewAddon>().unwrap();
                addon.decoration_passes
            })
        };
        let before = passes(&mut cx);
        press(&mut cx);
        cx.executor().run_until_parked();
        passes(&mut cx) - before
    };
    for press in [
        &(|cx: &mut EditorTestContext| cx.simulate_input("x")) as &dyn Fn(&mut EditorTestContext),
        &|cx: &mut EditorTestContext| cx.dispatch_action(Backspace),
        &|cx: &mut EditorTestContext| cx.dispatch_action(Newline),
    ] {
        let far = passes_after("%%one%%\n\n1\n\n2\n\n3\n\noneˇ\n\n4\n\n5\n", press);
        let beside = passes_after("1\n\n2\n\n3\n\n%%one%%\noneˇ\n\n4\n\n5\n", press);
        assert_eq!(beside, far);
    }
}

/// Copying is no edit, so the sheet stays, and what it covers stays out of the
/// clipboard.
#[gpui::test]
async fn test_copying_under_a_sheet_copies_only_the_line(cx: &mut TestAppContext) {
    let mut cx = context_with_formatting(cx).await;
    for piece in WIDGETS.into_iter().chain(["plain\nlines"]) {
        if piece.starts_with("---\n") {
            continue;
        }
        let note = format!("one\n\n{piece}\n\nlast\n\n%%secret%%\n");
        for command in [
            Box::new(Copy) as Box<dyn gpui::Action>,
            Box::new(CopyAndTrim),
        ] {
            for to_end in [false, true] {
                cx.set_state(&note.replacen("one", "oˇne", 1));
                cx.executor().run_until_parked();
                cx.dispatch_action(ToggleSheet);
                cx.dispatch_action(MoveDown);
                if to_end {
                    cx.dispatch_action(MoveToEndOfLine {
                        stop_at_soft_wraps: true,
                    });
                }
                cx.executor().run_until_parked();
                let page = cx.display_text();
                let row = cx.update_editor(|editor, _, cx| {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let cursor = editor.selections.newest_anchor().head();
                    cursor.to_point(&snapshot).row as usize
                });
                cx.update(|window, cx| window.dispatch_action(command.boxed_clone(), cx));
                assert_eq!(cx.display_text(), page);
                cx.executor().run_until_parked();
                let copied = cx.read_from_clipboard().and_then(|item| item.text());
                let line = note.lines().nth(row).unwrap();
                assert_eq!(copied, Some(format!("{line}\n")), "{piece} {to_end}");
                assert_eq!(cx.display_text(), page);
                assert!(!page.contains("last"));
            }
        }
    }
}

#[gpui::test]
async fn test_formatting_under_a_sheet_does_not_reach_what_it_covers(cx: &mut TestAppContext) {
    let mut cx = context_with_formatting(cx).await;
    for piece in ["> [!note] Title\n> body", "$$\nx\n$$", "| a |\n| - |"] {
        let covered = "\n\nlast\n\n%%secret%%\n";
        for command in [
            Box::new(markdown_writing::ToggleBold) as Box<dyn gpui::Action>,
            Box::new(markdown_writing::ToggleItalic),
            Box::new(markdown_writing::ToggleInlineCode),
            Box::new(markdown_writing::InsertLink),
            Box::new(markdown_writing::ToggleHeading1),
        ] {
            cx.set_state(&format!("oˇne\n\n{piece}{covered}"));
            cx.executor().run_until_parked();
            cx.dispatch_action(ToggleSheet);
            cx.dispatch_action(MoveDown);
            cx.executor().run_until_parked();
            cx.update(|window, cx| window.dispatch_action(command.boxed_clone(), cx));
            cx.executor().run_until_parked();
            let text = cx.buffer_text();
            assert!(text.ends_with(covered), "{}: {text}", command.name());
        }
    }
}

#[gpui::test]
async fn test_a_selected_line_is_formatted_and_copied_without_the_widget_below(
    cx: &mut TestAppContext,
) {
    let mut cx = context_with_formatting(cx).await;
    cx.set_state("oˇne\n![alt](pic.png)\n");
    cx.executor().run_until_parked();
    cx.dispatch_action(SelectLine);
    cx.executor().run_until_parked();
    cx.dispatch_action(Copy);
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("one\n"));
    cx.dispatch_action(markdown_writing::ToggleBold);
    cx.executor().run_until_parked();
    assert_eq!(cx.buffer_text(), "**one**\n![alt](pic.png)\n");
}

/// What is hidden with the line break before it is on the row of the line
/// above, but it is not part of that line.
#[gpui::test]
async fn test_a_line_ends_before_the_comment_below_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    let to_end = &MoveToEndOfLine::default() as &dyn gpui::Action;
    let select_to_end = &SelectToEndOfLine::default() as &dyn gpui::Action;
    let typed = &HandleInput("x".into()) as &dyn gpui::Action;
    let mut wrong = Vec::new();
    for note in [
        "aa\nbˇb\n%%secret%%",
        "aa\nbbˇ\n%%secret%%",
        "aa\nbˇb\n^name",
        "aa\nbˇb\n%%one\n\ntwo%%",
        "aa\nbˇb ^name\n%%secret%%",
        "aa\nbˇb\n%%secret%%\n![[p.png]]\n",
        "aa\nbˇb\n%%secret%%\n\n",
    ] {
        for commands in [
            [to_end, typed],
            [select_to_end, typed],
            [select_to_end, &Backspace],
            [select_to_end, &Copy],
            [&SelectLine, typed],
            [&SelectLine, &Backspace],
        ] {
            let expected = run_all(note, &commands, false, &mut cx);
            let edited = run_all(note, &commands, true, &mut cx);
            if edited != expected {
                let names = commands.map(|command| command.name());
                wrong.push(format!(
                    "{names:?} in {note:?}: {edited:?} instead of {expected:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The cursor at the end of the line shows what is hidden after it, so the
/// next step to the right is one the reader sees.
#[gpui::test]
async fn test_a_comment_hidden_with_the_line_above_can_be_reached(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    for (note, reached) in [
        ("aa\nbˇb\n%%secret%%", "aa\nbb\nˇ%%secret%%"),
        (
            "aa\nbˇb\n%%secret%%\n![[p.png]]\n",
            "aa\nbb\nˇ%%secret%%\n![[p.png]]\n",
        ),
    ] {
        cx.set_state(note);
        cx.executor().run_until_parked();
        assert!(!cx.display_text().contains("secret"));
        for _ in 0..2 {
            cx.dispatch_action(MoveRight);
            cx.executor().run_until_parked();
        }
        cx.assert_editor_state(reached);
        assert!(cx.display_text().contains("%%secret%%"));
    }
}

pub(super) async fn saved_note(vault: &mut super::note_files::Vault<'_>) -> String {
    use workspace::Item as _;
    let project = vault
        .workspace
        .read_with(vault.cx, |workspace, _| workspace.project().clone());
    let fs = project.read_with(vault.cx, |project, _| project.fs().clone());
    vault
        .editor
        .update_in(vault.cx, |editor, window, cx| {
            editor.save(Default::default(), project, window, cx)
        })
        .await
        .unwrap();
    fs.load(&vault.folder.join("Note.md")).await.unwrap()
}

#[gpui::test]
async fn writing_inside_a_picture_link_keeps_the_cursor_in_view(cx: &mut TestAppContext) {
    use super::{
        beside::{set_note, type_text},
        column::{draw, open},
    };
    let mut vault = open(cx, "").await;
    for (typed, end) in [
        ("![[boat.svg", "]]"),
        ("![](boat.svg", ")"),
        ("[[Boat", "]]"),
        ("[sail](boat", ")"),
    ] {
        for step in ["enter", "end", "right", "type"] {
            set_note(&mut vault, "");
            for letter in typed.chars() {
                type_text(&mut vault, &letter.to_string());
            }
            vault.editor.read_with(vault.cx, |editor, cx| {
                assert_eq!(editor.text(cx), format!("{typed}{end}"));
                let addon = editor.addon::<LivePreviewAddon>().unwrap();
                assert!(
                    addon.applied_blocks.iter().all(|block| block.below),
                    "hidden in {typed}"
                );
            });
            let expected = match step {
                "enter" => format!("{typed}{end}\n\nNext."),
                "end" => {
                    vault.cx.dispatch_action(MoveToEndOfLine::default());
                    format!("{typed}{end}\n\nNext.")
                }
                "right" => {
                    for _ in end.chars() {
                        vault.cx.dispatch_action(MoveRight);
                        draw(&mut vault);
                    }
                    format!("{typed}{end}\n\nNext.")
                }
                _ => format!("{typed}Next.{end}"),
            };
            if step != "type" {
                vault.cx.dispatch_action(Newline);
                vault.cx.dispatch_action(Newline);
            }
            type_text(&mut vault, "Next.");
            assert_eq!(
                saved_note(&mut vault).await,
                format!("{expected}\n"),
                "{step}"
            );
        }
    }
}

#[gpui::test]
async fn writing_inside_dollar_signs_keeps_the_formula_in_view(cx: &mut TestAppContext) {
    use super::{
        beside::{set_note, type_text},
        column::{draw, open},
    };
    let mut vault = open(cx, "").await;
    // Markdown does not pair dollars itself. Start with the closing signs in place.
    for sign in ["$", "$$"] {
        for step in ["enter", "end", "right", "type"] {
            set_note(&mut vault, &format!("{sign}x{sign}"));
            let at = MultiBufferOffset(sign.len() + 1);
            vault.editor.update_in(vault.cx, |editor, window, cx| {
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([at..at]);
                });
            });
            draw(&mut vault);
            vault.editor.read_with(vault.cx, |editor, _| {
                let addon = editor.addon::<LivePreviewAddon>().unwrap();
                assert!(addon.applied_blocks.iter().all(|block| block.below));
            });
            let expected = match step {
                "end" => {
                    vault.cx.dispatch_action(MoveToEndOfLine::default());
                    format!("{sign}x{sign}y")
                }
                "right" => {
                    for _ in sign.chars() {
                        vault.cx.dispatch_action(MoveRight);
                        draw(&mut vault);
                    }
                    format!("{sign}x{sign}y")
                }
                "enter" => {
                    vault.cx.dispatch_action(Newline);
                    format!("{sign}x\ny{sign}")
                }
                _ => format!("{sign}xy{sign}"),
            };
            type_text(&mut vault, "y");
            assert_eq!(
                saved_note(&mut vault).await,
                format!("{expected}\n"),
                "{step}"
            );
        }
    }
}

/// The action is registered only when an editor can actually offer a hint.
#[gpui::test]
async fn an_offered_inlay_hint_waits_for_the_cursor(cx: &mut TestAppContext) {
    use editor::{actions::AcceptInlayHint, test::editor_lsp_test_context::EditorLspTestContext};
    init_test(cx);
    cx.update(|cx|SettingsStore::update_global(cx,|store,cx|{
        store.set_user_settings(r#"{"inlay_hints":{"enabled":true,"edit_debounce_ms":0,"scroll_debounce_ms":0}}"#,cx).result().unwrap();
    }));
    let mut cx = EditorLspTestContext::new(
        Arc::into_inner(language::markdown_lang()).unwrap(),
        lsp::ServerCapabilities {
            inlay_hint_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        },
        cx,
    )
    .await;
    cx.lsp
        .set_request_handler::<lsp::request::InlayHintRequest, _, _>(|_, _| async move {
            let at = lsp::Position::new(0, 4);
            let text = " mm";
            Ok(Some(vec![lsp::InlayHint {
                position: at,
                label: lsp::InlayHintLabel::String(text.into()),
                kind: Some(lsp::InlayHintKind::TYPE),
                text_edits: Some(vec![lsp::TextEdit {
                    range: lsp::Range::new(at, at),
                    new_text: text.into(),
                }]),
                tooltip: None,
                padding_left: None,
                padding_right: None,
                data: None,
            }]))
        });
    cx.set_state("D=12ˇ.\n");
    cx.run_until_parked();
    cx.update_editor(|editor, _, cx| keys::set(editor, KeysAt::Nowhere, cx));
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.is_action_available(&AcceptInlayHint, cx)));
    assert!(cx.display_text().contains("mm"));
    cx.dispatch_action(AcceptInlayHint);
    assert_eq!(cx.buffer_text(), "D=12.\n");
    cx.update_editor(|editor, _, cx| keys::set(editor, KeysAt::Note, cx));
    cx.dispatch_action(AcceptInlayHint);
    assert_eq!(cx.buffer_text(), "D=12 mm.\n");
}
