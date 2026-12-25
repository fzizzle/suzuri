//! Draws the line in a workspace without a window, on an invented course, and saves what a reader
//! would see step by step: by day, by night, and in a narrow window. Give it a folder for the
//! pictures.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use assets::Assets;
use fs::Fs as _;
use gpui::{
    AppContext as _, BorrowAppContext as _, HeadlessAppContext, Keystroke, Pixels, Size,
    WindowHandle, px, size,
};
use language::Language;
use markdown_live_preview::reading::ToggleReadingMode;
use project::{LocalProjectFlags, Project};
use settings::SettingsStore;
use theme::ActiveTheme as _;
use util::path;
use workspace::{AppState, MultiWorkspace, Workspace};

#[path = "../src/invented.rs"]
mod invented;

const OPEN: &str = r"# Exercise 4

## The wall of the kiln

The wall of the kiln has two layers. The inner one is of brick, the outer one of wool, and the heat goes through both of them on its way to the hall.

**a.** Write the flux through the brick.

$$q = \frac{T_1 - T_m}{e_1 / \lambda_1}$$

The same flux goes through the wool, because nothing is stored between them.

**b.** Eliminate the temperature $T_m$ between the layers.

$$q = \frac{T_1 - T_2}{\frac{e_1}{\lambda_1} + \frac{e_2}{\lambda_2}}$$

The layers add up like two resistances in a row, so that the wool, whose $\lambda$ is small, takes nearly all of the difference.

**c.** How thick has the wool to be, so that nobody is burnt who touches it?

The temperature outside is given, and with it the flux to the hall. From there one goes backwards through the wall until the wool is thick enough.
";

/// How often one has to press Down to get into the second formula.
const FORMULA_ROW: usize = 15;

fn main() -> Result<()> {
    zlog::init();
    let output: PathBuf = std::env::args_os()
        .nth(1)
        .context("give a folder for the pictures")?
        .into();
    // One of them, so that they can be drawn side by side.
    let only = std::env::args().nth(2);
    std::fs::create_dir_all(&output)?;
    let data = tempfile::tempdir_in(&output)?;
    paths::set_custom_data_dir(&data.path().to_string_lossy());
    let wide = size(px(1280.), px(800.));
    if only.as_deref() == Some("cost") {
        // The files that are no notes should cost next to nothing.
        for files in [0, 10_000] {
            println!("{files} files that are no notes");
            Stage::new("cost", "Suzuri Dark", wide, &output, 600, files)?.measure()?;
        }
        return Ok(());
    }
    for (name, theme, width) in [
        ("help-night", "Suzuri Dark", 1280.),
        ("help-day", "Suzuri Light", 1280.),
        ("help-700-night", "Suzuri Dark", 700.),
        ("help-700-day", "Suzuri Light", 700.),
    ] {
        if only
            .as_deref()
            .is_none_or(|only| only == name || only == "help")
        {
            let notes = invented::NOTES.len();
            let dimensions = size(px(width), px(800.));
            Stage::new(name, theme, dimensions, &output, notes, 0)?.play_help()?;
        }
    }
    for (name, theme, width) in [
        ("files-night", "Suzuri Dark", 1320.),
        ("files-day", "Suzuri Light", 1320.),
        ("files-narrow", "Suzuri Dark", 560.),
    ] {
        if only.as_ref().is_none_or(|only| only == name) {
            let notes = invented::NOTES.len();
            let dimensions = size(px(width), px(800.));
            Stage::new(name, theme, dimensions, &output, notes, 0)?.play_files()?;
        }
    }
    for (name, theme, dimensions) in [
        ("night", "Suzuri Dark", wide),
        ("day", "Suzuri Light", wide),
        ("writing", "Suzuri Dark", wide),
        ("narrow", "Suzuri Dark", size(px(560.), px(800.))),
    ] {
        if only.as_ref().is_some_and(|only| only != name) {
            continue;
        }
        Stage::new(name, theme, dimensions, &output, invented::NOTES.len(), 0)?.play()?;
    }
    Ok(())
}

struct Stage {
    name: &'static str,
    cx: HeadlessAppContext,
    window: WindowHandle<MultiWorkspace>,
    workspace: gpui::Entity<Workspace>,
    output: PathBuf,
    shots: usize,
}

