//! A formula cut into its signs, so that each named piece can be drawn by itself
//! and together they are the picture of the formula.
//!
//! The marks are written into the source as colours of their own, and the
//! formula is laid out twice: as it is, and with the colours. The colours only
//! tell which mark a sign is in; where it is and what it looks like comes from
//! the plain layout, since a colour can move a sign by a hair. When the two
//! layouts are not the same sign for sign, there is no telling, and nothing is
//! given.

use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    ops::Range,
};

use ratex_parser::ParseNode as Node;
use ratex_types::{DisplayItem, PathCommand, display_item::DisplayList};

use crate::{
    EDGE_EM, GLYPH_WEIGHT_EM, MathStyle, MathTheme, RowPlace, equation_numbers, font_spacing,
    lay_out, literal_text, parse_to_draw,
    row_places::origin,
    rows_in_picture,
    sign_places::{children, color_number},
    svg_of,
};

/// The colour of the first mark, the next one has the next number. No formula
/// has these nearly black colours of its own.
const MARK_COLOR: usize = 0x0a0100;

/// How far a sign may be above or below where the plain layout has it, in em.
/// An index and a power that changed places are further apart.
const NEAR_EM: f64 = 0.3;

/// How far one coloured part may move what follows it to the side, in em: a
/// `+` or `-` at its start loses the space on both its sides. A line over such
/// parts is longer or shorter by as much.
const DRIFT_EM: f64 = 0.5;

/// A part of the picture, in em from its top left, margin included.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left_em: f32,
    pub top_em: f32,
    pub right_em: f32,
    pub bottom_em: f32,
}

impl Area {
    /// The smallest area that holds both.
    pub fn union(self, other: Self) -> Self {
        Self {
            left_em: self.left_em.min(other.left_em),
            top_em: self.top_em.min(other.top_em),
            right_em: self.right_em.max(other.right_em),
            bottom_em: self.bottom_em.max(other.bottom_em),
        }
    }
}

/// A drawn sign or line.
#[derive(Clone, Debug)]
pub struct Sign {
    /// Its SVG element, in the units of the formula's picture.
    pub element: String,
    /// Around its ink, with the margin of the picture on every side.
    pub area: Area,
    /// The innermost mark it is in, as a place in the marks that were given.
    pub mark: Option<usize>,
    /// The same for two signs that look the same, wherever they are.
    pub look: u64,
}

/// A formula cut into its signs.
#[derive(Clone, Debug)]
pub struct Pieces {
    /// As [`crate::RenderedMath`] has them, margin included.
    pub width_em: f32,
    pub height_em: f32,
    pub depth_em: f32,
    pub rows: Vec<RowPlace>,
    /// In the order in which they are drawn.
    pub signs: Vec<Sign>,
    units_per_em: f32,
}

impl Pieces {
    /// An SVG document of some of the signs, which shows `frame` of the
    /// formula's picture. Drawn over that part of the page, each is where it is
    /// in the whole.
    pub fn svg(&self, signs: &[usize], frame: Area) -> String {
        let mut is_wanted = vec![false; self.signs.len()];
        for &sign in signs {
            if let Some(wanted) = is_wanted.get_mut(sign) {
                *wanted = true;
            }
        }
        let units = |em: f32| em * self.units_per_em;
        let (width, height) = (
            units(frame.right_em - frame.left_em),
            units(frame.bottom_em - frame.top_em),
        );
        let mut svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {width} {height}" width="{width}pt" height="{height}pt">"#,
            units(frame.left_em),
            units(frame.top_em),
        );
        for (sign, _) in self
            .signs
            .iter()
            .zip(is_wanted)
            .filter(|(_, wanted)| *wanted)
        {
            svg.push_str(&sign.element);
        }
        svg.push_str("</svg>");
        svg
    }
}

