//! Stills of the moves of an invented note, by day and by night, drawn without any window on the
//! screen: what only the eye can judge. It also says whether the page is the same after the look
//! as before it.
//! With `STILLS_ROWS=1` it draws only the line beside the row that is meant, together with
//! `STILLS_BOOK=1` on a page that is set like a book: `rows-…` has each row as it is pointed at and
//! as it is chosen, and `page-…` the whole window.
//!
//! `cargo run -p suzuri_study --example study_stills -- FOLDER`, from inside the checkout, which
//! it reads the assets from. With `STILLS_BOOK=1` it draws a derivation that is set like a page of
//! a book instead, and a step whose reason is out of sight. `STILLS_WIDTH` is the width of the
//! window, `STILLS_THEME` is `night` or `day` for only one of them, and `STILLS_SHELF=1` leaves
//! out all but the names of fractions. `STILLS_CASES=1` draws only `case-…`: whole pages of a worked
//! exercise while one of its rows is looked at.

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
        KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent,
        MouseUpEvent, Pixels, Point, UpdateGlobal as _, WindowHandle, point, px, size,
    };
    use image::{Rgba, RgbaImage, imageops};
    use language::{Language, LanguageRegistry};
    use markdown_live_preview::{
        FormulaOnPage, figures_on_page, formulas_on_page, reading::ToggleReadingMode, text_on_page,
    };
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

    const NAMED: &str = r"# A falling ball

## The forces on it

$$
m a = m g - \tfrac{1}{2} \rho C_d A v^2
$$

The air pushes back harder the faster the ball falls, until the two sides are even.

## How much it warms

$$
Q = m c \, \Delta T
$$

A kilogram of water asks for more heat than a kilogram of iron.

## In a box

> [!note] Its energy
> $$
> E = \tfrac{1}{2} m v^2
> $$
>
> Twice as fast is four times as much.

## The two pulls on it

![pulls|260](FIGURE)

$$
W - D = M u
$$

The ball falls faster until the two arrows are as long as each other.
";

    const FIGURE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 260 190" width="260" height="190">
  <g id="ball"><circle cx="130" cy="95" r="22" fill="#8a8f98" fill-opacity=".35" stroke="#8a8f98" stroke-width="2"/></g>
  <g id="weight"><path d="M130 117V166" stroke="#8a8f98" stroke-width="3" fill="none"/><path d="M123 164L130 180L137 164z" fill="#8a8f98"/></g>
  <g id="drag"><path d="M130 73V34" stroke="#8a8f98" stroke-width="3" fill="none"/><path d="M123 36L130 20L137 36z" fill="#8a8f98"/></g>
  <text id="said-weight" x="146" y="160"/>
  <text id="said-drag" x="146" y="40"/>
  <text id="said-ball" x="164" y="99"/>
</svg>"##;

    const NAMES: &str = r#"{"study": 1,
    "list": [
        "m  mass of the ball  value: $2\\,\\text{kg}$",
        "a  how fast its speed changes",
        "g  pull of the earth  value: $9.8\\,\\text{m/s}^2$",
        "\\rho  how heavy the air is  sub: for each cubic metre",
        "C_d  how blunt the shape is",
        "A  area it shows the wind",
        "v  its speed  value: $12\\,\\text{m/s}$",
        "@drag  push of the air, upward  sub: grows with the square of the speed",
        "Q  heat that goes in",
        "c  heat that one kilogram takes to get one degree warmer",
        "\\Delta T  how much warmer it gets",
        "E  energy of its motion",
        "W  its weight, down  fig: weight  value: $19.6\\,\\text{N}$",
        "D  push of the air, up  fig: drag  value: $4\\,\\text{N}$",
        "M  the mass that is pulled  fig: ball",
        "u  how fast its speed grows"
    ],
    "rows": [
        {"row": "m a = m g - @drag{\\tfrac{1}{2} \\rho C_d A v^2}"}
    ]}"#;

    /// A derivation that is set like a page of a book: a reason beside its formula, one that the
    /// page cuts, one under its reason, and an answer without its box.
    const BOOK: &str = r"# Filling a tank

Two pipes bring water in, and a little of it leaks away again.

**Step 1.** Both pipes count:

$$
q = a + b \tag{1}
$$

**Step 2.** Put in what each of the two is:

$$
q = a + b = 1000 k + 2000 k + 3000 k + 4000 k = r + 5000 s + 6000 s + 7000 s + 8000 s \tag{2}
$$

**Step 3.** The four parts of the second pipe have the same pressure behind them, so they can be taken together, and what is left over is the leak that was there from the start:

$$
q = r + 26000 s \tag{3}
$$

**Step 4.** Only this is left:

$$
\boxed{q = 9 t}
$$

