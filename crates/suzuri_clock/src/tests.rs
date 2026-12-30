use std::{cell::Cell, ops::Range, path::Path, rc::Rc, sync::Arc, time::Duration};

use editor::Editor;
use fs::{FakeFs, Fs as _};
use gpui::{
    BorrowAppContext as _, Entity, KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext,
    VisualTestContext, point, px, size,
};
use language::{Language, LanguageConfig};
use markdown_live_preview::{
    covered_from, folded_on_page,
    reading::{ToggleReadingMode, is_reading},
};
use pretty_assertions::assert_eq;
use project::Project;
use settings::SettingsStore;
use util::path;
use workspace::{MultiWorkspace, Workspace};

use crate::{
    AnExam, SetClock,
    exam::{ABOVE, DIFFERED, FOOT, HOLD, LINE, MORE, WHOLE, is_under_way},
    paint::{THREAD, WORDS, even_lines},
    prompt::PROMPT,
    questions::{ExamQuestion, find},
    time::{Length, left_in_words, next_in_words, read_length},
};

mod answers;
mod exercises;
mod marks;

/// Every answer in these notes says "namely", and nothing else does.
const HEADINGS: &str = "\
# A copper rod

It is long and thin.

## Question 1

State the equation of heat along the rod.

### Step 1: Balance a slice

It is namely the flow in, less the flow out.

### Step 2: Let it shrink

The rest is namely a derivative.

## Question 2

Compute the diffusivity from the table.

| Property | Value |
| --- | --- |
| Conductivity | 390 |

### Answer

It is namely large.
";

const LIST: &str = "\
# A thrown ball

## Exercise 4

A ball leaves the ground at an angle.

1. Find how long it flies.
2. Compute how far it comes.
3. Which angle brings it furthest?

| Property | Value |
| --- | --- |
| Speed | 12 |

## Solution

### 1. The flight

It is namely over at the second zero.

### 2. The range

It is namely the speed times the flight.

### 3. The angle

It is namely half of a right one.
";

const BOLD: &str = "\
# A filter

**Question 1 (2 pts).** Write its transfer function.

**Answer.** It is namely a divider.

**Question 2 (6 points).** Two parts are in the box.

a) Determine the corner.

b) What is the phase there?

**Answer.**

a) It is namely at 482 Hz.

b) It is namely a quarter of a half turn.
";

const CALLOUTS: &str = "\
# A bench with a lens

> [!question] Question 1
> Find where the image is.
>
> > [!answer]-
> > It is namely behind the lens.

> [!question] Question 2
> Is the image upright?

> [!solution]
> It is namely not.
";

const ORDINARY: &str = "\
# Setting up the bench

## Before the start

Clean the bench, and find the tools. Is the lamp warm?

1. Check the stamp on the gauge.
2. Use the flat side of the stop.
3. Find the logbook and write the temperature in it.

## Why it works

**The lamp.** It gives the same light all day. The solution is unique.
";

/// Noon in the middle of 2030, so that no time zone puts an hour into another day.
const NOON: u64 = 1_907_928_000;
const MINUTE: u64 = 60;
const DAY: u64 = 24 * 60 * MINUTE;

// --- Reading a note ---

struct Asked {
    name: String,
    shown: String,
    answer: String,
    weight: f32,
}

fn asked(note: &str) -> Vec<Asked> {
    let text = |ranges: &[Range<usize>]| {
        let parts: Vec<&str> = ranges.iter().map(|range| &note[range.clone()]).collect();
        parts.join("\n")
    };
    find(note)
        .iter()
        .map(|question: &ExamQuestion| Asked {
            name: question.name(),
            shown: text(&question.shown),
            answer: text(&question.answer),
            weight: question.weight,
        })
        .collect()
}

#[test]
fn test_questions_in_four_ways_of_writing() {
    let check = |note: &str, expected: &[(&str, &str, &str, f32)]| {
        let asked = asked(note);
        let names: Vec<&str> = asked.iter().map(|asked| asked.name.as_str()).collect();
        let expected_names: Vec<&str> = expected.iter().map(|(name, ..)| *name).collect();
        assert_eq!(names, expected_names);
        for (asked, (_, asks, answers, weight)) in asked.iter().zip(expected) {
            assert!(asked.shown.contains(asks), "{}", asked.shown);
            assert!(!asked.shown.contains("namely"), "{}", asked.shown);
            assert!(asked.answer.contains(answers), "{}", asked.answer);
            assert_eq!(asked.weight, *weight);
        }
        // Each answer is there once, and none is left out.
        let answers: String = asked.into_iter().map(|asked| asked.answer).collect();
        assert_eq!(
            answers.matches("namely").count(),
            note.matches("namely").count()
        );
    };
    check(
        HEADINGS,
        &[
            ("1", "State the equation", "Balance a slice", 2.),
            ("2", "| Conductivity | 390 |", "large", 1.),
        ],
    );
    check(
        LIST,
        &[
            ("1", "how long", "second zero", 1.),
            ("2", "how far", "the flight", 1.),
            ("3", "Which angle", "right one", 1.),
        ],
    );
    check(
        BOLD,
        &[
            ("1", "transfer function", "divider", 2.),
            ("2 a", "the corner", "482", 3.),
            ("2 b", "the phase", "quarter", 3.),
        ],
    );
    check(
        CALLOUTS,
        &[
            ("1", "where the image is", "behind", 1.),
            ("2", "upright", "not", 1.),
        ],
    );
}

#[test]
fn test_what_is_given_for_a_list_shows_with_each_question_of_it() {
    for asked in asked(LIST) {
        assert!(asked.shown.contains("leaves the ground"));
        assert!(asked.shown.contains("| Speed | 12 |"));
        assert_eq!(
            asked.shown.matches("\n1. ").count()
                + asked.shown.matches("\n2. ").count()
                + asked.shown.matches("\n3. ").count(),
            1
        );
    }
}

#[test]
fn test_an_ordinary_note_has_no_questions() {
    assert!(find(ORDINARY).is_empty());
    assert!(find("").is_empty());
}

// --- Time ---

#[test]
fn test_lengths_of_time() {
    for (text, minutes) in [
        ("one hour", 60),
        ("an exam, one hour", 60),
        ("une heure", 60),
        ("45 min", 45),
        ("45'", 45),
        ("90", 90),
        ("1h30", 90),
        ("1 h 30", 90),
        ("1:30", 90),
        ("1,5 h", 90),
        ("an hour and a half", 90),
        ("une heure et demie", 90),
        ("une heure moins le quart", 45),
        ("three quarters of an hour", 45),
        ("half an hour", 30),
        ("1 1/2 hours", 90),
        ("1½ h", 90),
        ("quatre-vingt-dix minutes", 90),
        ("forty-five", 45),
        ("two hours less ten", 110),
    ] {
        assert_eq!(read_length(text), Length::Minutes(minutes), "{text}");
    }
    for text in ["2 min", "6 hours", "four minutes"] {
        assert_eq!(read_length(text), Length::TooShortOrLong, "{text}");
    }
    for text in [
        "",
        "an exam",
        "0 min",
        "1:",
        "1:75",
        "-30 min",
        "30-45 min",
        "a tenth of an hour",
    ] {
        assert_eq!(read_length(text), Length::Unclear, "{text}");
    }
}

#[test]
fn test_what_is_left_in_words() {
    let said = |minutes: f32, length: u64| {
        let left = Duration::from_secs_f32(minutes * 60.);
        left_in_words(left, Duration::from_secs(length * MINUTE))
    };
    assert_eq!(said(0., 60), "no time is left");
    assert_eq!(said(0.4, 60), "less than a minute is left");
    assert_eq!(said(1., 60), "one minute is left");
    assert_eq!(said(7.4, 60), "seven minutes are left");
    assert_eq!(said(12., 60), "twelve minutes are left");
    assert_eq!(said(13., 60), "about fifteen minutes are left");
    assert_eq!(said(33., 60), "about thirty-five minutes are left");
    assert_eq!(said(59., 60), "about an hour is left");
    assert_eq!(said(76., 90), "about an hour and a quarter is left");
    // Never more than there were.
    assert_eq!(said(43., 43), "about forty-three minutes are left");

    assert_eq!(next_in_words(30), "The next half hour is an exam.");
    assert_eq!(next_in_words(60), "The next hour is an exam.");
    assert_eq!(
        next_in_words(100),
        "The next hour and forty minutes are an exam."
    );
}

#[test]
fn test_the_words_beside_the_flame_break_evenly() {
    assert_eq!(
        even_lines("about twenty minutes are left", 18),
        ["about twenty", "minutes are left"]
    );
    assert_eq!(even_lines("one minute is left", 18), ["one minute is left"]);
}

/// Below "Question 1": the answer stands between `‹` and `›`, and all the rest is to show.
const WORDINGS: &[&str] = &[
    // Right behind the question.
    "What is the pressure? ‹It is 3 bar.›",
    "What is the pressure?\n‹It is 3 bar.›",
    "What is the pressure? ‹3 bar.›",
    "What is the pressure?\n‹3 bar›",
    "What is the pressure\n‹It is 3 bar›",
    "Compute the pressure\n\n‹It is 3 bar›",
    "Compute the pressure.\n\n‹The pump gives 3 bar.›",
    "**What is the pressure?** ‹It is 3 bar.›",
    "Why does it float?\n\n‹Because it is light.›",
    "Is it stable? ‹Yes, for the weight is low.›",
    "What holds it? ‹The bolt.›\n\n‹It is of steel.›",
    "What is the slope? ‹$p = 3$.›",
    "Find the slope.\n\n‹$$p = 3$$›",
    "Find the slope\n\n‹$$p = 2 \\cdot 3 = 6$$›",
    "Find the slope:\n\n‹$$p = 3\\,\\text{m}$$›",
    // Marked, in many ways.
    "What is the pressure? ‹Answer: 3 bar.›",
    "What is the pressure? ‹*Answer:* 3 bar.›",
    "What is the pressure? ‹**Answer:** 3 bar.›",
    "What is the pressure? ‹(answer: 3 bar)›",
    "What is the pressure? ‹Solution: take the sum. Use $a = 2$.›",
    "What is the pressure? ‹Ans: 3 bar›",
    "Find the pressure.\n‹Result: 3 bar›",
    "Find the pressure. The pipe is long.\n\n‹Answer: 3 bar.›\n\n‹Use the table.›",
    "Quelle est la pression ? ‹Réponse : 3 bar.›",
    "Quelle est la pression ? ‹*Réponse :* 3 bar.›",
    "Calculer la pression.\n\n‹Solution : on prend la somme.›",
    "Calculer la pression.\n‹Corrigé : 3 bar.›",
    // French.
    "Quelle est la pression ? ‹Elle vaut 3 bar.›",
    "Quelle est la pression ?\n‹C'est 3 bar.›",
    "Pourquoi flotte-t-il ? ‹Parce qu'il est léger.›",
    "Calculer la force.\n\n‹On obtient 3 N.›",
    "Déterminer la force $F$. Données : $E = 210$ GPa, $L = 2$ m.\n\n‹On trouve $F = 3$ N.›",
    "Calculer la force $F$ avec $E = 210$ GPa.\n\n‹$F = 3$ N.›",
    "Calculer la force.\n\nOn donne $E = 210$ GPa.\n\n‹Donc 3 N.›",
    "Calculer la force. On néglige le poids.\n\n‹La somme donne 3 N.›",
    "Montrer que $F = 3$ N.\n\n‹On prend la somme.›",
    "Tracer la courbe. Préciser les axes. ‹Une droite.›",
    // What is given goes on showing.
    "Compute the force with $E = 210$ GPa.\n\n‹The sum gives 3 N.›",
    "Compute the force\nwith $E = 210$ GPa. ‹It is 3 N.›",
    "What is the force? with $E = 210$ GPa ‹\n\nIt is 3 N.›",
    "Compute the force, where $L$ is the length of the bar.\n\n‹It is 3 N.›",
    "Compute the force.\n\nwhere $L$ is the length of the bar.\n\n‹It is 3 N.›",
    "Compute the force $F$.\n\n$E = 210$ GPa, $L = 2$ m.\n\n‹$F = 3$ N.›",
    "Compute the force $F$.\n\n- $E = 210$ GPa\n- $L = 2$ m\n\n‹$F = 3$ N.›",
    "Compute the force.\n\n- length: 2 m\n- width: 3 cm\n\n‹It is 3 N.›",
    "Compute the force.\n\nGiven:\n\n- length: 2 m\n- width: 3 cm\n\n‹It is 3 N.›",
    "Compute the force.\n\n**Given.** The bar is 2 m long.\n\n‹It is 3 N.›",
    "Compute the force.\n\nData: the bar is 2 m long. The rod is 3 m long.\n\n‹It is 3 N.›",
    "Compute the force.\n\n| Part | Length |\n| --- | --- |\n| bar | 2 m |\n\n‹It is 3 N.›",
    "Compute the force with the values\n\n$$E = 210\\,\\text{GPa}$$\n\n‹It is 3 N.›",
    "Compute the force of this bar.\n\n![[bar.png]]\n\n‹It is 3 N.›",
    "Compute the force.\n\n> [!hint]\n> Take the sum.\n\n‹It is 3 N.›",
    // What the note keeps folded does not, but only a hint or an answer is kept.
    "Compute the force.\n\n‹> [!hint|wide]-\n> Take the sum.\n\nIt is 3 N.›",
    "Compute the force.\n\n‹> [!tip]- Hint\n> Take the sum.\n\nIt is 3 N.›",
    "Compute the force.\n\n‹> [!tip]- Hint\n> Take the sum.›\n\nTake $g = 9.81$.\n\n‹It is 3 N.›",
    "Compute the force.\n\n> [!note]-\n> Take $g = 9.81$.\n\n‹It is 3 N.›",
    "Compute the force.\n\n> [!note]- Units\n> Take metres.\n\n‹> [!answer]-\n> It is 3 N.›",
    "Compute the force.\n\n‹> [!tip]- What holds it?\n> The bolt.\n\n> [!answer]-\n> It is 3 N.›",
    "Compute the force.\n\n> [!info] Data\n> The bar is 2 m long.\n\n‹It is 3 N.›",
    "Compute the force. Take $g = 9.81$ and neglect the weight of the rod.\n\n‹It is 3 N.›",
    "Compute the force.\n\nTake $g = 9.81$.\n\n‹It is 3 N.›",
    "Compute the force. Use the balance of forces.\n\n‹The sum gives 3 N.›",
    "Compute the force. Assume that the rod is rigid. ‹It is 3 N.›",
    "Compute the force (2 points). ‹It is 3 N.›",
    "Compute the force. (2 points)\n\n‹It is 3 N.›",
    "Compute the force. (See figure 2.) ‹It is 3 N.›",
    "Compute the force, see Fig. 2. Round to 2 digits. ‹It is 3 N.›",
    // Several sentences and several questions.
    "A bar is 2 m long. It is made of steel. What is its weight? ‹It is 3 N.›",
    "A bar is 2 m long.\n\nIt is made of steel.\n\nWhat is its weight?\n\n‹It is 3 N.›",
    "What is the weight? Explain why. ‹It is 3 N.›",
    "Find the weight. Then find the force. Justify.\n\n‹The sum says it.›",
    "Find the weight.\n\nDeduce the force.\n\n‹The sum gives 3 N.›",
    "What is the weight? ‹It is 3 N.› What is the force? ‹It is 4 N.›",
    "What is the weight?\n\n‹It is 3 N.›\n\nWhat is the force?\n\n‹It is 4 N.›",
    "What is the weight?\n\n‹It is 3 N. Is 3 N too much? No.›",
    // A formula that is a part of the question.
    "Show that\n\n$$a = b + c$$\n\nholds for all bars.\n\n‹Take the sum.›",
    "Solve the equation:\n\n$$x^2 = 4$$\n\n‹The roots are 2 and -2.›",
    "Compute the integral\n\n$$I = \\int_0^1 x\\,dx$$\n\n‹$$I = 1/2$$›",
    "Find:\n\n- the force\n- the moment\n\n‹The sum gives both.›",
    // Work that sounds like a request or like something given.
    "Compute the force.\n\n‹Take the sum along the bar: it is 3 N.›",
    "Compute the force.\n\n‹Use the balance, which gives 3 N.›",
    "Compute the force.\n\n‹Assume it is at rest, so it is 3 N.›",
    "Compute the force.\n\n‹Using the balance, $F = 3$ N.›",
    "Compute $u$ and $v$ for $x = 2$.\n\n‹- $u = 1$\n- $v = 3$›",
    "What is the pressure at the inlet and at the outlet?\n\n‹- inlet: 3 bar\n- outlet: 2 bar›",
    "Compute the force.\n\n‹> [!note] Result\n> It is 3 N.›",
    "Compute the force.\n\n‹> [!example] In short\n> The sum gives 3 N.›",
    "Sketch the moment along the bar.\n\n‹![[moment.svg]]›",
    "Write a program that adds.\n\n‹```\na + b\n```›",
    "What does the program print?\n\n```\n1 + 2\n```\n\n‹It prints 3.›",
    // Others, which the rule was not made for.
    "How long does the pump run? ‹About 3 hours.›",
    "How long does the pump run?\n\n‹From noon to three.›",
    "Which gas is it? ‹Helium.›\n\n‹The others are too heavy.›",
    "Name two gases.\n\n‹- helium\n- argon›",
    "Name two gases.\n\n‹1. Helium\n2. Argon›",
    "Give the three laws.\n\n‹**First law.** A body stays at rest.›\n\n‹**Second law.** $F = m a$.›",
    "Define the stress. ‹The stress is a force on an area.›",
    "Define the stress.\n\n‹Force on an area: $\\sigma = F / A$.›",
    "State the law of the spring.\n\n‹$$F = k x$$›\n\n‹where $k$ is the stiffness.›",
    "Derive the law.\n\n‹We begin with the balance.›\n\n‹$$F = k x$$›",
    "What is $2 + 2$? ‹$4$›",
    "What is $x$ in $x + 2 = 4$? ‹$x = 2$›",
    "Find $x$:\n\n$$x + 2 = 4$$\n\n‹$$x = 2$$›",
    "Find $x$ when $x + 2 = 4$.\n\n‹Subtract 2 from both sides.›",
    "Evaluate $f(2)$, where $f(x) = x^2$.\n\n‹$f(2) = 4$›",
    "Compute the drag of the car.\n‹The car moves at 3 m/s.›\n\nHow long does it take?\n\n‹It takes an hour.›",
    "A pump runs at 3 bar. How much power does it need if the flow is 2 l/s? ‹600 W.›",
    "The pump runs. Its flow is 2 l/s.\n\nCompute:\n\n1. the power,\n2. the speed.\n\n‹The power is 600 W.›",
    "Compute the power of the pump (efficiency 80 %).\n\n‹$P = 3$ W›",
    "Is the claim true or false: heat flows up?\n\n‹False.›",
    "Vrai ou faux ? ‹Faux.›",
    "True or false? The bar bends.\n\n‹False, it does not.›",
    "Quel est le débit ? On prendra $g = 9.81$. ‹Le débit est de 2 l/s.›",
    "Quel est le débit ?\n\nHypothèses :\n\n- écoulement permanent\n- fluide parfait\n\n‹On applique Bernoulli.›",
    "Déterminer le débit, sachant que $p = 3$ bar.\n\n‹Le débit vaut 2 l/s.›",
    "Déterminer le débit. Prendre $g = 9.81$.\n\n‹Il vient $q = 2$.›",
    "Donner la définition du débit.\n\n‹C’est un volume par seconde.›",
    "Que vaut le débit ? ‹Il vaut 2 l/s.›",
    "Démontrer que le débit est constant.\n\n‹**Démonstration.** On prend un volume.›",
    "Calculez la vitesse. Indication : utiliser la continuité.\n\n‹La vitesse est de 2 m/s.›",
    "En déduire la vitesse.\n\n‹$v = 2$ m/s›",
    "On demande la vitesse.\n\n‹Elle est de 2 m/s.›",
    "Compute the speed; give it in m/s.\n\n‹2 m/s›",
    "Explain, in your own words, why it floats.\n\n‹Its weight is low.›",
    "Explain why it floats ‹– because it is light.›",
    "What is the speed? ‹→ 2 m/s›",
    "What is the speed?\n‹= 2 m/s›",
    "What is the speed?  \n‹Two metres each second›",
    "Compute the speed. ‹The speed is $v = 2$ m/s.›\n\n‹Check: $2 \\cdot 3 = 6$.›",
    "Compute the speed.\n\n‹**Step 1.** Take the length.›\n\n‹**Step 2.** Divide by the time.›",
    "Compute the speed.\n\nLet $v$ be the speed. ‹Then $v = 2$ m/s.›",
    "Compute the speed.\n\n‹> The bar is slow.\n\nIt is 2 m/s.›",
    "Read the text:\n\n> The bar is 2 m long.\n\nHow long is it? ‹Two metres.›",
    "Compute the speed of the bar in the figure.\n\n![A bar](bar.png)\n\n‹![The answer](answer.png)›",
];

