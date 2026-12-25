//! Stills of the moves of an invented note, by day and by night, drawn without any window on the
//! screen: what only the eye can judge. It also says whether the page is the same after the look
//! as before it.
//!
//! `cargo run -p suzuri_study --example study_stills -- FOLDER`, from inside the checkout, which
//! it reads the assets from.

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
        time::{Duration, Instant},
    };

    use anyhow::{Context as _, Result};
    use assets::Assets;
    use client::{Client, UserStore};
    use futures::FutureExt as _;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, HeadlessAppContext, InputEvent as _,
        KeyDownEvent, KeyUpEvent, Keystroke, MouseMoveEvent, Pixels, UpdateGlobal as _,
        WindowHandle, point, px, size,
    };
    use image::{Rgba, RgbaImage, imageops};
    use language::{Language, LanguageRegistry};
    use markdown_live_preview::{FormulaOnPage, formulas_on_page, reading::ToggleReadingMode};
    use project::{LocalProjectFlags, Project};
    use settings::SettingsStore;
    use workspace::MultiWorkspace;

    const NOTE: &str = r"# Small moves

## A term crosses over

$$
\begin{aligned}
T - mg &= ma \\
T &= ma + mg
\end{aligned}
$$

The string holds the load and speeds it up, so carry the weight $mg$ across and nothing else changes.

## A factor goes into a power

$$
\begin{aligned}
y &= A \, e^{-kt} \\
y &= e^{\ln A - kt}
\end{aligned}
$$

Both factors can share one exponential: write $A$ as $e^{\ln A}$, then add the powers.

## Here nothing travels

$$
\begin{aligned}
I &= \int_0^1 x^2 \, dx \\
I &= \tfrac{1}{3}
\end{aligned}
$$

The area under the curve is a plain number: do the integral from $0$ to $1$ and keep the result.

