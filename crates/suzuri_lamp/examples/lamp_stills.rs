//! Takes the light of the lamp from noon to deep night over an invented note and an invented
//! sheet, in windows that are never shown, with the keys it has in the app, and saves what each
//! place looks like. Give it a directory for the pictures, and `book` after that to
//! draw only a derivation that is set like a page of a book.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use assets::Assets;
use fs::RealFs;
use gpui::{
    AnyWindowHandle, AppContext as _, BorrowAppContext as _, Entity, HeadlessAppContext,
    InputEvent, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent,
    point, px, size,
};
use language::Language;
use markdown_live_preview::reading::ToggleReadingMode;
use project::{LocalProjectFlags, Project};
use settings::{DEFAULT_KEYMAP_PATH, KeymapFile, SettingsStore};
use suzuri_lamp::TheLamp;
use theme::{ActiveTheme as _, GlobalTheme};
use util::ResultExt as _;
use workspace::{AppState, MultiWorkspace, SplitDirection, Workspace};

const NOTE: &str = r"# Heat through a layered wall

A flat wall of two layers carries a steady heat flow $q$ from its **warm** face to its cool one.

![[wall.svg]]

The two layers resist one after the other, as in [[Resistances]]:

$$
R = \frac{L_1}{k_1} + \frac{L_2}{k_2}
$$

##### At the interface

The flow is the same on both sides of it, so the temperature falls more steeply in the layer that conducts less:

$$
\begin{aligned}
T_m &= T_1 - q \frac{L_1}{k_1} \\
q &= \frac{T_1 - T_2}{R}
\end{aligned}
$$

> [!note] What the picture shows
> A ball that is lit from one side, with `k = 0.8`.

![[ball.png|380]]

After the picture the note goes on.

![[sheet.pdf#page=1]]
";

/// Pictures that are not on a line of their own.
const PICTURES: &str = r#"# Pictures among words

> [!note] In a callout
> A ball that is lit from one side.
>
> ![[ball.png|250]]
>
> Among words ![small](small.png) it is one too.

| Seen from | Photo | Drawing |
| --- | --- | --- |
| the left | ![small](small.png) | ![wall](wall.svg) |

- In a list ![small](small.png) as well.

<table>
<tr><td>In a table of HTML</td><td><img src="small.png"></td><td><img src="wall.svg" width="200"></td></tr>
</table>

> A quote with a picture
> ![[ball.png|150]]
"#;

/// A derivation that is set like a page of a book, with numbers, and a formula that is cut there.
const STEPS: &str = r"# Filling a tank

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

const WALL_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="760" height="190" viewBox="-40 0 760 190">
<rect x="-40" y="0" width="760" height="190" fill="white"/>
<rect x="140" y="34" width="190" height="116" fill="#e6ecf8" stroke="#222222" stroke-width="2"/>
<rect x="330" y="34" width="210" height="116" fill="#f5e9dc" stroke="#222222" stroke-width="2"/>
<path d="M40 62H124M40 92H124M40 122H124" stroke="#c0392b" stroke-width="3"/>
<path d="M122 56l12 6-12 6zM122 86l12 6-12 6zM122 116l12 6-12 6z" fill="#c0392b"/>
<path d="M554 62H638M554 92H638M554 122H638" stroke="#2456a6" stroke-width="3"/>
<path d="M636 56l12 6-12 6zM636 86l12 6-12 6zM636 116l12 6-12 6z" fill="#2456a6"/>
<path d="M140 166H330M330 166H540" stroke="#227a52" stroke-width="2"/>
<path d="M140 160v12M330 160v12M540 160v12" stroke="#227a52" stroke-width="2"/>
</svg>"##;

fn sheet() -> String {
    let words = |font: &str, size: u32, x: u32, y: u32, text: &str| {
        format!("BT /{font} {size} Tf {x} {y} Td ({text}) Tj ET\n")
    };
    let mut drawing = words("F2", 15, 56, 480, "Problem 4 - Composite Wall");
    for (y, text) in [
        (
            452,
            "A wall consists of brick (L1 = 0.20 m, k1 = 0.80 W/mK) bonded to",
        ),
        (
            436,
            "insulation (L2 = 0.08 m, k2 = 0.04 W/mK). The outer faces stay at",
        ),
        (420, "T1 = 22 C and T2 = -6 C."),
        (
            230,
            "1. Compute the thermal resistance of each layer per square meter.",
        ),
        (
            206,
            "2. Determine the steady heat flux q'' across the wall.",
        ),
        (
            182,
            "3. Find the interface temperature Tm between brick and insulation.",
        ),
        (
            158,
            "4. Sketch the temperature profile T(x) from x = 0 to x = L1 + L2.",
        ),
    ] {
        drawing.push_str(&words("F1", 12, 56, y, text));
    }
    // Pale cream note box, brick & insulation blocks, red/blue/green arrows.
    drawing.push_str("1 0.96 0.82 rg 56 88 470 46 re f\n");
    drawing.push_str("0 g\n");
    let given = "Given: steady 1D conduction, negligible contact resistance.";
    drawing.push_str(&words("F1", 11, 68, 108, given));
    drawing.push_str("0.88 0.91 0.97 rg 0.14 G 1.5 w 150 290 130 84 re B\n");
    drawing.push_str("0.96 0.91 0.85 rg 0.14 G 1.5 w 280 290 150 84 re B\n");
    drawing.push_str("0.75 0.22 0.17 RG 0.75 0.22 0.17 rg 2.5 w 84 332 m 140 332 l S\n");
    drawing.push_str("138 327 m 138 337 l 148 332 l f\n");
    drawing.push_str("0.14 0.34 0.65 RG 0.14 0.34 0.65 rg 2.5 w 440 332 m 496 332 l S\n");
    drawing.push_str("494 327 m 494 337 l 504 332 l f\n");
    drawing.push_str("0.08 0.48 0.32 RG 1.5 w 150 272 m 430 272 l S\n");
    drawing.push_str("150 267 m 150 277 l S 280 267 m 280 277 l S 430 267 m 430 277 l S\n");

    let font = |name| format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} >>");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 530] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R /F2 6 0 R >> >> >>"
            .to_string(),
        format!(
            "<< /Length {} >>\nstream\n{drawing}endstream",
            drawing.len()
        ),
        font("Times-Roman"),
        font("Times-Bold"),
    ];
    let mut pdf = "%PDF-1.7\n".to_string();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (index, object) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", pdf.len()));
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let start = pdf.len();
    pdf.push_str(&table);
    pdf.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n",
        objects.len() + 1
    ));
    pdf
}

