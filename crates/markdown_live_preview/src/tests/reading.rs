//! Reading mode is the window's: every note in it follows, and shows neither source nor cursor.

use super::*;
use crate::reading::{
    ToggleReadingMode, is_active_window_reading, is_reading, is_window_reading,
    on_active_window_changed, read,
};
use gpui::WindowHandle;
use std::path::{Path, PathBuf};
use util::path;
use workspace::{AppState, MultiWorkspace, OpenOptions, WorkspaceDb, open_paths};

const NOTE: &str = "# Title\n\nsome **bold** text\n\n> [!note] Box\n> with *more*\n\nend";

/// Opens another editor in the window of `cx`, as a tab would.
fn open(cx: &mut EditorTestContext, language: Option<Arc<Language>>, text: &str) -> Entity<Editor> {
    let editor = cx.update_editor(|first, window, cx| {
        let project = first.project().cloned();
        let buffer = cx.new(|cx| {
            let mut buffer = Buffer::local(text, cx);
            buffer.set_language_registry(Arc::new(LanguageRegistry::test(
                cx.background_executor().clone(),
            )));
            buffer.set_language(language, cx);
            buffer
        });
        cx.new(|cx| Editor::for_buffer(buffer, project, window, cx))
    });
    cx.executor().run_until_parked();
    editor
}

fn toggle(cx: &mut EditorTestContext) {
    cx.dispatch_action(ToggleReadingMode);
    cx.executor().run_until_parked();
}

fn reads(editor: &Entity<Editor>, cx: &mut EditorTestContext) -> bool {
    editor.read_with(&cx.cx, |editor, _| is_reading(editor))
}

#[gpui::test]
async fn test_only_a_note_of_the_project_is_locked_as_a_page(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("ˇA note");
    cx.executor().run_until_parked();
    toggle(&mut cx);
    let project = cx.update_editor(|note, _, _| note.project().cloned());
    let markdown = language::markdown_lang();
    let rows = [
        ("a new note with no file", project, true),
        ("a skill in Settings", None, false),
    ];
    for (what, project, is_page) in rows {
        let editor = cx.update_editor(|_, window, cx| {
            let text = cx.new(|cx| Buffer::local("Words", cx).with_language(markdown.clone(), cx));
            cx.new(|cx| Editor::for_buffer(text, project, window, cx))
        });
        cx.executor().run_until_parked();
        let is_locked = editor.read_with(&cx.cx, |editor, cx| editor.read_only(cx));
        assert_eq!(is_locked, is_page, "{what}");
    }
}

#[gpui::test]
async fn test_reading_shows_neither_source_nor_cursor(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.executor().run_until_parked();
    let shows_cursor = |cx: &mut EditorTestContext| {
        cx.update_editor(|editor, window, cx| editor.show_local_cursors(window, cx))
    };
    assert!(cx.display_text().contains("# Title"));
    assert!(shows_cursor(&mut cx));

    toggle(&mut cx);
    assert!(!shows_cursor(&mut cx));
    let page = cx.display_text();
    assert!(!page.contains('#'), "{page}");
    // In the title, in the bold word, in the callout.
    for position in [Point::new(0, 4), Point::new(2, 8), Point::new(5, 5)] {
        cx.update_editor(|editor, window, cx| {
            editor.change_selections(Default::default(), window, cx, |selections| {
                selections.select_ranges([position..position]);
            });
        });
        cx.executor().run_until_parked();
        assert_eq!(cx.display_text(), page, "at {position:?}");
    }
    let body = only_callout_body(&mut cx);
    assert!(reads(&body, &mut cx));

    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([Point::new(2, 8)..Point::new(2, 8)]);
        });
    });
    toggle(&mut cx);
    assert!(shows_cursor(&mut cx));
    assert!(cx.display_text().contains("**bold**"));
    let body = only_callout_body(&mut cx);
    assert!(!reads(&body, &mut cx));
}

