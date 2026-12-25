use pretty_assertions::assert_eq;
use serde_json::json;

use super::{super::read, *};

/// A pump that lifts water, in three parts that go on with each other's results.
const NOTE: &str = r"---
tags: pump
---
# Lifting water

## 1. Height of the lift

> [!info] What we assume
> 1. **Steady flow.** Nothing changes
>    with time.
> 2. **No leaks.** What goes in comes out.

The pump works against the height and the loss:
$$H = h + k Q^2 \tag{1}$$

## 2. Power

By assumption 1 the power is the weight that is lifted in a second:
$$P = \rho g Q H \qquad (2)$$

The motor turns at $\omega$, so its torque is

$$
\begin{aligned}
T &= \frac{P}{\omega} && \text{by definition} \\
T &= \frac{\rho g Q H}{\omega}
\end{aligned}
\tag{3}
$$

## 3. The answer

We begin with the lift (1) once more.

- We put (3) and (1) into the balance, with no leaks:

$$T_0 = \cancelto{(2)}{P_0} + T$$
";

fn leans(note: &str, uses: serde_json::Value) -> Vec<Lean> {
    study(note, json!([]), uses).leans
}

fn study(note: &str, rows: serde_json::Value, uses: serde_json::Value) -> super::super::Study {
    let file = json!({ "study": 1, "rows": rows, "uses": uses });
    read(note, &file.to_string())
}

const LIFT: &str = r"H = h + k Q^2 \tag{1}";
const POWER: &str = r"P = \rho g Q H \qquad (2)";
const TORQUE: &str = r"\begin{aligned} T &= \frac{P}{\omega} && \text{by definition} \\ T &= \frac{\rho g Q H}{\omega} \end{aligned} \tag{3}";

/// Two entries of a file for the pump, the later one first in the last line.
fn uses() -> serde_json::Value {
    json!([
        {"from": LIFT, "name": "the lift, from question 1", "at": [
            {"at": "We begin with", "by": "(1)"},
            {"at": "We put (3) and", "by": "(1)", "own": true}]},
        {"from": TORQUE, "at": [{"at": "We put (3) and", "by": "(3)"}]},
        {"from": "**No leaks.**", "at": [{"at": "We put (3) and", "by": "no leaks"}]},
        {"from": "**Steady flow.**", "at": [
            {"at": "By assumption 1 the", "by": "assumption 1"},
            {"at": "We put (3) and"}]},
        {"at": [{"at": "We put (3) and", "by": "balance"}]},
    ])
}

/// What comes to the line that begins so.
fn shown_at<'a>(note: &str, leans: &'a [Lean], line: &str) -> Vec<&'a Lean> {
    let start = note.find(line).expect("the line");
    leans
        .iter()
        .filter(|lean| matches!(&lean.line, Place::Text(range) if range.start == start))
        .collect()
}

fn texts<'a>(leans: &[&'a Lean]) -> Vec<&'a str> {
    leans
        .iter()
        .map(|lean| match &lean.shown {
            Shown::Formula(text) | Shown::Text(text) => text.as_str(),
        })
        .collect()
}

const STEADY: &str = "**Steady flow.** Nothing changes with time.";
const NO_LEAKS: &str = "**No leaks.** What goes in comes out.";

#[test]
fn what_a_line_leans_on_comes_in_the_order_of_its_words() {
    let leans = leans(NOTE, uses());
    let line = shown_at(NOTE, &leans, "We put (3)");
    assert_eq!(
        texts(&line),
        [
            r"\begin{aligned} T &= \frac{P}{\omega} && \text{by definition} \\ T &= \frac{\rho g Q H}{\omega} \end{aligned}"
                .replace(" \\\\ ", " \\\\\n")
                .replace("{aligned} T", "{aligned}\nT")
                .replace(" \\end", "\n\\end")
                .as_str(),
            "H = h + k Q^2",
            NO_LEAKS,
            STEADY,
        ]
    );
    let called = |lean: &&Lean| (lean.number.clone(), lean.name.clone());
    let some = |text: &str| Some(text.to_string());
    assert_eq!(
        line.iter().map(called).collect::<Vec<_>>(),
        [
            (some("3"), some("2. Power")),
            (some("1"), some("the lift, from question 1")),
            (None, None),
            (None, None),
        ]
    );
    let cited = &line[2].cited;
    assert_eq!(cited.len(), 1);
    assert_eq!(&NOTE[cited[0].clone()], "no leaks");
}

