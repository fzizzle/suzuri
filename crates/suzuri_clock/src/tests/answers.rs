//! Which part of a note answers which of its questions.

use pretty_assertions::assert_eq;

use super::*;

/// The name of each question, what its answer says about it, and whether it is the whole
/// solution. Every line of the answers in these notes names its question, as `<2>`.
fn told(note: &str) -> Vec<(String, String, bool)> {
    find(note)
        .iter()
        .map(|question| {
            let answer: String = question
                .answer
                .iter()
                .filter_map(|range| note.get(range.clone()))
                .collect();
            let mut said: Vec<&str> = answer
                .split('<')
                .skip(1)
                .filter_map(|rest| Some(rest.split_once('>')?.0))
                .collect();
            said.dedup();
            (question.name(), said.join(" "), question.is_whole_solution)
        })
        .collect()
}

#[track_caller]
fn check(note: &str, expected: &[(&str, &str)]) {
    let told = told(note);
    let told: Vec<_> = told
        .iter()
        .map(|(name, said, is_whole)| (name.as_str(), said.as_str(), *is_whole))
        .collect();
    let expected: Vec<_> = expected
        .iter()
        .map(|(name, said)| (*name, *said, false))
        .collect();
    assert_eq!(told, expected, "{note}");
}

/// Each question is there by itself, with all of the solution, and says so.
#[track_caller]
fn check_whole(note: &str, names: &[&str], all: &str) {
    let told = told(note);
    let told: Vec<_> = told
        .iter()
        .map(|(name, said, is_whole)| (name.as_str(), said.as_str(), *is_whole))
        .collect();
    let expected: Vec<_> = names.iter().map(|name| (*name, all, true)).collect();
    assert_eq!(told, expected, "{note}");
}

const PENDULUM: &str = "\
# A pendulum

## Problem statement

A ball hangs on a thread.

1. Find the forces on the ball.
2. Derive the equation of the swing.
3. **a)** Compute the period. **b)** Verify it for a long thread.
4. What happens on the moon?

## Solution

";

#[test]
fn numbered_sections_answer_before_the_steps_inside_them() {
    let note = format!(
        "{PENDULUM}\
### 1. The forces

##### Step 1: Look at the ball

<1>

##### Step 2: Add the weight

<1>

##### Step 3: Add the pull

<1>

### 2. The swing

##### Step 1: Project

<2>

##### Step 4: Divide by 3

<2>

### 3a. The period

##### Step 1: Compare

<3a>

### 3b. A long thread

<3b>

### 4. On the moon

##### Step 1: Take $g / 6$

<4>
"
    );
    check(&note, &[("1", "1"), ("2", "2"), ("3", "3a 3b"), ("4", "4")]);
}

#[test]
fn numbered_steps_inside_a_section_answer_no_question() {
    // The steps have the same kind of name as the sections, and are deeper.
    check(
        &format!(
            "{PENDULUM}\
### 1. The forces

#### 1. Look

<1>

#### 2. Add

<1>

### 2. The swing

#### 1. Project

<2>

#### 3. Divide

<2>

### 3. The period

<3>

### 4. The moon

<4>
"
        ),
        &[("1", "1"), ("2", "2"), ("3", "3"), ("4", "4")],
    );
    // A number in the words of a title names nothing.
    check(
        &format!(
            "{PENDULUM}\
### 4) The moon has 1 sixth

<4>

### 3) Two terms, 2 of them small

<3>

### 2) The swing in 3 lines

<2>

### 1) All 4 forces

<1>
"
        ),
        &[("1", "1"), ("2", "2"), ("3", "3"), ("4", "4")],
    );
}

#[test]
fn questions_of_one_statement_stand_alone_beside_a_numbered_box() {
    let sections = "\
## 1. The flow

**Step 1, look.** <1>

**Step 2, add.** <1>

## 2. The loss

**Step 1, choose.** <2>

**Ans.** <2>

## 3. The pump

**Step 3, compare.** <3>
";
    let expected = [("1", "1"), ("2", "2"), ("3", "3")];
    let questions = "1. Find the flow.\n2. Compute the loss.\n3. *Choisir la pompe.* Compare two.";
    let assumed = "> 1. The pipe is smooth.\n> 2. The water is cold.\n> 3. Nothing leaks.";
    for statement in [
        format!("{questions}\n\n> [!info] Assumptions\n{assumed}"),
        format!("> [!info] Assumptions\n{assumed}\n\n{questions}"),
        questions.to_string(),
        // Without a box around them.
        format!(
            "{questions}\n\nAssumptions:\n\n{}",
            assumed.replace("> ", "")
        ),
    ] {
        check(
            &format!(
                "# A pipe\n\n## Problem statement\n\nWater runs.\n\n{statement}\n\n{sections}"
            ),
            &expected,
        );
    }
}

