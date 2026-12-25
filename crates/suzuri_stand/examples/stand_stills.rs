//! Draws the stand over an invented note without a window on the desktop, and
//! keeps the pictures: at rest by day and by night, in a narrow window, and on
//! the way from one step to the next.
//!
//!     stand_stills <folder> [narrow]

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, Result};
use assets::Assets;
use client::{Client, UserStore};
use clock::FakeSystemClock;
use editor::Editor;
use fs::FakeFs;
use gpui::{
    AppContext as _, HeadlessAppContext, KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, Task,
    UpdateGlobal as _, WindowHandle, px, size,
};
use http_client::FakeHttpClient;
use indoc::indoc;
use language::{Language, LanguageConfig, LanguageRegistry};
use markdown_live_preview::reading::{ToggleReadingMode, is_reading};
use project::{LocalProjectFlags, Project};
use serde_json::json;
use settings::SettingsStore;
use suzuri_stand::{HOLD, TheStand};
use workspace::{AppState, MultiWorkspace};

const NOTE: &str = indoc! {r"
    # Hanging steel rod

    ## Question

    A vertical steel rod of length $L = 2.00\ \text{m}$ and section $S = 100\ \text{mm}^2$ carries an axial load $F = 12\ \text{kN}$. Find the axial stress, strain, and end deflection.

    ![Rod diagram](rod.svg)

    ### Step 1: Axial stress

    Spread the load evenly across the cross-section:

    $$
    \sigma = \frac{F}{S} = \frac{12\,000}{100} = 120\ \text{MPa}
    $$

    > [!tip] Check the units.
    > One newton per square millimetre equals one megapascal: $1\ \text{N}/\text{mm}^2 = 1\ \text{MPa}$.

    ### Step 2: Axial strain

    Steel stretches in proportion to its stress:

    $$
    \varepsilon = \frac{\sigma}{E} = \frac{120}{210\,000} = 5.71 \cdot 10^{-4}
    $$

    ### Step 3: End deflection

    Every millimetre stretches by the same fraction:

    $$
    u(L) = \varepsilon L = 5.71 \cdot 10^{-4} \cdot 2000 = 1.14\ \text{mm}
    $$
"};

/// With a table for a result, and a figure that only the page can draw.
const FRAME: &str = indoc! {r"
    # Two bars

    ## Exercise 7

    A weight $W$ hangs from two bars. Which of them is pulled harder?

    ```mermaid
    graph LR
      Wall --> A[Bar 1] --> Weight
      Wall --> B[Bar 2] --> Weight
    ```

    **Step 1, cut both bars.** Balance the forces up and down:

    $$
    \begin{aligned}
    N_1 \sin\alpha + N_2 \sin\beta &= W \\
    N_1 \cos\alpha - N_2 \cos\beta &= 0
    \end{aligned}
    $$

    so the steeper bar carries more.

    **Step 2, put in the angles.** Take one bar after the other:

    | Bar | Angle | Force |
    | --- | --- | --- |
    | 1 | $30°$ | $0.52\,W$ |
    | 2 | $45°$ | $0.63\,W$ |

    **Step 3, compare.** Bar 2 is pulled harder, since it is the steeper one.
"};

const ROD_SVG: &str = indoc! {r##"
    <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 260 220" width="260" height="220">
      <line x1="60" y1="24" x2="200" y2="24" stroke="#9aa0b8" stroke-width="2"/>
      <line x1="76" y1="24" x2="86" y2="12" stroke="#9aa0b8" stroke-width="1.5"/>
      <line x1="100" y1="24" x2="110" y2="12" stroke="#9aa0b8" stroke-width="1.5"/>
      <line x1="124" y1="24" x2="134" y2="12" stroke="#9aa0b8" stroke-width="1.5"/>
      <line x1="148" y1="24" x2="158" y2="12" stroke="#9aa0b8" stroke-width="1.5"/>
      <line x1="172" y1="24" x2="182" y2="12" stroke="#9aa0b8" stroke-width="1.5"/>
      <rect x="122" y="24" width="16" height="132" fill="none" stroke="#9aa0b8" stroke-width="2.5"/>
      <line x1="130" y1="156" x2="130" y2="202" stroke="#87c8ff" stroke-width="2.5"/>
      <polygon points="130,208 124,195 136,195" fill="#87c8ff"/>
      <line x1="88" y1="24" x2="88" y2="156" stroke="#9aa0b8" stroke-width="1.2" stroke-dasharray="4 3"/>
      <text x="64" y="96" fill="#9aa0b8" font-family="serif" font-style="italic" font-size="18">L</text>
      <text x="148" y="96" fill="#9aa0b8" font-family="serif" font-style="italic" font-size="18">S, E</text>
      <text x="142" y="198" fill="#87c8ff" font-family="serif" font-style="italic" font-size="18">F</text>
    </svg>
"##};

fn markdown_inline_lang() -> Arc<Language> {
    Arc::new(Language::new(
        LanguageConfig {
            name: "Markdown-Inline".into(),
            hidden: true,
            ..LanguageConfig::default()
        },
        Some(tree_sitter_md::INLINE_LANGUAGE.into()),
    ))
}

fn drive<T: 'static>(cx: &mut HeadlessAppContext, task: Task<T>) -> T {
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.foreground_executor()
        .spawn(async move {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task completed")
}

struct Studio {
    cx: HeadlessAppContext,
    window: WindowHandle<MultiWorkspace>,
    folder: PathBuf,
}

impl Studio {
    fn wear(&mut self, theme: &str) {
        let settings = json!({ "theme": theme }).to_string();
        self.cx.update(|cx| {
            SettingsStore::update_global(cx, |store, cx| {
                let result = store.set_user_settings(&settings, cx).result();
                result.expect("the theme is a setting");
            });
        });
        self.settle();
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .expect("the window is open");
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            self.draw();
        }
    }

    /// Lets time pass, a frame at a time.
    fn go_on(&mut self, time: u64) {
        for _ in 0..time.div_ceil(20) {
            self.cx.advance_clock(Duration::from_millis(20));
            self.draw();
        }
    }

    fn act(&mut self, action: impl gpui::Action) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.dispatch_action(Box::new(action), cx);
            })
            .expect("the window is open");
        self.settle();
    }

    fn key(&mut self, key: &'static str, is_down: bool) {
        let keystroke = Keystroke::parse(key).expect("a key");
        let event = if is_down {
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            })
        } else {
            PlatformInput::KeyUp(KeyUpEvent { keystroke })
        };
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .expect("the window is open");
    }

    fn tap(&mut self) {
        self.key("space", true);
        self.key("space", false);
        self.draw();
    }

    fn read(&mut self, note: &Path) -> Result<()> {
        let workspace = self
            .cx
            .read_window(&self.window, |root, cx| root.read(cx).workspace().clone())?;
        let opening = self.cx.update_window(self.window.into(), |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let options = workspace::OpenOptions::default();
                workspace.open_abs_path(note.to_path_buf(), options, window, cx)
            })
        })?;
        let item = drive(&mut self.cx, opening)?;
        self.settle();
        let editor = item.downcast::<Editor>().context("a note")?;
        if !self.cx.update(|cx| is_reading(editor.read(cx))) {
            self.act(ToggleReadingMode);
        }
        Ok(())
    }

    fn keep(&mut self, name: &str) -> Result<()> {
        let image = self.cx.capture_screenshot(self.window.into())?;
        image.save(self.folder.join(name))?;
        Ok(())
    }
}

