//! Answers at the point where a reader asks, including what a question sends.

use crate::read::{Reading, Reply, Sign};
use crate::sent;
use serde_json::json;

fn read(text: &str, list: &[&str]) -> Reading {
    let file = json!({"study":1,"list":list}).to_string();
    let note = Reading::new(text.to_string(), Some(&file));
    assert_eq!(note.text.as_bytes(), text.as_bytes());
    note
}

fn at<'a>(note: &'a Reading, tex: &str, which: usize) -> &'a Sign {
    note.rows
        .iter()
        .flat_map(|row| &row.signs)
        .filter(|sign| sign.tex == tex)
        .nth(which)
        .unwrap_or_else(|| panic!("{tex} at {which} in {}", note.text))
}

fn answer(note: &Reading, tex: &str, which: usize) -> String {
    let sign = at(note, tex, which);
    match note.answer(sign, sign.range.start) {
        Reply::Says(answer) => answer.words,
        _ => String::new(),
    }
}

#[test]
fn a_covered_result_is_not_given_by_a_longer_name() {
    let text = "$$Q=P x$$\n\n## Result\n\nHere $P$ is the pressure at the gate.\n\n$$P=738$$";
    let note = read(text, &["P  pressure at the gate, $P=738$"]);
    let from = text.find("##").unwrap();
    let sign = at(&note, "P", 0);
    let shown = note.above_sheet(sign, sign.range.start, from);
    let question = sent::question(&note, None, sign.range.start, &[from..text.len()]);
    assert!(!question.context.contains("738"), "{}", question.context);
    assert!(!matches!(shown,Some(Reply::Says(answer)) if answer.words.contains("738")));
}

#[test]
fn an_object_replacement_in_the_text_is_not_a_formula() {
    let note = read(
        "Here \u{fffc} is the first diagram.\n\n$z$ is the depth.\n\n$$q=z$$",
        &[],
    );
    assert_eq!(answer(&note, "z", 1), "is the depth");
}

#[test]
fn a_disputed_name_is_not_sent_as_two_answers() {
    let text = "$$s = h t$$";
    let note = read(text, &["h  height of the object", "h  heat flux"]);
    let sign = at(&note, "h", 0);
    assert_eq!(answer(&note, "h", 0), "");
    let question = sent::question(&note, Some("h".into()), sign.range.start, &[]);
    assert!(!question.context.contains("$h$:"), "{}", question.context);
}

#[test]
fn the_same_quantity_of_a_different_object_cannot_replace_the_words_of_the_note() {
    let text = "Here $m$ is the mass of the shell.\n\n$$P=m g$$";
    for wrong in [
        "mass of the filling",
        "mass of the shells",
        "mass of the shell and contents",
    ] {
        let note = read(text, &[&format!("m  {wrong}")]);
        assert_eq!(answer(&note, "m", 1), "is the mass of the shell");
        let question = sent::question(&note, None, text.find("P=").unwrap(), &[]);
        assert!(!question.context.contains(&format!("$m$: {wrong}")));
    }
}

#[test]
fn a_future_definition_cannot_win_over_a_conflicting_list() {
    let text = "$$q = k x$$\n\nContinue with a different material.\n\n$k$ is the conductivity of the plate.";
    let note = read(text, &["k  stiffness of the handle"]);
    assert_eq!(answer(&note, "k", 0), "");
}

#[test]
fn an_example_has_its_own_meaning() {
    let text = "Here $m$ is the mass of the shell.\n\n> [!example] A line\n> Here $m$ is the slope of the line.\n> $$y=m x$$\n\n$$P=m g$$";
    let note = read(text, &["m  mass of the shell"]);
    assert!(!answer(&note, "m", 2).contains("mass"));
    assert_eq!(answer(&note, "m", 3), "mass of the shell");
}

#[test]
fn the_units_after_a_number_are_not_the_letters_of_the_problem() {
    let note = read(
        r"$$L=2\,m,\quad F=3\,N,\quad t=4\,s$$",
        &["m  mass", "N  count", "s  distance"],
    );
    for sign in ["m", "N", "s"] {
        for found in note
            .rows
            .iter()
            .flat_map(|row| &row.signs)
            .filter(|it| it.tex == sign)
        {
            assert!(
                !matches!(note.answer(found, found.range.start), Reply::Says(_)),
                "{sign}"
            );
        }
    }
}