#[test]
fn test_what_follows_a_question_shows_unless_it_answers() {
    // Quote marks say nothing here.
    let squeeze = |text: &str| {
        let words = text.split([' ', '\n', '>']).filter(|word| !word.is_empty());
        words.collect::<Vec<_>>().join(" ")
    };
    let moved_in = |text: &str, by: &str| text.replace('\n', &format!("\n{by}"));
    let mut wrong = Vec::new();
    for (title, by, end) in [
        ("## Question 1\n\n", "", ""),
        ("**Question 1.** ", "", ""),
        ("> [!question] Question 1\n> ", "> ", ""),
        ("> [!question]- Question 1, with a hint\n> ", "> ", ""),
        ("## Questions\n\n1. ", "   ", "\n2. Why does the wind blow?"),
    ] {
        for wording in WORDINGS {
            let text = moved_in(&wording.replace(['‹', '›'], ""), by);
            let note = format!("{title}{text}{end}\n");
            let (first, rest) = wording.split_once('‹').unwrap_or((wording, ""));
            let after = rest.split('‹').map(|part| {
                let (_, after) = part.split_once('›').unwrap_or_default();
                after
            });
            let to_show = [first].into_iter().chain(after).collect::<Vec<_>>();
            let asked = asked(&note);
            let shown = asked.first().map_or("", |asked| asked.shown.as_str());
            let title = title.trim_start_matches("## Questions");
            let expected = squeeze(&format!("{title}{}", to_show.join("\n")));
            if squeeze(shown) != expected {
                wrong.push(format!("{note:?}\n   shows {shown:?}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} are wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn test_parts_that_are_answered_where_they_are_asked() {
    let check = |note: &str, expected: &[(&str, &str, &str)]| {
        let asked = asked(note);
        let read: Vec<_> = asked
            .iter()
            .map(|it| (it.name.as_str(), it.shown.as_str(), it.answer.as_str()))
            .collect();
        assert_eq!(read, expected);
    };
    check(
        "## Question 1\n\nStudy the pump.\n\na) What is the pressure?\n   It is 3 bar.\n\
         b) Find the flow.\n\n   It is 2 litres.\n",
        &[
            (
                "1 a",
                "## Question 1\n\nStudy the pump.\na) What is the pressure?",
                "   It is 3 bar.",
            ),
            (
                "1 b",
                "## Question 1\n\nStudy the pump.\nb) Find the flow.",
                "   It is 2 litres.",
            ),
        ],
    );
    // The steps of the work have numbers too.
    check(
        "## Question 1\n\nCompute the stress.\n\n1. The area is 3.\n2. Divide the force: 2.\n",
        &[(
            "1",
            "## Question 1\n\nCompute the stress.",
            "1. The area is 3.\n2. Divide the force: 2.",
        )],
    );
    check(
        "> [!question] Question 1\n> What is the pressure? It is 3 bar.\n",
        &[(
            "1",
            "> [!question] Question 1\n> What is the pressure?",
            "It is 3 bar.",
        )],
    );
}

// --- An exam ---

struct Desk {
    workspace: Entity<Workspace>,
}

impl Desk {
    async fn new<'a>(
        notes: &[(&str, &str)],
        cx: &'a mut TestAppContext,
    ) -> (Self, &'a mut VisualTestContext) {
        cx.update(|cx| {
            zlog::init_test();
            let settings = SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            markdown_live_preview::init(cx);
            command_palette_hooks::init(cx);
            suzuri_stand::init(cx);
            suzuri_line::init(cx);
            crate::init(cx);
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(
                settings::DEFAULT_KEYMAP_PATH,
                cx,
            );
            cx.bind_keys(keys.expect("the shipped keys are read"));
        });
        let file_system = FakeFs::new(cx.executor());
        file_system
            .create_dir(path!("/notes").as_ref())
            .await
            .expect("a folder");
        for (name, text) in notes {
            let path = Path::new(path!("/notes")).join(name);
            file_system
                .insert_file(path, text.as_bytes().to_vec())
                .await;
        }
        Self::window(file_system, cx).await
    }

    async fn window(
        file_system: Arc<dyn fs::Fs>,
        cx: &mut TestAppContext,
    ) -> (Self, &mut VisualTestContext) {
        let project = Project::test(file_system, [path!("/notes").as_ref()], cx).await;
        project.read_with(cx, |project, _| {
            let formulas = LanguageConfig {
                name: "Markdown-Inline".into(),
                hidden: true,
                ..LanguageConfig::default()
            };
            let grammar = tree_sitter_md::INLINE_LANGUAGE.into();
            let languages = project.languages();
            languages.add(language::markdown_lang());
            languages.add(Arc::new(Language::new(formulas, Some(grammar))));
        });
        let (root, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        cx.simulate_resize(size(px(1200.), px(600.)));
        let workspace = root.read_with(cx, |root, _| root.workspace().clone());
        set_clock(0, cx);
        (Self { workspace }, cx)
    }

    /// Opens a note as it was left, or for the first time to be written.
    async fn open(&self, name: &str, cx: &mut VisualTestContext) -> Entity<Editor> {
        let path = Path::new(path!("/notes")).join(name);
        let item = self
            .workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(path, workspace::OpenOptions::default(), window, cx)
            })
            .await
            .expect("the note opens");
        draw(cx);
        draw(cx);
        item.downcast::<Editor>().expect("in an editor")
    }

    async fn read(&self, name: &str, cx: &mut VisualTestContext) -> Entity<Editor> {
        let note = self.open(name, cx).await;
        if !note.read_with(cx, |note, _| is_reading(note)) {
            cx.dispatch_action(ToggleReadingMode);
            // It holds on to its place for some pictures.
            for _ in 0..6 {
                draw(cx);
            }
        }
        note
    }

    fn close(&self, note: Entity<Editor>, cx: &mut VisualTestContext) {
        drop(note);
        cx.dispatch_action(workspace::CloseActiveItem::default());
        draw(cx);
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.simulate_next_frame(cx);
    });
    cx.run_until_parked();
}

/// Sets the time of day alone, as the sleep of the computer does.
fn set_clock(seconds: u64, cx: &mut VisualTestContext) {
    let now = std::time::UNIX_EPOCH + Duration::from_secs(NOON + seconds);
    cx.update(|_, cx| cx.set_global(SetClock(now)));
}

fn wait(time: Duration, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(time);
    draw(cx);
}

fn key_down(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_event(KeyDownEvent {
        keystroke: Keystroke::parse(key).expect("a key"),
        is_held: false,
        prefer_character_input: false,
    });
    draw(cx);
}

fn key_up(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).expect("a key"),
    });
    draw(cx);
}

fn tap(key: &'static str, cx: &mut VisualTestContext) {
    key_down(key, cx);
    key_up(key, cx);
}

/// Begins an exam of the length that is proposed.
fn begin(cx: &mut VisualTestContext) {
    cx.dispatch_action(AnExam);
    draw(cx);
    assert!(cx.debug_bounds(PROMPT).is_some());
    tap("enter", cx);
    assert!(cx.debug_bounds(PROMPT).is_none());
}

fn is_drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn page(note: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    note.update(cx, |note, cx| note.display_text(cx))
}

fn takes_exam(note: &Entity<Editor>, cx: &mut VisualTestContext) -> bool {
    note.read_with(cx, |note, _| is_under_way(note))
}

/// What the reader has before them: the text, the cursor and the scroll position.
fn view(note: &Entity<Editor>, cx: &mut VisualTestContext) -> (String, String, gpui::Point<f64>) {
    note.update(cx, |note, cx| {
        let cursor = format!("{:?}", note.selections.disjoint_anchors_arc());
        (note.display_text(cx), cursor, note.scroll_position(cx))
    })
}

#[gpui::test]
async fn test_answers_are_covered_at_every_moment(cx: &mut TestAppContext) {
    // With a word of each question that no other has.
    let notes: [(&str, &str, &[&str]); 3] = [
        ("headings.md", HEADINGS, &["State", "Compute"]),
        ("list.md", LIST, &["flies", "comes", "Which"]),
        ("bold.md", BOLD, &["transfer", "corner", "phase"]),
    ];
    let files = notes.map(|(name, text, _)| (name, text));
    let (desk, cx) = Desk::new(&files, cx).await;
    for (name, text, words) in notes {
        set_clock(0, cx);
        let note = desk.read(name, cx).await;
        begin(cx);
        let check = |cx: &mut VisualTestContext| {
            assert!(takes_exam(&note, cx) && is_drawn(THREAD, cx));
            assert!(!page(&note, cx).contains("namely"));
        };
        let on_page =
            |index: usize, cx: &mut VisualTestContext| page(&note, cx).contains(words[index]);
        for index in 0..words.len() {
            check(cx);
            assert!(on_page(index, cx));
            assert!(
                (0..words.len()).all(|other| other == index || !on_page(other, cx)),
                "{index} {}",
                page(&note, cx)
            );
            key_down("space", cx);
            wait(HOLD, cx);
            assert!(is_drawn(WORDS, cx));
            check(cx);
            key_up("space", cx);
            assert!(!is_drawn(WORDS, cx));
            assert!(on_page(index, cx), "holding the key does not go on");
            tap("space", cx);
        }
        // It was the last one, and the first press only says so.
        check(cx);
        tap("up", cx);
        assert!(on_page(words.len() - 2, cx));
        check(cx);
        set_clock(3 * 60 * MINUTE, cx);
        wait(Duration::from_secs(30), cx);
        check(cx);
        assert!(is_drawn(LINE, cx));
        // Only the student brings the answers.
        tap("space", cx);
        assert!(on_page(0, cx) && page(&note, cx).contains("namely"));

        note.read_with(cx, |note, cx| {
            assert_eq!(note.text(cx), text);
            assert!(!note.buffer().read(cx).is_dirty(cx));
        });
        desk.close(note, cx);
    }
}

#[gpui::test]
async fn test_a_note_without_questions_says_so(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", ORDINARY)], cx).await;
    let note = desk.read("note.md", cx).await;
    let before = view(&note, cx);
    cx.dispatch_action(AnExam);
    draw(cx);
    assert!(is_drawn(LINE, cx) && !is_drawn(PROMPT, cx) && !takes_exam(&note, cx));
    assert_eq!(view(&note, cx), before);
    wait(Duration::from_secs(6), cx);
    assert!(!is_drawn(LINE, cx));
}

#[gpui::test]
async fn test_the_time_goes_on_in_sleep_and_over_a_restart(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("space", cx);
    set_clock(10 * MINUTE, cx);
    desk.close(note, cx);

    // Three questions make 45 minutes, of which 5 are left now.
    set_clock(40 * MINUTE, cx);
    let note = desk.open("note.md", cx).await;
    assert!(takes_exam(&note, cx) && is_drawn(THREAD, cx));
    assert!(page(&note, cx).contains("how far"));
    assert!(!page(&note, cx).contains("namely"));
    wait(Duration::from_secs(60), cx);
    assert!(!is_drawn(LINE, cx));

    // It sleeps for a while, and no timer of its own runs in the meantime.
    set_clock(46 * MINUTE, cx);
    wait(Duration::from_secs(30), cx);
    assert!(is_drawn(LINE, cx), "the time is over");
    assert!(page(&note, cx).contains("how far"));
    desk.close(note, cx);

    // Nobody comes back to an exam of another day.
    set_clock(DAY, cx);
    let note = desk.open("note.md", cx).await;
    assert!(!takes_exam(&note, cx));
    assert!(page(&note, cx).contains("It is long") || page(&note, cx).contains("A thrown ball"));
}

#[gpui::test]
async fn test_what_differed_comes_back_the_next_day(cx: &mut TestAppContext) {
    let text = format!("{}\n{LIST}", "A line above.\n\n".repeat(40));
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let is_covered = |note: &Entity<Editor>, cx: &mut VisualTestContext| {
        note.update(cx, |note, cx| covered_from(note, cx).is_some())
    };
    let note = desk.read("note.md", cx).await;
    begin(cx);
    for _ in 0..4 {
        tap("space", cx);
    }
    // Marked and taken back.
    tap("tab", cx);
    assert!(is_drawn(DIFFERED, cx));
    tap("tab", cx);
    wait(Duration::from_secs(1), cx);
    tap("space", cx);
    assert!(page(&note, cx).contains("times the flight"));
    assert!(!is_drawn(DIFFERED, cx));
    tap("tab", cx);
    assert!(is_drawn(DIFFERED, cx));
    tap("space", cx);
    assert!(!is_drawn(DIFFERED, cx));
    tap("escape", cx);
    assert!(!takes_exam(&note, cx));
    desk.close(note, cx);

    set_clock(MINUTE, cx);
    let note = desk.open("note.md", cx).await;
    assert!(!is_covered(&note, cx), "not on the same day");
    desk.close(note, cx);

    set_clock(DAY, cx);
    let note = desk.open("note.md", cx).await;
    assert!(is_covered(&note, cx) && is_drawn(LINE, cx));
    assert!(note.read_with(cx, |note, _| is_reading(note)));
    for _ in 0..6 {
        draw(cx);
    }
    assert!(view(&note, cx).2.y > 20., "at the question");
    let shown = page(&note, cx);
    assert!(
        shown.contains("how far") && !shown.contains("namely"),
        "{shown}"
    );
    tap("escape", cx);
    assert!(!is_covered(&note, cx) && !is_drawn(LINE, cx));
    desk.close(note, cx);

    let note = desk.open("note.md", cx).await;
    assert!(!is_covered(&note, cx), "only once");
}

#[gpui::test]
async fn test_escape_gives_the_page_back(cx: &mut TestAppContext) {
    let text = format!("{}\n{LIST}", "A line above.\n\n".repeat(40));
    let boxed = format!(
        "{}> [!note] Box\n{}\n{LIST}",
        "A line above.\n\n".repeat(8),
        "> Words of the box.\n>\n".repeat(60)
    );
    let (desk, cx) = Desk::new(&[("note.md", &text), ("box.md", &boxed)], cx).await;
    let note = desk.read("note.md", cx).await;
    // The height of a table is a guess until it is first drawn.
    for row in [70., 80., 90., 25.] {
        note.update_in(cx, |note, window, cx| {
            note.set_scroll_position(point(0., row), window, cx);
        });
        draw(cx);
    }
    let before = view(&note, cx);
    assert!(before.2.y > 20.);
    let expired = 3 * 60 * MINUTE;
    // How it got there, and how many presses it takes out of it.
    let stages: [(&[&'static str], u64, usize); 5] = [
        (&[], 0, 2),
        (&["space", "down", "up"], 0, 2),
        (&["space"], expired, 1),
        (&["space", "space", "space", "space"], 0, 1),
        (&["space", "space", "space", "space", "space", "tab"], 0, 1),
    ];
    for (keys, seconds, presses) in stages {
        set_clock(0, cx);
        begin(cx);
        assert_ne!(view(&note, cx), before);
        for key in keys {
            tap(key, cx);
        }
        set_clock(seconds, cx);
        wait(Duration::from_secs(30), cx);
        for press in 1..=presses {
            tap("escape", cx);
            assert_eq!(takes_exam(&note, cx), press < presses);
        }
        let after = view(&note, cx);
        for (after, before) in after.0.lines().zip(before.0.lines()) {
            assert_eq!(format!("{after:?}"), format!("{before:?}"), "{keys:?}");
        }
        assert_eq!(after, before);
        assert!(!is_drawn(THREAD, cx) && !is_drawn(LINE, cx));
    }

    // Out of the line that asks for the length.
    cx.dispatch_action(AnExam);
    draw(cx);
    tap("escape", cx);
    assert!(!is_drawn(PROMPT, cx) && !takes_exam(&note, cx));
    assert_eq!(view(&note, cx), before);

    // Inside a tall box the start of the box belongs above the page.
    let note = desk.read("box.md", cx).await;
    note.update_in(cx, |note, window, cx| {
        note.set_scroll_position(point(0., 30.3), window, cx);
    });
    draw(cx);
    let before = view(&note, cx).2.y;
    assert!((before - 30.3).abs() < 0.01);
    begin(cx);
    assert!(takes_exam(&note, cx));
    tap("escape", cx);
    tap("escape", cx);
    assert!(!takes_exam(&note, cx));
    let after = view(&note, cx).2.y;
    assert!((after - before).abs() < 0.01, "{before} to {after}");
}

/// Words that the reader marked backwards, over several lines, are marked so again after the exam.
#[gpui::test]
async fn test_marked_words_come_back_as_they_were(cx: &mut TestAppContext) {
    let given = "The bench is long, and so is what is given for it.\n\n".repeat(3);
    let text =
        format!("# A bench\n\n## Question 1\n\n{given}How high is it?\n\n**Answer.** It is low.\n");
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.open("note.md", cx).await;
    let from = text.find("so is what").expect("the first line");
    let to = text.find("How high").expect("the question") + "How high".len();
    note.update_in(cx, |note, window, cx| {
        note.change_selections(
            editor::SelectionEffects::no_scroll(),
            window,
            cx,
            |selections| {
                selections.select_ranges([
                    multi_buffer::MultiBufferOffset(to)..multi_buffer::MultiBufferOffset(from)
                ]);
            },
        );
    });
    cx.dispatch_action(ToggleReadingMode);
    for _ in 0..6 {
        draw(cx);
    }
    let before = view(&note, cx).1;
    assert!(before.contains("reversed: true"), "{before}");
    begin(cx);
    for _ in 0..3 {
        if !takes_exam(&note, cx) {
            break;
        }
        tap("escape", cx);
    }
    assert!(!takes_exam(&note, cx));
    wait(Duration::from_secs(1), cx);
    assert_eq!(view(&note, cx).1, before);
}

/// Has the window write, from another note than the one with the exam, and comes back to that.
async fn write_from_another_note(desk: &Desk, cx: &mut VisualTestContext) {
    desk.open("other.md", cx).await;
    cx.dispatch_action(ToggleReadingMode);
    draw(cx);
    desk.open("note.md", cx).await;
}

/// The answers stay covered, whatever the other notes of the window do. The note goes along with
/// them once its exam is over.
#[gpui::test]
async fn test_another_note_does_not_uncover_the_answers(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST), ("other.md", ORDINARY)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("space", cx);
    let shown = page(&note, cx);
    write_from_another_note(&desk, cx).await;
    assert!(note.read_with(cx, |note, _| is_reading(note)));
    assert!(is_drawn(THREAD, cx) && takes_exam(&note, cx));
    assert_eq!(page(&note, cx), shown);

    // Its keys are still the exam's.
    tap("down", cx);
    cx.simulate_input("x");
    draw(cx);
    assert!(!page(&note, cx).contains("namely"));
    note.read_with(cx, |note, cx| assert_eq!(note.text(cx), LIST));

    tap("escape", cx);
    tap("escape", cx);
    assert!(!takes_exam(&note, cx) && !is_drawn(THREAD, cx));
    assert!(!note.read_with(cx, |note, _| is_reading(note)));
    assert!(page(&note, cx).contains("namely"));
}

/// Only Escape ends an exam, and says so before it does. No other key brings the answers.
#[gpui::test]
async fn test_no_other_key_leads_out_of_the_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST), ("other.md", ORDINARY)], cx).await;
    desk.open("other.md", cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("down", cx);
    let shown = page(&note, cx);
    let write = if cfg!(target_os = "macos") {
        "cmd-e"
    } else {
        "ctrl-e"
    };
    for _ in 0..2 {
        cx.simulate_keystrokes(write);
        draw(cx);
        assert!(takes_exam(&note, cx) && is_drawn(THREAD, cx) && is_drawn(LINE, cx));
        assert!(note.read_with(cx, |note, _| is_reading(note)));
        assert_eq!(page(&note, cx), shown);
    }
    tap("up", cx);
    tap("down", cx);
    assert!(!is_drawn(LINE, cx));

    let back = if cfg!(target_os = "macos") {
        "ctrl--"
    } else {
        "alt-left"
    };
    for key in ["f9", back] {
        cx.simulate_keystrokes(key);
        for _ in 0..4 {
            draw(cx);
        }
        assert!(takes_exam(&note, cx), "{key}");
        assert!(cx.debug_bounds("stand").is_none(), "{key}");
        // Another note may be in front now.
        desk.open("note.md", cx).await;
        assert_eq!(page(&note, cx), shown, "{key}");
        assert!(is_drawn(THREAD, cx), "{key}");
        assert_eq!(
            note.update(cx, |note, cx| note.scroll_position(cx)).y,
            0.,
            "{key}"
        );
    }

    // With the answers on the page it is over by one press, and that is what the line says.
    tap("down", cx);
    tap("space", cx);
    tap("space", cx);
    assert!(page(&note, cx).contains("namely"));
    cx.simulate_keystrokes(write);
    draw(cx);
    assert!(takes_exam(&note, cx) && is_drawn(LINE, cx));
    tap("escape", cx);
    assert!(!takes_exam(&note, cx));
    cx.simulate_keystrokes(write);
    draw(cx);
    assert!(!note.read_with(cx, |note, _| is_reading(note)));
}

