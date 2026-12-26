//! Asks about signs of an invented note without a window on the desktop, and
//! keeps the pictures: by night, by day and in a narrow window.
//!
//!     asked_stills <folder> [narrow|margin|derivative|agent|agent-narrow|row|row-narrow|aside|aside-narrow]
//!
//! `margin` draws what a look of study has beside the page, with a kept answer and a question.
//! `derivative` asks about a letter of one and then about the whole.
//! `agent` asks what the note does not say. A stand-in answers, and nobody is called.
//! `row` holds Space on rows that little is noted about, and asks why one follows.
//! `aside` holds Space while a question is open, and goes on writing after its answer is kept.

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
    App, AppContext as _, Bounds, Entity, HeadlessAppContext, KeyUpEvent, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point,
    ScrollDelta, ScrollEvent, Task, UpdateGlobal as _, WindowHandle, point, px, size,
};
use http_client::FakeHttpClient;
use indoc::indoc;
use language::{Language, LanguageConfig, LanguageRegistry};
use markdown_live_preview::{
    formulas_on_page,
    reading::{ToggleReadingMode, is_reading},
};
use project::{LocalProjectFlags, Project};
use serde_json::json;
use settings::SettingsStore;
use suzuri_asked::{AgentQuestion, AgentReply, Answerer, HOLD, on_open_chat, set_answerer};
use suzuri_claude::Problem;
use workspace::{AppState, MultiWorkspace};

