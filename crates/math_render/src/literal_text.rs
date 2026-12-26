//! Reads formulas whose `\text{…}` holds characters that TeX keeps for itself,
//! or that name commands RaTeX does not know on its own.
//!
//! RaTeX follows KaTeX, where a bare `_` in `\text{[k_loc]}` is an error and an
//! unknown command stops the whole formula. MathJax, and so Obsidian, draws the
//! text as written and keeps an unknown command alone in code letters.

use std::borrow::Cow;

use ratex_parser::{Mode, ParseNode, ParseResult, Parser, macro_expander::MacroDefinition};

use crate::{colors, more_commands, struck};

const MAX_DEFINED_COMMANDS: usize = 32;
const UNDEFINED_PREFIX: &str = "Undefined control sequence: ";

pub(crate) struct Read {
    pub nodes: Vec<ParseNode>,
    pub unknown: Vec<String>,
}

/// Only a source that RaTeX refuses is read again, so every other formula stays as it was.
pub(crate) fn read(source: &str) -> ParseResult<Read> {
    let lexed = source.trim();
    let first = if lexed.contains(r"\boxed") && lexed.contains(r"\tag") && !lexed.starts_with('$') {
        parse_ordered(lexed, Parser::new(lexed))
    } else {
        ratex_parser::parse(source)
    };
    read_or_recover(source, lexed, first)
}

pub(crate) fn parse(source: &str) -> ParseResult<Vec<ParseNode>> {
    read(source).map(|read| read.nodes)
}

/// The same, with the places of the signs counted from the start of `source`, whose spaces the
/// engine otherwise takes off.
pub(crate) fn read_in_place(source: &str) -> ParseResult<Read> {
    read_or_recover(source, source, parse_ordered(source, Parser::new(source)))
}

pub(crate) fn parse_in_place(source: &str) -> ParseResult<Vec<ParseNode>> {
    read_in_place(source).map(|read| read.nodes)
}

