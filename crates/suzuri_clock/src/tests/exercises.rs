//! What a student sees before and after each question.
use super::find;

#[track_caller]
fn exercise(note: &str, expected: &[(&str, &str, &str)]) {
    let found = find(note);
    let read = |ranges: &[std::ops::Range<usize>]| {
        ranges
            .iter()
            .map(|range| &note[range.clone()])
            .collect::<Vec<_>>()
            .join("\n")
    };
    let actual: Vec<_> = found
        .iter()
        .map(|q| {
            (
                q.name(),
                read(&q.shown),
                read(&q.answer),
                q.is_whole_solution,
            )
        })
        .collect();
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for ((number, shown, answer, whole), &(name, ask, result)) in actual.iter().zip(expected) {
        assert_eq!(number, name, "{actual:?}");
        assert!(shown.contains(ask), "missing prompt {ask} in {actual:?}");
        for &(_, other, value) in expected {
            assert_eq!(
                shown.contains(other),
                other == ask,
                "another prompt in {actual:?}"
            );
            if !value.is_empty() {
                assert!(!shown.contains(value), "answer visible in {actual:?}");
                assert_eq!(
                    answer.contains(value),
                    value == result,
                    "wrong answer in {actual:?}"
                );
            }
        }
        if result.is_empty() {
            assert!(answer.is_empty(), "no answer here in {actual:?}");
        }
        assert_eq!(
            *whole,
            expected.iter().all(|(_, _, v)| *v == result) && expected.len() > 1,
            "{actual:?}"
        );
    }
}

