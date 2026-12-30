//! The program is started in the ways there are, after tabs were left with something unsaved. The
//! start goes the way of the app, through `open_paths`, and the database is the one of before.

pub(super) use super::rules::program::Start;
use super::*;
use workspace::{AppState, OpenOptions, OpenResult};

const MINE: &str = "Mine, and nowhere else.";
const OTHER: &str = "A second tab with something unsaved.";
const PAGE: &str = "A page without a file.";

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
        new_page(&workspace, PAGE, cx).await;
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

#[test]
fn the_next_editor_number_can_belong_to_a_different_draft() {
    // Repeat the same start to put the other window's version at the exact ID about to be reused.
    let mut next = None;
    for (offset, reject_transfer) in [(0, false), (1000, false), (0, false), (0, true)] {
        let mut cx = TestAppContext::build(gpui::TestDispatcher::new(1), None);
        cx.foreground_executor.clone().block_test(async {
            let program = Program::new(&mut cx).await;
            let (workspace, mut window) = program.open(&[path!("/notes")], &mut cx).await;
            let note = open_file(&workspace, path!("/notes/note.md"), &mut window).await;
            write(&note, "First.", MINE, &mut window);
            let saved = quit(&workspace, &mut window).await;
            if let Some(id) = next {
                let id = id + offset;
                let db = cx.read(|cx| workspace::WorkspaceDb::global(cx));
                db.write(move |conn| {
                    if reject_transfer {
                        conn.exec(&format!(
                            "CREATE TRIGGER reject_transfer BEFORE DELETE ON editors
                             WHEN OLD.item_id = {id} BEGIN SELECT RAISE(FAIL, 'disk full'); END"
                        ))?()?;
                    }
                    conn.exec_bound(
                        "INSERT INTO editors (item_id, workspace_id, path, buffer_path, contents)
                         SELECT ?1, workspace_id, path, buffer_path, ?2 FROM editors
                         WHERE workspace_id = ?3 AND contents IS NOT NULL",
                    )?((id, OTHER, saved.workspace_id))
                })
                .await
                .unwrap();
            }
            let (workspace, mut window) = program.open(&[path!("/notes")], &mut cx).await;
            wait(SETTLED, &window);
            let restored = editors(&mut cx);
            assert_eq!(restored.len(), 1);
            let id = restored[0].entity_id().as_u64();
            assert!(is_on_a_page(MINE, &mut cx));
            if let Some(expected) = next {
                assert_eq!(id, expected);
                assert_eq!(file(&program.fs).await, NOTE);
                let db = cx.read(|cx| workspace::WorkspaceDb::global(cx));
                let copies = || {
                    db.select_row_bound::<_, (i64, i64)>(
                        "SELECT (SELECT COUNT(*) FROM editors WHERE contents = ?1),
                            (SELECT COUNT(*) FROM suzuri_unsaved WHERE contents = ?1)",
                    )
                    .unwrap()(OTHER)
                    .unwrap()
                    .unwrap()
                };
                if reject_transfer {
                    let flush = |window: &mut VisualTestContext| {
                        workspace.update_in(window, |workspace, window, cx| {
                            workspace.flush_serialization(window, cx)
                        })
                    };
                    flush(&mut window).await;
                    assert_eq!(copies(), (1, 0));
                    workspace
                        .update_in(&mut window, |workspace, window, cx| {
                            workspace.save_active_item(SaveIntent::Save, window, cx)
                        })
                        .await
                        .unwrap();
                    wait(SETTLED, &window);
                    assert!(file(&program.fs).await.contains(MINE));
                    assert_eq!(copies(), (1, 0), "saving one version erased the other");
                    db.write(|conn| conn.exec("DROP TRIGGER reject_transfer")?())
                        .await
                        .unwrap();
                    flush(&mut window).await;
                    flush(&mut window).await;
                    wait(SETTLED, &window);
                }
                let rows = copies();
                assert!(
                    program.is_in_a_kept_version(OTHER, &mut cx).await,
                    "no kept version, copies in editors and suzuri_unsaved: {rows:?}"
                );
                assert_eq!(rows, (0, 0));
                let saved = quit(&workspace, &mut window).await;
                program.start(Start::Folder, &saved, &mut cx).await;
                assert!(is_on_a_page(MINE, &mut cx));
                assert!(program.is_in_a_kept_version(OTHER, &mut cx).await);
                if reject_transfer {
                    assert!(file(&program.fs).await.contains(MINE));
                } else {
                    assert_eq!(file(&program.fs).await, NOTE);
                }
            }
            next = Some(id);
        });
    }
}

