//! What a note says, without a window.

use indoc::indoc;
use pretty_assertions::assert_eq;
use serde_json::json;

use crate::{
    footnote::{Insertion, Spot, insertions, kept},
    read::{Reading, Reply, Sign},
    signs::{key, signs, typed},
};

fn found(row: &str) -> Vec<String> {
    signs(row, &[]).into_iter().map(|sign| sign.key).collect()
}

#[test]
fn a_sign_has_all_that_makes_it_another_one() {
    for (row, expected) in [
        (r"u'(L) = u(L) - u", vec!["u'(L)", "u(L)", "u"]),
        (r"[k_e] \{ v \} = k v", vec!["[k_e]", r"\{v\}", "k", "v"]),
        (r"\left[ K \right] + K_{12}", vec!["[K]", "K_{12}"]),
        (r"\dot{x} + \bar x_{0}", vec![r"\dot x", r"\bar x_0"]),
        (
            r"dN + N\,dx + \mathrm{d}y",
            vec!["dN", "N", "dx", r"\mathrm dy"],
        ),
        (r"\Delta T \cdot \alpha", vec![r"\Delta T", r"\alpha"]),
        // A power is none of its name, but an index above or a transposed one is.
        (
            r"r^2 + r^{-1} + A^T + r^2_i",
            vec!["r", "r", "A^T", "r^2_i"],
        ),
        (
            r"\frac{\partial w}{\partial z}",
            vec![r"\partial w", r"\partial z"],
        ),
        (r"\frac{d^2 w}{dz^2}", vec!["d^2w", "dz"]),
        (r"e^{-t / \tau} + e^{(1)}", vec!["t", r"\tau", "e^{(1)}"]),
        (r"u^{n+1} - u^n", vec!["u^{n+1}", "u^n"]),
        // Units, functions, tags and numbers stand for nothing one can ask about.
        (
            r"F = 12\,\text{kN} \cdot \sin\beta \tag{3a}",
            vec!["F", r"\beta"],
        ),
        (r"\begin{array}{cc} a & b \end{array}", vec!["a", "b"]),
        (r"k(a + b)", vec!["k", "a", "b"]),
    ] {
        assert_eq!(found(row), expected, "{row}");
    }
    assert_eq!(key(r"x_{e}^{\prime}"), key("x_e'"));
    // A named power is an index: then another power is no square either.
    let named = [key("q^1")];
    let keys = signs("q^1 + q^2", &named);
    assert_eq!(
        keys.iter().map(|sign| &sign.key).collect::<Vec<_>>(),
        ["q^1", "q^2"]
    );
}

#[test]
fn a_named_sign_is_quoted_without_what_stands_around_it() {
    let named = [key("T_a"), key("dx"), key("(a + b)")];
    let row = r"h \left( T - T_a \right) \,dx\, \left( a + b \right) + (a + b)";
    let quoted = signs(row, &named).into_iter().map(|sign| &row[sign.range]);
    let expected = ["h", "T", "T_a", "dx", r"\left( a + b \right)", "(a + b)"];
    assert_eq!(quoted.collect::<Vec<_>>(), expected);
}

#[test]
fn a_sign_can_be_typed_as_it_looks() {
    for (written, typing) in [
        (r"\sigma_{\text{max}}", "sigma_max"),
        (r"\sigma_{\text{max}}", "σ_max"),
        (r"u'(L)", "u’(L)"),
        (r"[k_{e}]", "[k_e]"),
        (r"\Delta T", "ΔT"),
    ] {
        assert_eq!(typed(written), typed(typing), "{typing}");
    }
    assert_ne!(typed("u'"), typed("u"));
    assert_ne!(typed("[k]"), typed("k"));
}

