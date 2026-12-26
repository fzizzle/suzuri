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
            let question = sent::question(&reading, Some(sign.tex.clone()), sign.range.start, &[]);
            let start = format!("${}$: ", sign.tex);
            let names = question.context.lines();
            let names = names
                .filter_map(|line| line.strip_prefix(&start))
                .collect::<Vec<_>>();
            let has_both = note.list.len() > 1 && told.is_empty();
            assert!(
                names.is_empty() || names == [told.as_str()] || has_both,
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
    let question = sent::question(&reading, Some("M(x)".into()), 2, &[]);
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
