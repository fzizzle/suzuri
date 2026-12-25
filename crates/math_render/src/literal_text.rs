//! Reads formulas whose `\text{…}` holds characters that TeX keeps for itself,
//! or that name commands RaTeX does not know on its own.
//!
//! RaTeX follows KaTeX, where a bare `_` in `\text{[k_loc]}` is an error and an
//! unknown command stops the whole formula. MathJax, and so Obsidian, draws the
//! text as written and keeps an unknown command alone in code letters.

use ratex_parser::{Mode, ParseNode, ParseResult, Parser, macro_expander::MacroDefinition};

use crate::{more_commands, struck};

const MAX_DEFINED_COMMANDS: usize = 32;
const UNDEFINED_PREFIX: &str = "Undefined control sequence: ";

pub(crate) struct Read {
    pub nodes: Vec<ParseNode>,
    pub unknown: Vec<String>,
}

/// Only a source that RaTeX refuses is read again, so every other formula stays as it was.
pub(crate) fn read(source: &str) -> ParseResult<Read> {
    read_or_recover(source, ratex_parser::parse(source))
}

pub(crate) fn parse(source: &str) -> ParseResult<Vec<ParseNode>> {
    read(source).map(|read| read.nodes)
}

/// The same, with the places of the signs counted from the start of `source`, whose spaces the
/// engine otherwise takes off.
pub(crate) fn read_in_place(source: &str) -> ParseResult<Read> {
    read_or_recover(source, Parser::new(source).parse())
}

pub(crate) fn parse_in_place(source: &str) -> ParseResult<Vec<ParseNode>> {
    read_in_place(source).map(|read| read.nodes)
}

fn read_or_recover(source: &str, first: ParseResult<Vec<ParseNode>>) -> ParseResult<Read> {
    let first_error = match first {
        Ok(mut nodes) => {
            struck::name_arrows(&mut nodes);
            return Ok(Read {
                nodes,
                unknown: Vec::new(),
            });
        }
        Err(error) => error,
    };
    let first_was_unknown = undefined_command(&first_error.message).is_some();
    // A `%` in a text is a percent sign, but between formulas it opens a comment.
    let mut remaining_error = None;
    for has_comments in [true, false] {
        match parse_refused_try(source, has_comments) {
            Ok(mut read) => {
                struck::name_arrows(&mut read.nodes);
                return Ok(read);
            }
            Err(error) => {
                if remaining_error.is_none() {
                    remaining_error = Some(error);
                }
            }
        }
    }
    if first_was_unknown && let Some(error) = remaining_error {
        return Err(error);
    }
    Err(first_error)
}

fn parse_refused_try(source: &str, has_comments: bool) -> ParseResult<Read> {
    let mut defined: Vec<(String, MacroDefinition)> = Vec::new();
    let mut unknown = Vec::new();
    loop {
        match parse_literal_text(source, has_comments, &defined) {
            Ok(nodes) => return Ok(Read { nodes, unknown }),
            Err(error) => {
                let Some(name) = undefined_command(&error.message) else {
                    return Err(error);
                };
                if defined.len() >= MAX_DEFINED_COMMANDS
                    || defined.iter().any(|(known, _)| known == name)
                {
                    return Err(error);
                }
                let definition = if let Some(definition) = more_commands::definition(name) {
                    definition
                } else if let Some(letters) = ascii_letters_command(name) {
                    unknown.push(name.to_string());
                    MacroDefinition::Text(format!(r"{{\texttt{{\textbackslash {letters}}}}}"))
                } else {
                    return Err(error);
                };
                defined.push((name.to_string(), definition));
            }
        }
    }
}

fn undefined_command(message: &str) -> Option<&str> {
    let name = message.strip_prefix(UNDEFINED_PREFIX)?;
    (!name.is_empty()).then_some(name)
}