/// There is no place to type an answer, and Space between two words does not go on.
#[gpui::test]
async fn test_who_types_an_answer_stays_at_the_question(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    let first = page(&note, cx);
    assert!(!is_drawn(LINE, cx));
    for word in ["x", "is", "2"] {
        cx.simulate_input(word);
        draw(cx);
        assert!(is_drawn(LINE, cx));
        wait(Duration::from_millis(300), cx);
        tap("space", cx);
        assert_eq!(page(&note, cx), first);
        assert!(is_drawn(LINE, cx));
    }
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), LIST);

    wait(Duration::from_secs(2), cx);
    tap("space", cx);
    assert_ne!(page(&note, cx), first, "nobody types any more");
    assert!(!is_drawn(LINE, cx));
}

/// The answer that was different is the one to compare one's own with.
#[gpui::test]
async fn an_answer_that_was_different_stays_to_be_read(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    for width in [1200., 420.] {
        cx.simulate_resize(size(px(width), px(700.)));
        begin(cx);
        for _ in 0..4 {
            tap("space", cx);
        }
        let shown = page(&note, cx);
        let in_one_line = shown.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(in_one_line.contains("second zero"), "{shown}");
        tap("tab", cx);
        assert_eq!(page(&note, cx), shown);
        let mark = cx.debug_bounds(DIFFERED).expect("the mark");
        let text_left = note.update_in(cx, |note, _, _| {
            note.window_x_of_lines().expect("it is drawn")
        });
        assert!(mark.right() < text_left, "{mark:?} over {text_left}");
        assert!(mark.left() >= px(0.) && mark.size.width <= px(3.));
        assert!(mark.size.height > px(10.), "{mark:?}");
        tap("escape", cx);
        assert!(!takes_exam(&note, cx));
    }
}

/// With the answers nobody writes any more, and a letter was a slip.
#[gpui::test]
async fn a_letter_at_an_answer_does_not_take_the_next_space(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    for _ in 0..4 {
        tap("space", cx);
    }
    assert!(page(&note, cx).contains("second zero"));
    cx.simulate_input("d");
    draw(cx);
    tap("space", cx);
    assert!(page(&note, cx).contains("times the flight"));
}

/// A page that was turned covers what belongs to its other screens. That is not a cover for the
/// next question.
#[gpui::test]
async fn test_a_question_is_there_after_the_page_was_turned(cx: &mut TestAppContext) {
    let given = "The bench is long, and so is what is given for it.\n\n".repeat(9);
    let asked = (1..=4)
        .map(|index| {
            let formula = "$$\n\\frac{a}{b}\n$$\n\n".repeat(3);
            format!("## Question {index}\n\n{given}How high is number {index}?\n\n{formula}**Answer.** It is namely {index}.\n\n")
        })
        .collect::<String>();
    let (desk, cx) = Desk::new(&[("note.md", &format!("# A bench\n\n{asked}"))], cx).await;
    cx.simulate_resize(size(px(1000.), px(600.)));
    let note = desk.read("note.md", cx).await;
    let is_seen = |index: usize, cx: &mut VisualTestContext| {
        let y = note.update_in(cx, |note, window, cx| {
            let offset = note
                .text(cx)
                .find(&format!("number {index}"))
                .expect("asked");
            let map = note.display_snapshot(cx);
            let place = map
                .buffer_snapshot()
                .anchor_after(multi_buffer::MultiBufferOffset(offset));
            note.window_y_of_text(place, &map, window, cx)
        });
        let seen = cx.update(|_, cx| markdown_live_preview::page_in_sight(&note, cx));
        let seen = seen.expect("the page is drawn");
        y.is_some_and(|y| y.start >= seen.top() && y.end <= seen.bottom())
    };
    begin(cx);
    for _ in 0..3 {
        draw(cx);
    }
    assert!(is_seen(1, cx), "there is room for it");
    for index in 2..=4 {
        cx.dispatch_action(editor::actions::MovePageDown::default());
        wait(Duration::from_secs(1), cx);
        wait(Duration::from_secs(1), cx);
        cx.dispatch_action(editor::actions::MovePageUp::default());
        wait(Duration::from_secs(1), cx);
        wait(Duration::from_secs(1), cx);
        assert!(is_seen(index - 1, cx), "{index}: back at the top");
        tap("down", cx);
        for _ in 0..4 {
            draw(cx);
        }
        assert!(is_seen(index, cx), "{index}");
    }
}

#[gpui::test]
async fn test_how_often_the_thread_is_drawn(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    // The cursor of the note blinks while it is read, and has the page drawn each time.
    cx.update(|_, cx| {
        cx.update_global(|store: &mut SettingsStore, cx| {
            store.update_user_settings(cx, |settings| settings.editor.cursor_blink = Some(false))
        })
    });
    draw(cx);
    let changes = Rc::new(Cell::new(0));
    let count = changes.clone();
    let _counting = cx.update(|_, cx| cx.observe(&note, move |_, _| count.set(count.get() + 1)));
    let in_a_minute = |cx: &mut VisualTestContext| {
        changes.set(0);
        for _ in 0..60 {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        }
        changes.get()
    };
    // Until all is done that opening it began.
    in_a_minute(cx);
    assert_eq!(in_a_minute(cx), 0);
    begin(cx);
    in_a_minute(cx);
    // 45 minutes in 600 steps are 4.5 seconds a step.
    let drawn = in_a_minute(cx);
    assert!((12..=14).contains(&drawn), "{drawn} times");
    set_clock(60 * MINUTE, cx);
    in_a_minute(cx);
    assert_eq!(in_a_minute(cx), 0, "nothing moves once it has burned down");
    tap("space", cx);
    in_a_minute(cx);
    assert_eq!(in_a_minute(cx), 0);
}

/// The callout has an editor of its own for its text, with the keys of reading.
#[gpui::test]
async fn test_a_click_in_a_callout_leaves_the_keys_to_the_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", CALLOUTS)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    let bounds = cx
        .debug_bounds("mdlp-callout-Question 1")
        .expect("the callout");
    cx.simulate_click(bounds.center(), gpui::Modifiers::default());
    draw(cx);
    let shown = page(&note, cx);
    tap("space", cx);
    assert!(takes_exam(&note, cx));
    tap("space", cx);
    tap("space", cx);
    // The answers have come, with that of the first question inside its callout.
    tap("space", cx);
    assert_ne!(page(&note, cx), shown);
}

/// The first question of a statement begins with that. The others would look the same on a small
/// window, so they begin with what they ask.
#[gpui::test]
async fn test_a_question_is_seen_that_does_not_fit_below_its_statement(cx: &mut TestAppContext) {
    let given = (0..14)
        .map(|index| format!("The bench is long, and given {index} says how long.\n\n"))
        .collect::<String>();
    let list = LIST.replace("A ball leaves the ground at an angle.\n\n", &given);
    let text = list.replace(
        "| Property | Value |\n| --- | --- |\n| Speed | 12 |\n\n",
        "",
    );
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    let line = |words: &str, cx: &mut VisualTestContext| {
        let offset = text.find(words).expect("in the note");
        note.update_in(cx, |note, window, cx| {
            let map = note.display_snapshot(cx);
            let place = map
                .buffer_snapshot()
                .anchor_after(multi_buffer::MultiBufferOffset(offset));
            let y = note.window_y_of_text(place, &map, window, cx);
            y.expect("it is drawn")
        })
    };
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..8 {
            draw(cx);
        }
    };
    for height in [400., 411., 422.] {
        cx.simulate_resize(size(px(500.), px(height)));
        begin(cx);
        settle(cx);
        let top = note.read_with(cx, |note, _| note.last_bounds().expect("drawn").top());
        assert!(
            line("given 0", cx).start >= top,
            "it begins with the statement"
        );
        assert!(is_drawn(MORE, cx) && !is_drawn(ABOVE, cx));
        for asks in ["Compute how far", "Which angle"] {
            editor::page_counts::take();
            tap("down", cx);
            settle(cx);
            let counts = editor::page_counts::take()[&note.entity_id()];
            assert_eq!(counts.late_moves, 0, "{asks}, {counts:?}");
            let foot = cx.debug_bounds(FOOT).expect("the thread lies there");
            let asked = line(asks, cx);
            assert!(
                asked.start >= top && asked.end <= foot.top() + px(1.),
                "{asks} at {asked:?} between {top:?} and {foot:?}"
            );
            assert!(is_drawn(ABOVE, cx) && !is_drawn(MORE, cx));
            assert!(
                line("given 13", cx).start >= top,
                "the end of the statement"
            );
            for index in 0..14 {
                let given = line(&format!("given {index} "), cx);
                assert!(
                    given.start >= top - px(1.) || given.end <= top + px(1.),
                    "{given:?} is cut at {top:?}"
                );
            }
            for _ in 0..8 {
                cx.dispatch_action(editor::actions::MovePageUp::default());
                wait(Duration::from_secs(1), cx);
                settle(cx);
            }
            assert!(line("given 0", cx).start >= top, "back to the statement");
        }
        tap("escape", cx);
        tap("escape", cx);
        settle(cx);
    }

    // Where all of it fits it stays as it is.
    cx.simulate_resize(size(px(1000.), px(1400.)));
    begin(cx);
    tap("down", cx);
    settle(cx);
    let first = line("given 0", cx);
    let top = note.read_with(cx, |note, _| note.last_bounds().expect("drawn").top());
    assert!(first.start >= top && !is_drawn(ABOVE, cx));
}

#[gpui::test]
async fn test_a_long_question_can_be_read_to_its_end(cx: &mut TestAppContext) {
    let given = "The bench is long, and so is what is given for it.\n\n".repeat(20);
    let text = format!(
        "# A bench\n\n## Question 1\n\n{given}| Part | Size |\n| --- | --- |\n| Leg | 2 |\n\nHow high is it?\n\n**Answer.** It is namely low.\n"
    );
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    cx.simulate_resize(size(px(500.), px(400.)));
    let note = desk.read("note.md", cx).await;
    let place_of = |words: &str, cx: &mut VisualTestContext| {
        let offset = text.find(words).expect("in the note");
        note.update_in(cx, |note, window, cx| {
            let map = note.display_snapshot(cx);
            let place = map
                .buffer_snapshot()
                .anchor_after(multi_buffer::MultiBufferOffset(offset));
            let y = note.window_y_of_text(place, &map, window, cx);
            y.expect("it is drawn")
        })
    };
    begin(cx);
    for _ in 0..12 {
        cx.dispatch_action(editor::actions::MovePageDown::default());
        draw(cx);
        // The page is on its way for a moment.
        wait(Duration::from_secs(1), cx);
    }
    let foot = cx.debug_bounds(FOOT).expect("the thread lies there");
    let last = place_of("How high", cx);
    let seen = cx.update(|_, cx| markdown_live_preview::page_in_sight(&note, cx));
    let seen = seen.expect("the page is drawn");
    // A page is turned by whole screens, so the last line can stand high on the last one.
    assert!(
        last.end <= foot.top() + px(1.) && last.start > px(60.) && last.start >= seen.top(),
        "{last:?} {seen:?} {foot:?}"
    );
    assert!(last.end - last.start > px(15.), "{last:?}");

    // The answer does not have to be looked for.
    tap("space", cx);
    tap("space", cx);
    for _ in 0..4 {
        draw(cx);
    }
    let foot = cx.debug_bounds(FOOT).expect("the thread lies there");
    let answer = place_of("It is namely", cx);
    assert!(answer.end <= foot.top(), "{answer:?} {foot:?}");
}

#[gpui::test]
async fn test_a_wrapped_question_hangs_under_its_words(cx: &mut TestAppContext) {
    let words = "Compute how far it comes, and say what that has to do with the angle at \
                 which it left the ground and with the speed it had there.";
    let text = LIST.replace("Compute how far it comes.", words);
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    cx.simulate_resize(size(px(500.), px(600.)));
    let note = desk.read("note.md", cx).await;
    // The rows the question is drawn in: the first, and the one it goes on in.
    let rows = |cx: &mut VisualTestContext| {
        let shown = note.update(cx, |note, cx| note.display_text(cx));
        let mut rows = shown.lines().skip_while(|row| !row.contains("Compute"));
        let first = rows.next().expect("the question is drawn").to_owned();
        let next = rows.next().expect("it is wrapped").to_owned();
        (first, next)
    };
    let under_words = |(first, next): (String, String)| {
        let mark = first.find("Compute").expect("its words");
        let mark = first[..mark]
            .chars()
            .filter(|&character| character == ' ')
            .count();
        assert!(mark > 0, "{first:?}");
        assert_eq!(
            next.len() - next.trim_start().len(),
            mark,
            "{first:?} {next:?}"
        );
    };
    under_words(rows(cx));
    begin(cx);
    tap("down", cx);
    draw(cx);
    under_words(rows(cx));
}

/// Where the page ends above the foot and the rest of a line that is cut there.
fn end_of_page(cx: &mut VisualTestContext) -> gpui::Pixels {
    let foot = cx.debug_bounds(FOOT).expect("there is a foot").top();
    let rest = cx.debug_bounds("suzuri-rest-of-line");
    rest.map_or(foot, |rest| rest.top().min(foot))
}

/// Fails where the strip at the foot cuts a row of the text.
fn foot_cuts_no_row(note: &Entity<Editor>, cx: &mut VisualTestContext) {
    let foot = end_of_page(cx);
    note.update_in(cx, |note, window, cx| {
        let map = note.display_snapshot(cx);
        for row in 0..=map.max_point().row().0 {
            let start = editor::DisplayPoint::new(editor::display_map::DisplayRow(row), 0);
            let place = map.display_point_to_anchor(start, language::Bias::Left);
            if let Some(y) = note.window_y_of_text(place, &map, window, cx) {
                assert!(
                    foot <= y.start + px(1.) || foot >= y.end - px(1.),
                    "row {row} at {y:?} is cut at {foot:?}"
                );
            }
        }
    });
}

#[gpui::test]
async fn test_the_foot_cuts_no_row_and_tells_of_more(cx: &mut TestAppContext) {
    let given = "The bench is long, and so is what is given for it.\n\n".repeat(12);
    let text = format!(
        "# A bench\n\n## Question 1\n\n{given}How high is it?\n\n**Answer.** It is namely low.\n\n## Question 2\n\nIs it level?\n\n**Answer.** It is namely not.\n"
    );
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    // Heights that end at different places in a row.
    for height in [400., 409., 418., 427.] {
        cx.simulate_resize(size(px(500.), px(height)));
        begin(cx);
        for _ in 0..3 {
            draw(cx);
        }
        assert!(is_drawn(MORE, cx), "the question goes on below");
        foot_cuts_no_row(&note, cx);
        let end = end_of_page(cx);
        tap("escape", cx);
        for _ in 0..3 {
            draw(cx);
        }
        assert!(is_drawn(LINE, cx) && is_drawn(MORE, cx), "{height}");
        foot_cuts_no_row(&note, cx);
        assert_eq!(end_of_page(cx), end, "another line takes no more room");
        tap("escape", cx);
        assert!(!takes_exam(&note, cx));
    }

    begin(cx);

    for _ in 0..12 {
        cx.dispatch_action(editor::actions::MovePageDown::default());
        draw(cx);
        wait(Duration::from_secs(1), cx);
    }
    assert!(!is_drawn(MORE, cx), "the end is in sight");

    tap("down", cx);
    for _ in 0..3 {
        draw(cx);
    }
    assert!(!is_drawn(MORE, cx), "a short question");
}

/// Whatever is said at the foot, the last formula of a question is on the page or something says
/// that more follows, and never both.
#[gpui::test]
async fn test_the_foot_tells_of_a_formula_that_it_hides(cx: &mut TestAppContext) {
    let given = "The spring is long, and so is what is given for it.\n\n".repeat(6);
    let text = format!(
        "# A spring\n\n## Question 1\n\n{given}Find the force from this law:\n\n\
         $$\nF = \\frac{{a + b}}{{c}}\n$$\n\n**Answer.** It is namely low.\n"
    );
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    let mut seen = [0; 2];
    for width in [700., 1280.] {
        for step in 0..24 {
            let height = 330. + 10. * step as f32;
            cx.simulate_resize(size(px(width), px(height)));
            begin(cx);
            for line in [None, Some(LINE)] {
                if line.is_some() {
                    tap("escape", cx);
                }
                for _ in 0..4 {
                    draw(cx);
                }
                assert_eq!(is_drawn(LINE, cx), line.is_some());
                let end = cx
                    .debug_bounds(FOOT)
                    .map_or(px(height), |_| end_of_page(cx));
                let formulas =
                    cx.update(|_, cx| markdown_live_preview::formulas_on_page(&note, cx));
                let is_whole = formulas
                    .first()
                    .is_some_and(|formula| formula.picture.bottom() <= end + px(1.));
                assert_eq!(
                    is_drawn(MORE, cx),
                    !is_whole,
                    "{width} {height} {line:?}: {:?} {end:?}",
                    formulas.first().map(|formula| formula.picture)
                );
                seen[usize::from(is_whole)] += 1;
            }
            tap("escape", cx);
            assert!(!takes_exam(&note, cx));
        }
    }
    assert!(seen.iter().all(|&count| count > 10), "{seen:?}");
}

/// A callout or a table is not left out as a whole for the line at the foot.
#[gpui::test]
async fn test_the_foot_hides_no_more_than_a_line(cx: &mut TestAppContext) {
    let words = "The bench is long, and so is what is said of it here. ".repeat(12);
    let row = "| Leg | 2 |\n".repeat(20);
    let callout = format!(
        "# A bench\n\n> [!question] Question 1\n> {words}\n>\n> > [!answer]-\n> > It is namely low.\n"
    );
    let table = format!(
        "# A bench\n\n## Question 1\n\nHow high is it?\n\n| Part | Size |\n| --- | --- |\n{row}\n**Answer.** It is namely low.\n"
    );
    let (desk, cx) = Desk::new(&[("callout.md", &callout), ("table.md", &table)], cx).await;
    for name in ["callout.md", "table.md"] {
        let note = desk.read(name, cx).await;
        for height in [300., 309., 318., 327.] {
            cx.simulate_resize(size(px(500.), px(height)));
            begin(cx);
            tap("escape", cx);
            for _ in 0..4 {
                draw(cx);
            }
            assert!(is_drawn(LINE, cx), "{name} {height}");
            assert!(is_drawn(MORE, cx), "{name} {height}");
            let end = end_of_page(cx);
            assert!(px(height) - end < px(200.), "{name} {height}: {end:?}");
            assert_eq!(
                cx.update(|_, cx| markdown_live_preview::line_cut_at(&note, end, cx)),
                None,
                "{name} {height}"
            );
            tap("escape", cx);
        }
    }
}

