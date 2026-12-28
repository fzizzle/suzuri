//! What a note says, without a window.

use indoc::indoc;
use pretty_assertions::assert_eq;
use serde_json::json;

use crate::{
    footnote::{Insertion, Spot, insertions, kept},
    read::{Reading, Reply, Sign},
    signs::{SignKind, in_general, key, signs, typed},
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
            vec!["w", r"\frac{\partial w}{\partial z}", "z"],
        ),
        (r"\frac{d^2 w}{dz^2}", vec!["w", r"\frac{d^2w}{dz^2}", "z"]),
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
fn a_derivative_gives_its_letters_and_itself() {
    for (row, expected) in [
        (
            r"\frac{\partial^2 M}{\partial x^2}",
            vec!["M", r"\frac{\partial^2M}{\partial x^2}", "x"],
        ),
        // The operator alone has no letter on top.
        (r"\frac{d}{dx} u", vec!["x", r"\frac d{dx}", "u"]),
        (
            r"k \, d^2 T / dx^2 + q",
            vec!["k", "T", "d^2T/dx^2", "x", "q"],
        ),
        (
            r"\dfrac{\mathrm{d} \sigma_{xx}}{\mathrm{d} x_1}",
            vec![
                r"\sigma_{xx}",
                r"\dfrac{\mathrm d\sigma_{xx}}{\mathrm dx_1}",
                "x_1",
            ],
        ),
        (
            r"\tfrac{\partial^2 u}{\partial x \, \partial y}",
            vec!["u", r"\tfrac{\partial^2u}{\partial x\partial y}", "x", "y"],
        ),
        // One in the other, each after what it is of.
        (
            r"\frac{d}{dx}\left( \frac{dw}{dx} \right)",
            vec!["x", r"\frac d{dx}", "w", r"\frac{dw}{dx}", "x"],
        ),
    ] {
        assert_eq!(found(row), expected, "{row}");
    }
    let whole = signs(r"\frac{dM}{dx}", &[]).swap_remove(1);
    assert_eq!((whole.kind, whole.range), (SignKind::Derivative, 0..13));
}

#[test]
fn a_change_outside_a_fraction_stays_one_sign() {
    for (row, expected) in [
        ("dN = q dx", vec!["dN", "q", "dx"]),
        (
            r"\alpha \Delta T + \delta u",
            vec![r"\alpha", r"\Delta T", r"\delta u"],
        ),
        (r"\frac{\Delta T}{e}", vec![r"\Delta T", "e"]),
        // A diameter is no change, on the line or under it.
        (r"\frac{d_1}{d_2}", vec!["d_1", "d_2"]),
        (r"\frac{d + t}{L}", vec!["d", "t", "L"]),
        (r"\frac{4 Q}{\pi d^2}", vec!["Q", r"\pi", "d"]),
        (r"\frac{d}{2}", vec!["d"]),
        (r"\frac{d}{L}", vec!["d", "L"]),
        ("dN / A", vec!["dN", "A"]),
    ] {
        assert_eq!(found(row), expected, "{row}");
    }
}

#[test]
fn a_named_derivative_still_wins() {
    // A part of it that has a name is one sign, and the whole keeps its own name.
    let named = [key(r"\partial^2 M"), key("dw"), key(r"E I \frac{dw}{dx}")];
    let keys = |row: &str| {
        let signs = signs(row, &named).into_iter().map(|sign| sign.key);
        signs.collect::<Vec<_>>()
    };
    assert_eq!(
        keys(r"\frac{\partial^2 M}{\partial x^2}"),
        [r"\partial^2M", r"\frac{\partial^2M}{\partial x^2}", "x"]
    );
    assert_eq!(keys(r"\frac{dw}{dx}"), ["dw", r"\frac{dw}{dx}", "x"]);
    assert_eq!(keys(r"E I \frac{dw}{dx}"), [r"EI\frac{dw}{dx}"]);
    // A name of its own does not take those of its letters away.
    let itself = [key(r"\frac{dw}{dx}")];
    let signs = signs(r"\frac{dw}{dx}", &itself).into_iter();
    assert_eq!(
        signs.map(|sign| sign.key).collect::<Vec<_>>(),
        ["w", r"\frac{dw}{dx}", "x"]
    );

    let note = "Bend it:\n\n$$\n\\theta = \\frac{dw}{dx} + \\frac{du}{dx}\n$$\n\n\
                Here $\\frac{du}{dx}$ is the stretch of the bar.\n";
    let list = json!({"study": 1, "list": [r"\frac{dw}{dx}  slope of the beam"]});
    let reading = Reading::new(note.into(), Some(&list.to_string()));
    assert_eq!(
        says(&reading, r"\frac{dw}{dx}", "Bend").as_deref(),
        Some("slope of the beam")
    );
    assert_eq!(
        says(&reading, r"\frac{du}{dx}", "Bend").as_deref(),
        Some("is the stretch of the bar")
    );
}

