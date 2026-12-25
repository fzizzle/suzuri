//! Stills of an invented exercise, printed and checked, by day, by night and in a narrow window,
//! drawn without any window on the screen: what only the eye can judge. The sheet itself is written
//! beside them.
//!
//! `cargo run -p suzuri_paper --example sheet_stills -- FOLDER [night|day|narrow|book]`, from inside
//! the checkout, which it reads the assets from. It needs Pandoc and Typst on the PATH, but not for
//! `book`: covers over a derivation that is set like a page of a book, with a formula in it that
//! the page has cut.

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    stills::make()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The stills are only drawn on Linux.");
}

#[cfg(target_os = "linux")]
mod stills {
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
        time::Duration,
    };

    use anyhow::{Context as _, Result};
    use assets::Assets;
    use client::{Client, UserStore};
    use editor::Editor;
    use futures::FutureExt as _;
    use gpui::{
        Action, AnyWindowHandle, AppContext as _, HeadlessAppContext, InputEvent as _,
        KeyDownEvent, Keystroke, Pixels, Size, UpdateGlobal as _, WindowHandle, px, size,
    };
    use language::{Language, LanguageRegistry};
    use markdown_live_preview::reading::{ToggleReadingMode, is_reading};
    use project::{LocalProjectFlags, Project};
    use settings::SettingsStore;
    use suzuri_paper::{CoverThisStep, Print, SheetsFolder};
    use workspace::MultiWorkspace;

    const FILES: [(&str, &str); 3] = [
        ("Shelf.md", include_str!("shelf/Shelf.md")),
        ("Shelf.study", include_str!("shelf/Shelf.study")),
        ("beam.svg", include_str!("shelf/beam.svg")),
    ];

    const TANK: &str = r"# Filling a tank

Two pipes bring water in, and a little of it leaks away again.

**Step 1.** Both pipes count:

$$
q = a + b \tag{1}
$$

**Step 2.** Put in what each of the two is:

$$
q = a + b = 1000 k + 2000 k + 3000 k + 4000 k = r + 5000 s + 6000 s + 7000 s + 8000 s \tag{2}
$$

**Step 3.** Only this is left:

$$
\boxed{q = 9 t}
$$

