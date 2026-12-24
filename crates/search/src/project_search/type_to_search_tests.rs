//! A folder search shows the notes themselves. These tests type, paste and
//! delete in every state a search can be left in, and then read the files.

use std::{path::Path, sync::Arc, time::Duration};

use super::*;
use editor::{
    MultiBufferOffset,
    actions::{
        Backspace, Cut, Delete, MoveToBeginning, Newline, OpenExcerpts, Paste, SelectAll, Undo,
    },
};
use gpui::{
    ClipboardItem, EntityInputHandler as _, KeyDownEvent, Keystroke, TestAppContext,
    VisualTestContext,
};
use language::{BracketPair, BracketPairConfig, LanguageConfig};
use pretty_assertions::assert_eq;
use project::{FakeFs, Fs as _};
use serde_json::json;
use settings::{KeymapFile, SettingsStore};
use util::path;
use workspace::{DeploySearch, MultiWorkspace};

const FORMULA_BOOK: &str =
    "# Formula book\n\nA bar is an EA/L spring.\n\n\n\n\n\nThe bar matrix holds EA/L four times.\n";
const EXERCISE: &str = "# Exercise 4\n\nThe rod has only the stiffness EA/L.\n";
const OTHER_COURSE: &str = "# Other course\n\nEA/L is mentioned here too.\n";

struct Notes {
    fs: Arc<FakeFs>,
    workspace: Entity<Workspace>,
    cx: VisualTestContext,
}

impl Notes {
    async fn open(cx: &mut TestAppContext) -> Self {
        cx.update(|cx| {
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            crate::init(cx);
            cx.bind_keys(
                KeymapFile::load_asset_allow_partial_failure(settings::DEFAULT_KEYMAP_PATH, cx)
                    .unwrap(),
            );
        });
        let fs = FakeFs::new(cx.background_executor.clone());
        fs.insert_tree(
            path!("/notes"),
            json!({
                "course": { "book.md": FORMULA_BOOK, "exercise.md": EXERCISE },
                "other": { "other.md": OTHER_COURSE },
            }),
        )
        .await;
        let project = Project::test(fs.clone(), [path!("/notes").as_ref()], cx).await;
        let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = window
            .read_with(cx, |window, _| window.workspace().clone())
            .unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        workspace.update_in(&mut cx, |workspace, window, cx| {
            // Both bars, as in the app: the first passes commands on to the second.
            let page_search_bar = cx.new(|cx| BufferSearchBar::new(None, window, cx));
            let search_bar = cx.new(|_| ProjectSearchBar::new());
            workspace.active_pane().update(cx, |pane, cx| {
                pane.toolbar().update(cx, |toolbar, cx| {
                    toolbar.add_item(page_search_bar, window, cx);
                    toolbar.add_item(search_bar, window, cx);
                })
            });
        });
        Self { fs, workspace, cx }
    }

    fn search_everywhere(&mut self) {
        self.cx.dispatch_action(DeploySearch::default());
        self.cx.run_until_parked();
    }

    fn search_in_folder(&mut self, directory: &str) {
        self.cx
            .dispatch_action(zed_actions::search::NewSearchInDirectory {
                directory: directory.to_string(),
            });
        self.cx.run_until_parked();
    }

    /// Types the search and presses Enter, which moves the focus into the results.
    fn search_for(&mut self, query: &str) {
        self.cx.simulate_input(query);
        self.settle();
        self.cx.simulate_keystrokes("enter");
        self.settle();
        assert_eq!(self.query(), query);
        assert!(self.results_are_focused(), "Enter goes to the results");
        assert!(self.match_count() > 0, "nothing was found for {query}");
    }

    /// Long enough for a search while typing and for the autosave of the shipped settings.
    fn settle(&mut self) {
        self.cx.executor().advance_clock(Duration::from_secs(3));
        self.cx.run_until_parked();
    }

    fn view(&mut self) -> Entity<ProjectSearchView> {
        self.workspace.read_with(&self.cx, |workspace, cx| {
            workspace
                .active_item(cx)
                .and_then(|item| item.downcast::<ProjectSearchView>())
                .expect("a search should be open")
        })
    }

    fn query(&mut self) -> String {
        self.view()
            .read_with(&self.cx, |view, cx| view.search_query_text(cx))
    }

    fn match_count(&mut self) -> usize {
        self.view()
            .read_with(&self.cx, |view, cx| view.get_matches(cx).len())
    }