#[gpui::test]
async fn test_every_note_of_the_window_follows(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&format!("ˇ{NOTE}"));
    let markdown = Some(language::markdown_lang());
    let open_before = open(&mut cx, markdown.clone(), NOTE);
    let code = open(&mut cx, Some(language::rust_lang()), "fn main() {}");
    assert!(!reads(&open_before, &mut cx));

    toggle(&mut cx);
    let window = cx.window.window_id();
    assert!(cx.cx.read(|cx| is_window_reading(window, cx)));
    let opened_later = open(&mut cx, markdown.clone(), NOTE);
    let empty = open(&mut cx, markdown, "");
    assert!(reads(&open_before, &mut cx));
    assert!(reads(&opened_later, &mut cx));
    assert!(!reads(&code, &mut cx));
    assert!(
        !reads(&empty, &mut cx),
        "an empty note is there to be written"
    );

    // Writing in it does not turn the page over under the hands.
    empty.update_in(&mut cx.cx, |editor, window, cx| {
        editor.insert("first words", window, cx);
    });
    cx.executor().run_until_parked();
    assert!(!reads(&empty, &mut cx));

    toggle(&mut cx);
    assert!(!reads(&open_before, &mut cx));
    assert!(!reads(&opened_later, &mut cx));
    // It has words by now, and is a note like any other.
    toggle(&mut cx);
    assert!(reads(&empty, &mut cx));
}

#[gpui::test]
async fn test_a_note_shown_as_source_is_not_read(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.executor().run_until_parked();
    let editor = cx.editor.clone();
    cx.dispatch_action(ToggleLivePreview);
    toggle(&mut cx);
    assert!(!reads(&editor, &mut cx));
    let window = cx.window.window_id();
    assert!(!cx.cx.read(|cx| is_window_reading(window, cx)));

    // Showing the source of a note that is being read ends it for that note.
    cx.dispatch_action(ToggleLivePreview);
    toggle(&mut cx);
    assert!(reads(&editor, &mut cx));
    cx.dispatch_action(ToggleLivePreview);
    cx.executor().run_until_parked();
    assert!(!reads(&editor, &mut cx));
    assert_eq!(cx.display_text(), cx.buffer_text());
}

#[gpui::test]
async fn test_the_key_switches_only_in_a_note(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.update(|_, cx| {
        let bindings = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        )
        .expect("the default keymap");
        cx.bind_keys(bindings);
    });
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.executor().run_until_parked();
    let editor = cx.editor.clone();
    let key = if cfg!(target_os = "macos") {
        "cmd-e"
    } else {
        "ctrl-e"
    };
    cx.simulate_keystroke(key);
    assert!(reads(&editor, &mut cx));
    cx.simulate_keystroke(key);
    assert!(!reads(&editor, &mut cx));

    cx.update_buffer(|buffer, cx| buffer.set_language(Some(language::rust_lang()), cx));
    cx.executor().run_until_parked();
    cx.simulate_keystroke(key);
    let window = cx.window.window_id();
    assert!(!cx.cx.read(|cx| is_window_reading(window, cx)));
}

#[gpui::test]
async fn test_the_menu_hears_of_the_window_in_front(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&format!("ˇ{NOTE}"));
    cx.executor().run_until_parked();
    let ticks = Rc::new(std::cell::RefCell::new(Vec::new()));
    cx.update(|window, cx| {
        window.activate_window();
        let ticks = ticks.clone();
        on_active_window_changed(cx, move |cx| {
            ticks.borrow_mut().push(is_active_window_reading(cx))
        });
    });
    let is_offered = |cx: &mut EditorTestContext| {
        cx.executor().run_until_parked();
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            window.is_action_available(&ToggleReadingMode, cx)
        })
    };
    assert!(is_offered(&mut cx));
    toggle(&mut cx);
    toggle(&mut cx);
    assert_eq!(*ticks.borrow(), [true, false]);

    cx.update_buffer(|buffer, cx| buffer.set_language(Some(language::rust_lang()), cx));
    assert!(!is_offered(&mut cx), "there is nothing to read in code");
}

/// Suzuri with folders of notes, from one start to the next: a window is written down as when the
/// app is quit, and the next start reads that.
struct Suzuri {
    app_state: Arc<AppState>,
    /// The windows that are open now.
    windows: Vec<WindowHandle<MultiWorkspace>>,
}

