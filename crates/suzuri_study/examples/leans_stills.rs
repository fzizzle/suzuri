//! Stills of what a line leans on coming to it, and of a result that one part of a note hands to
//! the next, in invented notes, by day and by night, drawn without any window on the screen: what
//! only the eye can judge. It also says whether the page is
//! the same after the look as before it, and how long a note with many formulas takes to be read.
//!
//! `cargo run -p suzuri_study --example leans_stills -- FOLDER`, from inside the checkout, which
//! it reads the assets from. `STILLS_WIDTH` is the width of the page, and `STILLS_THEME` is
//! `night` or `day` for only one of them. With `STILLS_STRUCK` only the rows with struck terms are
//! drawn, and one that the page cuts; with the start of the names of some of them, such as
//! `arrows`, only those.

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

    /// Its second part begins a page before the line that uses the result of the first one.
    const LONG_NOTE: &str = r"# A tank that runs empty

A round tank stands on a hill and has a small hole near its foot. We look for the time until it is empty.

## 1. Speed of the jet

The water at the top hardly moves, and at the hole it has no weight above it any more. What it had in height it has in speed:

$$v = \sqrt{2 g z} \tag{1}$$

The speed does not depend on how wide the hole is, nor on what is in the tank. Oil would leave as fast as water does, as long as it is not too thick to run.

A little less than this is measured, because the jet draws together behind the hole. For a round hole with a sharp edge about six tenths of its area are filled.

We leave that aside until the end, where one number takes care of it.

It is worth a look at the units: a height times the pull of the earth is the square of a speed, and the root of that is a speed again.

## 2. Time until it is empty

The level sinks, and with it the speed. So the jet is strong at first and thin at the end, and the last hand of water takes longer than all the others.

We could wait for it with a watch. It is easier to ask how much the level sinks in a short while, and to add that up from the full tank to the empty one.

The first litre is gone in a moment. When the level is a hand above the hole, the same litre takes many times as long, and one begins to think that nothing moves any more.

A pump would keep its pace, and with it the sum would be a plain division. Here the water has to push itself out, and it pushes less and less.

We therefore cannot take the speed at the start for the whole time, and not that at the end either. What lies between them will come out of the sum by itself.

Nor is half the speed right without a reason. It happens to be so for a tank with upright walls, as will be seen, and for no other.

It helps to think of the tank as a pile of thin sheets of water. Each of them goes out in its own time, and the times are added up.

The sheets are thin enough when the speed hardly changes while one of them goes out.

Two areas count here. That of the tank is large, and we call it $A$. That of the hole is small, and we call it $a$. Only how many times the one goes into the other will matter.

The tank is round, and its walls stand upright. For a tank that is wider at the top the same thought holds, but then the area belongs to the level and has to stay with it while we add up.

Nothing flows in from above. If it did, there would be a level at which as much comes in as goes out, and the tank would never be empty.

In a real tank the water turns before it leaves, as in a bath. That slows it a little, and a cross of two thin plates over the hole is enough to stop it.

The hole is taken to be sharp and thin. With a short pipe in its place more water comes through, because the jet has room to spread again before it leaves.

The level is always measured from the middle of the hole. For a small hole it does not matter whether one means its middle or its edge, except at the very end.

Heat plays no part. Warm water runs a little more easily, but the difference is lost among all that we have left out.

With that said, the tank can be written down in one line, and the rest is adding up.

What the tank loses goes through the hole:

$$A \, \frac{dz}{dt} = - a \, v$$

With the speed (1) only the level is left in it, and it can be added up:

$$T = \frac{A}{a} \sqrt{\frac{2 h}{g}} \tag{2}$$

A tank that is four times as high takes only twice as long.

The time goes with the area of the tank, as one would think, and against that of the hole.

If the jet draws together, the hole counts for less than it is, and the time is longer by as much.

For a barrel of the height of a man and a hole as wide as a thumb it comes to some minutes.
";

    const LONG_STUDY: &str = r#"{"study": 1, "uses": [
        {"from": "v = \\sqrt{2 g z} \\tag{1}", "name": "the speed of the jet, from question 1", "at": [
            {"at": "With the speed (1)", "by": "(1)"}]}
    ]}"#;

    /// Rows with struck terms, the first with eight of them. The marks `@name{…}` are only for the
    /// second file.
    const STRUCK_NOTE: &str = r"# Heat through a wall

