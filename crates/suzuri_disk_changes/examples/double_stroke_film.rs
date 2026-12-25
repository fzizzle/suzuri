//! Records a short film of the double stroke in a headless window, 60 frames per second,
//! driving the editor only through real keys and the simulated clock.
//! Usage: double_stroke_film FOLDER [night|day]
//! Everything in the note is invented.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result, bail};
use assets::Assets;
use editor::{Editor, MultiBufferOffset, SelectionEffects, scroll::Autoscroll};
use fs::{FakeFs, Fs};
use gpui::{
    AppContext as _, BorrowAppContext as _, Entity, HeadlessAppContext, Hsla, Keystroke, Pixels,
    Size, WindowHandle, px, size,
};
use language::Language;
use markdown_live_preview::reading::ToggleReadingMode;
use project::{LocalProjectFlags, Project};
use serde_json::json;
use settings::SettingsStore;
use theme::ActiveTheme as _;
use util::path;
use workspace::{AppState, MultiWorkspace, Workspace};

const FPS: u64 = 60;
const WINDOW_WIDTH: f32 = 1600.0;
const WINDOW_HEIGHT: f32 = 900.0;
const SCALE_FACTOR: f32 = 2.0;

struct Beat {
    seconds: f32,
    action: BeatAction,
    key: &'static str,
    words: &'static str,
}

enum BeatAction {
    Rest,
    OtherVersionArrives,
    Key(&'static str),
}

/// All times (seconds) and band captions in one place.
const SCENE: &[Beat] = &[
    // (a) Note at rest (~0.8 s here + ~1.25 s while the disk change settles = ~2.05 s).
    Beat {
        seconds: 0.8,
        action: BeatAction::Rest,
        key: "",
        words: "",
    },
    // (b) The other version arrives; the double stroke appears beside the formula (~1.25 s in)
    // and holds for ~2.55 s.
    Beat {
        seconds: 3.8,
        action: BeatAction::OtherVersionArrives,
        key: "",
        words: "",
    },
    // (c) Space opens both versions; hold long enough to read both.
    Beat {
        seconds: 4.0,
        action: BeatAction::Key("space"),
        key: "Space",
        words: "show both",
    },
    // (d) Tab lights the other version, then back, then the other again, unhurried.
    Beat {
        seconds: 2.5,
        action: BeatAction::Key("tab"),
        key: "Tab",
        words: "the other version",
    },
    Beat {
        seconds: 2.0,
        action: BeatAction::Key("tab"),
        key: "Tab",
        words: "back to yours",
    },
    Beat {
        seconds: 2.2,
        action: BeatAction::Key("tab"),
        key: "Tab",
        words: "the other version",
    },
    // (e) Enter keeps the lit version; the quiet line at the foot says so.
    Beat {
        seconds: 3.5,
        action: BeatAction::Key("enter"),
        key: "Enter",
        words: "keep this one",
    },
    // (f) Leave reading view, then Undo so the double stroke returns, then rest.
    Beat {
        seconds: 2.0,
        action: BeatAction::Key("ctrl-e"),
        key: "Ctrl+E",
        words: "leave reading view",
    },
    Beat {
        seconds: 3.2,
        action: BeatAction::Key("ctrl-z"),
        key: "Ctrl+Z",
        words: "undo",
    },
    Beat {
        seconds: 2.5,
        action: BeatAction::Rest,
        key: "",
        words: "",
    },
];

const NOTE: &str = r"# A kiln wall

Heat goes through the wall of a kiln, from the fire to the yard. The bricks conduct badly, which is the point of them.

## What is known

The inner face is held at 900 degrees, and the outer one is touched by the wind.

**Step 1, the wall alone.** What goes in on one side comes out on the other:

$$
q = \frac{\lambda}{e}\,(T_1 - T_2)
$$

**Step 2, both in a row.** The same heat goes through the wall and through the air beside it, so the two resistances add up:

$$
q = \frac{T_1 - T_0}{\dfrac{e}{\lambda} + \dfrac{1}{h}}
$$

**Step 3, how thick it has to be.** A hand can stay on the outside at 45 degrees.

- The fire is not to be felt through it.
- The bricks come in one size.

## What is left to do

Find the number of bricks, and what they weigh.

Ask whether the wall may lean on the shed.

Look up how the wind changes the last number.

Draw the temperatures from the inside to the outside, as one line with two bends.

Compare the wall with the one of last year.
";

const OLD: &str = r"q = \frac{\lambda}{e}\,(T_1 - T_2)";
const OURS: &str = r"q = \frac{\lambda}{e}\,(T_1 - T_2) = 1200";
const THEIRS: &str = r"\frac{Q}{S} = \frac{\lambda}{e}\,(T_1 - T_2) = 1450";

fn main() -> Result<()> {
    zlog::init();
    let output: PathBuf = std::env::args_os()
        .nth(1)
        .context("usage: double_stroke_film FOLDER [night|day]")?
        .into();
    let look = std::env::args().nth(2).unwrap_or_else(|| "night".into());
    let theme = match look.as_str() {
        "night" => "Suzuri Dark",
        "day" => "Suzuri Light",
        other => bail!("expected 'night' or 'day', got '{other}'"),
    };
    std::fs::create_dir_all(&output)?;
    let data = tempfile::tempdir_in(&output)?;
    paths::set_custom_data_dir(&data.path().to_string_lossy());
    let dimensions = size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT));
    Stage::new(look, theme, dimensions, &output)?.record()
}