/// `lexed` is the text of which `first` has the places.
fn read_or_recover(
    source: &str,
    lexed: &str,
    first: ParseResult<Vec<ParseNode>>,
) -> ParseResult<Read> {
    let first_error = match first {
        Ok(mut nodes) => {
            colors::settle(&mut nodes, lexed);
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
                colors::settle(&mut read.nodes, source);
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
    let mut source = Cow::Borrowed(source);
    let mut defined: Vec<(String, MacroDefinition)> = Vec::new();
    let mut unknown = Vec::new();
    loop {
        match parse_literal_text(&source, has_comments, &defined) {
            Ok(nodes) => return Ok(Read { nodes, unknown }),
            Err(error) => {
                if let Some(readable) = colors::without_refused(&source, &error) {
                    source = Cow::Owned(readable);
                    continue;
                }
                if let Some(environments) = more_commands::environments(&error.message)
                    && !defined.iter().any(|(known, _)| known == r"\begin")
                {
                    defined.extend(
                        environments.map(|(name, definition)| (name.to_string(), definition)),
                    );
                    continue;
                }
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
    parse_ordered(source, parser)
}

fn parse_ordered(source: &str, mut parser: Parser<'_>) -> ParseResult<Vec<ParseNode>> {
    crate::equation_numbers::order_boxed_tags(source, &mut parser);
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
        GLYPH_WEIGHT_EM, MathStyle, MathTheme, RenderedMath, lay_out, more_commands, pieces,
        render_to_svg, svg_of,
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

    #[test]
    fn each_command_draws_as_its_long_form() {
        for (written, long) in [
            // Units.
            (
                r"\SI{3}{\metre\per\second}",
                r"{3}\,\mathrm{\mathrm{m}/\mathrm{s}}",
            ),
            (r"\SI[round]{2}{kg}", r"{2}\,\mathrm{kg}"),
            (r"\si{\newton\metre}", r"\mathrm{\mathrm{N}\mathrm{m}}"),
            (r"\unit{\kilo\pascal}", r"\mathrm{\mathrm{k}\mathrm{Pa}}"),
            (
                r"\qty{5}{\mega\hertz}",
                r"{5}\,\mathrm{\mathrm{M}\mathrm{Hz}}",
            ),
            (r"\qty{x+1}", r"\left\{x+1\right\}"),
            (r"\qty(x+1)", r"(x+1)"),
            (r"\num{42} + \ang{30}", r"{42} + {30^{\circ}}"),
            // Names in units.
            (
                r"\meter\second\kilogram\gram",
                r"\mathrm{m}\mathrm{s}\mathrm{kg}\mathrm{g}",
            ),
            (
                r"\joule\watt\kelvin\volt\ampere",
                r"\mathrm{J}\mathrm{W}\mathrm{K}\mathrm{V}\mathrm{A}",
            ),
            (
                r"2\celsius\ohm\litre\mole\radian",
                r"2{}^{\circ}\mathrm{C}\Omega\mathrm{L}\mathrm{mol}\mathrm{rad}",
            ),
            (
                r"\milli\centi\giga\micro",
                r"\mathrm{m}\mathrm{c}\mathrm{G}\mu",
            ),
            (
                r"\metre\squared + \metre\cubed",
                r"\mathrm{m}^{2} + \mathrm{m}^{3}",
            ),
            // Derivatives.
            (r"\dv{f}{x}", r"\frac{\mathrm{d}f}{\mathrm{d}x}"),
            (r"\dv{x} u", r"\frac{\mathrm{d}}{\mathrm{d}x} u"),
            (r"\dv[2]{f}{x}", r"\frac{\mathrm{d}^{2}f}{\mathrm{d}x^{2}}"),
            (r"\pdv{u}{t}", r"\frac{\partial u}{\partial t}"),
            (r"\pdv[2]{u}{y}", r"\frac{\partial^{2}u}{\partial y^{2}}"),
            (
                r"\pdv{u}{x}{y}",
                r"\frac{\partial^{2}u}{\partial x\,\partial y}",
            ),
            (
                r"\int f \dd x + \dd[3]{r}",
                r"\int f \,\mathrm{d} x + \,\mathrm{d}^{3}{r}",
            ),
            // Sizes and vectors.
            (
                r"\abs{x} + \norm{v}",
                r"\left\lvert x\right\rvert + \left\lVert v\right\rVert",
            ),
            (r"\eval{x^2}_0^1", r"\left. x^2\right\rvert_0^1"),
            (
                r"\vb{F} + \va{a} + \vu{n}",
                r"\mathbf{F} + \vec{\mathbf{a}} + \hat{\mathbf{n}}",
            ),
            (
                r"\grad p + \curl u + \laplacian u",
                r"\nabla p + \nabla\times u + \nabla^{2} u",
            ),
            (r"a\vdot b\cross c", r"a\cdot b\times c"),
            // Names of functions.
            (
                r"\sgn x + \erf y + \Tr A",
                r"\operatorname{sgn} x + \operatorname{erf} y + \operatorname{Tr} A",
            ),
            // Text and place.
            (
                r"\nicefrac{1}{2} + \sfrac{a}{b}",
                r"{}^{1}\!/_{2} + {}^{a}\!/_{b}",
            ),
            (r"a\mspace{3mu}b \hdots", r"a\mskip3mu b \ldots"),
            (r"\sum\displaylimits_i x", r"\sum_i x"),
            (r"\eqref{eq:a_1} \ref{b}", r"(\text{eq:a\_1}) \text{b}"),
            // Fonts.
            (r"\mathbbm{1} + \mathds{R}", r"\mathbb{1} + \mathbb{R}"),
            (
                r"\symbf{x} + \mathbfit{y} + \symup{z} + \mathup{w}",
                r"\mathbf{x} + \boldsymbol{y} + \mathrm{z} + \mathrm{w}",
            ),
            // No meaning on a page.
            (
                r"\class{a}{x} + \cssId{b}{y} + \style{c}{z}",
                r"{x} + {y} + {z}",
            ),
            (r"\bbox[5px]{x} \allowdisplaybreaks \break y", r"{x} y"),
            // Environments.
            (
                r"\begin{multline} a \\ b \end{multline}",
                r"\begin{gathered} a \\ b \end{gathered}",
            ),
            (
                r"\begin{eqnarray*} a &=& b \end{eqnarray*}",
                r"\begin{array}{rcl} a &=& b \end{array}",
            ),
            (
                r"\begin{flalign} a &= \begin{pmatrix} 1 \end{pmatrix} \end{flalign}",
                r"\begin{aligned} a &= \begin{pmatrix} 1 \end{pmatrix} \end{aligned}",
            ),
            (
                r"R = \begin{psmallmatrix} c & -s \\ s & c \end{psmallmatrix}^{T}",
                r"R = \left(\begin{smallmatrix} c & -s \\ s & c \end{smallmatrix}\right)^{T}",
            ),
            (
                r"\begin{bsmallmatrix*}[r] 1 \\ -2 \end{bsmallmatrix*}",
                r"\left[\begin{smallmatrix} 1 \\ -2 \end{smallmatrix}\right]",
            ),
            (
                r"\begin{Bsmallmatrix} 1 \end{Bsmallmatrix}",
                r"\left\{\begin{smallmatrix} 1 \end{smallmatrix}\right\}",
            ),
            (
                r"\begin{vsmallmatrix} a \\ b \end{vsmallmatrix}",
                r"\left\lvert\begin{smallmatrix} a \\ b \end{smallmatrix}\right\rvert",
            ),
            (
                r"\begin{Vsmallmatrix} a \\ b \end{Vsmallmatrix}",
                r"\left\lVert\begin{smallmatrix} a \\ b \end{smallmatrix}\right\rVert",
            ),
        ] {
            let formula = rendered(written);
            assert!(
                formula.unknown.is_empty(),
                "{written}: {:?}",
                formula.unknown
            );
            assert_eq!(formula.svg, drawn(long), "{written}");
        }
    }

    #[test]
    fn a_click_on_a_derivative_leads_to_its_command() {
        // What the command writes has no place of its own, and its arguments keep theirs.
        let places = crate::sign_places(r"\dv{f}{x}", MathStyle::Display).expect("drawn");
        assert!(!places.is_empty());
        for place in &places {
            assert!(place.source.end <= r"\dv{f}{x}".len(), "{place:?}");
        }
    }

    #[test]
    fn a_click_in_a_small_matrix_leads_to_its_sign() {
        let source = r"A=\begin{psmallmatrix} c & s \end{psmallmatrix}";
        let places = crate::sign_places(source, MathStyle::Inline).expect("drawn");
        for sign in ["A", "c &", "s \\end"] {
            let at = source.rfind(sign).expect("written");
            assert!(
                places.iter().any(|place| place.source == (at..at + 1)),
                "{sign}: {places:?}"
            );
        }
    }

    #[test]
    fn no_command_of_the_engine_is_in_the_table() {
        for name in NAMES {
            assert!(
                more_commands::definition(name).is_some(),
                "{name} is not in the table"
            );
            let is_known = ["", "{a}", "{a}{b}", "("].into_iter().any(|arguments| {
                !matches!(
                    ratex_parser::parse(&format!("{name}{arguments}")),
                    Err(error) if error.message == format!("Undefined control sequence: {name}")
                )
            });
            assert!(!is_known, "{name} is the engine's own");
        }
    }

    const NAMES: &[&str] = &[
        r"\require",
        r"\label",
        r"\num",
        r"\si",
        r"\unit",
        r"\SI",
        r"\numrange",
        r"\SIrange",
        r"\qtyrange",
        r"\qty",
        r"\dv",
        r"\pdv",
        r"\dd",
        r"\bbox",
        r"\cancelto",
        r"\mbox",
        r"\sgn",
        r"\sign",
        r"\sech",
        r"\csch",
        r"\arcsinh",
        r"\arccosh",
        r"\arctanh",
        r"\arccot",
        r"\Tr",
        r"\tr",
        r"\rank",
        r"\erf",
        r"\Res",
        r"\metre",
        r"\meter",
        r"\second",
        r"\kilogram",
        r"\gram",
        r"\newton",
        r"\pascal",
        r"\joule",
        r"\watt",
        r"\kelvin",
        r"\celsius",
        r"\hertz",
        r"\volt",
        r"\ampere",
        r"\ohm",
        r"\litre",
        r"\mole",
        r"\radian",
        r"\milli",
        r"\centi",
        r"\kilo",
        r"\mega",
        r"\giga",
        r"\micro",
        r"\per",
        r"\squared",
        r"\cubed",
        r"\ang",
        r"\abs",
        r"\norm",
        r"\eval",
        r"\vb",
        r"\va",
        r"\vu",
        r"\grad",
        r"\curl",
        r"\laplacian",
        r"\vdot",
        r"\cross",
        r"\nicefrac",
        r"\sfrac",
        r"\mspace",
        r"\hdots",
        r"\eqref",
        r"\ref",
        r"\mathbbm",
        r"\mathds",
        r"\symbf",
        r"\mathbfit",
        r"\symup",
        r"\mathup",
        r"\class",
        r"\cssId",
        r"\style",
        r"\allowdisplaybreaks",
        r"\displaylimits",
        r"\break",
    ];

    /// The formulas that are not drawn as the same formula written out.
    fn drawn_otherwise(formulas: &[(&str, &str)]) -> Vec<String> {
        formulas
            .iter()
            .filter(|(written, long)| {
                let long = drawn(long);
                render_to_svg(written, MathStyle::Display, &MathTheme::default())
                    .map_or(true, |rendered| rendered.svg != long)
            })
            .map(|(written, _)| written.to_string())
            .collect()
    }

    #[test]
    fn the_power_of_ten_of_a_number_is_drawn() {
        let formulas = [
            (r"\num{1.5e-3}", r"1.5\times 10^{-3}"),
            (r"\num{-1.5E+3}", r"-1.5\times 10^{3}"),
            (r"\num{1e6}", r"1\times 10^{6}"),
            (r"\num{1,2e-3}", r"1{,}2\times 10^{-3}"),
            (r"\num 5", "5"),
            (r"\num{e5}", r"10^{5}"),
            (r"\num{1.2(3)e-4}", r"1.2(3)\times 10^{-4}"),
            (r"\num{1,23(12)E5}", r"1{,}23(12)\times 10^{5}"),
            (r"\num{1.2(x)e-4}", r"{1.2(x)e-4}"),
            (r"\num{3e8}", r"3\times 10^{8}"),
            (r"\num{12 345}", r"12\,345"),
            (r"\num{12 345 678}", r"12\,345\,678"),
            (r"\num{ 12 345 e3 }", r"12\,345\times 10^{3}"),
            (r"\num{10 +- 0.5}", r"10\pm 0.5"),
            (r"\num{10 \pm 0.5}", r"10\pm 0.5"),
            (r"\num{a + b}", r"{a + b}"),
            (r"\num{1.5e}", r"{1.5e}"),
        ];
        assert_eq!(drawn_otherwise(&formulas), Vec::<String>::new());
    }

    #[test]
    fn the_power_of_ten_of_a_quantity_is_drawn() {
        let formulas = [
            (r"\SI{3e8}{m/s}", r"\SI{3\times 10^{8}}{m/s}"),
            (r"\qty{3e8}{m/s}", r"\qty{3\times 10^{8}}{m/s}"),
            (r"\qty{1.5e-3}{kg}", r"\qty{1.5\times 10^{-3}}{kg}"),
            (r"\SI{10 +- 0.5}{mm}", r"\SI{10\pm 0.5}{mm}"),
        ];
        assert_eq!(drawn_otherwise(&formulas), Vec::<String>::new());
    }

    #[test]
    fn a_starred_command_keeps_its_sign() {
        let pairs = [
            (r"m\vb*{a}", r"m\vb{a}"),
            (r"m\va*{a}", r"m\va{a}"),
            (r"\vu*{n}", r"\vu{n}"),
            (r"\abs*{x-y}", r"\abs{x-y}"),
            (r"\norm*{x-y}", r"\norm{x-y}"),
            (r"\norm*{x}", r"\norm{x}"),
            (r"\eval*{x^2}_0^1", r"\eval{x^2}_0^1"),
            (r"\vb a*b", r"\mathbf{a} * b"),
            (r"\vb{a} * b", r"\mathbf{a} * b"),
            (r"\vb* a*b", r"\mathbf{a} * b"),
            (r"\abs x", r"\left\lvert x\right\rvert"),
            (
                r"\abs*{\vb*{x}+\num{3e2}}",
                r"\left\lvert \mathbf{x}+{3\times 10^{2}}\right\rvert",
            ),
            (r"\vb{*}", r"\mathbf{*}"),
        ];
        assert_eq!(drawn_otherwise(&pairs), Vec::<String>::new());
    }

    #[test]
    fn a_square_unit_is_a_power() {
        let formulas = [
            (r"\si{\square\mathrm{m}}", r"\mathrm{\mathrm{m}^{2}}"),
            (r"\si{\cubic\text{cm}}", r"\mathrm{\text{cm}^{3}}"),
            (r"\si{\square{\metre}}", r"\mathrm{{\metre}^{2}}"),
            (r"\si{\square}", r"\mathrm{\Box}"),
            (r"\si{\square\per\metre}", r"\mathrm{\Box/\metre}"),
            (
                r"\SI{1e-3}{\kilo\gram\per\square\metre}",
                r"{1\times 10^{-3}}\,\mathrm{\kilo\gram/\metre^{2}}",
            ),
            (r"\si{\square\metre}", r"\si{\metre\squared}"),
            (r"\si{\cubic\metre}", r"\si{\metre\cubed}"),
            (r"\si{\square\centi\metre}", r"\si{\centi\metre\squared}"),
            (r"\SI{4}{\square\metre}", r"\SI{4}{\metre\squared}"),
            (r"\qty{2}{\cubic\metre}", r"\qty{2}{\metre\cubed}"),
            (r"\si{kg.m^2}", r"\mathrm{kg.m^2}"),
            (r"\si{\metre\squared}", r"\mathrm{\mathrm{m}^{2}}"),
            (
                r"\square + \si{\square\metre}",
                r"\square + \si{\metre\squared}",
            ),
        ];
        assert_eq!(drawn_otherwise(&formulas), Vec::<String>::new());
        // Outside a unit, `\square` stays the box symbol of the engine.
        assert_eq!(drawn(r"\square"), drawn(r"\Box"));
    }

    #[test]
    fn a_range_keeps_its_two_numbers_apart() {
        for (written, long) in [
            (r"\numrange{1}{5}", r"{1}\text{ to }{5}"),
            (
                r"\SIrange{10}{20}{\celsius}",
                r"{10}\text{ to }{20}\,\mathrm{\celsius}",
            ),
            (
                r"\qtyrange{1e-3}{5e-3}{\square\metre}",
                r"{1\times 10^{-3}}\text{ to }{5\times 10^{-3}}\,\mathrm{\metre^{2}}",
            ),
        ] {
            let formula = rendered(written);
            assert!(formula.unknown.is_empty(), "{written}");
            assert_eq!(formula.svg, drawn(long), "{written}");
        }
    }

    #[test]
    fn a_click_on_a_rewritten_sign_leads_to_its_original() {
        for (source, token) in [
            (r"\num{3e2}", "e"),
            (r"\numrange{1e3}{4e5}", "}{"),
            (r"\qtyrange{1}{5}{\cubic\metre}", r"\metre"),
            (r"\SI{3+-1}{m}", "+-"),
            (r"\si{\square m}", r"\square"),
            (r"\qtyrange{1}{5}{\cubic\metre}", r"\cubic"),
            (r"\abs*{\vb*{x}+\num{3e2}}", "x"),
            (r"\SI{1e-3}{\kilo\gram\per\square\metre}", r"\metre"),
        ] {
            let places = crate::sign_places(source, MathStyle::Display).expect("drawn");
            let place = places
                .iter()
                .find(|place| &source[place.source.clone()] == token)
                .unwrap_or_else(|| panic!("{token} in {source}: {places:?}"));
            let x = place.left_em + (place.right_em - place.left_em) * 0.25;
            let y = (place.top_em + place.bottom_em) * 0.5;
            assert_eq!(
                crate::source_position(source, MathStyle::Display, x, y),
                Some(place.source.start),
                "{source}"
            );
        }
    }

    #[test]
    fn options_and_spaces_do_not_hide_the_unit() {
        let pairs = [
            (r"\qty[per-mode=symbol]{3e5}{\metre}", r"\SI{3e5}{\metre}"),
            (r"\qty{3e5} {\metre}", r"\SI{3e5}{\metre}"),
            (r"\qty[1,2)", r"[1,2)"),
            (r"\qty(1,2]", r"(1,2]"),
            (r"\qty[x=y]", r"[x=y]"),
            (r"\qty[{x+y}^2]", r"[{x+y}^2]"),
            (r"\qty[x+y]", r"[x+y]"),
            (r"\qty[x+y]{a}", r"[x+y]{a}"),
            (r"\SI[per-mode=symbol]{3}{\metre}", r"\SI{3}{\metre}"),
            (r"\num[round-precision=2]{1.23}", r"1.23"),
            (
                r"\numrange[round-precision=2]{1.23}{2.34}",
                r"{1.23}\text{ to }{2.34}",
            ),
        ];
        assert_eq!(drawn_otherwise(&pairs), Vec::<String>::new());
    }

    #[test]
    fn an_unfinished_command_does_not_disappear() {
        for command in [
            r"\qty",
            r"\num",
            r"\vb",
            r"\vb*",
            r"\abs*",
            r"\numrange{1}",
            r"\SI{2}",
        ] {
            let source = format!("x + {command}");
            assert!(
                render_to_svg(&source, MathStyle::Display, &MathTheme::default()).is_err(),
                "{source}"
            );
        }
    }
}
