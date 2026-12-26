//! The program is started in the ways there are, after tabs were left with something unsaved. The
//! start goes the way of the app, through `open_paths`, and the database is the one of before.

use super::*;
use workspace::{AppState, OpenOptions, OpenResult};

const MINE: &str = "Mine, and nowhere else.";
const OTHER: &str = "A second tab with something unsaved.";
const PAGE: &str = "A page without a file.";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Start {
    Nothing,
    Folder,
    File,
    Both,
}

pub(super) struct Program {
    app_state: Arc<AppState>,
    pub(super) fs: Arc<FakeFs>,
}

impl Program {
    pub(super) async fn new(cx: &mut TestAppContext) -> Self {
        init_test(cx);
        let app_state = cx.update(|cx| AppState::test(cx));
        cx.update(|cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.workspace.autosave = Some(AutosaveSetting::Off);
                })
            })
        });
        let fs = app_state.fs.clone();
        cx.update(|cx| KeptVersions::init(path!("/kept").into(), fs.clone(), cx));
        let fs = app_state.fs.as_fake();
        fs.insert_tree(
            path!("/notes"),
            json!({ "note.md": NOTE, "other.md": NOTE }),
        )
        .await;
        Self { app_state, fs }
    }

    pub(super) async fn open(
        &self,
        paths: &[&str],
        cx: &mut TestAppContext,
    ) -> (Entity<Workspace>, VisualTestContext) {
        let paths = paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        let opened = cx.update(|cx| {
            workspace::open_paths(&paths, self.app_state.clone(), OpenOptions::default(), cx)
        });
        let OpenResult {
            window, workspace, ..
        } = opened.await.unwrap();
        cx.run_until_parked();
        (workspace, VisualTestContext::from_window(window.into(), cx))
    }

    /// Leaves three tabs with something unsaved, one of them "not being saved", and quits.
    async fn leave_unsaved(&self, cx: &mut TestAppContext) -> SessionWorkspace {
        let (workspace, mut window) = self.open(&[path!("/notes")], cx).await;
        let cx = &mut window;
        let other = open_file(&workspace, path!("/notes/other.md"), cx).await;
        write(&other, "Second.", OTHER, cx);
        let untitled = workspace
            .update_in(cx, |workspace, window, cx| {
                Editor::new_in_workspace(workspace, window, cx)
            })
            .await
            .unwrap();
        cx.run_until_parked();
        untitled.update_in(cx, |editor, window, cx| editor.insert(PAGE, window, cx));
        let note = open_file(&workspace, path!("/notes/note.md"), cx).await;
        write(&note, "First.", MINE, cx);
        self.fs
            .save(
                path!("/notes/note.md").as_ref(),
                &"Theirs.\n".into(),
                Default::default(),
            )
            .await
            .unwrap();
        wait(SETTLED, cx);
        assert!(page(&note, cx).contains(MINE));
        assert_eq!(file(&self.fs).await, "Theirs.\n");
        quit(&workspace, cx).await
    }

    pub(super) async fn start(
        &self,
        start: Start,
        saved: &SessionWorkspace,
        cx: &mut TestAppContext,
    ) {
        let folder = path!("/notes");
        let note = path!("/notes/note.md");
        if matches!(start, Start::Nothing | Start::File) {
            // As `main` does it when no folder is named.
            let restored = cx.update(|cx| {
                workspace::open_saved_workspace(saved, self.app_state.clone(), true, cx)
            });
            restored.await.unwrap();
            cx.run_until_parked();
        }
        match start {
            Start::Nothing => {}
            Start::Folder => drop(self.open(&[folder], cx).await),
            Start::File => drop(self.open(&[note], cx).await),
            Start::Both => drop(self.open(&[folder, note], cx).await),
        }
        cx.executor().advance_clock(SETTLED);
        cx.run_until_parked();
    }

    /// Whether `words` are on a page or in a kept version.
    async fn is_somewhere(&self, words: &str, cx: &mut TestAppContext) -> bool {
        is_on_a_page(words, cx) || self.is_in_a_kept_version(words, cx).await
    }

    async fn is_in_a_kept_version(&self, words: &str, cx: &mut TestAppContext) -> bool {
        let Some((store, fs)) = cx.update(|cx| KeptVersions::store(cx)) else {
            return false;
        };
        for note in [path!("/notes/note.md"), path!("/notes/other.md"), NEW_NOTE] {
            for kept in store.versions(fs.as_ref(), note.as_ref()).await.unwrap() {
                if fs.load(&kept.path).await.unwrap().contains(words) {
                    return true;
                }
            }
        }
        false
    }
}

