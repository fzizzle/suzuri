//! Draw the real Good Night action in a headless workspace backed by an invented note.
//! Give the program an output directory. It saves dusk and morning with and without a sheet.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result};
use assets::Assets;
use editor::{Editor, SelectionEffects};
use gpui::{
    AppContext as _, BorrowAppContext as _, Focusable as _, HeadlessAppContext, KeyUpEvent,
    Keystroke, Pixels, PlatformInput, Size, WindowHandle, px, size,
};
use language::{Language, Point};
use markdown_live_preview::{ToggleSheet, reading::ToggleReadingMode};
use project::{LocalProjectFlags, Project};
use serde_json::json;
use settings::SettingsStore;
use suzuri_evening::GoodNight;
use theme::ActiveTheme as _;
use util::path;
use workspace::{AppState, CloseActiveItem, MultiWorkspace, Workspace};

const NOTE: &str = r"# A pendulum

A small angle is measured from the vertical.

### One swing

At the turning point the velocity is zero.

$$
\begin{aligned}
\theta(t) &= a\cos(\omega t) \\
\dot\theta(t) &= -a\omega\sin(\omega t) \\
\ddot\theta(t) &= -a\omega^2\cos(\omega t) \\
&= -\omega^2\theta(t)
\end{aligned}
$$

The sign of the acceleration is opposite to the displacement.

### One more reading

Now lower the length and measure the period again.
";
const FULL_PAGE: &str = "# The second measurement

Clamp the support to the edge of the bench before setting the pendulum in motion.

Start the stopwatch after the first swing.

At a small angle the motion repeats at regular intervals. Count ten complete swings, beginning at the mark nearest the window. Repeat the count from the far mark and compare the two times before moving the support again. Keep the report with the measurements so the next reading starts in the same place.

- Measure the length from the pivot to the centre.
- Set the pointer level with the mark on the stand.
- Count the swings aloud to check the stopwatch.

The second set of readings goes in the same table.
";
const CALLOUT_PAGE: &str = "# Bench notes

The first reading is only a check.

> [!tip] Before the next measurement
> The cord should hang free of the stand.
>
> Mark the resting point with a pencil.
>
> Keep the clamp tight for the next measurement.

The second set of readings goes in the same table.

Start the stopwatch after the first swing.
";
const NOTE_PATH: &str = path!("/notes/Pendulum.md");
const WORDS: &str = "Check the sign at the turning point.";
const NARROW_WORDS: &str = "Check the sign at the turning point, then count the swings from the window again and compare the readings.";

enum At {
    Sheet(u32),
    Line { row: u32, column: u32 },
}

struct Sample {
    name: &'static str,
    theme: &'static str,
    size: Size<Pixels>,
    note: &'static str,
    words: &'static str,
    at: At,
}

fn main() -> Result<()> {
    zlog::init();
    let output: PathBuf = std::env::args_os()
        .nth(1)
        .context("give an output directory")?
        .into();
    std::fs::create_dir_all(&output)?;
    let data = tempfile::tempdir_in(&output)?;
    paths::set_custom_data_dir(&data.path().to_string_lossy());

    let wide = size(px(1050.), px(680.));
    let dark = "Suzuri Dark";
    for sample in [
        Sample {
            name: "night",
            theme: dark,
            size: wide,
            note: NOTE,
            words: WORDS,
            at: At::Sheet(6),
        },
        Sample {
            name: "day",
            theme: "Suzuri Light",
            size: wide,
            note: NOTE,
            words: WORDS,
            at: At::Sheet(13),
        },
        Sample {
            name: "narrow",
            theme: dark,
            size: size(px(470.), px(670.)),
            note: NOTE,
            words: NARROW_WORDS,
            at: At::Sheet(11),
        },
        Sample {
            name: "paragraph",
            theme: dark,
            size: wide,
            note: FULL_PAGE,
            words: "Check the two times against each other before repeating the measurement.",
            at: At::Line {
                row: 6,
                column: 130,
            },
        },
        Sample {
            name: "quiet",
            theme: "Suzuri Light",
            size: wide,
            note: FULL_PAGE,
            words: "",
            at: At::Line { row: 4, column: 8 },
        },
        Sample {
            name: "list",
            theme: dark,
            size: wide,
            note: FULL_PAGE,
            words: "See whether the pointer shifts.",
            at: At::Line { row: 9, column: 9 },
        },
        Sample {
            name: "callout",
            theme: dark,
            size: wide,
            note: CALLOUT_PAGE,
            words: "Find a sharper pencil.",
            at: At::Line { row: 7, column: 9 },
        },
        Sample {
            name: "callout-day",
            theme: "Suzuri Light",
            size: wide,
            note: CALLOUT_PAGE,
            words: "Find a sharper pencil.",
            at: At::Line { row: 7, column: 9 },
        },
    ] {
        row(sample, &output)?;
    }
    Ok(())
}

