//! Reads a line the way it is typed or said, `E S sqrt2 / L`, and writes it as LaTeX. It says
//! nothing about what it cannot read: that stays as it was typed.

use std::ops::Range;

/// A typed line as LaTeX, with what of it was typed where.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Reading {
    pub latex: String,
    /// Each part before the parts inside it.
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    pub typed: Range<usize>,
    pub latex: Range<usize>,
    /// A place where something is still to come. It takes room but shows nothing.
    pub is_slot: bool,
}

/// What a slot is written as, and something of the same length and size that can be seen.
pub(crate) const SLOT: &str = r"\phantom{0}";
pub(crate) const SEEN_SLOT: &str = r"\mathord{0}";

const GREEK: &[(&str, &str)] = &[
    ("alpha", "α"),
    ("beta", "β"),
    ("gamma", "γ"),
    ("delta", "δ"),
    ("epsilon", "ε"),
    ("zeta", "ζ"),
    ("eta", "η"),
    ("theta", "θ"),
    ("kappa", "κ"),
    ("lambda", "λ"),
    ("mu", "μ"),
    ("nu", "ν"),
    ("xi", "ξ"),
    ("pi", "π"),
    ("rho", "ρ"),
    ("sigma", "σ"),
    ("tau", "τ"),
    ("phi", "φ"),
    ("chi", "χ"),
    ("psi", "ψ"),
    ("omega", "ω"),
    ("Gamma", "Γ"),
    ("Delta", "Δ"),
    ("Theta", "Θ"),
    ("Lambda", "Λ"),
    ("Pi", "Π"),
    ("Sigma", "Σ"),
    ("Phi", "Φ"),
    ("Psi", "Ψ"),
    ("Omega", "Ω"),
];

const FUNCTIONS: &[&str] = &[
    "sin", "cos", "tan", "cot", "sinh", "cosh", "tanh", "arcsin", "arccos", "arctan", "ln", "log",
    "exp", "det", "lim", "min", "max",
];

/// Words that are said for a sign.
const SPOKEN: &[(&str, &str)] = &[
    ("equals", "="),
    ("plus", "+"),
    ("minus", "-"),
    ("times", r"\cdot"),
    ("over", "/"),
    ("squared", "²"),
    ("cubed", "³"),
    ("prime", "'"),
    ("sqrt", "√"),
    ("root", "√"),
    ("int", r"\int"),
    ("integral", r"\int"),
    ("sum", r"\sum"),
    ("partial", r"\partial"),
    ("infinity", r"\infty"),
    ("inf", r"\infty"),
];

const UNITS: &[&str] = &[
    "mm", "cm", "dm", "km", "kg", "Pa", "kPa", "MPa", "GPa", "kN", "MN", "Nm", "Hz", "kHz", "rad",
    "deg", "ms", "kJ", "MJ", "kW", "MW",
];
/// These are also names of quantities, so they are units only where a number ends the line.
const SHORT_UNITS: &[&str] = &["N", "m", "s", "g", "K", "J", "W", "V", "A"];

/// Short words that no product of letters is written as.
const PROSE: &[&str] = &[
    "the", "and", "not", "for", "but", "are", "les", "des", "une",
];

/// `None` for a line that does not read as mathematics.
pub(crate) fn read(line: &str) -> Option<Reading> {
    if line.trim().is_empty() {
        return None;
    }
    if line.contains('\\') {
        return Some(Reading {
            latex: line.to_string(),
            parts: Vec::new(),
        });
    }
    let mut reader = Reader {
        line,
        at: 0,
        unknown_words: 0,
    };
    let nodes = reader.sequence(None)?;
    // One word that is no quantity is a name somebody gave. More of them are prose.
    if reader.unknown_words > 1 {
        return None;
    }
    let mut reading = Reading::default();
    write_all(&nodes, &mut reading);
    Some(reading)
}

/// LaTeX that is still being typed: what is open is closed.
pub(crate) fn closed(latex: &str) -> Option<String> {
    let mut open = 0_usize;
    let mut signs = latex.chars();
    while let Some(sign) = signs.next() {
        match sign {
            '\\' => {
                signs.next();
            }
            '{' => open += 1,
            '}' => open = open.checked_sub(1)?,
            _ => {}
        }
    }
    (open > 0).then(|| format!("{latex}{}", "}".repeat(open)))
}

