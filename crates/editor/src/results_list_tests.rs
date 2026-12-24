//! SUZURI: Lists of results show the files themselves, see `Editor::set_is_results_list`.

use super::*;
use crate::{editor_tests::init_test, test::editor_lsp_test_context::EditorLspTestContext};
use gpui::{ClipboardItem, TestAppContext, UpdateGlobal as _};
use indoc::indoc;
use pretty_assertions::assert_eq;
use workspace::Item as _;

const SOURCE: &str = indoc! {"
    fn load() {}

    fn beam() {
        load();
    }
"};

/// Finds the references to `load`, the way Ctrl+click on a heading does in a note.
async fn list_references(cx: &mut TestAppContext) -> (EditorLspTestContext, Entity<Editor>) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            references_provider: Some(lsp::OneOf::Left(true)),
            definition_provider: Some(lsp::OneOf::Left(true)),
            code_action_provider: Some(lsp::CodeActionProviderCapability::Simple(true)),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;
    cx.set_state(&SOURCE.replace("fn load", "fn ˇload"));
    cx.lsp
        .set_request_handler::<lsp::request::References, _, _>(move |params, _| async move {
            let uri = params.text_document_position.text_document.uri;
            Ok(Some(vec![
                lsp::Location {
                    uri: uri.clone(),
                    range: lsp::Range::new(lsp::Position::new(0, 3), lsp::Position::new(0, 7)),
                },
                lsp::Location {
                    uri,
                    range: lsp::Range::new(lsp::Position::new(3, 4), lsp::Position::new(3, 8)),
                },
            ]))
        });
    let navigated = cx
        .update_editor(|editor, window, cx| {
            editor.find_all_references(&FindAllReferences::default(), window, cx)
        })
        .unwrap()
        .await
        .unwrap();
    assert_eq!(navigated, Navigated::Yes);
    cx.run_until_parked();
    let references = active_editor(&mut cx);
    references.update(&mut cx.cx.cx, |references, cx| {
        assert!(!references.buffer.read(cx).is_singleton());
    });
    (cx, references)
}

fn active_editor(cx: &mut EditorLspTestContext) -> Entity<Editor> {
    cx.update_workspace(|workspace, _, cx| workspace.active_item_as::<Editor>(cx).unwrap())
}

fn allow_editing_in_results(cx: &mut EditorLspTestContext) {
    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.editor.edit_in_results = Some(true);
            });
        });
    });
}

#[gpui::test]
async fn test_typing_over_references_changes_no_file(cx: &mut TestAppContext) {
    let (mut cx, _) = list_references(cx).await;
    cx.write_to_clipboard(ClipboardItem::new_string("pasted".into()));
    for select_all in [false, true] {
        if select_all {
            cx.dispatch_action(SelectAll);
        }
        cx.simulate_input("typed");
        cx.dispatch_action(Paste);
        cx.dispatch_action(Backspace);
        cx.dispatch_action(Cut);
        cx.dispatch_action(DeleteLine);
        cx.run_until_parked();
        assert_eq!(cx.buffer_text(), SOURCE);
    }

    // Enter goes to the file, with nothing selected that the next key could replace.
    cx.dispatch_action(Newline);
    cx.run_until_parked();
    assert_eq!(active_editor(&mut cx), cx.editor);
    cx.assert_editor_state(&format!("ˇ{SOURCE}"));
}

/// The next key typed would replace the heading that a link goes to.
#[gpui::test]
async fn test_following_a_link_from_a_list_selects_nothing(cx: &mut TestAppContext) {
    let (mut cx, _) = list_references(cx).await;
    cx.lsp
        .set_request_handler::<lsp::request::GotoDefinition, _, _>(move |params, _| async move {
            Ok(Some(lsp::GotoDefinitionResponse::Scalar(lsp::Location {
                uri: params.text_document_position_params.text_document.uri,
                range: lsp::Range::new(lsp::Position::new(2, 3), lsp::Position::new(2, 7)),
            })))
        });
    cx.dispatch_action(GoToDefinition::default());
    cx.run_until_parked();
    assert_eq!(active_editor(&mut cx), cx.editor);
    cx.assert_editor_state(&SOURCE.replace("beam", "ˇbeam"));
}

/// Choosing from a menu is asking for the change by name.
#[gpui::test]
async fn test_a_quick_fix_can_be_chosen_in_a_list(cx: &mut TestAppContext) {
    let (mut cx, references) = list_references(cx).await;
    cx.lsp
        .set_request_handler::<lsp::request::CodeActionRequest, _, _>(
            move |params, _| async move {
                let edit = lsp::TextEdit::new(
                    lsp::Range::new(lsp::Position::new(2, 3), lsp::Position::new(2, 7)),
                    "frame".into(),
                );
                Ok(Some(vec![lsp::CodeActionOrCommand::CodeAction(
                    lsp::CodeAction {
                        title: "Call it a frame".into(),
                        edit: Some(lsp::WorkspaceEdit {
                            changes: Some(
                                [(params.text_document.uri, vec![edit])]
                                    .into_iter()
                                    .collect(),
                            ),
                            ..lsp::WorkspaceEdit::default()
                        }),
                        ..lsp::CodeAction::default()
                    },
                )]))
            },
        );
    cx.dispatch_action(MoveRight);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.dispatch_action(ToggleCodeActions {
        deployed_from: None,
        quick_launch: false,
    });
    cx.run_until_parked();
    references.update(&mut cx.cx.cx, |references, _| {
        assert!(references.context_menu_visible(), "the menu is offered");
    });
    cx.dispatch_action(ConfirmCodeAction::default());
    cx.run_until_parked();
    assert_eq!(cx.buffer_text(), SOURCE.replace("beam", "frame"));
}

