//! Shows one note in the live preview, in a window like the app's, so that its
//! look can be judged without building the app.
//!
//!     look <note> [--config <folder>] [--folder <folder>] [--centered]
//!
//! `--config` names a folder with `settings.json`, `keymap.json` and `themes/`,
//! each of which may be missing. `--folder` is the folder opened with the note
//! (by default the one it is in), where embeds and links are looked up. The
//! note is never saved on its own, and nothing is kept between two runs.
//! Run it from inside the checkout, which it reads the assets from.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, Result};
use assets::Assets;
use client::{Client, UserStore};
use gpui::{App, AppContext as _, BorrowAppContext as _};
use language::{Language, LanguageRegistry};
use project::Project;
use session::{AppSession, Session};
use settings::{
    AutosaveSetting, BaseKeymap, DEFAULT_KEYMAP_PATH, KeymapFile, KeymapFileLoadResult,
    SPECIFIC_OVERRIDES_KEYMAP_PATH, Settings as _, SettingsStore,
};
use theme::{ActiveTheme as _, GlobalTheme, ThemeRegistry};
use util::ResultExt as _;
use workspace::{AppState, OpenOptions, WorkspaceStore};

struct Arguments {
    note: PathBuf,
    folder: PathBuf,
    config: Option<PathBuf>,
    centered: bool,
}

fn main() -> Result<()> {
    zlog::init();
    zlog::init_output_stderr();

    let arguments = read_arguments()?;
    // The app's own settings and data are neither read nor written.
    let data = tempfile::tempdir()?;
    paths::set_custom_data_dir(&data.path().to_string_lossy());

    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx| {
            if let Err(error) = open(arguments, cx) {
                eprintln!("look: {error:#}");
                cx.quit();
            }
        });
    Ok(())
}

fn read_arguments() -> Result<Arguments> {
    let mut note = None;
    let mut folder = None;
    let mut config = None;
    let mut centered = false;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--config" {
            config = Some(arguments.next().context("--config needs a folder")?.into());
        } else if argument == "--folder" {
            folder = Some(arguments.next().context("--folder needs a folder")?);
        } else if argument == "--centered" {
            centered = true;
        } else {
            note = Some(PathBuf::from(argument));
        }
    }
    let note = note
        .context("usage: look <note> [--config <folder>] [--folder <folder>] [--centered]")?
        .canonicalize()
        .context("the note")?;
    let folder = match folder {
        Some(folder) => PathBuf::from(folder).canonicalize().context("--folder")?,
        None => note.parent().context("the note's folder")?.to_path_buf(),
    };
    Ok(Arguments {
        note,
        folder,
        config,
        centered,
    })
}

