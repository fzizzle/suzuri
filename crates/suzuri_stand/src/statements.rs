//! Reads what a formula says: its statements, the sides of each, and the signs in them.

#[cfg(test)]
mod tests;

use crate::needs::{group, is_boxed, unboxed};

/// Blocks of rows. In any other, a new line belongs to a matrix or a case.
const ROWS: [&str; 9] = [
    "aligned",
    "align",
    "alignedat",
    "alignat",
    "gathered",
    "gather",
    "split",
    "equation",
    "eqnarray",
];
/// Between two statements of one row.
const APART: [&str; 8] = [
    r"\Rightarrow",
    r"\Longrightarrow",
    r"\Leftrightarrow",
    r"\Longleftrightarrow",
    r"\implies",
    r"\iff",
    r"\qquad",
    r"\quad",
];
const OPENS: [&str; 6] = [
    r"\{", r"\langle", r"\lbrace", r"\lfloor", r"\lceil", r"\lVert",
];
const CLOSES: [&str; 6] = [
    r"\}", r"\rangle", r"\rbrace", r"\rfloor", r"\rceil", r"\rVert",
];
const SPACES: [&str; 5] = [r"\,", r"\;", r"\:", r"\!", r"\ "];
/// Commands that only say how large a bracket is.
const SIZES: [&str; 14] = [
    "left", "right", "big", "Big", "bigg", "Bigg", "bigl", "bigr", "Bigl", "Bigr", "biggl",
    "biggr", "Biggl", "Biggr",
];
const GREEK: [&str; 40] = [
    "alpha",
    "beta",
    "gamma",
    "delta",
    "epsilon",
    "varepsilon",
    "zeta",
    "eta",
    "theta",
    "vartheta",
    "iota",
    "kappa",
    "lambda",
    "mu",
    "nu",
    "xi",
    "pi",
    "rho",
    "varrho",
    "sigma",
    "tau",
    "upsilon",
    "phi",
    "varphi",
    "chi",
    "psi",
    "omega",
    "Gamma",
    "Delta",
    "Theta",
    "Lambda",
    "Xi",
    "Pi",
    "Sigma",
    "Upsilon",
    "Phi",
    "Psi",
    "Omega",
    "ell",
    "hbar",
];
/// Marks on a sign that make it another one.
const MARKS: [&str; 14] = [
    "bar",
    "hat",
    "tilde",
    "dot",
    "ddot",
    "vec",
    "overline",
    "underline",
    "widehat",
    "widetilde",
    "mathbf",
    "boldsymbol",
    "bm",
    "mathcal",
];
/// Before a formula, these say where something holds and not what a sign is.
const PLACES: [&str; 14] = [
    "at", "for", "when", "if", "where", "until", "from", "to", "en", "à", "pour", "si", "quand",
    "lorsque",
];

/// One thing that a formula says, as `\sigma = F / S = 120`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Statement {
    /// What stands between its equals signs, as it is written. One that says no value of
    /// anything has one side.
    pub sides: Vec<String>,
    pub is_boxed: bool,
}

impl Statement {
    /// What it is about and what that is found to be, if it says so.
    pub fn result(&self) -> Option<(&str, &str)> {
        match self.sides.as_slice() {
            [left, .., value] if !left.is_empty() && !value.is_empty() => Some((left, value)),
            _ => None,
        }
    }
}