impl Suzuri {
    async fn new(notes: serde_json::Value, cx: &mut TestAppContext) -> Self {
        init_test(cx);
        let app_state = cx.update(|cx| {
            let app_state = AppState::test(cx);
            cx.set_global(db::AppDatabase::test_new());
            app_state.languages.add(language::markdown_lang());
            app_state.languages.add(markdown_inline_lang());
            app_state
        });
        app_state
            .fs
            .as_fake()
            .insert_tree(path!("/notes"), notes)
            .await;
        Self {
            app_state,
            windows: Vec::new(),
        }
    }

    /// Opens what is named as the command line or the last session would.
    async fn start_with(
        &mut self,
        paths: &[&str],
        requesting_window: Option<WindowHandle<MultiWorkspace>>,
        cx: &mut TestAppContext,
    ) -> WindowHandle<MultiWorkspace> {
        let paths = paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        let options = OpenOptions {
            add_dirs_to_sidebar: false,
            requesting_window,
            ..OpenOptions::default()
        };
        let window = cx
            .update(|cx| open_paths(&paths, self.app_state.clone(), options, cx))
            .await
            .expect("it opens")
            .window;
        cx.run_until_parked();
        if !self.windows.contains(&window) {
            self.windows.push(window);
        }
        window
    }

    async fn start(
        &mut self,
        paths: &[&str],
        cx: &mut TestAppContext,
    ) -> WindowHandle<MultiWorkspace> {
        self.start_with(paths, None, cx).await
    }

    async fn quit(&mut self, cx: &mut TestAppContext) {
        for window in self.windows.drain(..) {
            let written = window
                .update(cx, |multi_workspace, window, cx| {
                    let workspaces = multi_workspace.workspaces().cloned().collect::<Vec<_>>();
                    workspaces
                        .into_iter()
                        .map(|workspace| {
                            workspace.update(cx, |workspace, cx| {
                                workspace.flush_serialization(window, cx)
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .expect("the window is open");
            for task in written {
                task.await;
            }
            window
                .update(cx, |_, window, _| window.remove_window())
                .expect("the window is open");
            cx.run_until_parked();
        }
    }

    async fn disk(&self, path: &str) -> Option<String> {
        self.app_state.fs.load(Path::new(path)).await.ok()
    }
}

async fn open_note(
    window: WindowHandle<MultiWorkspace>,
    path: &str,
    cx: &mut TestAppContext,
) -> Entity<Editor> {
    let path = PathBuf::from(path);
    let note = window
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                workspace.open_abs_path(path, Default::default(), window, cx)
            })
        })
        .expect("the window is open")
        .await
        .expect("the note opens")
        .downcast::<Editor>()
        .expect("in an editor");
    cx.run_until_parked();
    note
}

#[gpui::test]
async fn test_the_switch_works_from_beside_a_note(cx: &mut TestAppContext) {
    use workspace::dock::{DockPosition, test::TestPanel};
    let mut suzuri = Suzuri::new(folder_of_notes(), cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    let note = open_note(window, FIRST, cx).await;
    let panel = window
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 100, cx));
                workspace.add_panel(panel.clone(), window, cx);
                workspace.open_panel::<TestPanel>(window, cx);
                workspace.focus_panel::<TestPanel>(window, cx);
                panel
            })
        })
        .expect("the window is open");
    cx.run_until_parked();
    for reads in [true, false] {
        switch_window(window, cx);
        assert_eq!(page(&note, cx), reads);
        let has_keys = window.update(cx, |_, window, cx| {
            panel.read(cx).focus_handle.is_focused(window)
        });
        assert!(has_keys.expect("the window is open"), "it keeps the keys");
    }
}

/// The key of reading view, pressed in a chat.
#[gpui::test]
fn test_the_key_is_the_same_in_a_chat(cx: &mut App) {
    use gpui::{KeyContext, Keymap, Keystroke};
    let settings = settings::SettingsStore::test(cx);
    cx.set_global(settings);
    for (system, key) in [
        ("linux", "ctrl-e"),
        ("windows", "ctrl-e"),
        ("macos", "cmd-e"),
    ] {
        let path = format!("keymaps/default-{system}.json");
        let bindings = settings::KeymapFile::load_asset_allow_partial_failure(&path, cx)
            .expect("the default keymap");
        let keymap = Keymap::new(bindings);
        let key = Keystroke::parse(key).expect("a key");
        for place in [
            &["Workspace", "AgentPanel"][..],
            &["Workspace", "AgentPanel", "AcpThread", "Editor"][..],
        ] {
            let place = place
                .iter()
                .map(|name| KeyContext::parse(name).expect("a context"))
                .collect::<Vec<_>>();
            let (found, _) = keymap.bindings_for_input(std::slice::from_ref(&key), &place);
            let action = found.first().expect("it does something").action();
            assert!(
                action.partial_eq(&ToggleReadingMode),
                "{system}: {}",
                action.name()
            );
        }
    }
}