pub(super) fn editors(cx: &mut TestAppContext) -> Vec<Entity<Editor>> {
    let windows = cx.windows();
    let windows = windows
        .into_iter()
        .filter_map(|window| window.downcast::<MultiWorkspace>());
    let mut editors = Vec::new();
    for window in windows {
        window
            .read_with(cx, |window, cx| {
                for workspace in window.workspaces() {
                    editors.extend(workspace.read(cx).items_of_type::<Editor>(cx));
                }
            })
            .unwrap();
    }
    editors
}

fn is_on_a_page(words: &str, cx: &mut TestAppContext) -> bool {
    editors(cx)
        .iter()
        .any(|editor| editor.read_with(cx, |editor, cx| editor.text(cx).contains(words)))
}

pub(super) async fn open_file(
    workspace: &Entity<Workspace>,
    path: &str,
    cx: &mut VisualTestContext,
) -> Entity<Editor> {
    let opened = workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_abs_path(path.into(), OpenOptions::default(), window, cx)
    });
    let editor = opened.await.unwrap().downcast::<Editor>().unwrap();
    cx.run_until_parked();
    editor
}

pub(super) async fn quit(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> SessionWorkspace {
    wait(SETTLED, cx);
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.flush_serialization(window, cx)
        })
        .await;
    cx.run_until_parked();
    let saved = workspace.read_with(cx, |workspace, cx| SessionWorkspace {
        workspace_id: workspace.database_id().unwrap(),
        location: SerializedWorkspaceLocation::Local,
        paths: PathList::new(&workspace.root_paths(cx)),
        window_id: None,
    });
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    saved
}

async fn loses_nothing(start: Start, cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let saved = program.leave_unsaved(cx).await;
    program.start(start, &saved, cx).await;
    for words in [MINE, OTHER, PAGE] {
        assert!(program.is_somewhere(words, cx).await, "{words}");
    }
}

#[gpui::test]
async fn a_start_with_nothing_loses_nothing(cx: &mut TestAppContext) {
    loses_nothing(Start::Nothing, cx).await;
}

#[gpui::test]
async fn a_start_with_the_folder_loses_nothing(cx: &mut TestAppContext) {
    loses_nothing(Start::Folder, cx).await;
}

#[gpui::test]
async fn a_start_with_the_file_loses_nothing(cx: &mut TestAppContext) {
    loses_nothing(Start::File, cx).await;
}

#[gpui::test]
async fn a_start_with_folder_and_file_brings_the_tabs_back(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let saved = program.leave_unsaved(cx).await;
    program.start(Start::Both, &saved, cx).await;
    for words in [MINE, OTHER, PAGE] {
        assert!(is_on_a_page(words, cx), "{words}");
    }
}

#[gpui::test]
async fn two_starts_one_after_the_other_lose_nothing(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let mut saved = program.leave_unsaved(cx).await;
    for start in [Start::Both, Start::Folder] {
        program.start(start, &saved, cx).await;
        for words in [MINE, OTHER, PAGE] {
            assert!(program.is_somewhere(words, cx).await, "{words}");
        }
        let window = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();
        let mut window = VisualTestContext::from_window(window.into(), cx);
        let workspace = window.update(|window, cx| {
            let window = window.root::<MultiWorkspace>().unwrap().unwrap();
            window.read(cx).workspace().clone()
        });
        saved = quit(&workspace, &mut window).await;
    }
}

/// Another window is written down for the same folder, and takes the place of the closed one in the
/// database.
#[gpui::test]
async fn text_of_a_window_that_is_forgotten_is_kept_or_on_a_page(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    program.leave_unsaved(cx).await;
    let project = Project::test(program.fs.clone(), [Path::new(path!("/notes"))], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let mut window = VisualTestContext::from_window(window.into(), cx);
    let workspace = window.update(|window, cx| {
        let window = window.root::<MultiWorkspace>().unwrap().unwrap();
        window.read(cx).workspace().clone()
    });
    workspace.update(&mut window, |workspace, _| {
        workspace.set_random_database_id()
    });
    workspace
        .update_in(&mut window, |workspace, window, cx| {
            workspace.flush_serialization(window, cx)
        })
        .await;
    wait(SETTLED, &window);
    for words in [MINE, OTHER, PAGE] {
        assert!(program.is_somewhere(words, cx).await, "{words}");
    }
}

#[gpui::test]
async fn without_restoring_unsaved_text_the_text_of_files_is_kept(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let saved = program.leave_unsaved(cx).await;
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .session
                    .get_or_insert_default()
                    .restore_unsaved_buffers = Some(false);
            })
        })
    });
    program.start(Start::Folder, &saved, cx).await;
    for words in [MINE, OTHER] {
        assert!(program.is_in_a_kept_version(words, cx).await, "{words}");
    }
}

