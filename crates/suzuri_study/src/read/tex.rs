//! A formula read as the tool that writes the second file reads it: cut into
//! tokens and rows, with the marks `@name{…}` of a copy taken apart.

use std::{borrow::Cow, collections::HashMap, collections::VecDeque, ops::Range};

/// Signs that say two sides are related.
const RELATIONS: &[&str] = &[
    "=", "<", ">", r"\le", r"\leq", r"\ge", r"\geq", r"\approx", r"\equiv", r"\sim", r"\simeq",
    r"\cong", r"\propto", r"\neq", r"\ne", r"\ll", r"\gg",
];
/// Signs that join two parts of a row, among them those after which a new
/// statement begins.
const JOINTS: &[&str] = &[
    ":",
    ";",
    r"\Rightarrow",
    r"\implies",
    r"\iff",
    r"\Leftrightarrow",
    r"\therefore",
    ".",
    ",",
    "/",
    r"\cdot",
    r"\times",
    r"\color",
    r"\to",
];
/// Signs that come with their neighbours, besides the relations and joints.
const BOUND: &[&str] = &[
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    "^",
    "_",
    r"\{",
    r"\}",
    r"\frac",
    r"\dfrac",
    r"\tfrac",
    r"\cfrac",
    r"\sqrt",
    r"\boxed",
    r"\textcolor",
    "&",
    r"\cancel",
    r"\bcancel",
    r"\xcancel",
    r"\cancelto",
    r"\underbrace",
    r"\overbrace",
];
/// After one of these the next sign is another one: `dN` is not `N`.
const CHANGING: &[&str] = &["d", r"\partial", r"\Delta", r"\delta", r"\nabla"];
const BIG_OPERATORS: &[&str] = &[
    r"\int", r"\iint", r"\iiint", r"\oint", r"\sum", r"\prod", r"\lim", r"\max", r"\min",
];

/// Where in a formula a token stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Role {
    Top,
    Inner,
    /// Under an index, in a text, a font, an accent or a matrix: no sign of the
    /// list is looked for there.
    Hidden,
}

#[derive(Clone, Debug)]
pub(super) struct Token<'a> {
    pub text: &'a str,
    pub start: usize,
    pub end: usize,
    depth: u32,
    role: Role,
    /// For a `^`: the token it stands on.
    head: usize,
}

/// A mark `@name{…}` of a row: the tokens it is around.
#[derive(Clone, Copy, Debug)]
pub(super) struct RawMark<'a> {
    pub first: usize,
    pub end: usize,
    pub name: &'a str,
    /// Where its `@` stands, and where the brace that closes it ends.
    pub opened: usize,
    pub closed: usize,
}

#[derive(Debug)]
pub(super) struct TexRow<'a> {
    pub tokens: Vec<Token<'a>>,
    pub marks: Vec<RawMark<'a>>,
    /// The row in the source, from after the `\\` above to the one below.
    pub start: usize,
    pub end: usize,
    lo: usize,
    /// How many of the tokens are not the reason in the right-hand column.
    pub said: usize,
    /// The first relation that stands on its own, if there is one.
    pub equals: Option<usize>,
}

impl<'a> TexRow<'a> {
    fn new(start: usize, lo: usize, end: usize) -> Self {
        Self {
            tokens: Vec::new(),
            marks: Vec::new(),
            start,
            end,
            lo,
            said: 0,
            equals: None,
        }
    }

    /// The row begins with its relation, and leaves the left side unsaid.
    pub fn leaves_left_unsaid(&self) -> bool {
        self.equals.is_some_and(|equals| {
            self.tokens[..equals]
                .iter()
                .all(|token| matches!(token.text, "&" | "{" | "}" | r"\boxed"))
        })
    }

    /// Where the row is, if it holds anything.
    pub fn place(&self) -> (usize, usize) {
        match (self.tokens.first(), self.tokens.last()) {
            (Some(first), Some(last)) => (first.start, last.end),
            _ => (self.lo, self.lo),
        }
    }

    /// The tokens that two rows must share to be the same.
    pub fn key(&self, source: &'a str) -> Vec<&'a str> {
        let mut marks = Vec::with_capacity(self.marks.len() * 2);
        for mark in &self.marks {
            marks.push((mark.opened, mark.opened + mark.name.len() + 2));
            marks.push((mark.closed.saturating_sub(1), mark.closed));
        }
        marks.sort_unstable();
        let mut key = Vec::new();
        let mut from = self.start;
        for (start, end) in marks {
            push_plain(source, from, start, &mut key);
            from = end;
        }
        push_plain(source, from, self.end, &mut key);
        key
    }

    /// The tokens without their places, to compare with those of a copy.
    pub fn texts(&self) -> impl Iterator<Item = &'a str> {
        self.tokens.iter().map(|token| token.text)
    }

