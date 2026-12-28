use super::*;
use crate::comments::{BLANKED, blank_ranges};
use crate::question_strip::{
    Piece, Question, Strip, TogglePinnedQuestion, Word, cut_after, question_at, questions,
    show_asked_again, words,
};

const STRIP: &str = "mdlp-question-strip";

fn texts(questions: &[Question]) -> Vec<&str> {
    questions
        .iter()
        .map(|question| question.text.as_str())
        .collect()
}

/// The question that covers the start of the line reading `line`.
fn question_for<'a>(note: &str, questions: &'a [Question], line: &str) -> Option<&'a str> {
    let offset = note.find(line).expect("the line is in the note");
    question_at(questions, offset).map(|question| question.text.as_str())
}

#[test]
fn test_a_callout_question_lasts_until_a_higher_heading() {
    let note = indoc::indoc! {"
        # Chapter
        before

        ## Beam
        > [!question]- Bending
        > Find the *moment*.
        >
        > Use $M = Fd$.

        working

        ### Step
        deeper

        ## The solve
        next to it

        # Another chapter
        after
    "};
    let questions = questions(note);
    assert_eq!(
        texts(&questions),
        ["Find the *moment*."],
        "neither its title nor what is given"
    );
    assert_eq!(
        &note[questions[0].source.clone()],
        "> [!question]- Bending\n> Find the *moment*.\n>\n> Use $M = Fd$."
    );
    assert_eq!(question_for(note, &questions, "before"), None);
    assert!(question_for(note, &questions, "working").is_some());
    assert!(question_for(note, &questions, "deeper").is_some());
    assert!(question_for(note, &questions, "next to it").is_some());
    assert_eq!(question_for(note, &questions, "# Another chapter"), None);

    // The usual layout, with nothing above the headings of the work.
    let note = "# The question\n> [!question] Why?\n\n# The solve\nso\n\n# Exercise 2\nHow?\n";
    let questions = crate::question_strip::questions(note);
    assert_eq!(question_for(note, &questions, "so"), Some("Why?"));
    assert_eq!(question_for(note, &questions, "# Exercise 2"), Some("How?"));
}

#[test]
fn test_a_callout_question_above_every_heading_lasts_until_the_next_question() {
    let note = "> [!question] Why?\n\nbecause\n\n# Later\nmore\n\n> [!question] How?\n\nso\n";
    let questions = questions(note);
    assert_eq!(texts(&questions), ["Why?", "How?"]);
    assert_eq!(question_for(note, &questions, "more"), Some("Why?"));
    assert_eq!(question_for(note, &questions, "so"), Some("How?"));
}

#[test]
fn test_a_heading_question_outlives_headings_of_its_own_level() {
    let note = indoc::indoc! {"
        # Statics

        ## Problem statement

        Find the force in the cable.

        It weighs 5 kg.

        ## Part a
        working

        # Dynamics
        after
    "};
    let questions = questions(note);
    assert_eq!(texts(&questions), ["Find the force in the cable."]);
    assert!(note[questions[0].source.clone()].ends_with("It weighs 5 kg."));
    assert!(question_for(note, &questions, "working").is_some());
    assert_eq!(question_for(note, &questions, "# Dynamics"), None);
}

#[test]
fn test_a_heading_question_gives_way_to_a_callout_in_its_section() {
    let note = indoc::indoc! {"
        ## Exercise 1
        From the book.

        ### Data
        > [!question]
        > Find the load.

        working

        ## Exercise 2
        Find the angle.
    "};
    assert_eq!(
        texts(&questions(note)),
        ["Find the load.", "Find the angle."]
    );
}

#[test]
fn test_two_exercises_in_a_row() {
    let note = "## Exercise 1\nWhy?\n### Answer\none\n## Exercise 2\nHow?\n### Answer\ntwo\n";
    let questions = questions(note);
    assert_eq!(question_for(note, &questions, "one"), Some("Why?"));
    assert_eq!(
        question_for(note, &questions, "## Exercise 2"),
        Some("How?")
    );
    assert_eq!(question_for(note, &questions, "two"), Some("How?"));
}

#[test]
fn test_a_question_can_be_the_heading_itself() {
    let note = "# Exercise 3: is it stable? #\n\n## Answer\nyes\n";
    assert_eq!(texts(&questions(note)), ["Exercise 3: is it stable?"]);

    let note = "# Exercise 3: stability\n\n## Step 1 — Find the poles of Exercise 2\ntwo\n";
    assert!(questions(note).is_empty(), "a name, and a step");
}

#[test]
fn test_question_headings_in_other_spellings() {
    for heading in [
        "Énoncé",
        "ENONCE 2",
        "E\u{301}nonce\u{301}",
        "The Problem Statement",
        "Problem",
        "1. Problem statement",
        "6.1 The problem",
        "Problem 2: a beam",
        "Question 4.",
        "Exercise",
        "Exercice 2",
        "Exercise 1a — a beam",
        "The question of the day",
    ] {
        let note = format!("## {heading}\nFind it.\n");
        assert_eq!(texts(&questions(&note)), ["Find it."], "{heading}");
    }
    for heading in [
        "The problem with friction",
        "Statement of the problem",
        "Questionnaire",
        "Question finder",
        "Exercise solutions",
    ] {
        let note = format!("## {heading}\nFind it.\n");
        assert!(questions(&note).is_empty(), "{heading}");
    }
}

/// The layout of an exercise note: what the course is, a section with the
/// statement, and the work under headings that name its parts.
#[test]
fn test_an_exercise_note_shows_what_it_asks() {
    let note = indoc::indoc! {"
        # FEA TD4 Exercise 1 — Three-Bar Truss

        *Finite Element Analysis · TD4, Exercise 1 · [[TD4.pdf|sheet]]*

        ---

        ## Problem

        > [!abstract] The sheet
        > Find everything.

        **Part A.** A rod (length $L$) is inclined at $\\theta$ to the $X$ axis.

        **Part B.** Three bars join at a pin. Write $c = \\cos\\theta$. A load $P$ acts there.

        Find: A1. the local stiffness matrix; A2. the same in global axes; B. the forces.

        ![[truss.png]]

        **Conventions.** Forces are positive in tension.

        ## Approach
        plan

        ## A1. Local matrix
        first

        ## A2. Global matrix
        second

        ### Check
        third

        ## B1. Assembly
        fourth

        ## Check
        fifth
    "};
    let questions = questions(note);
    let whole = "Find: A1. the local stiffness matrix; A2. the same in global axes; B. the forces.";
    for (line, text) in [
        ("*Finite", None),
        ("## Problem", Some(whole)),
        ("plan", Some(whole)),
        ("first", Some("Find: A1. the local stiffness matrix")),
        ("second", Some("Find: A2. the same in global axes")),
        ("third", Some("Find: A2. the same in global axes")),
        ("fourth", Some("Find: B. the forces.")),
        ("fifth", Some("Find: B. the forces.")),
    ] {
        assert_eq!(question_for(note, &questions, line), text, "{line}");
    }
}

/// Headings can have numbers that are those of the sections, and of the parts
/// only further down.
#[test]
fn test_the_number_of_a_section_is_not_that_of_a_part() {
    let note = indoc::indoc! {"
        # PBM TD2 Exercise 7 — The Bulb
        *Probability · TD2*

        ## 1. Problem statement
        A bulb has a lifetime $X$ in days.

        - **1.** Find the mean lifetime.
        - **2.** Give the density of $X$.
        - **3(a).** Show that it has no memory. The sheet writes it as $P$.
        - **3(b).** The bulb still works. Find the chance of ten more days.

        Source: [[TD2.pdf#page=9|TD sheet, p. 9]].

        ## 2. Approach
        plan

        ## 4. Solution
        ### 1. Mean
        first
        ### 3(b). Ten more days
        second
        ### Exercise 7 (2) — the density
        third

        ## 5. Check
        fourth
    "};
    let questions = questions(note);
    let whole = "**1.** Find the mean lifetime. **2.** Give the density of $X$. \
                 **3(a).** Show that it has no memory. 3(b). Find the chance of ten more days.";
    for (line, text) in [
        ("plan", whole),
        ("first", "**1.** Find the mean lifetime."),
        ("second", "3(b). Find the chance of ten more days."),
        ("third", "**2.** Give the density of $X$."),
        ("fourth", "**2.** Give the density of $X$."),
    ] {
        assert_eq!(question_for(note, &questions, line), Some(text), "{line}");
    }
}

#[test]
fn test_an_exercise_that_asks_nothing_has_no_strip() {
    for note in [
        "# Exercise 1 — A beam\n*Statics · TD1*\n\n---\n\n## Solution\nwork\n",
        "# Exercise 1 — A beam\n_Statics_\n\n***\nA beam of 5 m.\n",
        "# Exercise 1\n\n![[beam.png]]\n\n*Figure 1. How is it held?*\n",
        "# The question\n\n**Given:** a beam.\n\n**Source:** find it in the book.\n",
        "## Exercise 2 against the exact solution\nThe force is 3 kN. We found 2.9 kN.\n",
    ] {
        assert!(questions(note).is_empty(), "{note}");
    }
}

#[test]
fn test_what_a_question_asks() {
    for (statement, asked) in [
        // The request and not what is given, wherever it stands.
        (
            "A beam of 5 m. Find its weight. Take $g = 10$.",
            "Find its weight.",
        ),
        (
            "The pump fails after 2 h, as in Fig. 3. Does it matter?",
            "Does it matter?",
        ),
        (
            "Neglecting gravity ($g = 0$), determine the force.",
            "Neglecting gravity ($g = 0$), determine the force.",
        ),
        (
            "Use dimensional analysis to find $F$. It is small.",
            "Use dimensional analysis to find $F$.",
        ),
        ("A long text. Explicitly find $F$.", "Explicitly find $F$."),
        (
            "Let $f$ be odd. What is the limit $$f(0)$$",
            "What is the limit $$f(0)$$",
        ),
        // A displayed formula belongs to the sentence it is in.
        (
            "A beam is loaded:\n\n$$\np = 3\n$$\n\nShow that\n$$\nM = pL\n$$\nwhere $L$ is 5 m.",
            "Show that $$ M = pL $$ where $L$ is 5 m.",
        ),
        ("$$ p = 3 $$ Find $M$.", "Find $M$."),
        // A phrase in the middle counts when nothing asks more clearly.
        (
            "The current is $i$, and we seek $i(t)$.",
            "The current is $i$, and we seek $i(t)$.",
        ),
        (
            "The current is $i$, and we seek $i(t)$.\n1. Find $i(0)$.",
            "1. Find $i(0)$.",
        ),
        // French.
        (
            "On considère une poutre. Montrer que $M = pL$.",
            "Montrer que $M = pL$.",
        ),
        (
            "a. Déterminer le degré.\nb. En déduire $M$.",
            "a. Déterminer le degré. b. En déduire $M$.",
        ),
        ("Une poutre. Quelle est sa masse ?", "Quelle est sa masse ?"),
        // A list belongs to the request above it.
        (
            "**Given:** a beam.\n**Find:**\n\n- its weight\n- its length\n\nTake $g = 10$.",
            "**Find:** its weight its length",
        ),
        (
            "Using $F = ma$, determine\n- **a.** the force\n- **b.** the work.",
            "Using $F = ma$, determine **a.** the force **b.** the work.",
        ),
        (
            "Required:\n(a) the force\n(b) the work",
            "Required: (a) the force (b) the work",
        ),
        // One of its items can be a question or have a list of its own.
        (
            "Find\n1. why it bends\n2. its weight",
            "Find 1. why it bends 2. its weight",
        ),
        (
            "1. Find the force for:\na) $n = 1$\nb) $n = 2$\n2. Draw it.",
            "1. Find the force for: a) $n = 1$ b) $n = 2$ 2. Draw it.",
        ),
        (
            "1. Write a function that does this: 1) scale the data, 2) predict.",
            "1. Write a function that does this: 1) scale the data, 2) predict.",
        ),
        (
            "**Part B**\nLook at the data. Check for:\n1. gaps\n2. jumps",
            "Part B Check for: 1. gaps 2. jumps",
        ),
        // What it is about can come first.
        (
            "1. Failure rate: find it. 2. Its use is wide.",
            "1. Failure rate: find it.",
        ),
        // A noun, a definition and a remark.
        (
            "Model answer below. Write $D = 3EI$. Hint: find $D$. Find $M$.",
            "Find $M$.",
        ),
        (
            "Model: one fourth. State $x = (q, v)$: a place and a speed.\n\n**Aim:** Will it hold?\n\n\
            (1) a cart, state $x = 1$; (2) a car. Find: (1) its mass; (2) its speed.",
            "Find: (1) its mass; (2) its speed.",
        ),
        (
            "Recall that $M = pL$. Recall: $$M = pL$$ Thus recall the law.",
            "Thus recall the law.",
        ),
        (
            "Solving: exercise 2 — how it bends. The curve: write $n = 2m$. Find $n$.",
            "Find $n$.",
        ),
        // Half of a pair of marks would be drawn.
        ("**A beam. Find $M$.**", "Find $M$."),
        ("*Find $M$.*", "*Find $M$.*"),
    ] {
        let note = format!("## Exercise\n{statement}\n");
        assert_eq!(texts(&questions(&note)), [asked], "{statement}");
    }
}

#[test]
fn test_a_callout_question_inside_another_callout() {
    let note = indoc::indoc! {"
        > [!example]- Exercise 1
        >
        > > [!question] Statement
        > > Find $F$.
        >
        > first

        > [!example]- Exercise 2
        > intro
        >
        > > [!question]
        > > Find $M$.
        > > > [!tip] Hint
        >
        > second
        >
        > > [!question]
        > > Draw it.
        >
        > third
    "};
    let questions = questions(note);
    assert_eq!(texts(&questions), ["Find $F$.", "Find $M$.", "Draw it."]);
    assert_eq!(
        &note[questions[0].source.clone()],
        "> > [!question] Statement\n> > Find $F$."
    );
    for (line, text) in [
        ("> first", Some("Find $F$.")),
        ("> [!example]- Exercise 2", None),
        ("> second", Some("Find $M$.")),
        ("> third", Some("Draw it.")),
    ] {
        assert_eq!(question_for(note, &questions, line), text, "{line}");
    }
}

#[test]
fn test_code_in_a_quote_holds_no_questions() {
    let note = indoc::indoc! {"
        > [!note] Syntax
        > ```md
        > > [!question] In code
        > ```
        >
        >     > [!question] Indented code
        >
        > ```md
        > never closed

        > [!note]
        > > [!question] In the note
    "};
    assert_eq!(texts(&questions(note)), ["In the note"]);
}

#[test]
fn test_code_properties_and_tags_hold_no_questions() {
    let note = indoc::indoc! {"
        ---
        # Exercise in the properties
        ---
        ````md
        > [!question] In code
        ```
        # Exercise in code
        ````

        ~~~
        # Question in code
        ~~~

            > [!question] Indented code

        #exercise
        > [!note] Exercise

        > [!question] In the note
    "};
    assert_eq!(texts(&questions(note)), ["In the note"]);
}

/// What the strip shows under `heading`, below an exercise that says
/// `statement`.
fn asked_under(statement: &str, heading: &str) -> String {
    let note = format!("## Exercise 1\n{statement}\n\n### {heading}\nwork");
    let questions = questions(&note);
    question_for(&note, &questions, "work")
        .expect("the exercise asks something")
        .to_string()
}

#[test]
fn test_the_part_a_heading_names() {
    let statement = "1. Find $F$.\n2. a. Find $M$.\n   b. Draw it.";
    let whole = "1. Find $F$. 2. a. Find $M$. b. Draw it.";
    for (heading, text) in [
        ("1. The force", "1. Find $F$."),
        ("Question 1", "1. Find $F$."),
        ("**1)** The force", "1. Find $F$."),
        ("2. The rest", "2. a. Find $M$. b. Draw it."),
        ("2b. The drawing", "b. Draw it."),
        ("2(b)", "b. Draw it."),
        ("2.b The drawing", "b. Draw it."),
        ("Question 2a", "2. a. Find $M$."),
        ("Step 4 (part 2a): the moment", "2. a. Find $M$."),
        ("Exercise 1 (2)", "2. a. Find $M$. b. Draw it."),
        ("Exercise 1 (1)–(2)", whole),
        ("2c. Not asked", "2. a. Find $M$. b. Draw it."),
        ("3. Not asked", whole),
        ("Velocity (a)", whole),
        ("The value of f(1)", whole),
        ("1 beam", whole),
        ("Step 1 — the force", whole),
    ] {
        assert_eq!(asked_under(statement, heading), text, "{heading}");
    }
    let statement = "A beam. (a) Find $F$. (b) Draw it.";
    for heading in [
        "Part b",
        "Part (b)",
        "Part B: the drawing",
        "(b) The drawing",
        "b) The drawing",
        "**(b)**",
        "Solution to part b",
        "Exercise 1 (b)",
    ] {
        assert_eq!(asked_under(statement, heading), "(b) Draw it.", "{heading}");
    }
    for heading in [
        "Part of the answer",
        "Acceleration (a): the answer",
        "A beam",
    ] {
        assert_eq!(
            asked_under(statement, heading),
            "(a) Find $F$. (b) Draw it.",
            "{heading}"
        );
    }
}

#[test]
fn test_what_a_part_asks() {
    for (statement, part, text) in [
        // Parts can be mentioned before they start.
        (
            "A beam (see figure b). Parts (a) and (b) are independent. (a) Find F. (b) Draw it.",
            "(b)",
            "(b) Draw it.",
        ),
        (
            "Parts a) and b) are independent.\n- **a)** Find $f(b)$.\n- **b)** Using a), draw it.",
            "b)",
            "**b)** Using a), draw it.",
        ),
        // The words above a list go with each of its parts.
        (
            "Find (a) the force, (b) the moment.",
            "(a)",
            "Find (a) the force",
        ),
        (
            "Find **a.** the force and **b.** the moment.",
            "a.",
            "Find **a.** the force",
        ),
        (
            "Neglecting gravity, find:\n1. the force\n2. the moment",
            "2.",
            "Neglecting gravity, find: 2. the moment",
        ),
        (
            "**Find.** I.1 the force, I.2 the moment, II.1 the size",
            "I.2.",
            "**Find.** I.2 the moment",
        ),
        (
            "**Find.** I.1 the force and I.2 the moment",
            "I.1.",
            "**Find.** I.1 the force",
        ),
        (
            "1. Find the forces at A and B: $V$. Of 3 and 5. Draw them.\n2. Find $M$.",
            "1.",
            "1. Find the forces at A and B: $V$. Draw them.",
        ),
        // What only names a case has the question of every case.
        (
            "For each beam, find the force.\n1. The first is long.\n2. The second is short.",
            "2.",
            "For each beam, find the force.",
        ),
        (
            "**Question 1.** Is it stable?\na. $A = 1$\nb. $A = 2$\n\n**Question 2.** Find $A$.",
            "Question 1b",
            "**Question 1.** Is it stable?",
        ),
        // Two sentences of the same series.
        (
            "At 5 h, find **a.** $R$ and **b.** $F$. Find **c.** the rate and **d.** the error.",
            "d.",
            "Find **d.** the error.",
        ),
        // What is given in a part stays out, and its name stays in.
        (
            "**a.** A load is added. Find $M$.\n**b.** Draw it.",
            "a.",
            "a. Find $M$.",
        ),
        (
            "Use the sets S.A. and K.A. here. 1. Find S.A. and K.A. of $u$.",
            "1.",
            "1. Find S.A. and K.A. of $u$.",
        ),
    ] {
        let heading = format!("{part} The work");
        assert_eq!(asked_under(statement, &heading), text, "{statement}");
    }
}

/// `Question 1a` can be the heading of the work on a part, and not a question
/// with the work as its text.
#[test]
fn test_a_question_in_the_work_on_a_problem_is_a_part_of_it() {
    let note = indoc::indoc! {"
        # Exercise 1 — Two tests

        ## Problem
        1. Is it stable?
        2. Find $K$.

        ## Question 1
        Is it? We check the poles.

        ## Solution
        ### Question 2
        Find the poles first.

        # Exercise 2
        Draw it.
        ## Question 1
        more

        # Exercise 3
        1. Find $A$.
        2. Find $B$.
        ## Question 2
        Why not? It is long.
        ## Exercise 3 (1)–(2)
        Both parts.
        ## Exercise 4
        Only given.

        # Question 5
        1. Find $C$.
        2. Find $D$.
        # Question 2
        Find $E$.

        # Last
        > [!question]
        > a. Find $G$.
        > b. Find $H$.

        ## Question b
        The end.
    "};
    let questions = questions(note);
    for (line, text) in [
        ("Is it? We", "1. Is it stable?"),
        ("Find the poles", "2. Find $K$."),
        ("more", "Draw it."),
        ("Why not", "2. Find $B$."),
        ("Both parts", "1. Find $A$. 2. Find $B$."),
        ("Find $E$", "Find $E$."),
        ("The end", "b. Find $H$."),
    ] {
        assert_eq!(question_for(note, &questions, line), Some(text), "{line}");
    }
    assert_eq!(question_for(note, &questions, "Only given"), None);
}

#[test]
fn test_a_heading_inside_a_part_keeps_the_part() {
    let note = indoc::indoc! {"
        ## Exercise 1
        A beam. (a) Find F. (b) Draw it.

        ### Part b
        first

        #### Velocity (v)
        second

        #### Acceleration (a)
        third

        #### (i) Units
        fourth

        #### Check
        fifth
    "};
    let questions = questions(note);
    for line in ["first", "second", "third", "fourth", "fifth"] {
        assert_eq!(
            question_for(note, &questions, line),
            Some("(b) Draw it."),
            "{line}"
        );
    }
}

#[test]
fn test_a_heading_picks_its_part_of_the_question() {
    let note = indoc::indoc! {"
        ## Exercise 1
        A beam. (a) Find F. (b) Draw it.

        intro

        ### Part a
        first

        #### Units
        second

        ### Part b
        third

        ### Part c
        fourth

        ### Conclusion
        fifth
    "};
    let whole = "(a) Find F. (b) Draw it.";
    let questions = questions(note);
    for (line, text) in [
        ("intro", whole),
        ("first", "(a) Find F."),
        ("second", "(a) Find F."),
        ("third", "(b) Draw it."),
        ("fourth", whole),
        ("fifth", whole),
    ] {
        assert_eq!(question_for(note, &questions, line), Some(text), "{line}");
    }
    assert_eq!(questions.len(), 4, "the last two share one entry");
}

/// Each word as text, with formulas between `<` and `>`, bold text between
/// `*` and code between backticks.
fn drawn(words: &[Word]) -> String {
    let word = |word: &Word| {
        word.iter()
            .map(|piece| match piece {
                Piece::Math(key) => {
                    assert!(key.style == MathStyle::Inline);
                    format!("<{}>", key.source)
                }
                Piece::Text { text, style } if style.bold => format!("*{text}*"),
                Piece::Text { text, style } if style.code => format!("`{text}`"),
                Piece::Text { text, .. } => text.to_string(),
            })
            .collect::<String>()
    };
    words.iter().map(word).collect::<Vec<_>>().join(" ")
}

#[test]
fn test_the_words_of_a_question() {
    for (markdown, expected) in [
        (
            "Find $F$, **the $x$ force**.",
            "Find <F>, *the* <x> *force*.",
        ),
        (
            "Given\n\n$$\nF = ma\n$$\n\nfind it",
            "Given <F = ma> find it",
        ),
        ("Given\n\\[\na \\\\[2pt]\nb\n\\]\n", "Given <a \\\\[2pt] b>"),
        ("$$\nF = ma\n- kx\n + b\n* c\n$$", "<F = ma - kx + b * c>"),
        ("$$\nx\n> 0\n$$\n- so", "<x > 0> so"),
        (
            "so $$\n|F_1| = |F_2|\n$$ and\n- on",
            "so <|F_1| = |F_2|> and on",
        ),
        ("\\[\na\n- b\n\\]\n- c", "<a - b> c"),
        ("> $$\n> a\n> - b\n> > 0\n> $$", "<a - b > 0>"),
        ("$[[a, b]]$", "<[[a, b]]>"),
        ("it costs 5 $$\n- one\n\ntwo", "it costs 5 $$ one two"),
        (r"Take \(x\) as `x = 1`", "Take <x> as `x` `=` `1`"),
        ("1. one\n2. two\n- three", "1. one 2. two three"),
        ("a [[Note|link]] and [text](url)", "a link and text"),
        ("==Find== it, a == b == c", "Find it, a == b == c"),
        ("Use `%%` or `%%`", "Use `%%` or `%%`"),
        (
            "See\n![[beam.png]]\n![x](y.png)\n| a | b |\nthe beam",
            "See the beam",
        ),
        (
            "Find it\n> [!tip]- Hint\n> Use energy.\n\nnow",
            "Find it now",
        ),
        ("costs $5 and $6", "costs $5 and $6"),
    ] {
        assert_eq!(drawn(&words(markdown)), expected, "{markdown}");
    }
}

#[test]
fn test_a_long_question_stops_at_what_can_be_seen() {
    let count = words(&"word ".repeat(5000)).len();
    assert!((100..500).contains(&count), "{count} words");
}

#[test]
fn test_a_question_that_is_cut_says_so() {
    let question = words("1. Find $F$, **the force**. 2. Draw it.");
    for (count, text) in [
        (2, "1. Find…"),
        (3, "1. Find <F>,…"),
        (5, "1. Find <F>, *the* *force*. …"),
        (6, "1. Find <F>, *the* *force*. …"),
        (7, "1. Find <F>, *the* *force*. 2. Draw…"),
        (8, "1. Find <F>, *the* *force*. 2. Draw it."),
        (99, "1. Find <F>, *the* *force*. 2. Draw it."),
    ] {
        assert_eq!(drawn(&cut_after(&question, count)), text, "{count}");
    }
}

fn set_pinned_question(pinned: bool, cx: &mut EditorTestContext) {
    cx.cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |content| {
                content
                    .markdown_live_preview
                    .get_or_insert_default()
                    .pinned_question = Some(pinned);
            });
        });
    });
    cx.executor().run_until_parked();
}

fn draw_frame(cx: &mut EditorTestContext) {
    cx.executor().run_until_parked();
    cx.cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.executor().run_until_parked();
}

fn strip_after_scrolling_to(
    row: f64,
    cx: &mut EditorTestContext,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.update_editor(|editor, window, cx| {
        editor.set_scroll_position(gpui::point(0., row), window, cx);
    });
    draw_frame(cx);
    let scrolled_to = cx.update_editor(|editor, _, cx| editor.scroll_position(cx).y);
    assert!(
        (scrolled_to - row).abs() < 0.05,
        "scrolled to {scrolled_to}"
    );
    cx.cx.debug_bounds(STRIP)
}

fn line_height(cx: &mut EditorTestContext) -> gpui::Pixels {
    cx.update_editor(|editor, window, cx| {
        editor
            .style(cx)
            .text
            .line_height_in_pixels(window.rem_size())
    })
}

/// Rows: heading 0, question 2, first step 4 and 5 on, next exercise 65.
fn exercise() -> String {
    format!(
        "## Exercise 1\n\nFind the force.\n\n### Step\n{}## Exercise 2\n\nˇlast\n{}",
        "working\n".repeat(60),
        "more\n".repeat(60),
    )
}

#[gpui::test]
async fn test_the_question_shows_once_scrolled_past(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.set_state(&exercise());

    assert_eq!(strip_after_scrolling_to(0., &mut cx), None);
    assert_eq!(strip_after_scrolling_to(2.5, &mut cx), None);
    let strip = strip_after_scrolling_to(3., &mut cx).expect("the question is out of view");
    let text_bounds = cx.update_editor(|editor, _, _| *editor.last_bounds().expect("drawn"));
    assert_eq!(strip.top(), text_bounds.top());
    assert_eq!(strip.size.height, line_height(&mut cx) + gpui::px(1.));
    assert!(strip_after_scrolling_to(40., &mut cx).is_some());
    assert_eq!(strip_after_scrolling_to(66., &mut cx), None);
}

/// Where the page has gone under the strip by a part of a line, that line fades out below the
/// strip. A line that is whole is left as it is.
#[gpui::test]
async fn test_a_line_that_goes_under_the_strip_fades(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.set_state(&exercise());
    for is_read in [false, true] {
        if is_read {
            cx.dispatch_action(crate::reading::ToggleReadingMode);
            draw_frame(&mut cx);
        }
        let mut seen = [0, 0];
        for step in 0..24 {
            let row = 20. + f64::from(step) * 0.125;
            let strip = strip_after_scrolling_to(row, &mut cx).expect("a strip");
            let line = cx.update_editor(|editor, _, cx| {
                let page = crate::page::Page::of(cx.entity_id(), editor, cx).expect("a page");
                page.line_at(strip.bottom()).expect("a line of the note")
            });
            let fade = cx.cx.debug_bounds("mdlp-question-strip-fade");
            let gone = strip.bottom() - line.start;
            if gone < gpui::px(1.5) || line.end - strip.bottom() < gpui::px(0.5) {
                assert_eq!(fade, None, "{is_read} {row}: {strip:?} {line:?}");
                seen[0] += 1;
            } else {
                let fade = fade.unwrap_or_else(|| panic!("{is_read} {row}: {strip:?} {line:?}"));
                assert_eq!(fade.top(), strip.bottom());
                assert!((fade.bottom() - line.end).abs() < gpui::px(0.5));
                assert_eq!(fade.size.width, strip.size.width);
                seen[1] += 1;
            }
        }
        assert!(seen[0] > 0 && seen[1] > 10, "{is_read}: {seen:?}");
    }
}

/// Scrolls the heading of the second part up the page. The strip asks for that part once the
/// heading has come to its lower edge, and for the first one while it is well below.
#[gpui::test]
async fn test_the_strip_changes_when_the_next_part_reaches_the_top(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let working = "working\n\n".repeat(30);
    cx.set_state(&format!(
        "## Exercise 1\n\nA rod. (a) Find the force. (b) Draw it.\n\n\
         ## (a) The force\n\n{working}## (b) The drawing\n\n{working}ˇlast"
    ));
    for is_read in [false, true] {
        if is_read {
            cx.dispatch_action(crate::reading::ToggleReadingMode);
            draw_frame(&mut cx);
        }
        let (heading, row) = cx.update_editor(|editor, _, cx| {
            let offset = editor.text(cx).find("## (b)").expect("the heading");
            let map = editor.display_snapshot(cx);
            let heading = map
                .buffer_snapshot()
                .anchor_before(MultiBufferOffset(offset));
            let point = heading.to_point(map.buffer_snapshot());
            let row = editor::display_map::ToDisplayPoint::to_display_point(&point, &map).row();
            (heading, f64::from(row.0))
        });
        let line = line_height(&mut cx);
        let mut seen = [false, false];
        for step in 0..32 {
            let top = row - 8. + f64::from(step) * 0.25;
            let strip = strip_after_scrolling_to(top, &mut cx).expect("a strip");
            let (at, text) = cx.update_editor(|editor, window, cx| {
                let map = editor.display_snapshot(cx);
                let at = editor.window_y_of_text(heading, &map, window, cx);
                let addon = editor.addon::<LivePreviewAddon>().expect("a note");
                (
                    at.expect("the page is drawn").start,
                    addon.question_strip.drawn.clone(),
                )
            });
            let text = text.expect("a question");
            let below = at - strip.bottom();
            if below <= gpui::px(1.) {
                seen[1] = true;
                assert!(text.contains("Draw it"), "{is_read} {below:?}: {text}");
            } else if below > line * 3. {
                seen[0] = true;
                assert!(
                    text.contains("Find the force"),
                    "{is_read} {below:?}: {text}"
                );
            }
        }
        assert_eq!(
            seen,
            [true, true],
            "both sides of the heading were looked at"
        );
    }
}

/// After a jump to a heading the end of what is above it is still on the page. The strip does not
/// name the question of that.
#[gpui::test]
async fn test_the_strip_names_no_question_that_is_nearly_gone(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let formula = "$$\n\\begin{aligned} a &= b \\\\ &= c \\\\ &= d \\\\ &= e \\end{aligned}\n$$";
    for end in ["working\nworking\nworking", formula] {
        let working = "working\n".repeat(40);
        cx.set_state(&format!(
            "## Exercise 1\n\nFind the force.\n\n### Step\n\n{working}\n{end}\n\n\
             ## Exercise 2\n\nFind the sag.\n\n{working}ˇlast"
        ));
        cx.dispatch_action(crate::reading::ToggleReadingMode);
        draw_frame(&mut cx);
        for rows_above in [12., 10., 8., 3.5, 3., 2.5, 2.] {
            cx.update_editor(|editor, window, cx| {
                let offset = editor.text(cx).find("## Exercise 2").expect("the heading");
                let map = editor.display_snapshot(cx);
                let heading = map
                    .buffer_snapshot()
                    .anchor_before(MultiBufferOffset(offset));
                let row = editor::display_map::ToDisplayPoint::to_display_point(&heading, &map);
                let row = row.row();
                let y = map.visual_y_for_row(f64::from(row.0))
                    + f64::from(map.row_space(row).above)
                    - rows_above;
                let position = gpui::point(0., map.row_for_visual_y(y));
                editor.set_scroll_position(position, window, cx);
            });
            draw_frame(&mut cx);
            let is_near = rows_above < 4.;
            assert_eq!(
                cx.cx.debug_bounds(STRIP).is_some(),
                !is_near,
                "{rows_above} rows above, after {end:?}"
            );
        }
        cx.dispatch_action(crate::reading::ToggleReadingMode);
    }
}

#[gpui::test]
async fn test_the_strip_is_off_by_default(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state(&exercise());
    assert_eq!(strip_after_scrolling_to(20., &mut cx), None);

    cx.dispatch_action(TogglePinnedQuestion);
    assert!(strip_after_scrolling_to(20., &mut cx).is_some());
    cx.dispatch_action(TogglePinnedQuestion);
    assert_eq!(strip_after_scrolling_to(20., &mut cx), None);

    set_pinned_question(true, &mut cx);
    assert_eq!(
        strip_after_scrolling_to(20., &mut cx),
        None,
        "the note's own choice stands"
    );
}

#[gpui::test]
async fn test_the_strip_goes_away_with_live_preview(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.set_state(&exercise());
    assert!(strip_after_scrolling_to(20., &mut cx).is_some());
    cx.dispatch_action(ToggleLivePreview);
    assert_eq!(strip_after_scrolling_to(20., &mut cx), None);
}

#[gpui::test]
async fn test_the_strip_hides_over_the_cursor(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.set_state(&exercise());

    let mut strip_with_cursor_on = |row: u32| {
        cx.update_editor(|editor, window, cx| {
            editor.change_selections(
                editor::SelectionEffects::no_scroll(),
                window,
                cx,
                |selections| selections.select_ranges([Point::new(row, 0)..Point::new(row, 0)]),
            );
        });
        strip_after_scrolling_to(20., &mut cx)
    };
    assert_eq!(strip_with_cursor_on(20), None);
    assert!(
        strip_with_cursor_on(21).is_some(),
        "the strip is one row high, and the cursor is on the next"
    );
    assert!(
        strip_with_cursor_on(19).is_some(),
        "the cursor is out of view"
    );
}

/// While reading nobody sees the cursor, and a folded question is opened by going to it.
#[gpui::test]
async fn test_the_strip_on_a_page_being_read(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let working = "working\n\n".repeat(60);
    cx.set_state(&format!("> [!question]- Why?\n> Think.\n\n{working}ˇlast"));
    cx.dispatch_action(crate::reading::ToggleReadingMode);
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(
            editor::SelectionEffects::no_scroll(),
            window,
            cx,
            |selections| selections.select_ranges([Point::new(43, 0)..Point::new(43, 0)]),
        );
    });
    let row = cx.update_editor(|editor, _, cx| {
        let map = editor.display_snapshot(cx);
        let row = editor::display_map::ToDisplayPoint::to_display_point(&Point::new(43, 0), &map);
        f64::from(row.row().0)
    });
    assert!(strip_after_scrolling_to(row, &mut cx).is_some());

    let editor = cx.editor.clone();
    assert!(callout_body_editors(&editor, &mut cx.cx).is_empty());
    click_debug_element(&mut cx, STRIP);
    draw_frame(&mut cx);
    assert_eq!(
        cx.update_editor(|editor, _, cx| editor.scroll_position(cx).y),
        0.
    );
    let body = only_callout_body(&mut cx);
    let text = body.read_with(&cx.cx, |body, cx| body.text(cx));
    assert!(text.contains("Think."), "{text}");
}

#[gpui::test]
async fn test_the_strip_hides_over_any_cursor(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.set_state(&exercise());

    let mut strip_with_cursors_on = |rows: [u32; 2]| {
        cx.update_editor(|editor, window, cx| {
            editor.change_selections(
                editor::SelectionEffects::no_scroll(),
                window,
                cx,
                // The last one is the newest.
                |selections| {
                    selections.select_ranges(rows.map(|row| Point::new(row, 0)..Point::new(row, 0)))
                },
            );
        });
        strip_after_scrolling_to(20., &mut cx)
    };
    assert_eq!(strip_with_cursors_on([20, 24]), None);
    assert!(strip_with_cursors_on([21, 24]).is_some());
}

fn words_shown(cx: &mut EditorTestContext) -> usize {
    cx.update_editor(|editor, _, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon.question_strip.fitting
    })
}

#[gpui::test]
async fn test_the_strip_is_two_rows_at_most(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let question = "Find every force in the cable. ".repeat(60);
    cx.set_state(&exercise().replace("Find the force.", &question));

    let strip = strip_after_scrolling_to(40., &mut cx).expect("the question is out of view");
    let row = line_height(&mut cx);
    assert_eq!(strip.size.height, row * 2. + gpui::px(1.));
    let shown = words_shown(&mut cx);
    assert!((10..200).contains(&shown), "{shown} words");

    // A question that fits takes no more than it needs, and shows all of it.
    cx.set_state(&exercise());
    let strip = strip_after_scrolling_to(40., &mut cx).expect("the question is out of view");
    assert_eq!(strip.size.height, row + gpui::px(1.));
    assert_eq!(words_shown(&mut cx), 3);
}

#[gpui::test]
async fn test_clicking_the_strip_goes_to_the_question(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let note = exercise();
    cx.set_state(&note);
    strip_after_scrolling_to(40., &mut cx);

    let at = cx.cx.debug_bounds(STRIP).expect("the strip").center();
    let (left, none) = (gpui::MouseButton::Left, gpui::Modifiers::none());
    cx.cx.simulate_mouse_down(at, left, none);
    let to = at + gpui::point(gpui::px(3.), gpui::px(3.));
    cx.cx.simulate_mouse_up(to, left, none);
    draw_frame(&mut cx);
    let top_row = cx.update_editor(|editor, _, cx| editor.scroll_position(cx).y);
    assert!(top_row > 1., "a drag goes nowhere: {top_row}");

    click_debug_element(&mut cx, STRIP);
    draw_frame(&mut cx);
    let (cursor, top_row) = cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        (
            editor.selections.newest::<Point>(&snapshot).range(),
            editor.scroll_position(cx).y,
        )
    });
    assert_eq!(cursor, Point::new(0, 0)..Point::new(0, 0));
    assert!(top_row < 1., "scrolled to row {top_row}");
    assert_eq!(cx.cx.debug_bounds(STRIP), None);
    assert_eq!(cx.buffer_text(), note.replace('ˇ', ""));
}

#[gpui::test]
async fn test_a_callout_question_is_pinned_and_its_body_pins_nothing(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.set_state(&format!(
        "intro\n\n> [!question] Beam\n> ## Exercise\n> Find it.\n>\n> ### Step\n> text\n\n{}ˇ",
        "working\n\n".repeat(60)
    ));

    assert_eq!(strip_after_scrolling_to(0., &mut cx), None);
    let editor = cx.editor.clone();
    let bodies = callout_body_editors(&editor, &mut cx.cx);
    assert_eq!(bodies.len(), 1);
    bodies[0].read_with(&cx.cx, |body, _| {
        let addon = body.addon::<LivePreviewAddon>().expect("live preview");
        assert!(addon.question_strip.questions.is_empty());
    });

    let below_question = cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        Point::new(8, 0).to_display_point(&snapshot).row().0
    });
    let below_question = f64::from(below_question);
    assert_eq!(strip_after_scrolling_to(below_question - 1., &mut cx), None);
    assert!(strip_after_scrolling_to(below_question, &mut cx).is_some());
}