/// Cuts a formula at its `marks`, which are byte ranges in `source`, each around
/// one whole piece, and may stand inside each other.
///
/// `None` when the formula cannot be drawn, the marks cross, or the marked
/// layout is not the plain one sign for sign.
pub fn cut(
    source: &str,
    style: MathStyle,
    theme: &MathTheme,
    marks: &[Range<usize>],
) -> Option<Pieces> {
    // What gets the colour of a mark, the outer before the inner.
    let parts = outer_first(source, marks)?
        .into_iter()
        .flat_map(|mark| {
            coloured_parts(source, &marks[mark])
                .into_iter()
                .map(move |part| (part, mark))
        })
        .collect::<Vec<_>>();
    let order = outer_first_of(
        &parts
            .iter()
            .map(|(part, _)| part.clone())
            .collect::<Vec<_>>(),
    )?;
    let parts = order
        .into_iter()
        .map(|part| parts[part].clone())
        .collect::<Vec<_>>();
    let nodes = parse_to_draw(source).ok()?;
    let (root, mut plain) = lay_out(&nodes, style, theme);

    // An argument of `^` or of a fraction needs braces around its mark, but
    // braces elsewhere would change the spacing, so they are tried second.
    let coloured = [false, true].into_iter().find_map(|is_braced| {
        let marked = with_colors(source, &parts, is_braced);
        let mut nodes = literal_text::parse(&marked).ok()?;
        for node in &mut nodes {
            keep_mark_colors(node, None, None, marks.len());
        }
        font_spacing::space_operators_in_fonts(&mut nodes);
        equation_numbers::set_apart(&mut nodes);
        let (_, coloured) = lay_out(&nodes, style, theme);
        let drift = DRIFT_EM * (parts.len() + 1) as f64;
        is_same_drawing(&plain, &coloured, drift).then_some(coloured)
    });
    let by_place = if coloured.is_none() {
        marks_in_quantity(source, style, &plain, &parts)?
    } else {
        Vec::new()
    };
    // The numbers are not pieces of the formula. The engine draws them last.
    if let MathStyle::Display = style
        && let Some((width, _)) = equation_numbers::split(&nodes, &root)
    {
        plain.items.retain(|item| origin(item).0 <= width);
        plain.width = width;
    }

    let units_per_em = theme.font_size;
    let edge = EDGE_EM as f32;
    let (width_em, height_em, depth_em) = (
        plain.width as f32 + 2. * edge,
        plain.height as f32 + edge,
        plain.depth as f32 + edge,
    );
    let size = (
        width_em * units_per_em,
        (height_em + depth_em) * units_per_em,
    );

    let mut signs = Vec::with_capacity(plain.items.len());
    let mut one = DisplayList {
        items: Vec::new(),
        width: plain.width,
        height: plain.height,
        depth: plain.depth,
    };
    for (index, item) in plain.items.iter().enumerate() {
        one.items.clear();
        one.items.push(item.clone());
        let document = svg_of(&one, theme, GLYPH_WEIGHT_EM);
        let element = document.split_once('>')?.1.strip_suffix("</svg>")?;
        // What draws nothing, such as an empty outline, is left out.
        let Some(area) = ink(element, size, units_per_em) else {
            continue;
        };
        let mark = if let Some(coloured) = &coloured {
            let color = color_number(&coloured.items[index]);
            color
                .checked_sub(MARK_COLOR)
                .filter(|mark| *mark < marks.len() && color != color_number(item))
        } else {
            by_place[index]
        };
        signs.push(Sign {
            element: element.to_string(),
            area,
            mark,
            look: look(item),
        });
    }
    Some(Pieces {
        width_em,
        height_em,
        depth_em,
        rows: rows_in_picture(source, &root, &plain),
        signs,
        units_per_em,
    })
}

/// Inserting colour into a number or a unit can stop the command from
/// recognising it. Use the same places as a click if every sign is known.
fn marks_in_quantity(
    source: &str,
    style: MathStyle,
    plain: &DisplayList,
    parts: &[(Range<usize>, usize)],
) -> Option<Vec<Option<usize>>> {
    use crate::cover_rows::{Token, Tokens};
    let has_quantity = Tokens::new(source).any(|(_, token)| {
        matches!(
            token,
            Token::Command(
                "num" | "numrange" | "SI" | "SIrange" | "si" | "unit" | "qty" | "qtyrange"
            )
        )
    });
    if !has_quantity {
        return None;
    }
    // A name cannot take half a command, even when all its letters have places.
    for (part, _) in parts {
        literal_text::parse(&source[part.clone()]).ok()?;
    }
    let drawn = crate::sign_places::draw_signs(source, style)?;
    if !drawn.is_all_known || !is_same_drawing(plain, &drawn.list, 0.) {
        return None;
    }
    let mut marks = vec![None; plain.items.len()];
    for sign in drawn.signs {
        let mark = parts
            .iter()
            .rev()
            .find(|(part, _)| part.start <= sign.source.start && sign.source.end <= part.end);
        if let Some((_, mark)) = mark {
            for item in sign.items {
                marks[item] = Some(*mark);
            }
        }
    }
    Some(marks)
}

/// The marks in the order in which they open, the outer before the inner.
/// `None` when one is not a range of the source, or two cross.
fn outer_first(source: &str, marks: &[Range<usize>]) -> Option<Vec<usize>> {
    marks
        .iter()
        .all(|mark| !mark.is_empty() && source.get(mark.clone()).is_some())
        .then(|| outer_first_of(marks))?
}

