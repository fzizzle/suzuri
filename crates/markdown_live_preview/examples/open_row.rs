//! Edits an invented derivation where it is drawn, in a window that is never shown, and saves what
//! it looks like after every step: by night, by day and in a narrow window. Also measures a key in
//! a derivation of twenty rows. Give it a directory for the pictures, and `night`, `day`, `narrow`
//! or `keys` to do only one of these.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use assets::Assets;
use editor::{
    Editor, SelectionEffects,
    actions::{Cancel, MoveLeft, MoveRight, Newline, SelectLeft},
};
use gpui::{
    Action, AppContext as _, BorrowAppContext as _, Entity, Focusable as _, HeadlessAppContext,
    Keystroke, Pixels, Size, WindowHandle, px, size,
};
use language::Language;
use multi_buffer::MultiBufferOffset;
use project::{LocalProjectFlags, Project};
use serde_json::json;
use settings::SettingsStore;
use theme::{ActiveTheme as _, GlobalTheme, ThemeRegistry};
use util::path;
use workspace::{AppState, MultiWorkspace};
use zed_actions::editor::{MoveDown, MoveUp};

const NOTE: &str = r"# A spring that stiffens

The work up to the stretch $a$, with $u = x/a$ and $dx = a\,du$:

$$
\begin{aligned}
W &= k \int_0^a f(x)^2\,dx \\
  &= k a \int_0^1 (1 - u + 2u^2)^2\,du \\
  &= k a \int_0^1 (1 - 2u - 5u^2 - 4u^3 + 4u^4)\,du \\
  &= k a \left( 1 - 1 - \frac{5}{3} - 1 + \frac{4}{5} \right) \\
  &= \frac{-28}{15}\,k a
\end{aligned}
$$

Line 3 opens the square, and line 4 takes the integral term by term.
The other springs follow in the same way.
";
const CALLOUT: &str = r"# Two weights

> [!example] One rope over a wheel
> The heavier one goes down:
>
> $$
> \begin{aligned}
> a &= g \frac{2 m - m}{2 m - m} \\
>   &= \frac{g}{3}
> \end{aligned}
> $$
>
> Both have the same speed.

The rope does not stretch.
";
const NUMBERED: &str = r"# Two springs

$$
\begin{align}
F &= k_1 x + k_2 x \\
  &= (k_1 - k_2) x
\end{align}
$$

Each takes its part of the force.
";
const NOTE_PATH: &str = path!("/notes/Spring.md");

fn main() -> Result<()> {
    zlog::init();
    let output: PathBuf = std::env::args_os()
        .nth(1)
        .context("give an output directory")?
        .into();
    let wanted = std::env::args().nth(2);
    let is_wanted = |name: &str| wanted.as_deref().is_none_or(|wanted| wanted == name);
    std::fs::create_dir_all(&output)?;
    let data = tempfile::tempdir_in(&output)?;
    paths::set_custom_data_dir(&data.path().to_string_lossy());

    for (name, theme, dimensions) in [
        ("night", "Suzuri Dark", size(px(1000.), px(720.))),
        ("day", "Suzuri Light", size(px(1000.), px(720.))),
        ("narrow", "Suzuri Dark", size(px(430.), px(720.))),
    ] {
        if is_wanted(name) {
            take_row_of_stills(name, theme, dimensions, &output)?;
        }
    }
    if is_wanted("keys") {
        measure("in an open row", "b + 10", true)?;
        measure("in the source, with the setting off", "b + 10", false)?;
        measure("in the text below", "End", true)?;
    }
    Ok(())
}

struct Page {
    cx: HeadlessAppContext,
    window: WindowHandle<MultiWorkspace>,
    note: Entity<Editor>,
}

