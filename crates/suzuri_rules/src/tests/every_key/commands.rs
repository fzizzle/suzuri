//! Actions installed in the app, including those without a key binding.
use super::*;
use gpui::MouseButton::{Left, Right};

const TABLE: &str = "| a | b |\n| --- | --- |\n| 1 | one |\n| 2 | two |\n| 3 | three |\n| 4 | four |\n| 5 | five |\n| 6 | six |\n| 7 | seven |";

#[gpui::test]
async fn cut_from_the_handle_takes_the_sixth_row(cx: &mut TestAppContext) {
    init(false, cx);
    let note = format!("Here are the rods.\n\n{TABLE}\n\nEnd.\n");
    let mut desk = open_in(&note, "rods.md", cx, Desk::settle).await;
    menu_after_clicking_beside(&mut desk, "mdlp-row-handle-3", "four", "mdlp-row-handle-5");
    desk.press_field("MENU_ITEM-Cut");
    let seen = desk.see();
    assert_eq!(seen.clipboard.as_deref(), Some("6\tsix"));
    assert_eq!(seen.text, note.replace("| 6 | six |\n", ""));
    desk.cx.update(|window, _| window.remove_window());
}

#[gpui::test]
async fn the_menu_of_a_cell_does_not_cut_the_last_row(cx: &mut TestAppContext) {
    init(false, cx);
    let note = format!("Here are the rods.\n\n{TABLE}\n\nEnd.\n");
    let mut desk = open_in(&note, "rods.md", cx, Desk::settle).await;
    menu_after_clicking_beside(&mut desk, "mdlp-row-handle-6", "seven", "mdlp-cell-1-1");
    assert!(desk.cx.debug_bounds("MENU_ITEM-Row").is_some());
    assert!(desk.cx.debug_bounds("MENU_ITEM-Column").is_some());
    assert!(desk.cx.debug_bounds("MENU_ITEM-Cut").is_none());
    assert!(desk.cx.debug_bounds("MENU_ITEM-Paste").is_none());
    desk.press_field("MENU_ITEM-Copy");
    let seen = desk.see();
    assert_eq!(seen.clipboard.as_deref(), Some("two"));
    assert_eq!(seen.text, note);
}

fn menu_after_clicking_beside(
    desk: &mut Desk,
    row: &'static str,
    words: &str,
    target: &'static str,
) {
    let line = desk.cx.debug_bounds(row).unwrap();
    let right = desk
        .editor
        .read_with(&desk.cx, |editor, _| editor.last_bounds().unwrap().right());
    let at = gpui::point(right - px(40.), line.center().y);
    desk.cx.simulate_click(at, Default::default());
    desk.settle(200);
    assert_eq!(desk.seen().field.unwrap().0, words);
    let at = desk.cx.debug_bounds(target).unwrap().center();
    desk.cx.simulate_mouse_down(at, Right, Default::default());
    desk.cx.simulate_mouse_up(at, Right, Default::default());
    desk.settle(200);
}

fn in_a_note(name: &str) -> bool {
    name.split_once("::").is_some_and(|(namespace, _)| {
        matches!(
            namespace,
            "editor"
                | "markdown_writing"
                | "markdown_live_preview"
                | "citations"
                | "git"
                | "asked"
                | "clock"
                | "evening"
                | "kept_versions"
                | "lamp"
                | "markdown"
                | "markdown_export"
                | "paper"
                | "search"
                | "stand"
                | "study"
                | "the_line"
                | "two_versions"
                | "voice"
        )
    })
}