That is enough for the garden.
";

    const BOOK_STUDY: &str = r#"{"study": 1,
    "list": [
        "q  all the water of one hour",
        "a  what the first pipe brings",
        "b  what the second pipe brings",
        "k  pressure in the first pipe",
        "r  the leak",
        "s  pressure in the second pipe",
        "t  one hour"
    ],
    "rows": [
        {"row": "@1{q} = @2{a} + @3{b} \\tag{1}"},
        {"row": "@1{q} = @2{a} + @3{b} = 1000 k + 2000 k + 3000 k + 4000 k = @4{r} + @5{5000 s + 6000 s + 7000 s + 8000 s} \\tag{2}", "why": "Put in what each of the two is"},
        {"row": "@1{q} = @4{r} + @5{26000 s} \\tag{3}", "why": "they can be taken together"}
    ]}"#;

    /// Two rows whose reason stands after `DAYS` more lines, which is below the window.
    const FAR: &str = r"# A tank that leaks

What stays in the tank is what came in without what went out.

$$
\begin{aligned}
q - a &= \frac{b}{2} \\
q &= \frac{b}{2} + a
\end{aligned}
$$

";
    const DAYS: usize = 60;
    const FAR_END: &str = "Carry $a$ across to the other side.\n";

    const FAR_STUDY: &str = r#"{"study": 1, "rows": [
        {"row": "\\begin{aligned} @1{q} - @2{a} &= @3{\\frac{b}{2}}"},
        {"row": "@1{q} &= @3{\\frac{b}{2}} + @2{a} \\end{aligned}", "why": "carry $a$ across to the other side", "under": 2}
    ]}"#;

    const FAR_LOOKS: [Look; 1] = [("far", 0, &[(700, false), (1900, false)])];

    /// Names over a row and under it: the signs of a numerator are shut in from below.
    const SHELF: &str = r"# A shelf between two walls

The shelf lies on two brackets, one at each wall. It carries books along all of its length, about as many on each metre as on the next.

Neither bracket is nearer to the books than the other, so each of them carries half.

$$
R = \frac{qL}{2}
$$

A board on its edge bends far less than the same board laid flat, although it is no heavier.

What counts is how high it stands, and that three times over.

$$
I = \frac{b h^3}{12} = 7
$$

Between the brackets the shelf sinks a little, most of all half way.

How far it sinks at each place follows from the load on it and from what holds it at the ends.

$$
E I w(x) = \frac{q}{24} x^4 - \frac{q L}{12} x^3
$$

What is left is shared out once more, in parts that are themselves shares.

There is one name for each of them.

$$
a = \frac{b}{\frac{c}{d}}
$$

That is all there is to know about a shelf.
";

    /// The first row once more, where nothing stands over it.
    const SHELF_TOP: &str = r"$$
R = \frac{qL}{2}
$$

Neither bracket is nearer to the books than the other, so each of them carries half.
";

    /// And beside its reason, like in a book.
    const SHELF_BOOK: &str = r"# A shelf between two walls

The shelf lies on two brackets, one at each wall. It carries books along all of its length, about as many on each metre as on the next.

**Step 1, share the load.** Neither bracket is nearer to the books, so by symmetry each of them carries one half of all that lies on the shelf:

$$
R = \frac{qL}{2}
$$

**Step 2, say what holds it.** The board on its edge has this second moment:

$$
I = \frac{b h^3}{12} \tag{4}
$$

**Step 3.** What is left is shared once more:

$$
a = b c
$$

A board on its edge bends far less than the same board laid flat, although it is no heavier.
";

    const SHELF_NAMES: &str = r#"{"study": 1, "list": [
        "R  what each bracket carries",
        "q  load on each metre of shelf  value: $0.3\\,\\text{kN/m}$",
        "L  length between the brackets  value: $1.2\\,\\text{m}$",
        "I  how much its shape resists bending",
        "b  how wide the board is  value: $18\\,\\text{mm}$",
        "h  how high the board is  value: $200\\,\\text{mm}$",
        "E  how stiff the wood is",
        "w  how far it sinks",
        "x  how far from the left wall",
        "a  what each of them gets",
        "c  the first share",
        "d  the second share"
    ], "rows": []}"#;

    /// Reasons of two and of three lines beside a row, the last one with no room for it.
    const REASONS: &str = r"# A shelf between two walls

**Step 1, share the load.** Neither bracket is nearer to the books, so each carries one half of it:

$$
R = \frac{\frac{qL}{2}}{1 + \frac{c}{d}}
$$

**Step 2, let them sink.** Both ends give way a little, the one on the softer wall more than the other, and the board takes that from the load:

$$
R = \frac{\frac{q L}{k} + \frac{s t}{u}}{1 + \frac{c}{d}}
$$

