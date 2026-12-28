//! One letter with several meanings in one note: what is told of it wherever it stands.

use pretty_assertions::assert_eq;
use serde_json::json;

use crate::{
    read::{Reading, Reply, Sign},
    sent,
    signs::key,
};

struct Note {
    text: &'static str,
    list: &'static [&'static str],
    sign: &'static str,
    /// What is told of the sign at each of its places, in their order. Empty where nothing is.
    told: &'static [&'static str],
}

fn told(reading: &Reading, sign: &Sign) -> String {
    match reading.answer(sign, sign.range.start) {
        Reply::Says(answer) => answer.words,
        _ => String::new(),
    }
}

fn read(text: &str, list: &[&str]) -> Reading {
    let file = json!({ "study": 1, "list": list }).to_string();
    Reading::new(text.to_string(), Some(&file))
}

/// What is told of a sign at each of its places.
fn told_of(reading: &Reading, sign: &str) -> Vec<String> {
    let signs = reading.rows.iter().flat_map(|row| &row.signs);
    let signs = signs.filter(|other| other.key == key(sign));
    signs.map(|sign| told(reading, sign)).collect()
}

fn check(notes: &[Note]) {
    for note in notes {
        let text = note.text;
        let reading = read(text, note.list);
        assert_eq!(
            told_of(&reading, note.sign),
            note.told,
            "{} in {text}",
            note.sign
        );

        let rows = reading.study.formulas.iter().flat_map(|it| &it.rows);
        let marks = rows.flat_map(|row| &row.marks).collect::<Vec<_>>();
        let signs = reading.rows.iter().flat_map(|row| &row.signs);
        for sign in signs.filter(|sign| sign.key == key(note.sign)) {
            let told = told(&reading, sign);
            // Space has only the words of the list.
            let mark = marks.iter().find(|mark| mark.range == sign.range);
            let entry = mark.and_then(|mark| mark.entry);
            let by_space = entry.map(|entry| reading.study.names[entry].means.as_str());
            assert!(
                by_space.is_none_or(|means| means == told),
                "Space says {by_space:?} and not {told:?} in {text}"
            );
            // Claude is not told something else.
            let question =
                sent::question(&reading, Some(sign.tex.clone()), sign.range.start, &[], &[]);
            let start = format!("${}$: ", sign.tex);
            let names = question.context.lines();
            let names = names
                .filter_map(|line| line.strip_prefix(&start))
                .collect::<Vec<_>>();
            assert!(
                names.is_empty() || names == [told.as_str()],
                "Claude reads {names:?} and not {told:?} in {text}"
            );
        }
    }
}