/// Where the sign is that a formula is lined up by: its first `=`, else its first other relation.
/// What stands in braces, as the `=` under a sum does, is not it.
pub(crate) fn relation(latex: &str) -> Option<Range<usize>> {
    const RELATIONS: &[&str] = &[
        r"\approx",
        r"\equiv",
        r"\simeq",
        r"\sim",
        r"\neq",
        r"\ne",
        r"\leq",
        r"\le",
        r"\geq",
        r"\ge",
        r"\to",
        r"\Rightarrow",
        "<",
        ">",
    ];
    let mut depth = 0_i32;
    let mut other = None;
    let mut at = 0;
    while let Some(sign) = latex[at..].chars().next() {
        let mut length = sign.len_utf8();
        if sign == '\\' {
            let name = latex[at + 1..]
                .find(|sign: char| !sign.is_ascii_alphabetic())
                .unwrap_or(latex.len() - at - 1);
            length = if name > 0 {
                1 + name
            } else {
                1 + latex[at + 1..].chars().next().map_or(0, char::len_utf8)
            };
        }
        let written = at..at + length;
        match &latex[written.clone()] {
            "{" => depth += 1,
            "}" => depth -= 1,
            "=" if depth == 0 => return Some(written),
            sign if depth == 0 && other.is_none() && RELATIONS.contains(&sign) => {
                other = Some(written.clone());
            }
            _ => {}
        }
        at = written.end;
    }
    other
}

#[derive(Clone, Debug)]
struct Node {
    typed: Range<usize>,
    kind: Kind,
}

#[derive(Clone, Debug)]
enum Kind {
    /// A letter, a number, a name.
    Sign(String),
    Number(String),
    /// A sign that a function is called by, which takes a number after it as it is.
    Function(String),
    /// Ends a product.
    Operator(String),
    Slash,
    Slot,
    Brackets {
        open: char,
        close: Option<char>,
        inside: Vec<Node>,
    },
    /// What stood in brackets that the drawing does without.
    Row(Vec<Node>),
    Scripts {
        base: Box<Node>,
        primes: usize,
        below: Option<Box<Node>>,
        above: Option<Box<Node>>,
    },
    Fraction(Box<Node>, Box<Node>),
    Root(Box<Node>),
}

impl Node {
    fn new(typed: Range<usize>, kind: Kind) -> Self {
        Self { typed, kind }
    }

    fn slot(at: usize) -> Self {
        Self::new(at..at, Kind::Slot)
    }

    fn ends_product(&self) -> bool {
        matches!(self.kind, Kind::Operator(_))
    }

    /// Brackets round all of a numerator, a root or an index say what belongs to it, and the
    /// drawing says that already.
    fn without_brackets(self) -> Self {
        match self.kind {
            Kind::Brackets { inside, .. } => Self::new(self.typed, Kind::Row(inside)),
            _ => self,
        }
    }

    fn is_sign(&self, wanted: &[&str]) -> bool {
        matches!(&self.kind, Kind::Sign(sign) if wanted.contains(&sign.as_str()))
    }
}

struct Reader<'a> {
    line: &'a str,
    at: usize,
    unknown_words: usize,
}