fn photo() -> image::RgbImage {
    image::RgbImage::from_fn(720, 440, |x, y| {
        let (x, y) = ((x as f32 - 360.) / 165., (y as f32 - 220.) / 165.);
        let light = if x * x + y * y < 1. {
            let z = (1. - x * x - y * y).sqrt();
            0.14 + 0.86 * (z * 0.65 - x * 0.52 - y * 0.52).max(0.)
        } else {
            0.82 - 0.1 * y
        };
        image::Rgb([220., 142., 96.].map(|channel: f32| (channel * light).clamp(0., 255.) as u8))
    })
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

    let notes = data.path().join("notes");
    std::fs::create_dir(&notes)?;
    std::fs::write(notes.join("Wall.md"), NOTE)?;
    std::fs::write(notes.join("wall.svg"), WALL_SVG)?;
    std::fs::write(notes.join("sheet.pdf"), sheet())?;
    let ball = photo();
    ball.save(notes.join("ball.png"))?;
    image::imageops::thumbnail(&ball, 180, 110).save(notes.join("small.png"))?;
    std::fs::write(notes.join("Pictures.md"), PICTURES)?;

    std::fs::write(notes.join("Tank.md"), STEPS)?;

    let mut page = Page::open(&notes, "Tank.md", 1320., 820.)?;
    page.open_lamp()?;
    page.wait(600)?;
    for _ in 0..5 {
        page.press("down")?;
        page.wait(1600)?;
    }
    page.save(&output, "16-set-like-a-book-at-night")?;
    if std::env::args().nth(2).is_some_and(|only| only == "book") {
        return Ok(());
    }

    let mut page = Page::open(&notes, "Wall.md", 1280., 820.)?;
    page.open_sheet_beside()?;
    page.save(&output, "00-day-without-the-lamp")?;
    page.open_lamp()?;
    page.wait(600)?;
    page.save(&output, "01-noon")?;
    page.press("down")?;
    page.wait(1500)?;
    page.press("down")?;
    page.wait(1500)?;
    page.save(&output, "02-shade")?;
    page.press("down")?;
    page.wait(560)?;
    page.save(&output, "03-horizon-low")?;
    page.wait(190)?;
    page.save(&output, "04-horizon")?;
    page.wait(1500)?;
    page.save(&output, "05-lighter-night")?;
    page.press("down")?;
    page.wait(1500)?;
    page.press("down")?;
    page.wait(1500)?;
    page.save(&output, "06-night")?;
    page.key("space", true)?;
    page.wait(120)?;
    page.save(&output, "07-turning-to-print")?;
    page.wait(500)?;
    page.save(&output, "08-as-printed")?;
    page.key("space", false)?;
    page.wait(500)?;
    page.press("down")?;
    page.wait(1000)?;
    page.press("down")?;
    page.wait(1000)?;
    page.save(&output, "09-deep-night")?;
    page.press("enter")?;
    page.wait(1000)?;
    page.scroll_down(24.)?;
    page.save(&output, "10-photo-and-sheet-in-the-note")?;

    let mut page = Page::open(&notes, "Pictures.md", 760., 900.)?;
    page.save(&output, "13-pictures-among-words-by-day")?;
    page.open_lamp()?;
    page.wait(600)?;
    for _ in 0..7 {
        page.press("down")?;
        page.wait(1600)?;
    }
    page.key("space", true)?;
    page.wait(500)?;
    page.save(&output, "14-pictures-among-words-as-printed")?;
    page.key("space", false)?;
    page.wait(500)?;
    page.press("enter")?;
    page.wait(1000)?;
    page.save(&output, "15-pictures-among-words-at-night")?;

    let mut page = Page::open(&notes, "Wall.md", 560., 820.)?;
    page.open_lamp()?;
    page.wait(600)?;
    page.drag(0.42)?;
    page.save(&output, "11-narrow-horizon-by-hand")?;
    page.cx.update(|cx| cx.set_reduce_motion(true));
    page.press("escape")?;
    page.wait(100)?;
    page.save(&output, "12-narrow-after-escape")?;
    page.measure()
}