/// The statements of a formula. A row that begins with its equals sign goes on with what the
/// row above is about.
pub(crate) fn statements(latex: &str) -> Vec<Statement> {
    let plain = unboxed(latex);
    let mut reader = Reader {
        latex,
        found: Vec::new(),
        about: String::new(),
        sides: vec![String::new()],
        starts: 0,
        follows_comma: false,
        is_cut: false,
    };
    let (mut braces, mut brackets, mut blocks) = (0usize, 0usize, 0usize);
    let mut rest = plain.as_str();
    while let Some(first) = rest.chars().next() {
        let at = plain.len() - rest.len();
        let token = token_of(rest);
        rest = &rest[token.len()..];
        let is_in_row = braces == 0 && blocks == 0;
        let is_flat = is_in_row && brackets == 0;
        if is_flat
            && reader.sides.len() == 1
            && matches!(token, r"\approx" | r"\simeq" | "≈")
            && reader.takes_equals()
        {
            reader.sides.push(String::new());
            continue;
        }
        if let Some(name) = token.strip_prefix('\\') {
            if (name == "begin" || name == "end")
                && let Some(argument) = group(rest, 0)
            {
                let block = rest[argument.start + 1..argument.end - 1].trim_end_matches('*');
                if ROWS.contains(&block) {
                    rest = &rest[argument.end..];
                    if name == "begin" && block.ends_with("at") {
                        rest = group(rest, 0).map_or(rest, |columns| &rest[columns.end..]);
                    }
                } else {
                    blocks = if name == "begin" {
                        blocks + 1
                    } else {
                        blocks.saturating_sub(1)
                    };
                    reader.push(token);
                }
                continue;
            }
            if name == "\\" && is_in_row {
                brackets = 0;
                reader.end(at, false);
                // The space after a row.
                if let Some(space) = rest.trim_start().strip_prefix('[')
                    && let Some((_, after)) = space.split_once(']')
                {
                    rest = after;
                }
                continue;
            }
            if is_flat && APART.contains(&token) {
                reader.end(at, false);
                continue;
            }
            if is_in_row && matches!(name, "tag" | "label") {
                let argument = group(rest, 0);
                rest = argument.map_or(rest, |argument| &rest[argument.end..]);
                continue;
            }
            if is_flat
                && name.starts_with("text")
                && let Some(words) = group(rest, 0)
                && is_condition(&rest[words.start + 1..words.end - 1])
            {
                reader.is_cut = true;
                rest = &rest[words.end..];
                continue;
            }
            if OPENS.contains(&token) {
                brackets += 1;
            } else if CLOSES.contains(&token) {
                brackets = brackets.saturating_sub(1);
            }
            reader.push(token);
            continue;
        }
        match first {
            '{' => braces += 1,
            '}' => braces = braces.saturating_sub(1),
            '(' | '[' if braces == 0 => brackets += 1,
            ')' | ']' if braces == 0 => brackets = brackets.saturating_sub(1),
            '&' if is_in_row => {
                // Behind a value, the next column begins.
                let has_value = reader.sides.len() > 1;
                if has_value
                    && reader
                        .sides
                        .last()
                        .is_some_and(|side| !bare(side).is_empty())
                {
                    brackets = 0;
                    reader.end(at, false);
                }
                continue;
            }
            '=' if is_flat && reader.takes_equals() => {
                reader.sides.push(String::new());
                continue;
            }
            ',' | ';' if is_flat => {
                reader.end(at, true);
                continue;
            }
            _ => {}
        }
        reader.push(token);
    }
    reader.end(plain.len(), false);
    reader.found
}

struct Reader<'a> {
    latex: &'a str,
    found: Vec<Statement>,
    about: String,
    sides: Vec<String>,
    /// Where the statement at hand begins in `latex`.
    starts: usize,
    follows_comma: bool,
    /// The rest of it says when it holds.
    is_cut: bool,
}

impl Reader<'_> {
    fn push(&mut self, token: &str) {
        if self.is_cut {
            return;
        }
        if let Some(side) = self.sides.last_mut() {
            side.push_str(if token == "\n" { " " } else { token });
        }
    }

    /// Whether an equals sign here stands between two sides, and is no part of another sign.
    fn takes_equals(&mut self) -> bool {
        let Some(side) = self.sides.last_mut().filter(|_| !self.is_cut) else {
            return false;
        };
        if let Some(defined) = side.trim_end().strip_suffix(':') {
            *side = defined.to_string();
        }
        !side.trim_end().ends_with(['<', '>', '!']) && !side.trim_end().ends_with(r"\not")
    }

    fn end(&mut self, at: usize, by_comma: bool) {
        let sides = std::mem::replace(&mut self.sides, vec![String::new()]);
        let written = self.latex.get(self.starts..at).unwrap_or_default();
        self.starts = at;
        self.is_cut = false;
        let follows_comma = std::mem::replace(&mut self.follows_comma, by_comma);
        let mut sides = sides
            .iter()
            .map(|side| trimmed(side).to_string())
            .collect::<Vec<_>>();
        if sides.iter().all(String::is_empty) {
            return;
        }
        if let [more] = sides.as_slice() {
            // As in "(x, y)" without its brackets, or in "1,5".
            if follows_comma
                && let Some(before) = self.found.last_mut()
                && let Some(value) = before.sides.last_mut()
            {
                *value = format!("{value}, {more}");
                return;
            }
        } else if sides[0].is_empty() {
            sides[0] = self.about.clone();
        } else {
            self.about = sides[0].clone();
        }
        self.found.push(Statement {
            sides,
            is_boxed: is_boxed(written),
        });
    }
}