A board on its edge bends far less than the same board laid flat, although it is no heavier.
";

    const REASONS_NAMES: &str = r#"{"study": 1, "list": [
        "R  what each bracket carries",
        "q  load on each metre of shelf  value: $0.3\\,\\text{kN/m}$",
        "L  length between the brackets  value: $1.2\\,\\text{m}$",
        "k  how stiff the wall is",
        "s  how far it sinks",
        "t  how long it lies there",
        "u  what the winter adds",
        "c  the first share",
        "d  the second share"
    ], "rows": []}"#;

    /// Coloured boxes over a row and under it.
    const BOXES: &str = r"# A shelf between two walls

The shelf lies on two brackets, one at each wall.

> [!tip] Over the row
> Neither bracket is nearer to the books than the other. They push back from below, and each of them takes one half of it.

$$
R = \frac{qL}{2}
$$

> [!warning] Under the row
> Only while there are as many books on each metre.
>
> So look at the books first.

And that is all.
";

    /// What no name reaches stays, on the page and in a box around the row.
    const LONG_PAGE: &str = r"# A shelf between two walls

The shelf lies on two brackets, one at each wall.

> [!tip] Far above
> Neither bracket is nearer to the books than the other.

It carries books along all of its length, about as many on each metre as on the next.

So each of them carries half.

$$
R = \frac{qL}{2}
$$

A board on its edge bends far less than the same board laid flat, although it is no heavier.

$$
\begin{aligned}
c &= d \\
e &= f \\
a &= b c \\
g &= h \\
i &= j
\end{aligned}
$$

> [!note] In a box
> What counts is how high it stands, and that three times over.
>
> $$
> I = \frac{b h^3}{12}
> $$
>
> The first line under it says how wide the board is.
>
> The second one says how high it is.
>
> The third one says that this is all.
>
> The fourth one is far from the row.

What is left is shared out once more.
";

    /// Rows close to each other, with marks over their signs.
    const DOTS: &str = r"# A board that swings

It sinks and comes back, and each row says how fast that goes:

$$
\begin{aligned}
w &= \frac{a}{b} \\
\ddot{w} &= \frac{\dot{\bar{p}}'}{\underline{h}_j} + \hat{y}'' + \dot{\Theta} \\
\dot{v} &= \frac{\bar{c}}{\dot{d}} + \vec{y}
\end{aligned}
$$

After a while it lies still.
";

    const DOTS_NAMES: &str = r#"{"study": 1, "list": [
        "w  how far it sinks",
        "a  the first part",
        "b  the second part",
        "\\ddot{w}  how fast its speed changes",
        "\\dot{\\bar{p}}'  what the books do",
        "\\dot{\\Theta}  how fast it turns",
        "\\dot{v}  what is left of it",
        "\\bar{c}  the first share",
        "\\dot{d}  the second share"
    ], "rows": []}"#;

    /// An exercise as it is worked out in a note, with its reasons beside the rows.
    const EXERCISE: &str = r"![pulls|260](FIGURE)

1. Find what each bracket carries.
2. Find how far the board sinks.

> [!info] What is taken for granted
> 1. **Two brackets.** The board lies on both of them.
> 2. **Books everywhere.** The same $q$ on every metre.
> 3. **A thin board**, so $w$ stays small.

## 1. What the brackets carry

**Step 1, share the load.** Neither bracket is nearer, so each carries half:

$$
R = \frac{qL}{2}
$$

**Step 2, cut the board at $x$.** Take moments about the cut:

$$
M = R\,x - q\,x\cdot\frac{x}{2}
$$

**Step 3, insert $R$.** Sagging counts positive:

$$
M = \frac{q x}{2}\,(L-x) \tag{1}
$$

## 2. How far it sinks

**Step 1, find the section.** It is a rectangle, bending about its middle:

$$
I = \frac{b h^3}{12} = 7.12\times 10^{-5}\ \text{m}^4
$$

**Step 2, find the stiffness.** The board bends as stiffly as the product of the two:

$$
S = 11.0\times 10^9 \times 7.12\times 10^{-5} = 783\ \text{kN}\,\text{m}^2
$$

Put the middle of the board into the shape (1):

$$
w = \frac{5\,q\,L^4}{384\,E I}
$$

**Step 3, insert the numbers.** All in newtons and metres:

$$
w = \frac{5 \times 3000 \times 4.00^4}{384 \times 783\,000} = 12.8\ \text{mm}
$$

**Ans.** The limit is $L/300 = 13.3\ \text{mm}$, so the board is stiff enough.
";

    const EXERCISE_NAMES: &str = r#"{"study": 1, "list": [
        "R  reaction of each bracket",
        "q  load on each metre of shelf  value: 3.00 kN/m",
        "L  span between the two walls  value: 4.00 m",
        "x  distance from the left bracket",
        "M  bending moment",
        "w  deflection, counted downward",
        "E  Young's modulus of the timber  value: 11.0 GPa",
        "I  second moment of area of the section"
    ], "rows": []}"#;

    /// Many names, a diameter, a long name near the top, and two products of the same signs.
    const CROWDED: &str = r"## Pipes