#[gpui::test]
async fn test_a_question_inside_another_callout_is_pinned(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let note = |exercise_end: &str, end: &str| {
        format!(
            "> [!example] Exercise\n>\n> > [!question]\n> > Find it.\n>\n{}{exercise_end}\n{}{end}",
            "> inside\n>\n".repeat(30),
            "after\n\n".repeat(60),
        )
    };

    // Drawn, the whole outer callout stands in for the question.
    cx.set_state(&note("", "ˇ"));
    strip_after_scrolling_to(0., &mut cx);
    let after_callout = cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        Point::new(65, 0).to_display_point(&snapshot).row().0
    });
    let after_callout = f64::from(after_callout);
    assert_eq!(strip_after_scrolling_to(after_callout - 1., &mut cx), None);
    assert_eq!(strip_after_scrolling_to(after_callout, &mut cx), None);

    // With the cursor in it, it is source, and the question has rows of its own.
    cx.set_state(&note("> ˇlast\n", ""));
    assert_eq!(strip_after_scrolling_to(3., &mut cx), None);
    assert!(strip_after_scrolling_to(4., &mut cx).is_some());
}

/// The question reads as it does in the note.
#[gpui::test]
async fn test_what_the_note_hides_is_not_in_the_strip(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.set_state(indoc::indoc! {"
        ˇ# Exercise 1 %%from the book%%

        > [!question] Beam %%easy%% ^beam
        > Find $F$, %%it is 3%% then
        > %%
        > Use the lever.
        > %%
        > end `%%` with `%%`. ^find
        >
        > ![[beam.png]] ^figure

        # Exercise 2: why? %%Part b%% ^two
        %%A hint.%%

        # Notes %%no question%%

        %%
        > [!question] Old
        %%

        # Exercise 3

        %%hint%% Find **F%%c%%** or **%%two words%%G** of the be%%x y%%am, 5 kN%%check%%.
    "});
    cx.executor().run_until_parked();
    let shown = cx.update_editor(|editor, _, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon
            .question_strip
            .questions
            .iter()
            .map(|question| drawn(&words(&question.text)))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        shown,
        [
            "Find <F>, then end `%%` with `%%`.",
            "Exercise 2: why?",
            "Find *F* or *G* of the beam, 5 kN."
        ]
    );
}

#[test]
fn test_blanked_text_keeps_its_offsets_and_its_quotes() {
    let blank = |text: &str, hidden: &str| {
        let start = text.find(hidden).expect("in the text");
        blank_ranges(text, &[start..start + hidden.len()]).replace(BLANKED, "_")
    };
    assert_eq!(blank("a %%é b%% c", "%%é b%%"), "a ________ c");
    assert_eq!(
        blank("> a %%b > c\n> > d%% e", "%%b > c\n> > d%%"),
        "> a _______\n> > ___ e"
    );
}

/// The strip draws displayed formulas at the size of inline ones, which
/// nothing else in the note asks for.
#[gpui::test]
async fn test_the_strip_typesets_its_formulas(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.set_state(&exercise().replace("Find the force.", "Show that\n\n$$F = ma$$"));
    let is_typeset = |cx: &mut EditorTestContext| {
        cx.executor().run_until_parked();
        cx.update_editor(|editor, _, cx| {
            let key = MathKey {
                source: "F = ma".into(),
                style: MathStyle::Inline,
            };
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            addon.math_keys.contains(&key)
                && matches!(
                    cx.global::<MathCache>().entries.get(&key),
                    Some(MathEntry::Ready { .. })
                )
        })
    };
    assert!(is_typeset(&mut cx));
    assert!(strip_after_scrolling_to(40., &mut cx).is_some());

    set_pinned_question(false, &mut cx);
    assert!(!is_typeset(&mut cx));
}

#[gpui::test]
async fn test_a_question_asked_again_takes_the_strip(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.set_state(&exercise().replace('ˇ', "").replacen("## E", "ˇ## E", 1));
    cx.update_editor(|editor, _, cx| {
        let strip = Strip::AskedAgain {
            question: "why $x$?".into(),
            line: editor
                .buffer()
                .read(cx)
                .snapshot(cx)
                .anchor_before(Point::new(30, 0)),
            line_text: "working".into(),
        };
        show_asked_again(editor, Some(strip), cx);
    });
    assert!(
        strip_after_scrolling_to(0., &mut cx).is_some(),
        "it shows at the top of a note, where the cursor starts"
    );

    click_debug_element(&mut cx, STRIP);
    let row = cx.update_editor(|editor, _, cx| {
        let snapshot = editor.display_snapshot(cx);
        editor.selections.newest::<Point>(&snapshot).head().row
    });
    assert_eq!(row, 30);

    cx.update_editor(|editor, _, cx| show_asked_again(editor, None, cx));
    assert_eq!(strip_after_scrolling_to(0., &mut cx), None);
    assert!(
        strip_after_scrolling_to(10., &mut cx).is_some(),
        "the pinned question is back"
    );
}

/// Only one question shows at a time, and a formula is kept for as long as it
/// is asked for.
#[gpui::test]
async fn test_only_the_question_shown_has_its_formulas_typeset(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let note = (0..5)
        .map(|index| {
            let work = "working\n".repeat(60);
            format!("> [!question]- Part\n> Find $x_{index}$ now.\n\n{work}\n")
        })
        .collect::<String>();
    cx.set_state(&format!("ˇ\n\n{note}{}", "more\n".repeat(60)));
    let requested = |cx: &mut EditorTestContext| {
        cx.executor().run_until_parked();
        cx.update_editor(|editor, _, _| {
            let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
            let mut keys = addon
                .math_keys
                .iter()
                .map(|key| key.source.to_string())
                .collect::<Vec<_>>();
            keys.sort();
            keys
        })
    };
    assert_eq!(requested(&mut cx), Vec::<String>::new());
    assert!(strip_after_scrolling_to(30., &mut cx).is_some());
    assert!(requested(&mut cx).contains(&"x_0".to_string()));
    assert!(strip_after_scrolling_to(230., &mut cx).is_some());
    let keys = requested(&mut cx);
    assert!(
        keys.len() <= 2 && keys.contains(&"x_3".to_string()),
        "{keys:?}"
    );
    cx.update_editor(|editor, _, cx| recompute(editor, cx));
    assert_eq!(requested(&mut cx), ["x_3"]);
}

/// The strip is put away while the question itself is in view, so its callout
/// has to show it.
#[gpui::test]
async fn test_going_to_a_folded_question_under_a_sheet_unfolds_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let work = "working\n\n".repeat(60);
    cx.set_state(&format!(
        "> [!question]- Part\n> Find it.\n\n{work}ˇlast\n\nmore\n"
    ));
    assert!(strip_after_scrolling_to(30., &mut cx).is_some());
    assert_eq!(callout_collapse_states(&mut cx), [true]);
    cx.dispatch_action(crate::ToggleSheet);
    assert!(strip_after_scrolling_to(30., &mut cx).is_some());
    click_debug_element(&mut cx, STRIP);
    draw_frame(&mut cx);
    let has_sheet = cx.update_editor(|editor, _, _| {
        let addon = editor.addon::<LivePreviewAddon>().expect("live preview");
        addon.sheet.is_some()
    });
    assert!(has_sheet);
    assert_eq!(callout_collapse_states(&mut cx), [false]);
}

#[test]
fn test_a_question_written_as_tasks_has_no_boxes() {
    let note =
        "## Exercise 3\n- [ ] Find the force $F$.\n- [x] Show that $a = b$.\n\n## Solution\nso\n";
    let questions = questions(note);
    let text = question_for(note, &questions, "so").expect("it is a question");
    assert!(!text.contains('['), "{text}");
    assert!(text.contains("Find the force $F$.") && text.contains("Show that $a = b$."));

    let note =
        "## Exercise 3\n1. [ ] Find the force $F$.\n2) [x] Show that $a = b$.\n\n## Solution\nso\n";
    let questions = crate::question_strip::questions(note);
    assert_eq!(
        question_for(note, &questions, "so"),
        Some("1. Find the force $F$. 2) Show that $a = b$.")
    );
}

#[test]
fn test_a_plan_is_no_question() {
    for tasks in [
        "- [ ] Write the plan",
        "- [ ] Write the plan\n- [x] Find the book\n\n* [X] Draw the beam",
        "1. [ ] Write the plan\n2. [ ] Find the book",
        "- [ ] Write the plan\n\n---\n\n- [ ] Find the book",
        "- [ ] Write the plan\n  - [ ] Find the book\n  - Draw the beam\n- [ ]",
    ] {
        for after in [
            "### Log",
            "## Notes\n\n### Solution",
            "### Exercise 4\n\n### Solution",
            "#### Solution of exercise 4",
        ] {
            let note = format!("### Exercise 3\n{tasks}\n\n{after}\nwork\n");
            assert!(questions(&note).is_empty(), "{note}");
        }
        let note = format!("### Exercise 3\n{tasks}\n");
        assert!(questions(&note).is_empty(), "{note}");
        // It is one with its solution below it.
        for after in [
            "### Solution",
            "### 4. Solutions",
            "### Model answer",
            "### Réponse",
            "### Corrigé",
            "#### Solution",
            "#### Solution of exercise 3",
            "### Log\n\n#### Answer",
        ] {
            let note = format!("### Exercise 3\n{tasks}\n\n#### Sketch\n\n{after}\nwork\n");
            let questions = questions(&note);
            let text = question_for(&note, &questions, "work").expect("it is a question");
            assert!(text.contains("Write the plan"), "{text}");
        }
    }

    // With text of its own it is one, and so is a heading that asks.
    for note in [
        "### Exercise 3\nA beam of 5 m.\n\n- [ ] Find its weight.\n\n### Log\nwork\n",
        "### Exercise 3\n- [ ] Draw the beam.\n- Find its weight.\n\n### Log\nwork\n",
        "### Exercise 3: is it stable?\n- [ ] Write the plan\n\n### Log\nwork\n",
    ] {
        let questions = questions(note);
        assert!(question_for(note, &questions, "work").is_some(), "{note}");
    }
}

#[test]
fn test_tasks_with_work_on_one_of_them_are_a_question() {
    let tasks = "- [ ] (a) Find the force.\n- [ ] (b) Show that it is stable.";
    for after in [
        "#### (a) The force",
        "### (a) The force",
        "### Log\n\n#### b) Stable",
    ] {
        let note = format!("### Exercise 3\n{tasks}\n\n{after}\nwork\n");
        let questions = questions(&note);
        assert!(question_for(&note, &questions, "work").is_some(), "{note}");
    }
    for (title, after) in [
        ("Exercise 3", "### (c) The mass"),
        ("Exercise 3", "## (a) The force"),
        ("Exercise 3", "### Exercise 4\n\n#### (a) The force"),
        ("(d) Exercise 3", "### (a) The force"),
        ("Exercise 3", "### Exercise 4 (a)"),
    ] {
        let note = format!("### {title}\n{tasks}\n\n{after}\nwork\n");
        assert!(questions(&note).is_empty(), "{note}");
    }
}

/// Such a heading can also begin the next question.
#[test]
fn test_tasks_with_work_under_a_question_heading_are_a_question() {
    let named = "- [ ] (a) Find the force.\n- [ ] (b) Show that it is stable.";
    let numbered = "1. [ ] Find the force.\n2. [ ] Show that it is stable.";
    let plain = "- [ ] Find the force.\n- [ ] Show that it is stable.";
    for (tasks, after) in [
        (named, "#### Question a\nwork"),
        (named, "### Question a\nwork"),
        (named, "#### Exercise 3 (a)\nwork"),
        (numbered, "#### Question 1\nwork"),
        (plain, "#### Question 1\nwork\n\n### Solution\nso"),
        (plain, "#### Exercise 3, again\nwork\n\n### Solution\nso"),
    ] {
        let note = format!("### Exercise 3\n{tasks}\n\n{after}\n");
        let questions = questions(&note);
        let text = question_for(&note, &questions, "work").expect("it is a question");
        assert!(text.contains("Find the force"), "{note}: {text}");
    }
    let note = format!("### Exercise 3\n{plain}\n\n#### Question 1\nHow?\n\n### Solution\nso\n");
    assert_eq!(texts(&questions(&note)), ["How?"]);

    // The solution is that of the callout.
    let note = format!(
        "### Exercise 3\n{plain}\n\n### Theory\n> [!question] Why does it hold?\n\n### Solution\nso\n"
    );
    assert_eq!(texts(&questions(&note)), ["Why does it hold?"]);
}

#[test]
fn test_tasks_beside_something_to_look_at_are_a_question() {
    for thing in [
        "![[beam.png]]",
        "![beam](beam.png)",
        "| a | b |\n| - | - |\n| 1 | 2 |",
        "```\nlet a = 1;\n```",
        "> [!note] Box\n> The beam is light.",
    ] {
        for body in [
            format!("{thing}\n\n- [ ] Find its weight."),
            format!("- [ ] Find its weight.\n\n{thing}\n\n- [ ] Draw the beam."),
        ] {
            let note = format!("### Exercise 3\n{body}\n\n### Log\nwork\n");
            let questions = questions(&note);
            assert!(question_for(&note, &questions, "work").is_some(), "{note}");
        }
    }
}

#[test]
fn test_a_plan_ends_the_question_before_it() {
    let note = "### Exercise 2\nHow?\n\n### Exercise 3\n- [ ] Write the plan\n\n### Log\nwork\n";
    let questions = questions(note);
    assert_eq!(texts(&questions), ["How?"]);
    assert_eq!(question_for(note, &questions, "- [ ]"), None);
    assert_eq!(question_for(note, &questions, "work"), None);

    let note = "## Problem\n- [ ] Write the plan\n\n### Question 1\nHow?\n\nwork\n";
    let questions = crate::question_strip::questions(note);
    assert_eq!(texts(&questions), ["How?"]);
}

/// Turning the page moves by a whole screen, so what was at the foot would come under the pinned
/// question. What comes next stands right below it instead.
#[gpui::test]
async fn test_a_turned_page_hides_nothing_under_the_question(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let work = (0..120)
        .map(|index| format!("work {index}.\n"))
        .collect::<String>();
    cx.set_state(&format!(
        "## Exercise 1\n\nFind the force.\n\n### Step\nˇ\n{work}"
    ));
    let turn = |cx: &mut EditorTestContext| {
        for _ in 0..3 {
            draw_frame(cx);
            cx.cx.update(|window, cx| window.simulate_next_frame(cx));
        }
    };
    let place = |line: u32, cx: &mut EditorTestContext| {
        cx.update_editor(|editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let start = map.buffer_snapshot().anchor_after(Point::new(line, 0));
            editor.window_y_of_text(start, &map, window, cx)
        })
        .expect("the note is drawn")
    };
    cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            // With the cursor at the foot, Page Down turns the whole page.
            selections.select_ranges([Point::new(54, 0)..Point::new(54, 0)]);
        });
        editor.set_scroll_position(gpui::point(0., 10.), window, cx);
    });
    turn(&mut cx);
    let text = cx.update_editor(|editor, _, _| *editor.last_bounds().expect("drawn"));
    // The last line that is all on the page.
    let last = (10..120)
        .take_while(|&line| place(line, &mut cx).end <= text.bottom() + gpui::px(1.5))
        .last()
        .expect("some are drawn");

    cx.dispatch_action(editor::actions::MovePageDown::default());
    turn(&mut cx);
    let strip = cx.cx.debug_bounds(STRIP).expect("the question is pinned");
    let seen = place(last + 1, &mut cx);
    assert!(
        (seen.start - strip.bottom()).abs() <= gpui::px(1.),
        "{seen:?} {strip:?}"
    );
}