    fn text(&self, index: usize) -> &'a str {
        self.tokens.get(index).map_or("", |token| token.text)
    }

    fn depth(&self, index: usize) -> u32 {
        self.tokens.get(index).map_or(0, |token| token.depth)
    }

    /// Finds the column of the reason and the relation.
    fn look(&mut self) {
        let cuts = (0..self.tokens.len())
            .filter(|&index| self.text(index) == "&" && self.depth(index) == 0)
            .collect::<Vec<_>>();
        let cut = match cuts.as_slice() {
            [_, .., last] => *last,
            _ => 0,
        };
        let after = cuts.last().map_or("", |&last| self.text(last + 1));
        self.said = if cut == 0 || RELATIONS.contains(&after) {
            self.tokens.len()
        } else if self.text(cut - 1) == "&" {
            cut - 1
        } else if words_length(after).is_some() {
            cut
        } else {
            self.tokens.len()
        };
        self.equals = self.tokens[..self.said]
            .iter()
            .position(|token| token.role == Role::Top && RELATIONS.contains(&token.text));
    }

    /// The signs of the list that stand here, as `(first, end, entry)`, the
    /// longest first. `marked` tells at which tokens a mark of the file begins.
    pub fn signs(
        &self,
        list: &Shapes<'a>,
        marked: &[usize],
        operators: &[bool],
    ) -> Vec<(usize, usize, usize)> {
        let mut found = Vec::new();
        for first in 0..self.said {
            if !self.may_begin(first, marked, operators) {
                continue;
            }
            let Some(shapes) = list.by_first.get(self.text(first)) else {
                continue;
            };
            for (shape, entry) in shapes {
                let end = first + shape.len();
                let stands_here = end <= self.said
                    && shape
                        .iter()
                        .enumerate()
                        .all(|(offset, sign)| self.text(first + offset) == *sign);
                // A diameter named d must not name the differential itself.
                if stands_here
                    && !(operators.get(first) == Some(&true) && end == first + 1)
                    && self.is_run(first, end)
                {
                    found.push((first, end, *entry));
                }
            }
        }
        found.sort_by_key(|&(first, end, _)| (std::cmp::Reverse(end - first), first));
        found
    }

    fn may_begin(&self, first: usize, marked: &[usize], operators: &[bool]) -> bool {
        let token = &self.tokens[first];
        let text = token.text;
        if token.role == Role::Hidden
            || JOINTS.contains(&text)
            || RELATIONS.contains(&text)
            || matches!(
                text,
                "{" | "}" | "^" | "_" | "'" | ")" | "]" | "&" | "+" | "-"
            )
            || text.starts_with(r"\right")
            || text.starts_with(r"\end")
            || words_length(text).is_some()
        {
            return false;
        }
        let Some(before) = first.checked_sub(1) else {
            return true;
        };
        if self.follows_change(before) && operators.get(before) != Some(&true) {
            return false;
        }
        // A bare argument, as the `2` of `x^2`, can carry no name of its own,
        // unless the file has marked it and so put it in braces.
        if self.text(before) == "{" && !marked.contains(&first) {
            let open = &self.tokens[before];
            let bare = (open.start, open.end) == (token.start, token.start);
            // A lone T as a power is the transpose, even with braces.
            let transpose = text == "T"
                && before > 0
                && self.text(before - 1) == "^"
                && self.text(first + 1) == "}"
                && !self.is_number(self.tokens[before - 1].head..before - 1);
            if bare || transpose {
                return false;
            }
        }
        true
    }

    /// Whether a piece is `e`, a number, or a bracket with one, as in `(1 + r)`. A matrix is not.
    fn is_number(&self, piece: Range<usize>) -> bool {
        let mut signs = piece.clone();
        self.text(piece.start) == "e" && piece.len() == 1
            || signs.any(|at| {
                let is_index = at > 0 && matches!(self.text(at - 1), "{" | "_");
                !is_index
                    && self
                        .text(at)
                        .starts_with(|sign: char| sign.is_ascii_digit())
            })
    }

    /// Match the two differentials of a quotient. Its variables have their
    /// own names. A lone differential or a change like Delta T still does not.
    pub(super) fn differentials(&self) -> Vec<bool> {
        // A differential can also be an upright d. Keep the token just
        // before the variable, even when the d itself is inside braces.
        let operator = |at: usize| match self.text(at) {
            "d" => Some(("d", at)),
            r"\partial" => Some((r"\partial", at)),
            r"\mathrm"
                if self.text(at + 1) == "{"
                    && self.text(at + 2) == "d"
                    && self.text(at + 3) == "}" =>
            {
                Some(("d", at + 3))
            }
            text if text
                .strip_prefix(r"\text")
                .is_some_and(|body| body.trim_start().starts_with("{d}")) =>
            {
                Some(("d", at))
            }
            _ => None,
        };
        let mut operators = vec![false; self.said];
        for below in 2..self.said {
            let end = match self.text(below - 1) {
                "/" => below - 1,
                "{" if self.text(below - 2) == "}" => below - 2,
                _ => continue,
            };
            let Some((sign, last)) = operator(below) else {
                continue;
            };
            if last + 1 >= self.said
                || JOINTS.contains(&self.text(last + 1))
                || RELATIONS.contains(&self.text(last + 1))
                || !self
                    .text(last + 1)
                    .starts_with(|ch: char| ch.is_alphabetic() || ch == '\\')
            {
                continue;
            }
            let depth = self.depth(below);
            let above = (0..end)
                .rev()
                .take_while(|&at| {
                    let text = self.text(at);
                    self.depth(at) >= depth
                        && (self.depth(at) > depth
                            || !matches!(text, "+" | "-" | "&")
                                && !JOINTS.contains(&text)
                                && !RELATIONS.contains(&text))
                })
                .filter(|&at| self.depth(at) == depth)
                .find_map(|at| operator(at).filter(|(top, _)| *top == sign));
            let Some((_, above)) = above.filter(|&(_, at)| at < end) else {
                continue;
            };
            operators[above] = true;
            operators[last] = true;
            if self.text(above + 1) == "^"
                && let Some(close) = (above + 3..end).find(|&at| self.depth(at) == depth)
            {
                operators[close] = true;
            }
        }
        operators
    }

    /// Whether a `d` with a power begins a derivative: something like `dx` is below it then.
    /// Otherwise it is a diameter.
    fn is_over_change(&self, change: usize) -> bool {
        let depth = self.depth(change);
        let below = (change + 1..self.tokens.len()).find_map(|at| {
            if self.depth(at) < depth {
                let is_fraction = self.text(at) == "}" && self.text(at + 1) == "{";
                return Some(is_fraction.then_some(at + 2));
            }
            (self.depth(at) == depth && self.text(at) == "/").then_some(Some(at + 1))
        });
        below.flatten().is_some_and(|below| {
            let along = self.text(below + 1);
            self.text(below) == "d"
                && !JOINTS.contains(&along)
                && !RELATIONS.contains(&along)
                && along.starts_with(|sign: char| sign == '\\' || sign.is_alphabetic())
        })
    }

    /// The order of a derivative belongs to the differential. Both d^2 and d^{2} have
    /// braces by now. Look back to the opening one at the same depth.
    fn follows_change(&self, before: usize) -> bool {
        let mut at = before;
        if self.text(at) == "}"
            && let Some(open) = self.tokens[..at]
                .iter()
                .rposition(|token| token.depth <= self.depth(at))
            && open >= 2
            && self.text(open) == "{"
            && self.text(open - 1) == "^"
        {
            at = open - 2;
        }
        let sign = self.text(at);
        // With a power the others are mostly a deflection, a thickness or an operator.
        let is_change = CHANGING.contains(&sign)
            && (at == before || sign == r"\partial" || sign == "d" && self.is_over_change(at));
        // A text command and its power are read as one token.
        is_change
            || sign
                .strip_prefix(r"\text")
                .is_some_and(|body| body.trim_start().starts_with("{d}"))
            || at >= 3
                && self.text(at - 3) == r"\mathrm"
                && self.text(at - 2) == "{"
                && self.text(at - 1) == "d"
                && sign == "}"
    }

    /// Whether the tokens `first..end` are a piece by themselves.
    fn is_run(&self, first: usize, end: usize) -> bool {
        let depth = self.depth(first);
        let top = self.tokens[first].role == Role::Top;
        for last in first..end {
            let text = self.text(last);
            if self.depth(last) < depth
                || text == "&" && self.depth(last) == depth
                || top && RELATIONS.contains(&text)
            {
                return false;
            }
        }
        let (last, next) = (self.text(end - 1), self.text(end));
        !(self.depth(end - 1).max(self.depth(end)) > depth
            || matches!(next, "{" | "_" | "'")
            || JOINTS.contains(&last)
            || matches!(last, "+" | "-")
            || next == "^"
                && (self.tokens[end].head != first
                    || BIG_OPERATORS.contains(&self.text(first))
                    || matches!(self.text(end + 2), "*" | r"\ast" | r"\prime"))
            || end == first + 1
                && CHANGING.contains(&self.text(first))
                && !next.is_empty()
                && !BOUND.contains(&next)
                && !JOINTS.contains(&next)
                && !RELATIONS.contains(&next)
                && !matches!(next, "+" | "-"))
    }
}