    fn results_are_focused(&mut self) -> bool {
        self.view().update_in(&mut self.cx, |view, window, cx| {
            view.results_editor.focus_handle(cx).is_focused(window)
        })
    }

    fn query_is_focused(&mut self) -> bool {
        self.view().update_in(&mut self.cx, |view, window, cx| {
            view.query_editor.focus_handle(cx).is_focused(window)
        })
    }

    async fn file(&mut self, path: &str) -> String {
        self.settle();
        self.fs.load(Path::new(path)).await.unwrap()
    }

    /// Reads the files, and what the open notes would write into them.
    async fn assert_untouched(&mut self, after: &str) {
        for (path, text) in [
            (path!("/notes/course/book.md"), FORMULA_BOOK),
            (path!("/notes/course/exercise.md"), EXERCISE),
            (path!("/notes/other/other.md"), OTHER_COURSE),
        ] {
            assert_eq!(self.file(path).await, text, "{path} after {after}");
        }
        self.assert_no_note_is_changed(after);
    }

    fn assert_no_note_is_changed(&mut self, after: &str) {
        let project = self
            .workspace
            .read_with(&self.cx, |workspace, _| workspace.project().clone());
        project.read_with(&self.cx, |project, cx| {
            for buffer in project.opened_buffers(cx) {
                assert!(
                    !buffer.read(cx).is_dirty(),
                    "a note is changed after {after}"
                );
            }
        });
    }
}

pub(super) fn allow_editing_in_results(cx: &mut TestAppContext) {
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.editor.edit_in_results = Some(true);
            });
        });
    });
    cx.run_until_parked();
}

#[gpui::test]
async fn test_a_second_search_goes_into_the_search_box(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes.search_everywhere();
    notes.search_for("EA/L");

    notes.cx.simulate_input("bar matrix");
    notes.assert_untouched("typing the next search").await;
    assert_eq!(notes.query(), "bar matrix");
    assert!(notes.query_is_focused());
    assert_eq!(notes.match_count(), 1);
}

#[gpui::test]
async fn test_select_all_and_a_second_search_goes_into_the_search_box(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes.search_everywhere();
    notes.search_for("EA/L");

    notes.cx.dispatch_action(SelectAll);
    notes.cx.simulate_input("bar matrix");
    notes.assert_untouched("selecting all and typing").await;
    assert_eq!(notes.query(), "bar matrix");
    assert!(notes.query_is_focused());
}

#[gpui::test]
async fn test_pasting_over_results_goes_into_the_search_box(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes
        .cx
        .write_to_clipboard(ClipboardItem::new_string("bar matrix".into()));
    for select_all in [false, true] {
        notes.search_everywhere();
        notes.cx.dispatch_action(SelectAll);
        notes.search_for("EA/L");
        if select_all {
            notes.cx.dispatch_action(SelectAll);
        }
        notes.cx.dispatch_action(Paste);
        notes.assert_untouched("pasting").await;
        assert_eq!(notes.query(), "bar matrix");
        assert!(notes.query_is_focused());
    }
}

#[gpui::test]
async fn test_deleting_and_cutting_in_results_changes_no_note(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes.search_everywhere();
    notes.search_for("EA/L");
    for select_all in [false, true] {
        if select_all {
            notes.cx.dispatch_action(SelectAll);
        }
        notes.cx.dispatch_action(Backspace);
        notes.cx.dispatch_action(Delete);
        notes.cx.dispatch_action(Cut);
        notes
            .cx
            .simulate_keystrokes("backspace delete tab shift-tab space");
        notes.assert_untouched("deleting and cutting").await;
        assert_eq!(notes.query(), "EA/L");
    }
}

#[gpui::test]
async fn test_a_search_started_in_the_file_list_changes_no_note(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    for select_all in [false, true] {
        notes.search_in_folder("course");
        notes.search_for("EA/L");
        assert_eq!(notes.match_count(), 3, "only the folder is searched");
        if select_all {
            notes.cx.dispatch_action(SelectAll);
        }
        notes.cx.simulate_input("bar matrix");
        notes.assert_untouched("a search in a folder").await;
        assert_eq!(notes.query(), "bar matrix");
    }
}

