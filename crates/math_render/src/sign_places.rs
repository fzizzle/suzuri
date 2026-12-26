//! Which sign of a drawn formula belongs to which place in its source, so that a click on a sign
//! leads there.
//!
//! The engine keeps the place of a letter, but not in what it draws, and it does not keep the
//! place of a construct such as a fraction at all. So the formula is laid out a second time with
//! every sign in a colour of its own, which moves nothing, and what a construct was written as is
//! looked up in the source between the letters beside it.

use std::{cmp::Ordering, collections::HashMap, ops::Range};

use ratex_font::{FontId, get_char_metrics};
use ratex_layout::{LayoutOptions, to_display_list};
use ratex_parser::{
    Mode, ParseNode as Node,
    parse_node::{ArrayTag, AtomFamily},
};
use ratex_types::{Color, DisplayItem, PathCommand, display_item::DisplayList};

use crate::{
    MathStyle, RowPlace,
    cover_rows::{Token, Tokens},
    equation_numbers, font_spacing, lay_out_boxes, literal_text,
    row_places::row_places,
};

/// How many spaces a formula is parsed behind. The place of a sign that a macro of the engine
/// writes is counted in the text of that macro. All of those are shorter than this, so such a
/// place is not taken for one in the source.
const SPACE_BEFORE: usize = 4096;

/// How much of an accent's glyph is ink, from its top. The rest reaches down over the letter.
const ACCENT_HEIGHT_EM: f64 = 0.25;

/// Where a sign is drawn in the picture of a formula, in em from the top left of the picture,
/// margin included (as `RenderedMath` measures).
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnSign {
    pub left_em: f32,
    pub right_em: f32,
    pub top_em: f32,
    pub bottom_em: f32,
    /// For a sign of a font, the line it stands on and its size: 1 beside text, less in an index.
    pub letter: Option<Letter>,
    /// The bytes of the source that drew it.
    pub source: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Letter {
    pub baseline_em: f32,
    pub scale: f32,
}

/// Where each sign of `source` is drawn. `None` when the formula cannot be drawn.
pub fn sign_places(source: &str, style: MathStyle) -> Option<Vec<DrawnSign>> {
    let (signs, _) = drawn_signs(source, style)?;
    let edge = crate::EDGE_EM as f32;
    let signs = signs.into_iter().map(|sign| DrawnSign {
        left_em: sign.left as f32 + edge,
        right_em: sign.right as f32 + edge,
        top_em: sign.top as f32 + edge,
        bottom_em: sign.bottom as f32 + edge,
        letter: sign.letter.map(|(baseline, scale)| Letter {
            baseline_em: baseline as f32 + edge,
            scale: scale as f32,
        }),
        source: sign.source,
    });
    Some(signs.collect())
}

/// The place in `source` for a point of its picture, which is given in em from the top left of the
/// picture, margin included (as `RenderedMath` measures). It is
/// before the sign that is drawn there when the point is in the left half of that sign, and after
/// it otherwise. Beside the signs it is the nearest one that counts, in the row of the point if
/// the formula has rows.
///
/// `None` when the formula cannot be drawn, or nothing in it is known to belong to a place.
pub fn source_position(source: &str, style: MathStyle, x_em: f32, y_em: f32) -> Option<usize> {
    let (signs, rows) = drawn_signs(source, style)?;
    // The signs and rows here are measured from the typesetter's box, inside the margin.
    let edge = crate::EDGE_EM as f32;
    let (x_em, y_em) = (x_em - edge, y_em - edge);
    let (x, y) = (f64::from(x_em), f64::from(y_em));
    let rows_left = rows.iter().map(|row| row.left_em).reduce(f32::min);
    let is_left_of_rows = rows_left
        .is_some_and(|left| x_em < left && signs.iter().any(|sign| sign.right <= f64::from(left)));
    let row = rows
        .iter()
        .find(|row| (row.top_em..row.bottom_em).contains(&y_em))
        .filter(|_| !is_left_of_rows);
    let is_in_row = |sign: &SignPlace| {
        let middle = ((sign.top + sign.bottom) / 2.) as f32;
        row.is_none_or(|row| (row.top_em..row.bottom_em).contains(&middle))
    };
    let rank = |sign: &SignPlace| {
        let distance = sign.distance(x, y);
        // One sign can be drawn over another, as a root is over what is in it.
        let area = (sign.right - sign.left) * (sign.bottom - sign.top);
        (distance > 0. && !is_in_row(sign), distance, area)
    };
    let nearest = signs.iter().min_by(|left, right| {
        rank(left)
            .partial_cmp(&rank(right))
            .unwrap_or(Ordering::Equal)
    })?;
    if x < (nearest.left + nearest.right) / 2. {
        Some(nearest.source.start)
    } else {
        Some(nearest.source.end)
    }
}

/// Where a sign is drawn, in em from the top left of the formula.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SignPlace {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    /// The baseline of a glyph and its scale.
    pub letter: Option<(f64, f64)>,
    /// From where its left half leads to where its right half leads.
    pub source: Range<usize>,
    /// Which parts of the drawing it is.
    pub items: Vec<usize>,
    /// Whether it stands between two others, as `+` and `=` do.
    pub is_operator: bool,
}

impl SignPlace {
    pub fn distance(&self, x: f64, y: f64) -> f64 {
        let beside = (self.left - x).max(x - self.right).max(0.);
        let above = (self.top - y).max(y - self.bottom).max(0.);
        beside.hypot(above)
    }
}

fn drawn_signs(source: &str, style: MathStyle) -> Option<(Vec<SignPlace>, Vec<RowPlace>)> {
    draw_signs(source, style).map(|drawn| (drawn.signs, drawn.rows))
}

