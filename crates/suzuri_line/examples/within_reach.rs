//! Holds Space at lines of a note, in a workspace without a window, and draws what comes beside
//! them: the question, the formula in the formula book and the exercise on its sheet, by day, by
//! night and in a narrow window, and one hold frame by frame. Give it a folder for the pictures, and
//! the name of one part to draw only that. Everything in them is invented.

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
    AppContext as _, BorrowAppContext as _, Entity, HeadlessAppContext, InputEvent as _,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseMoveEvent, Pixels, Size, WindowHandle,
    point, px, size,
};
use language::Language;
use markdown_live_preview::{formulas_on_page, reading::ToggleReadingMode, text_on_page};
use multi_buffer::{MultiBufferOffset, ToOffset as _};
use project::{LocalProjectFlags, Project};
use settings::SettingsStore;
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
const LONG_LINES: [(&str, &str); 3] = [
    ("stones", "$$m c"),
    ("in-callout", "So nothing was forgotten."),
    ("formula-in-callout", "$$[m c"),
];
const STEP_LINES: [(&str, &str); 1] = [("cut", "$$\nq = a + b = 1000")];
/// When each of these keys goes down in the film, and up again if it is Space.
const FILM: [(u64, &str); 4] = [(0, "space"), (1000, "tab"), (2000, "tab"), (3000, "space")];
const FRAME: u64 = 16;

/// The names that the note has for signs of a line come before what is from elsewhere.
fn names_before(line: &str) -> usize {
    match line {
        _ if line == LINES[0].1 => 4,
        _ if line == STEP_LINES[0].1 => 2,
        _ => 0,
    }
}

/// Which note is open.
#[derive(Clone, Copy, PartialEq)]
enum Note {
    Exercise,
    Long,
    /// Set like a page of a book.
    Steps,
}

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
    let narrow = size(px(560.), px(800.));
    for (name, theme, dimensions, note) in [
        ("night", "Suzuri Dark", wide, Note::Exercise),
        ("day", "Suzuri Light", wide, Note::Exercise),
        ("narrow", "Suzuri Dark", narrow, Note::Exercise),
        ("long", "Suzuri Dark", wide, Note::Long),
        ("long-day", "Suzuri Light", wide, Note::Long),
        ("long-narrow", "Suzuri Dark", narrow, Note::Long),
        (
            "steps",
            "Suzuri Dark",
            size(px(1320.), px(800.)),
            Note::Steps,
        ),
    ] {
        if only.as_ref().is_some_and(|only| only != name) {
            continue;
        }
        let mut stage = Stage::new(name, theme, dimensions, note, &output)?;
        let lines = match note {
            Note::Exercise => LINES.as_slice(),
            Note::Long => &LONG_LINES,
            Note::Steps => &STEP_LINES,
        };
        for (line, begins) in lines {
            stage.play(line, begins)?;
        }
    }
    for (name, theme, dimensions, note, begins) in [
        ("film", "Suzuri Dark", wide, Note::Exercise, LINES[0].1),
        (
            "film-words",
            "Suzuri Light",
            wide,
            Note::Exercise,
            LINES[1].1,
        ),
        (
            "film-narrow",
            "Suzuri Dark",
            narrow,
            Note::Exercise,
            LINES[0].1,
        ),
        (
            "film-callout",
            "Suzuri Dark",
            wide,
            Note::Long,
            LONG_LINES[2].1,
        ),
    ] {
        if only.as_ref().is_some_and(|only| only != name) {
            continue;
        }
        Stage::new(name, theme, dimensions, note, &output)?.film(begins)?;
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
    text: &'static str,
    pointings: usize,
}