$$
Q = \frac{\pi d^2 L}{4}
$$

Water fills them all:

$$
a + b + c + d + e + f = g + h + i + j + k + l
$$

The two sides are the same:

$$
x\,z + y = z\,x
$$
";

    const CROWDED_NAMES: &str = r#"{"study": 1, "list": [
        "Q  water in the pipe",
        "L  length of the pipe from the tank to the last tap in the house  value: 12.0 m",
        "a  first pipe  sub: at the door  value: 1.0 m", "b  second pipe  value: 2.0 m",
        "c  third pipe  sub: under the stairs  value: 3.0 m", "d  inner width  value: 0.1 m",
        "e  fifth pipe  value: 5.0 m", "f  sixth pipe  sub: at the wall  value: 6.0 m",
        "g  seventh pipe  value: 7.0 m", "h  eighth pipe  sub: in the yard  value: 8.0 m",
        "i  ninth pipe  value: 9.0 m", "j  tenth pipe  sub: by the gate  value: 1.5 m",
        "k  eleventh pipe  value: 2.5 m", "l  twelfth pipe  sub: at the road  value: 3.5 m",
        "x  length", "z  height", "y  what is left", "@left  first area", "@right  second area"
    ], "rows": [{"row": "@left{x\\,z} + y = @right{z\\,x}"}]}"#;

    /// A row near the top of the page, under a heading.
    const HEADED: &str = r"## 1. What the brackets carry

**Step 1, share the load.** Neither bracket is nearer, so each carries half:

$$
R = \frac{qL}{2}
$$

**Step 2, cut the board at $x$.** Take moments about the cut:

$$
M = R\,x - q\,x\cdot\frac{x}{2}
$$
";

    /// Rows that follow from each other, with formulas in their reasons.
    const SOLVED: &str = r"# Two unknowns

Find $v$ from both rows with $a=1/2$:

$$
k u - a k v = P
$$

**Step 1, solve for $u$.** Take the first row and divide it by $k$.

$$
u = \frac{P}{k} + a v
$$

**Step 2, bring in the second row.** Put this $u$ into the second row.

$$
-a k \Big(\frac{P}{k} + a v\Big) + \frac{3 k}{2} v = 0
$$

Divide by $k$ and collect the terms with $v$.
";

    const SOLVED_STUDY: &str = r#"{"study": 1, "rows": [
        {"row": "@1{u} = @2{\\frac{P}{k}} + @3{a v}"},
        {"row": "-a k \\Big(@2{\\frac{P}{k}} + @3{a v}\\Big) + \\frac{3 k}{2} v = 0", "why": "Put this $u$ into the second row."}
    ]}"#;

    const SHELF_ROWS: [&str; 4] = ["shelf", "section", "sinks", "shares"];

    type Look = (&'static str, usize, &'static [(u64, bool)]);

    /// Which formula of the note is looked at, and the milliseconds after the look opened. Tab is
    /// pressed where it says so.
    const BOOK_LOOKS: [Look; 3] = [
        (
            "to-cut",
            1,
            &[
                (330, false),
                (700, false),
                (1060, false),
                (1900, false),
                (1950, true),
                (2430, false),
                (2450, true),
                (2930, false),
                (2950, true),
                (3430, false),
                (3450, true),
                (3930, false),
                (3950, true),
                (4430, false),
                (4450, true),
                (4930, false),
            ],
        ),
        (
            "from-cut",
            2,
            &[(330, false), (700, false), (1060, false), (1900, false)],
        ),
        ("answer", 3, &[(900, false), (950, true), (1900, false)]),
    ];

    /// What is looked at of the note of names.
    const NAMED_ROWS: [&str; 4] = ["forces", "heat", "boxed", "figure"];
    /// Milliseconds after the look opened; Tab is pressed where it says so.
    const NAMED_TIMES: [(u64, bool); 7] = [
        (260, false),
        (420, false),
        (900, false),
        (980, true),
        (1400, false),
        (1480, true),
        (1900, false),
    ];

    /// The names of the moves, in the order of the note.
    const MOVES: [&str; 4] = ["crosses", "power", "fades", "callout"];
    /// Milliseconds after the look opened.
    const TIMES: [u64; 6] = [330, 700, 1060, 1180, 1380, 1900];

    /// Every kind of row that can be chosen.
    const ROWS: &str = r"# A beam on two walls

Between the walls the beam carries its load alone, and a formula like $w = \frac{F}{b}$ can stand in a paragraph that is long enough for more than one line of the page.

$$
\begin{aligned}
T - mg &= ma \\
T &= ma + mg \\
\sigma &= \frac{T}{A} + \frac{M h}{2 I}
\end{aligned}
$$