/// A formula as it is drawn, with the place of each of its signs.
pub(crate) struct DrawnSigns {
    pub list: DisplayList,
    pub signs: Vec<SignPlace>,
    /// Measured from the typesetter's box, as the signs are.
    pub rows: Vec<RowPlace>,
    /// Whether it is known of everything in the drawing what in the source draws it.
    pub is_all_known: bool,
    /// Whether the formula held commands the engine did not know.
    pub has_unknown: bool,
}

pub(crate) fn draw_signs(source: &str, style: MathStyle) -> Option<DrawnSigns> {
    let options = LayoutOptions {
        style: style.into(),
        ..Default::default()
    };
    let mut read = read_apart(source)?;
    let root = lay_out_boxes(&read.nodes, &options);
    let drawn = to_display_list(&root);
    let rows = row_places(source, &root, &drawn);

    let mut signs = Signs::new(source, &mut read.nodes);
    for node in &mut read.nodes {
        signs.visit(node);
    }
    let colored = to_display_list(&lay_out_boxes(&read.nodes, &options));
    // A letter in a font of its own loses the font with the colour, so what was measured with the
    // colours only counts when the two do not have the same parts.
    let is_same_drawing = drawn.items.len() == colored.items.len()
        && drawn
            .items
            .iter()
            .zip(&colored.items)
            .all(|(left, right)| std::mem::discriminant(left) == std::mem::discriminant(right));
    let items = if is_same_drawing {
        &drawn.items
    } else {
        &colored.items
    };
    let places = places(items, colored.items.iter().map(sign_index), signs.signs);
    let known = places.iter().map(|sign| sign.items.len()).sum::<usize>();
    Some(DrawnSigns {
        is_all_known: is_same_drawing && known == drawn.items.len(),
        has_unknown: !read.unknown.is_empty(),
        list: drawn,
        signs: places,
        rows,
    })
}

fn parse_apart(source: &str) -> Option<Vec<Node>> {
    let text = format!("{}{source}", " ".repeat(SPACE_BEFORE));
    let mut nodes = literal_text::parse_in_place(&text).ok()?;
    // As in the drawing, or everything after an operator would be found too far to the left.
    font_spacing::space_operators_in_fonts(&mut nodes);
    equation_numbers::set_apart(&mut nodes);
    Some(nodes)
}

fn read_apart(source: &str) -> Option<literal_text::Read> {
    let text = format!("{}{source}", " ".repeat(SPACE_BEFORE));
    let mut read = literal_text::read_in_place(&text).ok()?;
    font_spacing::space_operators_in_fonts(&mut read.nodes);
    equation_numbers::set_apart(&mut read.nodes);
    Some(read)
}

/// A sign of the source, to which everything belongs that is drawn in its colour.
#[derive(Default)]
struct Sign {
    /// `None` when it is not known what in the source draws it.
    source: Option<Range<usize>>,
    /// Where the bar over a root leads. The root sign itself leads to what is under the bar.
    bar_end: Option<usize>,
    /// The other delimiters of a pair, in the order in which they are drawn.
    further: Vec<Option<Range<usize>>>,
    is_accent: bool,
    is_operator: bool,
}

/// What a node of the formula draws itself, besides what is in it. A place is only given if it is
/// one in the source.
enum Ink {
    Symbol(Option<Range<usize>>),
    /// The sign of what is around it, such as the bar of a fraction.
    Construct(Option<Range<usize>>),
    /// Two delimiters.
    Pair,
    /// A delimiter between those two, which is only as high as they are if nothing is around it.
    Middle,
    /// Lines and boxes that are not signs.
    Other,
    None,
}

fn ink(node: &Node) -> Ink {
    match node {
        Node::Atom { loc, .. }
        | Node::MathOrd { loc, .. }
        | Node::TextOrd { loc, .. }
        | Node::OpToken { loc, .. }
        | Node::AccentToken { loc, .. }
        | Node::Verb { loc, .. } => Ink::Symbol(place(loc.as_ref().map(|loc| loc.start..loc.end))),
        Node::GenFrac {
            has_bar_line: false,
            left_delim: None,
            right_delim: None,
            ..
        }
        | Node::Op { body: Some(_), .. } => Ink::None,
        Node::GenFrac { loc, .. }
        | Node::Op { loc, .. }
        | Node::Sqrt { loc, .. }
        | Node::Accent { loc, .. }
        | Node::AccentUnder { loc, .. }
        | Node::DelimSizing { loc, .. }
        | Node::Overline { loc, .. }
        | Node::Underline { loc, .. }
        | Node::HorizBrace { loc, .. }
        | Node::XArrow { loc, .. } => {
            Ink::Construct(place(loc.as_ref().map(|loc| loc.start..loc.end)))
        }
        Node::LeftRight { .. } => Ink::Pair,
        Node::Middle { .. } => Ink::Middle,
        Node::Array { .. }
        | Node::Enclose { .. }
        | Node::Rule { .. }
        | Node::CdArrow { .. }
        | Node::ProofTree { .. } => Ink::Other,
        _ => Ink::None,
    }
}

fn place(parsed: Option<Range<usize>>) -> Option<Range<usize>> {
    let Range { start, end } = parsed?;
    let start = start.checked_sub(SPACE_BEFORE)?;
    let end = end.checked_sub(SPACE_BEFORE)?;
    (start < end).then_some(start..end)
}