#[test]
fn a_letter_means_what_was_said_last_before_it() {
    check(&[
        // Two exercises, and a list that knows the one.
        Note {
            text: "## Exercise 1\n\n$k$ is the stiffness of the spring.\n\n$$F = k u$$\n\n\
                   ## Exercise 2\n\n$k$ is the conductivity of the wall.\n\n$$q = k T$$\n\n\
                   ## Exercise 3\n\n$$r = k s$$",
            list: &["k  stiffness of the spring"],
            sign: "k",
            told: &[
                "stiffness of the spring",
                "stiffness of the spring",
                "is the conductivity of the wall",
                "is the conductivity of the wall",
                "",
            ],
        },
        // The note says only the other one.
        Note {
            text: "$$F = k u$$\n\n## Heat\n\nHere $k$ is the conductivity of the wall.\n\n\
                   $$q = k T$$",
            list: &["k  stiffness of the spring"],
            sign: "k",
            told: &[
                "stiffness of the spring",
                "is the conductivity of the wall",
                "is the conductivity of the wall",
            ],
        },
        // Both in one section, one after the other.
        Note {
            text: "$c$ is the speed of sound.\n\n$$L = c t$$\n\n\
                   $c$ is the heat capacity of water.\n\nSo $c$ is large.",
            list: &[],
            sign: "c",
            told: &[
                "is the speed of sound",
                // It stands right above the other one.
                "",
                "is the heat capacity of water",
                "is the heat capacity of water",
            ],
        },
        // Said right after the use.
        Note {
            text: "$k$ is the stiffness of the spring.\n\n$$F = k u$$\n\nIt pulls back.\n\n\
                   $$q = k T$$\n\nwhere $k$ is the conductivity of the wall.\n\n$$r = k s$$",
            list: &[],
            sign: "k",
            told: &[
                "is the stiffness of the spring",
                "is the stiffness of the spring",
                "is the conductivity of the wall",
                "is the conductivity of the wall",
                "is the conductivity of the wall",
            ],
        },
        // Used before anything is said, and two things are said later.
        Note {
            text: "$$F = m a$$\n\nPull the cart.\n\n$m$ is the mass of the cart.\n\n\
                   $m$ is the slope of the line.",
            list: &[],
            sign: "m",
            told: &["", "is the mass of the cart", "is the slope of the line"],
        },
        // In a box.
        Note {
            text: "$h$ is the height of the tank.\n\n$$V = A h$$\n\n## Heat\n\n\
                   > [!info] Data\n> $h$ is the heat transfer coefficient.\n\n$$q = h T$$\n\n\
                   ## Level\n\n$$p = g h$$",
            list: &["h  height of the tank"],
            sign: "h",
            told: &[
                "height of the tank",
                "height of the tank",
                "is the heat transfer coefficient",
                "is the heat transfer coefficient",
                // It may go on with either.
                "",
            ],
        },
        // In French.
        Note {
            text: "## Exercice 1\n\n$$V = A h$$\n\noù $h$ est la hauteur de la cuve.\n\n\
                   ## Exercice 2\n\n$$q = h T$$\n\navec $h$ le coefficient d'échange.\n",
            list: &["h  hauteur de la cuve"],
            sign: "h",
            told: &[
                "hauteur de la cuve",
                "hauteur de la cuve",
                "le coefficient d'échange",
                "le coefficient d'échange",
            ],
        },
        // The list has both.
        Note {
            text: "## Exercise 1\n\n$T$ is the tension in the rope.\n\n$$T = m g$$\n\n\
                   ## Exercise 2\n\n$T$ is the temperature of the gas.\n\n$$p = r T$$\n\n\
                   ## Exercise 3\n\n$$T = 2$$",
            list: &["T  tension in the rope", "T  temperature of the gas"],
            sign: "T",
            told: &[
                "tension in the rope",
                "tension in the rope",
                "temperature of the gas",
                "temperature of the gas",
                "",
            ],
        },
        // Letters that are only numbers to be found.
        Note {
            text: "$$A = b h$$\n\n## Shape\n\n$$w = a x + b$$\n\n\
                   where $a$ and $b$ are constants of integration.\n\nSo $b = 0$.",
            list: &["b  width of the beam"],
            sign: "b",
            told: &["width of the beam", "", "", ""],
        },
        // Another meaning in words that are not plain.
        Note {
            text: "$m$ is the mass of the cart.\n\n$$F = m a$$\n\nLet $m$ be the slope.\n\n\
                   $$y = m x$$",
            list: &[],
            sign: "m",
            told: &["is the mass of the cart", "", "", ""],
        },
    ]);
}

/// Nobody adds to a basis or multiplies by it.
#[test]
fn a_basis_is_no_number() {
    let text = "## Problem\n\nHere $b$ is a basis of the plane. Write $v$ in $b$.\n\n\
                $$[s]_b = a x + b y$$\n\nwith $a$, $b$ and $c$ uniform.\n\n\
                ## Solution\n\n### Step 1\n\nSo $b + c = 0$.\n\n$$b = c = 0$$\n";
    for list in [&[][..], &["b  basis of the plane"]] {
        let reading = read(text, list);
        let told = told_of(&reading, "b");
        for told in &told[..2] {
            assert!(told.ends_with("basis of the plane"), "{told}");
        }
        assert_eq!(told[2..], ["", "", "", ""], "{list:?}");
        let marks = reading.study.formulas.iter().flat_map(|it| &it.rows);
        let marks = marks.flat_map(|row| &row.marks);
        assert_eq!(marks.count(), 2 * list.len(), "with Space");
    }
    // Only its value is told, and that is no number either.
    let text = "$b = \\{e_1, e_2\\}$ turns with the disc.\n\n## Solution\n\nSo $b + c = 0$.\n";
    assert_eq!(told_of(&read(text, &[]), "b"), ["is $\\{e_1, e_2\\}$", ""]);
}