#[test]
fn numbered_list() {
    exercise(
        "## Questions\n\n1. Find the shear.\n2. Compute the rotation.\n\n## Solutions\n\n### 1. Shear\n\n17 kN\n\n### 2. Rotation\n\n0.03 rad\n",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn bold_short() {
    exercise(
        "**Q1.** Find the shear.\n\n**Q2.** Compute the rotation.\n\n## Solutions\n\n### Q2\n\n0.03 rad\n\n### Q1\n\n17 kN",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn parenthesized_parts() {
    exercise(
        "## Exercise 2\n\nA frame bends.\n\na) Find the shear.\nb) Compute the rotation.\n\n## Solution\n\n### Question 2 (b)\n\n0.03 rad\n\n### Question 2 (a)\n\n17 kN",
        &[
            ("2 a", "Find the shear.", "17 kN"),
            ("2 b", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn worked_steps() {
    exercise(
        "## Questions\n\n1. Find the shear.\n2. Compute the rotation.\n\n## Solution\n\n### Step 1\n\nDraw supports.\n\n### Step 2\n\nBalance.\n\n### Step 3\n\nTogether these give the results.",
        &[
            ("1", "Find the shear.", "Together these"),
            ("2", "Compute the rotation.", "Together these"),
        ],
    );
}

#[test]
fn one_solution() {
    exercise(
        "## Question 1\n\nFind the shear.\n\n## Question 2\n\nCompute the rotation.\n\n## Solution\n\nThe two answers follow by symmetry.",
        &[
            ("1", "Find the shear.", "by symmetry"),
            ("2", "Compute the rotation.", "by symmetry"),
        ],
    );
}

#[test]
fn two_exercises() {
    exercise(
        "## Exercise 1\n\nFind the shear.\n\n### Solution\n\n17 kN\n\n## Exercise 2\n\nCompute the rotation.\n\n### Solution\n\n0.03 rad",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn french() {
    exercise(
        "## Questions\n\n1. Calculer la flèche.\n2. Déterminer le débit.\n\n## Réponses\n\n### 1. Flèche\n\n8 mm\n\n### 2. Débit\n\n6 m³/s",
        &[
            ("1", "Calculer la flèche.", "8 mm"),
            ("2", "Déterminer le débit.", "6 m³/s"),
        ],
    );
}

#[test]
fn answers_inline() {
    exercise(
        "## Questions\n\n1. Find the shear. Answer: 17 kN\n2. Compute the rotation. Answer: 0.03 rad\n",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn answers_below() {
    exercise(
        "## Questions\n\n1. Find the shear.\n\n   **Answer:** 17 kN\n\n2. Compute the rotation.\n\n   **Answer:** 0.03 rad\n",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn missing_number() {
    exercise(
        "## Question 1\n\nFind the shear.\n\n## Question 2\n\nCompute the rotation.\n\n## Solutions\n\n### Question 2\n\n0.03 rad\n",
        &[
            ("1", "Find the shear.", ""),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn missing_middle() {
    exercise(
        "## Questions\n\n1. Find the shear.\n3. Compute the rotation.\n\n## Solutions\n\n### Question 3\n\n0.03 rad\n\n### Question 1\n\n17 kN",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("3", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn different_answers() {
    exercise(
        "## Question 1\n\nFind the shear.\n\n### Solution\n\n17 kN\n\n## Question 2\n\nCompute the rotation.\n\n### Solution\n\n0.03 rad",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn without_gap() {
    exercise(
        "## Questions\n\n1. Find the shear.\n> [!solution] Answer\n> 17 kN\n\n2. Compute the rotation.\n> [!solution] Answer\n> 0.03 rad",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn french_inline() {
    exercise(
        "## Exercice 1\n\nCalculer la flèche. Réponse : 8 mm\n\n## Exercice 2\n\nDéterminer le débit. Réponse : 6 m³/s",
        &[
            ("1", "Calculer la flèche.", "8 mm"),
            ("2", "Déterminer le débit.", "6 m³/s"),
        ],
    );
}

#[test]
fn missing_list_answer() {
    exercise(
        "## Exercise 7\n\nFind both reactions.\n\n1. Find the shear.\n2. Compute the rotation.\n\n### Solution\n\n#### Question 2\n\n0.03 rad",
        &[
            ("1", "Find the shear.", ""),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn broken_formulas_and_a_last_heading_leave_valid_ranges() {
    for line in ["é²", "Débit → Δt", r"\boxed{é", r"\frac{ξ}{", "α = 1", ""] {
        let note = format!(
            "## Question 2\n\nCalculer la flèche.\n\n### Réponse\n\n$$\n{line}\n$$\n\n### Étape 3"
        );
        let questions = find(&note);
        assert!(!questions.is_empty());
        for q in questions {
            for range in q.answer.iter().chain(&q.shown) {
                assert!(note.get(range.clone()).is_some(), "{range:?}");
            }
        }
    }
}

#[test]
fn same_numbered_steps() {
    exercise(
        "## Questions\n\n1. Find the shear.\n2. Compute the rotation.\n\n## Solution\n\n### 1. Step 1\n\nResolve both forces.\n\n### 2. Step 2\n\nBoth follow from the balance.",
        &[
            ("1", "Find the shear.", "Both follow"),
            ("2", "Compute the rotation.", "Both follow"),
        ],
    );
}

#[test]
fn parts_in_a_list() {
    exercise(
        "## Questions\n\n4a. Find the shear.\n4b. Compute the rotation.\n\n## Solutions\n\n### 4b. Rotation\n\n0.03 rad\n\n### 4a. Shear\n\n17 kN",
        &[
            ("4a", "Find the shear.", "17 kN"),
            ("4b", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn parts_in_bold() {
    exercise(
        "## Questions\n\n**Q4a** Find the shear.\n\n**Q4b** Compute the rotation.\n\n## Solutions\n\n### Q4b\n\n0.03 rad\n\n### Q4a\n\n17 kN",
        &[
            ("4a", "Find the shear.", "17 kN"),
            ("4b", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn heading_parts() {
    exercise(
        "## Question 2 (a)\n\nFind the shear.\n\n## Question 2 (b)\n\nCompute the rotation.\n\n## Solutions\n\n### Question 2 (a)\n\n17 kN\n\n### Question 2 (b)\n\n0.03 rad",
        &[
            ("2 a", "Find the shear.", "17 kN"),
            ("2 b", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn short_headings() {
    exercise(
        "## Q1\n\nFind the shear.\n\n## Q2\n\nCompute the rotation.\n\n## Solutions\n\n### 1. Shear\n\n17 kN\n\n### 2. Rotation\n\n0.03 rad\n",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn solution_boxes() {
    exercise(
        "## Questions\n\n1. Find the shear.\n2. Compute the rotation.\n\n## Solutions\n\n> [!solution] Question 2\n> 0.03 rad\n\n> [!solution] Question 1\n> 17 kN",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn heading_answer() {
    exercise(
        "## Question 1. Find the shear. Answer: 17 kN\n\n## Question 2. Compute the rotation. Answer: 0.03 rad\n",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}

#[test]
fn a_solution_can_start_with_an_instruction() {
    exercise(
        "## Q1\n\nFind the shear.\n\n## Q2\n\nCompute the rotation.\n\n## Solutions\n\n### Q2\n\nFind the slope first. The rotation is 0.03 rad.\n\n### Q1\n\nDraw a section. The shear is 17 kN.",
        &[
            ("1", "Find the shear.", "17 kN"),
            ("2", "Compute the rotation.", "0.03 rad"),
        ],
    );
}