#[test]
fn what_no_longer_fits_stays_away_and_the_others_come() {
    // The formula is changed by hand: it stays away from both of its lines.
    let note = NOTE.replace("k Q^2", "2 k Q^2");
    let read = leans(&note, uses());
    assert_eq!(shown_at(&note, &read, "We begin").len(), 0);
    let left = shown_at(&note, &read, "We put (3)");
    assert_eq!(texts(&left)[1..], [NO_LEAKS, STEADY]);

    // The line begins with other words now.
    let note = NOTE.replace("We put (3)", "We insert (3)");
    let read = leans(&note, uses());
    assert_eq!(shown_at(&note, &read, "We insert").len(), 0);
    assert_eq!(shown_at(&note, &read, "We begin").len(), 1);

    // The words that point are gone from it.
    let note = NOTE.replace("(3) and (1)", "(3) and the lift");
    let read = leans(&note, uses());
    assert_eq!(shown_at(&note, &read, "We put (3)").len(), 3);
    assert_eq!(shown_at(&note, &read, "We begin").len(), 1);

    // A second paragraph begins as the line does.
    let note = format!("{NOTE}\nWe put (3) and (1) here too.\n");
    let read = leans(&note, uses());
    assert_eq!(shown_at(&note, &read, "We put (3)").len(), 0);
    assert_eq!(shown_at(&note, &read, "We put (3) and (1) here").len(), 0);
}

#[test]
fn what_stands_there_several_times_is_told_by_its_count() {
    let note = format!("{NOTE}\n$$H = h + k Q^2 \\tag{{1}}$$\n");
    let of = |nth: Option<[usize; 2]>| {
        let read = leans(
            &note,
            json!([{"from": LIFT, "nth": nth, "at": [{"at": "We begin with"}]}]),
        );
        read.first().map(|lean| lean.from.clone())
    };
    assert_eq!(of(None), None);
    let last = of(Some([2, 2])).expect("the second");
    assert_ne!(of(Some([1, 2])), Some(last));
    assert_eq!(of(Some([2, 3])), None);
    assert_eq!(of(Some([0, 2])), None);
}

#[test]
fn a_thing_can_be_a_row_or_only_some_words() {
    let of = |from: &str| {
        let read = leans(
            NOTE,
            json!([{"from": from, "at": [{"at": "We begin with"}]}]),
        );
        let lean = read.into_iter().next().expect("it is found");
        (lean.shown, lean.name)
    };
    // The reason beside the row and what sets it in columns are not said again.
    let row = r"\begin{aligned} T &= \frac{P}{\omega} && \text{by definition}";
    assert_eq!(
        of(row),
        (
            Shown::Formula(r"T = \frac{P}{\omega}".into()),
            Some("2. Power".into())
        )
    );
    assert_eq!(
        of("goes in comes out."),
        (Shown::Text("goes in comes out.".into()), None)
    );
    assert_eq!(
        of("The motor turns at"),
        (
            Shown::Text(r"The motor turns at $\omega$, so its torque is".into()),
            None
        )
    );
}

