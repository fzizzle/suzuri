//! Commands that notes use and RaTeX does not know on its own, mostly those of the packages
//! `siunitx` and `physics`.
//!
//! Each is defined only when a formula asks for it, so a formula's own
//! `\newcommand` always comes first.
//!
//! A command that is written with a number of arguments of its own, or with one in brackets, is a
//! function that builds what stands for it from the tokens of the parser. Their type is in a crate
//! that this one does not depend on, so each is a copy of the token that comes next. It is placed
//! at the very start of the source, which no sign is taken to be written at (see `sign_places`).

use ratex_parser::macro_expander::{ConsumedArg, MacroDefinition};

/// The parser's words for an environment that it does not have.
const UNKNOWN_ENVIRONMENT: &str = "No such environment: ";

/// A command's definition for the parser, if this crate knows it. `name` begins
/// with `\`.
pub(crate) fn definition(name: &str) -> Option<MacroDefinition> {
    let word = name.strip_prefix('\\')?;
    let function = match word {
        // Their first argument means nothing on a page, and `class` and the like keep the second.
        "require" | "label" | "class" | "cssId" | "style" => {
            Some(MacroDefinition::Function(|expander| {
                expander.consume_arg(None)?;
                Ok(Vec::new())
            }))
        }
        "num" => Some(quantity::<true, false>()),
        "si" | "unit" => Some(quantity::<false, true>()),
        "SI" => Some(quantity::<true, true>()),
        "numrange" => Some(range::<false>()),
        "SIrange" | "qtyrange" => Some(range::<true>()),
        "qty" => Some(amount()),
        "dv" => Some(derivative::<false>()),
        "pdv" => Some(derivative::<true>()),
        "dd" => Some(differential()),
        "abs" => Some(starred::<STARRED_ABS>()),
        "norm" => Some(starred::<STARRED_NORM>()),
        "eval" => Some(starred::<STARRED_EVAL>()),
        "vb" => Some(starred::<STARRED_VB>()),
        "va" => Some(starred::<STARRED_VA>()),
        "vu" => Some(starred::<STARRED_VU>()),
        "bbox" => Some(MacroDefinition::Function(|expander| {
            if expander.future().text == "[" {
                expander.pop_token();
                expander.consume_arg(Some(&["]"]))?;
            }
            Ok(Vec::new())
        })),
        _ => None,
    };
    function.or_else(|| text(word).map(|text| MacroDefinition::Text(text.to_string())))
}

/// What a command stands for that takes its arguments as TeX does.
fn text(word: &str) -> Option<&'static str> {
    Some(match word {
        "cancelto" => r"{\htmlStyle{cancelto}{\cancel{#2}}^{#1}}",
        "mbox" => r"\text",
        // Names of functions.
        "sgn" => r"\operatorname{sgn}",
        "sign" => r"\operatorname{sign}",
        "sech" => r"\operatorname{sech}",
        "csch" => r"\operatorname{csch}",
        "arcsinh" => r"\operatorname{arcsinh}",
        "arccosh" => r"\operatorname{arccosh}",
        "arctanh" => r"\operatorname{arctanh}",
        "arccot" => r"\operatorname{arccot}",
        "Tr" => r"\operatorname{Tr}",
        "tr" => r"\operatorname{tr}",
        "rank" => r"\operatorname{rank}",
        "erf" => r"\operatorname{erf}",
        "Res" => r"\operatorname{Res}",
        // Names in units.
        "metre" | "meter" => r"\mathrm{m}",
        "second" => r"\mathrm{s}",
        "kilogram" => r"\mathrm{kg}",
        "gram" => r"\mathrm{g}",
        "newton" => r"\mathrm{N}",
        "pascal" => r"\mathrm{Pa}",
        "joule" => r"\mathrm{J}",
        "watt" => r"\mathrm{W}",
        "kelvin" => r"\mathrm{K}",
        "celsius" => r"{}^{\circ}\mathrm{C}",
        "hertz" => r"\mathrm{Hz}",
        "volt" => r"\mathrm{V}",
        "ampere" => r"\mathrm{A}",
        "ohm" => r"\Omega",
        "litre" => r"\mathrm{L}",
        "mole" => r"\mathrm{mol}",
        "radian" => r"\mathrm{rad}",
        "milli" => r"\mathrm{m}",
        "centi" => r"\mathrm{c}",
        "kilo" => r"\mathrm{k}",
        "mega" => r"\mathrm{M}",
        "giga" => r"\mathrm{G}",
        "micro" => r"\mu",
        "per" => "/",
        "squared" => "^{2}",
        "cubed" => "^{3}",
        "ang" => r"{#1^{\circ}}",
        // Sizes and vectors.
        "grad" => r"\nabla",
        "curl" => r"\nabla\times",
        "laplacian" => r"\nabla^{2}",
        "vdot" => r"\cdot",
        "cross" => r"\times",
        // Text and place.
        "nicefrac" | "sfrac" => r"{}^{#1}\!/_{#2}",
        "mspace" => r"\mskip#1",
        "hdots" => r"\ldots",
        "eqref" => r"(\text{#1})",
        "ref" => r"\text{#1}",
        // Fonts.
        "mathbbm" | "mathds" => r"\mathbb",
        "symbf" => r"\mathbf",
        "mathbfit" => r"\boldsymbol",
        "symup" | "mathup" => r"\mathrm",
        // What has no meaning on a page.
        "allowdisplaybreaks" | "displaylimits" | "break" => "",
        _ => return None,
    })
}

