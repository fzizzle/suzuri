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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Nowhere,
    Cell,
    Cells,
    Row,
    EndOfTable,
}

impl Place {
    fn note(self) -> String {
        if self == Self::EndOfTable {
            NOTE.replace("\n\nEnd.", "\nEnd.")
        } else {
            NOTE.to_owned()
        }
    }
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all(cx: &mut TestAppContext) {
    check(cx, Place::Nowhere).await;
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_cell(cx: &mut TestAppContext) {
    check(cx, Place::Cell).await;
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_cells(cx: &mut TestAppContext) {
    check(cx, Place::Cells).await;
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_row(cx: &mut TestAppContext) {
    check(cx, Place::Row).await;
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_end_of_table(cx: &mut TestAppContext) {
    check(cx, Place::EndOfTable).await;
}

const NOT_SENT: &[(&str, &str)] = &[
    ("asked::Confirm", "can send a question to an agent"),
    ("asked::OpenChat", "opens an agent chat about the note"),
    (
        "editor::ExpandMacroRecursively",
        "starts a language server command",
    ),
    ("editor::OpenDocs", "opens a browser"),
    ("editor::OpenGitBlameCommit", "opens a commit in a browser"),
    ("editor::OpenPermalinkToLine", "opens a browser"),
    ("editor::OpenUrl", "opens a browser"),
    ("editor::RestartLanguageServer", "starts a language server"),
    (
        "editor::RevealInFileManager",
        "opens the system file manager",
    ),
    ("editor::RunFlycheck", "starts a diagnostics process"),
    (
        "editor::SendReviewToAgent",
        "sends review comments to an agent",
    ),
    (
        "editor::ShowCharacterPalette",
        "opens the system character picker",
    ),
    ("editor::SpawnNearestTask", "starts a task process"),
    (
        "editor::WrapWithAbbreviation",
        "starts an Emmet language server",
    ),
    (
        "git::Clone",
        "fetches a repository and asks where to write it",
    ),
    ("git::CreatePullRequest", "opens the forge in a browser"),
    ("git::Fetch", "connects to a remote"),
    ("git::FetchFrom", "connects to a remote"),
    ("git::ForcePush", "writes to a remote"),
    ("git::GenerateCommitMessage", "sends a diff to an agent"),
    ("git::OpenFilePermalink", "opens a browser"),
    ("git::OpenRecent", "opens a project chooser"),
    (
        "git::OpenWorktreeInNewWindow",
        "opens another project window",
    ),
    ("git::Pull", "connects to a remote"),
    ("git::PullRebase", "connects to a remote"),
    ("git::Push", "writes to a remote"),
    ("git::PushTo", "writes to a remote"),
    ("markdown_export::ExportToDocx", "runs Pandoc"),
    ("markdown_export::ExportToEpub", "runs Pandoc"),
    ("markdown_export::ExportToHtml", "runs Pandoc"),
    ("markdown_export::ExportToLatex", "runs Pandoc"),
    ("markdown_export::ExportToPdf", "runs a typesetting process"),
    ("paper::Print", "opens the system print dialog"),
    (
        "voice::DeleteAllTalks",
        "asks to delete stored conversations",
    ),
    (
        "voice::ToggleTalking",
        "starts the microphone and the voice process",
    ),
    (
        "voice::WriteQuestion",
        "opens a prompt that can start a voice conversation",
    ),
];

fn commands(cx: &mut TestAppContext) -> Vec<(&'static str, Box<dyn Action>)> {
    cx.update(|cx| {
        let mut faults = Vec::new();
        let mut commands = Vec::new();
        let mut names = cx.all_action_names().to_vec();
        names.sort_unstable();
        for name in names.into_iter().filter(|name| in_a_note(name)) {
            if NOT_SENT.iter().any(|(excluded, _)| *excluded == name) {
                continue;
            }
            match build(name, cx) {
                Ok(command) => commands.push((name, command)),
                Err(error) => faults.push(format!("{name}: {error}")),
            }
        }
        assert!(faults.is_empty(), "{}", faults.join("\n"));
        commands
    })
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
            "refs": {"refs.bib": "@book{rod, title = {Rods}, date = {2024}}\n"},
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
            let text = desk.see().text;
            if text != NOTE.replace("| 3 | 4 |", "| [@rod] |  |") {
                faults.push(format!("citation outside the selected cells: {text:?}"));
            }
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
        lay_over_end(&desk.editor.clone(), note.find("| x |").unwrap(), &mut desk);
        let before = desk.see();
        assert_eq!(before.text, note.replace("| 3 |", "| 9 |"));
        assert!(before.covered.is_some(), "{name}");
        send(&mut desk, name);
        let after = desk.see();
        if after.text != expected.replace("| 3 |", "| 9 |") {
            faults.push(format!("{name}: {}", after.text));
        }
        desk.cx.update(|window, _| window.remove_window());
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_completion(cx: &mut TestAppContext) {
    init(false, cx);
    let note = NOTE
        .replace("Before.", "Alpha.")
        .replace("Alpha Fish", "Alp Fish");
    let at = note.find("Alp Fish").unwrap() + "Alp".len();
    let mut desk = open_in(&note, "completion.md", cx, Desk::settle).await;
    let mut faults = Vec::new();
    for name in [
        "editor::ConfirmCompletion",
        "editor::ConfirmCompletionInsert",
        "editor::ConfirmCompletionReplace",
        "editor::ComposeCompletion",
    ] {
        desk.reset_field_note(&note);
        leave_a_selection_behind(&mut desk, &note, at..at);
        lay_over_end(&desk.editor.clone(), note.find("| x |").unwrap(), &mut desk);
        let before = desk.see();
        assert!(before.covered.is_some(), "{name}");
        offer_words(&mut desk, name);
        send(&mut desk, name);
        let after = desk.see();
        if after.text != before.text || after.covered != before.covered {
            faults.push(format!("{name} reached the hidden cursor: {after:?}"));
        }

        desk.reset_field_note(&note);
        desk.select(&[at..at]);
        offer_words(&mut desk, name);
        send(&mut desk, name);
        let after = desk.see();
        if after.text != note.replace("Alp Fish", "Alpha Fish") {
            faults.push(format!("{name} did not complete the word: {after:?}"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

fn offer_words(desk: &mut Desk, name: &str) {
    send(desk, "editor::ShowWordCompletions");
    desk.settle(400);
    assert!(
        desk.editor
            .read_with(&desk.cx, |editor, _| editor.has_visible_completions_menu()),
        "{name}: completion menu"
    );
}

fn lay_over_end(editor: &Entity<Editor>, offset: usize, desk: &mut Desk) {
    editor.update_in(&mut desk.cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let at = snapshot.anchor_before(MultiBufferOffset(offset));
        markdown_live_preview::lay_sheet(editor, at, window, cx);
    });
    desk.settle(300);
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_language_server(cx: &mut TestAppContext) {
    init(false, cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store
                .set_user_settings(
                    r#"{
                "autosave": "off",
                "formatter": "language_server",
                "inlay_hints": {"enabled": true, "edit_debounce_ms": 0, "scroll_debounce_ms": 0}
            }"#,
                    cx,
                )
                .result()
                .unwrap();
        });
    });
    let mut desk = open_in(NOTE, "hints.md", cx, Desk::settle).await;
    let project = desk
        .workspace
        .read_with(&desk.cx, |workspace, _| workspace.project().clone());
    let registry = project.read_with(&desk.cx, |project, _| project.languages().clone());
    let _servers = registry.register_fake_lsp(
        "Markdown",
        language::FakeLspAdapter {
            capabilities: lsp::ServerCapabilities {
                inlay_hint_provider: Some(lsp::OneOf::Left(true)),
                document_range_formatting_provider: Some(lsp::OneOf::Left(true)),
                document_formatting_provider: Some(lsp::OneOf::Left(true)),
                code_action_provider: Some(lsp::CodeActionProviderCapability::Simple(true)),
                rename_provider: Some(lsp::OneOf::Right(lsp::RenameOptions {
                    prepare_provider: Some(true),
                    work_done_progress_options: Default::default(),
                })),
                ..Default::default()
            },
            initializer: Some(Box::new(|server| {
                server.set_request_handler::<lsp::request::InlayHintRequest, _, _>(|_, _| async {
                    let position = lsp::Position::new(1, 7);
                    Ok(Some(vec![lsp::InlayHint {
                        position,
                        label: lsp::InlayHintLabel::String("hint: long".into()),
                        kind: None,
                        text_edits: Some(vec![lsp::TextEdit::new(
                            lsp::Range::new(position, position),
                            " long".into(),
                        )]),
                        tooltip: None,
                        padding_left: Some(true),
                        padding_right: Some(true),
                        data: None,
                    }]))
                });
                server.set_request_handler::<lsp::request::RangeFormatting, _, _>(|_, _| async {
                    Ok(Some(vec![edit_alpha("Gamma")]))
                });
                server.set_request_handler::<lsp::request::Formatting, _, _>(|_, _| async {
                    Ok(Some(vec![edit_alpha("Gamma")]))
                });
                server.set_request_handler::<lsp::request::PrepareRenameRequest, _, _>(
                    |_, _| async {
                        Ok(Some(lsp::PrepareRenameResponse::Range(
                            edit_alpha("").range,
                        )))
                    },
                );
                server.set_request_handler::<lsp::request::Rename, _, _>(|params, _| async move {
                    Ok(Some(lsp::WorkspaceEdit::new(
                        [(
                            params.text_document_position.text_document.uri,
                            vec![edit_alpha(&params.new_name)],
                        )]
                        .into_iter()
                        .collect(),
                    )))
                });
                server.set_request_handler::<lsp::request::CodeActionRequest, _, _>(
                    |params, _| async move {
                        let organize = lsp::CodeActionKind::SOURCE_ORGANIZE_IMPORTS;
                        let kind = if params
                            .context
                            .only
                            .as_ref()
                            .is_some_and(|only| only.contains(&organize))
                        {
                            organize
                        } else {
                            lsp::CodeActionKind::QUICKFIX
                        };
                        Ok(Some(vec![lsp::CodeActionOrCommand::CodeAction(
                            lsp::CodeAction {
                                title: "Use a different name".into(),
                                kind: Some(kind),
                                edit: Some(lsp::WorkspaceEdit::new(
                                    [(params.text_document.uri, vec![edit_alpha("Alder")])]
                                        .into_iter()
                                        .collect(),
                                )),
                                ..Default::default()
                            },
                        )]))
                    },
                );
            })),
            ..Default::default()
        },
    );
    desk.editor.update(&mut desk.cx, |editor, cx| {
        editor
            .buffer()
            .read(cx)
            .as_singleton()
            .unwrap()
            .update(cx, |buffer, cx| {
                let language = buffer.language().cloned();
                buffer.set_language(None, cx);
                buffer.set_language(language, cx);
            });
    });
    desk.settle(1000);

    let word = NOTE.find("Alpha").unwrap();
    let mut faults = Vec::new();
    for (name, selection, replacement, exempt) in [
        (
            "editor::AcceptInlayHint",
            word + 5..word + 5,
            "Alpha long",
            false,
        ),
        ("editor::FormatSelections", word..word + 5, "Gamma", false),
        ("editor::Format", word..word + 5, "Gamma", true),
        ("editor::OrganizeImports", word..word + 5, "Alder", true),
        ("editor::ConfirmCodeAction", word..word + 5, "Alder", true),
    ] {
        for visible in [false, true] {
            desk.reset_field_note(NOTE);
            if visible {
                desk.select(std::slice::from_ref(&selection));
            } else {
                leave_a_selection_behind(&mut desk, NOTE, selection.clone());
                lay_over_end(&desk.editor.clone(), NOTE.find("| x |").unwrap(), &mut desk);
            }
            desk.settle(400);
            if name == "editor::ConfirmCodeAction" {
                send(&mut desk, "editor::ToggleCodeActions");
                desk.settle(400);
                assert!(
                    desk.editor
                        .read_with(&desk.cx, |editor, _| editor.context_menu_visible()),
                    "{name}"
                );
            }
            let before = desk.see();
            let available = desk.cx.update(|window, cx| {
                window.is_action_available(build(name, cx).unwrap().as_ref(), cx)
            });
            assert!(available, "{name}: language server action");
            if name == "editor::AcceptInlayHint" {
                assert!(
                    desk.editor
                        .update(&mut desk.cx, |editor, cx| editor.display_text(cx))
                        .contains("hint: long"),
                    "{name}: offer an actual hint"
                );
            }
            send(&mut desk, name);
            desk.settle(400);
            let after = desk.see();
            let expected = if visible || exempt {
                before.text.replace("Alpha", replacement)
            } else {
                before.text.clone()
            };
            if after.text != expected || !visible && !exempt && after.covered != before.covered {
                faults.push(format!("{name}, visible={visible}: {after:?}"));
            }
        }
    }
    desk.reset_field_note(NOTE);
    leave_a_selection_behind(&mut desk, NOTE, word..word + 5);
    lay_over_end(&desk.editor.clone(), NOTE.find("| x |").unwrap(), &mut desk);
    let before = desk.see();
    send(&mut desk, "editor::Rename");
    let after = desk.see();
    if after.field.is_some() || after.text != before.text || after.covered != before.covered {
        faults.push(format!("Rename reached the hidden cursor: {after:?}"));
    }

    desk.reset_field_note(NOTE);
    desk.select(&[word..word + 5]);
    send(&mut desk, "editor::Rename");
    desk.settle(400);
    assert_eq!(desk.see().field.unwrap().0, "Alpha");
    desk.one_key("ctrl-a");
    desk.cx.simulate_input("Alder");
    send(&mut desk, "editor::ConfirmRename");
    assert_eq!(desk.see().text, NOTE.replace("Alpha", "Alder"));
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

fn edit_alpha(text: &str) -> lsp::TextEdit {
    lsp::TextEdit::new(
        lsp::Range::new(lsp::Position::new(1, 2), lsp::Position::new(1, 7)),
        text.into(),
    )
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_history(cx: &mut TestAppContext) {
    init(false, cx);
    let mut desk = open_in(NOTE, "history.md", cx, Desk::settle).await;
    for (name, initial, expected) in [
        ("editor::Undo", "zFish", "Fish"),
        ("editor::Redo", "Fish", "zFish"),
    ] {
        desk.reset_field_note(NOTE);
        let at = NOTE.find("Fish").unwrap();
        desk.select(&[at..at]);
        desk.one_key("z");
        desk.settle(300);
        if name == "editor::Redo" {
            send(&mut desk, "editor::Undo");
            desk.settle(300);
        }
        let note = NOTE.replace("Fish", initial);
        assert_eq!(desk.see().text, note);
        select_table(&mut desk, false);
        send(&mut desk, name);
        assert_eq!(desk.see().text, NOTE.replace("Fish", expected), "{name}");
    }
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_git(cx: &mut TestAppContext) {
    use fs::Fs as _;
    init(false, cx);
    let base = NOTE.replace("Alpha", "Omega");
    let disk = NOTE.replace("Fish", "Perch");
    let mut faults = Vec::new();
    for (name, exempt) in [
        ("git::Restore", false),
        ("editor::RevertSelectedHunks", false),
        ("git::RestoreAndNext", false),
        ("git::RestoreFile", true),
    ] {
        for visible in [false, true] {
            let fs = FakeFs::new(cx.executor());
            fs.insert_tree(path!("/notes"), json!({".git": {}, "diff.md": disk}))
                .await;
            let git = std::path::Path::new(path!("/notes/.git"));
            fs.set_head_for_repo(git, &[("diff.md", base.clone())], "deadbeef");
            fs.set_index_for_repo(git, &[("diff.md", base.clone())]);
            let mut desk = Desk::undrawn(fs, path!("/notes"), "diff.md", cx).await;
            desk.cx.update(|window, _| window.activate_window());
            desk.reset_field_note(NOTE);
            let project = desk
                .workspace
                .read_with(&desk.cx, |workspace, _| workspace.project().clone());
            let buffer = desk.editor.read_with(&desk.cx, |editor, cx| {
                editor.buffer().read(cx).as_singleton().unwrap()
            });
            let diff = project
                .update(&mut desk.cx, |project, cx| {
                    project.open_unstaged_diff(buffer.clone(), cx)
                })
                .await
                .unwrap();
            desk.editor.update(&mut desk.cx, |editor, cx| {
                editor
                    .buffer()
                    .update(cx, |buffer, cx| buffer.add_diff(diff, cx))
            });
            let selection = command_selection(NOTE);
            if visible {
                desk.select(std::slice::from_ref(&selection));
            } else {
                leave_a_selection_behind(&mut desk, NOTE, selection);
                lay_over_end(&desk.editor.clone(), NOTE.find("| x |").unwrap(), &mut desk);
            }
            desk.settle(400);
            let before = desk.see();
            send(&mut desk, name);
            desk.settle(600);
            let after = desk.see();
            let saved = desk
                .fs
                .load(path!("/notes/diff.md").as_ref())
                .await
                .unwrap();
            let expected = if !(visible || exempt) {
                before.text.clone()
            } else if exempt {
                base.clone()
            } else {
                before.text.replace("Alpha", "Omega")
            };
            if after.text != expected
                || (!visible && !exempt && after.covered != before.covered)
                || (!visible && !exempt && saved != disk)
            {
                faults.push(format!(
                    "{name}, visible={visible}: {after:?}; saved {saved:?}"
                ));
            }
            desk.cx.update(|window, _| window.remove_window());
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_apply_diff(cx: &mut TestAppContext) {
    init(false, cx);
    let base_text = NOTE.replace("Alpha", "Omega");
    let mut faults = Vec::new();
    for (name, visible) in [
        ("editor::ApplyDiffHunk", false),
        ("editor::ApplyDiffHunk", true),
        ("editor::ApplyAllDiffHunks", false),
    ] {
        let mut desk = open_in(&base_text, "diff.md", cx, Desk::settle).await;
        let base = desk.editor.read_with(&desk.cx, |editor, cx| {
            editor.buffer().read(cx).as_singleton().unwrap()
        });
        let branch = base.update(&mut desk.cx, |buffer, cx| buffer.branch(cx));
        desk.editor = desk
            .workspace
            .update_in(&mut desk.cx, |workspace, window, cx| {
                let project = workspace.project().clone();
                let editor =
                    cx.new(|cx| Editor::for_buffer(branch.clone(), Some(project), window, cx));
                workspace.active_pane().clone().update(cx, |pane, cx| {
                    pane.take_active_item(window, cx);
                });
                workspace.add_item_to_active_pane(Box::new(editor.clone()), None, true, window, cx);
                editor
            });
        desk.reset_field_note(NOTE);
        let selection = command_selection(NOTE);
        if visible {
            desk.select(std::slice::from_ref(&selection));
        } else {
            leave_a_selection_behind(&mut desk, NOTE, selection);
            lay_over_end(&desk.editor.clone(), NOTE.find("| x |").unwrap(), &mut desk);
        }
        desk.editor.update(&mut desk.cx, |editor, cx| {
            let diff = cx.new(|cx| {
                buffer_diff::BufferDiff::new_with_base_text(
                    &base_text,
                    &branch.read(cx).text_snapshot(),
                    cx,
                )
            });
            editor
                .buffer()
                .update(cx, |buffer, cx| buffer.add_diff(diff, cx));
        });
        let branch_text = desk.see().text;
        send(&mut desk, name);
        desk.settle(400);
        let actual = base.read_with(&desk.cx, |buffer, _| buffer.text());
        let expected = if visible || name == "editor::ApplyAllDiffHunks" {
            &branch_text
        } else {
            &base_text
        };
        if &actual != expected {
            faults.push(format!("{name}, visible={visible}: {actual:?}"));
        }
        desk.cx.update(|window, _| window.remove_window());
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

struct Prediction(Option<edit_prediction_types::EditPrediction>);

impl edit_prediction_types::EditPredictionDelegate for Prediction {
    fn name() -> &'static str {
        "test-note-prediction"
    }
    fn display_name() -> &'static str {
        "Test note prediction"
    }
    fn show_predictions_in_menu() -> bool {
        false
    }

    fn icons(&self, _: &gpui::App) -> edit_prediction_types::EditPredictionIconSet {
        edit_prediction_types::EditPredictionIconSet::new(icons::IconName::ZedPredict)
    }

    fn is_enabled(&self, _: &Entity<language::Buffer>, _: language::Anchor, _: &gpui::App) -> bool {
        true
    }
    fn is_refreshing(&self, _: &gpui::App) -> bool {
        false
    }

    fn refresh(
        &mut self,
        _: Entity<language::Buffer>,
        _: language::Anchor,
        _: Duration,
        _: editor::EditPredictionRequestTrigger,
        _: &mut gpui::Context<Self>,
    ) {
    }
    fn accept(&mut self, _: &mut gpui::Context<Self>) {
        self.0 = None;
    }
    fn discard(
        &mut self,
        _: edit_prediction_types::EditPredictionDiscardReason,
        _: &mut gpui::Context<Self>,
    ) {
    }
    fn suggest(
        &mut self,
        _: &Entity<language::Buffer>,
        _: language::Anchor,
        _: &mut gpui::Context<Self>,
    ) -> Option<edit_prediction_types::EditPrediction> {
        self.0.clone()
    }
}

#[gpui::test]
async fn every_command_acts_in_sight_or_not_at_all_predictions(cx: &mut TestAppContext) {
    init(false, cx);
    let mut desk = open_in(NOTE, "predictions.md", cx, Desk::settle).await;
    let at = NOTE.find("Fish").unwrap();
    let mut faults = Vec::new();
    for (name, written) in [
        ("editor::AcceptEditPrediction", "small rod "),
        ("editor::AcceptNextLineEditPrediction", "small rod "),
        ("editor::AcceptNextWordEditPrediction", "small"),
        ("editor::AcceptPartialCopilotSuggestion", "small"),
    ] {
        for visible in [false, true] {
            desk.reset_field_note(NOTE);
            if visible {
                desk.select(&[at..at]);
            } else {
                leave_a_selection_behind(&mut desk, NOTE, at..at);
                lay_over_end(&desk.editor.clone(), NOTE.find("| x |").unwrap(), &mut desk);
            }
            desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                let buffer = editor.buffer().read(cx).as_singleton().unwrap();
                let anchor = buffer.read(cx).anchor_after(at);
                let predictor = cx.new(|_| {
                    Prediction(Some(edit_prediction_types::EditPrediction::Local {
                        id: None,
                        edits: vec![(anchor..anchor, "small rod ".into())],
                        cursor_position: None,
                        edit_preview: None,
                    }))
                });
                editor.set_edit_prediction_provider(
                    Some(predictor),
                    editor::EditPredictionRequestTrigger::Explicit,
                    window,
                    cx,
                );
            });
            send(&mut desk, "editor::ShowEditPrediction");
            let before = desk.see();
            assert!(
                desk.editor
                    .read_with(&desk.cx, |editor, _| editor.has_active_edit_prediction()),
                "{name}"
            );
            send(&mut desk, name);
            let after = desk.see();
            let mut expected = before.text;
            if visible {
                expected.insert_str(at, written);
            }
            if after.text != expected || (!visible && after.covered != before.covered) {
                faults.push(format!("{name}, visible={visible}: {after:?}"));
            }
            desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
                editor.set_edit_prediction_provider::<Prediction>(
                    None,
                    editor::EditPredictionRequestTrigger::Explicit,
                    window,
                    cx,
                );
            });
        }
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

async fn check(cx: &mut TestAppContext, place: Place) {
    init(false, cx);
    cx.update(|cx| {
        citations::init(cx);
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| settings.editor.cursor_blink = Some(false))
        });
    });
    let commands = commands(cx);
    let note = place.note();
    let mut faults = Vec::new();
    let (mut desk, mut other, mut covered) = open_for_command(cx, place, &note).await;
    if place == Place::Nowhere {
        check_exemptions(&mut desk, &mut faults);
    }

    for (name, action) in &commands {
        // The picker, the selected table, search matches, and branch buffers
        // each have fixtures that can check the command's destination.
        if matches!(
            *name,
            "citations::InsertCitation"
                | "markdown::ToggleSheet"
                | "markdown::AskMeLater"
                | "search::ReplaceAll"
                | "search::ReplaceNext"
                | "editor::ApplyAllDiffHunks"
                | "editor::ApplyDiffHunk"
        ) {
            continue;
        }
        if command_focus(&mut desk, place) != expected_focus(place) {
            desk.cx.update(|window, _| window.remove_window());
            (desk, other, covered) = open_for_command(cx, place, &note).await;
        }
        let focus = desk
            .editor
            .read_with(&desk.cx, |editor, cx| editor.focus_handle(cx));
        let available = desk
            .cx
            .update(|window, cx| window.is_action_available_in(action.as_ref(), &focus, cx));
        if !available {
            desk.cx
                .update(|window, cx| focus.dispatch_action(action.as_ref(), window, cx));
            continue;
        }
        let before = desk.seen();
        assert_ready(&mut desk, &covered, place, &before, name);
        desk.cx
            .update(|window, cx| focus.dispatch_action(action.as_ref(), window, cx));
        let after = if at_cursor(name) {
            desk.see()
        } else {
            wait(Duration::from_millis(150), &desk.cx);
            desk.seen()
        };
        let words = table_command(place, name, &before);
        let wrong_text = after.text != words;
        if wrong_text {
            faults.push(format!(
                "{place:?} {name} wrote {:?}, expected {words:?}",
                after.text
            ));
        }
        if matches!(
            *name,
            "editor::Copy" | "editor::CopyAndTrim" | "editor::Cut" | "markdown::CopyAsMarkdown"
        ) && after
            .clipboard
            .as_deref()
            .is_some_and(|text| text.contains("End."))
        {
            faults.push(format!(
                "{place:?} {name} copied words from under the sheet"
            ));
        }
        if at_cursor(name) && words == before.text {
            let after_cover = covered.update(&mut desk.cx, |editor, cx| covered_from(editor, cx));
            let display = covered.update(&mut desk.cx, |editor, cx| editor.display_text(cx));
            if after_cover.map(|point| point.row) != Some(covered_row(&note))
                || display.contains("End.")
                || after
                    .clipboard
                    .as_deref()
                    .is_some_and(|text| text.contains("End."))
            {
                faults.push(format!("{place:?} {name} uncovered the note"));
            }
        }
        if wrong_text
            || matches!(
                *name,
                "editor::ToggleSplitDiff"
                    | "editor::ToggleReadOnly"
                    | "markdown::ToggleLivePreview"
                    | "markdown::ToggleReadingMode"
                    | "markdown::OpenPreview"
                    | "markdown::OpenPreviewToTheSide"
            )
        {
            desk.cx.update(|window, _| window.remove_window());
            (desk, other, covered) = open_for_command(cx, place, &note).await;
        } else if after.text != before.text
            || after.selections != before.selections
            || after.scroll != before.scroll
            || after.covered != before.covered
            || after.contexts != before.contexts
            || after.field != before.field
            || command_focus(&mut desk, place) != expected_focus(place)
            || desk
                .editor
                .read_with(&desk.cx, |editor, _| editor.has_mouse_context_menu())
            || covered
                .update(&mut desk.cx, |editor, cx| covered_from(editor, cx))
                .map(|point| point.row)
                != Some(covered_row(&note))
        {
            covered = prepare(&mut desk, other.as_mut(), place, &note);
        } else if after.clipboard != before.clipboard {
            desk.cx
                .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("7\t8".into())));
        }
    }
    if place == Place::Nowhere {
        desk.cx.update(|window, _| window.remove_window());
        let mut desk = open_in(NOTE, "in-sight.md", cx, Desk::settle).await;
        check_in_sight(&mut desk, &commands, &mut faults);
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

async fn open_for_command(
    cx: &mut TestAppContext,
    place: Place,
    note: &str,
) -> (Desk, Option<Entity<Editor>>, Entity<Editor>) {
    let mut desk = open_in(note, "pond.md", cx, Desk::settle).await;
    let mut other = (place == Place::Cell).then(|| field_table::split(&mut desk));
    let covered = prepare(&mut desk, other.as_mut(), place, note);
    (desk, other, covered)
}

fn check_in_sight(desk: &mut Desk, commands: &[(&str, Box<dyn Action>)], faults: &mut Vec<String>) {
    const PROSE: &str = "Before. Perch waits here.\n\tZeta Fish 42 and much more beside the edge of the large quiet pond where long words can be wrapped onto a second line for reading.\n  Alpha Pond.\n  Alpha Pond.\nbeta\nfin\ncarp\neel\nzander\npike\nbream\ntrout\n";
    let long_paragraph =
        "The bank follows the winding river for miles without a bend or a break. ".repeat(8);
    for (name, action) in commands.iter().filter(|(name, _)| at_cursor(name)) {
        let selection = match *name {
            // These have their own active completion, formula, or project rows.
            "editor::ConfirmCompletion"
            | "editor::ConfirmCompletionInsert"
            | "editor::ConfirmCompletionReplace"
            | "editor::ComposeCompletion"
            | "editor::AcceptInlayHint"
            | "editor::AcceptEditPrediction"
            | "editor::AcceptNextLineEditPrediction"
            | "editor::AcceptNextWordEditPrediction"
            | "editor::AcceptPartialCopilotSuggestion"
            | "editor::FormatSelections"
            | "editor::Rename"
            | "editor::ApplyDiffHunk"
            | "editor::RevertSelectedHunks"
            | "git::Restore"
            | "git::RestoreAndNext"
            | "editor::WrapSelectionsInTag" => continue,
            "editor::AlignSelections" => vec![7..7, 37..37],
            "editor::RotateSelectionsBackward" | "editor::RotateSelectionsForward" => {
                vec![8..13, 30..34]
            }
            "editor::Transpose" | "editor::CutToEndOfLine" => vec![32..32],
            "editor::ConvertFromBase64" => vec![0..8],
            "editor::UnwrapSyntaxNode" => vec![2..6],
            "editor::ConvertIndentationToTabs" => vec![8..18],
            "editor::Rewrap" => vec![0..0],
            "markdown::ClearHeading" => vec![3..8],
            "editor::JoinLines" => vec![0..12],
            _ => vec![PROSE.find("Zeta").unwrap()..PROSE.len() - 1],
        };
        let suffix = &NOTE[NOTE.find("\n\n| x |").unwrap()..];
        let prose = match *name {
            "editor::ConvertFromBase64" => "UG9uZA==",
            "editor::UnwrapSyntaxNode" => "**Fish**",
            "editor::ConvertIndentationToTabs" => "        Alpha Fish",
            "editor::Rewrap" => long_paragraph.as_str(),
            "markdown::ClearHeading" => "## Alpha Fish",
            // The Markdown indent query wants the continuation of a list item indented.
            "editor::AutoIndent" => "- One\n    Continue the item.\n",
            _ => PROSE,
        };
        let note = format!("{prose}{suffix}");
        let selection = if *name == "editor::AutoIndent" {
            vec![6..prose.len() - 1]
        } else {
            selection
        };
        let selection = if *name == "editor::KillRingYank" {
            desk.start_again(&note, &[8..13]);
            send(desk, "editor::KillRingCut");
            desk.settle(200);
            let at = desk.seen().text.find("Fish").unwrap();
            desk.select(&[at..at]);
            vec![at..at]
        } else {
            desk.start_again(&note, &selection);
            selection
        };
        if *name == "editor::Rewrap" {
            desk.editor.update(&mut desk.cx, |editor, cx| {
                editor.set_hard_wrap(Some(40), cx)
            });
        }
        let before = desk.see();
        assert_eq!(before.selections, selection, "{name}");
        let ready = desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
            editor.show_local_cursors(window, cx) && window.is_action_available(action.as_ref(), cx)
        });
        if !ready {
            faults.push(format!("{name}: no listener at the visible cursor"));
            continue;
        }
        desk.cx
            .update(|window, cx| window.dispatch_action(action.boxed_clone(), cx));
        wait(Duration::from_millis(150), &desk.cx);
        let after = desk.seen();
        if *name == "editor::Rewrap" {
            desk.editor
                .update(&mut desk.cx, |editor, cx| editor.set_hard_wrap(None, cx));
        }
        if after.text == before.text || !after.text.ends_with(suffix) {
            faults.push(format!(
                "{name}: expected an edit in the visible prose, got {:?}",
                after.text
            ));
        }
    }
}

fn prepare(
    desk: &mut Desk,
    mut other: Option<&mut Entity<Editor>>,
    place: Place,
    note: &str,
) -> Entity<Editor> {
    let editor = desk.editor.clone();
    desk.workspace
        .update_in(&mut desk.cx, |workspace, window, cx| {
            workspace.hide_modal(window, cx);
            workspace.activate_item(&editor, true, true, window, cx);
        });
    desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
        editor.dismiss_menus_and_popups(false, window, cx);
        markdown_live_preview::uncover_below(editor, window, cx);
    });
    desk.reset_field_note(note);
    let cursors = [command_selection(note)];
    match place {
        Place::Nowhere => {
            leave_a_selection_behind(desk, note, cursors[0].clone());
            desk.editor.update(&mut desk.cx, |editor, cx| {
                editor.buffer().update(cx, |buffer, cx| {
                    while let Some(step) = buffer.last_transaction_id(cx) {
                        buffer.forget_transaction(step, cx);
                    }
                })
            });
        }
        Place::Cell => {
            desk.select(&cursors);
            desk.press_field("mdlp-cell-0-0");
            let second = other.as_deref_mut().unwrap();
            if desk.cx.update(|window, cx| {
                second
                    .read(cx)
                    .focus_handle(cx)
                    .contains_focused(window, cx)
            }) {
                std::mem::swap(second, &mut desk.editor);
            }
        }
        Place::Cells | Place::Row => {
            desk.select(&cursors);
            select_table(desk, place == Place::Cells);
        }
        Place::EndOfTable => {
            desk.press_field("mdlp-cell-0-0");
            desk.one_key("enter");
            desk.settle(200);
        }
    }
    desk.cx
        .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("7\t8".into())));
    let covered = other.as_deref().unwrap_or(&desk.editor).clone();
    lay_over_end(&covered, note.find("| x |").unwrap(), desk);
    covered
}

fn covered_row(note: &str) -> u32 {
    note.lines().position(|line| line == "End.").unwrap() as u32
}

fn command_focus(desk: &mut Desk, place: Place) -> (bool, bool, bool) {
    desk.editor.update_in(&mut desk.cx, |editor, window, cx| {
        (
            editor.focus_handle(cx).is_focused(window),
            if place == Place::EndOfTable {
                !editor.refuses_command(&editor::actions::Paste, window, cx)
            } else {
                editor.show_local_cursors(window, cx)
            },
            editor.a_field_has_the_keys(window, cx),
        )
    })
}

fn expected_focus(place: Place) -> (bool, bool, bool) {
    if place == Place::Cell {
        (false, false, true)
    } else {
        (true, place == Place::EndOfTable, false)
    }
}

fn assert_ready(
    desk: &mut Desk,
    covered: &Entity<Editor>,
    place: Place,
    before: &Seen,
    name: &str,
) {
    assert_eq!(
        command_focus(desk, place),
        expected_focus(place),
        "{place:?} {name}"
    );
    match place {
        Place::Cell => {
            assert_eq!(
                before.field.as_ref().map(|field| field.0.as_str()),
                Some("1"),
                "{name}"
            );
            assert!(before.in_sight, "{name}");
        }
        Place::Nowhere => assert!(before.text.contains("| 9 | 4 |"), "{name}"),
        Place::Cells | Place::Row => {
            assert_eq!(
                before.selections,
                [command_selection(&before.text)],
                "{name}"
            );
            send(desk, "editor::Copy");
            assert_eq!(
                desk.seen().clipboard.as_deref(),
                Some("3\t4"),
                "{place:?} {name}"
            );
            desk.cx
                .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("7\t8".into())));
        }
        Place::EndOfTable => {
            let at = before.text.find("\nEnd.").unwrap();
            assert_eq!(before.selections, [at..at], "{name}");
        }
    }
    let from = covered.update(&mut desk.cx, |editor, cx| covered_from(editor, cx));
    assert_eq!(
        from.map(|point| point.row),
        Some(covered_row(&before.text)),
        "{place:?} {name}"
    );
}

