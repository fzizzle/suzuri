//! A formula as a row of signs, whether it stands in a note as LaTeX or is typed in one line.
//! What one hand writes and another leaves out is gone: spaces, the braces of a fraction, brackets
//! round a single term, the limits of a sum.

#[derive(Clone, Copy, PartialEq)]
pub enum Reading {
    Note,
    Typed,
    /// With what the others leave out although it can make another formula: the limits of a sum,
    /// the bar on a letter, a command that nobody here knows.
    Exact,
}

/// Commands that say how a formula looks and not what it says.
const LOOKS: [&str; 34] = [
    "vec",
    "mathbf",
    "boldsymbol",
    "bm",
    "mathrm",
    "mathit",
    "mathsf",
    "operatorname",
    "cancel",
    "bcancel",
    "xcancel",
    "boxed",
    "displaystyle",
    "textstyle",
    "scriptstyle",
    "scriptscriptstyle",
    "limits",
    "nolimits",
    "middle",
    "big",
    "bigl",
    "bigr",
    "Big",
    "Bigl",
    "Bigr",
    "bigg",
    "Bigg",
    "biggl",
    "biggr",
    "Biggl",
    "Biggr",
    "nonumber",
    "notag",
    "strut",
];

#[derive(Clone, Copy, Debug)]
struct Sign {
    sign: char,
    /// `^` or `_` when it is written above or below the sign before it: L³ is not L₃.
    hung: Option<char>,
    /// How many brackets, fractions and indices it stands in.
    level: u8,
}

/// Between two formulas in one: a new row, or a gap.
const BREAK: char = '\n';
const FUNCTIONS: [&str; 11] = [
    "cos", "sin", "tan", "log", "ln", "exp", "max", "min", "det", "lim", "arg",
];
/// Named as in LaTeX, and typed by the same name without the stroke. Longer names first.
const NAMES: [(&str, char); 52] = [
    ("varepsilon", 'ε'),
    ("vartheta", 'θ'),
    ("epsilon", 'ε'),
    ("upsilon", 'υ'),
    ("omicron", 'ο'),
    ("partial", '∂'),
    ("lambda", 'λ'),
    ("varphi", 'φ'),
    ("approx", '≈'),
    ("alpha", 'α'),
    ("gamma", 'γ'),
    ("delta", 'δ'),
    ("theta", 'θ'),
    ("kappa", 'κ'),
    ("sigma", 'σ'),
    ("omega", 'ω'),
    ("infty", '∞'),
    ("nabla", '∇'),
    ("times", '×'),
    ("Gamma", 'Γ'),
    ("Delta", 'Δ'),
    ("Theta", 'Θ'),
    ("Lambda", 'Λ'),
    ("Sigma", 'Σ'),
    ("Omega", 'Ω'),
    ("beta", 'β'),
    ("zeta", 'ζ'),
    ("iota", 'ι'),
    ("cdot", '×'),
    ("prod", '∏'),
    ("sqrt", '√'),
    ("leq", '≤'),
    ("geq", '≥'),
    ("neq", '≠'),
    ("mid", '|'),
    ("ell", 'l'),
    ("sum", '∑'),
    ("int", '∫'),
    ("eta", 'η'),
    ("rho", 'ρ'),
    ("tau", 'τ'),
    ("phi", 'φ'),
    ("chi", 'χ'),
    ("psi", 'ψ'),
    ("Phi", 'Φ'),
    ("Psi", 'Ψ'),
    ("le", '≤'),
    ("ge", '≥'),
    ("mu", 'μ'),
    ("nu", 'ν'),
    ("xi", 'ξ'),
    ("pi", 'π'),
];

/// The sign that a word names in LaTeX, if it is a letter of Greek.
pub fn greek(word: &str) -> Option<char> {
    NAMES.iter().find_map(|(name, sign)| {
        (*name == word && matches!(sign, 'α'..='ω' | 'Α'..='Ω')).then_some(*sign)
    })
}

/// Whether a word names a sign of a formula, be it also a word of its own, as "sum" is.
pub fn is_name(word: &str) -> bool {
    NAMES.iter().any(|(name, _)| *name == word) || FUNCTIONS.contains(&word)
}

fn named(name: &str) -> Option<char> {
    let function = || {
        let place = FUNCTIONS.iter().position(|function| *function == name)?;
        char::from_u32(0xe100 + place as u32)
    };
    NAMES
        .iter()
        .find_map(|(known, sign)| (*known == name).then_some(*sign))
        .or_else(function)
}