A wall keeps the warmth of a room in. We look for the temperature $T$ inside of it.

## 1. What we take for granted

1. **Steady heat.** Nothing changes with time, so $\partial T/\partial t = 0$.
2. **A long wall.** Along the wall nothing changes: $\partial T/\partial x = 0$.
3. **A solid.** The stuff of the wall stays where it is, $v = w = 0$.
4. **A high wall.** From the floor to the roof all is the same, $\partial T/\partial z = 0$.
5. **No source of heat.** No wire and no pipe runs through it: $q = 0$.
6. **Nothing rubs.** So friction gives no warmth, $\Phi = 0$.

A real wall has corners and windows. Near them it is not as simple as this, but a step away from them it is.

The bricks and what is between them are taken as one stuff, with one number for how well it leads heat.

## 2. The whole balance

What a small cube of the wall takes up has come in through its six sides, or was made in it. With all that we know, most of it goes:

$$\rho c \left( @time{\cancel{\frac{\partial T}{\partial t}}} + @along{\cancel{u \frac{\partial T}{\partial x}}} + @solid{\cancel{v \frac{\partial T}{\partial y}}} + @solid{\cancel{w \frac{\partial T}{\partial z}}} \right) = \lambda \left( @long{\cancel{\frac{\partial^2 T}{\partial x^2}}} + @through{\frac{\partial^2 T}{\partial y^2}} + @high{\cancel{\frac{\partial^2 T}{\partial z^2}}} \right) + @source{\cancel{q}} + @rubs{\cancel{\Phi}}$$

Only the way through the wall is left:

$$@through{\frac{d^2 T}{d y^2}} = 0$$

So the temperature goes down evenly from the warm side to the cold one, whatever the wall is made of.

This is why a thick wall feels no colder in its middle than one would guess from its two sides.

## 3. A wall that is drying

While it dries, the water in it takes warmth away. For a thin layer the balance is short:

$$\cancel{c \frac{dT}{dt}}^{(1)} + @out{\cancel{k T_1}} + @out{\cancel{k T_2}} = \lambda T'' - r m$$

The water leaves at the rate $m$, and each gram of it takes the warmth $r$.

After some weeks nothing is left of this, and the wall is warmer by a degree or two.

## 4. A wall with a pipe in it

Here some of the reasons need many words, and there are eight terms in a row.

$$@time1{\cancel{\alpha_1 T_1}} + @long1{\cancel{\alpha_2 T_2}} + @solid1{\cancel{\alpha_3 T_3}} + @high1{\cancel{\alpha_4 T_4}} + @source1{\cancel{\alpha_5 T_5}} + @rubs1{\cancel{\alpha_6 T_6}} + @more1{\cancel{\alpha_7 T_7}} + @most1{\cancel{\alpha_8 T_8}} = 0$$

It is the same for a floor that is heated, only that the pipe is longer there.

What the pipe gives goes to both sides, and more of it to the cold one.

The room feels this only after some hours, because the bricks have to be warmed first.

A wooden wall would be quicker, but it would also be cold again sooner.

## 5. A wall in the sun

We only look at the outside.

> [!note] At noon
> The sun gives $s$ to each piece of it, and the air takes some away:
>
> $$@time2{\cancel{c \frac{dT}{dt}}} + @high2{\cancel{\lambda \frac{dT}{dz}}} + @air{b (T - T_0)} = s$$
>
> A white wall takes less than a dark one, but in both of them only the air is left:
>
> $$@air{b (T - T_0)} = s$$

In the evening it is the other way round, and the wall gives its warmth back.

## 6. A wall with a carpet on it

Now an arrow goes through each term, up to what makes it nothing.