/// How well words of one colour are read on another, from 1 to 21.
fn contrast(words: gpui::Hsla, ground: gpui::Hsla) -> f32 {
    let light = |color: gpui::Hsla| {
        let color = gpui::Rgba::from(color);
        let part = |part: f32| {
            if part <= 0.04045 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(color.r) + 0.7152 * part(color.g) + 0.0722 * part(color.b) + 0.05
    };
    let (one, other) = (light(words), light(ground));
    one.max(other) / one.min(other)
}

#[gpui::test]
async fn test_the_question_of_length_has_room_and_is_read(cx: &mut TestAppContext) {
    let text = format!("# A rod\n\nLecture notes.\n\n{HEADINGS}");
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    // A light theme whose selection is dark.
    cx.update(|_, cx| {
        let mut theme = (**theme::GlobalTheme::theme(cx)).clone();
        theme.styles.colors.text = gpui::rgb(0x141423).into();
        theme.styles.colors.text_accent = gpui::rgb(0x7058d2).into();
        theme.styles.colors.editor_background = gpui::rgb(0xeeeff8).into();
        theme.styles.colors.background = gpui::rgb(0xeeeff8).into();
        for player in &mut theme.styles.player.0 {
            player.selection = gpui::rgb(0x464294).into();
        }
        theme::GlobalTheme::update_theme(cx, Arc::new(theme));
    });
    draw(cx);
    let rows = |cx: &mut VisualTestContext| {
        note.update_in(cx, |note, window, cx| {
            let map = note.display_snapshot(cx);
            (0..=map.max_point().row().0)
                .map(editor::display_map::DisplayRow)
                .filter(|&row| map.line_len(row) > 3)
                .filter_map(|row| {
                    let start = editor::DisplayPoint::new(row, 0);
                    let place = map.display_point_to_anchor(start, language::Bias::Right);
                    note.window_y_of_text(place, &map, window, cx)
                })
                .collect::<Vec<_>>()
        })
    };
    let before = rows(cx);

    cx.dispatch_action(AnExam);
    for _ in 0..4 {
        draw(cx);
    }
    let card = cx.debug_bounds(PROMPT).expect("it asks");
    for row in rows(cx) {
        assert!(
            row.end <= card.top() + px(1.) || row.start >= card.bottom(),
            "{row:?} lies under {card:?}"
        );
    }
    let (words, ground, selection) = cx.update(|_, cx| {
        let colors = theme::GlobalTheme::theme(cx).colors();
        let input = desk
            .workspace
            .read(cx)
            .active_modal::<crate::prompt::Prompt>(cx)
            .expect("the card")
            .read(cx)
            .input();
        let selection = input.read(cx).selection_color();
        let selection =
            selection.unwrap_or(theme::GlobalTheme::theme(cx).players().local().selection);
        (colors.text, colors.background, selection)
    });
    let read = contrast(words, ground.blend(selection));
    assert!(read >= 4.5, "{read}");

    tap("escape", cx);
    for _ in 0..3 {
        draw(cx);
    }
    assert_eq!(rows(cx), before, "the page is given back");

    // And an exam that begins has nothing of the gap.
    begin(cx);
    note.read_with(cx, |note, cx| assert_eq!(note.opening(cx), None));
}

#[gpui::test]
async fn test_the_stand_is_not_there_with_an_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS), ("other.md", ORDINARY)], cx).await;
    let note = desk.read("note.md", cx).await;
    let open_stand = |cx: &mut VisualTestContext| {
        cx.dispatch_action(suzuri_stand::TheStand);
        draw(cx);
        wait(Duration::from_secs(1), cx);
    };
    open_stand(cx);
    assert!(cx.debug_bounds("stand").is_some());

    // The line that asks how long would lie across what the stand shows.
    cx.dispatch_action(AnExam);
    draw(cx);
    wait(Duration::from_secs(1), cx);
    assert!(cx.debug_bounds("exam-begin").is_some());
    assert!(cx.debug_bounds("stand").is_none(), "it goes before that");
    tap("escape", cx);
    wait(Duration::from_secs(1), cx);
    assert!(cx.debug_bounds("exam-begin").is_none());
    assert!(cx.debug_bounds("stand").is_some(), "it comes back");
    tap("escape", cx);
    wait(Duration::from_secs(1), cx);
    assert!(cx.debug_bounds("stand").is_none(), "the stand had the keys");

    open_stand(cx);
    assert!(cx.debug_bounds("stand").is_some());
    begin(cx);
    wait(Duration::from_secs(1), cx);
    assert!(takes_exam(&note, cx));
    assert!(cx.debug_bounds("stand").is_none(), "it closes first");

    open_stand(cx);
    assert!(cx.debug_bounds("stand").is_none(), "it does not open");

    // Nor when the window writes.
    write_from_another_note(&desk, cx).await;
    open_stand(cx);
    assert!(cx.debug_bounds("stand").is_none(), "nor from writing");
    assert!(note.read_with(cx, |note, _| is_reading(note) && is_under_way(note)));

    // The keys are the exam's: after the last question Space brings the answers.
    let first = page(&note, cx);
    tap("down", cx);
    assert_ne!(page(&note, cx), first);
    tap("space", cx);
    tap("space", cx);
    assert!(page(&note, cx).contains("namely"), "the answers have come");
}

#[gpui::test]
async fn test_no_sheet_is_laid_by_hand_during_an_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    let asked = view(&note, cx);
    cx.dispatch_action(markdown_live_preview::ToggleSheet);
    draw(cx);
    assert!(
        note.update(cx, |note, cx| covered_from(note, cx)).is_none(),
        "no sheet, and so no line of one's own"
    );
    assert_eq!(view(&note, cx), asked);
}

/// The line knows both by the names of their actions.
#[gpui::test]
async fn test_the_line_grants_an_exam_and_the_stand(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    // The line moves as it opens and closes, a little at every picture.
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..80 {
            wait(Duration::from_millis(20), cx);
        }
    };
    let wish = |typed: &str, cx: &mut VisualTestContext| {
        cx.dispatch_action(suzuri_line::Open::default());
        settle(cx);
        cx.simulate_input(typed);
        settle(cx);
        cx.simulate_keystrokes("enter");
        settle(cx);
    };

    wish("stand", cx);
    assert!(cx.debug_bounds("stand").is_some(), "the stand is there");
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(cx.debug_bounds("stand").is_none());

    wish("exam", cx);
    assert!(cx.debug_bounds(PROMPT).is_some(), "it asks how long");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert!(takes_exam(&note, cx));

    wish("stand", cx);
    assert!(cx.debug_bounds("stand").is_none(), "not during an exam");
    assert!(takes_exam(&note, cx));
}

fn sheet_from(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Option<language::Point> {
    note.update(cx, |note, cx| covered_from(note, cx))
}

#[gpui::test]
async fn test_the_readers_sheet_lies_again_after_an_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    cx.dispatch_action(markdown_live_preview::ToggleSheet);
    draw(cx);
    let laid = sheet_from(&note, cx);
    assert!(laid.is_some());

    begin(cx);
    assert_eq!(sheet_from(&note, cx), None, "the exam shows its question");
    tap("escape", cx);
    tap("escape", cx);
    assert!(!takes_exam(&note, cx));
    assert_eq!(sheet_from(&note, cx), laid);

    // It is the reader's sheet as before, and Escape lifts it for good.
    desk.close(note, cx);
    let note = desk.open("note.md", cx).await;
    assert_eq!(sheet_from(&note, cx), laid);
    tap("escape", cx);
    desk.close(note, cx);
    let note = desk.open("note.md", cx).await;
    assert_eq!(sheet_from(&note, cx), None);
}

/// Closed, or the app killed, while the exam runs.
#[gpui::test]
async fn test_a_note_left_during_an_exam_keeps_the_readers_sheet(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    cx.dispatch_action(markdown_live_preview::ToggleSheet);
    draw(cx);
    let laid = sheet_from(&note, cx);
    begin(cx);
    desk.close(note, cx);

    let note = desk.open("note.md", cx).await;
    assert!(takes_exam(&note, cx));
    assert_eq!(sheet_from(&note, cx), None);
    tap("escape", cx);
    tap("escape", cx);
    assert_eq!(sheet_from(&note, cx), laid);

    // And where the exam is of another day, the note opens with it at once.
    begin(cx);
    desk.close(note, cx);
    set_clock(DAY, cx);
    let note = desk.open("note.md", cx).await;
    assert!(!takes_exam(&note, cx));
    assert_eq!(sheet_from(&note, cx), laid);
}

#[gpui::test]
async fn test_text_from_elsewhere_brings_no_answer(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    assert!(!page(&note, cx).contains("namely"));
    let rewritten = |text: &str, cx: &mut VisualTestContext| {
        note.update(cx, |note, cx| {
            let buffer = note.buffer().read(cx).as_singleton().expect("one file");
            buffer.update(cx, |buffer, cx| {
                buffer.set_text(text, cx);
                buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
            });
        });
        draw(cx);
    };
    rewritten(&HEADINGS.replace("namely", "namely the"), cx);
    assert!(takes_exam(&note, cx));
    assert!(!page(&note, cx).contains("namely"), "{}", page(&note, cx));
    // Nothing says any more what is asked.
    rewritten("namely all of it", cx);
    assert!(!page(&note, cx).contains("namely"), "{}", page(&note, cx));
}

#[gpui::test]
async fn test_text_from_elsewhere_keeps_the_question_that_is_asked(cx: &mut TestAppContext) {
    let new = "## Question 9\n\nName the units.\n\n### Answer\n\nThey are namely new.\n\n";
    let with_new = HEADINGS.replace("## Question 2", &format!("{new}## Question 2"));
    let without_second = &HEADINGS[..HEADINGS.find("## Question 2").expect("it is there")];
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    let rewritten = |text: &str, cx: &mut VisualTestContext| {
        note.update(cx, |note, cx| {
            let buffer = note.buffer().read(cx).as_singleton().expect("one file");
            buffer.update(cx, |buffer, cx| {
                buffer.set_text(text, cx);
                buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
            });
        });
        draw(cx);
        draw(cx);
    };
    begin(cx);
    tap("space", cx);
    // While it is asked.
    rewritten(&with_new, cx);
    let shown = page(&note, cx);
    assert!(
        shown.contains("Compute") && !shown.contains("namely"),
        "{shown}"
    );
    rewritten(HEADINGS, cx);
    // With its answer on the page.
    tap("space", cx);
    tap("space", cx);
    tap("space", cx);
    assert!(
        page(&note, cx).contains("namely large"),
        "{}",
        page(&note, cx)
    );
    rewritten(&with_new, cx);
    let shown = page(&note, cx);
    assert!(
        shown.contains("namely large") && !shown.contains("namely new"),
        "{shown}"
    );
    // With the mark beside it.
    tap("tab", cx);
    assert!(is_drawn(DIFFERED, cx));
    rewritten(HEADINGS, cx);
    assert!(is_drawn(DIFFERED, cx) && page(&note, cx).contains("Compute"));
    // It is gone: what stands there instead keeps its answer.
    rewritten(&with_new, cx);
    rewritten(without_second, cx);
    let shown = page(&note, cx);
    assert!(takes_exam(&note, cx) && shown.contains("State"), "{shown}");
    assert!(
        !shown.contains("namely") && !is_drawn(DIFFERED, cx),
        "{shown}"
    );
    // Until it is asked for.
    tap("space", cx);
    assert!(
        page(&note, cx).contains("namely the flow"),
        "{}",
        page(&note, cx)
    );
}

#[gpui::test]
async fn test_a_list_keeps_the_question_that_is_asked(cx: &mut TestAppContext) {
    const ASKED: [&str; 4] = [
        "What is the area of the bar?",
        "What is the stress in the bar?",
        "What is the strain of the bar?",
        "What is the stretch of the bar?",
    ];
    let list = |intro: &str, items: &[(usize, &str)]| {
        let items = items
            .iter()
            .map(|(number, words)| format!("{number}. {words}\n"))
            .collect::<String>();
        format!("## Exercise 1\n\nA bar.\n\n{intro}{items}")
    };
    let numbered = (1..).zip(ASKED).collect::<Vec<_>>();
    let with_new = |first: usize| {
        let new = [(1, "What is the force on the bar?")];
        let rest = (first..).zip(ASKED);
        new.into_iter().chain(rest).collect::<Vec<_>>()
    };
    let note_text = list("", &numbered);
    let (desk, cx) = Desk::new(&[("note.md", &note_text)], cx).await;
    let note = desk.read("note.md", cx).await;
    let rewritten = |text: &str, cx: &mut VisualTestContext| {
        note.update(cx, |note, cx| {
            let buffer = note.buffer().read(cx).as_singleton().expect("one file");
            buffer.update(cx, |buffer, cx| {
                buffer.set_text(text, cx);
                buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
            });
        });
        draw(cx);
        draw(cx);
    };
    let others = |shown: &str| {
        ["area", "strain", "stretch", "force", "namely"]
            .into_iter()
            .filter(|word| shown.contains(word))
            .collect::<Vec<_>>()
    };
    begin(cx);
    tap("down", cx);
    let shown = page(&note, cx);
    assert!(
        shown.contains("stress") && others(&shown).is_empty(),
        "{shown}"
    );

    // A new one in front, and the others numbered anew.
    rewritten(&list("Answer each.\n\n", &with_new(2)), cx);
    let shown = page(&note, cx);
    assert!(
        shown.contains("stress") && others(&shown).is_empty(),
        "{shown}"
    );
    rewritten(&note_text, cx);

    // Two that are called 1, so that the list is none any more.
    rewritten(&list("", &with_new(1)), cx);
    let shown = page(&note, cx);
    assert!(takes_exam(&note, cx));
    assert!(
        !shown.contains("stress") && others(&shown).is_empty(),
        "{shown}"
    );
    tap("down", cx);
    let shown = page(&note, cx);
    assert!(others(&shown).is_empty(), "{shown}");

    rewritten(&note_text, cx);
    let shown = page(&note, cx);
    assert!(
        takes_exam(&note, cx) && others(&shown).len() <= 1,
        "{shown}"
    );
}

#[gpui::test]
async fn test_exam_space_waits_for_its_own_release(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("down", cx);
    tap("space", cx);
    key_down("left", cx);
    key_down("space", cx);
    key_up("left", cx);
    wait(HOLD, cx);
    assert!(!page(&note, cx).contains("namely"));
    assert!(is_drawn(WORDS, cx));
    key_up("space", cx);
    assert!(!page(&note, cx).contains("namely"));
}

#[gpui::test]
async fn test_exam_when_a_marked_answer_disappears(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("down", cx);
    tap("space", cx);
    tap("space", cx);
    tap("tab", cx);
    assert!(is_drawn(DIFFERED, cx));
    note.update(cx, |note, cx| {
        let buffer = note.buffer().read(cx).as_singleton().expect("one note");
        buffer.update(cx, |buffer, cx| {
            buffer.set_text("Gone.", cx);
            buffer.did_reload(buffer.version(), buffer.line_ending(), None, cx);
        });
    });
    draw(cx);
    assert!(takes_exam(&note, cx));
    assert!(!is_drawn(DIFFERED, cx));
    tap("tab", cx);
    tap("space", cx);
    tap("space", cx);
    assert!(takes_exam(&note, cx));
}

#[gpui::test]
async fn test_exam_with_an_edit_in_another_view(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("down", cx);
    let change = |text: &str, cx: &mut VisualTestContext| {
        note.update(cx, |note, cx| {
            let buffer = note.buffer().read(cx).as_singleton().expect("one note");
            buffer.update(cx, |buffer, cx| buffer.set_text(text, cx));
        });
        draw(cx);
    };
    change("It is namely large.", cx);
    assert!(!page(&note, cx).contains("namely"));
    assert!(takes_exam(&note, cx));
    change(HEADINGS, cx);
    let another =
        "## Question 3\n\nWhat are the units?\n\n### Answer\n\nThey are namely metres.\n\n";
    change(
        &HEADINGS.replace("## Question 2", &format!("{another}## Question 2")),
        cx,
    );
    assert!(page(&note, cx).contains("Compute"));
    assert!(!page(&note, cx).contains("namely"));
}

#[gpui::test]
async fn test_exam_in_another_window_outlives_the_previous_answers(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    begin(cx);
    for _ in 0..3 {
        tap("space", cx);
    }
    assert!(page(&first, cx).contains("namely"));
    let mut app = cx.cx.clone();
    let (second, other) = Desk::window(files(&desk, cx), &mut app).await;
    set_clock(MINUTE, other);
    let note = second.read("note.md", other).await;
    tap("escape", cx);
    assert!(!takes_exam(&first, cx) && !takes_exam(&note, other));
    // Its window was still for writing. Only the cover kept it to reading.
    second.read("note.md", other).await;
    begin(other);
    tap("space", other);
    assert!(takes_exam(&first, cx) && !page(&first, cx).contains("namely"));
    // Only the first window is left, and then a view that opens anew.
    second.close(note, other);
    desk.close(first, cx);
    let note = second.open("note.md", other).await;
    assert!(takes_exam(&note, other));
    assert!(page(&note, other).contains("Compute"));
    assert!(!page(&note, other).contains("namely"));
}

// --- Answers and restarts ---

/// What of these questions shows although it is the answer. Every answer says "namely".
fn told_too_early<'a>(notes: &[(&'a str, &str)]) -> Vec<&'a str> {
    let tells = |note: &str| {
        let asked = asked(note);
        assert!(!asked.is_empty(), "nothing is asked in {note}");
        asked.iter().any(|asked| asked.shown.contains("namely"))
    };
    let told = notes.iter().filter(|(_, note)| tells(note));
    told.map(|(name, _)| *name).collect()
}

#[test]
fn test_an_answer_right_below_its_question_is_covered() {
    let told = told_too_early(&[
        (
            "the next line",
            "## Question 1\n\nWhat is the pressure at the inlet?\nIt is namely 3 bar.\n",
        ),
        (
            "the same line",
            "## Question 1\n\nWhat is the pressure at the inlet? It is namely 3 bar.\n",
        ),
        (
            "under a number",
            "## Questions\n\n1. What is the pressure?\n   It is namely 3 bar.\n\
             2. What is the flow?\n   It is namely 2 litres.\n",
        ),
    ]);
    assert!(told.is_empty(), "the answer shows: {told:?}");
}

#[test]
fn test_an_answer_that_is_marked_in_the_line_is_covered() {
    let told = told_too_early(&[
        (
            "a plain word",
            "## Question 1\n\nWhat is the pressure? Answer: namely 3 bar.\n",
        ),
        (
            "a slanted word",
            "## Question 1\n\nWhat is the pressure? *Answer:* namely 3 bar.\n",
        ),
    ]);
    assert!(told.is_empty(), "the answer shows: {told:?}");
}

#[test]
fn test_working_that_begins_with_take_or_use_is_covered() {
    let told = told_too_early(&[
        (
            "take",
            "## Question 1\n\nCompute the force.\n\nTake the sum along the bar: it is namely 3 N.\n",
        ),
        (
            "use",
            "## Question 1\n\nCompute the force.\n\nUse the balance, which gives namely 3 N.\n",
        ),
        (
            "assume",
            "## Question 1\n\nCompute the force.\n\nAssume it is at rest, so it is namely 3 N.\n",
        ),
        (
            "a callout",
            "## Question 1\n\nCompute the force.\n\n> [!note] Result\n> It is namely 3 N.\n",
        ),
    ]);
    assert!(told.is_empty(), "the answer shows: {told:?}");
}

#[gpui::test]
async fn test_a_clock_that_is_put_back_gives_no_time(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    // Three questions make 45 minutes.
    set_clock(60 * MINUTE, cx);
    begin(cx);
    set_clock(100 * MINUTE, cx);
    wait(Duration::from_secs(30), cx);
    assert!(!is_drawn(LINE, cx), "five minutes are left");
    // An hour back, also for the note when it is opened again, and the five minutes pass.
    set_clock(40 * MINUTE, cx);
    wait(Duration::from_secs(2 * MINUTE), cx);
    desk.close(note, cx);
    desk.open("note.md", cx).await;
    assert!(is_drawn(THREAD, cx) && !is_drawn(LINE, cx));
    wait(Duration::from_secs(4 * MINUTE), cx);
    assert!(is_drawn(LINE, cx), "the time is over");
}

#[gpui::test]
async fn test_an_exam_that_ends_after_midnight_is_still_there(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let midnight = crate::time::next_day(NOON as i64) as u64 - NOON;
    let note = desk.read("note.md", cx).await;
    set_clock(midnight - 30 * MINUTE, cx);
    begin(cx);
    tap("space", cx);
    set_clock(midnight - 20 * MINUTE, cx);
    desk.close(note, cx);
    // The time ended at a quarter past midnight. By day the reader comes back to the end of it.
    set_clock(midnight + 16 * MINUTE, cx);
    let note = desk.open("note.md", cx).await;
    assert!(takes_exam(&note, cx));
    // The answers come after midnight too, in an exam that was over a little before it.
    tap("escape", cx);
    set_clock(midnight - 50 * MINUTE, cx);
    begin(cx);
    desk.close(note, cx);
    set_clock(midnight + 10 * MINUTE, cx);
    let note = desk.open("note.md", cx).await;
    assert!(takes_exam(&note, cx));
}

