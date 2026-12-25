//! The program is started in the ways there are, after tabs were left with something unsaved. The
//! start goes the way of the app, through `open_paths`, and the database is the one of before.

use super::*;
use workspace::{AppState, OpenOptions, OpenResult};

const MINE: &str = "Mine, and nowhere else.";
const OTHER: &str = "A second tab with something unsaved.";
const PAGE: &str = "A page without a file.";

#[derive(Clone, Copy, PartialEq)]
enum Start {
    Nothing,
    Folder,
    File,
    Both,
}

struct Program {
    app_state: Arc<AppState>,
    fs: Arc<FakeFs>,
}

impl Program {
    async fn new(cx: &mut TestAppContext) -> Self {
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

    async fn open(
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

    async fn start(&self, start: Start, saved: &SessionWorkspace, cx: &mut TestAppContext) {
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
        for note in [path!("/notes/note.md"), path!("/notes/other.md")] {
            for kept in store.versions(fs.as_ref(), note.as_ref()).await.unwrap() {
                if fs.load(&kept.path).await.unwrap().contains(words) {
                    return true;
                }
            }
        }
        false
    }
}

fn editors(cx: &mut TestAppContext) -> Vec<Entity<Editor>> {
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

async fn open_file(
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

async fn quit(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> SessionWorkspace {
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
    let saved = quit(&workspace, &mut window).await;
    program.start(Start::Folder, &saved, cx).await;
    for words in [MINE, PAGE] {
        assert!(!is_on_a_page(words, cx), "{words}");
    }
    let (store, fs) = cx.update(|cx| KeptVersions::store(cx)).unwrap();
    let note = path!("/notes/note.md").as_ref();
    for kept in store.versions(fs.as_ref(), note).await.unwrap() {
        assert_ne!(kept.why(), Some(Why::NotOpened));
    }
}