#[test]
fn the_first_pane_must_not_overwrite_a_draft_in_the_third() {
    three_panes(LastTab::Edited, true);
}

#[test]
fn the_first_pane_must_not_replace_a_clean_tab_in_the_third() {
    three_panes(LastTab::Clean, true);
}

#[test]
fn the_first_pane_must_not_lose_a_draft_to_be_kept_instead_of_opened() {
    three_panes(LastTab::Edited, false);
}

#[test]
fn the_first_pane_must_not_replace_a_clean_tab_with_drafts_off() {
    three_panes(LastTab::Clean, false);
}

#[test]
fn the_first_pane_must_not_overwrite_an_untitled_page_without_a_folder() {
    three_panes(LastTab::Untitled, true);
}

#[test]
fn an_untitled_rescue_must_not_overwrite_an_unread_draft() {
    three_panes(
        LastTab::Rescue {
            reject_write: false,
        },
        true,
    );
}

#[test]
fn an_untitled_rescue_survives_a_failed_write_while_opening_panes() {
    three_panes(LastTab::Rescue { reject_write: true }, true);
}

#[gpui::test]
async fn a_new_page_written_before_restore_begins_appears_once(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let (workspace, mut window) = program.open(&[path!("/notes")], cx).await;
    open_file(&workspace, path!("/notes/note.md"), &mut window).await;
    let saved = quit(&workspace, &mut window).await;
    let opening = cx
        .update(|cx| workspace::open_saved_workspace(&saved, program.app_state.clone(), true, cx));
    let executor = cx.executor();
    while cx.windows().is_empty() {
        assert!(executor.tick());
    }
    let handle = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();
    let (id, flush) = handle
        .update(cx, |root, window, cx| {
            root.workspace().update(cx, |workspace, cx| {
                assert!(workspace.is_restoring());
                let project = workspace.project().clone();
                let buffer = project.update(cx, |project, cx| {
                    project.create_local_buffer("", None, false, cx)
                });
                let editor = cx.new(|cx| Editor::for_buffer(buffer, Some(project), window, cx));
                editor.update(cx, |editor, cx| editor.insert(PAGE, window, cx));
                let id = editor.entity_id().as_u64();
                workspace.add_item_to_active_pane(Box::new(editor), None, true, window, cx);
                (id, workspace.flush_serialization(window, cx))
            })
        })
        .unwrap();
    // Complete the real background write before the next foreground task resumes startup.
    while executor.dispatcher().as_test().unwrap().tick(true) {}
    let db = cx.read(|cx| workspace::WorkspaceDb::global(cx));
    assert_eq!(
        db.select_row_bound::<_, String>(
            "SELECT contents FROM editors WHERE workspace_id = ? AND item_id = ?"
        )
        .unwrap()((saved.workspace_id, id))
        .unwrap()
        .as_deref(),
        Some(PAGE)
    );
    flush.await;
    opening.await.unwrap();
    let mut window = VisualTestContext::from_window(handle.into(), cx);
    wait(SETTLED, &window);
    let mut pages = editors(cx)
        .iter()
        .map(|editor| page(editor, &window))
        .collect::<Vec<_>>();
    pages.sort();
    assert_eq!(pages, [NOTE, PAGE]);
    let workspace = handle
        .read_with(cx, |root, _| root.workspace().clone())
        .unwrap();
    let saved = quit(&workspace, &mut window).await;
    program.start(Start::Folder, &saved, cx).await;
    assert_eq!(editors(cx).len(), 2);
    assert!(is_on_a_page(PAGE, cx));
}

#[test]
fn a_new_page_flushed_during_restore_keeps_the_pinned_draft_too() {
    three_panes(LastTab::QuitDuringRestore, true);
}

enum LastTab {
    Clean,
    Edited,
    Untitled,
    Rescue { reject_write: bool },
    QuitDuringRestore,
}