/// What is in a node, in the order in which it is written.
pub(crate) fn children(node: &mut Node) -> Vec<&mut Node> {
    match node {
        Node::OrdGroup { body, .. }
        | Node::Op {
            body: Some(body), ..
        }
        | Node::OperatorName { body, .. }
        | Node::Text { body, .. }
        | Node::Color { body, .. }
        | Node::Styling { body, .. }
        | Node::Sizing { body, .. }
        | Node::LeftRight { body, .. }
        | Node::Phantom { body, .. }
        | Node::MClass { body, .. }
        | Node::Href { body, .. }
        | Node::HBox { body, .. }
        | Node::Pmb { body, .. }
        | Node::Html { body, .. }
        | Node::HtmlMathMl { html: body, .. } => body.iter_mut().collect(),
        Node::Accent { base: body, .. }
        | Node::AccentUnder { base: body, .. }
        | Node::HorizBrace { base: body, .. }
        | Node::Font { body, .. }
        | Node::Overline { body, .. }
        | Node::Underline { body, .. }
        | Node::VPhantom { body, .. }
        | Node::Smash { body, .. }
        | Node::Enclose { body, .. }
        | Node::Lap { body, .. }
        | Node::RaiseBox { body, .. }
        | Node::VCenter { body, .. } => vec![body],
        Node::GenFrac { numer, denom, .. } => vec![numer, denom],
        Node::Sqrt { index, body, .. } => index
            .as_deref_mut()
            .into_iter()
            .chain([&mut **body])
            .collect(),
        Node::XArrow { below, body, .. } => below
            .as_deref_mut()
            .into_iter()
            .chain([&mut **body])
            .collect(),
        Node::SupSub { base, sup, sub, .. } => {
            let base_start = base.as_deref_mut().and_then(first_symbol);
            let mut scripts = [sup, sub]
                .into_iter()
                .filter_map(|script| script.as_deref_mut())
                .map(|script| (first_symbol(script), script))
                .collect::<Vec<_>>();
            scripts.sort_by_key(|(start, _)| start.unwrap_or(usize::MAX));
            let (before, after): (Vec<_>, Vec<_>) = scripts
                .into_iter()
                .partition(|(start, _)| start.zip(base_start).is_some_and(|(s, b)| s < b));
            before
                .into_iter()
                .map(|(_, script)| script)
                .chain(base.as_deref_mut())
                .chain(after.into_iter().map(|(_, script)| script))
                .collect()
        }
        Node::MathChoice {
            display,
            text,
            script,
            scriptscript,
            ..
        } => [display, text, script, scriptscript]
            .into_iter()
            .flatten()
            .collect(),
        Node::Tag { body, tag, .. } => body.iter_mut().chain(tag).collect(),
        Node::Array { body, tags, .. } => {
            let mut tags = tags.iter_mut().flatten();
            let mut children = Vec::new();
            for row in body {
                children.extend(row);
                if let Some(ArrayTag::Explicit(tag)) = tags.next() {
                    children.extend(tag);
                }
            }
            children
        }
        _ => Vec::new(),
    }
}

/// Where the first sign in `node` starts whose place the engine keeps.
fn first_symbol(node: &mut Node) -> Option<usize> {
    if let Ink::Symbol(Some(range)) = ink(node) {
        return Some(range.start);
    }
    children(node).into_iter().find_map(first_symbol)
}

/// How many signs a command draws whose place the engine does not keep.
#[derive(Clone, Copy, Default)]
struct Unplaced {
    symbols: usize,
    constructs: usize,
}

impl Unplaced {
    fn count(&mut self, node: &mut Node) {
        match ink(node) {
            Ink::Symbol(None) => self.symbols += 1,
            Ink::Construct(None) | Ink::Middle => self.constructs += 1,
            Ink::Pair => self.constructs += 2,
            _ => {}
        }
        for child in children(node) {
            self.count(child);
        }
    }

    fn of(source: &str) -> Option<Self> {
        let mut unplaced = Self::default();
        for node in &mut parse_apart(source)? {
            unplaced.count(node);
        }
        Some(unplaced)
    }
}

/// A command of the source, and what is left of the signs it draws.
struct Command {
    range: Range<usize>,
    unplaced: Unplaced,
    is_begun: bool,
}

/// The commands of `source`, and the other signs that can stand for one.
fn commands(source: &str) -> Vec<Command> {
    let mut known = HashMap::new();
    let mut environments = Vec::new();
    let mut commands = Vec::new();
    let mut add = |range: Range<usize>, unplaced: Unplaced| {
        commands.push(Command {
            range,
            unplaced,
            is_begun: false,
        })
    };
    let one_construct = Unplaced {
        symbols: 0,
        constructs: 1,
    };

    let mut tokens = Tokens::new(source);
    while let Some((range, token)) = tokens.next() {
        match token {
            Token::Begin(name) => {
                let unplaced = Unplaced::of(&format!(r"\begin{{{name}}}\end{{{name}}}"))
                    .filter(|unplaced| unplaced.constructs > 0)
                    .map(|_| one_construct)
                    .unwrap_or_default();
                environments.push(unplaced);
                add(range, unplaced);
            }
            Token::End => add(range, environments.pop().unwrap_or_default()),
            Token::Command("left" | "right" | "middle") => {
                tokens.position = delimiter_end(source, range.end);
                add(range.start..tokens.position, one_construct);
            }
            Token::Command(_) => {
                let command = &source[range.clone()];
                let (unplaced, takes_delimiter) = *known
                    .entry(command)
                    .or_insert_with(|| unplaced_of_command(command));
                if takes_delimiter {
                    tokens.position = delimiter_end(source, range.end);
                }
                add(range.start..tokens.position, unplaced);
            }
            Token::Other => {
                for (offset, character) in source[range.clone()].char_indices() {
                    if character == '\'' || !character.is_ascii() {
                        let start = range.start + offset;
                        let range = start..start + character.len_utf8();
                        // With a letter before it, since only then `²` is an exponent.
                        let (unplaced, _) = *known
                            .entry(&source[range.clone()])
                            .or_insert_with(|| unplaced_of_command(&format!("x{character}")));
                        add(range, unplaced);
                    }
                }
            }
            Token::Open | Token::Close | Token::NextCell | Token::NextRow | Token::Comment => {}
        }
    }
    commands
}

