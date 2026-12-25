//! A kiln and a sauna that nobody ever built: their notes, the formula book and the exercise sheets.

pub const NOTE: &str = r"# Exercise 3

The sheet is [[Kilns.pdf#page=2|sheet 4]].

> [!abstract] What is assumed
> (1) Nothing changes with time.
> (2) The brick makes no heat of its own.

**a.** Find the temperature in the wall of the kiln, and the heat that goes through each square metre of it.

**b.** How thick has the wool to be, so that nobody is burnt who touches the wall?

## a. The temperature

The heat goes straight through the wall, from the fire to the hall. In the brick we begin with the whole balance and leave out what the two assumptions take away.

$$\rho c \left( \cancel{\frac{\partial T}{\partial t}} + \cancel{u \frac{\partial T}{\partial x}} + \cancel{v \frac{\partial T}{\partial y}} + \cancel{w \frac{\partial T}{\partial z}} \right) = \lambda \left( \frac{\partial^2 T}{\partial x^2} + \cancel{\frac{\partial^2 T}{\partial y^2}} + \cancel{\frac{\partial^2 T}{\partial z^2}} \right) + \cancel{p}$$

Only one term is left, and it has to be zero on its own:

$$\frac{d^2 T}{dx^2} = 0$$

So the temperature falls in a straight line from one side of the brick to the other, however thick the brick is and whatever it is made of.

Integrating twice gives $T = A x + B$, and the two sides give the numbers.

## b. The wool

The flux that goes through the brick goes through the wool as well:

$$q = \frac{T_1 - T_2}{\frac{e_1}{\lambda_1} + \frac{e_2}{\lambda_2}}$$

Everything in it is known but the thickness of the wool.
";

pub const BOOK: &str = r"# Formula Book

## 1. What heat does

### Conduction

$$q = -\lambda \frac{dT}{dx}$$

The heat goes down the slope of the temperature.

## 2a. Walls and layers

### The balance of a body

$$\rho c \left( \frac{\partial T}{\partial t} + u \frac{\partial T}{\partial x} + v \frac{\partial T}{\partial y} + w \frac{\partial T}{\partial z} \right) = \lambda \left( \frac{\partial^2 T}{\partial x^2} + \frac{\partial^2 T}{\partial y^2} + \frac{\partial^2 T}{\partial z^2} \right) + p$$

Where the body stands still, $u = 0$. The heat $p$ is the one that is made in each cubic metre, by a current or by a reaction.

### Layers in a row

$$q = \frac{T_1 - T_2}{\frac{e_1}{\lambda_1} + \frac{e_2}{\lambda_2}}$$

Each layer is a resistance, and those in a row add up.

## 2b. Pipes

### A thick pipe

$$Q = \frac{2 \pi \lambda L (T_1 - T_2)}{\ln (r_2 / r_1)}$$
";

/// The second file of the formula book: what the parts of the balance are called.
pub const BOOK_STUDY: &str = r#"{"study": 1,
 "list": ["@kept  what the body keeps  sub: with time, and as it moves", "@spread  conduction  sub: from its neighbours on all sides", "@made  made inside"],
 "rows": [{"row": "@kept{\\rho c \\left( \\frac{\\partial T}{\\partial t} + u \\frac{\\partial T}{\\partial x} + v \\frac{\\partial T}{\\partial y} + w \\frac{\\partial T}{\\partial z} \\right)} = @spread{\\lambda \\left( \\frac{\\partial^2 T}{\\partial x^2} + \\frac{\\partial^2 T}{\\partial y^2} + \\frac{\\partial^2 T}{\\partial z^2} \\right)} + @made{p}"}]}"#;

/// The second file of the note, which has the same parts in its own balance.
pub const NOTE_STUDY: &str = r#"{"study": 1,
 "list": ["@kept  what the brick keeps", "@spread  conduction", "@made  made inside"],
 "rows": [{"row": "@kept{\\rho c \\left( \\cancel{\\frac{\\partial T}{\\partial t}} + \\cancel{u \\frac{\\partial T}{\\partial x}} + \\cancel{v \\frac{\\partial T}{\\partial y}} + \\cancel{w \\frac{\\partial T}{\\partial z}} \\right)} = @spread{\\lambda \\left( \\frac{\\partial^2 T}{\\partial x^2} + \\cancel{\\frac{\\partial^2 T}{\\partial y^2}} + \\cancel{\\frac{\\partial^2 T}{\\partial z^2}} \\right)} + @made{\\cancel{p}}"}]}"#;