const NOTE: &str = indoc! {r"
    # Cooling a hot plate

    ## Question

    A thin steel plate comes out of the oven and stands in still air. It loses its heat through both faces, where $h$ is the heat passed on by each square metre, $A$ is the area of both faces and $T_a$ is the temperature of the air around it. Find how long it takes to cool down to $60\,\text{°C}$.

    ### Step 1: Heat that leaves

    The warmer the plate is, the faster it cools:

    $$
    q = h A \left( T - T_a \right)
    $$

    ### Step 2: Balance for the plate

    What leaves through the faces is missing inside, so with $T$ falling:

    $$
    m c \, \dot{T} = - h A \left( T - T_a \right)
    $$

    ### Step 3: Time to cool

    One number says how fast that goes:

    $$
    \tau = \frac{m c}{h A}, \qquad T(t) = T_a + \Delta T \, e^{-t / \tau}
    $$
"};

/// Nothing in it says what its letters are.
const BEAM: &str = indoc! {r"
    # Bending a beam

    ## Step 1: From the load to the moment

    The load $q$ on a short piece is carried by the moments at its two ends. Take the piece shorter and shorter:

    $$
    \frac{\partial^2 M}{\partial x^2} = - q
    $$

    ## Step 2: From the moment to the bend

    The beam bends most where the moment is largest, and a stiff one bends less:

    $$
    M = - E I \frac{d^2 w}{dx^2}, \qquad \varphi = \frac{dw}{dx}
    $$

    That is all for one beam.
"};

/// It never says what is asked for in its second row.
const SPRINGS: &str = indoc! {r"
    # Bar on two springs

    ## Step 1: From the balance to the two rows

    Each node of the bar is in balance. The first one is held, and the load $F$ pulls at the second:

    $$
    k u_1 - k u_2 = - R
    $$

    ## Step 2: Solve for the moving end

    The held end does not move, so only one row is left:

    $$
    k u_2 = F
    $$

    With a load of $2\,\text{kN}$ that is all there is to find.
"};

/// The words over its second formula say how that comes about, and nothing says it of the row after.
const CRATE: &str = indoc! {r"
    # Raising a crate

    ## Question

    A crate hangs on a rope and is pulled up faster and faster. Find the pull in the rope.

    ### Step 1: The pull

    The rope pulls up and the weight pulls down:

    $$
    S - m g = m a
    $$

    The crate is still in the air. Take the weight across, so that $S$ stands alone:

    $$
    \begin{aligned}
    S &= m g + m a \\
    S &= m (g + a) \\
    S &= m g \left( 1 + \frac{a}{g} \right)
    \end{aligned}
    $$

    So the pull is the weight and a little more.
"};

/// Enough more of the note that it can be scrolled.
fn crate_note() -> String {
    let days = (1..30).map(|day| format!("\nOn day {day} the crate was up before noon.\n"));
    format!("{CRATE}{}", days.collect::<String>())
}

/// The mass was asked about and kept, and the first row comes from the balance.
fn crate_study() -> String {
    json!({
        "study": 1,
        "list": ["S  pull in the rope", "a  how fast it gets faster"],
        "asked": [{
            "sign": "m", "row": r"S &= m (g + a)",
            "name": "mass of the crate", "says": "The mass of the crate.",
            "by": "agent", "on": "2026-12-25"
        }]
    })
    .to_string()
}

const CRATE_STEP: &str = r#"{"study": 1, "rows": [
    {"row": "@1{S} &= m @2{(g + a)}"},
    {"row": "@1{S} &= m g \\left( 1 + \\frac{a}{g} \\right) \\end{aligned}", "why": "So the pull is the weight and a little more.", "under": 1}
]}"#;

const STRUCK: &str = indoc! {r"
    # Heat in a wall

    The wall is steady and nothing flows through it:

    $$
    \cancelto{(1)}{c \frac{\partial T}{\partial t}} + \cancelto{(2)}{c\, u \frac{\partial T}{\partial x}} = k \frac{\partial^2 T}{\partial x^2} + \cancel{p}
    $$

    So the profile is a straight line.
"};

/// Says what the picture needs, after a while.
struct StandIn(Rc<RefCell<Result<AgentReply, Problem>>>);

impl Answerer for StandIn {
    fn ask(&self, _: AgentQuestion, cx: &mut App) -> Task<Result<AgentReply, Problem>> {
        let reply = self.0.borrow().clone();
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            reply
        })
    }
}

/// The reason for its second formula is far below, and an answer is kept to the words before that.
fn tank() -> String {
    let start = indoc! {r"
        # Filling a tank

        Two pipes bring water in, and a little of it leaks away again.

        **Step 1.** Both pipes count:

        $$
        q = a + b
        $$

        **Step 2.** Put in what is known:[^sz-ask-1]

        $$
        q = a + b = 12 k + r
        $$
    "};
    let filler = (1..30).map(|day| format!("\nOn day {day} the tank was full before noon.\n"));
    let filler = filler.collect::<String>();
    format!(
        "{start}{filler}\nThe second pipe brings what the first one leaves.\n\n[^sz-ask-1]: $r$ is what runs in through the second pipe while the first one is open, and nobody has measured it again since the new valve was put in\n"
    )
}

const TANK_STUDY: &str = r#"{"study": 1,
    "list": ["q  all the water of one hour", "r  what runs in through the second pipe", "k  the pressure in the first pipe"],
    "rows": [
        {"row": "@1{q} = @2{a} + @3{b}"},
        {"row": "@1{q} = @2{a} + @3{b} = 12 k + @new{r}", "why": "The second pipe brings what the first one leaves.", "under": 2}
    ]
}"#;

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
    note: Option<Entity<Editor>>,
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

    fn send(&mut self, event: PlatformInput) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .expect("the window is open");
    }

    fn key(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).expect("a key");
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.dispatch_keystroke(keystroke, cx);
            })
            .expect("the window is open");
        self.go_on(40);
        // One that is held down counts once.
        if key == "enter" {
            self.let_go(key);
        }
    }

    fn let_go(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).expect("a key");
        self.send(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
    }

    fn point_at(&mut self, position: Point<Pixels>) {
        self.send(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Modifiers::none(),
        }));
        self.draw();
    }

    fn click(&mut self, position: Point<Pixels>) {
        self.point_at(position);
        self.send(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }));
        self.send(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count: 1,
        }));
        self.draw();
    }

    fn scroll(&mut self, by: f32) {
        self.send(PlatformInput::Scroll(ScrollEvent {
            position: point(px(400.), px(300.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(by))),
            ..ScrollEvent::default()
        }));
        self.settle();
    }

    fn formula(&mut self, index: usize) -> Bounds<Pixels> {
        let note = self.note.clone().expect("a note is open");
        let formulas = self.cx.update(|cx| formulas_on_page(&note, cx));
        formulas[index].picture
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
        self.note = Some(editor);
        Ok(())
    }

    fn keep(&mut self, name: &str) -> Result<()> {
        let image = self.cx.capture_screenshot(self.window.into())?;
        image.save(self.folder.join(name))?;
        Ok(())
    }
}

/// In both themes.
fn both(studio: &mut Studio, name: &str) -> Result<()> {
    for (theme, title) in [("light", "Suzuri Light"), ("dark", "Suzuri Dark")] {
        studio.wear(title);
        studio.go_on(200);
        studio.keep(&format!("{name}-{theme}.png"))?;
    }
    Ok(())
}