struct Page {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    notes: PathBuf,
}

impl Page {
    fn open(notes: &Path, note: &str, width: f32, height: f32) -> Result<Self> {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_platform::bench_text_system(),
            Arc::new(Assets),
            gpui_platform::current_headless_renderer,
        );
        // The database and the fonts have threads of their own.
        cx.allow_parking();
        let (state, project) = cx.update(|cx| {
            // The pictures of a note are read from the disk itself.
            let test = AppState::test(cx);
            let fs = RealFs::new(None, cx.background_executor().clone());
            let state = Arc::new(AppState {
                managed_resources: AppState::create_managed_resources(fs.clone(), cx),
                fs,
                languages: test.languages.clone(),
                client: test.client.clone(),
                user_store: test.user_store.clone(),
                workspace_store: test.workspace_store.clone(),
                build_window_options: test.build_window_options,
                session: test.session.clone(),
            });
            cx.set_global(db::AppDatabase::test_new());
            AppState::set_global(state.clone(), cx);
            cx.update_global::<SettingsStore, _>(|store, cx| {
                store
                    .set_user_settings(
                        r#"{
                            "theme": { "mode": "light", "light": "Suzuri Light", "dark": "Suzuri Dark" },
                            "scrollbar": { "show": "never" },
                            "gutter": { "line_numbers": false, "folds": false },
                            "buffer_font_family": ".ZedSans",
                            "markdown_live_preview": { "reading": { "font_family": "IBM Plex Sans" } },
                            "buffer_font_size": 19,
                            "markdown_preview": { "font_family": ".ZedSans" }
                        }"#,
                        cx,
                    )
                    .result()
            })?;
            theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
            theme_settings::reload_theme(cx);
            Assets.load_fonts(cx)?;
            editor::init(cx);
            Project::init(&state.client, cx);
            pdf_viewer::init(cx);
            markdown_live_preview::init(cx);
            suzuri_lamp::init(cx);
            let keys = KeymapFile::load_asset_allow_partial_failure(DEFAULT_KEYMAP_PATH, cx)?;
            cx.bind_keys(keys);
            for (name, grammar) in [
                ("markdown", tree_sitter_md::LANGUAGE.into()),
                ("markdown-inline", tree_sitter_md::INLINE_LANGUAGE.into()),
            ] {
                let language = Language::new(grammars::load_config(name), Some(grammar))
                    .with_queries(grammars::load_queries(name))?;
                state.languages.add(Arc::new(language));
            }
            let languages = state.languages.clone();
            languages.set_theme(cx.theme().clone());
            cx.observe_global::<GlobalTheme>(move |cx| languages.set_theme(cx.theme().clone()))
                .detach();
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
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            window.activate_window();
            let state = state.clone();
            let workspace =
                cx.new(|cx| Workspace::new(Default::default(), project, state, window, cx));
            cx.new(|cx| MultiWorkspace::new(workspace, window, cx))
        })?;
        let workspace = window.read_with(&cx, |root, _| root.workspace().clone())?;
        let mut page = Self {
            cx,
            window: window.into(),
            workspace,
            notes: notes.into(),
        };
        page.open_file(note)?;
        page.act(ToggleReadingMode)?;
        page.wait(600)?;
        Ok(page)
    }

    fn open_file(&mut self, name: &str) -> Result<()> {
        let path = self.notes.join(name);
        let workspace = self.workspace.clone();
        let opened = self.cx.update_window(self.window, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_abs_path(path, Default::default(), window, cx)
            })
        })?;
        let is_open = Rc::new(Cell::new(false));
        let done = is_open.clone();
        self.cx
            .foreground_executor()
            .spawn(async move { done.set(opened.await.log_err().is_some()) })
            .detach();
        for _ in 0..200 {
            self.wait(16)?;
            if is_open.get() {
                return self.wait(200);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        anyhow::bail!("{name} does not open")
    }

    fn open_sheet_beside(&mut self) -> Result<()> {
        let workspace = self.workspace.clone();
        let note = self.cx.update_window(self.window, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let note = workspace.active_pane().clone();
                workspace.split_pane(note.clone(), SplitDirection::Right, window, cx);
                note
            })
        })?;
        self.open_file("sheet.pdf")?;
        self.cx.update_window(self.window, |_, window, cx| {
            window.focus(&gpui::Focusable::focus_handle(&note, cx), cx);
        })?;
        self.wait(500)
    }

    fn open_lamp(&mut self) -> Result<()> {
        self.act(TheLamp)
    }

    fn act(&mut self, action: impl gpui::Action) -> Result<()> {
        let action = Box::new(action);
        self.cx.update_window(self.window, |_, window, cx| {
            window.dispatch_action(action, cx);
        })?;
        self.draw()
    }

    fn input(&mut self, event: impl InputEvent) -> Result<()> {
        let event = event.to_platform_input();
        self.cx.update_window(self.window, |_, window, cx| {
            window.dispatch_event(event, cx);
        })?;
        self.draw()
    }

    fn key(&mut self, key: &'static str, is_down: bool) -> Result<()> {
        let keystroke = Keystroke::parse(key)?;
        if is_down {
            self.input(KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            })
        } else {
            self.input(KeyUpEvent { keystroke })
        }
    }

    fn press(&mut self, key: &'static str) -> Result<()> {
        self.key(key, true)?;
        self.key(key, false)
    }

    /// Takes the light at noon and moves it, holding it there.
    fn drag(&mut self, at: f32) -> Result<()> {
        // The line is 88 less than the page is wide, and its words are about 100 of it.
        let width = self
            .cx
            .update_window(self.window, |_, window, _| window.viewport_size())?;
        let y = width.height - px(23.);
        let noon = width.width - px(44.) - px(51.);
        let place = |at: f32| point(noon - (width.width - px(190.)) * at, y);
        self.input(MouseDownEvent {
            button: MouseButton::Left,
            position: place(0.),
            click_count: 1,
            ..Default::default()
        })?;
        for step in 1..=20 {
            self.input(MouseMoveEvent {
                position: place(at * step as f32 / 20.),
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            })?;
            self.wait(16)?;
        }
        Ok(())
    }

    fn scroll_down(&mut self, rows: f64) -> Result<()> {
        let workspace = self.workspace.clone();
        self.cx.update_window(self.window, |_, window, cx| {
            let note = workspace.read(cx).active_item_as::<editor::Editor>(cx);
            if let Some(note) = note {
                note.update(cx, |note, cx| {
                    note.set_scroll_position(gpui::point(0., rows), window, cx)
                });
            }
        })?;
        self.wait(500)
    }

    fn draw(&mut self) -> Result<()> {
        self.cx.run_until_parked();
        self.cx.update_window(self.window, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        })?;
        self.cx.run_until_parked();
        Ok(())
    }

    fn wait(&mut self, milliseconds: u64) -> Result<()> {
        for _ in 0..milliseconds.div_ceil(16) {
            self.cx.advance_clock(Duration::from_millis(16));
            self.draw()?;
        }
        Ok(())
    }

    fn save(&mut self, output: &Path, name: &str) -> Result<()> {
        let still = self.cx.capture_screenshot(self.window)?;
        still.save(output.join(name).with_extension("png"))?;
        Ok(())
    }

    /// How long a frame takes while the light moves, against one in which nothing does.
    fn measure(&mut self) -> Result<()> {
        self.cx.update(|cx| cx.set_reduce_motion(false));
        self.open_lamp()?;
        self.wait(1000)?;
        for (name, key) in [("at rest", None), ("moving", Some("down"))] {
            if let Some(key) = key {
                self.key(key, true)?;
                self.key(key, true)?;
            }
            let mut times = Vec::new();
            for _ in 0..80 {
                self.cx.advance_clock(Duration::from_millis(16));
                let start = Instant::now();
                self.draw()?;
                times.push(start.elapsed());
            }
            times.sort();
            println!("a frame {name}: {:?}, at most {:?}", times[40], times[79]);
        }
        Ok(())
    }
}