#[test]
fn the_parts_of_a_question_find_their_sections() {
    let statement =
        "## Exercise 2\n\nA lamp hangs.\n\na) Find the pull.\n\nb) Compute the sag.\n\n";
    let expected = [("2 a", "a"), ("2 b", "b")];
    for names in [
        ["a)", "b)"],
        ["2a.", "2b."],
        ["2(a)", "2(b)"],
        ["Question 2a", "Question 2b"],
    ] {
        let note = format!(
            "{statement}### Solution\n\n#### {} The pull\n\n##### Step b\n\n<a>\n\n#### {} The sag\n\n<b>\n",
            names[0], names[1]
        );
        check(&note, &expected);
    }
    // Under the name of the exercise, whose number is that of a part too.
    check(
        "## Exercise 2\n\nA lamp hangs.\n\n1. Find the pull.\n2. Compute the sag.\n\n\
         ## Solution of exercise 2\n\n### 1. The pull\n\n<1>\n\n### 2. The sag\n\n<2>\n",
        &[("1", "1"), ("2", "2")],
    );
    check(
        "## Problem statement\n\nA lamp hangs.\n\n1a. Find the pull.\n1b. Compute the sag.\n2. Why?\n\n\
         ## Solution\n\n### 1a. The pull\n\n<1a>\n\n### 1b. The sag\n\n<1b>\n\n### 2. Why\n\n<2>\n",
        &[("1a", "1a"), ("1b", "1b"), ("2", "2")],
    );
}

#[test]
fn a_name_that_says_question_answers_it_wherever_it_stands() {
    check(
        &format!(
            "{PENDULUM}\
### Question 1

#### 2. Look

<1>

### Answer to question 2

<2>

### Q3: the period

<3>

### Question 4

<4>
"
        ),
        &[("1", "1"), ("2", "2"), ("3", "3"), ("4", "4")],
    );
}

#[test]
fn questions_in_a_list_find_the_sections_after_it() {
    let list = "## Questions\n\n1. Why does it swing?\n2. How long does it take?\n\n";
    check(
        &format!("{list}## 1. The pull\n\n### Step 2\n\n<1>\n\n## 2. The time\n\n<2>\n"),
        &[("1", "1"), ("2", "2")],
    );
    check(
        &format!(
            "{list}## Solution\n\n### 1. The pull\n\n#### Step 2\n\n<1>\n\n### 2. The time\n\n<2>\n"
        ),
        &[("1", "1"), ("2", "2")],
    );
}

#[test]
fn an_answer_that_no_name_tells_is_the_whole_solution() {
    let whole = |solution: &str, all: &str| {
        check_whole(&format!("{PENDULUM}{solution}"), &["1", "2", "3", "4"], all);
    };
    // Nothing but steps.
    whole(
        "### Step 1: look\n\n<a>\n\n### Step 2: add\n\n<b>\n\n### Step 3: divide\n\n<c>\n",
        "a b c",
    );
    whole("### The forces\n\n<a>\n\n### The swing\n\n<b>\n", "a b");
    // More sections, or fewer, than there are questions.
    whole(
        "### 1. Forces\n\n<a>\n\n### 2. Axes\n\n<b>\n\n### 3. Sums\n\n<c>\n\n### 4. Swing\n\n<d>\n\n\
         ### 5. Moon\n\n<e>\n",
        "a b c d e",
    );
    whole("### 1. Geometry\n\n<a>\n\n### 2. Working\n\n<b>\n", "a b");
    // The same numbers twice.
    whole(
        "### Forces\n\n#### 1. Look\n\n<a>\n\n#### 2. Add\n\n<b>\n\n### Swing\n\n#### 3. Project\n\n<c>\n\n\
         #### 4. Divide\n\n<d>\n",
        "a b c d",
    );
    // As many steps as questions, below some words.
    whole(
        "We go from the forces to the moon.\n\n1. Look <a>\n2. Add <b>\n3. Divide <c>\n4. Compare <d>\n",
        "a b c d",
    );
    // The sections of the note go on counting from the statement.
    check_whole(
        "# A lamp\n\n## 1. Problem statement\n\nA lamp hangs.\n\n1. Find the pull.\n2. Compute the sag.\n\
         3. Verify it.\n\n## 2. Sketch\n\n<a>\n\n## 3. Working\n\n<b>\n",
        &["1", "2", "3"],
        "a b",
    );
}

#[test]
fn a_list_of_answers_right_below_the_solution_is_read_by_its_names() {
    check(
        &format!(
            "{PENDULUM}1. Two. <1>\n2. It turns. <2>\n3. Long. <3>\n\n   Longer. <3>\n4. Slow. <4>\n\nVery. <4>\n"
        ),
        &[("1", "1"), ("2", "2"), ("3", "3"), ("4", "4")],
    );
}

