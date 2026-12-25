//! The ink of a formula apart by its colours. A formula is drawn through a mask, which has one
//! colour, so that it can take that of the text around it. What `\color` and the like give a
//! colour of its own is a picture of its own, in the same place and of the same size.

use gpui::{Hsla, Rgba};
use ratex_parser::ParseNode;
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

/// The picture of what has the colour of the text, and one for every other colour. Together they
/// have every sign once.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ink {
    pub svg: String,
    pub colors: Vec<ColorLayer>,
}

/// Ends each `\color{red}{…}` with its group, as MathJax does, and so Obsidian. In TeX, and for the
/// parser, all that follows has the colour too. Without a group behind it, it still has.
pub(crate) fn end_with_group(nodes: &mut [ParseNode], source: &str) {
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
    }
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
    fn a_formula_in_the_color_of_the_text_is_one_picture() {
        for source in [r"a = \frac{b}{c}", r"\color{black}{a}", r"\boxed{a}"] {
            assert_eq!(colored(source), None, "{source}");
        }
    }

    #[test]
    fn the_ground_of_a_box_is_behind_its_signs() {
        let ink = colored(r"\colorbox{yellow}{$a$} + b").expect("it has a colour");
        assert_eq!(ink.colors.len(), 1);
        assert!(ink.colors[0].is_ground);
        assert_eq!(signs(&ink.svg), 3);
    }
}