/// Its exercise goes on over three pages, and it has lines in callouts and beside them.
#[allow(dead_code)]
pub const LONG_NOTE: &str = r"# Exercise 5

The sheet is [[Sauna.pdf#page=1|sheet 5]].

**a.** Which heat goes through the walls of the sauna once it is warm?

**d.** How long does it take until the stones are hot?

## d. The stones

The stove gives all of its power to the stones as long as they are colder than the room will be. Their heat grows with their temperature, and nothing else takes a part of it.

> [!note] Which stones
> They are of one kind and warm through and through, so that one temperature is enough for all of them.

What the stove gives in a short time stays in the stones:

$$m c \, \frac{dT}{dt} = P$$

> [!tip] A look at the units
> On the left there are joules in each second, and on the right there are watts.
>
> $$[m c \, \tfrac{dT}{dt}] = \mathrm{kg} \cdot \frac{\mathrm{J}}{\mathrm{kg\,K}} \cdot \frac{\mathrm{K}}{\mathrm{s}} = \mathrm{W}$$
>
> So nothing was forgotten.

The power does not change, and the temperature grows in a straight line with the time.

$$t = \frac{m c \, (T_2 - T_1)}{P}$$

That is a little more than half an hour for the stones on the sheet, and the room needs longer than that.
";

/// A derivation that is set like a page of a book. Its second formula is cut there.
pub const STEPS: &str = r"# Exercise 4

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

pub const STEPS_STUDY: &str = r#"{"study": 1,
    "list": ["@leak  what leaks", "@second  the second pipe"],
    "rows": [{"row": "q = a + b = 1000 k + 2000 k + 3000 k + 4000 k = @leak{r} + @second{5000 s + 6000 s + 7000 s + 8000 s} \\tag{2}"}]
}"#;

/// The formula book for that.
pub const PIPES: &str = r"# Formula Book

## 1. Pipes

$$q = r + 5000 s + 6000 s + 7000 s + 8000 s$$
";

pub const PIPES_STUDY: &str = r#"{"study": 1,
    "list": ["@leak  what leaks", "@second  the second pipe"],
    "rows": [{"row": "q = @leak{r} + @second{5000 s + 6000 s + 7000 s + 8000 s}"}]
}"#;

const TITLE: &str = "HEAT IN BUILDINGS - SHEET 4";

/// The exercise sheet, a PDF with two pages.
pub fn sheet() -> Vec<u8> {
    let mut first = Print::default();
    first.line(170., 60., Font::Text, 11., TITLE);
    first.exercise(110., "Exercise 1:", "A window with two panes");
    first.paragraph(
        126.,
        &[
            "Between two panes of glass there is a layer of air that does not move. The panes are 4 mm",
            "thick, and the air between them 12 mm. It is 20 degrees in the room and 0 degrees in the",
            "street.",
        ],
    );
    first.paragraph(
        178.,
        &["Compute the heat that is lost through one square metre."],
    );
    first.exercise(230., "Exercise 2:", "A pipe under the floor");
    first.paragraph(
        246.,
        &[
            "Hot water flows through a pipe of copper. The pipe is wrapped in foam. A thicker layer of",
            "foam has a larger surface too, so that it is not clear beforehand that it helps.",
        ],
    );
    first.paragraph(
        286.,
        &[
            "For which radius of the foam is most heat lost? Compare with",
            "exercise 3 below.",
        ],
    );
    let mut second = Print::default();
    second.line(170., 60., Font::Text, 11., TITLE);
    second.paragraph(
        96.,
        &["The conductivities that are needed are in the table at the end of the course."],
    );
    second.exercise(136., "Exercise 3*:", "THE WALL OF THE KILN");
    second.paragraph(
        152.,
        &[
            "A kiln for bricks burns day and night. Its wall has two layers: brick on the side of the fire,",
            "and wool on the side of the hall. The brick is 30 cm thick. In the kiln it is 900 degrees, and",
            "in the hall 25 degrees. The wall is so high and so wide that the heat goes straight through it.",
        ],
    );
    second.wall();
    second.paragraph(
        410.,
        &[
            "Find the temperature in the wall, and the heat that goes through each square metre of it. How",
            "thick has the wool to be, so that nobody is burnt who touches the wall?",
        ],
    );
    second.exercise(490., "Exercise 4*:", "THE DOOR OF THE KILN");
    second.paragraph(
        506.,
        &[
            "The door is of steel, with ribs on the outside. The air of the hall rises along them and takes",
            "the heat with it.",
        ],
    );
    second.line(303., 800., Font::Text, 10., "2");
    pdf(&[first, second])
}

