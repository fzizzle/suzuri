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

#[test]
fn a_display_row_can_continue_in_a_second_display() {
    let note = "## Question\n\nFind the moment.\n\n### Step 1: Integrate\n\nThe result is $M(x) = 37 x$.\n\n$$\nM(x) = R x\n$$\n\n$$\n= 37 x\n$$";
    let step = &exercises(note)[0].steps[0];
    assert!(!texts(&step.say).join(" ").contains("37"), "{step:?}");
}

#[test]
fn the_rounded_result_waits_as_well() {
    for relation in [r"\approx", r"\simeq", "≈"] {
        let note = format!(
            "## Question\n\nFind the speed.\n\n### Step 1: Speed $v {relation} 13.5$\n\nIt reaches $v = 13.5$ m/s.\n\n$$\n\\boxed{{v {relation} 13.5\\,\\mathrm{{m/s}}}}\n$$"
        );
        let step = &exercises(&note)[0].steps[0];
        assert!(
            !step.title.contains("13.5") && step.say.is_empty(),
            "{step:?}"
        );
    }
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
fn a_table_of_results_waits_for_the_key() {
    let note = "## Question\n\nFind the reaction.\n\n### Step 1: Balance\n\nWe obtain $R = 31$ kN.\n\n| Load | $R$ |\n| --- | --- |\n| left | $31$ |";
    let step = &exercises(note)[0].steps[0];
    assert!(!texts(&step.say).join(" ").contains("31"), "{step:?}");
    assert!(
        step.worked
            .iter()
            .any(|piece| matches!(piece.kind, PieceKind::Table(_)))
    );
}

#[test]
fn no_result_in_the_question_or_its_expansion() {
    let note = "## Question\n\nFor $L = 12$ m find the shear.\n\nAnswer: $V = 17$ kN.\n\n### Step 1: Cut\n\n$$\nV = 17\n$$";
    let exercise = &exercises(note)[0];
    assert!(!exercise.steps[0].ask.contains("17"), "{exercise:?}");
    let question = texts(&exercise.question).join(" ");
    assert!(
        question.contains("12") && !question.contains("17"),
        "{exercise:?}"
    );
}

#[test]
fn an_answer_on_the_same_line_is_not_the_question() {
    for answer in ["Answer: $V = 17$ kN.", "Réponse : $V = 17$ kN."] {
        let note = format!(
            "## Question\n\nFor $L = 12$ m find the shear. {answer}\n\n### Step 1: Cut\n\n$$\nV = 17\n$$"
        );
        let exercise = &exercises(&note)[0];
        let question = texts(&exercise.question).join(" ");
        assert!(
            question.contains("12") && !question.contains("17"),
            "{exercise:?}"
        );
        assert!(!exercise.steps[0].ask.contains("17"), "{exercise:?}");
    }
}

#[test]
fn a_second_task_does_not_name_its_result_on_the_first() {
    let note = "## Question\n\nFind both reactions.\n\n### Step 1: Balance, $B = 19$\n\nTake moments.\n\n$$\nA = 13\n$$\n\nThen use force balance.\n\n$$\nB = 19\n$$";
    let exercise = &exercises(note)[0];
    assert_eq!(exercise.steps.len(), 2);
    for step in &exercise.steps {
        assert!(!step.title.contains("19"), "{step:?}");
    }
}

#[test]
fn the_early_lines_do_not_repeat_a_later_result() {
    let note = "## Question\n\nFind both reactions.\n\n### Step 1: Left\n\nAfterwards $B = 19$ kN.\n\n$$\nA = 13\n$$\n\n### Step 2: Right\n\n$$\nA+B=32 \\implies \\boxed{B = 19}\n$$";
    let exercise = &exercises(note)[0];
    let step = &exercise.steps[0];
    assert!(!texts(&step.say).join(" ").contains("19"), "{step:?}");
    assert!(!texts(&step.worked).join(" ").contains("19"), "{step:?}");
}

#[test]
fn masking_keeps_the_other_statements_and_units() {
    for (written, expected) in [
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
    ] {
        let note = format!(
            "## Question\n\nFind the value in ${written}$.\n\n### Step 1: Work\n\n$$\nD=385\n$$"
        );
        let all = exercises(&note);
        let exercise = &all[0];
        let expected = format!("Find the value in ${expected}$.");
        assert_eq!(exercise.steps[0].ask, expected, "{written}");
        assert_eq!(texts(&exercise.question), [expected.as_str()]);
    }
}

#[test]
fn masking_keeps_the_other_rows_of_a_display() {
    let note = "## Question\n\nFind $D$.\n\n$$\n\\begin{aligned}\nS &= 5 \\\\\nD &= 385\\,\\mathrm{mm}\n\\end{aligned}\n$$\n\n### Step 1: Work\n\n$$\nD=385\n$$";
    let all = exercises(note);
    let shown = texts(&all[0].question).join("\n");
    assert!(
        shown.contains("S &= 5")
            && shown.contains(r"D &= ?\,\mathrm{mm}")
            && !shown.contains("385"),
        "{shown}"
    );
}

#[test]
fn masking_keeps_spacing_around_the_answer() {
    for (written, expected) in [
        (r"D=\,385\,\mathrm{mm}", r"D=\,?\,\mathrm{mm}"),
        (r"D=\boxed{385}\,\mathrm{mm}", r"D=\boxed{?}\,\mathrm{mm}"),
        (r"D=385\,\mathrm{mm},\ S = 5", r"D=?\,\mathrm{mm},\ S = 5"),
    ] {
        let note =
            format!("## Question\n\nShow that ${written}$.\n\n### Step 1: Work\n\n$$\nD=385\n$$");
        assert_eq!(
            exercises(&note)[0].steps[0].ask,
            format!("Show that ${expected}$."),
            "{written}"
        );
    }
}

#[test]
fn masking_keeps_boxes_closed_and_hides_a_repeated_answer() {
    for (written, expected) in [
        (
            r"S=5,\ D=5\cdot77=\boxed{385}\,\mathrm{mm}",
            r"S=5,\ D=5\cdot77=\boxed{?}\,\mathrm{mm}",
        ),
        (r"D=385\,\mathrm{mm}=385,\ S=5", r"D=?\,\mathrm{mm}=?,\ S=5"),
    ] {
        let note =
            format!("## Question\n\nShow that ${written}$.\n\n### Step 1: Work\n\n$$\nD=385\n$$");
        assert_eq!(
            exercises(&note)[0].steps[0].ask,
            format!("Show that ${expected}$."),
            "{written}"
        );
    }
}

#[test]
fn the_statement_keeps_only_the_target_of_a_proof() {
    for verb in [
        "Show that",
        "Prove",
        "Verify",
        "Check that",
        "Montrer que",
        "Vérifier que",
    ] {
        let prompt = format!("{verb} $D = 385$ mm. Find $H$. ($H = 512$ mm)");
        let note = format!("## Question\n\n{prompt}\n\n### Step 1: Work\n\n$$\nD=385, H=512\n$$");
        let all = exercises(&note);
        assert_eq!(
            texts(&all[0].question),
            [format!("{verb} $D = 385$ mm. Find $H$. ($H = ?$ mm)")]
        );
        assert!(!all[0].steps[0].ask.contains("385"));
    }
}

#[test]
fn the_proof_target_can_be_on_its_own_line() {
    let note = "## Question\n\nShow that\n\n$$\nD = 385\\,\\mathrm{mm}\n$$\n\n$$\nH = 512\n$$\n\n### Step 1: Work\n\n$$\nD=385, H=512\n$$";
    let all = exercises(note);
    let shown = texts(&all[0].question).join("\n");
    assert!(shown.contains("385") && !shown.contains("512"), "{shown}");
}

#[test]
fn a_proof_target_can_be_written_without_dollars() {
    for (prompt, statement) in [
        ("Show that D = 385 mm.", "Show that D = 385 mm."),
        ("Find D. (D = 385 mm)", "Find D. (D = ? mm)"),
    ] {
        let note = format!("## Question\n\n{prompt}\n\n### Step 1: Work\n\n$$\nD=385\n$$");
        let all = exercises(&note);
        assert_eq!(texts(&all[0].question), [statement]);
        assert!(
            !all[0].steps[0].ask.contains("385"),
            "{:?}",
            all[0].steps[0].ask
        );
    }
}

/// Steps in words alone, whose results the last step says once more.
const ENDS: &str = "## Question\n\nFind how the rod moves.\n\n### Step 1: Left end\n\nThe wall holds it, so $A = 0$.\n\n### Step 2: Right end\n\nThe load pulls there.\n\nThat gives $B = F / S$.\n\nNothing else acts.\n\n### Step 3: All of it\n\n$$\nu = \\frac{F x}{E S},\\quad A = 0,\\quad B = F / S\n$$\n";

#[test]
fn a_step_in_words_keeps_its_line_when_a_later_one_says_it_again() {
    let exercise = &exercises(ENDS)[0];
    let steps = exercise.steps.iter();
    let shown = steps.map(|step| (texts(&step.say), texts(&step.worked)));
    assert_eq!(
        shown.take(2).collect::<Vec<_>>(),
        [
            (vec![], vec!["The wall holds it, so $A = 0$."]),
            (
                vec!["The load pulls there."],
                vec!["That gives $B = F / S$.", "Nothing else acts."]
            ),
        ]
    );
}

#[test]
fn what_a_step_finds_in_its_first_words_waits_and_is_not_lost() {
    let note = ENDS.replace("The load pulls there.\n\nThat gives", "The load gives");
    let step = &exercises(&note)[0].steps[1];
    assert_eq!(texts(&step.say), Vec::<&str>::new());
    assert_eq!(
        texts(&step.worked),
        ["The load gives $B = F / S$.", "Nothing else acts."]
    );
}

#[test]
fn a_step_in_words_does_not_say_what_a_later_one_finds_as_well() {
    let note = ENDS.replace("so $A = 0$.", "so $A = 0$.\n\nLater $B = F / S$.");
    let note = note.replace("The wall holds", "It is built in.\n\nThe wall holds");
    let step = &exercises(&note)[0].steps[0];
    assert_eq!(texts(&step.worked), ["The wall holds it, so $A = 0$."]);
}

#[test]
fn words_keep_the_current_result_but_not_the_next_sentence() {
    for join in [" ", "\n", " Then "] {
        let note = ENDS.replace(
            "so $A = 0$.",
            &format!("so $A = 0$.{join}Later $B = F / S$."),
        );
        let ex = &exercises(&note)[0];
        let first = &ex.steps[0];
        let read = texts(&first.worked).join(" ");
        assert!(
            read.contains("$A = 0$") && !read.contains("F / S"),
            "{read:?}"
        );
    }
}

#[test]
fn the_next_result_stays_hidden_even_in_the_same_equation() {
    let note = ENDS.replace("so $A = 0$.", "so $A = 0,\\ B = F / S$.");
    let ex = &exercises(&note)[0];
    let read = texts(&ex.steps[0].worked).join(" ");
    assert!(
        read.contains("A = 0") && !read.contains("F / S"),
        "{read:?}"
    );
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

const FAULT_OLD_CASES: &[(u32, fn())] = &[
    (1, a_display_row_can_continue_in_a_second_display),
    (2, the_rounded_result_waits_as_well),
    (3, a_table_of_results_waits_for_the_key),
    (4, no_result_in_the_question_or_its_expansion),
    (5, an_answer_on_the_same_line_is_not_the_question),
    (6, a_second_task_does_not_name_its_result_on_the_first),
    (7, the_early_lines_do_not_repeat_a_later_result),
    (8, masking_keeps_the_other_statements_and_units),
    (9, masking_keeps_the_other_rows_of_a_display),
    (10, masking_keeps_spacing_around_the_answer),
    (11, masking_keeps_boxes_closed_and_hides_a_repeated_answer),
    (12, the_statement_keeps_only_the_target_of_a_proof),
    (13, the_proof_target_can_be_on_its_own_line),
    (14, a_proof_target_can_be_written_without_dollars),
    (
        15,
        a_step_in_words_keeps_its_line_when_a_later_one_says_it_again,
    ),
    (
        16,
        what_a_step_finds_in_its_first_words_waits_and_is_not_lost,
    ),
    (
        17,
        a_step_in_words_does_not_say_what_a_later_one_finds_as_well,
    ),
    (18, words_keep_the_current_result_but_not_the_next_sentence),
    (19, the_next_result_stays_hidden_even_in_the_same_equation),
];

#[test]
fn fault_old_01() {
    crate::fault::with(1, a_display_row_can_continue_in_a_second_display);
}
#[test]
fn fault_old_02() {
    crate::fault::with(2, the_rounded_result_waits_as_well);
}
#[test]
fn fault_old_03() {
    crate::fault::with(3, a_table_of_results_waits_for_the_key);
}
#[test]
fn fault_old_04() {
    crate::fault::with(4, no_result_in_the_question_or_its_expansion);
}
#[test]
fn fault_old_05() {
    crate::fault::with(5, an_answer_on_the_same_line_is_not_the_question);
}
#[test]
fn fault_old_06() {
    crate::fault::with(6, a_second_task_does_not_name_its_result_on_the_first);
}
#[test]
fn fault_old_07() {
    crate::fault::with(7, the_early_lines_do_not_repeat_a_later_result);
}
#[test]
fn fault_old_08() {
    crate::fault::with(8, masking_keeps_the_other_statements_and_units);
}
#[test]
fn fault_old_09() {
    crate::fault::with(9, masking_keeps_the_other_rows_of_a_display);
}
#[test]
fn fault_old_10() {
    crate::fault::with(10, masking_keeps_spacing_around_the_answer);
}
#[test]
fn fault_old_11() {
    crate::fault::with(11, masking_keeps_boxes_closed_and_hides_a_repeated_answer);
}
#[test]
fn fault_old_12() {
    crate::fault::with(12, the_statement_keeps_only_the_target_of_a_proof);
}
#[test]
fn fault_old_13() {
    crate::fault::with(13, the_proof_target_can_be_on_its_own_line);
}
#[test]
fn fault_old_14() {
    crate::fault::with(14, a_proof_target_can_be_written_without_dollars);
}
#[test]
fn fault_old_15() {
    crate::fault::with(
        15,
        a_step_in_words_keeps_its_line_when_a_later_one_says_it_again,
    );
}
#[test]
fn fault_old_16() {
    crate::fault::with(
        16,
        what_a_step_finds_in_its_first_words_waits_and_is_not_lost,
    );
}
#[test]
fn fault_old_17() {
    crate::fault::with(
        17,
        a_step_in_words_does_not_say_what_a_later_one_finds_as_well,
    );
}
#[test]
fn fault_old_18() {
    crate::fault::with(18, words_keep_the_current_result_but_not_the_next_sentence);
}
#[test]
fn fault_old_19() {
    crate::fault::with(19, the_next_result_stays_hidden_even_in_the_same_equation);
}

#[test]
fn fault_old_audit() {
    let mut escaped = Vec::new();
    for &(id, test) in FAULT_OLD_CASES {
        let res = std::panic::catch_unwind(|| crate::fault::with(id, test));
        if res.is_ok() {
            escaped.push(id);
        }
    }
    assert!(
        escaped.is_empty(),
        "faults that escaped old tests: {escaped:?}"
    );
}
