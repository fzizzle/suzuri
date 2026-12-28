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
    let question = sent::question(&note, None, sign.range.start, &[from..text.len()], &[]);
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
    let question = sent::question(&note, Some("h".into()), sign.range.start, &[], &[]);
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
        let question = sent::question(&note, None, text.find("P=").unwrap(), &[], &[]);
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

#[test]
fn a_long_name_cannot_send_private_words() {
    let note = read(
        "$$W=f x$$",
        &["f  force on a tray, see [[hidden-page|parts]] and %%hidden-answer%%"],
    );
    let question = sent::question(&note, None, 3, &[], &[]);
    assert!(
        !question.context.contains("hidden-"),
        "{}",
        question.context
    );
}

#[test]
fn differently_written_letters_keep_their_own_names() {
    for other in [
        r"x_1",
        r"x_{12}",
        r"\bar{x}",
        r"\mathbf{x}",
        r"\hat{x}",
        r"\dot{x}",
        "X",
        r"\chi",
        "χ",
    ] {
        let text = format!("$$q = {other} + x$$");
        let note = read(&text, &["x  distance"]);
        let plain = at(&note, "x", 0);
        assert_eq!(plain.range.start, text.rfind('x').unwrap(), "{other}");
        assert_eq!(answer(&note, "x", 0), "distance");
        for mark in note
            .study
            .formulas
            .iter()
            .flat_map(|it| &it.rows)
            .flat_map(|row| &row.marks)
        {
            assert_eq!(mark.range, plain.range, "{other}");
        }
    }
}

pub(super) fn long_note() -> String {
    let mut source = String::from("Here $m$ is the mass of the shell.\n\n");
    for i in 0..1499 {
        if i % 10 == 0 || i == 1498 {
            source.push_str("$$P=m g$$\n\n");
        } else {
            source.push_str("Make a second measurement.\n\n");
        }
    }
    assert_eq!(source.lines().count(), 3000);
    source
}

#[test]
fn one_lookup_in_three_thousand_lines() {
    use std::{hint::black_box, time::Instant};
    let mut source = long_note();
    let original = source.clone();
    let note = read(&source, &["m  mass of the shell"]);
    let sign = at(&note, "m", 151);
    let start = Instant::now();
    for _ in 0..100 {
        black_box(note.answer(sign, sign.range.start));
    }
    let lookup = start.elapsed() / 100;
    assert_eq!(source, original);
    source.insert(2, 'e');
    let start = Instant::now();
    black_box(read(&source, &["m  mass of the shell"]));
    eprintln!(
        "3000 lines, lookup {lookup:?}, rebuild after one letter {:?}",
        start.elapsed()
    );
}

#[test]
fn the_words_in_a_list_belong_to_their_own_signs() {
    for lead in ["where", "où"] {
        let text = format!(
            "$$w=A T$$\n\n{lead}:\n- $A$ is the area of the ring.\n- $T$ is the temperature of the gas.\n\n$$q=A T$$"
        );
        let note = read(&text, &["A  acceleration", "T  tension"]);
        assert!(answer(&note, "A", 2).contains("area"));
        assert!(answer(&note, "T", 2).contains("temperature"));
    }
}

#[test]
fn the_letter_after_a_new_question_does_not_inherit_the_first_answer() {
    let text = "Question 1\n\n$k$ is the stiffness of the handle.\n\n$$F=k x$$\n\nQuestion 2\n\n$$P=k T$$\n\nQuestion 3\n\n$k$ is the conductivity of the plate.";
    let note = read(text, &["k  stiffness of the handle"]);
    assert_eq!(answer(&note, "k", 2), "");
}

#[test]
fn the_value_in_an_example_is_not_a_given_outside_it() {
    let note = read("> [!example] A line\n> $$k = 83$$\n\n$$P=k x$$", &[]);
    assert_eq!(answer(&note, "k", 1), "");
}

#[test]
fn a_future_result_in_a_sentence_is_not_an_earlier_value() {
    let text = "$$Q=P x$$\n\nThe valve opens.\n\nHere $P=83$.";
    let note = read(text, &[]);
    assert_eq!(answer(&note, "P", 0), "");
}

#[test]
fn a_quoted_formula_in_a_definition_keeps_the_case_of_its_letters() {
    let note = read(
        "Here $T$ is the temperature of $A$.\n\n$$Q=T x$$",
        &["T  temperature of $a$"],
    );
    assert!(!answer(&note, "T", 1).contains("$a$"));
}

#[test]
fn a_function_does_not_send_the_other_meaning_of_its_letter() {
    let text = "$R(t)$ is the radius of the circle.\n\n$$A=R(t)$$";
    let note = read(text, &["R  reaction at the wall"]);
    let question = sent::question(&note, None, text.find("A=").unwrap(), &[], &[]);
    assert!(
        !question.context.contains("reaction"),
        "{}",
        question.context
    );
}

#[test]
fn a_named_index_does_not_send_the_other_meaning_of_its_letter() {
    let text = "$$A=R_1$$";
    let note = read(
        text,
        &["R  reaction at the wall", "R_1  radius of the circle"],
    );
    let question = sent::question(&note, None, text.find("A=").unwrap(), &[], &[]);
    assert!(
        !question.context.contains("reaction"),
        "{}",
        question.context
    );
}

