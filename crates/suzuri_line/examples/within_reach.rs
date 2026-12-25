//! Draws what is within reach of a line beside it, in a workspace without a window: its question,
//! its formula in the formula book and its exercise on the sheet, by day, by night and in a narrow
//! window. Give it a folder for the pictures. Everything in them is invented.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, Result};
use assets::Assets;
use editor::Editor;
use fs::Fs as _;
use gpui::{
    AppContext as _, BorrowAppContext as _, Entity, HeadlessAppContext, Pixels, Size, WindowHandle,
    px, size,
};
use language::Language;
use markdown_live_preview::{LayerOwner, reading::ToggleReadingMode, set_page_layer};
use multi_buffer::MultiBufferOffset;
use project::{LocalProjectFlags, Project};
use settings::SettingsStore;
use suzuri_line::{ReachLayer, WithinReach};
use theme::ActiveTheme as _;
use util::path;
use workspace::{AppState, MultiWorkspace, Workspace};

#[path = "../src/reach/invented.rs"]
mod invented;

/// The lines that are looked at, by how they begin.
const LINES: [(&str, &str); 3] = [
    ("balance", "$$\\rho c"),
    ("words", "So the temperature falls"),
    ("flux", "$$q = \\frac{T_1 - T_2}"),
];

fn main() -> Result<()> {
    zlog::init();
    let output: PathBuf = std::env::args_os()
        .nth(1)
        .context("give a folder for the pictures")?
        .into();
    let only = std::env::args().nth(2);
    std::fs::create_dir_all(&output)?;
    let data = tempfile::tempdir_in(&output)?;
    paths::set_custom_data_dir(&data.path().to_string_lossy());
    let wide = size(px(1280.), px(800.));
    for (name, theme, dimensions) in [
        ("night", "Suzuri Dark", wide),
        ("day", "Suzuri Light", wide),
        ("narrow", "Suzuri Dark", size(px(560.), px(800.))),
    ] {
        if only.as_ref().is_some_and(|only| only != name) {
            continue;
        }
        Stage::new(name, theme, dimensions, &output)?.play()?;
    }
    Ok(())
}

struct Stage {
    name: &'static str,
    cx: HeadlessAppContext,
    window: WindowHandle<MultiWorkspace>,
    workspace: Entity<Workspace>,
    output: PathBuf,
    shots: usize,
}

