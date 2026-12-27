//! The program as a person has it: started, typed into, left, killed and started again.
//!
//! Each start is a new program with tasks and a clock of its own: once it is gone, nothing of it
//! runs again, and nothing that it had in memory comes back. Only the disk and the database stay.
//! It starts as `main.rs` does and quits as `quit` in `zed.rs` does, neither of which a test can
//! call: a change there is made here too. Nothing here saves, closes a field, moves the cursor or
//! writes to the database for a test.
//!
//! A test holds no part of the program, so what it holds means the same after a new start.
//!
//! Closing the last window quits, as on Linux and Windows. On a Mac the program stays then, but
//! the rules keep to the stricter way. Not as in the program: a window does not get its old size
//! back, which window was in front is noted on quitting only and not every half second, no folder
//! is taken for a git repository, and of the fork's other crates only the live preview is there.

use super::super::*;
use db::{kvp::KeyValueStore, sqlez::thread_safe_connection::ThreadSafeConnection};
use futures::FutureExt as _;
use gpui::{
    InputEvent as _, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
    TestDispatcher,
};
use language::{Language, LanguageRegistry};
use session::{AppSession, Session};
use std::rc::Rc;
use workspace::{AppState, OpenOptions, WorkspaceDb, WorkspaceMatching};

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
}