fn command_selection(note: &str) -> Range<usize> {
    note.find("Alpha").unwrap()..note.find(" Pond").unwrap()
}

fn table_command(place: Place, name: &str, before: &Seen) -> String {
    match (place, name) {
        (_, "editor::ReloadFile") => place.note(),
        (Place::Cells, "editor::Backspace" | "editor::Cut" | "editor::Delete") => {
            before.text.replace("| 3 | 4 |", "|  |  |")
        }
        (Place::Row, "editor::Backspace" | "editor::Cut" | "editor::Delete") => {
            before.text.replace("| 3 | 4 |\n", "")
        }
        (Place::Cells, "editor::Paste") => before.text.replace("| 3 | 4 |", "| 7 | 8 |"),
        (Place::EndOfTable, "editor::Newline") => before.text.replace("\nEnd.", "\n\nEnd."),
        (Place::EndOfTable, "editor::Paste") => before.text.replace("\nEnd.", "\n\n7\t8\n\nEnd."),
        _ => before.text.clone(),
    }
}

fn check_exemptions(desk: &mut Desk, faults: &mut Vec<String>) {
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
            faults.push(format!("{name}: expected refusal={refused}, got {actual}"));
        }
    }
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
    assert!(faults.is_empty(), "{faults:?}");
}