#[test]
fn the_strip_stops_at_the_end_of_the_outer_box() {
    for folded in ["-", "+", ""] {
        let note = format!(
            "> [!example]{folded} Run\n> > [!question] Why so fast?\n>\n> Here is the answer.\n\nUnrelated words.\n"
        );
        let list = questions(&note);
        assert_eq!(question_for(&note, &list, "Unrelated"), None);
        if folded != "-" {
            assert_eq!(question_for(&note, &list, "Here is"), Some("Why so fast?"));
        }
    }
}

#[gpui::test]
async fn the_strip_belongs_to_the_part_that_starts_the_page(cx: &mut TestAppContext) {
    use super::reading_behaviour::{active, frames, press, read, switch};
    let mut note = String::from(
        "# Exercise\n\n> [!question] Task\n> A bar hangs from a wire.\n> 1. Find the load.\n> 2. Find the length.\n> 3. Find the mass.\n\n",
    );
    note += &"Measure the wire carefully.\n".repeat(12);
    note += "\n";
    for i in 1..=3 {
        note += &format!(
            "## {i}. Trial {i}\n\n{}\n",
            "The result of the run.\n".repeat(14)
        );
    }
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    super::writing_pages::pin_question(&mut vault);
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(1000.), gpui::px(630.)));
    frames(&mut vault);
    switch(&mut vault);
    let editor = active(&mut vault);
    let mut seen = Vec::new();
    for _ in 0..5 {
        let before = super::writing_pages::scrolled(&mut vault);
        press(&mut vault, "pagedown");
        if (super::writing_pages::scrolled(&mut vault) - before).abs() < 0.05 {
            break;
        }
        let text = editor.read_with(vault.cx, |editor, _| {
            let strip = &editor
                .addon::<LivePreviewAddon>()
                .expect("a note")
                .question_strip;
            (strip.covered() > gpui::px(0.))
                .then(|| strip.drawn.clone())
                .flatten()
        });
        let page = vault
            .cx
            .read(|cx| crate::page::page_in_sight(&editor, cx))
            .expect("a page");
        let titles = (1..=3)
            .map(|i| {
                super::reading_behaviour::line_of(&mut vault, &format!("Trial {i}")).start
                    - f32::from(page.top())
            })
            .collect::<Vec<_>>();
        let half = f32::from(page.size.height) / 2.;
        seen.push((text.unwrap_or_default(), titles, half));
    }
    for (i, word) in ["load", "length", "mass"].into_iter().enumerate() {
        let title = seen
            .iter()
            .find(|(_, titles, half)| (-1.5..*half).contains(&titles[i]));
        assert!(
            title.is_some_and(|(text, _, _)| text == &format!("{}. Find the {word}.", i + 1)),
            "{word} {seen:?}"
        );
    }
}