async fn new_page(
    workspace: &Entity<Workspace>,
    text: &str,
    window: &mut VisualTestContext,
) -> Entity<Editor> {
    let editor = workspace
        .update_in(window, |workspace, window, cx| {
            Editor::new_in_workspace(workspace, window, cx)
        })
        .await
        .unwrap();
    window.run_until_parked();
    editor.update_in(window, |editor, window, cx| editor.insert(text, window, cx));
    window.run_until_parked();
    editor
}

async fn reopen(
    program: &Program,
    saved: &SessionWorkspace,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, VisualTestContext) {
    if !saved.paths.is_empty() {
        return program.open(&[path!("/notes")], cx).await;
    }
    let handle = cx
        .update(|cx| workspace::open_saved_workspace(saved, program.app_state.clone(), true, cx))
        .await
        .unwrap();
    cx.run_until_parked();
    let workspace = handle
        .read_with(cx, |root, _| root.workspace().clone())
        .unwrap();
    (workspace, VisualTestContext::from_window(handle.into(), cx))
}

// Slow B's file read until the first pane has caused a workspace write.
// A page awaiting rescue then opens before the third pane has read C.
async fn rescue_while_opening(
    program: &Program,
    saved: &SessionWorkspace,
    reject_write: bool,
    next: &mut Option<u64>,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, VisualTestContext) {
    let db = cx.read(|cx| workspace::WorkspaceDb::global(cx));
    db.write(move |conn| {
        if reject_write {
            conn.exec(&format!(
                "CREATE TRIGGER reject_rescue BEFORE INSERT ON editors
                 WHEN NEW.contents = '{PAGE}' BEGIN SELECT RAISE(FAIL, 'disk full'); END"
            ))?()?;
        }
        conn.exec_bound("INSERT INTO suzuri_unsaved (contents) VALUES (?)")?(PAGE)
    })
    .await
    .unwrap();
    let (release, blocked) = futures::channel::oneshot::channel::<()>();
    program.fs.around_lookup(
        path!("/notes/B.md").as_ref(),
        Box::pin(async move { blocked.await.unwrap() }),
        Box::pin(async {}),
    );
    let opening =
        cx.update(|cx| workspace::open_saved_workspace(saved, program.app_state.clone(), true, cx));
    cx.run_until_parked();
    let active = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();
    active
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    for _ in 0..3 {
        cx.executor().advance_clock(SETTLED);
        cx.run_until_parked();
    }
    let needed_flush = !is_on_a_page(PAGE, cx);
    if needed_flush {
        active
            .update(cx, |root, window, cx| {
                root.workspace().update(cx, |workspace, cx| {
                    workspace.flush_serialization(window, cx)
                })
            })
            .unwrap()
            .await;
        cx.run_until_parked();
    }
    let pages = editors(cx);
    let queued = db
        .select::<String>("SELECT contents FROM suzuri_unsaved")
        .unwrap()()
    .unwrap();
    let shown = pages
        .iter()
        .map(|editor| editor.read_with(cx, |editor, cx| editor.text(cx)))
        .collect::<Vec<_>>();
    eprintln!("needed flush {needed_flush}, shown {shown:?}, queued {queued:?}");
    assert!(
        pages
            .iter()
            .any(|editor| editor.read_with(cx, |editor, cx| editor.text(cx) == "A"))
    );
    assert!(!is_on_a_page(MINE, cx));
    let rescued = pages
        .iter()
        .find(|editor| editor.read_with(cx, |editor, cx| editor.text(cx) == PAGE))
        .expect("the pending page opened while B was still loading");
    let id = rescued.entity_id().as_u64();
    if let Some(expected) = *next {
        assert_eq!(id, expected);
        let unread = db
            .select_row_bound::<_, (String, i64)>(
                "SELECT contents, (SELECT COUNT(*) FROM suzuri_unsaved WHERE contents = ?3)
             FROM editors WHERE workspace_id = ?1 AND item_id = ?2",
            )
            .unwrap()((saved.workspace_id, id, PAGE))
        .unwrap();
        assert_eq!(
            unread,
            Some((MINE.to_owned(), 1)),
            "the rescue reused C's number before C opened"
        );
    }
    *next = Some(id);
    if reject_write {
        assert_eq!(
            db.select_row_bound::<_, i64>("SELECT COUNT(*) FROM suzuri_unsaved WHERE contents = ?")
                .unwrap()(PAGE)
            .unwrap(),
            Some(1)
        );
        db.write(|conn| conn.exec("DROP TRIGGER reject_rescue")?())
            .await
            .unwrap();
    }
    release.send(()).unwrap();
    let handle = opening.await.unwrap();
    cx.run_until_parked();
    let workspace = handle
        .read_with(cx, |root, _| root.workspace().clone())
        .unwrap();
    (workspace, VisualTestContext::from_window(handle.into(), cx))
}