#[gpui::test]
async fn test_the_answers_are_there_after_a_restart(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    for _ in 0..4 {
        tap("space", cx);
    }
    assert!(page(&note, cx).contains("second zero"));
    desk.close(note, cx);
    set_clock(MINUTE, cx);
    let note = desk.open("note.md", cx).await;
    assert!(takes_exam(&note, cx), "two answers are not compared yet");
    let shown = page(&note, cx);
    assert!(shown.contains("second zero"), "{shown}");

    // What was marked is marked still, and can be taken back.
    tap("tab", cx);
    tap("space", cx);
    desk.close(note, cx);
    let note = desk.open("note.md", cx).await;
    assert!(page(&note, cx).contains("times the flight"));
    assert!(!is_drawn(DIFFERED, cx));
    tap("up", cx);
    assert!(is_drawn(DIFFERED, cx) && page(&note, cx).contains("second zero"));
    tap("tab", cx);
    tap("down", cx);
    tap("up", cx);
    assert!(!is_drawn(DIFFERED, cx) && page(&note, cx).contains("second zero"));

    // Once it is ended there is nothing to come back to.
    tap("escape", cx);
    desk.close(note, cx);
    set_clock(DAY, cx);
    let note = desk.open("note.md", cx).await;
    assert!(!takes_exam(&note, cx) && sheet_from(&note, cx).is_none());
}

#[gpui::test]
async fn resuming_without_an_answer_leaves_room_for_the_statement_key(cx: &mut TestAppContext) {
    let given = "The throw starts at the edge of a field.\n\n".repeat(26);
    let text = format!(
        "## Exercise 4\n\n{given}1. Find how long it flies.\n2. Compute how far it comes.\n3. Which angle brings it furthest?\n"
    );
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    cx.simulate_resize(size(px(700.), px(600.)));
    cx.update(|window, _| window.set_rem_size(px(18.)));
    begin(cx);
    set_clock(46 * MINUTE, cx);
    wait(Duration::from_secs(30), cx);
    tap("space", cx);
    tap("down", cx);
    desk.close(note, cx);
    let note = desk.open("note.md", cx).await;
    for _ in 0..8 {
        draw(cx);
    }
    assert!(takes_exam(&note, cx) && page(&note, cx).contains("how far"));
    assert!(is_drawn(LINE, cx) && is_drawn("exam-on", cx));
    let start = cx.debug_bounds(ABOVE).expect("back to the statement");
    let end = cx.debug_bounds("exam-close").expect("return to the note");
    assert!(
        start.top() == end.top() && end.right() <= px(700. - 24.),
        "{start:?} {end:?}"
    );
}

#[gpui::test]
async fn test_what_differed_is_kept_until_it_is_compared_again(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    for _ in 0..5 {
        tap("space", cx);
    }
    tap("tab", cx);
    assert!(is_drawn(DIFFERED, cx));
    tap("escape", cx);
    // Another exam, which is left at its first answer.
    begin(cx);
    for _ in 0..4 {
        tap("space", cx);
    }
    desk.close(note, cx);
    set_clock(DAY, cx);
    let note = desk.open("note.md", cx).await;
    assert!(!takes_exam(&note, cx));
    let is_covered = note.update(cx, |note, cx| covered_from(note, cx).is_some());
    assert!(is_covered, "the second question is asked again");
}

#[gpui::test]
async fn test_a_restart_keeps_the_question_that_is_asked(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let project = desk
        .workspace
        .read_with(cx, |workspace, _| workspace.project().clone());
    let file_system = project.read_with(cx, |project, _| project.fs().clone());
    let written = async |text: &str, cx: &mut VisualTestContext| {
        let path = Path::new(path!("/notes/note.md")).to_path_buf();
        let written = file_system.atomic_write(path, text.to_string()).await;
        written.expect("the note is written");
        draw(cx);
    };
    let new = "## Question 9\n\nName the units.\n\n### Answer\n\nThey are namely new.\n\n";
    let with_new = HEADINGS.replace("## Question 2", &format!("{new}## Question 2"));

    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("space", cx);
    assert!(page(&note, cx).contains("Compute"));
    desk.close(note, cx);
    written(&with_new, cx).await;
    let note = desk.open("note.md", cx).await;
    assert!(takes_exam(&note, cx));
    let shown = page(&note, cx);
    assert!(shown.contains("Compute"), "{shown}");

    // Among the answers it is the same, and what stands there instead keeps its answer.
    for _ in 0..3 {
        tap("space", cx);
    }
    assert!(page(&note, cx).contains("namely new"));
    desk.close(note, cx);
    written(HEADINGS, cx).await;
    let note = desk.open("note.md", cx).await;
    let shown = page(&note, cx);
    assert!(
        takes_exam(&note, cx) && !shown.contains("namely"),
        "{shown}"
    );
    tap("space", cx);
    assert!(page(&note, cx).contains("namely"));
}

#[gpui::test]
async fn test_a_second_view_shows_no_answer_and_ends_with_the_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    begin(cx);
    cx.dispatch_action(workspace::SplitRight::default());
    for _ in 0..6 {
        draw(cx);
    }
    let views = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.items_of_type::<Editor>(cx).collect::<Vec<_>>()
    });
    assert_eq!(views.len(), 2);
    let second = views.into_iter().find(|view| *view != first);
    let second = second.expect("the second view");
    let shown = page(&second, cx);
    assert!(!shown.contains("namely"), "{shown}");
    let both = [takes_exam(&first, cx), takes_exam(&second, cx)];
    tap("escape", cx);
    tap("escape", cx);
    let after = [takes_exam(&first, cx), takes_exam(&second, cx)];
    assert_eq!((both, after), ([true, true], [false, false]));
}

#[test]
fn values_for_the_quantities_asked_for_stay_covered() {
    for body in [
        "Find the pressure.\n\n| Pressure | Unit |\n| --- | --- |\n| 35 | bar |",
        "Find the pressure.\n\n| Property | Result |\n| --- | --- |\n| Pressure | 35 bar |",
        "Find $p$.\n\n| $p$ | Unit |\n| --- | --- |\n| 35 | bar |",
        "Find $p$ and $q$.\n\n- p: 35 bar\n- q: 21 bar",
        "Find the pressure.\n\n- pressure: 35 bar\n- flow: 21 l/s",
    ] {
        let questions = asked(&format!("## Question 1\n\n{body}\n"));
        assert!(!questions[0].shown.contains("35"), "{body}");
        assert!(questions[0].answer.contains("35"), "{body}");
    }
}

#[test]
fn a_new_request_after_an_answer_is_still_asked() {
    for body in [
        "Find the weight. It is 3 N. Compute the force. It is 4 N.",
        "Find the weight.\n\nIt is 3 N.\n\nCompute the force.\n\nIt is 4 N.",
    ] {
        let questions = asked(&format!("## Question 1\n\n{body}\n"));
        let shown = &questions[0].shown;
        assert!(
            shown.contains("Compute the force") && !shown.contains(" N."),
            "{shown}"
        );
    }
}

#[gpui::test]
async fn a_second_restart_keeps_an_unseen_answer_covered(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    for _ in 0..3 {
        tap("space", cx);
    }
    assert!(page(&note, cx).contains("namely"));
    let file_system = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    });
    desk.close(note, cx);
    let path = Path::new(path!("/notes/note.md")).to_path_buf();
    file_system
        .atomic_write(
            path,
            HEADINGS
                .replace("## Question 1", "## Question 8")
                .replace("State the equation", "Explain the law"),
        )
        .await
        .expect("change the question");
    for restart in 1..=2 {
        let note = desk.open("note.md", cx).await;
        let shown = page(&note, cx);
        assert!(
            takes_exam(&note, cx) && !shown.contains("namely"),
            "restart {restart}: {shown}"
        );
        desk.close(note, cx);
    }
}

#[gpui::test]
async fn marks_go_with_the_exam_to_the_other_window(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let first = desk.read("note.md", cx).await;
    let mut app = cx.cx.clone();
    let (second, other) = Desk::window(files(&desk, cx), &mut app).await;
    let note = second.read("note.md", other).await;
    begin(cx);
    for _ in 0..4 {
        tap("space", cx);
    }
    assert!(page(&first, cx).contains("second zero"));
    tap("tab", cx);
    assert!(is_drawn(DIFFERED, cx));
    desk.close(first, cx);
    draw(other);
    assert!(page(&note, other).contains("second zero"));
    assert!(is_drawn(DIFFERED, other), "the mark is still there");
    second.close(note, other);
    let note = second.open("note.md", other).await;
    assert!(page(&note, other).contains("second zero"));
    assert!(is_drawn(DIFFERED, other), "and it is kept");
}

#[gpui::test]
async fn putting_the_clock_back_cannot_restart_a_finished_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    set_clock(46 * MINUTE, cx);
    wait(Duration::from_secs(30), cx);
    assert!(is_drawn(LINE, cx));
    desk.close(note, cx);
    set_clock(10 * MINUTE, cx);
    let note = desk.open("note.md", cx).await;
    assert!(
        takes_exam(&note, cx) && is_drawn(LINE, cx),
        "time was already up"
    );
    tap("space", cx);
    assert!(page(&note, cx).contains("namely"));
}

#[gpui::test]
async fn study_keys_keep_the_proposed_time(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    desk.read("note.md", cx).await;
    cx.dispatch_action(AnExam);
    draw(cx);
    cx.simulate_keystrokes("4 5");
    draw(cx);
    for system in ["linux", "windows", "macos"] {
        cx.update(|_, cx| {
            let path = format!("keymaps/default-{system}.json");
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(&path, cx)
                .expect("the shipped keys");
            cx.clear_key_bindings();
            cx.bind_keys(keys);
        });
        let keys = if system == "macos" {
            "cmd-e cmd-n cmd-w ctrl-tab f9 cmd-p"
        } else {
            "ctrl-e ctrl-n ctrl-w ctrl-tab f9 ctrl-p"
        };
        cx.simulate_keystrokes(keys);
        draw(cx);
        let text = desk.workspace.read_with(cx, |workspace, cx| {
            let prompt = workspace.active_modal::<crate::prompt::Prompt>(cx)?;
            Some(prompt.read(cx).input().read(cx).text(cx))
        });
        assert_eq!(text.as_deref(), Some("45"), "{system}");
    }
}

async fn two_columns(
    cx: &mut TestAppContext,
) -> (Desk, Entity<Editor>, Entity<Editor>, &mut VisualTestContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    begin(cx);
    tap("space", cx);
    cx.dispatch_action(workspace::SplitRight::default());
    for _ in 0..6 {
        draw(cx);
    }
    let second = desk.workspace.read_with(cx, |workspace, cx| {
        workspace
            .items_of_type::<Editor>(cx)
            .find(|view| *view != first)
            .expect("second view")
    });
    assert!(!page(&second, cx).contains("namely"));
    (desk, first, second, cx)
}

#[gpui::test]
async fn writing_in_the_second_column_cannot_expose_an_answer(cx: &mut TestAppContext) {
    let (_desk, first, second, cx) = two_columns(cx).await;
    cx.dispatch_action(ToggleReadingMode);
    for _ in 0..6 {
        draw(cx);
    }
    for note in [&first, &second] {
        let shown = page(note, cx);
        assert!(!shown.contains("namely"), "{shown}");
    }
}

#[test]
fn a_solution_in_another_section_does_not_expose_the_first_answer() {
    let text = "## Question 1\n\nHow warm is the bar?\n\n**Step 1, balance.** It is namely hot.\n\n## More\n\nIs it long?\n\n> [!success]- Solution\n> Yes.\n";
    let questions = asked(text);
    assert!(
        !questions[0].shown.contains("namely"),
        "{}",
        questions[0].shown
    );
}

#[gpui::test]
async fn closing_a_column_releases_its_exam_even_if_history_keeps_the_editor(
    cx: &mut TestAppContext,
) {
    let (desk, first, second, cx) = two_columns(cx).await;
    desk.workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&first, true, true, window, cx);
    });
    draw(cx);
    desk.close(first.clone(), cx);
    for _ in 0..4 {
        draw(cx);
    }
    tap("escape", cx);
    tap("escape", cx);
    let ends = [takes_exam(&first, cx), takes_exam(&second, cx)];
    assert_eq!(
        ends,
        [false, false],
        "the closed column has no exam of its own"
    );
}

// --- What the exercise needs, and what answers it ---

fn table(rows: &[&str]) -> String {
    let columns = rows[0].matches('|').count() - 1;
    let mut lines: Vec<String> = rows.iter().map(|row| row.to_string()).collect();
    lines.insert(1, format!("|{}", " --- |".repeat(columns)));
    lines.join("\n")
}

/// The table must show with the question, and the sentence after it must not.
#[test]
fn a_table_of_what_is_given_shows() {
    let mut covered = Vec::new();
    for (question, rows) in [
        (
            "Determine the stress in each layer.",
            &[
                "| Layer | Thickness | Force |",
                "| 1 | 2 mm | 3 kN |",
                "| 2 | 4 mm | 5 kN |",
            ][..],
        ),
        (
            "Calculer la contrainte dans chaque barre.",
            &[
                "| Barre | Effort | Section |",
                "| 1 | 35 kN | 20 mm² |",
                "| 2 | 60 kN | 30 mm² |",
            ],
        ),
        (
            "Compute the thermal resistance of the steel wall.",
            &[
                "| Material | Conductivity |",
                "| Steel | 45 |",
                "| Brick | 0.8 |",
            ],
        ),
        (
            "Find the pressure at point 2.",
            &[
                "| Point | Pressure | Temperature |",
                "| 1 | 3 bar | 20 |",
                "| 2 | ? | 80 |",
            ],
        ),
        (
            "Find the maximum stress in the beam.",
            &[
                "| Quantity | Value |",
                "| Maximum load | 5 kN |",
                "| Length | 2 m |",
            ],
        ),
        (
            "Find the total mass of the assembly.",
            &["| Part | Mass |", "| Frame | 3 kg |", "| Cover | 5 kg |"],
        ),
        (
            "Find the average speed of the car.",
            &["| Time (s) | Speed (m/s) |", "| 1 | 3 |", "| 2 | 5 |"],
        ),
        (
            "Show that the steel bar holds.",
            &[
                "| Quantity | Value |",
                "| Force | 16 kN |",
                "| Steel strength | 235 MPa |",
            ],
        ),
        (
            "Find the temperature change of the block.",
            &[
                "| Quantity | Value |",
                "| Temperature | 20 °C |",
                "| Heat | 500 J |",
            ],
        ),
        (
            "Find the enthalpy at 6 bar by interpolation.",
            &[
                "| Pressure (bar) | Enthalpy |",
                "| 5 | 2748 |",
                "| 8 | 2763 |",
            ],
        ),
        (
            "Calculer la masse d’une poutre en acier.",
            &["| Matériau | Masse volumique |", "| acier | 7800 |"],
        ),
    ] {
        let table = table(rows);
        let note = format!("## Question 1\n\n{question}\n\n{table}\n\nThe sum is namely 7.\n");
        let shown = &asked(&note)[0].shown;
        assert!(!shown.contains("namely"), "{shown}");
        if !shown.contains(&table) {
            covered.push(question);
        }
    }
    assert!(covered.is_empty(), "the data is covered: {covered:#?}");
}

#[test]
fn a_list_of_what_is_given_shows() {
    for (question, list) in [
        (
            "Find the pressure drop along the pipe.",
            "- pressure at the inlet: 3 bar\n- length: 40 m",
        ),
        (
            "Deduce the heat $c$ for one kilogram.",
            "- mass: $m = 2$ kg\n- heat: $Q = 500$ J",
        ),
        (
            "Find the temperature after the compression.",
            "- temperature before: 300 K\n- ratio: 8",
        ),
    ] {
        let note = format!("## Question 1\n\n{question}\n\n{list}\n\nIt is namely 7.\n");
        let shown = &asked(&note)[0].shown;
        assert!(shown.contains(list) && !shown.contains("namely"), "{shown}");
    }
}

#[test]
fn a_table_or_a_list_that_answers_is_covered() {
    let shows = |question: &str, answer: &str| {
        let note = format!("## Question 1\n\n{question}\n\n{answer}\n");
        asked(&note)[0].shown.contains("namely")
    };
    let mut told = Vec::new();
    for (question, rows) in [
        (
            "Find $\\sigma$ in each bar.",
            &[
                "| Bar | $\\sigma$ (MPa) |",
                "| 1 | 35 namely |",
                "| 2 | 60 namely |",
            ][..],
        ),
        (
            "Find the forces in the bars.",
            &[
                "| Bar | Force |",
                "| AB | 35 namely |",
                "| BC | 60 namely |",
            ],
        ),
        (
            "Calculer les contraintes dans les barres.",
            &["| Barre | Contrainte (MPa) |", "| AB | 35 namely |"],
        ),
        (
            "For each bar, find the force.",
            &[
                "| Bar | Force (kN) |",
                "| 1 | 35 namely |",
                "| 2 | 36 namely |",
            ],
        ),
        (
            "What is the pressure at the inlet? Justify your answer.",
            &["| Place | Pressure |", "| inlet | 35 namely |"],
        ),
        (
            "What is the pressure at the inlet and at the outlet?",
            &[
                "| Place | Value |",
                "| inlet | 3 namely |",
                "| outlet | 2 namely |",
            ],
        ),
        (
            "Find the force.",
            &["| Force | 35 namely |", "| Area | 2 m² |"],
        ),
        (
            "Find $F$ for each $x$.",
            &["| $x$ | 1 | 2 |", "| $F$ | 3 | 4 namely |"],
        ),
        (
            "Find the stresses in the shaft.",
            &[
                "| Quantity | Value |",
                "| Shear stress | 3 namely |",
                "| Normal stress | 2 namely |",
            ],
        ),
    ] {
        if shows(question, &table(rows)) {
            told.push(question);
        }
    }
    let list = "- shear stress: 35 namely\n- normal stress: 36 namely";
    if shows("Find the stresses in the shaft.", list) {
        told.push("a list");
    }
    assert!(told.is_empty(), "the answer shows: {told:#?}");
}

#[test]
fn a_step_of_the_work_is_not_a_new_request() {
    for work in [
        "The speed is namely 3 m/s.\n\nCompute the area of the front: namely 2 m².",
        "We write the balance, namely.\n\nFind the constant from the end, namely zero.",
        "It is namely 3 N.\n\nCalculate the area: $A = 2$ namely.",
    ] {
        let note = format!("## Question 1\n\nCompute the drag of the car.\n\n{work}\n");
        let shown = &asked(&note)[0].shown;
        assert!(!shown.contains("namely"), "{shown}");
    }
}

#[test]
fn what_stands_under_a_heading_for_data_shows() {
    for (heading, given, solution) in [
        ("Data", "- $E = 210$ GPa\n- $L = 2$ m", "### Solution"),
        (
            "Data",
            "| Load | Section |\n| --- | --- |\n| 3 kN | 20 mm² |",
            "### Working",
        ),
        (
            "Given values",
            "The bar is 2 m long.\n\nIt weighs nothing.",
            "### Solution",
        ),
        ("Figure", "![[bar.png]]", "### Solution"),
        ("Données", "$E = 210$ GPa et $L = 2$ m.", "### Correction"),
        ("Data", "- length: 2 m", ""),
    ] {
        let note = format!(
            "## Exercise 3\n\nFind the elongation of the bar.\n\n### {heading}\n\n{given}\n\n\
             {solution}\n\nThe sum is namely 7.\n"
        );
        let questions = asked(&note);
        let shown = &questions[0].shown;
        assert!(
            shown.contains(given) && !shown.contains("namely"),
            "{shown}"
        );
        assert!(questions[0].answer.contains("namely"));
    }
    let note = "## Exercise 3\n\nState the assumptions.\n\n### Assumptions\n\n\
                It is namely rigid.\n\n### Solution\n\nIt is namely 7.\n";
    assert!(!asked(note)[0].shown.contains("namely"));
    let note = "## Exercise 3\n\nFind the elongation.\n\n### Data analysis\n\nIt is namely 7.\n";
    assert!(!asked(note)[0].shown.contains("namely"));
}