#[test]
fn the_work_on_the_outer_question_continues_after_a_box() {
    let note = "## Exercise 2\n\nFind the load.\n\n### Work\n\n> [!example]- Trial\n> > [!question] Find the length.\n>\n> Here is the length.\n\nBack to the load.";
    assert_eq!(
        question_for(note, &questions(note), "Back to"),
        Some("Find the load.")
    );
}

#[gpui::test]
async fn the_strip_follows_a_long_open_box(cx: &mut TestAppContext) {
    use super::reading_behaviour::{active, frames, press, read, switch};
    let note = format!(
        "> [!example] Trial\n>\n> > [!question] Find the length.\n>\n{}\n{}",
        "> The answer comes later.\n>\n".repeat(38),
        "More words.\n\n".repeat(42)
    );
    let mut vault = read(cx, &[("Note.md", &note)], "Note.md").await;
    super::writing_pages::pin_question(&mut vault);
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(1000.), gpui::px(630.)));
    frames(&mut vault);
    switch(&mut vault);
    press(&mut vault, "pagedown");
    let editor = active(&mut vault);
    assert!(
        editor.read_with(vault.cx, |editor, _| crate::question_strip::covered(editor)
            > gpui::px(0.))
    );
    for _ in 0..10 {
        press(&mut vault, "pagedown");
    }
    assert!(
        editor.read_with(vault.cx, |editor, _| crate::question_strip::covered(editor)
            == gpui::px(0.))
    );
}

