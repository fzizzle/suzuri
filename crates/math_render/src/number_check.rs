//! Works out whether the two sides of a numeric formula agree.
//!
//! [`check_numbers`] walks RaTeX's parse tree, splits each row at its equals
//! signs, and works out every side made only of numbers and known units. A
//! mark on a right calculation is worse than no mark on a wrong one, so
//! anything that could be read in more than one way leaves its side unknown,
//! and a side that is unknown is compared with nothing.

use std::f64::consts::{E, PI};

use ratex_parser::parse_node::{AtomFamily, Measurement, ParseNode};

use crate::units::{Dimension, Units, parse_units};

/// Two neighbouring sides of a formula that disagree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberMismatch {
    /// The row of the relation between the two sides, counted from 0.
    pub row: usize,
    /// What the left side gives, in the units the right side is written in.
    pub left: f64,
    pub right: f64,
    /// Set to `n` when the left side is just `10^n` times the right side.
    pub power_of_ten: Option<i32>,
}

impl NumberMismatch {
    /// The mismatch in words, such as `Left 500, right 480`.
    pub fn description(&self) -> String {
        let sides = format!("Left {}, right {}", shown(self.left), shown(self.right));
        match self.power_of_ten {
            Some(power) => format!(
                "{sides}: a factor of {} apart",
                shown(10f64.powi(power.abs()))
            ),
            None => sides,
        }
    }
}

/// The first pair of neighbouring numeric sides that disagree. `None` when all
/// agree or anything is unknown.
pub fn check_numbers(source: &str) -> Option<NumberMismatch> {
    compared_pairs(source).into_iter().flatten().next()
}

/// How many pairs of neighbouring sides [`check_numbers`] can work out, for
/// measuring how much of a folder of notes it covers.
pub fn count_checked_pairs(source: &str) -> usize {
    compared_pairs(source).len()
}

/// How far apart the sides of `=` may be, relative to the larger one.
const EQUAL_TOLERANCE: f64 = 0.02;
/// The same for `\approx`.
const APPROXIMATE_TOLERANCE: f64 = 0.05;
/// A difference below this share of its largest term counts as 0.
const ZERO_TOLERANCE: f64 = 0.02;
/// How deep brackets, fractions, roots and exponents may stand in each other.
/// RaTeX allows any number of brackets, and following them without a limit
/// would overflow the stack.
const MAX_NESTING: usize = 32;
/// The particles in a mole.
const AVOGADRO: f64 = 6.022e23;

/// An entry for each pair of neighbouring sides that are both known, `None` when
/// they agree.
fn compared_pairs(source: &str) -> Vec<Option<NumberMismatch>> {
    if !may_compare_numbers(source) {
        return Vec::new();
    }
    let Ok(nodes) = ratex_parser::parse(source) else {
        return Vec::new();
    };
    let mut pairs = Vec::new();
    for (index, rows) in columns(&nodes).into_iter().enumerate() {
        // Only the first pair of columns reads on from one row to the next.
        // Later ones hold separate equations or remarks.
        compare_rows(rows, index == 0, &mut pairs);
    }
    pairs
}

/// A cheap look at the source that spares most formulas the parse.
fn may_compare_numbers(source: &str) -> bool {
    let has_digit = source.bytes().any(|byte| byte.is_ascii_digit());
    let has_relation = source.contains(['=', '≈']) || source.contains("\\approx");
    has_digit && has_relation && !has_comment(source)
}

/// Whether part of the source is commented out by a bare `%`. In a note that
/// is nearly always a percent sign that should have been `\%`.
fn has_comment(source: &str) -> bool {
    let mut characters = source.chars();
    while let Some(character) = characters.next() {
        match character {
            '%' => return true,
            '\\' => {
                characters.next();
            }
            _ => {}
        }
    }
    false
}

fn shown(number: f64) -> String {
    if number == 0. {
        return "0".into();
    }
    let magnitude = number.abs().log10().floor();
    if !(-4.0..9.0).contains(&magnitude) {
        let mantissa = number / 10f64.powf(magnitude);
        return format!("{} × 10^{magnitude}", trimmed(format!("{mantissa:.3}")));
    }
    let decimals = (3. - magnitude).max(0.) as usize;
    trimmed(format!("{number:.decimals$}"))
}

fn trimmed(number: String) -> String {
    if number.contains('.') {
        number
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    } else {
        number
    }
}

// Pieces: the parse tree with styling, grouping and spelling out of the way.

#[derive(Debug, Clone, Copy, PartialEq)]
enum Relation {
    Equal,
    Approximate,
    /// Ends a chain, such as `<` or `\Rightarrow`. What stands on either side
    /// is still a quantity of its own.
    Break,
    /// Any other relation. In `1:20` or `20 \to 80` the numbers beside it are
    /// not sides of an equation.
    Unclear,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FunctionName {
    Sine,
    Cosine,
    Tangent,
    ArcSine,
    ArcCosine,
    ArcTangent,
    NaturalLogarithm,
    Logarithm,
    Exponential,
}

#[derive(Debug)]
struct Function {
    name: FunctionName,
    /// The exponent on the name, as in `\sin^2 x`.
    power: Option<Vec<Piece>>,
    /// The base of a logarithm.
    base: Option<Vec<Piece>>,
}

#[derive(Debug)]
enum Piece {
    Digit(char),
    Point,
    /// `{,}`, which TeX sets without the space of a list comma.
    DecimalComma,
    /// A comma or semicolon of a list.
    Comma,
    Space,
    /// A gap of the width people put between two statements.
    WideSpace,
    Plus,
    Minus,
    Times,
    Slash,
    Relation(Relation),
    Open(char),
    Close(char),
    Group(Vec<Piece>),
    Superscript(Vec<Piece>),
    Fraction(Vec<Piece>, Vec<Piece>),
    Root {
        index: Option<Vec<Piece>>,
        body: Vec<Piece>,
    },
    Pi,
    Euler {
        upright: bool,
    },
    Function(Function),
    Units(Units),
    Percent,
    Degree,
    /// `\circ`, a degree sign only as a superscript.
    Ring,
    RowBreak,
    /// Text that is not a unit.
    Words,
    Unknown,
}

impl Piece {
    fn is_space(&self) -> bool {
        matches!(self, Self::Space | Self::WideSpace)
    }

    fn is_operator(&self) -> bool {
        matches!(self, Self::Plus | Self::Minus | Self::Times | Self::Slash)
    }
}

fn pieces(nodes: &[ParseNode]) -> Vec<Piece> {
    nest(flat_pieces(nodes))
}

fn pieces_of(node: &ParseNode) -> Vec<Piece> {
    pieces(std::slice::from_ref(node))
}

fn flat_pieces(nodes: &[ParseNode]) -> Vec<Piece> {
    let mut lowering = Lowering::default();
    lowering.nodes(nodes);
    lowering.pieces
}

/// Turns brackets into groups. Brackets that do not pair up, such as those of
/// the interval `[0;1[`, leave everything around them unknown, and so do more
/// than [`MAX_NESTING`] of them.
fn nest(flat: Vec<Piece>) -> Vec<Piece> {
    let mut outer = Vec::new();
    let mut current = Vec::new();
    for piece in flat {
        match piece {
            Piece::Open(_) if outer.len() == MAX_NESTING => return vec![Piece::Unknown],
            Piece::Open(bracket) => outer.push((bracket, std::mem::take(&mut current))),
            Piece::Close(bracket) => match outer.pop() {
                Some((open, enclosing)) if open == bracket => {
                    let inner = std::mem::replace(&mut current, enclosing);
                    current.push(Piece::Group(inner));
                }
                _ => return vec![Piece::Unknown],
            },
            piece => current.push(piece),
        }
    }
    if outer.is_empty() {
        current
    } else {
        vec![Piece::Unknown]
    }
}

#[derive(Default)]
struct Lowering {
    pieces: Vec<Piece>,
    /// Where the digit just before ended in the source. TeX drops the space in
    /// `10 000`, and only the source tells it from `10000`.
    number_end: Option<usize>,
}

impl Lowering {
    fn push(&mut self, piece: Piece) {
        self.pieces.push(piece);
        self.number_end = None;
    }

    fn nodes(&mut self, nodes: &[ParseNode]) {
        let mut nodes = nodes.iter().peekable();
        while let Some(node) = nodes.next() {
            // `\mu\text{m}`: an upright mu is harder to type.
            if matches!(node.symbol_text(), Some("\\mu" | "μ" | "\u{B5}"))
                && let Some(units) = nodes.peek().and_then(|next| units_in(next, "μ"))
            {
                nodes.next();
                self.push(Piece::Units(units));
                continue;
            }
            self.node(node);
        }
    }