/// What the student gives up is gone, and nothing is said of it.
#[gpui::test]
async fn what_is_closed_without_saving_stays_gone(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    write(&note, "First.", MINE, &mut window);
    let untitled = workspace
        .update_in(&mut window, |workspace, window, cx| {
            Editor::new_in_workspace(workspace, window, cx)
        })
        .await
        .unwrap();
    window.run_until_parked();
    untitled.update_in(&mut window, |editor, window, cx| {
        editor.insert(PAGE, window, cx)
    });
    wait(SETTLED, &window);
    let pane = workspace.read_with(&window, |workspace, _| workspace.active_pane().clone());
    for editor in [note, untitled] {
        let closed = pane.update_in(&mut window, |pane, window, cx| {
            pane.close_item_by_id(editor.entity_id(), SaveIntent::Close, window, cx)
        });
        window.run_until_parked();
        window.simulate_prompt_answer("Don't Save");
        closed.await.unwrap();
        wait(SETTLED, &window);
    }
    assert_eq!(kept_lines(&window), []);
    let saved = quit(&workspace, &mut window).await;
    program.start(Start::Folder, &saved, cx).await;
    for words in [MINE, PAGE] {
        assert!(!is_on_a_page(words, cx), "{words}");
    }
    let (store, fs) = cx.update(|cx| KeptVersions::store(cx)).unwrap();
    let note = path!("/notes/note.md").as_ref();
    assert_eq!(store.versions(fs.as_ref(), note).await.unwrap(), []);
}

#[gpui::test]
async fn discarding_several_notes_says_nothing_and_keeps_nothing(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    let other = open_file(&workspace, path!("/notes/other.md"), &mut window).await;
    write(&other, "Second.", OTHER, &mut window);
    let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    write(&note, "First.", MINE, &mut window);
    wait(SETTLED, &window);

    let pane = workspace.read_with(&window, |workspace, _| workspace.active_pane().clone());
    let closed = pane.update_in(&mut window, |pane, window, cx| {
        pane.close_items(window, cx, SaveIntent::Close, &|_| true)
    });
    window.run_until_parked();
    window.simulate_prompt_answer("Discard all");
    closed.await.unwrap();
    wait(SETTLED, &window);

    assert_eq!(kept_lines(&window), []);
    let (store, fs) = cx.update(|cx| KeptVersions::store(cx)).unwrap();
    for path in [path!("/notes/note.md"), path!("/notes/other.md")] {
        let versions = store.versions(fs.as_ref(), path.as_ref()).await.unwrap();
        assert_eq!(versions, []);
    }
}

#[gpui::test]
async fn discarding_a_tab_that_came_back_says_nothing(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    write(&note, "First.", MINE, &mut window);
    let saved = quit(&workspace, &mut window).await;
    program.start(Start::Folder, &saved, cx).await;
    assert!(is_on_a_page(MINE, cx));

    let window = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();
    let mut window = VisualTestContext::from_window(window.into(), cx);
    let workspace = window.update(|window, cx| {
        let window = window.root::<MultiWorkspace>().unwrap().unwrap();
        window.read(cx).workspace().clone()
    });
    let pane = workspace.read_with(&window, |workspace, _| workspace.active_pane().clone());
    let closed = pane.update_in(&mut window, |pane, window, cx| {
        let note = pane.active_item().unwrap().item_id();
        pane.close_item_by_id(note, SaveIntent::Close, window, cx)
    });
    window.run_until_parked();
    window.simulate_prompt_answer("Don't Save");
    closed.await.unwrap();
    wait(SETTLED, &window);

    assert_eq!(kept_lines(&window), []);
    let (store, fs) = cx.update(|cx| KeptVersions::store(cx)).unwrap();
    let note = path!("/notes/note.md").as_ref();
    assert_eq!(store.versions(fs.as_ref(), note).await.unwrap(), []);
}