/// The signs of the list, by their first token.
#[derive(Default)]
pub(super) struct Shapes<'a> {
    by_first: HashMap<&'a str, Vec<(Vec<&'a str>, usize)>>,
}

impl<'a> Shapes<'a> {
    /// A later line of the list for the same sign takes its place.
    pub fn insert(&mut self, shape: Vec<&'a str>, entry: usize) {
        let Some(&first) = shape.first() else {
            return;
        };
        let shapes = self.by_first.entry(first).or_default();
        match shapes.iter_mut().find(|(other, _)| *other == shape) {
            Some(same) => same.1 = entry,
            None => shapes.push((shape, entry)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.by_first.is_empty()
    }
}

/// The tokens by which two formulas are the same.
pub(super) fn plain(source: &str) -> Vec<&str> {
    let mut key = Vec::new();
    push_plain(source, 0, source.len(), &mut key);
    key
}

/// The plain tokens of `source[from..to]`: commands and single characters,
/// without spaces and without the `>` at the start of a line.
fn push_plain<'a>(source: &'a str, from: usize, to: usize, key: &mut Vec<&'a str>) {
    let text = source.get(from..to).unwrap_or_default();
    let mut at = 0;
    while let Some(character) = text[at..].chars().next() {
        let rest = &text[at..];
        let mut length = character.len_utf8();
        if character.is_whitespace() {
            length = space_length(rest).unwrap_or(length);
        } else {
            if character == '\\' {
                length = command_length(rest).unwrap_or(length);
            }
            key.push(&rest[..length]);
        }
        at += length;
    }
}

/// A backslash with its letters or with the one character after it.
fn command_length(rest: &str) -> Option<usize> {
    let letters = rest[1..]
        .bytes()
        .take_while(u8::is_ascii_alphabetic)
        .count();
    if letters > 0 {
        return Some(1 + letters);
    }
    Some(1 + rest[1..].chars().next()?.len_utf8())
}

/// The `>` of a callout at the start of a line, with the line end before it.
pub(super) fn quote_length(rest: &str) -> Option<usize> {
    let after = rest.strip_prefix('\n')?;
    let quoted = after.trim_start_matches([' ', '\t']).strip_prefix('>')?;
    let left = quoted.trim_start_matches([' ', '\t', '>']);
    Some(rest.len() - left.len())
}

/// A run of spaces, with the `>` of a callout at the start of its lines.
fn space_length(rest: &str) -> Option<usize> {
    let mut at = 0;
    while let Some(character) = rest[at..].chars().next() {
        if let Some(quote) = quote_length(&rest[at..]) {
            at += quote;
        } else if character.is_whitespace() {
            at += character.len_utf8();
        } else {
            break;
        }
    }
    (at > 0).then_some(at)
}

/// The length of a mark's opening `@name{`, and its name.
fn mark_opening(rest: &str) -> Option<(usize, &str)> {
    let after = rest.strip_prefix('@')?;
    let first = after.chars().next()?;
    let length = if first.is_alphabetic() {
        after
            .find(|character: char| {
                !(character.is_alphanumeric()
                    || matches!(character, '_' | '-' | '\u{300}'..='\u{36f}'))
            })
            .unwrap_or(after.len())
    } else {
        after
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(after.len())
    };
    let name = &after[..length];
    (length > 0 && after[length..].starts_with('{')).then_some((length + 2, name))
}

/// The length of a command whose argument is words, such as `\text{…}`, with
/// the power of a unit.
fn words_length(rest: &str) -> Option<usize> {
    let after = rest.strip_prefix('\\')?;
    let mut at = if let Some(tail) = after.strip_prefix("text") {
        if tail.starts_with("style") || tail.starts_with("color") {
            return None;
        }
        let more = tail
            .find(|character: char| !(character.is_alphanumeric() || character == '_'))
            .unwrap_or(tail.len());
        "text".len() + more
    } else {
        ["mbox", "tag", "label", "url", "href", "ce", "pu"]
            .iter()
            .find(|name| after.starts_with(*name))?
            .len()
    };
    at += usize::from(after[at..].starts_with('*'));
    at = after.len() - after[at..].trim_start().len();
    let mut body = after[at..].strip_prefix('{')?;
    loop {
        let mut characters = body.chars();
        match characters.next()? {
            '}' => {
                body = characters.as_str();
                break;
            }
            '\\' => {
                characters.next()?;
                body = characters.as_str();
            }
            '{' => {
                let close = characters.as_str().find(['{', '}'])?;
                body = characters.as_str()[close..].strip_prefix('}')?;
            }
            _ => body = characters.as_str(),
        }
    }
    let power = body.trim_start().strip_prefix('^').and_then(|power| {
        let power = power.trim_start();
        let mut characters = power.chars();
        match characters.next()? {
            digit if digit.is_ascii_digit() => Some(characters.as_str()),
            '{' => {
                let rest = characters.as_str();
                let close = rest.find(['{', '}', '@'])?;
                rest[close..].strip_prefix('}')
            }
            _ => None,
        }
    });
    Some(rest.len() - power.unwrap_or(body).len())
}

/// The length of the token at the start of `rest`, which is not a mark and not
/// empty.
fn token_length(rest: &str) -> usize {
    let first = rest.chars().next().map_or(0, char::len_utf8);
    if rest.starts_with('\\') {
        return backslash_length(rest).unwrap_or(first);
    }
    if rest.starts_with('%') {
        return rest.find('\n').unwrap_or(rest.len());
    }
    if rest.starts_with(|character: char| character.is_ascii_digit()) {
        let mut at = digits(rest);
        while let Some(more) = rest[at..].strip_prefix('.').map(digits) {
            if more == 0 {
                break;
            }
            at += 1 + more;
        }
        return at;
    }
    space_length(rest).unwrap_or(first)
}

fn digits(text: &str) -> usize {
    text.bytes().take_while(u8::is_ascii_digit).count()
}

fn backslash_length(rest: &str) -> Option<usize> {
    if let Some(length) = words_length(rest) {
        return Some(length);
    }
    let after = &rest[1..];
    let skip_space = |text: &str| rest.len() - text.trim_start().len();
    // `\begin{…}` and `\end{…}`, `\operatorname{…}`: the name belongs to them.
    let named = |command: &str, star: bool| {
        let mut tail = after.strip_prefix(command)?;
        if star {
            tail = tail.strip_prefix('*').unwrap_or(tail);
        }
        let body = tail.trim_start().strip_prefix('{')?;
        let close = body.find(['{', '}'])?;
        body[close..]
            .starts_with('}')
            .then(|| rest.len() - body.len() + close + 1)
    };
    if let Some(length) = named("begin", false).or_else(|| named("end", false)) {
        return Some(length);
    }
    let bracketed = |from: usize| {
        let body = rest[from..].trim_start().strip_prefix('[')?;
        let close = body.find(']')?;
        Some(rest.len() - body.len() + close + 1)
    };
    if after.starts_with("sqrt")
        && let Some(length) = bracketed("\\sqrt".len())
    {
        return Some(length);
    }
    if let Some(length) = named("operatorname", true) {
        return Some(length);
    }
    if after.starts_with('\\') {
        return Some(bracketed(2).unwrap_or(2));
    }
    let letters = after.bytes().take_while(u8::is_ascii_alphabetic).count();
    let name = &after[..letters];
    if matches!(name, "left" | "right") || is_big(name) {
        // The delimiter belongs to the command.
        let at = skip_space(&rest[1 + letters..]);
        let delimiter = &rest[at..];
        let length = if delimiter.starts_with('\\') {
            command_length(delimiter)
        } else {
            delimiter.chars().next().map(char::len_utf8)
        };
        if let Some(length) = length {
            return Some(at + length);
        }
    }
    command_length(rest)
}

/// `\big`, `\Bigg`, `\bigl` and their like.
fn is_big(name: &str) -> bool {
    let Some(tail) = name
        .strip_prefix("big")
        .or_else(|| name.strip_prefix("Big"))
    else {
        return false;
    };
    let tail = tail.strip_prefix('g').unwrap_or(tail);
    matches!(tail, "" | "l" | "r" | "m")
}

/// A token of `\big(` is its delimiter.
fn without_big(token: &str) -> &str {
    let Some(after) = token.strip_prefix('\\') else {
        return token;
    };
    let letters = after.bytes().take_while(u8::is_ascii_alphabetic).count();
    if is_big(&after[..letters]) {
        after[letters..].trim_start()
    } else {
        token
    }
}

/// Spaces and what else does not count.
fn is_layout(token: &str) -> bool {
    let mut characters = token.chars();
    match characters.next() {
        Some(first) if first.is_whitespace() => {
            characters.all(|character| character.is_whitespace() || character == '>')
        }
        Some('%') => true,
        _ => matches!(
            token,
            r"\,"
                | r"\;"
                | r"\:"
                | r"\!"
                | r"\ "
                | "~"
                | r"\quad"
                | r"\qquad"
                | r"\displaystyle"
                | r"\textstyle"
                | r"\scriptstyle"
                | r"\limits"
                | r"\nolimits"
                | r"\nonumber"
                | r"\notag"
        ),
    }
}

fn opens(token: &str) -> Option<Closer> {
    if token.starts_with('{') {
        Some(Closer::Brace)
    } else if token.starts_with(['(', '[']) {
        Some(Closer::Parenthesis)
    } else if begins_with_command(token, r"\left") {
        Some(Closer::Right)
    } else if token.starts_with(r"\begin") {
        Some(Closer::End)
    } else {
        None
    }
}

fn closes(token: &str) -> Option<Closer> {
    if token.starts_with('}') {
        Some(Closer::Brace)
    } else if token.starts_with([')', ']']) {
        Some(Closer::Parenthesis)
    } else if begins_with_command(token, r"\right") {
        Some(Closer::Right)
    } else if begins_with_command(token, r"\end") {
        Some(Closer::End)
    } else {
        None
    }
}

fn begins_with_command(token: &str, command: &str) -> bool {
    token
        .strip_prefix(command)
        .is_some_and(|rest| !rest.starts_with(|character: char| character.is_ascii_alphabetic()))
}

/// The roles of the arguments of a command.
fn arguments(token: &str) -> &'static [Role] {
    use Role::{Hidden, Inner, Top};
    let name = match token.find('[') {
        Some(at) if at > 0 => token[..at].trim_end(),
        _ => token,
    };
    match name {
        r"\sqrt" => &[Inner],
        r"\boxed" | r"\cancel" | r"\bcancel" | r"\xcancel" | r"\underbrace" | r"\overbrace" => {
            &[Top]
        }
        r"\cancelto" => &[Top, Top],
        r"\textcolor" => &[Hidden, Top],
        r"\color" | "_" => &[Hidden],
        "^" => &[Inner],
        r"\frac" | r"\dfrac" | r"\tfrac" | r"\cfrac" | r"\binom" => &[Inner, Inner],
        r"\dot" | r"\ddot" | r"\bar" | r"\hat" | r"\tilde" | r"\vec" | r"\overline"
        | r"\underline" | r"\widehat" | r"\widetilde" | r"\mathrm" | r"\mathbf" | r"\mathit"
        | r"\mathcal" | r"\mathbb" | r"\boldsymbol" | r"\bm" => &[Hidden],
        _ => &[],
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Closer {
    Nothing,
    Brace,
    Parenthesis,
    Right,
    End,
    /// The one token that is the argument of a command without braces.
    One,
    Mark,
}

struct Level {
    role: Role,
    arguments: VecDeque<Role>,
    base: usize,
    depth: u32,
}

impl Level {
    fn top() -> Self {
        Self {
            role: Role::Top,
            arguments: VecDeque::new(),
            base: 0,
            depth: 0,
        }
    }

    fn inside(&self, role: Role) -> Self {
        let role = match (self.role, role) {
            (Role::Hidden, _) | (_, Role::Hidden) => Role::Hidden,
            (Role::Top, Role::Top) => Role::Top,
            _ => Role::Inner,
        };
        Self {
            role,
            arguments: VecDeque::new(),
            base: 0,
            depth: self.depth + 1,
        }
    }
}

struct Open<'a> {
    closer: Closer,
    level: usize,
    /// Of a mark: its first token, its name and where it begins.
    mark: Option<(usize, &'a str, usize)>,
}

struct Reader<'a> {
    rows: Vec<TexRow<'a>>,
    levels: Vec<Level>,
    stack: Vec<Open<'a>>,
}

impl<'a> Reader<'a> {
    fn new_statement(&mut self) {
        self.levels.clear();
        self.levels.push(Level::top());
        self.stack.clear();
        self.stack.push(Open {
            closer: Closer::Nothing,
            level: 0,
            mark: None,
        });
    }