impl Reader<'_> {
    fn rest(&self) -> &str {
        &self.line[self.at..]
    }

    fn next(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn skip_spaces(&mut self) {
        self.at = self.line.len() - self.rest().trim_start().len();
    }

    fn take_while(&mut self, is_wanted: impl Fn(char) -> bool) -> Range<usize> {
        let start = self.at;
        let length = self.rest().find(|sign| !is_wanted(sign));
        self.at += length.unwrap_or(self.rest().len());
        start..self.at
    }

    /// Up to the closing bracket, or to the end of the line. `None` for a sign that is not used
    /// in formulas.
    fn sequence(&mut self, close: Option<char>) -> Option<Vec<Node>> {
        let mut nodes = Vec::new();
        loop {
            self.skip_spaces();
            let Some(next) = self.next() else {
                break;
            };
            if Some(next) == close {
                break;
            }
            self.element(&mut nodes)?;
        }
        Some(with_dots(with_fractions(nodes, self.at, self.line)))
    }

    fn element(&mut self, nodes: &mut Vec<Node>) -> Option<()> {
        let start = self.at;
        let next = self.next()?;
        if next.is_ascii_digit() || (next == '.' && self.is_digit_after('.')) {
            let number = self.number();
            nodes.push(number);
            self.unit(nodes);
        } else if next.is_alphabetic() || next == '√' {
            self.word(nodes)?;
        } else if matches!(next, '(' | '[') {
            let brackets = self.brackets(next)?;
            nodes.push(brackets);
        } else if matches!(next, '^' | '_' | '\'' | '²' | '³') {
            let base = nodes.pop().unwrap_or_else(|| Node::slot(start));
            let scripts = self.scripts(base)?;
            nodes.push(scripts);
        } else {
            let (length, kind) = self.operator()?;
            self.at += length;
            nodes.push(Node::new(start..self.at, kind));
        }
        Some(())
    }

    fn is_digit_after(&self, sign: char) -> bool {
        let mut signs = self.rest().chars();
        signs.next() == Some(sign) && signs.next().is_some_and(|sign| sign.is_ascii_digit())
    }

    fn operator(&self) -> Option<(usize, Kind)> {
        const OPERATORS: &[(&str, &str)] = &[
            ("==", "="),
            ("=>", r"\Rightarrow"),
            ("<=", r"\le"),
            (">=", r"\ge"),
            ("!=", r"\ne"),
            ("~=", r"\approx"),
            ("->", r"\to"),
            ("+-", r"\pm"),
            ("=", "="),
            ("+", "+"),
            ("-", "-"),
            ("−", "-"),
            ("<", "<"),
            (">", ">"),
            ("~", r"\approx"),
            ("≈", r"\approx"),
            ("≤", r"\le"),
            ("≥", r"\ge"),
            ("≠", r"\ne"),
            ("±", r"\pm"),
            ("→", r"\to"),
            (",", ","),
            (";", ";"),
            (":", ":"),
        ];
        const SIGNS: &[(&str, &str)] = &[
            ("**", r"\cdot"),
            ("*", r"\cdot"),
            ("·", r"\cdot"),
            ("×", r"\times"),
            ("|", "|"),
            ("!", "!"),
            ("%", r"\%"),
            ("°", r"^\circ"),
            ("∞", r"\infty"),
            ("∂", r"\partial"),
            ("∫", r"\int"),
            ("∑", r"\sum"),
        ];
        let rest = self.rest();
        if rest.starts_with('/') {
            return Some((1, Kind::Slash));
        }
        let find = |signs: &[(&str, &str)]| {
            signs
                .iter()
                .find(|(typed, _)| rest.starts_with(typed))
                .map(|(typed, latex)| (typed.len(), latex.to_string()))
        };
        find(OPERATORS)
            .map(|(length, latex)| (length, Kind::Operator(latex)))
            .or_else(|| find(SIGNS).map(|(length, latex)| (length, Kind::Function(latex))))
    }

    /// `210 000`, `0.3`, `1,14`, `6e-4`.
    fn number(&mut self) -> Node {
        let start = self.at;
        self.take_while(|sign| sign.is_ascii_digit());
        let mut latex = self.line[start..self.at].to_string();
        while latex.len() <= 3 || latex.contains(r"\,") {
            let Some(group) = self.rest().strip_prefix(' ') else {
                break;
            };
            let digits = group
                .find(|sign: char| !sign.is_ascii_digit())
                .unwrap_or(group.len());
            if digits != 3 {
                break;
            }
            latex.push_str(r"\,");
            latex.push_str(&group[..digits]);
            self.at += 1 + digits;
        }
        if self.is_digit_after('.') || self.is_digit_after(',') {
            let point = self.next();
            self.at += 1;
            latex.push_str(if point == Some(',') { "{,}" } else { "." });
            let decimals = self.take_while(|sign| sign.is_ascii_digit());
            latex.push_str(&self.line[decimals]);
        }
        if let Some(power) = self.rest().strip_prefix(['e', 'E']) {
            let sign = power.strip_prefix(['-', '+']).unwrap_or(power);
            let digits = sign
                .find(|sign: char| !sign.is_ascii_digit())
                .unwrap_or(sign.len());
            let ends = !sign[digits..].starts_with(char::is_alphabetic);
            if digits > 0 && ends {
                let length = power.len() - sign.len() + digits;
                let power = power[..length].trim_start_matches('+');
                latex.push_str(&format!(r" \cdot 10^{{{power}}}"));
                self.at += 1 + length;
            }
        }
        Node::new(start..self.at, Kind::Number(latex))
    }

    /// `mm`, `kN/m`, `N/mm2` behind a number.
    fn unit(&mut self, nodes: &mut Vec<Node>) {
        let start = self.at;
        self.skip_spaces();
        let unit_start = self.at;
        let mut latex = String::new();
        loop {
            let word = self.take_while(|sign| sign.is_ascii_alphabetic());
            let word = &self.line[word];
            let is_unit = UNITS.contains(&word)
                || SHORT_UNITS.contains(&word)
                    && (!latex.is_empty() || self.ends_after_short_unit(unit_start, nodes));
            if !is_unit {
                self.at = start;
                return;
            }
            latex.push_str(word);
            if self.rest().starts_with('^') && self.is_digit_after('^') {
                self.at += 1;
            }
            let power = self.take_while(|sign| sign.is_ascii_digit() || matches!(sign, '²' | '³'));
            if !power.is_empty() {
                let power = self.line[power].replace('²', "2").replace('³', "3");
                latex.push_str(&format!("^{{{power}}}"));
            }
            let mut rest = self.rest().chars();
            if rest.next() != Some('/') || !rest.next().is_some_and(char::is_alphabetic) {
                break;
            }
            latex.push('/');
            self.at += 1;
        }
        let latex = format!(r"\,\mathrm{{{latex}}}");
        nodes.push(Node::new(unit_start..self.at, Kind::Function(latex)));
    }

    /// `12 N`, but not the `m` in `2 m` alone, which may be a mass.
    fn ends_after_short_unit(&self, unit_start: usize, nodes: &[Node]) -> bool {
        let number = nodes
            .last()
            .map_or("", |node| &self.line[node.typed.clone()]);
        let is_measured = number.contains(['.', ',']) || number.len() > 1;
        let is_apart = self.line[..unit_start].ends_with(' ');
        let after = self.rest().trim_start_matches(['^', '2', '3', '²', '³']);
        is_measured && is_apart && (after.trim().is_empty() || after.starts_with('/'))
    }

    /// `None` for a letter that no formula has, as in a word of French.
    fn word(&mut self, nodes: &mut Vec<Node>) -> Option<()> {
        let start = self.at;
        let first = self.next()?;
        if first == '√' {
            self.at += first.len_utf8();
            let root = self.root(start);
            nodes.push(root);
            return Some(());
        }
        if !first.is_ascii() {
            self.at += first.len_utf8();
            let letter = greek(&self.line[start..self.at])?;
            nodes.push(Node::new(start..self.at, Kind::Sign(letter)));
            self.index_of_digits(nodes);
            return Some(());
        }
        self.take_while(|sign| sign.is_ascii_alphabetic());
        let typed = start..self.at;
        let word = &self.line[typed.clone()];
        let push = |nodes: &mut Vec<Node>, kind| nodes.push(Node::new(typed.clone(), kind));
        if let Some((_, sign)) = SPOKEN.iter().find(|(spoken, _)| *spoken == word) {
            match *sign {
                "√" => {
                    let root = self.root(start);
                    nodes.push(root);
                }
                "/" => push(nodes, Kind::Slash),
                "=" | "+" | "-" => push(nodes, Kind::Operator(sign.to_string())),
                "²" | "³" | "'" => {
                    let base = nodes.pop().unwrap_or_else(|| Node::slot(start));
                    let end = typed.end;
                    let base_start = base.typed.start;
                    let (primes, above) = match *sign {
                        "²" => (0, Some("2")),
                        "³" => (0, Some("3")),
                        _ => (1, None),
                    };
                    let above = above
                        .map(|power| Box::new(Node::new(typed, Kind::Number(power.to_string()))));
                    let scripts = Kind::Scripts {
                        base: Box::new(base),
                        primes,
                        below: None,
                        above,
                    };
                    nodes.push(Node::new(base_start..end, scripts));
                }
                sign => push(nodes, Kind::Function(sign.to_string())),
            }
            return Some(());
        }
        if FUNCTIONS.contains(&word) {
            push(nodes, Kind::Function(format!(r"\{word}")));
            return Some(());
        }
        if word == "x" && is_between_numbers(self.line, &typed) {
            push(nodes, Kind::Function(r"\times".into()));
            return Some(());
        }
        if let Some(name) = greek(word) {
            push(nodes, Kind::Sign(name));
            self.index_of_digits(nodes);
            return Some(());
        }
        // A known word that is not finished yet, where it is being typed.
        let is_begun = self.rest().is_empty() && word.len() > 1 && is_start_of_a_word(word);
        let is_name = word.len() > 3 || PROSE.contains(&word);
        if is_begun || is_name {
            self.unknown_words += usize::from(!is_begun);
            let latex = format!(r"\mathrm{{{word}}}");
            push(nodes, Kind::Sign(latex));
            return Some(());
        }
        for (index, letter) in word.char_indices() {
            let typed = start + index..start + index + letter.len_utf8();
            nodes.push(Node::new(typed, Kind::Sign(letter.to_string())));
        }
        self.index_of_digits(nodes);
        Some(())
    }

    /// `k3`, `sigma1`.
    fn index_of_digits(&mut self, nodes: &mut Vec<Node>) {
        let digits = self.take_while(|sign| sign.is_ascii_digit());
        if digits.is_empty() {
            return;
        }
        if let Some(base) = nodes.pop() {
            let number = Kind::Number(self.line[digits.clone()].to_string());
            nodes.push(Node::new(
                base.typed.start..digits.end,
                Kind::Scripts {
                    base: Box::new(base),
                    primes: 0,
                    below: Some(Box::new(Node::new(digits, number))),
                    above: None,
                },
            ));
        }
    }

    fn root(&mut self, start: usize) -> Node {
        self.skip_spaces();
        let inside = self.argument().unwrap_or_else(|| Node::slot(self.at));
        Node::new(start..self.at, Kind::Root(Box::new(inside)))
    }

    /// What a root or an index is of: brackets, a number or a word, with a sign before it.
    fn argument(&mut self) -> Option<Node> {
        let start = self.at;
        let mut inside = Vec::new();
        if let Some(sign) = self.next().filter(|sign| matches!(sign, '-' | '+')) {
            self.at += 1;
            inside.push(Node::new(start..self.at, Kind::Operator(sign.to_string())));
        }
        match self.next() {
            Some('(' | '[') if inside.is_empty() => {
                let open = self.next()?;
                return Some(self.brackets(open)?.without_brackets());
            }
            Some(sign) if sign.is_ascii_digit() => inside.push(self.number()),
            Some(sign) if sign.is_alphabetic() => {
                let word = if sign.is_ascii() {
                    self.take_while(|sign| sign.is_ascii_alphabetic())
                } else {
                    self.at += sign.len_utf8();
                    self.at - sign.len_utf8()..self.at
                };
                let text = &self.line[word.clone()];
                // Two axes, `xy`, are in the slanted letters they have elsewhere.
                let is_axes = text.chars().all(|sign| "xyzijkn".contains(sign));
                if !sign.is_ascii() && greek(text).is_none() {
                    self.at = start;
                    return None;
                }
                let latex = greek(text).unwrap_or_else(|| {
                    if is_axes || text.len() == 1 {
                        text.to_string()
                    } else {
                        format!(r"\mathrm{{{text}}}")
                    }
                });
                inside.push(Node::new(word, Kind::Sign(latex)));
                self.index_of_digits(&mut inside);
            }
            _ if inside.is_empty() => return None,
            _ => {}
        }
        Some(Node::new(start..self.at, Kind::Row(inside)))
    }

    fn scripts(&mut self, base: Node) -> Option<Node> {
        let start = base.typed.start;
        let (base, mut primes, mut below, mut above) = match base.kind {
            Kind::Scripts {
                base,
                primes,
                below,
                above,
            } => (base, primes, below, above),
            _ => (Box::new(base), 0, None, None),
        };
        while let Some(sign) = self.next() {
            let at = self.at;
            match sign {
                '\'' if above.is_none() => {
                    self.at += 1;
                    primes += 1;
                    // `u'3` is `u'` at the third place.
                    if below.is_none() {
                        let digits = self.take_while(|sign| sign.is_ascii_digit());
                        if !digits.is_empty() {
                            let number = Kind::Number(self.line[digits.clone()].to_string());
                            below = Some(Box::new(Node::new(digits, number)));
                        }
                    }
                }
                '²' | '³' if above.is_none() => {
                    self.at += sign.len_utf8();
                    let power = if sign == '²' { "2" } else { "3" };
                    let power = Kind::Number(power.to_string());
                    above = Some(Box::new(Node::new(at..self.at, power)));
                }
                '^' | '_' => {
                    self.at += 1;
                    let script = if sign == '^' { &mut above } else { &mut below };
                    if script.is_some() {
                        return None;
                    }
                    let argument = self.argument().unwrap_or_else(|| Node::slot(self.at));
                    *script = Some(Box::new(argument));
                }
                _ => break,
            }
            if at == self.at {
                return None;
            }
        }
        let kind = Kind::Scripts {
            base,
            primes,
            below,
            above,
        };
        Some(Node::new(start..self.at, kind))
    }

    fn brackets(&mut self, open: char) -> Option<Node> {
        let start = self.at;
        let close = if open == '(' { ')' } else { ']' };
        self.at += 1;
        let inside = self.sequence(Some(close))?;
        let is_closed = self.next() == Some(close);
        self.at += usize::from(is_closed);
        let kind = Kind::Brackets {
            open,
            close: is_closed.then_some(close),
            inside,
        };
        Some(Node::new(start..self.at, kind))
    }
}