#[gpui::test]
async fn the_strip_ignores_a_folded_example(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let note = format!(
        "> [!example]- Trial\n> > [!question] Find the length.\n>\n> Here is the length.\n\n{}ˇlast",
        "Read on.\n\n".repeat(45)
    );
    cx.set_state(&note);
    for _ in 0..2 {
        assert_eq!(strip_after_scrolling_to(12., &mut cx), None);
        cx.dispatch_action(crate::reading::ToggleReadingMode);
    }
}

fn question_on_page(vault: &mut super::note_files::Vault) -> Option<String> {
    super::reading_behaviour::active(vault).read_with(vault.cx, |editor, _| {
        let strip = &editor
            .addon::<LivePreviewAddon>()
            .expect("a note")
            .question_strip;
        (strip.covered() > gpui::px(0.))
            .then(|| strip.drawn.clone())
            .flatten()
    })
}

#[gpui::test]
async fn the_strip_stays_on_a_short_last_page(cx: &mut TestAppContext) {
    use super::reading_behaviour::{frames, line_of, press, read, switch};
    let mut note = String::from("## Problem statement\n\nFind the rate.\n\n## Solution\n\n");
    note += &"Working steadily.\n".repeat(44);
    note += "Last step.\n\n";
    let mut vault = read(cx, &[("Test.md", &note)], "Test.md").await;
    super::writing_pages::pin_question(&mut vault);
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(1000.), gpui::px(680.)));
    frames(&mut vault);
    switch(&mut vault);
    for _ in 0..8 {
        press(&mut vault, "pagedown");
        assert_eq!(
            question_on_page(&mut vault).as_deref(),
            Some("Find the rate.")
        );
        if line_of(&mut vault, "Last step.").end <= 680. {
            return;
        }
    }
    panic!("did not reach the last step");
}