/// These reach an editor without a key that types: a drag, a snippet, a completion.
#[gpui::test]
async fn test_dragging_and_snippets_over_references_change_no_file(cx: &mut TestAppContext) {
    let (mut cx, references) = list_references(cx).await;
    cx.dispatch_action(SelectAll);
    references.update_in(&mut cx.cx.cx, |references, window, cx| {
        let selection = *references.selections.newest_anchor();
        for is_cut in [false, true] {
            references.move_selection_on_drop(
                &selection,
                DisplayPoint::new(DisplayRow(2), 0),
                is_cut,
                window,
                cx,
            );
        }
    });
    assert_eq!(cx.buffer_text(), SOURCE);

    cx.dispatch_action(SelectAll);
    cx.dispatch_action(InsertSnippet {
        language: None,
        name: None,
        snippet: Some("snippet".into()),
    });
    assert_eq!(cx.buffer_text(), SOURCE);

    references.update_in(&mut cx.cx.cx, |references, window, cx| {
        references.show_word_completions(&ShowWordCompletions, window, cx);
    });
    cx.run_until_parked();
    cx.dispatch_action(ComposeCompletion::default());
    cx.run_until_parked();
    assert_eq!(cx.buffer_text(), SOURCE);
}

#[gpui::test]
async fn test_references_can_be_edited_with_the_setting(cx: &mut TestAppContext) {
    let (mut cx, _) = list_references(cx).await;
    allow_editing_in_results(&mut cx);
    cx.run_until_parked();
    cx.simulate_input("force");
    assert_eq!(cx.buffer_text(), SOURCE.replacen("load", "force", 1));
}

#[gpui::test]
async fn test_a_named_replace_in_a_list_of_results_is_kept_and_undone(cx: &mut TestAppContext) {
    let (mut cx, references) = list_references(cx).await;
    let match_range = references.update(&mut cx.cx.cx, |references, cx| {
        let snapshot = references.buffer.read(cx).snapshot(cx);
        let start = MultiBufferOffset(snapshot.text().find("load").unwrap());
        snapshot.anchor_before(start)..snapshot.anchor_after(start + 4usize)
    });
    let replace = |cx: &mut EditorLspTestContext| {
        references.update_in(&mut cx.cx.cx, |references, window, cx| {
            references.transact(window, cx, |references, _, cx| {
                references.replace_ranges(vec![(match_range.clone(), "force".into())], cx);
            });
        });
        cx.run_until_parked();
    };

    replace(&mut cx);
    assert_eq!(cx.buffer_text(), SOURCE.replacen("load", "force", 1));
    references.update(&mut cx.cx.cx, |references, cx| {
        assert!(references.read_only(cx));
        assert!(references.can_save(cx), "otherwise the replace is lost");
    });
    cx.dispatch_action(Undo);
    assert_eq!(cx.buffer_text(), SOURCE);

    // An editor that somebody locked stays locked.
    references.update(&mut cx.cx.cx, |references, _| {
        references.set_read_only(true)
    });
    replace(&mut cx);
    cx.dispatch_action(Redo);
    assert_eq!(cx.buffer_text(), SOURCE);
}

#[gpui::test]
async fn test_selections_opened_for_editing_stay_editable(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(lsp::ServerCapabilities::default(), cx).await;
    cx.set_state(&SOURCE.replace("load", "«loadˇ»"));
    cx.dispatch_action(OpenSelectionsInMultibuffer);
    cx.run_until_parked();
    active_editor(&mut cx).update(&mut cx.cx.cx, |editor, cx| {
        assert!(!editor.buffer.read(cx).is_singleton());
    });
    cx.simulate_input("force");
    assert_eq!(cx.buffer_text(), SOURCE.replace("load", "force"));
}

/// A page of reading mode is read only as well, and nothing may be undone there unseen.
#[gpui::test]
async fn test_a_page_stays_locked(cx: &mut TestAppContext) {
    struct Page;
    impl Addon for Page {
        fn to_any(&self) -> &dyn std::any::Any {
            self
        }
        fn is_page(&self) -> bool {
            true
        }
    }

    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(lsp::ServerCapabilities::default(), cx).await;
    cx.set_state(&format!("ˇ{SOURCE}"));
    cx.simulate_input("typed");
    let typed = format!("typed{SOURCE}");
    assert_eq!(cx.buffer_text(), typed);
    cx.update_editor(|editor, _, cx| {
        editor.register_addon(Page);
        assert!(editor.is_locked(cx));
        assert!(editor.can_save(cx));
        cx.notify();
    });
    cx.run_until_parked();

    cx.dispatch_action(Undo);
    cx.dispatch_action(Redo);
    cx.dispatch_action(Newline);
    cx.simulate_input("more");
    cx.run_until_parked();
    assert_eq!(cx.buffer_text(), typed);
}