fn greek(word: &str) -> Option<String> {
    let (name, _) = GREEK
        .iter()
        .find(|(name, letter)| *name == word || *letter == word)?;
    Some(match *name {
        "epsilon" => r"\varepsilon".into(),
        "phi" => r"\varphi".into(),
        name => format!(r"\{name}"),
    })
}

fn is_start_of_a_word(word: &str) -> bool {
    let known = GREEK.iter().chain(SPOKEN).map(|(name, _)| *name);
    known
        .chain(FUNCTIONS.iter().copied())
        .any(|name| name.len() > word.len() && name.starts_with(word))
}

fn is_between_numbers(line: &str, word: &Range<usize>) -> bool {
    let before = line[..word.start].trim_end();
    let after = line[word.end..].trim_start();
    before.ends_with(|sign: char| sign.is_ascii_digit())
        && after.starts_with(|sign: char| sign.is_ascii_digit())
}

/// A slash takes the whole product on its sides when there is a space before it, and only what
/// touches it otherwise: `1/2 rho` is half a rho.
fn with_fractions(mut nodes: Vec<Node>, end: usize, line: &str) -> Vec<Node> {
    let is_loose = |node: &Node| {
        line[..node.typed.start].ends_with(' ') || !line[node.typed.clone()].starts_with('/')
    };
    for loose in [false, true] {
        while let Some(slash) = nodes
            .iter()
            .position(|node| matches!(node.kind, Kind::Slash) && is_loose(node) == loose)
        {
            let ends = |node: &Node| node.ends_product() || matches!(node.kind, Kind::Slash);
            let mut first = slash;
            while first > 0
                && !ends(&nodes[first - 1])
                && (loose || nodes[first - 1].typed.end == nodes[first].typed.start)
            {
                first -= 1;
            }
            let mut last = slash + 1;
            while last < nodes.len()
                && (!ends(&nodes[last])
                    // `a / -b`
                    || last == slash + 1 && matches!(&nodes[last].kind, Kind::Operator(sign) if sign == "-"))
                && (loose || nodes[last - 1].typed.end == nodes[last].typed.start)
            {
                last += 1;
            }
            let is_at_end = last == nodes.len();
            let after = nodes.get(last).map_or(end, |node| node.typed.start);
            let mut taken = nodes.drain(first..last).collect::<Vec<_>>();
            let mut under = taken.split_off(slash - first + 1);
            let slash = taken.pop().map_or(end..end, |slash| slash.typed);
            let mut over = taken;
            spell_derivative(&mut over, &mut under);
            let start = over.first().map_or(slash.start, |node| node.typed.start);
            let over = side(over, slash.start);
            // A space after the slash is no part of what comes there.
            let slot = if loose { after.min(end) } else { slash.end };
            let mut under = side(under, slot);
            if loose && is_at_end && under.typed.end < end {
                // What is typed next is still under the bar.
                under = Node::new(under.typed.start..end, Kind::Row(vec![under]));
            }
            let typed = start..under.typed.end.max(slash.end);
            let fraction = Kind::Fraction(Box::new(over), Box::new(under));
            nodes.insert(first, Node::new(typed, fraction));
        }
    }
    nodes
}