/// What `command` draws besides its arguments, and whether it is one like `\big`, which draws the
/// delimiter behind it. The engine is asked, since it has some hundred of them.
fn unplaced_of_command(command: &str) -> (Unplaced, bool) {
    ["", "{}", "{}{}", "("]
        .into_iter()
        .find_map(|arguments| {
            let unplaced = Unplaced::of(&format!("{command}{arguments}"))?;
            Some((unplaced, arguments == "("))
        })
        .unwrap_or_default()
}

fn delimiter_end(source: &str, start: usize) -> usize {
    let start = source.len() - source[start..].trim_start().len();
    let mut tokens = Tokens::new(source);
    tokens.position = start;
    match tokens.next() {
        Some((range, Token::Command(_))) => range.end,
        _ => start + source[start..].chars().next().map_or(0, char::len_utf8),
    }
}

/// Goes through a formula in the order in which it is written, and gives every sign its colour.
struct Signs<'a> {
    source: &'a str,
    signs: Vec<Sign>,
    commands: Vec<Command>,
    /// Where the signs start whose place the engine keeps.
    symbols: Vec<usize>,
    /// How many of `symbols` were passed.
    passed: usize,
    /// How far the source was gone through.
    position: usize,
    /// The pairs of delimiters around here.
    pairs: Vec<usize>,
}

impl<'a> Signs<'a> {
    fn new(source: &'a str, nodes: &mut [Node]) -> Self {
        fn collect(node: &mut Node, symbols: &mut Vec<usize>) {
            if let Ink::Symbol(Some(range)) = ink(node) {
                symbols.push(range.start);
            }
            for child in children(node) {
                collect(child, symbols);
            }
        }

        let mut symbols = Vec::new();
        for node in nodes {
            collect(node, &mut symbols);
        }
        Self {
            source,
            signs: Vec::new(),
            commands: commands(source),
            symbols,
            passed: 0,
            position: 0,
            pairs: Vec::new(),
        }
    }

    fn visit(&mut self, node: &mut Node) {
        let ink = ink(node);
        let mut source = match &ink {
            Ink::Symbol(Some(range)) => {
                self.passed += 1;
                Some(range.clone())
            }
            Ink::Construct(Some(range)) => Some(range.clone()),
            Ink::Symbol(None) => self.command_of(|unplaced| &mut unplaced.symbols),
            Ink::Construct(None) | Ink::Pair | Ink::Middle => {
                self.command_of(|unplaced| &mut unplaced.constructs)
            }
            Ink::Other | Ink::None => None,
        };
        if let Some(range) = &source {
            self.position = self.position.max(range.end);
        }

        let index = self.signs.len();
        match ink {
            Ink::None => {}
            // It would not be as high as the pair around it if it had a colour. The pair knows it
            // by its turn.
            Ink::Middle => {
                if let Some(pair) = self.pairs.last().and_then(|pair| self.signs.get_mut(*pair)) {
                    pair.further.push(source);
                }
                return;
            }
            _ => self.signs.push(Sign::default()),
        }
        if matches!(ink, Ink::Pair) {
            self.pairs.push(index);
        }

        let has_scripts = matches!(node, Node::SupSub { .. });
        let is_fraction = matches!(node, Node::GenFrac { .. });
        let is_accent = matches!(node, Node::Accent { .. });
        let is_operator = matches!(
            node,
            Node::Atom {
                family: AtomFamily::Bin | AtomFamily::Rel,
                ..
            }
        );
        let root_start = match node {
            Node::Sqrt { body, .. } => content_start(body),
            _ => None,
        };
        let mut furthest = self.position;
        for child in children(node) {
            let start = self.position;
            self.visit(child);
            furthest = furthest.max(self.position);
            // A prime has no place to be put in order by, so it is looked for on both sides of
            // the other script.
            if has_scripts {
                self.position = start;
            }
            // `a \over b`
            if is_fraction && source.is_none() && matches!(ink, Ink::Construct(_)) {
                source = self.command_of(|unplaced| &mut unplaced.constructs);
            }
        }
        self.position = self.position.max(furthest);

        let mut sign = Sign {
            is_accent,
            is_operator,
            ..Default::default()
        };
        match ink {
            Ink::None | Ink::Middle => {
                if let Node::OrdGroup { loc, .. } = node
                    && let Some(range) = place(loc.as_ref().map(|loc| loc.start..loc.end))
                {
                    self.position = self.position.max(range.end);
                }
                return;
            }
            Ink::Symbol(_) | Ink::Other => {}
            Ink::Construct(_) => {
                if let Some(range) = &mut source {
                    if root_start.is_some() {
                        sign.bar_end = Some(self.position);
                    }
                    range.end = root_start.unwrap_or(self.position).max(range.end);
                    if root_start.is_none() {
                        range.end = braces_end(self.source, range);
                    }
                }
            }
            Ink::Pair => {
                let closing = self.command_of(|unplaced| &mut unplaced.constructs);
                if let Some(range) = &closing {
                    self.position = self.position.max(range.end);
                }
                self.pairs.pop();
                if let Some(pair) = self.signs.get_mut(index) {
                    sign.further = std::mem::take(&mut pair.further);
                }
                sign.further.push(closing);
            }
        }
        sign.source = source;
        if let Some(place) = self.signs.get_mut(index) {
            *place = sign;
        }
        color(node, index);
    }