That is enough for the garden.
";

    struct Desk {
        cx: HeadlessAppContext,
        window: WindowHandle<MultiWorkspace>,
    }

    pub(super) fn make() -> Result<()> {
        zlog::init();
        zlog::init_output_stderr();
        let folder = PathBuf::from(
            std::env::args()
                .nth(1)
                .context("say which folder the stills go in")?,
        );
        let only = std::env::args().nth(2);
        if only.as_deref().is_none_or(|only| only == "book") {
            for (theme, name) in [("Suzuri Dark", "night"), ("Suzuri Light", "day")] {
                book(theme, name, &folder)?;
            }
        }
        for (theme, name, window) in [
            ("Suzuri Dark", "night", size(px(1252.), px(800.))),
            ("Suzuri Light", "day", size(px(1252.), px(800.))),
            ("Suzuri Light", "narrow", size(px(640.), px(700.))),
        ] {
            if only.as_ref().is_some_and(|only| only != name) {
                continue;
            }
            let made_up = folder.join(name);
            let notes = made_up.join("notes");
            std::fs::create_dir_all(&notes)?;
            let notes = notes.canonicalize()?;
            for (file, content) in FILES {
                std::fs::write(notes.join(file), content)?;
            }
            let sheets = made_up.join("sheets");
            let mut desk = Desk::open(theme, window, &sheets)?;
            let mut stills = 0;
            let mut shot = |desk: &mut Desk, what: &str| -> Result<()> {
                stills += 1;
                let image = desk.cx.capture_screenshot(desk.window.into())?;
                image.save(folder.join(format!("{name}-{stills}-{what}.png")))?;
                Ok(())
            };

            desk.open_note(&notes.join("Shelf.md"))?;
            shot(&mut desk, "note")?;
            desk.dispatch(editor::actions::MovePageDown::default())?;
            desk.wait(500)?;
            desk.dispatch(CoverThisStep)?;
            desk.dispatch(CoverThisStep)?;
            desk.wait(500)?;
            shot(&mut desk, "two-covered")?;
            desk.tap("escape")?;
            desk.dispatch(Print)?;
            shot(&mut desk, "making")?;
            let sheet = desk.sheet_in(&sheets)?;
            shot(&mut desk, "sheet-beside")?;
            std::fs::copy(sheet, folder.join(format!("{name}-sheet.pdf")))?;
            desk.tap("space")?;
            desk.wait(500)?;
            shot(&mut desk, "first-uncovered")?;
            desk.tap("space")?;
            desk.tap("tab")?;
            desk.wait(500)?;
            shot(&mut desk, "went-wrong")?;
            for _ in 0..4 {
                desk.tap("space")?;
                desk.wait(500)?;
            }
            shot(&mut desk, "all-checked")?;
            desk.tap("escape")?;
            shot(&mut desk, "page-is-back")?;
            std::fs::remove_dir_all(made_up)?;
        }
        Ok(())
    }

    fn book(theme: &'static str, name: &str, folder: &Path) -> Result<()> {
        let made_up = folder.join(format!("book-{name}"));
        std::fs::create_dir_all(&made_up)?;
        let note = made_up.canonicalize()?.join("Tank.md");
        std::fs::write(&note, TANK)?;
        let window = size(px(1280.), px(560.));
        let mut desk = Desk::open(theme, window, &made_up.join("sheets"))?;
        desk.open_note(&note)?;
        for covered in 0..4 {
            if covered > 0 {
                desk.dispatch(CoverThisStep)?;
                desk.wait(500)?;
            }
            let image = desk.cx.capture_screenshot(desk.window.into())?;
            image.save(folder.join(format!("book-{name}-{covered}-covered.png")))?;
        }
        std::fs::remove_dir_all(made_up)?;
        Ok(())
    }

    impl Desk {
        fn open(theme: &'static str, window: Size<Pixels>, sheets: &Path) -> Result<Self> {
            let mut cx = HeadlessAppContext::with_platform(
                Arc::new(gpui_wgpu::CosmicTextSystem::new("IBM Plex Sans")),
                Arc::new(Assets),
                gpui_platform::current_headless_renderer,
            );
            // Pandoc and Typst are other programs, which take the time that they take.
            cx.allow_parking();
            let project = cx.update(|cx| -> Result<_> {
                settings::init(cx);
                theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
                Assets.load_fonts(cx)?;
                cx.set_global(db::AppDatabase::test_new());
                cx.set_global(SheetsFolder(sheets.to_path_buf()));
                editor::init(cx);
                pdf_viewer::init(cx);
                markdown_live_preview::init(cx);
                suzuri_clock::init(cx);
                suzuri_paper::init(cx);
                SettingsStore::update_global(cx, |store, cx| {
                    store.update_user_settings(cx, |settings| {
                        settings.theme.theme = Some(settings::ThemeSelection::Static(
                            settings::ThemeName(theme.into()),
                        ));
                    });
                });
                cx.bind_keys(settings::KeymapFile::load_asset_allow_partial_failure(
                    settings::DEFAULT_KEYMAP_PATH,
                    cx,
                )?);
                let languages = Arc::new(LanguageRegistry::new(cx.background_executor().clone()));
                for (name, grammar) in [
                    ("markdown", tree_sitter_md::LANGUAGE.into()),
                    ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE.into()),
                ] {
                    let language = Language::new(grammars::load_config(name), Some(grammar))
                        .with_queries(grammars::load_queries(name))?;
                    languages.add(Arc::new(language));
                }
                let client = Client::new(
                    Arc::new(clock::FakeSystemClock::new()),
                    http_client::FakeHttpClient::with_404_response(),
                    cx,
                );
                let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
                let managed = cx.new(|_| managed_resources::ManagedResourceStore::default());
                Ok(Project::local(
                    client,
                    managed,
                    user_store,
                    languages,
                    fs::RealFs::new(None, cx.background_executor().clone()),
                    None,
                    LocalProjectFlags::default(),
                    cx,
                ))
            })?;
            let window = cx.open_window(window, |window, cx| {
                cx.new(|cx| MultiWorkspace::test_new(project.clone(), window, cx))
            })?;
            let mut desk = Self { cx, window };
            desk.settle()?;
            Ok(desk)
        }

        fn open_note(&mut self, path: &Path) -> Result<()> {
            let root = self.cx.update(|cx| self.window.entity(cx))?;
            let mut opened = self.cx.update_window(self.any(), |_, window, cx| {
                let workspace = root.read(cx).workspace().clone();
                workspace.update(cx, |workspace, cx| {
                    let options = workspace::OpenOptions::default();
                    workspace.open_abs_path(path.to_path_buf(), options, window, cx)
                })
            })?;
            let mut note = None;
            self.until(|_| {
                note = (&mut opened).now_or_never();
                note.is_some()
            })?;
            let note = note.context("the note opens")??;
            let note = note.downcast::<Editor>().context("a note")?;
            self.settle()?;
            if !self.cx.update(|cx| is_reading(note.read(cx))) {
                self.dispatch(ToggleReadingMode)?;
            }
            for _ in 0..10 {
                self.wait(100)?;
            }
            Ok(())
        }

        /// Waits for the sheet, and until the viewer has drawn it.
        fn sheet_in(&mut self, folder: &Path) -> Result<PathBuf> {
            let mut sheet = None;
            self.until(|_| {
                sheet = std::fs::read_dir(folder)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .flat_map(|folder| std::fs::read_dir(folder.path()))
                    .flatten()
                    .flatten()
                    .map(|file| file.path())
                    .next();
                sheet.is_some()
            })?;
            for _ in 0..30 {
                std::thread::sleep(Duration::from_millis(50));
                self.wait(100)?;
            }
            sheet.context("a sheet is made")
        }

        fn until(&mut self, mut is_done: impl FnMut(&mut Self) -> bool) -> Result<()> {
            for _ in 0..400 {
                self.settle()?;
                if is_done(self) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            anyhow::bail!("nothing came in twenty seconds")
        }

        fn dispatch(&mut self, action: impl Action) -> Result<()> {
            self.cx.update_window(self.any(), |_, window, cx| {
                window.dispatch_action(Box::new(action), cx)
            })?;
            self.settle()
        }

        fn any(&self) -> AnyWindowHandle {
            self.window.into()
        }

        fn settle(&mut self) -> Result<()> {
            for _ in 0..4 {
                self.cx.run_until_parked();
                self.cx.update_window(self.any(), |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    window.simulate_next_frame(cx);
                })?;
            }
            self.cx.run_until_parked();
            Ok(())
        }

        fn wait(&mut self, milliseconds: u64) -> Result<()> {
            self.cx.advance_clock(Duration::from_millis(milliseconds));
            self.settle()
        }

        fn tap(&mut self, key: &'static str) -> Result<()> {
            let event = KeyDownEvent {
                keystroke: Keystroke::parse(key)?,
                is_held: false,
                prefer_character_input: false,
            };
            self.cx.update_window(self.any(), |_, window, cx| {
                window.dispatch_event(event.to_platform_input(), cx);
            })?;
            self.settle()
        }
    }
}
