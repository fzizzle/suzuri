//! Pictures of a line typed on the sheet, by night, by day and in a narrow window, and how long
//! a key takes. No window opens on the desktop. The note is invented.
//!
//! Usage: `stills <directory>`

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use assets::Assets;
use editor::{Editor, SelectionEffects};
use gpui::{
    AppContext as _, Entity, Focusable as _, HeadlessAppContext, Keystroke, Pixels, Size,
    UpdateGlobal as _, WindowHandle, px, size,
};
use indoc::indoc;
use language::{Language, LanguageConfig};
use markdown_live_preview::{ToggleSheet, reading::ToggleReadingMode};
use multi_buffer::MultiBufferOffset;
use serde_json::json;
use settings::{DEFAULT_KEYMAP_PATH, KeymapFile, SettingsStore};
use theme::{ActiveTheme as _, LoadThemes};

const NOTE: &str = indoc! {r"
    # A bob on a light rod

    The bob has mass $m$ and hangs on a rod of length $L$.

    **Step 1, the frequency.** For small angles the weight pulls it back:

    $$
    \omega_0 = \sqrt{\frac{g}{L}}
    $$

    **Step 2, the period.** One turn is $2\pi$:

    $$
    T = \frac{2 \pi}{\omega_0} = 2 \pi \sqrt{\frac{L}{g}}
    $$

    **Step 3, the energy.** All of it is in the speed at the lowest point:

    $$
    \begin{aligned}
    E &= \frac{1}{2} m v^2 \\
      &= \frac{1}{2} m L^2 \omega_0^2 \theta_0^2
    \end{aligned}
    $$

    It does not depend on the mass how long a turn takes.
"};

fn inline_markdown() -> Arc<Language> {
    let config = LanguageConfig {
        name: "Markdown-Inline".into(),
        hidden: true,
        ..LanguageConfig::default()
    };
    let highlights = include_str!("../../grammars/src/markdown-inline/highlights.scm");
    Arc::new(
        Language::new(config, Some(tree_sitter_md::INLINE_LANGUAGE.into()))
            .with_highlights_query(highlights)
            .expect("the highlights of Markdown"),
    )
}

struct Desk<'a> {
    cx: HeadlessAppContext,
    window: WindowHandle<Editor>,
    out: &'a Path,
    name: &'a str,
}

impl<'a> Desk<'a> {
    fn open(out: &'a Path, name: &'a str, theme: &str, window: Size<Pixels>) -> Result<Self> {
        let text_system = Arc::new(gpui_wgpu::CosmicTextSystem::new("IBM Plex Sans"));
        let mut cx = HeadlessAppContext::with_platform(text_system, Arc::new(Assets), || {
            gpui_platform::current_headless_renderer()
        });
        let settings = json!({
            "theme": theme,
            "ui_font_family": "IBM Plex Sans",
            "buffer_font_family": "IBM Plex Sans",
            "gutter": { "line_numbers": false, "folds": false },
            "scrollbar": { "show": "never" },
        });
        cx.update(|cx| {
            let store = SettingsStore::test(cx);
            cx.set_global(store);
            theme_settings::init(LoadThemes::All(Box::new(Assets)), cx);
            Assets.load_fonts(cx).expect("the fonts of the app");
            editor::init(cx);
            markdown_live_preview::init(cx);
            suzuri_lines::init(cx);
            let keys = KeymapFile::load_asset_allow_partial_failure(DEFAULT_KEYMAP_PATH, cx);
            cx.bind_keys(keys.expect("the default keymap"));
        });
        cx.run_until_parked();
        cx.update(|cx| {
            SettingsStore::update_global(cx, |store, cx| {
                let settings = store.set_user_settings(&settings.to_string(), cx);
                settings.result().expect("valid settings");
            });
            theme_settings::reload_theme(cx);
        });
        cx.run_until_parked();
        let shown = cx.update(|cx| cx.theme().name.clone());
        anyhow::ensure!(shown == theme, "{shown} is drawn and not {theme}");

        let languages = Arc::new(language::LanguageRegistry::new(
            cx.background_executor.clone(),
        ));
        let markdown = language::markdown_lang();
        languages.add(markdown.clone());
        languages.add(inline_markdown());
        cx.update(|cx| languages.set_theme(cx.theme().clone()));
        let buffer = cx.update(|cx| {
            cx.new(|cx| {
                let mut buffer = language::Buffer::local(NOTE, cx);
                buffer.set_language_registry(languages);
                buffer.set_language(Some(markdown), cx);
                buffer
            })
        });
        let buffer = cx.update(|cx| cx.new(|cx| multi_buffer::MultiBuffer::singleton(buffer, cx)));
        let window = cx.open_window(window, |window, cx| {
            let editor = cx.new(|cx| Editor::for_multibuffer(buffer, None, window, cx));
            window.focus(&editor.focus_handle(cx), cx);
            editor
        })?;
        let mut desk = Self {
            cx,
            window,
            out,
            name,
        };
        desk.rest()?;
        Ok(desk)
    }