impl Stage {
    fn new(
        name: &'static str,
        theme: &str,
        dimensions: Size<Pixels>,
        note: Note,
        output: &Path,
    ) -> Result<Self> {
        let (text, study) = match note {
            Note::Exercise => (invented::NOTE, invented::NOTE_STUDY),
            Note::Long => (invented::LONG_NOTE, "{}"),
            Note::Steps => (invented::STEPS, invented::STEPS_STUDY),
        };
        let (book, book_study) = match note {
            Note::Steps => (invented::PIPES, invented::PIPES_STUDY),
            Note::Exercise | Note::Long => (invented::BOOK, invented::BOOK_STUDY),
        };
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
                // The steps have room beside their reasons only in a wide one.
                let column = if note == Note::Steps { "40" } else { "30" };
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
                        "reading": { "font_family": "Crimson", "font_size": 21, "column_width": COLUMN }
                    }
                }"#;
                let settings = settings.replace("THEME", theme);
                store
                    .set_user_settings(&settings.replace("COLUMN", column), cx)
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
            suzuri_study::init(cx);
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
                ("Note.md", text.as_bytes().to_vec()),
                ("Note.study", study.as_bytes().to_vec()),
                ("Formula Book.md", book.as_bytes().to_vec()),
                ("Formula Book.study", book_study.as_bytes().to_vec()),
                ("Kilns.pdf", invented::sheet()),
                ("Sauna.pdf", invented::long_sheet()),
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
            text,
            pointings: 0,
        };
        stage.wait(3000)?;
        stage.open_note()?;
        Ok(stage)
    }

    /// Rests with the pointer on a line until its things are ready.
    fn rest_at(&mut self, begins: &str) -> Result<()> {
        let offset = self.text.find(begins).context("the note has this line")?;
        let note = self.note()?;
        let at = |snapshot: &multi_buffer::MultiBufferSnapshot, offset| {
            snapshot.anchor_after(MultiBufferOffset(offset))
        };
        self.cx.update(|cx| {
            note.update(cx, |note, cx| {
                let snapshot = note.buffer().read(cx).snapshot(cx);
                note.scroll_text_to_window_y(at(&snapshot, offset), px(330.), cx);
            })
        });
        self.wait(300)?;
        let bounds = self.cx.update(|cx| {
            let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
            let formulas = formulas_on_page(&note, cx);
            let formula = formulas.iter().find(|formula| {
                let range = &formula.range;
                (range.start.to_offset(&snapshot).0..range.end.to_offset(&snapshot).0)
                    .contains(&offset)
            });
            formula.map(|formula| formula.picture).or_else(|| {
                let range = at(&snapshot, offset)..at(&snapshot, offset + begins.len());
                Some(text_on_page(&note, &range, cx).first()?.words.bounds)
            })
        });
        self.pointings += 1;
        let middle = bounds.context("the line is in sight")?.center();
        let position = middle + point(px(self.pointings as f32), px(0.));
        let event = MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::none(),
        };
        self.send(event.to_platform_input())?;
        self.wait(1000)
    }

    fn play(&mut self, line: &str, begins: &str) -> Result<()> {
        self.rest_at(begins)?;
        let before = self.picture()?;
        self.key("space", true)?;
        self.wait(1000)?;
        for _ in 0..names_before(begins) {
            self.key("tab", true)?;
            self.key("tab", false)?;
            self.wait(700)?;
        }
        for name in ["first", "second", "third"] {
            self.shot(&format!("{line}-{name}"))?;
            if line == "stones" && name == "second" {
                for direction in ["down", "down", "down"] {
                    self.key(direction, true)?;
                    self.key(direction, false)?;
                }
                self.wait(400)?;
                self.shot(&format!("{line}-{name}-down"))?;
            }
            self.key("tab", true)?;
            self.key("tab", false)?;
            self.wait(700)?;
        }
        self.key("space", false)?;
        self.wait(1000)?;
        let after = self.picture()?;
        let differ = before
            .pixels()
            .zip(after.pixels())
            .filter(|(before, after)| before != after)
            .count();
        println!("{} {line}: {differ} pixels differ after it", self.name);
        Ok(())
    }

    /// Every frame of one hold in which something moves.
    fn film(&mut self, begins: &str) -> Result<()> {
        self.rest_at(begins)?;
        let folder = self.output.join(self.name);
        std::fs::create_dir_all(&folder)?;
        // Behind names it begins with the last one of those.
        let mut keys = FILM;
        let mut is_down = false;
        if let Some(names) = names_before(begins).checked_sub(1) {
            keys[0].1 = "tab";
            is_down = true;
            self.key("space", true)?;
            self.wait(1000)?;
            for _ in 0..names {
                self.key("tab", true)?;
                self.key("tab", false)?;
                self.wait(700)?;
            }
        }
        let mut keys = keys.into_iter().peekable();
        let mut pressed = 0;
        for frame in 0..=(4000 / FRAME) {
            let now = frame * FRAME;
            if let Some((_, key)) = keys.next_if(|(when, _)| *when <= now) {
                pressed = now;
                if key == "space" {
                    is_down = !is_down;
                    self.key(key, is_down)?;
                } else {
                    self.key(key, true)?;
                    self.key(key, false)?;
                }
            }
            let picture = self.picture()?;
            if now - pressed < 600 {
                picture.save(folder.join(format!("{now:05}.png")))?;
            }
            self.cx.advance_clock(Duration::from_millis(FRAME));
        }
        Ok(())
    }

    fn key(&mut self, key: &'static str, is_down: bool) -> Result<()> {
        let keystroke = Keystroke::parse(key)?;
        self.send(if is_down {
            KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            }
            .to_platform_input()
        } else {
            KeyUpEvent { keystroke }.to_platform_input()
        })
    }

    fn send(&mut self, event: gpui::PlatformInput) -> Result<()> {
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_event(event, cx);
        })?;
        self.cx.run_until_parked();
        Ok(())
    }

    fn note(&mut self) -> Result<Entity<Editor>> {
        let workspace = self.workspace.clone();
        let note = self
            .cx
            .update(|cx| workspace.read(cx).active_item_as::<Editor>(cx));
        note.context("a note is open")
    }

    fn open_note(&mut self) -> Result<()> {
        let workspace = self.workspace.clone();
        let opened = self.cx.update_window(self.window.into(), |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let path = PathBuf::from(path!("/course/Heat/Note.md"));
                workspace.open_abs_path(path, Default::default(), window, cx)
            })
        })?;
        let executor = self.cx.foreground_executor().clone();
        let note = executor.block_test(opened)?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            note.item_focus_handle(cx).focus(window, cx);
        })?;
        self.wait(400)?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(ToggleReadingMode), cx)
        })?;
        self.wait(1500)
    }

    fn wait(&mut self, milliseconds: u64) -> Result<()> {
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

    fn picture(&mut self) -> Result<image::RgbaImage> {
        self.cx.run_until_parked();
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })?;
        self.cx.capture_screenshot(self.window.into())
    }

    fn shot(&mut self, step: &str) -> Result<()> {
        self.shots += 1;
        let name = format!("{}-{:02}-{step}.png", self.name, self.shots);
        self.picture()?.save(self.output.join(name))?;
        Ok(())
    }
}
