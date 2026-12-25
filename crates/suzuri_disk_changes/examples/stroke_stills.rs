//! Draws what came into an open note from somewhere else, in a workspace without a window: while it
//! is written and while it is read, by day and by night, wide and narrow, and how it comes and goes.
//! And a formula that was changed on both sides, until one of the two is kept.
//! Give it a folder for the pictures. Everything in them is invented.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result};
use assets::Assets;
use editor::{Editor, MultiBufferOffset, SelectionEffects, scroll::Autoscroll};
use fs::{FakeFs, Fs};
use gpui::{
    AppContext as _, BorrowAppContext as _, Entity, HeadlessAppContext, Pixels, Size, WindowHandle,
    px, size,
};
use language::Language;
use markdown_live_preview::reading::ToggleReadingMode;
use project::{LocalProjectFlags, Project};
use settings::SettingsStore;
use theme::ActiveTheme as _;
use util::path;
use workspace::{AppState, MultiWorkspace, Workspace};

const NOTE: &str = r"# A kiln wall

Heat goes through the wall of a kiln, from the fire to the yard. The bricks conduct badly, which is the point of them.

## What is known

The inner face is held at 900 degrees, and the outer one is touched by the wind.

**Step 1, the wall alone.** What goes in on one side comes out on the other:

$$
q = \frac{\lambda}{e}\,(T_1 - T_2)
$$

**Step 3, both in a row.** The same heat goes through the wall and through the air beside it, so the two resistances add up:

$$
q = \frac{T_1 - T_0}{\dfrac{e}{\lambda} + \dfrac{1}{h}}
$$

**Step 4, how thick it has to be.** A hand can stay on the outside at 45 degrees.

- The fire is not to be felt through it.
- The bricks come in one size.

## What is left to do

Find the number of bricks, and what they weigh.

Ask whether the wall may lean on the shed.

Look up how the wind changes the last number.

Draw the temperatures from the inside to the outside, as one line with two bends.

Compare the wall with the one of last year.
";

const NEW: &str = r"**Step 2, the air outside.** The wind takes away the more, the warmer the face is:

$$
q = h\,(T_2 - T_0)
$$

";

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
    for (look, theme) in [("night", "Suzuri Dark"), ("day", "Suzuri Light")] {
        for width in [1320., 560.] {
            for is_read in [false, true] {
                let mode = if is_read { "read" } else { "written" };
                let name = format!("{mode}-{look}-{width}");
                if only.as_ref().is_some_and(|only| !name.contains(only)) {
                    continue;
                }
                let dimensions = size(px(width), px(860.));
                let stage = Stage::new(name.clone(), theme, dimensions, &output)?;
                stage.play(is_read, width > 1000.)?;
                let stage = Stage::new(name, theme, dimensions, &output)?;
                stage.play_two_versions(is_read)?;
            }
        }
    }
    Ok(())
}

struct Stage {
    name: String,
    cx: HeadlessAppContext,
    fs: Arc<FakeFs>,
    window: WindowHandle<MultiWorkspace>,
    workspace: Entity<Workspace>,
    output: PathBuf,
}