    fn level(&self) -> usize {
        self.stack.last().map_or(0, |open| open.level)
    }

    fn closer(&self) -> Closer {
        self.stack
            .last()
            .map_or(Closer::Nothing, |open| open.closer)
    }

    fn add(&mut self, text: &'a str, start: usize, end: usize) {
        let level = &self.levels[self.level()];
        let token = Token {
            text,
            start,
            end,
            depth: level.depth,
            role: level.role,
            head: usize::MAX,
        };
        if let Some(row) = self.rows.last_mut() {
            row.tokens.push(token);
        }
    }

    fn open(&mut self, closer: Closer, role: Role, outer: usize) {
        let level = self.levels[outer].inside(role);
        self.levels.push(level);
        self.stack.push(Open {
            closer,
            level: self.levels.len() - 1,
            mark: None,
        });
    }

    fn row_length(&self) -> usize {
        self.rows.last().map_or(0, |row| row.tokens.len())
    }
}

/// The rows of a formula. `None` when a mark is not closed around one piece of
/// one row.
pub(super) fn parse(source: &str) -> Option<Vec<TexRow<'_>>> {
    let table = table_head(source);
    let mut at = table.unwrap_or(0);
    let mut reader = Reader {
        rows: vec![TexRow::new(0, at, source.len())],
        levels: Vec::new(),
        stack: Vec::new(),
    };
    reader.new_statement();
    while at < source.len() {
        let rest = &source[at..];
        let start = at;
        if let Some((length, name)) = mark_opening(rest) {
            let first = reader.row_length();
            let level = reader.level();
            reader.stack.push(Open {
                closer: Closer::Mark,
                level,
                mark: Some((first, name, start)),
            });
            at += length;
            continue;
        }
        let length = token_length(rest);
        let mut text = without_big(&rest[..length]);
        at += length;
        if text.is_empty() || is_layout(text) {
            continue;
        }
        let outer = reader.level();
        // `\frac12` is one half.
        if text.starts_with(|character: char| character.is_ascii_digit())
            && !reader.levels[outer].arguments.is_empty()
        {
            text = &text[..1];
            at = start + 1;
        }
        let end = at;
        let (opened, closed) = (opens(text), closes(text));
        let cut = text == "&"
            || text.starts_with(r"\\")
            || closed.is_some_and(|closer| closer != Closer::Parenthesis);
        while cut && reader.closer() == Closer::Parenthesis {
            reader.stack.pop();
        }
        if cut && reader.closer() == Closer::Mark {
            let (first, name, begun) = reader.stack.pop()?.mark?;
            if text != "}" {
                return None;
            }
            let length = reader.row_length();
            reader.rows.last_mut()?.marks.push(RawMark {
                first,
                end: length,
                name,
                opened: begun,
                closed: end,
            });
            continue;
        }
        if reader.stack.len() == 1 && text.starts_with(r"\\") {
            reader.rows.last_mut()?.end = start;
            reader.rows.push(TexRow::new(end, end, source.len()));
            reader.new_statement();
            continue;
        }
        if reader.stack.len() == 1 && table.is_some() && closed == Some(Closer::End) {
            break;
        }
        // `x^2` is read as `x^{2}`.
        let outer = reader.level();
        if text != "{"
            && let Some(role) = reader.levels[outer].arguments.pop_front()
        {
            reader.add("{", start, start);
            reader.open(Closer::One, role, outer);
        }
        let current = reader.level();
        if closed.is_some_and(|closer| reader.closer() == closer) {
            reader.stack.pop();
        }
        let head = reader.levels[current].base;
        let takes_argument = text == "{" && !reader.levels[current].arguments.is_empty();
        if text != "^" && !(closed.is_some() || matches!(text, "_" | "'") || takes_argument) {
            reader.levels[current].base = reader.row_length();
        }
        let unknown = text == "{"
            && reader.levels[current].arguments.is_empty()
            && reader
                .rows
                .last()
                .and_then(|row| row.tokens.last())
                .is_some_and(|last| is_command_word(last.text));
        reader.add(text, start, end);
        if text == "^"
            && let Some(token) = reader.rows.last_mut().and_then(|row| row.tokens.last_mut())
        {
            token.head = head;
        }
        if let Some(closer) = opened {
            let argument = if text == "{" {
                reader.levels[current].arguments.pop_front()
            } else {
                None
            };
            let role = argument.unwrap_or(if unknown || closer == Closer::End {
                Role::Hidden
            } else {
                Role::Inner
            });
            reader.open(closer, role, current);
        } else if closed.is_none() {
            reader.levels[current].arguments = arguments(text).iter().copied().collect();
        }
        while reader.closer() == Closer::One && reader.levels[reader.level()].arguments.is_empty() {
            reader.stack.pop();
            reader.add("}", end, end);
        }
    }
    if reader.stack.iter().any(|open| open.closer == Closer::Mark) {
        return None;
    }
    let mut rows = reader.rows;
    // Nothing after the last `\\`, or an empty line: no row, it belongs to the
    // one above.
    let mut index = rows.len();
    while index > 1 {
        index -= 1;
        let row = &rows[index];
        if row.marks.is_empty()
            && row
                .texts()
                .all(|text| text == "&" || text.starts_with(r"\end"))
        {
            let end = row.end;
            rows[index - 1].end = end;
            rows.remove(index);
        }
    }
    for row in &mut rows {
        row.look();
    }
    Some(rows)
}