/// A question that makes room for the row while Space is held, and the same page written again.
fn aside(studio: &mut Studio, notes: &Path, wide: &str) -> Result<()> {
    studio.read(&notes.join("Named.md"))?;
    studio.go_on(600);
    let formula = studio.formula(1);
    studio.click(formula.center());
    studio.go_on(300);
    studio.key("?");
    studio.key("a");
    studio.key("enter");
    studio.go_on(1500);
    both(studio, &format!("{wide}s1-asked"))?;
    studio.key("space");
    studio.go_on(3000);
    both(studio, &format!("{wide}s2-space-held"))?;
    studio.let_go("space");
    studio.go_on(1500);
    both(studio, &format!("{wide}s3-let-go"))?;
    studio.key("enter");
    studio.go_on(900);
    studio.key("escape");
    studio.go_on(600);
    studio.act(ToggleReadingMode);
    studio.go_on(600);
    both(studio, &format!("{wide}s4-written-again"))?;

    studio.act(ToggleReadingMode);
    studio.read(&notes.join("Struck.md"))?;
    studio.go_on(600);
    let formula = studio.formula(0);
    studio.click(formula.center());
    studio.go_on(300);
    studio.key("space");
    studio.go_on(1500);
    both(studio, &format!("{wide}s5-struck-row"))?;
    studio.let_go("space");
    Ok(())
}

/// What Space says of the rows of a note, and what the agent says of one.
fn rows(studio: &mut Studio, notes: &Path, wide: &str) -> Result<()> {
    let both = |studio: &mut Studio, name: &str| both(studio, &format!("{wide}{name}"));
    // Chooses a row of the second formula, unless it is chosen already, and holds Space on it.
    let hold_on = |studio: &mut Studio, row: usize| {
        let formula = studio.formula(1);
        let share = [0.14, 0.43, 0.8][row];
        studio.click(point(
            formula.right() - px(3.),
            formula.top() + formula.size.height * share,
        ));
        studio.go_on(300);
        studio.key("space");
        studio.go_on(1500);
    };
    let free = |studio: &mut Studio| {
        studio.let_go("space");
        studio.go_on(600);
        studio.key("escape");
        studio.go_on(600);
    };

    studio.read(&notes.join("Crate.md"))?;
    hold_on(studio, 1);
    both(studio, "r1-nothing-noted")?;
    free(studio);
    hold_on(studio, 0);
    both(studio, "r2-the-words-over-it")?;
    free(studio);

    let says = "Both parts hold the mass $m$, so it is taken out in front of $(g + a)$.";
    let reply = Ok(AgentReply::Says {
        name: None,
        text: says.into(),
    });
    let stand_in = Rc::new(StandIn(Rc::new(RefCell::new(reply))));
    studio.cx.update(|cx| {
        set_answerer(stand_in, cx);
        on_open_chat(cx, Rc::new(|_, _, _| {}));
    });
    hold_on(studio, 1);
    both(studio, "r3-the-agent-is-offered")?;
    studio.key("enter");
    studio.let_go("space");
    studio.go_on(700);
    both(studio, "r4-asks")?;
    studio.go_on(2600);
    both(studio, "r5-answer")?;
    studio.key("enter");
    studio.go_on(900);
    both(studio, "r6-just-kept")?;
    studio.key("escape");
    studio.go_on(600);
    studio.key("escape");
    studio.go_on(600);
    hold_on(studio, 1);
    both(studio, "r7-kept-by-space")?;
    free(studio);

    studio.read(&notes.join("Named.md"))?;
    studio.go_on(600);
    hold_on(studio, 1);
    studio.go_on(2500);
    both(studio, "r8-a-kept-sign-among-the-names")?;
    free(studio);

    studio.read(&notes.join("Moved.md"))?;
    studio.go_on(600);
    let formula = studio.formula(1);
    studio.click(formula.bottom_right() - point(px(3.), px(12.)));
    // The second row goes under the top.
    studio.scroll(f32::from(px(29.) - formula.center().y));
    studio.go_on(600);
    studio.key("space");
    studio.go_on(1500);
    both(studio, "r9-the-row-above-is-off")?;
    Ok(())
}

