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
//! is taken for a git repository, of the fork's other crates only the live preview is there, and
//! there are no panels: renaming and deleting go through the project as in its panel.

use super::super::*;
use db::{kvp::KeyValueStore, sqlez::thread_safe_connection::ThreadSafeConnection};
use futures::FutureExt as _;
use gpui::{
    Action, InputEvent as _, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
    TestDispatcher,
};
use language::{Language, LanguageRegistry};
use session::{AppSession, Session};
use settings::Settings as _;
use std::rc::Rc;
use workspace::{
    AppState, OpenMode, OpenOptions, OpenVisible, RestoreOnStartupBehavior, WorkspaceDb,
    WorkspaceMatching, WorkspaceSettings,
};

const NOTES: &str = path!("/notes");

/// What the program is asked to open when it is started. The note is `note.md`.
#[derive(Clone, Copy, Debug, PartialEq)]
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
pub(super) enum Change<'a> {
    Write(&'a str, &'a str),
    Link(&'a str, &'a str),
    Delete(&'a str),
    Rename(&'a str, &'a str),
}

/// What one window has on its pages and says.
pub(super) struct Seen {
    pub(super) pages: Vec<(String, String)>,
    /// The note in front.
    pub(super) front: Option<(String, String)>,
    /// Whether it says anything about a note below or on the page.
    pub(super) speaks: bool,
    /// Whether it says "not saved", and then whether of another note than the one in front.
    pub(super) says_unsaved: Option<bool>,
}

pub(super) struct App {
    /// The test's own context. The disk runs on it, and no program does.
    disk: TestAppContext,
    fs: Arc<FakeFs>,
    database: ThreadSafeConnection,
    autosave: AutosaveSetting,
    keeps_drafts: bool,
    markdown: bool,
    restores: RestoreOnStartupBehavior,
    no_ai: bool,
    starts: usize,
    /// A page whose tab was taken away.
    held: Option<Box<dyn ItemHandle>>,
    running: Option<Running>,
    naming: Option<fs::FileLock>,
}

struct Running {
    cx: TestAppContext,
    /// The program's own tasks and clock.
    dispatcher: TestDispatcher,
    /// From when it is asked to quit until it has quit, or somebody cancels.
    quitting: Option<Task<bool>>,
}

#[allow(dead_code, reason = "each table uses a part of it")]
impl App {
    /// `notes` is what the folder of notes holds. Each test says how notes are saved.
    pub(super) fn new(
        notes: serde_json::Value,
        autosave: AutosaveSetting,
        cx: &TestAppContext,
    ) -> Self {
        let fs = FakeFs::new(cx.executor());
        // The times of files are held against the computer's clock, which no test moves. A file
        // of this very moment may still be being written, and saving over it waits.
        fs.set_next_mtime(SystemTime::now() - Duration::from_secs(60 * 60));
        cx.foreground_executor
            .block_test(fs.insert_tree(NOTES, notes));
        Self {
            disk: cx.clone(),
            fs,
            database: db::AppDatabase::test_new().0,
            autosave,
            keeps_drafts: true,
            markdown: true,
            restores: RestoreOnStartupBehavior::LastSession,
            no_ai: false,
            starts: 0,
            held: None,
            running: None,
            naming: None,
        }
    }

    /// From the next start on the setting `restore_unsaved_buffers` is off: a window that closes
    /// keeps no draft of what was not saved.
    pub(super) fn keep_no_drafts(&mut self) {
        self.keeps_drafts = false;
    }

    /// From the next start on the program has not loaded Markdown.
    pub(super) fn no_markdown(&mut self) {
        self.markdown = false;
    }

    /// From the next start on the setting `restore_on_startup` is this.
    pub(super) fn restore_at_start(&mut self, restores: RestoreOnStartupBehavior) {
        self.restores = restores;
    }

    /// From the next start on AI is off, so that a window holds one project, and a folder opened
    /// into it takes its place.
    pub(super) fn turn_ai_off(&mut self) {
        self.no_ai = true;
    }

    /// Chooses the folder of notes for the window in front, as Open Recent does.
    pub(super) fn open_folder_here(&mut self) {
        self.open_here("");
    }