/// The next command or character.
fn token_of(latex: &str) -> &str {
    let Some(after) = latex.strip_prefix('\\') else {
        let first = latex.chars().next().map_or(0, char::len_utf8);
        return &latex[..first];
    };
    let letters = after
        .find(|character: char| !character.is_ascii_alphabetic())
        .unwrap_or(after.len());
    let length = letters.max(after.chars().next().map_or(0, char::len_utf8));
    &latex[..1 + length]
}

/// Without the spaces around it, and without the full stop.
fn trimmed(side: &str) -> &str {
    let mut side = side.trim();
    loop {
        let before = side;
        for space in SPACES {
            side = side.strip_prefix(space).unwrap_or(side).trim_start();
            side = side.strip_suffix(space).unwrap_or(side).trim_end();
        }
        // What a space at the end leaves of its command.
        if side.ends_with('\\') && !side.ends_with(r"\\") {
            side = side[..side.len() - 1].trim_end();
        }
        if !side.ends_with(r"\right.") && !side.ends_with(r"\left.") {
            side = side.trim_end_matches(['.', ',', ';']).trim_end();
        }
        if side == before {
            return side;
        }
    }
}

/// Whether words in a formula say when it holds: "v = 0 for t = 0".
fn is_condition(words: &str) -> bool {
    let mut words = words.split_whitespace();
    words.any(|word| PLACES.contains(&word.to_lowercase().as_str()))
}

/// Whether the words before a formula make it a place, as "at" does.
pub(crate) fn is_a_place(before: &str) -> bool {
    let word = before.split_whitespace().next_back().unwrap_or_default();
    PLACES.contains(&word.to_lowercase().as_str())
}

/// Whether this is the name of a letter, without its `\\`.
pub(crate) fn starts_with_a_sign(command: &str) -> bool {
    let end = command.find(|next: char| !next.is_ascii_alphabetic());
    GREEK.contains(&&command[..end.unwrap_or(command.len())])
}

/// The same for all ways to write one thing: without spaces, units, and the sizes of brackets
/// and fractions.
pub(crate) fn bare(latex: &str) -> String {
    let mut bare = String::with_capacity(latex.len());
    let mut rest = latex;
    while !rest.is_empty() {
        let token = token_of(rest);
        rest = &rest[token.len()..];
        match token.strip_prefix('\\') {
            Some("dfrac" | "tfrac") => bare.push_str(r"\frac"),
            Some("cdot" | "times") => bare.push('*'),
            Some("displaystyle" | "limits") => {}
            Some(name) if SIZES.contains(&name) || SPACES.contains(&token) => {}
            // The unit, or a word beside it.
            Some("text" | "textrm" | "mathrm") => {
                let words = group(rest, 0);
                let letter = words.as_ref().map(|words| rest[words.clone()].trim());
                if letter == Some("{d}") {
                    bare.push('d');
                }
                rest = words.map_or(rest, |words| &rest[words.end..]);
            }
            Some(_) => bare.push_str(token),
            None if token == "&" || token == "$" || token == "~" => {}
            None if token.trim().is_empty() => {}
            None => bare.push_str(token),
        }
    }
    // Braces around one character change nothing.
    let characters = bare.chars().collect::<Vec<_>>();
    let mut plain = String::with_capacity(bare.len());
    let mut index = 0;
    while let Some(character) = characters.get(index) {
        match characters.get(index..index + 3) {
            Some(['{', ',', '}']) => plain.push('.'),
            Some(['{', inside, '}']) => plain.push(*inside),
            _ => {
                plain.push(*character);
                index += 1;
                continue;
            }
        }
        index += 3;
    }
    plain
}

/// Whether two values are one, however they are written.
pub(crate) fn is_same_value(one: &str, other: &str) -> bool {
    let ways = |value: &str| {
        let value = value.replace(r"\simeq", r"\approx");
        let ways = value.split(r"\approx").map(bare);
        ways.filter(|way| !way.is_empty()).collect::<Vec<_>>()
    };
    let others = ways(other);
    ways(one).iter().any(|way| others.contains(way))
}

/// A value without letters: `3.00\ \text{kN/m}`.
pub(crate) fn is_number(value: &str) -> bool {
    value.contains(|character: char| character.is_ascii_digit())
        && signs(value).iter().all(|sign| sign == "pi")
}