    fn node(&mut self, node: &ParseNode) {
        match node {
            ParseNode::Atom { family, text, .. } => match (symbol(text), family) {
                (Piece::Unknown, AtomFamily::Rel) => {
                    self.push(Piece::Relation(Relation::Unclear));
                }
                (piece, _) => self.push(piece),
            },
            ParseNode::MathOrd { text, loc, .. } | ParseNode::TextOrd { text, loc, .. } => {
                let piece = match text.as_str() {
                    "." => Piece::Point,
                    text => match text.chars().next() {
                        Some(digit) if digit.is_ascii_digit() && text.len() == 1 => {
                            Piece::Digit(digit)
                        }
                        _ => return self.push(symbol(text)),
                    },
                };
                if let Some(loc) = loc
                    && self.number_end.is_some_and(|end| end != loc.start)
                {
                    self.push(Piece::Space);
                }
                self.push(piece);
                self.number_end = loc.as_ref().map(|loc| loc.end);
            }
            ParseNode::SpacingNode { text, .. } => {
                self.push(match text.as_str() {
                    "\\quad" | "\\qquad" | "\\hfill" => Piece::WideSpace,
                    _ => Piece::Space,
                });
            }
            ParseNode::Kern { dimension, .. } => {
                if is_wide(dimension) {
                    self.push(Piece::WideSpace);
                } else if dimension.number > 0. {
                    self.push(Piece::Space);
                }
            }
            ParseNode::OrdGroup { body, loc, .. } => {
                let end = loc.as_ref().map(|loc| loc.end);
                if let [ParseNode::Atom { text, .. }] = body.as_slice()
                    && text == ","
                {
                    self.push(Piece::DecimalComma);
                    self.number_end = end;
                    return;
                }
                self.nodes(body);
                if self.number_end.is_some() {
                    self.number_end = end;
                }
            }
            ParseNode::Styling { body, .. }
            | ParseNode::Sizing { body, .. }
            | ParseNode::Color { body, .. }
            | ParseNode::HBox { body, .. } => self.nodes(body),
            ParseNode::Smash { body, .. } => self.node(body),
            ParseNode::Text { body, .. } => match upright(node) {
                Some(piece) => self.push(piece),
                None if is_number_text(node) => self.nodes(body),
                None => self.push(Piece::Words),
            },
            ParseNode::Font { font, body, .. } => match upright(node) {
                Some(piece) if font == "mathrm" => self.push(piece),
                _ => self.node(body),
            },
            ParseNode::SupSub { base, sup, sub, .. } => {
                self.scripts(node, base.as_deref(), sup.as_deref(), sub.as_deref());
            }
            ParseNode::GenFrac {
                numer,
                denom,
                has_bar_line: true,
                left_delim: None,
                right_delim: None,
                ..
            } => self.push(Piece::Fraction(pieces_of(numer), pieces_of(denom))),
            ParseNode::Sqrt { body, index, .. } => self.push(Piece::Root {
                index: index.as_deref().map(pieces_of),
                body: pieces_of(body),
            }),
            ParseNode::LeftRight {
                body, left, right, ..
            } => self.push(match (left.as_str(), right.as_str()) {
                ("(", ")") | ("[", "]") => Piece::Group(pieces(body)),
                _ => Piece::Unknown,
            }),
            ParseNode::DelimSizing { delim, .. } => self.push(symbol(delim)),
            ParseNode::Op {
                name: Some(name), ..
            } => self.push(match function_name(name) {
                Some(name) => Piece::Function(Function {
                    name,
                    power: None,
                    base: None,
                }),
                None => Piece::Unknown,
            }),
            ParseNode::MClass { mclass, body, .. } => {
                let mut contents = flat_pieces(body);
                if mclass == "mrel" {
                    contents.retain(|piece| !piece.is_space());
                    // `\overset{!}{=}` asks for something, or cites something,
                    // rather than stating a result.
                    if !matches!(contents.as_slice(), [] | [Piece::Relation(_)]) {
                        contents = vec![Piece::Relation(Relation::Unclear)];
                    }
                }
                self.number_end = None;
                self.pieces.extend(contents);
            }
            ParseNode::HtmlMathMl { mathml, .. } => self.nodes(mathml),
            ParseNode::Enclose { label, body, .. } if label == "\\fbox" => {
                self.push(Piece::Group(pieces_of(body)));
            }
            ParseNode::XArrow { .. } => self.push(Piece::Relation(Relation::Unclear)),
            ParseNode::Cr { .. } => self.push(Piece::RowBreak),
            ParseNode::Phantom { .. } => self.push(Piece::Space),
            ParseNode::VPhantom { .. }
            | ParseNode::Tag { .. }
            | ParseNode::NoNumber { .. }
            | ParseNode::Internal { .. } => {}
            _ => self.push(Piece::Unknown),
        }
    }