fn side(mut nodes: Vec<Node>, slot: usize) -> Node {
    if nodes.len() == 1
        && let Some(node) = nodes.pop()
    {
        return node.without_brackets();
    }
    match (nodes.first(), nodes.last()) {
        (Some(first), Some(last)) => Node::new(
            first.typed.start..last.typed.end,
            Kind::Row(with_dots(nodes)),
        ),
        _ => Node::slot(slot),
    }
}

/// In `d2u/dx2` the figures are powers and not indices.
fn spell_derivative(over: &mut [Node], under: &mut [Node]) {
    const D: &[&str] = &["d", r"\partial"];
    let is_d = |node: &Node| match &node.kind {
        Kind::Scripts { base, .. } => base.is_sign(D),
        Kind::Function(sign) => sign == r"\partial",
        _ => node.is_sign(D),
    };
    if !(over.first().is_some_and(is_d) && under.first().is_some_and(is_d) && under.len() > 1) {
        return;
    }
    for node in over.iter_mut().take(1).chain(under.iter_mut().skip(1)) {
        if let Kind::Scripts { below, above, .. } = &mut node.kind
            && above.is_none()
        {
            std::mem::swap(below, above);
        }
    }
}

/// `E 3` would read as `E3`, so a number behind a factor gets a dot.
fn with_dots(nodes: Vec<Node>) -> Vec<Node> {
    let mut dotted = Vec::<Node>::with_capacity(nodes.len());
    for node in nodes {
        let starts_with_number = match &node.kind {
            Kind::Number(_) => true,
            Kind::Scripts { base, .. } => matches!(base.kind, Kind::Number(_)),
            _ => false,
        };
        let follows_factor = dotted.last().is_some_and(|last| {
            !matches!(
                last.kind,
                Kind::Operator(_) | Kind::Function(_) | Kind::Slash | Kind::Slot
            )
        });
        if starts_with_number && follows_factor {
            let at = node.typed.start;
            dotted.push(Node::new(at..at, Kind::Operator(r"\cdot".into())));
        }
        dotted.push(node);
    }
    dotted
}