/// What stands before an equals sign.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Left {
    /// `E`, `I` and `w` of `EI\,w(x)`. Empty for a sum and for all else that is not a sign or a
    /// product of signs.
    pub signs: Vec<String>,
    /// The `x` of `w(x)`.
    pub variables: Vec<String>,
    /// The `L/2` of `w(L/2)`, which says a value at one place and not the function.
    pub place: Option<String>,
    bare: String,
}

impl Left {
    pub fn new(latex: &str) -> Self {
        let latex = trimmed(latex);
        let bare = bare(latex);
        let (product, argument) = split_argument(latex);
        let mut left = Self {
            signs: if is_product(product) {
                signs(product)
            } else {
                Vec::new()
            },
            variables: Vec::new(),
            place: None,
            bare,
        };
        if let Some(argument) = argument {
            let mut variables = Vec::new();
            for part in argument.split(',') {
                match signs(part).as_slice() {
                    [sign] if is_one_sign(part) => variables.push(sign.clone()),
                    _ => {
                        left.place = Some(self::bare(argument));
                        return left;
                    }
                }
            }
            left.variables = variables;
        }
        left
    }

    /// Whether both are the same thing at the same place.
    pub fn is(&self, other: &Self) -> bool {
        if self.signs.is_empty() || other.signs.is_empty() {
            return self.bare == other.bare;
        }
        self.signs == other.signs && self.place == other.place
    }

    /// Whether this is about the sign alone, and everywhere.
    pub fn is_only(&self, sign: &str) -> bool {
        self.place.is_none() && self.signs.len() == 1 && self.signs[0] == sign
    }
}

/// `EI w` and `x` of `EI w(x)`.
fn split_argument(left: &str) -> (&str, Option<&str>) {
    if !left.ends_with(')') {
        return (left, None);
    }
    let (mut braces, mut opened) = (0, None);
    for (at, character) in left.char_indices() {
        match character {
            '{' => braces += 1,
            '}' => braces -= 1,
            '(' if braces == 0 => {
                opened = Some(at);
                break;
            }
            _ => {}
        }
    }
    let Some(at) = opened.filter(|at| !signs(&left[..*at]).is_empty()) else {
        return (left, None);
    };
    let inside = &left[at + 1..left.len() - 1];
    // The size of the bracket that closes.
    let inside = SIZES
        .iter()
        .find_map(|size| inside.strip_suffix(&format!("\\{size}")))
        .unwrap_or(inside);
    (&left[..at], Some(inside))
}

/// Whether this is a sign or a product of signs. `2 N`, `N + P` and `\sin\theta` are not: a
/// value of those is not the value of a sign.
fn is_product(latex: &str) -> bool {
    let mut rest = latex;
    while let Some(first) = rest.chars().next() {
        let token = token_of(rest);
        let after = &rest[token.len()..];
        rest = match token.strip_prefix('\\') {
            Some(name) if MARKS.contains(&name) => next_thing(after).1,
            Some(name) if name.ends_with("frac") => match derivative(after) {
                Some((_, after)) => after,
                None => return false,
            },
            Some(name)
                if GREEK.contains(&name)
                    || SIZES.contains(&name)
                    || SPACES.contains(&token)
                    || OPENS.contains(&token)
                    || CLOSES.contains(&token) =>
            {
                after
            }
            Some(_) => return false,
            None if first == '_' => next_thing(after).1,
            None if first == '^' && is_transpose(next_thing(after).0) => next_thing(after).1,
            None if first.is_alphabetic()
                || first.is_whitespace()
                || matches!(first, '\'' | '(' | ')' | '[' | ']' | ',' | '{' | '}' | '~') =>
            {
                after
            }
            None => return false,
        };
    }
    true
}

fn is_one_sign(latex: &str) -> bool {
    is_product(latex) && signs(latex).len() == 1
}

fn is_transpose(power: &str) -> bool {
    matches!(power.trim(), "T" | r"\top" | r"\mathsf{T}" | r"\mathrm{T}")
}