/// A sign of its own for a command that is not in the lists.
fn unknown(name: &str) -> char {
    let place = name.bytes().fold(5381u32, |place, letter| {
        place.wrapping_mul(33) ^ u32::from(letter)
    });
    char::from_u32(0xf_0000 + place % 0xfff0).unwrap_or('?')
}

struct Reader<'a> {
    rest: &'a str,
    reading: Reading,
    signs: Vec<Sign>,
    level: u8,
    /// How many groups and arguments are being read, one inside the other.
    depth: usize,
}

/// No formula of a note is as deep or as long. What is more is left out.
const DEEPEST: usize = 64;
const LONGEST: usize = 4096;

impl Reader<'_> {
    fn put(&mut self, sign: char) {
        self.signs.push(Sign {
            sign,
            hung: None,
            level: self.level,
        });
    }

    fn take(&mut self, start: &str) -> bool {
        let rest = self.rest.strip_prefix(start);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn step(&mut self) {
        let Some(next) = self.rest.chars().next() else {
            return;
        };
        if self.reading == Reading::Typed && next.is_ascii_alphabetic() && self.typed_name() {
            return;
        }
        self.rest = &self.rest[next.len_utf8()..];
        match next {
            '\\' => self.command(),
            '{' | '^' | '_' | '√' if self.depth >= DEEPEST => {}
            '{' => self.until('}'),
            '^' | '_' => self.script(next),
            '√' => self.root(),
            '(' | '[' => {
                self.put('(');
                self.level = self.level.saturating_add(1);
            }
            ')' | ']' => {
                self.level = self.level.saturating_sub(1);
                self.put(')');
            }
            '/' => {
                self.open_numerator();
                self.put('/');
                if self.reading == Reading::Typed && self.rest.trim_start().starts_with('(') {
                    self.argument(false);
                }
            }
            '\'' | '’' => self.put('′'),
            '−' => self.put('-'),
            '²' | '³' => self.signs.push(Sign {
                sign: if next == '²' { '2' } else { '3' },
                hung: Some('^'),
                level: self.level.saturating_add(1),
            }),
            '*' | '·' => {}
            '<' if self.take("=") => self.put('≤'),
            '>' if self.take("=") => self.put('≥'),
            '&' | '$' | '}' | '~' => {}
            // The end of the sentence.
            '.' if self.reading == Reading::Exact
                && !self.rest.starts_with(|next: char| next.is_ascii_digit()) => {}
            _ if next.is_whitespace() => {}
            _ => self.put(next),
        }
    }

    /// `lambda1` is λ₁. Two letters name a sign only when they stand alone.
    fn typed_name(&mut self) -> bool {
        let is_after_letter = self
            .signs
            .last()
            .is_some_and(|sign| sign.sign.is_alphabetic());
        let names = NAMES.iter().map(|(name, _)| *name).chain(FUNCTIONS);
        for name in names {
            let Some(rest) = self.rest.strip_prefix(name) else {
                continue;
            };
            let is_before_letter = rest.starts_with(|next: char| next.is_ascii_alphabetic());
            if name.len() == 2 && (is_after_letter || is_before_letter) {
                continue;
            }
            self.rest = rest;
            self.name(name);
            return true;
        }
        false
    }

    fn name(&mut self, name: &str) {
        match named(name) {
            Some('√') => self.root(),
            // Written by one hand and left out by another.
            Some('×') => {}
            Some(sign) => self.put(sign),
            None if self.reading == Reading::Exact && !LOOKS.contains(&name) => {
                self.put(unknown(name))
            }
            // An accent, or a font: what stands in it is read as it is.
            None => {}
        }
    }

    fn command(&mut self) {
        if self.depth >= DEEPEST {
            return;
        }
        let letters = self
            .rest
            .find(|next: char| !next.is_ascii_alphabetic())
            .unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(letters);
        self.rest = rest;
        match name {
            "" if self.take("\\") => self.new_row(),
            "" if self.take("{") => self.put('{'),
            "" if self.take("}") => self.put('}'),
            // A space.
            "" => {
                let mut rest = self.rest.chars();
                rest.next();
                self.rest = rest.as_str();
            }
            "begin" | "end" => self.skip_group(),
            // The number of a formula, the reason over a stroke, a colour.
            "tag" | "label" | "cancelto" | "color" | "textcolor" | "class" | "htmlClass" => {
                self.take("*");
                self.skip_group();
            }
            "text" => {
                self.skip_group();
                self.put(BREAK);
            }
            "quad" | "qquad" => self.put(BREAK),
            "left" | "right" => {
                self.take(".");
            }
            "frac" | "dfrac" | "tfrac" => {
                self.argument(false);
                self.put('/');
                self.argument(false);
            }
            "dot" | "ddot" => {
                self.argument(false);
                for _ in 0..name.len() - 2 {
                    self.put('′');
                }
            }
            _ => self.name(name),
        }
    }

    /// A row that begins with an equals sign goes on with the one above it.
    fn new_row(&mut self) {
        // Room between two rows, as in `\\\\[4pt]`.
        if let Some((room, rest)) = self
            .rest
            .strip_prefix('[')
            .and_then(|rest| rest.split_once(']'))
            && room.starts_with(|first: char| first.is_ascii_digit() || first == '.')
            && room.ends_with(['t', 'm', 'x'])
        {
            self.rest = rest;
        }
        let rest = self
            .rest
            .trim_start_matches(|next: char| next == '&' || next.is_whitespace());
        if !rest.starts_with('=') {
            self.put(BREAK);
        }
    }

    fn skip_group(&mut self) {
        let group = self.rest.trim_start();
        if !group.starts_with('{') {
            return;
        }
        let mut depth = 0usize;
        let mut is_escaped = false;
        let end = group.char_indices().find_map(|(at, letter)| {
            match letter {
                _ if is_escaped => {
                    is_escaped = false;
                    return None;
                }
                '\\' => is_escaped = true,
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            (depth == 0).then_some(at + 1)
        });
        self.rest = end.and_then(|end| group.get(end..)).unwrap_or_default();
    }

    fn until(&mut self, end: char) {
        let level = self.level;
        self.depth += 1;
        while !self.rest.is_empty() && !(self.level <= level && self.rest.starts_with(end)) {
            self.step();
        }
        let rest = self.rest.strip_prefix(end);
        self.rest = rest.unwrap_or(self.rest);
        self.level = level;
        self.depth -= 1;
    }

    /// Reads what belongs to the sign before it. Its brackets stay only where they say something:
    /// round a sum, or, with `round_product`, round more than one sign.
    fn argument(&mut self, round_product: bool) {
        let start = self.signs.len();
        self.rest = self.rest.trim_start();
        let level = self.level;
        self.level = level.saturating_add(1);
        self.depth += 1;
        if self.take("{") {
            self.until('}');
        } else if self.reading == Reading::Typed && self.take("(") {
            self.until(')');
        } else if self.reading == Reading::Typed
            && self.rest.starts_with(|c: char| c.is_ascii_digit())
        {
            while self.rest.starts_with(|next: char| next.is_ascii_digit()) {
                self.step();
            }
        } else {
            self.step();
        }
        self.level = level;
        self.depth -= 1;
        let needs_brackets = {
            let inner = &self.signs[start.min(self.signs.len())..];
            is_sum(inner) || round_product && inner.len() > 1
        };
        if needs_brackets {
            let bracket = |sign| Sign {
                sign,
                hung: None,
                level: self.level,
            };
            let (open, close) = (bracket('('), bracket(')'));
            self.signs.insert(start, open);
            self.signs.push(close);
        }
    }

    fn root(&mut self) {
        self.put('√');
        self.argument(true);
    }

    fn script(&mut self, mark: char) {
        let start = self.signs.len();
        let has_limits = self
            .signs
            .last()
            .is_some_and(|sign| matches!(sign.sign, '∑' | '∫' | '∏'));
        self.argument(false);
        if has_limits && self.reading != Reading::Exact {
            self.signs.truncate(start);
        } else if let Some(first) = self.signs.get_mut(start) {
            first.hung = Some(mark);
        }
    }

    /// `(E S)/L` is `ES/L`, and `(a + b)/L` is not `a + b/L`.
    fn open_numerator(&mut self) {
        let Some((last, before)) = self.signs.split_last() else {
            return;
        };
        if last.sign != ')' {
            return;
        }
        let Some(open) = before
            .iter()
            .rposition(|sign| sign.sign == '(' && sign.level == last.level)
        else {
            return;
        };
        let is_called = open > 0 && is_letter(before[open - 1].sign);
        if !is_called && !is_sum(&before[open + 1..]) {
            self.signs.pop();
            self.signs.remove(open);
        }
    }
}

fn is_letter(sign: char) -> bool {
    sign.is_alphanumeric() || ('\u{e100}'..'\u{e200}').contains(&sign)
}

fn is_sum(signs: &[Sign]) -> bool {
    let Some((first, rest)) = signs.split_first() else {
        return false;
    };
    let is_wrapped = first.sign == '(' && rest.last().is_some_and(|last| last.sign == ')');
    !is_wrapped
        && rest
            .iter()
            .any(|sign| matches!(sign.sign, '+' | '-') && sign.level <= first.level)
}

fn small(sign: char) -> char {
    sign.to_lowercase().next().unwrap_or(sign)
}

/// The sides of the equations in a formula: `k = F/u = ES/L` is a chain of three.
struct Sides {
    signs: Box<[Sign]>,
    /// The chain each belongs to, and where it starts and ends.
    sides: Box<[(u16, u16, u16)]>,
}

impl Sides {
    fn new(signs: &[Sign], with_indices: bool) -> Self {
        let mut kept = Vec::with_capacity(signs.len());
        let mut sides = Vec::new();
        let (mut chain, mut start) = (0, 0);
        // The level of an index that is left out, and whether it stands in brackets.
        let mut left_out: Option<(u8, bool)> = None;
        for sign in signs {
            if let Some((level, has_brackets)) = left_out {
                if sign.level > level {
                    continue;
                }
                left_out = None;
                if has_brackets {
                    continue;
                }
            }
            if !with_indices && sign.hung == Some('_') {
                let has_brackets = sign.sign == '(';
                let level = sign.level.saturating_sub(u8::from(!has_brackets));
                left_out = Some((level, has_brackets));
                continue;
            }
            if sign.level == 0 && matches!(sign.sign, '=' | ',' | BREAK) {
                if kept.len() > start {
                    sides.push((chain, start as u16, kept.len() as u16));
                }
                start = kept.len();
                chain += u16::from(sign.sign != '=');
            } else {
                kept.push(*sign);
            }
        }
        if kept.len() > start {
            sides.push((chain, start as u16, kept.len() as u16));
        }
        Self {
            signs: kept.into(),
            sides: sides.into(),
        }
    }

    fn side(&self, (_, start, end): (u16, u16, u16)) -> &[Sign] {
        &self.signs[usize::from(start)..usize::from(end)]
    }

    fn read(&self, chain: &[(u16, u16, u16)]) -> Vec<&[Sign]> {
        chain.iter().map(|side| self.side(*side)).collect()
    }

    fn chains(&self) -> impl Iterator<Item = &[(u16, u16, u16)]> {
        self.sides.chunk_by(|(chain, ..), (next, ..)| chain == next)
    }

    /// Each side that was typed is one side of the same chain, whichever comes first. The last may
    /// not be finished yet.
    fn meets(&self, typed: &Sides) -> Option<f32> {
        let asked = typed.chains().max_by_key(|chain| chain.len())?;
        let (last, before) = asked.split_last()?;
        if before.is_empty() {
            let asked = typed.side(*last);
            let sides = self.sides.iter().map(|side| self.side(*side));
            return sides
                .filter_map(|side| within(side, asked))
                .reduce(f32::max);
        }
        self.chains()
            .filter_map(|chain| {
                let side = |asked: &[Sign], may_go_on: bool| {
                    chain
                        .iter()
                        .filter_map(|side| {
                            let side = self.side(*side);
                            if side.len() == asked.len() {
                                same(side, asked)
                            } else if may_go_on && side.len() > asked.len() {
                                same(&side[..asked.len()], asked).map(|_| UNFINISHED)
                            } else {
                                None
                            }
                        })
                        .reduce(f32::max)
                };
                before
                    .iter()
                    .map(|asked| side(typed.side(*asked), false))
                    .chain([side(typed.side(*last), true)])
                    .reduce(|one, other| Some(one?.min(other?)))
                    .flatten()
            })
            .reduce(f32::max)
    }
}

const SAME: f32 = 5.;
const IN_OTHER_LETTERS: f32 = 3.5;
const UNFINISHED: f32 = 2.5;

/// Fewer signs, as in `u = 0`, are the same by chance.
const TELLING: usize = 5;

fn is_same_side(side: &[Sign], other: &[Sign]) -> bool {
    side.len() == other.len()
        && side
            .iter()
            .zip(other)
            .all(|(one, other)| one.sign == other.sign && one.hung == other.hung)
}

fn same(signs: &[Sign], asked: &[Sign]) -> Option<f32> {
    let mut found = SAME;
    for (sign, asked) in signs.iter().zip(asked) {
        if asked.hung.is_some() && asked.hung != sign.hung || small(sign.sign) != small(asked.sign)
        {
            return None;
        }
        if sign.sign != asked.sign {
            found = IN_OTHER_LETTERS;
        }
    }
    Some(found)
}

/// A number and a power are found whole or not at all, and of what stands under a stroke the
/// beginning counts for less.
fn within(side: &[Sign], asked: &[Sign]) -> Option<f32> {
    let (first, last) = (asked.first()?.sign, asked.last()?.sign);
    if asked.len() < 2 {
        return None;
    }
    let has_stroke = asked.iter().any(|sign| sign.sign == '/');
    side.windows(asked.len())
        .enumerate()
        .filter_map(|(start, signs)| {
            let found = same(signs, asked)?;
            let before = start.checked_sub(1).map(|before| side[before]);
            let after = side.get(start + asked.len());
            let is_digit = |sign: &Sign| sign.sign.is_ascii_digit();
            if first.is_ascii_digit() && before.is_some_and(|sign| is_digit(&sign))
                || last.is_ascii_digit() && after.is_some_and(is_digit)
                || after.is_some_and(|sign| sign.hung.is_some())
            {
                return None;
            }
            if has_stroke && after.is_some_and(|sign| is_letter(sign.sign)) {
                return Some(UNFINISHED);
            }
            let is_whole = before.is_none() && after.is_none();
            Some(found + if is_whole { 0.3 } else { 0. })
        })
        .reduce(f32::max)
}

pub struct Formula {
    sides: Sides,
    /// The same without its indices, which many leave out when they ask. None if it has none.
    bare: Option<Sides>,
    /// Which pairs of signs it has, one bit for many of them, to pass over most formulas at once.
    pairs: u64,
}

impl Formula {
    pub fn read(source: &str, reading: Reading) -> Self {
        let mut reader = Reader {
            rest: source,
            reading,
            signs: Vec::new(),
            level: 0,
            depth: 0,
        };
        while !reader.rest.is_empty() && reader.signs.len() < LONGEST {
            reader.step();
        }
        let signs = reader.signs;
        let sides = Sides::new(&signs, true);
        let has_index = reading == Reading::Note && signs.iter().any(|sign| sign.hung == Some('_'));
        let bare = has_index.then(|| Sides::new(&signs, false));
        let pairs = pairs(&sides) | bare.as_ref().map_or(0, pairs);
        Self { sides, bare, pairs }
    }

    /// How well it answers what was typed. Below 3 it only begins like it.
    pub fn meets(&self, typed: &Formula) -> Option<f32> {
        if typed.pairs & self.pairs != typed.pairs {
            return None;
        }
        self.sides.meets(&typed.sides).or_else(|| {
            let found = self.bare.as_ref()?.meets(&typed.sides)?;
            Some((found - 1.).max(UNFINISHED.min(found)))
        })
    }

    /// Whether these signs stand in it side by side, in the same letters.
    pub fn has_all(&self, typed: &Formula) -> bool {
        self.meets(typed)
            .is_some_and(|score| score > IN_OTHER_LETTERS + 0.3)
    }

    /// Whether one of them says what the other says: all sides of one stand in the other in the
    /// same order, sign for sign. Both have to be read exactly.
    pub fn is_same_as(&self, other: &Formula) -> bool {
        self.sides.chains().any(|chain| {
            other.sides.chains().any(|others| {
                let (chain, others) = (self.sides.read(chain), other.sides.read(others));
                let (short, long) = if chain.len() <= others.len() {
                    (chain, others)
                } else {
                    (others, chain)
                };
                let mut rest = long.iter();
                short.len() > 1
                    && short.iter().map(|side| side.len()).sum::<usize>() >= TELLING
                    && short
                        .iter()
                        .all(|side| rest.any(|other| is_same_side(side, other)))
            })
        })
    }

    pub fn is_nothing(&self) -> bool {
        self.sides.signs.is_empty()
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        let bytes = |sides: &Sides| size_of_val(&*sides.signs) + size_of_val(&*sides.sides);
        size_of::<Self>() + bytes(&self.sides) + self.bare.as_ref().map_or(0, bytes)
    }

    /// Too little to be told from other formulas.
    pub fn is_empty(&self) -> bool {
        self.sides.signs.len() < 2
    }

    pub fn has(&self, sign: char) -> bool {
        self.sides.signs.iter().any(|known| known.sign == sign)
    }
}

fn pairs(sides: &Sides) -> u64 {
    sides
        .sides
        .iter()
        .flat_map(|side| sides.side(*side).windows(2))
        .fold(0, |pairs, pair| {
            let [one, next] = [0, 1].map(|place| u32::from(small(pair[place].sign)));
            let bit = one
                .wrapping_mul(31)
                .wrapping_add(next)
                .wrapping_mul(0x9e37_79b9)
                >> 26;
            pairs | 1 << bit
        })
}
