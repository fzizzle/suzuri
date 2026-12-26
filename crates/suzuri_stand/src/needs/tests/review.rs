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
