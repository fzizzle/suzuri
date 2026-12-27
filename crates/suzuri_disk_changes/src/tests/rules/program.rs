//! The program as a person has it: started, typed into, left, killed and started again.
//!
//! Each start is a new program with tasks and a clock of its own: once it is gone, nothing of it
//! runs again, and nothing that it had in memory comes back. Only the disk and the database stay.
//! It starts as `main.rs` does and quits as `quit` in `zed.rs` does. Nothing here saves, closes a
//! field, moves the cursor or writes to the database for a test.
//!
//! A test holds no part of the program, so what it holds means the same after a new start.
//!
//! Not as in the program: closing the last window does not quit, a window does not get its old
//! size back, and of the fork's other crates only the live preview is there.

use super::super::*;
use db::{kvp::KeyValueStore, sqlez::thread_safe_connection::ThreadSafeConnection};
use futures::FutureExt as _;
use gpui::{BackgroundExecutor, TestDispatcher};
use language::{Language, LanguageRegistry};
use session::{AppSession, Session};
use std::rc::Rc;
use workspace::{AppState, OpenOptions, WorkspaceDb};

const NOTES: &str = path!("/notes");

/// What the program is asked to open when it is started. The note is `note.md`.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Start {
    Nothing,
    Folder,
    File,
    Both,
}

impl Start {
    fn paths(self) -> Vec<PathBuf> {
        let folder = PathBuf::from(NOTES);
        let note = PathBuf::from(path!("/notes/note.md"));
        match self {
            Self::Nothing => Vec::new(),
            Self::Folder => vec![folder],
            Self::File => vec![note],
            Self::Both => vec![folder, note],
        }
    }
}

/// What another program does in the folder of notes.
#[expect(dead_code, reason = "for the rows that are still to come")]
pub(super) enum Change<'a> {
    Write(&'a str, &'a str),
    Delete(&'a str),
    Rename(&'a str, &'a str),
}

pub(super) struct App {
    /// The test's own context. The disk runs on it, and no program does.
    disk: TestAppContext,
    fs: Arc<FakeFs>,
    database: ThreadSafeConnection,
    autosave: AutosaveSetting,
    starts: usize,
    running: Option<Running>,
    window: usize,
}

struct Running {
    cx: TestAppContext,
    /// From when it is asked to quit until it has quit, or somebody cancels.
    quitting: Option<Task<bool>>,
}

impl App {
    /// `notes` is what the folder of notes holds. Each test says how notes are saved.
    pub(super) fn new(
        notes: serde_json::Value,
        autosave: AutosaveSetting,
        cx: &TestAppContext,
    ) -> Self {
        let fs = FakeFs::new(cx.executor());
        fs.set_next_mtime(SystemTime::now());
        cx.foreground_executor
            .block_test(fs.insert_tree(NOTES, notes));
        Self {
            disk: cx.clone(),
            fs,
            database: db::AppDatabase::test_new().0,
            autosave,
            starts: 0,
            running: None,
            window: 0,
        }
    }

    pub(super) fn start(&mut self, start: Start) {
        assert!(self.running.is_none(), "the program is running");
        self.starts += 1;
        let cx = TestAppContext::build(TestDispatcher::new(0), None);
        // Quitting waits this many steps of the tasks for what was registered for it, so that it
        // is long enough for any write and the same in every run.
        cx.executor().set_block_on_ticks(100_000..=100_000);
        cx.foreground_executor.block_test(self.come_up(start, &cx));
        self.running = Some(Running { cx, quitting: None });
        self.window = 0;
        self.settle();
    }

    async fn come_up(&self, start: Start, cx: &TestAppContext) {
        let id = format!("session-{}", self.starts);
        let kvp = cx.update(|cx| {
            cx.set_global(db::AppDatabase(self.database.clone()));
            KeyValueStore::global(cx)
        });
        let session = Session::new(id.clone(), kvp).await;
        let state = cx.update(|cx| boot(self.fs.clone(), session, self.autosave, cx));

        let asked = start.paths();
        let last = cx.read(|cx| state.session.read(cx).last_session_id().map(String::from));
        restore(&state, &asked, last.as_deref(), cx).await;
        if !asked.is_empty() {
            cx.update(|cx| {
                workspace::open_paths(&asked, state.clone(), OpenOptions::default(), cx)
            })
            .await
            .expect("what was asked for opens");
        }
        let db = cx.update(|cx| WorkspaceDb::global(cx));
        db.garbage_collect_workspaces(self.fs.as_ref(), &id, last.as_deref())
            .await
            .expect("old windows are cleared away");
    }

    /// As the Quit command does. It can stop at a question, and goes on once that is answered.
    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn quit(&mut self) {
        let running = self.running.as_mut().expect("the program is running");
        assert!(running.quitting.is_none(), "it is quitting already");
        running.quitting = Some(running.cx.update(|cx| {
            let mut windows = windows(cx);
            windows.sort_by_key(|window| window.is_active(cx) == Some(false));
            cx.spawn(async move |cx| workspace::prepare_windows_to_quit(&windows, cx).await)
        }));
        self.settle();
    }