async fn quit_during_restore(
    program: &Program,
    saved: &SessionWorkspace,
    next: &mut Option<u64>,
    cx: &mut TestAppContext,
) {
    let (release, blocked) = futures::channel::oneshot::channel::<()>();
    program.fs.around_lookup(
        path!("/notes/B.md").as_ref(),
        Box::pin(async move {
            let _ = blocked.await;
        }),
        Box::pin(async {}),
    );
    let opening =
        cx.update(|cx| workspace::open_saved_workspace(saved, program.app_state.clone(), true, cx));
    cx.run_until_parked();
    let handle = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();
    let workspace = handle
        .read_with(cx, |root, _| root.workspace().clone())
        .unwrap();
    let mut window = VisualTestContext::from_window(handle.into(), cx);
    let editor = new_page(&workspace, PAGE, &mut window).await;
    let id = editor.entity_id().as_u64();
    let (restoring, pending) = workspace.read_with(cx, |workspace, _| {
        (
            workspace.is_restoring(),
            workspace.awaiting_previous_editor(id),
        )
    });
    assert!(restoring && !is_on_a_page(MINE, cx));
    assert_eq!(pending, next.is_some());
    if let Some(expected) = *next {
        assert_eq!(id, expected);
    }
    *next = Some(id);
    let flush = workspace.update_in(&mut window, |workspace, window, cx| {
        let written = workspace.flush_serialization(window, cx);
        window.remove_window();
        written
    });
    flush.await;
    drop(opening);
    let _ = release.send(());
    cx.run_until_parked();
}