#[test]
fn a_value_that_is_set_again_is_not_told() {
    let text = "Here $a = 3$.\n\n$$s = k a$$\n\n### Step 1\n\n$$a = b = 0$$\n\n$$r = k a$$\n";
    let told = told_of(&read(text, &[]), "a");
    assert_eq!(told, ["is $3$", "is $3$", "", ""]);
    // Another way to write the same is none.
    let text = "Here $a = 6$ m.\n\n$$a = 2 \\cdot 3 = 6$$\n\n$$r = k a$$\n";
    let told = told_of(&read(text, &[]), "a");
    assert_eq!(told, ["is $6$ m", "is $6$ m", "is $6$ m"]);
}

#[test]
fn a_function_is_what_its_letter_is() {
    let text = "$$M(x) = R x$$\n\n$$E I w'' = -M$$\n\n$$w(x) = 0$$\n\nThen $w(L) = 1$.\n";
    let words = "$M$ is the bending moment.\n\n$w$ is the deflection.\n\n";
    let said = format!("{words}{text}");
    let list = ["M  bending moment", "w  deflection"];
    for (reading, lead) in [(read(text, &list), ""), (read(&said, &[]), "is the ")] {
        for (sign, means) in [
            ("M(x)", "bending moment"),
            ("w(x)", "deflection"),
            ("w(L)", "deflection"),
        ] {
            assert_eq!(told_of(&reading, sign), [format!("{lead}{means}")]);
        }
        // Both are lit.
        let signs = reading.rows.iter().flat_map(|row| &row.signs);
        let all = signs.filter(|sign| sign.key.starts_with('M'));
        let all = all.collect::<Vec<_>>();
        for sign in &all {
            let lit = reading.places_of(sign, sign.range.start);
            assert!(all.iter().all(|sign| lit.contains(&sign.range.start)));
        }
    }
    // Claude reads it too.
    let reading = read(text, &list);
    let question = sent::question(&reading, Some("M(x)".into()), 2, &[], &[]);
    assert!(question.context.contains("$M$: bending moment"));
    // The other way round.
    let reading = read("$v(t)$ is the speed of the cart.\n\nSo $v = 3$.", &[]);
    assert_eq!(told_of(&reading, "v"), ["is the speed of the cart"]);
}

#[test]
fn a_function_with_a_meaning_of_its_own_is_not_its_letter() {
    let text = "$R$ is the reaction at the wall.\n\n$$R(u) = u'' + f$$\n\n\
                $v(0)$ is the speed at the start.\n\nLater $v = 3$ and $v(t)$ falls.\n";
    let reading = read(text, &[]);
    // It is made from a function.
    assert_eq!(told_of(&reading, "R(u)"), [""]);
    // One of its values is not the whole of it.
    assert_eq!(told_of(&reading, "v(t)"), [""]);
    let text =
        "$k$ is the stiffness.\n\n$k(T)$ is the conductivity at a temperature.\n\n$$k(T) = 2$$";
    let told = told_of(&read(text, &[]), "k(T)");
    assert_eq!(told, ["is the conductivity at a temperature"; 2]);
}