    /// The same for a file or a folder of the notes, which gets a project of its own.
    pub(super) fn open_here(&mut self, name: &str) {
        let path = Path::new(NOTES).join(name);
        self.front().update(|window, cx| {
            let multi_workspace = window.root::<MultiWorkspace>().flatten().expect("a window");
            multi_workspace.update(cx, |multi_workspace, cx| {
                let folder = vec![path];
                multi_workspace
                    .open_project(folder, OpenMode::Activate, window, cx)
                    .detach_and_log_err(cx);
            });
        });
        self.settle();
    }

    /// Neither saves nor shows anything: how many windows there are, none when it is not running.
    pub(super) fn window_count(&self) -> usize {
        let running = self.running.as_ref();
        running.map_or(0, |running| running.cx.read(windows).len())
    }

    pub(super) fn is_running(&self) -> bool {
        self.running.is_some()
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
        let (autosave, keeps_drafts) = (self.autosave, self.keeps_drafts);
        let (restores, no_ai) = (self.restores, self.no_ai);
        let markdown = self.markdown;
        let fs = self.fs.clone();
        let state = cx.update(|cx| {
            boot(
                fs,
                session,
                autosave,
                keeps_drafts,
                restores,
                no_ai,
                markdown,
                cx,
            )
        });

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

    /// Asks the running program to open a file or the folder itself, as a person does from a
    /// terminal. What is open already is shown.
    pub(super) fn open(&mut self, name: &str) {
        self.ask_to_open(name, OpenOptions::default());
    }

    /// The same, in a window of its own.
    pub(super) fn open_in_new_window(&mut self, name: &str) {
        let options = OpenOptions {
            workspace_matching: WorkspaceMatching::None,
            add_dirs_to_sidebar: false,
            ..Default::default()
        };
        self.ask_to_open(name, options);
    }

    /// A window of its own with this file and no folder, as a note opened from a file manager.
    pub(super) fn open_apart(&mut self, name: &str) {
        let options = OpenOptions {
            visible: Some(OpenVisible::None),
            workspace_matching: WorkspaceMatching::None,
            add_dirs_to_sidebar: false,
            ..Default::default()
        };
        self.ask_to_open(name, options);
    }

    fn ask_to_open(&mut self, name: &str, options: OpenOptions) {
        let paths = [Path::new(NOTES).join(name)];
        let running = self.running.as_ref().expect("the program is running");
        let opened = running
            .cx
            .update(|cx| workspace::open_paths(&paths, AppState::global(cx), options, cx));
        self.settle();
        opened
            .now_or_never()
            .expect("it opens at once")
            .expect("it opens");
    }

    /// An action, as a menu or the command line of Vim runs it.
    pub(super) fn command(&mut self, action: Box<dyn Action>) {
        self.front()
            .update(|window, cx| window.dispatch_action(action, cx));
        self.settle();
    }

    pub(super) fn rename_here(&mut self, from: &str, to: &str) -> Result<()> {
        let renamed = self.front().update(|window, cx| {
            let project = workspace_of(window, cx).read(cx).project().clone();
            project.update(cx, |project, cx| {
                let old = project
                    .find_project_path(Path::new(NOTES).join(from), cx)
                    .unwrap();
                let entry = project.entry_for_path(&old, cx).unwrap().id;
                project.rename_entry(entry, (old.worktree_id, rel_path(to)).into(), cx)
            })
        });
        self.settle();
        renamed
            .now_or_never()
            .expect("the project answers")
            .map(|_| ())
    }

    pub(super) fn send_one_change(&self) {
        self.fs.flush_events(1);
    }

    /// Deletes a file as the project panel does, past its question.
    pub(super) fn delete_here(&mut self, name: &str) {
        let path = Path::new(NOTES).join(name);
        let deleted = self.front().update(|window, cx| {
            let workspace = workspace_of(window, cx);
            let project = workspace.read(cx).project().clone();
            project.update(cx, |project, cx| {
                let path = project.find_project_path(&path, cx).expect("in the folder");
                let entry = project.entry_for_path(&path, cx).expect("there").id;
                project.delete_entry(entry, cx).expect("it can be deleted")
            })
        });
        self.settle();
        deleted
            .now_or_never()
            .expect("it is deleted at once")
            .expect("it is deleted");
    }

    /// Another folder in the window in front, beside the project that is there.
    pub(super) fn open_second_project(&mut self) {
        let made = self
            .fs
            .insert_tree(path!("/more"), json!({ "deep.md": "The soil gives.\n" }));
        self.disk.foreground_executor.block_test(made);
        self.front().update(|window, cx| {
            let root = window.root::<MultiWorkspace>().flatten().expect("a window");
            root.update(cx, |root, cx| {
                let folder = vec![PathBuf::from(path!("/more"))];
                root.open_project(folder, workspace::OpenMode::Activate, window, cx)
                    .detach_and_log_err(cx);
            });
        });
        self.settle();
        let deep = [PathBuf::from(path!("/more/deep.md"))];
        let running = self.running.as_ref().expect("the program is running");
        let opened = running.cx.update(|cx| {
            workspace::open_paths(&deep, AppState::global(cx), OpenOptions::default(), cx)
        });
        self.settle();
        opened.now_or_never().expect("at once").expect("it opens");
    }

    /// The pages of all the projects, even the ones behind the project in front.
    pub(super) fn all_pages(&self) -> Vec<(String, String)> {
        let Some(running) = &self.running else {
            return Vec::new();
        };
        running.cx.read(|cx| {
            let mut pages = Vec::new();
            for window in windows(cx) {
                for project in window.read(cx).expect("an open window").workspaces() {
                    for item in project.read(cx).items(cx) {
                        if let Some(editor) = item.downcast::<Editor>() {
                            pages.push((file_name(item.as_ref(), cx), editor.read(cx).text(cx)));
                        }
                    }
                }
            }
            pages
        })
    }

    pub(super) fn disconnect(&mut self) {
        self.front().update(|window, cx| {
            let project = workspace_of(window, cx).read(cx).project().clone();
            project.update(cx, |project, cx| {
                project.mark_as_collab_for_testing();
                project.disconnected_from_host(cx);
            });
        });
        self.settle();
    }

    /// As the Quit command does. It can stop at a question, and goes on once that is answered.
    pub(super) fn quit(&mut self) {
        let running = self.running.as_mut().expect("the program is running");
        let quit = running.cx.update(|cx| {
            let mut windows = windows(cx);
            windows.sort_by_key(|window| window.is_active(cx) == Some(false));
            cx.spawn(async move |cx| workspace::prepare_windows_to_quit(&windows, cx).await)
        });
        if running.quitting.is_some() {
            quit.detach();
        } else {
            running.quitting = Some(quit);
        }
        self.settle();
    }

    /// The program is gone from one moment to the next: nothing is asked, written or closed.
    pub(super) fn crash(&mut self) {
        self.held = None;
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

    /// Saves the page in front under a name that the person gives.
    pub(super) fn save_as(&mut self, name: &str) {
        self.command(Box::new(workspace::SaveAs));
        self.front()
            .simulate_new_path_selection(|_| Some(Path::new(NOTES).join(name)));
        self.settle();
    }

    /// Answers a question of the system, such as "Don't Save".
    pub(super) fn answer(&mut self, label: &str) {
        self.front().simulate_prompt_answer(label);
        self.settle();
    }

    /// A question is the program's: asking about one does not need a window in front.
    pub(super) fn is_asked(&mut self) -> bool {
        let running = self.running.as_ref().expect("the program is running");
        running.cx.has_pending_prompt()
    }

    /// The question of the system: what it says, and below that what it is about.
    pub(super) fn question(&mut self) -> Option<String> {
        let running = self.running.as_ref().expect("the program is running");
        let question = running.cx.pending_prompt();
        question.map(|(said, about)| format!("{said}\n{about}"))
    }

    /// Chooses this file in the system's dialog that asks where to save.
    pub(super) fn choose_path(&mut self, name: &str) {
        let path = Path::new(NOTES).join(name);
        self.front().cx.simulate_new_path_selection(|_| Some(path));
        self.settle();
    }

    /// Whether something with this selector is drawn, such as `suzuri-kept`.
    pub(super) fn shows(&mut self, selector: &'static str) -> bool {
        self.front().debug_bounds(selector).is_some()
    }

    /// What the windows say is kept.
    pub(super) fn kept_lines(&mut self) -> Vec<Kept> {
        kept_lines(&self.front())
    }

    /// The files of the tabs of the window in front, column by column.
    pub(super) fn tabs(&mut self) -> Vec<String> {
        self.front().update(|window, cx| {
            let workspace = workspace_of(window, cx);
            let items = workspace.read(cx).items(cx);
            items.map(|item| file_name(item.as_ref(), cx)).collect()
        })
    }

    /// How many columns of tabs the window in front has.
    pub(super) fn columns(&mut self) -> usize {
        self.front().update(|window, cx| {
            let workspace = workspace_of(window, cx);
            workspace.read(cx).panes().len()
        })
    }

    /// The text on the page of this file, if the window in front has a tab of it.
    pub(super) fn page_of(&mut self, name: &str) -> Option<String> {
        self.front().update(|window, cx| {
            let workspace = workspace_of(window, cx);
            let workspace = workspace.read(cx);
            let item = workspace
                .items(cx)
                .find(|item| file_name(item.as_ref(), cx) == name)?;
            let editor = item.downcast::<Editor>().expect("a page");
            Some(editor.read(cx).text(cx))
        })
    }

    /// The text of the page in front.
    pub(super) fn page(&mut self) -> String {
        self.front().update(|window, cx| {
            let workspace = workspace_of(window, cx);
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

    pub(super) fn has_file(&self, name: &str) -> bool {
        let path = Path::new(NOTES).join(name);
        let is_file = self.fs.is_file(&path);
        self.disk.foreground_executor.block_test(is_file)
    }

    /// The texts of the kept versions of this file.
    pub(super) fn kept(&mut self, name: &str) -> Vec<String> {
        let store = self.front().update(|_, cx| KeptVersions::store(cx));
        let (store, fs) = store.expect("a store of kept versions");
        let path = Path::new(NOTES).join(name);
        self.disk.foreground_executor.block_test(async {
            let mut texts = Vec::new();
            let versions = store.versions(fs.as_ref(), &path).await;
            for kept in versions.expect("the kept versions can be read") {
                texts.push(fs.load(&kept.path).await.expect("a kept version"));
            }
            texts
        })
    }

    pub(super) fn other_program(&mut self, change: Change) {
        let folder = Path::new(NOTES);
        let done = self.disk.foreground_executor.block_test(async {
            match change {
                Change::Link(name, target) => {
                    self.fs
                        .insert_symlink(folder.join(name), folder.join(target))
                        .await;
                    Ok(())
                }
                Change::Write(name, text) => {
                    self.fs.write(&folder.join(name), text.as_bytes()).await
                }
                Change::Delete(name) => {
                    let file = folder.join(name);
                    self.fs.remove_file(&file, Default::default()).await
                }
                Change::Rename(old, new) => {
                    let (old, new) = (folder.join(old), folder.join(new));
                    let options = project::RenameOptions {
                        create_parents: true,
                        ..Default::default()
                    };
                    self.fs.rename(&old, &new, options).await
                }
            }
        });
        done.expect("the other program can do it");
        self.settle();
    }

    /// Neither a note nor a draft is taken any more, or both are taken again.
    pub(super) fn disk_full(&self, is_full: bool) {
        self.fs.set_full(is_full);
        let rows = if is_full {
            "CREATE TRIGGER disk_is_full BEFORE INSERT ON editors
            BEGIN SELECT RAISE(FAIL, 'database or disk is full'); END"
        } else {
            "DROP TRIGGER IF EXISTS disk_is_full"
        };
        let done = self
            .database
            .write(move |connection| connection.exec(rows)?());
        self.disk
            .foreground_executor
            .block_test(done)
            .expect("the database takes it");
    }

    /// From now on the database cannot say which windows have unsaved text.
    pub(super) fn break_the_look_for_unsaved_text(&self) {
        let rename = "ALTER TABLE editors RENAME COLUMN contents TO contents_gone";
        let done = self
            .database
            .write(move |connection| connection.exec(rename)?());
        self.disk
            .foreground_executor
            .block_test(done)
            .expect("the database takes it");
    }

    /// As on a drive where two files cannot change places, so that a file is written over.
    pub(super) fn cannot_change_places(&self) {
        self.fs.set_cannot_change_places(true);
    }

    /// As on a drive for which two names that differ in capitals only are one.
    pub(super) fn no_capitals(&self) {
        self.fs.set_case_sensitive(false);
    }

    /// From now on a write of a file takes this long.
    pub(super) fn saving_takes(&self, time: Duration) {
        self.fs.set_flushing_takes(time);
    }

    /// The next file that is written over gets a part of its new text, and then the disk is gone.
    #[expect(dead_code, reason = "for the rows that are still to come")]
    pub(super) fn stops_halfway(&self) {
        self.fs.set_stops_halfway();
    }

    /// The next file that is written has a time this long ago.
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

fn workspace_of(window: &Window, cx: &gpui::App) -> Entity<Workspace> {
    let window = window.root::<MultiWorkspace>().flatten();
    window.expect("a window").read(cx).workspace().clone()
}

/// As on the tab: a page without a file is "untitled".
fn file_name(item: &dyn ItemHandle, cx: &gpui::App) -> String {
    let buffer = item.read_only_toggle_buffer(cx);
    let name = buffer.and_then(|buffer| {
        let file = buffer.read(cx).file()?;
        Some(file.file_name(cx).to_string())
    });
    name.unwrap_or_else(|| "untitled".into())
}

/// Tabs have the link's name, but the disk and the kept versions have the file's.
fn source_name(item: &dyn ItemHandle, cx: &gpui::App) -> String {
    item.read_only_toggle_buffer(cx)
        .and_then(|buffer| {
            let target = buffer.read(cx).read_link_target.as_ref()?;
            Some(
                target
                    .strip_prefix(NOTES)
                    .ok()?
                    .to_string_lossy()
                    .replace('\\', "/"),
            )
        })
        .unwrap_or_else(|| file_name(item, cx))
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
    keeps_drafts: bool,
    restores: RestoreOnStartupBehavior,
    no_ai: bool,
    markdown: bool,
    cx: &mut gpui::App,
) -> Arc<AppState> {
    // The app's own settings, not those of the tests, which format a note on saving.
    let settings = SettingsStore::new(cx, &settings::default_settings());
    cx.set_global(settings);
    SettingsStore::update_global(cx, |store, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.autosave = Some(autosave);
            settings.workspace.restore_on_startup = Some(restores);
            settings.project.disable_ai = Some(no_ai.into());
            settings
                .session
                .get_or_insert_default()
                .restore_unsaved_buffers = Some(keeps_drafts);
            // Else a Mac takes the last window out of the session when it is closed.
            settings.workspace.on_last_window_closed = Some(settings::OnLastWindowClosed::QuitApp);
        });
    });
    let mut state = Arc::into_inner(AppState::test(cx)).expect("nobody else has it yet");
    state.fs = fs.clone();
    state.session = cx.new(|cx| AppSession::new(session, cx));
    if markdown {
        add_markdown(&state.languages);
    }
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
    let restores = cx.read(|cx| WorkspaceSettings::get(None, cx).restore_on_startup);
    let fs = state.fs.as_ref();
    let mut locations = Vec::new();
    match (restores, last_session) {
        (RestoreOnStartupBehavior::LastSession, Some(last_session)) => {
            let is_ordered = stack.is_some();
            let found =
                workspace::last_session_workspace_locations(&db, last_session, stack, fs).await;
            locations = found.unwrap_or_default();
            // The one that was in front is opened last.
            if is_ordered {
                locations.reverse();
            }
        }
        (RestoreOnStartupBehavior::LastWorkspace, _) => {
            let last = workspace::last_opened_workspace_location(&db, fs).await;
            locations.extend(last.map(|(workspace_id, location, paths)| {
                workspace::SessionWorkspace {
                    workspace_id,
                    location,
                    paths,
                    window_id: None,
                }
            }));
        }
        _ => {}
    }
    let locations = workspace::with_unsaved_windows(Some(locations), &db, last_session, fs).await;
    let locations = locations.unwrap_or_default();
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

/// What the rows about two windows and restarts do and look at besides.
impl App {
    /// Whether a key that would lock the note comes in the same moment as a letter. The lock is
    /// set on the page itself, as no key can be that quick in a test.
    pub(super) fn lock_as_a_letter_comes(&mut self, letter: &str) {
        self.front().update(|window, cx| {
            let workspace = workspace_of(window, cx);
            let editor = workspace.read(cx).active_item_as::<Editor>(cx);
            let editor = editor.expect("a page is in front");
            editor.update(cx, |editor, cx| {
                editor.set_read_only(true);
                cx.notify();
            });
            let key = Keystroke::parse_with_os(letter, cx.platform_info().os).expect("a key");
            window.dispatch_keystroke(key, cx);
        });
        self.settle();
    }

    /// Clicks what is drawn with this selector in the window in front.
    pub(super) fn click(&mut self, selector: &'static str) {
        let place = self.front().debug_bounds(selector);
        let place = place.unwrap_or_else(|| panic!("nothing with \"{selector}\" is drawn"));
        self.front()
            .simulate_click(place.center(), Default::default());
        self.settle();
    }

    /// Whether a window draws something with this selector.
    pub(super) fn any_window_shows(&mut self, selector: &'static str) -> bool {
        let Some(running) = &self.running else {
            return false;
        };
        let cx = &running.cx;
        cx.read(windows).into_iter().any(|window| {
            let mut window = VisualTestContext::from_window(window.into(), cx);
            window.debug_bounds(selector).is_some()
        })
    }

    /// Every file in the folder of notes, running or not.
    pub(super) fn files(&self) -> Vec<(String, String)> {
        let folder = Path::new(NOTES);
        let mut files = Vec::new();
        for path in self.fs.files() {
            let Ok(name) = path.strip_prefix(folder) else {
                continue;
            };
            let name = name.to_string_lossy().replace('\\', "/");
            let loaded = self
                .disk
                .foreground_executor
                .block_test(self.fs.load(&path));
            files.push((name, loaded.expect("a file that can be read")));
        }
        files
    }

    pub(super) fn keep_older(&self, name: &str, text: &str) {
        let store = suzuri_kept::Store::new(path!("/kept").into());
        let note = Path::new(NOTES).join(name);
        let why = suzuri_kept::Why::GaveWay;
        let keep = store.keep(self.fs.as_ref(), &note, text.as_bytes(), None, why);
        self.disk.foreground_executor.block_test(keep).unwrap();
    }

    /// What was put aside of this file, running or not: whether of an earlier note, why, and what.
    pub(super) fn put_aside(&self, name: &str) -> Vec<(bool, Option<suzuri_kept::Why>, String)> {
        let store = suzuri_kept::Store::new(path!("/kept").into());
        let note = Path::new(NOTES).join(name);
        self.disk.foreground_executor.block_test(async {
            let versions = store.versions(self.fs.as_ref(), &note).await;
            let mut put_aside = Vec::new();
            for kept in versions.expect("the kept versions can be read") {
                let text = self.fs.load(&kept.path).await.expect("a kept version");
                put_aside.push((kept.is_left, kept.why(), text));
            }
            put_aside
        })
    }

    pub(super) fn file_number(&self, name: &str) -> u64 {
        self.metadata(name).inode
    }

    fn metadata(&self, name: &str) -> fs::Metadata {
        let path = Path::new(NOTES).join(name);
        self.disk
            .foreground_executor
            .block_test(self.fs.metadata(&path))
            .expect("can be asked")
            .expect("the file is there")
    }

    /// What another program writes next has the very time that this file has now.
    pub(super) fn same_time_as(&self, name: &str) {
        let time = self.metadata(name).mtime.timestamp_for_user();
        self.fs.set_next_mtime(time - Duration::from_nanos(100));
    }

    /// From now on this file or folder can be read and not written; `""` is the whole folder of
    /// the notes. `None`: all can be written again.
    pub(super) fn read_only(&self, name: Option<&str>) {
        let folder = Path::new(path!("/notes"));
        let path = name.map_or_else(|| folder.join("no such file"), |name| folder.join(name));
        self.fs.set_read_only_path(&path);
    }

    pub(super) fn names_locked(&mut self, is_locked: bool) {
        self.naming = is_locked.then(|| {
            let path = Path::new(path!("/kept/.naming"));
            let lock = self.fs.lock_file(path, fs::FileLockKind::Exclusive);
            let lock = self.disk.foreground_executor.block_test(lock);
            lock.expect("nobody else has it")
        });
    }

    /// While held, the program does not hear of what happens to the files.
    pub(super) fn hold_news(&self, is_held: bool) {
        if is_held {
            self.fs.pause_events();
        } else {
            self.fs.unpause_events_and_flush();
        }
    }

    /// No file is taken any more, though the database, which is elsewhere, still takes drafts.
    pub(super) fn files_full(&self, is_full: bool) {
        self.fs.set_full(is_full);
    }
}

/// What the rows about notices and second views do and look at.
impl App {
    pub(super) fn seen(&mut self) -> Vec<Seen> {
        let Some(running) = &mut self.running else {
            return Vec::new();
        };
        let mut seen = Vec::new();
        for window in running.cx.read(windows) {
            let mut drawn = VisualTestContext::from_window(window.into(), &running.cx);
            let mut shows = |selector| drawn.debug_bounds(selector).is_some();
            let says_unsaved =
                shows("suzuri-not-being-saved").then(|| shows("suzuri-answer-Show it"));
            let speaks =
                says_unsaved.is_some() || shows("suzuri-kept") || shows("suzuri-double-stroke");
            let (pages, front) = window
                .update(&mut running.cx, |window, _, cx| {
                    let page = |editor: &Entity<Editor>, cx: &gpui::App| {
                        (source_name(editor, cx), editor.read(cx).text(cx))
                    };
                    let mut pages = Vec::new();
                    for workspace in window.workspaces() {
                        for editor in workspace.read(cx).items_of_type::<Editor>(cx) {
                            pages.push(page(&editor, cx));
                        }
                    }
                    let front = window.workspace().read(cx).active_item_as::<Editor>(cx);
                    (pages, front.map(|editor| page(&editor, cx)))
                })
                .expect("an open window");
            seen.push(Seen {
                pages,
                front,
                speaks,
                says_unsaved,
            });
        }
        seen
    }

    pub(super) fn front_note(&mut self) -> String {
        self.front().update(|window, cx| {
            let workspace = workspace_of(window, cx);
            let item = workspace
                .read(cx)
                .active_item(cx)
                .expect("a tab is in front");
            source_name(item.as_ref(), cx)
        })
    }

    /// Takes the tab in front away without closing its page, which this keeps.
    pub(super) fn take_tab_away(&mut self) {
        let item = self.front().update(|window, cx| {
            let pane = workspace_of(window, cx).read(cx).active_pane().clone();
            pane.update(cx, |pane, cx| {
                let item = pane.active_item().expect("a tab is in front");
                pane.remove_item(item.item_id(), false, false, window, cx);
                item
            })
        });
        self.held = Some(item);
        self.settle();
    }

    pub(super) fn held_page(&self) -> Option<(String, String)> {
        let cx = &self.running.as_ref()?.cx;
        let item = self.held.as_ref()?;
        cx.read(|cx| {
            let editor = item.downcast::<Editor>()?;
            Some((source_name(item.as_ref(), cx), editor.read(cx).text(cx)))
        })
    }

    pub(super) fn put_tab_back(&mut self) {
        let item = self.held.take().expect("a tab was taken away");
        self.front().update(|window, cx| {
            let pane = workspace_of(window, cx).read(cx).active_pane().clone();
            pane.update(cx, |pane, cx| {
                pane.add_item(item, true, true, None, window, cx);
            });
        });
        self.settle();
    }

    /// Puts a view of the note in front to its right that takes no words.
    pub(super) fn reading_beside(&mut self) {
        self.front().update(|window, cx| {
            let workspace = workspace_of(window, cx);
            workspace.update(cx, |workspace, cx| {
                let editor = workspace.active_item_as::<Editor>(cx).expect("a page");
                let buffer = editor.read(cx).buffer().read(cx).as_singleton();
                let buffer = buffer.expect("of one note");
                let project = workspace.project().clone();
                let reading = cx.new(|cx| {
                    let mut editor = Editor::for_buffer(buffer, Some(project), window, cx);
                    editor.set_read_only(true);
                    editor
                });
                let right = workspace::SplitDirection::Right;
                workspace.split_item(right, Box::new(reading), window, cx);
            });
        });
        self.settle();
    }

    pub(super) fn undo_is_called(&mut self) -> &'static str {
        self.front().update(|window, cx| {
            let page = workspace_of(window, cx).read(cx).active_item(cx);
            undo_name(page.expect("a page is in front").as_ref(), cx)
        })
    }

    /// The paragraphs of this note that are noted as changed twice.
    pub(super) fn noted_questions(&mut self, name: &str) -> Vec<String> {
        let store = self.front().update(|_, cx| KeptVersions::store(cx));
        let (store, fs) = store.expect("a store of kept versions");
        let path = Path::new(NOTES).join(name);
        let noted = self
            .disk
            .foreground_executor
            .block_test(store.questions(fs.as_ref(), &path));
        let open = noted.expect("the questions can be read").open;
        open.into_iter().map(|question| question.theirs).collect()
    }
}