    fn scripts(
        &mut self,
        node: &ParseNode,
        base: Option<&ParseNode>,
        superscript: Option<&ParseNode>,
        subscript: Option<&ParseNode>,
    ) {
        if let Some(units) = units_in(node, "") {
            return self.push(Piece::Units(units));
        }
        match base {
            Some(ParseNode::Atom {
                family: AtomFamily::Rel,
                ..
            }) => return self.push(Piece::Relation(Relation::Unclear)),
            Some(ParseNode::Op {
                name: Some(name), ..
            }) => {
                return self.push(match function_name(name) {
                    Some(name) if subscript.is_none() || name == FunctionName::Logarithm => {
                        Piece::Function(Function {
                            name,
                            power: superscript.map(pieces_of),
                            base: subscript.map(pieces_of),
                        })
                    }
                    _ => Piece::Unknown,
                });
            }
            _ => {}
        }
        if subscript.is_some() {
            return self.push(Piece::Unknown);
        }
        if let Some(base) = base {
            if let ParseNode::OrdGroup { body, .. } = base {
                // `{2\pi}^2` looks like 2π² and was meant as (2π)².
                let base = pieces(body);
                let is_number = base.iter().all(|piece| {
                    matches!(
                        piece,
                        Piece::Digit(_) | Piece::Point | Piece::DecimalComma | Piece::Space
                    )
                });
                if !is_number && base.len() != 1 {
                    return self.push(Piece::Unknown);
                }
                self.number_end = None;
                self.pieces.extend(base);
            } else {
                self.node(base);
            }
        }
        let superscript = superscript.map(pieces_of).unwrap_or_default();
        self.push(match superscript.as_slice() {
            [Piece::Ring | Piece::Degree] => Piece::Degree,
            _ => Piece::Superscript(superscript),
        });
    }
}

fn symbol(text: &str) -> Piece {
    match text {
        "+" => Piece::Plus,
        "-" | "\u{2212}" => Piece::Minus,
        "\\times" | "×" | "\\cdot" | "⋅" | "·" | "\\cdotp" => Piece::Times,
        "/" => Piece::Slash,
        "=" => Piece::Relation(Relation::Equal),
        "\\approx" | "≈" => Piece::Relation(Relation::Approximate),
        "<"
        | ">"
        | "\\lt"
        | "\\gt"
        | "\\le"
        | "\\leq"
        | "\\ge"
        | "\\geq"
        | "\\leqslant"
        | "\\geqslant"
        | "≤"
        | "≥"
        | "⩽"
        | "⩾"
        | "≠"
        | "\\Rightarrow"
        | "\\Longrightarrow"
        | "\\Leftarrow"
        | "\\Longleftarrow"
        | "\\Leftrightarrow"
        | "\\Longleftrightarrow"
        | "⇒"
        | "⟹"
        | "⇐"
        | "⟸"
        | "⇔"
        | "⟺"
        | "\\therefore"
        | "\\because"
        | "∴"
        | "∵" => Piece::Relation(Relation::Break),
        "," | ";" => Piece::Comma,
        "(" | "\\lparen" => Piece::Open('('),
        ")" | "\\rparen" => Piece::Close('('),
        "[" | "\\lbrack" => Piece::Open('['),
        "]" | "\\rbrack" => Piece::Close('['),
        "\\%" | "%" => Piece::Percent,
        "\\degree" | "°" => Piece::Degree,
        "\\circ" | "∘" => Piece::Ring,
        "\\pi" | "π" => Piece::Pi,
        "e" => Piece::Euler { upright: false },
        _ => Piece::Unknown,
    }
}

fn function_name(name: &str) -> Option<FunctionName> {
    Some(match name {
        "\\sin" => FunctionName::Sine,
        "\\cos" => FunctionName::Cosine,
        "\\tan" => FunctionName::Tangent,
        "\\arcsin" => FunctionName::ArcSine,
        "\\arccos" => FunctionName::ArcCosine,
        "\\arctan" => FunctionName::ArcTangent,
        "\\ln" => FunctionName::NaturalLogarithm,
        "\\log" => FunctionName::Logarithm,
        "\\exp" => FunctionName::Exponential,
        _ => return None,
    })
}

fn is_wide(dimension: &Measurement) -> bool {
    let ems = match dimension.unit.as_str() {
        "em" => dimension.number,
        "mu" => dimension.number / 18.,
        "ex" => dimension.number * 0.43,
        "pt" | "px" => dimension.number / 10.,
        "mm" => dimension.number * 0.28,
        _ => return true,
    };
    ems >= 0.9
}

/// The one thing upright letters stand for, when it is known.
fn upright(node: &ParseNode) -> Option<Piece> {
    if let Some(units) = units_in(node, "") {
        return Some(Piece::Units(units));
    }
    let mut text = String::new();
    unit_text(node, &mut text)?;
    match text.trim() {
        "" => Some(Piece::Space),
        "%" => Some(Piece::Percent),
        "°" => Some(Piece::Degree),
        "e" => Some(Piece::Euler { upright: true }),
        _ => None,
    }
}

fn is_number_text(node: &ParseNode) -> bool {
    let mut text = String::new();
    unit_text(node, &mut text).is_some()
        && text
            .trim()
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
}

/// The units in upright letters, with any exponent on them. `prefix` is what
/// stood just before them.
fn units_in(node: &ParseNode, prefix: &str) -> Option<Units> {
    let letters = match node {
        ParseNode::SupSub {
            base: Some(base), ..
        } => base.as_ref(),
        node => node,
    };
    match letters {
        ParseNode::Text { .. } => {}
        ParseNode::Font { font, .. } if font == "mathrm" => {}
        _ => return None,
    }
    let mut text = prefix.to_string();
    unit_text(node, &mut text)?;
    parse_units(&text)
}

/// Writes out what `parse_units` reads. An exponent lands behind the last
/// name, which is the one it is set beside: `\text{N/mm}^2` is N/mm².
fn unit_text(node: &ParseNode, text: &mut String) -> Option<()> {
    match node {
        ParseNode::OrdGroup { body, .. }
        | ParseNode::Styling { body, .. }
        | ParseNode::Text { body, .. } => {
            for node in body {
                unit_text(node, text)?;
            }
        }
        ParseNode::Font { font, body, .. } if font == "mathrm" => unit_text(body, text)?,
        ParseNode::Kern { dimension, .. } if !is_wide(dimension) => text.push(' '),
        ParseNode::SupSub {
            base: Some(base),
            sup: Some(superscript),
            sub: None,
            ..
        } => {
            unit_text(base, text)?;
            text.push('^');
            unit_text(superscript, text)?;
        }
        node => match node.symbol_text()? {
            "\\cdot" | "\\cdotp" => text.push('·'),
            "\\mu" => text.push('μ'),
            "\\Omega" => text.push('Ω'),
            "\\%" => text.push('%'),
            "\u{2212}" => text.push('-'),
            "\\ " | "\\space" | "\\nobreakspace" => text.push(' '),
            symbol if symbol.starts_with('\\') => return None,
            symbol => text.push_str(symbol),
        },
    }
    Some(())
}

// Rows: which sides stand next to each other.

/// The equations of a formula, one list of rows for each pair of columns.
fn columns(nodes: &[ParseNode]) -> Vec<Vec<Row>> {
    let nodes = without_wrapping(nodes);
    if let [
        ParseNode::Array {
            body,
            cols,
            col_separation_type,
            ..
        },
    ] = nodes
    {
        return match (col_separation_type.as_deref(), cols, body.as_slice()) {
            (Some("align" | "alignat" | "gather"), _, rows) => {
                let width = rows.iter().map(Vec::len).max().unwrap_or(0);
                (0..width)
                    .step_by(2)
                    .map(|column| {
                        rows.iter()
                            .enumerate()
                            .map(|(index, cells)| {
                                let mut pieces = Vec::new();
                                for cell in cells.iter().skip(column).take(2) {
                                    pieces.extend(flat_pieces(std::slice::from_ref(cell)));
                                    pieces.push(Piece::Space);
                                }
                                Row::new(index, pieces)
                            })
                            .collect()
                    })
                    .collect()
            }
            // The `equation` environment, a table of one cell.
            (None, None, [row]) if row.len() == 1 => columns(row),
            // A matrix or a table, whose cells are not sides.
            _ => Vec::new(),
        };
    }

    let mut rows = Vec::new();
    let mut row = Vec::new();
    for piece in flat_pieces(nodes) {
        if matches!(piece, Piece::RowBreak) {
            rows.push(std::mem::take(&mut row));
        } else {
            row.push(piece);
        }
    }
    rows.push(row);
    vec![
        rows.into_iter()
            .enumerate()
            .map(|(index, pieces)| Row::new(index, pieces))
            .collect(),
    ]
}

/// The contents of a formula that is wrapped as a whole, in `\boxed` or a
/// colour.
fn without_wrapping(mut nodes: &[ParseNode]) -> &[ParseNode] {
    loop {
        let mut visible = nodes.iter().filter(|node| match node {
            ParseNode::Kern { .. }
            | ParseNode::SpacingNode { .. }
            | ParseNode::Tag { .. }
            | ParseNode::NoNumber { .. }
            | ParseNode::Internal { .. } => false,
            node => !matches!(node.symbol_text(), Some("," | "." | ";")),
        });
        let (Some(node), None) = (visible.next(), visible.next()) else {
            return nodes;
        };
        nodes = match node {
            ParseNode::OrdGroup { body, .. }
            | ParseNode::Styling { body, .. }
            | ParseNode::Sizing { body, .. }
            | ParseNode::Color { body, .. }
            | ParseNode::HBox { body, .. } => body,
            ParseNode::Enclose { label, body, .. } if label == "\\fbox" => {
                std::slice::from_ref(body.as_ref())
            }
            ParseNode::Array { .. } => return std::slice::from_ref(node),
            _ => return nodes,
        };
    }
}

struct Side {
    pieces: Vec<Piece>,
    /// Whether these pieces are the whole of a side.
    is_whole: bool,
}

impl Side {
    fn quantity(&self, reading: Reading) -> Option<Quantity> {
        if !self.is_whole {
            return None;
        }
        // A unit alone, as in `N = kg·m/s²`, is a remark about units.
        evaluate(&self.pieces, reading, 0).filter(|quantity| !quantity.only_units)
    }

    fn is_empty(&self) -> bool {
        self.pieces.iter().all(Piece::is_space)
    }
}

/// One row of a formula. There is always one more side than relations, and an
/// empty side where the row starts or ends with a relation.
struct Row {
    index: usize,
    sides: Vec<Side>,
    relations: Vec<Relation>,
}

struct Break {
    relation: Relation,
    whole_before: bool,
    whole_after: bool,
}

impl Row {
    fn new(index: usize, flat: Vec<Piece>) -> Self {
        let mut pieces = nest(flat);
        // The full stop that ends a sentence. More than one are the dots of a
        // number that goes on, as in `0.6...`.
        let mut has_full_stop = false;
        while let Some(piece) = pieces.last() {
            match piece {
                Piece::Point if !has_full_stop => has_full_stop = true,
                Piece::Comma => {}
                piece if piece.is_space() => {}
                _ => break,
            }
            pieces.pop();
        }
        let breaks = (0..pieces.len())
            .map(|index| break_at(&pieces, index))
            .collect::<Vec<_>>();
        let mut row = Self {
            index,
            sides: Vec::new(),
            relations: Vec::new(),
        };
        let mut side = Side {
            pieces: Vec::new(),
            is_whole: true,
        };
        for (piece, found) in pieces.into_iter().zip(breaks) {
            if let Some(found) = found {
                side.is_whole &= found.whole_before;
                row.relations.push(found.relation);
                row.sides.push(std::mem::replace(
                    &mut side,
                    Side {
                        pieces: Vec::new(),
                        is_whole: found.whole_after,
                    },
                ));
            } else if !matches!(piece, Piece::WideSpace) {
                side.pieces.push(piece);
            }
        }
        row.sides.push(side);
        row
    }

    /// Whether the first side carries on the last side of the row above.
    fn starts_mid_side(&self) -> bool {
        self.sides
            .first()
            .and_then(|side| side.pieces.iter().find(|piece| !piece.is_space()))
            .is_some_and(|piece| piece.is_operator() || matches!(piece, Piece::Units(_)))
    }

    fn ends_mid_side(&self) -> bool {
        self.sides
            .last()
            .and_then(|side| side.pieces.iter().rfind(|piece| !piece.is_space()))
            .is_some_and(Piece::is_operator)
    }