/// The sheet of [`LONG_NOTE`], a PDF with three pages that have the same head and foot.
#[allow(dead_code)]
pub fn long_sheet() -> Vec<u8> {
    let mut pages = [Print::default(), Print::default(), Print::default()];
    for (index, page) in pages.iter_mut().enumerate() {
        page.line(170., 60., Font::Text, 11., "HEAT IN BUILDINGS - SHEET 5");
        page.line(LEFT, 806., Font::Text, 9., "Warm rooms in winter");
        page.line(500., 806., Font::Text, 9., &format!("{} / 3", index + 1));
    }
    let [first, second, third] = &mut pages;
    first.exercise(110., "Exercise 4:", "A blanket on a pond");
    first.paragraph(
        126.,
        &[
            "Snow lies on the ice of a pond. How thick does the ice become in a week without wind? Say",
            "beforehand what you expect.",
        ],
    );
    first.exercise(200., "Exercise 5*:", "THE SAUNA BEHIND THE HOUSE");
    first.paragraph(
        216.,
        &[
            "A sauna is built of spruce, with walls that are 12 cm thick. Inside it is 3 m long, 2 m wide and",
            "2.2 m high. A stove with a power of 9 kW stands in the corner, and on it there are 40 kg of",
            "stones. In winter it is 5 degrees below zero outside, and it has to be 85 degrees inside.",
        ],
    );
    first.room();
    first.question(
        500.,
        "a)",
        &[
            "Which heat goes through the walls, the floor and the ceiling once it is warm? Take the same",
            "conductivity for all of them, and leave out the door.",
        ],
    );
    first.question(
        556.,
        "b)",
        &[
            "The builder wants to save wood and make the walls half as thick. How much more power does",
            "the stove need then? Is it twice as much? Take into account that the air on both sides of a",
            "wall holds some of the heat back as well.",
        ],
    );
    first.paragraph(
        640.,
        &[
            "For the air at the walls you may take 8 watts for each square metre and degree on the inside",
            "and 20 on the outside, where there is wind.",
        ],
    );
    second.paragraph(
        96.,
        &[
            "The conductivity of spruce is 0.13 along with the numbers of the table, which holds for the",
            "stones and for the air in the room:",
        ],
    );
    for (row, [name, density, heat]) in [
        ["", "density", "heat capacity"],
        ["stones", "2900", "880"],
        ["air at 40 degrees", "1.1", "1010"],
        ["spruce", "430", "1600"],
    ]
    .into_iter()
    .enumerate()
    {
        let y = 146. + row as f32 * 16.;
        second.line(150., y, Font::Text, 11., name);
        second.line(290., y, Font::Text, 11., density);
        second.line(380., y, Font::Text, 11., heat);
    }
    second.question(
        250.,
        "c)",
        &[
            "Compute how much heat the air in the room holds when it is warm, and compare it with the",
            "heat in the stones. Which of the two can be left out in the questions that follow?",
        ],
    );
    second.question(
        330.,
        "d)",
        &[
            "At first the stove heats nothing but the stones. How long does it take until they are at 250",
            "degrees? They are as cold as the room when the stove is lit.",
        ],
    );
    second.paragraph(
        390.,
        &[
            "Draw the temperature of the stones over the time. Say what the drawing would look like if",
            "the stones gave a part of their heat to the room from the beginning.",
        ],
    );
    second.question(
        460.,
        "e)",
        &[
            "Half a litre of water is poured over the hot stones and turns into steam at once. By how much",
            "do the stones cool down? Which part of the heat goes into making the water hot, and which",
            "into making it steam?",
        ],
    );
    second.question(
        560.,
        "f)",
        &[
            "The door is opened for one minute. Say in words what happens to the air, to the stones and",
            "to the walls, and in which order they are as before.",
        ],
    );
    third.paragraph(
        96.,
        &[
            "Hint for the last question: warm air is light. It goes out at the top of the door, and cold air",
            "comes in at the foot of it.",
        ],
    );
    third.question(
        150.,
        "g)",
        &["What does an evening in the sauna cost if one kilowatt hour costs 30 cents?"],
    );
    third.exercise(230., "Exercise 6:", "A cup with a lid");
    third.paragraph(
        246.,
        &[
            "Coffee stays warm for longer under a lid. Which ways of losing heat does the lid close, and",
            "which of them stay open?",
        ],
    );
    pdf(&pages)
}