#[gpui::test]
async fn a_check_after_the_result_does_not_put_every_part_in_the_strip(cx: &mut TestAppContext) {
    use super::reading_behaviour::{active, frames, line_of, press, read, switch};
    let mut note = String::from(
        "# Exercise 7\n\n> [!question] Task\n> A spring holds a weight.\n> 1. Find the force.\n> 2. Find the length.\n> 3. Find the energy.\n\n## 1. Force\n\n",
    );
    note += &"Work on the first part.\n".repeat(12);
    note += "\n## 2. Length\n\n";
    note += &"Work on the second part.\n".repeat(12);
    note += "\n## 3. Energy\n\n";
    note += &"Work on the third part.\n".repeat(17);
    note += "\nFinal value.\n\n> [!summary] Results\n> The spring stores energy.\n\n## Check\n\n";
    note += &"A different method.\n".repeat(15);
    let mut vault = read(cx, &[("Test.md", &note)], "Test.md").await;
    super::writing_pages::pin_question(&mut vault);
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(1000.), gpui::px(630.)));
    frames(&mut vault);
    switch(&mut vault);
    let editor = active(&mut vault);
    for _ in 0..6 {
        press(&mut vault, "pagedown");
        let page = vault
            .cx
            .read(|cx| crate::page::page_in_sight(&editor, cx))
            .expect("page");
        let result = line_of(&mut vault, "Final value.");
        if result.start >= f32::from(page.top()) - 1. && result.end <= f32::from(page.bottom()) + 1.
        {
            assert!(line_of(&mut vault, "## Check").start < f32::from(page.bottom()));
            assert_eq!(
                question_on_page(&mut vault).as_deref(),
                Some("3. Find the energy.")
            );
            return;
        }
    }
    panic!("did not see the result");
}