struct Running {
    cx: TestAppContext,
    /// The program's own tasks and clock.
    dispatcher: TestDispatcher,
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
        }
    }

    pub(super) fn start(&mut self, start: Start) {
        assert!(self.running.is_none(), "the program is running");
        self.starts += 1;
        // The order of its tasks follows the test's seed.
        let dispatcher = TestDispatcher::new(self.disk.executor().rng().random());
        let cx = TestAppContext::build(dispatcher.clone(), None);
        // How many steps of its tasks quitting may take, the same in each run. How much time it
        // takes, `shut_down` looks at.
        cx.executor().set_block_on_ticks(100_000..=100_000);
        cx.foreground_executor.block_test(self.come_up(start, &cx));
        self.running = Some(Running {
            cx,
            dispatcher,
            quitting: None,
        });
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
        let db = cx.update(|cx| WorkspaceDb::global(cx));
        // As `RequestedProject::new` has it, before anything is opened: only a note that no window
        // had by itself goes into a window that comes back. Else it gets a window of its own.
        let joins = start == Start::File && !db.has_workspace_for_roots(&asked);
        restore(&state, &asked, joins, last.as_deref(), cx).await;
        if !asked.is_empty() {
            let mut options = OpenOptions::default();
            if !joins {
                // What `open_options_for_behavior` makes of `AlwaysNew`.
                options.workspace_matching = WorkspaceMatching::None;
                options.add_dirs_to_sidebar = false;
            }
            cx.update(|cx| workspace::open_paths(&asked, state.clone(), options, cx))
                .await
                .expect("what was asked for opens");
        }
        db.garbage_collect_workspaces(self.fs.as_ref(), &id, last.as_deref())
            .await
            .expect("old windows are cleared away");
    }

    /// As the Quit command does. It can stop at a question, and goes on once that is answered.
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

    /// Goes to this window, as a person does. They are counted in the order in which they opened.
    pub(super) fn window(&mut self, window: usize) {
        let running = self.running.as_mut().expect("the program is running");
        let window = running.cx.read(windows)[window];
        window
            .update(&mut running.cx, |_, window, _| window.activate_window())
            .expect("an open window");
        self.settle();
    }

    pub(super) fn wait(&mut self, time: Duration) {
        let disk = self.disk.executor();
        let end = disk.now() + time;
        // The program's clock goes from one of its timers to the next, so that it can quit at any
        // of them, and the disk's goes with it. This timer of its own stops it at the end.
        let _end = self
            .running
            .as_ref()
            .map(|running| running.cx.executor().timer(time));
        self.settle();
        while disk.now() < end {
            let step = match &self.running {
                Some(running) => {
                    let program = running.cx.executor();
                    let before = program.now();
                    running.dispatcher.advance_clock_to_next_timer();
                    program.now() - before
                }
                None => end - disk.now(),
            };
            disk.advance_clock(step);
            self.settle();
        }
    }

    pub(super) fn type_text(&mut self, words: &str) {
        for letter in words.chars() {
            self.key(&letter.to_string());
        }
    }

    /// Keys as in the keymap, such as `ctrl-s` or `ctrl-end`.
    pub(super) fn press(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.key(key);
        }
    }

    fn key(&mut self, key: &str) {
        self.front().update(|window, cx| {
            let key = Keystroke::parse_with_os(key, cx.platform_info().os).expect("a key");
            window.dispatch_keystroke(key, cx);
        });
        self.settle();
    }

    /// Clicks an answer below the page, such as "Keep both".
    pub(super) fn press_answer(&mut self, label: &str) {
        // A selector is looked up by a text that lasts as long as the test.
        let selector = format!("suzuri-answer-{label}").leak();
        let button = self.front().debug_bounds(selector);
        let button = button.unwrap_or_else(|| panic!("no answer \"{label}\" is offered"));
        let down = MouseDownEvent {
            position: button.center(),
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        };
        let up = MouseUpEvent {
            position: button.center(),
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        };
        self.mouse(down.to_platform_input());
        self.mouse(up.to_platform_input());
    }

    fn mouse(&mut self, event: PlatformInput) {
        self.front()
            .update(|window, cx| window.dispatch_event(event, cx));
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

    /// The window that is in front, which keys and clicks go to. When that one has closed, the
    /// system puts another in front: which one is not known here, so the test says it with `window`.
    fn front(&mut self) -> VisualTestContext {
        let cx = &self.running.as_ref().expect("the program is running").cx;
        let front = cx.read(|cx| {
            let active = cx.active_window()?.downcast::<MultiWorkspace>()?;
            windows(cx).contains(&active).then_some(active)
        });
        let window = front.expect("a window is in front");
        VisualTestContext::from_window(window.into(), cx)
    }

    /// Lets the program and the disk do all they can without time passing, and gives the windows
    /// their next frame.
    fn settle(&mut self) {
        self.run();
        if let Some(running) = &mut self.running {
            // What waits for the next frame. A window is drawn anew only if something in it
            // changed, as in the program.
            running.cx.update(|cx| {
                for window in cx.windows() {
                    let next = window.update(cx, |_, window, cx| window.simulate_next_frame(cx));
                    next.expect("an open window");
                }
            });
        }
        self.run();
    }

    /// Runs tasks until none is left that can run. A program that gets ready to quit on the way,
    /// or whose last window closes, is gone after that very step, so that what nothing waited for
    /// stays undone. Only this runs its tasks once it has started: GPUI's test calls for keys and
    /// clicks would run all there is to run without looking.
    fn run(&mut self) {
        let disk = self.disk.executor();
        loop {
            let last_window_closed = self
                .running
                .as_ref()
                .is_some_and(|running| running.cx.read(|cx| cx.windows().is_empty()));
            if last_window_closed {
                self.shut_down();
            }
            if let Some(running) = &mut self.running
                && let Some(quitting) = &mut running.quitting
                && let Some(is_ready) = quitting.now_or_never()
            {
                running.quitting = None;
                if is_ready {
                    self.shut_down();
                }
            }
            let program_ran = self
                .running
                .as_ref()
                .is_some_and(|running| running.cx.executor().tick());
            // Both are asked each time: what one does can wake the other.
            if !(program_ran | disk.tick()) {
                break;
            }
        }
    }

    /// What `cx.quit()` leads to: what was registered for quitting has `SHUTDOWN_TIMEOUT`, no other
    /// task of the main thread runs, and the program is gone.
    fn shut_down(&mut self) {
        let running = self.running.as_ref().expect("the program is running");
        let program = running.cx.executor();
        let asked = program.now();
        // What waits for something that never comes moves no clock. This timer does, to just
        // after the time that quitting has.
        let _too_late = program.timer(gpui::SHUTDOWN_TIMEOUT + Duration::from_millis(1));
        running.cx.quit();
        let took = program.now() - asked;
        assert!(
            took <= gpui::SHUTDOWN_TIMEOUT,
            "quitting took {took:?}: what it waits for does not end in time"
        );
        self.crash();
    }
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
        store.update_user_settings(cx, |settings| {
            settings.workspace.autosave = Some(autosave);
            // Else a Mac takes the last window out of the session when it is closed.
            settings.workspace.on_last_window_closed = Some(settings::OnLastWindowClosed::QuitApp);
        });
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
    editor::init(cx);
    workspace::init(state.clone(), cx);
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
    joins: bool,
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
    let mut saved = cx.update(|cx| workspace::read_serialized_multi_workspaces(locations, cx));
    if joins {
        // The window that the note goes into is opened last.
        saved.sort_by_key(|window| {
            let roots = window.active_workspace.paths.paths();
            asked
                .iter()
                .any(|path| roots.iter().any(|root| path.starts_with(root)))
        });
    }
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
            opened
                .update(&mut cx.to_async(), |_, window, _| window.activate_window())
                .expect("an open window");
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

/// A helper that is kinder than the program makes every row of the rules worthless.
#[gpui::test]
fn the_program_of_the_rules_does_as_the_program_does(cx: &mut TestAppContext) {
    let mut app = App::new(json!({ "note.md": "Kept.\n" }), AutosaveSetting::Off, cx);
    let open = |app: &App| app.running.as_ref().expect("it runs").cx.read(windows);
    app.start(Start::File);
    app.quit();
    // A window with a note and no folder does not come back by itself.
    app.start(Start::Nothing);
    app.type_text("A new page.");
    app.quit();
    // The new page's window comes back, and the folder gets one of its own beside it.
    app.start(Start::Folder);
    assert_eq!(open(&app).len(), 2);
    app.quit();
    // So does a note that had a window by itself before, and that window is in front.
    app.start(Start::File);
    assert_eq!(open(&app).len(), 3);
    assert_eq!(app.page(), "Kept.\n");

    // What is typed goes into the window that is in front.
    app.window(0);
    let first = open(&app)[0].into();
    let running = app.running.as_ref().expect("it runs");
    assert_eq!(running.cx.read(|cx| cx.active_window()), Some(first));

    // What is under way and nothing waits for is not done once the program is gone: after it has
    // quit, and after its last window has closed, which quits it too.
    write_late(&app);
    app.quit();
    app.wait(SETTLED);
    assert!(app.running.is_none());
    assert_eq!(app.file("note.md"), "Kept.\n");

    let mut app = App::new(json!({ "note.md": "Kept.\n" }), AutosaveSetting::Off, cx);
    app.start(Start::Both);
    write_late(&app);
    app.press(if cfg!(target_os = "macos") {
        "cmd-shift-w"
    } else {
        "ctrl-shift-w"
    });
    app.wait(SETTLED);
    assert!(app.running.is_none());
    assert_eq!(app.file("note.md"), "Kept.\n");
}

/// Work of the program that nothing waits for, and that would write over the note after a while.
fn write_late(app: &App) {
    let fs = app.fs.clone();
    let executor = app.running.as_ref().expect("it runs").cx.executor();
    let tasks = executor.clone();
    let under_way = async move {
        for _ in 0..10_000 {
            tasks.spawn(async {}).await;
        }
        let note = Path::new(NOTES).join("note.md");
        fs.write(&note, b"Too late.\n").await.expect("written");
    };
    executor.spawn(under_way).detach();
}

#[gpui::test]
#[should_panic(expected = "does not end in time")]
fn quitting_that_waits_for_the_main_thread_fails_the_test(cx: &mut TestAppContext) {
    let mut app = App::new(json!({}), AutosaveSetting::Off, cx);
    app.start(Start::Folder);
    let running = app.running.as_ref().expect("it runs");
    running.cx.update(|cx| {
        cx.on_app_quit(|cx| cx.spawn(async |_| {})).detach();
    });
    app.quit();
}
