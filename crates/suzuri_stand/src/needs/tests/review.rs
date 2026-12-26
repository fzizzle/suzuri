//! Check what reaches the stand before a result has been requested.
use super::super::*;

fn side(note: &str) -> Vec<String> {
    exercises(note)
        .iter()
        .flat_map(|exercise| needs(note, "", exercise, &Default::default()))
        .map(|needs| {
            needs
                .iter()
                .filter(|n| !n.with_result)
                .map(|n| format!("{} {:?}", n.caption, n.content))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

#[test]
fn a_new_question_can_redefine_a_sign_found_in_the_old_one() {
    let note = "## Question 1\n\nFind the radius.\n\n### Step 1: Divide\n\n$$\nR = 71\n$$\n\n## Question 2\n\nGiven $R = 13$ Ω, find the voltage.\n\n### Step 1: Multiply\n\n$$\nV = R I = 26\n$$";
    let rows = side(note);
    assert!(
        rows[1].contains("13") && !rows[1].contains("71"),
        "{rows:?}"
    );
}

#[test]
fn a_correction_replaces_the_old_value_including_its_unit() {
    for old in ["18", "32"] {
        let note = format!(
            "## Question\n\nInitially $L = {old}$ m.\n\nNow take $L = 32$ mm.\n\n### Step 1: Double\n\n$$\nD = 2L = 64\n$$"
        );
        let rows = side(&note);
        assert!(
            rows[0].contains("32$ mm") && !rows[0].contains("18"),
            "{rows:?}"
        );
    }
}

#[test]
fn a_later_value_at_the_same_point_replaces_the_first() {
    let note = "## Question\n\nStart with $M(0)=13$ Nm.\n\nNow $M(0)=17$ Nm.\n\n### Step 1: Transfer\n\n$$\nM(x)=M(0)+Fx\n$$";
    let rows = side(note);
    assert!(
        rows[0].contains("17") && !rows[0].contains("13"),
        "{rows:?}"
    );
}

#[test]
fn a_compound_unit_does_not_stop_at_the_first_space() {
    for unit in ["N m", "kg m/s²", "kN / m"] {
        let note = format!("Given $P = 37$ {unit}.\n\n**Step 1: Double.**\n\n$$\nQ = 2P\n$$");
        let rows = side(&note);
        assert!(rows[0].contains(unit), "{unit} {rows:?}");
    }
}

#[test]
fn a_table_does_not_assign_the_first_of_two_possible_values() {
    let note = "## Question\n\n| Sign | Cold | Hot |\n| --- | --- | --- |\n| $L$ | 35 mm | 48 mm |\n\n### Step 1: Double\n\n$$\nD = 2L\n$$";
    let rows = side(note);
    assert!(!rows[0].contains("$L$ = 35"), "{rows:?}");
}

#[test]
fn two_names_of_the_same_sign_do_not_pick_the_first_one() {
    let note = "## Question\n\nGiven $R=18$ mm, find the diameter.\n\n### Step 1: Double\n\n$$\nD=2R=36\n$$";
    let file =
        serde_json::json!({"list":["R  resistance  value: 82 ohm","R  radius  value: 18 mm"]});
    let rows = needs(
        note,
        &file.to_string(),
        &exercises(note)[0],
        &Default::default(),
    );
    assert!(
        !rows[0].iter().any(|n| n.caption.contains("resistance")),
        "{rows:?}"
    );
}

#[test]
fn a_table_cell_cannot_smuggle_a_later_answer_into_a_given() {
    let note = "## Question\n\n| Sign | Value |\n| --- | --- |\n| $L$ | 13 mm ($D=733$) |\n\n### Step 1: Measure\n\n$$\nP = 2L\n$$\n\n### Step 2: Count\n\n$$\nD=733\n$$";
    let rows = side(note);
    assert!(!rows[0].contains("733"), "{rows:?}");
}

#[test]
fn the_name_of_a_given_cannot_give_away_the_answer() {
    let note = "## Question\n\nGiven $L=18$ mm, find the diameter.\n\n### Step 1: Divide\n\n$$\nD=L/2=9\n$$";
    let file = serde_json::json!({"list":["L  length, $D=9$  value: 18 mm"]});
    let rows = needs(
        note,
        &file.to_string(),
        &exercises(note)[0],
        &Default::default(),
    );
    assert!(
        !rows[0]
            .iter()
            .any(|n| !n.with_result && n.caption.contains("D=9")),
        "{rows:?}"
    );
}

#[test]
fn a_result_box_is_not_the_drawing_of_the_question() {
    let note = "## Question\n\nFind the path.\n\n> [!answer] Solution\n> ![[finished.svg]]\n\n### Step 1: Start\n\n$$\nx=1\n$$";
    let ex = &exercises(note)[0];
    assert!(ex.question_figure.is_none(), "{ex:?}");
}

#[test]
fn a_picture_below_an_answer_line_is_not_the_question() {
    let note = "## Question\n\nFind the outline.\n\nAnswer: the drawing below.\n\n![](outline.svg)\n\n### Step 1: Draw\n\n$$\nx=5\n$$";
    let all = exercises(note);
    assert!(all[0].question_figure.is_none(), "{all:?}");
}

#[test]
fn a_warning_table_does_not_give_the_result_away() {
    let note = "## Question\n\nFind the length.\n\n### Step 1: Start\n\n> [!warning] Check\n>\n> | $L$ | Unit |\n> | --- | --- |\n> | 87 | mm |\n\n$$\nL = 87\n$$";
    let ex = &exercises(note)[0];
    assert!(ex.steps[0].clue.is_none(), "{ex:?}");
}

#[test]
fn the_sign_and_the_value_of_a_result_can_stand_side_by_side() {
    for form in [
        "| Sign | Value |\n| --- | --- |\n| $v$ | 278 |",
        "| $v$ | Unit |\n| --- | --- |\n| 278 m/s | m/s |",
    ] {
        let note = format!(
            "## Question\n\nFind the speed.\n\n### Step 1: Report\n\nThe answer is $v=278$ m/s.\n\n{form}"
        );
        let all = exercises(&note);
        assert!(all[0].steps[0].say.is_empty(), "{all:?}");
    }
}

#[test]
fn a_warning_about_a_later_question_waits() {
    let note = "## Question 1\n\nFind the speed.\n\n### Step 1: Speed\n\n> [!warning] Later\n> Check $T = 593$.\n\n$$\nv = 23\n$$\n\n## Question 2\n\nFind the period.\n\n### Step 1: Time\n\n$$\nT = 593\n$$";
    let all = exercises(note);
    assert_eq!(all.len(), 2);
    assert!(all[0].steps[0].clue.is_none(), "{:?}", all[0]);
}

#[test]
fn the_proof_target_belongs_only_in_the_statement() {
    let note = "## Question\n\nGiven $a = 12$, show that $b = 47$.\n\n### Step 1: Count $b = 47$\n\n> [!warning] Check $b = 47$\n\n$$\nb = 4a-1 = 47\n$$";
    let ex = &exercises(note)[0];
    let step = &ex.steps[0];
    assert!(
        matches!(&ex.question[0].kind, PieceKind::Text(text) if text.contains("$b = 47$")),
        "{ex:?}"
    );
    assert!(
        step.ask.contains("12") && !step.ask.contains("47"),
        "{step:?}"
    );
    assert!(
        !step.title.contains("47") && step.clue.is_none(),
        "{step:?}"
    );
    assert!(!side(note)[0].contains("47"));
}

#[test]
fn a_summary_heading_is_not_the_question() {
    let note = "# Total $Z=894$\n\n**Step 1: Add.**\n\n$$\nZ = 894\n$$";
    let all = exercises(note);
    assert!(!all[0].steps[0].ask.contains("894"), "{all:?}");
}

#[test]
fn a_warning_after_the_fact_is_not_a_given() {
    let note = "## Question\n\nFind the area.\n\n> [!warning] Check\n> The result is $S=759$.\n\n### Step 1: Begin\n\n$$\nx=2S\n$$\n\n### Step 2: Count\n\n$$\nS=759\n$$";
    let rows = side(note);
    assert!(!rows[0].contains("759"), "{rows:?}");
}

#[test]
fn a_table_and_a_label_from_the_file_cannot_reveal_the_same_result() {
    let note = "## Question\n\nFind the area.\n\n### Step 1: Begin\n\n$$\nx=2S=1518\n$$\n\n### Step 2: Count\n\n| Sign | Value |\n| --- | --- |\n| $S$ | 759 |";
    let file = serde_json::json!({"list":["S  area  value: 759"]});
    let rows = needs(
        note,
        &file.to_string(),
        &exercises(note)[0],
        &Default::default(),
    );
    assert!(!format!("{:?}", rows[0]).contains("759"), "{rows:?}");
}

#[test]
fn a_unit_is_not_appended_to_a_cell_that_already_has_one() {
    let note = "## Question\n\n| $L$ (mm) | $H$ (m) |\n| --- | --- |\n| 35 mm | 48 |\n\n### Step 1: Double\n\n$$\nD=2L\n$$";
    let rows = side(note);
    assert!(
        !rows[0].contains("mm mm") && rows[0].contains("35 mm"),
        "{rows:?}"
    );
}

#[test]
fn a_second_step_must_not_see_the_answer_in_the_first_warning() {
    let note = "## Question\n\nFind both.\n\n### Step 1: Start\n\n$$\nL=4\n$$\n\n> [!warning] Later\n>\n> | $D$ | Unit |\n> | --- | --- |\n> | 278 | mm |\n\n### Step 2: Count\n\n$$\nD=278\n$$";
    let all = exercises(note);
    assert!(
        !format!("{:?}", all[0].steps[0].worked).contains("278"),
        "{all:?}"
    );
}

#[test]
fn a_new_question_does_not_inherit_the_wrong_meaning() {
    let note = "## Question 1\n\nFind the radius.\n\n### Step 1: Divide\n\n$$\nR=81\n$$\n\n## Question 2\n\nFind the voltage across the resistance $R$.\n\n### Step 1: Multiply\n\n$$\nV=R I\n$$";
    let rows = side(note);
    assert!(!rows[1].contains("81"), "{rows:?}");
}

#[test]
fn the_end_of_a_span_is_not_the_function() {
    assert!(Left::new("w(L)").place.is_some());
    assert!(Left::new("w(x)").place.is_none());
    let note = "## Question\n\nGiven $w(L)=37$ mm, find the deflection.\n\n### Step 1: Work\n\n$$\ny=2w(x)\n$$\n\n### Step 2: At the end\n\n$$\nz=2w(L)\n$$";
    let rows = side(note);
    assert!(
        !rows[0].contains("37") && rows[1].contains("37"),
        "{rows:?}"
    );
}

#[test]
fn the_question_keeps_a_given_at_a_different_place() {
    let note =
        "## Question\n\nGiven $w(L)=13$, find $w(x)$.\n\n### Step 1: Divide\n\n$$\nw(x)=13\n$$";
    let all = exercises(note);
    assert!(all[0].steps[0].ask.contains("13"), "{all:?}");
}

#[test]
fn a_second_meaning_keeps_the_first_value_out() {
    let note = "## Question 1\n\nFind the radius.\n\n### Step 1: Divide\n\n$$\nR=81\n$$\n\n## Question 2\n\nFind the resistance.\n\n### Step 1: Divide\n\n$$\nR=V/I=24\n$$";
    let rows = side(note);
    assert!(!rows[1].contains("81"), "{rows:?}");
}

#[test]
fn an_answer_is_not_part_of_the_question_even_in_another_section() {
    let note = "## Question\n\nFind the area.\n\n### Step 1: Work\n\n$$\nL=13\n$$\n\n## Question 2\n\nGiven $h=29$, find the total.\n\n### Step 1: Work\n\n$$\nS=hL\n$$";
    let names = side(note);
    assert!(
        names[1].contains("29") && names[1].contains("13"),
        "{names:?}"
    );
}

#[test]
fn a_starting_condition_is_no_general_value() {
    for condition in [
        "At $t=0$, $u=u_0$.",
        "Initially $u=u_0$.",
        "$u=u_0$ when $t=0$.",
        "At the start, $u=u_0$.",
        "At $t=0$:\n\n$$\nu=u_0\n$$",
        "$$\nu=u_0 \\quad (t=0)\n$$",
    ] {
        let note = format!("## Question\n\n{condition}\n\n### Step 1: Later\n\n$$\nv = 2 u\n$$");
        let rows = side(&note);
        assert!(rows[0].is_empty(), "{condition}: {rows:?}");
    }
}
#[test]
fn a_multiline_formula_keeps_the_given_values_without_a_heading() {
    let note = "Given $a=31$ m and $b=19$ m.\n\n**Step 1: Add.**\n\n$$\nc = a +\n b\n = 50\n$$";
    let rows = side(note);
    assert!(rows[0].contains("31") && rows[0].contains("19"), "{rows:?}");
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
        assert_eq!(note.lines().count(), 3000);
        let ex = exercises(&note);
        let now = std::time::Instant::now();
        let rows = needs_for(&note, "", &ex[0], &ex, &Default::default());
        eprintln!(
            "LOOKUP {} lines {count} steps {:?}",
            note.lines().count(),
            now.elapsed()
        );
        assert_eq!(rows.len(), count);
    }
}

#[test]
fn the_words_either_side_of_a_formula_can_tell_an_answer() {
    for warning in ["$D$ = 385 mm", "$D$ = $385$ mm", "$D=385$ mm"] {
        let note = format!(
            "## Question\n\nFind the diameter.\n\n### Step 1: Measure\n\n> [!warning] Check\n> {warning}.\n\n$$\nD=385\n$$"
        );
        let all = exercises(&note);
        assert!(all[0].steps[0].clue.is_none(), "{warning}: {all:?}");
    }
}

#[test]
fn a_table_of_givens_cannot_tell_the_answer_in_a_split_equation() {
    let note = "## Question\n\n| Sign | Value |\n| --- | --- |\n| $S$ | 244 |\n\n### Step 1: Begin\n\n$$\nP = 2 S\n$$\n\n### Step 2: Find the area\n\n$$\nS=244\n$$";
    let rows = side(note);
    assert!(!rows[0].contains("244"), "{rows:?}");
}

#[test]
fn the_first_box_below_a_heading_can_also_hold_the_answer() {
    let note = "## Question\n\n> [!solution] Solved\n> ![[key.svg]]\n\nFind the area.\n\n### Step 1: Count\n\n$$\nS=94\n$$";
    let all = exercises(note);
    assert!(all[0].question_figure.is_none(), "{all:?}");
}

#[test]
fn closing_punctuation_does_not_eat_the_unit() {
    let note =
        "## Question\n\nUse the smaller beam ($L=39$ mm).\n\n### Step 1: Divide\n\n$$\nD=L/2\n$$";
    let rows = side(note);
    assert!(rows[0].contains("39$ mm"), "{rows:?}");
}

#[test]
fn a_name_attached_to_a_different_value_stays_out() {
    let note = "## Question\n\nGiven $R=18$ mm, find the diameter.\n\n### Step 1: Double\n\n$$\nD=2R=36\n$$";
    let file = serde_json::json!({"list":["R  resistance  value: 81 ohm"]});
    let rows = needs(
        note,
        &file.to_string(),
        &exercises(note)[0],
        &Default::default(),
    );
    assert!(
        !rows[0].iter().any(|n| n.caption.contains("resistance")),
        "{rows:?}"
    );
}

#[test]
fn a_definition_on_the_same_line_can_replace_an_earlier_one() {
    let note = "## Question\n\nInitially $L=18$ m. Now take $L=23$ mm.\n\n### Step 1: Double\n\n$$\nD=2L\n$$";
    let rows = side(note);
    assert!(
        rows[0].contains("23$ mm") && !rows[0].contains("18"),
        "{rows:?}"
    );
}

#[test]
fn a_new_section_can_use_the_same_letter_for_another_result() {
    let note = "## Radius\n\n**Step 1: Divide.**\n\n$$\nR=85\n$$\n\n## Resistance\n\n**Step 1: Divide.**\n\n$$\nR=V/I=24\n$$";
    let rows = side(note);
    assert!(!rows[1].contains("85"), "{rows:?}");
}

#[test]
fn a_warning_can_name_the_result_in_the_heading_of_a_table() {
    let note = "## Question\n\nFind the speed.\n\n### Step 1: Calculate\n\n> [!warning] Check\n>\n> | $v$ (m/s) | Unit |\n> | --- | --- |\n> | 10 | m/s |\n\n$$\nv = 10\n$$";
    assert!(exercises(note)[0].steps[0].clue.is_none());
}

#[test]
fn inserting_numbers_uses_the_product_already_found() {
    let note = "## Given\n\nTake $F=21$ N, $L=15$ mm, $E=40$ MPa and $A=11$ mm².\n\n\
                ## Solution\n\n### Step 1: Law\n\n$$\nu = \\frac{F L}{E A}\n$$\n\n\
                ### Step 2: Stiffness\n\n$$\nE A = 440\\,\\mathrm{N}\n$$\n\n\
                ### Step 3: Insert numbers\n\n$$\nu = \\frac{21 \\cdot 15}{440} = 0.716\n$$";
    let rows = side(note);
    let insert = &rows[2];
    assert!(
        insert.contains("440")
            && insert.contains("21")
            && insert.contains("15")
            && !insert.contains("40$")
            && !insert.contains("11$"),
        "{rows:?}"
    );
}

#[test]
fn a_product_uses_the_new_definition_of_its_factor() {
    let note = "## Question 1\n\nFind the side.\n\n### Step 1: Divide\n\n$$\nR=71\n$$\n\n## Question 2\n\nGiven $R = 13$ Ω, find the voltage.\n\n### Step 1: Multiply\n\n$$\nR I = V\n$$";
    let rows = side(note);
    assert!(
        rows[1].contains("13") && !rows[1].contains("71"),
        "{rows:?}"
    );
}

#[test]
fn a_caption_cannot_state_the_proof_target() {
    let note = "## Question\n\nShow that $V = 526$.\n\n> [!note] Rule for $V = 526$\n> $$\n> V = R I\n> $$\n\n### Step 1: Multiply\n\n$$\nV = 263 \\cdot 2 = 526\n$$";
    let rows = side(note);
    assert!(!rows[0].contains("526"), "{rows:?}");
}

#[test]
fn a_constant_does_not_take_a_row_from_a_different_exercise() {
    let note = "## Exercise 1\n\nFind the speed.\n\n### Step 1: Add\n\n$$\nv = 471 + C\n$$\n\n## Exercise 2\n\nFind the charge.\n\n### Step 1: Charge\n\n$$\nC = 17\n$$";
    let rows = side(note);
    assert!(!rows[1].contains("471"), "{rows:?}");
}

#[test]
fn an_open_letter_need_not_be_the_unknown_of_another_question() {
    let note = "## Question 1\n\nFind the speed.\n\n### Step 1: Add\n\n$$\nv = 471 + C\n$$\n\n## Question 2\n\nFind the charge $C$.\n\n### Step 1: Charge\n\n$$\nC = 17\n$$";
    let rows = side(note);
    assert!(!rows[1].contains("471"), "{rows:?}");
}
