//! Takes a row of a formula apart into its signs. A sign is what stands for one
//! thing, with all that makes it another one: its index, its dash, its argument,
//! the bracket or the accent around it, the `d` before it.

use std::ops::Range;

/// A sign where it is written.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Written {
    /// In the text that was given.
    pub range: Range<usize>,
    pub key: String,
}

/// The commands that are a letter.
const LETTERS: &[&str] = &[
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
    "Phi",
    "Psi",
    "Omega",
    "ell",
    "hbar",
    "partial",
    "nabla",
];
/// Letters that can be typed as themselves.
const GREEK: &[(char, &str)] = &[
    ('α', "alpha"),
    ('β', "beta"),
    ('γ', "gamma"),
    ('δ', "delta"),
    ('ε', "varepsilon"),
    ('ϵ', "epsilon"),
    ('ζ', "zeta"),
    ('η', "eta"),
    ('θ', "theta"),
    ('ι', "iota"),
    ('κ', "kappa"),
    ('λ', "lambda"),
    ('μ', "mu"),
    ('µ', "mu"),
    ('ν', "nu"),
    ('ξ', "xi"),
    ('π', "pi"),
    ('ρ', "rho"),
    ('σ', "sigma"),
    ('τ', "tau"),
    ('υ', "upsilon"),
    ('φ', "varphi"),
    ('ϕ', "phi"),
    ('χ', "chi"),
    ('ψ', "psi"),
    ('ω', "omega"),
    ('Γ', "Gamma"),
    ('Δ', "Delta"),
    ('Θ', "Theta"),
    ('Λ', "Lambda"),
    ('Ξ', "Xi"),
    ('Π', "Pi"),
    ('Σ', "Sigma"),
    ('Φ', "Phi"),
    ('Ψ', "Psi"),
    ('Ω', "Omega"),
    ('∂', "partial"),
    ('∇', "nabla"),
    ('ℓ', "ell"),
];
/// What is put on a letter makes another sign of it.
const DRESS: &[&str] = &[
    r"\mathbf",
    r"\boldsymbol",
    r"\bm",
    r"\mathsf",
    r"\mathit",
    r"\mathcal",
    r"\mathbb",
    r"\mathfrak",
    r"\dot",
    r"\ddot",
    r"\bar",
    r"\overline",
    r"\underline",
    r"\hat",
    r"\widehat",
    r"\vec",
    r"\overrightarrow",
    r"\tilde",
    r"\widetilde",
];
/// Words and units. They are asked about only when the list has them.
const WORDS: &[&str] = &[
    r"\text",
    r"\textrm",
    r"\textbf",
    r"\textit",
    r"\mathrm",
    r"\operatorname",
];
/// These say something to the typesetter, and so does what follows them.
const SILENT: &[&str] = &[
    r"\begin",
    r"\end",
    r"\tag",
    r"\label",
    r"\ref",
    r"\eqref",
    r"\color",
    r"\textcolor",
    r"\hspace",
    r"\vspace",
    r"\phantom",
];
/// After one of these the next letter is another sign: `dN` is not `N`.
const CHANGING: &[&str] = &["d", r"\partial", r"\Delta", r"\delta", r"\nabla"];
const SPACES: &[&str] = &[
    r"\,",
    r"\;",
    r"\:",
    r"\!",
    r"\ ",
    "~",
    r"\left",
    r"\right",
    r"\displaystyle",
    r"\textstyle",
];
const BRACKETS: &[(&str, &str)] = &[
    ("[", "]"),
    (r"\{", r"\}"),
    (r"\lbrace", r"\rbrace"),
    (r"\langle", r"\rangle"),
];

fn is_letter(token: &str) -> bool {
    match token.strip_prefix('\\') {
        Some(command) => LETTERS.contains(&command),
        None => {
            let mut characters = token.chars();
            matches!((characters.next(), characters.next()), (Some(letter), None) if letter.is_alphabetic())
        }
    }
}

