//! Typed rule tables for what reaches the stand before a result is requested.
use super::super::*;

const UNRELATED: &str = "Given $k_{9} = 919$ kg.\n\n";

fn piece_has(p: &Piece, s: &str) -> bool {
    match &p.kind {
        PieceKind::Text(t) | PieceKind::Formula(t) | PieceKind::Code(t) => t.contains(s),
        PieceKind::Table(r) => r.iter().flatten().any(|c| c.contains(s)),
        PieceKind::Figure(f) => f.picture.as_deref().is_some_and(|x| x.contains(s)),
    }
}

fn need_has(n: &Need, s: &str) -> bool {
    n.caption.contains(s)
        || match &n.key {
            NeedKey::Formula(x) | NeedKey::Also(x) => x.contains(s),
            NeedKey::Given(lines) => lines.iter().any(|line| line.contains(s)),
            _ => false,
        }
        || match &n.content {
            NeedContent::Formula(x) => x.contains(s),
            NeedContent::Lines(ls) => ls.iter().any(|l| l.contains(s)),
            NeedContent::Table(r) => r.iter().flatten().any(|c| c.contains(s)),
            NeedContent::Picture(p) => p.to_string_lossy().contains(s),
        }
}

fn has_line(n: &Need, want: &str, exact: bool) -> bool {
    matches!(&n.content, NeedContent::Lines(ls) if ls.iter().any(|l| if exact { l == want } else { l.contains(want) }))
}

fn has_formula(n: &Need, want: &str) -> bool {
    matches!(&n.content, NeedContent::Formula(f) if f.contains(want))
}

fn fail(rule: &str, case: &str, input: &str, exp: &str, obs: &str) -> ! {
    panic!("Rule {rule} | case {case} | input {input} | expected {exp} | observed {obs}");
}

struct Side<'a> {
    all: &'a [Need],
}

impl Side<'_> {
    fn before(&self) -> impl Iterator<Item = &Need> {
        self.all.iter().filter(|need| !need.with_result)
    }

    fn given(&self, text: &str, exact: bool) -> bool {
        self.before()
            .any(|need| matches!(need.key, NeedKey::Given(_)) && has_line(need, text, exact))
    }

    fn captioned_given(&self, caption: &str, text: &str) -> bool {
        self.before().any(|need| {
            matches!(need.key, NeedKey::Given(_))
                && need.caption == caption
                && has_line(need, text, true)
        })
    }

    fn taken(&self, caption: &str, formula: &str) -> bool {
        self.before().any(|need| {
            matches!(need.key, NeedKey::Taken(_))
                && need.caption.starts_with(caption)
                && has_formula(need, formula)
        })
    }

    fn found(&self, step: usize, piece: usize, caption: &str, formula: &str) -> bool {
        self.before().any(|need| {
            need.key == NeedKey::Found(step, piece)
                && need.caption == caption
                && has_formula(need, formula)
        })
    }

    fn result_formula(&self, formula: &str) -> bool {
        self.all
            .iter()
            .any(|need| need.with_result && has_formula(need, formula))
    }

    fn excludes(&self, text: &str) -> bool {
        !self.before().any(|need| need_has(need, text))
    }

    fn excludes_everywhere(&self, text: &str) -> bool {
        !self.all.iter().any(|need| need_has(need, text))
    }

    fn excludes_line(&self, text: &str) -> bool {
        !self.before().any(|need| has_line(need, text, true))
    }

    fn excludes_caption(&self, text: &str) -> bool {
        !self.all.iter().any(|need| need.caption.contains(text))
    }
}