/// The part of the app's start (`crates/zed/src/main.rs`) that a note needs,
/// in the same order.
fn open(arguments: Arguments, cx: &mut App) -> Result<()> {
    let config = arguments.config.as_deref();

    menu::init();
    zed_actions::init();
    release_channel::init(semver::Version::new(0, 0, 0), cx);
    settings::init(cx);
    load_settings(config, cx)?;

    let fs = fs::RealFs::new(None, cx.background_executor().clone());
    <dyn fs::Fs>::set_global(fs.clone(), cx);
    let languages = Arc::new(LanguageRegistry::new(cx.background_executor().clone()));
    for (name, grammar) in [
        ("markdown", tree_sitter_md::LANGUAGE.into()),
        ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE.into()),
        ("python", tree_sitter_python::LANGUAGE.into()),
    ] {
        let language = Language::new(grammars::load_config(name), Some(grammar))
            .with_queries(grammars::load_queries(name))?;
        languages.add(Arc::new(language));
    }

    let managed_resources = AppState::create_managed_resources(fs.clone(), cx);
    // Its HTTP client is GPUI's default, which reaches nothing.
    let client = Client::production(cx);
    Client::set_global(client.clone(), cx);
    Project::init(&client, cx);
    client::init(&client, cx);
    let app_state = Arc::new(AppState {
        managed_resources,
        languages: languages.clone(),
        user_store: cx.new(|cx| UserStore::new(client.clone(), cx)),
        workspace_store: cx.new(|cx| WorkspaceStore::new(client.clone(), cx)),
        client,
        fs,
        build_window_options: |_, _| Default::default(),
        session: cx.new(|cx| AppSession::new(Session::test(), cx)),
    });
    AppState::set_global(app_state.clone(), cx);

    theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
    load_themes(config, cx)?;
    Assets.load_fonts(cx)?;

    editor::init(cx);
    pdf_viewer::init(cx);
    workspace::init(app_state.clone(), cx);
    markdown_live_preview::init(cx);
    citations::init(cx);
    markdown_writing::init(cx);

    languages.set_theme(cx.theme().clone());
    cx.observe_global::<GlobalTheme>(move |cx| languages.set_theme(cx.theme().clone()))
        .detach();
    load_keymap(config, cx)?;

    let paths = [arguments.folder, arguments.note];
    let window = workspace::open_paths(&paths, app_state, OpenOptions::default(), cx);
    cx.spawn(async move |cx| {
        let opened = match window.await {
            Ok(opened) => opened,
            Err(error) => {
                eprintln!("look: {error:#}");
                cx.update(|cx| cx.quit());
                return;
            }
        };
        for error in opened.opened_items.into_iter().flatten() {
            if let Err(error) = error {
                eprintln!("look: {error:#}");
            }
        }
        opened.workspace.update(cx, |workspace, cx| {
            workspace.centered_layout = arguments.centered;
            cx.notify();
        });
    })
    .detach();
    cx.on_window_closed(|cx, _| cx.quit()).detach();
    cx.activate(true);
    Ok(())
}

fn read_config(config: Option<&Path>, name: &str) -> Result<Option<String>> {
    let Some(path) = config.map(|config| config.join(name)) else {
        return Ok(None);
    };
    if !path.exists() {
        return Ok(None);
    }
    let content = std::fs::read_to_string(&path).with_context(|| format!("reading {path:?}"))?;
    Ok(Some(content))
}

fn load_settings(config: Option<&Path>, cx: &mut App) -> Result<()> {
    let content = read_config(config, "settings.json")?;
    cx.update_global::<SettingsStore, _>(|store, cx| {
        if let Some(content) = content {
            store
                .set_user_settings(&content, cx)
                .result()
                .context("settings.json")?;
        }
        // Keys pressed to look at something must not end up in the note.
        store.update_user_settings(cx, |settings| {
            settings.workspace.autosave = Some(AutosaveSetting::Off);
        });
        Ok(())
    })
}

fn load_themes(config: Option<&Path>, cx: &mut App) -> Result<()> {
    let Some(folder) = config.map(|config| config.join("themes")) else {
        return Ok(());
    };
    if !folder.is_dir() {
        return Ok(());
    }
    let registry = ThemeRegistry::global(cx);
    for entry in std::fs::read_dir(&folder)? {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            theme_settings::load_user_theme(&registry, &std::fs::read(&path)?)
                .with_context(|| format!("loading {path:?}"))
                .log_err();
        }
    }
    theme_settings::reload_theme(cx);
    Ok(())
}

/// Bindings to actions of crates that are not part of this window are left out.
fn load_keymap(config: Option<&Path>, cx: &mut App) -> Result<()> {
    let base = BaseKeymap::get_global(cx).asset_path();
    for path in [
        Some(DEFAULT_KEYMAP_PATH),
        base,
        Some(SPECIFIC_OVERRIDES_KEYMAP_PATH),
    ]
    .into_iter()
    .flatten()
    {
        // A keymap may consist of nothing but such bindings.
        if let Some(bindings) = KeymapFile::load_asset_allow_partial_failure(path, cx).log_err() {
            cx.bind_keys(bindings);
        }
    }
    let Some(content) = read_config(config, "keymap.json")? else {
        return Ok(());
    };
    match KeymapFile::load(&content, cx) {
        KeymapFileLoadResult::Success { key_bindings }
        | KeymapFileLoadResult::SomeFailedToLoad { key_bindings, .. } => {
            cx.bind_keys(key_bindings);
            Ok(())
        }
        KeymapFileLoadResult::JsonParseFailure { error } => Err(error.context("keymap.json")),
    }
}
