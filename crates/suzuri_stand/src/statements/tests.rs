use pretty_assertions::assert_eq;

use super::*;

fn sides(latex: &str) -> Vec<Vec<String>> {
    let statements = statements(latex).into_iter();
    statements.map(|statement| statement.sides).collect()
}

#[test]
fn test_what_a_formula_says() {
    for (latex, expected) in [
        (
            r"\sigma = \frac{F}{S} = 120\ \text{MPa}.",
            vec![vec![r"\sigma", r"\frac{F}{S}", r"120\ \text{MPa}"]],
        ),
        // Several in one row, and rows that go on with the one above.
        (
            r"a = 1,\qquad b = 2,\ c = 3 \Rightarrow d = 4",
            vec![
                vec!["a", "1"],
                vec!["b", "2"],
                vec!["c", "3"],
                vec!["d", "4"],
            ],
        ),
        (
            "\\begin{aligned}\nM(x) &= R x \\\\[4pt]\n&= 3 x \\tag{1}\n\\end{aligned}",
            vec![vec!["M(x)", "R x"], vec!["M(x)", "3 x"]],
        ),
        (
            r"a &= b & \quad c &= d && \text{by hand}",
            vec![vec!["a", "b"], vec!["c", "d"], vec![r"\text{by hand}"]],
        ),
        // A comma or an equals sign that belongs to something else.
        (r"X = (0,\ L)", vec![vec!["X", r"(0,\ L)"]]),
        (r"a = 1,5", vec![vec!["a", "1, 5"]]),
        (
            r"S = \sum_{i=1}^{3} s_i",
            vec![vec!["S", r"\sum_{i=1}^{3} s_i"]],
        ),
        (r"u(x=0) = 0", vec![vec!["u(x=0)", "0"]]),
        (r"a <= b", vec![vec!["a <= b"]]),
        (r"v = 0 \text{ for } t = 0", vec![vec!["v", "0"]]),
        (r"v = 0 \text{ on } r = a, b", vec![vec!["v", "0"]]),
        (
            r"a &= 1 \\[2pt] b &= 2 \\ [c] &= 3",
            vec![vec!["a", "1"], vec!["b", "2"], vec!["[c]", "3"]],
        ),
        (r"\boxed{v = 3}", vec![vec!["v", "3"]]),
        (r"0 = N - P", vec![vec!["0", "N - P"]]),
    ] {
        assert_eq!(sides(latex), expected, "{latex}");
    }
}

#[test]
fn test_the_rows_of_a_matrix_are_no_statements() {
    let latex = r"[K] = k \begin{bmatrix} 1 & -1 \\ -1 & 1 \end{bmatrix}, \quad k = 4";
    let found = sides(latex);
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[0][0], "[K]");
    assert_eq!(found[1], ["k", "4"]);
}

#[test]
fn test_signs_with_what_belongs_to_them() {
    for (latex, expected) in [
        (r"E I\,w(x)", vec!["E", "I", "w", "x"]),
        (r"\frac{q_0 L^{2}}{24 C_{1}}", vec!["q_0", "L", "C_1"]),
        (
            r"\bar{u}_{r} + \sigma' \mathrm{d}t",
            vec!["bar u_r", "sigma'", "t"],
        ),
        (r"3\,\text{kN} \cdot \sin\varphi", vec!["varphi"]),
        (r"\frac{\mathrm{d}^2 w}{\mathrm{d}x^2}", vec!["w''"]),
        (
            r"\lambda \frac{\partial T}{\partial r}",
            vec!["lambda", "T'r"],
        ),
        (r"k\,du/dy + d", vec!["k", "u'", "d"]),
        (r"\int_0^L q\,dx", vec!["L", "q", "x"]),
        (r"B^T D B", vec!["B", "D", "B"]),
        // An index of a bracket is one of what stands in it.
        (r"[K]_1 \{q\}", vec!["K_1", "q"]),
        (r"\Big[N u\Big]_0^L", vec!["N", "u", "L"]),
    ] {
        assert_eq!(signs(latex), expected, "{latex}");
    }
}

#[test]
fn test_what_stands_before_an_equals_sign() {
    let signs = |latex: &str| Left::new(latex).signs;
    assert_eq!(signs(r"EI\,w(x)"), ["E", "I", "w"]);
    assert_eq!(signs(r"[K_1]"), ["K_1"]);
    for no_sign in [r"2 N", r"N + P", r"\sin\theta", r"v^2", r"\int q"] {
        assert_eq!(signs(no_sign), Vec::<String>::new(), "{no_sign}");
    }
    // A length is a place, and what a function runs along is none.
    assert_eq!(Left::new("w(L)").place.as_deref(), Some("L"));
    assert_eq!(Left::new("w(x)").variables, ["x"]);
    let place = Left::new(r"w\Big(\frac{L}{2}\Big)");
    assert_eq!(place.signs, ["w"]);
    assert_eq!(place.place, Some(bare(r"\dfrac{L}{2}")));
    assert!(!place.is(&Left::new("w(x)")));
    assert!(Left::new("w(x)").is(&Left::new("w")));
}

#[test]
fn test_one_value_in_several_ways() {
    assert!(is_same_value(r"\frac{P L}{E A}", r"\dfrac{PL}{EA}"));
    assert!(is_same_value(r"12.8\ \text{mm}", "12.8"));
    assert!(is_same_value(r"\frac{50}{3} \approx 16.7", "16.7"));
    assert!(!is_same_value("3", "4"));
    assert!(is_number(r"7.1 \times 10^{-5}\ \text{m}^4"));
    assert!(!is_number(r"\frac{L}{2}"));
}

#[test]
fn test_the_numbers_of_a_formula() {
    let latex = r"\frac{5 \cdot 3\,000 \cdot 4.00^{4}}{384 \cdot E_{12}} = 1{,}50\ \text{mm}^{10}";
    assert_eq!(numerals(latex), ["3000", "4", "384", "1.5"]);
    assert!(is_whole(r"\left( \frac{a}{b} \right)"));
    for part in [r"\left( a", r"\frac{a", r"b \end{pmatrix}"] {
        assert!(!is_whole(part), "{part}");
    }
}