#[derive(Clone, Copy)]
enum Font {
    Text = 1,
    Bold = 2,
    Sign = 3,
}

const HEIGHT: f32 = 842.;
const LEFT: f32 = 72.;

/// What is printed on a page. Everything is measured from the top left.
#[derive(Default)]
struct Print(String);

impl Print {
    fn line(&mut self, x: f32, y: f32, font: Font, size: f32, text: &str) {
        let text = text.replace(')', r"\)");
        self.0 += &format!(
            "BT /F{} {size} Tf {x} {} Td ({text}) Tj ET\n",
            font as usize,
            HEIGHT - y
        );
    }

    fn exercise(&mut self, y: f32, name: &str, title: &str) {
        self.line(LEFT, y, Font::Bold, 12., name);
        self.line(LEFT + 70., y, Font::Text, 11., title);
    }

    fn paragraph(&mut self, y: f32, lines: &[&str]) {
        for (index, line) in lines.iter().enumerate() {
            self.line(LEFT, y + index as f32 * 13.5, Font::Text, 11., line);
        }
    }

    fn question(&mut self, y: f32, name: &str, lines: &[&str]) {
        self.line(LEFT, y, Font::Bold, 11., name);
        for (index, line) in lines.iter().enumerate() {
            self.line(LEFT + 18., y + index as f32 * 13.5, Font::Text, 11., line);
        }
    }

    fn room(&mut self) {
        let corners = [(180., 290.), (400., 290.), (400., 450.), (180., 450.)];
        for (index, from) in corners.into_iter().enumerate() {
            self.stroke(from, corners[(index + 1) % 4], 6.);
        }
        self.0 += "0.8 0 0 RG\n";
        for x in [206., 222., 238.] {
            self.stroke((x, 444.), (x, 412.), 1.6);
        }
        self.0 += "0 G\n";
        self.line(196., 404., Font::Sign, 10., "stove");
        self.line(300., 372., Font::Sign, 11., "85");
        self.line(420., 372., Font::Sign, 11., "-5");
    }

    fn stroke(&mut self, from: (f32, f32), to: (f32, f32), width: f32) {
        let (x, y) = (from.0, HEIGHT - from.1);
        self.0 += &format!("{width} w {x} {y} m {} {} l S\n", to.0, HEIGHT - to.1);
    }

    fn wall(&mut self) {
        let (top, foot) = (218., 368.);
        // The brick is grey, the wool pale blue.
        self.0 += &format!("0.88 g 230 {} 90 {} re f\n", HEIGHT - foot, foot - top);
        self.0 += &format!(
            "0.75 0.85 1 rg 320 {} 40 {} re f\n0 g\n",
            HEIGHT - foot,
            foot - top
        );
        for x in [230., 320., 360.] {
            self.stroke((x, top), (x, foot), 1.4);
        }
        self.stroke((180., 293.), (222., 293.), 0.8);
        self.stroke((216., 290.), (222., 293.), 0.8);
        self.stroke((216., 296.), (222., 293.), 0.8);
        self.line(192., 287., Font::Sign, 11., "q");
        self.line(262., 296., Font::Sign, 11., "brick");
        self.line(330., 296., Font::Sign, 11., "wool");
        self.line(150., 240., Font::Sign, 11., "900");
        self.line(380., 240., Font::Sign, 11., "25");
        self.0 += "0.8 0 0 RG\n";
        self.stroke((230., 232.), (320., 248.), 1.2);
        self.stroke((320., 248.), (360., 352.), 1.2);
        self.0 += "0 G\n";
    }
}

fn pdf(pages: &[Print]) -> Vec<u8> {
    let count = pages.len();
    let numbers = (0..count).map(|page| format!("{} 0 R", 6 + page * 2));
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {count} >>",
            numbers.collect::<Vec<_>>().join(" ")
        ),
    ];
    for font in ["Times-Roman", "Times-Bold", "Helvetica"] {
        objects.push(format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /{font} >>"
        ));
    }
    for (index, Print(print)) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 {HEIGHT}] /Contents {} 0 R \
             /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R >> >> >>",
            7 + index * 2
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{print}endstream",
            print.len()
        ));
    }
    let mut document = "%PDF-1.4\n".to_string();
    let mut places = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        places.push(document.len());
        document += &format!("{} 0 obj\n{object}\nendobj\n", index + 1);
    }
    let table = document.len();
    document += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for place in places {
        document += &format!("{place:010} 00000 n \n");
    }
    document += &format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
        objects.len() + 1
    );
    document.into_bytes()
}