struct Tokens<'a> {
    source: &'a str,
    places: Vec<Range<usize>>,
}

impl<'a> Tokens<'a> {
    fn new(source: &'a str) -> Self {
        let mut places = Vec::new();
        let mut characters = source.char_indices().peekable();
        while let Some((start, character)) = characters.next() {
            if character.is_whitespace() {
                continue;
            }
            let mut end = start + character.len_utf8();
            if character == '\\'
                && let Some((at, next)) = characters.next()
            {
                end = at + next.len_utf8();
                while next.is_ascii_alphabetic()
                    && let Some((at, letter)) =
                        characters.next_if(|(_, letter)| letter.is_ascii_alphabetic())
                {
                    end = at + letter.len_utf8();
                }
            }
            places.push(start..end);
        }
        Self { source, places }
    }

    fn at(&self, index: usize) -> &'a str {
        let place = self.places.get(index).cloned().unwrap_or(0..0);
        &self.source[place]
    }

    fn len(&self) -> usize {
        self.places.len()
    }

    /// After the bracket that closes the one at `index`, or after that one if
    /// nothing does.
    fn after_group(&self, index: usize, open: &str, close: &str) -> usize {
        let mut depth = 0;
        for at in index..self.len() {
            if self.at(at) == open {
                depth += 1;
            } else if self.at(at) == close {
                depth -= 1;
                if depth == 0 {
                    return at + 1;
                }
            }
        }
        index + 1
    }

    fn after_argument(&self, index: usize) -> usize {
        if self.at(index) == "{" {
            self.after_group(index, "{", "}")
        } else {
            (index + 1).min(self.len())
        }
    }

    /// Whether a power by a number stands at `index`: `x^2` is `x`, squared.
    fn is_power(&self, index: usize) -> bool {
        if self.at(index) != "^" {
            return false;
        }
        let end = self.after_argument(index + 1);
        let mut exponent = (index + 1..end)
            .map(|at| self.at(at))
            .filter(|token| !matches!(*token, "{" | "}" | "-"))
            .peekable();
        exponent.peek().is_some()
            && exponent.all(|token| token.chars().all(|digit| digit.is_ascii_digit()))
            // With an index after it, it cannot be told what the power is of.
            && !matches!(self.at(end), "_" | "'")
    }

    /// Whether Euler's number stands at `index`, raised to something that has signs
    /// of its own. It is no thickness `e`, and `e^{(1)}` is something else again.
    fn is_exponential(&self, index: usize) -> bool {
        self.at(index) == "e"
            && self.at(index + 1) == "^"
            && (index + 2..self.after_argument(index + 2))
                .any(|at| matches!(self.at(at), "-" | "/" | r"\frac" | r"\cdot"))
    }

    fn after_scripts(&self, mut index: usize, takes_powers: bool) -> usize {
        loop {
            index = match self.at(index) {
                "'" => index + 1,
                "^" if !takes_powers && self.is_power(index) => return index,
                "_" | "^" => self.after_argument(index + 1),
                _ => return index,
            }
        }
    }

    /// After the letter at `index` with all that belongs to it.
    fn after_letter(&self, index: usize, takes_powers: bool) -> usize {
        let is_dressed = DRESS.contains(&self.at(index)) || WORDS.contains(&self.at(index));
        let end = if is_dressed {
            self.after_argument(index + 1)
        } else {
            index + 1
        };
        let end = self.after_scripts(end, takes_powers);
        if self.at(end) != "(" {
            return end;
        }
        let after = self.after_group(end, "(", ")");
        let is_argument = after > end + 2
            && (end + 1..after - 1).all(|at| {
                let token = self.at(at);
                is_letter(token) || token == "," || token.chars().all(|c| c.is_ascii_digit())
            });
        if is_argument {
            // `u(x)^2` is the square of `u(x)`.
            self.after_scripts(after, takes_powers)
        } else {
            end
        }
    }

    /// Whether a `d` stands at `index`, also one set upright, and what is after it.
    fn after_changing(&self, index: usize) -> Option<usize> {
        let end = if CHANGING.contains(&self.at(index)) {
            index + 1
        } else if WORDS.contains(&self.at(index)) {
            let end = self.after_argument(index + 1);
            let is_d = (index + 1..end)
                .map(|at| self.at(at))
                .filter(|token| !matches!(*token, "{" | "}"))
                .eq(["d"]);
            is_d.then_some(end)?
        } else {
            return None;
        };
        let end = if self.is_power(end) {
            self.after_argument(end + 1)
        } else {
            end
        };
        (is_letter(self.at(end)) || DRESS.contains(&self.at(end))).then_some(end)
    }

    /// Whether a stretch can be quoted by itself: it neither begins nor ends in
    /// what the key leaves out, and has both sides of a large bracket.
    fn is_whole(&self, tokens: Range<usize>) -> bool {
        let count = |wanted: &str| tokens.clone().filter(|at| self.at(*at) == wanted).count();
        let (first, last) = (self.at(tokens.start), self.at(tokens.end - 1));
        (first == r"\left" || !SPACES.contains(&first))
            && !SPACES.contains(&last)
            && count(r"\left") == count(r"\right")
    }

    fn key_of(&self, tokens: Range<usize>) -> String {
        let mut key = String::new();
        let mut at = tokens.start;
        while at < tokens.end {
            let token = self.at(at);
            at += 1;
            if SPACES.contains(&token) {
                continue;
            }
            if token == r"\prime" {
                if key.ends_with('^') {
                    key.pop();
                }
                key.push('\'');
                continue;
            }
            // `x_{e}` is `x_e`, and `\dot{x}` is `\dot x`.
            if token == "{" && at + 1 < tokens.end && self.at(at + 1) == "}" {
                let only = at..at + 1;
                at += 2;
                let only = self.key_of(only);
                if only == "'" && key.ends_with('^') {
                    key.pop();
                }
                push(&mut key, &only);
                continue;
            }
            push(&mut key, token);
        }
        key
    }
}