/// A piece of a rewritten `siunitx` argument: either a token taken from the
/// original argument (keeping its source place) or a synthesized token.
enum Piece {
    Original(usize),
    Word(&'static str),
    /// The word is drawn in place of these tokens, from first through last.
    Replacement(&'static str, usize, usize),
}

/// Reads a `siunitx` number such as `1.5e-3`, `-1.5E+3`, `12 345` or `10 +- 0.5`.
/// Returns `None` if anything else is in it, so the caller leaves it as written.
fn read_number(texts: &[&str]) -> Option<Vec<Piece>> {
    let mut index = 0;
    let mut pieces = Vec::new();
    read_number_part(texts, &mut index, &mut pieces)?;
    skip_spaces(texts, &mut index);
    if index == texts.len() {
        return Some(pieces);
    }
    if texts.get(index) == Some(&"+") && texts.get(index + 1) == Some(&"-") {
        pieces.push(Piece::Replacement(r"\pm", index, index + 1));
        index += 2;
    } else if texts.get(index) == Some(&r"\pm") {
        pieces.push(Piece::Original(index));
        index += 1;
    } else {
        return None;
    }
    read_number_part(texts, &mut index, &mut pieces)?;
    skip_spaces(texts, &mut index);
    (index == texts.len()).then_some(pieces)
}

fn read_number_part(texts: &[&str], index: &mut usize, pieces: &mut Vec<Piece>) -> Option<()> {
    skip_spaces(texts, index);
    if texts.get(*index) == Some(&"+") && texts.get(*index + 1) == Some(&"-") {
        pieces.push(Piece::Replacement(r"\pm", *index, *index + 1));
        *index += 2;
    } else if matches!(texts.get(*index), Some(&"+" | &"-")) {
        pieces.push(Piece::Original(*index));
        *index += 1;
    }

    let mut has_digits = false;
    let mut has_decimal = false;
    while let Some(&text) = texts.get(*index) {
        if is_digits(text) {
            pieces.push(Piece::Original(*index));
            has_digits = true;
            *index += 1;
        } else if matches!(text, "." | ",") {
            if has_decimal {
                return None;
            }
            // A decimal comma has no space after it.
            if text == "," {
                pieces.extend([Piece::Word("{"), Piece::Original(*index), Piece::Word("}")]);
            } else {
                pieces.push(Piece::Original(*index));
            }
            has_decimal = true;
            *index += 1;
        } else if text == " " {
            if *index > 0
                && is_digits(texts[*index - 1])
                && texts.get(*index + 1).is_some_and(|text| is_digits(text))
            {
                pieces.push(Piece::Word(r"\,"));
            }
            *index += 1;
        } else {
            break;
        }
    }
    if has_decimal && !has_digits {
        return None;
    }

    // Digits in parentheses give the uncertainty in the last places.
    if has_digits && texts.get(*index) == Some(&"(") {
        let start = *index;
        *index += 1;
        while texts.get(*index).is_some_and(|text| is_digits(text)) {
            *index += 1;
        }
        if *index == start + 1 || texts.get(*index) != Some(&")") {
            return None;
        }
        pieces.extend((start..=*index).map(Piece::Original));
        *index += 1;
        skip_spaces(texts, index);
    }

    if matches!(texts.get(*index), Some(&"e" | &"E")) {
        let power = *index;
        *index += 1;
        let exponent_sign = match texts.get(*index) {
            Some(&"+") => {
                *index += 1;
                None
            }
            Some(&"-") => {
                let sign = *index;
                *index += 1;
                Some(sign)
            }
            _ => None,
        };
        let exponent_start = *index;
        while texts.get(*index).is_some_and(|text| is_digits(text)) {
            *index += 1;
        }
        if *index == exponent_start {
            return None;
        }
        if has_digits {
            pieces.push(Piece::Replacement(r"\times", power, power));
        }
        pieces.extend([
            Piece::Replacement("1", power, power),
            Piece::Replacement("0", power, power),
            Piece::Word("^"),
            Piece::Word("{"),
        ]);
        if let Some(sign) = exponent_sign {
            pieces.push(Piece::Original(sign));
        }
        for digit in exponent_start..*index {
            pieces.push(Piece::Original(digit));
        }
        pieces.push(Piece::Word("}"));
    } else if !has_digits {
        return None;
    }

    Some(())
}

/// Rewrites prefix `\square` and `\cubic` inside a unit argument to `^{2}` and
/// `^{3}` after the next unit, keeping any SI prefix macro with its unit.
fn read_unit(texts: &[&str]) -> Vec<Piece> {
    let mut pieces = Vec::with_capacity(texts.len());
    let mut index = 0;
    while index < texts.len() {
        let power = match texts[index] {
            r"\square" => "2",
            r"\cubic" => "3",
            _ => {
                pieces.push(Piece::Original(index));
                index += 1;
                continue;
            }
        };
        let mut next = index + 1;
        skip_spaces(texts, &mut next);
        let prefix = texts
            .get(next)
            .is_some_and(|text| is_unit_prefix(text))
            .then(|| {
                let at = next;
                next += 1;
                skip_spaces(texts, &mut next);
                at
            });
        let Some(unit_end) = unit_atom_end(texts, next) else {
            pieces.push(Piece::Original(index));
            index += 1;
            continue;
        };
        if let Some(prefix) = prefix {
            pieces.push(Piece::Original(prefix));
        }
        for token in next..unit_end {
            pieces.push(Piece::Original(token));
        }
        pieces.extend([
            Piece::Word("^"),
            Piece::Word("{"),
            Piece::Replacement(power, index, index),
            Piece::Word("}"),
        ]);
        index = unit_end;
    }
    pieces
}

fn is_unit_prefix(text: &str) -> bool {
    matches!(
        text,
        r"\milli" | r"\centi" | r"\kilo" | r"\mega" | r"\giga" | r"\micro"
    )
}

/// End index (exclusive) of one unit after `\square` or `\cubic`.
fn unit_atom_end(texts: &[&str], start: usize) -> Option<usize> {
    let &first = texts.get(start)?;
    // A font command belongs with the group it sets.
    let mut group = start;
    if matches!(
        first,
        r"\mathrm" | r"\text" | r"\textrm" | r"\mathbf" | r"\mathsf" | r"\mathit"
    ) {
        group += 1;
        skip_spaces(texts, &mut group);
        if texts.get(group) != Some(&"{") {
            return None;
        }
    }
    if texts[group] == "{" {
        let mut depth = 0usize;
        for (offset, &text) in texts[group..].iter().enumerate() {
            if text == "{" {
                depth += 1;
            } else if text == "}" {
                depth -= 1;
                if depth == 0 {
                    return Some(group + offset + 1);
                }
            }
        }
        return None;
    }
    if first.starts_with('\\') {
        if matches!(
            first,
            r"\per" | r"\square" | r"\cubic" | r"\squared" | r"\cubed"
        ) {
            return None;
        }
        return Some(start + 1);
    }
    if !first.is_empty() && first.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        let mut end = start + 1;
        while texts.get(end).is_some_and(|text| {
            !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_alphabetic())
        }) {
            end += 1;
        }
        return Some(end);
    }
    None
}