fn is_command_word(token: &str) -> bool {
    token
        .strip_prefix('\\')
        .is_some_and(|name| !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphabetic()))
}

/// The `\begin{aligned}` and its like that a formula begins with, if it does:
/// where it ends.
fn table_head(source: &str) -> Option<usize> {
    let trim = |text: &str| {
        text.len()
            - text
                .trim_start_matches(|character: char| character.is_whitespace() || character == '>')
                .len()
    };
    let mut rest = &source[trim(source)..];
    if let Some(after) = rest.strip_prefix(r"\displaystyle") {
        rest = after.trim_start();
    }
    if let Some(after) = rest.strip_prefix(r"\boxed") {
        rest = after.trim_start();
        rest = rest.strip_prefix('{').map_or(rest, str::trim_start);
    }
    let name = rest
        .strip_prefix(r"\begin")?
        .trim_start()
        .strip_prefix('{')?;
    let (name, mut rest) = name.split_once('}')?;
    let name = name.strip_suffix('*').map_or(name, |plain| {
        if matches!(plain, "align" | "alignat" | "gather") {
            plain
        } else {
            name
        }
    });
    if !matches!(
        name,
        "aligned" | "align" | "alignedat" | "alignat" | "split" | "gathered" | "gather"
    ) {
        return None;
    }
    // A column letter and the number of columns.
    if let Some(after) = rest.strip_prefix('[') {
        let mut characters = after.chars();
        if characters
            .next()
            .is_some_and(|letter| letter.is_alphanumeric() || letter == '_')
        {
            rest = characters.as_str().strip_prefix(']').unwrap_or(rest);
        }
    }
    if let Some(after) = rest.strip_prefix('{') {
        let count = digits(after);
        if count > 0 {
            rest = after[count..].strip_prefix('}').unwrap_or(rest);
        }
    }
    Some(source.len() - rest.len())
}