struct Segment {
    file: String,
    start_frame: u64,
    frames: u64,
}

struct Stage {
    look: String,
    cx: HeadlessAppContext,
    fs: Arc<FakeFs>,
    window: WindowHandle<MultiWorkspace>,
    workspace: Entity<Workspace>,
    output: PathBuf,
    colors: ThemePalette,
    scale_factor: f32,
}

struct ThemePalette {
    paper: [u8; 3],
    ink: [u8; 3],
    muted: [u8; 3],
    hairline: [u8; 3],
}

fn hsla_to_rgb(color: Hsla) -> [u8; 3] {
    let rgb = color.to_rgb();
    [
        (rgb.r * 255.0).round().clamp(0.0, 255.0) as u8,
        (rgb.g * 255.0).round().clamp(0.0, 255.0) as u8,
        (rgb.b * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn frame_elapsed(frame: u64) -> Duration {
    Duration::from_nanos((frame as u128 * 1_000_000_000 / FPS as u128) as u64)
}

impl Stage {
    fn new(look: String, theme: &str, dimensions: Size<Pixels>, output: &Path) -> Result<Self> {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_platform::bench_text_system(),
            Arc::new(Assets),
            gpui_platform::current_headless_renderer,
        );
        let (state, project, colors) = cx.update(|cx| {
            let state = AppState::test(cx);
            cx.set_global(db::AppDatabase::test_new());
            AppState::set_global(state.clone(), cx);
            cx.update_global::<SettingsStore, _>(|store, cx| {
                let settings = r#"{
                    "theme": "THEME",
                    "autosave": "off",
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
            let theme_colors = cx.theme().colors();
            let colors = ThemePalette {
                paper: hsla_to_rgb(theme_colors.editor_background),
                ink: hsla_to_rgb(theme_colors.editor_foreground),
                muted: hsla_to_rgb(theme_colors.text_muted),
                hairline: hsla_to_rgb(theme_colors.border_variant),
            };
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
            anyhow::Ok((state, project, colors))
        })?;
        let executor = cx.foreground_executor().clone();
        let fs = state.fs.as_fake();
        fs.set_next_mtime(SystemTime::now() - Duration::from_secs(24 * 60 * 60));
        executor.block_test(async {
            fs.insert_tree(path!("/course"), json!({})).await;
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
        let current_scale =
            cx.update_window(window.into(), |_, window, _| window.scale_factor())?;
        if (current_scale - SCALE_FACTOR).abs() > 0.01 {
            cx.simulate_window_scale_factor_change(window.into(), SCALE_FACTOR);
        }
        let scale_factor = cx.update_window(window.into(), |_, window, _| window.scale_factor())?;
        let workspace = window.read_with(&cx, |root, _| root.workspace().clone())?;
        let mut stage = Self {
            look,
            cx,
            fs,
            window,
            workspace,
            output: output.to_path_buf(),
            colors,
            scale_factor,
        };
        stage.settle(3000)?;
        Ok(stage)
    }

    fn record(mut self) -> Result<()> {
        let frames_dir = self.output.join("frames");
        if frames_dir.exists() {
            std::fs::remove_dir_all(&frames_dir)?;
        }
        std::fs::create_dir_all(&frames_dir)?;

        let note = self.open_note()?;
        self.edit_local_formula(&note)?;
        self.put_cursor(&note, "What goes in", 7)?;
        self.settle(300)?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(ToggleReadingMode), cx)
        })?;
        self.settle(800)?;

        let mut segments: Vec<Segment> = Vec::new();
        let mut captions: Vec<serde_json::Value> = Vec::new();
        let mut events: Vec<serde_json::Value> = Vec::new();
        let mut last_image: Option<Vec<u8>> = None;
        let mut image_size: Option<(u32, u32)> = None;
        let mut frame: u64 = 0;

        for beat in SCENE {
            let beat_frames = (beat.seconds * FPS as f32).round() as u64;
            let start_frame = frame;
            match beat.action {
                BeatAction::Rest => {
                    events.push(json!({
                        "frame": start_frame,
                        "seconds": start_frame as f64 / FPS as f64,
                        "name": "rest",
                    }));
                }
                BeatAction::OtherVersionArrives => {
                    self.change_elsewhere(&NOTE.replace(OLD, THEIRS))?;
                    println!(
                        "[frame {start_frame:04}, {:.2}s] other version written on disk",
                        start_frame as f64 / FPS as f64
                    );
                    events.push(json!({
                        "frame": start_frame,
                        "seconds": start_frame as f64 / FPS as f64,
                        "name": "other version arrives",
                    }));
                }
                BeatAction::Key(spec) => {
                    let handled = self.press_key(spec)?;
                    println!(
                        "[frame {start_frame:04}, {:.2}s] key {:?} -> handled={handled}",
                        start_frame as f64 / FPS as f64,
                        spec
                    );
                    events.push(json!({
                        "frame": start_frame,
                        "seconds": start_frame as f64 / FPS as f64,
                        "name": beat.key,
                        "spec": spec,
                        "handled": handled,
                    }));
                }
            }
            if !beat.key.is_empty() || !beat.words.is_empty() {
                captions.push(json!({
                    "start_frame": start_frame,
                    "end_frame": start_frame + beat_frames,
                    "key": beat.key,
                    "words": beat.words,
                }));
            }

            for _ in 0..beat_frames {
                self.cx.run_until_parked();
                self.cx.update_window(self.window.into(), |_, window, cx| {
                    window.simulate_next_frame(cx);
                    window.refresh();
                    window.draw(cx).clear(cx);
                })?;
                self.cx.run_until_parked();
                let image = self.cx.capture_screenshot(self.window.into())?;
                if image_size.is_none() {
                    image_size = Some(image.dimensions());
                }
                let is_same = last_image.as_deref() == Some(image.as_raw().as_slice());
                if is_same {
                    if let Some(last) = segments.last_mut() {
                        last.frames += 1;
                    }
                } else {
                    let index = segments.len() + 1;
                    let rel_file = format!("frames/f{index:05}.png");
                    image.save(self.output.join(&rel_file))?;
                    last_image = Some(image.into_raw());
                    segments.push(Segment {
                        file: rel_file,
                        start_frame: frame,
                        frames: 1,
                    });
                }
                let step = frame_elapsed(frame + 1) - frame_elapsed(frame);
                self.cx.advance_clock(step);
                frame += 1;
            }
        }

        let (width, height) = image_size.context("no frames recorded")?;
        let manifest = json!({
            "fps": FPS,
            "look": self.look,
            "width": width,
            "height": height,
            "scale_factor": self.scale_factor,
            "total_frames": frame,
            "duration_seconds": frame as f64 / FPS as f64,
            "unique_frames": segments.len(),
            "paper_rgb": self.colors.paper,
            "ink_rgb": self.colors.ink,
            "muted_rgb": self.colors.muted,
            "hairline_rgb": self.colors.hairline,
            "segments": segments.iter().map(|segment| json!({
                "file": segment.file,
                "start_frame": segment.start_frame,
                "frames": segment.frames,
            })).collect::<Vec<_>>(),
            "captions": captions,
            "events": events,
        });
        std::fs::write(
            self.output.join("manifest.json"),
            serde_json::to_string_pretty(&manifest)?,
        )?;
        println!(
            "recorded {} frames ({:.2}s), {} unique PNGs, {}x{} (scale {:.1}) into {}",
            frame,
            frame as f64 / FPS as f64,
            segments.len(),
            width,
            height,
            self.scale_factor,
            self.output.display(),
        );
        Ok(())
    }

    fn edit_local_formula(&mut self, note: &Entity<Editor>) -> Result<()> {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                note.update(cx, |note, cx| {
                    let start = note.text(cx).find(OLD).context("formula not in note")?;
                    let place = MultiBufferOffset(start)..MultiBufferOffset(start + OLD.len());
                    note.change_selections(Default::default(), window, cx, |selections| {
                        selections.select_ranges([place])
                    });
                    note.insert(OURS, window, cx);
                    anyhow::Ok(())
                })
            })??;
        self.cx.run_until_parked();
        Ok(())
    }

    fn press_key(&mut self, spec: &str) -> Result<bool> {
        let handled = self
            .cx
            .update_window(self.window.into(), |_, window, cx| {
                let os = cx.platform_info().os;
                let keystroke = Keystroke::parse_with_os(spec, os)
                    .with_context(|| format!("invalid keystroke {spec:?}"))?;
                anyhow::Ok(window.dispatch_keystroke(keystroke, cx))
            })??;
        self.cx.run_until_parked();
        Ok(handled)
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
        self.settle(400)?;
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
        self.settle(100)
    }

    fn settle(&mut self, milliseconds: u64) -> Result<()> {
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
}