fn three_panes(tab: LastTab, restore_drafts: bool) {
    let dirty = !matches!(tab, LastTab::Clean);
    let untitled = matches!(tab, LastTab::Untitled);
    let quitting = matches!(tab, LastTab::QuitDuringRestore);
    let mut next = None;
    for _ in 0..2 {
        let mut cx = TestAppContext::build(gpui::TestDispatcher::new(1), None);
        cx.foreground_executor.clone().block_test(async {
            let program = Program::new(&mut cx).await;
            program
                .fs
                .insert_tree(
                    path!("/notes"),
                    json!({"A.md": "A", "B.md": "B", "C.md": "C"}),
                )
                .await;
            let (workspace, mut window) = if untitled {
                let (workspace, mut window) = program.open(&[], &mut cx).await;
                new_page(&workspace, "C", &mut window).await;
                (workspace, window)
            } else {
                program
                    .open(&[path!("/notes"), path!("/notes/C.md")], &mut cx)
                    .await
            };
            let saved = quit(&workspace, &mut window).await;
            assert_eq!(saved.paths.is_empty(), untitled);
            let (workspace, mut window) = reopen(&program, &saved, &mut cx).await;
            let third = editors(&mut cx).pop().unwrap();
            let old = third.entity_id().as_u64();
            if dirty {
                write(&third, "C", MINE, &mut window);
            }
            let second = if untitled {
                new_page(&workspace, "A", &mut window).await;
                new_page(&workspace, "B", &mut window).await
            } else {
                open_file(&workspace, path!("/notes/A.md"), &mut window).await;
                open_file(&workspace, path!("/notes/B.md"), &mut window).await
            };
            let first = workspace.read_with(&cx, |workspace, _| workspace.active_pane().clone());
            for tab in [third, second] {
                workspace.update_in(&mut window, |workspace, window, cx| {
                    workspace.activate_item(&tab, true, true, window, cx);
                    workspace.split_and_move(
                        first.clone(),
                        workspace::SplitDirection::Right,
                        window,
                        cx,
                    );
                });
                window.run_until_parked();
                if quitting && tab.entity_id().as_u64() == old {
                    let pane = workspace.read_with(&cx, |workspace, _| {
                        workspace.pane_for_item_id(tab.entity_id()).unwrap()
                    });
                    pane.update(&mut cx, |pane, _| pane.set_pinned_count(1));
                }
            }
            let mut saved = quit(&workspace, &mut window).await;
            // The desktop gives A the number C got at the previous start. The test
            // process keeps allocating numbers, so repeat its first start to force that reuse.
            if let Some(id) = next {
                let db = cx.read(|cx| workspace::WorkspaceDb::global(cx));
                db.write(move |conn| {
                    conn.exec_bound(
                        "INSERT INTO editors (item_id, workspace_id, path, buffer_path, contents,
                         mtime_seconds, mtime_nanos, base_digest, file_read)
                         SELECT ?1, workspace_id, path, buffer_path, contents,
                         mtime_seconds, mtime_nanos, base_digest, file_read FROM editors
                         WHERE workspace_id = ?2 AND item_id = ?3",
                    )?((id, saved.workspace_id, old))?;
                    conn.exec_bound(
                        "UPDATE items SET item_id = ?1 WHERE workspace_id = ?2 AND item_id = ?3",
                    )?((id, saved.workspace_id, old))?;
                    conn.exec_bound("DELETE FROM editors WHERE workspace_id = ? AND item_id = ?")?(
                        (saved.workspace_id, old),
                    )
                })
                .await
                .unwrap();
            }
            if !restore_drafts {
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
            }
            if quitting {
                quit_during_restore(&program, &saved, &mut next, &mut cx).await;
            }
            for start in 0..2 {
                let (workspace, mut window) = match tab {
                    LastTab::Rescue { reject_write } if start == 0 => {
                        rescue_while_opening(&program, &saved, reject_write, &mut next, &mut cx)
                            .await
                    }
                    _ => reopen(&program, &saved, &mut cx).await,
                };
                wait(SETTLED, &window);
                let restored = editors(&mut cx);
                if quitting {
                    let panes = workspace.read_with(&cx, |workspace, cx| {
                        workspace
                            .panes()
                            .iter()
                            .map(|pane| {
                                let pane = pane.read(cx);
                                let texts = pane
                                    .items_of_type::<Editor>()
                                    .map(|editor| editor.read(cx).text(cx))
                                    .collect::<Vec<_>>();
                                (pane.pinned_count(), texts)
                            })
                            .collect::<Vec<_>>()
                    });
                    let mut pages = restored
                        .iter()
                        .map(|editor| page(editor, &window))
                        .collect::<Vec<_>>();
                    pages.sort();
                    assert_eq!(pages, ["A", PAGE, "B", MINE], "panes {panes:?}");
                    assert_eq!(panes[2], (1, vec![MINE.to_string()]), "{panes:?}");
                    saved = quit(&workspace, &mut window).await;
                    continue;
                }
                assert_eq!(
                    workspace.read_with(&cx, |workspace, _| workspace.panes().len()),
                    3
                );
                if matches!(tab, LastTab::Rescue { .. }) {
                    let mut pages = restored
                        .iter()
                        .map(|editor| page(editor, &window))
                        .collect::<Vec<_>>();
                    pages.sort();
                    assert_eq!(pages, ["A", PAGE, "B", MINE]);
                    if start == 1 {
                        let db = cx.read(|cx| workspace::WorkspaceDb::global(cx));
                        assert_eq!(
                            db.select_row_bound::<_, i64>(
                                "SELECT COUNT(*) FROM suzuri_unsaved WHERE contents = ?"
                            )
                            .unwrap()(PAGE)
                            .unwrap(),
                            Some(0)
                        );
                    }
                    assert_eq!(
                        program
                            .fs
                            .load(path!("/notes/C.md").as_ref())
                            .await
                            .unwrap(),
                        "C"
                    );
                    saved = quit(&workspace, &mut window).await;
                    continue;
                }
                assert_eq!(restored.len(), 3);
                if start == 0 {
                    let id = restored[0].entity_id().as_u64();
                    if let Some(expected) = next {
                        assert_eq!(id, expected);
                    }
                    next = Some(id);
                }
                let pages = restored
                    .iter()
                    .map(|editor| page(editor, &window))
                    .collect::<Vec<_>>();
                assert_eq!(
                    pages,
                    ["A", "B", if dirty && restore_drafts { MINE } else { "C" }]
                );
                if dirty && !restore_drafts {
                    let (store, fs) = cx.update(|cx| KeptVersions::store(cx)).unwrap();
                    let versions = store
                        .versions(fs.as_ref(), path!("/notes/C.md").as_ref())
                        .await
                        .unwrap();
                    assert_eq!(versions.len(), 1);
                    assert_eq!(fs.load(&versions[0].path).await.unwrap(), MINE);
                }
                assert_eq!(
                    program
                        .fs
                        .load(path!("/notes/C.md").as_ref())
                        .await
                        .unwrap(),
                    "C"
                );
                saved = quit(&workspace, &mut window).await;
            }
        });
    }
}