fn take_row_of_stills(
    name: &str,
    theme: &str,
    dimensions: Size<Pixels>,
    output: &Path,
) -> Result<()> {
    let mut page = Page::open(NOTE, theme, dimensions)?;
    let shot = |step: &str, page: &mut Page| -> Result<()> {
        page.draw()?;
        page.cx
            .capture_screenshot(page.window.into())?
            .save(output.join(format!("{name}-{step}.png")))?;
        Ok(())
    };
    shot("01-closed", &mut page)?;

    page.go_behind("2u -")?;
    page.wait(130)?;
    shot("02-opening", &mut page)?;
    page.wait(300)?;
    shot("03-open", &mut page)?;
    page.write("+")?;
    page.wait(420)?;
    shot("04-sign", &mut page)?;

    page.act(MoveDown)?;
    page.wait(420)?;
    page.write("+")?;
    page.wait(420)?;
    shot("05-row-below", &mut page)?;

    page.act(MoveDown)?;
    page.go_behind(r"\frac{-28")?;
    for _ in 0..3 {
        page.act(SelectLeft)?;
    }
    page.wait(420)?;
    shot("06-selected", &mut page)?;
    page.write("22")?;
    page.wait(420)?;
    shot("07-written", &mut page)?;

    page.act(MoveRight)?;
    page.write(r"\sqr")?;
    page.wait(420)?;
    shot("08-half-a-command", &mut page)?;
    for _ in 0..4 {
        page.act(editor::actions::Backspace)?;
    }
    page.act(Newline)?;
    page.wait(420)?;
    shot("09-enter", &mut page)?;
    page.write("1.47")?;
    page.wait(420)?;
    shot("10-written-over", &mut page)?;
    page.act(MoveUp)?;
    page.act(MoveUp)?;
    page.act(MoveLeft)?;
    page.wait(420)?;
    shot("11-up", &mut page)?;

    page.act(Cancel)?;
    page.wait(60)?;
    shot("12-closing", &mut page)?;
    page.wait(1500)?;
    shot("13-closed", &mut page)?;
    page.act(MoveUp)?;
    page.wait(420)?;
    shot("14-from-below", &mut page)?;

    let mut page = Page::open(CALLOUT, theme, dimensions)?;
    page.go_behind(r"\frac{2 m - m}{2 m -")?;
    page.write("+")?;
    page.wait(420)?;
    shot("15-callout", &mut page)?;

    let mut page = Page::open(NUMBERED, theme, dimensions)?;
    page.go_behind("(k_1 -")?;
    page.write("+")?;
    page.wait(420)?;
    shot("16-numbered", &mut page)
}

/// How long a key takes until it is drawn, in a note with a derivation of twenty rows.
fn measure(what: &str, place: &str, is_on: bool) -> Result<()> {
    let rows = (0..20)
        .map(|row| format!(r"y_{{{row}}} &= \frac{{a_{row}}}{{2}} + \sqrt{{b + {row}}} - c^2"))
        .collect::<Vec<_>>()
        .join(" \\\\\n");
    let note = format!("Rows\n\n$$\n\\begin{{aligned}}\n{rows}\n\\end{{aligned}}\n$$\n\nEnd\n");
    let mut page = Page::open(&note, "Suzuri Dark", size(px(1000.), px(900.)))?;
    if !is_on {
        page.cx.update(|cx| {
            cx.update_global::<SettingsStore, _>(|store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings
                        .markdown_live_preview
                        .get_or_insert_default()
                        .open_row = Some(false);
                })
            })
        });
    }
    page.go_behind(place)?;
    page.wait(600)?;
    let mut times = Vec::new();
    for _ in 0..25 {
        let start = Instant::now();
        page.press("1")?;
        page.draw_once()?;
        times.push(start.elapsed().as_secs_f32() * 1000.);
        page.wait(200)?;
    }
    times.sort_by(f32::total_cmp);
    println!(
        "a key {what}: {:.0} ms in the middle, {:.0} ms at most",
        times[times.len() / 2],
        times[times.len() - 1]
    );
    Ok(())
}