    /// The program is gone from one moment to the next: nothing is asked, written or closed.
    pub(super) fn crash(&mut self) {
        let running = self.running.take().expect("the program is running");
        let program = Rc::downgrade(&running.cx.app);
        drop(running);
        assert!(program.upgrade().is_none(), "the program is still there");
    }

    /// What follows is done in this window. They are counted in the order in which they opened.
    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn window(&mut self, window: usize) {
        self.window = window;
        self.front();
    }

    pub(super) fn wait(&mut self, time: Duration) {
        self.disk.executor().advance_clock(time);
        if let Some(running) = &self.running {
            running.cx.executor().advance_clock(time);
        }
        self.settle();
    }

    pub(super) fn type_text(&mut self, words: &str) {
        self.front().simulate_input(words);
        self.settle();
    }

    /// Keys as in the keymap, such as `ctrl-s` or `ctrl-end`.
    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn press(&mut self, keys: &str) {
        self.front().simulate_keystrokes(keys);
        self.settle();
    }

    /// Clicks an answer below the page, such as "Keep both".
    pub(super) fn press_answer(&mut self, label: &str) {
        // A selector is looked up by a text that lasts as long as the test.
        let selector = format!("suzuri-answer-{label}").leak();
        let mut cx = self.front();
        let button = cx.debug_bounds(selector);
        let button = button.unwrap_or_else(|| panic!("no answer \"{label}\" is offered"));
        cx.simulate_click(button.center(), Default::default());
        self.settle();
    }

    /// Answers a question of the system, such as "Don't Save".
    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn answer(&mut self, label: &str) {
        self.front().simulate_prompt_answer(label);
        self.settle();
    }

    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn is_asked(&mut self) -> bool {
        self.front().cx.has_pending_prompt()
    }

    /// Whether something with this selector is drawn, such as `suzuri-kept`.
    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn shows(&mut self, selector: &'static str) -> bool {
        self.front().debug_bounds(selector).is_some()
    }

    /// What the windows say is kept.
    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn kept_lines(&mut self) -> Vec<Kept> {
        kept_lines(&self.front())
    }

    /// The text of the page in front.
    pub(super) fn page(&mut self) -> String {
        self.front().update(|window, cx| {
            let window = window.root::<MultiWorkspace>().flatten();
            let workspace = window.expect("a window").read(cx).workspace().clone();
            let editor = workspace.read(cx).active_item_as::<Editor>(cx);
            editor.expect("a page is in front").read(cx).text(cx)
        })
    }

    pub(super) fn file(&self, name: &str) -> String {
        let path = Path::new(NOTES).join(name);
        let loaded = self
            .disk
            .foreground_executor
            .block_test(self.fs.load(&path));
        loaded.expect("the file is there")
    }

    pub(super) fn other_program(&mut self, change: Change) {
        let folder = Path::new(NOTES);
        let done = self.disk.foreground_executor.block_test(async {
            match change {
                Change::Write(name, text) => {
                    self.fs.write(&folder.join(name), text.as_bytes()).await
                }
                Change::Delete(name) => {
                    let file = folder.join(name);
                    self.fs.remove_file(&file, Default::default()).await
                }
                Change::Rename(old, new) => {
                    let (old, new) = (folder.join(old), folder.join(new));
                    self.fs.rename(&old, &new, Default::default()).await
                }
            }
        });
        done.expect("the other program can do it");
        self.settle();
    }

    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn disk_full(&self, is_full: bool) {
        self.fs.set_full(is_full);
    }

    /// The next file that is written over gets a part of its new text, and then the disk is gone.
    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn stops_halfway(&self) {
        self.fs.set_stops_halfway();
    }

    /// The next file that is written has a time this long ago.
    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn clock_back(&self, hours: u64) {
        let then = SystemTime::now() - Duration::from_secs(hours * 60 * 60);
        self.fs.set_next_mtime(then);
    }

    /// The window that things are done in.
    fn front(&mut self) -> VisualTestContext {
        let cx = &self.running.as_ref().expect("the program is running").cx;
        let windows = cx.read(windows);
        let window = windows.get(self.window).expect("there is such a window");
        VisualTestContext::from_window((*window).into(), cx)
    }

    /// Lets the program and the disk do all they can without time passing, gives the windows their
    /// next frame, and ends the program if it has got ready to quit.
    fn settle(&mut self) {
        let disk = self.disk.executor();
        let Some(running) = &mut self.running else {
            disk.run_until_parked();
            return;
        };
        let program = running.cx.executor();
        run_both(&program, &disk);
        if let Some(quitting) = &mut running.quitting
            && let Some(is_ready) = quitting.now_or_never()
        {
            running.quitting = None;
            if is_ready {
                running.cx.quit();
                run_both(&program, &disk);
                self.crash();
                return;
            }
        }
        // What waits for the next frame. A window is drawn anew only if something in it changed,
        // as in the program.
        running.cx.update(|cx| {
            for window in cx.windows() {
                let next = window.update(cx, |_, window, cx| window.simulate_next_frame(cx));
                next.expect("an open window");
            }
        });
        run_both(&program, &disk);
    }
}