fn row(sample: Sample, output: &Path) -> Result<()> {
    let Sample {
        name,
        theme,
        size,
        note: source,
        words,
        at,
    } = sample;
    let mut cx = HeadlessAppContext::with_platform(
        gpui_platform::bench_text_system(),
        Arc::new(Assets),
        gpui_platform::current_headless_renderer,
    );
    let (state, project) = cx.update(|cx| {
        let state = AppState::test(cx);
        cx.set_global(db::AppDatabase::test_new());
        AppState::set_global(state.clone(), cx);
        let settings = json!({
            "theme": theme,
            "scrollbar": { "show": "never" },
            "gutter": { "line_numbers": false, "folds": false },
            "markdown_live_preview": {
                "reading": { "font_family": "Crimson", "font_size": 22, "column_width": 31 }
            }
        });
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.set_user_settings(&settings.to_string(), cx).result()
        })?;
        theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
        Assets.load_fonts(cx)?;
        menu::init();
        zed_actions::init();
        command_palette_hooks::init(cx);
        editor::init(cx);
        Project::init(&state.client, cx);
        markdown_live_preview::init(cx);
        suzuri_evening::init(cx);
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
    executor.block_test(
        state
            .fs
            .as_fake()
            .insert_tree(path!("/notes"), json!({ "Pendulum.md": source })),
    );
    let window = cx.open_window(size, |window, cx| {
        window.activate_window();
        let workspace = cx.new(|cx| Workspace::new(None, project, state, window, cx));
        cx.new(|cx| MultiWorkspace::new(workspace, window, cx))
    })?;
    let workspace = window.read_with(&cx, |root, _| root.workspace().clone())?;
    let opened = cx.update_window(window.into(), |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_abs_path(PathBuf::from(NOTE_PATH), Default::default(), window, cx)
        })
    })?;
    let note = executor
        .block_test(opened)?
        .downcast::<Editor>()
        .context("open an editor")?;
    let select = |at, through, cx: &mut HeadlessAppContext| -> Result<()> {
        cx.update_window(window.into(), |_, window, cx| {
            note.update(cx, |note, cx| {
                note.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                    selections.select_ranges([at..through]);
                });
                note.focus_handle(cx).focus(window, cx);
            });
        })?;
        Ok(())
    };
    if let At::Sheet(row) = at {
        let start = Point::new(row, 2);
        select(start, start, &mut cx)?;
    }
    draw(window, &mut cx)?;
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_action(Box::new(ToggleReadingMode), cx)
    })?;
    draw(window, &mut cx)?;
    if matches!(at, At::Sheet(_)) {
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(ToggleSheet), cx)
        })?;
    }

    let shot = |number, cx: &mut HeadlessAppContext| -> Result<()> {
        draw(window, cx)?;
        cx.update(|cx| {
            anyhow::ensure!(
                cx.theme().name.as_str() == theme,
                "expected the {theme} theme"
            );
            anyhow::Ok(())
        })?;
        cx.capture_screenshot(window.into())?
            .save(output.join(format!("{name}-{number}.png")))?;
        Ok(())
    };
    shot(1, &mut cx)?;
    if let At::Line { row, column } = at {
        let start = Point::new(row, column);
        select(start, Point::new(row, column + 1), &mut cx)?;
        draw(window, &mut cx)?;
    }
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_action(Box::new(GoodNight), cx)
    })?;
    if let At::Line { row, column } = at {
        let point = Point::new(row, column);
        cx.update_window(window.into(), |_, window, cx| {
            note.update(cx, |note, cx| {
                note.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                    selections.select_ranges([point..point]);
                });
            });
        })?;
    }
    shot(2, &mut cx)?;
    cx.update_window(window.into(), |_, window, cx| -> Result<()> {
        for character in words.chars() {
            let key = if character == ' ' {
                "space".into()
            } else {
                character.to_string()
            };
            window.dispatch_keystroke(Keystroke::parse_with_os(&key, cx.platform_info().os)?, cx);
        }
        Ok(())
    })??;
    shot(3, &mut cx)?;
    cx.update_window(window.into(), |_, window, cx| -> Result<()> {
        window.dispatch_keystroke(Keystroke::parse("enter")?, cx);
        Ok(())
    })??;
    cx.advance_clock(Duration::from_millis(410));
    shot(4, &mut cx)?;
    cx.advance_clock(Duration::from_millis(480));
    shot(5, &mut cx)?;
    cx.advance_clock(Duration::from_millis(245));
    shot(6, &mut cx)?;
    cx.advance_clock(Duration::from_millis(245));
    shot(7, &mut cx)?;
    cx.advance_clock(Duration::from_millis(360));
    shot(8, &mut cx)?;
    cx.update_window(window.into(), |_, window, cx| -> Result<()> {
        let key = Keystroke::parse("x")?;
        window.dispatch_keystroke(key.clone(), cx);
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: key }), cx);
        Ok(())
    })??;
    cx.advance_clock(Duration::from_millis(250));
    shot(9, &mut cx)?;
    note.read_with(&cx, |note, cx| {
        anyhow::ensure!(note.text(cx) == source, "the note was edited");
        let (line, saved) = note.evening_place(cx);
        if let At::Line { row, .. } = at {
            let text = note.buffer().read(cx).snapshot(cx);
            let actual = line
                .and_then(|line| line.find(&text))
                .map(|point| point.row);
            anyhow::ensure!(
                actual == Some(row),
                "expected row {row} in {name}, found {actual:?}"
            );
        }
        anyhow::ensure!(
            saved.as_deref().unwrap_or_default() == words,
            "the words were not kept"
        );
        Ok(())
    })?;

    if name != "night" && !words.is_empty() {
        // Keep the real Good Night path for the first row. Give the other rows dates
        // that show the labels at different distances from today.
        cx.update_window(window.into(), |_, window, cx| {
            note.update(cx, |note, cx| {
                let mut work = note.note_work(cx);
                let days = if name == "day" {
                    1
                } else if name == "narrow" {
                    3
                } else {
                    40
                };
                work.worked_at = Some(SystemTime::now() - Duration::from_secs(days * 86_400));
                note.set_note_work(work, window, cx);
            });
        })?;
    }
    let close = cx.update_window(window.into(), |_, window, cx| {
        let pane = workspace.read(cx).active_pane().clone();
        pane.update(cx, |pane, cx| {
            pane.close_active_item(&CloseActiveItem::default(), window, cx)
        })
    })?;
    executor.block_test(close)?;
    drop(note);
    cx.run_until_parked();
    let opened = cx.update_window(window.into(), |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_abs_path(PathBuf::from(NOTE_PATH), Default::default(), window, cx)
        })
    })?;
    let reopened = executor
        .block_test(opened)?
        .downcast::<Editor>()
        .context("reopen the note")?;
    let covered = reopened.read_with(&cx, |note, _| markdown_live_preview::sheet_is_laid(note));
    anyhow::ensure!(
        covered == matches!(at, At::Sheet(_)),
        "the sheet did not keep its place in {name}"
    );

    let first = |cx: &mut HeadlessAppContext| -> Result<()> {
        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })?;
        cx.capture_screenshot(window.into())?
            .save(output.join(format!("{name}-morning-00.png")))?;
        Ok(())
    };
    first(&mut cx)?;
    for (index, millis) in [100, 100, 100, 100, 100, 100, 450, 1400, 360, 380]
        .into_iter()
        .enumerate()
    {
        cx.advance_clock(Duration::from_millis(millis));
        draw(window, &mut cx)?;
        cx.capture_screenshot(window.into())?
            .save(output.join(format!("{name}-morning-{:02}.png", index + 1)))?;
    }
    cx.update_window(window.into(), |_, window, cx| -> Result<()> {
        let key = Keystroke::parse("right")?;
        window.dispatch_keystroke(key.clone(), cx);
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: key }), cx);
        Ok(())
    })??;
    for (name_suffix, millis) in [("hand", 32), ("gone", 120)] {
        cx.advance_clock(Duration::from_millis(millis));
        draw(window, &mut cx)?;
        cx.capture_screenshot(window.into())?
            .save(output.join(format!("{name}-morning-{name_suffix}.png")))?;
    }
    Ok(())
}

fn draw(window: WindowHandle<MultiWorkspace>, cx: &mut HeadlessAppContext) -> Result<()> {
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })?;
        cx.advance_clock(Duration::from_millis(12));
    }
    Ok(())
}