impl Stage {
    fn new(name: String, theme: &str, dimensions: Size<Pixels>, output: &Path) -> Result<Self> {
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
            <dyn Fs>::set_global(state.fs.clone(), cx);
            suzuri_disk_changes::init(cx);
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
        fs.set_next_mtime(SystemTime::now() - Duration::from_secs(24 * 60 * 60));
        executor.block_test(async {
            fs.insert_tree(path!("/course"), serde_json::json!({}))
                .await;
            fs.insert_file(path!("/course/A kiln wall.md"), NOTE.into())
                .await;
        });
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
            fs,
            window,
            workspace,
            output: output.to_path_buf(),
        };
        stage.wait(3000)?;
        Ok(stage)
    }

    fn play(mut self, is_read: bool, shows_all: bool) -> Result<()> {
        let note = self.open_note()?;
        if is_read {
            self.cx.update_window(self.window.into(), |_, window, cx| {
                window.dispatch_action(Box::new(ToggleReadingMode), cx)
            })?;
            self.wait(800)?;
        }
        self.put_cursor(&note, "A hand can stay", 14)?;
        if is_read {
            // What comes in is above the middle of the page then.
            self.cx.update_window(self.window.into(), |_, window, cx| {
                note.update(cx, |note, cx| {
                    let mut position = note.scroll_position(cx);
                    position.y += 9.;
                    note.set_scroll_position(position, window, cx);
                })
            })?;
            self.wait(200)?;
        }
        if shows_all {
            self.shot("1-before")?;
        }
        self.change_elsewhere(&NOTE.replace("**Step 3", &format!("{NEW}**Step 3")))?;
        if shows_all {
            self.wait(1)?;
            self.shot("2-comes")?;
            self.wait(250)?;
            self.shot("3-comes")?;
        }
        self.wait(1500)?;
        self.shot("4-there")?;
        if shows_all && !is_read {
            self.put_cursor(&note, "The wind takes", 4)?;
            self.wait(600)?;
            self.put_cursor(&note, "A hand can stay", 14)?;
            self.shot("5-goes")?;
            self.wait(500)?;
            self.shot("6-read")?;
        }
        Ok(())
    }

    fn play_two_versions(mut self, is_read: bool) -> Result<()> {
        const OLD: &str = r"q = \frac{\lambda}{e}\,(T_1 - T_2)";
        const OURS: &str = r"q = \frac{\lambda}{e}\,(T_1 - T_2) = 1200";
        const THEIRS: &str = r"q = \frac{\lambda}{e}\,(T_1 - T_2) = 1450";
        let note = self.open_note()?;
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                note.update(cx, |note, cx| {
                    let start = note.text(cx).find(OLD).context("not in the note")?;
                    let place = MultiBufferOffset(start)..MultiBufferOffset(start + OLD.len());
                    note.change_selections(Default::default(), window, cx, |selections| {
                        selections.select_ranges([place])
                    });
                    note.insert(OURS, window, cx);
                    anyhow::Ok(())
                })
            })??;
        self.change_elsewhere(&NOTE.replace(OLD, THEIRS))?;
        self.put_cursor(&note, "What goes in", 7)?;
        self.wait(4000)?;
        if is_read {
            self.cx.update_window(self.window.into(), |_, window, cx| {
                window.dispatch_action(Box::new(ToggleReadingMode), cx)
            })?;
            self.wait(800)?;
        }
        self.shot("7-asks")?;
        self.press(suzuri_disk_changes::Show)?;
        self.press(suzuri_disk_changes::Switch)?;
        self.shot("8-both")?;
        self.press(suzuri_disk_changes::Keep)?;
        self.shot("9-stays")
    }

    fn press(&mut self, action: impl gpui::Action) -> Result<()> {
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(action), cx)
        })?;
        self.wait(100)
    }

    /// Another computer wrote the note twenty minutes ago.
    fn change_elsewhere(&mut self, text: &str) -> Result<()> {
        let fs = self.fs.clone();
        fs.set_next_mtime(SystemTime::now() - Duration::from_secs(20 * 60 + 5));
        let executor = self.cx.foreground_executor().clone();
        executor.block_test(async {
            let note = Path::new(path!("/course/A kiln wall.md"));
            fs.write(note, text.as_bytes()).await
        })?;
        self.cx.run_until_parked();
        Ok(())
    }

    fn open_note(&mut self) -> Result<Entity<Editor>> {
        let workspace = self.workspace.clone();
        let opened = self.cx.update_window(self.window.into(), |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let path = PathBuf::from(path!("/course/A kiln wall.md"));
                workspace.open_abs_path(path, Default::default(), window, cx)
            })
        })?;
        let executor = self.cx.foreground_executor().clone();
        let note = executor.block_test(opened)?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            note.item_focus_handle(cx).focus(window, cx);
        })?;
        self.wait(400)?;
        note.downcast::<Editor>().context("not a note")
    }

    fn put_cursor(&mut self, note: &Entity<Editor>, words: &str, after: usize) -> Result<()> {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                note.update(cx, |note, cx| {
                    let at = note.text(cx).find(words).context("not in the note")?;
                    let at = MultiBufferOffset(at + after);
                    note.change_selections(
                        SelectionEffects::scroll(Autoscroll::fit()),
                        window,
                        cx,
                        |selections| selections.select_ranges([at..at]),
                    );
                    anyhow::Ok(())
                })
            })??;
        self.wait(100)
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
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })?;
        let name = format!("{}-{step}.png", self.name);
        self.cx
            .capture_screenshot(self.window.into())?
            .save(self.output.join(name))?;
        Ok(())
    }
}