/// The tab of the file `name`.
fn tab(
    window: WindowHandle<MultiWorkspace>,
    name: &str,
    cx: &mut TestAppContext,
) -> Entity<Editor> {
    window
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .items_of_type::<Editor>(cx)
                .find(|editor| editor.read(cx).title(cx) == name)
        })
        .expect("the window is open")
        .unwrap_or_else(|| panic!("no tab of {name}"))
}

fn number(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) -> workspace::WorkspaceId {
    window
        .read_with(cx, |multi_workspace, cx| multi_workspace.database_id(cx))
        .expect("the window is open")
        .expect("the workspace has a number")
}

/// Presses the key of reading view in `window`.
fn switch_window(window: WindowHandle<MultiWorkspace>, cx: &mut TestAppContext) {
    cx.dispatch_action(window.into(), ToggleReadingMode);
    cx.run_until_parked();
}

fn page(note: &Entity<Editor>, cx: &mut TestAppContext) -> bool {
    note.read_with(cx, |note, _| is_reading(note))
}

fn words(note: &Entity<Editor>, cx: &mut TestAppContext) -> (String, bool) {
    note.read_with(cx, |note, cx| {
        (note.text(cx), note.buffer().read(cx).is_dirty(cx))
    })
}

fn type_in(
    window: WindowHandle<MultiWorkspace>,
    note: &Entity<Editor>,
    text: &str,
    cx: &mut TestAppContext,
) {
    window
        .update(cx, |_, window, cx| {
            note.update(cx, |note, cx| note.insert(text, window, cx));
        })
        .expect("the window is open");
    cx.run_until_parked();
}

const FOLDER: &str = path!("/notes/a");
const FIRST: &str = path!("/notes/a/Note.md");
const SECOND: &str = path!("/notes/a/Other.md");

fn folder_of_notes() -> serde_json::Value {
    serde_json::json!({
        "a": { "Note.md": NOTE, "Other.md": NOTE, "Empty.md": "" },
        "b": { "Alone.md": NOTE },
    })
}

