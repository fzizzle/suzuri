//! Stills of an exam on an invented note, by day, by night and in a narrow window, drawn without
//! any window on the screen: what only the eye can judge.
//!
//! `cargo run -p suzuri_clock --example exam_stills -- FOLDER [night|day|narrow]`, from inside the
//! checkout, which it reads the assets from. All three are made when none is named.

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
        time::{Duration, SystemTime},
    };

    use anyhow::{Context as _, Result};
    use assets::Assets;
    use client::{Client, UserStore};
    use editor::Editor;
    use futures::FutureExt as _;
    use gpui::{
        Action, AnyWindowHandle, AppContext as _, HeadlessAppContext, InputEvent as _,
        KeyDownEvent, KeyUpEvent, Keystroke, Pixels, PlatformInput, Size, UpdateGlobal as _,
        WindowHandle, px, size,
    };
    use language::{Language, LanguageRegistry};
    use markdown_live_preview::reading::{ToggleReadingMode, is_reading};
    use project::{LocalProjectFlags, Project};
    use settings::SettingsStore;
    use suzuri_clock::{AnExam, SetClock};
    use workspace::MultiWorkspace;

    const NOTE: &str = r"# Cooling of a copper rod

The rod is long and thin, so heat moves along it only.

## Exercise 1

A copper rod of length $L = 0.8\,\text{m}$ is held at $T_\infty = 300\,\text{K}$ at both ends, and starts at $T_0 = 360\,\text{K}$ everywhere else.

![The rod between its two holders](rod.svg)

1. State the heat equation along the rod, and the conditions at its two ends.
2. With the values below, determine the diffusivity $\alpha$ of copper.
3. Find the time constant $\tau_1$ of the slowest mode, given that $$\tau_n = \frac{L^2}{n^2 \pi^2 \alpha}$$
4. How long does the middle take to cool half of the way?

| Property | Value | Unit |
| --- | --- | --- |
| Conductivity $k$ | 390 | W/(m K) |
| Density $\rho$ | 8960 | kg/m³ |
| Specific heat $c$ | 385 | J/(kg K) |

## Solution

### 1. The equation and its ends

**Step 1, balance a slice.** What flows in and does not flow out warms the slice.

$$
\rho c \, \frac{\partial T}{\partial t} = k \, \frac{\partial^2 T}{\partial x^2}
$$

**Step 2, the ends.** Both are held at $T_\infty$ at all times.

### 2. The diffusivity

$$
\alpha = \frac{k}{\rho c} = \frac{390}{8960 \times 385} \approx 1.13 \times 10^{-4}\,\text{m}^2/\text{s}
$$

It is large, as for all good conductors.

### 3. The slowest mode

Set $n = 1$, since the time constant falls with $n^2$.

$$
\tau_1 = \frac{L^2}{\pi^2 \alpha} \approx 574\,\text{s}
$$

The next one is four times as short.

It has died out long before the first.

### 4. Half of the way

$$
t_{1/2} = \tau_1 \ln 2 \approx 398\,\text{s}
$$
";

    /// With points, parts, and a question that is longer than the window.
    const LONG_NOTE: &str = r"# A filter for a microphone

**Question 1 (2 points).** Write the transfer function $H(j\omega)$ of a resistance $R$ with a capacitance $C$ behind it.

**Answer.** It divides the voltage, so $H(j\omega) = \frac{1}{1 + j\omega RC}$.

**Question 2 (8 points).** The microphone gives a voltage of 5 mV at its loudest, and the amplifier behind it needs 1 V. Between them there is a stage that adds noise of its own.

The room has a lamp that hums at 100 Hz. The voice that is to be recorded lies between 300 Hz and 3 kHz, and what is above it is hiss.

| Part | Value | Tolerance |
| --- | --- | --- |
| $R_1$ | 1 kΩ | 5 % |
| $R_2$ | 220 kΩ | 5 % |
| $C_1$ | 330 nF | 10 % |
| $C_2$ | 220 pF | 10 % |