/// As [`outer_first`], of ranges that are known to be in the source. Of two that
/// are the same, the earlier is the outer.
fn outer_first_of(ranges: &[Range<usize>]) -> Option<Vec<usize>> {
    let mut order = (0..ranges.len()).collect::<Vec<_>>();
    order.sort_by_key(|&range| (ranges[range].start, std::cmp::Reverse(ranges[range].end)));
    let mut open: Vec<usize> = Vec::new();
    for &range in &order {
        let range = &ranges[range];
        while open.last().is_some_and(|&end| end <= range.start) {
            open.pop();
        }
        if open.last().is_some_and(|&end| end < range.end) {
            return None;
        }
        open.push(range.end);
    }
    Some(order)
}

/// A piece such as `d_1` with a power behind it cannot be coloured as a whole:
/// the power would come to stand behind the index. So its letter and its index
/// are coloured one by one.
fn coloured_parts(source: &str, mark: &Range<usize>) -> Vec<Range<usize>> {
    let whole = vec![mark.clone()];
    let has_script = |text: &str| text.trim_start().starts_with(['^', '_']);
    if !has_script(&source[mark.end..]) {
        return whole;
    }
    let piece = &source[mark.clone()];
    let Some(script) = first_script(piece) else {
        return whole;
    };
    let base = piece[..script].trim_end().len();
    if base == 0 {
        return whole;
    }
    let mut parts = vec![mark.start..mark.start + base];
    let mut at = script;
    while at < piece.len() {
        if !has_script(&piece[at..]) {
            return whole;
        }
        let argument = piece[at..].trim_start()[1..].trim_start();
        let from = piece.len() - argument.len();
        let (inner, length) = if argument.starts_with('{') {
            let Some(length) = group_length(argument) else {
                return whole;
            };
            (from + 1..from + length - 1, length)
        } else {
            let length = match argument.strip_prefix('\\') {
                Some(command) => {
                    let letters = command.bytes().take_while(u8::is_ascii_alphabetic).count();
                    1 + letters.max(command.chars().next().map_or(0, char::len_utf8))
                }
                None => argument.chars().next().map_or(0, char::len_utf8),
            };
            (from..from + length, length)
        };
        if !inner.is_empty() {
            parts.push(mark.start + inner.start..mark.start + inner.end);
        }
        at = from + length;
    }
    parts
}

/// Where the first `^` or `_` outside all braces is.
fn first_script(piece: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut escaped = false;
    piece.char_indices().find_map(|(at, character)| {
        if escaped {
            escaped = false;
            return None;
        }
        match character {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => depth -= 1,
            '^' | '_' if depth == 0 => return Some(at),
            _ => {}
        }
        None
    })
}