#[gpui::test]
async fn the_same_unlisted_page_comes_back_once_and_a_different_one_too(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let saved = program.leave_unsaved(cx).await;
    // A restart interrupted between writing the new editor row and retiring the old one.
    let db = cx.read(|cx| workspace::WorkspaceDb::global(cx));
    db.write(move |connection| {
        connection.exec_bound(
            "INSERT INTO editors (item_id, workspace_id, contents)
             SELECT item_id + 1000, workspace_id, contents FROM editors
             WHERE workspace_id = ?1 AND path IS NULL AND contents IS NOT NULL
             UNION ALL
             SELECT item_id + 2000, workspace_id, 'Different.' FROM editors
             WHERE workspace_id = ?1 AND path IS NULL AND contents IS NOT NULL",
        )?(saved.workspace_id)
    })
    .await
    .unwrap();

    for _ in 0..2 {
        let (notes, mut window) = program.open(&[path!("/notes")], cx).await;
        wait(SETTLED, &window);
        let pages = editors(cx)
            .into_iter()
            .map(|editor| editor.read_with(cx, |editor, cx| editor.text(cx)))
            .collect::<Vec<_>>();
        assert_eq!(
            pages.iter().filter(|text| *text == PAGE).count(),
            1,
            "{pages:?}"
        );
        assert_eq!(
            pages.iter().filter(|text| *text == "Different.").count(),
            1,
            "{pages:?}"
        );
        quit(&notes, &mut window).await;
    }
}

#[gpui::test]
async fn drafts_missing_from_the_layout_wait_for_their_folder(cx: &mut TestAppContext) {
    let program = Program::new(cx).await;
    let saved = program.leave_unsaved(cx).await;
    // A previous version left a layout naming a window whose editor rows were already gone.
    let db = cx.read(|cx| workspace::WorkspaceDb::global(cx));
    db.write(move |connection| {
        connection
            .exec_bound("UPDATE items SET item_id = item_id + 1000 WHERE workspace_id = ?")?(
            saved.workspace_id,
        )?;
        // An older writer can leave the mark of a missing page beside newer words.
        connection.exec_bound(
            "UPDATE editors SET base_digest = ? WHERE workspace_id = ? AND path IS NOT NULL",
        )?((workspace::missing_page(NOTE), saved.workspace_id))
    })
    .await
    .unwrap();

    program.fs.insert_tree(path!("/elsewhere"), json!({})).await;
    let (other, _) = program.open(&[path!("/elsewhere")], cx).await;
    let texts = |workspace: &Entity<Workspace>, cx: &TestAppContext| {
        workspace.read_with(cx, |workspace, cx| {
            workspace
                .items_of_type::<Editor>(cx)
                .map(|editor| editor.read(cx).text(cx))
                .collect::<Vec<_>>()
        })
    };
    assert!(texts(&other, cx).is_empty());
    let (notes, window) = program.open(&[path!("/notes")], cx).await;
    wait(SETTLED, &window);
    assert!(texts(&other, cx).is_empty());
    let pages = texts(&notes, cx);
    assert_eq!(pages.len(), 3);
    for words in [MINE, OTHER, PAGE] {
        assert!(pages.iter().any(|page| page.contains(words)), "{words}");
    }
    assert_eq!(file(&program.fs).await, "Theirs.\n");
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