#[gpui::test]
async fn the_strip_follows_the_first_work_on_each_page_in_both_directions(cx: &mut TestAppContext) {
    use super::reading_behaviour::{active, frames, line_of, press, read, switch};
    let mut note = String::from("# Test\n\n## Problem statement\n\n");
    let counts = [22, 7, 28, 12, 21, 17];
    let mut lines = Vec::new();
    for i in 1..=counts.len() {
        note += &format!("{i}. Find the load at point {i}.\n");
    }
    note += "\n## Solution\n";
    for (index, count) in counts.into_iter().enumerate() {
        let part = index + 1;
        note += &format!("\n### {part}. Point {part}\n\n");
        for step in 1..=count {
            let line = format!("Measurement {part}-{step}.");
            note += &format!("{line}\n");
            lines.push((part, line));
        }
    }
    let mut vault = read(cx, &[("Test.md", &note)], "Test.md").await;
    super::writing_pages::pin_question(&mut vault);
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(1000.), gpui::px(630.)));
    frames(&mut vault);
    switch(&mut vault);
    let editor = active(&mut vault);
    let mut seen = Vec::new();
    let mut shared = 0;
    for key in ["pagedown", "pageup"] {
        for _ in 0..15 {
            let before = super::writing_pages::scrolled(&mut vault);
            press(&mut vault, key);
            let after = super::writing_pages::scrolled(&mut vault);
            if (after - before).abs() < 0.05 || after < 0.05 {
                break;
            }
            let page = vault
                .cx
                .read(|cx| crate::page::page_in_sight(&editor, cx))
                .expect("page");
            let visible = lines
                .iter()
                .filter(|(_, name)| {
                    let at = line_of(&mut vault, name);
                    at.start >= f32::from(page.top()) - 1.
                        && at.end <= f32::from(page.bottom()) + 1.
                })
                .map(|(part, _)| *part)
                .collect::<Vec<_>>();
            let text = question_on_page(&mut vault);
            if let Some(&first) = visible.first()
                && visible.iter().take_while(|&&part| part == first).count() >= 3
            {
                if visible.last() != Some(&first) {
                    shared += 1;
                }
                seen.push((key, first, text));
            }
        }
    }
    for key in ["pagedown", "pageup"] {
        assert!(seen.iter().any(|&(direction, _, _)| direction == key));
    }
    assert!(
        shared >= 2,
        "two questions share a page on the way down and back"
    );
    for (key, part, text) in &seen {
        assert_eq!(
            text.as_deref(),
            Some(format!("{part}. Find the load at point {part}.").as_str()),
            "{key} {seen:?}"
        );
    }
}

#[gpui::test]
async fn only_a_short_tail_can_give_way_to_a_heading_in_the_top_third(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("## 1. First\nFirst step\nAnother step\nResult\n\n## 2. Next\nˇWork");
    draw_frame(&mut cx);
    cx.update_editor(|editor, _, cx| {
        let next = editor.text(cx).find("## 2.").expect("heading");
        let map = editor.display_snapshot(cx);
        let buffer = map.buffer_snapshot();
        let ahead = |line, height| {
            let at = buffer.anchor_before(Point::new(line, 0));
            let y = map.visual_y_for_row(f64::from(at.to_display_point(&map).row().0));
            crate::question_strip::after_short_tail(
                &map,
                at.to_display_point(&map).row(),
                y..y + height,
                next,
            )
        };
        assert_eq!(ahead(1, 30.), None);
        assert_eq!(ahead(2, 30.), Some(next));
        assert_eq!(ahead(2, 6.), None);
    });
}

#[gpui::test]
async fn a_folded_question_does_not_name_unrelated_boxes(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let boxes = "> [!tip] Tools\n> Always clean the ruler.\n\n".repeat(36);
    for fold in ["-", "+", ""] {
        let work = "Use the measured distance.\n".repeat(90);
        cx.set_state(&format!("# Box samples\n\n> [!question]{fold} A sample\n> What is the rate?\n\n{boxes}## Solution\n\n{work}ˇEnd."));
        for _ in 0..2 {
            for _ in 0..3 {
                draw_frame(&mut cx);
            }
            cx.update_editor(|editor, window, cx| {
                editor.set_scroll_position(gpui::point(0., 16.), window, cx);
            });
            draw_frame(&mut cx);
            assert_eq!(cx.cx.debug_bounds(STRIP), None);
            let at = cx.update_editor(|editor, _, cx| {
                let offset = editor.text(cx).find("## Solution").expect("heading");
                let map = editor.display_snapshot(cx);
                let heading = map
                    .buffer_snapshot()
                    .anchor_before(MultiBufferOffset(offset));
                f64::from(heading.to_display_point(&map).row().0)
            });
            let top = cx.update_editor(|editor, _, cx| editor.scroll_position(cx).y);
            assert!(
                (8. ..at).contains(&top),
                "inside the other boxes: {top} {at}"
            );
            cx.update_editor(|editor, window, cx| {
                editor.set_scroll_position(gpui::point(0., at + 8.), window, cx)
            });
            draw_frame(&mut cx);
            assert!(cx.cx.debug_bounds(STRIP).is_some());
            cx.dispatch_action(crate::reading::ToggleReadingMode);
        }
    }
}