#[gpui::test]
async fn text_changed_by_another_program_is_still_kept_after_discarding(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    write(&note, "First.", MINE, &mut window);
    let pane = workspace.read_with(&window, |workspace, _| workspace.active_pane().clone());
    let closed = pane.update_in(&mut window, |pane, window, cx| {
        pane.close_item_by_id(note.entity_id(), SaveIntent::Close, window, cx)
    });
    window.run_until_parked();
    // While the question is there, another program writes over a saved paragraph.
    program
        .fs
        .save(
            path!("/notes/note.md").as_ref(),
            &NOTE.replace("Second.", "Theirs.").as_str().into(),
            Default::default(),
        )
        .await
        .unwrap();
    window.simulate_prompt_answer("Don't Save");
    closed.await.unwrap();
    wait(SETTLED, &window);

    let (store, fs) = cx.update(|cx| KeptVersions::store(cx)).unwrap();
    let path = path!("/notes/note.md").as_ref();
    let kept = store.versions(fs.as_ref(), path).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(fs.load(&kept[0].path).await.unwrap(), NOTE);
    let lines = kept_lines(&window);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].why(), Some(Why::GaveWay));
}

/// The tab that was closed said nothing about the other one, which shows the same note.
#[gpui::test]
async fn discarding_one_of_two_tabs_of_a_note_keeps_the_text(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    write(&note, "First.", MINE, &mut window);
    let pane = workspace.read_with(&window, |workspace, _| workspace.active_pane().clone());
    workspace
        .update_in(&mut window, |workspace, window, cx| {
            workspace.split_and_clone(pane.clone(), workspace::SplitDirection::Right, window, cx)
        })
        .await
        .unwrap();
    wait(SETTLED, &window);

    let closed = pane.update_in(&mut window, |pane, window, cx| {
        pane.close_item_by_id(note.entity_id(), SaveIntent::Skip, window, cx)
    });
    closed.await.unwrap();
    wait(SETTLED, &window);

    assert!(program.is_in_a_kept_version(MINE, cx).await);
}

/// How a note is left right after its last letters.
#[derive(Clone, Copy)]
enum Leaving {
    ClosingTheTab,
    Quitting,
    SavingByHandAndClosing,
    /// Another program writes the note before the next start.
    SavingAndAnotherProgramWrites,
}

/// The row of a tab can be a few letters behind what closing saves. Those are not lost, and nothing
/// is to be said of them.
async fn says_nothing_of_saved_text(leaving: Leaving, cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::AfterDelay {
                    milliseconds: settings::DelayMs(1000),
                });
            })
        })
    });
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    // With another tab the rows of those that are gone are cleaned away at the next start.
    open_file(&workspace, path!("/notes/other.md"), &mut window).await;
    let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    write(&note, "First.", "Early", &mut window);
    wait(Duration::from_millis(300), &window);
    write(&note, "Early", "Early", &mut window);
    // No time passes: the database has not heard of these yet.
    note.update_in(&mut window, |editor, window, cx| {
        editor.insert(" and late", window, cx)
    });

    if let Leaving::SavingByHandAndClosing | Leaving::SavingAndAnotherProgramWrites = leaving {
        let saved = workspace.update_in(&mut window, |workspace, window, cx| {
            workspace.save_active_item(SaveIntent::Save, window, cx)
        });
        saved.await.unwrap();
    }
    if let Leaving::Quitting | Leaving::SavingAndAnotherProgramWrites = leaving {
        let quits = workspace.update_in(&mut window, |workspace, window, cx| {
            workspace.prepare_to_close(CloseIntent::Quit, window, cx)
        });
        assert!(quits.await.unwrap());
    } else {
        let pane = workspace.read_with(&window, |workspace, _| workspace.active_pane().clone());
        let closed = pane.update_in(&mut window, |pane, window, cx| {
            pane.close_item_by_id(note.entity_id(), SaveIntent::Close, window, cx)
        });
        closed.await.unwrap();
        workspace
            .update_in(&mut window, |workspace, window, cx| {
                workspace.flush_serialization(window, cx)
            })
            .await;
        drop(pane);
    }
    let saved = workspace.read_with(&window, |workspace, cx| SessionWorkspace {
        workspace_id: workspace.database_id().unwrap(),
        location: SerializedWorkspaceLocation::Local,
        paths: PathList::new(&workspace.root_paths(cx)),
        window_id: None,
    });
    window.update(|window, _| window.remove_window());
    // As when the program ends: what waited to be written down is not.
    drop((workspace, note));
    cx.run_until_parked();
    let mut written = file(&program.fs).await;
    assert!(written.contains("Early and late"), "{written}");
    if let Leaving::SavingAndAnotherProgramWrites = leaving {
        written = "Theirs.\n".into();
        program
            .fs
            .save(
                path!("/notes/note.md").as_ref(),
                &written.as_str().into(),
                Default::default(),
            )
            .await
            .unwrap();
    }

    program.start(Start::Folder, &saved, cx).await;
    assert_eq!(file(&program.fs).await, written);
    let (store, fs) = cx.update(|cx| KeptVersions::store(cx)).unwrap();
    let note = path!("/notes/note.md").as_ref();
    let kept = store.versions(fs.as_ref(), note).await.unwrap();
    assert!(
        kept.iter().all(|kept| kept.why() != Some(Why::NotOpened)),
        "{kept:?}"
    );
}

