use indoc::indoc;
use pretty_assertions::assert_eq;

use super::*;

fn titles(note: &str) -> Vec<Vec<String>> {
    exercises(note)
        .iter()
        .map(|exercise| {
            let steps = exercise.steps.iter();
            steps.map(|step| step.title.clone()).collect()
        })
        .collect()
}

fn texts(pieces: &[Piece]) -> Vec<&str> {
    pieces
        .iter()
        .map(|piece| match &piece.kind {
            PieceKind::Text(text) => text.as_str(),
            PieceKind::Formula(latex) => latex.as_str(),
            PieceKind::Table(_) => "table",
            PieceKind::Code(_) => "code",
            PieceKind::Figure(_) => "figure",
        })
        .collect()
}

#[test]
fn test_headings_that_number_a_step() {
    let note = indoc! {r"
        # Hanging rod

        ## Question

        Find the extension of a rod of length $L$ under a load $P$.

        ### Step 1: Cut the rod

        $$
        N = P
        $$

        ### Step 2 – integrate the strain

        $$
        \delta = \frac{P L}{E A}
        $$

        ## Exercice 2

        Calculer la flèche d'une poutre encastrée.

        ### Étape 1 : Moment fléchissant

        $$
        M = -F (L - x)
        $$

        ### Étape 2 : Flèche

        $$
        w = \frac{F L^3}{3 E I}
        $$
    "};
    assert_eq!(
        titles(note),
        [
            ["Cut the rod", "Integrate the strain"],
            ["Moment fléchissant", "Flèche"]
        ]
    );
    let exercises = exercises(note);
    assert_eq!(
        exercises[0].steps[1].ask,
        "Find the extension of a rod of length $L$ under a load $P$."
    );
    assert_eq!(
        texts(&exercises[1].question),
        ["Calculer la flèche d'une poutre encastrée."]
    );
}

#[test]
fn test_bold_openings_that_number_a_step() {
    let note = indoc! {r"
        ## Exercise 2

        Find the stiffness of two springs side by side.

        **Step 1, add the springs.** They stretch by the same length:

        $$
        k = k_1 + k_2
        $$

        so the softer one hardly counts.

        **Step 2, divide.** The answer is $u = F / k$.

        ## Remarks

        $$
        F = k u
        $$
    "};
    assert_eq!(titles(note), [["Add the springs", "Divide"]]);
    let steps = exercises(note).remove(0).steps;
    assert_eq!(texts(&steps[0].say), ["They stretch by the same length:"]);
    assert_eq!(
        texts(&steps[0].worked),
        ["k = k_1 + k_2", "so the softer one hardly counts."]
    );
    // One paragraph alone tells the result, so nothing of it shows before.
    assert_eq!(texts(&steps[1].say), Vec::<&str>::new());
    assert_eq!(texts(&steps[1].worked), ["The answer is $u = F / k$."]);
    // The strip takes the whole section for the question; its steps are not shown.
    assert_eq!(
        steps[0].ask,
        "Find the stiffness of two springs side by side."
    );
}

#[test]
fn test_numbers_under_an_exercise() {
    let headings = indoc! {r"
        ## Exercise 4

        A shaft carries a torque $T$. Find its twist.

        ### 1. Second moment

        $$
        J = \frac{\pi R^4}{2}
        $$

        ### 2. Twist

        $$
        \theta = \frac{T L}{G J}
        $$
    "};
    assert_eq!(titles(headings), [["Second moment", "Twist"]]);

    let list = indoc! {r"
        > [!question] Exercise 5
        > How far does a cart roll in 3 s?

        ## Solution

        1. **Speed.** It grows evenly:

           $$
           v = a t
           $$

        2. **Distance.** Add up the speed:

           $$
           s = \frac{a t^2}{2}
           $$

        That is all.
    "};
    assert_eq!(titles(list), [["Speed", "Distance"]]);
    let steps = exercises(list).remove(0).steps;
    assert_eq!(texts(&steps[1].worked), [r"s = \frac{a t^2}{2}"]);
}

#[test]
fn test_parts_that_the_strip_finds() {
    let note = indoc! {r"
        ## Exercise 3

        A cantilever carries a load $P$ at its tip.
        (a) Find the reaction at the wall.
        (b) Find the moment at the wall.

        ### (a) Reaction

        $$
        R = P
        $$

        ### (b) Moment

        $$
        M = P L
        $$
    "};
    assert_eq!(titles(note), [["(a) Reaction", "(b) Moment"]]);
    let steps = exercises(note).remove(0).steps;
    assert!(steps[1].ask.contains("moment at the wall"));
    assert!(!steps[1].ask.contains("reaction"));
}

#[test]
fn test_ordinary_note_has_no_steps() {
    let note = indoc! {r"
        # Lecture on beams

        ## 1. Assumptions

        Plane sections stay plane.

        $$
        \varepsilon = -\kappa y
        $$

        ## 2. Material

        1. **Steel.** Stiff.
        2. **Wood.** Less so.

        The next step is to integrate.
    "};
    assert_eq!(titles(note), Vec::<Vec<String>>::new());
}

#[test]
fn test_what_shows_before_the_result() {
    let note = indoc! {r"
        ## Question

        Find the force in each bar.

        ![[frame.svg|300]]

        > [!success]- Answer
        > It is $F / 2$.

        ### Step 1: Cut

        Cut through both bars:

        ![](cut.svg)

        > $$
        > 2 N = F
        > $$

        > [!warning] Look at the signs
        > A pull is positive.

        | Bar | Force |
        | --- | --- |
        | 1 | $F / 2$ |

        %% The answer is in the book. %%

        ### Step 2: Draw

        ![](result.svg)
    "};
    let exercise = exercises(note).remove(0);
    assert_eq!(texts(&exercise.question), ["Find the force in each bar."]);
    let picture = |figure: &Option<Figure>| figure.as_ref()?.picture.clone();
    assert_eq!(
        picture(&exercise.question_figure).as_deref(),
        Some("frame.svg")
    );
    let [cut, draw] = &exercise.steps[..] else {
        panic!("two steps");
    };
    assert_eq!(picture(&cut.figure).as_deref(), Some("cut.svg"));
    assert_eq!(texts(&cut.say), ["Cut through both bars:"]);
    // What it warns of stands under the formula, so it comes with that.
    assert_eq!(
        texts(&cut.worked),
        [
            "2 N = F",
            "**Look at the signs**",
            "A pull is positive.",
            "table"
        ]
    );
    assert_eq!(cut.clue, None);
    // The drawing is the result, so holding Space must not show it.
    assert_eq!(draw.figure, None);
    assert_eq!(texts(&draw.worked), ["figure"]);
}

#[test]
fn test_a_warning_is_a_clue_only_before_the_result() {
    let note = |before: &str, after: &str| {
        format!(
            "## Question\n\nFind the speed.\n\n### Step 1: Divide\n\nWay over time:\n\n\
             {before}$$\nv = 6 / 2 = 3\n$$\n\n{after}"
        )
    };
    let warning = "> [!warning] Not twice as fast\n> At three it is slow.\n\n";
    let before = &exercises(&note(warning, ""))[0].steps[0];
    let clue = before.clue.as_ref().expect("a clue");
    assert_eq!(texts(&clue.body), ["At three it is slow."]);
    assert_eq!(texts(&before.worked), ["v = 6 / 2 = 3"]);
    let after = &exercises(&note("", warning))[0].steps[0];
    assert_eq!(after.clue, None);
    assert_eq!(
        texts(&after.worked),
        [
            "v = 6 / 2 = 3",
            "**Not twice as fast**",
            "At three it is slow."
        ]
    );
    // A tip helps to find it, wherever it stands.
    let tip = warning.replace("warning", "tip");
    assert!(exercises(&note("", &tip))[0].steps[0].clue.is_some());
}

#[test]
fn test_a_box_above_the_steps_is_not_what_is_asked() {
    // Nothing here is under a heading that says "Question".
    let note = indoc! {r"
        # A hanging chain

        Two links of length $a$ carry a load $P$.

        Find the pull in each link and the movement of the lower end.

        ## Solution

        > [!info] Formulas used
        > **Straight link:** no load along it, so the pull is the same everywhere.

        ### Step 1: Choose the pull

        Nothing pulls on a link between its ends:

        $$
        \frac{\mathrm{d}N}{\mathrm{d}x} = 0 \;\Rightarrow\; N = P
        $$

        ### Step 2: Add up

        $$
        u = \frac{2 P a}{E A}
        $$
    "};
    let exercise = exercises(note).remove(0);
    for step in &exercise.steps {
        assert_eq!(
            step.ask,
            "Find the pull in each link and the movement of the lower end."
        );
    }
    assert_eq!(
        texts(&exercise.question),
        [
            "Two links of length $a$ carry a load $P$.",
            "Find the pull in each link and the movement of the lower end."
        ]
    );
    // Without a task the chapter is named, and nothing it tells.
    let note = note.replace("Find the pull in each link and", "The chain is still. Mind");
    let note = note.replace("> [!info] Formulas used\n> **Straight link:** no", "No");
    let exercise = exercises(&note).remove(0);
    assert_eq!(exercise.steps[0].ask, "Solution");
}

#[test]
fn test_a_result_shows_nowhere_before_it_is_asked_for() {
    let note = indoc! {r"
        # Hanging rod

        ## Solution

        In short, $u = \frac{P L}{E A}$ at the end. The rod has the section $A$.

        ### Step 1: Integrate the strain, $u = \frac{P L}{E A}$

        The strain is the same everywhere.

        This gives $u = \frac{PL}{EA}$, since the wall holds:

        > [!tip] The end
        > It moves by $u = \frac{P L}{E A}$.

        $$
        \begin{aligned}
        u &= \int_0^L \varepsilon \,\mathrm{d}x \\
          &= \boxed{\frac{P L}{E A}}
        \end{aligned}
        $$
    "};
    let exercise = exercises(note).remove(0);
    let step = &exercise.steps[0];
    assert_eq!(step.ask, "Solution");
    assert_eq!(step.title, "Integrate the strain, $u$");
    assert_eq!(texts(&step.say), ["The strain is the same everywhere."]);
    assert_eq!(step.clue, None);
    assert_eq!(texts(&exercise.question), Vec::<&str>::new());
    let worked = texts(&step.worked);
    assert_eq!(
        worked[0],
        r"This gives $u = \frac{PL}{EA}$, since the wall holds:"
    );
    assert_eq!(worked.last(), Some(&r"It moves by $u = \frac{P L}{E A}$."));
}

#[test]
fn test_a_step_keeps_what_only_looks_like_its_result() {
    let note = indoc! {r"
        ## Question

        Show that $v = 3$ m/s.

        ### Step 1: Divide by $t = 2$

        The way is $s = 6$ and there are $n = 3$ carts:

        $$
        v = \frac{s}{t} = 3
        $$
    "};
    let step = exercises(note).remove(0).steps.remove(0);
    // The question keeps the sign and unit while its answer waits.
    assert_eq!(step.ask, "Show that $v = ?$ m/s.");
    assert_eq!(step.title, "Divide by $t = 2$");
    assert_eq!(
        texts(&step.say),
        ["The way is $s = 6$ and there are $n = 3$ carts:"]
    );
}

/// Obsidian marks a block with `^id` for the links that lead to it. The page hides that.
#[test]
fn test_the_mark_of_a_block_is_not_shown() {
    let note = indoc! {r"
        ## Question

        Find the moment. ^ask

        ### Step 1: Load ^load

        The load is even: ^even

        $$
        m^2 = q
        $$ ^eq1

        So it is $a ^2$ here,
        and 6 kN m. ^mmax

        - One support ^one
        - Another

        | Place | Moment |
        | --- | --- |
        | 0 | 6 |
        ^table

        ```
        x ^2
        ```
    "};
    let exercise = exercises(note).remove(0);
    assert_eq!(texts(&exercise.question), ["Find the moment."]);
    // The formula and the table have separate tasks under the same title.
    let [first, second] = &exercise.steps[..] else {
        panic!("two tasks");
    };
    assert_eq!(first.title, "Load");
    assert_eq!(second.title, first.title);
    assert!(second.goes_on);
    let pieces = exercise
        .steps
        .iter()
        .flat_map(|step| step.say.iter().chain(&step.worked))
        .cloned();
    let pieces = pieces.collect::<Vec<_>>();
    assert_eq!(
        texts(&pieces),
        [
            "The load is even:",
            "m^2 = q",
            "So it is $a ^2$ here,\nand 6 kN m.",
            "• One support",
            "• Another",
            "table",
            "code",
        ]
    );
    let code = PieceKind::Code("x ^2".into());
    assert!(pieces.iter().any(|piece| piece.kind == code));
    let table = pieces.iter().find_map(|piece| match &piece.kind {
        PieceKind::Table(rows) => Some(rows.len()),
        _ => None,
    });
    assert_eq!(table, Some(2));
}

#[test]
fn test_each_result_of_a_step_has_its_own_task() {
    let note = indoc! {r"
        ## Question

        Find the speed of the water.

        ### Step 1: Take the pump

        It lifts the water by its height:

        $$
        p = \rho g h = 2.0\ \text{bar}
        $$

        which is little.

        Put it into the speed:

        $$
        v = \sqrt{2 p / \rho}
        $$

        | At | $v$ |
        | --- | --- |
        | the end | $20$ |

        > [!tip] Mind the units
        > A bar is $10^5$ pascal.

        so it is fast. Hence $Q = v A$, with the area:

        $$
        Q = v A
        $$

        ### Step 2: Look back

        Done.
    "};
    let steps = exercises(note).remove(0).steps;
    let read = steps
        .iter()
        .map(|step| (step.goes_on, texts(&step.say), texts(&step.worked)))
        .collect::<Vec<_>>();
    assert_eq!(
        read,
        [
            (
                false,
                vec!["It lifts the water by its height:"],
                vec![r"p = \rho g h = 2.0\ \text{bar}", "which is little."],
            ),
            (
                true,
                vec!["Put it into the speed:"],
                vec![r"v = \sqrt{2 p / \rho}", "table"],
            ),
            // Words that say the result still come with it.
            (
                true,
                vec![],
                vec!["so it is fast. Hence $Q = v A$, with the area:", "Q = v A"],
            ),
            (false, vec![], vec!["Done."]),
        ]
    );
    assert_eq!(steps[1].label, "Step 1");
    assert_eq!(steps[1].title, steps[0].title);
    // The box belongs to the task that it stands in.
    let clues = steps.iter().map(|step| step.clue.is_some());
    assert_eq!(clues.collect::<Vec<_>>(), [false, true, false, false]);
    // Every place of the step is in one of its tasks.
    for pair in steps.windows(2) {
        assert!(pair[0].range.end <= pair[1].range.start);
        assert!(pair[0].worked_at < pair[1].range.start);
    }
    assert_eq!(steps[0].range.end, steps[1].range.start);
}

#[test]
fn test_the_drawing_of_the_statement_is_there_for_every_step() {
    let note = |above: &str| {
        format!(
            "# A frame\n\n{above}## 1. The force\n\nFind the force.\n\n**Step 1, cut.** Then:\n\n\
             $$\nN = 2 F\n$$\n\n![](found.svg)\n\n## 2. The stress\n\nFind the stress.\n\n\
             **Step 1, spread it.** Then:\n\n$$\ns = N / S\n$$\n"
        )
    };
    let drawings = |above: &str| {
        let exercises = exercises(&note(above)).into_iter();
        let drawings = exercises.map(|exercise| exercise.question_figure?.picture);
        drawings.collect::<Vec<_>>()
    };
    let frame = Some("frame.svg".to_string());
    assert_eq!(
        drawings("## Problem statement\n\nIt is loaded so:\n\n![](frame.svg)\n\n"),
        [frame.clone(), frame]
    );
    // What a step found is no drawing of the statement, and a box can hold the solution.
    assert_eq!(
        drawings("> [!success] Solution\n> ![](frame.svg)\n\n"),
        [None, None]
    );
}

fn step_view(
    note: &str,
    case: &str,
    worked: &[&str],
    check: impl FnOnce(&Exercise, &Step) -> bool,
) {
    let all = exercises(note);
    assert!(
        all.first().is_some_and(|exercise| {
            all.len() == 1
                && exercise.steps.len() == worked.len()
                && !exercise.steps.is_empty()
                && exercise
                    .steps
                    .iter()
                    .zip(worked)
                    .all(|(step, result)| texts(&step.worked).join(" ").contains(*result))
                && check(exercise, &exercise.steps[0])
        }),
        "Rule step view case {case}: input {note:?}, expected worked {worked:?}, observed {all:?}"
    );
}

#[test]
fn step_view_cases() {
    let note = "## Question\n\nFind the moment.\n\n### Step 1: Integrate\n\nThe result is $M(x) = 37 x$.\n\n$$\nM(x) = R x\n$$\n\n$$\n= 37 x\n$$";
    step_view(
        note,
        "say hides 37; worked contains continued formula",
        &["= 37 x"],
        |_, step| {
            !texts(&step.say).join(" ").contains("37")
            && step.worked.iter().any(|piece| {
                matches!(&piece.kind, PieceKind::Formula(formula) if formula.contains("= 37 x"))
            })
        },
    );
    for relation in [r"\approx", r"\simeq", "≈"] {
        let note = format!(
            "## Question\n\nFind the speed.\n\n### Step 1: Speed $v {relation} 13.5$\n\nIt reaches $v = 13.5$ m/s.\n\n$$\n\\boxed{{v {relation} 13.5\\,\\mathrm{{m/s}}}}\n$$"
        );
        let boxed = format!(r"\boxed{{v {relation} 13.5\,\mathrm{{m/s}}}}");
        step_view(
            &note,
            "title and say hide rounded result; worked contains box",
            &[&boxed],
            |_, step| {
                !step.title.contains("13.5")
                && step.say.is_empty()
                && step.worked.iter().any(
                    |piece| matches!(&piece.kind, PieceKind::Formula(formula) if formula == &boxed),
                )
            },
        );
    }
    let note = "## Question\n\nFind the reaction.\n\n### Step 1: Balance\n\nWe obtain $R = 31$ kN.\n\n| Load | $R$ |\n| --- | --- |\n| left | $31$ |";
    step_view(
        note,
        "say hides 31; worked contains sentence and table",
        &["We obtain $R = 31$ kN."],
        |_, step| {
            !texts(&step.say).join(" ").contains("31")
                && step.worked.iter().any(|piece| match &piece.kind {
                    PieceKind::Table(rows) => rows.iter().flatten().any(|cell| cell.contains("31")),
                    _ => false,
                })
        },
    );
    for (separator, answer) in [
        ("\n\n", "Answer: $V = 17$ kN."),
        (" ", "Answer: $V = 17$ kN."),
        (" ", "Réponse : $V = 17$ kN."),
    ] {
        let note = format!(
            "## Question\n\nFor $L = 12$ m find the shear.{separator}{answer}\n\n### Step 1: Cut\n\n$$\nV = 17\n$$"
        );
        step_view(
            &note,
            "question retains 12; ask and question hide answer",
            &["V = 17"],
            |exercise, step| {
                let question = texts(&exercise.question).join(" ");
                !step.ask.is_empty()
                    && question.contains("12")
                    && [step.ask.as_str(), question.as_str()].iter().all(|text| {
                        !text.contains("17")
                            && !text.contains("Answer")
                            && !text.contains("Réponse")
                    })
            },
        );
    }
    let note = "## Question\n\nFind both reactions.\n\n### Step 1: Balance, $B = 19$\n\nTake moments.\n\n$$\nA = 13\n$$\n\nThen use force balance.\n\n$$\nB = 19\n$$";
    step_view(
        note,
        "titles hide 19; say retains both prompts",
        &["A = 13", "B = 19"],
        |exercise, step| {
            exercise.steps.iter().all(|step| !step.title.contains("19"))
                && texts(&step.say).join(" ").contains("Take moments")
                && texts(&exercise.steps[1].say)
                    .join(" ")
                    .contains("Then use force balance")
        },
    );
    let note = "## Question\n\nFind both reactions.\n\n### Step 1: Left\n\nAfterwards $B = 19$ kN.\n\n$$\nA = 13\n$$\n\n### Step 2: Right\n\n$$\nA+B=32 \\implies \\boxed{B = 19}\n$$";
    step_view(
        note,
        "first say and worked hide 19",
        &["A = 13", "B = 19"],
        |_, step| {
            !texts(&step.say).join(" ").contains("19")
                && !texts(&step.worked).join(" ").contains("19")
        },
    );
}

#[test]
fn incomplete_french_notes_still_open() {
    for fragment in [
        "α = ²",
        "à = \\é",
        "\\boxed{β = 2",
        "\\begin{aligned}λ &= 45 \\\\ &= \\frac{é}{",
        "M(x) = 1 \\implies \\boxed{M(é) = 13\\,\\text{N·m}}",
        "\\",
        "δ_{é",
        "",
    ] {
        let note = format!(
            "## Exercice 2\n\nDéterminer la flèche.\n\n### Étape 1 : Équilibre\n\n$$\n{fragment}\n$$\n\n### Étape 2\n\n### Étape 3 : Énergie"
        );
        let exercise = &exercises(&note)[0];
        assert_eq!(exercise.steps.len(), 3);
        let _ = crate::needs::needs(&note, "{}", exercise, &Default::default());
    }
}

#[test]
fn step_view_masking() {
    let find = &[
        (r"S = 5,\ D = 385", r"S = 5,\ D = ?"),
        (r"D = 385,\ S = 5", r"D = ?,\ S = 5"),
        (r"D = 385\ \text{mm} \pm 2", r"D = ?\ \text{mm} \pm 2"),
        (
            r"S = 5;\quad D = 385\,\mathrm{mm}",
            r"S = 5;\quad D = ?\,\mathrm{mm}",
        ),
        (
            r"\begin{aligned} S &= 5 \\ D &= 385 \\ H &= 12 \end{aligned}",
            r"\begin{aligned} S &= 5 \\ D &= ? \\ H &= 12 \end{aligned}",
        ),
    ];
    let show = &[
        (r"D=\,385\,\mathrm{mm}", r"D=\,?\,\mathrm{mm}"),
        (r"D=\boxed{385}\,\mathrm{mm}", r"D=\boxed{?}\,\mathrm{mm}"),
        (r"D=385\,\mathrm{mm},\ S = 5", r"D=?\,\mathrm{mm},\ S = 5"),
        (
            r"S=5,\ D=5\cdot77=\boxed{385}\,\mathrm{mm}",
            r"S=5,\ D=5\cdot77=\boxed{?}\,\mathrm{mm}",
        ),
        (r"D=385\,\mathrm{mm}=385,\ S=5", r"D=?\,\mathrm{mm}=?,\ S=5"),
    ];
    for (prefix, pairs, check_question) in [
        ("Find the value in", &find[..], true),
        ("Show that", &show[..], false),
    ] {
        for &(written, expected) in pairs {
            let question = format!("{prefix} ${written}$.");
            let note = format!("## Question\n\n{question}\n\n### Step 1: Work\n\n$$\nD=385\n$$");
            let expected = format!("{prefix} ${expected}$.");
            let case = format!("ask equals {expected:?}; question matches when required");
            step_view(&note, &case, &["D=385"], |exercise, step| {
                texts(&step.worked) == ["D=385"]
                    && step.ask == expected
                    && (!check_question || texts(&exercise.question) == [expected.as_str()])
            });
        }
    }
    let note = "## Question\n\nFind $D$.\n\n$$\n\\begin{aligned}\nS &= 5 \\\\\nD &= 385\\,\\mathrm{mm}\n\\end{aligned}\n$$\n\n### Step 1: Work\n\n$$\nD=385\n$$";
    step_view(
        note,
        "question retains first row and masks second row exactly",
        &["D=385"],
        |exercise, step| {
            texts(&step.worked) == ["D=385"]
                && texts(&exercise.question)
                    == [
                        "Find $D$.",
                        "\\begin{aligned}\nS &= 5 \\\\\nD &= ?\\,\\mathrm{mm}\n\\end{aligned}",
                    ]
        },
    );
}

#[test]
fn step_view_proof_targets() {
    let check_text = |prompt: &str, statement: &str, result: &str| {
        let note = format!("## Question\n\n{prompt}\n\n### Step 1: Work\n\n$$\n{result}\n$$");
        let case = format!("question equals {statement:?}; ask hides 385 and 512");
        step_view(&note, &case, &[result], |exercise, step| {
            texts(&exercise.question) == [statement]
                && !step.ask.contains("385")
                && !step.ask.contains("512")
        });
    };
    for verb in [
        "Show that",
        "Prove",
        "Verify",
        "Check that",
        "Montrer que",
        "Vérifier que",
    ] {
        let prompt = format!("{verb} $D = 385$ mm. Find $H$. ($H = 512$ mm)");
        let expected = format!("{verb} $D = 385$ mm. Find $H$. ($H = ?$ mm)");
        check_text(&prompt, &expected, "D=385, H=512");
    }
    let note = "## Question\n\nShow that\n\n$$\nD = 385\\,\\mathrm{mm}\n$$\n\n$$\nH = 512\n$$\n\n### Step 1: Work\n\n$$\nD=385, H=512\n$$";
    step_view(
        note,
        "question retains proof target and masks H; ask hides 385 and 512",
        &["D=385, H=512"],
        |exercise, step| {
            texts(&exercise.question) == ["Show that", r"D = 385\,\mathrm{mm}", "H = ?"]
                && !step.ask.contains("385")
                && !step.ask.contains("512")
        },
    );
    for (prompt, statement) in [
        ("Show that D = 385 mm.", "Show that D = 385 mm."),
        ("Find D. (D = 385 mm)", "Find D. (D = ? mm)"),
    ] {
        check_text(prompt, statement, "D=385");
    }
}

/// Steps in words alone, whose results the last step says once more.
const ENDS: &str = "## Question\n\nFind how the rod moves.\n\n### Step 1: Left end\n\nThe wall holds it, so $A = 0$.\n\n### Step 2: Right end\n\nThe load pulls there.\n\nThat gives $B = F / S$.\n\nNothing else acts.\n\n### Step 3: All of it\n\n$$\nu = \\frac{F x}{E S},\\quad A = 0,\\quad B = F / S\n$$\n";

#[test]
fn step_view_words() {
    let words = |note: &str, case: &str, check: fn(&Exercise, &Step) -> bool| {
        step_view(note, case, &["A = 0", "B = F / S", "B = F / S"], check);
    };
    words(
        ENDS,
        "first and second say and worked retain own words",
        |exercise, first| {
            let second = &exercise.steps[1];
            texts(&first.say).is_empty()
                && texts(&first.worked) == ["The wall holds it, so $A = 0$."]
                && texts(&second.say) == ["The load pulls there."]
                && texts(&second.worked) == ["That gives $B = F / S$.", "Nothing else acts."]
        },
    );
    let note = ENDS.replace("The load pulls there.\n\nThat gives", "The load gives");
    words(
        &note,
        "second say empty; worked retains first words",
        |exercise, _| {
            let step = &exercise.steps[1];
            texts(&step.say).is_empty()
                && texts(&step.worked) == ["The load gives $B = F / S$.", "Nothing else acts."]
        },
    );
    let note = ENDS
        .replace("so $A = 0$.", "so $A = 0$.\n\nLater $B = F / S$.")
        .replace("The wall holds", "It is built in.\n\nThe wall holds");
    words(
        &note,
        "first worked retains own words and hides later paragraph",
        |_, step| texts(&step.worked) == ["The wall holds it, so $A = 0$."],
    );
    let note = ENDS.replace("so $A = 0$.", "so $A = 0,\\ B = F / S$.");
    words(
        &note,
        "first worked retains A and hides B in equation",
        |_, step| {
            let read = texts(&step.worked).join(" ");
            read.contains("A = 0") && !read.contains("F / S")
        },
    );
    for join in [" ", "\n", " Then "] {
        let note = ENDS.replace(
            "so $A = 0$.",
            &format!("so $A = 0$.{join}Later $B = F / S$."),
        );
        words(
            &note,
            "first worked retains A and hides later sentence",
            |_, step| {
                let read = texts(&step.worked).join(" ");
                read.contains("$A = 0$") && !read.contains("F / S")
            },
        );
    }
}

#[test]
fn text_between_two_rules_shows_on_the_stand() {
    let note = indoc! {r"
        ---
        title: Rod
        ---

        ## Question

        Find the force.

        ---
        ### Step 1: Cut

        $$
        N = P
        $$

        ---
    "};
    assert_eq!(titles(note), [["Cut"]]);
    let steps = &exercises(note)[0].steps;
    assert_eq!(texts(&steps[0].worked), ["N = P"]);
}

fn all_step_view_cases() {
    step_view_cases();
    step_view_masking();
    step_view_proof_targets();
    step_view_words();
}

macro_rules! fault_tests {
    ($( $name:ident: $id:literal ),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                crate::fault::with($id, all_step_view_cases);
            }
        )*
    };
}

fault_tests!(
    fault_new_01: 1,
    fault_new_02: 2,
    fault_new_03: 3,
    fault_new_04: 4,
    fault_new_05: 5,
    fault_new_06: 6,
    fault_new_07: 7,
    fault_new_08: 8,
    fault_new_09: 9,
    fault_new_10: 10,
    fault_new_11: 11,
    fault_new_12: 12,
    fault_new_13: 13,
    fault_new_14: 14,
    fault_new_15: 15,
    fault_new_16: 16,
    fault_new_17: 17,
    fault_new_18: 18,
    fault_new_19: 19,
    fault_new_20: 20,
);

#[test]
fn fault_new_audit() {
    let mut failures = Vec::new();
    for id in 1..=20 {
        match std::panic::catch_unwind(|| crate::fault::with(id, all_step_view_cases)) {
            Ok(()) => failures.push(format!("fault {id} escaped")),
            Err(payload) => {
                let message = payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("");
                if !["Rule ", "case ", "observed "]
                    .iter()
                    .all(|word| message.contains(word))
                {
                    failures.push(format!("fault {id} had an opaque failure: {message:?}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
