//! Typed rule tables for what reaches the stand before a result is requested.
use super::super::*;

const UNRELATED: &str = "Given $k_{9} = 919$ kg.\n\n";

#[derive(Clone, Copy)]
enum C<'a> {
    At(usize, usize, usize),
    Work(&'a str),
    File(&'a str),
    Giv(&'a str),
    Exact(&'a str),
    Cap(&'a str, &'a str),
    From(&'a str, &'a str),
    Found(usize, usize, &'a str, &'a str),
    ResFormula(&'a str),
    No(&'a str),
    NoAll(&'a str),
    NoLine(&'a str),
    NoCap(&'a str),
    Empty,
    Extra,
}

fn piece_has(p: &Piece, s: &str) -> bool {
    match &p.kind {
        PieceKind::Text(t) | PieceKind::Formula(t) | PieceKind::Code(t) => t.contains(s),
        PieceKind::Table(r) => r.iter().flatten().any(|c| c.contains(s)),
        PieceKind::Figure(f) => f.picture.as_deref().is_some_and(|x| x.contains(s)),
    }
}

fn need_has(n: &Need, s: &str) -> bool {
    n.caption.contains(s)
        || match &n.key {
            NeedKey::Formula(x) | NeedKey::Also(x) => x.contains(s),
            NeedKey::Given(lines) => lines.iter().any(|line| line.contains(s)),
            _ => false,
        }
        || match &n.content {
            NeedContent::Formula(x) => x.contains(s),
            NeedContent::Lines(ls) => ls.iter().any(|l| l.contains(s)),
            NeedContent::Table(r) => r.iter().flatten().any(|c| c.contains(s)),
            NeedContent::Picture(p) => p.to_string_lossy().contains(s),
        }
}

fn has_line(n: &Need, want: &str, exact: bool) -> bool {
    matches!(&n.content, NeedContent::Lines(ls) if ls.iter().any(|l| if exact { l == want } else { l.contains(want) }))
}

fn has_formula(n: &Need, want: &str) -> bool {
    matches!(&n.content, NeedContent::Formula(f) if f.contains(want))
}

fn fail(rule: &str, case: &str, input: &str, exp: &str, obs: &str) -> ! {
    panic!("Rule {rule} | case {case} | input {input} | expected {exp} | observed {obs}");
}

fn check_side(rule: &str, name: &str, note: &str, checks: &[C<'_>]) {
    let (mut ex_n, mut ex_i, mut st_i, mut file, mut want_w, mut extra) = (1, 0, 0, "", "", false);
    for c in checks {
        match *c {
            C::At(n, e, s) => (ex_n, ex_i, st_i) = (n, e, s),
            C::File(f) => file = f,
            C::Work(w) => want_w = w,
            C::Extra => extra = true,
            _ => {}
        }
    }
    let mut runs = vec![(name.to_string(), note.to_string())];
    if extra {
        let Some(at) = note
            .starts_with("## Question")
            .then(|| note.find("\n\n"))
            .flatten()
        else {
            fail(rule, name, note, "## Question heading", "missing");
        };
        let at = at + 2;
        runs.push((
            format!("{name}+unrelated"),
            format!("{}{UNRELATED}{}", &note[..at], &note[at..]),
        ));
    }
    for (case, note) in runs {
        let all = exercises(&note);
        if all.len() != ex_n || ex_i >= all.len() || st_i >= all[ex_i].steps.len() {
            fail(
                rule,
                &case,
                &note,
                &format!("{ex_n} ex ({ex_i},{st_i})"),
                &format!("{} ex", all.len()),
            );
        }
        let ex = &all[ex_i];
        if !want_w.is_empty() && !ex.steps[st_i].worked.iter().any(|p| piece_has(p, want_w)) {
            fail(
                rule,
                &case,
                &note,
                &format!("worked {want_w}"),
                &format!("{:?}", ex.steps[st_i].worked),
            );
        }
        let rows = needs_for(&note, file, ex, &all, &Default::default());
        let all_n = &rows[st_i];
        let bef: Vec<&Need> = all_n.iter().filter(|n| !n.with_result).collect();
        for c in checks {
            let (ok, exp) = match *c {
                C::At(..) | C::File(_) | C::Work(_) | C::Extra => continue,
                C::Giv(s) => (
                    bef.iter()
                        .any(|n| matches!(n.key, NeedKey::Given(_)) && has_line(n, s, false)),
                    format!("given has {s}"),
                ),
                C::Exact(s) => (
                    bef.iter()
                        .any(|n| matches!(n.key, NeedKey::Given(_)) && has_line(n, s, true)),
                    format!("given eq {s}"),
                ),
                C::Cap(cap, s) => (
                    bef.iter().any(|n| {
                        matches!(n.key, NeedKey::Given(_))
                            && n.caption == cap
                            && has_line(n, s, true)
                    }),
                    format!("given {cap}:{s}"),
                ),
                C::From(p, f) => (
                    bef.iter().any(|n| {
                        matches!(n.key, NeedKey::Taken(_))
                            && n.caption.starts_with(p)
                            && has_formula(n, f)
                    }),
                    format!("taken {p}:{f}"),
                ),
                C::Found(s, p, cap, f) => (
                    bef.iter().any(|n| {
                        n.key == NeedKey::Found(s, p) && n.caption == cap && has_formula(n, f)
                    }),
                    format!("found({s},{p}) {cap}:{f}"),
                ),
                C::ResFormula(f) => (
                    all_n.iter().any(|n| n.with_result && has_formula(n, f)),
                    format!("res formula {f}"),
                ),
                C::No(s) => (!bef.iter().any(|n| need_has(n, s)), format!("no {s}")),
                C::NoAll(s) => (
                    !all_n.iter().any(|n| need_has(n, s)),
                    format!("no(all) {s}"),
                ),
                C::NoLine(s) => (
                    !bef.iter().any(|n| has_line(n, s, true)),
                    format!("no line {s}"),
                ),
                C::NoCap(s) => (
                    !all_n.iter().any(|n| n.caption.contains(s)),
                    format!("no cap {s}"),
                ),
                C::Empty => (bef.is_empty(), "empty before".into()),
            };
            if !ok {
                fail(
                    rule,
                    &case,
                    &note,
                    &exp,
                    &format!(
                        "before=[{}], all=[{}]",
                        format!("{bef:?}"),
                        format!("{all_n:?}")
                    ),
                );
            }
        }
    }
}

#[test]
fn side_view_scope_and_correction() {
    use C::*;
    let s = |n, note: &str, cs: &[C<'_>]| check_side("N1", n, note, cs);
    s(
        "n1_redefine_in_new_question",
        "## Question 1\n\nFind the radius.\n\n### Step 1: Divide\n\n$$\nR = 71\n$$\n\n## Question 2\n\nGiven $R = 13$ Ω, find the voltage.\n\n### Step 1: Multiply\n\n$$\nV = R I = 26\n$$",
        &[
            At(2, 1, 0),
            Work("V = R I = 26"),
            Giv("$R = 13$ Ω"),
            No("71"),
            Extra,
        ],
    );
    for old in ["18", "32"] {
        let name = format!("n1_correction_replaces_unit_{old}");
        let note = format!(
            "## Question\n\nInitially $L = {old}$ m.\n\nNow take $L = 32$ mm.\n\n### Step 1: Double\n\n$$\nD = 2L = 64\n$$"
        );
        check_side(
            "N1",
            &name,
            &note,
            &[
                Work("D = 2L = 64"),
                Exact("$L = 32$ mm"),
                No("18"),
                NoLine("$L = 32$ m"),
                Extra,
            ],
        );
    }
    s(
        "n1_later_value_same_point",
        "## Question\n\nStart with $M(0)=13$ Nm.\n\nNow $M(0)=17$ Nm.\n\n### Step 1: Transfer\n\n$$\nM(x)=M(0)+Fx\n$$",
        &[
            Work("M(x)=M(0)+Fx"),
            Exact("$M(0) = 17$ Nm"),
            No("13"),
            Extra,
        ],
    );
    s(
        "n1_same_line_replacement",
        "## Question\n\nInitially $L=18$ m. Now take $L=23$ mm.\n\n### Step 1: Double\n\n$$\nD=2L\n$$",
        &[Work("D=2L"), Exact("$L = 23$ mm"), No("18"), Extra],
    );
    s(
        "n1_new_question_new_meaning",
        "## Question 1\n\nFind the radius.\n\n### Step 1: Divide\n\n$$\nR=81\n$$\n\n## Question 2\n\nFind the voltage across the resistance $R$.\n\n### Step 1: Multiply\n\n$$\nV=R I\n$$",
        &[At(2, 1, 0), Work("V=R I"), No("81"), Extra],
    );
    s(
        "n1_second_meaning_new_result",
        "## Question 1\n\nFind the radius.\n\n### Step 1: Divide\n\n$$\nR=81\n$$\n\n## Question 2\n\nFind the resistance.\n\n### Step 1: Divide\n\n$$\nR=V/I=24\n$$",
        &[At(2, 1, 0), Work("R=V/I=24"), No("81"), Extra],
    );
    s(
        "n1_new_section_same_letter",
        "## Radius\n\n**Step 1: Divide.**\n\n$$\nR=85\n$$\n\n## Resistance\n\n**Step 1: Divide.**\n\n$$\nR=V/I=24\n$$",
        &[At(2, 1, 0), Work("R=V/I=24"), No("85")],
    );
    s(
        "n1_product_uses_new_factor",
        "## Question 1\n\nFind the side.\n\n### Step 1: Divide\n\n$$\nR=71\n$$\n\n## Question 2\n\nGiven $R = 13$ Ω, find the voltage.\n\n### Step 1: Multiply\n\n$$\nR I = V\n$$",
        &[
            At(2, 1, 0),
            Work("R I = V"),
            Giv("$R = 13$ Ω"),
            No("71"),
            Extra,
        ],
    );
    s(
        "n1_constant_different_exercise",
        "## Exercise 1\n\nFind the speed.\n\n### Step 1: Add\n\n$$\nv = 471 + C\n$$\n\n## Exercise 2\n\nFind the charge.\n\n### Step 1: Charge\n\n$$\nC = 17\n$$",
        &[At(2, 1, 0), Work("C = 17"), No("471")],
    );
    s(
        "n1_open_letter_named_in_new_question",
        "## Question 1\n\nFind the speed.\n\n### Step 1: Add\n\n$$\nv = 471 + C\n$$\n\n## Question 2\n\nFind the charge $C$.\n\n### Step 1: Charge\n\n$$\nC = 17\n$$",
        &[At(2, 1, 0), Work("C = 17"), No("471"), Extra],
    );
}

#[test]
fn side_view_units_and_locations() {
    use C::*;
    let s = |n: &str, note: &str, cs: &[C<'_>]| check_side("N2", n, note, cs);
    if Left::new("w(L)").place.is_none() || Left::new("w(x)").place.is_some() {
        fail(
            "N2",
            "n2_point_vs_function",
            "w(L), w(x)",
            "place Some/None",
            &format!(
                "w(L)={}, w(x)={}",
                Left::new("w(L)").place.is_some(),
                Left::new("w(x)").place.is_some()
            ),
        );
    }
    for u in ["N m", "kg m/s²", "kN / m"] {
        let note = format!("Given $P = 37$ {u}.\n\n**Step 1: Double.**\n\n$$\nQ = 2P\n$$");
        let want = format!("$P = 37$ {u}");
        check_side(
            "N2",
            "n2_compound_units",
            &note,
            &[Work("Q = 2P"), Exact(&want)],
        );
    }
    for c in [
        "At $t=0$, $u=u_0$.",
        "Initially $u=u_0$.",
        "$u=u_0$ when $t=0$.",
        "At the start, $u=u_0$.",
        "At $t=0$:\n\n$$\nu=u_0\n$$",
        "$$\nu=u_0 \\quad (t=0)\n$$",
    ] {
        let note = format!("## Question\n\n{c}\n\n### Step 1: Later\n\n$$\nv = 2 u\n$$");
        check_side(
            "N2",
            "n2_starting_conditions",
            &note,
            &[Work("v = 2 u"), Empty, Extra],
        );
    }
    s(
        "n2_table_cell_existing_unit",
        "## Question\n\n| $L$ (mm) | $H$ (m) |\n| --- | --- |\n| 35 mm | 48 |\n\n### Step 1: Double\n\n$$\nD=2L\n$$",
        &[Work("D=2L"), Exact("$L$ = 35 mm"), No("mm mm"), Extra],
    );
    s(
        "n2_closing_paren_keeps_unit",
        "## Question\n\nUse the smaller beam ($L=39$ mm).\n\n### Step 1: Divide\n\n$$\nD=L/2\n$$",
        &[Work("D=L/2"), Exact("$L = 39$ mm"), No("mm)"), Extra],
    );
    let pt = "## Question\n\nGiven $w(L)=37$ mm, find the deflection.\n\n### Step 1: Work\n\n$$\ny=2w(x)\n$$\n\n### Step 2: At the end\n\n$$\nz=2w(L)\n$$";
    s(
        "n2_point_vs_function_step1",
        pt,
        &[Work("y=2w(x)"), No("37"), Extra],
    );
    s(
        "n2_point_vs_function_step2",
        pt,
        &[At(1, 0, 1), Work("z=2w(L)"), Exact("$w(L) = 37$ mm"), Extra],
    );
    s(
        "n2_multiline_no_heading",
        "Given $a=31$ m and $b=19$ m.\n\n**Step 1: Add.**\n\n$$\nc = a +\n b\n = 50\n$$",
        &[Work("c = a +"), Giv("$a = 31$ m"), Giv("$b = 19$ m")],
    );
}

#[test]
fn side_view_ambiguity_and_captions() {
    use C::*;
    let r = "## Question\n\nGiven $R=18$ mm, find the diameter.\n\n### Step 1: Double\n\n$$\nD=2R=36\n$$";
    let f2 = serde_json::json!({"list":["R  resistance  value: 82 ohm","R  radius  value: 18 mm"]})
        .to_string();
    let fh = serde_json::json!({"list":["L  length, $D=9$  value: 18 mm"]}).to_string();
    let fw = serde_json::json!({"list":["R  resistance  value: 81 ohm"]}).to_string();
    check_side(
        "N3",
        "n3_two_column_table_ambiguous",
        "## Question\n\n| Sign | Cold | Hot |\n| --- | --- | --- |\n| $L$ | 35 mm | 48 mm |\n\n### Step 1: Double\n\n$$\nD = 2L\n$$",
        &[Work("D = 2L"), No("$L$ = 35"), Extra],
    );
    check_side(
        "N3",
        "n3_two_study_names_no_first_pick",
        r,
        &[
            File(&f2),
            Work("D=2R=36"),
            Cap("given", "$R = 18$ mm"),
            NoCap("resistance"),
        ],
    );
    check_side(
        "N3",
        "n3_study_caption_hides_answer",
        "## Question\n\nGiven $L=18$ mm, find the diameter.\n\n### Step 1: Divide\n\n$$\nD=L/2=9\n$$",
        &[
            File(&fh),
            Work("D=L/2=9"),
            Cap("given", "$L = 18$ mm"),
            NoCap("D=9"),
        ],
    );
    check_side(
        "N3",
        "n3_study_name_wrong_value",
        r,
        &[
            File(&fw),
            Work("D=2R=36"),
            Cap("given", "$R = 18$ mm"),
            NoCap("resistance"),
        ],
    );
}

#[test]
fn side_view_future_result_leakage() {
    use C::*;
    let fa = serde_json::json!({"list":["S  area  value: 759"]}).to_string();
    check_side(
        "N4",
        "n4_table_cell_smuggled_answer",
        "## Question\n\n| Sign | Value |\n| --- | --- |\n| $L$ | 13 mm ($D=733$) |\n\n### Step 1: Measure\n\n$$\nP = 2L\n$$\n\n### Step 2: Count\n\n$$\nD=733\n$$",
        &[Work("P = 2L"), NoAll("733"), Extra],
    );
    check_side(
        "N4",
        "n4_warning_after_fact",
        "## Question\n\nFind the area.\n\n> [!warning] Check\n> The result is $S=759$.\n\n### Step 1: Begin\n\n$$\nx=2S\n$$\n\n### Step 2: Count\n\n$$\nS=759\n$$",
        &[Work("x=2S"), NoAll("759"), Extra],
    );
    check_side(
        "N4",
        "n4_table_and_study_label",
        "## Question\n\nFind the area.\n\n### Step 1: Begin\n\n$$\nx=2S=1518\n$$\n\n### Step 2: Count\n\n| Sign | Value |\n| --- | --- |\n| $S$ | 759 |",
        &[File(&fa), Work("x=2S=1518"), NoAll("759")],
    );
    check_side(
        "N4",
        "n4_split_equation_table_given",
        "## Question\n\n| Sign | Value |\n| --- | --- |\n| $S$ | 244 |\n\n### Step 1: Begin\n\n$$\nP = 2 S\n$$\n\n### Step 2: Find the area\n\n$$\nS=244\n$$",
        &[Work("P = 2 S"), NoAll("244"), Extra],
    );
    check_side(
        "N4",
        "n4_caption_proof_target",
        "## Question\n\nShow that $V = 526$.\n\n> [!note] Rule for $V = 526$\n> $$\n> V = R I\n> $$\n\n### Step 1: Multiply\n\n$$\nV = 263 \\cdot 2 = 526\n$$",
        &[Work("526"), No("526"), ResFormula("V = R I"), Extra],
    );
}

#[test]
fn side_view_earlier_reuse() {
    use C::*;
    check_side(
        "N5",
        "n5_earlier_section_answer_reused",
        "## Question\n\nFind the area.\n\n### Step 1: Work\n\n$$\nL=13\n$$\n\n## Question 2\n\nGiven $h=29$, find the total.\n\n### Step 1: Work\n\n$$\nS=hL\n$$",
        &[
            At(2, 1, 0),
            Work("S=hL"),
            Cap("given", "$h = 29$"),
            From("from Step 1", "L=13"),
            Extra,
        ],
    );
    check_side(
        "N5",
        "n5_product_replaces_factors",
        "## Given\n\nTake $F=21$ N, $L=15$ mm, $E=40$ MPa and $A=11$ mm².\n\n## Solution\n\n### Step 1: Law\n\n$$\nu = \\frac{F L}{E A}\n$$\n\n### Step 2: Stiffness\n\n$$\nE A = 440\\,\\mathrm{N}\n$$\n\n### Step 3: Insert numbers\n\n$$\nu = \\frac{21 \\cdot 15}{440} = 0.716\n$$",
        &[
            At(1, 0, 2),
            Work("440"),
            Found(1, 0, "from Step 2", "440"),
            Giv("$F = 21$ N"),
            Giv("$L = 15$ mm"),
            No("40$"),
            No("11$"),
        ],
    );
}

#[test]
fn lookup_in_three_thousand_lines() {
    for count in [1, 20] {
        let mut note = String::from("## Question\n\n");
        for i in 0..(3000 - 2 - count * 6) / 2 {
            note.push_str(&format!("For this row $a_{{{i}}} = {i}$.\n\n"));
        }
        for i in 1..=count {
            note.push_str(&format!(
                "### Step {i}: Double\n\n$$\nb_{{{i}}} = 2 a_{{{i}}}\n$$\n\n"
            ));
        }
        if note.lines().count() != 3000 {
            fail(
                "N5",
                "lookup_in_three_thousand_lines",
                &format!("count={count}"),
                "3000 lines",
                &format!("{} lines", note.lines().count()),
            );
        }
        let ex = exercises(&note);
        let rows = needs_for(&note, "", &ex[0], &ex, &Default::default());
        if rows.len() != count {
            fail(
                "N5",
                "lookup_in_three_thousand_lines",
                &format!("count={count}"),
                &format!("{count} rows"),
                &format!("{} rows", rows.len()),
            );
        }
        for i in 1..=count {
            let want = format!("$a_{{{i}}} = {i}$");
            let ns = &rows[i - 1];
            let own = ns.iter().any(|n| {
                !n.with_result && matches!(n.key, NeedKey::Given(_)) && has_line(n, &want, false)
            });
            let other = ns.iter().any(|n| matches!(&n.content, NeedContent::Lines(ls) if ls.iter().any(|l| l.contains("$a_{") && !l.contains(&want))));
            if !own || other {
                fail(
                    "N5",
                    "lookup_in_three_thousand_lines",
                    &format!("count={count}, step={i}"),
                    &format!("only {want}"),
                    &format!("{ns:?}"),
                );
            }
        }
    }
}

#[test]
fn before_result_on_step() {
    for (name, note, w) in [
        (
            "e1_answer_box_figure",
            "## Question\n\nFind the path.\n\n> [!answer] Solution\n> ![[finished.svg]]\n\n### Step 1: Start\n\n$$\nx=1\n$$",
            "x=1",
        ),
        (
            "e1_picture_below_answer_line",
            "## Question\n\nFind the outline.\n\nAnswer: the drawing below.\n\n![](outline.svg)\n\n### Step 1: Draw\n\n$$\nx=5\n$$",
            "x=5",
        ),
        (
            "e1_first_box_below_heading",
            "## Question\n\n> [!solution] Solved\n> ![[key.svg]]\n\nFind the area.\n\n### Step 1: Count\n\n$$\nS=94\n$$",
            "S=94",
        ),
    ] {
        let all = exercises(note);
        if all.len() != 1
            || all[0].question_figure.is_some()
            || !all[0].steps[0].worked.iter().any(|p| piece_has(p, w))
        {
            fail(
                "E1",
                name,
                note,
                "question_figure=None and worked",
                &format!(
                    "ex={}, fig={}, worked={}",
                    all.len(),
                    all[0].question_figure.is_some(),
                    format!("{:?}", all[0].steps[0].worked)
                ),
            );
        }
    }
    let clue = |name, note: &str, ex_n, w1, w2: &str| {
        let all = exercises(note);
        if all.len() != ex_n
            || all[0].steps[0].clue.is_some()
            || !all[0].steps[0].worked.iter().any(|p| piece_has(p, w1))
            || (!w2.is_empty() && !all[1].steps[0].worked.iter().any(|p| piece_has(p, w2)))
        {
            fail(
                "E2",
                name,
                note,
                "clue=None and worked",
                &format!(
                    "ex={}, clue={}, worked={}",
                    all.len(),
                    all[0].steps[0].clue.is_some(),
                    format!("{:?}", all[0].steps[0].worked)
                ),
            );
        }
    };
    clue(
        "e2_warning_table_own_result",
        "## Question\n\nFind the length.\n\n### Step 1: Start\n\n> [!warning] Check\n>\n> | $L$ | Unit |\n> | --- | --- |\n> | 87 | mm |\n\n$$\nL = 87\n$$",
        1,
        "L = 87",
        "",
    );
    clue(
        "e2_warning_later_question",
        "## Question 1\n\nFind the speed.\n\n### Step 1: Speed\n\n> [!warning] Later\n> Check $T = 593$.\n\n$$\nv = 23\n$$\n\n## Question 2\n\nFind the period.\n\n### Step 1: Time\n\n$$\nT = 593\n$$",
        2,
        "v = 23",
        "T = 593",
    );
    for w in ["$D$ = 385 mm", "$D$ = $385$ mm", "$D=385$ mm"] {
        let note = format!(
            "## Question\n\nFind the diameter.\n\n### Step 1: Measure\n\n> [!warning] Check\n> {w}.\n\n$$\nD=385\n$$"
        );
        clue("e2_words_either_side_of_formula", &note, 1, "D=385", "");
    }
    clue(
        "e2_warning_table_heading_unit",
        "## Question\n\nFind the speed.\n\n### Step 1: Calculate\n\n> [!warning] Check\n>\n> | $v$ (m/s) | Unit |\n> | --- | --- |\n> | 10 | m/s |\n\n$$\nv = 10\n$$",
        1,
        "v = 10",
        "",
    );
    let lk = "## Question\n\nFind both.\n\n### Step 1: Start\n\n$$\nL=4\n$$\n\n> [!warning] Later\n>\n> | $D$ | Unit |\n> | --- | --- |\n> | 278 | mm |\n\n### Step 2: Count\n\n$$\nD=278\n$$";
    let le = &exercises(lk)[0];
    if !le.steps[0]
        .worked
        .iter()
        .any(|p| matches!(&p.kind, PieceKind::Formula(f) if f.contains("L=4")))
        || le.steps[0].worked.iter().any(|p| piece_has(p, "278"))
        || !le.steps[1].worked.iter().any(|p| piece_has(p, "D=278"))
    {
        fail(
            "E2",
            "e2_warning_table_after_step1_leaks_step2",
            lk,
            "step1 has L=4 and hides 278",
            &format!("{:?}", le.steps[0].worked),
        );
    }
    for (i, form) in [
        "| Sign | Value |\n| --- | --- |\n| $v$ | 278 |",
        "| $v$ | Unit |\n| --- | --- |\n| 278 m/s | m/s |",
    ]
    .iter()
    .enumerate()
    {
        let note = format!(
            "## Question\n\nFind the speed.\n\n### Step 1: Report\n\nThe answer is $v=278$ m/s.\n\n{form}"
        );
        let st = &exercises(&note)[0].steps[0];
        if !st.say.is_empty()
            || !st
                .worked
                .iter()
                .any(|p| matches!(p.kind, PieceKind::Table(_)))
            || !st.worked.iter().any(|p| piece_has(p, "278"))
        {
            fail(
                "E3",
                &format!("e3_side_by_side_result_table_{i}"),
                &note,
                "empty say and table with 278",
                &format!(
                    "say=[{}], worked=[{}]",
                    format!("{:?}", st.say),
                    format!("{:?}", st.worked)
                ),
            );
        }
    }
    let sm = "# Total $Z=894$\n\n**Step 1: Add.**\n\n$$\nZ = 894\n$$";
    let ss = &exercises(sm)[0].steps[0];
    if ss.ask.contains("894") || !ss.worked.iter().any(|p| piece_has(p, "Z = 894")) {
        fail(
            "E3",
            "e3_summary_heading_not_question",
            sm,
            "ask hides 894 and worked Z = 894",
            &ss.ask,
        );
    }
    let pf = "## Question\n\nGiven $a = 12$, show that $b = 47$.\n\n### Step 1: Count $b = 47$\n\n> [!warning] Check $b = 47$\n\n$$\nb = 4a-1 = 47\n$$";
    let pe = &exercises(pf)[0];
    let ps = &pe.steps[0];
    let proof_needs = needs(pf, "", pe, &Default::default());
    let pb: Vec<&Need> = proof_needs[0].iter().filter(|n| !n.with_result).collect();
    if !pe
        .question
        .first()
        .is_some_and(|p| matches!(&p.kind, PieceKind::Text(t) if t.contains("$b = 47$")))
        || !ps.ask.contains("12")
        || ps.ask.contains("47")
        || ps.title.contains("47")
        || ps.clue.is_some()
        || !pb.iter().any(|n| has_line(n, "$a = 12$", false))
        || pb.iter().any(|n| need_has(n, "47"))
        || !ps.worked.iter().any(|p| piece_has(p, "b = 4a-1 = 47"))
    {
        fail(
            "E3",
            "e3_proof_target_statement_only",
            pf,
            "47 only in question and worked",
            &format!(
                "ask={}, title={}, clue={}, before={}",
                ps.ask,
                ps.title,
                ps.clue.is_some(),
                format!("{pb:?}")
            ),
        );
    }
    let pl =
        "## Question\n\nGiven $w(L)=13$, find $w(x)$.\n\n### Step 1: Divide\n\n$$\nw(x)=13\n$$";
    let pls = &exercises(pl)[0].steps[0];
    if !pls.ask.contains("13") || !pls.worked.iter().any(|p| piece_has(p, "w(x)=13")) {
        fail(
            "E3",
            "e3_given_at_different_place_kept",
            pl,
            "ask keeps 13 and worked w(x)=13",
            &pls.ask,
        );
    }
}

fn run_all_new_review_tests() {
    side_view_scope_and_correction();
    side_view_units_and_locations();
    side_view_ambiguity_and_captions();
    side_view_future_result_leakage();
    side_view_earlier_reuse();
    lookup_in_three_thousand_lines();
    before_result_on_step();
}

macro_rules! fault_new_tests {
    ($($name:ident => $id:expr),* $(,)?) => {
        $(#[test] fn $name() { crate::fault::with($id, run_all_new_review_tests); })*
    };
}

fault_new_tests! {
    fault_new_01 => 1, fault_new_02 => 2, fault_new_03 => 3, fault_new_04 => 4,
    fault_new_05 => 5, fault_new_06 => 6, fault_new_07 => 7, fault_new_08 => 8,
    fault_new_09 => 9, fault_new_10 => 10, fault_new_11 => 11, fault_new_12 => 12,
    fault_new_13 => 13, fault_new_14 => 14, fault_new_15 => 15, fault_new_16 => 16,
    fault_new_17 => 17, fault_new_18 => 18, fault_new_19 => 19, fault_new_20 => 20,
    fault_new_21 => 21, fault_new_22 => 22, fault_new_23 => 23, fault_new_24 => 24,
    fault_new_25 => 25, fault_new_26 => 26, fault_new_27 => 27, fault_new_28 => 28,
    fault_new_29 => 29, fault_new_30 => 30, fault_new_31 => 31, fault_new_32 => 32,
    fault_new_33 => 33, fault_new_34 => 34, fault_new_35 => 35, fault_new_36 => 36,
    fault_new_37 => 37, fault_new_38 => 38, fault_new_39 => 39, fault_new_40 => 40,
    fault_new_41 => 41, fault_new_42 => 42,
}

#[test]
fn fault_new_audit() {
    let mut bad = Vec::new();
    for id in 1..=42u32 {
        match std::panic::catch_unwind(|| crate::fault::with(id, run_all_new_review_tests)) {
            Ok(()) => bad.push(format!("F{id}: passed unexpectedly")),
            Err(payload) => {
                let msg = payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("");
                if !msg.contains("Rule ") || !msg.contains("case ") || !msg.contains("observed ") {
                    bad.push(format!("F{id}: unclear message: {msg}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "new test audit failed:\n{}", bad.join("\n"));
}
