use super::*;
use crate::comments::{BLANKED, blank_ranges};
use crate::question_strip::{
    Piece, Question, Strip, TogglePinnedQuestion, Word, part_name, part_text, question_at,
    questions, questions_by_part, show_asked_again, words,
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
        ["Bending\nFind the *moment*.\n\nUse $M = Fd$."]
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
    assert_eq!(
        texts(&questions),
        ["Find the force in the cable.\n\nIt weighs 5 kg."]
    );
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
    let note = "## Exercise 1\nFirst.\n### Answer\none\n## Exercise 2\nSecond.\n### Answer\ntwo\n";
    let questions = questions(note);
    assert_eq!(question_for(note, &questions, "one"), Some("First."));
    assert_eq!(
        question_for(note, &questions, "## Exercise 2"),
        Some("Second.")
    );
    assert_eq!(question_for(note, &questions, "two"), Some("Second."));
}

#[test]
fn test_a_question_can_be_the_heading_itself() {
    let note = "# Exercise 3: is it stable? #\n\n## Answer\nyes\n";
    assert_eq!(texts(&questions(note)), ["Exercise 3: is it stable?"]);
}

#[test]
fn test_question_headings_in_other_spellings() {
    for heading in [
        "Énoncé",
        "ENONCE 2",
        "E\u{301}nonce\u{301}",
        "The Problem Statement",
        "Question 4.",
        "Exercise",
        "Exercice 2",
    ] {
        let note = format!("## {heading}\ntext\n");
        assert_eq!(texts(&questions(&note)), ["text"], "{heading}");
    }
    for heading in ["Problem", "Statement of the problem", "Questionnaire"] {
        let note = format!("## {heading}\ntext\n");
        assert!(questions(&note).is_empty(), "{heading}");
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
    assert_eq!(
        texts(&questions),
        [
            "Statement\nFind $F$.",
            "Find $M$.\n> [!tip] Hint",
            "Draw it."
        ]
    );
    assert_eq!(
        &note[questions[0].source.clone()],
        "> > [!question] Statement\n> > Find $F$."
    );
    for (line, text) in [
        ("> first", Some("Statement\nFind $F$.")),
        ("> [!example]- Exercise 2", None),
        ("> second", Some("Find $M$.\n> [!tip] Hint")),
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

#[test]
fn test_part_names() {
    for (heading, part) in [
        ("Part b", Some('b')),
        ("Part (b)", Some('b')),
        ("Part B: the force", Some('b')),
        ("(b) Find the force", Some('b')),
        ("b) Find the force", Some('b')),
        ("**(c)**", Some('c')),
        ("Solution to part d", Some('d')),
        ("Exercise 1 (b)", Some('b')),
        ("Velocity (v)", None),
        ("Acceleration (a): the answer", None),
        ("Problem", None),
        ("Part of the answer", None),
        ("The value of f(x)", None),
        ("A beam", None),
        ("", None),
    ] {
        assert_eq!(part_name(heading), part, "{heading}");
    }
}

#[test]
fn test_part_texts() {
    let lines = "A beam.\n\n(a) Find $F$.\n(b) Using (a), find $M$.\n(c) Draw it.";
    assert_eq!(part_text(lines, 'a'), Some("(a) Find $F$."));
    assert_eq!(part_text(lines, 'b'), Some("(b) Using (a), find $M$."));
    assert_eq!(part_text(lines, 'c'), Some("(c) Draw it."));
    assert_eq!(part_text(lines, 'd'), None);

    let bold = "**a)** Find $f(b)$.\n**b)** Draw it.";
    assert_eq!(part_text(bold, 'a'), Some("**a)** Find $f(b)$."));
    assert_eq!(part_text(bold, 'b'), Some("**b)** Draw it."));

    let one_line = "A beam (see figure b). (a) Find F. (b) Draw it.";
    assert_eq!(part_text(one_line, 'a'), Some("(a) Find F."));
    assert_eq!(part_text(one_line, 'b'), Some("(b) Draw it."));

    let in_a_sentence = "Find (a) the force, (b) the moment.";
    assert_eq!(part_text(in_a_sentence, 'a'), Some("(a) the force,"));
    assert_eq!(part_text(in_a_sentence, 'b'), Some("(b) the moment."));

    for mentioned in [
        "Parts (a) and (b) are independent. (a) Find F. (b) Draw it.",
        "Parts (a) and (b) are independent.\n- **(a)** Find F.\n- **(b)** Draw it.",
    ] {
        let part = |name| part_text(mentioned, name).map(|text| text.replace('*', ""));
        assert!(part('a').is_some_and(|text| text.starts_with("(a) Find F.")));
        assert_eq!(part('b').as_deref(), Some("(b) Draw it."), "{mentioned}");
    }
    let bare = "A beam (see Fig. b). Parts a) and b) are independent. a) Find F. b) Draw it.";
    assert_eq!(part_text(bare, 'a'), Some("a) Find F."));
    assert_eq!(part_text(bare, 'b'), Some("b) Draw it."));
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
    let questions = questions_by_part(note);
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
    let whole = "A beam. (a) Find F. (b) Draw it.\n\nintro";
    let questions = questions_by_part(note);
    for (line, text) in [
        ("intro", whole),
        ("first", "(a) Find F."),
        ("second", "(a) Find F."),
        ("third", "(b) Draw it.\n\nintro"),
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

#[gpui::test]
async fn test_the_strip_is_three_rows_at_most(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let question = "Find every force in the cable. ".repeat(60);
    cx.set_state(&exercise().replace("Find the force.", &question));

    let strip = strip_after_scrolling_to(40., &mut cx).expect("the question is out of view");
    assert_eq!(strip.size.height, line_height(&mut cx) * 3. + gpui::px(1.));
}

#[gpui::test]
async fn test_clicking_the_strip_goes_to_the_question(cx: &mut TestAppContext) {
    let mut cx = markdown_test_context(cx).await;
    set_pinned_question(true, &mut cx);
    let note = exercise();
    cx.set_state(&note);
    strip_after_scrolling_to(40., &mut cx);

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
    assert!(strip_after_scrolling_to(after_callout, &mut cx).is_some());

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
        > ![[beam.png]] ^figure
        >
        > end `%%` with `%%`. ^find

        # Exercise 2 %%Part b%% ^two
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
            "Beam Find <F>, then end `%%` with `%%`.",
            "Exercise 2",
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
    cx.set_state(&exercise().replace("Find the force.", "$$F = ma$$"));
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