#[test]
fn every_assumption_shows_by_its_name_on_a_line_of_its_own() {
    const NAMES: [&str; 5] = [
        "Open to the air",
        "Wide barrel",
        "No friction",
        "Steady jet",
        "No leaks",
    ];
    let with_formula = "The surface hardly moves, so $v_1 \\approx 0$.";
    let in_words = "The water loses nothing on its way.";
    let mut wrong = Vec::new();
    for (count, explained, title) in [1, 3, 5]
        .into_iter()
        .flat_map(|count| [(count, with_formula), (count, in_words)])
        .flat_map(|(count, explained)| {
            [
                (count, explained, "Assumptions"),
                (count, explained, "Given"),
            ]
        })
    {
        let items: Vec<String> = (1..=count)
            .zip(NAMES)
            .map(|(at, name)| format!("{at}. **{name}.**"))
            .collect();
        let list: Vec<String> = items
            .iter()
            .map(|item| format!("{item} {explained}"))
            .collect();
        let note = format!(
            "## Problem statement\n\nWater runs.\n\n- **(a)** Find the speed.\n\
             - **(b)** Find the time.\n\n## {title}\n\n{}\n\n## (a) The speed\n\n\
             It is 3.\n\n## (b) The time\n\nIt is 4.\n",
            list.join("\n")
        );
        for question in find(&note) {
            let part = question.part.as_deref().unwrap_or_default();
            let lists = crate::questions::given_lists(&note, &question.shown);
            let answered = [&question.shown[..], &question.answer[..], &lists[..]].concat();
            for (when, shown, listed) in [
                ("asked", &question.shown, &items),
                ("answered", &answered, &list),
            ] {
                let mut page = note.clone();
                for hidden in crate::questions::all_but(&note, shown).into_iter().rev() {
                    page.replace_range(hidden, "");
                }
                let heading = (when == "answered").then(|| format!("## ({part}) "));
                let lost: Vec<&str> = listed
                    .iter()
                    .chain(&heading)
                    .filter(|start| !page.lines().any(|line| line.starts_with(start.as_str())))
                    .map(String::as_str)
                    .collect();
                if when == "asked" && page.contains(with_formula) {
                    wrong.push(format!("{title} {count} {part}: the explanation shows"));
                }
                if !lost.is_empty() {
                    wrong.push(format!(
                        "{title} {count} {explained:.9} {part} {when}: {lost:?}"
                    ));
                }
            }
        }
    }
    // What stands under the question, a name in it, and whether that shows while it is asked.
    let boxed = "\n\n> [!info] Assumptions\n> 1. **Open to the air.** Both ends.\n\
                 > 2. **No friction.** Nothing is lost.\n";
    let listed = "Find the speed.\n\n### Assumptions\n\n1. **Open to the air.** Both ends.\n\n";
    let solved = "1. **Speed is 4 m/s.** By the balance.\n";
    for (under, name, shows) in [
        (
            format!("Find the speed.\n\nBy the balance it is 3 m/s.{boxed}"),
            "No friction",
            true,
        ),
        (
            format!("Find the speed with these assumptions.{boxed}"),
            "No friction",
            true,
        ),
        (
            format!("State the assumptions.{boxed}"),
            "No friction",
            false,
        ),
        (
            format!("{listed}### Solution\n\n{solved}"),
            "Speed is",
            false,
        ),
        (
            format!("{listed}We put in the balance.\n\n{solved}"),
            "Speed is",
            false,
        ),
        (
            format!("{listed}$$\nh = 1\n$$\n\n2. **No friction.** Nothing is lost.\n"),
            "No friction",
            true,
        ),
    ] {
        let note = format!("## Question 1\n\n{under}");
        if asked(&note)[0].shown.contains(name) != shows {
            wrong.push(format!("{under:?}: {name} shows is not {shows}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_drawing_that_was_asked_for_is_covered() {
    for (question, is_given) in [
        ("Sketch the bending moment diagram.", false),
        (
            "Sketch the bending moment along the beam. Justify it.",
            false,
        ),
        ("Draw the forces on the figure below.", true),
    ] {
        let note = format!("## Question 1\n\n{question}\n\n![[beam.svg]]\n");
        let shown = &asked(&note)[0].shown;
        assert_eq!(shown.contains("beam.svg"), is_given, "{shown}");
    }
}

// --- An exam over time ---

#[gpui::test]
async fn escape_in_a_column_that_was_there_before_the_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    cx.dispatch_action(workspace::SplitRight::default());
    for _ in 0..6 {
        draw(cx);
    }
    let second = desk.workspace.read_with(cx, |workspace, cx| {
        let mut views = workspace.items_of_type::<Editor>(cx);
        views.find(|view| *view != first).expect("second view")
    });
    desk.workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&first, true, true, window, cx);
    });
    draw(cx);
    begin(cx);
    for _ in 0..3 {
        draw(cx);
    }
    assert!(takes_exam(&first, cx) && !page(&second, cx).contains("namely"));
    desk.workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&second, true, true, window, cx);
    });
    draw(cx);
    assert!(takes_exam(&second, cx), "no second exam begins here");
    tap("escape", cx);
    tap("escape", cx);
    assert!(
        !takes_exam(&first, cx),
        "Escape ends what covers this column"
    );
    // Another one, begun in this column.
    begin(cx);
    for _ in 0..3 {
        draw(cx);
    }
    assert!(!page(&first, cx).contains("namely"));
    assert!(takes_exam(&first, cx) && takes_exam(&second, cx));
}

#[gpui::test]
async fn the_exam_goes_on_in_the_column_that_is_left(cx: &mut TestAppContext) {
    let (desk, first, second, cx) = two_columns(cx).await;
    desk.workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&first, true, true, window, cx);
    });
    draw(cx);
    desk.close(first, cx);
    for _ in 0..6 {
        draw(cx);
    }
    let shown = page(&second, cx);
    assert!(takes_exam(&second, cx), "{shown}");
    assert!(
        shown.contains("Compute the diffusivity") && !shown.contains("namely"),
        "{shown}"
    );
}

#[gpui::test]
async fn escape_still_ends_the_exam_after_its_tab_was_moved(cx: &mut TestAppContext) {
    let (desk, first, second, cx) = two_columns(cx).await;
    desk.workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&first, true, true, window, cx);
        let from = workspace.active_pane().clone();
        let to = workspace.split_pane(from.clone(), workspace::SplitDirection::Down, window, cx);
        workspace::move_item(&from, &to, first.entity_id(), 0, true, window, cx);
    });
    for _ in 0..6 {
        draw(cx);
    }
    desk.workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&second, true, true, window, cx);
    });
    for _ in 0..3 {
        draw(cx);
    }
    assert!(takes_exam(&first, cx) && !page(&second, cx).contains("namely"));
    tap("escape", cx);
    tap("escape", cx);
    assert!(!takes_exam(&first, cx), "Escape reaches the exam");
}

fn files(desk: &Desk, cx: &mut VisualTestContext) -> Arc<dyn fs::Fs> {
    desk.workspace.read_with(cx, |workspace, cx| {
        workspace.project().read(cx).fs().clone()
    })
}

#[gpui::test]
async fn a_note_that_is_renamed_keeps_its_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    let files = files(&desk, cx);
    let (from, to) = (path!("/notes/note.md"), path!("/notes/other.md"));
    files
        .rename(from.as_ref(), to.as_ref(), Default::default())
        .await
        .expect("rename the note");
    for _ in 0..3 {
        draw(cx);
    }
    for _ in 0..4 {
        tap("space", cx);
    }
    tap("tab", cx);
    assert!(page(&note, cx).contains("second zero") && is_drawn(DIFFERED, cx));
    desk.close(note, cx);
    let note = desk.open("other.md", cx).await;
    assert!(takes_exam(&note, cx), "the exam goes on under the new name");
    assert!(page(&note, cx).contains("second zero"));
    assert!(is_drawn(DIFFERED, cx), "what was marked is marked still");
    tap("escape", cx);
    desk.close(note, cx);
    set_clock(DAY, cx);
    let note = desk.open("other.md", cx).await;
    let is_covered = note.update(cx, |note, cx| covered_from(note, cx).is_some());
    assert!(
        !takes_exam(&note, cx) && is_covered,
        "it comes back the next day"
    );
}

#[gpui::test]
async fn marks_of_an_exam_are_kept_when_another_began_elsewhere(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let first = desk.read("note.md", cx).await;
    let mut app = cx.cx.clone();
    let (second, other) = Desk::window(files(&desk, cx), &mut app).await;
    let note = second.read("note.md", other).await;
    begin(cx);
    for _ in 0..4 {
        tap("space", cx);
    }
    tap("tab", cx);
    assert!(
        is_drawn(LINE, cx),
        "it says that the note opens here tomorrow"
    );
    tap("escape", cx);
    begin(other);
    tap("escape", other);
    tap("escape", other);
    second.close(note, other);
    desk.close(first, cx);
    set_clock(DAY, cx);
    let note = desk.open("note.md", cx).await;
    let is_covered = note.update(cx, |note, cx| covered_from(note, cx).is_some());
    assert!(is_covered, "the marked question is asked again");
}

#[gpui::test]
async fn an_exam_is_the_same_after_two_restarts_in_every_stage(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    // Presses of Space, and whether the last answer is marked. Each is closed for some time.
    for (stage, presses, is_marked) in [
        ("first", 0, false),
        ("second", 1, false),
        ("last", 2, false),
        ("last, said", 3, false),
        ("first answer", 4, false),
        ("first answer, marked", 4, true),
        ("last answer, marked", 6, true),
    ] {
        let note = desk.read("note.md", cx).await;
        begin(cx);
        for _ in 0..presses {
            tap("space", cx);
        }
        if is_marked {
            tap("tab", cx);
        }
        let before = (page(&note, cx), is_drawn(DIFFERED, cx));
        desk.close(note, cx);
        for restart in 1..=2 {
            let note = desk.open("note.md", cx).await;
            assert!(takes_exam(&note, cx), "{stage}, restart {restart}");
            let after = (page(&note, cx), is_drawn(DIFFERED, cx));
            assert_eq!(before, after, "{stage}, restart {restart}");
            desk.close(note, cx);
        }
        desk.open("note.md", cx).await;
        tap("escape", cx);
        tap("escape", cx);
        cx.dispatch_action(workspace::CloseActiveItem::default());
        draw(cx);
    }
}

#[gpui::test]
async fn an_exam_whose_time_ran_out_is_over_after_every_restart(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("space", cx);
    desk.close(note, cx);
    // Three questions make 45 minutes.
    set_clock(50 * MINUTE, cx);
    for _ in 0..2 {
        let note = desk.open("note.md", cx).await;
        assert!(takes_exam(&note, cx) && is_drawn(LINE, cx));
        let shown = page(&note, cx);
        assert!(
            shown.contains("how far") && !shown.contains("namely"),
            "{shown}"
        );
        desk.close(note, cx);
        // The clock is put back.
        set_clock(10 * MINUTE, cx);
    }
}

/// One result or data table per problem. Count each exercise at most once.
#[test]
fn tables_on_engineering_sheets() {
    enum Table {
        GivenBefore,
        GivenAfter,
        Filled,
    }
    use Table::*;
    let problems = [
        (
            "tie rods",
            "Two tie rods carry the loads shown.",
            "Calculate the stress in each rod.",
            &[
                "| Rod | Load (kN) | Area (mm²) |",
                "| AB | 32 | 160 |",
                "| BC | 18 | 120 |",
            ][..],
            GivenBefore,
        ),
        (
            "beam reactions",
            "A simply supported beam carries a central load of 18 kN.",
            "Calculate the reactions at A and B.",
            &["| Support | Reaction (kN) |", "| A | 9 |", "| B | 9 |"],
            Filled,
        ),
        (
            "treillis",
            "Les barres sont articulées aux nœuds.",
            "Calculer les efforts dans les barres et compléter le tableau.",
            &["| Barre | Effort (kN) |", "| AB | 14 |", "| BC | −8 |"],
            Filled,
        ),
        (
            "tensile test",
            "A round coupon is tested in tension.",
            "Determine the Young's modulus from the table.",
            &[
                "| Strain | Stress (MPa) |",
                "| 0.0005 | 100 |",
                "| 0.001 | 200 |",
            ],
            GivenAfter,
        ),
        (
            "torsion",
            "The shaft transmits 450 Nm at constant speed.",
            "Find the shear stress at the outer surface.",
            &[
                "| Section | Shear stress (MPa) |",
                "| A | 57.3 |",
                "| B | 28.6 |",
            ],
            Filled,
        ),
        (
            "traction",
            "La section initiale est de 80 mm².",
            "Calculer la contrainte normale $\\sigma$ pour chaque essai.",
            &["| Essai | $\\sigma$ [MPa] |", "| 1 | 125 |", "| 2 | 250 |"],
            Filled,
        ),
        (
            "insulation",
            "A wall consists of two layers in series.",
            "Determine the thermal resistance of each layer.",
            &[
                "| Layer | Thickness (mm) | Conductivity (W/mK) |",
                "| Brick | 180 | 0.72 |",
                "| Wool | 60 | 0.04 |",
            ],
            GivenAfter,
        ),
        (
            "compressor",
            "Air passes through a two-stage compressor.",
            "Calculate the outlet temperature of each stage.",
            &[
                "| Stage | Outlet temperature (K) |",
                "| Low pressure | 395 |",
                "| High pressure | 448 |",
            ],
            Filled,
        ),
        (
            "cycle",
            "Un gaz parfait décrit un cycle fermé.",
            "Calculer la pression à chaque état.",
            &["| État | Pression (bar) |", "| A | 1.2 |", "| B | 4.8 |"],
            Filled,
        ),
        (
            "steam",
            "The turbine operates at steady state.",
            "Find the specific work of the turbine.",
            &[
                "| Station | Enthalpy (kJ/kg) |",
                "| Inlet | 3210 |",
                "| Outlet | 2680 |",
            ],
            GivenBefore,
        ),
        (
            "pump",
            "The pump supplies two branches in parallel.",
            "Calculate the flow rate in each branch. Enter your results in the table.",
            &[
                "| Branch | Flow rate (L/s) |",
                "| North | 12 |",
                "| South | 8 |",
            ],
            Filled,
        ),
        (
            "conduite",
            "L'eau s'écoule en régime permanent.",
            "Calculer la perte de charge entre A et B.",
            &[
                "| Point | Pression (kPa) | Altitude (m) |",
                "| A | 312 | 4 |",
                "| B | 180 | 6 |",
            ],
            GivenBefore,
        ),
        (
            "venturi",
            "Water flows through a horizontal Venturi.",
            "Find the pressure at station 2.",
            &[
                "| Station | Pressure (kPa) | Speed (m/s) |",
                "| 1 | 220 | 2 |",
                "| 2 | ? | 8 |",
            ],
            GivenAfter,
        ),
        (
            "shaft power",
            "A motor drives a centrifugal pump.",
            "Find the torque. Then calculate the shaft power.",
            &[
                "| Speed (rpm) | Torque (Nm) | Shaft power (kW) |",
                "| 1500 | 32 | 5.03 |",
            ],
            Filled,
        ),
        (
            "column",
            "An aluminium column is pinned at both ends.",
            "Find the critical load for each length.",
            &[
                "| Length (m) | Critical load (kN) |",
                "| 1.5 | 24 |",
                "| 2.0 | 13.5 |",
            ],
            Filled,
        ),
    ];
    let mut leaked = Vec::new();
    let mut hidden = Vec::new();
    for (name, intro, request, rows, kind) in problems {
        let grid = table(rows);
        let body = if matches!(kind, GivenBefore) {
            format!("{grid}\n\n{request}")
        } else {
            format!("{request}\n\n{grid}")
        };
        let note = format!("## Question 1\n\n{intro}\n\n{body}\n");
        let questions = asked(&note);
        assert!(!questions.is_empty(), "{name}");
        let shows = |line: &str| {
            questions
                .iter()
                .any(|question| question.shown.contains(line))
        };
        match kind {
            GivenBefore | GivenAfter if !shows(&grid) => hidden.push(name),
            Filled if rows[1..].iter().any(|row| shows(row)) => leaked.push(name),
            _ => {}
        }
    }
    assert!(
        leaked.is_empty() && hidden.is_empty(),
        "answers shown {leaked:?}, data covered {hidden:?}"
    );
}

fn activate_column(desk: &Desk, note: &Entity<Editor>, cx: &mut VisualTestContext) {
    desk.workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(note, true, true, window, cx);
    });
    draw(cx);
}

#[gpui::test]
async fn closing_columns_keeps_the_live_question(cx: &mut TestAppContext) {
    let (desk, first, second, cx) = two_columns(cx).await;
    cx.dispatch_action(workspace::SplitRight::default());
    for _ in 0..5 {
        draw(cx);
    }
    let third = desk.workspace.read_with(cx, |workspace, cx| {
        workspace
            .items_of_type::<Editor>(cx)
            .find(|view| *view != first && *view != second)
            .expect("third")
    });
    activate_column(&desk, &first, cx);
    desk.close(first, cx);
    for column in [&second, &third] {
        let shown = page(column, cx);
        assert!(
            takes_exam(column, cx) && shown.contains("Compute") && !shown.contains("namely"),
            "{shown}"
        );
    }
    activate_column(&desk, &third, cx);
    desk.close(third, cx);
    activate_column(&desk, &second, cx);
    assert!(!page(&second, cx).contains("namely"));
    cx.dispatch_action(suzuri_stand::TheStand);
    draw(cx);
    assert!(!is_drawn("stand", cx));
    set_clock(46 * MINUTE, cx);
    wait(Duration::from_secs(30), cx);
    assert!(is_drawn(LINE, cx) && !page(&second, cx).contains("namely"));
    desk.close(second, cx);
    let note = desk.open("note.md", cx).await;
    assert!(takes_exam(&note, cx) && !page(&note, cx).contains("namely"));
    tap("escape", cx);
    assert!(!takes_exam(&note, cx));
}

#[gpui::test]
async fn the_remaining_column_keeps_the_unrecognised_note_covered(cx: &mut TestAppContext) {
    let (desk, first, second, cx) = two_columns(cx).await;
    activate_column(&desk, &first, cx);
    first.update(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().expect("one note");
        buffer.update(cx, |buffer, cx| buffer.set_text("It is namely large.", cx));
    });
    draw(cx);
    assert!(!page(&second, cx).contains("namely"));
    desk.close(first, cx);
    assert!(
        takes_exam(&second, cx) && !page(&second, cx).contains("namely"),
        "{}",
        page(&second, cx)
    );
    tap("escape", cx);
    tap("escape", cx);
    assert!(!takes_exam(&second, cx));
}

#[gpui::test]
async fn the_column_beside_it_takes_the_exam_before_another_window(cx: &mut TestAppContext) {
    let (desk, first, second, cx) = two_columns(cx).await;
    let mut app = cx.cx.clone();
    let (other, there) = Desk::window(files(&desk, cx), &mut app).await;
    let third = other.read("note.md", there).await;
    activate_column(&desk, &first, cx);
    desk.close(first, cx);
    activate_column(&desk, &second, cx);
    // Only the view that has the exam draws its thread.
    assert!(is_drawn(THREAD, cx) && !is_drawn(THREAD, there));
    let shown = page(&second, cx);
    assert!(
        takes_exam(&second, cx) && shown.contains("Compute") && !shown.contains("namely"),
        "{shown}"
    );
    assert!(takes_exam(&third, there) && !page(&third, there).contains("namely"));
    tap("escape", cx);
    tap("escape", cx);
    assert!(!takes_exam(&second, cx) && !takes_exam(&third, there));
    assert!(page(&third, there).contains("namely"));
}

#[gpui::test]
async fn a_closed_follower_cannot_take_back_the_exam(cx: &mut TestAppContext) {
    let (desk, first, second, cx) = two_columns(cx).await;
    desk.close(second.clone(), cx);
    assert!(takes_exam(&first, cx) && !page(&first, cx).contains("namely"));
    desk.close(first, cx);
    let reopened = desk.open("note.md", cx).await;
    assert!(takes_exam(&reopened, cx) && !takes_exam(&second, cx));
    tap("escape", cx);
    tap("escape", cx);
    assert!(page(&reopened, cx).contains("namely"));
}

#[gpui::test]
async fn closing_the_exam_window_leaves_the_saved_exam_in_the_other(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    begin(cx);
    tap("space", cx);
    let mut app = cx.cx.clone();
    let (other, there) = Desk::window(files(&desk, cx), &mut app).await;
    let second = other.read("note.md", there).await;
    assert!(!page(&second, there).contains("namely"));
    drop(first);
    cx.update(|window, _| window.remove_window());
    draw(there);
    let shown = page(&second, there);
    assert!(
        shown.contains("Compute") && !shown.contains("namely"),
        "{shown}"
    );
    tap("escape", there);
    tap("escape", there);
    assert!(page(&second, there).contains("namely"));
}