    /// The side that a row below starting with a relation carries on from.
    /// After a list or a remark, as in `F = 6 \text{ at } t = 2`, that is not
    /// the last side written.
    fn carried_side(&self) -> Option<&Side> {
        let is_one_chain = self
            .relations
            .iter()
            .all(|relation| matches!(relation, Relation::Equal | Relation::Approximate));
        let has_words = self
            .sides
            .iter()
            .flat_map(|side| &side.pieces)
            .any(|piece| matches!(piece, Piece::Words));
        if is_one_chain && !has_words {
            self.sides.last()
        } else {
            None
        }
    }
}

fn break_at(pieces: &[Piece], index: usize) -> Option<Break> {
    let before = pieces[..index].iter().rfind(|piece| !piece.is_space());
    let after = pieces[index + 1..].iter().find(|piece| !piece.is_space());
    match &pieces[index] {
        Piece::Relation(relation) => {
            let is_whole = *relation != Relation::Unclear;
            Some(Break {
                relation: *relation,
                whole_before: is_whole,
                whole_after: is_whole,
            })
        }
        Piece::Comma => {
            // `0,5` and `1,000` are typed for a number as often as for a list.
            let may_be_one_number = matches!(
                (before, after),
                (Some(Piece::Digit(_)), Some(Piece::Digit(_)))
            );
            Some(Break {
                relation: Relation::Break,
                whole_before: !may_be_one_number,
                whole_after: !may_be_one_number,
            })
        }
        Piece::WideSpace => {
            let is_beside_break = |piece: Option<&Piece>| {
                matches!(piece, None | Some(Piece::Relation(_) | Piece::Comma))
            };
            if is_beside_break(before) || is_beside_break(after) {
                return None;
            }
            Some(Break {
                relation: Relation::Break,
                // Set apart like this, a bracket or a word is an equation
                // number or a remark.
                whole_before: matches!(after, Some(Piece::Group(_) | Piece::Words)),
                whole_after: false,
            })
        }
        _ => None,
    }
}

fn compare_rows(mut rows: Vec<Row>, carries: bool, pairs: &mut Vec<Option<NumberMismatch>>) {
    for index in 1..rows.len() {
        if let [above, below] = &mut rows[index - 1..=index] {
            let starts_mid_side = below.starts_mid_side();
            if (starts_mid_side || above.ends_mid_side())
                && let (Some(last), Some(first)) = (above.sides.last_mut(), below.sides.first_mut())
            {
                last.is_whole &= !starts_mid_side;
                first.is_whole = false;
            }
        }
    }
    for (index, row) in rows.iter().enumerate() {
        let neighbours = row.sides.iter().zip(row.sides.iter().skip(1));
        for (position, (relation, (left, right))) in
            row.relations.iter().zip(neighbours).enumerate()
        {
            let tolerance = match relation {
                Relation::Equal => EQUAL_TOLERANCE,
                Relation::Approximate => APPROXIMATE_TOLERANCE,
                Relation::Break | Relation::Unclear => continue,
            };
            let left = if position == 0 && left.is_empty() {
                index
                    .checked_sub(1)
                    .filter(|_| carries)
                    .and_then(|above| rows.get(above)?.carried_side())
            } else {
                Some(left)
            };
            let Some(difference) = left.and_then(|left| compare_sides(left, right, tolerance))
            else {
                continue;
            };
            pairs.push(difference.map(|difference| NumberMismatch {
                row: row.index,
                left: difference.left,
                right: difference.right,
                power_of_ten: difference.power_of_ten,
            }));
        }
    }
}

/// `None` when a side is unknown, `Some(None)` when the sides agree.
fn compare_sides(left: &Side, right: &Side, tolerance: f64) -> Option<Option<Difference>> {
    let mut first = None;
    for reading in Reading::ALL {
        let difference = difference(
            &left.quantity(reading)?,
            &right.quantity(reading)?,
            tolerance,
        );
        if difference.is_none() {
            return Some(None);
        }
        first = first.or(difference);
    }
    Some(first)
}

// Quantities.

/// How to take what is written the same way for two different things. Sides
/// disagree only when they do so in every reading.
#[derive(Debug, Clone, Copy)]
struct Reading {
    /// `\log` and `\sin 30` as the keys of a calculator set to degrees, rather
    /// than the natural logarithm and radians of a mathematics text.
    like_a_calculator: bool,
    /// `1{,}500` as fifteen hundred rather than one and a half.
    comma_groups_thousands: bool,
}

impl Reading {
    const ALL: [Self; 4] = [
        Self {
            like_a_calculator: true,
            comma_groups_thousands: false,
        },
        Self {
            like_a_calculator: false,
            comma_groups_thousands: false,
        },
        Self {
            like_a_calculator: true,
            comma_groups_thousands: true,
        },
        Self {
            like_a_calculator: false,
            comma_groups_thousands: true,
        },
    ];
}

#[derive(Debug, Clone, Copy)]
struct Quantity {
    /// In SI base units.
    value: f64,
    /// The unit the numbers are written in, in SI base units. `None` once
    /// terms written in different units have been added.
    scale: Option<f64>,
    dimension: Dimension,
    has_units: bool,
    /// A unit without a number.
    only_units: bool,
    /// Half a unit of the last digit written, for a number that stands alone,
    /// and 0 for anything worked out.
    rounding: f64,
    /// The largest term of the sum this came from.
    largest_term: f64,
    /// An angle in radians, however it was written.
    is_angle: bool,
    is_power_of_ten: bool,
}

impl Quantity {
    fn number(value: f64) -> Self {
        Self {
            value,
            scale: Some(1.),
            dimension: Dimension::NONE,
            has_units: false,
            only_units: false,
            rounding: 0.,
            largest_term: value.abs(),
            is_angle: false,
            is_power_of_ten: false,
        }
    }

    fn units(units: Units) -> Self {
        Self {
            scale: Some(units.factor),
            dimension: units.dimension,
            has_units: true,
            only_units: true,
            is_angle: units.dimension.has_angle(),
            ..Self::number(units.factor)
        }
    }

    fn percent() -> Self {
        Self {
            scale: Some(0.01),
            has_units: true,
            only_units: true,
            ..Self::number(0.01)
        }
    }

    fn negated(self) -> Self {
        Self {
            value: -self.value,
            is_power_of_ten: false,
            ..self
        }
    }

    fn times(self, other: Self) -> Self {
        let rounding = if other.is_power_of_ten || other.only_units {
            self.rounding * other.value
        } else if self.is_power_of_ten {
            other.rounding * self.value
        } else {
            0.
        };
        Self {
            value: self.value * other.value,
            scale: self
                .scale
                .zip(other.scale)
                .map(|(scale, other)| scale * other),
            dimension: self.dimension.times(other.dimension),
            has_units: self.has_units || other.has_units,
            only_units: self.only_units && other.only_units,
            rounding,
            largest_term: (self.largest_term * other.value)
                .abs()
                .max((other.largest_term * self.value).abs()),
            is_angle: self.is_angle || other.is_angle,
            is_power_of_ten: self.is_power_of_ten && other.is_power_of_ten,
        }
        .without_cancelled_units()
    }

    fn over(self, other: Self) -> Option<Self> {
        if other.value == 0. {
            return None;
        }
        Some(
            Self {
                value: self.value / other.value,
                scale: self
                    .scale
                    .zip(other.scale)
                    .map(|(scale, other)| scale / other),
                dimension: self.dimension.over(other.dimension),
                has_units: self.has_units || other.has_units,
                only_units: self.only_units && other.only_units,
                rounding: if other.only_units {
                    self.rounding / other.value
                } else {
                    0.
                },
                largest_term: (self.largest_term / other.value).abs(),
                is_angle: self.is_angle && !other.is_angle,
                is_power_of_ten: false,
            }
            .without_cancelled_units(),
        )
    }

    /// `6 m / 2 m` is as plain a number as 3.
    fn without_cancelled_units(self) -> Self {
        let is_plain = self.dimension.is_none()
            && !self.dimension.has_angle()
            && self.scale.is_some_and(|scale| (scale - 1.).abs() < 1e-9);
        Self {
            has_units: self.has_units && (self.only_units || !is_plain),
            ..self
        }
    }

    fn power(self, exponent: f64) -> Option<Self> {
        let value = self.value.powf(exponent);
        if !value.is_finite() || (self.value == 0. && exponent <= 0.) {
            return None;
        }
        Some(Self {
            value,
            scale: self.scale.map(|scale| scale.powf(exponent)),
            dimension: self.dimension.power(exponent),
            rounding: 0.,
            largest_term: value.abs(),
            is_angle: false,
            is_power_of_ten: self.value == 10. && !self.has_units && exponent.fract() == 0.,
            ..self
        })
    }

    fn plus(self, other: Self) -> Option<Self> {
        // `5 kN + 3` and `100 + 5 %` leave out what the bare number is.
        if self.has_units != other.has_units
            || self.only_units
            || other.only_units
            || !self.dimension.matches(other.dimension)
        {
            return None;
        }
        Some(Self {
            value: self.value + other.value,
            scale: self
                .scale
                .zip(other.scale)
                .filter(|(scale, other)| (scale / other - 1.).abs() < 1e-9)
                .map(|(scale, _)| scale),
            rounding: 0.,
            largest_term: self.largest_term.max(other.largest_term),
            is_angle: self.is_angle || other.is_angle,
            is_power_of_ten: false,
            ..self
        })
    }