/// The name stands right before the sign: "of height `$H$`".
#[test]
fn a_name_before_the_sign_tells_what_it_is() {
    for (text, sign, means) in [
        (
            "A tube of height $H$, inner radius $R_1$ and outer radius $R_2$ turns.",
            "R_1",
            "inner radius",
        ),
        (
            "A tube of height $H$, inner radius $R_1$ and outer radius $R_2$ turns.",
            "R_2",
            "outer radius",
        ),
        (
            "A bar of length $L$, section $A$, is pulled.",
            "A",
            "section",
        ),
        ("The shear force $V$ is large.", "V", "shear force"),
        (
            "Its second moment of area $I$ is known.",
            "I",
            "second moment of area",
        ),
        (
            "Young's modulus $E$ is the same for both.",
            "E",
            "Young's modulus",
        ),
        (
            "Un tube de rayon intérieur $r$ tourne.",
            "r",
            "rayon intérieur",
        ),
        (
            "La masse volumique $\\rho$ ne change pas.",
            "\\rho",
            "masse volumique",
        ),
        (
            "Both are equal; call the common value $k$ and go on.",
            "k",
            "common value",
        ),
        // What says more comes first.
        (
            "The force $F$ pulls. $F$ is the pull on the rope.",
            "F",
            "is the pull on the rope",
        ),
    ] {
        let text = format!("{text}\n\n$$q = {sign} z$$\n");
        let told = told_of(&read(&text, &[]), sign);
        assert_eq!(told.last().map(String::as_str), Some(means), "{text}");
    }
    for (text, sign) in [
        // The mass has another name.
        ("The centre of mass $G$ moves.", "G"),
        ("The inner and outer radius $a$ and $b$ are known.", "a"),
        ("The length and width $a$ and $b$ are known.", "a"),
        ("The load per unit length $q$ is known.", "q"),
        ("The supposed load $P$ is known.", "P"),
        ("The lengths $a$ and $b$ are known.", "a"),
        ("It has the length $2 a$.", "a"),
        ("> [!warning] Mistake\n> The force $F$ is gone.", "F"),
    ] {
        let text = format!("{text}\n\n$$s = {sign} z$$\n");
        let told = told_of(&read(&text, &[]), sign);
        assert_eq!(told.last().map(String::as_str), Some(""), "{text}");
    }
}

#[test]
fn a_name_before_the_sign_counts_in_its_place() {
    check(&[
        // Two tubes and a wall, and only the wall is in the list.
        Note {
            text: "## Exercise 1\n\nA bar of radius $R$ turns.\n\n$$A = \\pi R^2$$\n\n\
                   ## Exercise 2\n\nThe wall pushes back with the reaction $R$.\n\n$$R = F$$\n",
            list: &["R  reaction at the wall"],
            sign: "R",
            told: &[
                "radius",
                "radius",
                "reaction at the wall",
                "reaction at the wall",
            ],
        },
        // The same in other words is the same.
        Note {
            text: "The speed $v$ is known.\n\n$$s = v t$$\n\nThe displacement $w$ follows.",
            list: &["v  velocity of the cart", "w  shape of the rope"],
            sign: "v",
            told: &["velocity of the cart", "velocity of the cart"],
        },
        Note {
            text: "The displacement $w$ is small.\n\n$$w = 0$$",
            list: &["w  shape of the rope"],
            sign: "w",
            told: &["displacement", "displacement"],
        },
        // A name that comes later is the nearer one.
        Note {
            text: "$h$ is the thickness of the plate.\n\n$$V = A h$$\n\n\
                   A tank of height $h$ is filled.\n\n$$p = r g h$$\n\n\
                   ### Step 1\n\nThe force $F$ on the thickness $h$ of the plate.\n\n\
                   ### Step 2\n\n$$q = h$$",
            list: &[],
            sign: "h",
            told: &[
                "is the thickness of the plate",
                // The next words speak of the other one.
                "",
                "height",
                "height",
                "thickness",
                "",
            ],
        },
    ]);
}

/// Symbols in a table with a head that says so.
#[test]
fn a_table_of_signs_tells_what_they_are() {
    let table = "| Symbol | Meaning | Value |\n| --- | --- | --- |\n\
                 | $k$ | stiffness of the spring | 3 kN/m |\n| $m$ | mass of the cart | |\n";
    let text = format!(
        "## Symbols\n\n{table}\n## Pull\n\n$$F = k u$$\n\n## Heat\n\n\
         Here $k$ is the conductivity.\n\n$$q = k T$$\n"
    );
    let reading = read(&text, &[]);
    let told = told_of(&reading, "k");
    let spring = "stiffness of the spring";
    let wall = "is the conductivity";
    assert_eq!(told, [spring, spring, wall, wall]);
    let french = "| Signe | Signification |\n|---|---|\n| $h$ | hauteur |\n\n$$V = A h$$\n";
    assert_eq!(told_of(&read(french, &[]), "h"), ["hauteur"; 2]);
    for table in [
        "| Bar | Load |\n|---|---|\n| $a$ | large |\n\n$$s = a$$",
        "| Symbol | Meaning |\n|---|---|\n| $a$ and $b$ | lengths |\n\n$$s = a$$",
        "| Symbol | Meaning |\n|---|---|\n| $a$ | |\n\n$$s = a$$",
    ] {
        let told = told_of(&read(table, &[]), "a");
        assert!(told.iter().all(String::is_empty), "{table}: {told:?}");
    }
}