#[test]
fn a_mark_on_a_function_does_not_take_a_different_meaning_from_the_list() {
    let note = read(
        "$R(t)$ is the radius of the circle.\n\n$$A=R(t)$$",
        &["R  reaction at the wall"],
    );
    assert_eq!(answer(&note, "R(t)", 1), "is the radius of the circle");
    let formula = note.study.formulas.last().unwrap();
    for mark in formula.rows.iter().flat_map(|row| &row.marks) {
        if let Some(entry) = mark.entry {
            assert!(!note.study.names[entry].means.contains("reaction"));
        }
    }
}

#[test]
fn letters_in_a_derivative_or_an_exponential_are_not_free_signs() {
    let note = read(
        r"$$y=e^{i t}+\frac{d x}{d t}$$",
        &["e  thickness", "d  diameter", "i  current"],
    );
    for sign in note.rows.iter().flat_map(|row| &row.signs) {
        if sign.tex == "d" || sign.tex == "e" {
            assert!(
                !matches!(note.answer(sign, sign.range.start), Reply::Says(_)),
                "{}",
                sign.tex
            );
        }
    }
}

#[test]
fn a_new_name_for_another_object_counts_even_if_both_are_lengths() {
    let text = "$L$ is the length of the cord.\n\n$$Q=Lx$$\n\nThe length of the rail $L$ changes.\n\n$$P=L y$$";
    let note = read(text, &[]);
    assert!(!answer(&note, "L", 3).contains("cord"));
}

#[test]
fn spacing_in_a_covered_result_cannot_uncover_it() {
    let text = "$$Q=P x$$\n\n## Result\n\n$$P = r + z$$";
    let note = read(text, &["P  pressure of the gate, $P=r+z$"]);
    let from = text.find("##").unwrap();
    let sign = at(&note, "P", 0);
    let shown = note.above_sheet(sign, sign.range.start, from);
    let question = sent::question(&note, None, sign.range.start, &[from..text.len()], &[]);
    assert!(!question.context.contains("r+z"), "{}", question.context);
    assert!(!matches!(shown,Some(Reply::Says(answer)) if answer.words.contains("r+z")));
}

#[test]
fn a_unit_is_not_sent_as_a_variable() {
    let text = r"$$L=2\,m$$";
    let note = read(text, &["m  mass"]);
    let question = sent::question(&note, None, text.find("L=").unwrap(), &[], &[]);
    assert!(!question.context.contains("mass"), "{}", question.context);
}

#[test]
fn a_table_of_signs_stops_an_older_definition() {
    let text = "The sign $h$ is the height of the tank.\n\n## Heat\n\n| Sign | Meaning |\n| --- | --- |\n| $h$ | heat transfer coefficient |\n\n$$P=h T$$";
    let note = read(text, &["h  height of the tank"]);
    assert!(!answer(&note, "h", 2).contains("height"));
}

#[test]
fn a_short_name_cannot_introduce_a_different_object() {
    let note = read(
        "The mass $m$ changes.\n\n$$P=m g$$",
        &["m  slope of the graph", "m  gradient of a graph"],
    );
    assert!(!answer(&note, "m", 1).contains("graph"));
}

#[test]
fn the_coil_does_not_inherit_the_length_of_a_bar() {
    let note = read(
        "## Exercise 1\n\nA bar of length $L = 2$ m hangs.\n\n$$F=kL$$\n\n## Exercise 2\n\nA coil with inductance $L = 5$ turns.\n\n$$U=L i$$",
        &["L  length of the bar"],
    );
    assert!(!answer(&note, "L", 3).contains("length"));
}

#[test]
fn the_name_of_a_quantity_does_not_borrow_its_next_value() {
    let note = read(
        "$$Q=m x$$\n\nMuch later the test ends.\n\nThe mass $m=83$ kg remains.",
        &[],
    );
    assert!(!answer(&note, "m", 0).contains("83"));
}

#[test]
fn the_name_of_a_quantity_does_not_keep_an_old_value() {
    let note = read(
        "The mass $m=83$ kg remains.\n\nHere $m=41$ kg.\n\n$$Q=m x$$",
        &[],
    );
    assert!(!answer(&note, "m", 2).contains("83"));
}

#[test]
fn the_small_letter_above_the_sheet_does_not_uncover_the_capital() {
    let text = "$$p=r+z$$\n\n$$Q=P x$$\n\n## Result\n\n$$P=r+z$$";
    let note = read(text, &["P  pressure of the gate, $P=r+z$"]);
    let from = text.find("##").unwrap();
    let sign = at(&note, "P", 0);
    let question = sent::question(&note, None, sign.range.start, &[from..text.len()], &[]);
    assert!(!question.context.contains("P=r+z"), "{}", question.context);
}

#[test]
fn the_imaginary_unit_in_a_phase_is_not_a_current() {
    let ordinary = read(r"$$i=e/R$$", &["i  electric current", "e  thickness"]);
    assert_eq!(answer(&ordinary, "i", 0), "electric current");
    assert_eq!(answer(&ordinary, "e", 0), "thickness");
    for power in [r"i t", r"-i t", r"i\omega t"] {
        let text = format!("$$y=e^{{{power}}}$$");
        let note = read(&text, &["i  electric current", "e  thickness"]);
        let question = sent::question(&note, None, text.find("y=").unwrap(), &[], &[]);
        for word in ["current", "thickness"] {
            assert!(!question.context.contains(word), "{}", question.context);
            assert!(
                !note
                    .study
                    .formulas
                    .iter()
                    .flat_map(|it| &it.rows)
                    .flat_map(|it| &it.marks)
                    .filter_map(|mark| mark.entry)
                    .any(|entry| note.study.names[entry].means.contains(word)),
                "{word} in {text}"
            );
        }
    }
}