/// A letter after a command keeps its distance.
fn push(key: &mut String, token: &str) {
    let ends_in_command = key.rfind('\\').is_some_and(|start| {
        let command = &key[start + 1..];
        !command.is_empty() && command.chars().all(|c| c.is_ascii_alphabetic())
    });
    if ends_in_command && token.starts_with(|c: char| c.is_ascii_alphabetic()) {
        key.push(' ');
    }
    key.push_str(token);
}

/// A sign in one way of writing it, so that two that are the same are equal.
pub(crate) fn key(sign: &str) -> String {
    let tokens = Tokens::new(sign);
    tokens.key_of(0..tokens.len())
}

/// The signs of a row, in the order they are written in. `named` are the signs
/// that have a name or a sentence of their own, as [`key`] writes them: they are
/// found also where they are made of several.
pub(crate) fn signs(row: &str, named: &[String]) -> Vec<Written> {
    let tokens = Tokens::new(row);
    // Each piece, and whether it can stand for something.
    let mut pieces: Vec<(Range<usize>, bool)> = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let token = tokens.at(at);
        let is_large = |index: usize| {
            matches!(
                tokens.at(index),
                r"\left"
                    | r"\right"
                    | r"\big"
                    | r"\Big"
                    | r"\bigl"
                    | r"\bigr"
                    | r"\Bigl"
                    | r"\Bigr"
            )
        };
        // A power that somebody named is no power: with `u^1` in the list, `u^2`
        // is not the square of `u`.
        let takes_powers = |index: usize| {
            let end = tokens.after_letter(index, false);
            let base = tokens.key_of(index..end) + "^";
            named.iter().any(|named| named.starts_with(&base))
        };
        let open = if is_large(at) { at + 1 } else { at };
        let close = BRACKETS
            .iter()
            .find(|(begins, _)| *begins == tokens.at(open))
            .map(|(_, ends)| *ends);
        let in_brackets = close.and_then(|close| {
            let first = tokens.at(open + 1);
            if !is_letter(first) && !DRESS.contains(&first) {
                return None;
            }
            let end = tokens.after_letter(open + 1, true);
            let end = if is_large(end) { end + 1 } else { end };
            (tokens.at(end) == close).then(|| tokens.after_scripts(end + 1, false))
        });
        let (end, is_sign) = if tokens.is_exponential(at) {
            (at + 2, false)
        } else if token == r"\\" && tokens.at(at + 1) == "[" {
            (tokens.after_group(at + 1, "[", "]"), false)
        } else if token == r"\begin" {
            let end = tokens.after_argument(at + 1);
            let is_array = tokens.key_of(at + 1..end).starts_with("{array");
            (
                if is_array {
                    tokens.after_argument(end)
                } else {
                    end
                },
                false,
            )
        } else if SILENT.contains(&token) || matches!(token, "_" | "^") {
            (tokens.after_argument(at + 1), false)
        } else if let Some(end) = in_brackets {
            (end, true)
        } else if let Some(letter) = tokens.after_changing(at) {
            (tokens.after_letter(letter, takes_powers(letter)), true)
        } else if is_letter(token) || DRESS.contains(&token) {
            (tokens.after_letter(at, takes_powers(at)), true)
        } else if WORDS.contains(&token) {
            (tokens.after_letter(at, true), false)
        } else {
            (at + 1, false)
        };
        let end = end.clamp(at + 1, tokens.len());
        pieces.push((at..end, is_sign));
        at = end;
    }

    let mut found = Vec::new();
    let mut at = 0;
    while let Some((piece, is_sign)) = pieces.get(at) {
        let start = piece.start;
        // The longest that has a name, which never ends halfway through a sign.
        const LONGEST: usize = 12;
        let last = pieces.len().min(at + LONGEST);
        let with_name = (at..last).rev().find_map(|last| {
            let end = pieces[last].0.end;
            if !tokens.is_whole(start..end) {
                return None;
            }
            let key = tokens.key_of(start..end);
            named.contains(&key).then_some((last, key))
        });
        let (last, key) = match with_name {
            Some(found) => found,
            None if *is_sign => (at, tokens.key_of(piece.clone())),
            None => {
                at += 1;
                continue;
            }
        };
        let end = pieces[last].0.end;
        found.push(Written {
            range: tokens.places[start].start..tokens.places[end - 1].end,
            key,
        });
        at = last + 1;
    }
    found
}

/// How a sign can be typed, without what only TeX needs: `sigma_max` for
/// `\sigma_{\text{max}}`. Dashes, brackets and indices stay.
pub(crate) fn typed(sign: &str) -> String {
    let mut text = String::new();
    for character in sign.trim().chars() {
        match character {
            '’' | '′' => text.push('\''),
            '″' => text.push_str("''"),
            _ => match GREEK.iter().find(|(letter, _)| *letter == character) {
                Some((_, name)) => {
                    text.push('\\');
                    text.push_str(name);
                    text.push(' ');
                }
                None => text.push(character),
            },
        }
    }
    let tokens = Tokens::new(&text);
    let mut plain = String::new();
    for index in 0..tokens.len() {
        let token = tokens.at(index);
        match token {
            r"\{" => plain.push('{'),
            r"\}" => plain.push('}'),
            r"\langle" => plain.push('<'),
            r"\rangle" => plain.push('>'),
            r"\prime" => {
                if plain.ends_with('^') {
                    plain.pop();
                }
                plain.push('\'');
            }
            "{" | "}" => {}
            _ if SPACES.contains(&token) || WORDS.contains(&token) => {}
            _ => plain.push_str(token.trim_start_matches('\\')),
        }
    }
    plain
}