The stage is built as below, where the capacitance at the input keeps the steady part of the voltage away.

$$
H(j\omega) = -\frac{R_2}{R_1} \cdot \frac{j\omega R_1 C_1}{(1 + j\omega R_1 C_1)(1 + j\omega R_2 C_2)}
$$

a) Show that the gain between the two corners is $-R_2 / R_1$.

b) Determine both corners, and say which of them the lamp is below.

c) By how many decibels is the hum weaker than the voice?

**Answer.**

a) Between them $\omega R_1 C_1 \gg 1$ and $\omega R_2 C_2 \ll 1$, and what is left is $-R_2/R_1 = -220$.

b) They are at 482 Hz and 3.3 kHz. The lamp is below both.

c) By $20 \log_{10}(482/100) \approx 14$ dB.

**Question 3 (4 points).** What changes when the lamp hums at 120 Hz?

**Answer.** The hum is only 12 dB weaker.
";

    const FIGURE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="420" height="90" viewBox="0 0 420 90"><g fill="none" stroke="#808080" stroke-width="2"><path d="M40 10V80M380 10V80"/><rect x="40" y="35" width="340" height="20"/></g></svg>"##;

    const MINUTE: u64 = 60;

    struct Desk {
        cx: HeadlessAppContext,
        window: WindowHandle<MultiWorkspace>,
        now: SystemTime,
        notes: PathBuf,
    }

    pub(super) fn make() -> Result<()> {
        let folder = PathBuf::from(
            std::env::args()
                .nth(1)
                .context("say which folder the stills go in")?,
        );
        let only = std::env::args().nth(2);
        for (theme, name, window) in [
            ("Suzuri Dark", "night", size(px(1252.), px(700.))),
            ("Suzuri Light", "day", size(px(1252.), px(700.))),
            ("Suzuri Light", "narrow", size(px(640.), px(600.))),
        ] {
            if only.as_ref().is_some_and(|only| only != name) {
                continue;
            }
            // Figures are read from the disk, also where everything else is made up.
            let made_up = folder.join(name);
            let notes = made_up.join("notes");
            std::fs::create_dir_all(&notes)?;
            let notes = notes.canonicalize()?;
            std::fs::write(notes.join("rod.svg"), FIGURE)?;
            let mut desk = Desk::open(theme, window, &notes)?;
            let mut stills = 0;
            let mut shot = |desk: &mut Desk, what: &str| -> Result<()> {
                stills += 1;
                let image = desk.cx.capture_screenshot(desk.window.into())?;
                image.save(folder.join(format!("{name}-{stills}-{what}.png")))?;
                Ok(())
            };

            desk.open_note("Rod.md")?;
            desk.dispatch(AnExam)?;
            shot(&mut desk, "prompt")?;
            desk.tap("enter")?;
            desk.pass(4 * MINUTE)?;
            shot(&mut desk, "first-question")?;
            desk.tap("space")?;
            desk.tap("space")?;
            desk.pass(20 * MINUTE)?;
            shot(&mut desk, "third-question")?;
            desk.key_down("space")?;
            desk.wait(300)?;
            desk.wait(300)?;
            shot(&mut desk, "time")?;
            desk.key_up("space")?;
            desk.tap("escape")?;
            shot(&mut desk, "escape")?;
            desk.pass(30 * MINUTE)?;
            shot(&mut desk, "over")?;
            desk.tap("space")?;
            shot(&mut desk, "answer")?;
            desk.tap("space")?;
            desk.tap("tab")?;
            desk.wait(100)?;
            shot(&mut desk, "sheet-moves")?;
            desk.wait(500)?;
            shot(&mut desk, "different")?;
            desk.tap("escape")?;
            shot(&mut desk, "note")?;

            desk.dispatch(workspace::CloseActiveItem::default())?;
            desk.pass(12 * 60 * MINUTE)?;
            desk.open_note("Rod.md")?;
            shot(&mut desk, "next-day")?;

            desk.open_note("Filter.md")?;
            desk.dispatch(AnExam)?;
            desk.tap("enter")?;
            desk.tap("space")?;
            desk.pass(8 * MINUTE)?;
            shot(&mut desk, "long-question")?;
            for _ in 0..4 {
                desk.dispatch(editor::actions::MovePageDown::default())?;
                desk.wait(500)?;
            }
            shot(&mut desk, "its-end")?;
            std::fs::remove_dir_all(made_up)?;
        }
        Ok(())
    }

    impl Desk {
        fn open(theme: &'static str, window: Size<Pixels>, notes: &Path) -> Result<Self> {
            let mut cx = HeadlessAppContext::with_platform(
                Arc::new(gpui_wgpu::CosmicTextSystem::new("IBM Plex Sans")),
                Arc::new(Assets),
                gpui_platform::current_headless_renderer,
            );
            let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_699_970_400);
            let (project, fs) = cx.update(|cx| -> Result<_> {
                settings::init(cx);
                theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
                Assets.load_fonts(cx)?;
                cx.set_global(SetClock(now));
                cx.set_global(db::AppDatabase::test_new());
                editor::init(cx);
                markdown_live_preview::init(cx);
                suzuri_clock::init(cx);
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
            let files = serde_json::json!({ "Rod.md": NOTE, "Filter.md": LONG_NOTE });
            let folder = notes.to_path_buf();
            let task = cx
                .foreground_executor()
                .spawn(async move { fs.insert_tree(folder, files).await });
            cx.run_until_parked();
            task.now_or_never().context("the files are written")?;

            let window = cx.open_window(window, |window, cx| {
                cx.new(|cx| MultiWorkspace::test_new(project.clone(), window, cx))
            })?;
            let mut desk = Self {
                cx,
                window,
                now,
                notes: notes.to_path_buf(),
            };
            desk.settle()?;
            Ok(desk)
        }

        /// Opens a note to be read.
        fn open_note(&mut self, name: &str) -> Result<()> {
            let path = self.notes.join(name);
            let root = self.cx.update(|cx| self.window.entity(cx))?;
            let opened = self.cx.update_window(self.any(), |_, window, cx| {
                let workspace = root.read(cx).workspace().clone();
                workspace.update(cx, |workspace, cx| {
                    let options = workspace::OpenOptions::default();
                    workspace.open_abs_path(path, options, window, cx)
                })
            })?;
            self.cx.run_until_parked();
            let note = opened.now_or_never().context("the note opens")??;
            self.settle()?;
            let note = note.downcast::<Editor>().context("a note")?;
            if !self.cx.update(|cx| is_reading(note.read(cx))) {
                self.dispatch(ToggleReadingMode)?;
            }
            for _ in 0..10 {
                self.wait(100)?;
            }
            Ok(())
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

        /// Moves the time of day.
        fn pass(&mut self, seconds: u64) -> Result<()> {
            self.now += Duration::from_secs(seconds);
            let now = self.now;
            self.cx.update(|cx| cx.set_global(SetClock(now)));
            self.wait(30_000)
        }

        fn send(&mut self, event: PlatformInput) -> Result<()> {
            self.cx.update_window(self.any(), |_, window, cx| {
                window.dispatch_event(event, cx);
            })?;
            self.settle()
        }

        fn key_down(&mut self, key: &'static str) -> Result<()> {
            let event = KeyDownEvent {
                keystroke: Keystroke::parse(key)?,
                is_held: false,
                prefer_character_input: false,
            };
            self.send(event.to_platform_input())
        }

        fn key_up(&mut self, key: &'static str) -> Result<()> {
            let event = KeyUpEvent {
                keystroke: Keystroke::parse(key)?,
            };
            self.send(event.to_platform_input())
        }

        fn tap(&mut self, key: &'static str) -> Result<()> {
            self.key_down(key)?;
            self.key_up(key)
        }
    }
}