#[gpui::test]
async fn a_heading_just_below_the_tail_of_a_figure_names_the_new_part(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.cx
        .simulate_resize(gpui::size(gpui::px(700.), gpui::px(900.)));
    let work = "Working steadily.\n".repeat(48);
    let figure = super::writing_pages::drawing(250);
    cx.set_state(&format!("## Problem statement\n\n1. Find the rate.\n2. Find the time.\n\n## 1. Rate\n\n{work}\n{figure}## 2. Time\n\n{work}ˇEnd."));
    // The line puts the cursor at the heading and scrolls it to the place where the reader chose
    // it, near the top of the window. The wheel leaves the cursor where it is.
    for (is_read, is_jump, rows) in [
        (true, true, 4.6),
        (true, false, 4.6),
        (true, false, 8.),
        (false, false, 8.),
    ] {
        if cx.editor(|editor, _, _| crate::reading::is_reading(editor)) != is_read {
            cx.dispatch_action(crate::reading::ToggleReadingMode);
        }
        for _ in 0..3 {
            draw_frame(&mut cx);
        }
        let at = line_height(&mut cx) * rows;
        let heading = cx.update_editor(|editor, window, cx| {
            let offset = editor.text(cx).find("## 2. Time").expect("heading");
            let map = editor.display_snapshot(cx);
            let heading = map
                .buffer_snapshot()
                .anchor_after(MultiBufferOffset(offset));
            let cursor = if is_jump {
                heading
            } else {
                map.buffer_snapshot().anchor_after(MultiBufferOffset(0))
            };
            editor.change_selections(editor::SelectionEffects::no_scroll(), window, cx, |all| {
                all.select_anchor_ranges([cursor..cursor])
            });
            heading
        });
        for _ in 0..8 {
            cx.update_editor(|editor, _, cx| editor.scroll_text_to_window_y(heading, at, cx));
            draw_frame(&mut cx);
        }
        let (text, drawn_at) = cx.update_editor(|editor, window, cx| {
            let map = editor.display_snapshot(cx);
            let position = editor
                .window_y_of_text(heading, &map, window, cx)
                .expect("position")
                .start;
            let addon = editor.addon::<LivePreviewAddon>().expect("note");
            (addon.question_strip.drawn.clone(), position)
        });
        assert!((drawn_at - at).abs() < gpui::px(2.), "{drawn_at:?} {at:?}");
        assert!(cx.cx.debug_bounds(STRIP).is_some());
        assert_eq!(
            text.as_deref(),
            Some("2. Find the time."),
            "{is_read} {is_jump} {rows}"
        );
    }
}

/// `Solution` with the first part right below it is that part, and a check after the last one is
/// still the last one: one question at a time, whether the note is read or written.
#[gpui::test]
async fn the_strip_holds_one_question(cx: &mut TestAppContext) {
    use super::reading_behaviour::{frames, line_of, press, read, switch};
    let work = "Working steadily.\n".repeat(16);
    let note = format!(
        "# Kiln\n\n## Problem statement\n\n{}\n1. Find the rate.\n2. Find the time.\n\n\
         ## Solution\n\n### 1. Rate\n\n{work}\n### 2. Time\n\n{work}\n## Check\n\n{}",
        "It is fired once.\n".repeat(12),
        "Another way.\n".repeat(70)
    );
    let mut vault = read(cx, &[("Test.md", &note)], "Test.md").await;
    super::writing_pages::pin_question(&mut vault);
    vault
        .cx
        .simulate_resize(gpui::size(gpui::px(1000.), gpui::px(630.)));
    frames(&mut vault);
    for is_read in [false, true] {
        if is_read {
            switch(&mut vault);
            press(&mut vault, "home");
        }
        let mut has_seen_solution = false;
        for _ in 0..12 {
            press(&mut vault, "pagedown");
            let Some(text) = question_on_page(&mut vault) else {
                continue;
            };
            assert_eq!(text.matches("Find").count(), 1, "{is_read}: {text}");
            let solution = line_of(&mut vault, "## Solution").start;
            if (0. ..200.).contains(&solution) {
                has_seen_solution = true;
                assert_eq!(text, "1. Find the rate.");
            }
        }
        assert!(has_seen_solution || !is_read);
        assert_eq!(
            question_on_page(&mut vault).as_deref(),
            Some("2. Find the time."),
            "{is_read}: the check goes on with the last part"
        );
    }
}

/// No heading is above the title of a note that was joined to others, so its question stayed over
/// all that came after it.
#[test]
fn test_an_exercise_under_a_top_heading_ends_with_the_next_one() {
    let task =
        "> [!question] Task\n> A beam is loaded.\n> 1. Find the force.\n> 2. Find the stress.\n";
    let joined = format!(
        "# Exercise 4: a beam\n\n{task}\n## 1. Force\n\nfirst\n\n## 2. Stress\n\nsecond\n\n\
         # Solution by hand\n\nby hand\n\n# Part 2: a joist\n\nafter\n\n## Heat\n\nlast\n"
    );
    let found = questions(&joined);
    assert_eq!(
        question_for(&joined, &found, "first"),
        Some("1. Find the force.")
    );
    assert_eq!(
        question_for(&joined, &found, "second"),
        Some("2. Find the stress.")
    );
    assert!(question_for(&joined, &found, "by hand").is_some());
    assert_eq!(question_for(&joined, &found, "after"), None);
    assert_eq!(question_for(&joined, &found, "last"), None);

    // With the work under headings of the same level it goes on, as at every other level.
    let flat = format!(
        "# Exercise 4: a beam\n\n{task}\n# 1. Force\n\nfirst\n\n## Moment\n\nmoment\n\n\
         # 2. Stress\n\nsecond\n\n# Check\n\nchecked\n"
    );
    let found = questions(&flat);
    assert_eq!(
        question_for(&flat, &found, "moment"),
        Some("1. Find the force.")
    );
    assert_eq!(
        question_for(&flat, &found, "second"),
        Some("2. Find the stress.")
    );
    assert!(question_for(&flat, &found, "checked").is_some());
}

#[test]
fn test_top_exercise_stops_before_a_new_lesson_without_work_headings() {
    let text = "# Exercise 1\n\n> [!question] Task\n> Find the mass.\n\nIt weighs little.\n\n# Heat transfer\n\nConduction.\n";
    let found = questions(text);
    assert!(question_for(text, &found, "It weighs").is_some());
    assert_eq!(question_for(text, &found, "Conduction."), None);
}

#[test]
fn test_top_exercise_keeps_parts_after_a_solution_subheading() {
    let text = "# Exercise 1\n\n> [!question] Task\n> 1. Find the mass.\n> 2. Find the speed.\n\n## Solution\n\n# 1. Mass\n\nWeigh it.\n\n# 2. Speed\n\nTime it.\n\n# Heat transfer\n\nConduction.\n";
    let found = questions(text);
    assert_eq!(
        question_for(text, &found, "Time it."),
        Some("2. Find the speed.")
    );
    assert_eq!(question_for(text, &found, "Conduction."), None);
}

#[test]
fn test_top_exercise_stops_after_a_flat_solution_and_check() {
    let text = "# Exercise 1\n\n> [!question] Task\n> Find the mass.\n\n# Solution\n\nWeigh it.\n\n# Check\n\nCheck it.\n\n# Heat transfer\n\nConduction.\n";
    let found = questions(text);
    assert!(question_for(text, &found, "Weigh it.").is_some());
    assert!(question_for(text, &found, "Check it.").is_some());
    assert_eq!(question_for(text, &found, "Conduction."), None);
}

#[gpui::test]
async fn test_a_pin_follows_an_edit_to_what_is_asked_before_the_timer(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    cx.set_state(&exercise().replace('ˇ', "").replace("force.", "forceˇ."));
    draw_frame(&mut cx);
    cx.cx.simulate_input("s");
    cx.executor().run_until_parked();
    strip_after_scrolling_to(40., &mut cx).expect("a question");
    let drawn = cx.update_editor(|editor, _, _| {
        editor
            .addon::<LivePreviewAddon>()
            .unwrap()
            .question_strip
            .drawn
            .clone()
    });
    assert_eq!(drawn.as_deref(), Some("Find the forces."));
}

#[gpui::test]
async fn test_clicking_a_pinned_question_just_after_typing_above_it(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let note = format!("Before thˇis.\n\n{}", exercise().replace('ˇ', ""));
    cx.set_state(&note);
    draw_frame(&mut cx);
    cx.cx.simulate_input("é");
    cx.executor().run_until_parked();
    cx.cx.simulate_input("雨");
    cx.executor().run_until_parked();
    assert!(cx.update_editor(|editor, _, _| {
        editor
            .addon::<LivePreviewAddon>()
            .unwrap()
            .quiet_letters
            .is_waiting()
    }));
    strip_after_scrolling_to(40., &mut cx).expect("a question");
    click_debug_element(&mut cx, STRIP);
    draw_frame(&mut cx);
    let cursor = cx.update_editor(|editor, _, cx| {
        editor
            .selections
            .newest::<Point>(&editor.display_snapshot(cx))
            .head()
    });
    assert_eq!(cx.buffer_text(), note.replace('ˇ', "é雨"));
    assert_eq!(cursor, Point::new(2, 0));
}

#[gpui::test]
async fn test_ask_again_leaves_as_soon_as_its_line_changes(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    cx.set_state("The value is 1ˇ0.\n\nA second line.");
    draw_frame(&mut cx);
    cx.update_editor(|editor, _, cx| {
        let strip = Strip::AskedAgain {
            question: "Why is it ten?".into(),
            line: editor
                .buffer()
                .read(cx)
                .snapshot(cx)
                .anchor_before(Point::new(0, 0)),
            line_text: "The value is 10.".into(),
        };
        show_asked_again(editor, Some(strip), cx);
    });
    draw_frame(&mut cx);
    assert!(cx.cx.debug_bounds(STRIP).is_some());
    cx.cx.simulate_input("2");
    draw_frame(&mut cx);
    assert_eq!(cx.buffer_text(), "The value is 120.\n\nA second line.");
    assert!(cx.cx.debug_bounds(STRIP).is_none());
}