/// The signs of a formula in their order, each with what stands below it and with its marks. A
/// derivative is its sign with a prime for each time.
pub(crate) fn signs(latex: &str) -> Vec<String> {
    let has_integral = latex.contains(r"\int") || latex.contains(r"\iint");
    let mut signs = Vec::new();
    let mut rest = latex;
    while let Some(first) = rest.chars().next() {
        if let Some((sign, after)) = quotient(rest) {
            signs.push(sign);
            rest = after;
            continue;
        }
        // The `d` of an integral belongs to what comes after it.
        if first == 'd' && has_integral && sign_at(rest[1..].trim_start()).is_some() {
            rest = &rest[1..];
            continue;
        }
        if let Some((sign, after)) = sign_at(rest) {
            signs.push(sign);
            rest = after;
            continue;
        }
        let token = token_of(rest);
        let after = &rest[token.len()..];
        rest = match token.strip_prefix('\\') {
            Some(name) if name.ends_with("frac") => match derivative(after) {
                Some((sign, after)) => {
                    signs.extend(sign);
                    after
                }
                None => after,
            },
            Some(name)
                if name.starts_with("text")
                    || matches!(name, "mathrm" | "operatorname" | "begin" | "end" | "hspace") =>
            {
                next_thing(after).1
            }
            None if first == '^' && is_transpose(next_thing(after).0) => next_thing(after).1,
            _ => after,
        };
    }
    signs
}

/// The sign that `latex` begins with, and what follows it.
fn sign_at(latex: &str) -> Option<(String, &str)> {
    let token = token_of(latex);
    let mut rest = &latex[token.len()..];
    let mut sign = match token.strip_prefix('\\') {
        Some(name) if GREEK.contains(&name) => name.to_string(),
        Some(name) if MARKS.contains(&name) => {
            let (inside, after) = next_thing(rest);
            rest = after;
            format!("{name} {}", without_spaces(inside))
        }
        None if token.starts_with(char::is_alphabetic) => token.to_string(),
        _ => return None,
    };
    loop {
        let after = rest.trim_start();
        if let Some(after) = after.strip_prefix('\'') {
            sign.push('\'');
            rest = after;
        } else if let Some(after) = after.strip_prefix('_') {
            let (below, after) = next_thing(after);
            sign.push('_');
            sign.push_str(&without_spaces(below));
            rest = after;
        } else {
            return Some((sign, rest));
        }
    }
}

/// The `w''` of `{d^2 w}{dx^2}`, and what follows both. Without a sign it is only the order to
/// differentiate.
fn derivative(fraction: &str) -> Option<(Vec<String>, &str)> {
    let (above, rest) = next_thing(fraction);
    let (below, rest) = next_thing(rest);
    let (times, of) = differential(above)?;
    differential(below)?;
    let mut signs = signs(of);
    if let Some(last) = signs.last_mut() {
        last.push_str(&"'".repeat(times));
    }
    Some((signs, rest))
}

/// The same for `dw/dx`.
fn quotient(latex: &str) -> Option<(String, &str)> {
    let (times, rest) = differential(latex)?;
    let (mut sign, rest) = sign_at(rest.trim_start())?;
    let below = rest.trim_start().strip_prefix('/')?;
    let (_, rest) = differential(below.trim_start())?;
    let (_, mut rest) = sign_at(rest.trim_start())?;
    if let Some(power) = rest.trim_start().strip_prefix('^') {
        rest = next_thing(power).1;
    }
    sign.push_str(&"'".repeat(times));
    Some((sign, rest))
}

/// How often `d^2 w` is a derivative, and of what.
fn differential(latex: &str) -> Option<(usize, &str)> {
    let latex = latex.trim_start();
    let rest = [
        r"\partial",
        r"\mathrm{d}",
        r"\text{d}",
        r"\mathrm d",
        r"\dd",
        "d",
    ]
    .into_iter()
    .find_map(|mark| latex.strip_prefix(mark))?;
    let Some(power) = rest.trim_start().strip_prefix('^') else {
        return Some((1, rest));
    };
    let (power, rest) = next_thing(power);
    Some((power.trim().parse().unwrap_or(1), rest))
}

fn without_spaces(latex: &str) -> String {
    latex.split_whitespace().collect()
}

/// What is inside the braces that come next, or the one sign there, and what follows it.
pub(crate) fn next_thing(latex: &str) -> (&str, &str) {
    let latex = latex.trim_start();
    if let Some(inside) = latex.strip_prefix('{') {
        let mut open = 0;
        for (at, character) in latex.char_indices() {
            match character {
                '{' => open += 1,
                '}' => open -= 1,
                _ => {}
            }
            if open == 0 {
                return (&latex[1..at], &latex[at + 1..]);
            }
        }
        return (inside, "");
    }
    latex.split_at(token_of(latex).len())
}