fn write_all(nodes: &[Node], reading: &mut Reading) {
    for node in nodes {
        write(node, reading);
    }
}

fn write(node: &Node, reading: &mut Reading) {
    let index = reading.parts.len();
    let start = reading.latex.len();
    // Dots that nobody typed have no place in the line.
    let is_typed = !node.typed.is_empty() || matches!(node.kind, Kind::Slot);
    if is_typed {
        reading.parts.push(Part {
            typed: node.typed.clone(),
            latex: start..start,
            is_slot: matches!(node.kind, Kind::Slot),
        });
    }
    let braced = |node: &Node, reading: &mut Reading| {
        reading.latex.push('{');
        write(node, reading);
        reading.latex.push('}');
    };
    match &node.kind {
        Kind::Sign(latex) | Kind::Number(latex) | Kind::Function(latex) | Kind::Operator(latex) => {
            reading.latex.push_str(latex);
        }
        Kind::Slash => reading.latex.push('/'),
        Kind::Slot => reading.latex.push_str(SLOT),
        Kind::Row(inside) if inside.is_empty() => write(&Node::slot(node.typed.end), reading),
        Kind::Row(inside) => write_all(inside, reading),
        Kind::Brackets {
            open,
            close,
            inside,
        } => {
            let is_tall = inside.iter().any(is_tall);
            reading.latex.push_str(if is_tall { r"\left" } else { "" });
            reading.latex.push(*open);
            write_all(inside, reading);
            match close {
                Some(close) => {
                    reading.latex.push_str(if is_tall { r"\right" } else { "" });
                    reading.latex.push(*close);
                }
                None if is_tall => reading.latex.push_str(r"\right."),
                None => {}
            }
        }
        Kind::Scripts {
            base,
            primes,
            below,
            above,
        } => {
            write(base, reading);
            let end = reading.latex.trim_end().len();
            reading.latex.truncate(end);
            reading.latex.push_str(&"'".repeat(*primes));
            for (sign, script) in [('_', below), ('^', above)] {
                if let Some(script) = script {
                    reading.latex.push(sign);
                    braced(script, reading);
                }
            }
        }
        Kind::Fraction(over, under) => {
            reading.latex.push_str(r"\frac");
            braced(over, reading);
            braced(under, reading);
        }
        Kind::Root(inside) => {
            reading.latex.push_str(r"\sqrt");
            braced(inside, reading);
        }
    }
    if is_typed && let Some(part) = reading.parts.get_mut(index) {
        part.latex.end = reading.latex.len();
    }
    // Ends the name of a command, and is nothing to a formula.
    reading.latex.push(' ');
}

