//! A note on a page in a window, and what a person or another program does with it.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};

use editor::{Editor, MultiBufferOffset};
use gpui::{Entity, Pixels, TestAppContext, VisualTestContext, px, size};
use language::Language;
use project::{FakeFs, Fs, Project};
use suzuri_kept::KeptVersions;
use util::{path, rel_path::rel_path};
use workspace::{CloseIntent, MultiWorkspace, Workspace};

/// By now a change from somewhere else is told or mended.
pub(super) const SETTLED: Duration = Duration::from_secs(3);

pub(super) struct Desk<F = FakeFs> {
    pub fs: Arc<F>,
    pub workspace: Entity<Workspace>,
    pub editor: Entity<Editor>,
    pub cx: VisualTestContext,
}

/// Compile the two sets of queries once per app, even with many windows.
struct Markdown([Arc<Language>; 2]);
impl gpui::Global for Markdown {}

impl Default for Markdown {
    fn default() -> Self {
        Self(
            [
                ("markdown", tree_sitter_md::LANGUAGE.into()),
                ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE.into()),
            ]
            .map(|(name, grammar)| {
                Arc::new(
                    Language::new(grammars::load_config(name), Some(grammar))
                        .with_queries(grammars::load_queries(name))
                        .unwrap(),
                )
            }),
        )
    }
}

async fn open_window(
    fs: Arc<dyn Fs>,
    folder: &Path,
    file: &str,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, Entity<Editor>, VisualTestContext) {
    let project = Project::test(fs, [folder], cx).await;
    let worktree_id = project.read_with(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let workspace = window
        .read_with(&cx, |multi_workspace, _| {
            multi_workspace.workspace().clone()
        })
        .unwrap();
    let editor = workspace
        .update_in(&mut cx, |workspace, window, cx| {
            workspace.open_path((worktree_id, rel_path(file)), None, true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    cx.run_until_parked();
    (workspace, editor, cx)
}

impl<F: Fs + 'static> Desk<F> {
    pub async fn undrawn(fs: Arc<F>, folder: &str, file: &str, cx: &mut TestAppContext) -> Self {
        let root = Path::new(folder);
        // Nothing comes over from an earlier window of the same test: each has a new database, and a new
        // store of kept versions on the disk of its note, beside the folder of the note.
        static WINDOWS: AtomicUsize = AtomicUsize::new(0);
        let number = WINDOWS.fetch_add(1, Ordering::Relaxed);
        let store = root.with_file_name(format!(".kept-{number}"));
        assert!(
            !fs.is_dir(&store).await,
            "an earlier window has kept in {store:?}"
        );
        cx.update(|cx| {
            cx.set_global(db::AppDatabase::test_new());
            KeptVersions::init(store, fs.clone(), cx);
        });
        Self::reopen(fs, folder, file, cx).await
    }

    /// A new window on the same disk, with the same database and kept versions.
    pub(super) async fn reopen(
        fs: Arc<F>,
        folder: &str,
        file: &str,
        cx: &mut TestAppContext,
    ) -> Self {
        let (workspace, editor, mut cx) = open_window(fs.clone(), folder.as_ref(), file, cx).await;
        let languages = cx.update(|_, cx| cx.default_global::<Markdown>().0.clone());
        editor.update(&mut cx, |editor, cx| {
            let buffer = editor.buffer().read(cx).as_singleton().unwrap();
            buffer.update(cx, |buffer, cx| {
                let registry = buffer.language_registry().unwrap();
                languages
                    .iter()
                    .for_each(|language| registry.add(language.clone()));
                buffer.set_language(languages.first().cloned(), cx);
            });
        });
        let desk = Self {
            fs,
            workspace,
            editor,
            cx,
        };
        desk.cx.simulate_resize(size(px(1320.), px(800.)));
        desk
    }

    /// Resolves to how many frames were asked for by the last one.
    pub fn frame(&mut self) -> usize {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            let asked = window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            asked
        })
    }
}

impl Desk {
    /// Another program writes the note, twenty minutes ago.
    pub async fn comes_in(&mut self, text: &str) {
        self.fs
            .set_next_mtime(SystemTime::now() - Duration::from_secs(20 * 60 + 5));
        write_elsewhere(&self.fs, text, &self.cx).await;
    }

    /// From the top of the window.
    pub fn y_of(&mut self, words: &str) -> Pixels {
        self.editor.update_in(&mut self.cx, |editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let text = map.buffer_snapshot();
            let at = text.anchor_after(MultiBufferOffset(text.text().find(words).unwrap()));
            editor.window_y_of_text(at, &map, window, cx).unwrap().start
        })
    }
}

/// Writes `new` in the place of `old`, as the student does.
pub(super) fn write(editor: &Entity<Editor>, old: &str, new: &str, cx: &mut VisualTestContext) {
    editor.update_in(cx, |editor, window, cx| {
        let start = editor.text(cx).find(old).unwrap();
        let place = MultiBufferOffset(start)..MultiBufferOffset(start + old.len());
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([place])
        });
        editor.insert(new, window, cx);
    });
    cx.run_until_parked();
}

async fn write_elsewhere(fs: &FakeFs, text: &str, cx: &VisualTestContext) {
    fs.write(Path::new(path!("/notes/note.md")), text.as_bytes())
        .await
        .unwrap();
    cx.run_until_parked();
}

pub(super) async fn file(fs: &FakeFs) -> String {
    fs.load(Path::new(path!("/notes/note.md"))).await.unwrap()
}

pub(super) fn page(editor: &Entity<Editor>, cx: &VisualTestContext) -> String {
    editor.read_with(cx, |editor, cx| editor.text(cx))
}

pub(super) fn wait(duration: Duration, cx: &VisualTestContext) {
    cx.executor().advance_clock(duration);
    cx.run_until_parked();
}

pub(super) async fn prepare_to_close(
    intent: CloseIntent,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) {
    workspace.update(cx, |workspace, _| {
        if workspace.database_id().is_none() {
            workspace.set_random_database_id();
        }
    });
    // The database knows the window, as it does of one that has been open for a moment.
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.flush_serialization(window, cx)
        })
        .await;
    let is_ready = workspace.update_in(cx, |workspace, window, cx| {
        workspace.prepare_to_close(intent, window, cx)
    });
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert!(is_ready.await.unwrap());
}