#[test]
fn a_formula_is_a_line_and_a_name_belongs_to_a_piece_of_it() {
    let rows =
        json!([{"row": r"\begin{aligned} T &= \frac{@power{P}}{\omega} && \text{by definition}"}]);
    let read = study(
        NOTE,
        rows,
        json!([
            {"from": POWER, "at": [
                {"at": "@power"},
                {"at": r"T_0 = \cancelto{(2)}{P_0} + T", "by": "(2)"},
                {"at": "@nobody"},
            ]},
            {"from": "@power", "at": [{"at": "3. The answer"}, {"at": "What we assume"}]},
        ]),
    );
    let [on_row, on_heading, on_formula] = read.leans.as_slice() else {
        panic!("three lines lean on something: {:?}", read.leans);
    };
    assert_eq!(on_row.line, Place::Row(RowAt { formula: 3, row: 0 }));
    assert_eq!(on_row.pieces, ["power"]);
    assert_eq!(on_row.number.as_deref(), Some("2"));
    assert_eq!(on_row.shown, Shown::Formula(r"P = \rho g Q H".into()));
    assert!(matches!(&on_heading.line, Place::Text(_)));
    assert_eq!(on_heading.from, on_row.line);
    assert!(matches!(&on_formula.line, Place::Formula(_)));
    assert_eq!(&NOTE[on_formula.cited[0].clone()], "(2)");
}

#[test]
fn one_thing_can_be_the_reason_for_two_pieces_of_a_row() {
    let rows = json!([
        {"row": r"\begin{aligned} T &= \frac{@power{P}}{@speed{\omega}} && \text{by definition}"}
    ]);
    let uses = json!([
        {"from": "**Steady flow.**", "at": [{"at": "@power"}, {"at": "@speed"}, {"at": "@power"}]}
    ]);
    let leans = study(NOTE, rows, uses).leans;
    let [lean] = leans.as_slice() else {
        panic!("it comes once: {leans:?}");
    };
    assert_eq!(lean.pieces, ["power", "speed"]);
}

#[test]
fn a_callout_has_its_own_lines_and_code_has_none() {
    let note = "> Take the lift (1)\n> and the *power*.\n>\n> $$a = b \\tag{1}$$\n> so (1) holds.\n\n```\nTake the lift (1)\n```\n\n| so (1) holds |\n";
    let read = leans(
        note,
        json!([{"from": r"a = b \tag{1}", "at": [
            {"at": "Take the lift (1) and the *power*.", "by": "(1) and the"},
            {"at": "so (1) holds", "by": "(1)"},
        ]}]),
    );
    assert_eq!(read.len(), 2, "{read:?}");
    // From the first word to the last one, over the start of the line between them.
    assert_eq!(&note[read[0].cited[0].clone()], "(1)\n> and the");
    assert_eq!(&note[read[1].line.range(&[])], "so (1) holds.");
}

#[test]
fn an_entry_of_another_shape_does_no_harm() {
    let read = leans(
        NOTE,
        json!([
            {"from": 3},
            "words",
            {"from": LIFT, "at": [{"at": "We begin with", "more": [1]}], "more": {}},
        ]),
    );
    assert_eq!(read.len(), 1);
    assert!(read[0].cited.is_empty());
}

#[test]
fn a_result_is_handed_on_to_a_later_part() {
    let note = "## 1\n\n$$a = b$$\n\nBy a first word (1).\n\n## 2\n\nNow (1) and the word.\n\n\
        $$c = d$$\n\n### 3\n\nHere is (2).\n";
    let uses = json!([
        {"from": "a = b", "at": [{"at": "By a first word"}, {"at": "Now (1) and"}]},
        {"from": "By a first word", "at": [{"at": "Now (1) and"}]},
        {"from": "c = d", "at": [{"at": "Here is (2)."}, {"at": "Now (1) and"}]},
    ]);
    let leans = leans(note, uses);
    let handed = leans
        .iter()
        .filter_map(|lean| Some((lean.handed?, texts(&[lean])[0].to_string())))
        .collect::<Vec<_>>();
    let part = |heading: &str| note.find(heading).expect("the heading") + heading.len() - 1;
    // Not in its own part, not to a line above it, and only formulas.
    assert_eq!(
        handed,
        [
            (part("## 2"), "a = b".to_string()),
            (part("### 3"), "c = d".to_string()),
        ]
    );
}