/// The focus gets into the results in other ways than Enter.
#[gpui::test]
async fn test_typing_after_moving_into_the_results_changes_no_note(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes.search_everywhere();
    notes.cx.simulate_input("EA/L");
    notes.settle();
    notes.cx.dispatch_action(ToggleFocus);
    assert!(notes.results_are_focused());
    notes.cx.simulate_keystrokes("down down end");
    notes.cx.simulate_input("rod");
    notes.assert_untouched("Escape and typing").await;
    assert_eq!(notes.query(), "rod");

    notes.cx.simulate_keystrokes("enter");
    notes.settle();
    assert!(notes.results_are_focused());
    notes.cx.simulate_input("beam, not found");
    notes.settle();
    assert_eq!(notes.query(), "beam, not found");
    notes.assert_untouched("a search without results").await;
}

/// On a French keyboard "ê" is typed with a dead key, which announces "^" first.
#[gpui::test]
async fn test_a_dead_key_over_results_goes_into_the_search_box(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes.search_everywhere();
    notes.search_for("EA/L");
    let view = notes.view();
    let results = view.read_with(&notes.cx, |view, _| view.results_editor.clone());
    results.update_in(&mut notes.cx, |results, window, cx| {
        results.replace_and_mark_text_in_range(None, "^", None, window, cx);
    });
    assert_eq!(notes.query(), "^");
    assert!(notes.query_is_focused());
    let query = view.read_with(&notes.cx, |view, _| view.query_editor.clone());
    query.update_in(&mut notes.cx, |query, window, cx| {
        query.replace_text_in_range(None, "ê", window, cx);
    });
    notes.cx.simulate_input("tre");
    assert_eq!(notes.query(), "être");
    notes.assert_untouched("a dead key").await;
}

#[gpui::test]
async fn test_a_bracket_typed_over_results_replaces_the_old_regex(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes.workspace.update(&mut notes.cx, |workspace, cx| {
        let brackets = BracketPairConfig {
            pairs: vec![BracketPair {
                start: "(".into(),
                end: ")".into(),
                close: true,
                surround: true,
                newline: false,
            }],
            ..BracketPairConfig::default()
        };
        workspace
            .project()
            .read(cx)
            .languages()
            .add(Arc::new(Language::new(
                LanguageConfig {
                    name: "Regex".into(),
                    brackets,
                    ..LanguageConfig::default()
                },
                None,
            )));
    });
    notes.search_everywhere();
    let view = notes.view();
    view.update(&mut notes.cx, |view, cx| {
        view.toggle_search_option(SearchOptions::REGEX, cx)
    });
    notes.search_for("EA/L");
    notes.cx.simulate_input("(bar|rod)");
    assert_eq!(notes.query(), "(bar|rod)");
    notes.assert_untouched("typing a regex").await;
}

/// The repeats of a key go to whatever has the focus by then.
#[gpui::test]
async fn test_holding_enter_puts_no_line_breaks_into_a_note(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    for from_results in [false, true] {
        notes.search_everywhere();
        notes.cx.dispatch_action(SelectAll);
        if from_results {
            notes.search_for("bar matrix");
        } else {
            notes.cx.simulate_input("bar matrix");
            notes.settle();
        }
        for is_held in [false, true, true, true] {
            notes.cx.simulate_event(KeyDownEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
                is_held,
                prefer_character_input: false,
            });
            notes.settle();
        }
        notes.assert_untouched("holding Enter").await;
        let is_note_open = notes.workspace.read_with(&notes.cx, |workspace, cx| {
            let item = workspace.active_item(cx).unwrap();
            item.downcast::<Editor>().is_some()
        });
        assert_eq!(is_note_open, from_results, "only the first press counts");
    }
}

// Every command an editor knows, in four parts because all of them take long.
#[gpui::test]
async fn test_no_editor_command_changes_a_note_part_1(cx: &mut TestAppContext) {
    ask_for_every_fourth_command(0, cx).await;
}

#[gpui::test]
async fn test_no_editor_command_changes_a_note_part_2(cx: &mut TestAppContext) {
    ask_for_every_fourth_command(1, cx).await;
}

#[gpui::test]
async fn test_no_editor_command_changes_a_note_part_3(cx: &mut TestAppContext) {
    ask_for_every_fourth_command(2, cx).await;
}

#[gpui::test]
async fn test_no_editor_command_changes_a_note_part_4(cx: &mut TestAppContext) {
    ask_for_every_fourth_command(3, cx).await;
}