#[gpui::test]
async fn test_a_window_reads_again_after_a_start(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(folder_of_notes(), cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    let note = open_note(window, FIRST, cx).await;
    switch_window(window, cx);
    assert!(page(&note, cx));
    suzuri.quit(cx).await;

    // Whether the window was reading already when each note came into it.
    let was_reading = Rc::new(std::cell::RefCell::new(Vec::new()));
    let _subscription = cx.update(|cx| {
        let was_reading = was_reading.clone();
        cx.observe_new::<Editor>(move |_, window, cx| {
            if let Some(window) = window {
                let id = window.window_handle().window_id();
                was_reading.borrow_mut().push(is_window_reading(id, cx));
            }
        })
    });

    for _ in 0..2 {
        was_reading.borrow_mut().clear();
        let window = suzuri.start(&[FOLDER], cx).await;
        let note = tab(window, "Note.md", cx);
        assert!(page(&note, cx));
        // The note, and the body of its callout.
        assert!(!was_reading.borrow().is_empty());
        assert!(
            was_reading.borrow().iter().all(|read| *read),
            "a page from its first drawing"
        );
        assert_eq!(words(&note, cx), (NOTE.to_string(), false));
        suzuri.quit(cx).await;
    }
    assert_eq!(suzuri.disk(FIRST).await.as_deref(), Some(NOTE));

    // And writing is kept as well.
    let window = suzuri.start(&[FOLDER], cx).await;
    switch_window(window, cx);
    assert!(!page(&tab(window, "Note.md", cx), cx));
    suzuri.quit(cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    let note = tab(window, "Note.md", cx);
    assert!(!page(&note, cx));
    assert_eq!(words(&note, cx), (NOTE.to_string(), false));
    assert_eq!(suzuri.disk(FIRST).await.as_deref(), Some(NOTE));
}

#[gpui::test]
async fn test_each_of_two_windows_keeps_its_own_view(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(folder_of_notes(), cx).await;
    let other = path!("/notes/b");
    let alone = path!("/notes/b/Alone.md");
    let first = suzuri.start(&[FOLDER], cx).await;
    open_note(first, FIRST, cx).await;
    let second = suzuri.start(&[other], cx).await;
    open_note(second, alone, cx).await;
    assert_ne!(first, second);
    switch_window(first, cx);
    suzuri.quit(cx).await;

    let second = suzuri.start(&[other], cx).await;
    let first = suzuri.start(&[FOLDER], cx).await;
    assert!(page(&tab(first, "Note.md", cx), cx));
    assert!(!page(&tab(second, "Alone.md", cx), cx));

    // The other way round.
    switch_window(first, cx);
    switch_window(second, cx);
    suzuri.quit(cx).await;
    let first = suzuri.start(&[FOLDER], cx).await;
    let second = suzuri.start(&[other], cx).await;
    assert!(!page(&tab(first, "Note.md", cx), cx));
    assert!(page(&tab(second, "Alone.md", cx), cx));
}

#[gpui::test]
async fn test_unsaved_words_and_a_deleted_note_come_back_on_pages(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(folder_of_notes(), cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    let note = open_note(window, FIRST, cx).await;
    type_in(window, &note, "not saved ", cx);
    let other = open_note(window, SECOND, cx).await;
    type_in(window, &other, "not saved either ", cx);
    let typed = words(&note, cx);
    let gone = words(&other, cx);
    assert!(typed.1 && gone.1);
    switch_window(window, cx);
    suzuri.quit(cx).await;
    suzuri
        .app_state
        .fs
        .remove_file(Path::new(SECOND), Default::default())
        .await
        .expect("the note is deleted");

    let window = suzuri.start(&[FOLDER], cx).await;
    for (name, before) in [("Note.md", typed), ("Other.md", gone)] {
        let note = tab(window, name, cx);
        assert!(page(&note, cx), "{name}");
        assert_eq!(words(&note, cx), before, "{name}");
    }
    assert_eq!(suzuri.disk(FIRST).await.as_deref(), Some(NOTE));
    assert_eq!(suzuri.disk(SECOND).await, None);
}

#[gpui::test]
async fn test_a_note_named_at_the_start_is_a_page_too(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(folder_of_notes(), cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    open_note(window, FIRST, cx).await;
    switch_window(window, cx);
    suzuri.quit(cx).await;

    // Named beside its folder.
    let window = suzuri.start(&[FOLDER, SECOND], cx).await;
    assert!(page(&tab(window, "Other.md", cx), cx));
    suzuri.quit(cx).await;

    // Named for the window that the start had brought back.
    let window = suzuri.start(&[FOLDER], cx).await;
    assert_eq!(suzuri.start(&[SECOND], cx).await, window);
    assert!(page(&tab(window, "Other.md", cx), cx));
    suzuri.quit(cx).await;

    // A window that only ever had the one file.
    let alone = path!("/notes/b/Alone.md");
    let window = suzuri.start(&[alone], cx).await;
    assert!(!page(&tab(window, "Alone.md", cx), cx), "another window");
    switch_window(window, cx);
    suzuri.quit(cx).await;
    let window = suzuri.start(&[alone], cx).await;
    assert!(page(&tab(window, "Alone.md", cx), cx));
}

#[gpui::test]
async fn test_reading_from_inside_the_workspace_is_kept(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(folder_of_notes(), cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    let note = open_note(window, FIRST, cx).await;
    // As the stand does, which is opened from the workspace.
    window
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |_, cx| {
                note.update(cx, |note, cx| read(note, window, cx));
            });
        })
        .expect("the window is open");
    cx.run_until_parked();
    assert!(page(&note, cx));
    suzuri.quit(cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    assert!(page(&tab(window, "Note.md", cx), cx));
}

#[gpui::test]
async fn test_the_last_of_two_presses_is_kept(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(folder_of_notes(), cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    let note = open_note(window, FIRST, cx).await;
    window
        .update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(ToggleReadingMode), cx);
            window.dispatch_action(Box::new(ToggleReadingMode), cx);
        })
        .expect("the window is open");
    cx.run_until_parked();
    assert!(!page(&note, cx));
    suzuri.quit(cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    assert!(!page(&tab(window, "Note.md", cx), cx));
}

#[gpui::test]
async fn test_an_empty_note_still_opens_to_be_written_after_a_start(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(folder_of_notes(), cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    open_note(window, FIRST, cx).await;
    switch_window(window, cx);
    suzuri.quit(cx).await;

    let window = suzuri.start(&[FOLDER], cx).await;
    let empty = open_note(window, path!("/notes/a/Empty.md"), cx).await;
    assert!(!page(&empty, cx));
    // Its name stands there until the first letter.
    let name = |note: &Entity<Editor>, cx: &mut TestAppContext| {
        note.update(cx, |note, cx| note.placeholder_text(cx))
    };
    assert_eq!(name(&empty, cx).as_deref(), Some("Empty"));
    assert_eq!(name(&tab(window, "Note.md", cx), cx), None);
    assert!(page(&tab(window, "Note.md", cx), cx));
}

#[gpui::test]
async fn test_a_folder_opened_in_a_window_that_reads_is_kept_as_read(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(folder_of_notes(), cx).await;
    let other = path!("/notes/b");
    let window = suzuri.start(&[FOLDER], cx).await;
    open_note(window, FIRST, cx).await;
    switch_window(window, cx);
    assert_eq!(suzuri.start_with(&[other], Some(window), cx).await, window);
    let note = open_note(window, path!("/notes/b/Alone.md"), cx).await;
    assert!(page(&note, cx));
    suzuri.quit(cx).await;

    let window = suzuri.start(&[other], cx).await;
    assert!(page(&tab(window, "Alone.md", cx), cx));
}

/// A number that a deleted workspace had is given out again.
#[gpui::test]
async fn test_a_new_window_with_an_old_number_starts_writing(cx: &mut TestAppContext) {
    let mut suzuri = Suzuri::new(folder_of_notes(), cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    open_note(window, FIRST, cx).await;
    switch_window(window, cx);
    let old = number(window, cx);
    suzuri.quit(cx).await;
    let db = cx.update(|cx| WorkspaceDb::global(cx));
    db.delete_workspace_by_id(old)
        .await
        .expect("the workspace is forgotten");

    let window = suzuri.start(&[path!("/notes/b")], cx).await;
    assert_eq!(number(window, cx), old);
    let note = open_note(window, path!("/notes/b/Alone.md"), cx).await;
    assert!(!page(&note, cx));
}

/// The line at the top of the screen, once nothing moves any more.
fn top_line(
    window: WindowHandle<MultiWorkspace>,
    note: &Entity<Editor>,
    cx: &mut TestAppContext,
) -> u32 {
    for _ in 0..60 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.run_until_parked();
        window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .expect("the window is open");
        cx.run_until_parked();
    }
    note.update(cx, |note, cx| {
        let y = note.scroll_position(cx).y;
        let top = editor::DisplayPoint::new(editor::display_map::DisplayRow(y as u32), 0);
        note.display_snapshot(cx)
            .display_point_to_point(top, language::Bias::Left)
            .row
    })
}

#[gpui::test]
async fn test_the_page_opens_where_it_was_read(cx: &mut TestAppContext) {
    let long = (0..100)
        .map(|index| format!("Sentence number {index} of the note.\n\n"))
        .collect::<String>();
    let mut suzuri = Suzuri::new(serde_json::json!({ "a": { "Note.md": long } }), cx).await;
    let window = suzuri.start(&[FOLDER], cx).await;
    let note = open_note(window, FIRST, cx).await;
    switch_window(window, cx);
    assert_eq!(top_line(window, &note, cx), 0);
    window
        .update(cx, |_, window, cx| {
            note.update(cx, |note, cx| {
                note.set_scroll_position(gpui::point(0., 40.), window, cx)
            })
        })
        .expect("the window is open");
    let before = top_line(window, &note, cx);
    assert!(before > 0);
    suzuri.quit(cx).await;

    let window = suzuri.start(&[FOLDER], cx).await;
    let note = tab(window, "Note.md", cx);
    assert!(page(&note, cx));
    assert_eq!(top_line(window, &note, cx), before);
    assert_eq!(words(&note, cx), (long.clone(), false));
}