impl Stage {
    fn new(
        name: &'static str,
        theme: &str,
        dimensions: Size<Pixels>,
        output: &Path,
        notes: usize,
        files: usize,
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
            suzuri_stand::init(cx);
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
            let notes = invented::large_course(notes, notes * 100 / 3);
            for (folder, name, text) in notes {
                let path = Path::new(path!("/course")).join(folder);
                fs.create_dir(&path).await?;
                fs.insert_file(path.join(format!("{name}.md")), text.into())
                    .await;
            }
            fs.insert_file(path!("/course/Heat/Exercise 4.md"), OPEN.into())
                .await;
            let mut folders = HashSet::new();
            for (folder, name) in invented::files()
                .into_iter()
                .chain(invented::many_files(files))
            {
                let path = Path::new(path!("/course")).join(folder);
                if folders.insert(path.clone()) {
                    fs.create_dir(&path).await?;
                }
                fs.insert_file(path.join(name), Vec::new()).await;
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
        // An empty window first.
        self.dispatch(suzuri_line::Open::default())?;
        self.wait(700)?;
        self.shot("empty")?;
        self.type_text("hoop stress")?;
        self.wait(700)?;
        self.shot("empty-found")?;
        self.press("escape")?;
        self.wait(600)?;

        self.open_note()?;
        if self.name == "writing" {
            // Into the formula of the second question.
            for _ in 0..FORMULA_ROW {
                self.press("down")?;
            }
        } else {
            self.dispatch(ToggleReadingMode)?;
        }
        self.wait(600)?;
        self.shot("page")?;
        self.dispatch(suzuri_line::Open::default())?;
        self.wait(100)?;
        self.shot("opening")?;
        self.wait(700)?;
        self.shot("open")?;
        self.type_text("ome")?;
        self.wait(400)?;
        self.shot("half-a-word")?;
        self.clear(3)?;
        self.type_text("wall")?;
        self.wait(700)?;
        self.shot("words")?;
        self.press("down")?;
        self.wait(500)?;
        self.shot("down")?;
        self.clear(4)?;
        self.type_text("PL^3/3EI")?;
        self.wait(700)?;
        self.shot("formula")?;
        self.clear(8)?;
        self.type_text("entropy ")?;
        self.wait(400)?;
        self.shot("not-there")?;
        self.clear(8)?;
        self.type_text("enlar")?;
        self.wait(500)?;
        self.shot("wish-begun")?;
        self.clear(5)?;
        self.type_text("larger")?;
        self.press("enter")?;
        self.wait(700)?;
        self.shot("wish-larger")?;
        self.press("escape")?;
        self.wait(700)?;
        self.shot("back")?;
        self.dispatch(suzuri_line::Open::default())?;
        self.wait(500)?;
        self.type_text("how stiff is the rod")?;
        self.wait(700)?;
        self.shot("question")?;
        self.press("enter")?;
        self.wait(100)?;
        self.shot("arriving")?;
        self.wait(700)?;
        self.shot("arrived")?;
        self.wait(2500)?;
        self.shot("light-gone")?;
        self.dispatch(suzuri_line::Open::default())?;
        self.wait(700)?;
        self.shot("way-back")?;
        Ok(())
    }

    /// The help list in the line, on dark and light pages and at 700 px.
    fn play_help(mut self) -> Result<()> {
        self.open_note()?;
        self.dispatch(ToggleReadingMode)?;
        self.wait(600)?;

        self.dispatch(suzuri_line::Open::default())?;
        self.wait(700)?;
        self.shot("empty-foot")?;

        self.type_text("?")?;
        self.wait(500)?;
        self.shot("open")?;

        for _ in 0..8 {
            self.press("down")?;
            self.wait(60)?;
        }
        self.wait(400)?;
        self.shot("down")?;

        self.type_text(" dark")?;
        self.wait(400)?;
        self.shot("narrow")?;

        self.press("escape")?;
        self.wait(700)?;

        // Writing view: reading-only entries stand quieter.
        self.dispatch(ToggleReadingMode)?;
        self.wait(400)?;
        self.dispatch(suzuri_line::Open::default())?;
        self.wait(700)?;
        self.type_text("?")?;
        self.wait(500)?;
        self.shot("writing")?;
        Ok(())
    }

    /// Files that are no notes, by their names.
    fn play_files(mut self) -> Result<()> {
        self.open_note()?;
        self.dispatch(ToggleReadingMode)?;
        self.wait(600)?;
        for (typed, step) in [
            ("weld", "note-and-files"),
            ("calorimeter", "only-files"),
            ("fin 40", "a-number"),
            ("heat/fin", "a-way"),
            ("fins:12", "a-line"),
            ("fin", "many-pages"),
        ] {
            self.dispatch(suzuri_line::Open::default())?;
            self.wait(500)?;
            self.type_text(typed)?;
            self.wait(900)?;
            self.shot(step)?;
            self.press("escape")?;
            self.wait(600)?;
        }
        self.dispatch(suzuri_line::Open::default())?;
        self.wait(500)?;
        self.type_text("how stiff is the rod")?;
        self.wait(700)?;
        self.press("ctrl-enter")?;
        self.wait(1200)?;
        self.shot("beside")?;
        Ok(())
    }

    fn open_note(&mut self) -> Result<()> {
        let workspace = self.workspace.clone();
        let opened = self.cx.update_window(self.window.into(), |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let path = PathBuf::from(path!("/course/Heat/Exercise 4.md"));
                workspace.open_abs_path(path, Default::default(), window, cx)
            })
        })?;
        let executor = self.cx.foreground_executor().clone();
        let note = executor.block_test(opened)?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            note.item_focus_handle(cx).focus(window, cx);
        })?;
        self.wait(400)
    }

    /// What a key costs the window: the key itself, and the picture after it. The search runs
    /// beside the window, and is measured by itself.
    fn measure(mut self) -> Result<()> {
        self.open_note()?;
        self.dispatch(suzuri_line::Open::default())?;
        self.wait(1500)?;
        let (mut keys, mut answers, mut pictures) = (Vec::new(), Vec::new(), Vec::new());
        for question in [
            "how stiff is the rod",
            "PL^3/3EI",
            "the wall of the turbine",
            "wider",
            "kiln",
            "sheet from",
        ] {
            for letter in question.chars() {
                let start = Instant::now();
                self.key(letter)?;
                keys.push(start.elapsed());
                let start = Instant::now();
                self.cx.run_until_parked();
                answers.push(start.elapsed());
                for _ in 0..3 {
                    let start = Instant::now();
                    self.cx.update_window(self.window.into(), |_, window, cx| {
                        window.simulate_next_frame(cx);
                        window.draw(cx).clear(cx);
                    })?;
                    pictures.push(start.elapsed());
                    self.cx.advance_clock(Duration::from_millis(16));
                }
            }
            self.clear(question.len())?;
        }
        for (name, mut times) in [("key", keys), ("answer", answers), ("picture", pictures)] {
            times.sort();
            let at = |share: usize| times[(times.len() - 1) * share / 100].as_secs_f32() * 1000.;
            println!(
                "{name}: half of them under {:.1} ms, 95 in 100 under {:.1} ms, at most {:.1} ms",
                at(50),
                at(95),
                at(100)
            );
        }
        Ok(())
    }

    fn dispatch(&mut self, action: impl gpui::Action) -> Result<()> {
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(action), cx)
        })?;
        self.cx.run_until_parked();
        Ok(())
    }

    fn press(&mut self, key: &'static str) -> Result<()> {
        let key = Keystroke::parse(key)?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_keystroke(key, cx);
        })?;
        self.wait(20)
    }

    fn key(&mut self, letter: char) -> Result<()> {
        let key = Keystroke {
            key: if letter == ' ' {
                "space".into()
            } else {
                letter.to_lowercase().to_string()
            },
            key_char: Some(letter.to_string()),
            ..Keystroke::default()
        };
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_keystroke(key, cx);
        })
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        for letter in text.chars() {
            self.key(letter)?;
            self.wait(20)?;
        }
        Ok(())
    }

    fn clear(&mut self, letters: usize) -> Result<()> {
        for _ in 0..letters {
            self.press("backspace")?;
        }
        Ok(())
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
