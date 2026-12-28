use pretty_assertions::assert_eq;

use super::*;

/// A second file with these lines of the list and these rows.
fn file(list: &[&str], rows: &[&str]) -> String {
    let list = list
        .iter()
        .map(|line| serde_json::to_string(line).unwrap_or_default())
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{"study": 1, "list": [{list}], "rows": [{}]}}"#,
        rows.join(",")
    )
}

/// An entry for a row, with further words as JSON.
fn entry(row: &str, more: &str) -> String {
    let row = serde_json::to_string(row).unwrap_or_default();
    format!(r#"{{"row": {row}{more}}}"#)
}

fn entries(rows: &[(&str, &str)]) -> String {
    let rows = rows
        .iter()
        .map(|(row, more)| entry(row, more))
        .collect::<Vec<_>>();
    file(&[], &rows.iter().map(String::as_str).collect::<Vec<_>>())
}

/// The marks of a row, as `name=text`.
fn marks(note: &str, row: &Row) -> Vec<String> {
    row.marks
        .iter()
        .map(|mark| format!("{}={}", mark.name, &note[mark.range.clone()]))
        .collect()
}

fn steps(study: &Study) -> Vec<((usize, usize), (usize, usize))> {
    study
        .steps
        .iter()
        .map(|step| {
            (
                (step.from.formula, step.from.row),
                (step.to.formula, step.to.row),
            )
        })
        .collect()
}

fn sources(study: &Study) -> Vec<&str> {
    study
        .formulas
        .iter()
        .map(|formula| formula.source.as_str())
        .collect()
}

#[test]
fn the_list_has_signs_and_names_with_their_words() {
    let study = read(
        "",
        &file(
            &[
                "q  weight per metre  fig: load",
                "@above\tweight of the bar above $x$  value: 5 kN  fig: above",
                "v   speed   colour: red   value: $3\\,\\text{m/s}$",
                "",
                "w",
                "a  acceleration  sub: local plus $\\partial v$  fig: load",
            ],
            &[],
        ),
    );
    let name = |written: &str, means: &str, fig: Option<&str>, value: Option<&str>| Name {
        written: written.into(),
        means: means.into(),
        fig: fig.map(Into::into),
        value: value.map(Into::into),
        sub: None,
        is_agents: false,
    };
    assert_eq!(
        study.names,
        [
            name("q", "weight per metre", Some("load"), None),
            name(
                "@above",
                "weight of the bar above $x$",
                Some("above"),
                Some("5 kN")
            ),
            name("v", "speed", None, Some("$3\\,\\text{m/s}$")),
            name("w", "", None, None),
            Name {
                sub: Some("local plus $\\partial v$".into()),
                ..name("a", "acceleration", Some("load"), None)
            },
        ]
    );
}

#[test]
fn a_formula_by_itself_names_its_signs_in_either_dollars() {
    let note = "The force is $F = k x$ here.\n\n$$E = \\frac{F}{k}$$\n";
    let study = read(
        note,
        &file(&["F  force", "k  stiffness", "z  nothing"], &[]),
    );
    assert_eq!(sources(&study), ["F = k x", "E = \\frac{F}{k}"]);
    let [inline, block] = study.formulas.as_slice() else {
        panic!("{study:?}");
    };
    assert!(!inline.display && block.display);
    assert_eq!(inline.names, [0, 1]);
    assert_eq!(block.names, [0, 1]);
    assert_eq!(marks(note, &block.rows[0]), ["F=F", "k=k"]);
    assert_eq!(study.steps, []);
}

#[test]
fn a_longer_sign_wins_and_a_changed_sign_is_another() {
    let note = "$$F_1 + F + F' + dF + \\partial F + \\Delta F + M_{max} + F_2^2$$";
    let study = read(
        note,
        &file(&["F  force", "F_1  first force", "M  moment"], &[]),
    );
    // `F_1` is one sign, `F` before `_` or `'` or after `d` is another, and
    // `M_{max}` is not `M`.
    assert_eq!(marks(note, &study.formulas[0].rows[0]), ["F_1=F_1", "F=F"]);
    assert_eq!(study.formulas[0].rows[0].marks[1].range.start, 8);
}

#[test]
fn nothing_is_looked_for_in_indices_words_fonts_accents_or_matrices() {
    let note = "$$a_{n} + \\text{n} + \\mathrm{n} + \\dot n + \\hat{n} + \
                \\begin{pmatrix} n \\end{pmatrix} + n_{a}$$\n\n$$n^2 + \\sqrt{n} + e^n + \\frac{n}{2}$$";
    let study = read(note, &file(&["n  count"], &[]));
    assert_eq!(
        marks(note, &study.formulas[0].rows[0]),
        Vec::<String>::new()
    );
    // A bare exponent can carry no name; a braced argument can.
    assert_eq!(
        marks(note, &study.formulas[1].rows[0]),
        ["n=n", "n=n", "n=n"]
    );
}

#[test]
fn a_reason_in_the_text_makes_a_step() {
    let note = "Balance:\n$$a + b = 0$$\nMove the second\nterm across.\n$$a = -b$$\n";
    let file = entries(&[
        ("@1{a} @2{+} @3{b} = 0", ""),
        (
            "@1{a} = @2{-}@3{b}",
            r#", "why": "Move the second term across.""#,
        ),
    ]);
    let study = read(note, &file);
    assert_eq!(steps(&study), [((0, 0), (1, 0))]);
    let step = &study.steps[0];
    assert_eq!(step.why, "Move the second term across.");
    assert!(!step.fades && !step.in_row);
    let upper = &study.formulas[0].rows[0];
    assert_eq!(marks(note, upper), ["1=a", "2=+", "3=b"]);
    assert!(
        upper
            .marks
            .iter()
            .all(|mark| mark.entry.is_none() && !mark.found)
    );
}

#[test]
fn a_reason_is_found_where_it_stands() {
    let said = |text: &str, why: &str, is_below: bool| {
        let copies = ["\\begin{aligned} a &= b ", " &= c \\end{aligned}"];
        let formula = "$$\\begin{aligned} a &= b \\\\ &= c \\end{aligned}$$";
        let (note, under) = if is_below {
            (format!("{formula}\n{text}\n"), r#", "under": 2"#)
        } else {
            (format!("{text}\n{formula}\n"), "")
        };
        let more = format!(r#", "why": {}{under}"#, serde_json::json!(why));
        let study = read(&note, &entries(&[(copies[0], ""), (copies[1], &more)]));
        let step = study.steps.first()?;
        Some(note[step.said.clone()?].to_string())
    };
    let told = |text: &str| Some(text.to_string());
    // Capitals, spaces and the end of the sentence do not matter.
    let text = "First PUT it\n> in: then go on.";
    for why in ["put it in.", "Put  it in:", "put it in"] {
        assert_eq!(said(text, why, true), told("PUT it\n> in"), "{why}");
        assert_eq!(said(text, why, false), told("PUT it\n> in"), "{why}");
    }
    assert_eq!(said(text, "put it on", true), None);
    assert_eq!(said(text, "Go on.", true), told("go on"));
    // The nearest of two.
    let twice = "Add Ä. Then add ä.";
    assert_eq!(said(twice, "add ä", true), told("Add Ä"));
    assert_eq!(said(twice, "add ä", false), told("add ä"));
}

#[test]
fn a_reason_that_was_changed_or_cut_off_by_a_heading_shows_nothing() {
    let rows = [("a + b = 0", ""), ("a = -b", r#", "why": "Move it.""#)];
    let file = entries(&rows);
    for note in [
        "$$a + b = 0$$\nMove them.\n$$a = -b$$",
        "$$a + b = 0$$\nMove it.\n## More\n$$a = -b$$",
        "$$a + b = 0$$\nMove it.\n> [!note] More\n> $$a = -b$$",
        "Move it.\n$$a + b = 0$$\n$$a = -b$$",
        // Another formula stands between them.
        "$$a + b = 0$$\n$$c = 1$$\nMove it.\n$$a = -b$$",
    ] {
        assert_eq!(read(note, &file).steps, [], "{note}");
    }
}

#[test]
fn a_reason_may_stand_below_its_block() {
    let note = "$$\\begin{aligned}\na &= b \\\\\n&= c\n\\end{aligned}$$\nPut it in.\n";
    let rows = [
        ("\\begin{aligned}\na &= b ", ""),
        (
            "\n&= c\n\\end{aligned}",
            r#", "why": "Put it in.", "under": 2"#,
        ),
    ];
    assert_eq!(steps(&read(note, &entries(&rows))), [((0, 0), (0, 1))]);
    // Without `under` the reason is looked for above.
    let above = [rows[0], (rows[1].0, r#", "why": "Put it in.""#)];
    assert_eq!(read(note, &entries(&above)).steps, []);
    // And it may not stand beyond the next heading.
    let note = note.replace("Put it in.", "# Next\nPut it in.");
    assert_eq!(read(&note, &entries(&rows)).steps, []);
}

#[test]
fn an_empty_reason_moves_and_a_missing_one_does_not() {
    let note = "$$\\begin{aligned} a &= b \\\\ &= c \\end{aligned}$$";
    let copies = ["\\begin{aligned} a &= b ", " &= c \\end{aligned}"];
    let empty = [(copies[0], ""), (copies[1], r#", "why": """#)];
    let study = read(note, &entries(&empty));
    assert_eq!(steps(&study), [((0, 0), (0, 1))]);
    let missing = [(copies[0], ""), (copies[1], "")];
    assert_eq!(read(note, &entries(&missing)).steps, []);
}

#[test]
fn a_step_that_may_only_fade_says_so() {
    let note = "$$a = b$$\nThen.\n$$c = d$$";
    let rows = [
        ("a = b", ""),
        ("c = d", r#", "why": "Then.", "fade": true"#),
    ];
    let study = read(note, &entries(&rows));
    assert!(study.steps[0].fades);
}

#[test]
fn a_reason_in_the_row_stays_there() {
    let note = "$$\\begin{aligned}\na &= n \\\\\n&= n && \\text{(take } n)\n\\end{aligned}$$";
    let rows = [
        ("\\begin{aligned}\na &= n ", ""),
        (
            "\n&= n && \\text{(take } n)\n\\end{aligned}",
            r#", "why": """#,
        ),
    ];
    let rows = rows.map(|(row, more)| entry(row, more));
    let study = read(note, &file(&["n  count"], &[&rows[0], &rows[1]]));
    let low = &study.formulas[0].rows[1];
    let reason = low.reason.clone().map(|reason| &note[reason]);
    assert_eq!(reason, Some("&& \\text{(take } n)"));
    // Only the `n` before the reason is found.
    assert_eq!(marks(note, low), ["n=n"]);
    assert!(study.steps[0].in_row);
    assert_eq!(study.formulas[0].rows[0].reason, None);
}

#[test]
fn a_row_that_begins_with_its_equals_sign_says_so() {
    let note = "$$\\begin{aligned} a &= b \\\\[4pt] &= c \\end{aligned}$$";
    let study = read(note, &file(&[], &[]));
    let rows = &study.formulas[0].rows;
    assert_eq!(
        rows.iter()
            .map(|row| (row.leaves_left_unsaid, &note[row.range.clone()]))
            .collect::<Vec<_>>(),
        [(false, "a &= b"), (true, "&= c")]
    );
    let equals = rows[1].equals.clone().map(|equals| &note[equals]);
    assert_eq!(equals, Some("="));
}

#[test]
fn a_formula_in_a_callout_is_read_without_the_quote_marks() {
    let note = "> [!note] A slice\n> $$\\begin{aligned}\n> N &= q \\\\\n> &= F\n> \\end{aligned}$$\n> Take $F$.\n";
    let rows = [
        ("\\begin{aligned}\nN &= q ", ""),
        (
            "\n&= F\n\\end{aligned}",
            r#", "why": "Take $F$.", "under": 2"#,
        ),
    ];
    let study = read(note, &entries(&rows));
    assert_eq!(
        sources(&study),
        ["\\begin{aligned}\nN &= q \\\\\n&= F\n\\end{aligned}", "F"]
    );
    assert_eq!(steps(&study), [((0, 0), (0, 1))]);
    let formula = &study.formulas[0];
    let range = formula.rows[1].range.clone();
    assert_eq!(&note[range.clone()], "&= F");
    assert_eq!(&formula.source[formula.in_source(&range)], "&= F");
}

#[test]
fn a_changed_row_stays_quiet() {
    let note = "$$a = b$$\nThen.\n$$c = 2 d$$";
    let rows = [("@x{a} = b", ""), ("c = @x{d}", r#", "why": "Then.""#)];
    let study = read(note, &entries(&rows));
    assert_eq!(marks(note, &study.formulas[0].rows[0]), ["x=a"]);
    assert_eq!(
        marks(note, &study.formulas[1].rows[0]),
        Vec::<String>::new()
    );
    assert_eq!(study.steps, []);
}

#[test]
fn of_rows_that_are_the_same_nth_tells_which() {
    let note = "$$a = b$$\n$$a = b$$\n$$a = b$$";
    let rows = [("@x{a} = b", r#", "nth": [2, 3]"#)];
    let study = read(note, &entries(&rows));
    let count = study
        .formulas
        .iter()
        .map(|formula| formula.rows[0].marks.len())
        .collect::<Vec<_>>();
    assert_eq!(count, [0, 1, 0]);
}

#[test]
fn when_there_is_one_more_the_row_beside_its_step_is_meant() {
    // The file knows two rows `x = 0`, the note has three.
    let note = "$$a = x$$\nThen.\n$$x = 0$$\n$$x = 0$$\n$$x = 0$$";
    let rows = [
        ("a = x", ""),
        ("@k{x} = 0", r#", "why": "Then.", "nth": [1, 2]"#),
    ];
    let study = read(note, &entries(&rows));
    assert_eq!(steps(&study), [((0, 0), (1, 0))]);
    assert_eq!(marks(note, &study.formulas[1].rows[0]), ["k=x"]);
    assert!(study.formulas[2].rows[0].marks.is_empty());
}

#[test]
fn rows_in_single_dollars_are_marked_on_their_own() {
    let note = "Here $a = b$ and\n$$a = b$$";
    let rows = [("@x{a} = b", r#", "text": true"#)];
    let study = read(note, &entries(&rows));
    assert_eq!(marks(note, &study.formulas[0].rows[0]), ["x=a"]);
    assert!(study.formulas[1].rows[0].marks.is_empty());
}

#[test]
fn marks_say_what_is_around_them() {
    // The tool writes the braces into the note when it takes a mark out of an
    // exponent.
    let note = "$$\\frac{q L}{2} = x^{2} + \\cancel{N}$$";
    let rows = [entry(
        "@top{\\frac{@qq{q} L}{2}} = x^@two{2} + @c{\\cancel{N}}",
        "",
    )];
    let study = read(
        note,
        &file(&["q  load", "@top  the half", "@two  square"], &[&rows[0]]),
    );
    let row = &study.formulas[0].rows[0];
    let marks = row
        .marks
        .iter()
        .map(|mark| {
            (
                mark.name.as_str(),
                &note[mark.range.clone()],
                mark.inside,
                mark.entry,
                mark.found,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        marks,
        [
            ("top", "\\frac{q L}{2}", None, Some(1), false),
            ("qq", "q", Some(0), None, false),
            ("q", "q", Some(1), Some(0), true),
            ("two", "2", None, Some(2), false),
            ("c", "\\cancel{N}", None, None, false),
        ]
    );
    assert_eq!(study.formulas[0].names, [0, 1, 2]);
}

#[test]
fn code_comments_and_properties_hold_no_formulas() {
    let note = "---\nprice: $5 $$x$$\n---\n\n```\n$$a$$\n```\n\n> ~~~~\n> $b$\n> ~~~~\n\n\
                Inline `$c$` and ``$d$ ` `` here.\n\n<!-- $$e$$ -->\n%% $f$ %%\n\
                It costs \\$4 or $5 each.\n\n$$g$$\n\n```\n$$h$$";
    assert_eq!(sources(&read(note, &file(&[], &[]))), ["g"]);
}

#[test]
fn the_list_of_a_draft_holds_no_formulas() {
    let note = "$a$\n\n%% names\nx  the sign $x$\n%%\n";
    assert_eq!(sources(&read(note, &file(&[], &[]))), ["a"]);
}

#[test]
fn windows_line_ends_change_nothing() {
    let note = "---\r\na: 1\r\n---\r\n> $$\\begin{aligned}\r\n> a &= b \\\\\r\n> &= c\r\n> \\end{aligned}$$\r\nPut\r\nit in.\r\n";
    let rows = [
        ("\\begin{aligned}\r\na &= b ", ""),
        (
            "\r\n&= c\r\n\\end{aligned}",
            r#", "why": "Put it in.", "under": 2"#,
        ),
    ];
    let study = read(note, &entries(&rows));
    assert_eq!(study.formulas.len(), 1);
    assert_eq!(steps(&study), [((0, 0), (0, 1))]);
}

#[test]
fn words_that_are_not_known_are_passed_over() {
    let note = "$$a = b$$";
    let file = r#"{"study": 2, "later": {}, "list": ["a  area  used: Stress"],
        "rows": [{"row": "@x{a} = b", "clue": "what?"}],
        "answers": [{"text": "$a$", "step": "Step 2"}]}"#;
    let study = read(note, file);
    assert_eq!(marks(note, &study.formulas[0].rows[0]), ["x=a", "a=a"]);
    assert_eq!(study.names[0].means, "area");
}

#[test]
fn a_file_that_cannot_be_read_gives_nothing() {
    for file in ["", "not json", "[1]"] {
        assert_eq!(read("$$a$$", file), Study::default(), "{file}");
    }
    for file in [r#"{"rows": [{}]}"#, r#"{"list": 3}"#] {
        assert_eq!(read("$$a$$", file), read("$$a$$", "{}"), "{file}");
    }
}

#[test]
fn half_written_notes_and_copies_do_no_harm() {
    let notes = [
        "$$",
        "$",
        "$$$$",
        "$a",
        "$$\\frac{a}{$$",
        "$$a \\end{aligned} }}}$$",
        "$$@x{a$$",
        "$$\\left( x$$",
        "$\\$",
        "`",
        "```",
        "<!--",
        "%%",
        "---\n",
        "$$\\begin{aligned}$$",
        "$$^_{\\$$",
        "%% names\n",
        "> $$\n> \\\\\n> $$",
        "$$é^é_ß$$",
        "$\\é$",
    ];
    let rows = [
        "",
        "@",
        "@a{",
        "}",
        "@a{x",
        "x^@a{2",
        "\\text{",
        "\\",
        "\\frac@a{1}@b{2}",
        "é@é{é}",
    ]
    .map(|row| entry(row, r#", "why": "", "nth": [0, 0]"#));
    let file = file(
        &["x  a", "@a  b", "\\frac  c", "}  d", "  "],
        &rows.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    for note in notes {
        read(note, &file);
        read(&format!("{note}\n{note}"), &file);
    }
}

/// Reads a note and its file at two sizes. Four times as much may take at most eight times as long,
/// so that no search goes through all of the note for each of its parts. A busy computer slows both
/// alike.
#[track_caller]
fn read_in_step(count: usize, written: impl Fn(usize) -> (String, String, [usize; 2])) {
    let sizes = [written(count), written(4 * count)];
    let mut quickest = [std::time::Duration::MAX; 2];
    // In turn, and the quickest of three: another program can hold up a single one.
    for _ in 0..3 {
        for ((note, file, [formulas, steps]), quickest) in sizes.iter().zip(&mut quickest) {
            let started = std::time::Instant::now();
            let study = read(note, file);
            *quickest = started.elapsed().min(*quickest);
            assert_eq!(study.formulas.len(), *formulas);
            assert_eq!(study.steps.len(), *steps);
        }
    }
    let [short, long] = quickest;
    println!("read in {short:?}, and four times as much in {long:?}");
    assert!(
        long < short * 8,
        "{short:?}, and {long:?} for four times as much"
    );
}

/// Two formulas with a row in the file, and one without, in every part.
#[test]
fn a_long_note_is_read_in_step_with_its_length() {
    read_in_step(100, |parts| {
        let mut note = String::new();
        let mut rows = Vec::new();
        for number in 0..parts {
            note.push_str(&format!(
                "Some words about part {number}, with a sign $q$.\n\n$$M_{number} = \\frac{{q L^2}}{{8}} - {number} x$$\nSolve.\n$$q = \\frac{{8 M_{number}}}{{L^2}}$$\n\n"
            ));
            rows.push(entry(
                &format!("@a{{M_{number}}} = \\frac{{q L^2}}{{8}} - {number} x"),
                "",
            ));
            rows.push(entry(
                &format!("q = \\frac{{8 @a{{M_{number}}}}}{{L^2}}"),
                r#", "why": "Solve.""#,
            ));
        }
        let file = file(
            &["q  load", "L  length", "x  place"],
            &rows.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        (note, file, [3 * parts, parts])
    });
}

/// Every row is the same as every other: no search may go through all of them
/// for each.
#[test]
fn many_rows_that_read_the_same_are_read_in_step_with_their_number() {
    read_in_step(750, |count| {
        let note = "$$x = 0$$\nAgain.\n".repeat(count);
        let rows = (1..=count)
            .map(|nth| {
                entry(
                    "@k{x} = 0",
                    &format!(r#", "why": "Again.", "nth": [{nth}, {count}]"#),
                )
            })
            .collect::<Vec<_>>();
        let file = file(&[], &rows.iter().map(String::as_str).collect::<Vec<_>>());
        (note, file, [count, count - 1])
    });
}

/// The words that lead to the last formula of a note.
fn lead(note: &str) -> Option<&str> {
    let study = read(note, "{}");
    let lead = study.formulas.last()?.lead.clone()?;
    Some(&note[lead])
}

#[test]
fn the_words_before_a_formula_are_its_reason() {
    let first = "## Step 1\n\n$$\nk u = F\n$$\n";
    for (between, words) in [
        ("\nDivide by k:\n\n", "Divide by k:"),
        // Only the last sentence, wherever its lines break.
        (
            "\nStep 1, solve row 1 for $u$. Divide by\n$k$:\n",
            "Divide by\n$k$:",
        ),
        ("\nIt holds. **Divide by k:**\n", "Divide by k:"),
        ("\n**Step 2.** Divide by k:\n", "Divide by k:"),
        // A short form ends no sentence.
        (
            "\nWith eq. (3), i.e. the first:\n",
            "With eq. (3), i.e. the first:",
        ),
        ("\nTake 0.5 of it:\n", "Take 0.5 of it:"),
        ("\n- First this\n- Then divide:\n", "Then divide:"),
        ("\n2. Divide by k:\n", "Divide by k:"),
        ("\n2) divide by k:\n", "divide by k:"),
        (
            "\nOne more thing.\n\nDivide, $k > 0$:\n",
            "Divide, $k > 0$:",
        ),
    ] {
        let note = format!("{first}{between}$$\nu = F / k\n$$\n");
        assert_eq!(lead(&note), Some(words), "{between}");
    }
    let quoted =
        "> [!note] Box\n> $$\n> k u = F\n> $$\n> Divide by k:\n>\n> $$\n> u = F / k\n> $$\n";
    assert_eq!(lead(quoted), Some("Divide by k:"));
}

#[test]
fn a_long_sentence_or_a_heading_between_is_not() {
    let first = "## Step 1\n\n$$\nk u = F\n$$\n";
    let long = |count: usize| "a ".repeat(count);
    let with = |between: &str| format!("{first}{between}$$\nu = F / k\n$$\n");
    assert!(lead(&with(&format!("\n{}b:\n", long(59)))).is_some());
    for between in [
        format!("\n{}b:\n", long(60)),
        "\n## Step 2\n\nDivide by k:\n\n".into(),
        "\nDivide by k.\n\n".into(),
        "\nDivide by k:\n\nThen this.\n\n".into(),
        "\n:\n".into(),
        "\nAs in [[Notes/Springs]]:\n".into(),
        "\n".into(),
        String::new(),
    ] {
        assert_eq!(lead(&with(&between)), None, "{between}");
    }
    assert_eq!(
        lead("Divide by k:\n\n$$\nu = F / k\n$$\n"),
        None,
        "the first"
    );
    let inline = format!("{first}\nDivide by k: $u = F / k$\n");
    assert_eq!(lead(&inline), None);
}

const KEPT_NOTE: &str = "$$\n\\begin{aligned}\nk u_2 &= F \\\\\nu_2 &= F / k\n\\end{aligned}\n$$\n\n$$\nk = 3\n$$\n\n$$\nk = 3\n$$\n";

fn with_asked(asked: serde_json::Value) -> Study {
    let list = ["F  the load", r"u_2 / k  not this"];
    let file = serde_json::json!({"study": 1, "list": list, "asked": asked});
    read(KEPT_NOTE, &file.to_string())
}

#[test]
fn what_was_kept_is_read_for_as_long_as_its_row_stands() {
    let reason = |row: &str, says: &str| serde_json::json!({"row": row, "says": says, "by": "agent", "on": "2026-12-25"});
    let study = with_asked(serde_json::json!([
        reason(r"u_2 &= F / k", "Old."),
        7,
        {"says": "Without a row."},
        reason(r"u_2   &= F / k", "Both sides are divided."),
        reason(r"u_2 &= F / q", "The row is gone."),
        reason("k = 3", "Which one?"),
        {"row": "k = 3", "says": "The second.", "nth": [2, 2]},
        {"row": "k = 3", "says": "There were three.", "nth": [1, 3]},
        reason(r"k u_2 &= F", "  "),
    ]));
    let kept = |formula, row, says: &str, on: &str| KeptReason {
        row: RowAt { formula, row },
        says: says.into(),
        on: on.into(),
    };
    assert_eq!(
        study.kept,
        [
            kept(0, 1, "Both sides are divided.", "2026-12-25"),
            kept(2, 0, "The second.", ""),
        ]
    );
    let which = |formula, row| which_of(&study, KEPT_NOTE, RowAt { formula, row });
    assert_eq!(
        [which(0, 1), which(1, 0), which(2, 0)],
        [None, Some([1, 2]), Some([2, 2])]
    );
}

#[test]
fn a_kept_sign_stands_behind_the_list() {
    let sign = |sign: &str, name: Option<&str>, says: &str, row: &str| serde_json::json!({"sign": sign, "name": name, "says": says, "row": row});
    let row = r"u_2 &= F / k";
    let long = "How stiff the spring is, which the maker of it has measured at the works";
    let study = with_asked(serde_json::json!([
        sign("u_{2}", Some("old"), "Old.", row),
        sign("u_2", Some("displacement of node 2"), "It moves.", row),
        sign("k", None, long, row),
        sign("F", Some("the list has it"), "No.", row),
        sign("3", Some("its row is gone"), "No.", "k = 4"),
        sign("@x", Some("a name of the tool"), "No.", row),
    ]));
    let names = study.names.iter();
    let names = names.map(|name| (name.written.as_str(), name.means.as_str(), name.is_agents));
    assert_eq!(
        names.collect::<Vec<_>>(),
        [
            ("F", "the load", false),
            (r"u_2 / k", "not this", false),
            ("u_2", "displacement of node 2", true),
            (
                "k",
                "How stiff the spring is, which the maker of it has measured…",
                true
            ),
        ]
    );
    assert_eq!(
        marks(KEPT_NOTE, &study.formulas[0].rows[1]),
        ["u_2=u_2", "F=F", "k=k"]
    );
    assert_eq!(study.kept, []);
}

/// What the list says of a row is the same with and without the agent's signs in it.
#[test]
fn a_kept_sign_takes_none_from_the_list() {
    let note = "$$\n\\frac{dM}{dx} = V\n$$\n";
    let list = ["M  the moment"];
    let row = r"\frac{dM}{dx} = V";
    let asked = serde_json::json!([{"sign": r"\frac{dM}{dx}", "row": row, "says": "Its slope."}]);
    let file = serde_json::json!({"study": 1, "list": list, "asked": asked});
    let without = serde_json::json!({"study": 1, "list": list});
    let read = |file: &serde_json::Value| read(note, &file.to_string());
    let own = |study: Study| {
        let marks = study.formulas.into_iter().flat_map(|formula| formula.rows);
        let marks = marks.flat_map(|row| row.marks).collect::<Vec<_>>();
        marks
            .into_iter()
            .filter(|mark| mark.entry == Some(0))
            .map(|mark| mark.range)
            .collect::<Vec<_>>()
    };
    assert_eq!(own(read(&file)), own(read(&without)));
}

/// The meanings under `Space` of the letter `T` in each formula of a note.
fn meanings_of_t(note: &str, asked: serde_json::Value) -> Vec<String> {
    let file = serde_json::json!({"study": 1, "list": [], "asked": asked});
    let study = read(note, &file.to_string());
    let meaning = |formula: &Formula| {
        let mut names = formula.names.iter().map(|&name| &study.names[name]);
        let name = names.find(|name| name.written == "T");
        name.map_or(String::new(), |name| name.means.clone())
    };
    study.formulas.iter().map(meaning).collect()
}

#[test]
fn a_kept_sign_is_for_its_own_exercise() {
    let kept = |row: &str, name: &str| serde_json::json!({"sign": "T", "row": row, "name": name, "says": "So it is."});
    let pull = kept("T = 2 a", "pull");
    let warmth = kept("T = 3 b", "warmth");
    for [first, second] in [
        ["## Exercise 1", "## Exercise 2"],
        ["**Exercise 1**", "**Exercise 2**"],
        ["## The rope", "## The oven"],
    ] {
        let note = format!(
            "# Two\n\n{first}\n\n$$\nT = 2 a\n$$\n\nand $T > 0$\n\n{second}\n\n$$\nT = 3 b\n$$\n\nand $T < 9$\n"
        );
        let read = |asked| meanings_of_t(&note, asked);
        assert_eq!(
            read(serde_json::json!([pull])),
            ["pull", "pull", "", ""],
            "{note}"
        );
        assert_eq!(
            read(serde_json::json!([pull, warmth])),
            ["pull", "pull", "warmth", "warmth"],
            "{note}"
        );
    }
    let note = "$T = 2 a$\n\n## Exercise 1\n\n$T > 0$\n\n## Exercise 2\n\n$T = 3 b$\n\n$T < 9$\n";
    assert_eq!(
        meanings_of_t(note, serde_json::json!([warmth, pull])),
        ["pull", "pull", "warmth", "warmth"],
        "what is said above all exercises is for all, but one can say another thing"
    );
}

#[test]
fn a_kept_sign_tells_which_of_two_rows_it_is_from() {
    let note = "## Exercise 1\n\n$$\nT = 2 a\n$$\n\n## Exercise 2\n\n$$\nT = 2 a\n$$\n";
    let kept = |name: &str, nth: Option<[usize; 2]>| serde_json::json!({"sign": "T", "row": "T = 2 a", "name": name, "says": "So it is.", "nth": nth});
    let read = |asked| meanings_of_t(note, asked);
    assert_eq!(
        read(serde_json::json!([kept("warmth", Some([2, 2]))])),
        ["", "warmth"]
    );
    assert_eq!(
        read(serde_json::json!([
            kept("warmth", Some([2, 2])),
            kept("pull", Some([1, 2]))
        ])),
        ["pull", "warmth"]
    );
    assert_eq!(
        read(serde_json::json!([kept("pull", None)])),
        ["pull", "pull"],
        "one from before that does not say it"
    );
}

#[test]
fn one_bad_entry_of_the_file_harms_no_other() {
    let note = "$$\na + b = 0\n$$\n\nMove it.\n\n$$\na = -b\n$$\n\n$$\nc = 2 a\n$$\n\nPut it in.\n\n$$\nc = -2 b\n$$\n";
    let file = |list: &[serde_json::Value], bad: Option<serde_json::Value>| {
        let mut rows = vec![
            serde_json::json!({"row": "a + b = 0"}),
            serde_json::json!({"row": "a = -b", "why": "Move it."}),
            serde_json::json!({"row": "c = 2 a"}),
            serde_json::json!({"row": "c = -2 b", "why": "Put it in."}),
        ];
        if let Some(bad) = bad {
            rows.insert(2, bad);
        }
        serde_json::json!({"study": 1, "list": list, "rows": rows}).to_string()
    };
    let list = ["a  first length", "b  second length"].map(serde_json::Value::from);
    let whole = read(note, &file(&list, None));
    assert_eq!((whole.names.len(), whole.steps.len()), (2, 2));
    for bad in [
        serde_json::json!(7),
        serde_json::json!({"row": 3}),
        serde_json::json!({"why": "It has no row."}),
        serde_json::json!({"row": "c = 2 a", "nth": 1}),
        serde_json::json!({"row": "c = 2 a", "under": "yes"}),
    ] {
        assert_eq!(read(note, &file(&list, Some(bad.clone()))), whole, "{bad}");
    }
    let bad = [
        &list[0],
        &serde_json::json!({"b": "second length"}),
        &list[1],
    ]
    .map(Clone::clone);
    assert_eq!(read(note, &file(&bad, None)), whole);
    let no_list = file(&list, None).replace("\"study\":1", "\"study\":1,\"uses\":3");
    assert_eq!(read(note, &no_list), whole);
}

#[test]
fn the_sign_of_a_derivative_is_not_the_sign() {
    let names = file(&["M  bending moment"], &[]);
    let wrong = [
        r"$$\frac{d^2 M}{dx^2} = q$$",
        r"$$\frac{d^{2} M}{dx^2} = q$$",
        r"$$\text{d}M = V$$",
        r"$$\mathrm{d}^2 M = q$$",
        r"$$\partial^2 M = q$$",
        r"$$\partial^{n+1} M = q$$",
        r"$$\text{d}^{2} M = q$$",
        r"$$\text {d} M = q$$",
    ]
    .into_iter()
    .filter(|note| !marks(note, &read(note, &names).formulas[0].rows[0]).is_empty())
    .collect::<Vec<_>>();
    assert_eq!(wrong, Vec::<&str>::new());

    let note = r"$$x^2 M + \text{and} M + M + d^{2} M / dx^2 = q$$";
    let study = read(note, &names);
    assert_eq!(marks(note, &study.formulas[0].rows[0]), ["M=M"; 3]);
    let study = read(note, &file(&["d^2 M  second change"], &[]));
    assert_eq!(marks(note, &study.formulas[0].rows[0]), [r"d^2 M=d^{2} M"]);
}

#[test]
fn the_mark_of_a_transpose_has_no_name() {
    let note = r"$$K^{T} u = K^T v$$";
    let study = read(note, &file(&["T  temperature"], &[]));
    assert_eq!(
        marks(note, &study.formulas[0].rows[0]),
        Vec::<String>::new()
    );

    let note = r"$$K^{T} + T + e^{T + 1}$$";
    let row = entry(r"K^@turn{T} + T + e^{T + 1}", "");
    let study = read(
        note,
        &file(&["T  temperature", "@turn  transpose"], &[&row]),
    );
    assert_eq!(
        marks(note, &study.formulas[0].rows[0]),
        ["turn=T", "T=T", "T=T"]
    );
}

#[test]
fn the_notes_names_win_where_temperature_and_a_transpose_share_a_page() {
    let note = r"$$T = 20$$

$$K^{T} u = v$$

$$A^{T} y = x$$

$$d^2 M = q$$";
    let turn = entry("A^@turn{T} y = x", "");
    let change = entry("d^2 @bend{M} = q", "");
    let names = file(
        &[
            "T  temperature",
            "M  moment",
            "@turn  transpose",
            "@bend  moment in the derivative",
        ],
        &[&turn, &change],
    );
    let study = read(note, &names);
    let entries = study
        .formulas
        .iter()
        .map(|formula| formula.names.as_slice())
        .collect::<Vec<_>>();
    assert_eq!(entries, [&[0][..], &[], &[2], &[3]]);
}

/// A power behind a letter is mostly only a power: of a diameter, of a deflection, or of e.
#[test]
fn the_signs_of_an_ordinary_formula_keep_their_names() {
    let names = file(&["L  length", "T  time", "d  diameter"], &[]);
    let without = file(&["L  length", "T  time"], &[]);
    let missing = [
        (r"$$V = \frac{\pi d^2 L}{4}$$", "L"),
        (r"$$V = \frac{\pi d^{2} L}{4}$$", "L"),
        (r"$$V = \frac{d^2 L}{4}$$", "L"),
        (r"$$m = \rho d^2 L$$", "L"),
        (r"$$n = d^2 L / d$$", "L"),
        (r"$$n = \frac{d^2 L}{d_0}$$", "L"),
        (r"$$U = \frac{\delta^2 L}{2}$$", "L"),
        (r"$$U = \Delta^2 L$$", "L"),
        (r"$$\nabla^2 T = 0$$", "T"),
        (r"$$N = e^{T}$$", "T"),
        (r"$$N = 2^{T}$$", "T"),
        (r"$$N = 1.05^{T}$$", "T"),
        (r"$$N = (1 + r)^{T}$$", "T"),
        (r"$$N = \left(1 + r\right)^{T}$$", "T"),
    ]
    .into_iter()
    .flat_map(|(note, sign)| [(note, sign, &names), (note, sign, &without)])
    .filter(|(note, sign, names)| {
        let marks = marks(note, &read(note, names).formulas[0].rows[0]);
        !marks.contains(&format!("{sign}={sign}"))
    })
    .map(|(note, ..)| note)
    .collect::<Vec<_>>();
    assert_eq!(missing, Vec::<&str>::new());

    // The change of a length is another quantity, and a transpose is none.
    let wrong = [
        r"$$\frac{d^2 L}{dx^2} = q$$",
        r"$$\frac{d^2 L}{d x^2} = q$$",
        r"$$\frac{d^2 L}{d\xi^2} = q$$",
        r"$$\frac{E d^2 L}{dx^2} = q$$",
        r"$$d^2 L/dx^2 = q$$",
        r"$$K^{T} + K_{1}^{T} + (A B)^{T} + \mathbf{K}^{T} + [K_{12}]^{T}$$",
    ]
    .into_iter()
    .filter(|note| {
        let marks = marks(note, &read(note, &without).formulas[0].rows[0]);
        !marks.is_empty()
    })
    .collect::<Vec<_>>();
    assert_eq!(wrong, Vec::<&str>::new());
}

#[test]
fn a_formula_just_begun_leaves_the_others_as_they_are() {
    for (note, expected) in [
        // The page draws no formula across an empty line.
        ("$$\n\nWords.\n\n$$\nx = 1\n$$\n", &["\nx = 1\n"][..]),
        (
            "> $$\n>\n> Words.\n>\n> $$\n> x = 1\n> $$\n",
            &["\nx = 1\n"],
        ),
        (
            "Words.\n$$\nMore words.\n$$\nx\n+ y\n$$\nWords.\n$$\nz\n$$\n",
            &["\nx\n+ y\n", "\nz\n"],
        ),
        ("$$\nx\n$$\n$$\n", &["\nx\n"]),
        (
            "$$ a = b\n+ c$$\nWords.\n$$\nz\n$$",
            &[" a = b\n+ c", "\nz\n"],
        ),
        (
            "- $$\n  a\n  + b\n  $$\n- $$c$$",
            &["\n  a\n  + b\n  ", "c"],
        ),
        ("$$\na\n```\n$$\n```\n$$\nb\n$$", &["\nb\n"]),
        ("Text $$\na\n$$", &["\na\n"]),
    ] {
        assert_eq!(sources(&read(note, &file(&[], &[]))), expected, "{note}");
    }
}

#[test]
fn the_look_names_the_variables_but_not_the_differential() {
    let list = file(&["T  temperature", "s  distance", "d  diameter"], &[]);
    for (note, wanted) in [
        (r"$$\frac{\partial^2 T}{\partial s^2}$$", vec!["T=T", "s=s"]),
        (r"$$\frac{d^2 T}{ds^2}$$", vec!["T=T", "s=s"]),
        (r"$$dT/ds$$", vec!["T=T", "s=s"]),
        (
            r"$$\frac{\mathrm{d}^2 T}{\mathrm{d}s^2}$$",
            vec!["T=T", "s=s"],
        ),
        (r"$$\frac{\text{d}T}{\text{d}s}$$", vec!["T=T", "s=s"]),
        (r"$$d^2 T$$", vec!["d=d", "T=T"]),
        (r"$$dT+\Delta T$$", vec![]),
    ] {
        let study = for_space(note, &list);
        assert_eq!(marks(note, &study.formulas[0].rows[0]), wanted, "{note}");
    }
    let note = r"$$\frac{dT}{ds}$$";
    let list = file(
        &["T  temperature", "s  distance", r"\frac{dT}{ds}  gradient"],
        &[],
    );
    let study = for_space(note, &list);
    assert_eq!(
        marks(note, &study.formulas[0].rows[0]),
        [r"\frac{dT}{ds}=\frac{dT}{ds}"]
    );
}

#[test]
fn a_name_comes_without_the_marks_around_its_words() {
    let note = "$$\nV_e = p a * b\n$$\n";
    let list = [
        r"V_e  the **pull** at the *far* end, $a*b$  value: **4** N  sub: ==not== a _push_",
        "p  2 * 3 of R_1",
    ];
    let asked = serde_json::json!([
        {"sign": "a", "row": "V_e = p a * b", "says": "Long.", "name": "the **arm**"}
    ]);
    let file = serde_json::json!({"study": 1, "list": list, "asked": asked});
    let study = read(note, &file.to_string());
    let name = |written: &str| {
        let mut names = study.names.iter();
        names.find(|name| name.written == written).expect("a name")
    };
    let pull = name("V_e");
    assert_eq!(pull.means, "the pull at the far end, $a*b$");
    assert_eq!(pull.value.as_deref(), Some("4 N"));
    assert_eq!(pull.sub.as_deref(), Some("not a push"));
    assert_eq!(name("p").means, "2 * 3 of R_1");
    assert_eq!(name("a").means, "the arm");
}

#[test]
fn a_star_on_a_value_is_not_emphasis() {
    let file = serde_json::json!({"study":1,"list":["F  product a*(b+c)  value: 3*(x+1)  sub: x*","T  **the time** of $x_i$"]});
    let study = read("$$F=T$$", &file.to_string());
    let f = &study.names[0];
    assert_eq!(f.means, "product a*(b+c)");
    assert_eq!(f.value.as_deref(), Some("3*(x+1)"));
    assert_eq!(f.sub.as_deref(), Some("x*"));
    assert_eq!(study.names[1].means, "the time of $x_i$");
}
