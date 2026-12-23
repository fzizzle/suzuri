use super::*;
use editor::actions::{
    Backspace, Cut, CutToEndOfLine, Delete, DeleteLine, DeleteToBeginningOfLine, DeleteToEndOfLine,
    DeleteToNextSubwordEnd, DeleteToNextWordEnd, DeleteToPreviousSubwordStart,
    DeleteToPreviousWordStart, DuplicateLineDown, DuplicateLineUp, JoinLines, KillRingCut,
    MoveLineDown, MoveLineUp, Newline, NewlineAbove, NewlineBelow, Transpose,
};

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
    cx.set_state("ˇ");
    cx.update_editor(|editor, _, cx| {
        let addon = editor
            .addon_mut::<LivePreviewAddon>()
            .expect("live preview");
        addon.enabled_override = Some(is_drawn);
        recompute(editor, cx);
    });
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
    cx.set_state(note);
    cx.executor().run_until_parked();
    cx.update(|window, cx| window.dispatch_action(command.boxed_clone(), cx));
    cx.executor().run_until_parked();
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    (cx.buffer_text(), copied)
}

/// Every command does to `notes` what it does to them with the preview off,
/// except `other`, which is meant to do more.
fn assert_edits_match_the_source(
    notes: &[&str],
    other: Option<&dyn gpui::Action>,
    cx: &mut EditorTestContext,
) {
    let mut wrong = Vec::new();
    for note in notes {
        for command in commands() {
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
            "aa\noneˇ\n> [!note] t\n> more\n\nafter\n",
            "aa\noneˇ\n```\nlet a = 1;\n```\n\nafter\n",
            "aa\noneˇ\n$$\nx\n$$\n\nafter\n",
        ],
        // A line moves past all of a widget.
        Some(&MoveLineDown),
        &mut cx,
    );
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
