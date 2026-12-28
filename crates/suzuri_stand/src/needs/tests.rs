mod shapes;

use indoc::indoc;
use pretty_assertions::assert_eq;
use serde_json::json;

use super::*;
use crate::steps::exercises;

const NOTE: &str = indoc! {r"
    ## Question

    A rod of stiffness $E$ and section $S$ carries a load $F$. Find its strain.

    ### Step 1: Force

    Cut the rod anywhere:

    $$
    N(x) = F = 12\,\text{kN}
    $$

    ### Step 2: Stress

    Spread the force:

    $$
    \sigma = \frac{N}{S} = \frac{12\,000}{100}
    $$

    ### Step 3: Strain

    Steel stretches in proportion:

    $$
    \varepsilon = \frac{\sigma}{E}
    $$
"};

fn captions(file: serde_json::Value) -> Vec<Vec<(String, bool)>> {
    let exercise = exercises(NOTE).remove(0);
    needs(NOTE, &file.to_string(), &exercise, &Default::default())
        .into_iter()
        .map(|needs| {
            let needs = needs.into_iter();
            needs.map(|need| (need.caption, need.with_result)).collect()
        })
        .collect()
}

fn shown(captions: &[&str]) -> Vec<(String, bool)> {
    let captions = captions.iter();
    captions
        .map(|caption| (caption.to_string(), false))
        .collect()
}

#[test]
fn test_signs_of_the_list_lead_to_the_step_that_found_them() {
    let list = json!({ "list": [
        "N  normal force",
        "F  load  value: $12$ kN",
        "S  section  value: $100$ mm²",
        r"\sigma  stress  value: $120$ MPa",
        r"\varepsilon  strain  value: $0.6$",
        "E  stiffness",
    ] });
    assert_eq!(
        captions(list),
        [
            shown(&["load"]),
            shown(&["from Step 1", "section"]),
            // What is found on the way is never given, and a sign without a value
            // has nothing to show.
            shown(&["from Step 2"]),
        ]
    );
}

#[test]
fn test_given_values_come_only_where_numbers_are_put_in() {
    let file = json!({ "list": [
        "g  acceleration of gravity  value: $9.81$",
        "v  velocity",
    ] });
    let given = |formulas: &str| {
        let note = format!(
            "## Question\n\nFind it.\n\n### Step 1: Integrate\n\nOver time:\n\n$$\n{formulas}\n$$\n"
        );
        let exercise = exercises(&note).remove(0);
        !needs(&note, &file.to_string(), &exercise, &HashMap::new())[0].is_empty()
    };
    for letters in [
        r"v = g t + C_1",
        r"v = \frac{1}{2} g t^{2} + C_{12}",
        r"v = \int_{0}^{10} g \,\mathrm{d}t",
        r"v = g t \quad (t > 0), \quad v = 0 \text{ for } t = 0",
        r"v = \sqrt{2 g h}",
        r"v = \frac{g t^2}{24} + \frac{g}{24 \beta t} - 12 g",
    ] {
        assert!(!given(letters), "{letters}");
    }
    for numbers in [
        r"v = g \cdot 12",
        r"v = g \cdot 2.5",
        r"v = g \cdot 1{,}5",
        r"v = g \cdot 2\,\text{s}",
        r"v = g t \sin 5^\circ",
        r"v = g \cdot 3 \,\mathrm{s}",
        r"v = \frac{g \cdot 15}{24}",
        r"v = \frac{24\,\text{m}}{t} - g t",
    ] {
        assert!(given(numbers), "{numbers}");
    }
}

#[test]
fn test_what_the_file_does_not_say_is_not_there() {
    // What the note says itself is there without it.
    let nothing = [shown(&[]), shown(&["from Step 1"]), shown(&["from Step 2"])];
    assert_eq!(captions(json!({})), nothing);
    assert_eq!(
        captions(json!({ "list": ["q  a load that is not here  value: 3"] })),
        nothing
    );
    let twice = json!({ "beside": [
        { "at": "Spread the force:", "nth": [1, 2], "book": "Book#Stress", "formula": "a = b" },
        { "at": "Words that are gone:", "book": "Book#Stress", "formula": "a = b" },
    ] });
    assert_eq!(captions(twice), nothing);
}

#[test]
fn test_a_formula_that_gives_the_result_away_comes_with_it() {
    let hooke = r"\varepsilon = \frac{ \sigma }{E}";
    let file = json!({ "beside": [
        { "at": "Spread the  force:", "book": "Book#2. Stress", "formula": r"\sigma = N / A" },
        { "at": "Steel stretches in proportion:", "book": "Book#3. Hooke", "formula": hooke },
        { "at": r"N(x)=F=12\,\text{kN}", "book": "Book#1. Cuts", "formula": r"\sum F = 0" },
    ] });
    let with_result = |caption: &str| vec![(caption.to_string(), true)];
    assert_eq!(
        captions(file),
        [
            with_result("1. Cuts"),
            shown(&["from Step 1", "2. Stress"]),
            [shown(&["from Step 2"]), with_result("3. Hooke")].concat(),
        ]
    );
}

#[test]
fn test_one_bad_entry_harms_no_other() {
    let file = json!({
        "list": ["S  section  value: $100$ mm²", 7],
        "beside": [
            { "at": 3 },
            { "at": "Spread the force:", "book": "Book#2. Stress", "formula": "a = b" },
        ],
    });
    assert_eq!(book_links(&file.to_string()), ["Book#2. Stress"]);
    let captions = captions(file);
    assert!(
        captions[1].contains(&("2. Stress".to_string(), false)),
        "{captions:?}"
    );
    assert!(
        captions[1].contains(&("section".to_string(), false)),
        "{captions:?}"
    );
}

#[test]
fn test_what_there_is_no_room_for_is_only_named() {
    let formula = |formula: &str, book: &str| json!({ "at": "Spread the force:", "formula": formula, "book": book });
    let file = json!({
        "list": ["N  normal force", "S  section  value: $100$ mm²"],
        "beside": [formula("m = 1", "Book#a"), formula("n = 2", "Book#b"), formula("o = 3", "Book#c")],
    });
    let captions = captions(file);
    assert_eq!(
        captions[1],
        shown(&["from Step 1", "a", "b", "section", "also c"])
    );
}

#[test]
fn test_a_result_in_a_box_is_the_result() {
    let boxed = [
        r"\boxed{u = \frac{F L}{E S}}",
        r"\boxed{u} = \frac{F L}{E S}",
        r"\boxed{u &= \frac{F L}{E S}}",
        r"&\boxed{u = \frac{F L}{E S}}",
        r"& \boxed{u} &= \frac{F L}{E S}",
        r"\boxed{\boxed{u = \frac{F L}{E S}}} \quad \text{(solved)}",
        r"\fbox{$u = \frac{F L}{E S}$}",
        r"\bbox[yellow, 4px]{u = \frac{F L}{E S}}",
        r"\colorbox{yellow}{$\displaystyle u = \frac{F L}{E S}$}",
        r"\fcolorbox{red}{yellow}{$u = \frac{F L}{E S}$}",
    ];
    for row in boxed {
        let note = format!(
            "## Question\n\nFind the movement.\n\n### Step 1: First\n\n$$\nu = a\n$$\n\n\
             ### Step 2: Solve\n\n$$\n{row}\n$$\n\n### Step 3: Use\n\n$$\nv = 2 u\n$$\n"
        );
        let file = json!({ "list": ["u  movement", "v  twice it"] });
        let exercise = exercises(&note).remove(0);
        let needs = needs(&note, &file.to_string(), &exercise, &Default::default());
        let third = needs[2]
            .iter()
            .map(|need| (need.caption.as_str(), need.content.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            third,
            [("from Step 2", NeedContent::Formula(row.to_string()))],
            "{row}"
        );
    }
}

/// Two questions, so that the third step is of another exercise than the others.
const TAKEN: &str = indoc! {r"
    ## Question (a)

    A beam carries its own weight. Find the moment.

    ### Step 1: Load

    Assume the beam stays straight across.

    $$
    q = \rho g A
    $$

    ### Step 2: Moment

    $$
    \begin{aligned}
    M(x) &= \frac{q x^2}{2} \\
    V(x) &= q x
    \end{aligned}
    $$

    ## Question (b)

    Find how far it bends.

    ### Step 3: Curve

    Start from the moment found above, with the beam straight.

    $$
    \begin{aligned}
    EI v'' &= -M(x) \\
    EI v &= -\frac{q x^4}{24}
    \end{aligned}
    $$

    ### Step 4: Check

    At the wall it is what was found.

    $$
    M(x) = \frac{q x^2}{2}
    $$
"};

/// What the stand puts beside `step` of `TAKEN`, counted through both questions.
fn taken(uses: serde_json::Value, step: usize) -> Vec<(String, NeedContent, bool)> {
    let file = json!({ "uses": uses }).to_string();
    let needs = exercises(TAKEN)
        .iter()
        .flat_map(|exercise| needs(TAKEN, &file, exercise, &Default::default()))
        .nth(step - 1)
        .expect("the step");
    needs
        .into_iter()
        .map(|need| (need.caption, need.content, need.with_result))
        .collect()
}

fn formula(caption: &str, latex: &str, with_result: bool) -> (String, NeedContent, bool) {
    let content = NeedContent::Formula(latex.to_string());
    (caption.to_string(), content, with_result)
}

#[test]
fn test_what_a_step_takes_over_is_shown_as_the_reading_view_calls_it() {
    // The first row of such a block is quoted with its opening, the last with its end.
    let moment = r"\begin{aligned} M(x) &= \frac{q x^2}{2}";
    let shown = r"M(x) = \frac{q x^2}{2}";
    let uses = json!([
        { "from": moment, "name": "the moment", "at": [
            { "at": "Start from the moment", "by": "the moment found above" },
        ] },
        { "from": "Assume the beam stays straight across.", "at": [{ "at": "Start from the moment" }] },
    ]);
    // Its load has a formula in the note, which stands there too.
    let load = formula("from Step 1", r"q = \rho g A", false);
    // The row alone, as it is brought to the page, and not the formula it stands in.
    assert_eq!(
        taken(uses, 3),
        [
            (
                "from Step 1".to_string(),
                NeedContent::Lines(vec!["Assume the beam stays straight across.".to_string()]),
                false,
            ),
            load.clone(),
            formula("the moment", shown, false),
        ]
    );
    // Without a name of its own it has the heading above it, as on the page.
    let unnamed = json!([{ "from": moment, "at": [{ "at": "Start from the moment" }] }]);
    assert_eq!(
        taken(unnamed, 3),
        [load.clone(), formula("Step 2: Moment", shown, false)]
    );
    // Two rows of one formula are one thing to read.
    let both = json!([
        { "from": moment, "name": "both", "at": [{ "at": "Start from the moment" }] },
        { "from": r"V(x) &= q x \end{aligned}", "name": "shear", "at": [{ "at": "Start from the moment" }] },
    ]);
    assert_eq!(
        taken(both, 3),
        [
            load,
            formula(
                "both",
                "\\begin{gathered}\nM(x) = \\frac{q x^2}{2} \\\\\nV(x) = q x\n\\end{gathered}",
                false
            )
        ]
    );
}

#[test]
fn test_nothing_is_taken_over_that_the_file_does_not_say() {
    let at_third = json!([{ "at": "Start from the moment" }]);
    let gone = json!([
        { "from": r"M(x) = q x^3", "at": at_third },
        { "from": "Words that are not there.", "at": at_third },
        { "from": r"V(x) &= q x \end{aligned}", "at": [{ "at": "No such line" }] },
    ]);
    // What the note itself shows that it needs.
    let without_file = taken(json!([]), 3);
    assert_eq!(taken(gone, 3), without_file);
    // Nor what a step has itself, or finds only later.
    let own = json!([
        { "from": r"\begin{aligned} EI v'' &= -M(x)", "at": at_third },
        { "from": r"\begin{aligned} EI v'' &= -M(x)", "at": [{ "at": "Assume the beam" }] },
    ]);
    assert_eq!(taken(own.clone(), 3), without_file);
    assert_eq!(taken(own, 1), []);
}

#[test]
fn test_what_says_the_result_comes_with_it() {
    let uses = json!([{ "from": r"\begin{aligned} M(x) &= \frac{q x^2}{2}", "name": "the moment", "at": [
        { "at": "At the wall it is" },
    ] }]);
    assert_eq!(
        taken(uses, 4),
        [
            formula("from Step 1", r"q = \rho g A", false),
            formula("the moment", r"M(x) = \frac{q x^2}{2}", true)
        ]
    );
}

#[test]
fn test_what_says_a_boxed_result_comes_with_it() {
    let note = indoc! {r"
        ## Question

        Find the movement.

        ### Step 1: Law

        $$
        u = \frac{F L}{E S}
        $$

        ### Step 2: Solve

        Take the law:

        $$
        \begin{aligned}
        \\
        \boxed{u = \frac{F L}{E S}} \\
        F &= 0
        \end{aligned}
        $$
    "};
    let file = json!({ "uses": [{ "from": r"u = \frac{F L}{E S}", "nth": [1, 1], "at": [
        { "at": "Take the law:" },
    ] }] });
    let exercise = exercises(note).remove(0);
    let needs = needs(note, &file.to_string(), &exercise, &Default::default());
    assert_eq!(
        needs[1]
            .iter()
            .map(|need| need.with_result)
            .collect::<Vec<_>>(),
        [true]
    );
}

#[test]
fn test_a_picture_of_the_book_stands_in_for_the_formula() {
    let file = json!({ "beside": [
        { "at": "Spread the force:", "book": "Book#2. Stress", "formula": r"\sigma = N / A" },
    ] });
    let exercise = exercises(NOTE).remove(0);
    let of = |pictures: &[(&str, &str)]| {
        let pictures = pictures
            .iter()
            .map(|(link, file)| (link.to_string(), file.into()))
            .collect();
        needs(NOTE, &file.to_string(), &exercise, &pictures)
            .into_iter()
            .flatten()
            .filter(|need| !need.caption.starts_with("from Step"))
            .map(|need| (need.caption, need.content))
            .collect::<Vec<_>>()
    };
    let caption = "2. Stress".to_string();
    assert_eq!(
        of(&[("Book#2. Stress", "stress.svg")]),
        [(caption.clone(), NeedContent::Picture("stress.svg".into()))]
    );
    assert_eq!(
        of(&[]),
        [(caption, NeedContent::Formula(r"\sigma = N / A".into()))]
    );
}

#[test]
fn test_a_value_that_the_step_finds_is_not_given() {
    let note = indoc! {r"
        ## Question

        Find the stiffness.

        ### Step 1: Divide

        $$
        \begin{aligned}
        k + 0 &= \frac{12}{4} \\
        k L &= 3 L \\
        \Rightarrow\quad k &= 3
        \end{aligned}
        $$
    "};
    let with_result = |value: &str| {
        let file = json!({ "list": [format!("k  stiffness  value: ${value}$")] });
        let exercise = exercises(note).remove(0);
        let needs = needs(note, &file.to_string(), &exercise, &Default::default());
        needs[0]
            .iter()
            .map(|need| need.with_result)
            .collect::<Vec<_>>()
    };
    // What the step finds is not given, also where the file has another number for it.
    assert_eq!(with_result("3"), Vec::<bool>::new());
    assert_eq!(with_result("4"), Vec::<bool>::new());
}

/// A step goes on from a row further up, and puts in what stands in words between.
const CABLE: &str = indoc! {r"
    # A cable

    Find how far the cable hangs.

    ## The shape

    **Step 1, integrate twice.** It gives two constants:

    $$
    H y(x) = \frac{p}{24} x^2 + C_1 x + C_2
    $$

    At $x = 0$ it is held, so $C_2 = 0$ and $C_1 = -p L/2$.

    **Step 2, insert the constants.** Then take out the common factor:

    $$
    \begin{aligned}
    H y(x) &= \frac{p}{24} x^2 - \frac{p L}{2} x \\
    &= \frac{p x}{24} (x - 12 L)
    \end{aligned}
    $$

    **Step 3, divide by $H$.** This is the shape:

    $$
    y(x) = \frac{p x}{24 H} (x - 12 L)
    $$

    **Step 4, look at the middle, $x = L/2$.** It hangs there by:

    $$
    y(L/2) = \frac{p L}{48 H} (L/2 - 12 L)
    $$
"};

#[test]
fn test_a_step_has_the_row_it_goes_on_from_and_what_it_puts_in() {
    let file = json!({ "list": [
        "p  load  value: $3$ kN/m",
        "L  length  value: $4$ m",
        "H  pull  value: $11$ kN",
    ] });
    let exercise = exercises(CABLE).remove(0);
    for file in [String::new(), file.to_string()] {
        let needs = needs(CABLE, &file, &exercise, &Default::default());
        let shown = |step: usize| {
            needs[step]
                .iter()
                .map(|need| {
                    (
                        need.caption.as_str(),
                        need.content.clone(),
                        need.with_result,
                    )
                })
                .collect::<Vec<_>>()
        };
        let formula = |latex: &str| NeedContent::Formula(latex.to_string());
        assert_eq!(shown(0), []);
        assert_eq!(
            shown(1),
            [
                (
                    "from Step 1",
                    formula(r"H y(x) = \frac{p}{24} x^2 + C_1 x + C_2"),
                    false
                ),
                (
                    "from Step 1",
                    NeedContent::Lines(vec!["$C_1 = -p L/2$".to_string(), "$C_2 = 0$".to_string()]),
                    false
                ),
            ]
        );
        // Of several rows only the last, and `x` has no value from where the cable is held.
        assert_eq!(
            shown(2),
            [(
                "from Step 2",
                formula(r"H y(x) = \frac{p x}{24} (x - 12 L)"),
                false
            )]
        );
        assert_eq!(
            shown(3),
            [(
                "from Step 3",
                formula(r"y(x) = \frac{p x}{24 H} (x - 12 L)"),
                false
            )]
        );
    }
}

#[test]
fn test_a_sign_named_in_the_words_brings_its_row() {
    let note = indoc! {r"
        ## Question

        Find the moment.

        ### Step 1: Share the load

        $$
        R = \frac{p L}{2}
        $$

        ### Step 2: Cut at $x$

        $$
        M(x) = R x - p x \cdot \frac{x}{2}
        $$

        ### Step 3: Insert $R$

        $$
        M(x) = \frac{p x}{2} (L - x)
        $$
    "};
    let exercise = exercises(note).remove(0);
    let needs = needs(note, "", &exercise, &Default::default());
    let keys = |step: usize| {
        let needs = needs[step].iter();
        needs.map(|need| need.key.clone()).collect::<Vec<_>>()
    };
    assert_eq!(keys(1), [NeedKey::Found(0, 0)]);
    assert_eq!(keys(2), [NeedKey::Found(0, 0), NeedKey::Found(1, 0)]);
}

#[test]
fn test_a_step_after_a_table_has_what_it_uses_of_it() {
    let note = indoc! {r"
        ## Question

        Find the pull of the springs.

        ### Step 1: List the springs

        They are as follows:

        | Spring | $L_s$ | $k_s$ | Colour | $\phi$ |
        | --- | --- | --- | --- | --- |
        | 1 | $L$ | $k$ | red | $0$ |
        | 2 | $2 L$ | $k/2$ | blue | $\pi$ |

        ### Step 2: Stretch them

        Each one is longer by $L_s / 10$:

        $$
        F_s = k_s L_s / 10
        $$

        ### Step 3: Think of the paint

        It has no weight:

        $$
        m = 0
        $$
    "};
    let exercise = exercises(note).remove(0);
    let needs = needs(note, "", &exercise, &Default::default());
    let rows = [
        ["Spring", "$L_s$", "$k_s$"],
        ["1", "$L$", "$k$"],
        ["2", "$2 L$", "$k/2$"],
    ];
    let rows = rows.map(|row| row.map(str::to_string).to_vec()).to_vec();
    let [need] = needs[1].as_slice() else {
        panic!("one thing: {:?}", needs[1]);
    };
    assert_eq!(need.content, NeedContent::Table(rows));
    assert_eq!(need.caption, "from Step 1");
    assert!(!need.with_result);
    assert_eq!(needs[0], []);
    assert_eq!(needs[2], []);
}

/// Two questions about one plate. The second file has the values of all that is found.
const PLATE: &str = indoc! {r"
    # A heated plate

    ## Problem statement

    A plate of thickness $e = 0.20$ m passes the heat $p = 50$ W/m².

    1. Find the temperature $T(x)$.
    2. Find the temperature in the middle.

    ## 1. The temperature

    **Step 1, integrate twice.** It gives two constants:

    $$
    \lambda T(x) = 12.5\,x^2 + B_1 x + B_2
    $$

    The left side is cold, so $B_2 = 0$ and $B_1 = p e / 2$.

    **Step 2, insert the constants.** Then divide:

    $$
    T(x) = \frac{p}{2 \lambda} (x^2 / 2 + e x)
    $$

    ## 2. The middle

    **Step 1, put in the middle.** It is half the thickness from either side:

    $$
    T(e/2) = \frac{5 p e^2}{16 \lambda}
    $$
"};

#[test]
fn test_what_a_step_finds_does_not_stand_there_before() {
    let file = json!({
        "list": [
            "p  heat  value: 50 W/m²",
            "B_1  first constant  value: 5.0 W/m",
            "B_2  second constant  value: 0",
        ],
        "beside": [
            { "at": "The left side is cold", "formula": r"T(e/2) = \dfrac{5\,p\,e^{2}}{16 \lambda}" },
            { "at": "**Step 1, integrate twice.**", "formula": r"p = -\lambda T'" },
        ],
    });
    let exercises = exercises(PLATE);
    let shown = |exercise: usize| {
        let needs = needs(
            PLATE,
            &file.to_string(),
            &exercises[exercise],
            &Default::default(),
        );
        needs
            .iter()
            .map(|needs| format!("{needs:?}"))
            .collect::<Vec<_>>()
    };
    let first = shown(0);
    for early in ["B_1", "B_2", "16"] {
        assert!(!first[0].contains(early), "{early}: {}", first[0]);
    }
    assert!(first[0].contains(r"\\lambda T'"), "{}", first[0]);
    assert!(!first[1].contains("16"), "{}", first[1]);
}

#[test]
fn test_all_that_a_row_finds_is_a_result() {
    let note = indoc! {r"
        ## Question

        Find how the pipe runs.

        ### Step 1: Balance

        So that $v = 3$ m/s and $q = 6$, and with $h = 2$ m:

        $$
        v = 3\ \text{m/s}, \qquad q = 2 v = 6 \qquad (h > 0)
        $$
    "};
    let step = &exercises(note)[0].steps[0];
    assert_eq!(step.say, []);
    let note = note.replace("So that $v = 3$ m/s and $q = 6$, and with", "With");
    let step = &exercises(&note)[0].steps[0];
    assert_eq!(step.say.len(), 1);
}

#[test]
fn a_caption_cannot_give_away_the_result_in_a_picture() {
    let note = "## Question\n\nFind the heat flux.\n\n### Step 1: Conduction\n\nUse the wall.\n\n$$\nq = 23\n$$";
    let book = "Walls#Flux $q = 23$";
    let file = json!({"beside": [{"at": "Use the wall.", "book": book, "formula": "q = k T / L"}]});
    let pictures = [(book.to_string(), "wall.svg".into())]
        .into_iter()
        .collect();
    let exercise = &exercises(note)[0];
    let found = needs(note, &file.to_string(), exercise, &pictures);
    assert!(
        found[0]
            .iter()
            .all(|need| need.with_result || !need.caption.contains("23")),
        "{found:?}"
    );
}

#[test]
fn a_table_can_tell_the_result_across_two_cells() {
    let table = Need {
        key: NeedKey::Given(Vec::new()),
        content: NeedContent::Table(vec![
            vec!["Load".into(), "$R$".into()],
            vec!["left".into(), "$31$".into()],
        ]),
        caption: "supports".into(),
        with_result: false,
    };
    assert!(table.says(&[Found {
        left: Left::new("R"),
        value: "31".into()
    }]));
    assert!(!table.says(&[Found {
        left: Left::new("R"),
        value: "33".into()
    }]));
}

#[test]
fn a_given_can_be_an_unknown_in_another_exercise() {
    let first = "## Exercise 1\n\nFind the load.\n\n### Step 1: Balance\n\n$$\nF = 47\n$$\n\n";
    let second = "## Exercise 2\n\nFor a load $F = 12$ kN, find the moment.\n\n### Step 1: Balance\n\n$$\nM = F L = 120\n$$";
    let file = json!({"list": ["F  load  value: $12$ kN"]});
    for note in [
        second.to_string(),
        format!("{first}{second}"),
        format!("{second}\n\n{first}"),
    ] {
        let exercises = exercises(&note);
        let exercise = exercises
            .iter()
            .find(|ex| ex.steps[0].ask.contains("load $F"))
            .expect("the second exercise");
        let found = needs(&note, &file.to_string(), exercise, &Default::default());
        assert!(
            found[0]
                .iter()
                .any(|need| !need.with_result && need.caption == "load"),
            "{note}\n{found:?}"
        );
    }
}

#[test]
fn a_given_at_one_end_is_not_the_function_to_find() {
    let note = "## Question\n\nGiven $M(0) = 12$ kNm, find $M(x)$.\n\n### Step 1: Add\n\n$$\nM(x) = M(0) + R x = 12 + 30 x\n$$";
    let file = json!({"list": ["M(0)  end moment  value: $12$ kNm"]});
    let found = needs(
        note,
        &file.to_string(),
        &exercises(note)[0],
        &Default::default(),
    );
    assert!(
        found[0]
            .iter()
            .any(|need| !need.with_result && need.caption == "end moment"),
        "{found:?}"
    );
}

mod review;

#[test]
fn the_name_of_a_given_does_not_say_the_next_result() {
    let note = "## Question\n\nFind the length.\n\n### Step 1: Divide\n\n$$x = F \\cdot 12$$\n\n### Step 2: Finish\n\n$$L = 783$$\n";
    let exercise = exercises(note).remove(0);
    for name in ["load", "load giving $L=783$", "load giving a length of 783"] {
        let file = json!({"list":[format!("F  {name}  value: $12$")]});
        let found = needs(note, &file.to_string(), &exercise, &Default::default());
        assert!(
            if name == "load" {
                found[0].iter().any(|need| need.caption == "load")
            } else {
                !found[0].iter().any(|need| need.caption.contains("783"))
            },
            "{name}"
        );
    }
}

#[test]
fn the_stand_does_not_restore_a_rejected_name_and_value() {
    let note = "## Question\n\nHere $F$ is the frequency of the signal.\n\n### Step 1: Divide\n\n$$x = F \\cdot 12$$\n";
    let exercise = exercises(note).remove(0);
    let file = json!({"list":["F  load on the wall  value: $93$"]});
    let found = needs(note, &file.to_string(), &exercise, &Default::default());
    assert!(!found[0].iter().any(|need|need.caption.contains("load") || matches!(&need.content,NeedContent::Lines(lines) if lines.iter().any(|line|line.contains("93")))), "{found:?}");
}

#[test]
fn every_assumption_a_step_leans_on_stands_there_by_its_name() {
    const ASSUMED: [(&str, &str); 5] = [
        ("Open to the air", "p_1 = p_2"),
        ("Wide barrel", "v_1 = 0"),
        ("No friction", "w = 0"),
        ("Steady jet", "a = 0"),
        ("No leaks", "q = 0"),
    ];
    let names = [
        "p_1  pressure on the surface",
        "p_2  pressure on the jet",
        "v_1  speed of the surface",
        "v  speed of the jet",
    ];
    let mut wrong = Vec::new();
    for (count, has_formula) in [1, 3, 5]
        .into_iter()
        .flat_map(|count| [(count, true), (count, false)])
    {
        let assumed = &ASSUMED[..count];
        let list: Vec<String> = (1..)
            .zip(assumed)
            .map(|(at, (name, formula))| match has_formula {
                true => format!("{at}. **{name}.** Here ${formula}$ holds."),
                false => format!("{at}. **{name}.** The water loses nothing."),
            })
            .collect();
        let note = format!(
            "## Problem statement\n\nWater runs.\n\n- **(a)** Find the speed.\n\n\
             ## Assumptions\n\n{}\n\n## (a) The speed\n\n### Step 1: Follow the water\n\n\
             Follow the water to the hole.\n\n$$\np_1 + v_1 + w + a + q = p_2 + v\n$$\n",
            list.join("\n"),
        );
        let uses: Vec<_> = assumed
            .iter()
            .map(|(name, _)| json!({ "from": format!("**{name}.**"), "at": [{ "at": "Follow the water to" }] }))
            .collect();
        let exercise = exercises(&note).remove(0);
        let file = json!({ "study": 1, "list": names, "uses": uses }).to_string();
        let captions: Vec<String> = needs(&note, &file, &exercise, &Default::default())[0]
            .iter()
            .map(|need| need.caption.clone())
            .collect();
        let is_told = |name: &str| captions.iter().any(|caption| caption.contains(name));
        // Nor is an assumed equation called after a sign in it.
        let is_sign_named = is_told("pressure on") || is_told("speed of");
        if is_sign_named || !assumed.iter().all(|(name, _)| is_told(name)) {
            wrong.push(format!("{count} formulas {has_formula}: {captions:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}