/// The length of the group in braces at the start.
fn group_length(text: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut escaped = false;
    text.char_indices().find_map(|(at, character)| {
        if escaped {
            escaped = false;
            return None;
        }
        match character {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(at + 1)
    })
}

/// The source with each part in the colour of its mark.
fn with_colors(source: &str, parts: &[(Range<usize>, usize)], is_braced: bool) -> String {
    let braces = parts
        .iter()
        .map(|(part, _)| is_braced && may_be_argument(&source[..part.start]))
        .collect::<Vec<_>>();
    let mut ends = parts
        .iter()
        .zip(&braces)
        .map(|((part, _), &braced)| (part.end, braced))
        .collect::<Vec<_>>();
    ends.sort_by_key(|&(end, _)| end);
    let mut ends = ends.into_iter().peekable();
    let mut openings = parts.iter().zip(&braces).peekable();

    let mut marked = String::new();
    let mut copied = 0;
    loop {
        let next_end = ends.peek().map(|&(end, _)| end);
        let next_start = openings.peek().map(|((part, _), _)| part.start);
        // Where one piece ends and another begins, the first is closed first.
        match (next_end, next_start) {
            (Some(end), start) if start.is_none_or(|start| end <= start) => {
                marked.push_str(&source[copied..end]);
                copied = end;
                if let Some((_, braced)) = ends.next() {
                    marked.push_str(if braced { "}}" } else { "}" });
                }
            }
            (_, Some(start)) => {
                marked.push_str(&source[copied..start]);
                copied = start;
                if let Some(((_, mark), &braced)) = openings.next() {
                    if braced {
                        marked.push('{');
                    }
                    let color = MARK_COLOR + mark;
                    marked.push_str(&format!(r"\htmlStyle{{color:#{color:06x}}}{{"));
                }
            }
            _ => break,
        }
    }
    marked.push_str(&source[copied..]);
    marked
}

/// Whether what follows `before` may be the argument of a command.
fn may_be_argument(before: &str) -> bool {
    let is_command = |text: &str| {
        text.trim_end_matches(|character: char| character.is_ascii_alphabetic())
            .ends_with('\\')
    };
    let before = before.trim_end();
    before.ends_with(['^', '_', '}'])
        || is_command(before)
        // The second argument after a first one without braces, as in `\frac12`.
        || before
            .strip_suffix(|character: char| character.is_ascii_alphanumeric())
            .is_some_and(|before| is_command(before.trim_end()))
}

/// Keeps what the colour of a mark would take with it, or be taken by: a colour
/// of the formula's own inside a mark would hide the mark's, so it is given the
/// mark's; and a letter in a colour loses the font around it, so it is given
/// that font again.
fn keep_mark_colors(node: &mut Node, color: Option<&str>, font: Option<&str>, marks: usize) {
    let own = match node {
        Node::Html { attributes, .. } => attributes
            .get("style")
            .and_then(|style| style.strip_prefix("color:"))
            .filter(|color| {
                color
                    .strip_prefix('#')
                    .and_then(|number| usize::from_str_radix(number, 16).ok())
                    .is_some_and(|number| (MARK_COLOR..MARK_COLOR + marks).contains(&number))
            })
            .map(str::to_string),
        _ => None,
    };
    let mut inner_font = None;
    match node {
        Node::Color { color: written, .. } => {
            if let Some(mark) = color {
                *written = mark.to_string();
            }
        }
        Node::Font { font, .. } => inner_font = Some(font.clone()),
        Node::Html { mode, body, .. } if own.is_some() => {
            if let Some(font) = font {
                let group = Node::OrdGroup {
                    mode: *mode,
                    body: std::mem::take(body),
                    semisimple: None,
                    loc: None,
                };
                body.push(Node::Font {
                    mode: *mode,
                    font: font.to_string(),
                    body: Box::new(group),
                    loc: None,
                });
                // The font is given: the walk below must not give it twice.
                for child in body {
                    keep_mark_colors(child, own.as_deref(), None, marks);
                }
                return;
            }
        }
        _ => {}
    }
    let color = own.as_deref().or(color);
    let font = inner_font.as_deref().or(font);
    for child in children(node) {
        keep_mark_colors(child, color, font, marks);
    }
}

fn is_same_drawing(plain: &DisplayList, coloured: &DisplayList, drift: f64) -> bool {
    plain.items.len() == coloured.items.len()
        && plain
            .items
            .iter()
            .zip(&coloured.items)
            .all(|(plain, coloured)| is_same_sign(plain, coloured, drift))
}

/// Whether both are the same sign of the formula, in nearly the same place.
fn is_same_sign(one: &DisplayItem, other: &DisplayItem, drift: f64) -> bool {
    let near = |one: f64, other: f64| (one - other).abs() <= NEAR_EM;
    let beside = |one: f64, other: f64| (one - other).abs() <= drift;
    match (one, other) {
        (
            DisplayItem::GlyphPath {
                x,
                y,
                scale,
                font,
                char_code,
                ..
            },
            DisplayItem::GlyphPath {
                x: other_x,
                y: other_y,
                scale: other_scale,
                font: other_font,
                char_code: other_code,
                ..
            },
        ) => {
            char_code == other_code
                && font == other_font
                && (scale - other_scale).abs() < 1e-6
                && beside(*x, *other_x)
                && near(*y, *other_y)
        }
        (
            DisplayItem::Line {
                x,
                y,
                width,
                dashed,
                ..
            },
            DisplayItem::Line {
                x: other_x,
                y: other_y,
                width: other_width,
                dashed: other_dashed,
                ..
            },
        ) => {
            dashed == other_dashed
                && beside(*width, *other_width)
                && beside(x + width / 2., other_x + other_width / 2.)
                && near(*y, *other_y)
        }
        (
            DisplayItem::Rect {
                x,
                y,
                width,
                height,
                ..
            },
            DisplayItem::Rect {
                x: other_x,
                y: other_y,
                width: other_width,
                height: other_height,
                ..
            },
        ) => {
            beside(*width, *other_width)
                && near(*height, *other_height)
                && beside(x + width / 2., other_x + other_width / 2.)
                && near(y + height / 2., other_y + other_height / 2.)
        }
        (
            DisplayItem::Path {
                x,
                y,
                commands,
                fill,
                ..
            },
            DisplayItem::Path {
                x: other_x,
                y: other_y,
                commands: other_commands,
                fill: other_fill,
                ..
            },
        ) => {
            let (Some(one), Some(other)) = (extent(commands), extent(other_commands)) else {
                return commands == other_commands;
            };
            fill == other_fill
                && commands.len() == other_commands.len()
                && beside(one.1 - one.0, other.1 - other.0)
                // A stroke through a marked letter is drawn a little otherwise.
                && (one.3 - one.2 - (other.3 - other.2)).abs() <= 2. * NEAR_EM
                && beside(x + (one.0 + one.1) / 2., other_x + (other.0 + other.1) / 2.)
                && near(y + (one.2 + one.3) / 2., other_y + (other.2 + other.3) / 2.)
        }
        _ => false,
    }
}

/// The points of a command of a path, control points included.
fn points(command: &PathCommand) -> [Option<(f64, f64)>; 3] {
    match *command {
        PathCommand::MoveTo { x, y } | PathCommand::LineTo { x, y } => [Some((x, y)), None, None],
        PathCommand::QuadTo { x1, y1, x, y } => [Some((x1, y1)), Some((x, y)), None],
        PathCommand::CubicTo {
            x1,
            y1,
            x2,
            y2,
            x,
            y,
        } => [Some((x1, y1)), Some((x2, y2)), Some((x, y))],
        PathCommand::Close => [None, None, None],
    }
}

/// Left, right, top and bottom of a path.
fn extent(commands: &[PathCommand]) -> Option<(f64, f64, f64, f64)> {
    commands
        .iter()
        .flat_map(points)
        .flatten()
        .fold(None, |extent, (x, y)| {
            let (left, right, top, bottom) = extent.unwrap_or((x, x, y, y));
            Some((left.min(x), right.max(x), top.min(y), bottom.max(y)))
        })
}

/// What a sign looks like, without its place and colour.
fn look(item: &DisplayItem) -> u64 {
    let mut hasher = DefaultHasher::new();
    let round = |em: f64| (em * 1000.).round() as i64;
    std::mem::discriminant(item).hash(&mut hasher);
    match item {
        DisplayItem::GlyphPath {
            scale,
            font,
            char_code,
            ..
        } => (font, char_code, round(*scale)).hash(&mut hasher),
        DisplayItem::Line {
            width,
            thickness,
            dashed,
            ..
        } => (round(*width), round(*thickness), dashed).hash(&mut hasher),
        DisplayItem::Rect { width, height, .. } => {
            (round(*width), round(*height)).hash(&mut hasher)
        }
        DisplayItem::Path { commands, fill, .. } => {
            fill.hash(&mut hasher);
            for command in commands {
                std::mem::discriminant(command).hash(&mut hasher);
                for (x, y) in points(command).into_iter().flatten() {
                    (round(x), round(y)).hash(&mut hasher);
                }
            }
        }
    }
    hasher.finish()
}

/// The area around the ink of an element, with the margin of the picture.
fn ink(element: &str, (width, height): (f32, f32), units_per_em: f32) -> Option<Area> {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}">{element}</svg>"#
    );
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).ok()?;
    if !tree.root().has_children() {
        return None;
    }
    let bounds = tree.root().abs_stroke_bounding_box();
    let edge = EDGE_EM as f32;
    let em = |units: f32| units / units_per_em;
    Some(Area {
        left_em: em(bounds.left()) - edge,
        top_em: em(bounds.top()) - edge,
        right_em: em(bounds.right()) + edge,
        bottom_em: em(bounds.bottom()) + edge,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::render_to_svg;

    /// Pixels to the em when pictures are compared.
    const PIXELS_PER_EM: f32 = 64.;

    /// Formulas and the pieces in them that are marked. A piece is written
    /// between `⟨` and `⟩`, and they may stand inside each other.
    pub(crate) const FORMULAS: &[&str] = &[
        r"⟨E⟩ = ⟨m⟩ ⟨c⟩^2",
        r"⟨F⟩ - ⟨N_1⟩ - ⟨N_2⟩ = 0",
        r"\frac{⟨q⟩ ⟨L⟩^2}{8}",
        r"⟨M_{max}⟩ = \frac{⟨⟨q⟩ L^2⟩}{8}",
        r"x^⟨2⟩ + y_⟨i⟩^⟨n⟩",
        r"\frac⟨1⟩⟨2⟩ m v^2",
        r"⟨y⟩ = \frac ⟨F⟩⟨k⟩ + ⟨a⟩",
        r"\tfrac ⟨F⟩ ⟨k⟩",
        r"\tfrac{⟨\pi⟩}{4} ⟨d_1⟩^2",
        r"⟨a⟩ ⟨+⟩ ⟨b⟩ ⟨=⟩ ⟨c⟩",
        r"\sqrt{⟨x⟩^2 + ⟨y^2⟩}",
        r"\sqrt[⟨3⟩]{⟨S⟩}",
        r"⟨\sqrt{\frac{1}{1 + \sqrt{x}}}⟩ + 1",
        r"\cancel{⟨N⟩} + dN - ⟨\cancel{N}⟩ = 0",
        r"\frac{p\,\cancel{⟨b⟩}}{⟨\cancel{b}⟩} = c\,⟨b⟩",
        r"\bcancel{⟨x + 1⟩} + \xcancel{y}",
        r"⟨\cancelto{⟨(1)⟩}{⟨\frac{a}{b}⟩}⟩ + c",
        r"\begin{pmatrix} ⟨a⟩ & b \\ c & ⟨d⟩ \end{pmatrix}",
        r"⟨\begin{pmatrix} a & b \\ c & d \end{pmatrix}⟩ \vec{v}",
        r"\begin{bmatrix} ⟨k_1⟩ & -k_1 \\ -k_1 & ⟨k_1⟩ \end{bmatrix} \begin{bmatrix} u \\ v \end{bmatrix}",
        r"\left( \frac{⟨a⟩}{⟨b⟩} \right)",
        r"\left[ \sum_{⟨i⟩=1}^{⟨n⟩} x_i \right]",
        r"\left\{ ⟨\frac{S}{8}⟩ \right\}",
        r"\left| ⟨x⟩ \right| + \big( ⟨y⟩ \big)",
        r"\hat{⟨x⟩} + \vec{⟨F⟩} + \bar{g} + \dot{⟨u⟩}",
        r"⟨\widehat{ABC}⟩ + \overline{⟨AB⟩} + \underline{g}",
        r"\text{if ⟨x⟩ is large} \quad ⟨\text{Sg}⟩ 8",
        r"⟨N⟩ = \underbrace{⟨q⟩ L}_{⟨S⟩} + \overbrace{a+b}^{8}",
        r"\int_⟨0⟩^⟨L⟩ ⟨q⟩ \, ds",
        r"\lim_{x \to 0} ⟨f(x)⟩ = \prod_{k=0}^{8} k",
        r"\begin{aligned} N(x) &= ⟨qL⟩ - ⟨\int_0^x q\,ds⟩ \\[4pt] &= ⟨q⟩L - ⟨q⟩x \\ &= ⟨q⟩(L - x) && \text{(take out } q) \end{aligned}",
        r"\begin{cases} ⟨x⟩ & 8 \\ y & ⟨0⟩ \end{cases}",
        r"\textcolor{#c00}{⟨x⟩} + ⟨\textcolor{blue}{y} + z⟩",
        r"⟨a \color{red} b⟩ c",
        r"\boxed{⟨\sigma⟩ = -E\,⟨\alpha⟩\,⟨\Delta T⟩}",
        r"\mathrm{⟨CH_4⟩+2O_2\to ⟨CO_2⟩}",
        r"\mathbf{⟨K⟩ u} = \mathbf{f} + ⟨\mathcal{F}⟩ + \mathbb{R}",
        r"⟨F_x⟩^2 + dF + e^{⟨x⟩} + x' + ⟨x'⟩",
        r"\frac{\partial ⟨N⟩}{\partial ⟨x⟩} + \nabla \cdot ⟨\boldsymbol{\sigma}⟩",
        r"\binom{⟨n⟩}{k} \xrightarrow{⟨8⟩} ⟨\infty⟩",
        r"⟨f⟩⟨j⟩ W ⟨\ell⟩ \wp",
        r"a \ne ⟨b⟩ \Rightarrow ⟨c⟩ \approx d",
        r"⟨⟨⟨a⟩ + b⟩ + c⟩ + d",
        r"F = ⟨\tfrac12 ρ v^2⟩ A ⟨- ρ A_1 v_1⟩ ⟨- \frac{⟨- q⟩ L}{2}⟩ ⟨+ N⟩",
        r"\frac{8\,\text{kN}}{⟨2\,\text{kN/mm}⟩} = 4\,\text{mm}",
    ];

    /// The source without the signs of the marks, and the marks.
    fn marked(written: &str) -> (String, Vec<Range<usize>>) {
        let mut source = String::new();
        let mut marks: Vec<Range<usize>> = Vec::new();
        let mut open = Vec::new();
        for character in written.chars() {
            match character {
                '⟨' => {
                    open.push(marks.len());
                    marks.push(source.len()..0);
                }
                '⟩' => {
                    let mark = open.pop().expect("a mark is open");
                    marks[mark].end = source.len();
                }
                _ => source.push(character),
            }
        }
        assert!(open.is_empty(), "{written}");
        (source, marks)
    }

    fn pieces(written: &str) -> (String, Vec<Range<usize>>, Pieces) {
        let (source, marks) = marked(written);
        let pieces = cut(&source, MathStyle::Display, &MathTheme::default(), &marks)
            .unwrap_or_else(|| panic!("{written} should be cut"));
        (source, marks, pieces)
    }

    /// Draws an SVG with its view box over `width` by `height` pixels.
    fn draw(svg: &str, width: u32, height: u32) -> resvg::tiny_skia::Pixmap {
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default())
            .expect("usvg should parse the SVG");
        let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).expect("non-empty pixmap");
        let size = tree.size();
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(
                width as f32 / size.width(),
                height as f32 / size.height(),
            ),
            &mut pixmap.as_mut(),
        );
        pixmap
    }

    /// The whole formula and its picture's size in pixels.
    fn whole(source: &str) -> (resvg::tiny_skia::Pixmap, u32, u32) {
        let rendered = render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .expect("formula should render");
        let width = (rendered.width_em * PIXELS_PER_EM).ceil() as u32;
        let height = ((rendered.height_em + rendered.depth_em) * PIXELS_PER_EM).ceil() as u32;
        // The same view box, over whole pixels.
        let pieces = cut(source, MathStyle::Display, &MathTheme::default(), &[])
            .expect("a formula without marks is cut");
        let frame = Area {
            left_em: 0.,
            top_em: 0.,
            right_em: width as f32 / PIXELS_PER_EM,
            bottom_em: height as f32 / PIXELS_PER_EM,
        };
        let body = rendered.svg.split_once('>').expect("a document").1;
        let empty = pieces.svg(&[], frame);
        let head = empty.strip_suffix("</svg>").expect("a document");
        (draw(&format!("{head}{body}"), width, height), width, height)
    }

    /// The frame of an area on whole pixels, with its place and size.
    fn on_pixels(area: Area) -> (Area, i32, i32, u32, u32) {
        let left = (area.left_em * PIXELS_PER_EM).floor();
        let top = (area.top_em * PIXELS_PER_EM).floor();
        let right = (area.right_em * PIXELS_PER_EM).ceil();
        let bottom = (area.bottom_em * PIXELS_PER_EM).ceil();
        let frame = Area {
            left_em: left / PIXELS_PER_EM,
            top_em: top / PIXELS_PER_EM,
            right_em: right / PIXELS_PER_EM,
            bottom_em: bottom / PIXELS_PER_EM,
        };
        (
            frame,
            left as i32,
            top as i32,
            (right - left) as u32,
            (bottom - top) as u32,
        )
    }

    /// The signs of each mark, and the unmarked ones.
    fn grouped(pieces: &Pieces, marks: usize) -> Vec<Vec<usize>> {
        let mut groups = vec![Vec::new(); marks + 1];
        for (index, sign) in pieces.signs.iter().enumerate() {
            groups[sign.mark.unwrap_or(marks)].push(index);
        }
        groups.retain(|group| !group.is_empty());
        groups
    }

    #[test]
    fn the_pieces_together_are_the_picture_of_the_formula() {
        assert!(FORMULAS.len() >= 40);
        let mut worst = (0., "");
        for written in FORMULAS {
            let (source, marks, pieces) = pieces(written);
            let (whole, width, height) = whole(&source);
            let mut laid = resvg::tiny_skia::Pixmap::new(width, height).expect("non-empty pixmap");
            for group in grouped(&pieces, marks.len()) {
                let area = group
                    .iter()
                    .map(|&sign| pieces.signs[sign].area)
                    .reduce(Area::union)
                    .expect("a group has signs");
                let (frame, left, top, width, height) = on_pixels(area);
                let piece = draw(&pieces.svg(&group, frame), width, height);
                laid.draw_pixmap(
                    left,
                    top,
                    piece.as_ref(),
                    &resvg::tiny_skia::PixmapPaint::default(),
                    resvg::tiny_skia::Transform::identity(),
                    None,
                );
            }
            // A difference of less than this cannot be seen.
            let off = whole
                .pixels()
                .iter()
                .zip(laid.pixels())
                .filter(|(one, other)| one.alpha().abs_diff(other.alpha()) > 8)
                .count() as f32
                / (width * height) as f32;
            if off > worst.0 {
                worst = (off, *written);
            }
            assert!(off <= 0.0005, "{written}: {:.3} % off", off * 100.);
        }
        println!("worst: {:.4} % off, {}", worst.0 * 100., worst.1);
    }

    #[test]
    fn a_piece_keeps_its_outer_pixels() {
        for written in FORMULAS {
            let (source, _, pieces) = pieces(written);
            let (_, width, height) = whole(&source);
            let everything = Area {
                left_em: 0.,
                top_em: 0.,
                right_em: width as f32 / PIXELS_PER_EM,
                bottom_em: height as f32 / PIXELS_PER_EM,
            };
            for (index, sign) in pieces.signs.iter().enumerate() {
                let alone = draw(&pieces.svg(&[index], everything), width, height);
                let (_, left, top, piece_width, piece_height) = on_pixels(sign.area);
                let lost = alone.pixels().iter().enumerate().find(|(place, pixel)| {
                    let (x, y) = (
                        (*place as u32 % width) as i32,
                        (*place as u32 / width) as i32,
                    );
                    pixel.alpha() > 0
                        && !((left..left + piece_width as i32).contains(&x)
                            && (top..top + piece_height as i32).contains(&y))
                });
                assert!(lost.is_none(), "{written}: sign {index} is cut at {lost:?}");
            }
        }
    }

    /// The elements of the signs, one after the other, are the body of the
    /// formula's own picture.
    #[test]
    fn the_elements_are_those_of_the_picture() {
        for written in FORMULAS {
            let (source, _, pieces) = pieces(written);
            let rendered = render_to_svg(&source, MathStyle::Display, &MathTheme::default())
                .expect("formula should render");
            let body = rendered.svg.split_once('>').expect("a document").1;
            let elements = pieces
                .signs
                .iter()
                .map(|sign| sign.element.as_str())
                .collect::<String>();
            assert_eq!(format!("{elements}</svg>"), body, "{written}");
            assert_eq!(pieces.rows, rendered.rows, "{written}");
            assert_eq!(
                (pieces.width_em, pieces.height_em, pieces.depth_em),
                (rendered.width_em, rendered.height_em, rendered.depth_em)
            );
        }
    }

    /// What is in the source of each mark that has signs, and how many.
    fn counts(written: &str) -> Vec<(String, usize)> {
        let (source, marks, pieces) = pieces(written);
        marks
            .iter()
            .enumerate()
            .map(|(mark, range)| {
                let count = pieces
                    .signs
                    .iter()
                    .filter(|sign| sign.mark == Some(mark))
                    .count();
                (source[range.clone()].to_string(), count)
            })
            .collect()
    }

    #[test]
    fn each_sign_belongs_to_its_innermost_mark() {
        let count = |written: &str, expected: &[(&str, usize)]| {
            let expected = expected
                .iter()
                .map(|(text, count)| (text.to_string(), *count))
                .collect::<Vec<_>>();
            assert_eq!(counts(written), expected, "{written}");
        };
        count(
            r"⟨M_{max}⟩ = \frac{⟨⟨q⟩ L^2⟩}{8}",
            &[("M_{max}", 4), ("q L^2", 2), ("q", 1)],
        );
        count(
            r"\SI{⟨3⟩e5}{\square ⟨m⟩} = ⟨y⟩",
            &[("3", 1), ("m", 1), ("y", 1)],
        );
        count(r"\numrange{⟨3⟩e2}{5e7}", &[("3", 1)]);
        // The bar of a fraction and a root sign are in the mark around them.
        count(r"⟨\frac{1}{2}⟩", &[(r"\frac{1}{2}", 3)]);
        count(r"x + ⟨\sqrt{y}⟩", &[(r"\sqrt{y}", 3)]);
        count(r"\frac⟨1⟩⟨2⟩", &[("1", 1), ("2", 1)]);
        // The stroke goes with the piece it is in, not with the letter under it.
        count(r"⟨\cancel{N}⟩", &[(r"\cancel{N}", 2)]);
        count(r"\cancel{⟨N⟩}", &[("N", 1)]);
        count(
            r"⟨\left( a \right)⟩ + ⟨\begin{pmatrix} b \end{pmatrix}⟩",
            &[
                (r"\left( a \right)", 3),
                (r"\begin{pmatrix} b \end{pmatrix}", 3),
            ],
        );
        // A colour of the formula's own does not hide the mark.
        count(
            r"⟨\textcolor{red}{y} + z⟩ + \textcolor{red}{w}",
            &[(r"\textcolor{red}{y} + z", 3)],
        );
    }

    #[test]
    fn signs_that_look_the_same_say_so() {
        let (_, _, pieces) = pieces(r"x + y + x^x");
        let look = |sign: usize| pieces.signs[sign].look;
        assert_eq!(look(0), look(4));
        assert_eq!(look(1), look(3));
        assert_ne!(look(0), look(2));
        // Smaller is another look.
        assert_ne!(look(4), look(5));
    }

    #[test]
    fn marks_that_cross_or_miss_the_source_give_nothing() {
        let theme = MathTheme::default();
        let cases: &[(&str, &[Range<usize>])] = &[
            ("a+b+c", &[0..3, 2..5]),
            ("a+b", &[0..9]),
            ("a+b", &[1..1]),
            ("é+b", &[1..2]),
            // Half a fraction is no piece.
            (r"\frac{a}{b} + \num{3e5}", &[0..8]),
            (r"\num{3e5}", &[0..6]),
            (r"\frac{a}{b}", &[0..8]),
            (r"\frac{a}{", &[]),
        ];
        for (source, marks) in cases {
            assert!(
                cut(source, MathStyle::Display, &theme, marks).is_none(),
                "{source} {marks:?}"
            );
        }
        assert!(cut("a+b", MathStyle::Inline, &theme, &[0..1, 0..1]).is_some());
    }

    #[test]
    fn a_sign_that_is_another_or_moved_up_is_not_the_same() {
        let drawn = |source: &str| {
            let nodes = parse_to_draw(source).expect("formula should parse");
            lay_out(&nodes, MathStyle::Display, &MathTheme::default()).1
        };
        assert!(is_same_drawing(&drawn("x_2"), &drawn("x_2"), 0.5));
        // Another sign, one more sign, and a power where an index was.
        for other in ["x_3", "x_22", "x^2"] {
            assert!(
                !is_same_drawing(&drawn("x_2"), &drawn(other), 0.5),
                "{other}"
            );
        }
    }
}