impl Page {
    fn open(text: &str, theme: &str, dimensions: Size<Pixels>) -> Result<Self> {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_platform::bench_text_system(),
            Arc::new(Assets),
            gpui_platform::current_headless_renderer,
        );
        let (state, project) = cx.update(|cx| {
            let state = AppState::test(cx);
            cx.set_global(db::AppDatabase::test_new());
            AppState::set_global(state.clone(), cx);
            cx.update_global::<SettingsStore, _>(|store, cx| {
                store
                    .set_user_settings(
                        &r#"{
                            "theme": "THEME",
                            "soft_wrap": "editor_width",
                            "scrollbar": { "show": "never" },
                            "gutter": { "line_numbers": false, "folds": false },
                            "buffer_font_size": 19,
                            "markdown_preview": { "font_family": "Crimson" }
                        }"#
                        .replace("THEME", theme),
                        cx,
                    )
                    .result()
            })?;
            theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
            let theme = ThemeRegistry::global(cx).get(theme)?;
            GlobalTheme::update_theme(cx, theme);
            Assets.load_fonts(cx)?;
            menu::init();
            zed_actions::init();
            editor::init(cx);
            Project::init(&state.client, cx);
            markdown_live_preview::init(cx);
            for (name, grammar) in [
                ("markdown", tree_sitter_md::LANGUAGE.into()),
                ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE.into()),
            ] {
                let language = Language::new(grammars::load_config(name), Some(grammar))
                    .with_queries(grammars::load_queries(name))?;
                state.languages.add(Arc::new(language));
            }
            state.languages.set_theme(cx.theme().clone());
            // The window makes a store of its own for the client of the project.
            let client = client::Client::new(
                Arc::new(clock::FakeSystemClock::new()),
                http_client::FakeHttpClient::with_404_response(),
                cx,
            );
            let project = Project::local(
                client,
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
                .insert_tree(path!("/notes"), json!({ "Spring.md": text })),
        );
        let window = cx.open_window(dimensions, |window, cx| {
            cx.new(|cx| MultiWorkspace::test_new(project, window, cx))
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
            note.focus_handle(cx).focus(window, cx);
        })?;
        let mut page = Self { cx, window, note };
        for _ in 0..4 {
            page.draw()?;
        }
        Ok(page)
    }

    fn draw_once(&mut self) -> Result<()> {
        self.cx.run_until_parked();
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })?;
        Ok(())
    }

    /// Without letting time pass, so that what moves is caught where it is.
    fn draw(&mut self) -> Result<()> {
        self.draw_once()?;
        self.draw_once()?;
        self.cx.run_until_parked();
        Ok(())
    }

    fn wait(&mut self, milliseconds: u64) -> Result<()> {
        self.draw()?;
        self.cx.advance_clock(Duration::from_millis(milliseconds));
        self.draw()
    }

    fn act(&mut self, action: impl Action) -> Result<()> {
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(action), cx)
        })?;
        self.draw()
    }

    fn press(&mut self, key: &str) -> Result<()> {
        self.cx
            .update_window(self.window.into(), |_, window, cx| -> Result<()> {
                let key = Keystroke::parse_with_os(key, cx.platform_info().os)?;
                window.dispatch_keystroke(key, cx);
                Ok(())
            })?
    }

    fn write(&mut self, text: &str) -> Result<()> {
        for character in text.chars() {
            self.press(&character.to_string())?;
            self.draw()?;
        }
        Ok(())
    }

    fn go_behind(&mut self, text: &str) -> Result<()> {
        let note = self.note.clone();
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                note.update(cx, |note, cx| {
                    let place = note.text(cx).find(text).context("find the place")? + text.len();
                    let place = MultiBufferOffset(place);
                    note.change_selections(
                        SelectionEffects::no_scroll(),
                        window,
                        cx,
                        |selections| selections.select_ranges([place..place]),
                    );
                    anyhow::Ok(())
                })
            })??;
        self.draw()
    }
}