    /// The value as a bare number, for what allows only that.
    fn ratio(self) -> Option<f64> {
        (self.dimension.is_none() && !self.only_units).then_some(self.value)
    }
}

struct Difference {
    left: f64,
    right: f64,
    power_of_ten: Option<i32>,
}

fn agree(left: f64, right: f64, rounding: f64, tolerance: f64) -> bool {
    let allowed = (tolerance * left.abs().max(right.abs())).max(rounding);
    (left - right).abs() <= allowed * (1. + 1e-9)
}

fn difference(left: &Quantity, right: &Quantity, tolerance: f64) -> Option<Difference> {
    let is_nothing = |quantity: &Quantity, zero: &Quantity| {
        zero.value == 0. && quantity.value.abs() < ZERO_TOLERANCE * quantity.largest_term
    };
    if is_nothing(left, right) || is_nothing(right, left) {
        return None;
    }
    let (left_shown, right_shown) = match (left.has_units, right.has_units) {
        (true, false) => (difference_from_bare(left, right, tolerance)?, right.value),
        (false, true) => (left.value, difference_from_bare(right, left, tolerance)?),
        _ => {
            if !left.dimension.matches(right.dimension)
                || agree(
                    left.value,
                    right.value,
                    left.rounding.max(right.rounding),
                    tolerance,
                )
            {
                return None;
            }
            // `50 Hz = 314 rad/s` names the same rotation twice.
            if !left.dimension.has_same_angle(right.dimension)
                && [2. * PI, 1. / (2. * PI)]
                    .iter()
                    .any(|turn| agree(left.value * turn, right.value, 0., tolerance))
            {
                return None;
            }
            let scale = right.scale.or(left.scale).unwrap_or(1.);
            (left.value / scale, right.value / scale)
        }
    };
    let power_of_ten = power_of_ten_between(left_shown, right_shown).filter(|power| {
        *power != 0 && agree(left_shown, right_shown * 10f64.powi(*power), 0., tolerance)
    });
    Some(Difference {
        left: left_shown,
        right: right_shown,
        power_of_ten,
    })
}

fn power_of_ten_between(left: f64, right: f64) -> Option<i32> {
    let ratio = left / right;
    (ratio.is_finite() && ratio > 0.).then(|| ratio.log10().round() as i32)
}

/// Compares a quantity with a number whose unit was left out. `None` when they
/// agree up to a power of ten, which the unit may account for, and otherwise
/// what to show for the quantity.
fn difference_from_bare(united: &Quantity, bare: &Quantity, tolerance: f64) -> Option<f64> {
    // `1 mol = 6.022 × 10^23` counts particles.
    if united.dimension.has_amount() && agree(united.value * AVOGADRO, bare.value, 0., tolerance) {
        return None;
    }
    let mut closest = None;
    for scale in [united.scale, Some(1.)].into_iter().flatten() {
        let value = united.value / scale;
        let factor = 10f64.powi(power_of_ten_between(bare.value, value).unwrap_or(0));
        if agree(
            value * factor,
            bare.value,
            (united.rounding / scale * factor).max(bare.rounding),
            tolerance,
        ) {
            return None;
        }
        let distance = (value / bare.value).abs().ln().abs();
        if closest.is_none_or(|(nearest, _)| distance < nearest) {
            closest = Some((distance, value));
        }
    }
    closest.map(|(_, value)| value)
}

// Working a side out.

fn evaluate(pieces: &[Piece], reading: Reading, nesting: usize) -> Option<Quantity> {
    if nesting > MAX_NESTING {
        return None;
    }
    let mut evaluator = Evaluator {
        pieces,
        position: 0,
        reading,
        nesting,
    };
    let quantity = evaluator.sum()?;
    evaluator.skip_spaces();
    (evaluator.position == pieces.len() && quantity.value.is_finite()).then_some(quantity)
}

/// What a factor looks like, which decides what may stand right behind it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Factor {
    Number {
        is_integer: bool,
    },
    /// A number with `%` or a degree sign.
    Marked,
    Units {
        divides: bool,
    },
    Fraction {
        of_integers: bool,
    },
    Group {
        of_integer: bool,
    },
    Function,
    Other,
}

/// Factors written next to each other with no sign between them.
struct Run {
    quantity: Quantity,
    factors: usize,
    is_number_with_units: bool,
}

struct Evaluator<'a> {
    pieces: &'a [Piece],
    position: usize,
    reading: Reading,
    /// How many groups these pieces stand in.
    nesting: usize,
}

impl<'a> Evaluator<'a> {
    /// Works out what stands inside one of these pieces.
    fn inner(&self, pieces: &[Piece]) -> Option<Quantity> {
        evaluate(pieces, self.reading, self.nesting + 1)
    }