$$c \Big( \cancelto{(1)}{\frac{\partial T}{\partial t}} + @carpet{\cancelto{\text{long}}{u \frac{\partial T}{\partial x}}} + \cancelto{(3)}{v \frac{\partial T}{\partial y}} + \cancelto{(3)}{w \frac{\partial T}{\partial z}} \Big) = @wool{\lambda \frac{\partial^2 T}{\partial y^2}} + \cancelto{(5)}{q}$$

The wool is one more thin wall:

$$@wool{\lambda \frac{d^2 T}{d y^2}} = 0$$

In the end the room does not know much of all this.

Only a window makes a difference that can be felt at once.
";

    fn struck_study() -> String {
        let row = |start: &str| {
            let rest = STRUCK_NOTE.split_once(start).map_or("", |(_, rest)| rest);
            format!("{start}{}", rest.split("$$").next().unwrap_or_default())
        };
        let (balance, drying, pipe) = (row(r"\rho c \left"), row(r"\cancel{c"), row("@time1"));
        let noon = row("@time2");
        let (through, air) = (row(r"@through{\frac{d^2"), "@air{b (T - T_0)} = s");
        let short = plain(&drying);
        let (carpet, wool) = (row(r"c \Big("), row(r"@wool{\lambda \frac{d^2"));
        let arrows = plain(&carpet);
        serde_json::json!({
            "study": 1,
            "list": [r"\lambda  how well the wall leads heat", r"\rho  how heavy it is"],
            "rows": [{"row": balance}, {"row": drying}, {"row": pipe}, {"row": noon},
                {"row": through}, {"row": air}, {"row": carpet}, {"row": wool}],
            "uses": [
                {"from": "**Steady heat.**", "at": [
                    {"at": "@time"}, {"at": "@time1"}, {"at": "@time2"}, {"at": short, "by": "(1)"},
                    {"at": arrows, "by": "(1)"}]},
                {"from": "**A long wall.**", "at": [
                    {"at": "@along"}, {"at": "@long"}, {"at": "@long1"},
                    {"at": "@carpet"}]},
                {"from": "**A solid.**", "name": "Nothing flows", "at": [
                    {"at": "@solid"}, {"at": "@solid1"}, {"at": arrows, "by": "(3)"}]},
                {"from": "**A high wall.**", "at": [{"at": "@high"}, {"at": "@high1"}, {"at": "@high2"}]},
                {"from": "**No source of heat.**", "at": [{"at": "@source"}, {"at": "@source1"},
                    {"at": arrows, "by": "(5)"}]},
                {"from": "**Nothing rubs.**", "at": [{"at": "@rubs"}, {"at": "@rubs1"}]},
                {"from": "A real wall has corners and windows.", "name": "the same on both sides",
                    "at": [{"at": "@out"}]},
                {"from": "The bricks and what is", "name": "one stuff",
                    "at": [{"at": short}]},
                {"from": "What a small cube of the wall", "at": [{"at": "@more1"}]},
                {"from": "This is why a thick wall", "at": [{"at": "@most1"}]},
            ]
        })
        .to_string()
    }

    /// A row with struck terms that is too wide to stand beside its reason, so the page cuts it.
    const CUT_NOTE: &str = r"# A tank

1. **Steady.** Nothing changes with time.
2. **Closed.** Nothing leaks.

LINES

**Step 1.** What comes in goes out:

$$
x = y \tag{1}
$$

**Step 2.** Put in all of its parts:

$$
y = 1000 c + 2000 c + 3000 c + @time{\cancel{4000 a}} + 100 c = r + 6000 s + @leak{\cancel{5 b}} + 7000 s \tag{2}
$$

It holds for the whole day.

