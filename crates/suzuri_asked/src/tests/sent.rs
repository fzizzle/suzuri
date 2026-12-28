//! What is sent of a note, and what is made of the reply.

use chrono::{TimeZone as _, Utc};
use indoc::indoc;
use pretty_assertions::assert_eq;
use serde_json::json;
use suzuri_claude::Problem;
use suzuri_study::shortened;

use crate::{
    agent::{About, AgentReply, CLOSED, instructions, message, read_reply, trouble},
    read::Reading,
    sent::{MOST, MOST_FORMULA, question},
};

const BAR: &str = indoc! {r"
    ---
    tags: [secret-tag]
    ---

    # Bar on two springs

    ## Question

    A bar stands on two springs. %% ask about this later %% Both are alike, see [[Folder/Other bar|the other bar]] and [[Course/Springs]].

    ![[photo-of-the-board.png]] ![a sketch](/srv/me/sketch.png)

    <!-- not for others -->

    ## Step 1: Rows

    From [the table](file:///srv/me/table.pdf):

    ```python
    path = '/srv/me/run.py'
    ```

    $$
    \begin{aligned}
    k u_1 - k u_2 &= 0 \\
    k u_2 - k u_1 &= F
    \end{aligned}
    $$

    The array $a[1](x) = 100 %% 7$ stays.

    ## Step 2: Answer

    It is $u_2 = 4$.
"};

fn asked(note: &str, at: &str, covered: &[std::ops::Range<usize>]) -> crate::AgentQuestion {
    let list = json!({"study": 1, "list": ["k  stiffness of one spring", "@x  hidden"]});
    let reading = Reading::new(note.into(), Some(&list.to_string()));
    let at = note.find(at).expect("the place is in the note");
    question(&reading, Some("u_2".into()), at, covered, &[])
}

#[test]
fn what_is_sent_is_small_and_clean() {
    let sent = asked(BAR, "u_2 - k u_1", &[]);
    assert_eq!(sent.row, r"$$k u_2 - k u_1 &= F$$");
    let context = &sent.context;
    for private in [
        "secret-tag",
        "later",
        "Folder",
        "Course",
        "photo",
        "sketch",
        "/home",
        "not for others",
        "run.py",
        "@x",
    ] {
        assert!(!context.contains(private), "{private} is in {context}");
    }
    for wanted in [
        "Under: Bar on two springs > Step 1: Rows",
        "$k$: stiffness of one spring",
        "Both are alike, see the other bar and Springs.",
        "From the table:\n\n```python\npath = ''\n```",
        r"k u_2 - k u_1 &= F",
        "$a[1](x) = 100 %% 7$ stays",
        "It is $u_2 = 4$.",
    ] {
        assert!(context.contains(wanted), "{wanted} is not in {context}");
    }
    let message = message(&sent);
    assert!(message.starts_with("<note>\n") && message.ends_with("The sign: $u_2$"));

    // What nothing closes is hidden to the end.
    let open = BAR.replace("## Step 2", "%% later\n\n## Step 2");
    assert!(!asked(&open, "u_2 - k", &[]).context.contains("= 4"));
}

#[test]
fn nothing_covered_is_sent() {
    let from = BAR.find("## Step 2").expect("a part");
    let sent = asked(BAR, "u_2 - k u_1", &[from..BAR.len()]);
    assert!(!sent.context.contains("Answer") && !sent.context.contains("= 4"));
    assert!(sent.context.contains("k u_2 - k u_1"));
}

#[test]
fn a_long_note_is_sent_in_its_nearest_parts() {
    let filler = |name: &str| format!("The {name} of a day says nothing here at all.\n").repeat(40);
    let part = |index: usize| {
        let filler = filler(&format!("word{index}"));
        format!("## Step {index}\n\n{filler}\nHere $z_{{{index}}}$ comes in.\n\n")
    };
    let steps = (1..30).map(part).collect::<String>();
    let note = format!("# Long\n\n## Question\n\nTwo springs hold it.\n\n{steps}");
    let sent = asked(&note, "z_{20}", &[]);
    assert_eq!(sent.row, "Here $z_{20}$ comes in.");
    assert!(sent.context.len() <= MOST, "{}", sent.context.len());
    for wanted in ["Two springs hold it", "z_{20}", "z_{19}", "z_{21}", "[…]"] {
        assert!(sent.context.contains(wanted), "{wanted}");
    }
    assert!(!sent.context.contains("z_{3}"));

    // One part alone is too long: the lines around the row are taken.
    let note = format!(
        "# Long\n\n{}\nHere $z$ comes in.\n\n{}",
        filler("before").repeat(20),
        filler("after").repeat(20)
    );
    let context = asked(&note, "z$ comes", &[]).context;
    assert!(context.len() <= MOST && context.contains("before") && context.contains("after"));
    assert!(context.contains("Here $z$ comes in."));

    // All in one line, with letters of two bytes.
    let note = format!("{}$z$ fin.", "é".repeat(20_000));
    let sent = asked(&note, "z$ fin", &[]);
    assert!(sent.context.len() <= MOST && sent.row.ends_with("$z$ fin."));
    assert!(sent.row.len() <= 700);
}

#[test]
fn a_reply_is_read_with_its_name() {
    let says = |name: Option<&str>, text: &str| AgentReply::Says {
        name: name.map(Into::into),
        text: text.into(),
    };
    for (reply, expected) in [
        (
            "displacement of node 2\nThe unknown the rows are solved for.",
            says(
                Some("displacement of node 2"),
                "The unknown the rows are solved for.",
            ),
        ),
        (
            "**Displacement of $u_2$:**\n\nHow far \\(u_2\\) moves, in `mm`.\nIt is *small*.",
            says(
                Some("Displacement of $u_2$"),
                "How far $u_2$ moves, in mm. It is small.",
            ),
        ),
        ("It is the load.", says(None, "It is the load.")),
        ("It costs $5 a day.", says(None, "It costs 5 a day.")),
        ("UNSURE", AgentReply::Unsure),
        ("**UNSURE.**\n", AgentReply::Unsure),
        ("a name\nUNSURE", AgentReply::Unsure),
        ("  \n", AgentReply::Unsure),
    ] {
        assert_eq!(read_reply(reply, true), expected, "{reply}");
    }
    // A row has no name.
    assert_eq!(
        read_reply("Divide by $k$.\nThat is not zero.", false),
        says(None, "Divide by $k$. That is not zero.")
    );
    let long = "This first line is no name, for it goes on and on for much more than sixty letters\nand so.";
    let AgentReply::Says { name, .. } = read_reply(long, true) else {
        panic!("it says something");
    };
    assert_eq!(name, None);
}

#[test]
fn a_long_answer_ends_with_a_sentence() {
    assert_eq!(shortened("One. Two. Three", 11), "One. Two.");
    // The dot in the formula ends nothing.
    assert_eq!(
        shortened("One $a. b$ two three four", 16),
        "One $a. b$ two…"
    );
    assert_eq!(shortened("One $a + b + c + d$ two", 12), "One…");
    assert_eq!(shortened("Short", 5), "Short");
    let long = "It moves a little further with every push. ".repeat(20);
    let AgentReply::Says { text, .. } = read_reply(&long, true) else {
        panic!("it says something");
    };
    assert!(text.chars().count() <= 240 && text.ends_with("push."));
}

#[test]
fn each_trouble_has_its_line() {
    let now = Utc.with_ymd_and_hms(2026, 12, 25, 12, 30, 0).unwrap();
    let limit = |hours: i64| Problem::Limit {
        until: Some(now.timestamp() + hours * 3600),
    };
    let silent = "The agent did not answer. Enter: try again.";
    for (problem, line) in [
        (
            Problem::NotInstalled,
            "The Claude program is not installed. Enter: open its page.",
        ),
        (
            Problem::TooOld,
            "The Claude program is too old for this. Enter: open its page.",
        ),
        (
            Problem::SignedOut,
            "Claude is not signed in on this computer. Enter: sign in.",
        ),
        (Problem::Offline, "No connection. Enter: try again."),
        (Problem::Busy, silent),
        (Problem::Unusable, silent),
        (Problem::Stopped, silent),
        (Problem::Other("No answer came in time.".into()), silent),
        (
            limit(3),
            "Your Claude limit is reached until 15:30. Enter: try again.",
        ),
        (
            limit(24),
            "Your Claude limit is reached until 26 December, 12:30. Enter: try again.",
        ),
        // One that is over is no news.
        (limit(-1), "Your Claude limit is reached. Enter: try again."),
        (
            Problem::Limit { until: None },
            "Your Claude limit is reached. Enter: try again.",
        ),
    ] {
        assert_eq!(trouble(&problem, &now), line);
    }
    assert!(matches!(
        asked(BAR, "u_2 - k", &[]).about,
        About::Sign { .. }
    ));
}

#[test]
fn a_heading_is_sent_without_its_paths_and_comments() {
    let note = "# Bar, see [the table](/srv/me/table.pdf) %%mine%%\n\n\
                ## Rows as in [[Folder/Other bar|the other bar]] <!-- later -->\n\n\
                $$\nk u_2 = F\n$$\n";
    let context = asked(note, "u_2", &[]).context;
    let sent = ["/srv/me", "mine", "Folder", "later"];
    let sent = sent.into_iter().filter(|private| context.contains(private));
    assert_eq!(sent.collect::<Vec<_>>(), Vec::<&str>::new(), "{context}");
}

#[test]
fn every_path_stays_here() {
    let note = "# Bar\n\nRun `/srv/code/run.py` first. From [the table][1].\n\n\
                <iframe src=\"/srv/frame/bar.html\"></iframe>\n\n\
                <a href=\"/srv/anchor/bar.html\">the page</a>\n\n\
                $$\nk u_2 = F\n$$\n\n[1]: /srv/reference/table.pdf\n";
    let context = asked(note, "u_2", &[]).context;
    let sent = ["/srv/code", "/srv/frame", "/srv/anchor", "/srv/reference"];
    let sent = sent.into_iter().filter(|private| context.contains(private));
    assert_eq!(sent.collect::<Vec<_>>(), Vec::<&str>::new(), "{context}");
}

#[test]
fn what_only_looks_like_a_path_or_code_is_sent() {
    let note = "# Bar\n\nIt moves at 3 km/h and/or stops, for x <y or y> 2, `not closed.\n\n\
                It is <b>firm</b>.[^1] The slope is /4 or a/b. See [the\ntable](/srv/a_(1).pdf)!\n\n\
                From https://example.org/private?key=1, ~/bars/a.md and /srv/bars/b.md.\n\n\
                <script>\n\nlet path = 1;\n\n</script>\n\n<https://example.org/two>\n\n\
                [Load]: The load is known.\n\n[^1]: Firm as a wall.\n\n$$\nk u_2 = F\n$$\n";
    let context = asked(note, "u_2", &[]).context;
    for wanted in [
        "3 km/h and/or stops",
        "`not closed.",
        "It is firm.",
        "The slope is /4 or a/b. See the\ntable!",
        "From ,  and .",
        "[Load]: The load is known.",
        "[^1]: Firm as a wall.",
        "k u_2 = F",
    ] {
        assert!(context.contains(wanted), "{wanted} is not in {context}");
    }
    for private in ["srv", "example", "bars", "path", "key"] {
        assert!(!context.contains(private), "{private} is in {context}");
    }
}

#[test]
fn outgoing_formula_uses_only_the_visible_part() {
    let note = "$$\nx = 2 + secret\n$$";
    let at = note.find("secret").expect("answer");
    let sent = asked(note, "x =", &[at..at + 6]);
    assert!(!message(&sent).contains("secret"), "{sent:?}");
}

#[test]
fn outgoing_links_cannot_restore_hidden_words() {
    let note =
        "[first secret-a](foo) and [second %%secret-b%%](foo), [[else|<!-- secret-c -->]]\n\n$x$";
    let at = note.find("secret-a").expect("answer");
    let sent = asked(note, "x$", &[at..at + 8]);
    assert!(!message(&sent).contains("secret"), "{sent:?}");
}

#[test]
fn outgoing_study_names_keep_private_words_here() {
    let note = "$$\nx = k + p\n$$";
    let list = json!({"study":1,"list":["k  stiffness %%secret-one%%","p  pressure /srv/secret-two/z","x  distance"]});
    let reading = Reading::new(note.into(), Some(&list.to_string()));
    let sent = question(&reading, None, 3, &[], &[]);
    assert!(!message(&sent).contains("secret"), "{sent:?}");
    assert!(sent.context.contains("distance"));
    assert!(sent.context.contains("stiffness") && sent.context.contains("pressure"));
}

#[test]
fn outgoing_text_keeps_private_paths_here() {
    let note = "---\r\nkey: secret-one\r\n---\r\n\nSee ../secret-two/x.md, folder/secret-three.md and [[book/secret-four.md]].\n\n````text\n```\nshown /srv/secret-five/a\n````\n\n$x$";
    let sent = asked(note, "x$", &[]);
    assert!(!message(&sent).contains("secret"), "{sent:?}");
}

#[test]
fn outgoing_tex_leaves_out_comments_and_paths() {
    let note =
        "A $z % secret-one\n$.\n\n$$\nx = 2 % secret-two\n+ \\text{/srv/secret-three/x}\n$$\n";
    let sent = asked(note, "x =", &[]);
    assert!(!message(&sent).contains("secret"), "{sent:?}");
}

#[test]
fn outgoing_sign_does_not_repeat_a_private_fragment() {
    let reading = Reading::new("$x$".into(), None);
    let sent = question(
        &reading,
        Some(r"x \text{/srv/secret/a} % secret".into()),
        1,
        &[],
        &[],
    );
    assert!(!message(&sent).contains("secret"), "{sent:?}");
}

#[test]
fn outgoing_row_and_sign_have_a_limit_too() {
    let long = "x".repeat(MOST * 2);
    let reading = Reading::new(format!("$$\n{long}\n$$"), None);
    let sent = question(&reading, Some(long), 3, &[], &[]);
    assert!(sent.row.len() <= MOST_FORMULA + 20 && message(&sent).len() < MOST * 2);
}

#[test]
fn outgoing_comments_which_cross_markup_stay_here() {
    for line in [
        "[first %%secret](x) secret%%",
        "[<!-- secret](x) secret -->",
    ] {
        let sent = asked(&format!("{line}\n\n$x$"), "x$", &[]);
        assert!(!message(&sent).contains("secret"), "{sent:?}");
    }
}

#[test]
fn outgoing_attributes_with_angle_brackets_stay_here() {
    let line = "See <a title=\"a > secret\" href=\"private\">table</a>.";
    let sent = asked(&format!("{line}\n\n$x$"), "x$", &[]);
    assert!(!message(&sent).contains("secret"), "{sent:?}");
}

#[test]
fn outgoing_link_targets_with_brackets_stay_here() {
    for line in [
        "A [figure](path\\)secret).",
        "A [figure](<a b> \"secret)secret\").",
    ] {
        let sent = asked(&format!("{line}\n\n$x$"), "x$", &[]);
        assert!(!message(&sent).contains("secret"), "{sent:?}");
    }
}

#[test]
fn outgoing_names_belong_to_visible_signs() {
    let note = "$$\nx = 2\n$$\n\n$$\ny = 3\n$$";
    let at = note.find("y =").expect("the second row");
    let list =
        json!({"study":1,"list":["x  distance","y  secret answer","z  secret unused entry"]});
    let reading = Reading::new(note.into(), Some(&list.to_string()));
    let sent = question(&reading, None, 3, &[at..note.len()], &[]);
    assert!(!message(&sent).contains("secret"), "{sent:?}");
    assert!(sent.context.contains("distance"));
}

/// Asks about the first formula of a note with only this line, and gives the row that is sent.
fn row_sent(line: &str) -> String {
    let reading = Reading::new(line.into(), None);
    question(
        &reading,
        None,
        line.find('$').map_or(0, |at| at + 1),
        &[],
        &[],
    )
    .row
}

#[test]
fn a_colon_or_a_slash_in_a_formula_begins_no_path() {
    for line in [
        r"$f:\mathbb{R}\to\mathbb{R}$ maps it.",
        r"The set $\{x:\ x>0\}$.",
        r"$c = 4185\,\text{J}/kg/K$ and $(a+b)/c/d$ and $\frac{a}{b}/c/d$.",
        r"In $E$/$m$/$s$, or $E$/kg/K, or (m)/s/s, or **J**/kg/K, or 5 /m/s.",
    ] {
        assert_eq!(row_sent(line), line);
    }
    let reading = Reading::new("$x$".into(), None);
    let map = r"f:\mathbb{R}\to\mathbb{R}".to_string();
    let About::Sign { tex } = question(&reading, Some(map.clone()), 1, &[], &[]).about else {
        panic!("it is about a sign");
    };
    assert_eq!(tex, map);
    // Among the words of a formula it is one.
    for line in [
        r"$x \text{/srv/secret/a}$",
        r"$x \text{see /srv/secret/a}$",
        r"$x \href{/srv/secret/a}{y}$",
        r"$x \textbf{C:\secret\a}$",
        r"$x \href{https://example.org/secret}{y}$",
        "Of **/srv/secret/a** and (/srv/secret/b) $x$",
        "Of J/srv/secret.md $x$",
    ] {
        assert!(!row_sent(line).contains("secret"), "{line}");
    }
}

#[test]
fn a_percent_sign_of_a_number_or_of_words_is_sent() {
    for line in [
        r"$\eta = 85%$ of it.",
        r"$x = 20% \cdot y$ here.",
        r"$x = \text{20% acid} + y$ here.",
        r"$x = 20\% + y$ here.",
        r"$x = 20\,%$ and $y = \SI{20}{%}$ here.",
        "It costs $5 at 20 % less in 2026, see $x$ and 7 % more.",
        "It costs \\$5, or 20 % less, with $x$.",
        "It costs $5, 20 % less, or $4.\nWith $x$ it is $3.",
    ] {
        let context = asked(line, "", &[]).context;
        assert!(context.ends_with(line), "{context}");
    }
    // What the page leaves out stays here.
    for line in [
        "$x = 2% secret$",
        "$x = 2 % secret\n$",
        "$x = 20% \\text{secret}$",
        "A $z\n+ y % secret\n$.",
        "$$\nx = \\text{a % secret\n}\n$$",
    ] {
        let context = asked(line, "", &[]).context;
        assert!(!context.contains("secret"), "{context}");
    }
}

#[test]
fn what_a_name_means_is_sent_whole() {
    let note = "$$\nf = x + \\rho + \\sigma_x + A\n$$\n\n$$\ny_1 = y\n$$";
    let list = json!({"study": 1, "list": [
        r"f  a map $f:\R\to\R$ with $a<b$",
        "x  place, see [the table](/srv/secret/t.pdf)",
        r"\rho  density, see [[secret/Air|the note on air]]",
        r"\sigma  stress",
        "A  area",
        "y  secret answer",
    ]});
    let reading = Reading::new(note.into(), Some(&list.to_string()));
    let covered = note.find("$$\n\n").expect("the first ends") + 3;
    let context = question(&reading, None, 3, &[covered..note.len()], &[]).context;
    for wanted in [
        r"$f$: a map $f:\R\to\R$ with $a<b$",
        "$x$: place, see the table",
        r"$\rho$: density, see the note on air",
        // The list has it without its index.
        r"$\sigma$: stress",
        "$A$: area",
    ] {
        assert!(context.contains(wanted), "{wanted} is not in {context}");
    }
    assert!(!context.contains("secret"), "{context}");
    // One that shows only with an index, and by itself under the cover.
    let note = "$$\ny_1 = 2\n$$\n\n$$\ny = 3\n$$";
    let reading = Reading::new(note.into(), Some(&list.to_string()));
    let covered = note.find("y = 3").expect("the second row");
    let context = question(&reading, None, 3, &[covered..note.len()], &[]).context;
    assert!(!context.contains("secret"), "{context}");
}

#[test]
fn a_long_formula_is_sent_whole_or_says_that_it_is_cut() {
    let matrix = |rows: usize| {
        let rows = (0..rows).map(|row| format!(r"a_{{{row}}} & b_{{{row}}}"));
        let rows = rows.collect::<Vec<_>>().join(r" \\ ");
        format!(r"\begin{{pmatrix}} {rows} \end{{pmatrix}}")
    };
    let about = |matrix: &str, at: &str| {
        let note = format!("$$\nM = {matrix}\n$$");
        let at = note.find(at).expect("it is in the note");
        let reading = Reading::new(note, None);
        let sent = question(&reading, Some(matrix.into()), at, &[], &[]);
        let About::Sign { tex } = sent.about else {
            panic!("it is about a sign");
        };
        (sent.row, tex)
    };
    let whole = matrix(80);
    assert_eq!(
        about(&whole, "a_{70}"),
        (format!("$$M = {whole}$$"), whole.clone())
    );
    // Too long: the part around the sign, and marks where it was cut.
    let (row, tex) = about(&matrix(900), "a_{500}");
    assert!(row.contains("a_{500}"), "{row}");
    assert!(row.starts_with("$$[…]") && row.ends_with("[…]$$"), "{row}");
    assert!(tex.ends_with("[…]") && row.len() < MOST && tex.len() < MOST);

    // A formula in a long line of text is not cut in two.
    let words = "so it is ".repeat(80);
    let line = format!("{words}${whole}$ and $x$ {words}");
    let reading = Reading::new(line.clone(), None);
    let row = question(
        &reading,
        None,
        line.find("$ and").expect("the end"),
        &[],
        &[],
    )
    .row;
    assert!(row.contains(&format!("${whole}$ and $x$")), "{row}");
    assert!(row.starts_with("[…]") && row.ends_with("[…]"), "{row}");
}

#[test]
fn a_part_that_is_cut_says_so() {
    let rows = "x &= y + z + w \\\\\n".repeat(900);
    let note = format!("# One\n\n$$\n\\begin{{aligned}}\n{rows}q &= 2\n\\end{{aligned}}\n$$\n");
    let context = asked(&note, "q &=", &[]).context;
    assert!(context.len() <= MOST && context.contains("q &= 2"));
    assert!(context.contains("[…]\nx &= y"), "{context}");
    assert!(context.ends_with("$$"));
    let note =
        format!("$q$ here.\n\n# Two\n\n$$\n\\begin{{aligned}}\n{rows}\\end{{aligned}}\n$$\n");
    let context = asked(&note, "q$ here", &[]).context;
    assert!(context.len() <= MOST && context.ends_with("\n[…]"));
}

#[test]
fn a_path_of_code_and_an_address_without_its_scheme_stay_here() {
    let line = "See src/secret/run.py, www.secret.org/a and notes/secret.ipynb for $x$.";
    let context = asked(line, "x$", &[]).context;
    assert_eq!(context, "See ,  and  for $x$.");
}

#[test]
fn code_is_sent_without_its_paths() {
    let line = "The function `len(xs)` counts, `x % 2 == 0` tests, `a[1](x)` calls and \
                `/srv/secret/a.py`, `cd ~/secret`, `open(\"/srv/secret/b\")` and \
                `secret/b.py` run, `$HOME/secret/c` too, with $x$.";
    let note = format!(
        "{line}\n\nAs in:\n\n```python\nlength = len(xs)\nopen(\"/srv/secret/d\")\n```\n\nThat is all."
    );
    let context = asked(&note, "x$", &[]).context;
    for wanted in [
        "`len(xs)` counts, `x % 2 == 0` tests, `a[1](x)` calls",
        "As in:\n\n```python\nlength = len(xs)\nopen(\"\")\n```\n\nThat is all.",
    ] {
        assert!(context.contains(wanted), "{wanted} is not in {context}");
    }
    assert!(!context.contains("secret"), "{context}");
}

#[test]
fn study_keys_keep_covered_words_out_of_the_names_and_the_row() {
    let note = "Here $k$ is given.\n\n$$\nu = 9\n$$\n\nThe stiffness of one spring.\n";
    let edge = note.find("u =").expect("the row");
    let sent = asked(note, "u =", &[edge..note.len()]);
    assert!(!sent.context.contains("stiffness"));
    assert!(!sent.row.contains("9"));
    assert!(asked(note, "u =", &[]).context.contains("stiffness"));
}

#[test]
fn a_question_in_own_words_is_sent_as_one() {
    let reading = Reading::new(BAR.into(), None);
    let at = BAR.find("k u_2 - k u_1").expect("a row");
    let sent = |typed: &str| message(&question(&reading, Some(typed.into()), at, &[], &[]));
    assert!(sent("why is it zero").ends_with("\nThe question: why is it zero?"));
    assert!(sent("u_2").ends_with("\nThe sign: $u_2$"));
}

#[test]
fn a_question_in_own_words_has_just_one_question_mark() {
    let reading = Reading::new(BAR.into(), None);
    let at = BAR.find("k u_2 - k u_1").unwrap();
    let sent = |typed: &str| message(&question(&reading, Some(typed.into()), at, &[], &[]));
    assert!(sent("why is it zero?").ends_with("\nThe question: why is it zero?"));
}

const BOXES: &str = indoc! {r"
    > [!solution]- Answer
    > The load is $F = 3$ newton.
    > Then $u_2 = 4$ follows.

    > [!note] Open
    > The load is $F = 5$ too.

    It is $u_2 = 4$.
"};

/// The question about the row at `at`, with the lines that stand in a box closed on the page.
fn folded_question(
    note: &str,
    at: &str,
    folded: &[std::ops::Range<usize>],
) -> crate::AgentQuestion {
    let reading = Reading::new(note.into(), None);
    let at = note.find(at).expect("the place is in the note");
    question(&reading, None, at, &[], folded)
}

/// Where the lines `lines` stand in the note.
fn lines_of(note: &str, lines: &str) -> std::ops::Range<usize> {
    let at = note.find(lines).expect("the lines are in the note");
    at..at + lines.len()
}

/// The lines of the context that have the mark.
fn marked(sent: &crate::AgentQuestion) -> Vec<&str> {
    sent.context
        .lines()
        .filter(|line| line.contains(CLOSED))
        .collect()
}

#[test]
fn each_line_of_a_closed_box_is_marked_and_an_open_box_is_not() {
    let lines = "> The load is $F = 3$ newton.\n> Then $u_2 = 4$ follows.\n";
    let sent = folded_question(BOXES, "It is", &[lines_of(BOXES, lines)]);
    assert_eq!(
        marked(&sent),
        [
            "[closed] > The load is $F = 3$ newton.",
            "[closed] > Then $u_2 = 4$ follows.",
        ],
        "{}",
        sent.context
    );
    assert!(sent.context.contains("> The load is $F = 5$ too."));
    assert!(!sent.row.contains(CLOSED), "{}", sent.row);
}

#[test]
fn every_line_of_a_long_closed_box_that_is_sent_has_its_mark() {
    let lines: String = (0..400)
        .map(|step| format!("> Step {step} gives $x_{step} = {step}$ of the load.\n"))
        .collect();
    let note = format!("> [!solution]- Answer\n{lines}\nIt is $u_2 = 4$.\n");
    let sent = folded_question(&note, "It is", &[lines_of(&note, &lines)]);
    let steps = sent
        .context
        .lines()
        .filter(|line| line.contains("Step "))
        .collect::<Vec<_>>();
    assert!(steps.len() > 20, "{}", sent.context);
    assert!(
        steps
            .iter()
            .all(|line| line.starts_with("[closed] > Step ")),
        "{steps:?}"
    );
}

#[test]
fn what_a_closed_box_leaves_out_is_not_sent_and_its_line_is_marked() {
    let lines = "> /srv/secret/a.md is where the load stands.\n/srv/secret/b.md is the second file.\n> %% secret comment %% The support is here.\n> The support keeps secret words.\n";
    let note = format!("> [!solution]- Answer\n{lines}\nIt is $u_2 = 4$.\n");
    let covered = lines_of(&note, "secret words.\n");
    let reading = Reading::new(note.clone(), None);
    let at = note.find("It is").expect("the row");
    let sent = question(&reading, None, at, &[covered], &[lines_of(&note, lines)]);
    assert!(!sent.context.contains("secret"), "{}", sent.context);
    for words in [
        "load stands.",
        "second file.",
        "The support is here.",
        "The support keeps",
    ] {
        let line = sent
            .context
            .lines()
            .find(|line| line.contains(words))
            .expect(words);
        assert!(line.contains(CLOSED), "{line}");
    }
}

#[test]
fn a_formula_of_a_closed_box_has_each_line_marked() {
    let lines = "> $$\n> a = b\n> c = d\n> $$\n";
    let note = format!("> [!solution]- Answer\n{lines}\nIt is $u_2 = 4$.\n");
    let sent = folded_question(&note, "It is", &[lines_of(&note, lines)]);
    assert_eq!(marked(&sent).len(), 4, "{}", sent.context);
    assert!(sent.context.contains("a = b") && sent.context.contains("c = d"));
}

#[test]
fn a_closed_line_without_a_quote_that_begins_with_a_link_is_marked_before_its_caption() {
    let lines =
        "> The load is $F = 3$ newton.\n[the table](file:///srv/me/table.pdf) shows the load.\n";
    let note = format!("> [!solution]- Answer\n{lines}\nIt is $u_2 = 4$.\n");
    let sent = folded_question(&note, "It is", &[lines_of(&note, lines)]);
    assert_eq!(
        marked(&sent),
        [
            "[closed] > The load is $F = 3$ newton.",
            "[closed] the table shows the load.",
        ],
        "{}",
        sent.context
    );
    assert!(!sent.context.contains("file:"), "{}", sent.context);
}

#[test]
fn a_sign_that_stands_only_in_a_closed_box_has_no_name() {
    let closed_box = "> [!solution]- Answer\n> $$\n> k = 3\n> $$\n";
    let only_closed = format!("$$\nx = 2\n$$\n\n{closed_box}\nIt is $u_2 = 4$.\n");
    let also_open = format!("$$\nx = 2\n$$\n\n$$\nk = 1\n$$\n\n{closed_box}\nIt is $u_2 = 4$.\n");
    let list = json!({"study": 1, "list": ["x  distance", "k  stiffness of one spring"]});
    for (note, has_name) in [(only_closed, false), (also_open, true)] {
        let reading = Reading::new(note.clone(), Some(&list.to_string()));
        let at = note.find("x = 2").expect("the row");
        let closed = [lines_of(&note, "> $$\n> k = 3\n> $$\n")];
        let sent = question(&reading, None, at, &[], &closed);
        assert!(sent.context.contains("distance"), "{}", sent.context);
        assert_eq!(
            sent.context.contains("stiffness"),
            has_name,
            "{}",
            sent.context
        );
    }
}

#[test]
fn the_instructions_name_the_mark_as_it_is_sent() {
    for is_sign in [true, false] {
        assert!(instructions(is_sign).contains(CLOSED), "{is_sign}");
    }
}