fn main() -> Result<()> {
    let folder = std::env::args().nth(1).context("asked_stills <folder>")?;
    let folder = PathBuf::from(folder);
    let notes = folder.join("notes");
    std::fs::create_dir_all(&folder)?;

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
        suzuri_study::init(cx);
        suzuri_asked::init(cx);
        let keymap = settings::DEFAULT_KEYMAP_PATH;
        let keys = settings::KeymapFile::load_asset_allow_partial_failure(keymap, cx);
        cx.bind_keys(keys.expect("the default keymap"));
    });

    let study = json!({ "study": 1, "list": [r"\tau  time for most of the way down"] });
    let fs = FakeFs::new(cx.background_executor().clone());
    let files = json!({
        "Plate.md": NOTE,
        "Plate.study": study.to_string(),
        "Beam.md": BEAM,
        "Springs.md": SPRINGS,
        "Tank.md": tank(),
        "Tank.study": TANK_STUDY,
        "Crate.md": crate_note(),
        "Crate.study": r#"{"study": 1}"#,
        "Named.md": crate_note(),
        "Named.study": crate_study(),
        "Moved.md": crate_note(),
        "Moved.study": CRATE_STEP,
        "Struck.md": STRUCK,
    });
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

    let part = std::env::args().nth(2);
    let is_narrow = part.as_deref() == Some("narrow");
    let is_margin = part.as_deref() == Some("margin");
    let is_agent = part.as_deref() == Some("agent");
    let is_agent_narrow = part.as_deref() == Some("agent-narrow");
    let is_row = part.as_deref() == Some("row");
    let is_row_narrow = part.as_deref() == Some("row-narrow");
    let is_aside = part.as_deref() == Some("aside");
    let is_aside_narrow = part.as_deref() == Some("aside-narrow");
    let size = if is_narrow {
        size(px(640.), px(720.))
    } else if is_agent_narrow || is_row_narrow || is_aside_narrow {
        size(px(700.), px(720.))
    } else if is_agent || is_row || is_aside {
        size(px(1280.), px(720.))
    } else if is_margin {
        size(px(1320.), px(614.))
    } else {
        size(px(1252.), px(614.))
    };
    let window = cx.open_window(size, |window, cx| {
        cx.new(|cx| MultiWorkspace::test_new(project, window, cx))
    })?;
    cx.run_until_parked();
    let mut studio = Studio {
        cx,
        window,
        folder,
        note: None,
    };
    studio.wear("Suzuri Dark");
    let hold = HOLD.as_millis() as u64;
    if is_row || is_row_narrow {
        return rows(&mut studio, &notes, if is_row { "" } else { "narrow-" });
    }
    if is_aside || is_aside_narrow {
        return aside(&mut studio, &notes, if is_aside { "" } else { "narrow-" });
    }
    if is_margin {
        studio.read(&notes.join("Tank.md"))?;
        studio.go_on(600);
        studio.keep("m1-kept.png")?;
        let formula = studio.formula(1);
        studio.point_at(formula.center());
        studio.key("space");
        studio.go_on(hold + 1500);
        studio.keep("m2-a-reason-comes.png")?;
        studio.key("enter");
        studio.let_go("space");
        studio.key("?");
        studio.key("r");
        studio.key("enter");
        studio.go_on(1200);
        studio.keep("m3-asked-beside-the-look.png")?;
        studio.key("escape");
        studio.key("escape");
        studio.key("escape");
        studio.go_on(1200);
        studio.keep("m4-the-page-again.png")?;
        return Ok(());
    }
    if part.as_deref() == Some("derivative") {
        studio.read(&notes.join("Beam.md"))?;
        for theme in ["dark", "light"] {
            if theme == "light" {
                studio.wear("Suzuri Light");
            }
            let formula = studio.formula(0);
            studio.point_at(formula.center() + point(px(3.), px(0.)));
            studio.point_at(formula.center());
            studio.key("?");
            studio.key("tab");
            studio.go_on(600);
            studio.keep(&format!("d1-the-whole-is-lit-{theme}.png"))?;
            studio.key("enter");
            studio.go_on(1200);
            studio.keep(&format!("d2-in-general-{theme}.png"))?;
            studio.key("shift-tab");
            studio.go_on(600);
            studio.keep(&format!("d3-the-letter-is-lit-{theme}.png"))?;
            studio.key("escape");
            studio.go_on(600);
            studio.keep(&format!("d4-the-row-stays-chosen-{theme}.png"))?;
            studio.key("escape");
            studio.go_on(600);
        }
        return Ok(());
    }
    if is_agent || is_agent_narrow {
        let next = Rc::new(RefCell::new(Ok(AgentReply::Unsure)));
        let stand_in = Rc::new(StandIn(next.clone()));
        studio.cx.update(|cx| {
            set_answerer(stand_in, cx);
            // Only its line is drawn here.
            on_open_chat(cx, Rc::new(|_, _, _| {}));
        });
        studio.read(&notes.join("Springs.md"))?;
        let says = AgentReply::Says {
            name: Some("displacement of node 2".into()),
            text: "The displacement of node 2, the unknown the rows are solved for.".into(),
        };
        // Later than any picture is made.
        let tomorrow = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64
            + 24 * 3600;
        let limit = Problem::Limit {
            until: Some(tomorrow),
        };
        // What the agent said is remembered for as long as this runs, so each answer comes after
        // the errors, and in both themes at once.
        let replies = [
            ("not-installed", Err(Problem::NotInstalled)),
            ("not-signed-in", Err(Problem::SignedOut)),
            ("offline", Err(Problem::Offline)),
            ("limit", Err(limit)),
            ("no-answer", Err(Problem::Busy)),
            ("answer", Ok(says)),
            // About the first sign.
            ("unsure", Ok(AgentReply::Unsure)),
        ];
        let wide = if is_agent { "" } else { "narrow-" };
        let both = |studio: &mut Studio, name: &str| -> Result<()> {
            for (theme, title) in [("light", "Suzuri Light"), ("dark", "Suzuri Dark")] {
                studio.wear(title);
                studio.go_on(200);
                studio.keep(&format!("{wide}{name}-{theme}.png"))?;
            }
            Ok(())
        };
        let formula = studio.formula(1);
        for (index, (name, reply)) in replies.iter().enumerate() {
            *next.borrow_mut() = reply.clone();
            studio.point_at(formula.center() + point(px(3.), px(0.)));
            studio.point_at(formula.center());
            studio.key("?");
            if *name != "unsure" {
                studio.key("tab");
            }
            studio.key("enter");
            studio.go_on(700);
            if index == 0 {
                both(&mut studio, "a-offers")?;
            }
            studio.key("enter");
            if index == 0 {
                studio.go_on(700);
                both(&mut studio, "a0-asks")?;
            }
            studio.go_on(2600);
            both(&mut studio, &format!("a{}-{name}", index + 1))?;
            if *name == "answer" {
                studio.key("enter");
                studio.go_on(600);
                both(&mut studio, "k1-just-kept")?;
                studio.key("escape");
                studio.key("?");
                studio.key("tab");
                studio.key("enter");
                studio.go_on(600);
                both(&mut studio, "k2-kept-before")?;
                studio.key("escape");
                studio.act(editor::actions::Undo);
            }
            studio.key("escape");
            studio.go_on(600);
        }
        return Ok(());
    }
    studio.read(&notes.join("Plate.md"))?;
    if is_narrow {
        let formula = studio.formula(0);
        studio.point_at(formula.center());
        studio.key("?");
        for key in ["T", "_", "a"] {
            studio.key(key);
        }
        studio.key("enter");
        studio.go_on(1200);
        studio.keep("n1-answer-at-the-foot.png")?;
        studio.key("enter");
        studio.go_on(900);
        studio.keep("n2-kept.png")?;
        return Ok(());
    }

    let formula = studio.formula(0);
    studio.point_at(formula.center());
    studio.key("?");
    studio.go_on(500);
    studio.keep("01-asked.png")?;
    for key in ["T", "_", "a"] {
        studio.key(key);
    }
    studio.keep("02-typed.png")?;
    studio.key("enter");
    studio.go_on(240);
    studio.keep("03-on-the-way-to-its-place.png")?;
    studio.go_on(1000);
    studio.keep("04-answer.png")?;
    studio.key("space");
    studio.go_on(hold + 700);
    studio.keep("05-space-held.png")?;
    studio.let_go("space");
    studio.go_on(600);
    studio.key("enter");
    studio.go_on(900);
    studio.keep("06-kept.png")?;

    studio.wear("Suzuri Light");
    // The rate stands for nothing the note says.
    studio.key("?");
    studio.key("q");
    studio.key("enter");
    studio.go_on(900);
    studio.keep("07-silent-by-day.png")?;
    studio.key("escape");
    studio.go_on(400);
    // The next one the page has to be turned for.
    studio.scroll(-160.);
    let last = studio.formula(2);
    // The first click chooses the row.
    for _ in 0..2 {
        studio.click(point(last.left() + px(4.), last.center().y));
    }
    studio.go_on(1200);
    studio.keep("08-clicked-by-day.png")?;
    studio.key("enter");
    studio.go_on(900);
    studio.keep("09-two-kept-by-day.png")?;
    let undo = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    studio.key(undo);
    studio.key(undo);
    studio.go_on(900);
    studio.keep("10-the-page-again-by-day.png")?;
    Ok(())
}