    fn frame(&mut self) -> Result<()> {
        self.cx.run_until_parked();
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx);
        })?;
        self.cx.run_until_parked();
        Ok(())
    }

    fn rest(&mut self) -> Result<()> {
        for _ in 0..10 {
            self.frame()?;
            self.cx.advance_clock(Duration::from_millis(50));
        }
        self.frame()
    }

    /// Lays the sheet under the paragraph with these words.
    fn lay_sheet_below(&mut self, words: &str) -> Result<()> {
        let editor: Entity<Editor> = self.window.entity(&self.cx)?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            editor.update(cx, |editor, cx| {
                let place = MultiBufferOffset(editor.text(cx).find(words).expect("the words"));
                editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                    selections.select_ranges([place..place]);
                });
            });
        })?;
        self.frame()?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(ToggleSheet), cx);
        })?;
        self.rest()
    }

    fn press(&mut self, key: impl Into<String>) -> Result<Duration> {
        // The names of the keys pressed here are few, and it wants to keep them.
        let key = Keystroke::parse(String::leak(key.into()))?;
        self.cx.run_until_parked();
        let start = Instant::now();
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_keystroke(key, cx);
        })?;
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })?;
        Ok(start.elapsed())
    }

    fn type_line(&mut self, line: &str) -> Result<()> {
        let mut times = Vec::new();
        for sign in line.chars() {
            let key = if sign == ' ' {
                "space".to_string()
            } else {
                sign.to_string()
            };
            times.push(self.press(key)?);
        }
        times.sort();
        println!(
            "{}: {} keys, one in the middle {:?}, the slowest {:?}",
            self.name,
            times.len(),
            times[times.len() / 2],
            times[times.len() - 1]
        );
        self.rest()
    }

    fn save(&mut self, what: &str) -> Result<()> {
        self.frame()?;
        let picture = self.cx.capture_screenshot(self.window.into())?;
        let path = self.out.join(format!("{}-{what}.png", self.name));
        picture
            .save(&path)
            .with_context(|| format!("saving {}", path.display()))
    }
}

fn main() -> Result<()> {
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .context("where the pictures go")?;
    std::fs::create_dir_all(&out)?;

    let wide = size(px(1100.), px(720.));
    for (name, theme, window, is_read) in [
        ("night", "Suzuri Dark", wide, true),
        ("day", "Suzuri Light", wide, true),
        ("narrow", "Suzuri Dark", size(px(420.), px(640.)), true),
        ("writing", "Suzuri Dark", wide, false),
    ] {
        let mut desk = Desk::open(&out, name, theme, window)?;
        if !is_read {
            // For comparison: letters that go to the note.
            desk.type_line("a few letters")?;
            for _ in 0..13 {
                desk.press("backspace")?;
            }
        }
        if is_read {
            let window = desk.window.into();
            desk.cx.update_window(window, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleReadingMode), cx);
            })?;
            desk.rest()?;
        }
        desk.lay_sheet_below("Step 2")?;
        desk.save("1-sheet")?;
        desk.type_line("T")?;
        desk.save("2-first-letter")?;
        desk.type_line(" = 2 pi / omega0")?;
        desk.save("3-line")?;
        desk.press("enter")?;
        desk.cx.advance_clock(Duration::from_millis(90));
        desk.save("4-coming-out")?;
        desk.rest()?;
        desk.save("5-worked-line")?;
        desk.press("enter")?;
        desk.rest()?;
        desk.type_line("E = 1/2 m v^2")?;
        desk.press("enter")?;
        desk.rest()?;
        desk.save("6-row-of-a-derivation")?;
        desk.press("enter")?;
        desk.rest()?;
        desk.type_line("E = 1/2 m (L omega0 theta0)^2 = 1/2 m L^2 omega0^2 theta0^2")?;
        desk.save("7-long-line")?;
        desk.press("ctrl-a")?;
        desk.type_line("check the units first")?;
        desk.save("8-as-typed")?;
        desk.press("escape")?;
        desk.cx.advance_clock(Duration::from_millis(250));
        desk.save("9-lifted")?;
    }
    Ok(())
}