Carry $mg$ across. Then what each of the walls has to hold:

$$
R = \frac{qL}{2}
$$

- One thing in a list, with $x$ in it
- and one without

> [!note] In a box
> The box has $u$ in its words, which are also long enough here to need a second line of the page.
>
> $$
> \begin{aligned}
> u + \frac{v}{2} &= w \\
> u &= w - \frac{v}{2}
> \end{aligned}
> $$
";

    const ROWS_STUDY: &str = r#"{"study": 1, "rows": [
        {"row": "\\begin{aligned} @1{T} - @2{mg} &= @3{ma}"},
        {"row": "@1{T} &= @3{ma} + @2{mg}", "why": "carry $mg$ across", "under": 2}
    ]}"#;

    /// Where a row is: by some of its words, or as a row of one of the formulas.
    enum At {
        Words(&'static str),
        Formula(usize, usize),
    }

    const ROWS_AT: [At; 8] = [
        At::Words("Between the walls"),
        At::Formula(0, 0),
        At::Formula(0, 1),
        At::Formula(0, 2),
        At::Formula(1, 0),
        At::Words("One thing"),
        At::Words("The box has"),
        At::Formula(2, 1),
    ];
    const BOOK_ROWS_AT: [At; 4] = [
        At::Formula(0, 0),
        At::Formula(1, 0),
        At::Formula(2, 0),
        At::Formula(3, 0),
    ];

    /// The line beside the row that is meant.
    fn rows(
        theme: &'static str,
        width: f32,
        is_book: bool,
        folder: &Path,
        file: &str,
    ) -> Result<()> {
        let (note, study, places) = if is_book {
            (BOOK, BOOK_STUDY, &BOOK_ROWS_AT[..])
        } else {
            (ROWS, ROWS_STUDY, &ROWS_AT[..])
        };
        let mut desk = Desk::open(theme, width, note, study, folder)?;
        let mut stills = Vec::new();
        for place in places {
            let row = desk.place_of(place)?;
            let around = |shot: &RgbaImage| {
                let at = |value: Pixels| (value.as_f32().max(0.) * 2.) as u32;
                let (left, top) = (at(row.left() - px(110.)), at(row.top() - px(26.)));
                let right = at(row.right() + px(60.)).min(shot.width());
                let bottom = at(row.bottom() + px(26.)).min(shot.height());
                imageops::crop_imm(shot, left, top, right - left, bottom - top).to_image()
            };
            let middle = point(
                row.left() + row.size.width.min(px(120.)) / 2.,
                row.center().y,
            );
            desk.point_to(middle)?;
            let pointed = desk.shot()?;
            desk.click(middle)?;
            let chosen = desk.shot()?;
            stills.push(sheet(&[around(&pointed), around(&chosen)]));
            if matches!(place, At::Formula(0, 1) | At::Formula(2, 0)) {
                chosen.save(folder.join(format!("page-{file}.png")))?;
            }
            desk.key("escape")?;
            desk.wait(300)?;
        }
        sheet(&stills).save(folder.join(format!("rows-{file}.png")))?;
        if is_book {
            return Ok(());
        }

        // The line is away while Space is held, and back after.
        let at = desk.place_of(&At::Formula(0, 1))?;
        let middle = point(at.left() + px(40.), at.center().y);
        desk.click(middle)?;
        desk.space(true)?;
        for _ in 0..130 {
            desk.wait(16)?;
        }
        let held = desk.shot()?;
        desk.space(false)?;
        desk.wait(100)?;
        desk.wait(400)?;
        let after = desk.shot()?;
        anyhow::ensure!(held != after, "Space shows nothing");
        held.save(folder.join(format!("page-{file}-held.png")))?;
        after.save(folder.join(format!("page-{file}-after.png")))?;
        Ok(())
    }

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
        let is_book = std::env::var_os("STILLS_BOOK").is_some();
        let only = std::env::var("STILLS_THEME").ok();
        let is_shelf = std::env::var_os("STILLS_SHELF").is_some();
        for (theme, file) in [("Suzuri Dark", "night"), ("Suzuri Light", "day")] {
            if only.as_ref().is_some_and(|only| only != file) {
                continue;
            }
            if std::env::var_os("STILLS_ROWS").is_some() {
                rows(theme, width, is_book, &folder, file)?;
                continue;
            }
            if is_book {
                let mut desk = Desk::open(theme, width, BOOK, BOOK_STUDY, &folder)?;
                desk.shot()?.save(folder.join(format!("{file}-page.png")))?;
                desk.book(&BOOK_LOOKS, &folder, file)?;
                let days = (1..=DAYS)
                    .map(|day| {
                        format!(
                            "On day {day} the level was read in the morning, at noon and in the evening, as on every other day of the month.\n\n"
                        )
                    })
                    .collect::<String>();
                let far = format!("{FAR}{days}{FAR_END}");
                let mut desk = Desk::open(theme, width, &far, FAR_STUDY, &folder)?;
                desk.book(&FAR_LOOKS, &folder, file)?;
                continue;
            }
            if std::env::var_os("STILLS_CASES").is_some() {
                cases(theme, width, &folder, file)?;
                continue;
            }
            shelf(theme, width, &folder, file)?;
            if is_shelf {
                continue;
            }
            let mut desk = Desk::open(theme, width, NOTE, STUDY, &folder)?;
            let mut rows = Vec::new();
            for (formula, name) in MOVES.iter().enumerate() {
                rows.push(desk.stills(width, formula, name, &folder, file)?);
            }
            sheet(&rows).save(folder.join(format!("moves-{file}.png")))?;

            let mut desk = Desk::open(theme, width, NAMED, NAMES, &folder)?;
            let mut rows = Vec::new();
            for (formula, name) in NAMED_ROWS.iter().enumerate() {
                rows.push(desk.named(width, formula, name, &folder, file)?);
            }
            sheet(&rows).save(folder.join(format!("names-{file}.png")))?;
        }
        Ok(())
    }

    /// Whole pages while one of their rows is looked at.
    fn cases(theme: &'static str, width: f32, folder: &Path, file: &str) -> Result<()> {
        for (note, study, looks) in [
            (
                EXERCISE,
                EXERCISE_NAMES,
                [(0, "under-a-box"), (1, "reason"), (5, "steps")].as_slice(),
            ),
            (HEADED, EXERCISE_NAMES, &[(0, "near-the-top")]),
            (SOLVED, SOLVED_STUDY, &[(2, "one-sentence")]),
            (
                CROWDED,
                CROWDED_NAMES,
                &[(0, "diameter"), (1, "crowd"), (2, "products")],
            ),
        ] {
            let mut desk = Desk::open(theme, width, note, study, folder)?;
            for &(formula, name) in looks {
                let place = desk.place_of(&At::Formula(formula, 0))?;
                desk.point_to(place.center())?;
                // Until the line beside the row is there.
                for _ in 0..40 {
                    desk.wait(16)?;
                }
                let before = desk.shot()?;
                desk.space(true)?;
                for _ in 0..130 {
                    desk.wait(16)?;
                }
                let held = desk.shot()?;
                if name == "products" {
                    for turn in 0..3 {
                        desk.tab()?;
                        for _ in 0..40 {
                            desk.wait(16)?;
                        }
                        let turned = desk.shot()?;
                        turned.save(folder.join(format!("case-{name}-{file}-tab-{turn}.png")))?;
                    }
                }
                desk.space(false)?;
                for _ in 0..40 {
                    desk.wait(16)?;
                }
                // After a key the line beside a row waits for the pointer to move.
                desk.point_to(place.center() + point(px(1.), px(0.)))?;
                let after = desk.shot()?;
                let pairs = after.pixels().zip(before.pixels());
                let differs = pairs.filter(|(a, b)| a != b).count();
                println!("{file} {name}: after letting go the screen differs in {differs} pixels");
                before.save(folder.join(format!("case-{name}-{file}-before.png")))?;
                held.save(folder.join(format!("case-{name}-{file}-held.png")))?;
            }
        }
        Ok(())
    }

    /// The names of fractions, where there is room over them, where there is none, beside a reason,
    /// between coloured boxes and in a chosen row.
    fn shelf(theme: &'static str, width: f32, folder: &Path, file: &str) -> Result<()> {
        let mut rows = Vec::new();
        for (note, names) in [
            (SHELF, SHELF_ROWS.as_slice()),
            (SHELF_TOP, &["top"]),
            (SHELF_BOOK, &["beside", "numbered", "low"]),
        ] {
            let mut desk = Desk::open(theme, width, note, SHELF_NAMES, folder)?;
            for (formula, name) in names.iter().enumerate() {
                rows.push(desk.named(width, formula, name, folder, file)?);
            }
        }
        sheet(&rows).save(folder.join(format!("fractions-{file}.png")))?;

        let mut rows = Vec::new();
        for (note, study, names) in [
            (
                REASONS,
                REASONS_NAMES,
                ["two-lines", "three-lines"].as_slice(),
            ),
            (BOXES, SHELF_NAMES, &["boxes"]),
            (LONG_PAGE, SHELF_NAMES, &["long", "among", "in-a-box"]),
        ] {
            let mut desk = Desk::open(theme, width, note, study, folder)?;
            for (formula, name) in names.iter().enumerate() {
                rows.push(desk.named(width, formula, name, folder, file)?);
            }
        }
        sheet(&rows).save(folder.join(format!("beside-{file}.png")))?;

        let mut desk = Desk::open(theme, width, DOTS, DOTS_NAMES, folder)?;
        let rows = (0..3)
            .map(|row| desk.chosen(row, folder, file))
            .collect::<Result<Vec<_>>>()?;
        sheet(&rows).save(folder.join(format!("chosen-{file}.png")))?;
        Ok(())
    }

    impl Desk {
        fn open(
            theme: &'static str,
            width: f32,
            note: &str,
            study: &'static str,
            folder: &Path,
        ) -> Result<Self> {
            let figure = std::path::absolute(folder.join("pulls.svg"))?;
            std::fs::write(&figure, FIGURE)?;
            let note = note.replace("](FIGURE)", &format!("]({})", figure.display()));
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
            let files = serde_json::json!({ "moves.md": note, "moves.study": study });
            let task = cx.foreground_executor().spawn({
                let folder = figure.parent().map(Path::to_path_buf).unwrap_or_default();
                async move {
                    fs.insert_tree(folder, serde_json::json!({ "pulls.svg": FIGURE }))
                        .await;
                    fs.insert_tree("/notes", files).await;
                }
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

        fn space(&mut self, is_down: bool) -> Result<()> {
            let keystroke = Keystroke::parse("space")?;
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

        /// The whole window with a look at some of its formulas.
        fn book(&mut self, looks: &[Look], folder: &Path, theme: &str) -> Result<()> {
            for &(name, formula, times) in looks {
                let formulas = self.formulas();
                let drawn = formulas
                    .get(formula)
                    .with_context(|| format!("{} formulas are in sight", formulas.len()))?;
                // The last of its rows.
                let height = drawn.picture.size.height;
                self.send(
                    MouseMoveEvent {
                        position: drawn.picture.center() + point(px(0.), height / 4.),
                        pressed_button: None,
                        modifiers: Default::default(),
                    }
                    .to_platform_input(),
                )?;
                self.frame()?;
                let before = self.shot()?;
                self.space(true)?;
                self.wait(180)?;
                let mut at = 0;
                for (time, is_tab) in times {
                    while at < *time {
                        let step = (time - at).min(16);
                        self.wait(step)?;
                        at += step;
                    }
                    if *is_tab {
                        self.tab()?;
                    } else {
                        self.shot()?
                            .save(folder.join(format!("{theme}-{name}-{time:04}.png")))?;
                    }
                }
                self.space(false)?;
                for _ in 0..30 {
                    self.wait(16)?;
                }
                let after = self.shot()?;
                let differs = after
                    .pixels()
                    .zip(before.pixels())
                    .filter(|(a, b)| a != b)
                    .count();
                println!("{theme} {name}: after letting go the screen differs in {differs} pixels");
            }
            Ok(())
        }

        fn place_of(&mut self, place: &At) -> Result<Bounds<Pixels>> {
            match *place {
                At::Formula(formula, row) => {
                    let formulas = self.formulas();
                    let drawn = formulas
                        .get(formula)
                        .with_context(|| format!("{} formulas are in sight", formulas.len()))?;
                    let picture = drawn.picture;
                    let Some(place) = drawn.rows.get(row) else {
                        return Ok(picture);
                    };
                    let em = picture.size.width / drawn.width_em;
                    Ok(Bounds::from_corners(
                        point(picture.left(), picture.top() + em * place.top_em),
                        point(picture.right(), picture.top() + em * place.bottom_em),
                    ))
                }
                At::Words(words) => {
                    let editor = self.editor.clone();
                    let rows = self.cx.update(|cx| -> Result<_> {
                        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
                        let text = snapshot.text();
                        let start = text.find(words).context("the words are in the note")?;
                        let end = text[start..]
                            .find('\n')
                            .map_or(text.len(), |end| start + end);
                        let range = snapshot.anchor_after(multi_buffer::MultiBufferOffset(start))
                            ..snapshot.anchor_before(multi_buffer::MultiBufferOffset(end));
                        Ok(text_on_page(&editor, &range, cx))
                    })?;
                    rows.into_iter()
                        .map(|row| row.words.bounds)
                        .reduce(|a, b| a.union(&b))
                        .context("the words are in sight")
                }
            }
        }

        fn point_to(&mut self, position: Point<Pixels>) -> Result<()> {
            // From somewhere else, or it would not have moved since the last key.
            for position in [position + point(px(3.), px(0.)), position] {
                let moved = MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Default::default(),
                };
                self.send(moved.to_platform_input())?;
                self.frame()?;
            }
            self.wait(500)
        }

        fn click(&mut self, position: Point<Pixels>) -> Result<()> {
            self.point_to(position)?;
            let (button, modifiers) = (MouseButton::Left, Default::default());
            let pressed = MouseDownEvent {
                button,
                position,
                modifiers,
                click_count: 1,
                first_mouse: false,
            };
            self.send(pressed.to_platform_input())?;
            let released = MouseUpEvent {
                button,
                position,
                modifiers,
                click_count: 1,
            };
            self.send(released.to_platform_input())?;
            self.wait(500)?;
            self.wait(500)
        }

        fn key(&mut self, key: &'static str) -> Result<()> {
            let keystroke = Keystroke::parse(key)?;
            let pressed = KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            };
            self.send(pressed.to_platform_input())?;
            self.send(KeyUpEvent { keystroke }.to_platform_input())?;
            self.frame()
        }

        fn tab(&mut self) -> Result<()> {
            let tab = Keystroke::parse("tab")?;
            self.send(
                KeyDownEvent {
                    keystroke: tab.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }
                .to_platform_input(),
            )?;
            self.send(KeyUpEvent { keystroke: tab }.to_platform_input())?;
            self.frame()
        }

        /// A row that is chosen with a click: the line beside it, its names while Space is held,
        /// after Tab, and both once Space is let go.
        fn chosen(&mut self, row: usize, folder: &Path, theme: &str) -> Result<RgbaImage> {
            let at = self.place_of(&At::Formula(0, row))?;
            let all = self.place_of(&At::Formula(0, usize::MAX))?;
            self.click(at.center())?;
            let crop = |shot: &RgbaImage| {
                let side = |value: Pixels| (value.as_f32().max(0.) * 2.) as u32;
                let (left, top) = (side(all.left() - px(200.)), side(all.top() - px(120.)));
                let right = side(all.right() + px(200.)).min(shot.width());
                let bottom = side(all.bottom() + px(120.)).min(shot.height());
                imageops::crop_imm(shot, left, top, right - left, bottom - top).to_image()
            };
            let page = self.shot()?;
            let mut stills = vec![crop(&page)];
            self.space(true)?;
            self.wait(180)?;
            for time in [48, 160, 1600] {
                for _ in 0..time / 16 {
                    self.wait(16)?;
                }
                stills.push(crop(&self.shot()?));
            }
            self.tab()?;
            for _ in 0..40 {
                self.wait(16)?;
            }
            stills.push(crop(&self.shot()?));
            self.space(false)?;
            for time in [48, 64, 400] {
                for _ in 0..time / 16 {
                    self.wait(16)?;
                }
                stills.push(crop(&self.shot()?));
            }
            let after = self.shot()?;
            let pixels = after.pixels().zip(page.pixels());
            let differs = pixels.filter(|(a, b)| a != b).count();
            println!("{theme} row {row}: after letting go the screen differs in {differs} pixels");
            let sheet = sheet(&stills);
            sheet.save(folder.join(format!("{theme}-chosen-{row}.png")))?;
            Ok(sheet)
        }

        /// The names of one formula, moment by moment.
        fn named(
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
            self.send(
                MouseMoveEvent {
                    position: drawn.picture.center(),
                    pressed_button: None,
                    modifiers: Default::default(),
                }
                .to_platform_input(),
            )?;
            self.frame()?;
            let page = self.shot()?;
            let scale = 2.;
            // With the figure over it, if this formula has one.
            let editor = self.editor.clone();
            let above = self
                .cx
                .update(|cx| figures_on_page(&editor, cx))
                .into_iter()
                .map(|figure| figure.picture)
                .filter(|figure| {
                    figure.bottom() <= drawn.picture.top()
                        && drawn.picture.top() - figure.bottom() < px(100.)
                })
                .map(|figure| figure.top())
                .fold(drawn.picture.top() - px(190.), Pixels::min);
            let crop = |shot: &RgbaImage| {
                let left = (drawn.seen.left().as_f32() - 8.).max(0.) * scale;
                let right = (width - 8.) * scale;
                let top = (above.as_f32() - 30.).max(0.) * scale;
                let bottom = (drawn.picture.bottom().as_f32() + 250.) * scale;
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
            self.space(true)?;
            self.wait(180)?;
            let mut at = 0;
            for (time, is_tab) in NAMED_TIMES {
                while at < time {
                    let step = (time - at).min(16);
                    self.wait(step)?;
                    at += step;
                }
                if is_tab {
                    self.tab()?;
                } else {
                    let still = crop(&self.shot()?);
                    if time >= 900 {
                        let file = format!("{theme}-names-{name}-{time:04}.png");
                        still.save(folder.join(file))?;
                    }
                    stills.push(still);
                }
            }
            self.space(false)?;
            for _ in 0..30 {
                self.wait(16)?;
            }
            let differs = self
                .shot()?
                .pixels()
                .zip(page.pixels())
                .filter(|(a, b)| a != b)
                .count();
            println!("{theme} {name}: after letting go the screen differs in {differs} pixels");
            let lines = stills
                .chunks(3)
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