#[test]
fn a_derivative_says_what_it_is_in_any_note() {
    for (tex, words) in [
        (
            r"\frac{\partial^2 M}{\partial x^2}",
            Some("How fast $M$ changes along $x$, taken twice."),
        ),
        (r"\frac{dT}{dt}", Some("How fast $T$ changes with $t$.")),
        (
            "d^3 w/dx^3",
            Some("How fast $w$ changes along $x$, taken three times."),
        ),
        (
            r"\frac{d^n y}{dx^n}",
            Some("How fast $y$ changes along $x$, taken $n$ times."),
        ),
        (
            r"\frac{\partial^3 u}{\partial x^2 \partial t}",
            Some("How fast $u$ changes along $x$ (twice), then with $t$."),
        ),
        (
            r"\frac{d}{dx}",
            Some("How fast what comes after it changes along $x$."),
        ),
        ("dN", None),
        (r"\frac{a}{b}", None),
    ] {
        assert_eq!(in_general(tex).as_deref(), words, "{tex}");
    }
    // Only where the note itself is silent, and only of the whole.
    let reading = Reading::new("$$\nq = \\frac{dM}{dx}\n$$\n".into(), None);
    let (whole, at) = sign(&reading, r"\frac{dM}{dx}", "$$");
    let general = "How fast $M$ changes along $x$.";
    assert_eq!(reading.answer(&whole, at), Reply::General(general.into()));
    let (letter, at) = sign(&reading, "M", "$$");
    assert_eq!(reading.answer(&letter, at), Reply::Silent);
    assert_eq!(reading.whole_around(&letter), Some(whole));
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
        Reply::Kept(_) | Reply::Elsewhere(_) | Reply::General(_) | Reply::Silent => None,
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
        Some("is the mass of the cart")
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
        "The one $P$ pulls. $P$ rises.",
        "$P$ is not the load.",
        "$P$ is the load? $P$",
        "Suppose $P$ is the load.",
        "Beside $P$ is the load of the beam.",
        "$P$ is the same as before.",
        "$P$ is the first to vanish. $P$",
        "$P$ is the quantity we want. $P$",
        "$P$ is the load in case A. $P$",
        "> [!warning] Mistake\n> $P$ is the load.\n\n$P$",
        "## Common mistakes\n\n$P$ is the load. $P$",
        "$P$ is the load. $P$ is the power. $P$",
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

#[test]
fn a_value_in_the_note_answers() {
    for (text, words) in [
        (
            "Find $s$ with $a = 1/\\sqrt{2}$:\n\n$$\ns = k a\n$$",
            "is $1/\\sqrt{2}$",
        ),
        ("$$\ns = k a\n$$\n\nwhere $a = b / c$.", "is $b / c$"),
        (
            "The bar has $L = 2$ m and $a = 0.3$ m.\n\n$$\ns = k a\n$$",
            "is $0.3$ m",
        ),
        (
            "- $k = 4, a = 2^{x = 1}$\n\n$$\ns = k a\n$$",
            "is $2^{x = 1}$",
        ),
        ("Here $a = 3$. Again $a = 3$.\n\n$$\ns = k a\n$$", "is $3$"),
        // Neither a thin space nor a comma in brackets ends it.
        (
            "Then $a = \\frac{1}{E}\\,\\beta$.\n\n$$\ns = k a\n$$",
            "is $\\frac{1}{E}\\,\\beta$",
        ),
        (
            "Then $a = \\langle 1, 2 \\rangle$, $b = 1$.\n\n$$\ns = k a\n$$",
            "is $\\langle 1, 2 \\rangle$",
        ),
        (
            "Then:\n\n$$\na = \\big\\langle 1,\\ 2 \\rangle,\\quad b = 1\n$$\n\n$$\ns = k a\n$$",
            "is $\\big\\langle 1,\\ 2 \\rangle$",
        ),
        // What is nearer counts, and words come first.
        (
            "Here $a = 3$.\n\n## Later\n\nNow $a = 4$.\n\n$$\ns = k a\n$$",
            "is $4$",
        ),
        (
            "Here $a = 3$ and $a$ is the arm.\n\n$a$ is the arm.\n\n$$\ns = k a\n$$",
            "is the arm",
        ),
    ] {
        let reading = Reading::new(text.into(), None);
        assert_eq!(
            says(&reading, "a", "s = k").as_deref(),
            Some(words),
            "{text}"
        );
    }
    for text in [
        "At $a = 3$ it stops.",
        "On $a = 3, 4$ it stops.",
        "Here $s\\,a = 3$.",
        "It stops for $b = 1$ and $a = 3$.",
        "Then $a = 3$ at the wall.",
        "If $a = 3$ it stops.",
        "Is $a = 3$?",
        "Here $a = 3$. There $a = 4$.",
        "So $a^2 = 3$ and $2 a = 3$ and $a = a + b$.",
        "> [!warning] Mistake\n> $a = 3$",
        // Along such a sign one goes, and it is at `L` for a moment only.
        "With $a = L$ in $w(a) = 1$ it is short.",
        "With $a = L$ in $\\frac{\\partial w}{\\partial a}$ it is short.",
        "With $a = L$ in $\\int w \\, da$ it is short.",
    ] {
        let note = format!("{text}\n\n$$\ns = k a\n$$");
        let reading = Reading::new(note, None);
        let (sign, at) = sign(&reading, "a", "s = k");
        assert_eq!(reading.answer(&sign, at), Reply::Silent, "{text}");
    }
}

#[test]
fn a_value_counts_in_its_exercise_and_above_the_sheet() {
    let note = "## Exercise 1\n\n### Given\n\n$a = 3$\n\n### Step 1\n\n$b = 5$\n\n### Step 2\n\n\
                $$\ns = b a\n$$\n\n## Exercise 2\n\n$$\nr = b a\n$$\n";
    let reading = Reading::new(note.into(), None);
    assert_eq!(says(&reading, "a", "s = b").as_deref(), Some("is $3$"));
    let (b, at) = sign(&reading, "b", "s = b");
    assert!(matches!(reading.answer(&b, at), Reply::Elsewhere(_)));
    for tex in ["a", "b"] {
        let (other, at) = sign(&reading, tex, "r = b");
        assert_eq!(reading.answer(&other, at), Reply::Silent, "{tex}");
    }
    let below = "$$\ns = k a\n$$\n\nIn the end $a = 7$.\n";
    let reading = Reading::new(below.into(), None);
    let (a, at) = sign(&reading, "a", "s = k");
    let sheet = below.find("In the end").expect("the end");
    assert_eq!(reading.above_sheet(&a, at, sheet), None);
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

/// Two exercises, in which one letter stands for two things.
const TWO_MEANINGS: &str = "# Two bars\n\n\
    ## Exercise 1\n\n$$\nT = 2 a\n$$\n\n\
    ## Exercise 2\n\n$$\nT = 3 b\n$$\n";

fn kept_for(row: &str, says: &str) -> crate::keep::Entry {
    crate::keep::Entry {
        sign: Some("T".into()),
        row: row.into(),
        nth: None,
        name: None,
        says: says.into(),
        by: "claude".into(),
        model: None,
        on: "2030-01-01".into(),
    }
}

#[test]
fn a_kept_answer_is_for_its_own_exercise() {
    let file = crate::keep::with_entry(None, &kept_for("T = 2 a", "The pull in the bar."));
    let reading = Reading::new(TWO_MEANINGS.into(), file.as_deref());
    let kept = |after: &str| {
        let (sign, at) = sign(&reading, "T", after);
        matches!(reading.answer(&sign, at), Reply::Kept(_))
    };
    assert!(kept("## Exercise 1"));
    assert!(!kept("## Exercise 2"), "there it is the warmth, say");
}

#[test]
fn an_answer_that_is_kept_leaves_that_of_another_exercise() {
    let first = kept_for("T = 2 a", "The pull in the bar.");
    let second = kept_for("T = 3 b", "How warm the bar is.");
    let file = crate::keep::with_entry(None, &first).expect("a file");
    let file = crate::keep::with_entry(Some(&file), &second).expect("a file");
    assert_eq!(crate::keep::entries(&file), [first, second]);
}

#[test]
fn an_answer_is_kept_for_its_exercise_where_another_has_the_same_row() {
    let note = TWO_MEANINGS.replace("T = 3 b", "T = 2 a");
    let reading = Reading::new(note.clone(), None);
    let (_, at) = sign(&reading, "T", "## Exercise 2");
    let row = reading.row_at(at).expect("a row");
    let mut entry = kept_for("T = 2 a", "How warm the bar is.");
    entry.nth = reading.which_for_signs(row);
    assert_eq!(entry.nth, Some([2, 2]));
    let file = crate::keep::with_entry(None, &entry);
    let reading = Reading::new(note, file.as_deref());
    let kept = |after: &str| {
        let (sign, at) = sign(&reading, "T", after);
        matches!(reading.answer(&sign, at), Reply::Kept(_))
    };
    assert!(kept("## Exercise 2"));
    assert!(!kept("## Exercise 1"));
}

#[test]
fn study_keys_keep_a_visible_definition_even_when_the_list_quotes_a_hidden_one() {
    let source = "Here $J$ is the inertia of the gate.\n\n$$\nJ = 8\n$$\n\nHere $J$ is the inertia of the wheel.";
    let list = r#"{"study":1,"list":["J  inertia of the wheel"]}"#;
    let reading = Reading::new(source.into(), Some(list));
    let (sign, at) = sign(&reading, "J", "$$");
    let from = source.rfind("Here").expect("the last paragraph");
    let Some(Reply::Says(answer)) = reading.above_sheet(&sign, at, from) else {
        panic!("the definition above the sheet is still there");
    };
    assert_eq!(answer.words, "is the inertia of the gate");
}

#[test]
fn only_words_about_the_sign_are_an_answer_under_the_sheet() {
    let list = r#"{"study":1,"list":["m  mass"]}"#;
    let above = "The cart rolls.\n\n$$\nF = m a\n$$\n\nNow stop it.\n\n";
    let answer = |below: &str| {
        let reading = Reading::new(format!("{above}{below}"), Some(list));
        let (sign, at) = sign(&reading, "m", "$$");
        reading.above_sheet(&sign, at, above.len())
    };
    for below in [
        "A massive wheel turns with $m$ on it.",
        "The mass of the gate is not asked, and $t$ is a time.",
        "The mass is in no \\min of $\\min t$.",
        "And so on.\n\n[^sz-ask-1]: $m$ mass",
    ] {
        match answer(below) {
            Some(Reply::Says(said)) => assert_eq!((&*said.words, said.place), ("mass", None)),
            reply => panic!("{below}: {reply:?}"),
        }
    }
    for below in [
        "Here $m$ is the mass of the cart.",
        "The mass:\n$$\nm = 4\n$$",
        "It has the mass $\\hat m$.",
    ] {
        assert_eq!(answer(below), None, "{below}");
    }
}

#[test]
fn a_list_of_names_is_not_a_list_of_instructions_or_results() {
    for sentence in [
        "$P$ grows, $A$ decreases.",
        "$P$ doubles the load, $A$ halves the area.",
        "$P$ positive, $A$ negative.",
        "$P$ load, $A$ area?",
        "If $P$ load, $A$ area.",
        "Compare $P$ load, $A$ area.",
        "$P$ load, $A$ area. $P$ is the power.",
        "> [!warning]\n> $P$ load, $A$ area.",
    ] {
        let reading = Reading::new(format!("$$P = A$$\n\n{sentence}"), None);
        assert_eq!(says(&reading, "P", "P = A"), None, "{sentence}");
    }
}

#[test]
fn the_quantity_named_in_an_instruction_can_answer_for_a_function() {
    let reading = Reading::new(
        "1. Find the period and the angular velocity $v(t)$.\n\n## Motion\n\n$$v(t) = a t$$".into(),
        None,
    );
    assert_eq!(
        says(&reading, "v(t)", "## Motion").as_deref(),
        Some("angular velocity")
    );
    let repeated = Reading::new(
        "Find the speed $v$. $v$ is the speed.\n\n$$v = 5$$".into(),
        None,
    );
    assert!(says(&repeated, "v", "$$").is_some());
    let covered = Reading::new("$$v = a t$$\n\nFind the speed $v$.".into(), None);
    let (asked, at) = sign(&covered, "v", "$$");
    let edge = covered.text.find("Find").expect("the instruction");
    assert_eq!(covered.above_sheet(&asked, at, edge), None);
    for instruction in [
        "Find the angular velocity $v(t) + c$.",
        "Find the angular velocity $v(t)$. Find the pressure $v(t)$.",
    ] {
        let reading = Reading::new(format!("{instruction}\n\n$$v(t) = a t$$"), None);
        assert_eq!(says(&reading, "v(t)", "$$"), None, "{instruction}");
    }
    // The name before the sign is one, whatever is asked of it.
    for instruction in [
        "Find the angular velocity $v(t)$ if the drive fails.",
        "Is the angular velocity $v(t)$?",
        "Find the value of the angular velocity $v(t)$.",
    ] {
        let reading = Reading::new(format!("{instruction}\n\n$$v(t) = a t$$"), None);
        let words = says(&reading, "v(t)", "$$");
        assert_eq!(words.as_deref(), Some("angular velocity"), "{instruction}");
    }
}

const BELT: &str = indoc! {r"
    # Sand on a belt

    Here $\dot n_a$ is the count of grains in a second. $U$ is the speed of the belt.

    $$
    S_x = \dot n_a\,U - \dot n_a\,W
    $$
"};

const BELT_NAMES: &str = r#"{"study": 1, "list": ["@off  what leaves", "@on  what comes"],
    "rows": [{"row": "S_x = @off{\\dot n_a\\,U} @on{- \\dot n_a\\,W}"}]}"#;

#[test]
fn the_signs_inside_a_named_piece_can_be_asked_too() {
    let reading = Reading::new(BELT.into(), Some(BELT_NAMES));
    let row = reading.rows.last().expect("the balance");
    let texts = row.signs.iter().map(|sign| sign.tex.as_str());
    assert_eq!(
        texts.collect::<Vec<_>>(),
        [
            "S_x",
            r"\dot n_a",
            r"\dot n_a\,U",
            "U",
            r"- \dot n_a\,W",
            r"\dot n_a",
            "W"
        ]
    );
    let said = |index: usize| match reading.answer(&row.signs[index], row.range.start) {
        Reply::Says(answer) => answer.words,
        reply => panic!("{reply:?}"),
    };
    assert_eq!(said(2), "what leaves");
    assert_eq!(said(3), "is the speed of the belt");
    assert_eq!(said(5), "is the count of grains in a second");
}

#[test]
fn a_named_piece_obeys_the_cover_on_both_clicks() {
    let text = "$$Q=P x$$\n\n## Result\n\n$$P=738$$";
    let file = json!({"study":1,"list":["@product  force, $P=738$","P  pressure of $738$"],"rows":[{"row":"Q=@product{P x}"}]});
    let reading = Reading::new(text.into(), Some(&file.to_string()));
    let row = &reading.rows[0];
    let sign = row.signs.iter().find(|it| it.tex == "P").unwrap();
    let piece = reading.whole_around(sign).unwrap();
    let from = text.find("##").unwrap();
    for asked in [sign, &piece] {
        assert!(
            !matches!(reading.above_sheet(asked,sign.range.start,from),Some(Reply::Says(answer)) if answer.words.contains("738"))
        );
    }
    let question =
        crate::sent::question(&reading, None, sign.range.start, &[from..text.len()], &[]);
    assert!(!question.context.contains("738"));
    assert_eq!(reading.text, text);
}

#[test]
fn a_named_piece_leaves_the_nearest_meaning_on_the_letter() {
    let text = "## Exercise 1\n\n$R$ is the radius of a wheel.\n\n## Exercise 2\n\n$R$ is the reaction at the wall.\n\n$$M=R h$$";
    let file = json!({"study":1,"list":["@turn  moment","R  radius of a wheel"],"rows":[{"row":"M=@turn{R h}"}]});
    let reading = Reading::new(text.into(), Some(&file.to_string()));
    let row = reading.rows.last().unwrap();
    let sign = row.signs.iter().find(|it| it.tex == "R").unwrap();
    assert!(
        matches!(reading.answer(sign,sign.range.start),Reply::Says(answer) if answer.words.contains("reaction"))
    );
    let whole = reading.whole_around(sign).unwrap();
    assert!(
        matches!(reading.answer(&whole,sign.range.start),Reply::Says(answer) if answer.words=="moment")
    );
    assert_eq!(reading.text, text);
}

#[test]
fn a_number_and_its_unit_in_a_named_piece_do_not_make_a_mass() {
    let text = r"$$Q=2\,m x$$";
    let file = json!({"study":1,"list":["@product  area","m  mass","x  width"],"rows":[{"row":r"Q=@product{2\,m x}"}]});
    let reading = Reading::new(text.into(), Some(&file.to_string()));
    let row = &reading.rows[0];
    assert!(row.signs.iter().any(|sign| sign.tex == "x"));
    assert!(!row.signs.iter().any(|sign| sign.tex == "m"));
}

#[test]
fn a_named_piece_leaves_the_differential_alone() {
    let text = r"$$F=k\frac{d x}{d t}$$";
    let file = json!({"study":1,"list":["@drag  drag","d  diameter","x  distance"],"rows":[{"row":r"F=@drag{k\frac{d x}{d t}}"}]});
    let reading = Reading::new(text.into(), Some(&file.to_string()));
    let row = &reading.rows[0];
    let x = row.signs.iter().find(|it| it.tex == "x").unwrap();
    assert_eq!(reading.whole_around(x).unwrap().kind, SignKind::Derivative);
    assert!(!row.signs.iter().any(|sign| sign.tex == "d"));
}