#[gpui::test]
async fn closing_right_after_typing_says_nothing(cx: &mut TestAppContext) {
    says_nothing_of_saved_text(Leaving::ClosingTheTab, cx).await;
}

#[gpui::test]
async fn quitting_right_after_typing_says_nothing(cx: &mut TestAppContext) {
    says_nothing_of_saved_text(Leaving::Quitting, cx).await;
}

#[gpui::test]
async fn saving_by_hand_and_closing_says_nothing(cx: &mut TestAppContext) {
    says_nothing_of_saved_text(Leaving::SavingByHandAndClosing, cx).await;
}

#[gpui::test]
async fn saved_text_that_another_program_writes_over_is_not_called_unsaved(
    cx: &mut TestAppContext,
) {
    says_nothing_of_saved_text(Leaving::SavingAndAnotherProgramWrites, cx).await;
}

/// Nothing is forgotten before the file has it.
#[gpui::test]
async fn text_that_could_not_be_saved_outlives_its_window(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    write(&note, "First.", MINE, &mut window);
    program.fs.set_full(true);
    let saved = workspace.update_in(&mut window, |workspace, window, cx| {
        workspace.save_active_item(SaveIntent::Save, window, cx)
    });
    saved.await.unwrap_err();
    let saved = quit(&workspace, &mut window).await;
    drop(note);
    program.fs.set_full(false);
    assert_eq!(file(&program.fs).await, NOTE);
    program.start(Start::Both, &saved, cx).await;
    assert!(is_on_a_page(MINE, cx));
}

#[gpui::test]
async fn notes_safe_failed_save_as_over_an_open_note(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    write(&note, "First.", MINE, &mut window);
    drop(note);
    let untitled = workspace
        .update_in(&mut window, |workspace, window, cx| {
            Editor::new_in_workspace(workspace, window, cx)
        })
        .await
        .unwrap();
    window.run_until_parked();
    untitled.update_in(&mut window, |editor, window, cx| {
        editor.insert(PAGE, window, cx)
    });
    assert!(is_on_a_page(MINE, cx) && is_on_a_page(PAGE, cx));

    program.fs.set_full(true);
    let save = workspace.update_in(&mut window, |workspace, window, cx| {
        workspace.save_active_item(SaveIntent::Save, window, cx)
    });
    window.run_until_parked();
    window.simulate_new_path_selection(|_| Some(PathBuf::from(path!("/notes/note.md"))));
    window.run_until_parked();
    assert!(save.await.is_err());
    program.fs.set_full(false);
    wait(SETTLED, &window);
    assert_eq!(file(&program.fs).await, NOTE);
    assert!(is_on_a_page(PAGE, cx));
    assert!(is_on_a_page(MINE, cx), "the old tab's edit is gone");

    let retry = workspace.update_in(&mut window, |workspace, window, cx| {
        workspace.save_active_item(SaveIntent::Save, window, cx)
    });
    window.run_until_parked();
    window.simulate_new_path_selection(|_| Some(PathBuf::from(path!("/notes/note.md"))));
    retry.await.unwrap();
    wait(SETTLED, &window);
    assert!(file(&program.fs).await.contains(PAGE));
    assert!(program.is_in_a_kept_version(MINE, cx).await);
}

/// The other tab of that name is typed in while the disk is slow. Either nothing is saved yet, or
/// the tab stays and does not write over the new note.
#[gpui::test]
async fn typing_in_a_note_that_another_is_saved_over_loses_nothing(cx: &mut TestAppContext) {
    let mut outcomes = Vec::new();
    for step in 0..20 {
        let program = Program::new(cx).await;
        let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
        let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
        write(&note, "First.", MINE, &mut window);
        let untitled = workspace
            .update_in(&mut window, |workspace, window, cx| {
                Editor::new_in_workspace(workspace, window, cx)
            })
            .await
            .unwrap();
        window.run_until_parked();
        untitled.update_in(&mut window, |editor, window, cx| {
            editor.insert(PAGE, window, cx)
        });
        program.fs.set_flushing_takes(Duration::from_millis(800));
        let save = workspace.update_in(&mut window, |workspace, window, cx| {
            workspace.save_active_item(SaveIntent::Save, window, cx)
        });
        window.run_until_parked();
        window.simulate_new_path_selection(|_| Some(PathBuf::from(path!("/notes/note.md"))));
        wait(Duration::from_millis(400), &window);
        for _ in 0..step {
            wait(Duration::from_millis(800), &window);
        }
        if file(&program.fs).await != NOTE {
            assert_eq!(outcomes.first(), Some(&false));
            assert_eq!(outcomes.last(), Some(&true));
            return;
        }
        write(&note, MINE, OTHER, &mut window);
        for _ in 0..20 {
            wait(Duration::from_millis(800), &window);
        }
        let is_saved = save.await.is_ok();
        assert_eq!(is_saved, file(&program.fs).await.contains(PAGE));
        assert!(is_on_a_page(OTHER, cx), "at step {step}");
        assert!(is_on_a_page(PAGE, cx), "at step {step}");
        let has_conflict = note.read_with(&window, |note, cx| note.has_conflict(cx));
        assert_eq!(has_conflict, is_saved, "at step {step}");
        outcomes.push(is_saved);
        window.update(|window, _| window.remove_window());
        window.run_until_parked();
    }
    panic!("more steps are needed");
}