#[gpui::test]
async fn ordinary_typing_lifts_only_the_sheet_in_the_writing_column(cx: &mut TestAppContext) {
    init(false, cx);
    let mut desk = open_in(NOTE, "sheet.md", cx, Desk::settle).await;
    let writing = field_table::split(&mut desk);
    let other = std::mem::replace(&mut desk.editor, writing);
    for view in [&other, &desk.editor] {
        view.update_in(&mut desk.cx, |editor, window, cx| {
            let text = editor.buffer().read(cx).snapshot(cx);
            let at = text.anchor_before(MultiBufferOffset(NOTE.find("After.").unwrap()));
            markdown_live_preview::lay_sheet(editor, at, window, cx);
        });
    }
    desk.settle(300);
    let before = desk.see().covered.expect("the writing column is covered");
    assert_eq!(
        other
            .update(&mut desk.cx, |e, cx| covered_from(e, cx))
            .unwrap()
            .row,
        before
    );
    desk.select(&[0..0]);
    desk.cx.simulate_input("Words. ");
    let after = desk.see();
    assert_eq!(after.text, format!("Words. {NOTE}"));
    assert_eq!(after.covered, None);
    other.update(&mut desk.cx, |editor, cx| {
        assert_eq!(covered_from(editor, cx).unwrap().row, before);
        assert!(!editor.display_text(cx).contains("End."));
    });
}
