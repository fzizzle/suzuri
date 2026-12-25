//! Stills of what a line leans on coming to it, in an invented note, by day and by night, drawn
//! without any window on the screen: what only the eye can judge. It also says whether the page is
//! the same after the look as before it, and how long a note with many formulas takes to be read.
//!
//! `cargo run -p suzuri_study --example leans_stills -- FOLDER`, from inside the checkout, which
//! it reads the assets from. `STILLS_WIDTH` is the width of the page.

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
        AnyWindowHandle, AppContext as _, HeadlessAppContext, InputEvent as _, KeyDownEvent,
        KeyUpEvent, Keystroke, MouseMoveEvent, UpdateGlobal as _, WindowHandle, point, px, size,
    };
    use image::{Rgba, RgbaImage, imageops};
    use language::{Language, LanguageRegistry};
    use markdown_live_preview::{formulas_on_page, reading::ToggleReadingMode, text_on_page};
    use multi_buffer::MultiBufferOffset;
    use project::{LocalProjectFlags, Project};
    use settings::SettingsStore;
    use workspace::MultiWorkspace;

    const NOTE: &str = r"# A pump on a hill

A small pump lifts water from a river to a tank. We look for the power that its motor has to give.

## 1. Height of the lift

We take two things for granted:

1. **Steady flow.** The same water goes through every pipe in every second, and nothing changes with time.
2. **No leaks.** What goes in at the river comes out at the tank.

The pump works against the height of the hill and against the loss in the pipe, which grows with the square of the flow:

$$H = h + k Q^2 \tag{1}$$

The first part is there even when almost nothing flows. The second is the price of haste: twice the flow costs four times the loss.

A wide pipe has a small $k$, and a long one a large $k$. For a pipe that is already laid nothing can be done about it, except to let the water take its time.

## 2. Power of the water

In every second the pump lifts the weight $\rho g Q$ by the height $H$, so the water takes the power

$$P = \rho g Q H \tag{2}$$

This is what arrives in the water. The motor has to give more, because the bearings rub and the wheel stirs the water as well as pushing it.

What is lost in this way is told by one number between zero and one, the share of the power that arrives. We call it $\eta$, and for a pump of this size it is a little over a half.

For a first guess it can be left at one. The answer is then too small, and by how much is seen at the end.

## 3. Power of the motor

> [!note] Which flow
> The loss is small only as long as the flow in (1) is.

We put the lift (1) into the power (2), for steady flow, and divide by the share that arrives:

$$
\begin{aligned}
\eta P_0 &= \rho g Q H \\
P_0 &= \frac{\rho g Q}{\eta} \, (h + k Q^2)
\end{aligned}
$$

At rest the pump gives nothing. From there the power grows a little faster than the flow, and for a large flow with its third power.

A tap that is half closed adds to the loss in the pipe. The pump then works harder for less water, and that is why the flow is better set by the speed of the motor than by a tap.