#[test]
fn a_formula_on_its_own_line_can_give_the_value() {
    // In the same row, and further down.
    let text = "$$e = k y, \\qquad k = (1 + n) a / E$$\n\n$$f = -k x$$\n";
    let told = told_of(&read(text, &[]), "k");
    assert_eq!(told, ["is $(1 + n) a / E$"; 3]);
    // Whoever asks at the row itself has just read it.
    let text = "$$k = \\frac{E S}{L}$$\n\n$$F = k u$$\n";
    assert_eq!(told_of(&read(text, &[]), "k"), ["", "is $\\frac{E S}{L}$"]);
    for text in [
        // Two of them.
        "$$k = 2$$\n\n$$k = 3$$\n\n$$F = k u$$",
        // It holds at one place only.
        "$$k = 0 \\text{ at the wall}$$\n\n$$F = k u$$",
        "$$\\text{If } k = 0$$\n\n$$F = k u$$",
        "$$2 k = 3$$\n\n$$F = k u$$",
        // It is told of something else by then.
        "## Exercise 1\n\n$$k = 2$$\n\n## Exercise 2\n\n$$F = k u$$",
        "$$F = k u$$\n\n$$k = 2$$",
    ] {
        let told = told_of(&read(text, &[]), "k");
        let at = text.matches('k').count() - 1;
        let last = if text.starts_with("$$F") { 0 } else { at };
        assert_eq!(told[last], "", "{text}");
    }
}

/// "Of length `$L = 2$` m": the word belongs to the number.
#[test]
fn a_value_is_told_with_its_name() {
    for (text, sign, means) in [
        (
            "Two bars have length $L=2.00\\ \\text{m}$ and section $S=3$ mm².",
            "L",
            "length, $2.00\\ \\text{m}$",
        ),
        (
            "Two bars have length $L=2.00\\ \\text{m}$ and section $S=3$ mm².",
            "S",
            "section, $3$ mm²",
        ),
        ("Une masse $m = 4$ kg tombe.", "m", "masse, $4$ kg"),
        ("The mass $m$ falls. Here $m = 4$ kg.", "m", "mass, $4$ kg"),
        (
            "$a = 3$ m is the arm of the force.",
            "a",
            "is the arm of the force, $3$ m",
        ),
        // No word is made up.
        ("All of them have $n = 5$.", "n", "is $5$"),
        ("The half length $c = 5$ m.", "c", "is $5$ m"),
        // The name is sure where there are two numbers, and the number is not.
        ("The mass $m = 4$ kg. The mass $m = 5$ kg.", "m", "mass"),
    ] {
        let text = format!("{text}\n\n$$q = {sign} z$$\n");
        let told = told_of(&read(&text, &[]), sign);
        assert_eq!(told.last().map(String::as_str), Some(means), "{text}");
    }
    check(&[
        Note {
            text: "## Exercise 1\n\nA bar of length $L = 2$ m hangs.\n\n$$F = k L$$\n\n\
                   ## Exercise 2\n\nA coil with inductance $L = 5$ turns.\n\n$$U = L i$$\n",
            list: &["L  length of the bar"],
            sign: "L",
            told: &[
                "length of the bar",
                "length of the bar",
                "inductance, $5$",
                "inductance, $5$",
            ],
        },
        Note {
            text: "$b = \\{e_1, e_2\\}$ is a basis of the plane.\n\n\
                   ## Bar\n\nIt has the width $b = 3$ mm.\n\n$$A = b h$$\n",
            list: &["b  basis of the plane"],
            sign: "b",
            told: &["basis of the plane", "width, $3$ mm", "width, $3$ mm"],
        },
    ]);
}

/// A line of the list can be a whole sentence of the note, with the sign in it.
#[test]
fn a_list_that_quotes_the_note_means_the_same() {
    let quoted = "$I$ second moment of area.";
    let text = "$$M = E I c$$\n\n$q$ load, $I$ second moment of area.\n";
    let reading = read(text, &["I  $I$ second moment of area."]);
    assert_eq!(told_of(&reading, "I"), [quoted; 2]);
    let marks = reading.study.formulas.iter().flat_map(|it| &it.rows);
    assert_eq!(marks.flat_map(|row| &row.marks).count(), 2, "with Space");
}