    /// The command that draws a sign without a place of its own: the one that is begun, or the
    /// first one before the next sign that has a place.
    fn command_of(&mut self, count: fn(&mut Unplaced) -> &mut usize) -> Option<Range<usize>> {
        let next_symbol = self.symbols.get(self.passed).copied();
        // A prefix power is written before the unit but drawn after it. The
        // engine can keep the place of the power and lose that of the unit.
        let power = next_symbol.filter(|&start| {
            self.source
                .get(start..)
                .is_some_and(|tail| tail.starts_with(r"\square") || tail.starts_with(r"\cubic"))
        });
        let next_symbol = if power.is_some() {
            self.symbols.get(self.passed + 1).copied()
        } else {
            next_symbol
        }
        .unwrap_or(usize::MAX);
        let position = self.position;
        self.commands.iter_mut().find_map(|command| {
            if Some(command.range.start) == power {
                return None;
            }
            let is_here = (position..next_symbol).contains(&command.range.start);
            let count = count(&mut command.unplaced);
            if *count == 0 || !(command.is_begun || is_here) {
                return None;
            }
            *count -= 1;
            command.is_begun = true;
            Some(command.range.clone())
        })
    }
}

/// The end of `range` with the braces that are open there. The engine drops those around a single
/// letter, as in `\hat{x}`.
fn braces_end(source: &str, range: &Range<usize>) -> usize {
    let mut end = range.end;
    let mut open = 0usize;
    let mut tokens = Tokens::new(source);
    tokens.position = range.start;
    while let Some((token_range, token)) = tokens.next() {
        let is_inside = token_range.start < range.end;
        if !is_inside && open == 0 {
            break;
        }
        match token {
            Token::Open if is_inside => open += 1,
            Token::Close => {
                open = open.saturating_sub(1);
                end = end.max(token_range.end);
            }
            Token::Comment => {}
            _ if is_inside || source[token_range].trim().is_empty() => {}
            _ => break,
        }
    }
    end
}

/// Where one writes in the argument `node`: behind its brace, if it has one.
fn content_start(node: &mut Node) -> Option<usize> {
    if let Node::OrdGroup { loc, .. } = node
        && let Some(range) = place(loc.as_ref().map(|loc| loc.start..loc.end))
    {
        let is_braced = first_symbol(node) != Some(range.start);
        return Some(range.start + usize::from(is_braced));
    }
    first_symbol(node)
}

/// The spacing sees through this, unlike through `\color`.
fn color(node: &mut Node, index: usize) {
    let nothing = Node::Internal {
        mode: Mode::Math,
        loc: None,
    };
    let inner = std::mem::replace(node, nothing);
    *node = Node::Html {
        mode: inner.mode(),
        attributes: [("style".to_string(), format!("color:#{:06x}", index + 1))]
            .into_iter()
            .collect(),
        body: vec![inner],
        loc: None,
    };
}

/// The colour of what is drawn, as the number `#rrggbb` stands for.
pub(crate) fn color_number(item: &DisplayItem) -> usize {
    let (DisplayItem::GlyphPath { color, .. }
    | DisplayItem::Line { color, .. }
    | DisplayItem::Rect { color, .. }
    | DisplayItem::Path { color, .. }) = item;
    let Color { r, g, b, .. } = color;
    let channel = |value: &f32| (value * 255.).round() as usize;
    (channel(r) << 16) | (channel(g) << 8) | channel(b)
}

fn sign_index(item: &DisplayItem) -> Option<usize> {
    color_number(item).checked_sub(1)
}

fn places(
    items: &[DisplayItem],
    indices: impl Iterator<Item = Option<usize>>,
    signs: Vec<Sign>,
) -> Vec<SignPlace> {
    let mut places: Vec<SignPlace> = Vec::new();
    let mut turns = vec![0; signs.len()];
    let mut furthest = 0;
    let mut last = None;
    for (position, (item, index)) in items.iter().zip(indices).enumerate() {
        let previous = last.take();
        let Some((index, sign)) = index.and_then(|index| Some((index, signs.get(index)?))) else {
            continue;
        };
        // What is in a pair of delimiters has a higher number than they have, and is drawn
        // between them.
        let is_new_turn = furthest > index && previous.is_none_or(|(last, _)| last != index);
        turns[index] += usize::from(is_new_turn);
        furthest = furthest.max(index);

        let is_glyph = matches!(item, DisplayItem::GlyphPath { .. });
        last = Some((index, is_glyph));
        let source = match turns[index] {
            turn if turn > 0 && !sign.further.is_empty() => {
                sign.further.get(turn - 1).cloned().flatten()
            }
            _ => sign.source.clone(),
        };
        let Some(mut source) = source else {
            continue;
        };
        if let DisplayItem::Line { .. } = item {
            source.end = sign.bar_end.unwrap_or(source.end);
        }
        let Some((left, right, top, bottom)) = extent(item, sign.is_accent) else {
            continue;
        };
        let letter = match item {
            DisplayItem::GlyphPath { y, scale, .. } if !sign.is_accent => Some((*y, *scale)),
            _ => None,
        };
        let place = SignPlace {
            letter,
            left,
            right,
            top,
            bottom,
            source,
            items: vec![position],
            is_operator: sign.is_operator,
        };
        // The letters of `\lim` are one sign, and so are the two glyphs of `\ne`.
        let follows_glyph = is_glyph && previous.is_some_and(|(_, is_glyph)| is_glyph);
        match places.last_mut() {
            Some(word) if follows_glyph && word.source == place.source => {
                word.left = word.left.min(place.left);
                word.right = word.right.max(place.right);
                word.top = word.top.min(place.top);
                word.bottom = word.bottom.max(place.bottom);
                word.items.extend(place.items);
            }
            _ => places.push(place),
        }
    }
    places
}