impl Stage {
    fn new(
        name: &'static str,
        theme: &str,
        dimensions: Size<Pixels>,
        output: &Path,
    ) -> Result<Self> {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_platform::bench_text_system(),
            Arc::new(Assets),
            gpui_platform::current_headless_renderer,
        );
        let (state, project) = cx.update(|cx| {
            let state = AppState::test(cx);
            cx.set_global(db::AppDatabase::test_new());
            AppState::set_global(state.clone(), cx);
            cx.update_global::<SettingsStore, _>(|store, cx| {
                let settings = r#"{
                    "theme": "THEME",
                    "scrollbar": { "show": "never" },
                    "git": { "git_gutter": "hide" },
                    "gutter": {
                        "line_numbers": false,
                        "folds": false,
                        "runnables": false,
                        "breakpoints": false,
                        "bookmarks": false
                    },
                    "markdown_live_preview": {
                        "reading": { "font_family": "Crimson", "font_size": 21, "column_width": 30 }
                    }
                }"#;
                store
                    .set_user_settings(&settings.replace("THEME", theme), cx)
                    .result()
            })?;
            theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
            Assets.load_fonts(cx)?;
            menu::init();
            zed_actions::init();
            command_palette_hooks::init(cx);
            editor::init(cx);
            Project::init(&state.client, cx);
            markdown_live_preview::init(cx);
            suzuri_line::init(cx);
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(
                settings::DEFAULT_KEYMAP_PATH,
                cx,
            )?;
            cx.bind_keys(keys);
            for (name, grammar) in [
                ("markdown", tree_sitter_md::LANGUAGE.into()),
                ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE.into()),
            ] {
                let language = Language::new(grammars::load_config(name), Some(grammar))
                    .with_queries(grammars::load_queries(name))?;
                state.languages.add(Arc::new(language));
            }
            state.languages.set_theme(cx.theme().clone());
            let project = Project::local(
                state.client.clone(),
                state.managed_resources.clone(),
                state.user_store.clone(),
                state.languages.clone(),
                state.fs.clone(),
                None,
                LocalProjectFlags {
                    init_worktree_trust: false,
                    watch_global_configs: false,
                },
                cx,
            );
            anyhow::Ok((state, project))
        })?;
        let executor = cx.foreground_executor().clone();
        let fs = state.fs.as_fake();
        executor.block_test(async {
            fs.insert_tree(path!("/course"), serde_json::json!({}))
                .await;
            let folder = Path::new(path!("/course/Heat"));
            fs.create_dir(folder).await?;
            for (name, content) in [
                ("Exercise 3.md", invented::NOTE.as_bytes().to_vec()),
                ("Exercise 3.study", invented::NOTE_STUDY.as_bytes().to_vec()),
                ("Formula Book.md", invented::BOOK.as_bytes().to_vec()),
                (
                    "Formula Book.study",
                    invented::BOOK_STUDY.as_bytes().to_vec(),
                ),
                ("Kilns.pdf", invented::sheet()),
            ] {
                fs.insert_file(folder.join(name), content).await;
            }
            anyhow::Ok(())
        })?;
        let scanned = project.update(&mut cx, |project, cx| {
            project.find_or_create_worktree(path!("/course"), true, cx)
        });
        executor.block_test(scanned)?;
        let window = cx.open_window(dimensions, |window, cx| {
            let workspace = cx.new(|cx| Workspace::new(None, project, state.clone(), window, cx));
            cx.new(|cx| MultiWorkspace::new(workspace, window, cx))
        })?;
        let workspace = window.read_with(&cx, |root, _| root.workspace().clone())?;
        let mut stage = Self {
            name,
            cx,
            window,
            workspace,
            output: output.to_path_buf(),
            shots: 0,
        };
        stage.wait(3000)?;
        Ok(stage)
    }

    fn play(mut self) -> Result<()> {
        let note = self.open_note()?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(ToggleReadingMode), cx)
        })?;
        self.wait(600)?;
        let reach = self
            .cx
            .update(|cx| WithinReach::new(&note, cx))
            .context("the note is in no folder")?;
        self.cx.update(|cx| {
            note.update(cx, |note, cx| {
                let layer = std::rc::Rc::new(ReachLayer(reach.clone()));
                set_page_layer(note, LayerOwner::Study, Some(layer), cx);
            })
        });
        for (line, begins) in LINES {
            let offset = invented::NOTE
                .find(begins)
                .context("the note has this line")?;
            self.cx.update_window(self.window.into(), |_, window, cx| {
                note.update(cx, |note, cx| {
                    let snapshot = note.buffer().read(cx).snapshot(cx);
                    let place = snapshot.anchor_after(MultiBufferOffset(offset));
                    note.scroll_text_to_window_y(place, px(330.), cx);
                });
                reach.update(cx, |reach, cx| reach.prepare(offset, window, cx));
            })?;
            self.wait(600)?;
            let ready = self.cx.update(|cx| reach.read(cx).ready(cx));
            println!("{} {line}: {ready:?}", self.name);
            for thing in ready {
                self.cx
                    .update(|cx| reach.update(cx, |reach, cx| reach.show(Some(thing), cx)));
                self.wait(100)?;
                self.shot(&format!("{line}-{thing:?}").to_lowercase())?;
            }
            self.cx
                .update(|cx| reach.update(cx, |reach, cx| reach.show(None, cx)));
        }
        Ok(())
    }

    fn open_note(&mut self) -> Result<Entity<Editor>> {
        let workspace = self.workspace.clone();
        let opened = self.cx.update_window(self.window.into(), |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let path = PathBuf::from(path!("/course/Heat/Exercise 3.md"));
                workspace.open_abs_path(path, Default::default(), window, cx)
            })
        })?;
        let executor = self.cx.foreground_executor().clone();
        let note = executor.block_test(opened)?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            note.item_focus_handle(cx).focus(window, cx);
        })?;
        self.wait(400)?;
        note.downcast::<Editor>()
            .context("the note is not in an editor")
    }

    fn wait(&mut self, milliseconds: u64) -> Result<()> {
        const FRAME: u64 = 16;
        for _ in 0..=milliseconds / FRAME {
            self.cx.run_until_parked();
            self.cx.update_window(self.window.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
                window.draw(cx).clear(cx);
            })?;
            self.cx.advance_clock(Duration::from_millis(FRAME));
        }
        Ok(())
    }

    fn shot(&mut self, step: &str) -> Result<()> {
        self.shots += 1;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })?;
        let name = format!("{}-{:02}-{step}.png", self.name, self.shots);
        self.cx
            .capture_screenshot(self.window.into())?
            .save(self.output.join(name))?;
        Ok(())
    }
}