fn check_side(
    rule: &str,
    name: &str,
    note: &str,
    location: (usize, usize, usize),
    worked: &str,
    file: &str,
    expected: &str,
    predicate: impl Fn(&Side<'_>) -> bool,
) {
    let (count, exercise_index, step_index) = location;
    let check_note = |case: &str, input: &str| {
        let all = exercises(input);
        let step = all
            .get(exercise_index)
            .and_then(|exercise| exercise.steps.get(step_index));
        assert!(
            all.len() == count
                && step
                    .is_some_and(|step| step.worked.iter().any(|piece| piece_has(piece, worked))),
            "Rule {rule} | case {case} | input {input} | expected {count} exercises, step ({exercise_index},{step_index}) worked {worked} | observed {all:?}"
        );
        let rows = needs_for(input, file, &all[exercise_index], &all, &Default::default());
        let Some(row) = rows.get(step_index) else {
            panic!(
                "Rule {rule} | case {case} | input {input} | expected row {step_index} | observed {rows:?}"
            );
        };
        let side = Side { all: row };
        assert!(
            predicate(&side),
            "Rule {rule} | case {case} | input {input} | expected {expected} | observed {row:?}"
        );
    };
    check_note(name, note);
    if file.is_empty() && note.starts_with("## Question") {
        let Some((heading, rest)) = note
            .split_once("\n\n")
            .filter(|(heading, _)| heading.starts_with("## Question"))
        else {
            panic!(
                "Rule {rule} | case {name} | input {note} | expected Question heading | observed missing"
            );
        };
        check_note(
            &format!("{name}+unrelated"),
            &format!("{heading}\n\n{UNRELATED}{rest}"),
        );
    }
}

#[test]
fn side_view_scope_and_correction() {
    let new_radius = "## Question 1\n\nFind the radius.\n\n### Step 1: Divide\n\n$$\nR = 71\n$$\n\n## Question 2\n\nGiven $R = 13$ Ω, find the voltage.\n\n### Step 1: Multiply\n\n$$\nV = R I = 26\n$$";
    for old in ["18", "32"] {
        let name = format!("correction_replaces_unit_{old}");
        let note = format!(
            "## Question\n\nInitially $L = {old}$ m.\n\nNow take $L = 32$ mm.\n\n### Step 1: Double\n\n$$\nD = 2L = 64\n$$"
        );
        check_side(
            "N1",
            &name,
            &note,
            (1, 0, 0),
            "D = 2L = 64",
            "",
            "given $L = 32$ mm, no 18 or $L = 32$ m",
            |side| {
                side.given("$L = 32$ mm", true)
                    && side.excludes("18")
                    && side.excludes_line("$L = 32$ m")
            },
        );
    }
    let later_value_same_point = "## Question\n\nStart with $M(0)=13$ Nm.\n\nNow $M(0)=17$ Nm.\n\n### Step 1: Transfer\n\n$$\nM(x)=M(0)+Fx\n$$";
    let same_line = "## Question\n\nInitially $L=18$ m. Now take $L=23$ mm.\n\n### Step 1: Double\n\n$$\nD=2L\n$$";
    let new_question = "## Question 1\n\nFind the radius.\n\n### Step 1: Divide\n\n$$\nR=81\n$$\n\n## Question 2\n\nFind the voltage across the resistance $R$.\n\n### Step 1: Multiply\n\n$$\nV=R I\n$$";
    let second_meaning_new_result = "## Question 1\n\nFind the radius.\n\n### Step 1: Divide\n\n$$\nR=81\n$$\n\n## Question 2\n\nFind the resistance.\n\n### Step 1: Divide\n\n$$\nR=V/I=24\n$$";
    let new_section_same_letter = "## Radius\n\n**Step 1: Divide.**\n\n$$\nR=85\n$$\n\n## Resistance\n\n**Step 1: Divide.**\n\n$$\nR=V/I=24\n$$";
    let new_factor = "## Question 1\n\nFind the side.\n\n### Step 1: Divide\n\n$$\nR=71\n$$\n\n## Question 2\n\nGiven $R = 13$ Ω, find the voltage.\n\n### Step 1: Multiply\n\n$$\nR I = V\n$$";
    let constant_different_exercise = "## Exercise 1\n\nFind the speed.\n\n### Step 1: Add\n\n$$\nv = 471 + C\n$$\n\n## Exercise 2\n\nFind the charge.\n\n### Step 1: Charge\n\n$$\nC = 17\n$$";
    let open_letter_named_in_new_question = "## Question 1\n\nFind the speed.\n\n### Step 1: Add\n\n$$\nv = 471 + C\n$$\n\n## Question 2\n\nFind the charge $C$.\n\n### Step 1: Charge\n\n$$\nC = 17\n$$";
    for (name, note, worked, forbidden) in [
        ("new_question", new_question, "V=R I", "81"),
        (
            "second_meaning_new_result",
            second_meaning_new_result,
            "R=V/I=24",
            "81",
        ),
        (
            "new_section_same_letter",
            new_section_same_letter,
            "R=V/I=24",
            "85",
        ),
        (
            "constant_different_exercise",
            constant_different_exercise,
            "C = 17",
            "471",
        ),
        (
            "open_letter_named_in_new_question",
            open_letter_named_in_new_question,
            "C = 17",
            "471",
        ),
    ] {
        check_side(
            "N1",
            name,
            note,
            (2, 1, 0),
            worked,
            "",
            &format!("no {forbidden}"),
            |side| side.excludes(forbidden),
        );
    }
    for (name, note, worked) in [
        ("new_radius", new_radius, "V = R I = 26"),
        ("new_factor", new_factor, "R I = V"),
    ] {
        check_side(
            "N1",
            name,
            note,
            (2, 1, 0),
            worked,
            "",
            "given $R = 13$ Ω, no 71",
            |side| side.given("$R = 13$ Ω", false) && side.excludes("71"),
        );
    }
    for (name, note, worked, given, forbidden) in [
        (
            "later_value_same_point",
            later_value_same_point,
            "M(x)=M(0)+Fx",
            "$M(0) = 17$ Nm",
            "13",
        ),
        ("same_line", same_line, "D=2L", "$L = 23$ mm", "18"),
    ] {
        check_side(
            "N1",
            name,
            note,
            (1, 0, 0),
            worked,
            "",
            &format!("given {given}, no {forbidden}"),
            |side| side.given(given, true) && side.excludes(forbidden),
        );
    }
}

#[test]
fn side_view_units_and_locations() {
    if Left::new("w(L)").place.is_none() || Left::new("w(x)").place.is_some() {
        fail(
            "N2",
            "point_vs_function",
            "w(L), w(x)",
            "place Some/None",
            &format!(
                "w(L)={}, w(x)={}",
                Left::new("w(L)").place.is_some(),
                Left::new("w(x)").place.is_some()
            ),
        );
    }
    for u in ["N m", "kg m/s²", "kN / m"] {
        let note = format!("Given $P = 37$ {u}.\n\n**Step 1: Double.**\n\n$$\nQ = 2P\n$$");
        let want = format!("$P = 37$ {u}");
        check_side(
            "N2",
            "compound_units",
            &note,
            (1, 0, 0),
            "Q = 2P",
            "",
            &format!("given {want}"),
            |side| side.given(&want, true),
        );
    }
    for c in [
        "At $t=0$, $u=u_0$.",
        "Initially $u=u_0$.",
        "$u=u_0$ when $t=0$.",
        "At the start, $u=u_0$.",
        "At $t=0$:\n\n$$\nu=u_0\n$$",
        "$$\nu=u_0 \\quad (t=0)\n$$",
    ] {
        let note = format!("## Question\n\n{c}\n\n### Step 1: Later\n\n$$\nv = 2 u\n$$");
        check_side(
            "N2",
            "starting_conditions",
            &note,
            (1, 0, 0),
            "v = 2 u",
            "",
            "no needs before result",
            |side| side.before().next().is_none(),
        );
    }
    let unit_in_cell = "## Question\n\n| $L$ (mm) | $H$ (m) |\n| --- | --- |\n| 35 mm | 48 |\n\n### Step 1: Double\n\n$$\nD=2L\n$$";
    let closing_paren_keeps_unit =
        "## Question\n\nUse the smaller beam ($L=39$ mm).\n\n### Step 1: Divide\n\n$$\nD=L/2\n$$";
    let pt = "## Question\n\nGiven $w(L)=37$ mm, find the deflection.\n\n### Step 1: Work\n\n$$\ny=2w(x)\n$$\n\n### Step 2: At the end\n\n$$\nz=2w(L)\n$$";
    check_side(
        "N2",
        "point_vs_function_step1",
        pt,
        (1, 0, 0),
        "y=2w(x)",
        "",
        "no 37 before result",
        |side| side.excludes("37"),
    );
    check_side(
        "N2",
        "point_vs_function_step2",
        pt,
        (1, 0, 1),
        "z=2w(L)",
        "",
        "given $w(L) = 37$ mm",
        |side| side.given("$w(L) = 37$ mm", true),
    );
    let multiline_no_heading =
        "Given $a=31$ m and $b=19$ m.\n\n**Step 1: Add.**\n\n$$\nc = a +\n b\n = 50\n$$";
    check_side(
        "N2",
        "multiline_no_heading",
        multiline_no_heading,
        (1, 0, 0),
        "c = a +",
        "",
        "givens $a = 31$ m and $b = 19$ m",
        |side| side.given("$a = 31$ m", false) && side.given("$b = 19$ m", false),
    );
    for (name, note, worked, given, forbidden) in [
        ("unit_in_cell", unit_in_cell, "D=2L", "$L$ = 35 mm", "mm mm"),
        (
            "closing_paren_keeps_unit",
            closing_paren_keeps_unit,
            "D=L/2",
            "$L = 39$ mm",
            "mm)",
        ),
    ] {
        check_side(
            "N2",
            name,
            note,
            (1, 0, 0),
            worked,
            "",
            &format!("given {given}, no {forbidden}"),
            |side| side.given(given, true) && side.excludes(forbidden),
        );
    }
}

#[test]
fn side_view_ambiguity_and_captions() {
    let r = "## Question\n\nGiven $R=18$ mm, find the diameter.\n\n### Step 1: Double\n\n$$\nD=2R=36\n$$";
    let f2 = serde_json::json!({"list":["R  resistance  value: 82 ohm","R  radius  value: 18 mm"]})
        .to_string();
    let fh = serde_json::json!({"list":["L  length, $D=9$  value: 18 mm"]}).to_string();
    let fw = serde_json::json!({"list":["R  resistance  value: 81 ohm"]}).to_string();
    let two_column_table_ambiguous = "## Question\n\n| Sign | Cold | Hot |\n| --- | --- | --- |\n| $L$ | 35 mm | 48 mm |\n\n### Step 1: Double\n\n$$\nD = 2L\n$$";
    check_side(
        "N3",
        "two_column_table_ambiguous",
        two_column_table_ambiguous,
        (1, 0, 0),
        "D = 2L",
        "",
        "no $L$ = 35 before result",
        |side| side.excludes("$L$ = 35"),
    );
    for (name, file) in [
        ("two_study_names_no_first_pick", &f2),
        ("study_name_wrong_value", &fw),
    ] {
        check_side(
            "N3",
            name,
            r,
            (1, 0, 0),
            "D=2R=36",
            file,
            "given $R = 18$ mm, no resistance caption",
            |side| {
                side.captioned_given("given", "$R = 18$ mm") && side.excludes_caption("resistance")
            },
        );
    }
    let study_caption_hides_answer = "## Question\n\nGiven $L=18$ mm, find the diameter.\n\n### Step 1: Divide\n\n$$\nD=L/2=9\n$$";
    check_side(
        "N3",
        "study_caption_hides_answer",
        study_caption_hides_answer,
        (1, 0, 0),
        "D=L/2=9",
        &fh,
        "given $L = 18$ mm, no D=9 caption",
        |side| side.captioned_given("given", "$L = 18$ mm") && side.excludes_caption("D=9"),
    );
}

#[test]
fn side_view_future_result_leakage() {
    let fa = serde_json::json!({"list":["S  area  value: 759"]}).to_string();
    let table_cell_smuggled_answer = "## Question\n\n| Sign | Value |\n| --- | --- |\n| $L$ | 13 mm ($D=733$) |\n\n### Step 1: Measure\n\n$$\nP = 2L\n$$\n\n### Step 2: Count\n\n$$\nD=733\n$$";
    let later_warning = "## Question\n\nFind the area.\n\n> [!warning] Check\n> The result is $S=759$.\n\n### Step 1: Begin\n\n$$\nx=2S\n$$\n\n### Step 2: Count\n\n$$\nS=759\n$$";
    let table_and_study_label = "## Question\n\nFind the area.\n\n### Step 1: Begin\n\n$$\nx=2S=1518\n$$\n\n### Step 2: Count\n\n| Sign | Value |\n| --- | --- |\n| $S$ | 759 |";
    check_side(
        "N4",
        "table_and_study_label",
        table_and_study_label,
        (1, 0, 0),
        "x=2S=1518",
        &fa,
        "no 759 in any need",
        |side| side.excludes_everywhere("759"),
    );
    let split_equation_table_given = "## Question\n\n| Sign | Value |\n| --- | --- |\n| $S$ | 244 |\n\n### Step 1: Begin\n\n$$\nP = 2 S\n$$\n\n### Step 2: Find the area\n\n$$\nS=244\n$$";
    let caption_proof_target = "## Question\n\nShow that $V = 526$.\n\n> [!note] Rule for $V = 526$\n> $$\n> V = R I\n> $$\n\n### Step 1: Multiply\n\n$$\nV = 263 \\cdot 2 = 526\n$$";
    check_side(
        "N4",
        "caption_proof_target",
        caption_proof_target,
        (1, 0, 0),
        "526",
        "",
        "no 526 before result; V = R I with result",
        |side| side.excludes("526") && side.result_formula("V = R I"),
    );
    for (name, note, worked, forbidden) in [
        (
            "table_cell_smuggled_answer",
            table_cell_smuggled_answer,
            "P = 2L",
            "733",
        ),
        ("later_warning", later_warning, "x=2S", "759"),
        (
            "split_equation_table_given",
            split_equation_table_given,
            "P = 2 S",
            "244",
        ),
    ] {
        check_side(
            "N4",
            name,
            note,
            (1, 0, 0),
            worked,
            "",
            &format!("no {forbidden} in any need"),
            |side| side.excludes_everywhere(forbidden),
        );
    }
}

#[test]
fn side_view_earlier_reuse() {
    let earlier_section_answer_reused = "## Question\n\nFind the area.\n\n### Step 1: Work\n\n$$\nL=13\n$$\n\n## Question 2\n\nGiven $h=29$, find the total.\n\n### Step 1: Work\n\n$$\nS=hL\n$$";
    check_side(
        "N5",
        "earlier_section_answer_reused",
        earlier_section_answer_reused,
        (2, 1, 0),
        "S=hL",
        "",
        "given $h = 29$ and L=13 from Step 1",
        |side| side.captioned_given("given", "$h = 29$") && side.taken("from Step 1", "L=13"),
    );
    let product_replaces_factors = "## Given\n\nTake $F=21$ N, $L=15$ mm, $E=40$ MPa and $A=11$ mm².\n\n## Solution\n\n### Step 1: Law\n\n$$\nu = \\frac{F L}{E A}\n$$\n\n### Step 2: Stiffness\n\n$$\nE A = 440\\,\\mathrm{N}\n$$\n\n### Step 3: Insert numbers\n\n$$\nu = \\frac{21 \\cdot 15}{440} = 0.716\n$$";
    check_side(
        "N5",
        "product_replaces_factors",
        product_replaces_factors,
        (1, 0, 2),
        "440",
        "",
        "440 from Step 2, givens F=21 and L=15, no 40 or 11",
        |side| {
            side.found(1, 0, "from Step 2", "440")
                && side.given("$F = 21$ N", false)
                && side.given("$L = 15$ mm", false)
                && side.excludes("40$")
                && side.excludes("11$")
        },
    );
}

#[test]
fn lookup_in_three_thousand_lines() {
    for count in [1, 20] {
        let mut note = String::from("## Question\n\n");
        for i in 0..(3000 - 2 - count * 6) / 2 {
            note.push_str(&format!("For this row $a_{{{i}}} = {i}$.\n\n"));
        }
        for i in 1..=count {
            note.push_str(&format!(
                "### Step {i}: Double\n\n$$\nb_{{{i}}} = 2 a_{{{i}}}\n$$\n\n"
            ));
        }
        let exercises = exercises(&note);
        let lines = note.lines().count();
        let step_counts: Vec<_> = exercises
            .iter()
            .map(|exercise| exercise.steps.len())
            .collect();
        assert!(
            lines == 3000 && step_counts == [count],
            "Rule N5 | case lookup_in_three_thousand_lines | input count={count} | expected 3000 lines, one exercise, {count} steps | observed {lines} lines, step counts {step_counts:?}"
        );
        let rows = needs_for(&note, "", &exercises[0], &exercises, &Default::default());
        assert!(
            rows.len() == count,
            "Rule N5 | case lookup_in_three_thousand_lines | input count={count} | expected {count} rows | observed {} rows",
            rows.len()
        );
        for (index, row) in rows.iter().enumerate() {
            let step = index + 1;
            let want = format!("$a_{{{step}}} = {step}$");
            let own = row.iter().any(|need| {
                !need.with_result
                    && matches!(need.key, NeedKey::Given(_))
                    && has_line(need, &want, false)
            });
            let other = row.iter().any(|need| {
                if let NeedContent::Lines(lines) = &need.content {
                    lines
                        .iter()
                        .any(|line| line.contains("$a_{") && !line.contains(&want))
                } else {
                    false
                }
            });
            assert!(
                own && !other,
                "Rule N5 | case lookup_in_three_thousand_lines | input count={count}, step={step} | expected only {want} | observed {row:?}"
            );
        }
    }
}

fn check_exercise_case(
    rule: &str,
    name: &str,
    note: &str,
    worked: &[(usize, usize, &str)],
    predicate: impl FnOnce(&[Exercise]) -> bool,
) {
    let exercises = exercises(note);
    let shape_ok = exercises.len()
        == worked
            .iter()
            .map(|(exercise, _, _)| exercise + 1)
            .max()
            .unwrap_or(0)
        && worked.iter().all(|(exercise, step, expected)| {
            exercises
                .get(*exercise)
                .and_then(|item| item.steps.get(*step))
                .is_some_and(|step| step.worked.iter().any(|piece| piece_has(piece, expected)))
        });
    if !shape_ok || !predicate(&exercises) {
        fail(
            rule,
            name,
            note,
            &format!("worked {worked:?}; rule {name}"),
            &format!("{exercises:?}"),
        );
    }
}

#[test]
fn before_result_on_step() {
    for (name, note, w) in [
        (
            "e1_answer_box_figure",
            "## Question\n\nFind the path.\n\n> [!answer] Solution\n> ![[finished.svg]]\n\n### Step 1: Start\n\n$$\nx=1\n$$",
            "x=1",
        ),
        (
            "e1_picture_below_answer_line",
            "## Question\n\nFind the outline.\n\nAnswer: the drawing below.\n\n![](outline.svg)\n\n### Step 1: Draw\n\n$$\nx=5\n$$",
            "x=5",
        ),
        (
            "e1_first_box_below_heading",
            "## Question\n\n> [!solution] Solved\n> ![[key.svg]]\n\nFind the area.\n\n### Step 1: Count\n\n$$\nS=94\n$$",
            "S=94",
        ),
    ] {
        check_exercise_case("E1", name, note, &[(0, 0, w)], |all| {
            all[0].question_figure.is_none()
        });
    }
    let clue = |name, note: &str, count, first, second: &str| {
        let mut worked = vec![(0, 0, first)];
        if count == 2 {
            worked.push((1, 0, second));
        }
        check_exercise_case("E2", name, note, &worked, |all| {
            all[0].steps[0].clue.is_none()
        });
    };
    clue(
        "e2_warning_table_own_result",
        "## Question\n\nFind the length.\n\n### Step 1: Start\n\n> [!warning] Check\n>\n> | $L$ | Unit |\n> | --- | --- |\n> | 87 | mm |\n\n$$\nL = 87\n$$",
        1,
        "L = 87",
        "",
    );
    clue(
        "e2_warning_later_question",
        "## Question 1\n\nFind the speed.\n\n### Step 1: Speed\n\n> [!warning] Later\n> Check $T = 593$.\n\n$$\nv = 23\n$$\n\n## Question 2\n\nFind the period.\n\n### Step 1: Time\n\n$$\nT = 593\n$$",
        2,
        "v = 23",
        "T = 593",
    );
    for w in ["$D$ = 385 mm", "$D$ = $385$ mm", "$D=385$ mm"] {
        let note = format!(
            "## Question\n\nFind the diameter.\n\n### Step 1: Measure\n\n> [!warning] Check\n> {w}.\n\n$$\nD=385\n$$"
        );
        clue("e2_words_either_side_of_formula", &note, 1, "D=385", "");
    }
    clue(
        "e2_warning_table_heading_unit",
        "## Question\n\nFind the speed.\n\n### Step 1: Calculate\n\n> [!warning] Check\n>\n> | $v$ (m/s) | Unit |\n> | --- | --- |\n> | 10 | m/s |\n\n$$\nv = 10\n$$",
        1,
        "v = 10",
        "",
    );
    let lk = "## Question\n\nFind both.\n\n### Step 1: Start\n\n$$\nL=4\n$$\n\n> [!warning] Later\n>\n> | $D$ | Unit |\n> | --- | --- |\n> | 278 | mm |\n\n### Step 2: Count\n\n$$\nD=278\n$$";
    check_exercise_case(
        "E2",
        "e2_warning_table_after_step1_leaks_step2",
        lk,
        &[(0, 0, "L=4"), (0, 1, "D=278")],
        |all| {
            let worked = &all[0].steps[0].worked;
            worked.iter().any(|piece| matches!(&piece.kind, PieceKind::Formula(formula) if formula.contains("L=4")))
                && !worked.iter().any(|piece| piece_has(piece, "278"))
        },
    );
    for (i, form) in [
        "| Sign | Value |\n| --- | --- |\n| $v$ | 278 |",
        "| $v$ | Unit |\n| --- | --- |\n| 278 m/s | m/s |",
    ]
    .iter()
    .enumerate()
    {
        let note = format!(
            "## Question\n\nFind the speed.\n\n### Step 1: Report\n\nThe answer is $v=278$ m/s.\n\n{form}"
        );
        check_exercise_case(
            "E3",
            &format!("e3_side_by_side_result_table_{i}"),
            &note,
            &[(0, 0, "278")],
            |all| {
                let step = &all[0].steps[0];
                step.say.is_empty()
                    && step
                        .worked
                        .iter()
                        .any(|piece| matches!(piece.kind, PieceKind::Table(_)))
            },
        );
    }
    let sm = "# Total $Z=894$\n\n**Step 1: Add.**\n\n$$\nZ = 894\n$$";
    check_exercise_case(
        "E3",
        "e3_summary_heading_not_question",
        sm,
        &[(0, 0, "Z = 894")],
        |all| !all[0].steps[0].ask.contains("894"),
    );
    let pf = "## Question\n\nGiven $a = 12$, show that $b = 47$.\n\n### Step 1: Count $b = 47$\n\n> [!warning] Check $b = 47$\n\n$$\nb = 4a-1 = 47\n$$";
    check_exercise_case(
        "E3",
        "e3_proof_target_statement_only",
        pf,
        &[(0, 0, "b = 4a-1 = 47")],
        |all| {
            let exercise = &all[0];
            let step = &exercise.steps[0];
            let proof_needs = needs(pf, "", exercise, &Default::default());
            exercise.question.first().is_some_and(
                |piece| matches!(&piece.kind, PieceKind::Text(text) if text.contains("$b = 47$")),
            ) && step.ask.contains("12")
                && !step.ask.contains("47")
                && !step.title.contains("47")
                && step.clue.is_none()
                && proof_needs.first().is_some_and(|row| {
                    let before: Vec<_> = row.iter().filter(|need| !need.with_result).collect();
                    before.iter().any(|need| has_line(need, "$a = 12$", false))
                        && !before.iter().any(|need| need_has(need, "47"))
                })
        },
    );
    let pl =
        "## Question\n\nGiven $w(L)=13$, find $w(x)$.\n\n### Step 1: Divide\n\n$$\nw(x)=13\n$$";
    check_exercise_case(
        "E3",
        "e3_given_at_different_place_kept",
        pl,
        &[(0, 0, "w(x)=13")],
        |all| all[0].steps[0].ask.contains("13"),
    );
}

fn run_all_new_review_tests() {
    side_view_scope_and_correction();
    side_view_units_and_locations();
    side_view_ambiguity_and_captions();
    side_view_future_result_leakage();
    side_view_earlier_reuse();
    lookup_in_three_thousand_lines();
    before_result_on_step();
}

macro_rules! fault_new_tests {
    ($($name:ident => $id:expr),* $(,)?) => {
        $(#[test] fn $name() { crate::fault::with($id, run_all_new_review_tests); })*
    };
}

fault_new_tests! {
    fault_new_01 => 1, fault_new_02 => 2, fault_new_03 => 3, fault_new_04 => 4,
    fault_new_05 => 5, fault_new_06 => 6, fault_new_07 => 7, fault_new_08 => 8,
    fault_new_09 => 9, fault_new_10 => 10, fault_new_11 => 11, fault_new_12 => 12,
    fault_new_13 => 13, fault_new_14 => 14, fault_new_15 => 15, fault_new_16 => 16,
    fault_new_17 => 17, fault_new_18 => 18, fault_new_19 => 19, fault_new_20 => 20,
    fault_new_21 => 21, fault_new_22 => 22, fault_new_23 => 23, fault_new_24 => 24,
    fault_new_25 => 25, fault_new_26 => 26, fault_new_27 => 27, fault_new_28 => 28,
    fault_new_29 => 29, fault_new_30 => 30, fault_new_31 => 31, fault_new_32 => 32,
    fault_new_33 => 33, fault_new_34 => 34, fault_new_35 => 35, fault_new_36 => 36,
    fault_new_37 => 37, fault_new_38 => 38, fault_new_39 => 39, fault_new_40 => 40,
    fault_new_41 => 41, fault_new_42 => 42,
}

#[test]
fn fault_new_audit() {
    let mut bad = Vec::new();
    for id in 1..=42u32 {
        match std::panic::catch_unwind(|| crate::fault::with(id, run_all_new_review_tests)) {
            Ok(()) => bad.push(format!("F{id}: passed unexpectedly")),
            Err(payload) => {
                let msg = payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("");
                if !msg.contains("Rule ") || !msg.contains("case ") || !msg.contains("observed ") {
                    bad.push(format!("F{id}: unclear message: {msg}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "new test audit failed:\n{}", bad.join("\n"));
}