fn build(name: &str, cx: &gpui::App) -> Result<Box<dyn Action>, String> {
    let data = match name {
        "editor::CancelEditReviewComment"
        | "editor::ConfirmEditReviewComment"
        | "editor::DeleteReviewComment"
        | "editor::EditReviewComment" => Some(json!({"id":1})),
        "editor::FoldAtLevel" => Some(json!(1)),
        "git::CreateWorktree" => Some(json!({"branch_target":{"kind":"current_branch"}})),
        "git::OpenWorktreeInNewWindow" => Some(json!({"path":"rods"})),
        "git::SwitchWorktree" => Some(json!({"path":"rods","display_name":"rods"})),
        "editor::HandleInput" => Some(json!("z")),
        "editor::InsertSnippet" => Some(json!({"snippet":"Hello"})),
        _ => None,
    };
    cx.build_action(name, data).map_err(|e| e.to_string())
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all(cx: &mut TestAppContext) {
    init(false, cx);

    let names = cx.update(|cx| {
        cx.all_action_names()
            .iter()
            .copied()
            .filter(|name| in_a_note(name))
            .collect::<BTreeSet<_>>()
    });
    for &name in &names {
        cx.update(|cx| build(name, cx))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    check(cx, &names).await;
}
const NOTE: &str = "Before.\n  Alpha Fish 42\n    beta Pond\nAfter.\n\n| x | y |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n\nEnd.\n";

fn select_table(desk: &mut Desk, cells: bool) {
    if cells {
        let start = desk.cx.debug_bounds("mdlp-cell-1-0").unwrap().center();
        let end = desk.cx.debug_bounds("mdlp-cell-1-1").unwrap().center();
        desk.cx.simulate_mouse_down(start, Left, Default::default());
        desk.settle(150);
        desk.cx.simulate_mouse_move(end, Left, Default::default());
        desk.cx.simulate_mouse_up(end, Left, Default::default());
        desk.settle(150);
    } else {
        desk.press_field("mdlp-row-handle-1");
        assert!(desk.cx.debug_bounds("mdlp-unit-delete").is_some());
    }
    desk.one_key("ctrl-c");
    assert_eq!(desk.seen().clipboard.as_deref(), Some("3\t4"));
}

fn send(desk: &mut Desk, name: &str) {
    desk.cx.update(|window, cx| {
        let action = build(name, cx).unwrap_or_else(|error| panic!("{name}: {error}"));
        window.dispatch_action(action, cx);
    });
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_citation(cx: &mut TestAppContext) {
    init(false, cx);
    cx.update(citations::init);
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/notes"),
        json!({
            "pond.md": NOTE,
            "refs": {"refs.bib": "@book{rod, title = {Rods}, author = {Hill, Jay}, date = {2024}}\n"},
        }),
    )
    .await;
    let mut desk = Desk::undrawn(fs, path!("/notes"), "pond.md", cx).await;
    desk.cx.update(|window, _| window.activate_window());
    desk.settle(400);

    let mut faults = Vec::new();
    for cells in [false, true] {
        desk.reset_field_note(NOTE);
        let at = NOTE.find("End.").unwrap();
        desk.select(&[at..at]);
        select_table(&mut desk, cells);
        choose_citation(&mut desk);
        let seen = desk.see();
        if cells {
            if seen.field.as_ref().map(|field| field.0.as_str()) != Some("[@rod]") {
                faults.push(format!("cells: {seen:?}"));
            }
            desk.one_key("enter");
            assert!(desk.see().text.contains("End."));
        } else if seen.text != NOTE {
            faults.push(format!("row: {seen:?}"));
        }
    }

    desk.reset_field_note(NOTE);
    let at = NOTE.find("End.").unwrap();
    desk.select(&[at..at]);
    choose_citation(&mut desk);
    assert_eq!(desk.see().text, NOTE.replace("End.", "[@rod]End."));
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

fn choose_citation(desk: &mut Desk) {
    send(desk, "citations::InsertCitation");
    desk.settle(250);
    assert!(desk.seen().contexts.contains("CitationPicker"));
    desk.one_key("enter");
    desk.settle(400);
    assert!(!desk.seen().contexts.contains("CitationPicker"));
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_sheet(cx: &mut TestAppContext) {
    init(false, cx);
    let mut desk = open_in(NOTE, "pond.md", cx, Desk::settle).await;
    let mut faults = Vec::new();
    let note_cursor = NOTE.find("After.").unwrap();
    let table_cursor = NOTE.find("| x |").unwrap();
    let covered_row = NOTE.lines().position(|line| line == "End.").unwrap() as u32;

    for cells in [false, true] {
        desk.reset_field_note(NOTE);
        desk.select(&[note_cursor..note_cursor]);
        select_table(&mut desk, cells);
        desk.one_key("f7");
        let seen = desk.see();
        if seen.covered != Some(covered_row) || seen.text != NOTE {
            faults.push(format!("F7, cells={cells}: {seen:?}"));
        }
        desk.one_key("f7");
        assert!(desk.see().covered.is_none());

        desk.select(&[note_cursor..note_cursor]);
        select_table(&mut desk, cells);
        desk.one_key("shift-f7");
        desk.settle(300);
        assert!(desk.cx.debug_bounds("mdlp-question-box").is_some());
        desk.cx.simulate_input("Why these numbers?");
        desk.one_key("enter");
        desk.settle(600);
        desk.select(&[table_cursor..table_cursor]);
        desk.one_key("shift-f7");
        let seen = desk.see();
        if seen.field.as_ref().map(|field| field.0.as_str()) != Some("Why these numbers?") {
            faults.push(format!("Shift+F7, cells={cells}: {seen:?}"));
        }
        desk.one_key("escape");
        desk.settle(300);
        // Clear the question before exercising the next way of selecting the table.
        desk.one_key("shift-f7");
        desk.settle(300);
        desk.one_key("ctrl-a");
        desk.one_key("backspace");
        desk.one_key("enter");
        desk.settle(400);
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[derive(Clone, Default, PartialEq, Action)]
#[action(namespace = editor, name = "Format", no_json, no_register)]
struct PretendFormat;

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_formula(cx: &mut TestAppContext) {
    init(false, cx);
    let note = r#"Before.

$$
\begin{aligned}
a &= b \\
&= c
\end{aligned}
$$

| x | y |
| --- | --- |
| 1 | 2 |
| 3 | 4 |

End.
"#;
    let mut desk = open_in(note, "formula.md", cx, Desk::settle).await;
    let mut faults = Vec::new();
    for (name, word, moves_only) in [
        ("editor::Tab", "a &", true),
        ("editor::Backtab", "&= c", true),
        ("editor::Newline", "a &", false),
        ("editor::Paste", "a &", false),
        ("editor::Backspace", "a &", false),
        ("editor::Delete", "a &", false),
    ] {
        desk.reset_field_note(note);
        let at = note.find(word).unwrap() + word.len();
        desk.select(&[at..at]);
        desk.settle(700);
        assert!(desk.cx.debug_bounds("open-row").is_some(), "{name}");
        leave_a_selection_behind(&mut desk, note, at..at);
        let before = desk.see();
        send(&mut desk, name);
        let after = desk.see();
        if after.text != before.text || after.selections != before.selections {
            faults.push(format!("{name} acted on the hidden formula"));
        }

        desk.reset_field_note(note);
        desk.select(&[at..at]);
        desk.settle(700);
        assert!(desk.cx.debug_bounds("open-row").is_some(), "{name}");
        let before = desk.see();
        send(&mut desk, name);
        let after = desk.see();
        if moves_only && after.selections == before.selections
            || !moves_only && after.text == before.text
        {
            faults.push(format!("{name} did nothing in the open formula"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_search(cx: &mut TestAppContext) {
    init(false, cx);
    let note = NOTE.replace("After.", "After the Fish.");
    let mut faults = Vec::new();
    for (name, expected) in [
        ("search::ReplaceNext", note.replacen("Fish", "Pike", 1)),
        ("search::ReplaceAll", note.replace("Fish", "Pike")),
    ] {
        let mut desk = open_in(&note, "search.md", cx, Desk::settle).await;
        desk.one_key("ctrl-f");
        desk.settle(300);
        desk.cx.simulate_input("Fish");
        desk.settle(300);
        send(&mut desk, "search::ToggleReplace");
        desk.settle(200);
        desk.cx.simulate_input("Pike");
        desk.settle(200);
        assert_eq!(desk.seen().field.unwrap().0, "Pike", "{name}");

        leave_a_selection_behind(&mut desk, &note, 0..0);
        let before = desk.see();
        assert_eq!(before.text, note.replace("| 3 |", "| 9 |"));
        send(&mut desk, name);
        let after = desk.see();
        if after.text != expected.replace("| 3 |", "| 9 |") {
            faults.push(format!("{name}: {}", after.text));
        }
        desk.cx.update(|window, _| window.remove_window());
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

fn hide_cursor(desk: &mut Desk) {
    desk.reset_field_note(NOTE);
    leave_a_selection_behind(
        desk,
        NOTE,
        NOTE.find("Alpha").unwrap()..NOTE.find(" Pond").unwrap(),
    );
}

fn leave_a_selection_behind<F: project::Fs + 'static>(
    desk: &mut Desk<F>,
    note: &str,
    selection: Range<usize>,
) {
    desk.select(std::slice::from_ref(&selection));
    desk.click("mdlp-row-handle-1");
    assert!(desk.cx.debug_bounds("mdlp-unit-delete").is_some());
    // Another view changes a selected row. The old text selection remains,
    // but no key can act at it until the reader chooses a place again.
    let start = MultiBufferOffset(note.find("3 |").unwrap());
    desk.editor.update(&mut desk.cx, |editor, cx| {
        editor
            .buffer()
            .update(cx, |b, cx| b.edit([(start..start + 1usize, "9")], None, cx))
    });
    desk.pause(200);
    assert!(desk.cx.debug_bounds("mdlp-unit-delete").is_none());
    assert_eq!(desk.seen().selections, [selection]);
}

async fn check(cx: &mut TestAppContext, names: &BTreeSet<&'static str>) {
    let mut faults = Vec::new();
    let mut desk = open_in(NOTE, "pond.md", cx, Desk::settle).await;
    hide_cursor(&mut desk);
    let start = desk.seen();
    for (name, action, refused) in [
        ("Undo", editor::actions::Undo.boxed_clone(), false),
        ("Redo", editor::actions::Redo.boxed_clone(), false),
        (
            "RestoreFile",
            desk.cx
                .update(|_, cx| build("git::RestoreFile", cx).unwrap()),
            false,
        ),
        (
            "ApplyAllDiffHunks",
            editor::actions::ApplyAllDiffHunks.boxed_clone(),
            false,
        ),
        ("Format", editor::actions::Format.boxed_clone(), false),
        (
            "OrganizeImports",
            editor::actions::OrganizeImports.boxed_clone(),
            false,
        ),
        (
            "ConfirmCodeAction",
            editor::actions::ConfirmCodeAction::default().boxed_clone(),
            false,
        ),
        (
            "ConfirmRename",
            editor::actions::ConfirmRename.boxed_clone(),
            false,
        ),
        (
            "DeleteLine",
            editor::actions::DeleteLine.boxed_clone(),
            true,
        ),
        (
            "a different action named Format",
            PretendFormat.boxed_clone(),
            true,
        ),
    ] {
        let actual = desk.cx.update(|window, cx| {
            desk.editor
                .read(cx)
                .refuses_command(action.as_ref(), window, cx)
        });
        if actual != refused {
            faults.push(name);
        }
    }
    for &name in names {
        if !at_cursor(name) {
            continue;
        }
        let action = desk.cx.update(|_, cx| build(name, cx).unwrap());
        desk.cx
            .update(|window, cx| window.dispatch_action(action, cx));
        let after = desk.see();
        if after.text != start.text {
            faults.push(name);
        }
        if after != start {
            hide_cursor(&mut desk);
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

// This first pass sends the actions that can edit at the cursor. Build the
// rest too so that an action needing data never silently drops from the list.
fn at_cursor(name: &str) -> bool {
    matches!(
        name,
        "editor::AcceptEditPrediction"
            | "editor::AcceptInlayHint"
            | "editor::AcceptNextLineEditPrediction"
            | "editor::AcceptNextWordEditPrediction"
            | "editor::AcceptPartialCopilotSuggestion"
            | "editor::AlignSelections"
            | "editor::ApplyDiffHunk"
            | "editor::AutoIndent"
            | "editor::Backspace"
            | "editor::Backtab"
            | "editor::ComposeCompletion"
            | "editor::ConfirmCompletion"
            | "editor::ConfirmCompletionInsert"
            | "editor::ConfirmCompletionReplace"
            | "editor::ConvertFromBase64"
            | "editor::ConvertIndentationToSpaces"
            | "editor::ConvertIndentationToTabs"
            | "editor::ConvertToBase64"
            | "editor::ConvertToKebabCase"
            | "editor::ConvertToLowerCamelCase"
            | "editor::ConvertToLowerCase"
            | "editor::ConvertToOppositeCase"
            | "editor::ConvertToRot13"
            | "editor::ConvertToRot47"
            | "editor::ConvertToSentenceCase"
            | "editor::ConvertToSnakeCase"
            | "editor::ConvertToTitleCase"
            | "editor::ConvertToUpperCamelCase"
            | "editor::ConvertToUpperCase"
            | "editor::Cut"
            | "editor::CutToEndOfLine"
            | "editor::Delete"
            | "editor::DeleteLine"
            | "editor::DeleteToBeginningOfLine"
            | "editor::DeleteToEndOfLine"
            | "editor::DeleteToNextSubwordEnd"
            | "editor::DeleteToNextWordEnd"
            | "editor::DeleteToPreviousSubwordStart"
            | "editor::DeleteToPreviousWordStart"
            | "editor::DuplicateLineDown"
            | "editor::DuplicateLineUp"
            | "editor::DuplicateSelection"
            | "editor::FormatSelections"
            | "editor::HandleInput"
            | "editor::Indent"
            | "editor::InsertSnippet"
            | "editor::InsertUuidV4"
            | "editor::InsertUuidV7"
            | "editor::JoinLines"
            | "editor::KillRingCut"
            | "editor::KillRingYank"
            | "editor::MoveLineDown"
            | "editor::MoveLineUp"
            | "editor::Newline"
            | "editor::NewlineAbove"
            | "editor::NewlineBelow"
            | "editor::Outdent"
            | "editor::Paste"
            | "editor::Rename"
            | "editor::ReverseLines"
            | "editor::RevertSelectedHunks"
            | "editor::Rewrap"
            | "editor::RotateSelectionsBackward"
            | "editor::RotateSelectionsForward"
            | "editor::ShuffleLines"
            | "editor::SortLinesByLength"
            | "editor::SortLinesCaseInsensitive"
            | "editor::SortLinesCaseSensitive"
            | "editor::Tab"
            | "editor::ToggleBlockComments"
            | "editor::ToggleCase"
            | "editor::ToggleComments"
            | "editor::Transpose"
            | "editor::UniqueLinesCaseInsensitive"
            | "editor::UniqueLinesCaseSensitive"
            | "editor::UnwrapSyntaxNode"
            | "editor::WrapSelectionsInTag"
            | "editor::WrapWithAbbreviation"
            | "git::Restore"
            | "git::RestoreAndNext"
            | "markdown::ClearHeading"
            | "markdown::InsertLink"
            | "markdown::ToggleBlockQuote"
            | "markdown::ToggleBold"
            | "markdown::ToggleHeading1"
            | "markdown::ToggleHeading2"
            | "markdown::ToggleHeading3"
            | "markdown::ToggleHeading4"
            | "markdown::ToggleHeading5"
            | "markdown::ToggleHeading6"
            | "markdown::ToggleInlineCode"
            | "markdown::ToggleItalic"
            | "markdown::ToggleStrikethrough"
    )
}

#[gpui::test]
async fn the_line_below_is_taken(cx: &mut TestAppContext) {
    init(false, cx);
    let note = "---\ntitle: Rods\n---\n# First\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\nEnd.\n";
    let mut desk = open_in(note, "end.md", cx, Desk::settle).await;
    let mut faults = Vec::new();
    for (selector, key, below) in [
        ("mdlp-cell-0-0", "enter", "\nEnd."),
        ("mdlp-property-field-0", "enter", "\n# First"),
        ("mdlp-row-handle-0", "escape", "\nEnd."),
    ] {
        for action in [
            "markdown::ToggleHeading1",
            "editor::Cut",
            "editor::DeleteLine",
            "markdown::ToggleInlineCode",
            "markdown::ToggleStrikethrough",
            "markdown::InsertLink",
            "editor::InsertSnippet",
            "editor::HandleInput",
        ] {
            desk.reset_field_note(note);
            desk.press_field(selector);
            desk.one_key(key);
            let before = desk.see();
            let at = note.find(below).unwrap();
            assert_eq!(before.selections, [at..at]);
            desk.cx
                .update(|window, cx| window.dispatch_action(build(action, cx).unwrap(), cx));
            let after = desk.see();
            if after.text != note || after.clipboard != before.clipboard {
                faults.push(format!("{selector} {action}"));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn a_hidden_cursor_cannot_remove_a_citation_or_a_line(cx: &mut TestAppContext) {
    init(false, cx);
    let note = "See [@rod] here.

# Below

| a | b |
| --- | --- |
| 1 | 2 |
| 3 | 4 |

End.
";
    let mut desk = open_in(note, "rod.md", cx, Desk::settle).await;
    let before = note.find('[').unwrap();
    let after = note.find(']').unwrap() + 1;
    let above = note
        .find(
            "
#",
        )
        .unwrap();
    let below = note
        .find(
            "

|",
        )
        .unwrap()
        + 1;
    let mut faults = vec![];
    for range in [
        before..before,
        after..after,
        0..after,
        above..above,
        below..below,
    ] {
        desk.reset_field_note(note);
        leave_a_selection_behind(&mut desk, note, range.clone());
        let unchanged = desk.seen();
        for action in [
            "Backspace",
            "Delete",
            "DeleteToPreviousWordStart",
            "DeleteToNextWordEnd",
            "DeleteToPreviousSubwordStart",
            "DeleteToNextSubwordEnd",
            "DeleteToBeginningOfLine",
            "DeleteToEndOfLine",
            "Cut",
            "Paste",
        ] {
            let command = format!("editor::{action}");
            desk.cx
                .update(|window, cx| window.dispatch_action(build(&command, cx).unwrap(), cx));
            let seen = desk.see();
            if seen.text != unchanged.text || seen.clipboard != unchanged.clipboard {
                faults.push(format!("{range:?} {action}"));
                desk.reset_field_note(note);
                leave_a_selection_behind(&mut desk, note, range.clone());
            }
        }
    }
    assert!(
        faults.is_empty(),
        "{}",
        faults.join(
            "
"
        )
    );
}

#[gpui::test]
async fn a_picture_does_not_even_reach_the_folder(cx: &mut TestAppContext) {
    use std::fs;
    init(false, cx);
    cx.executor().allow_parking();
    let folder = TempTree::new(json!({"notes":{"rod.md":NOTE}}));
    let dir = folder.path().join("notes");
    let fs = RealFs::new(None, cx.executor());
    let mut desk = Desk::undrawn(fs, dir.to_str().unwrap(), "rod.md", cx).await;
    desk.cx.update(|window, _| window.activate_window());
    desk.pause(400);
    leave_a_selection_behind(&mut desk, NOTE, 0..0);
    let before = desk.seen().text;
    let image=gpui::Image::from_bytes(gpui::ImageFormat::Svg,br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12"><circle cx="6" cy="6" r="4"/></svg>"#.to_vec());
    desk.cx
        .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_image(&image)));
    desk.one_key("ctrl-v");
    desk.pause(300);
    assert_eq!(desk.seen().text, before);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    // The very same paste at a chosen place makes a link and a file.
    desk.select(&[2..2]);
    desk.one_key("ctrl-v");
    desk.pause(300);
    assert_ne!(desk.seen().text, before);
    assert!(fs::read_dir(&dir).unwrap().count() > 1);
}

#[gpui::test]
async fn a_refused_command_leaves_the_sheet_in_place(cx: &mut TestAppContext) {
    init(false, cx);
    let mut desk = open_in(NOTE, "sheet.md", cx, Desk::settle).await;
    hide_cursor(&mut desk);
    desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let at = snapshot.anchor_before(MultiBufferOffset(NOTE.find("After.").unwrap()));
        markdown_live_preview::lay_sheet(editor, at, window, cx)
    });
    let before = desk.see();
    assert!(before.covered.is_some());
    for name in [
        "editor::MoveLineDown",
        "markdown::ToggleBold",
        "editor::InsertSnippet",
    ] {
        desk.cx
            .update(|window, cx| window.dispatch_action(build(name, cx).unwrap(), cx));
        let seen = desk.see();
        assert_eq!(seen.covered, before.covered, "{name}");
        assert_eq!(seen.text, before.text, "{name}");
        assert!(
            !desk
                .editor
                .update(&mut desk.cx, |editor, cx| editor.display_text(cx))
                .contains("End."),
            "{name}"
        );
    }
}

#[gpui::test]
async fn undo_in_a_cell_keeps_the_other_column_covered(cx: &mut TestAppContext) {
    init(false, cx);
    let mut desk = open_in(NOTE, "sheet.md", cx, Desk::settle).await;
    let mut other = field_table::split(&mut desk);
    desk.press_field("mdlp-cell-0-0");
    if desk
        .cx
        .update(|window, cx| other.read(cx).focus_handle(cx).contains_focused(window, cx))
    {
        std::mem::swap(&mut other, &mut desk.editor);
    }
    desk.one_key("z");
    assert_eq!(desk.see().text, NOTE.replace("| 1 |", "| 1z |"));
    other.update_in(&mut desk.cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let at = snapshot.anchor_before(MultiBufferOffset(NOTE.find("| x |").unwrap()));
        markdown_live_preview::lay_sheet(editor, at, window, cx)
    });
    desk.settle(300);
    let covered = other.update(&mut desk.cx, |e, cx| covered_from(e, cx));
    assert!(covered.is_some());
    assert_eq!(desk.seen().field.unwrap().0, "1z");
    desk.one_key("ctrl-z");
    assert_eq!(desk.see().text, NOTE);
    assert_eq!(desk.seen().field.unwrap().0, "1");
    let mut faults = vec![];
    other.update(&mut desk.cx, |editor, cx| {
        let after = covered_from(editor, cx);
        if after != covered {
            assert_eq!(after, None, "the edge of the sheet moved");
            faults.push("sheet lifted");
        }
        if editor.display_text(cx).contains("End.") {
            faults.push("covered words shown");
        }
    });
    // 2.9. A change to the shared buffer in the other column lifts this
    // column's sheet too. Remove these entries when it carries the sheet along.
    const KNOWN: &[&str] = &["sheet lifted", "covered words shown"];
    assert_eq!(faults, KNOWN);
}