LINES
";

    fn cut_note() -> String {
        let lines = (1..30).map(|day| format!("On day {day} the level was read at noon.\n\n"));
        CUT_NOTE.replace("LINES", &lines.collect::<String>())
    }

    fn cut_study() -> String {
        let row = CUT_NOTE.split("$$").nth(3).unwrap_or_default().trim();
        serde_json::json!({
            "study": 1,
            "rows": [{"row": row}],
            "uses": [
                {"from": "**Steady.**", "at": [{"at": "@time"}]},
                {"from": "**Closed.**", "at": [{"at": "@leak"}]},
            ]
        })
        .to_string()
    }

    /// The text without the marks `@name{…}`.
    fn plain(marked: &str) -> String {
        let mut text = String::new();
        // For each brace that is open, whether it is that of a mark.
        let mut open = Vec::new();
        let mut signs = marked.chars();
        while let Some(sign) = signs.next() {
            match sign {
                '@' => {
                    signs.by_ref().find(|sign| *sign == '{');
                    open.push(true);
                }
                '{' => {
                    open.push(false);
                    text.push(sign);
                }
                '}' if open.pop() == Some(true) => {}
                _ => text.push(sign),
            }
        }
        text
    }

    /// The words above a row, how far down the page they are brought, and whether Tab is pressed
    /// when all is there.
    const STRUCK_SCENES: [(&str, &str, f32, bool); 7] = [
        ("eight", "What a small cube", 0.42, false),
        ("shared", "While it dries", 0.45, true),
        ("below", "While it dries", 0.0, false),
        ("too-much", "Here some of the", 0.42, true),
        ("callout", "The sun gives", 0.4, false),
        ("arrows", "Now an arrow goes", 0.42, false),
        ("arrows-below", "Now an arrow goes", 0.0, false),
    ];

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
        note: String,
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
        let only = std::env::var("STILLS_THEME").ok();
        for (theme, file) in [("Suzuri Dark", "night"), ("Suzuri Light", "day")] {
            if only.as_ref().is_some_and(|only| only != file) {
                continue;
            }
            if let Ok(wanted) = std::env::var("STILLS_STRUCK") {
                let is_wanted = |name: &str| wanted == "1" || name.starts_with(&wanted);
                let note = plain(STRUCK_NOTE);
                let mut desk = Desk::open(theme, width, &note, &struck_study())?;
                for (name, words, down, has_tab) in STRUCK_SCENES {
                    if !is_wanted(name) {
                        continue;
                    }
                    let still = desk.struck(name, words, down, has_tab, file)?;
                    still.save(folder.join(format!("{name}-{file}-{width}.png")))?;
                }
                if !is_wanted("cut") {
                    continue;
                }
                let mut desk = Desk::open(theme, width, &plain(&cut_note()), &cut_study())?;
                let still = desk.struck("cut", "Put in all of its", 0.42, true, file)?;
                still.save(folder.join(format!("cut-{file}-{width}.png")))?;
                continue;
            }
            let mut desk = Desk::open(theme, width, LONG_NOTE, LONG_STUDY)?;
            let handed = sheet(&desk.handed(file)?);
            handed.save(folder.join(format!("carried-{file}-{width}.png")))?;
            let mut desk = Desk::open(theme, width, NOTE, STUDY)?;
            let mut rows = Vec::new();
            for (name, at, times) in &SCENES {
                rows.push(desk.scene(name, at, times, file)?);
            }
            sheet(&rows).save(folder.join(format!("leans-{file}-{width}.png")))?;
        }
        if std::env::var_os("STILLS_STRUCK").is_none() {
            read_many();
        }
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
        fn open(theme: &'static str, width: f32, note: &str, study: &str) -> Result<Self> {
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
            let files = serde_json::json!({ "pump.md": note, "pump.study": study });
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
            let mut desk = Self {
                cx,
                window,
                editor,
                note: note.to_string(),
            };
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

        /// Scrolls until the words are this far down the page.
        fn go_to(&mut self, words: &str, down: f32) -> Result<()> {
            let start = self.note.find(words).context("the words are in the note")?;
            let editor = self.editor.clone();
            for _ in 0..5 {
                self.cx.update(|cx| {
                    editor.update(cx, |editor, cx| {
                        let snapshot = editor.buffer().read(cx).snapshot(cx);
                        let start = snapshot.anchor_after(MultiBufferOffset(start));
                        editor.scroll_text_to_window_y(start, px(HEIGHT * down), cx);
                    });
                });
                self.frame()?;
            }
            Ok(())
        }

        /// Goes on as in the app, a frame at a time.
        fn run(&mut self, milliseconds: u64) -> Result<()> {
            for _ in 0..milliseconds / 16 {
                self.wait(16)?;
            }
            Ok(())
        }

        /// A result that waits, that goes to its line, and the place where it was found.
        fn handed(&mut self, theme: &str) -> Result<Vec<RgbaImage>> {
            let has_line = |desk: &mut Self| {
                let editor = desk.editor.clone();
                let start = LONG_NOTE.find("With the speed (1)").unwrap_or(0);
                desk.cx.update(|cx| {
                    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
                    let range = snapshot.anchor_after(MultiBufferOffset(start))
                        ..snapshot.anchor_before(MultiBufferOffset(start + 9));
                    !text_on_page(&editor, &range, cx).is_empty()
                })
            };
            let mut waits = Vec::new();
            let mut lands = Vec::new();
            for _ in 0..12 {
                self.key("space", true)?;
                self.key("space", false)?;
                self.frame()?;
                if has_line(self) {
                    for time in [16, 240, 320, 1500] {
                        self.run(time)?;
                        lands.push(self.shot()?);
                    }
                    break;
                }
                waits.clear();
                self.wait(230)?;
                self.run(96)?;
                waits.push(self.shot()?);
                self.run(400)?;
                waits.push(self.shot()?);
                self.run(1500)?;
                waits.push(self.shot()?);
            }
            let page = self.shot()?;
            let mut found = Vec::new();
            self.key("space", true)?;
            self.wait(180)?;
            for time in [48, 80, 600] {
                self.run(time)?;
                found.push(self.shot()?);
            }
            self.key("space", false)?;
            self.run(600)?;
            let back = self.shot()?;
            let differs = back.pixels().zip(page.pixels()).filter(|(a, b)| a != b);
            println!(
                "{theme} handed on: after letting go the page differs in {} pixels",
                differs.count()
            );
            Ok([waits, lands, found]
                .iter()
                .map(|row| {
                    let row = row.iter().map(half).collect::<Vec<_>>();
                    side_by_side(&row)
                })
                .collect())
        }

        /// A row with struck terms: before, on the way, all of it, what Tab brings, and closing.
        fn struck(
            &mut self,
            name: &str,
            words: &str,
            down: f32,
            has_tab: bool,
            theme: &str,
        ) -> Result<RgbaImage> {
            self.go_to(words, down)?;
            let start = self.note.find(words).context("the words are in the note")?;
            let editor = self.editor.clone();
            let position = self.cx.update(|cx| {
                let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
                let formulas = formulas_on_page(&editor, cx);
                let below = formulas.iter().find(|formula| {
                    use multi_buffer::ToOffset as _;
                    formula.range.start.to_offset(&snapshot).0 > start
                });
                below.map(|formula| formula.picture.center())
            });
            self.send(
                MouseMoveEvent {
                    position: position.context("the row is in sight")?,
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
            for time in [128, 128, 160, 1200] {
                self.run(time)?;
                stills.push(self.shot()?);
            }
            if has_tab {
                self.key("tab", true)?;
                self.key("tab", false)?;
                for time in [64, 800] {
                    self.run(time)?;
                    stills.push(self.shot()?);
                }
            }
            self.key("space", false)?;
            self.run(64)?;
            stills.push(self.shot()?);
            self.run(400)?;
            let after = self.shot()?;
            let differs = after.pixels().zip(page.pixels()).filter(|(a, b)| a != b);
            println!(
                "{theme} {name}: after letting go the page differs in {} pixels",
                differs.count()
            );
            let stills = stills.iter().map(half).collect::<Vec<_>>();
            Ok(sheet(
                &stills.chunks(2).map(side_by_side).collect::<Vec<_>>(),
            ))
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
                    self.go_to(words, 0.4)?;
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
                    self.go_to("We put the lift", 0.4)?;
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
            let stills = stills.iter().map(half).collect::<Vec<_>>();
            Ok(sheet(
                &stills.chunks(3).map(side_by_side).collect::<Vec<_>>(),
            ))
        }
    }

    fn half(still: &RgbaImage) -> RgbaImage {
        let (width, height) = (still.width() / 2, still.height() / 2);
        imageops::resize(still, width, height, imageops::FilterType::Lanczos3)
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
