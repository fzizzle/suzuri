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
    assert_eq!(texts(&cut.worked), ["2 N = F", "table"]);
    let clue = cut.clue.as_ref().expect("a clue");
    assert_eq!(clue.title, "Look at the signs");
    assert_eq!(texts(&clue.body), ["A pull is positive."]);
    // The drawing is the result, so holding Space must not show it.
    assert_eq!(draw.figure, None);
    assert_eq!(texts(&draw.worked), ["figure"]);
}