#[gpui::test]
async fn last_look_quit_during_an_edit_in_another_tab(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::AfterDelay {
                    milliseconds: settings::DelayMs(1000),
                });
            })
        })
    });
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    // With another tab the rows of those that are gone are cleaned away at the next start.
    let other = open_file(&workspace, path!("/notes/other.md"), &mut window).await;
    let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    write(&note, "First.", MINE, &mut window);
    program.fs.set_flushing_takes(Duration::from_millis(800));
    let ready = workspace.update_in(&mut window, |workspace, window, cx| {
        workspace.prepare_to_close(CloseIntent::Quit, window, cx)
    });
    wait(Duration::from_millis(600), &window);
    write(&other, "Second.", OTHER, &mut window);
    wait(Duration::from_millis(300), &window);
    assert!(other.read_with(&window, |editor, cx| editor.is_dirty(cx)));
    assert!(
        !ready.await.unwrap(),
        "the second note was never offered for saving"
    );
}

#[gpui::test]
async fn last_look_a_replaced_draft_is_reported_once(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    write(&note, "First.", MINE, &mut window);
    wait(SETTLED, &window);
    workspace
        .update_in(&mut window, |workspace, window, cx| {
            workspace.flush_serialization(window, cx)
        })
        .await;
    drop(note);
    let untitled = workspace
        .update_in(&mut window, |workspace, window, cx| {
            Editor::new_in_workspace(workspace, window, cx)
        })
        .await
        .unwrap();
    window.run_until_parked();
    untitled.update_in(&mut window, |editor, window, cx| {
        editor.insert(PAGE, window, cx)
    });
    assert!(is_on_a_page(MINE, cx) && is_on_a_page(PAGE, cx));

    let save = workspace.update_in(&mut window, |workspace, window, cx| {
        workspace.save_active_item(SaveIntent::Save, window, cx)
    });
    window.run_until_parked();
    window.simulate_new_path_selection(|_| Some(PathBuf::from(path!("/notes/note.md"))));
    save.await.unwrap();
    wait(SETTLED, &window);
    assert!(file(&program.fs).await.contains(PAGE));
    let (store, fs) = cx.update(|cx| KeptVersions::store(cx)).unwrap();
    let mut reports = 0;
    for kept in kept_lines(&window) {
        if fs.load(&kept.path).await.unwrap().contains(MINE) {
            store.mark_told(fs.as_ref(), &kept).await.unwrap();
            reports += 1;
        }
    }
    assert_eq!(reports, 1);
    let saved = quit(&workspace, &mut window).await;
    drop((workspace, untitled));
    program.start(Start::Folder, &saved, cx).await;
    let note = Path::new(path!("/notes/note.md"));
    let mut copies = 0;
    for kept in store.versions(fs.as_ref(), note).await.unwrap() {
        if fs.load(&kept.path).await.unwrap().contains(MINE) {
            copies += 1;
        }
    }
    assert_eq!(copies, 1);
    for kept in store.untold(fs.as_ref(), note).await.unwrap() {
        assert!(
            !fs.load(&kept.path).await.unwrap().contains(MINE),
            "{kept:?}"
        );
    }
}

const NEW_NOTE: &str = path!("/notes/Blue.md");

fn save_after_delay(cx: &mut TestAppContext) {
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::AfterDelay {
                    milliseconds: settings::DelayMs(1000),
                });
            })
        })
    });
}