    fn peek(&self) -> Option<&'a Piece> {
        self.pieces.get(self.position)
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(Piece::Space)) {
            self.position += 1;
        }
    }

    fn sum(&mut self) -> Option<Quantity> {
        let mut total = self.term()?;
        loop {
            self.skip_spaces();
            let is_minus = match self.peek() {
                Some(Piece::Plus) => false,
                Some(Piece::Minus) => true,
                _ => return Some(total),
            };
            self.position += 1;
            self.skip_spaces();
            if matches!(self.peek(), Some(Piece::Plus | Piece::Minus)) {
                return None;
            }
            let term = self.term()?;
            total = total.plus(if is_minus { term.negated() } else { term })?;
        }
    }

    fn term(&mut self) -> Option<Quantity> {
        let mut product = self.run()?.quantity;
        let mut has_divided_by_units = false;
        loop {
            self.skip_spaces();
            let divides = match self.peek() {
                Some(Piece::Times) => false,
                Some(Piece::Slash) => true,
                _ => return Some(product),
            };
            self.position += 1;
            let next = self.run()?;
            if divides {
                // `1/2\pi` is written for π/2 and for 1/(2π), but in
                // `6 m/2 s` the seconds belong to the 2.
                if next.factors > 1 && !(next.is_number_with_units && product.has_units) {
                    return None;
                }
                has_divided_by_units |= next.quantity.has_units;
                product = product.over(next.quantity)?;
            } else {
                // `J/kg · K` is written for J/(kg K).
                if next.quantity.only_units && has_divided_by_units {
                    return None;
                }
                product = product.times(next.quantity);
            }
        }
    }

    fn run(&mut self) -> Option<Run> {
        self.skip_spaces();
        let is_negative = matches!(self.peek(), Some(Piece::Minus));
        if is_negative || matches!(self.peek(), Some(Piece::Plus)) {
            self.position += 1;
            self.skip_spaces();
        }
        let (mut quantity, first) = self.factor()?;
        let mut last = first;
        let mut factors = 1;
        loop {
            self.skip_spaces();
            if !self.is_at_factor() {
                break;
            }
            let (next_quantity, next) = self.factor()?;
            let can_multiply = match (last, next) {
                // `W/m² K` is written for W/(m² K).
                (Factor::Units { divides: false }, Factor::Units { .. }) => true,
                (Factor::Units { .. }, _) | (_, Factor::Number { .. }) => false,
                // `20° C` is a temperature.
                (Factor::Marked, Factor::Units { .. }) => false,
                // `2½`, and the equation number in `= 6 (2)`.
                (Factor::Number { is_integer: true }, Factor::Fraction { of_integers: true })
                | (Factor::Number { .. }, Factor::Group { of_integer: true }) => false,
                _ => true,
            };
            if !can_multiply {
                return None;
            }
            quantity = quantity.times(next_quantity);
            last = next;
            factors += 1;
        }
        Some(Run {
            quantity: if is_negative {
                quantity.negated()
            } else {
                quantity
            },
            factors,
            is_number_with_units: factors == 2
                && matches!(first, Factor::Number { .. })
                && matches!(last, Factor::Units { .. }),
        })
    }

    fn is_at_factor(&self) -> bool {
        matches!(
            self.peek(),
            Some(
                Piece::Digit(_)
                    | Piece::Point
                    | Piece::Group(_)
                    | Piece::Fraction(..)
                    | Piece::Root { .. }
                    | Piece::Pi
                    | Piece::Euler { .. }
                    | Piece::Function(_)
                    | Piece::Units(_)
            )
        )
    }

    fn factor(&mut self) -> Option<(Quantity, Factor)> {
        let (quantity, factor) = match self.peek()? {
            Piece::Digit(_) | Piece::Point => self.number()?,
            piece => {
                self.position += 1;
                self.factor_in(piece)?
            }
        };
        self.with_postfix(quantity, factor)
    }

    fn factor_in(&mut self, piece: &Piece) -> Option<(Quantity, Factor)> {
        Some(match piece {
            Piece::Group(pieces) => {
                let quantity = self.inner(pieces)?;
                let factor = if quantity.only_units {
                    Factor::Units { divides: false }
                } else {
                    Factor::Group {
                        of_integer: is_integer(pieces),
                    }
                };
                (quantity, factor)
            }
            Piece::Fraction(numerator, denominator) => {
                let quantity = self.inner(numerator)?.over(self.inner(denominator)?)?;
                let factor = if quantity.only_units {
                    Factor::Units { divides: true }
                } else {
                    Factor::Fraction {
                        of_integers: is_integer(numerator) && is_integer(denominator),
                    }
                };
                (quantity, factor)
            }
            Piece::Root { index, body } => {
                let index = match index {
                    Some(index) => self.inner(index)?.ratio()?,
                    None => 2.,
                };
                if index < 1. {
                    return None;
                }
                let quantity = self.inner(body)?.power(1. / index)?;
                (quantity, Factor::Other)
            }
            Piece::Pi => {
                let quantity = Quantity {
                    is_angle: true,
                    ..Quantity::number(PI)
                };
                (quantity, Factor::Other)
            }
            Piece::Euler { upright } => {
                let Some(Piece::Superscript(exponent)) = self.peek() else {
                    return None;
                };
                // An italic e squared is as often a thickness.
                if !upright && matches!(exponent.as_slice(), [Piece::Digit('2'..='4')]) {
                    return None;
                }
                self.position += 1;
                let quantity = Quantity::number(self.inner(exponent)?.ratio()?.exp());
                (quantity, Factor::Other)
            }
            Piece::Units(units) => (
                Quantity::units(*units),
                Factor::Units {
                    divides: units.divides,
                },
            ),
            Piece::Function(function) => (self.function(function)?, Factor::Function),
            _ => return None,
        })
    }

    /// Applies an exponent, a percent sign or a degree sign.
    fn with_postfix(
        &mut self,
        mut quantity: Quantity,
        mut factor: Factor,
    ) -> Option<(Quantity, Factor)> {
        if let Some(Piece::Superscript(exponent)) = self.peek() {
            // `\frac{1}{2}^2` and `\sin(x)^2` leave open what is squared.
            if matches!(
                factor,
                Factor::Fraction { .. } | Factor::Function | Factor::Units { .. }
            ) {
                return None;
            }
            self.position += 1;
            quantity = quantity.power(self.inner(exponent)?.ratio()?)?;
            factor = match factor {
                Factor::Number { .. } => Factor::Number { is_integer: false },
                _ => Factor::Other,
            };
        }
        let start = self.position;
        self.skip_spaces();
        let mark = match self.peek() {
            Some(Piece::Percent) => Quantity::percent(),
            Some(Piece::Degree) => Quantity::units(Units::degree()),
            _ => {
                self.position = start;
                return Some((quantity, factor));
            }
        };
        self.position += 1;
        if quantity.has_units {
            return None;
        }
        Some((quantity.times(mark), Factor::Marked))
    }

    fn number(&mut self) -> Option<(Quantity, Factor)> {
        let mut whole = self.digits();
        if (1..=3).contains(&whole.len()) && !whole.starts_with('0') {
            while let Some(group) = self.digit_group(3) {
                whole.push_str(&group);
            }
        }
        let mut fraction = String::new();
        let has_comma = matches!(self.peek(), Some(Piece::DecimalComma));
        if (has_comma || matches!(self.peek(), Some(Piece::Point)))
            && matches!(self.pieces.get(self.position + 1), Some(Piece::Digit(_)))
        {
            self.position += 1;
            fraction = self.digits();
            while fraction.len().is_multiple_of(3)
                && let Some(group) = self.digit_group(1)
            {
                fraction.push_str(&group);
            }
        }
        if whole.is_empty() && fraction.is_empty() {
            return None;
        }
        // `5.10^3` is also written for 5 × 10³.
        if !has_comma && fraction == "10" && matches!(self.peek(), Some(Piece::Superscript(_))) {
            return None;
        }
        if has_comma
            && self.reading.comma_groups_thousands
            && fraction.len() == 3
            && (1..=3).contains(&whole.len())
            && !whole.starts_with('0')
        {
            whole.push_str(&fraction);
            fraction.clear();
        }
        let value = format!("{whole}.{fraction}0").parse().ok()?;
        let quantity = Quantity {
            rounding: 0.5 * 10f64.powi(-(fraction.len() as i32)),
            ..Quantity::number(value)
        };
        let is_integer = fraction.is_empty();
        Some((quantity, Factor::Number { is_integer }))
    }

    fn digits(&mut self) -> String {
        let mut digits = String::new();
        while let Some(Piece::Digit(digit)) = self.peek() {
            digits.push(*digit);
            self.position += 1;
        }
        digits
    }

    /// A space and then at least `shortest` and at most three digits.
    fn digit_group(&mut self, shortest: usize) -> Option<String> {
        let start = self.position;
        self.skip_spaces();
        if self.position > start {
            let digits = self.digits();
            if (shortest..=3).contains(&digits.len()) {
                return Some(digits);
            }
        }
        self.position = start;
        None
    }

    fn function(&mut self, function: &Function) -> Option<Quantity> {
        self.skip_spaces();
        let argument = if let Some(Piece::Group(pieces)) = self.peek() {
            self.position += 1;
            if matches!(
                self.peek(),
                Some(Piece::Superscript(_) | Piece::Degree | Piece::Percent)
            ) {
                return None;
            }
            self.inner(pieces)?
        } else {
            self.open_argument()?
        };
        let value = argument.ratio()?;
        let angle = if argument.is_angle || !self.reading.like_a_calculator {
            value
        } else {
            value.to_radians()
        };
        let power = match &function.power {
            Some(power) => Some(self.inner(power)?.ratio()?),
            None => None,
        };
        let is_inverse = power == Some(-1.);
        let result = match function.name {
            FunctionName::Sine if is_inverse => return inverse(value.asin()),
            FunctionName::Cosine if is_inverse => return inverse(value.acos()),
            FunctionName::Tangent if is_inverse => return inverse(value.atan()),
            _ if power.is_some_and(|power| power < 1.) => return None,
            FunctionName::ArcSine if power.is_none() => return inverse(value.asin()),
            FunctionName::ArcCosine if power.is_none() => return inverse(value.acos()),
            FunctionName::ArcTangent if power.is_none() => return inverse(value.atan()),
            FunctionName::ArcSine | FunctionName::ArcCosine | FunctionName::ArcTangent => {
                return None;
            }
            FunctionName::Sine => angle.sin(),
            FunctionName::Cosine => angle.cos(),
            // The tangent of a right angle comes out as a huge number.
            FunctionName::Tangent => Some(angle.tan()).filter(|value| value.abs() < 1e12)?,
            FunctionName::NaturalLogarithm => value.ln(),
            FunctionName::Exponential => value.exp(),
            FunctionName::Logarithm => {
                let base = match &function.base {
                    Some(base) => self.inner(base)?.ratio()?,
                    None if self.reading.like_a_calculator => 10.,
                    None => E,
                };
                value.ln() / base.ln()
            }
        };
        let result = result.powf(power.unwrap_or(1.));
        // Sines and cosines run to 1, so what floating point leaves of
        // cos 90° is nothing beside them.
        let largest_term = match function.name {
            FunctionName::Sine | FunctionName::Cosine | FunctionName::Tangent => {
                result.abs().max(1.)
            }
            _ => result.abs(),
        };
        result.is_finite().then(|| Quantity {
            largest_term,
            ..Quantity::number(result)
        })
    }

    /// The argument of a function written without brackets. `None` when it is
    /// not plain where the argument ends, as in `\ln 2 \times 3` or `\sin x/2`.
    fn open_argument(&mut self) -> Option<Quantity> {
        let first = self.peek()?;
        let (mut argument, factor) = match first {
            Piece::Digit(_)
            | Piece::Point
            | Piece::Pi
            | Piece::Fraction(..)
            | Piece::Root { .. }
            | Piece::Euler { .. } => self.factor()?,
            _ => return None,
        };
        let is_closed =
            factor == Factor::Marked || matches!(first, Piece::Fraction(..) | Piece::Root { .. });
        self.skip_spaces();
        if matches!(factor, Factor::Number { .. }) && matches!(self.peek(), Some(Piece::Pi)) {
            argument = argument.times(self.factor()?.0);
            self.skip_spaces();
        }
        match self.peek() {
            Some(Piece::Slash) => None,
            Some(Piece::Times) if !is_closed => None,
            Some(Piece::Units(_) | Piece::Function(_)) => Some(argument),
            _ if self.is_at_factor() => None,
            _ => Some(argument),
        }
    }
}

/// An angle worked out from its sine, cosine or tangent, which people write
/// down in degrees with or without the sign.
fn inverse(angle: f64) -> Option<Quantity> {
    angle.is_finite().then(|| Quantity {
        value: angle,
        largest_term: angle.abs(),
        only_units: false,
        ..Quantity::units(Units::degree())
    })
}