async fn ask_for_every_fourth_command(first: usize, cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes
        .cx
        .write_to_clipboard(ClipboardItem::new_string("pasted".into()));
    let actions = notes.cx.update(|_, cx| {
        cx.all_action_names()
            .iter()
            .filter(|name| name.starts_with("editor::"))
            // The test platform panics at these two.
            .filter(|name| {
                ![
                    "editor::RevealInFileManager",
                    "editor::ShowCharacterPalette",
                ]
                .contains(name)
            })
            .filter_map(|name| cx.build_action(name, None).ok())
            .collect::<Vec<_>>()
    });
    assert!(actions.len() > 200, "only {} commands", actions.len());

    notes.search_everywhere();
    notes.search_for("EA/L");
    let view = notes.view();
    for action in actions.into_iter().skip(first).step_by(4) {
        let name = action.name();
        // The command before may have opened a note, or a prompt that keeps the focus.
        for _ in 0..3 {
            notes
                .workspace
                .update_in(&mut notes.cx, |workspace, window, cx| {
                    workspace.activate_item(&view, true, true, window, cx);
                });
            view.update_in(&mut notes.cx, |view, window, cx| {
                view.focus_results_editor(window, cx)
            });
            notes.cx.run_until_parked();
            if notes.results_are_focused() {
                break;
            }
            notes.cx.dispatch_action(menu::Cancel);
        }
        assert!(
            notes.results_are_focused(),
            "{name} would not reach the results"
        );
        view.update_in(&mut notes.cx, |view, window, cx| {
            view.results_editor
                .update(cx, |editor, cx| editor.select_all(&SelectAll, window, cx));
        });
        notes
            .cx
            .update(|window, cx| window.dispatch_action(action, cx));
        notes.cx.run_until_parked();
        notes.cx.run_until_parked();
        notes.assert_no_note_is_changed(name);
    }
    notes.assert_untouched("every command").await;
}

#[gpui::test]
async fn test_enter_in_the_results_opens_the_note(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    for open in ["enter", "alt-enter"] {
        notes.search_everywhere();
        notes.cx.dispatch_action(SelectAll);
        notes.search_for("bar matrix");
        match open {
            "enter" => notes.cx.simulate_keystrokes("enter"),
            _ => notes.cx.dispatch_action(OpenExcerpts),
        }
        notes.settle();
        let editor = notes.workspace.read_with(&notes.cx, |workspace, cx| {
            workspace
                .active_item(cx)
                .and_then(|item| item.downcast::<Editor>())
                .expect("the note should be open")
        });
        editor.update_in(&mut notes.cx, |editor, window, cx| {
            assert!(editor.focus_handle(cx).is_focused(window));
            assert_eq!(editor.text(cx), FORMULA_BOOK);
            let match_start = MultiBufferOffset(FORMULA_BOOK.find("bar matrix").unwrap());
            let snapshot = editor.display_snapshot(cx);
            assert_eq!(
                editor.selections.ranges::<MultiBufferOffset>(&snapshot),
                [match_start..match_start],
                "one cursor at the match and nothing selected, so that typing replaces nothing"
            );
        });
        notes.assert_untouched("opening a result").await;
    }

    // An opened note is an ordinary note.
    notes.cx.simulate_input("small ");
    assert_eq!(
        notes.file(path!("/notes/course/book.md")).await,
        FORMULA_BOOK.replace("bar matrix", "small bar matrix"),
    );
}

#[gpui::test]
async fn test_arrows_and_next_match_walk_through_the_results(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes.search_everywhere();
    notes.search_for("EA/L");
    let view = notes.view();
    let line = |notes: &mut Notes| {
        view.update_in(&mut notes.cx, |view, _, cx| {
            view.results_editor.update(cx, |editor, cx| {
                let snapshot = editor.display_snapshot(cx);
                editor.selections.newest_display(&snapshot).head().row().0
            })
        })
    };
    let active_match =
        |notes: &mut Notes| view.read_with(&notes.cx, |view, _| view.active_match_index);
    assert_eq!(active_match(&mut notes), Some(0));
    notes.cx.dispatch_action(SelectNextMatch);
    assert_eq!(active_match(&mut notes), Some(1));
    notes.cx.dispatch_action(SelectNextMatch);
    assert_eq!(active_match(&mut notes), Some(2));

    let match_line = line(&mut notes);
    notes.cx.simulate_keystrokes("up");
    assert_eq!(line(&mut notes), match_line - 1);
    notes.cx.simulate_keystrokes("down");
    assert_eq!(line(&mut notes), match_line);
    assert!(notes.results_are_focused());
    notes.assert_untouched("walking through the results").await;
}

