//! The ink of a formula apart by its colours. A formula is drawn through a mask, which has one
//! colour, so that it can take that of the text around it. What `\color` and the like give a
//! colour of its own is a picture of its own, in the same place and of the same size.

use std::str::FromStr as _;

use gpui::{Hsla, Rgba};
use ratex_parser::{ParseError, ParseNode};
use ratex_types::{
    color::Color,
    display_item::{DisplayItem, DisplayList},
};

use crate::{MathTheme, hsla_to_ratex_color, sign_places::children, svg_of};

/// What of a formula has one colour of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorLayer {
    pub svg: String,
    /// As it is written, for a white page.
    pub color: Hsla,
    /// Whether it is behind the signs, as the ground of a `\colorbox` is.
    pub is_ground: bool,
}

/// The picture of what has the colour of the text, one for every other colour, and one for the
/// frames. Together they have every sign once.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ink {
    pub svg: String,
    pub colors: Vec<ColorLayer>,
    /// The lines of each `\boxed` and `\fbox`, for a quiet share of the colour of the text.
    pub frame: Option<String>,
}

/// The colour that a frame has until it is drawn, by which its lines are known.
const FRAME_HEX: &str = "#010204";
const FRAME_COLOR: Color = Color::rgb(1. / 255., 2. / 255., 4. / 255.);

/// What the parser made of the colours in `source`, as a reader of notes expects it.
pub(crate) fn settle(nodes: &mut [ParseNode], source: &str) {
    end_with_group(nodes, source);
    if source.contains("color") || source.contains("box") {
        for node in nodes {
            name_colors(node);
        }
    }
}

/// The engine knows a few of the names that CSS has. It gets the others as numbers, and the frames
/// a colour to know them by.
fn name_colors(node: &mut ParseNode) {
    if let ParseNode::Enclose {
        label,
        border_color: border_color @ None,
        ..
    } = node
        && label == r"\fbox"
    {
        *border_color = Some(FRAME_HEX.to_string());
    }
    let colors = match node {
        ParseNode::Color { color, .. } => [Some(color), None],
        ParseNode::Enclose {
            background_color,
            border_color,
            ..
        } => [background_color.as_mut(), border_color.as_mut()],
        _ => [None, None],
    };
    for color in colors.into_iter().flatten() {
        let is_name = color.bytes().all(|byte| byte.is_ascii_alphabetic());
        if is_name
            && Color::parse(color).is_none()
            && let Ok(known) = svgtypes::Color::from_str(color)
        {
            *color = format!("#{:02x}{:02x}{:02x}", known.red, known.green, known.blue);
        }
    }
    for child in children(node) {
        name_colors(child);
    }
}

/// `source` with a name that is no colour in the place of the one that the parser stopped at, such
/// as `blue!50`. What has a colour without a meaning is drawn in that of the text. Every other
/// place stays where it is.
pub(crate) fn without_refused(source: &str, error: &ParseError) -> Option<String> {
    let said = error.message.strip_prefix("Invalid color: '")?;
    let group = error.loc.as_ref()?;
    let refused = source.get(group.start..group.end)?;
    // What a macro of ours stands for has places of its own.
    let letters = |text: &str| text.replace(|c: char| c.is_whitespace() || "{}'".contains(c), "");
    if letters(said) != letters(refused) {
        return None;
    }
    let name = refused
        .chars()
        .flat_map(|character| match character {
            '{' | '}' => std::iter::repeat_n(character, 1),
            _ => std::iter::repeat_n('x', character.len_utf8()),
        })
        .collect::<String>();
    (name != refused).then(|| [&source[..group.start], &name, &source[group.end..]].concat())
}

/// Ends each `\color{red}{…}` with its group, as MathJax does, and so Obsidian. In TeX, and for the
/// parser, all that follows has the colour too. Without a group behind it, it still has.
fn end_with_group(nodes: &mut [ParseNode], source: &str) {
    if !source.contains(r"\color") {
        return;
    }
    for node in nodes {
        end_color(node, source);
    }
}

fn end_color(node: &mut ParseNode, source: &str) {
    if let ParseNode::Color { mode, body, .. } = node
        && body.len() > 1
        && body.first().is_some_and(|first| is_argument(first, source))
    {
        let mode = *mode;
        let rest = body.split_off(1);
        let group = |body| ParseNode::OrdGroup {
            mode,
            body,
            semisimple: None,
            loc: None,
        };
        let colored = std::mem::replace(node, group(Vec::new()));
        *node = group(std::iter::once(colored).chain(rest).collect());
    }
    for child in children(node) {
        end_color(child, source);
    }
}

