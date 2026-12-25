//! A kiln that nobody ever built: a note, its formula book and its exercise sheet.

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
