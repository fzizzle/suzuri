//! Takes a row of a formula apart into its signs. A sign is what stands for one
//! thing, with all that makes it another one: its index, its dash, its argument,
//! the bracket or the accent around it, the `d` before it. In a derivative the
//! letters are signs, and so is the whole of it.

use std::{collections::HashMap, ops::Range};

/// A sign where it is written.
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    /// In the text that was given.
    pub range: Range<usize>,
    pub key: String,
    pub kind: SignKind,
    /// By which the signs of a row follow each other: the whole of a derivative comes after the
    /// letters above its line.
    pub order: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum SignKind {
    #[default]
    Plain,
    /// The whole of one, such as `\frac{dw}{dx}`. Its letters are signs too.
    Derivative,
}

/// The tokens of a derivative.
struct Derivative {
    whole: Range<usize>,
    /// Each `d` with its power, the one on top first.
    changes: Vec<Range<usize>>,
    /// What changes. Empty in `\frac{d}{dx}`.
    top: Range<usize>,
    /// Along what, and how often if that is more than once.
    below: Vec<(Range<usize>, Option<Range<usize>>)>,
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
        } else {
            self.after_upright_d(index)?
        };
        let end = if self.is_power(end) {
            self.after_argument(end + 1)
        } else {
            end
        };
        (is_letter(self.at(end)) || DRESS.contains(&self.at(end))).then_some(end)
    }

    /// After a `d` that is set upright, if one stands at `index`.
    fn after_upright_d(&self, index: usize) -> Option<usize> {
        if !WORDS.contains(&self.at(index)) {
            return None;
        }
        let end = self.after_argument(index + 1);
        let is_d = (index + 1..end)
            .map(|at| self.at(at))
            .filter(|token| !matches!(*token, "{" | "}"))
            .eq(["d"]);
        is_d.then_some(end)
    }

    /// After the `d` of a derivative and its power, if one stands at `index`.
    fn after_change(&self, index: usize) -> Option<usize> {
        let end = match self.at(index) {
            "d" | r"\partial" => index + 1,
            _ => self.after_upright_d(index)?,
        };
        Some(if self.at(end) == "^" {
            self.after_argument(end + 1)
        } else {
            end
        })
    }

    fn after_spaces(&self, mut index: usize) -> usize {
        while SPACES.contains(&self.at(index)) && !matches!(self.at(index), r"\left" | r"\right") {
            index += 1;
        }
        index
    }

    /// The tokens of an argument without its braces, and what is after them.
    fn argument(&self, index: usize) -> (Range<usize>, usize) {
        let end = self.after_argument(index);
        if self.at(index) == "{" && end > index + 1 {
            (index + 1..end - 1, end)
        } else {
            (index..end, end)
        }
    }

    /// The derivative that begins at `index`: `\frac{d^2 w}{dx^2}`, or `dw/dx`.
    fn derivative_at(&self, index: usize) -> Option<Derivative> {
        let is_fraction = matches!(self.at(index), r"\frac" | r"\dfrac" | r"\tfrac");
        let (above, below, end) = if is_fraction {
            let (above, after) = self.argument(index + 1);
            let (below, end) = self.argument(after);
            (above, below, end)
        } else {
            let after = self.after_spaces(self.after_change(index)?);
            let after = if is_letter(self.at(after)) || DRESS.contains(&self.at(after)) {
                self.after_letter(after, false)
            } else {
                after
            };
            let after = self.after_spaces(after);
            if self.at(after) != "/" {
                return None;
            }
            (index..after, after + 1..self.len(), self.len())
        };

        let start = self.after_spaces(above.start);
        let top = self.after_change(start).filter(|top| *top <= above.end)?;
        let mut changes = vec![start..top];
        let top = self.after_spaces(top).min(above.end)..above.end;
        // `d_1` and `d + t` have a diameter or the like.
        let is_letter_d = matches!(
            self.at(top.start),
            "_" | "'" | "+" | "-" | "=" | "," | "/" | r"\cdot" | r"\times"
        );
        if !top.is_empty() && is_letter_d {
            return None;
        }

        let mut along = Vec::new();
        let mut at = self.after_spaces(below.start);
        while at < below.end {
            let next = self.after_change(at).and_then(|after| {
                let letter = self.after_spaces(after);
                let token = self.at(letter);
                let is_sign = is_letter(token) || DRESS.contains(&token);
                (is_sign && letter < below.end).then_some((at..after, letter))
            });
            let Some((change, letter)) = next else {
                // Without a line below it, a derivative ends where no more `d` comes.
                if is_fraction {
                    return None;
                }
                break;
            };
            changes.push(change);
            let mut end = if DRESS.contains(&self.at(letter)) {
                self.after_argument(letter + 1)
            } else {
                letter + 1
            };
            while matches!(self.at(end), "_" | "'") {
                end = if self.at(end) == "'" {
                    end + 1
                } else {
                    self.after_argument(end + 1)
                };
            }
            let power = (self.at(end) == "^").then(|| self.argument(end + 1));
            at = power.as_ref().map_or(end, |(_, after)| *after);
            along.push((letter..end, power.map(|(power, _)| power)));
            if is_fraction {
                at = self.after_spaces(at);
            }
        }
        let end = if is_fraction { end } else { at };
        (!along.is_empty() && end <= self.len()).then_some(Derivative {
            whole: index..end,
            changes,
            top,
            below: along,
        })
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
pub fn key(sign: &str) -> String {
    let tokens = Tokens::new(sign);
    tokens.key_of(0..tokens.len())
}

/// The letter and what stands in the brackets after it, of the key of a function: `M` and `x`.
pub(super) fn function(key: &str) -> Option<(&str, impl Iterator<Item = &str>)> {
    let (letter, arguments) = key.strip_suffix(')')?.split_once('(')?;
    (!letter.is_empty() && !arguments.is_empty()).then(|| (letter, arguments.split(',')))
}

/// Whether the letter is one along which others change, as `x` and the time.
pub(super) fn is_variable(key: &str) -> bool {
    const VARIABLES: &[&str] = &[
        "x", "y", "z", "t", "r", "s", r"\xi", r"\eta", r"\zeta", r"\theta", r"\varphi", r"\phi",
    ];
    VARIABLES.contains(&key)
}

/// Where a letter is a constant in an exponential, as in e^{-i t}.
/// A current or a thickness elsewhere in the row keeps its name.
pub(super) fn constants_in(row: &str) -> Vec<usize> {
    let mut constants = Vec::new();
    if !row.contains('^') || !row.contains('e') {
        return constants;
    }
    let tokens = Tokens::new(row);
    for at in 0..tokens.len() {
        if tokens.at(at) != "e" || tokens.at(at + 1) != "^" {
            continue;
        }
        let (power, _) = tokens.argument(at + 2);
        let first = power.start + usize::from(matches!(tokens.at(power.start), "+" | "-"));
        let phase = first < power.end
            && tokens.at(first) == "i"
            && !matches!(tokens.at(first + 1), "_" | "^" | "(");
        if phase {
            constants.push(tokens.places[first].start);
        }
        if phase || tokens.is_exponential(at) {
            constants.push(tokens.places[at].start);
        }
    }
    constants
}

/// The signs of a row, in the order they are written in. `named` are the signs
/// that have a name or a sentence of their own, as [`key`] writes them: they are
/// found also where they are made of several.
pub fn signs(row: &str, named: &[String]) -> Vec<Written> {
    let tokens = Tokens::new(row);
    let mut derivatives: Vec<Derivative> = Vec::new();
    // What is told already by the derivative it is in: where it ends, and whether it is a sign.
    let mut told: HashMap<usize, (usize, bool)> = HashMap::new();
    // Each piece, and whether it can stand for something.
    let mut pieces: Vec<(Range<usize>, bool)> = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if !told.contains_key(&at)
            && let Some(derivative) = tokens.derivative_at(at)
        {
            let changes = derivative.changes.iter();
            told.extend(changes.map(|change| (change.start, (change.end, false))));
            let letters = derivative.below.iter();
            told.extend(letters.map(|(letter, _)| (letter.start, (letter.end, true))));
            derivatives.push(derivative);
        }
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
        let (end, is_sign) = if let Some(told) = told.get(&at) {
            *told
        } else if tokens.is_exponential(at) {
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

    let mut found: Vec<Written> = Vec::new();
    let place =
        |range: Range<usize>| tokens.places[range.start].start..tokens.places[range.end - 1].end;
    let mut at = 0;
    while let Some((piece, is_sign)) = pieces.get(at) {
        let start = piece.start;
        // The longest that has a name, which never ends halfway through a sign.
        const LONGEST: usize = 16;
        let last = pieces.len().min(at + LONGEST);
        let with_name = (at..last).rev().find_map(|last| {
            let end = pieces[last].0.end;
            let is_derivative = derivatives.iter().any(|it| it.whole == (start..end));
            // That one has a name without taking those of its letters away.
            // A name for the letter d cannot make a differential a diameter.
            if told
                .get(&start)
                .is_some_and(|(after, is_letter)| !is_letter && end == *after)
                || is_derivative
                || !tokens.is_whole(start..end)
            {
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
        let range = place(start..end);
        found.push(Written {
            order: range.start,
            range,
            key,
            kind: SignKind::Plain,
        });
        at = last + 1;
    }
    for derivative in derivatives {
        let range = place(derivative.whole.clone());
        // It is a part of something that has a name.
        let is_in_other = found.iter().any(|sign| {
            sign.kind == SignKind::Plain
                && sign.range.start < range.end
                && range.start < sign.range.end
                && !(range.start <= sign.range.start && sign.range.end <= range.end)
        });
        let has_letters = found
            .iter()
            .any(|sign| range.start <= sign.range.start && sign.range.end <= range.end);
        if is_in_other || !has_letters {
            continue;
        }
        let first_below = &derivative.changes[1];
        found.push(Written {
            order: if derivative.top.is_empty() {
                range.end
            } else {
                place(first_below.clone()).start
            },
            key: tokens.key_of(derivative.whole),
            range,
            kind: SignKind::Derivative,
        });
    }
    found.sort_by_key(|sign| (sign.order, sign.range.end));
    found
}

/// What a derivative is whatever it is of. It says no more than its letters do.
pub fn in_general(derivative: &str) -> Option<String> {
    let tokens = Tokens::new(derivative);
    let found = tokens
        .derivative_at(0)
        .filter(|found| found.whole.end == tokens.len())?;
    let text = |range: &Range<usize>| {
        let start = tokens.places[range.start].start;
        &derivative[start..tokens.places[range.end - 1].end]
    };
    let what = if found.top.is_empty() {
        "what comes after it".to_string()
    } else if tokens.is_whole(found.top.clone()) {
        format!("${}$", text(&found.top))
    } else {
        return None;
    };
    let times = |power: &Option<Range<usize>>| match power.as_ref().map(text) {
        None | Some("1") => None,
        Some("2") => Some("twice".to_string()),
        Some("3") => Some("three times".to_string()),
        Some("4") => Some("four times".to_string()),
        Some(power) => Some(format!("${power}$ times")),
    };
    // One does not go along the time.
    let along = |letter: &Range<usize>| match text(letter) {
        "t" => "with $t$".to_string(),
        letter => format!("along ${letter}$"),
    };
    Some(match found.below.as_slice() {
        [(letter, power)] => {
            let times = times(power).map(|times| format!(", taken {times}"));
            let times = times.unwrap_or_default();
            format!("How fast {what} changes {}{times}.", along(letter))
        }
        several => {
            let several = several.iter().map(|(letter, power)| {
                let times = times(power).map(|times| format!(" ({times})"));
                along(letter) + &times.unwrap_or_default()
            });
            let several = several.collect::<Vec<_>>().join(", then ");
            format!("How fast {what} changes {several}.")
        }
    })
}

/// The first words of a question.
const ASKING: [&str; 28] = [
    "why", "what", "whats", "how", "where", "when", "who", "which", "is", "are", "does", "do",
    "did", "can", "could", "should", "would", "was", "were", "explain", "show", "pourquoi",
    "comment", "où", "quand", "quel", "quelle", "est-ce",
];

/// Whether what was typed is a question of its own, as "why is it half" is, and no sign or name
/// that "What is" can stand before.
pub(crate) fn is_question(typed: &str) -> bool {
    let mut words = typed.split_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    let first = first.to_lowercase().replace(['\'', '’'], "");
    ASKING.contains(&first.as_str()) && (first.chars().count() > 2 || words.next().is_some())
}

/// How a sign can be typed, without what only TeX needs: `sigma_max` for
/// `\sigma_{\text{max}}`. Dashes, brackets and indices stay.
pub fn typed(sign: &str) -> String {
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