The same holds for a fan in a long duct, with air in place of water, as long as the air is not squeezed.
";

    const STUDY: &str = r#"{"study": 1,
    "list": ["\\eta  share of the power that arrives", "k  how much the pipe holds back"],
    "rows": [
        {"row": "\\begin{aligned} \\eta P_0 &= @power{\\rho g Q H}"}
    ],
    "uses": [
        {"from": "H = h + k Q^2 \\tag{1}", "name": "the lift, from question 1", "at": [
            {"at": "We put the lift", "by": "(1)"},
            {"at": "The loss is small only", "by": "(1)"}]},
        {"from": "P = \\rho g Q H \\tag{2}", "at": [
            {"at": "We put the lift", "by": "(2)"},
            {"at": "@power"}]},
        {"from": "**Steady flow.**", "at": [{"at": "We put the lift", "by": "steady flow"}]},
        {"from": "the share that arrives", "at": [{"at": "At rest the pump"}]}
    ]}"#;

    const HEIGHT: f32 = 760.;

    enum At {
        Words(&'static str),
        /// The first row of the formula that is in sight.
        Row,
    }

    /// Milliseconds after the look opened, with Tab pressed before the second and the third
    /// thing.
    const SCENES: [(&str, At, &[(u64, bool)]); 4] = [
        (
            "sentence",
            At::Words("We put the lift"),
            &[
                (130, false),
                (600, false),
                (610, true),
                (780, false),
                (1300, false),
                (1310, true),
                (2000, false),
            ],
        ),
        ("piece", At::Row, &[(150, false), (700, false)]),
        (
            "callout",
            At::Words("The loss is small only"),
            &[(150, false), (700, false)],
        ),
        (
            "in sight",
            At::Words("At rest the pump"),
            &[(150, false), (700, false)],
        ),
    ];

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
            .unwrap_or(1320.);
        for (theme, file) in [("Suzuri Dark", "night"), ("Suzuri Light", "day")] {
            let mut desk = Desk::open(theme, width)?;
            let mut rows = Vec::new();
            for (name, at, times) in &SCENES {
                rows.push(desk.scene(name, at, times, file)?);
            }
            sheet(&rows).save(folder.join(format!("leans-{file}-{width}.png")))?;
        }
        read_many();
        Ok(())
    }

    /// How long the second file of a note with 300 formulas takes, which is off the page's thread.
    fn read_many() {
        let note = (0..300)
            .map(|n| format!("## Part {n}\n\nFrom ({n}) it follows for {n} that\n\n$$x_{{{n}}} = {n} + y \\tag{{{n}}}$$\n\n"))
            .collect::<String>();
        let uses = (0..299)
            .map(|n| serde_json::json!({"from": format!("x_{{{n}}} = {n} + y \\tag{{{n}}}"), "at": [{"at": format!("From ({}) it", n + 1), "by": format!("({})", n + 1)}]}))
            .collect::<Vec<_>>();
        for (what, file) in [
            ("without uses", serde_json::json!({"study": 1})),
            (
                "with 299 uses",
                serde_json::json!({"study": 1, "uses": uses}),
            ),
        ] {
            let file = file.to_string();
            let mut times = (0..9)
                .map(|_| {
                    let start = Instant::now();
                    std::hint::black_box(suzuri_study::read(&note, &file));
                    start.elapsed()
                })
                .collect::<Vec<_>>();
            times.sort();
            println!("300 formulas {what}: read in {:?}", times[times.len() / 2]);
        }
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
            let files = serde_json::json!({ "pump.md": NOTE, "pump.study": STUDY });
            let task = cx
                .foreground_executor()
                .spawn(async move { fs.insert_tree("/notes", files).await });
            cx.run_until_parked();
            task.now_or_never().context("the files are written")?;

            let window = cx.open_window(size(px(width), px(HEIGHT)), |window, cx| {
                cx.new(|cx| MultiWorkspace::test_new(project, window, cx))
            })?;
            let root = cx.update(|cx| window.entity(cx))?;
            let opened = cx.update_window(window.into(), |_, window, cx| {
                let workspace = root.read(cx).workspace().clone();
                workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(
                        Path::new("/notes/pump.md").to_path_buf(),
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

        /// The page as it is on a screen, at half its dots.
        fn shot(&mut self) -> Result<RgbaImage> {
            self.cx.capture_screenshot(self.any())
        }

        /// Scrolls until the words are two fifths down the page.
        fn go_to(&mut self, words: &str) -> Result<()> {
            let start = NOTE.find(words).context("the words are in the note")?;
            let editor = self.editor.clone();
            for _ in 0..5 {
                self.cx.update(|cx| {
                    editor.update(cx, |editor, cx| {
                        let snapshot = editor.buffer().read(cx).snapshot(cx);
                        let start = snapshot.anchor_after(MultiBufferOffset(start));
                        editor.scroll_text_to_window_y(start, px(HEIGHT * 0.4), cx);
                    });
                });
                self.frame()?;
            }
            Ok(())
        }

        fn scene(
            &mut self,
            name: &str,
            at: &At,
            times: &[(u64, bool)],
            theme: &str,
        ) -> Result<RgbaImage> {
            let editor = self.editor.clone();
            let position = match at {
                At::Words(words) => {
                    self.go_to(words)?;
                    let start = NOTE.find(words).context("the words are in the note")?;
                    let rows = self.cx.update(|cx| {
                        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
                        let range = snapshot.anchor_after(MultiBufferOffset(start))
                            ..snapshot.anchor_before(MultiBufferOffset(start + words.len()));
                        text_on_page(&editor, &range, cx)
                    });
                    rows.first()
                        .context("they are in sight")?
                        .words
                        .bounds
                        .center()
                }
                At::Row => {
                    self.go_to("We put the lift")?;
                    let formulas = self.cx.update(|cx| formulas_on_page(&editor, cx));
                    let drawn = formulas.last().context("a formula is in sight")?;
                    let em = drawn.picture.size.width / drawn.width_em;
                    let row = drawn.rows.first().context("it has rows")?;
                    let middle = em * ((row.top_em + row.bottom_em) / 2.);
                    point(drawn.picture.center().x, drawn.picture.top() + middle)
                }
            };
            self.send(
                MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Default::default(),
                }
                .to_platform_input(),
            )?;
            self.frame()?;
            let page = self.shot()?;
            let mut stills = vec![page.clone()];
            self.key("space", true)?;
            self.wait(180)?;
            let mut now = 0;
            for &(time, is_tab) in times {
                while now < time {
                    let step = (time - now).min(24);
                    self.wait(step)?;
                    now += step;
                }
                if is_tab {
                    self.key("tab", true)?;
                    self.key("tab", false)?;
                    self.frame()?;
                } else {
                    stills.push(self.shot()?);
                }
            }
            self.key("space", false)?;
            for _ in 0..20 {
                self.wait(16)?;
            }
            let differs = self
                .shot()?
                .pixels()
                .zip(page.pixels())
                .filter(|(a, b)| a != b)
                .count();
            println!("{theme} {name}: after letting go the page differs in {differs} pixels");
            let stills = stills
                .iter()
                .map(|still| {
                    let (width, height) = (still.width() / 2, still.height() / 2);
                    imageops::resize(still, width, height, imageops::FilterType::Lanczos3)
                })
                .collect::<Vec<_>>();
            Ok(sheet(
                &stills.chunks(3).map(side_by_side).collect::<Vec<_>>(),
            ))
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