async fn first_words(
    cx: &mut TestAppContext,
    autosave: bool,
) -> (
    Program,
    Entity<Workspace>,
    VisualTestContext,
    Entity<Editor>,
) {
    let program = Program::new(cx).await;
    if autosave {
        save_after_delay(cx);
    }
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    open_file(&workspace, path!("/notes/other.md"), &mut window).await;
    let note = open_file(&workspace, NEW_NOTE, &mut window).await;
    assert!(!program.fs.is_file(NEW_NOTE.as_ref()).await);
    write(&note, "", MINE, &mut window);
    (program, workspace, window, note)
}

#[gpui::test]
async fn first_save_on_a_pause(cx: &mut TestAppContext) {
    let (program, _workspace, window, _note) = first_words(cx, true).await;
    wait(SETTLED, &window);
    assert_eq!(program.fs.load(NEW_NOTE.as_ref()).await.unwrap(), MINE);
}

#[gpui::test]
async fn first_save_on_closing_the_tab(cx: &mut TestAppContext) {
    close_new_note(cx, true).await;
}

#[gpui::test]
async fn first_save_on_closing_the_tab_with_autosave_off(cx: &mut TestAppContext) {
    close_new_note(cx, false).await;
}

async fn close_new_note(cx: &mut TestAppContext, auto: bool) {
    let (program, workspace, mut window, note) = first_words(cx, auto).await;
    let pane = workspace.read_with(&window, |workspace, _| workspace.active_pane().clone());
    let closed = pane.update_in(&mut window, |pane, window, cx| {
        pane.close_item_by_id(note.entity_id(), SaveIntent::Close, window, cx)
    });
    wait(Duration::from_millis(100), &window);
    assert!(!window.has_pending_prompt(), "autosave {auto}");
    closed.await.unwrap();
    assert_eq!(program.fs.load(NEW_NOTE.as_ref()).await.unwrap(), MINE);
}

async fn first_save_on_leaving(cx: &mut TestAppContext, intent: CloseIntent, auto: bool) {
    let (program, workspace, mut window, _note) = first_words(cx, auto).await;
    let ready = workspace.update_in(&mut window, |workspace, window, cx| {
        workspace.prepare_to_close(intent, window, cx)
    });
    wait(Duration::from_millis(100), &window);
    assert!(!window.has_pending_prompt());
    assert!(ready.await.unwrap());
    assert_eq!(program.fs.load(NEW_NOTE.as_ref()).await.unwrap(), MINE);
}

#[gpui::test]
async fn first_save_on_quit(cx: &mut TestAppContext) {
    first_save_on_leaving(cx, CloseIntent::Quit, true).await;
}

#[gpui::test]
async fn first_save_on_window_close_with_autosave_off(cx: &mut TestAppContext) {
    first_save_on_leaving(cx, CloseIntent::CloseWindow, false).await;
}

#[gpui::test]
async fn first_save_after_a_restart(cx: &mut TestAppContext) {
    let (program, workspace, mut window, note) = first_words(cx, false).await;
    let saved = quit(&workspace, &mut window).await;
    drop((workspace, window, note));
    program.start(Start::Nothing, &saved, cx).await;
    assert!(is_on_a_page(MINE, cx));
}

#[gpui::test]
async fn first_save_with_a_file_that_appeared(cx: &mut TestAppContext) {
    let (program, _workspace, window, note) = first_words(cx, true).await;
    program
        .fs
        .write(NEW_NOTE.as_ref(), OTHER.as_bytes())
        .await
        .unwrap();
    window.run_until_parked();
    wait(SETTLED, &window);
    assert!(note.read_with(&window, |note, cx| note.text(cx).contains(MINE)));
    assert!(
        program
            .fs
            .load(NEW_NOTE.as_ref())
            .await
            .unwrap()
            .contains(OTHER)
            || program.is_in_a_kept_version(OTHER, cx).await
    );
}

#[gpui::test]
async fn first_save_on_closing_two_tabs(cx: &mut TestAppContext) {
    let (program, workspace, mut window, _note) = first_words(cx, false).await;
    let second = path!("/notes/Green.md");
    let other = open_file(&workspace, second, &mut window).await;
    write(&other, "", OTHER, &mut window);
    let pane = workspace.read_with(&window, |workspace, _| workspace.active_pane().clone());
    let closed = pane.update_in(&mut window, |pane, window, cx| {
        pane.close_all_items(&workspace::pane::CloseAllItems::default(), window, cx)
    });
    wait(Duration::from_millis(100), &window);
    assert!(!window.has_pending_prompt());
    closed.await.unwrap();
    for (name, words) in [(NEW_NOTE, MINE), (second, OTHER)] {
        assert_eq!(program.fs.load(name.as_ref()).await.unwrap(), words);
    }
}