#[gpui::test]
async fn escape_in_the_other_window_of_a_saved_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    begin(cx);
    let mut app = cx.cx.clone();
    let (other, there) = Desk::window(files(&desk, cx), &mut app).await;
    let second = other.read("note.md", there).await;
    assert!(!page(&second, there).contains("namely"));
    tap("escape", there);
    assert!(!page(&second, there).contains("namely"));
    tap("escape", there);
    assert!(!takes_exam(&first, cx));
    assert!(page(&second, there).contains("namely"));
}

#[gpui::test]
async fn the_window_open_before_the_exam_can_also_take_over(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    let mut app = cx.cx.clone();
    let (other, there) = Desk::window(files(&desk, cx), &mut app).await;
    let second = other.read("note.md", there).await;
    begin(cx);
    tap("space", cx);
    draw(there);
    assert!(!page(&second, there).contains("namely"));
    desk.close(first, cx);
    draw(there);
    let shown = page(&second, there);
    assert!(
        shown.contains("Compute") && !shown.contains("namely"),
        "{shown}"
    );
    tap("escape", there);
    tap("escape", there);
    assert!(page(&second, there).contains("namely"));
}

#[gpui::test]
async fn two_windows_that_ask_for_an_exam_share_one(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    let mut app = cx.cx.clone();
    let (other, there) = Desk::window(files(&desk, cx), &mut app).await;
    let second = other.read("note.md", there).await;
    // Both windows ask how long before either begins.
    cx.dispatch_action(AnExam);
    draw(cx);
    there.dispatch_action(AnExam);
    draw(there);
    tap("enter", cx);
    tap("enter", there);
    tap("space", cx);
    let shown = [page(&first, cx), page(&second, there)];
    // No page is left that Escape does not open.
    for _ in 0..4 {
        tap("escape", cx);
    }
    assert!(page(&first, cx).contains("namely"));
    assert!(!takes_exam(&first, cx) && !takes_exam(&second, there));
    assert!(page(&second, there).contains("namely"));
    for shown in shown {
        assert!(
            shown.contains("Compute") && !shown.contains("namely"),
            "{shown}"
        );
    }
}

#[gpui::test]
async fn an_exam_that_covers_nothing_goes_on_in_the_other_view(cx: &mut TestAppContext) {
    let whole = "## Question 1\n\nState the first law.";
    let (desk, cx) = Desk::new(&[("note.md", whole), ("other.md", ORDINARY)], cx).await;
    let first = desk.read("note.md", cx).await;
    let mut app = cx.cx.clone();
    let (other, there) = Desk::window(files(&desk, cx), &mut app).await;
    let second = other.read("note.md", there).await;
    begin(cx);
    draw(there);
    assert!(takes_exam(&second, there));
    desk.close(first, cx);
    draw(there);
    tap("escape", there);
    tap("escape", there);
    assert!(!takes_exam(&second, there), "Escape ends it here");

    // The same when the whole window goes.
    let first = desk.read("note.md", cx).await;
    begin(cx);
    draw(there);
    assert!(takes_exam(&second, there));
    drop(first);
    cx.update(|window, _| window.remove_window());
    draw(there);
    tap("escape", there);
    tap("escape", there);
    assert!(!takes_exam(&second, there), "Escape ends it here");
}

#[gpui::test(iterations = 10)]
async fn a_rename_leaves_the_exam_where_it_is(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    let mut app = cx.cx.clone();
    let files = files(&desk, cx);
    let (other, there) = Desk::window(files.clone(), &mut app).await;
    let second = other.read("note.md", there).await;
    begin(cx);
    tap("space", cx);
    draw(there);
    let (from, to) = (path!("/notes/note.md"), path!("/notes/other.md"));
    files
        .rename(from.as_ref(), to.as_ref(), Default::default())
        .await
        .expect("rename the note");
    // The two windows do not hear of it at the same moment.
    let mut leaked = Vec::new();
    loop {
        let goes_on = cx.executor().tick();
        for (name, shown) in [
            ("first", page(&first, cx)),
            ("second", page(&second, there)),
        ] {
            if shown.contains("namely") {
                leaked.push(name);
            }
        }
        if !goes_on {
            break;
        }
    }
    draw(cx);
    draw(there);
    assert!(leaked.is_empty(), "{leaked:?}");
    assert!(takes_exam(&first, cx) && takes_exam(&second, there));
    tap("escape", cx);
    tap("escape", cx);
    assert!(!takes_exam(&first, cx) && !takes_exam(&second, there));
    assert!(page(&first, cx).contains("namely") && page(&second, there).contains("namely"));
}

#[gpui::test]
async fn escape_works_in_a_view_opened_through_a_link(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    files(&desk, cx)
        .create_symlink(
            path!("/notes/link.md").as_ref(),
            path!("/notes/note.md").into(),
        )
        .await
        .expect("a link");
    draw(cx);
    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("space", cx);
    let link = desk.open("link.md", cx).await;
    assert!(!page(&link, cx).contains("namely"));
    tap("escape", cx);
    tap("escape", cx);
    assert!(!takes_exam(&note, cx));
    assert!(page(&link, cx).contains("namely") && page(&note, cx).contains("namely"));
}

mod chat {
    use super::*;
    use gpui::AppContext as _;
    use gpui::{
        App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
        Pixels, Render, Styled as _, Window, div,
    };
    use pretty_assertions::assert_eq;
    use workspace::dock::{DockPosition, Panel, PanelEvent};

    struct Chat(FocusHandle);

    impl Focusable for Chat {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.0.clone()
        }
    }

    impl EventEmitter<PanelEvent> for Chat {}

    impl Render for Chat {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .track_focus(&self.0)
                .debug_selector(|| "chat-beside-note".into())
        }
    }

    impl Panel for Chat {
        fn persistent_name() -> &'static str {
            "AgentPanel"
        }
        fn panel_key() -> &'static str {
            "agent_panel"
        }
        fn position(&self, _: &Window, _: &App) -> DockPosition {
            DockPosition::Right
        }
        fn position_is_valid(&self, _: DockPosition) -> bool {
            true
        }
        fn set_position(&mut self, _: DockPosition, _: &mut Window, _: &mut Context<Self>) {}
        fn default_size(&self, _: &Window, _: &App) -> Pixels {
            px(340.)
        }
        fn icon(&self, _: &Window, _: &App) -> Option<ui::IconName> {
            None
        }
        fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
            None
        }
        fn toggle_action(&self) -> Box<dyn gpui::Action> {
            Box::new(workspace::CloseActiveDock)
        }
        fn activation_priority(&self) -> u32 {
            0
        }
    }

    #[gpui::test]
    async fn an_exam_closes_the_chat_beside_the_note(cx: &mut TestAppContext) {
        let (desk, cx) = Desk::new(&[("Rod.md", HEADINGS)], cx).await;
        let note = desk.read("Rod.md", cx).await;
        desk.workspace.update_in(cx, |workspace, window, cx| {
            let chat = cx.new(|cx| Chat(cx.focus_handle()));
            workspace.add_panel(chat, window, cx);
            workspace.focus_panel::<Chat>(window, cx);
        });
        draw(cx);
        assert!(is_drawn("chat-beside-note", cx));
        cx.simulate_click(point(px(300.), px(130.)), gpui::Modifiers::default());
        draw(cx);
        assert!(cx.update(|window, cx| note.focus_handle(cx).is_focused(window)));
        begin(cx);
        assert!(takes_exam(&note, cx));
        assert!(!is_drawn("chat-beside-note", cx));
        let open = |cx: &mut VisualTestContext| {
            desk.workspace.update_in(cx, |workspace, window, cx| {
                workspace.focus_panel::<Chat>(window, cx);
            });
            draw(cx);
        };
        open(cx);
        assert!(!is_drawn("chat-beside-note", cx));
        tap("escape", cx);
        tap("escape", cx);
        assert!(!takes_exam(&note, cx));
        open(cx);
        assert!(is_drawn("chat-beside-note", cx));
        assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), HEADINGS);
    }
}

fn click_words(name: &'static str, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .center();
    cx.simulate_click(at, gpui::Modifiers::none());
    draw(cx);
}

#[gpui::test]
async fn the_mouse_can_begin_an_exam_or_give_the_page_back(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    let before = view(&note, cx);
    cx.dispatch_action(AnExam);
    draw(cx);
    click_words("exam-cancel", cx);
    assert!(!is_drawn(PROMPT, cx));
    assert!(!takes_exam(&note, cx));
    assert_eq!(view(&note, cx), before);
    cx.dispatch_action(AnExam);
    draw(cx);
    click_words("exam-begin", cx);
    assert!(!is_drawn(PROMPT, cx));
    assert!(takes_exam(&note, cx));
    assert!(page(&note, cx).contains("flies"));
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), LIST);
}

fn right_click(at: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    draw(cx);
}

#[gpui::test]
async fn the_mouse_turns_the_exam_page_and_its_menu_asks_before_ending(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    let at = note.read_with(cx, |note, _| note.last_bounds().expect("page").center());
    cx.simulate_click(at, gpui::Modifiers::none());
    draw(cx);
    assert!(page(&note, cx).contains("comes"));
    right_click(at, cx);
    click_words("MENU_ITEM-Back", cx);
    assert!(page(&note, cx).contains("flies"));
    right_click(at, cx);
    assert!(!is_drawn("MENU_ITEM-Back", cx));
    click_words("MENU_ITEM-Next", cx);
    assert!(page(&note, cx).contains("comes"));
    right_click(at, cx);
    click_words("MENU_ITEM-End the exam…", cx);
    assert!(takes_exam(&note, cx) && is_drawn(LINE, cx));
    assert!(!page(&note, cx).contains("namely"));
    right_click(at, cx);
    click_words("MENU_ITEM-End the exam", cx);
    assert!(!takes_exam(&note, cx));
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), LIST);
}

#[gpui::test]
async fn the_mouse_can_use_the_foot_from_the_first_question(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    cx.simulate_resize(size(px(700.), px(900.)));
    begin(cx);
    click_words("exam-on", cx);
    assert!(page(&note, cx).contains("comes"));
    click_words("exam-close", cx);
    assert!(takes_exam(&note, cx) && is_drawn(LINE, cx));
    click_words("exam-close", cx);
    assert!(!takes_exam(&note, cx));
    assert_eq!(note.read_with(cx, |note, cx| note.text(cx)), LIST);
}

#[gpui::test]
async fn the_mouse_can_read_more_and_mark_an_answer_at_the_foot(cx: &mut TestAppContext) {
    let given = "A description of the bench.\n\n".repeat(16);
    let text = format!(
        "# A bench\n\n## Question 1\n\n{given}How high is it?\n\n**Answer.** It is namely low.\n"
    );
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    cx.simulate_resize(size(px(700.), px(500.)));
    begin(cx);
    draw(cx);
    assert!(!is_drawn("exam-on", cx));
    let close = cx.debug_bounds("exam-close").expect("end");
    let more = cx.debug_bounds(MORE).expect("the rest");
    assert_eq!(more.top(), close.top());
    assert!(more.right() <= close.left() && close.right() <= px(700.));
    let before = view(&note, cx).2.y;
    click_words(MORE, cx);
    wait(Duration::from_secs(1), cx);
    assert!(view(&note, cx).2.y > before);
    for _ in 0..6 {
        if !is_drawn(MORE, cx) {
            break;
        }
        click_words(MORE, cx);
        wait(Duration::from_secs(1), cx);
    }
    click_words("exam-on", cx);
    click_words("exam-on", cx);
    assert!(page(&note, cx).contains("namely"));
    click_words("exam-mark", cx);
    assert!(is_drawn(DIFFERED, cx));
    click_words("exam-close", cx);
    assert!(!takes_exam(&note, cx));
}

/// The second half of a double click at the last question would bring the answers.
#[gpui::test]
async fn a_double_click_turns_one_page_and_gives_the_note_the_keys(cx: &mut TestAppContext) {
    use gpui::Focusable as _;
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    let double = |at: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext| {
        for click_count in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position: at,
                modifiers: gpui::Modifiers::none(),
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                button: gpui::MouseButton::Left,
                position: at,
                modifiers: gpui::Modifiers::none(),
                click_count,
            });
            draw(cx);
        }
    };
    let elsewhere = cx.update(|_, cx| cx.focus_handle());
    cx.update(|window, cx| window.focus(&elsewhere, cx));
    let at = note.read_with(cx, |note, _| note.last_bounds().expect("page").center());
    double(at, cx);
    assert!(page(&note, cx).contains("comes"));
    assert!(cx.update(|window, cx| note.focus_handle(cx).is_focused(window)));
    let close = cx.debug_bounds("exam-close").expect("end").center();
    double(close, cx);
    assert!(takes_exam(&note, cx) && is_drawn(LINE, cx));
}

#[gpui::test]
async fn closing_the_menu_does_not_go_on(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    let at = note.read_with(cx, |note, _| note.last_bounds().expect("page").center());
    right_click(at, cx);
    assert!(cx.debug_bounds("MENU_ITEM-Next").is_some());
    cx.simulate_click(
        at - gpui::point(px(100.), px(100.)),
        gpui::Modifiers::none(),
    );
    draw(cx);
    assert!(cx.debug_bounds("MENU_ITEM-Next").is_none());
    assert!(page(&note, cx).contains("flies"));
    right_click(at, cx);
    click_words("exam-on", cx);
    assert!(cx.debug_bounds("MENU_ITEM-Next").is_none());
    assert!(page(&note, cx).contains("flies"));
    click_words("exam-on", cx);
    assert!(page(&note, cx).contains("comes"));
}

#[gpui::test]
async fn the_exam_card_leaves_the_drawing_whole(cx: &mut TestAppContext) {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="460" height="360"><circle cx="180" cy="180" r="170"/></svg>"#;
    let text = format!("{svg}\n\n{LIST}\n\n{}", "Extra lines.\n\n".repeat(25));
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    cx.simulate_resize(size(px(700.), px(900.)));
    let note = desk.read("note.md", cx).await;
    let drawing = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            markdown_live_preview::things_on_page(&note, cx)
                .into_iter()
                .find(|(thing, _)| thing.kind == markdown_live_preview::ThingKind::Picture)
                .expect("a drawing")
                .1
        })
    };
    for _ in 0..4 {
        draw(cx);
    }
    for row in [0., 5.] {
        note.update_in(cx, |note, window, cx| {
            note.set_scroll_position(gpui::point(0., row), window, cx)
        });
        draw(cx);
        let before = drawing(cx);
        cx.dispatch_action(AnExam);
        for _ in 0..5 {
            draw(cx);
        }
        let card = cx.debug_bounds(PROMPT).expect("length of exam");
        let picture = drawing(cx);
        assert!(
            picture.bottom() <= card.top() || picture.top() >= card.bottom(),
            "{picture:?} cut by {card:?}"
        );
        assert!(card.bottom() <= px(900.));
        click_words("exam-cancel", cx);
        assert_eq!(drawing(cx), before);
    }
}

#[gpui::test]
async fn the_number_on_the_thread_takes_me_to_that_question(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", LIST)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    for width in [1500., 500.] {
        cx.simulate_resize(size(px(width), px(900.)));
        draw(cx);
        let thread = cx.debug_bounds(THREAD).expect("time line");
        assert_eq!(thread.size.height > thread.size.width, width > 1000.);
        click_words("exam-question-2", cx);
        assert!(page(&note, cx).contains("Which"), "{width}");
        click_words("exam-question-0", cx);
        assert!(page(&note, cx).contains("flies"), "{width}");
        assert!(!page(&note, cx).contains("namely"));
    }
}

#[gpui::test]
async fn the_last_answer_offers_more_before_returning_to_the_note(cx: &mut TestAppContext) {
    let parts = (1..=3)
        .map(|part| {
            format!(
                "### Part {part}\n\n{}",
                "One more line of working.\n\n".repeat(12)
            )
        })
        .collect::<String>();
    let text = format!(
        "# A bench\n\n## Question 1\n\nHow high is it?\n\n**Answer.** Count the legs.\n\n{parts}"
    );
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    cx.update(|window, _| window.set_rem_size(px(18.)));
    for width in [1280., 700.] {
        cx.simulate_resize(size(px(width), px(600.)));
        begin(cx);
        tap("space", cx);
        tap("space", cx);
        wait(Duration::from_secs(1), cx);
        assert!(page(&note, cx).contains("Part 3"));
        let more = cx.debug_bounds(MORE).expect("more working below");
        let mark = cx.debug_bounds("exam-mark").expect("mark");
        assert!(
            more.right() <= mark.left(),
            "{more:?} should come before {mark:?}"
        );
        assert!(!is_drawn("exam-on", cx), "there is no next answer");
        let finish = cx.debug_bounds("exam-close").expect("Escape closes");
        assert!(
            finish.right() <= px(width) - more.left(),
            "{more:?}, {finish:?}"
        );
        tap("tab", cx);
        assert!(is_drawn(DIFFERED, cx));
        let more = cx.debug_bounds(MORE).expect("more working below");
        let message = cx.debug_bounds(LINE).expect("the reminder for tomorrow");
        let finish = cx.debug_bounds("exam-close").expect("Escape closes");
        assert!(
            more.right() <= message.left()
                && more.top() == finish.top()
                && finish.right() <= px(width) - px(24.),
            "{more:?}, {message:?}, {finish:?}"
        );
        tap("tab", cx);
        let before = view(&note, cx).2.y;
        click_words(MORE, cx);
        wait(Duration::from_secs(1), cx);
        assert!(takes_exam(&note, cx) && view(&note, cx).2.y > before);
        for _ in 0..10 {
            if !is_drawn(MORE, cx) {
                break;
            }
            tap("space", cx);
            wait(Duration::from_secs(1), cx);
        }
        assert!(!is_drawn(MORE, cx));
        assert!(takes_exam(&note, cx));
        tap("space", cx);
        assert!(!takes_exam(&note, cx));
    }
}

#[gpui::test]
async fn read_the_first_question_before_going_on(cx: &mut TestAppContext) {
    let given = "The throw starts at the edge of a field.\n\n".repeat(26);
    let text = LIST.replace("A ball leaves the ground at an angle.\n\n", &given);
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    cx.simulate_resize(size(px(700.), px(900.)));
    begin(cx);
    wait(Duration::from_secs(1), cx);
    let at = note.read_with(cx, |note, _| note.last_bounds().expect("page").center());
    assert!(is_drawn(MORE, cx));
    for turn in 0..8 {
        if !is_drawn(MORE, cx) {
            break;
        }
        let before = view(&note, cx).2.y;
        if turn % 2 == 0 {
            cx.simulate_click(at, gpui::Modifiers::none());
            draw(cx);
        } else {
            tap("space", cx);
        }
        wait(Duration::from_secs(1), cx);
        assert!(
            page(&note, cx).contains("flies"),
            "passed over question one"
        );
        assert!(view(&note, cx).2.y > before, "still at {before}");
    }
    assert!(!is_drawn(MORE, cx));
    tap("space", cx);
    assert!(page(&note, cx).contains("comes"));
}

#[gpui::test]
async fn escape_again_fits_beside_the_way_back_to_the_statement(cx: &mut TestAppContext) {
    let given = "The throw starts at the edge of a field.\n\n".repeat(26);
    let text = LIST.replace("A ball leaves the ground at an angle.\n\n", &given);
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let _note = desk.read("note.md", cx).await;
    cx.simulate_resize(size(px(700.), px(900.)));
    cx.update(|window, _| window.set_rem_size(px(24.)));
    begin(cx);
    tap("down", cx);
    for _ in 0..8 {
        draw(cx);
    }
    tap("escape", cx);
    let start = cx.debug_bounds(ABOVE).expect("back to the statement");
    let end = cx.debug_bounds("exam-close").expect("end the exam");
    assert!(
        start.top() == end.top() && end.right() <= px(700.) - start.left(),
        "{start:?} {end:?}"
    );
}

#[gpui::test]
async fn the_exam_opens_two_parts_with_their_table(cx: &mut TestAppContext) {
    let note = r"## Question

| Sign | Value |
| --- | --- |
| $L$ | 13 mm |
| $B$ | 7 mm |

a) Find the perimeter.

b) Find twice the perimeter.

## a) Perimeter

### Step 1: Add

$$
P = 2(L+B) = 40
$$

## b) Double

### Step 1: Multiply