/// Whether `node` is a group that stands right behind another one, which is that of the colour's
/// name. The first group within `\textcolor{red}{{a} b}` does not.
fn is_argument(node: &ParseNode, source: &str) -> bool {
    match node {
        ParseNode::OrdGroup { loc: Some(loc), .. } => {
            source
                .get(loc.start..)
                .is_some_and(|group| group.starts_with('{'))
                && source[..loc.start].trim_end().ends_with('}')
        }
        ParseNode::SupSub {
            base: Some(base), ..
        } => is_argument(base, source),
        _ => false,
    }
}

/// `None` for a formula that has the colour of the text and no other.
pub(crate) fn colored(list: &DisplayList, theme: &MathTheme, weight_em: f64) -> Option<Ink> {
    let text_color = hsla_to_ratex_color(theme.text_color);
    let mut items = list.items.iter();
    let has_color = items.any(|item| kind_of(item).0 != text_color);
    has_color.then(|| ink_of(list, theme, weight_em))
}

pub(crate) fn ink_of(list: &DisplayList, theme: &MathTheme, weight_em: f64) -> Ink {
    let text_color = hsla_to_ratex_color(theme.text_color);
    let mut kinds: Vec<(Color, bool)> = Vec::new();
    for item in &list.items {
        let kind = kind_of(item);
        if kind.0 != text_color && !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    let has_frame = kinds.iter().any(|(color, _)| *color == FRAME_COLOR);
    kinds.retain(|(color, _)| *color != FRAME_COLOR);
    let picture = |is_wanted: &dyn Fn((Color, bool)) -> bool| {
        let items = list.items.iter().filter(|item| is_wanted(kind_of(item)));
        let part = DisplayList {
            items: items.cloned().collect(),
            ..*list
        };
        svg_of(&part, theme, weight_em)
    };
    Ink {
        svg: picture(&|(color, _)| color == text_color),
        colors: kinds
            .iter()
            .map(|kind| ColorLayer {
                svg: picture(&|other| other == *kind),
                color: Rgba {
                    r: kind.0.r,
                    g: kind.0.g,
                    b: kind.0.b,
                    a: kind.0.a,
                }
                .into(),
                is_ground: kind.1,
            })
            .collect(),
        frame: has_frame.then(|| picture(&|(color, _)| color == FRAME_COLOR)),
    }
}

/// The frames in the colour of the text, for whoever draws all of a formula as one.
pub(crate) fn with_drawn_frames(list: &DisplayList, theme: &MathTheme) -> Option<DisplayList> {
    let mut frames = list.items.iter().map(kind_of);
    if !frames.any(|(color, _)| color == FRAME_COLOR) {
        return None;
    }
    let mut list = list.clone();
    for item in &mut list.items {
        if let DisplayItem::Rect { color, .. } = item
            && *color == FRAME_COLOR
        {
            *color = hsla_to_ratex_color(theme.text_color);
        }
    }
    Some(list)
}

/// The colour of `item`, and whether it is a ground.
fn kind_of(item: &DisplayItem) -> (Color, bool) {
    match item {
        DisplayItem::GlyphPath { color, .. }
        | DisplayItem::Line { color, .. }
        | DisplayItem::Path { color, .. } => (*color, false),
        DisplayItem::Rect { color, .. } => (*color, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MathStyle, render_to_svg};

    fn colored(source: &str) -> Option<Ink> {
        render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .unwrap_or_else(|error| panic!("{source} should render: {error:#}"))
            .colored
    }

    fn signs(svg: &str) -> usize {
        svg.matches("<path").count() + svg.matches("<rect").count()
    }

    #[test]
    fn a_color_has_a_picture_of_its_own() {
        let source = r"\color{red}{q_1} - \textcolor{#0000ff}{\frac{a}{b}} = \color{red}{c} + d";
        let ink = colored(source).expect("it has colours");
        let colors = ink.colors.iter().map(|layer| Rgba::from(layer.color));
        let colors = colors
            .map(|color| [color.r, color.g, color.b].map(|part| part.round() as u8))
            .collect::<Vec<_>>();
        assert_eq!(colors, [[1, 0, 0], [0, 0, 1]]);
        assert!(ink.colors.iter().all(|layer| !layer.is_ground));

        let whole = render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .expect("it renders")
            .svg;
        assert_eq!(
            ink.colors
                .iter()
                .map(|layer| signs(&layer.svg))
                .collect::<Vec<_>>(),
            [3, 3]
        );
        assert_eq!(signs(&ink.svg) + 6, signs(&whole));
        // They lie on each other.
        let head = |svg: &str| svg.split_once('>').map(|(head, _)| head.to_string());
        for layer in &ink.colors {
            assert_eq!(head(&layer.svg), head(&whole));
        }
    }

    #[test]
    fn a_color_ends_with_its_group() {
        for (source, count) in [
            (r"\color{red}{a b} + c", 2),
            (r"\color{red} {a}^2 + c", 2),
            ("\n\\frac{\\color{red}{a} + b}{c}\n", 1),
            (r"\text{a_b} \color{red}{a} + c", 1),
            // Without a group it is the switch that it is in TeX.
            (r"{\color{red} a + b} + c", 3),
            (r"\textcolor{red}{{a} b} + c", 2),
        ] {
            let ink = colored(source).expect("it has a colour");
            assert_eq!(ink.colors.len(), 1, "{source}");
            assert_eq!(signs(&ink.colors[0].svg), count, "{source}");
        }
    }

    #[test]
    fn the_names_of_css_are_known() {
        for (source, color) in [
            (r"\color{lightblue}{a}", 0xadd8e6),
            (r"\textcolor{DarkOrange}{a} + b", 0xff8c00),
            (r"\colorbox{lightblue}{a}", 0xadd8e6),
            (r"\fcolorbox{darkorchid}{yellow}{a}", 0x9932cc),
            (r"\fcolorbox{red}{lightblue}{a}", 0xadd8e6),
            (r"\color{green}{a}", 0x008000),
            (r"\color{fade00}{a}", 0xfade00),
        ] {
            let wanted = gpui::rgb(color);
            let ink = colored(source).expect(source);
            let is_there = ink.colors.iter().map(|layer| Rgba::from(layer.color));
            let is_there = is_there.map(|color| {
                [
                    (color.r, wanted.r),
                    (color.g, wanted.g),
                    (color.b, wanted.b),
                ]
                .iter()
                .all(|(color, wanted)| (color - wanted).abs() < 0.01)
            });
            assert!(is_there.into_iter().any(|is_there| is_there), "{source}");
        }
    }

    #[test]
    fn an_unknown_color_costs_only_the_color() {
        let drawn = |source: &str| {
            render_to_svg(source, MathStyle::Display, &MathTheme::default())
                .unwrap_or_else(|error| panic!("{source} should render: {error:#}"))
        };
        for name in [
            "mauvelous",
            "light-blue",
            "light blue",
            "blue!50",
            "red1",
            "#12",
            "0.5;1",
            "h\u{e9}lio",
        ] {
            let source =
                format!(r"\frac{{\color{{{name}}}{{a}} + b}}{{\textcolor{{ {name} }}{{c}}}}");
            assert_eq!(
                drawn(&source).svg,
                drawn(r"\frac{{a} + b}{{c}}").svg,
                "{name}"
            );
            let source = format!(r"\colorbox{{{name}}}{{$n$}} + \color{{red}}{{x}}");
            let ink = drawn(&source).colored.expect("the other one is known");
            assert_eq!(ink.colors.len(), 1, "{name}");
            assert_eq!(signs(&ink.svg), 2, "{name}");
            let source = format!(r"\fcolorbox{{{name}}}{{{name}}}{{$n$}}");
            assert_eq!(signs(&drawn(&source).svg), 5, "{name}");
        }
    }

    #[test]
    fn a_formula_in_the_color_of_the_text_is_one_picture() {
        for source in [r"a = \frac{b}{c}", r"\color{black}{a}"] {
            assert_eq!(colored(source), None, "{source}");
        }
    }

    #[test]
    fn the_frame_of_a_box_is_a_picture_of_its_own() {
        for source in [r"\boxed{a = b}, \qquad c", r"\fbox{$a = b$} c"] {
            let theme = MathTheme {
                text_color: gpui::red(),
                ..Default::default()
            };
            let drawn = render_to_svg(source, MathStyle::Display, &theme).expect(source);
            let ink = drawn.colored.expect("the frame is quiet");
            let frame = ink.frame.expect("a frame");
            assert_eq!(signs(&frame), 4, "{source}");
            assert_eq!(signs(&ink.svg) + 4, signs(&drawn.svg), "{source}");
            assert!(ink.colors.is_empty(), "{source}");
            // Whoever draws all of it as one has it in the colour of the text.
            let paint = |svg: &str| {
                let paints = svg.split("fill=\"").skip(1);
                let paints = paints.filter_map(|rest| rest.split('"').next());
                paints
                    .filter(|paint| *paint != "none")
                    .map(str::to_string)
                    .collect::<std::collections::BTreeSet<_>>()
            };
            assert_eq!(paint(&drawn.svg).len(), 1, "{:?}", paint(&drawn.svg));
        }
        // One that is given a colour has that.
        let ink = colored(r"\fcolorbox{red}{white}{$a$}").expect("it has colours");
        assert_eq!(ink.frame, None);
    }

    #[test]
    fn the_ground_of_a_box_is_behind_its_signs() {
        let ink = colored(r"\colorbox{yellow}{$a$} + b").expect("it has a colour");
        assert_eq!(ink.colors.len(), 1);
        assert!(ink.colors[0].is_ground);
        assert_eq!(signs(&ink.svg), 3);
    }
}