#[gpui::test]
async fn first_save_after_another_file_arrived_during_a_restart(cx: &mut TestAppContext) {
    let (program, workspace, mut window, note) = first_words(cx, false).await;
    let saved = quit(&workspace, &mut window).await;
    drop((workspace, window, note));
    program
        .fs
        .write(NEW_NOTE.as_ref(), OTHER.as_bytes())
        .await
        .unwrap();
    program.start(Start::Nothing, &saved, cx).await;
    assert!(program.is_somewhere(MINE, cx).await);
    assert!(
        program
            .fs
            .load(NEW_NOTE.as_ref())
            .await
            .unwrap()
            .contains(OTHER)
            || program.is_somewhere(OTHER, cx).await
    );
}

#[gpui::test]
async fn first_save_of_two_different_drafts_with_the_same_path(cx: &mut TestAppContext) {
    let (program, _workspace, first, _note) = first_words(cx, true).await;
    let (_other, second, mut next) =
        open_window(program.fs.clone(), path!("/notes").as_ref(), "Blue.md", cx).await;
    write(&second, "", OTHER, &mut next);
    assert!(!program.fs.is_file(NEW_NOTE.as_ref()).await);
    wait(SETTLED, &first);
    let disk = program.fs.load(NEW_NOTE.as_ref()).await.unwrap();
    for words in [MINE, OTHER] {
        assert!(
            disk.contains(words) || program.is_somewhere(words, cx).await,
            "{words}"
        );
    }
}

#[gpui::test]
async fn first_save_on_quit_with_a_full_disk(cx: &mut TestAppContext) {
    let (program, workspace, mut window, note) = first_words(cx, false).await;
    program.fs.set_full(true);
    let ready = workspace.update_in(&mut window, |workspace, window, cx| {
        workspace.prepare_to_close(CloseIntent::Quit, window, cx)
    });
    wait(SETTLED, &window);
    assert!(!window.has_pending_prompt());
    let may_quit = ready.await.unwrap();
    assert_eq!(page(&note, &window), MINE);
    assert!(may_quit);
    let saved = quit(&workspace, &mut window).await;
    drop((workspace, window, note));
    program.fs.set_full(false);
    program.start(Start::Nothing, &saved, cx).await;
    assert!(is_on_a_page(MINE, cx));
}

#[gpui::test]
async fn first_save_on_quit_before_the_file_watcher_speaks(cx: &mut TestAppContext) {
    let (program, workspace, mut window, note) = first_words(cx, true).await;
    program.fs.pause_events();
    program
        .fs
        .write(NEW_NOTE.as_ref(), OTHER.as_bytes())
        .await
        .unwrap();
    let ready = workspace.update_in(&mut window, |workspace, window, cx| {
        workspace.prepare_to_close(CloseIntent::Quit, window, cx)
    });
    wait(SETTLED, &window);
    assert!(!window.has_pending_prompt());
    assert!(ready.await.unwrap());
    let saved = quit(&workspace, &mut window).await;
    drop((workspace, window, note));
    program.fs.unpause_events_and_flush();
    program.start(Start::Nothing, &saved, cx).await;
    let disk = program.fs.load(NEW_NOTE.as_ref()).await.unwrap();
    for words in [MINE, OTHER] {
        assert!(
            disk.contains(words) || program.is_somewhere(words, cx).await,
            "{words}"
        );
    }
}

#[gpui::test]
async fn first_save_on_close_keeps_markdown_line_breaks(cx: &mut TestAppContext) {
    let (program, workspace, mut window, note) = first_words(cx, false).await;
    let typed = "One  \nTwo  \nThree\n";
    write(&note, MINE, typed, &mut window);
    let pane = workspace.read_with(&window, |workspace, _| workspace.active_pane().clone());
    let closed = pane.update_in(&mut window, |pane, window, cx| {
        pane.close_item_by_id(note.entity_id(), SaveIntent::Close, window, cx)
    });
    wait(SETTLED, &window);
    assert!(!window.has_pending_prompt());
    closed.await.unwrap();
    assert_eq!(program.fs.load(NEW_NOTE.as_ref()).await.unwrap(), typed);
}

#[gpui::test]
async fn first_save_by_hand_keeps_markdown_line_breaks(cx: &mut TestAppContext) {
    let (program, workspace, mut window, note) = first_words(cx, false).await;
    let typed = "North  \nSouth";
    write(&note, MINE, typed, &mut window);
    let save = workspace.update_in(&mut window, |workspace, window, cx| {
        workspace.save_active_item(SaveIntent::Save, window, cx)
    });
    save.await.unwrap();
    assert_eq!(program.fs.load(NEW_NOTE.as_ref()).await.unwrap(), typed);
}