#[gpui::test]
async fn test_the_replace_row_still_replaces_and_saves(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes.cx.dispatch_action(DeploySearch {
        replace_enabled: true,
        ..DeploySearch::default()
    });
    notes.cx.run_until_parked();
    notes.search_for("EA/L");
    let view = notes.view();
    view.update_in(&mut notes.cx, |view, window, cx| {
        assert!(view.replace_enabled);
        view.replacement_editor
            .update(cx, |editor, cx| editor.set_text("k", window, cx));
        window.focus(&view.replacement_editor.focus_handle(cx), cx);
    });
    notes.cx.run_until_parked();

    notes.cx.dispatch_action(ReplaceNext);
    assert_eq!(
        notes.file(path!("/notes/course/book.md")).await,
        FORMULA_BOOK.replacen("EA/L", "k", 1),
        "one match is replaced and saved"
    );
    assert_eq!(
        notes.file(path!("/notes/course/exercise.md")).await,
        EXERCISE
    );

    notes.cx.dispatch_action(ReplaceAll);
    for (path, text) in [
        (path!("/notes/course/book.md"), FORMULA_BOOK),
        (path!("/notes/course/exercise.md"), EXERCISE),
        (path!("/notes/other/other.md"), OTHER_COURSE),
    ] {
        assert_eq!(notes.file(path).await, text.replace("EA/L", "k"), "{path}");
    }

    // A replace that went wrong can be taken back where its results are listed.
    view.update_in(&mut notes.cx, |view, window, cx| {
        view.focus_results_editor(window, cx)
    });
    notes.cx.run_until_parked();
    notes.cx.dispatch_action(Undo);
    notes.cx.dispatch_action(Undo);
    notes.assert_untouched("undoing both").await;
}

#[gpui::test]
async fn test_undoing_a_replace_keeps_what_was_written_since(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes.search_everywhere();
    notes.search_for("bar matrix");
    let view = notes.view();
    view.update_in(&mut notes.cx, |view, window, cx| {
        view.replacement_editor
            .update(cx, |editor, cx| editor.set_text("k", window, cx));
        view.replace_all(&ReplaceAll, window, cx);
    });
    notes.settle();
    notes.cx.simulate_keystrokes("enter");
    notes.settle();
    notes.cx.dispatch_action(MoveToBeginning);
    notes.cx.simulate_input("Read it again. ");
    let book = path!("/notes/course/book.md");
    let written = format!("Read it again. {FORMULA_BOOK}");
    assert_eq!(
        notes.file(book).await,
        written.replace("bar matrix", "k"),
        "replaced, and written in the note itself"
    );

    notes
        .workspace
        .update_in(&mut notes.cx, |workspace, window, cx| {
            workspace.activate_item(&view, true, true, window, cx);
        });
    notes.settle();
    view.update_in(&mut notes.cx, |view, window, cx| {
        view.focus_results_editor(window, cx)
    });
    notes.cx.run_until_parked();
    notes.cx.dispatch_action(Undo);
    assert_eq!(notes.file(book).await, written);
    notes.cx.dispatch_action(Undo);
    assert_eq!(notes.file(book).await, written, "there is no more to undo");
    notes.cx.dispatch_action(editor::actions::Redo);
    assert_eq!(notes.file(book).await, written.replace("bar matrix", "k"));
}

#[gpui::test]
async fn test_results_can_be_edited_with_the_setting(cx: &mut TestAppContext) {
    let mut notes = Notes::open(cx).await;
    notes.search_everywhere();
    notes.search_for("bar matrix");
    allow_editing_in_results(&mut notes.cx);

    notes.cx.simulate_input("rod matrix");
    assert_eq!(notes.query(), "bar matrix");
    assert_eq!(
        notes.file(path!("/notes/course/book.md")).await,
        FORMULA_BOOK.replace("bar matrix", "rod matrix"),
    );
    notes.cx.dispatch_action(Newline);
    assert!(notes.results_are_focused(), "Enter is a new line again");
    assert_eq!(
        notes.file(path!("/notes/course/book.md")).await,
        FORMULA_BOOK.replace("bar matrix", "rod matrix\n"),
    );
}