fn is_tall(node: &Node) -> bool {
    match &node.kind {
        Kind::Fraction(..) | Kind::Root(_) => true,
        Kind::Brackets { inside, .. } | Kind::Row(inside) => inside.iter().any(is_tall),
        Kind::Scripts { base, .. } => is_tall(base),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use math_render::{MathStyle, sign_places};

    fn latex(line: &str) -> String {
        let reading = read(line).unwrap_or_else(|| panic!("{line} should be read"));
        assert!(
            sign_places(&reading.latex, MathStyle::Display).is_some(),
            "{line} is written {} and that is not drawn",
            reading.latex
        );
        without_spaces(&reading.latex)
    }

    /// They are nothing to a formula.
    fn without_spaces(latex: &str) -> String {
        latex.replace(' ', "")
    }

    #[test]
    fn ways_of_typing() {
        for (line, drawn) in [
            ("k3 = E S sqrt2 / L", r"k_{3} = \frac{E S \sqrt{2}}{L}"),
            ("1/2 rho v^2", r"\frac{1}{2} \rho v^{2}"),
            ("sigma_max = M/W", r"\sigma_{\mathrm{max}} = \frac{M}{W}"),
            ("d2u/dx2 = 0", r"\frac{d^{2} u}{d x^{2}} = 0"),
            ("u'3 = u''(L)", r"u'_{3} = u''(L)"),
            ("(a + b) / (c - d)", r"\frac{a + b}{c - d}"),
            ("(a + b/c) d", r"\left(a + \frac{b}{c} \right) d"),
            ("omega0 squared", r"\omega_{0}^{2}"),
            ("x² + y³", r"x^{2} + y^{3}"),
            ("sigma = 126 000 / 210", r"\sigma = \frac{126\,000}{210}"),
            ("eps_x = 6e-4", r"e p s_{x} = 6 \cdot 10^{-4}"),
            ("p = 1,5 kN/m", r"p = 1{,}5 \,\mathrm{kN/m}"),
            ("F = 12 N", r"F = 12 \,\mathrm{N}"),
            ("2 m g", "2 m g"),
            ("E 3 x 4", r"E \cdot 3 \times 4"),
            ("a <= b != c", r"a \le b \ne c"),
            ("int_0^L w(x) dx", r"\int_{0}^{L} w (x) d x"),
            ("e^-x sin 2x", r"e^{- x} \sin 2 x"),
            ("sqrt(g / L)", r"\sqrt{\frac{g}{L}}"),
            ("a equals b over c", r"a = \frac{b}{c}"),
            ("Δσ = αΔT", r"\Delta \sigma = \alpha \Delta T"),
            (r"\frac{a}{b} = 2", r"\frac{a}{b} = 2"),
        ] {
            assert_eq!(latex(line), without_spaces(drawn), "{line}");
        }
    }

    #[test]
    fn a_line_is_drawn_from_its_first_letter_on() {
        for line in ["k3 = E S sqrt(2 + a) / L^2", "((a/b)_x' - 3) / d2u/dx2"] {
            for end in 1..=line.len() {
                latex(&line[..end]);
            }
        }
        assert!(read("I do not know this").is_none());
        assert!(read("a # b").is_none());
    }

    #[test]
    fn the_sign_a_formula_is_lined_up_by() {
        let found =
            |latex: &str| relation(latex).map(|range| (range.start, latex[range].to_string()));
        assert_eq!(found(r"\sum_{i=1}^{n} x = y"), Some((17, "=".into())));
        assert_eq!(found(r"a \le b"), Some((2, r"\le".into())));
        assert_eq!(found(r"a \left( b"), None);
    }
}