fn run_both(program: &BackgroundExecutor, disk: &BackgroundExecutor) {
    // Both are asked each time: what one does can wake the other.
    while program.tick() | disk.tick() {}
}

fn windows(cx: &gpui::App) -> Vec<gpui::WindowHandle<MultiWorkspace>> {
    let windows = cx.windows().into_iter();
    let mut windows = windows
        .filter_map(|window| window.downcast::<MultiWorkspace>())
        .collect::<Vec<_>>();
    windows.sort_by_key(|window| window.window_id().as_u64());
    windows
}

/// What `main` sets up, as far as opening, typing, saving, closing and starting go through it.
fn boot(
    fs: Arc<FakeFs>,
    session: Session,
    autosave: AutosaveSetting,
    cx: &mut gpui::App,
) -> Arc<AppState> {
    let settings = SettingsStore::test(cx);
    cx.set_global(settings);
    SettingsStore::update_global(cx, |store, cx| {
        store.update_user_settings(cx, |settings| settings.workspace.autosave = Some(autosave));
    });
    let mut state = Arc::into_inner(AppState::test(cx)).expect("nobody else has it yet");
    state.fs = fs.clone();
    state.session = cx.new(|cx| AppSession::new(session, cx));
    add_markdown(&state.languages);
    let state = Arc::new(state);
    AppState::set_global(state.clone(), cx);
    <dyn project::Fs>::set_global(fs, cx);
    let keymap = settings::DEFAULT_KEYMAP_PATH;
    let keys = settings::KeymapFile::load_asset_allow_partial_failure(keymap, cx);
    cx.bind_keys(keys.expect("the keymap of the program"));
    workspace::init(state.clone(), cx);
    editor::init(cx);
    markdown_live_preview::init(cx);
    remember_keepers(cx);
    init_keeping_in(path!("/kept").into(), cx);
    state
}

fn add_markdown(languages: &LanguageRegistry) {
    for (name, grammar) in [
        ("markdown", tree_sitter_md::LANGUAGE),
        ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE),
    ] {
        let language = Language::new(grammars::load_config(name), Some(grammar.into()))
            .with_queries(grammars::load_queries(name))
            .expect("the queries of Markdown");
        languages.add(Arc::new(language));
    }
}

/// The windows of the last time, as `restore_or_create_workspace` and `open_startup_request` in
/// `main.rs` bring them back. Those that hold only what is asked for are left to `open_paths`.
async fn restore(
    state: &Arc<AppState>,
    asked: &[PathBuf],
    last_session: Option<&str>,
    cx: &TestAppContext,
) {
    let (db, stack) = cx.update(|cx| {
        let stack = state.session.read(cx).last_session_window_stack();
        (WorkspaceDb::global(cx), stack)
    });
    let mut locations = Vec::new();
    if let Some(last_session) = last_session {
        let is_ordered = stack.is_some();
        let fs = state.fs.as_ref();
        let found = workspace::last_session_workspace_locations(&db, last_session, stack, fs).await;
        locations = found.unwrap_or_default();
        // The one that was in front is opened last.
        if is_ordered {
            locations.reverse();
        }
    }
    let saved = cx.update(|cx| workspace::read_serialized_multi_workspaces(locations, cx));
    for window in saved {
        let roots = window.active_workspace.paths.paths();
        if !roots.is_empty() && roots.iter().all(|root| asked.contains(root)) {
            continue;
        }
        if asked.is_empty() {
            workspace::restore_multiworkspace(window, state.clone(), &mut cx.to_async())
                .await
                .expect("the window comes back");
        } else {
            let saved = &window.active_workspace;
            let opened =
                cx.update(|cx| workspace::open_saved_workspace(saved, state.clone(), true, cx));
            let opened = opened.await.expect("the window comes back");
            let fs = state.fs.clone();
            workspace::apply_restored_multiworkspace_state(
                opened,
                &window.state,
                fs,
                &mut cx.to_async(),
            )
            .await;
        }
    }
    if asked.is_empty() && cx.windows().is_empty() {
        cx.update(|cx| {
            workspace::open_new(
                Default::default(),
                state.clone(),
                cx,
                |workspace, window, cx| {
                    Editor::new_file(workspace, &Default::default(), window, cx)
                },
            )
        })
        .await
        .expect("an empty window opens");
    }
}

/// The numbers of a run of random steps: the same seed gives the same steps.
pub(crate) struct Random(pub(crate) u64);

impl Random {
    pub(crate) fn below(&mut self, below: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((value ^ (value >> 31)) % below as u64) as usize
    }
}

/// The number in the environment variable `name`, for long runs.
pub(crate) fn number_from(name: &str, otherwise: u64) -> u64 {
    std::env::var(name).map_or(otherwise, |value| value.parse().unwrap())
}