#[test]
fn a_number_from_before_does_not_go_with_a_new_meaning() {
    for (text, sign, means) in [
        // The number is that of the spring.
        (
            "Here $k = 3$ N/m.\n\nFrom now on $k$ is the conductivity.",
            "k",
            "",
        ),
        (
            "The stiffness $k = 3$ N/m.\n\n## Heat\n\nThe conductivity $k$ is low.",
            "k",
            "conductivity",
        ),
        (
            "$k$ is the stiffness.\n\n$$k = 3$$\n\nLet $k$ be the conductivity.",
            "k",
            "",
        ),
        // Two names in one breath.
        (
            "A disc of radius $R$ presses with the reaction $R$ on the wall.",
            "R",
            "",
        ),
        // The same name, so the number stays.
        (
            "The mass $m = 4$ kg.\n\n## Step 1\n\nThe mass $m$ falls.",
            "m",
            "mass, $4$ kg",
        ),
    ] {
        let text = format!("{text}\n\nIt goes on.\n\n$$q = {sign} z$$\n");
        let told = told_of(&read(&text, &[]), sign);
        assert_eq!(told.last().map(String::as_str), Some(means), "{text}");
    }
}

/// What Space shows at each place of a letter that the question knows too.
fn told_by_space(reading: &Reading, sign: &str) -> Vec<String> {
    let rows = reading.study.formulas.iter().flat_map(|it| &it.rows);
    let marks = rows.flat_map(|row| &row.marks).collect::<Vec<_>>();
    let signs = reading.rows.iter().flat_map(|row| &row.signs);
    let signs = signs.filter(|other| other.key == key(sign));
    let means = signs.map(|sign| {
        let mark = marks
            .iter()
            .find(|mark| sign.range.contains(&mark.range.start) && mark.entry.is_some());
        let entry = mark.and_then(|mark| mark.entry);
        entry.map_or(String::new(), |entry| {
            reading.study.names[entry].means.clone()
        })
    });
    means.collect()
}

#[test]
fn a_line_of_the_list_counts_where_the_note_names_the_same_quantity() {
    let text = "# A shelf\n\n## Statement\n\n\
                A shelf of length $a = 2.00\\ \\text{m}$ carries a uniform load \
                $p = 5.00\\ \\text{N/m}$. A cord pulls with a constant force $T$ a distance $h$ \
                above it.\n\n1. Find the bending moment $M(x)$.\n\n\
                > [!info] Assumptions\n> 1. **Even load.** The same $p$ on every part.\n\n\
                ## 1. Forces\n\n$$S = \\frac{pa}{2} + T h$$\n\nCut it at $x$:\n\n\
                $$M(x) = S\\,x - \\frac{p\\,x^2}{2}$$\n\n$$B = B_0 + M(x)$$\n\n\
                where $B_0$ is the moment at $x = 0$.";
    let reading = read(
        text,
        &[
            "p    load on each metre of shelf",
            "T    pull of the cord",
            "h    gap between the cord and the shelf",
            "M    bending moment",
            "B_0  moment at $x=0$",
        ],
    );
    for (sign, means, count) in [
        ("p", "load on each metre of shelf", 4),
        ("T", "pull of the cord", 2),
        ("h", "gap between the cord and the shelf", 2),
        ("M(x)", "bending moment", 3),
        ("B_0", "moment at $x=0$", 2),
    ] {
        let wanted = vec![means.to_string(); count];
        assert_eq!(told_of(&reading, sign), wanted, "{sign}");
        assert_eq!(told_by_space(&reading, sign), wanted, "{sign} by Space");
    }
}

#[test]
fn a_line_of_the_list_counts_before_the_note_names_the_same_quantity() {
    let text = "Water leaves the hose at $v=15$ m/s.\n\n\
                1. The jet keeps a uniform speed $v = 15$ m/s.\n\n$$Q = v A$$";
    let reading = read(text, &["v  uniform speed of the jet"]);
    let wanted = vec!["uniform speed of the jet".to_string(); 3];
    assert_eq!(told_of(&reading, "v"), wanted);
    assert_eq!(told_by_space(&reading, "v"), wanted);
}

