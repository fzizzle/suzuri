//! Invented exercises of several shapes: whatever the shape, a step has what it needs, and
//! nothing says what is found only later.

use indoc::indoc;
use pretty_assertions::assert_eq;

use super::super::*;

/// Values in the words of the statement, a drawing, laws in a box, and two questions.
const BEAM: &str = indoc! {r"
    # The shelf

    ## Problem statement

    A shelf of length $L = 2.4$ m is held at the wall and carries $p = 150$ N/m along all of it.
    Its stiffness is $E = 11$ GPa and its section has $I = 4.5 \cdot 10^{-7}\ \text{m}^4$.

    ![[shelf.svg]]

    1. Find the moment $M(x)$.
    2. Find how far the end moves.

    > [!info] Formulas used
    > $$
    > E I\,w'' = M
    > $$
    >
    > $$
    > V = -M'
    > $$

    ## 1. The moment

    **Step 1, cut the shelf.** Look at the part beyond the cut:

    $$
    M(x) = -\frac{p (L - x)^2}{2}
    $$

    **Step 2, look at the wall.** There it is largest:

    $$
    M(0) = -\frac{p L^2}{2} = -432\ \text{N m}
    $$

    ## 2. The end

    **Step 1, integrate twice.** Both constants are zero:

    $$
    E I\,w(x) = -\frac{p}{24} (x^4 - 4 L x^3 + 6 L^2 x^2)
    $$

    **Step 2, go to the end.** Put in $x = L$:

    $$
    w(L) = -\frac{p L^4}{8 E I}
    $$

    **Step 3, insert the numbers.** In metres and newtons:

    $$
    w(L) = -\frac{150 \cdot 2.4^4}{8 \cdot 4950} = -0.126\ \text{m}
    $$
"};

/// Values in a table, and a law for any one bar.
const TRUSS: &str = indoc! {r"
    # Three bars

    ## Question

    Three bars hold the load $F = 20$ kN. Find the force in each.

    | Bar | $L_e$ | $A_e$ | Paint |
    | --- | --- | --- | --- |
    | 1 | 1.2 m | 300 mm² | red |
    | 2 | 1.6 m | 300 mm² | red |
    | 3 | 2.0 m | 500 mm² | blue |

    All are of steel, $E = 210$ GPa.

    ### Step 1: Stiffness of each bar

    Each bar is a spring:

    $$
    k_e = \frac{E A_e}{L_e}
    $$

    ### Step 2: Fill in the table

    | Bar | $k_e$ |
    | --- | --- |
    | 1 | 52.5 kN/mm |
    | 2 | 39.4 kN/mm |
    | 3 | 52.5 kN/mm |

    ### Step 3: Movement of the joint

    The bars share the load:

    $$
    u = \frac{F}{k_1 + k_2 + k_3} = 0.139\ \text{mm}
    $$

    ### Step 4: Force in each bar

    Use the springs once more:

    $$
    N_e = k_e u
    $$
"};

/// Values as a list, and a result that the next step puts in.
const HEAT: &str = indoc! {r"
    # A wall of two layers

    ## Given

    - $T_i = 20\ ^\circ\text{C}$ inside and $T_o = -5\ ^\circ\text{C}$ outside
    - $e_1 = 0.20$ m of brick with $\lambda_1 = 0.80$ W/(m K)
    - $e_2 = 0.10$ m of wool with $\lambda_2 = 0.04$ W/(m K)

    ## Solution

    ### Step 1: Resistance

    One layer after the other:

    $$
    R = \frac{e_1}{\lambda_1} + \frac{e_2}{\lambda_2} = 2.75\ \text{m}^2\text{K/W}
    $$

    ### Step 2: Heat

    It is what drives it over what holds it:

    $$
    q = \frac{T_i - T_o}{R} = 9.09\ \text{W/m}^2
    $$

    ### Step 3: Between the layers

    Go through the brick only:

    $$
    T_m = T_i - q \frac{e_1}{\lambda_1} = 17.7\ ^\circ\text{C}
    $$
"};

/// Laws between the steps' sections, and a value of one place.
const FLOW: &str = indoc! {r"
    # Water from a tank

    A tank with the depth $h = 5.0$ m empties through a pipe of diameter $d = 40$ mm.
    How much water comes out?

    The pressure is the same at both ends, so

    $$
    v = \sqrt{2 g h}
    $$

    **Step 1, speed.** With $g = 9.81\ \text{m/s}^2$:

    $$
    v = \sqrt{2 \cdot 9.81 \cdot 5.0} = 9.90\ \text{m/s}
    $$

    **Step 2, section.** The pipe is round:

    $$
    S = \frac{\pi d^2}{4} = 1.26 \cdot 10^{-3}\ \text{m}^2
    $$

    **Step 3, flow.** Speed times section:

    $$
    Q = v S = 12.4\ \text{L/s}
    $$
"};

/// A statement whose tables have signs down the side and along the top.
const TABLES: &str = indoc! {r"
    # A shaft

    ## Problem statement

    The shaft is made of this:

    | Sign | Meaning | Value | Unit |
    | --- | --- | --- | --- |
    | $G$ | stiffness | 80 | GPa |
    | $D$ | diameter | 30 | mm |
    | $\rho$ | density | 7800 | kg/m³ |

    and it is loaded like this:

    | $C$ (N m) | $\ell$ (m) |
    | --- | --- |
    | 250 | 0.90 |

    Find how far it turns.

    ## Solution

    **Step 1, section.** For a full disk:

    $$
    J = \frac{\pi D^4}{32}
    $$

    **Step 2, angle.** The shaft turns by:

    $$
    \theta = \frac{C \ell}{G J}
    $$
"};

/// Words that say a place and no value, a table with formulas under its signs, and equations
/// that are solved bit by bit.
const MESH: &str = indoc! {r"
    # Two springs

    ## Problem statement

    The end at $x = 0$ is held, and $u = u_0$ at $t = 0$. At $t = 1$ s it has $u = u_1$. The matrix is $[K] = [K]^T$, and
    $u = u(t)$. The load is $F = 6.0$ kN, the springs have $k = 2.0$ kN/mm.

    ## Solution

    **Step 1, list the springs.** With $b = 1/2$:

    | Spring | $L_s$ | $S_s$ | $(c, s)$ |
    | --- | --- | --- | --- |
    | 1 | $k$ | $b$ | $(0, 1)$ |
    | 2 | $F$ | $b$ | $(1, 0)$ |

    **Step 2, write the balance.** Of the middle:

    $$
    2 k u - k v = F
    $$

    **Step 3, put in the other end.** There $v = u/2$ holds:

    $$
    \Big(2 - \frac{1}{2}\Big) k u = F
    $$

    **Step 4, solve.** Divide:

    $$
    u = \frac{2 F}{3 k}
    $$
"};

#[test]
fn test_places_and_equations() {
    let given = "given: $F = 6.0$ kN | $k = 2.0$ kN/mm";
    assert_eq!(
        beside(MESH),
        [
            vec![given.to_string()],
            vec![given.to_string()],
            vec![
                "from Step 2: 2 k u - k v = F".to_string(),
                given.to_string(),
            ],
            vec![
                r"from Step 3: \Big(2 - \frac{1}{2}\Big) k u = F".to_string(),
                given.to_string(),
            ],
        ]
    );
}

/// What stands beside each step of the note, before its result.
fn beside(note: &str) -> Vec<Vec<String>> {
    let steps = exercises(note)
        .into_iter()
        .flat_map(|exercise| needs(note, "", &exercise, &Default::default()));
    steps
        .map(|needs| {
            let needs = needs.into_iter().filter(|need| !need.with_result);
            needs
                .map(|need| {
                    let content = match need.content {
                        NeedContent::Formula(latex) => latex.replace('\n', " "),
                        NeedContent::Lines(lines) => lines.join(" | "),
                        NeedContent::Table(rows) => {
                            let rows = rows.iter().map(|row| row.join(" "));
                            rows.collect::<Vec<_>>().join(" / ")
                        }
                        NeedContent::Picture(file) => file.display().to_string(),
                    };
                    format!("{}: {content}", need.caption)
                })
                .collect()
        })
        .collect()
}

#[test]
fn test_a_beam() {
    let row = r"-\frac{p}{24} (x^4 - 4 L x^3 + 6 L^2 x^2)";
    let row = format!(r"from Step 1: E I\,w(x) = {row}");
    assert_eq!(
        beside(BEAM),
        [
            vec!["given: $L = 2.4$ m | $p = 150$ N/m".to_string()],
            vec![
                r"from Step 1: M(x) = -\frac{p (L - x)^2}{2}".to_string(),
                "given: $L = 2.4$ m | $p = 150$ N/m".to_string(),
            ],
            vec![
                r"from Step 1 of The moment: M(x) = -\frac{p (L - x)^2}{2}".to_string(),
                r"Formulas used: E I\,w'' = M".to_string(),
                "given: $L = 2.4$ m | $p = 150$ N/m".to_string(),
            ],
            vec![
                row,
                r"given: $L = 2.4$ m | $p = 150$ N/m | $E = 11$ GPa | $I = 4.5 \cdot 10^{-7}\ \text{m}^4$"
                    .to_string(),
            ],
            vec![
                r"from Step 2: w(L) = -\frac{p L^4}{8 E I}".to_string(),
                r"given: $L = 2.4$ m | $p = 150$ N/m | $E = 11$ GPa | $I = 4.5 \cdot 10^{-7}\ \text{m}^4$"
                    .to_string(),
            ],
        ]
    );
}

#[test]
fn test_a_truss_with_a_table() {
    let bars = "given: Bar $L_e$ $A_e$ / 1 1.2 m 300 mm² / 2 1.6 m 300 mm² / 3 2.0 m 500 mm²";
    let stiffness = "from Step 2: Bar $k_e$ / 1 52.5 kN/mm / 2 39.4 kN/mm / 3 52.5 kN/mm";
    assert_eq!(
        beside(TRUSS),
        [
            vec![bars.to_string(), "given: $E = 210$ GPa".to_string()],
            vec![
                r"from Step 1: k_e = \frac{E A_e}{L_e}".to_string(),
                bars.to_string(),
                "given: $E = 210$ GPa".to_string(),
            ],
            vec![stiffness.to_string(), "given: $F = 20$ kN".to_string()],
            vec![
                r"from Step 3: u = \frac{F}{k_1 + k_2 + k_3} = 0.139\ \text{mm}".to_string(),
                stiffness.to_string(),
            ],
        ]
    );
}

#[test]
fn test_heat_through_a_wall() {
    let brick = r"$e_1 = 0.20$ m | $\lambda_1 = 0.80$ W/(m K)";
    let inside = r"$T_i = 20\ ^\circ\text{C}$";
    assert_eq!(
        beside(HEAT),
        [
            vec![format!(
                r"given: {brick} | $e_2 = 0.10$ m | $\lambda_2 = 0.04$ W/(m K)"
            )],
            vec![
                r"from Step 1: R = \frac{e_1}{\lambda_1} + \frac{e_2}{\lambda_2} = 2.75\ \text{m}^2\text{K/W}".to_string(),
                format!(r"given: {inside} | $T_o = -5\ ^\circ\text{{C}}$"),
            ],
            vec![
                r"from Step 2: q = \frac{T_i - T_o}{R} = 9.09\ \text{W/m}^2".to_string(),
                format!("given: {inside} | {brick}"),
            ],
        ]
    );
}

#[test]
fn test_a_flow() {
    let shown = beside(FLOW);
    assert_eq!(
        shown,
        [
            vec![
                r"given: v = \sqrt{2 g h}".to_string(),
                "given: $h = 5.0$ m".to_string(),
            ],
            vec!["given: $d = 40$ mm".to_string()],
            vec![
                r"from Step 1: v = \sqrt{2 \cdot 9.81 \cdot 5.0} = 9.90\ \text{m/s}".to_string(),
                r"from Step 2: S = \frac{\pi d^2}{4} = 1.26 \cdot 10^{-3}\ \text{m}^2".to_string(),
            ],
        ]
    );
}

#[test]
fn test_a_statement_with_tables() {
    assert_eq!(
        beside(TABLES),
        [
            vec!["given: $D$ = 30 mm".to_string()],
            vec![
                r"from Step 1: J = \frac{\pi D^4}{32}".to_string(),
                r"given: $G$ = 80 GPa | $C$ = 250 N m | $\ell$ = 0.90 m".to_string(),
            ],
        ]
    );
}

/// Questions about one thing go on from each other, and exercises do not.
#[test]
fn test_what_another_question_found() {
    let note = |word: &str| {
        format!(
            "# Rod\n\n## {word} 1\n\nFind the force.\n\n### Step 1: Force\n\nAdd both:\n\n\
             $$\nN = 2 F\n$$\n\n## {word} 2\n\nFind the stress.\n\n### Step 1: Stress\n\n\
             Spread it:\n\n$$\n\\sigma = \\frac{{N}}{{S}}\n$$\n"
        )
    };
    assert_eq!(
        beside(&note("Question"))[1],
        ["from Step 1 of Question 1: N = 2 F"]
    );
    assert_eq!(beside(&note("Exercise"))[1], Vec::<String>::new());
}

/// The rule before all others, for each of the notes, also with a second file that has a value
/// for all that is found.
#[test]
fn test_nothing_says_what_is_found_later() {
    for note in [BEAM, TRUSS, HEAT, FLOW, TABLES, MESH, STRIP] {
        let exercises = exercises(note);
        let steps = exercises.iter().flat_map(|exercise| &exercise.steps);
        let found = steps.map(|step| results(&step.worked)).collect::<Vec<_>>();
        let list = found.iter().flatten().map(|found| {
            let sign = found.left.signs.join(" ");
            format!("{sign}  what it is  value: ${}$", found.value)
        });
        let file = serde_json::json!({ "list": list.collect::<Vec<_>>() }).to_string();
        let mut first = 0;
        for exercise in &exercises {
            let needs = needs(note, &file, exercise, &Default::default());
            for (index, (step, needs)) in exercise.steps.iter().zip(needs).enumerate() {
                let later = found[first + index..].concat();
                for need in needs.iter().filter(|need| !need.with_result) {
                    assert!(!need.says(&later), "{}: {need:?}", step.title);
                }
                for piece in &step.say {
                    let PieceKind::Text(text) = &piece.kind else {
                        continue;
                    };
                    assert!(!tells(text, &later), "{}: {text}", step.title);
                }
                assert!(!tells(&step.title, &later), "{}", step.title);
            }
            first += exercise.steps.len();
        }
    }
}

#[test]
fn the_two_parts_use_the_table_then_the_first_result() {
    let note = crate::tests::TWO_PARTS;
    let all = exercises(note);
    assert_eq!(all.len(), 1);
    // As with any two steps of one exercise, the result can move across.
    let rows = needs(note, "", &all[0], &Default::default());
    assert_eq!(rows[1][0].key, NeedKey::Found(0, 0));
    let tasks = all[0]
        .steps
        .iter()
        .map(|step| step.ask.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        tasks,
        ["a) Find the perimeter.", "b) Find twice the perimeter."]
    );
    assert_eq!(
        beside(note),
        [
            ["given: $L$ = 13 mm | $B$ = 7 mm"],
            ["from Step 1 of Perimeter: P = 2(L+B) = 40"]
        ]
    );
}

/// Constants that the ends give, in words, and then a push on one end.
const STRIP: &str = indoc! {r"
    # A strip of rubber

    ## Problem statement

    1. Find how the strip moves.
    2. Find the push on its end.

    ## 1. How it moves

    **Step 1, the stress.** It grows with the depth:

    $$
    [\underline{s}]_b = m \begin{pmatrix} 0 & y \\ y & 0 \end{pmatrix}
    $$

    **Step 2, integrate.** Two things stay open:

    $$
    \underline{v} = \frac{m}{G}\,y\,\underline{i} + \underline{c}
    $$

    **Step 3, hold the bottom.** Nothing moves there, so $\underline{c} = \underline{0}$.

    **Step 4, move the top.** The given shift $d$ makes $m = G d / h$.

    **Step 5, put it together.** With both:

    $$
    \underline{v} = \frac{d}{h}\,y\,\underline{i},\quad \underline{c} = \underline{0},\quad m = G d / h
    $$

    ## 2. The push on the end

    **Step 1, look at the end.** The outer face: $\underline{s}\,\underline{n} = \frac{G d}{h} y\,\underline{i}$.

    **Step 2, add it up.** One half pulls as the other pushes:

    $$
    \underline{P} = \underline{0}
    $$
"};

#[test]
fn a_step_has_the_row_that_leaves_open_what_it_finds() {
    let shown = beside(STRIP);
    let open = r"from Step 2: \underline{v} = \frac{m}{G}\,y\,\underline{i} + \underline{c}";
    assert_eq!(shown[2], [open], "the constant");
    assert_eq!(shown[3], [open], "and the factor");
}

#[test]
fn a_step_has_the_parts_of_a_product_that_it_finds() {
    let shown = beside(STRIP);
    let stress = r"from Step 1 of How it moves: [\underline{s}]_b = m \begin{pmatrix}";
    assert!(
        shown[5].iter().any(|need| need.starts_with(stress)),
        "{:?}",
        shown[5]
    );
}

#[test]
fn a_bare_number_comes_from_the_step_before() {
    let shown = beside(STRIP);
    assert_eq!(
        shown[6],
        [r"from Step 1: $\underline{s}\,\underline{n} = \frac{G d}{h} y\,\underline{i}$"]
    );
    // The first step of a question has none before it.
    let note = STRIP.replace("## 2. The push on the end\n\n**Step 1, look at the end.** The outer face: $\\underline{s}\\,\\underline{n} = \\frac{G d}{h} y\\,\\underline{i}$.\n\n**Step 2, add", "## 2. The push on the end\n\n**Step 1, add");
    assert_ne!(note, STRIP);
    assert_eq!(beside(&note)[5], Vec::<String>::new());
}

/// A step that goes on works on what it has just found.
#[test]
fn a_part_of_a_step_has_the_part_before_it() {
    let note = indoc! {r"
        # A warm plate

        Find how warm it is inside.

        ### Step 1: The balance

        All of it is

        $$
        c\,\frac{\partial T}{\partial t} = k\,\frac{\partial^2 T}{\partial x^2}
        $$

        Nothing changes in time. What stays is

        $$
        \frac{d^2T}{dx^2} = 0
        $$

        Integrating twice, with both sides held:

        $$
        T = H\,\frac{x}{e}
        $$

        ### Step 2: The bolts

        One of them has

        $$
        S = b^2
        $$

        And there are

        $$
        N = 4
        $$
    "};
    let shown = beside(note);
    assert_eq!(
        shown[1..],
        [
            vec![
                r"from Step 1: c\,\frac{\partial T}{\partial t} = k\,\frac{\partial^2 T}{\partial x^2}"
                    .to_string()
            ],
            vec![r"from Step 1: \frac{d^2T}{dx^2} = 0".to_string()],
            vec![],
            // The number of bolts does not come from their size.
            vec![],
        ]
    );
}
