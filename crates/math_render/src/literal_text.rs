//! Reads formulas whose `\text{…}` holds characters that TeX keeps for itself.
//!
//! RaTeX follows KaTeX, where a bare `_` in `\text{[k_loc]}` is an error. MathJax, and so Obsidian,
//! draws it.

use ratex_parser::{Mode, ParseNode, ParseResult, Parser, macro_expander::MacroDefinition};

/// Only a source that RaTeX refuses is read again, so every other formula stays as it was.
pub(crate) fn parse(source: &str) -> ParseResult<Vec<ParseNode>> {
    ratex_parser::parse(source).or_else(|error| parse_refused(source).ok_or(error))
}

/// The same, with the places of the signs counted from the start of `source`, whose spaces the
/// engine otherwise takes off.
pub(crate) fn parse_in_place(source: &str) -> ParseResult<Vec<ParseNode>> {
    Parser::new(source)
        .parse()
        .or_else(|error| parse_refused(source).ok_or(error))
}

fn parse_refused(source: &str) -> Option<Vec<ParseNode>> {
    // A `%` in a text is a percent sign, but between formulas it opens a comment.
    [true, false]
        .into_iter()
        .find_map(|has_comments| parse_literal_text(source, has_comments).ok())
}

fn parse_literal_text(source: &str, has_comments: bool) -> ParseResult<Vec<ParseNode>> {
    let mut parser = Parser::new(source);
    if !has_comments {
        parser.gullet.lexer.set_catcode('%', 0);
    }
    for (character, definition) in [
        ("_", literal_in_text::<'_'>()),
        ("^", literal_in_text::<'^'>()),
        ("&", literal_in_text::<'&'>()),
        ("#", literal_in_text::<'#'>()),
        ("%", literal_in_text::<'%'>()),
    ] {
        parser
            .gullet
            .set_macro_global(character.to_string(), definition);
    }
    parser.parse()
}

/// A macro that stands for the drawn `CHARACTER` in a text and leaves it alone in a formula.
fn literal_in_text<const CHARACTER: char>() -> MacroDefinition {
    MacroDefinition::Function(|expander| {
        let is_text = expander.mode == Mode::Text;
        // The type of a token is in a crate that this one does not depend on, so take one from
        // the expander.
        let mut token = expander.future().clone();
        // `CHARACTER` is what stands before that one.
        token.loc.end = token.loc.start;
        token.loc.start = token.loc.end.saturating_sub(CHARACTER.len_utf8());
        token.text = match CHARACTER {
            '^' if is_text => "\\textasciicircum".to_string(),
            _ if is_text => format!("\\{CHARACTER}"),
            _ => CHARACTER.to_string(),
        };
        // Else the character of a formula would be looked up again without end.
        token.noexpand = true;
        token.treat_as_relax = false;
        Ok(vec![token])
    })
}

#[cfg(test)]
mod tests {
    use crate::{MathStyle, MathTheme, render_to_svg};

    fn drawn(source: &str) -> String {
        render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .unwrap_or_else(|error| panic!("{source} should draw: {error:#}"))
            .svg
    }

    #[test]
    fn an_underscore_in_a_text_is_drawn() {
        for (written, escaped) in [
            (r"\text{[k_loc]}", r"\text{[k\_loc]}"),
            (r"\text{__ENTROPY__}", r"\text{\_\_ENTROPY\_\_}"),
            (
                r"\boxed{[k]^e = \frac{EA}{L} \qquad \text{[k_loc]}}",
                r"\boxed{[k]^e = \frac{EA}{L} \qquad \text{[k\_loc]}}",
            ),
            (r"\text{a $b_c$ d_e}_f^g", r"\text{a $b_c$ d\_e}_f^g"),
            (r"x_{\text{in_1}}^2", r"x_{\text{in\_1}}^2"),
            (r"\textbf{a_b}\hbox{c_d}", r"\textbf{a\_b}\hbox{c\_d}"),
        ] {
            assert_eq!(drawn(written), drawn(escaped), "{written}");
        }
    }

    #[test]
    fn a_text_may_hold_every_character_of_the_keyboard() {
        for (written, escaped) in [
            ("a^b", r"a\textasciicircum{}b"),
            ("a & b", r"a \& b"),
            ("n#1", r"n\#1"),
            ("5% of", r"5\% of"),
        ] {
            assert_eq!(
                drawn(&format!(r"\text{{{written}}}")),
                drawn(&format!(r"\text{{{escaped}}}")),
                "{written}"
            );
        }
        // A backslash, braces and dollars mean something in MathJax as well.
        for character in (' '..='~').filter(|character| !r"\{}$".contains(*character)) {
            drawn(&format!(r"\text{{a{character}b}}"));
        }
    }

    #[test]
    fn a_formula_around_a_text_keeps_its_signs() {
        for (written, escaped) in [
            (
                r"\begin{aligned} a_1^2 &= b \\ c &= \text{x_y & z} \end{aligned}",
                r"\begin{aligned} a_1^2 &= b \\ c &= \text{x\_y \& z} \end{aligned}",
            ),
            (
                r"\textcolor{#c00}{\text{a_b}} + x_1",
                r"\textcolor{#c00}{\text{a\_b}} + x_1",
            ),
            ("\\text{a_b} % a remark\n+ 1", "\\text{a\\_b} + 1"),
        ] {
            assert_eq!(drawn(written), drawn(escaped), "{written}");
        }
    }

    #[test]
    fn a_mistake_is_still_a_mistake() {
        for source in [
            r"\text{a_b",
            r"x_",
            r"x__1",
            r"a & b",
            r"\text{a_b} \frac{1}",
            r"\text{a_b} x_1_2",
        ] {
            let error = render_to_svg(source, MathStyle::Display, &MathTheme::default())
                .err()
                .unwrap_or_else(|| panic!("{source} should not draw"));
            let first = ratex_parser::parse(source).expect_err("RaTeX refuses it");
            assert_eq!(error.root_cause().to_string(), first.message, "{source}");
        }
    }
}