#[test]
fn a_line_of_the_list_does_not_count_for_another_of_the_same_kind() {
    for (text, line) in [
        (
            "A tube of inner radius $a$ turns.\n\n$$A = \\pi a^2$$",
            "a  radius of the wire",
        ),
        (
            "The final speed $a$ is small.\n\n$$A = \\pi a^2$$",
            "a  initial speed of the ball",
        ),
        (
            "The shear stress $a$ is small.\n\n$$A = \\pi a^2$$",
            "a  normal stress in the bar",
        ),
        (
            "The length of the rail $a$ changes.\n\n$$A = \\pi a^2$$",
            "a  length of the cord",
        ),
    ] {
        let reading = read(text, &[line]);
        let told = told_of(&reading, "a");
        let means = line.trim_start_matches("a  ");
        assert!(told.iter().all(|told| told != means), "{told:?} in {text}");
        assert_eq!(told_by_space(&reading, "a"), ["", ""], "{text}");
    }
}

#[test]
fn a_definition_counts_beside_a_link_and_without_its_small_words() {
    check(&[
        Note {
            text: "Here $s$ is the pull on the cord, half of the whole (see [[Cords|the cords]]), \
                   and $n$ is the number of turns.\n\n$$n s = 3$$",
            list: &[],
            sign: "s",
            told: &["is the pull on the cord, half of the whole"; 2],
        },
        Note {
            text: "Here $s$ is the pull on the cord, half of the whole (see [[Cords|the cords]]), \
                   and $n$ is the number of turns.\n\n$$n s = 3$$",
            list: &[],
            sign: "n",
            told: &["is the number of turns"; 2],
        },
        Note {
            text: "$n$ is the number of turns and $s$ the pull on the cord.\n\n$$n s = 3$$",
            list: &[],
            sign: "s",
            told: &["the pull on the cord"; 2],
        },
        Note {
            text: "$n$ is the number of turns and $s$ the pull on the cord.\n\n$$n s = 3$$",
            list: &[],
            sign: "n",
            told: &["is the number of turns"; 2],
        },
        Note {
            text: "We take small turns, where $s$ is distance along the cord and $w$ is axial \
                   displacement.\n\n$$w = 2 s$$",
            list: &[],
            sign: "s",
            told: &["is distance along the cord"; 2],
        },
        Note {
            text: "We take small turns, where $s$ is distance along the cord and $w$ is axial \
                   displacement.\n\n$$w = 2 s$$",
            list: &[],
            sign: "w",
            told: &["is axial displacement"; 2],
        },
        Note {
            text: "$s$ is the pull, half the difference between the longest and the shortest cord \
                   (see [[Cords]]), and $n$ is the number of turns.\n\n$$n s = 3$$",
            list: &[],
            sign: "n",
            told: &["is the number of turns"; 2],
        },
        // These tell how it is, or are about something else.
        Note {
            text: "We take small turns, where $s$ is time independent.\n\n$$w = 2 s$$",
            list: &[],
            sign: "s",
            told: &["", ""],
        },
        Note {
            text: "$d$ is the way between $r$ and $s$ the cord spans.\n\n$$w = 2 s$$",
            list: &[],
            sign: "s",
            told: &["", ""],
        },
    ]);
}

#[test]
fn a_letter_that_the_file_marks_is_no_unit() {
    let text = "$$r = \\frac{h}{k}$$\n\nTwice as much:\n\n$$r = \\frac{4\\,h}{k}$$";
    let file = json!({
        "study": 1,
        "list": ["h  loss to the air", "k  flow in the bar"],
        "rows": [{ "row": "r = \\frac{@h{h}}{k}" }, { "row": "r = \\frac{4\\,@h{h}}{k}" }],
    });
    let reading = Reading::new(text.to_string(), Some(&file.to_string()));
    let wanted = vec!["loss to the air".to_string(); 2];
    assert_eq!(told_of(&reading, "h"), wanted);
    assert_eq!(told_by_space(&reading, "h"), wanted);
}