/// The words at the foot, while the answers are read.
#[gpui::test]
async fn the_foot_says_that_it_is_the_whole_solution(cx: &mut TestAppContext) {
    let unsure = format!("{PENDULUM}### The forces\n\nThe pull.\n\n### The swing\n\nThe turn.\n");
    let sure = "## Problem statement\n\n1. Find the pull.\n2. Find the turn.\n\n## Solution\n\n\
                ### 1. Forces\n\nThe pull.\n\n### 2. Swing\n\nThe turn.\n";
    let long = format!("{unsure}{}", "One more line of working.\n\n".repeat(36));
    let files = [
        ("unsure.md", unsure.as_str()),
        ("sure.md", sure),
        ("long.md", long.as_str()),
    ];
    let (desk, cx) = Desk::new(&files, cx).await;
    for (name, questions, is_whole) in [("unsure.md", 4, true), ("sure.md", 2, false)] {
        let note = desk.read(name, cx).await;
        begin(cx);
        assert!(!is_drawn(WHOLE, cx), "{name}");
        for _ in 0..=questions {
            assert!(!page(&note, cx).contains("The turn."));
            tap("space", cx);
        }
        for _ in 0..questions {
            assert_eq!(is_drawn(WHOLE, cx), is_whole, "{name}");
            assert_eq!(
                page(&note, cx).contains("The pull.") && page(&note, cx).contains("The turn."),
                is_whole
            );
            // Marking it does not take the words away.
            tap("tab", cx);
            assert_eq!(is_drawn(WHOLE, cx), is_whole, "{name}");
            tap("space", cx);
        }
        assert!(!takes_exam(&note, cx));
    }

    desk.read("long.md", cx).await;
    begin(cx);
    for _ in 0..=4 {
        tap("space", cx);
    }
    cx.simulate_resize(size(px(700.), px(600.)));
    wait(Duration::from_secs(1), cx);
    let more = cx.debug_bounds(MORE).expect("more of the solution");
    let notice = cx.debug_bounds(WHOLE).expect("the whole solution");
    let close = cx.debug_bounds("exam-close").expect("Escape closes");
    assert!(
        more.right() <= notice.left()
            && notice.right() <= px(700. - 24.)
            && notice.size.height > close.size.height,
        "{more:?}, {notice:?}, {close:?}"
    );
}

#[test]
fn each_exercise_keeps_to_its_own_solution() {
    let exercise = |number: u32| {
        format!(
            "## Exercise {number}\n\nA lamp hangs.\n\n1. Find the pull.\n2. Compute the sag.\n\n"
        )
    };
    let answers = |number: u32| {
        format!("#### 1. The pull\n\n<{number}.1>\n\n#### 2. The sag\n\n<{number}.2>\n\n")
    };
    let expected = [
        ("1.1", "1.1"),
        ("1.2", "1.2"),
        ("2.1", "2.1"),
        ("2.2", "2.2"),
    ];
    // Right below each of them.
    check(
        &format!(
            "{}### Solution\n\n{}{}### Solution\n\n{}",
            exercise(1),
            answers(1),
            exercise(2),
            answers(2)
        ),
        &expected,
    );
    // All at the end, in either order.
    for [first, second] in [[1, 2], [2, 1]] {
        check(
            &format!(
                "{}{}## Solutions\n\n### Exercise {first}\n\n{}### Exercise {second}\n\n{}",
                exercise(1),
                exercise(2),
                answers(first),
                answers(second)
            ),
            &expected,
        );
    }
}

#[test]
fn the_numbered_work_on_the_last_question_answers_no_other() {
    let note = "## Question 1\n\nFind the pull.\n\n### Solution\n\n<1>\n\n\
                ## Question 2\n\nCompute the sag.\n\n### Solution\n\n\
                #### 1. Look\n\n<2>\n\n#### 2. Add\n\n<2>\n";
    check(note, &[("1", "1"), ("2", "2")]);
    // Nor when the first has no answer.
    check(
        &note.replace("### Solution\n\n<1>\n\n", ""),
        &[("1", ""), ("2", "2")],
    );
}

#[test]
fn questions_that_one_solution_answers_without_names_say_so() {
    let questions = "## Question 1\n\nFind the pull.\n\n## Question 2\n\nCompute the sag.\n\n";
    check_whole(
        &format!("{questions}## Solution\n\nThe pull. <a>\n\nThe sag. <b>\n"),
        &["1", "2"],
        "a b",
    );
    check(
        &format!("{questions}## Solution\n\n### Question 1\n\n<1>\n\n### Question 2\n\n<2>\n"),
        &[("1", "1"), ("2", "2")],
    );
}