> [!note] In a box
> $$
> \begin{aligned}
> u + \frac{v}{2} &= w \\
> u &= w - \frac{v}{2}
> \end{aligned}
> $$
>
> We want $u$ alone, so take the half of $v$ across and watch its sign.
";

    const STUDY: &str = r#"{"study": 1, "rows": [
        {"row": "\\begin{aligned} @1{T} - @2{mg} &= @3{ma}"},
        {"row": "@1{T} &= @3{ma} + @2{mg} \\end{aligned}", "why": "carry the weight $mg$ across", "under": 2},
        {"row": "\\begin{aligned} @4{y} &= @5{A} \\, e^{@6{-kt}}"},
        {"row": "@4{y} &= e^{\\ln @5{A} @6{- kt}} \\end{aligned}", "why": "write $A$ as $e^{\\ln A}$, then add the powers", "under": 2},
        {"row": "\\begin{aligned} I &= \\int_0^1 x^2 \\, dx"},
        {"row": "I &= \\tfrac{1}{3} \\end{aligned}", "why": "do the integral from $0$ to $1$", "under": 2, "fade": true},
        {"row": "\\begin{aligned} @7{u} + @8{\\frac{v}{2}} &= @9{w}"},
        {"row": "@7{u} &= @9{w} - @8{\\frac{v}{2}} \\end{aligned}", "why": "take the half of $v$ across", "under": 2}
    ]}"#;

    /// The names of the moves, in the order of the note.
    const MOVES: [&str; 4] = ["crosses", "power", "fades", "callout"];
    /// Milliseconds after the look opened.
    const TIMES: [u64; 6] = [330, 700, 1060, 1180, 1380, 1900];

    struct Desk {
        cx: HeadlessAppContext,
        window: WindowHandle<MultiWorkspace>,
        editor: gpui::Entity<editor::Editor>,
    }

    pub(super) fn make() -> Result<()> {
        let folder = PathBuf::from(
            std::env::args()
                .nth(1)
                .context("say which folder the stills go in")?,
        );
        std::fs::create_dir_all(&folder)?;
        let width = std::env::var("STILLS_WIDTH")
            .ok()
            .and_then(|width| width.parse().ok())
            .unwrap_or(1180.);
        for (theme, file) in [("Suzuri Dark", "night"), ("Suzuri Light", "day")] {
            let mut desk = Desk::open(theme, width)?;
            let mut rows = Vec::new();
            for (formula, name) in MOVES.iter().enumerate() {
                rows.push(desk.stills(width, formula, name, &folder, file)?);
            }
            sheet(&rows).save(folder.join(format!("moves-{file}.png")))?;
        }
        Ok(())
    }

    impl Desk {
        fn open(theme: &'static str, width: f32) -> Result<Self> {
            let mut cx = HeadlessAppContext::with_platform(
                Arc::new(gpui_wgpu::CosmicTextSystem::new("IBM Plex Sans")),
                Arc::new(Assets),
                gpui_platform::current_headless_renderer,
            );
            let (project, fs) = cx.update(|cx| -> Result<_> {
                settings::init(cx);
                theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
                Assets.load_fonts(cx)?;
                command_palette_hooks::init(cx);
                editor::init(cx);
                markdown_live_preview::init(cx);
                suzuri_study::init(cx);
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

                let fs = fs::FakeFs::new(cx.background_executor().clone());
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
                let project = Project::local(
                    client,
                    managed,
                    user_store,
                    languages,
                    fs.clone(),
                    None,
                    LocalProjectFlags::default(),
                    cx,
                );
                Ok((project, fs))
            })?;
            let files = serde_json::json!({ "moves.md": NOTE, "moves.study": STUDY });
            let task = cx.foreground_executor().spawn({
                let fs = fs.clone();
                async move { fs.insert_tree("/notes", files).await }
            });
            cx.run_until_parked();
            task.now_or_never().context("the files are written")?;

            let window = cx.open_window(size(px(width), px(1500.)), |window, cx| {
                cx.new(|cx| MultiWorkspace::test_new(project, window, cx))
            })?;
            let root = cx.update(|cx| window.entity(cx))?;
            let opened = cx.update_window(window.into(), |_, window, cx| {
                let workspace = root.read(cx).workspace().clone();
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(
                        Path::new("/notes/moves.md").to_path_buf(),
                        workspace::OpenOptions::default(),
                        window,
                        cx,
                    )
                })
            })?;
            cx.run_until_parked();
            let editor = opened
                .now_or_never()
                .context("the note opens")??
                .downcast::<editor::Editor>()
                .context("in an editor")?;
            let mut desk = Self { cx, window, editor };
            desk.frame()?;
            desk.cx.update_window(desk.any(), |_, window, cx| {
                window.dispatch_action(Box::new(ToggleReadingMode), cx)
            })?;
            for _ in 0..30 {
                desk.wait(100)?;
            }
            Ok(desk)
        }

        fn any(&self) -> AnyWindowHandle {
            self.window.into()
        }

        fn frame(&mut self) -> Result<()> {
            for _ in 0..2 {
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
            self.frame()
        }

        fn send(&mut self, event: gpui::PlatformInput) -> Result<()> {
            self.cx.update_window(self.any(), |_, window, cx| {
                window.dispatch_event(event, cx);
            })?;
            self.cx.run_until_parked();
            Ok(())
        }

        fn shot(&mut self) -> Result<RgbaImage> {
            self.cx.capture_screenshot(self.any())
        }

        fn formulas(&mut self) -> Vec<FormulaOnPage> {
            let editor = self.editor.clone();
            self.cx.update(|cx| formulas_on_page(&editor, cx))
        }

        /// The stills of one move, side by side.
        fn stills(
            &mut self,
            width: f32,
            formula: usize,
            name: &str,
            folder: &Path,
            theme: &str,
        ) -> Result<RgbaImage> {
            let formulas = self.formulas();
            let drawn = formulas
                .get(formula)
                .with_context(|| format!("{} formulas are in sight", formulas.len()))?
                .clone();
            let em = drawn.picture.size.width / drawn.width_em;
            let row = |index: usize| -> Result<Bounds<Pixels>> {
                let row = drawn.rows.get(index).context("two rows")?;
                Ok(Bounds::from_corners(
                    point(drawn.picture.left(), drawn.picture.top() + em * row.top_em),
                    point(
                        drawn.picture.right(),
                        drawn.picture.top() + em * row.bottom_em,
                    ),
                ))
            };
            let (above, target) = (row(0)?, row(1)?);
            self.send(
                MouseMoveEvent {
                    position: target.center(),
                    pressed_button: None,
                    modifiers: Default::default(),
                }
                .to_platform_input(),
            )?;
            self.frame()?;
            let page = self.shot()?;

            let pressed = Instant::now();
            let space = Keystroke::parse("space")?;
            self.send(
                KeyDownEvent {
                    keystroke: space.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }
                .to_platform_input(),
            )?;
            let chosen = pressed.elapsed();
            self.cx.advance_clock(Duration::from_millis(180));
            let held = Instant::now();
            self.frame()?;
            let first = held.elapsed();
            println!(
                "{theme} {name}: on key down {chosen:?} (with the cuts), first frames {first:?}"
            );

            // Around the two rows and the reason.
            let scale = 2.;
            let crop = |shot: &RgbaImage| {
                let left = (drawn.picture.left().as_f32() - 90.).max(0.) * scale;
                let right = (width - 8.) * scale;
                let top = (above.top().as_f32() - 30.).max(0.) * scale;
                let bottom = (target.bottom().as_f32() + 46.) * scale;
                imageops::crop_imm(
                    shot,
                    left as u32,
                    top as u32,
                    (right as u32).min(shot.width()) - left as u32,
                    (bottom as u32).min(shot.height()) - top as u32,
                )
                .to_image()
            };
            let mut stills = vec![crop(&page)];
            let mut at = 0;
            for time in TIMES {
                while at < time {
                    let step = (time - at).min(16);
                    self.wait(step)?;
                    at += step;
                }
                let shot = self.shot()?;
                stills.push(crop(&shot));
                if time == 1180 && theme == "night" && formula == 0 {
                    shot.save(folder.join("page-night.png"))?;
                }
            }
            let landed = self.shot()?;
            let inside = |shot: &RgbaImage| {
                imageops::crop_imm(
                    shot,
                    (target.left().as_f32() * scale) as u32 + 2,
                    (target.top().as_f32() * scale) as u32 + 4,
                    (target.size.width.as_f32() * scale) as u32 - 4,
                    (target.size.height.as_f32() * scale) as u32 - 8,
                )
                .to_image()
            };
            // Where it differs, if it does: the end of a hairline may reach into the box.
            let (a, b) = (inside(&landed), inside(&page));
            let differing = a
                .enumerate_pixels()
                .zip(b.pixels())
                .filter(|((_, _, a), b)| a != b)
                .map(|((_, y, _), _)| y)
                .collect::<Vec<_>>();
            println!(
                "{theme} {name}: the landed row differs from the page's in {} pixels, in lines {:?} to {:?} of {}",
                differing.len(),
                differing.iter().min(),
                differing.iter().max(),
                a.height(),
            );

            self.send(KeyUpEvent { keystroke: space }.to_platform_input())?;
            for _ in 0..30 {
                self.wait(16)?;
            }
            let after = self.shot()?;
            let differs = after
                .pixels()
                .zip(page.pixels())
                .filter(|(a, b)| a != b)
                .count();
            println!("{theme} {name}: after letting go the screen differs in {differs} pixels");

            // At the size of the screen, four to a line.
            let lines = stills
                .chunks(4)
                .map(|line| {
                    let line = line
                        .iter()
                        .map(|still| {
                            imageops::resize(
                                still,
                                still.width() / 2,
                                still.height() / 2,
                                imageops::FilterType::Lanczos3,
                            )
                        })
                        .collect::<Vec<_>>();
                    side_by_side(&line)
                })
                .collect::<Vec<_>>();
            Ok(sheet(&lines))
        }
    }

    const GAP: u32 = 12;

    fn side_by_side(images: &[RgbaImage]) -> RgbaImage {
        let width = images.iter().map(|image| image.width() + GAP).sum::<u32>();
        let height = images.iter().map(RgbaImage::height).max().unwrap_or(0);
        let mut row = RgbaImage::from_pixel(width, height, Rgba([128, 128, 128, 255]));
        let mut left = 0;
        for image in images {
            imageops::replace(&mut row, image, left.into(), 0);
            left += image.width() + GAP;
        }
        row
    }

    fn sheet(rows: &[RgbaImage]) -> RgbaImage {
        let width = rows.iter().map(RgbaImage::width).max().unwrap_or(0);
        let height = rows.iter().map(|row| row.height() + GAP).sum::<u32>();
        let mut sheet = RgbaImage::from_pixel(width, height, Rgba([128, 128, 128, 255]));
        let mut top = 0;
        for row in rows {
            imageops::replace(&mut sheet, row, 0, top.into());
            top += row.height() + GAP;
        }
        sheet
    }
}