fn skip_spaces(texts: &[&str], index: &mut usize) {
    while texts.get(*index) == Some(&" ") {
        *index += 1;
    }
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Put an argument in reading order. Give a replacement the place of the
/// original sign so a click on the new ink leads back to it.
fn rewritten(mut argument: ConsumedArg, unit: bool) -> ConsumedArg {
    let tokens = &mut argument.tokens;
    tokens.reverse();
    let texts = tokens
        .iter()
        .map(|token| token.text.as_str())
        .collect::<Vec<_>>();
    let pieces = if unit {
        Some(read_unit(&texts))
    } else {
        read_number(&texts)
    };
    if let Some(pieces) = pieces {
        *tokens = pieces
            .into_iter()
            .map(|piece| match piece {
                Piece::Original(index) => tokens[index].clone(),
                Piece::Word(text) => {
                    let mut word = argument.start.clone();
                    word.text = text.to_string();
                    word.loc.start = 0;
                    word.loc.end = 0;
                    word
                }
                Piece::Replacement(text, first, last) => {
                    let mut word = tokens[first].clone();
                    word.text = text.to_string();
                    word.loc.end = tokens[last].loc.end;
                    word
                }
            })
            .collect();
    }
    argument
}

/// `\num{…}`, `\si{…}` and `\SI{…}{…}`: a number, a unit in upright letters, or both with a thin
/// space between them. Options in brackets are left out.
fn quantity<const NUMBER: bool, const UNIT: bool>() -> MacroDefinition {
    MacroDefinition::Function(|expander| {
        if expander.future().text == "[" {
            expander.pop_token();
            expander.consume_arg(Some(&["]"]))?;
        }
        let number = if NUMBER {
            Some(expander.consume_arg(None)?)
        } else {
            None
        };
        let unit = if UNIT {
            Some(expander.consume_arg(None)?)
        } else {
            None
        };
        let mut token = expander.future().clone();
        token.loc.start = 0;
        token.loc.end = 0;
        let word = |text: &str| {
            let mut word = token.clone();
            word.text = text.to_string();
            word
        };
        // In the order of the page, and turned round at the end, as the parser takes them.
        let mut written = Vec::new();
        if let Some(number) = number {
            written.push(word("{"));
            written.extend(rewritten(number, false).tokens);
            written.push(word("}"));
        }
        if let Some(unit) = unit {
            if NUMBER {
                written.push(word(r"\,"));
            }
            written.extend([word(r"\mathrm"), word("{")]);
            written.extend(rewritten(unit, true).tokens);
            written.push(word("}"));
        }
        written.reverse();
        Ok(written)
    })
}

/// `\numrange{1}{5}`, `\SIrange{10}{20}{\celsius}` and `\qtyrange{10}{20}{\celsius}`:
/// two numbers joined by "to", with an optional upright unit at the end.
fn range<const UNIT: bool>() -> MacroDefinition {
    MacroDefinition::Function(|expander| {
        if expander.future().text == "[" {
            expander.pop_token();
            expander.consume_arg(Some(&["]"]))?;
        }
        let first = expander.consume_arg(None)?;
        let second = expander.consume_arg(None)?;
        let unit = if UNIT {
            Some(expander.consume_arg(None)?)
        } else {
            None
        };
        let mut token = expander.future().clone();
        token.loc.start = 0;
        token.loc.end = 0;
        let word = |text: &str| {
            let mut word = token.clone();
            word.text = text.to_string();
            word
        };
        let mut written = Vec::new();
        // A click on "to" goes between the two numbers.
        let mut between = token.clone();
        between.loc.start = if first.end.text == "}" {
            first.end.loc.start
        } else {
            first.end.loc.end
        };
        between.loc.end = if second.start.text == "{" {
            second.start.loc.end
        } else {
            second.start.loc.start
        };
        for (index, number) in [first, second].into_iter().enumerate() {
            if index == 1 {
                written.extend([
                    word(r"\text"),
                    word("{"),
                    word(" "),
                    between.range(&between, "t"),
                    between.range(&between, "o"),
                    word(" "),
                    word("}"),
                ]);
            }
            written.push(word("{"));
            written.extend(rewritten(number, false).tokens);
            written.push(word("}"));
        }
        if let Some(unit) = unit {
            written.extend([word(r"\,"), word(r"\mathrm"), word("{")]);
            written.extend(rewritten(unit, true).tokens);
            written.push(word("}"));
        }
        written.reverse();
        Ok(written)
    })
}

/// `\qty{2}{\metre}` is a number with its unit, and `\qty{x}` alone puts braces around it, as
/// `\qty(x)` leaves the brackets as they are written.
fn amount() -> MacroDefinition {
    MacroDefinition::Function(|expander| {
        if expander.future().text == "[" {
            // In physics notation the brackets themselves are on the page.
            // Only take them as options in front of a quantity.
            let mut bracket = vec![expander.pop_token()];
            let mut depth = 0;
            let mut has_key = false;
            let is_option = loop {
                match expander.future().text.as_str() {
                    "EOF" => break false,
                    "}" if depth == 0 => break false,
                    "=" if depth == 0 => has_key = true,
                    "]" if depth == 0 => {
                        bracket.push(expander.pop_token());
                        expander.consume_spaces();
                        break has_key && expander.future().text == "{";
                    }
                    text if !has_key
                        && !text.bytes().all(|byte| {
                            byte.is_ascii_alphabetic() || matches!(byte, b'-' | b' ')
                        }) =>
                    {
                        break false;
                    }
                    "{" => depth += 1,
                    "}" => depth -= 1,
                    _ => {}
                }
                bracket.push(expander.pop_token());
            };
            if !is_option {
                bracket.reverse();
                return Ok(bracket);
            }
        }
        if !matches!(expander.future().text.as_str(), "{" | "}" | "EOF") {
            return Ok(Vec::new());
        }
        let first = expander.consume_arg(None)?;
        expander.consume_spaces();
        let unit = if expander.future().text == "{" {
            Some(expander.consume_arg(None)?)
        } else {
            None
        };
        let mut token = expander.future().clone();
        token.loc.start = 0;
        token.loc.end = 0;
        let word = |text: &str| {
            let mut word = token.clone();
            word.text = text.to_string();
            word
        };
        let mut written = Vec::new();
        match unit {
            Some(unit) => {
                written.push(word("{"));
                written.extend(rewritten(first, false).tokens);
                written.extend([word("}"), word(r"\,"), word(r"\mathrm"), word("{")]);
                written.extend(rewritten(unit, true).tokens);
                written.push(word("}"));
            }
            None => {
                written.extend([word(r"\left"), word(r"\{")]);
                written.extend(first.tokens.into_iter().rev());
                written.extend([word(r"\right"), word(r"\}")]);
            }
        }
        written.reverse();
        Ok(written)
    })
}

const STARRED_ABS: u8 = 0;
const STARRED_NORM: u8 = 1;
const STARRED_EVAL: u8 = 2;
const STARRED_VB: u8 = 3;
const STARRED_VA: u8 = 4;
const STARRED_VU: u8 = 5;

/// A one-argument command that may carry a `*` before its argument (as `\vb*{a}` or `\norm*{x}`),
/// while keeping a `*` written inside braces (as `\vb{*}`).
fn starred<const KIND: u8>() -> MacroDefinition {
    MacroDefinition::Function(|expander| {
        if expander.future().text == "*" {
            expander.pop_token();
        }
        let argument = expander.consume_arg(None)?.tokens;
        let (before, after): (&[&str], &[&str]) = match KIND {
            STARRED_ABS => (&[r"\left", r"\lvert"], &[r"\right", r"\rvert"]),
            STARRED_NORM => (&[r"\left", r"\lVert"], &[r"\right", r"\rVert"]),
            STARRED_EVAL => (&[r"\left", "."], &[r"\right", r"\rvert"]),
            STARRED_VB => (&[r"\mathbf", "{"], &["}"]),
            STARRED_VA => (&[r"\vec", "{", r"\mathbf", "{"], &["}", "}"]),
            STARRED_VU => (&[r"\hat", "{", r"\mathbf", "{"], &["}", "}"]),
            _ => (&[], &[]),
        };
        let mut token = expander.future().clone();
        token.loc.start = 0;
        token.loc.end = 0;
        let word = |text: &str| {
            let mut word = token.clone();
            word.text = text.to_string();
            word
        };
        let mut written = Vec::with_capacity(before.len() + argument.len() + after.len());
        written.extend(before.iter().map(|text| word(text)));
        written.extend(argument.into_iter().rev());
        written.extend(after.iter().map(|text| word(text)));
        written.reverse();
        Ok(written)
    })
}

/// `\dv{f}{x}`, `\dv{x}` and `\dv[2]{f}{x}`, and the same with ∂ for `\pdv`, which also takes a
/// second letter to derive by.
fn derivative<const PARTIAL: bool>() -> MacroDefinition {
    MacroDefinition::Function(|expander| {
        if expander.future().text == "*" {
            expander.pop_token();
        }
        let order = if expander.future().text == "[" {
            expander.pop_token();
            Some(expander.consume_arg(Some(&["]"]))?.tokens)
        } else {
            None
        };
        let mut arguments = vec![expander.consume_arg(None)?.tokens];
        let most = if PARTIAL { 3 } else { 2 };
        while arguments.len() < most && expander.future().text == "{" {
            arguments.push(expander.consume_arg(None)?.tokens);
        }
        let mut token = expander.future().clone();
        token.loc.start = 0;
        token.loc.end = 0;
        let word = |text: &str| {
            let mut word = token.clone();
            word.text = text.to_string();
            word
        };

        // The one that is derived, and what it is derived by.
        let derived = (arguments.len() > 1).then(|| arguments.remove(0));
        let mixed = arguments.len() > 1;
        let sign = || {
            if PARTIAL {
                vec![word(r"\partial")]
            } else {
                vec![word(r"\mathrm"), word("{"), word("d"), word("}")]
            }
        };
        let raised = |written: &mut Vec<_>| {
            let power = match &order {
                Some(order) => order.iter().rev().cloned().collect::<Vec<_>>(),
                None if mixed => vec![word("2")],
                None => return,
            };
            written.extend([word("^"), word("{")]);
            written.extend(power);
            written.push(word("}"));
        };

        let mut written = vec![word(r"\frac"), word("{")];
        written.extend(sign());
        // The mixed one has its power above only.
        raised(&mut written);
        if let Some(derived) = derived {
            written.extend(derived.into_iter().rev());
        }
        written.extend([word("}"), word("{")]);
        let count = arguments.len();
        for (index, by) in arguments.into_iter().enumerate() {
            written.extend(sign());
            written.push(word("{"));
            written.extend(by.into_iter().rev());
            written.push(word("}"));
            if !mixed {
                raised(&mut written);
            } else if index + 1 < count {
                written.push(word(r"\,"));
            }
        }
        written.push(word("}"));
        written.reverse();
        Ok(written)
    })
}

/// `\dd`, an upright d with a thin space before it, and with `[3]` its power.
fn differential() -> MacroDefinition {
    MacroDefinition::Function(|expander| {
        let order = if expander.future().text == "[" {
            expander.pop_token();
            Some(expander.consume_arg(Some(&["]"]))?.tokens)
        } else {
            None
        };
        let mut token = expander.future().clone();
        token.loc.start = 0;
        token.loc.end = 0;
        let word = |text: &str| {
            let mut word = token.clone();
            word.text = text.to_string();
            word
        };
        let mut written = vec![
            word(r"\,"),
            word(r"\mathrm"),
            word("{"),
            word("d"),
            word("}"),
        ];
        if let Some(order) = order {
            written.extend([word("^"), word("{")]);
            written.extend(order.into_iter().rev());
            written.push(word("}"));
        }
        written.reverse();
        Ok(written)
    })
}

/// What stands in for `\begin` and `\end` where the parser does not have an environment that this
/// one can draw in another's place. `None` for every other message.
pub(crate) fn environments(message: &str) -> Option<[(&'static str, MacroDefinition); 2]> {
    let name = message.strip_prefix(UNKNOWN_ENVIRONMENT)?;
    stand_in(name)?;
    Some([
        (r"\begin", environment::<true>()),
        (r"\end", environment::<false>()),
    ])
}

/// The environment that is drawn in place of another.
struct StandIn {
    name: &'static str,
    /// The columns it is told of.
    columns: &'static str,
    /// The brackets that stand around it.
    brackets: Option<[&'static str; 2]>,
}

fn stand_in(name: &str) -> Option<StandIn> {
    let (name, columns, brackets) = match name.strip_suffix('*').unwrap_or(name) {
        "multline" => ("gathered", "", None),
        "eqnarray" => ("array", "rcl", None),
        "flalign" => ("aligned", "", None),
        // The small matrices of `mathtools`, for a line of text.
        "smallmatrix" => ("smallmatrix", "", None),
        "psmallmatrix" => ("smallmatrix", "", Some(["(", ")"])),
        "bsmallmatrix" => ("smallmatrix", "", Some(["[", "]"])),
        "Bsmallmatrix" => ("smallmatrix", "", Some([r"\{", r"\}"])),
        "vsmallmatrix" => ("smallmatrix", "", Some([r"\lvert", r"\rvert"])),
        "Vsmallmatrix" => ("smallmatrix", "", Some([r"\lVert", r"\rVert"])),
        _ => return None,
    };
    Some(StandIn {
        name,
        columns,
        brackets,
    })
}

fn environment<const BEGIN: bool>() -> MacroDefinition {
    MacroDefinition::Function(|expander| {
        let name = expander.consume_arg(None)?.tokens;
        let written_name = name
            .iter()
            .rev()
            .map(|token| token.text.as_str())
            .collect::<String>();
        let stand_in = stand_in(&written_name);
        // Where the starred matrices say how their columns stand, which this one has no way for.
        if BEGIN
            && stand_in.as_ref().is_some_and(|it| it.name == "smallmatrix")
            && written_name.ends_with('*')
            && expander.future().text == "["
        {
            expander.pop_token();
            expander.consume_arg(Some(&["]"]))?;
        }
        let mut token = expander.future().clone();
        token.loc.start = 0;
        token.loc.end = 0;
        let word = |text: &str| {
            let mut word = token.clone();
            word.text = text.to_string();
            word
        };
        let mut command = word(if BEGIN { r"\begin" } else { r"\end" });
        // The parser's own, which else would come here again without end.
        command.noexpand = true;
        command.treat_as_relax = false;
        let mut written = vec![command, word("{")];
        // The parser reads a name letter by letter.
        let letters = |written: &mut Vec<_>, text: &str| {
            for letter in text.chars() {
                written.push(word(letter.encode_utf8(&mut [0; 4])));
            }
        };
        match stand_in {
            Some(stand_in) => {
                letters(&mut written, stand_in.name);
                written.push(word("}"));
                if BEGIN && !stand_in.columns.is_empty() {
                    written.push(word("{"));
                    letters(&mut written, stand_in.columns);
                    written.push(word("}"));
                }
                if let Some([left, right]) = stand_in.brackets {
                    if BEGIN {
                        written.splice(0..0, [word(r"\left"), word(left)]);
                    } else {
                        written.extend([word(r"\right"), word(right)]);
                    }
                }
            }
            None => {
                written.extend(name.into_iter().rev());
                written.push(word("}"));
            }
        }
        written.reverse();
        Ok(written)
    })
}
