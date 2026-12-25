//! Draw the real Good Night action in a headless workspace backed by an invented note.
//! Give the program an output directory. It saves the same steps in Night, Day, and a narrow view.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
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
use workspace::{AppState, MultiWorkspace, Workspace};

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
const NOTE_PATH: &str = path!("/notes/Pendulum.md");
const WORDS: &str = "Check the sign at the turning point.";

fn main() -> Result<()> {
    zlog::init();
    let output: PathBuf = std::env::args_os()
        .nth(1)
        .context("give an output directory")?
        .into();
    std::fs::create_dir_all(&output)?;
    let data = tempfile::tempdir_in(&output)?;
    paths::set_custom_data_dir(&data.path().to_string_lossy());

    for (name, theme, dimensions, sheet_row) in [
        ("night", "Suzuri Dark", size(px(1050.), px(680.)), 6),
        ("day", "Suzuri Light", size(px(1050.), px(680.)), 13),
        ("narrow", "Suzuri Dark", size(px(470.), px(670.)), 11),
    ] {
        row(name, theme, dimensions, sheet_row, &output)?;
    }
    Ok(())
}

fn row(
    name: &str,
    theme: &str,
    dimensions: Size<Pixels>,
    sheet_row: u32,
    output: &Path,
) -> Result<()> {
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
            .insert_tree(path!("/notes"), json!({ "Pendulum.md": NOTE })),
    );
    let window = cx.open_window(dimensions, |window, cx| {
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
    cx.update_window(window.into(), |_, window, cx| {
        note.update(cx, |note, cx| {
            let at = Point::new(sheet_row, 2);
            note.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges([at..at]);
            });
            note.focus_handle(cx).focus(window, cx);
        });
    })?;
    draw(window, &mut cx)?;
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_action(Box::new(ToggleReadingMode), cx)
    })?;
    draw(window, &mut cx)?;
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_action(Box::new(ToggleSheet), cx)
    })?;

    let shot = |number, cx: &mut HeadlessAppContext| -> Result<()> {
        draw(window, cx)?;
        cx.update(|cx| {
            anyhow::ensure!(cx.theme().name.as_str() == theme, "expected the {theme} theme");
            anyhow::Ok(())
        })?;
        cx.capture_screenshot(window.into())?
            .save(output.join(format!("{name}-{number}.png")))?;
        Ok(())
    };
    shot(1, &mut cx)?;
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_action(Box::new(GoodNight), cx)
    })?;
    shot(2, &mut cx)?;
    cx.update_window(window.into(), |_, window, cx| -> Result<()> {
        for character in WORDS.chars() {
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
    cx.advance_clock(Duration::from_millis(800));
    shot(5, &mut cx)?;
    cx.advance_clock(Duration::from_millis(560));
    shot(6, &mut cx)?;
    cx.update_window(window.into(), |_, window, cx| -> Result<()> {
        let key = Keystroke::parse("x")?;
        window.dispatch_keystroke(key.clone(), cx);
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: key }), cx);
        Ok(())
    })??;
    cx.advance_clock(Duration::from_millis(250));
    shot(7, &mut cx)?;
    note.read_with(&cx, |note, cx| {
        anyhow::ensure!(note.text(cx) == NOTE, "the note was edited");
        anyhow::ensure!(
            note.evening_place(cx).1.as_deref() == Some(WORDS),
            "the words were not kept"
        );
        Ok(())
    })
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