fn ascii_letters_command(name: &str) -> Option<&str> {
    let letters = name.strip_prefix('\\')?;
    (!letters.is_empty() && letters.bytes().all(|byte| byte.is_ascii_alphabetic()))
        .then_some(letters)
}

fn parse_literal_text(
    source: &str,
    has_comments: bool,
    defined: &[(String, MacroDefinition)],
) -> ParseResult<Vec<ParseNode>> {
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
    for (name, definition) in defined {
        parser
            .gullet
            .set_macro_global(name.clone(), definition.clone());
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
    use crate::{
        GLYPH_WEIGHT_EM, MathStyle, MathTheme, RenderedMath, lay_out, pieces, render_to_svg, svg_of,
    };

    fn rendered(source: &str) -> RenderedMath {
        render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .unwrap_or_else(|error| panic!("{source} should draw: {error:#}"))
    }

    fn drawn(source: &str) -> String {
        rendered(source).svg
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
    fn one_unknown_command_leaves_the_rest_drawn() {
        let formula = rendered(r"a + \foo{b} = \frac{1}{2}");
        assert_eq!(formula.unknown, vec![r"\foo"]);
        assert_eq!(
            formula.svg,
            drawn(r"a + {\texttt{\textbackslash foo}}{b} = \frac{1}{2}")
        );
    }

    #[test]
    fn two_unknown_commands_and_one_twice() {
        let formula = rendered(r"\foo x \bar y \baz \foo");
        assert_eq!(formula.unknown, vec![r"\foo", r"\baz"]);
    }

    #[test]
    fn an_unknown_command_in_a_power_a_text_and_a_table() {
        for source in [
            r"x^\foo",
            r"\text{a \foo b}",
            r"\begin{aligned} a &= \foo + 1 \\ b &= 2 \end{aligned}",
        ] {
            let formula = rendered(source);
            assert_eq!(formula.unknown, vec![r"\foo"], "{source}");
        }
    }

    #[test]
    fn what_drew_before_is_the_same() {
        let theme = MathTheme::default();
        let mut checked = 0;
        for written in pieces::tests::FORMULAS {
            let source = written.replace(['⟨', '⟩'], "");
            let Ok(direct) = ratex_parser::parse(&source) else {
                continue;
            };
            checked += 1;
            let read = super::read(&source)
                .unwrap_or_else(|error| panic!("{source} should parse: {}", error.message));
            assert!(read.unknown.is_empty(), "{source}: {:?}", read.unknown);
            let (_, read_list) = lay_out(&read.nodes, MathStyle::Display, &theme);
            let (_, direct_list) = lay_out(&direct, MathStyle::Display, &theme);
            assert_eq!(
                svg_of(&read_list, &theme, GLYPH_WEIGHT_EM),
                svg_of(&direct_list, &theme, GLYPH_WEIGHT_EM),
                "{source}"
            );
        }
        assert!(checked >= 40, "only checked {checked} formulas");
    }

    #[test]
    fn own_commands_go_first() {
        let formula = rendered(r"\newcommand{\label}[1]{#1} \label{x} \foo");
        assert_eq!(formula.unknown, vec![r"\foo"]);
        assert_eq!(formula.svg, drawn(r"x \foo"));
    }

    #[test]
    fn table_commands_draw_without_being_unknown() {
        let formula = rendered(r"\require{cancel}\label{eq:1}\mbox{a b} + \sgn(x)");
        assert!(formula.unknown.is_empty(), "{:?}", formula.unknown);
        assert_eq!(formula.svg, drawn(r"\text{a b} + \operatorname{sgn}(x)"));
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

    #[test]
    fn a_mistake_beside_an_unknown_command() {
        let error = render_to_svg(r"\foo \frac{1}", MathStyle::Display, &MathTheme::default())
            .err()
            .expect("should fail");
        let expected = ratex_parser::parse(r"x \frac{1}").expect_err("RaTeX refuses it");
        assert_eq!(error.root_cause().to_string(), expected.message);
    }
}