fn main() -> Result<()> {
    let folder = std::env::args().nth(1).context("stand_stills <folder>")?;
    let folder = PathBuf::from(folder);
    // The picture has to be a file, since GPUI reads it itself.
    let notes = folder.join("notes");
    std::fs::create_dir_all(&notes)?;
    std::fs::write(notes.join("rod.svg"), ROD_SVG)?;

    #[cfg(target_os = "linux")]
    let text_system: Arc<dyn gpui::PlatformTextSystem> =
        Arc::new(gpui_wgpu::CosmicTextSystem::new("IBM Plex Sans"));
    #[cfg(not(target_os = "linux"))]
    let text_system = gpui_platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(text_system, Arc::new(Assets), || {
        gpui_platform::current_headless_renderer()
    });
    cx.update(|cx| {
        zlog::init_test();
        settings::init(cx);
        theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
        Assets.load_fonts(cx).expect("the fonts are there");
        editor::init(cx);
        markdown_live_preview::init(cx);
        suzuri_stand::init(cx);
        let keymap = settings::DEFAULT_KEYMAP_PATH;
        let keys = settings::KeymapFile::load_asset_allow_partial_failure(keymap, cx);
        cx.bind_keys(keys.expect("the default keymap"));
    });

    let study = json!({
        "study": 1,
        "list": [
            r"\sigma  axial stress",
            r"\varepsilon  axial strain",
            r"F  load  value: $12\,\text{kN}$",
            r"S  section  value: $100\,\text{mm}^2$",
            r"E  stiffness  value: $210\,\text{GPa}$",
        ],
        "beside": [{
            "at": "Steel stretches in proportion to its stress:",
            "book": "Formula Book#2. Linear elasticity",
            "formula": r"\sigma = E \varepsilon",
        }],
    });
    let fs = FakeFs::new(cx.background_executor().clone());
    let files = json!({ "Rod.md": NOTE, "Rod.study": study.to_string(), "rod.svg": ROD_SVG, "Frame.md": FRAME });
    let task = cx.background_executor().spawn({
        let (fs, notes) = (fs.clone(), notes.clone());
        async move { fs.insert_tree(notes, files).await }
    });
    drive(&mut cx, task);

    let project = cx.update(|cx| {
        let client = Client::new(
            Arc::new(FakeSystemClock::new()),
            FakeHttpClient::with_404_response(),
            cx,
        );
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        let managed = AppState::create_managed_resources(fs.clone(), cx);
        let languages = Arc::new(LanguageRegistry::test(cx.background_executor().clone()));
        languages.add(language::markdown_lang());
        languages.add(markdown_inline_lang());
        Project::local(
            client,
            managed,
            user_store,
            languages,
            fs,
            None,
            LocalProjectFlags::default(),
            cx,
        )
    });
    let worktree = project.update(&mut cx, |project, cx| {
        project.find_or_create_worktree(&notes, true, cx)
    });
    drive(&mut cx, worktree)?;

    let is_narrow = std::env::args().nth(2).as_deref() == Some("narrow");
    let size = if is_narrow {
        size(px(640.), px(720.))
    } else {
        size(px(1252.), px(614.))
    };
    let window = cx.open_window(size, |window, cx| {
        cx.new(|cx| MultiWorkspace::test_new(project, window, cx))
    })?;
    cx.run_until_parked();
    let mut studio = Studio { cx, window, folder };
    studio.wear("Suzuri Dark");
    studio.read(&notes.join("Rod.md"))?;
    if is_narrow {
        studio.act(TheStand);
        studio.go_on(800);
        studio.tap();
        studio.tap();
        studio.go_on(800);
        studio.keep("n1-clue-and-line.png")?;
        studio.tap();
        studio.go_on(1400);
        studio.tap();
        studio.go_on(800);
        studio.keep("n2-what-it-needs.png")?;
        studio.key("space", true);
        studio.go_on(HOLD.as_millis() as u64 + 700);
        studio.keep("n3-space-held.png")?;
        return Ok(());
    }

    studio.keep("00-page.png")?;
    studio.act(TheStand);
    studio.go_on(140);
    studio.keep("01-opening.png")?;
    studio.go_on(700);
    studio.keep("02-first-without-its-line.png")?;
    studio.tap();
    studio.go_on(700);
    studio.keep("03-clue.png")?;
    studio.tap();
    studio.go_on(700);
    studio.keep("04-line.png")?;
    studio.tap();
    studio.go_on(320);
    studio.keep("05-line-walks-over.png")?;
    studio.go_on(1400);
    studio.keep("06-next-step-with-what-it-needs.png")?;
    studio.tap();
    studio.go_on(700);
    studio.wear("Suzuri Light");
    studio.keep("07-its-line-by-day.png")?;
    studio.key("space", true);
    studio.go_on(HOLD.as_millis() as u64 + 700);
    studio.keep("08-space-held-by-day.png")?;
    studio.key("tab", true);
    studio.go_on(700);
    studio.keep("09-and-tab-by-day.png")?;
    studio.key("space", false);
    studio.go_on(500);
    studio.key("escape", true);
    studio.go_on(500);
    studio.keep("10-the-page-again-by-day.png")?;

    studio.wear("Suzuri Dark");
    studio.read(&notes.join("Frame.md"))?;
    studio.act(TheStand);
    studio.go_on(800);
    studio.tap();
    studio.go_on(700);
    studio.keep("11-two-rows-and-words.png")?;
    studio.key("space", true);
    studio.go_on(HOLD.as_millis() as u64 + 700);
    studio.keep("12-a-figure-only-the-page-draws.png")?;
    studio.key("space", false);
    studio.go_on(500);
    studio.tap();
    studio.go_on(1400);
    studio.tap();
    studio.go_on(700);
    studio.keep("13-a-table.png")?;
    studio.tap();
    studio.go_on(700);
    studio.keep("14-words-alone-stay-covered.png")?;
    Ok(())
}