fn is_integer(pieces: &[Piece]) -> bool {
    pieces
        .iter()
        .all(|piece| matches!(piece, Piece::Digit(_) | Piece::Space))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn assert_silent(formulas: &[&str]) {
        for source in formulas {
            assert!(ratex_parser::parse(source).is_ok(), "{source} should parse");
            assert_eq!(check_numbers(source), None, "{source}");
        }
    }

    /// Right, and really worked out rather than passed over.
    #[track_caller]
    fn assert_right(formulas: &[&str]) {
        assert_silent(formulas);
        for source in formulas {
            assert!(count_checked_pairs(source) > 0, "{source} was not checked");
        }
    }

    /// Not enough is known to compare anything.
    #[track_caller]
    fn assert_unknown(formulas: &[&str]) {
        assert_silent(formulas);
        for source in formulas {
            assert_eq!(count_checked_pairs(source), 0, "{source} was checked");
        }
    }

    #[track_caller]
    fn assert_wrong(source: &str, row: usize, left: f64, right: f64) -> Option<i32> {
        let mismatch = check_numbers(source).unwrap_or_else(|| panic!("{source} is wrong"));
        assert_eq!(mismatch.row, row, "{source}");
        for (found, expected) in [(mismatch.left, left), (mismatch.right, right)] {
            assert!(
                (found - expected).abs() <= 1e-3 * expected.abs().max(1e-9),
                "{source}: {mismatch:?}, expected {left} and {right}"
            );
        }
        mismatch.power_of_ten
    }

    #[test]
    fn right_arithmetic_is_silent() {
        assert_right(&[
            r"250 \times 2 = 500",
            r"2 + 3 \cdot 4 = 14",
            r"-2^2 = -4",
            r"(-2)^2 = 4",
            r"2 \times (-3) = -6",
            r"2 \times -3 = -6",
            r"100/10/2 = 5",
            r"2^{10} = 1024",
            r"2^{3^2} = 512",
            r"\frac{1 + 2}{4} = 0.75",
            r"\dfrac{1}{2} + \tfrac{1}{4} = 0.75",
            r"\sqrt{16} = 4",
            r"\sqrt[3]{27} = 3",
            r"2\left(3 + 4\right) = 14",
            r"2[3 + (4 - 1)] = 12",
            r"\bigl(2 + 3\bigr)^2 = 25",
            r"(2)(3) = 6",
            r"2\sqrt{9} = 6",
            r"2\pi = 6.283",
            r"5 \times 10^{-3} = 0.005",
            r"0{,}5\text{ m} \times 2\text{ m} = 1\text{ m}^2",
            r"{10}^3 = 1000",
            r"2 × 3 = 6",
            r".5 + .5 = 1",
            r"\mathbf{2} \times 3 = \boxed{6}",
            r"\boxed{2 + 3 = 5}",
            r"{\color{red} 2 + 3} = 5",
            r"\displaystyle 2 + 3 = 5",
            r"5 - 5 = 0",
        ]);
    }

    #[test]
    fn rounded_results_are_right() {
        assert_right(&[
            r"\frac{1}{3} = 0.33",
            r"\frac{2}{3} = 0.7",
            r"\frac{2}{3} \approx 0.65",
            r"1.234 \times 5.678 = 7.01",
            r"\frac{1}{3} = 3 \times 10^{-1}",
            r"\frac{7}{2} = 4",
            r"\pi \approx \frac{22}{7} \approx 3.1",
            r"2^{10} = 1024 \approx 10^3",
            r"99.5 - 100 = 0",
            r"1000 \times 1.01 - 1005 = 0",
            r"0.0 = \frac{100 - 99}{25}",
        ]);
    }

    #[test]
    fn numbers_are_read_as_they_are_written() {
        assert_right(&[
            r"3{,}5 \times 2 = 7",
            r"0{,}125 \times 8 = 1",
            r"1\,000 + 1 = 1\,001",
            r"12\,500 \times 2 = 25\,000",
            r"1\ 000\ 000 = 10^6",
            r"10 000 + 1 = 10001",
            r"3.141\,59 = \pi",
            r"1{,}500 \times 2 = 3000",
            r"1{,}225 \times 2 = 2{,}45",
            r"2 \times 3 = 6.",
            r"2 \times 3 = 6,",
        ]);
        assert_unknown(&[
            r"\frac{1}{2} = 0,5",
            r"3 \times 500 = 1,500",
            r"3\,4 = 12",
            r"2\frac{3}{4} = 2.75",
            r"1.2.3 = 5",
            r"0.(3) = 1",
            r"2^3 4 = 32",
            r"5.10^3 = 5000",
            r"2.10^5 \times 3 = 6.10^5",
            r"210.{10}^{3}\,\text{MPa} = 210\,\text{GPa}",
            r"\frac{2}{3} = 0.6...",
            r"\frac{2}{3} = 0.6\ldots",
        ]);
        assert_right(&[r"5.10 \times 10^3 = 5100", r"1.1^2 = 1.21"]);
    }

    #[test]
    fn units_are_converted() {
        assert_right(&[
            r"1000\,\text{N} = 1\,\text{kN}",
            r"\frac{5000}{200} = 25\,\text{MPa}",
            r"\frac{5000\,\text{N}}{200\,\text{mm}^2} = 25\,\text{MPa}",
            r"\frac{50\,\text{kN}}{200\,\text{mm}^2} = 250",
            r"5 \times 200 = 1\,\text{kN}",
            r"1\,\text{m} + 20\,\text{cm} = 1.2\,\text{m}",
            r"1\,\text{m} + 20\,\text{cm} = 120",
            r"90\,\text{km/h} = 25\,\text{m/s}",
            r"25 = 90\,\text{km/h}",
            r"1.5\,\text{h} = 90\,\text{min}",
            r"1.5\,\text{h} = 5400",
            r"1\,\mathrm{bar} = 10^5\,\mathrm{Pa}",
            r"1\,\text{L} = 1\,\text{dm}^3",
            r"2\,\mathrm{kg\cdot m/s^2} = 2\,\text{N}",
            r"2\,\text{kg}\cdot\text{m/s}^2 = 2\,\text{N}",
            r"5\,\text{J}/\text{kg} = 5\,\mathrm{J\,kg^{-1}}",
            r"6\,\text{m}/2\,\text{s} = 3\,\text{m/s}",
            r"200\,\frac{\text{N}}{\text{mm}^2} = 200\,\text{MPa}",
            r"\sqrt{16\,\text{m}^2} = 4\,\text{m}",
            r"(2\,\text{m})^3 = 8\,\text{m}^3",
            r"5\,\mu\text{m} = 5 \times 10^{-6}\,\text{m}",
            r"\frac{6\,\text{m}}{2\,\text{m}} = 3",
            r"5\,\text{kN} - 5\,\text{kN} = 0",
            r"50\,\text{Hz} = 314\,\text{rad/s}",
            r"1\,\text{mol} = 6.022 \times 10^{23}",
        ]);
    }

    #[test]
    fn unknown_or_missing_units_are_silent() {
        assert_unknown(&[
            r"1500\,\text{rpm} = 157\,\text{rad/s}",
            r"5\,\text{Nm} = 6\,\text{Nm}",
            r"20\,^\circ\text{C} = 293\,\text{K}",
            r"20\,\text{°C} = 293\,\text{K}",
            r"5\,\text{J/kg}\,\text{K} = 7\,\text{J/kg}\,\text{K}",
            r"10/2\,\text{m} = 7\,\text{m}",
            r"\text{N} = \text{kg}\cdot\text{m/s}^2",
            r"5\,\text{kN} + 3 = 9\,\text{kN}",
            r"100 + 5\% = 105",
            r"6 \text{ pieces} = 7",
        ]);
        assert_silent(&[r"5\,\text{kg} = 49\,\text{N}", r"5000\,\text{N} = 5"]);
    }

    #[test]
    fn percents_angles_and_functions() {
        assert_right(&[
            r"0.25 = 25\%",
            r"\frac{5}{20} \times 100 = 25\,\%",
            r"\sin 30^\circ = 0.5",
            r"\sin(30^{\circ}) = 0.5",
            r"500 \cos 60^\circ = 250",
            r"500 \cos 60^\circ\,\text{N} = 250\,\text{N}",
            r"\sin 30 = 0.5",
            r"\sin\frac{\pi}{6} = 0.5",
            r"\cos 2\pi = 1",
            r"\cos 90^\circ = 0",
            r"5 \times 10^6 \cos 90^\circ = 0.00",
            r"\sin^2 30^\circ + \cos^2 30^\circ = 1",
            r"\tan^{-1}(1) = 45^\circ",
            r"\arctan(1) = 45",
            r"\arctan 1 = 0.785",
            r"180^\circ = \pi",
            r"\ln(e^{0.5}) = 0.5",
            r"\log 1000 = 3",
            r"\log(2.718) = 1",
            r"\log_2 8 = 3",
            r"\exp(0) = 1",
            r"2\mathrm{e}^{2} = 14.78",
        ]);
        assert_unknown(&[
            r"\ln 2 \times 3 = 7",
            r"\sin \pi/6 = 0.3",
            r"\sin(30^\circ)^2 = 7",
            r"e^2 = 9",
            r"\tan 90^\circ = 3",
            r"1/2\pi = 0.159",
            r"\sqrt{-1} = 1",
            r"\frac{1}{0} = 1",
        ]);
    }

    #[test]
    fn letters_and_single_numbers_are_silent() {
        assert_unknown(&[
            "x = 3",
            "x = 3 = y",
            "F = 2a",
            r"R_1 = 5 = R_2",
            "5! = 120",
            "f(2) = 4",
            r"|{-3}| = 3",
            r"5 \pm 1 = 7",
            r"\sum_{i=1}^{3} 2 = 6",
            r"\binom{4}{2} = 6",
            r"1 + 2 + \dots = 9",
            r"\lfloor 2.5 \rfloor = 2",
            r"101_2 = 5",
            r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix} = 5",
            r"\begin{matrix} 1 = 2 \\ 3 = 4 \end{matrix}",
            r"0.25 = 25%",
        ]);
    }

    #[test]
    fn other_relations_break_the_chain() {
        assert_unknown(&[
            r"6 \neq 7",
            "5 < 7",
            r"5 \Rightarrow 7",
            r"20 \to 80 = 60",
            "1:20 = 0.05",
            r"17 \equiv 5 \pmod{12}",
            r"17 = 5 \pmod{12}",
            r"5 \overset{!}{=} 7",
            "x = 2, y = 3",
            r"x = 2 \quad y = 3",
            "]0;1[ = 5",
            r"P(X = 2) = 0.3",
        ]);
        assert_right(&[
            r"2 \times 3 = 6 \quad (2)",
            r"2 \times 3 = 6 \quad\Rightarrow\quad x = 7",
            r"2 \times 60 = 120 < 355",
            r"x = 2 \times 3 = 6, \; y = 7",
        ]);
        assert_eq!(
            assert_wrong(r"2 \times 3 = 7 \Rightarrow x = 7", 0, 6., 7.),
            None
        );
        assert_eq!(assert_wrong(r"5 > 4 = 2 + 3", 0, 4., 5.), None);
    }

    #[test]
    fn wrong_sums_are_reported() {
        for (source, left, right) in [
            (r"250 \times 2 = 600", 500., 600.),
            (r"500 = 480", 500., 480.),
            (r"\frac{1}{3} = 0.36", 1. / 3., 0.36),
            (r"\frac{1}{3} \approx 0.36", 1. / 3., 0.36),
            (r"2 + 2 = 4 = 5", 4., 5.),
            (r"x = 2 + 2 = 5", 4., 5.),
            (r"3{,}5 \times 2 = 8", 7., 8.),
            (r"\sin 30^\circ = 0.6", 0.5, 0.6),
            (r"\sqrt{2} = 1.7", 2f64.sqrt(), 1.7),
            (r"\frac{5000}{200} = 30\,\text{MPa}", 25., 30.),
            (r"5\,\text{N} \times 2 = 12\,\text{N}", 10., 12.),
            // Off by 60, 3600 or 2π and a power of ten.
            (r"5 \times 6 = 18\,\text{N}", 30., 18.),
            (r"2 \times 30 = 36\,\text{N}", 60., 36.),
            (r"\frac{5000}{200} = 15\,\text{MPa}", 25., 15.),
            (r"\frac{5000}{200} = 90\,\text{MPa}", 25., 90.),
            (r"3 \times 5 = 9\,\text{kN}", 15., 9.),
            (r"\frac{100}{4} = 15\,\text{m/s}", 25., 15.),
            (r"5 \times 2 = 12\,\text{mol}", 10., 12.),
            (r"1.0\,\text{kN} = 700\,\text{N}", 1000., 700.),
            (r"25\,\text{MPa} = 30\,\text{MPa}", 25., 30.),
            (r"\frac{1}{5} = 27\%", 0.2, 0.27),
            (r"100 - 90 = 0", 10., 0.),
            (r"\boxed{2 + 3 = 7}.", 5., 7.),
        ] {
            assert_eq!(assert_wrong(source, 0, left, right), None, "{source}");
        }
    }

    #[test]
    fn a_power_of_ten_is_named() {
        for (source, left, right, power) in [
            (r"500\,\text{N} = 0.5\,\text{N}", 500., 0.5, 3),
            (r"0.5 = 500", 0.5, 500., -3),
            (r"1\,\text{kN} = 100\,\text{N}", 1000., 100., 1),
            (r"\frac{1}{4} = 25", 0.25, 25., -2),
        ] {
            assert_eq!(
                assert_wrong(source, 0, left, right),
                Some(power),
                "{source}"
            );
        }
    }

    #[test]
    fn rows_continue_the_row_above() {
        assert_right(&[
            r"\begin{aligned} x &= 2 + 3 \\ &= 5 \end{aligned}",
            r"\begin{align*} 2 + 3 &= 5 \\ 4 + 4 &= 8 \end{align*}",
            r"2 + 3 \\ = 5",
            r"\begin{gathered} 2 + 3 = 5 \\ 1 + 1 = 2 \end{gathered}",
            r"\begin{equation} 2 + 3 = 5 \end{equation}",
        ]);
        assert_unknown(&[
            r"\begin{aligned} 10 &= 2 + 3 \\ &\quad + 5 \end{aligned}",
            r"\begin{aligned} 10 &= 2 + 3 + \\ &\quad 5 \end{aligned}",
            r"\begin{aligned} 10 &= 2 + 3 \\ &\phantom{=} + 5 \end{aligned}",
            r"\begin{aligned} a &= 4 \text{ at } t = 2 \\ &= 3 + 1 \end{aligned}",
            r"\begin{aligned} a &= 4, & b &= 2 \\ c &= 3, & d &= 1 \end{aligned}",
            r"\begin{aligned} x &= 2 & &= 3 \\ y &= 4 & &= 5 \end{aligned}",
        ]);
        assert_eq!(
            assert_wrong(
                r"\begin{aligned} F &= 2 \times 250 \\ &= 600 \end{aligned}",
                1,
                500.,
                600.
            ),
            None
        );
        assert_eq!(
            assert_wrong(
                r"\begin{aligned} 2 + 3 &= 5 \\ 4 + 4 &= 9 \end{aligned}",
                1,
                8.,
                9.
            ),
            None
        );
    }

    #[test]
    fn a_mismatch_is_described_in_a_few_words() {
        let description = |source: &str| {
            check_numbers(source)
                .unwrap_or_else(|| panic!("{source} is wrong"))
                .description()
        };
        assert_eq!(description(r"250 \times 2 = 480"), "Left 500, right 480");
        assert_eq!(
            description(r"500\,\text{N} = 0.5\,\text{N}"),
            "Left 500, right 0.5: a factor of 1000 apart"
        );
        assert_eq!(
            description(r"\frac{1}{3} = 0.36"),
            "Left 0.3333, right 0.36"
        );
        assert_eq!(
            description(r"2 \times 10^{12} = 3 \times 10^{12}"),
            "Left 2 × 10^12, right 3 × 10^12"
        );
    }

    /// RaTeX keeps brackets as a flat list, so it draws any number of them.
    /// Formulas are checked on threads with small stacks.
    #[test]
    fn deep_brackets_do_not_overflow_the_stack() {
        let bracketed = |depth: usize, inner: &str| {
            format!("{}{inner}{}", "(".repeat(depth), ")".repeat(depth))
        };
        let mut nested = "1".to_string();
        for _ in 0..10 {
            nested = format!(r"\frac{{{}}}{{1}}", bracketed(30, &nested));
        }
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                assert_right(&[&format!("{} = 1", bracketed(10, "1"))]);
                assert_unknown(&[
                    &format!("{} = 1", bracketed(20_000, "1")),
                    &format!("{nested} = 1"),
                ]);
            })
            .expect("the thread starts")
            .join()
            .expect("deep brackets are left unknown");
    }

    #[test]
    fn half_typed_formulas_do_not_panic() {
        for source in [
            "1 =",
            "= 1",
            "=",
            "1 = 2 +",
            "1 = \\",
            "1 = 2^",
            "1 = (",
            "1 = )",
            r"1 \approx",
            r"1 = \text{",
            r"1 = \sqrt{}",
            r"1 = \frac{}{}",
            r"1 = {}^2",
            r"1 = \sin",
            "1 == 2",
            r"1 = \log_{} 2",
            r"1 = \frac{1}{",
            r"2 = 2\,",
            r"\\ = 1 \\",
            "1 = .",
            "1 = ,",
            "1 = {,}5",
        ] {
            assert_eq!(check_numbers(source), None, "{source}");
        }
    }
}
