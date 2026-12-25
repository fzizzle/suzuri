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
    N(x) = F
    $$

    ### Step 2: Stress

    Spread the force:

    $$
    \sigma = \frac{N}{S}
    $$

    ### Step 3: Strain

    Steel stretches in proportion:

    $$
    \varepsilon = \frac{\sigma}{E}
    $$
"};

fn captions(file: serde_json::Value) -> Vec<Vec<(String, bool)>> {
    let exercise = exercises(NOTE).remove(0);
    needs(NOTE, &file.to_string(), &exercise)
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
fn test_what_the_file_does_not_say_is_not_there() {
    let nothing = vec![shown(&[]); 3];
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
        { "at": r"N(x)=F", "book": "Book#1. Cuts", "formula": r"\sum F = 0" },
    ] });
    let with_result = |caption: &str| vec![(caption.to_string(), true)];
    assert_eq!(
        captions(file),
        [
            with_result("1. Cuts"),
            shown(&["2. Stress"]),
            with_result("3. Hooke")
        ]
    );
}

#[test]
fn test_never_more_than_three_things() {
    let formula = |formula: &str| json!({ "at": "Spread the force:", "formula": formula });
    let file = json!({
        "list": ["N  normal force", "S  section  value: $100$ mm²"],
        "beside": [formula("a"), formula("b"), formula("c")],
    });
    assert_eq!(captions(file)[1].len(), 3);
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
        let needs = needs(&note, &file.to_string(), &exercise);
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