const SPRINGS: &str = indoc! {r"
    # Two springs

    Here $g$ is the pull of the earth. In this sheet $u$ is the way down.

    ## Exercise 1

    A cart hangs on a spring, where $k$ is the stiffness of the spring and $m$ is the
    mass of the cart. Here $k_e$ denotes the stiffness of one element.

    $$
    k u = m g
    $$

    ### Step 2

    $$
    [k_e] = k_e \cdot k
    $$

    ## Exercise 2

    A wall lets heat through, where $k$ is the conductivity of the wall.

    $$
    q = k \frac{\Delta T}{e} + m
    $$

    If $e$ is the thickness, the wall is thin. $\Delta T$ is the largest here.
"};

fn sign(reading: &Reading, tex: &str, after: &str) -> (Sign, usize) {
    let from = reading.text.find(after).expect("the words are there");
    let sign = reading
        .rows
        .iter()
        .flat_map(|row| &row.signs)
        .find(|sign| sign.range.start >= from && sign.key == key(tex));
    let sign = sign.expect("the sign is there").clone();
    let at = sign.range.start;
    (sign, at)
}

/// The words that answer for a sign after some words of the note.
fn says(reading: &Reading, tex: &str, after: &str) -> Option<String> {
    let (sign, at) = sign(reading, tex, after);
    match reading.answer(&sign, at) {
        Reply::Says(answer) => {
            assert_eq!(answer.tex, sign.tex);
            Some(answer.words)
        }
        Reply::Elsewhere(_) | Reply::Silent => None,
    }
}

#[test]
fn only_what_the_note_plainly_says_is_quoted() {
    let reading = Reading::new(SPRINGS.into(), None);
    let first = "k u = m g";
    let step = "### Step 2";
    let second = "q = k";
    let words = |tex, after| says(&reading, tex, after);
    // One letter with two meanings, each in its exercise.
    assert_eq!(
        words("k", first).as_deref(),
        Some("is the stiffness of the spring")
    );
    assert_eq!(
        words("k", second).as_deref(),
        Some("is the conductivity of the wall")
    );
    assert_eq!(
        words("m", first).as_deref(),
        Some("is the mass of the cart")
    );
    assert_eq!(
        words("g", first).as_deref(),
        Some("is the pull of the earth")
    );
    // Words that lead in might say anything, also "beside".
    assert_eq!(words("u", first), None);
    // An index, and a bracket around it.
    assert_eq!(
        words("k_e", step).as_deref(),
        Some("denotes the stiffness of one element")
    );
    assert_eq!(words("[k_e]", step), None);
    // A condition and a comparison are no meaning.
    assert_eq!(words("e", second), None);
    assert_eq!(words(r"\Delta T", second), None);
    // The other exercise is told, not quoted.
    let (mass, at) = sign(&reading, "m", second);
    let Reply::Elsewhere(place) = reading.answer(&mass, at) else {
        panic!("another exercise says it");
    };
    assert_eq!(reading.name_of(&place, at), "Exercise 1, further up");
}

#[test]
fn the_names_of_the_second_file_come_first_and_keep_to_their_places() {
    let file = json!({
        "study": 1,
        "list": [
            "m  mass on the spring",
            "q  heat flow",
            "q  load per metre",
            "@wall  how well the wall conducts",
            r"\Delta T  A wall lets heat through",
        ],
        "rows": [{ "row": r"q = @wall{k} \frac{\Delta T}{e} + m" }],
    });
    let reading = Reading::new(SPRINGS.into(), Some(&file.to_string()));
    let words = |tex, after| says(&reading, tex, after);
    assert_eq!(
        words("m", "k u = m g").as_deref(),
        Some("mass on the spring")
    );
    // The list has it twice, and the note does not say which.
    assert_eq!(words("q", "q = k"), None);
    let marked = reading
        .rows
        .iter()
        .flat_map(|row| &row.signs)
        .find(|sign| sign.key == "@wall")
        .expect("the marked piece");
    let Reply::Says(answer) = reading.answer(marked, marked.range.start) else {
        panic!("the file names it");
    };
    assert_eq!(
        (answer.tex.as_str(), answer.words.as_str()),
        ("k", "how well the wall conducts")
    );
    // The words stand in the note, once.
    let (wall, at) = sign(&reading, r"\Delta T", "q = k");
    let Reply::Says(answer) = reading.answer(&wall, at) else {
        panic!("the file names it");
    };
    let place = answer.place.expect("the note has these words");
    assert_eq!(&reading.text[place], "A wall lets heat through");
}

#[test]
fn a_letter_that_is_not_explained_is_not_guessed() {
    for text in [
        "The load $P$ pulls. $P$ rises.",
        "$P$ is not the load.",
        "$P$ is the load? $P$",
        "Suppose $P$ is the load.",
        "Beside $P$ is the load of the beam.",
        "$P = 3$ is the load, so $P$ counts.",
        "$P$ is the same as before.",
        "$P$ is the first to vanish. $P$",
        "$P$ is the quantity we want. $P$",
        "$P$ is the load in case A. $P$",
        "> [!warning] Mistake\n> $P$ is the load.\n\n$P$",
        "## Common mistakes\n\n$P$ is the load. $P$",
        "$P$ is the load.\n\n$P$ is the power.",
        "`$P$ is the load`, $P$",
        "%% $P$ is the load. %%\n\nand $P$",
        "- $P$: the load",
        "**Exercise 1** $P$ is the load.\n\n**Exercise 2** Find $P$.\n\n### Step 1\n\n$P$",
    ] {
        let reading = Reading::new(text.into(), None);
        let last = reading.rows.last().and_then(|row| row.signs.last());
        let last = last.expect("a sign");
        assert!(
            !matches!(reading.answer(last, last.range.start), Reply::Says(_)),
            "{text}"
        );
    }
}

/// A sign that is used for something else too, in whatever words.
#[test]
fn a_second_meaning_in_other_words_silences_the_first() {
    for more in [
        "At the end $F$ is the weight.",
        "From now on $F$ denotes friction.",
        "Let $F$ be the friction.",
        "$F$ (the friction) grows.",
        "Then $F$, the friction, is small.",
        "Later $F$ is no longer the load.",
        "If $x = 0$, $F$ is the support reaction.",
    ] {
        let note = format!("$F$ is the load on the bar.\n\n{more}\n\nSo $F$ stays.");
        let reading = Reading::new(note, None);
        assert_eq!(says(&reading, "F", "So $F$"), None, "{more}");
    }
    for more in [
        "So $F$ is the load we know.",
        "$F$ is the largest in the middle.",
        "A load $F$, a length $L$, and $G$.",
        "# Later\n\nThere $F$ is the friction.\n\n# Again",
        "> [!warning]\n> $F$ is the friction.",
        "## Common mistakes\n\n$F$ is the friction.",
    ] {
        let note = format!("$F$ is the load.\n\nSo $F$ stays.\n\n{more}");
        let reading = Reading::new(note, None);
        assert_eq!(
            says(&reading, "F", "So $F$").as_deref(),
            Some("is the load"),
            "{more}"
        );
    }
}

fn keep(note: &str, spot: Spot) -> Option<String> {
    let mut note = note.to_string();
    let changes = insertions(&note, &spot, "F", "is the force")?;
    for Insertion { at, text } in changes.into_iter().rev() {
        note.insert_str(at, &text);
    }
    Some(note)
}

#[test]
fn a_footnote_adds_and_changes_nothing() {
    let place = |note: &str, formula: &str| {
        let start = note.find(formula).expect("the formula");
        start..start + formula.len()
    };
    let end = "\n\n[^sz-ask-1]: $F$ is the force";
    let words = "So $F$ pulls, and $G$ too.  ^so\n";
    assert_eq!(
        keep(words, Spot::InLine(place(words, "$F$"))),
        Some(format!("So $F$ pulls, and $G$ too.[^sz-ask-1]  ^so{end}\n"))
    );
    let table = "| a | $F$ \\| b | c |\n| - | - | - |\n";
    assert_eq!(
        keep(table, Spot::InLine(place(table, "$F$"))),
        Some(format!(
            "| a | $F$ \\| b[^sz-ask-1] | c |\n| - | - | - |{end}\n"
        ))
    );
    let led = "Now pull:\n\n$$\nF = 2\n$$\n\nDone.\n\n\n";
    assert_eq!(
        keep(led, Spot::Display(place(led, "$$\nF = 2\n$$"))),
        Some(format!(
            "Now pull:[^sz-ask-1]\n\n$$\nF = 2\n$$\n\nDone.{end}\n\n\n"
        ))
    );
    let boxed = "# Pull\n\n> $$F = 2$$\n> so";
    assert_eq!(
        keep(boxed, Spot::Display(place(boxed, "$$F = 2$$"))),
        Some(format!(
            "# Pull\n\n> $$F = 2$$\n> \n> [^sz-ask-1]\n> so{end}"
        ))
    );
    let taken = "$F$[^sz-ask-1]\n\n[^sz-ask-1]: old";
    let changes = insertions(taken, &Spot::InLine(0..3), "F", "new").expect("a place");
    assert_eq!(changes[0].text, "[^sz-ask-2]");
    assert_eq!(keep("| a |\n| - |", Spot::Line(0)), None);
}

#[test]
fn an_answer_the_plugin_kept_is_read() {
    let note = "Pull at $F_1$.[^sz-ask-2] Here.[^sz-ask-1][^3]\n\n[^3]: mine\n\n\
                [^sz-ask-1]: only words\n\n[^sz-ask-2]: $F_1$ load at $x = 0$\n";
    let kept = kept(note)
        .into_iter()
        .map(|kept| (kept.name, kept.tex, kept.words))
        .collect::<Vec<_>>();
    assert_eq!(
        kept,
        [
            ("2".into(), Some("F_1".into()), "load at $x = 0$".into()),
            ("1".into(), None, "only words".into()),
        ]
    );
}