/// Puts braces round a mark that stands as the argument of a command, as in
/// `x^@a{2}`, so that the mark is around the argument alone.
pub(super) fn loosen(source: &str) -> Cow<'_, str> {
    if !source.contains('@') {
        return Cow::Borrowed(source);
    }
    // Where to put the braces, in order.
    let mut braces = Vec::new();
    let mut open = Vec::new();
    let mut at = 0;
    while let Some(character) = source[at..].chars().next() {
        let rest = &source[at..];
        if let Some((length, _)) = mark_opening(rest) {
            let argument = is_argument(&source[..at]);
            if argument {
                braces.push((at, '{'));
            }
            open.push(Some(argument));
            at += length;
            continue;
        }
        if character == '\\' {
            at += command_length(rest).unwrap_or(1);
            continue;
        }
        if character == '{' {
            open.push(None);
        } else if character == '}' && open.pop() == Some(Some(true)) {
            braces.push((at + 1, '}'));
        }
        at += character.len_utf8();
    }
    if braces.is_empty() {
        return Cow::Borrowed(source);
    }
    let mut loose = String::with_capacity(source.len() + braces.len());
    let mut from = 0;
    for (place, brace) in braces {
        loose.push_str(&source[from..place]);
        loose.push(brace);
        from = place;
    }
    loose.push_str(&source[from..]);
    Cow::Owned(loose)
}

/// Whether what follows `before` is an argument of `^`, `_`, a root or a
/// fraction.
fn is_argument(before: &str) -> bool {
    let before = before.trim_end();
    let ends_with_fraction = |text: &str| {
        let text = text.trim_end();
        [r"\frac", r"\dfrac", r"\tfrac", r"\cfrac"]
            .iter()
            .any(|command| text.ends_with(command))
    };
    if before.ends_with(['^', '_']) || before.ends_with(r"\sqrt") || ends_with_fraction(before) {
        return true;
    }
    // The second argument of a fraction.
    if let Some(digit) = before.strip_suffix(|character: char| character.is_ascii_digit()) {
        return ends_with_fraction(digit);
    }
    if !before.ends_with('}') {
        return false;
    }
    let mut depth = 0;
    for (at, byte) in before.bytes().enumerate().rev() {
        match byte {
            b'}' => depth += 1,
            b'{' => {
                depth -= 1;
                if depth == 0 {
                    return ends_with_fraction(&before[..at]);
                }
            }
            _ => {}
        }
    }
    false
}