/// The left, right, top and bottom of the ink of a sign.
pub(crate) fn extent(item: &DisplayItem, is_accent: bool) -> Option<(f64, f64, f64, f64)> {
    Some(match item {
        DisplayItem::GlyphPath {
            x,
            y,
            scale,
            font,
            char_code,
            ..
        } => {
            let (width, height, depth) = FontId::parse(font)
                .and_then(|font| get_char_metrics(font, *char_code))
                .map_or((0.5, 0.7, 0.), |metrics| {
                    (metrics.width, metrics.height, metrics.depth)
                });
            let top = y - height * scale;
            let bottom = if is_accent {
                top + ACCENT_HEIGHT_EM * scale
            } else {
                y + depth * scale
            };
            (*x, x + width * scale, top, bottom)
        }
        DisplayItem::Line {
            x,
            y,
            width,
            thickness,
            ..
        } => (*x, x + width, y - thickness / 2., y + thickness / 2.),
        DisplayItem::Path { x, y, commands, .. } => {
            let points = commands.iter().filter_map(|command| match command {
                PathCommand::MoveTo { x, y }
                | PathCommand::LineTo { x, y }
                | PathCommand::CubicTo { x, y, .. }
                | PathCommand::QuadTo { x, y, .. } => Some((*x, *y)),
                PathCommand::Close => None,
            });
            let (left, right, top, bottom) =
                points.fold(None, |extent: Option<(f64, f64, f64, f64)>, (x, y)| {
                    let (left, right, top, bottom) = extent.unwrap_or((x, x, y, y));
                    Some((left.min(x), right.max(x), top.min(y), bottom.max(y)))
                })?;
            (x + left, x + right, y + top, y + bottom)
        }
        // Only backgrounds and the lines of a table.
        DisplayItem::Rect { .. } => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signs(source: &str) -> Vec<SignPlace> {
        let (signs, _) = drawn_signs(source, MathStyle::Display)
            .unwrap_or_else(|| panic!("{source} should be drawn"));
        signs
    }

    /// What in `source` each sign was drawn by, in the order of the drawing.
    fn written(source: &str) -> Vec<&str> {
        signs(source)
            .into_iter()
            .map(|sign| &source[sign.source])
            .collect()
    }

    /// `source` with a cursor where a click leads, on the left and on the right half of the
    /// `index`th sign drawn by `sign`.
    fn clicked(source: &str, sign: &str, index: usize) -> [String; 2] {
        let place = signs(source)
            .into_iter()
            .filter(|place| source[place.source.clone()] == *sign)
            .nth(index)
            .unwrap_or_else(|| panic!("no {sign} in {:?}", written(source)));
        [0.25, 0.75].map(|share| {
            let x = place.left + (place.right - place.left) * share;
            clicked_at(source, x, (place.top + place.bottom) / 2.)
        })
    }

    fn clicked_at(source: &str, x: f64, y: f64) -> String {
        let position = source_position(source, MathStyle::Display, x as f32, y as f32)
            .unwrap_or_else(|| panic!("{source} should have a place at {x}, {y}"));
        format!("{}ˇ{}", &source[..position], &source[position..])
    }

    #[test]
    fn a_click_on_a_minus_leads_to_it() {
        let source = "M(x) = -P(L-x)";
        assert_eq!(
            written(source),
            ["M", "(", "x", ")", "=", "-", "P", "(", "L", "-", "x", ")"]
        );
        assert_eq!(
            clicked(source, "-", 0),
            ["M(x) = ˇ-P(L-x)", "M(x) = -ˇP(L-x)"]
        );
        assert_eq!(
            clicked(source, "-", 1),
            ["M(x) = -P(Lˇ-x)", "M(x) = -P(L-ˇx)"]
        );
    }

    /// The drawing has room around the operators in a font, so their places have it too.
    #[test]
    fn a_click_on_an_operator_in_a_font_leads_to_it() {
        let source = r"\mathrm{CH_4+2O_2\to CO_2-H}";
        assert_eq!(
            written(source),
            [
                "C", "H", "4", "+", "2", "O", "2", r"\to", "C", "O", "2", "-", "H"
            ]
        );
        assert_eq!(
            clicked(source, "-", 0),
            [
                r"\mathrm{CH_4+2O_2\to CO_2ˇ-H}",
                r"\mathrm{CH_4+2O_2\to CO_2-ˇH}"
            ]
        );
        let drawn = crate::render_to_svg(source, MathStyle::Display, &Default::default())
            .expect("the formula is drawn");
        let last = signs(source).pop().expect("there are signs");
        assert!(
            (last.right - f64::from(drawn.width_em - 2.0 * crate::EDGE_EM as f32)).abs() < 0.02,
            "{last:?} ends a drawing {} em wide",
            drawn.width_em
        );
    }

    #[test]
    fn every_sign_is_found_in_the_source() {
        let mut wrong = Vec::new();
        for (source, expected) in [
            (
                r"\alpha\cdot 12.5",
                vec![r"\alpha", r"\cdot", "1", "2", ".", "5"],
            ),
            (
                r"\frac{a}{b} + \dfrac12",
                vec!["a", "b", r"\frac{a}{b}", "+", "1", "2", r"\dfrac12"],
            ),
            (
                r"\sqrt{x} \sqrt[3]{\frac{a}{b}}",
                vec![
                    r"\sqrt{",
                    r"\sqrt{x}",
                    "x",
                    "3",
                    r"\sqrt[3]{",
                    r"\sqrt[3]{\frac{a}{b}}",
                    "a",
                    "b",
                    r"\frac{a}{b}",
                ],
            ),
            (
                r"\sum_{i=1}^{n} \int_0^L",
                vec![r"\sum", "n", "i", "=", "1", r"\int", "L", "0"],
            ),
            (
                r"\lim_{x \to 0} \sin x",
                vec![r"\lim", "x", r"\to", "0", r"\sin", "x"],
            ),
            (
                r"\left( \frac{a}{b} \right]",
                vec![r"\left(", "a", "b", r"\frac{a}{b}", r"\right]"],
            ),
            (
                r"\left. \frac{a}{b} \right|_{x=L}",
                vec!["a", "b", r"\frac{a}{b}", r"\right|", "x", "=", "L"],
            ),
            (
                r"\left\{ a \middle| b \right\}",
                vec![r"\left\{", "a", r"\middle|", "b", r"\right\}"],
            ),
            (r"\bigl( a \bigr)", vec![r"\bigl(", "a", r"\bigr)"]),
            (
                r"\hat{x} \vec{AB}",
                vec!["x", r"\hat{x}", "A", "B", r"\vec{AB}"],
            ),
            (
                r"{\bar{\mathbf{x} } + \dot y}",
                vec!["x", r"\bar{\mathbf{x} }", "+", "y", r"\dot y"],
            ),
            (r"\overline{ab}", vec!["a", "b", r"\overline{ab}"]),
            (
                r"a \ne \frac{b}{c} \implies d \neq \sqrt{e}",
                vec![
                    "a",
                    r"\ne",
                    "b",
                    "c",
                    r"\frac{b}{c}",
                    r"\implies",
                    "d",
                    r"\neq",
                    r"\sqrt{",
                    r"\sqrt{e}",
                    "e",
                ],
            ),
            (
                r"a \pmod{n} \notin b",
                vec!["a", r"\pmod", "n", r"\pmod", r"\notin", "b"],
            ),
            (r"\boxed{\sigma = 3}", vec![r"\sigma", "=", "3"]),
            (
                r"\text{for } x \in \mathbb{R}",
                vec!["f", "o", "r", "x", r"\in", "R"],
            ),
            (r"\mathbf{F} \mathrm{d}x", vec!["F", "d", "x"]),
            (
                r"[k] = \text{[k_loc]}_e",
                vec!["[", "k", "]", "=", "[", "k", "_", "l", "o", "c", "]", "e"],
            ),
            (
                r"\text{5% & n#1_} + \alpha",
                vec!["5", "%", "&", "n", "#", "1", "_", "+", r"\alpha"],
            ),
            (
                r"f'(x) = f''_a",
                vec!["f", "'", "(", "x", ")", "=", "f", "'", "'", "a"],
            ),
            (
                r"\underbrace{a+b}_{c}",
                vec!["a", "+", "b", r"\underbrace{a+b}", "c"],
            ),
            (
                r"\begin{pmatrix} a & b \\ c & \sqrt{d} \end{pmatrix}",
                vec![
                    r"\begin{pmatrix}",
                    "a",
                    "b",
                    "c",
                    r"\sqrt{",
                    r"\sqrt{d}",
                    "d",
                    r"\end{pmatrix}",
                ],
            ),
            (
                "\n\\begin{aligned}\nM &= -PL \\\\\n&= \\frac{q}{2}\n\\end{aligned}\n",
                vec!["M", "=", "-", "P", "L", "=", "q", "2", r"\frac{q}{2}"],
            ),
            (r"\color{red}{x} + \textcolor{blue}{y}", vec!["x", "+", "y"]),
            (
                r"\tau \approx 3\,\text{MPa}",
                vec![r"\tau", r"\approx", "3", "M", "P", "a"],
            ),
            (
                r"\text{Récapitulé} = x²",
                vec![
                    "R", "é", "c", "a", "p", "i", "t", "u", "l", "é", "=", "x", "²",
                ],
            ),
            (
                r"a \xrightarrow{f} b",
                vec!["a", r"\xrightarrow{f}", "f", "b"],
            ),
            (r"{a \over b}", vec!["a", "b", r"\over b"]),
        ] {
            let written = written(source);
            if written != expected {
                wrong.push(format!(
                    "{source}\n  found    {written:?}\n  expected {expected:?}"
                ));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_click_on_an_underscore_in_a_text_leads_to_it() {
        assert_eq!(
            clicked(r"x = \text{[k_loc]}", "_", 0),
            [r"x = \text{[kˇ_loc]}", r"x = \text{[k_ˇloc]}"]
        );
    }

    #[test]
    fn a_construct_leads_to_its_command_and_to_its_end() {
        assert_eq!(
            clicked(r"x = \frac{a}{b} c", r"\frac{a}{b}", 0),
            [r"x = ˇ\frac{a}{b} c", r"x = \frac{a}{b}ˇ c"]
        );
        // What stands under a root is written behind the root sign.
        assert_eq!(
            clicked(r"\sqrt{x+1}", r"\sqrt{", 0),
            [r"ˇ\sqrt{x+1}", r"\sqrt{ˇx+1}"]
        );
        assert_eq!(
            clicked(r"\hat{M}", r"\hat{M}", 0),
            [r"ˇ\hat{M}", r"\hat{M}ˇ"]
        );
        assert_eq!(clicked(r"\hat{M}", "M", 0), [r"\hat{ˇM}", r"\hat{Mˇ}"]);
        assert_eq!(
            clicked(r"\left( x \right)", r"\right)", 0),
            [r"\left( x ˇ\right)", r"\left( x \right)ˇ"]
        );
        assert_eq!(clicked(r"\lim x", r"\lim", 0), [r"ˇ\lim x", r"\limˇ x"]);
        // An equals sign with a stroke through it.
        assert_eq!(clicked(r"a \ne b", r"\ne", 0), [r"a ˇ\ne b", r"a \neˇ b"]);
    }

    #[test]
    fn a_click_beside_the_signs_leads_to_the_nearest_one() {
        let source = "a = b";
        assert_eq!(clicked_at(source, -5., 0.), "ˇa = b");
        assert_eq!(clicked_at(source, 50., 9.), "a = bˇ");
    }

    #[test]
    fn a_click_beside_a_row_stays_in_the_row() {
        let source = r"\begin{aligned} M(x) + N &= -P \\ &= c \end{aligned}";
        let equals = signs(source)
            .into_iter()
            .filter(|sign| source[sign.source.clone()] == *"=")
            .collect::<Vec<_>>();
        let second = &equals[1];
        let middle = (second.top + second.bottom) / 2.;
        let expected = r"\begin{aligned} M(x) + N &= -P \\ &ˇ= c \end{aligned}";
        // Under the `M` of the row above, and left of all that is drawn.
        for x in [0.4, -3.] {
            assert_eq!(clicked_at(source, x, middle), expected);
        }

        // What stands beside the rows belongs to none of them.
        let source = r"y = \begin{cases} a \\ b \\ c \\ d \end{cases}";
        assert_eq!(
            clicked(source, "y", 0),
            [
                r"ˇy = \begin{cases} a \\ b \\ c \\ d \end{cases}",
                r"yˇ = \begin{cases} a \\ b \\ c \\ d \end{cases}"
            ]
        );
    }

    /// The picture has a margin that a place without it would be off by.
    #[test]
    fn a_sign_is_where_the_picture_has_it() {
        let source = "x=y_n";
        let theme = crate::MathTheme::default();
        let picture = crate::render_to_svg(source, MathStyle::Display, &theme).expect("is drawn");
        let signs = sign_places(source, MathStyle::Display).expect("is drawn");
        let last = signs.last().expect("has signs");
        assert_eq!(&source[last.source.clone()], "n");
        assert!((last.right_em + crate::EDGE_EM as f32 - picture.width_em).abs() < 0.06);
        let letters = signs.iter().map(|sign| sign.letter.expect("is a letter"));
        let letters = letters.collect::<Vec<_>>();
        assert!((letters[0].baseline_em - picture.height_em).abs() < 0.001);
        assert_eq!(letters[0].scale, 1.);
        assert!(letters[3].scale < 1. && letters[3].baseline_em > picture.height_em);
    }

    #[test]
    fn a_click_on_an_unknown_command_leads_to_it() {
        assert_eq!(
            clicked(r"a + \foo{b} = 1", r"\foo", 0),
            [r"a + ˇ\foo{b} = 1", r"a + \fooˇ{b} = 1"]
        );
    }

    #[test]
    fn a_click_in_a_struck_term_and_on_its_reason() {
        let source = r"\cancelto{(1)}{\frac{a}{b}} + c";
        assert_eq!(
            clicked(source, "1", 0),
            [
                r"\cancelto{(ˇ1)}{\frac{a}{b}} + c",
                r"\cancelto{(1ˇ)}{\frac{a}{b}} + c",
            ]
        );
        assert_eq!(
            clicked(source, "a", 0),
            [
                r"\cancelto{(1)}{\frac{ˇa}{b}} + c",
                r"\cancelto{(1)}{\frac{aˇ}{b}} + c",
            ]
        );
        assert_eq!(
            clicked(source, "b", 0),
            [
                r"\cancelto{(1)}{\frac{a}{ˇb}} + c",
                r"\cancelto{(1)}{\frac{a}{bˇ}} + c",
            ]
        );
        assert_eq!(
            clicked(source, "c", 0),
            [
                r"\cancelto{(1)}{\frac{a}{b}} + ˇc",
                r"\cancelto{(1)}{\frac{a}{b}} + cˇ",
            ]
        );
    }

    #[test]
    fn a_formula_that_is_not_drawn_has_no_places() {
        for source in [r"\frac{a}{", r"\foo \frac{1}", "", " ", r"\quad"] {
            assert_eq!(
                source_position(source, MathStyle::Inline, 0.1, 0.1),
                None,
                "{source}"
            );
        }
    }

    /// The places are only right as long as the colours move nothing.
    #[test]
    fn the_colours_draw_the_same_parts() {
        for source in [
            r"E = mc^2",
            r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\begin{cases} \mathbf{F}_a & x < 0 \\ \text{else } & \int_0^L q \, dx \end{cases}",
            r"\left. \frac{\partial^2 u}{\partial x^2} \right|_{x=L} \ne \lim_{x \to 0} \mathcal{L}",
            r"\operatorname{tr}(\mathbf{\sigma}) \xrightarrow{f} \underbrace{a}_{\hat{b}}",
        ] {
            let options = LayoutOptions::default();
            let mut nodes = parse_apart(source).expect("the formula is right");
            let drawn = to_display_list(&lay_out_boxes(&nodes, &options)).items;
            let mut signs = Signs::new(source, &mut nodes);
            for node in &mut nodes {
                signs.visit(node);
            }
            let colored = to_display_list(&lay_out_boxes(&nodes, &options)).items;
            assert_eq!(drawn.len(), colored.len(), "{source}");
            for (drawn, colored) in drawn.iter().zip(&colored) {
                assert_eq!(
                    std::mem::discriminant(drawn),
                    std::mem::discriminant(colored),
                    "{source}"
                );
                assert_eq!(sign_index(drawn), None, "{source}");
                assert!(sign_index(colored).is_some(), "{source}");
            }
        }
    }
}