$$
T = 2P = 80
$$";
    let (desk, cx) = Desk::new(&[("Sheet.md", note)], cx).await;
    let editor = desk.read("Sheet.md", cx).await;
    cx.simulate_resize(size(px(700.), px(900.)));
    begin(cx);
    wait(Duration::from_secs(1), cx);
    let first = page(&editor, cx);
    tap("space", cx);
    wait(Duration::from_secs(1), cx);
    let next = page(&editor, cx);
    let parts = asked(note);
    assert!(
        first.contains("Find the perimeter") && !first.contains("twice"),
        "{first:?}"
    );
    assert!(
        next.contains("Find twice") && !next.contains("Find the perimeter"),
        "{next:?}"
    );
    assert_eq!(parts.len(), 2);
    for (i, part) in parts.iter().enumerate() {
        assert!(
            part.shown.contains("13 mm") && part.shown.contains("7 mm"),
            "{}",
            part.shown
        );
        assert!(
            !part.shown.contains("40") && !part.shown.contains("80"),
            "{}",
            part.shown
        );
        assert_eq!(part.shown.contains("Find twice"), i == 1);
        assert!(
            part.answer.contains(if i == 0 { "40" } else { "80" }),
            "{}",
            part.answer
        );
    }
}

#[test]
fn test_points_are_not_an_exam() {
    for title in [
        "From raw test points to a curve",
        "Tensile test results",
        "Test points",
    ] {
        let text = format!("# {title}\n\n1. Find the mean strain.\n2. Calculate the slope.\n");
        assert!(find(&text).is_empty(), "{title}");
    }
}

#[gpui::test]
async fn test_quiet_letter_just_before_an_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    let change = |word: &str, cx: &mut VisualTestContext| {
        note.update(cx, |editor, cx| {
            let at = editor.text(cx).find("It is ").unwrap() + 8;
            let buffer = editor.buffer().read(cx).as_singleton().unwrap();
            buffer.update(cx, |buffer, cx| {
                buffer.edit([(at..at, word)], None, cx);
            });
        });
        draw(cx);
    };
    change("é", cx);
    begin(cx);
    for frame in 0..35 {
        if frame == 8 {
            change("中", cx);
        }
        wait(Duration::from_millis(16), cx);
        assert!(takes_exam(&note, cx));
        let displayed = page(&note, cx);
        assert!(!displayed.contains("namely"), "frame {frame}: {displayed}");
    }
}

#[gpui::test]
async fn a_mark_never_opens_an_answer_in_a_new_exam(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    begin(cx);
    for _ in 0..3 {
        tap("space", cx);
    }
    tap("tab", cx);
    assert!(is_drawn(DIFFERED, cx));
    tap("down", cx);
    assert!(!is_drawn(DIFFERED, cx));
    tap("up", cx);
    assert!(is_drawn(DIFFERED, cx) && page(&first, cx).contains("namely"));
    tap("escape", cx);
    begin(cx);
    cx.dispatch_action(workspace::SplitRight::default());
    for _ in 0..6 {
        draw(cx);
    }
    let views = desk.workspace.read_with(cx, |workspace, cx| {
        workspace.items_of_type::<Editor>(cx).collect::<Vec<_>>()
    });
    assert_eq!(views.len(), 2);
    activate_column(&desk, &first, cx);
    for key in ["tab", "down", "up", "tab"] {
        tap(key, cx);
        assert!(!is_drawn(DIFFERED, cx));
        for note in &views {
            assert!(takes_exam(note, cx) && !page(note, cx).contains("namely"));
        }
    }
    set_clock(90 * MINUTE, cx);
    wait(Duration::from_secs(30), cx);
    assert!(is_drawn(LINE, cx));
    tap("tab", cx);
    assert!(!is_drawn(DIFFERED, cx));
    for note in &views {
        assert!(!page(note, cx).contains("namely"));
    }
    tap("space", cx);
    assert!(page(&first, cx).contains("namely"));
}

#[test]
fn the_exam_does_not_show_the_lines_of_a_solution_box() {
    for answer in [
        "> [!solution] Work\n> first hint\n> namely 827\n> next line",
        "> [!answer] Solution\n> first hint  \n> namely $v=827$",
        "> [!solution] Work\n> > [!example] Inside\n> > first line\n> > namely 827",
    ] {
        let note = format!("## Question 1\n\nFind the speed.\n\n{answer}\n");
        let parts = asked(&note);
        assert_eq!(parts.len(), 1, "{note}");
        assert!(
            !parts[0].shown.contains("827") && parts[0].answer.contains("827"),
            "{} / {}",
            parts[0].shown,
            parts[0].answer
        );
    }
}

fn copy_page(cx: &mut VisualTestContext) -> String {
    let (select, copy) = if cfg!(target_os = "macos") {
        ("cmd-a", "cmd-c")
    } else {
        ("ctrl-a", "ctrl-c")
    };
    tap(select, cx);
    tap(copy, cx);
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .expect("copied text")
}

#[gpui::test]
async fn copy_only_the_exam_page(cx: &mut TestAppContext) {
    let text = HEADINGS.replace("heat", "heat $Q = m c T$");
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    assert_eq!(copy_page(cx), text);
    begin(cx);
    assert!(!selected(&note, cx).contains("namely"));
    let first = copy_page(cx);
    assert!(
        first.contains("heat $Q = m c T$")
            && !first.contains("namely")
            && !first.contains("Compute"),
        "{first}"
    );
    tap("down", cx);
    let second = copy_page(cx);
    assert!(
        second.contains("Compute")
            && second.contains("| Conductivity | 390 |")
            && !second.contains("heat")
            && !second.contains("namely"),
        "{second}"
    );
    // Clear the selection, then ask to end and confirm.
    tap("escape", cx);
    tap("escape", cx);
    tap("escape", cx);
    assert!(!takes_exam(&note, cx));
    assert_eq!(copy_page(cx), text);
}

#[gpui::test]
async fn copy_only_the_exam_page_in_an_existing_split(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let first = desk.read("note.md", cx).await;
    cx.dispatch_action(workspace::SplitRight::default());
    for _ in 0..6 {
        draw(cx);
    }
    let second = desk.workspace.read_with(cx, |workspace, cx| {
        workspace
            .items_of_type::<Editor>(cx)
            .find(|view| *view != first)
            .expect("a split")
    });
    activate_column(&desk, &second, cx);
    assert_eq!(copy_page(cx), HEADINGS);
    activate_column(&desk, &first, cx);
    begin(cx);
    tap("down", cx);
    activate_column(&desk, &second, cx);
    assert!(takes_exam(&second, cx));
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if let Some(primary) = cx
        .update(|_, cx| cx.read_from_primary())
        .and_then(|i| i.text())
    {
        assert!(
            !primary.contains("namely") && !primary.contains("State"),
            "{primary}"
        );
    }
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("unchanged".into()));
    cx.dispatch_action(editor::actions::Copy);
    let old = cx
        .read_from_clipboard()
        .and_then(|i| i.text())
        .expect("clipboard");
    assert!(!old.contains("namely") && !old.contains("State"), "{old}");
    cx.dispatch_action(ToggleReadingMode);
    draw(cx);
    let copied = copy_page(cx);
    assert!(
        copied.contains("Compute") && !copied.contains("namely") && !copied.contains("State"),
        "{copied}"
    );
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    {
        let primary = cx
            .update(|_, cx| cx.read_from_primary())
            .and_then(|i| i.text())
            .expect("primary");
        assert!(
            primary.contains("Compute")
                && !primary.contains("namely")
                && !primary.contains("State"),
            "{primary}"
        );
    }
    cx.dispatch_action(editor::actions::Cut);
    draw(cx);
    assert_eq!(second.read_with(cx, |note, cx| note.text(cx)), HEADINGS);
    assert!(
        !cx.read_from_clipboard()
            .and_then(|i| i.text())
            .expect("clipboard")
            .contains("namely")
    );
}

#[gpui::test]
async fn copy_only_the_exam_page_after_reopening(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("down", cx);
    copy_page(cx);
    desk.close(note, cx);
    let note = desk.open("note.md", cx).await;
    assert!(takes_exam(&note, cx));
    draw(cx);
    let copied = copy_page(cx);
    assert!(
        copied.contains("Compute") && !copied.contains("namely") && !copied.contains("State"),
        "{copied}"
    );
    tap("space", cx);
    tap("space", cx);
    let answer = copy_page(cx);
    assert!(
        answer.contains("namely the flow") && !answer.contains("namely large"),
        "{answer}"
    );
    tap("tab", cx);
    assert!(is_drawn(DIFFERED, cx));
    assert_eq!(copy_page(cx), answer);
}

#[gpui::test]
async fn a_marked_answer_stays_selected_and_is_copied(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    for _ in 0..3 {
        tap("space", cx);
    }
    let shown = copy_page(cx);
    assert!(shown.contains("namely the flow"));
    tap("tab", cx);
    assert!(is_drawn(DIFFERED, cx) && selected(&note, cx).contains("namely the flow"));
    assert_eq!(copy_page(cx), shown);
}

fn selected(note: &Entity<Editor>, cx: &mut VisualTestContext) -> String {
    note.update(cx, |note, cx| {
        let map = note.display_snapshot(cx);
        note.selections
            .all::<multi_buffer::MultiBufferOffset>(&map)
            .into_iter()
            .map(|selection| {
                map.buffer_snapshot()
                    .text_for_range(selection.range())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

#[gpui::test]
async fn copy_only_the_exam_page_during_a_drag(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton};
    let text = LIST.replace("Compute", "Compute $v = s/t$");
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    tap("down", cx);
    let owner = note;
    cx.dispatch_action(workspace::SplitRight::default());
    for _ in 0..6 {
        draw(cx);
    }
    let note = desk.workspace.read_with(cx, |workspace, cx| {
        workspace
            .items_of_type::<Editor>(cx)
            .find(|view| *view != owner)
            .expect("a split")
    });
    let shown = page(&note, cx);
    assert!(
        shown.contains("ground") && shown.contains("Compute"),
        "{shown}"
    );
    let at = |word: &str, cx: &mut VisualTestContext| {
        note.update_in(cx, |note, window, cx| {
            let from = text.find(word).expect("a word");
            let bounds = *note.last_bounds().expect("a page");
            let map = note.display_snapshot(cx);
            let anchor = map
                .buffer_snapshot()
                .anchor_after(multi_buffer::MultiBufferOffset(from));
            let y = note
                .window_y_of_text(anchor, &map, window, cx)
                .expect("line");
            let x = if word.starts_with("A ball") {
                bounds.left() + px(25.)
            } else {
                bounds.right() - px(25.)
            };
            point(x, (y.start + y.end) / 2.)
        })
    };
    let from = at("A ball leaves", cx);
    let to = at("how far", cx);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    draw(cx);
    for held in [true, false] {
        if !held {
            cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            draw(cx);
        }
        let text = selected(&note, cx);
        assert!(
            text.contains("ground")
                && text.contains("Compute $v = s/t$")
                && !text.contains("flies")
                && !text.contains("namely"),
            "{held}: {text:?}"
        );
        cx.dispatch_action(editor::actions::Copy);
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .expect("copy");
        assert!(
            copied.contains("ground")
                && copied.contains("Compute $v = s/t$")
                && !copied.contains("flies")
                && !copied.contains("namely"),
            "{held}: {copied:?}"
        );
    }
    right_click(point(from.x + px(100.), from.y), cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("unchanged".into()));
    click_words("MENU_ITEM-Copy", cx);
    let menu = cx
        .read_from_clipboard()
        .and_then(|i| i.text())
        .expect("copy");
    assert!(
        menu.contains("ground")
            && menu.contains("Compute")
            && !menu.contains("flies")
            && !menu.contains("namely"),
        "{menu}"
    );
}

#[gpui::test]
async fn copy_only_the_exam_page_with_shift(cx: &mut TestAppContext) {
    let (desk, cx) = Desk::new(&[("note.md", HEADINGS)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    copy_page(cx);
    for _ in 0..12 {
        tap("shift-down", cx);
    }
    let text = selected(&note, cx);
    assert!(
        !text.is_empty() && !text.contains("namely") && !text.contains("Compute"),
        "{text}"
    );
    assert!(note.read_with(cx, |note, _| note.is_page()));
    assert!(cx.update(|_, cx| suzuri_study::help_is_blocked(&note, cx)));
}

#[gpui::test]
async fn copy_only_the_exam_page_after_selecting_cells(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton};
    let text = "## Question 1\n\nFind the speed.\n\n### Answer\n\n| A | B |\n| --- | --- |\n| 827 | 982 |\n| 563 | 227 |\n";
    let (desk, owner) = Desk::new(&[("note.md", text)], cx).await;
    desk.read("note.md", owner).await;
    let mut app = owner.cx.clone();
    let (other, cx) = Desk::window(files(&desk, owner), &mut app).await;
    let follower = other.open("note.md", cx).await;
    assert!(!follower.read_with(cx, |note, _| is_reading(note)));
    let from = cx
        .debug_bounds("mdlp-cell-0-0")
        .expect("first cell")
        .center();
    let to = cx
        .debug_bounds("mdlp-cell-1-1")
        .expect("last cell")
        .center();
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    draw(cx);
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    draw(cx);
    cx.dispatch_action(editor::actions::Copy);
    let before = cx
        .read_from_clipboard()
        .and_then(|i| i.text())
        .expect("copied cells");
    assert!(before.contains("827"), "{before}");
    begin(owner);
    draw(cx);
    assert!(takes_exam(&follower, cx) && follower.read_with(cx, |editor, _| editor.is_page()));
    assert!(!page(&follower, cx).contains("827"));
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("unchanged".into()));
    cx.dispatch_action(editor::actions::Copy);
    let after = cx
        .read_from_clipboard()
        .and_then(|i| i.text())
        .expect("clipboard");
    assert!(!after.contains("827"), "{after}");
}

/// What a folded box behind a question has in it stays off the page if it answers, whatever the box
/// is called. If it does not, the box shows its title alone, as in the note.
#[gpui::test]
async fn a_folded_box_is_never_open_by_itself_in_an_exam(cx: &mut TestAppContext) {
    let boxes = [
        ("> [!note]- Result\n> It is 3 N.", false),
        ("> [!note]- Result\n> $F = 3$ N.", false),
        ("> [!note]- Result\n> $$F = 3$$", false),
        ("> [!note]- Result\n> 3 N", false),
        ("> [!note]- Result\n> ![[moment.svg]]", false),
        ("> [!note]- Result\n> | F | 3 N |\n> | --- | --- |", false),
        ("> [!note]- Result\n> - $F = 3$ N\n> - $M = 4$ Nm", false),
        ("> [!note]- Result\n> - force: 3 N\n> - moment: 4 Nm", false),
        ("> [!example]- Steps\n> 1. Balance.\n> 2. Halve it.", false),
        ("> [!tip]- Lösung\n> Es sind 3 N.", false),
        ("> [!note]- Units\n> Take $g = 9.81$.", true),
        ("> [!note]-\n> Take $g = 9.81$.", true),
        (
            "> [!note]- Units\n> Take $g = 9.81$.\n>\n> And steel.",
            true,
        ),
        ("> [!note]- Data\n> Given: the bar is 2 m long.", true),
    ];
    let notes = boxes.map(|(callout, _)| {
        format!("## Question 1\n\nFind the force $F$.\n\n{callout}\n\nIt is 4 N.\n")
    });
    let names = (0..notes.len()).map(|at| format!("{at}.md"));
    let names = names.collect::<Vec<_>>();
    let files = names
        .iter()
        .zip(&notes)
        .map(|(name, text)| (&**name, &**text));
    let files = files.collect::<Vec<_>>();
    let (desk, cx) = Desk::new(&files, cx).await;
    for ((name, text), (callout, is_given)) in files.iter().zip(boxes) {
        let (title, body) = callout.split_once('\n').expect("a title and a body");
        let title = title.split_once("]- ").map_or("Note", |(_, title)| title);
        let title = format!("mdlp-callout-title-{title}").leak();
        let note = desk.read(name, cx).await;
        begin(cx);
        assert!(!page(&note, cx).contains("4 N"), "{callout}");
        let folded = note.read_with(cx, |note, cx| folded_on_page(note, cx).expect("a page"));
        let folded = folded.into_iter().map(|range| text[range].trim_end());
        let folded = folded.collect::<Vec<_>>();
        let expected = if is_given { vec![body] } else { Vec::new() };
        assert_eq!(
            (is_drawn(title, cx), folded),
            (is_given, expected),
            "{callout}"
        );
        for _ in 0..3 {
            tap("escape", cx);
        }
        desk.close(note, cx);
    }
}

/// The box of given values below the question, and in the callout of the question.
const UNITS: [&str; 2] = [
    "\
## Question 1

Find the force.

> [!note]- Units
> Take $g = 9.81$.

> [!solution]- Solution 1
> It is 4 N.

## Question 2

Find the moment.

> [!solution]- Solution 2
> It is 5 Nm.
",
    "\
> [!question] Question 1
> Find the force.
>
> > [!note]- Units
> > Take $g = 9.81$.

> [!solution]- Solution 1
> It is 4 N.

> [!question] Question 2
> Find the moment.

> [!solution]- Solution 2
> It is 5 Nm.
",
];

/// In an exam the title of a box opens and closes it, as in the note, and any other click goes on.
/// A box stays as the reader left it, but one that answers is on the page only with the answers.
#[gpui::test]
async fn a_box_opens_at_its_title_in_an_exam(cx: &mut TestAppContext) {
    const TITLE: &str = "mdlp-callout-title-Units";
    const ANSWERS: [&str; 2] = [
        "mdlp-callout-title-Solution 1",
        "mdlp-callout-title-Solution 2",
    ];
    let files = [("below.md", UNITS[0]), ("inside.md", UNITS[1])];
    let (desk, cx) = Desk::new(&files, cx).await;
    let click = |selector, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(selector).expect(selector);
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        draw(cx);
    };
    for (name, text) in files {
        let note = desk.read(name, cx).await;
        let folds = |words: &str, cx: &mut VisualTestContext| {
            let folded = note.read_with(cx, |note, cx| folded_on_page(note, cx).expect("a page"));
            folded.into_iter().any(|range| text[range].contains(words))
        };
        let has_answer = |cx: &mut VisualTestContext| ANSWERS.map(|title| is_drawn(title, cx));
        begin(cx);
        assert!(folds("9.81", cx), "{name}");
        for is_folded in [false, true, false] {
            click(TITLE, cx);
            assert!(is_drawn(TITLE, cx), "{name}: the question stays");
            assert_eq!(folds("9.81", cx), is_folded, "{name}");
            assert_eq!(has_answer(cx), [false; 2], "{name}");
        }
        let units = cx.debug_bounds("mdlp-callout-Units").expect("the box");
        let words = units.bottom_right() - point(px(24.), px(24.));
        cx.simulate_click(words, gpui::Modifiers::default());
        draw(cx);
        assert!(!is_drawn(TITLE, cx), "{name}: the second question");
        assert_eq!(has_answer(cx), [false; 2], "{name}");

        for _ in 0..4 {
            if !is_drawn(ANSWERS[0], cx) {
                tap("space", cx);
            }
        }
        assert!(!folds("9.81", cx), "{name}: with its answer");
        click(ANSWERS[0], cx);
        assert!(!folds("4 N", cx), "{name}");
        tap("escape", cx);
        assert!(!takes_exam(&note, cx), "{name}");
        assert!(
            !folds("9.81", cx) && !folds("4 N", cx),
            "{name}: in the note"
        );

        begin(cx);
        assert!(!folds("9.81", cx), "{name}: the second time");
        assert_eq!(has_answer(cx), [false; 2], "{name}: the second time");
        tap("down", cx);
        assert_eq!(has_answer(cx), [false; 2], "{name}: the second time");
        for _ in 0..3 {
            tap("escape", cx);
        }
        desk.close(note, cx);
    }
}

/// The foot of an exam lies over the page, and what it covers is not there to be clicked.
#[gpui::test]
async fn a_click_on_the_foot_opens_no_box_under_it(cx: &mut TestAppContext) {
    let given = "The bench is long.\n\n".repeat(20);
    let text = UNITS[0].replacen(
        "Find the force.\n\n",
        &format!("Find the force.\n\n{given}"),
        1,
    );
    let (desk, cx) = Desk::new(&[("note.md", &text)], cx).await;
    let note = desk.read("note.md", cx).await;
    begin(cx);
    let title = (300..1200).step_by(12).find_map(|height| {
        cx.simulate_resize(size(px(900.), px(height as f32)));
        draw(cx);
        let foot = cx.debug_bounds(FOOT).expect("the foot");
        let title = cx.debug_bounds("mdlp-callout-title-Units")?.center();
        foot.contains(&title).then_some(title)
    });
    cx.simulate_click(title.expect("a height"), gpui::Modifiers::default());
    draw(cx);
    let folded = note.read_with(cx, |note, cx| folded_on_page(note, cx).expect("a page"));
    assert_eq!(folded.len(), 1);
}
