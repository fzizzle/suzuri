//! The numbers of equations, as `\tag{2}` gives one. They belong at the edge of the page, so this
//! finds out which part of a picture is the formula and which its numbers.
//!
//! The engine draws a `\tag` beside a formula as the next of its letters, without any space, and
//! leaves an em beside the rows of an environment. In a page of KaTeX, that is where a style sheet
//! takes over.

use ratex_layout::{LayoutBox, layout_box::BoxContent};
use ratex_parser::{Mode, ParseNode as Node, parse_node::Measurement};
use ratex_types::display_item::{DisplayItem, DisplayList};

/// The least space between a formula and its number, in em.
pub const NUMBER_GAP_EM: f64 = 2.;

/// Where the numbers of a display formula are in its picture, in em from the left. Beside the
/// formula each of them is level with its row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumbersPlace {
    pub left_em: f32,
    /// This is where the picture ends.
    pub right_em: f32,
    /// Of the first of them, from the top of the picture.
    pub baseline_em: f32,
}

/// The parser only accepts a row number in the last cell, after the formula.
/// Move the tokens, not the source, so a click still finds the original byte.
pub(crate) fn order_boxed_tags(source: &str, parser: &mut ratex_parser::Parser<'_>) {
    use crate::cover_rows::{Token, Tokens, rows_of_whole};

    if !source.contains(r"\boxed") || !source.contains(r"\tag") {
        return;
    }
    let rows = match rows_of_whole(source) {
        Some((_, rows)) => rows
            .into_iter()
            .filter_map(|row| Some(row.first()?.start..row.last()?.end))
            .collect(),
        None => vec![0..source.len()],
    };
    let mut lexed = None;
    for row in rows {
        let mut tokens = Tokens::new(&source[..row.end]);
        tokens.position = row.start;
        let mut tag = None;
        let mut has_box = false;
        while let Some((at, token)) = tokens.next() {
            match token {
                Token::Command("boxed") => {
                    has_box = true;
                    if let Some((_, inside)) = tokens.argument()
                        && !source[inside.clone()].contains(r"\begin")
                        && let Some(number) = crate::relations::number_of(&source[inside.clone()])
                    {
                        tag = Some(inside.start + number.start..inside.start + number.end);
                    }
                }
                Token::Command("tag") if tokens.argument().is_some() => {
                    tag = Some(at.start..tokens.position)
                }
                Token::Begin(_) => break,
                Token::Open => {
                    tokens.position = at.start;
                    if tokens.argument().is_none() {
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(tag) = tag else { continue };
        if !has_box || source[tag.end..row.end].trim().is_empty() {
            continue;
        }
        let list = lexed.get_or_insert_with(|| parser.gullet.lexer.lex_all());
        let index = |at| list.partition_point(|token| token.loc.start < at);
        let (start, end, last) = (index(tag.start), index(tag.end), index(row.end));
        list[start..last].rotate_left(end - start);
    }
    if let Some(mut list) = lexed {
        list.reverse();
        parser.gullet.push_tokens(list);
    }
}

/// Puts the number of a formula behind all of it, and a space between the two.
pub(crate) fn set_apart(nodes: &mut Vec<Node>) {
    let is_tag = |node: &Node| matches!(node, Node::Tag { .. });
    let has_lines = nodes.iter().any(|node| matches!(node, Node::Cr { .. }));
    if has_lines || nodes.iter().filter(|node| is_tag(node)).count() != 1 {
        return;
    }
    if let Some(index) = nodes.iter().position(is_tag) {
        let number = nodes.remove(index);
        nodes.push(Node::Kern {
            mode: Mode::Math,
            dimension: Measurement {
                number: NUMBER_GAP_EM,
                unit: "em".into(),
            },
            loc: None,
        });
        nodes.push(number);
    }
}

/// How wide a formula is without the numbers behind it, and where those start. `None` without
/// numbers, or with something behind them.
pub(crate) fn split(nodes: &[Node], root: &LayoutBox) -> Option<(f64, f64)> {
    let BoxContent::HBox(children) = &root.content else {
        return None;
    };
    let last = children.last()?;
    let (gap, numbers) = match (nodes.last()?, &last.content) {
        (Node::Tag { .. }, _) => {
            // Behind the space from `set_apart` there can be one that the engine puts there.
            let before = children.iter().rev().skip(1).map(|child| child.width);
            let gap = before
                .scan(0., |gap, width| {
                    *gap += width;
                    Some(*gap)
                })
                .find(|gap| *gap >= NUMBER_GAP_EM);
            (gap?, last.width)
        }
        (
            _,
            BoxContent::Array {
                tag_gap_em,
                tag_col_width,
                ..
            },
        ) => (*tag_gap_em, *tag_col_width),
        _ => return None,
    };
    let left = root.width - numbers;
    (numbers > 0.).then_some((left - gap, left))
}

/// Where the signs that begin at `left` stand, from the top of the drawing.
pub(crate) fn first_baseline(drawn: &DisplayList, left: f64) -> f32 {
    let numbers = drawn.items.iter().filter_map(|item| match item {
        DisplayItem::GlyphPath { x, y, .. } if *x > left - 0.01 => Some(*y),
        _ => None,
    });
    numbers.reduce(f64::min).unwrap_or(drawn.height) as f32
}

#[cfg(test)]
mod tests {
    use ratex_layout::LayoutOptions;

    use crate::{
        EDGE_EM, MathStyle, MathTheme, NumbersPlace, RenderedMath, cut, lay_out_boxes,
        parse_to_draw, render_to_svg, source_position,
    };

    fn typeset(source: &str) -> RenderedMath {
        render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .unwrap_or_else(|error| panic!("{source} should render: {error:#}"))
    }

    fn numbers(source: &str) -> (RenderedMath, NumbersPlace) {
        let rendered = typeset(source);
        let numbers = rendered.numbers;
        (
            rendered,
            numbers.unwrap_or_else(|| panic!("{source} should have a number")),
        )
    }

    /// Formulas with their numbers and without them.
    const NUMBERED: [(&str, &str); 8] = [
        (r"\sigma = \frac{F}{A} \tag{2}", r"\sigma = \frac{F}{A}"),
        (
            r"\sigma = \frac{F}{A}, \tag*{B.1}",
            r"\sigma = \frac{F}{A},",
        ),
        (r"\boxed{x = 3} \tag{12}", r"\boxed{x = 3}"),
        (
            r"\begin{aligned} a &= \frac{b}{c} \tag{1} \\ &= d \tag{2} \end{aligned}",
            r"\begin{aligned} a &= \frac{b}{c} \\ &= d \end{aligned}",
        ),
        (
            r"\begin{align} a &= b \\ &= d \nonumber \\ &= e \end{align}",
            r"\begin{align*} a &= b \\ &= d \\ &= e \end{align*}",
        ),
        (
            r"\begin{gather} a = b \\ c + d = e \end{gather}",
            r"\begin{gather*} a = b \\ c + d = e \end{gather*}",
        ),
        (
            r"\begin{equation} a = b \end{equation}",
            r"\begin{equation*} a = b \end{equation*}",
        ),
        (
            r"\begin{aligned} a &= b \\ &= c \end{aligned} \tag{4}",
            r"\begin{aligned} a &= b \\ &= c \end{aligned}",
        ),
    ];

    #[test]
    fn numbered_results_keep_tags_outside_the_frame() {
        for (source, after) in [
            (r"\boxed{a=b\tag{3}}", r"\boxed{a=b}\tag{3}"),
            (r"\boxed{\tag{3}a=b}", r"\boxed{a=b}\tag{3}"),
            (
                r"\begin{align}&\tag{1}\boxed{a=b}\\ &\boxed{c=d}\tag{2}\end{align}",
                r"\begin{align}&\boxed{a=b}\tag{1}\\ &\boxed{c=d}\tag{2}\end{align}",
            ),
            (
                r"\begin{aligned}\tag{1}&\boxed{a=b}\\ &\boxed{c=d}\tag{2}\end{aligned}",
                r"\begin{aligned}&\boxed{a=b}\tag{1}\\ &\boxed{c=d}\tag{2}\end{aligned}",
            ),
        ] {
            let (drawing, number) = numbers(source);
            let (expected, place) = numbers(after);
            assert_eq!(number, place, "{source}");
            assert_eq!(drawing.svg, expected.svg, "{source}");
            let signs = crate::sign_places(source, MathStyle::Display).expect("signs");
            for sign in ["a", "b"] {
                assert!(
                    signs
                        .iter()
                        .any(|ink| source.get(ink.source.clone()) == Some(sign)
                            && ink.right_em < number.left_em),
                    "{sign} in {source}"
                );
            }
        }
    }

    #[test]
    fn a_number_is_not_a_part_of_its_formula() {
        for (source, without) in NUMBERED {
            let (formula, numbers) = numbers(source);
            let without = typeset(without);
            assert_eq!(without.numbers, None);
            assert_eq!(formula.rows, without.rows, "{source}");
            assert!(
                (formula.width_em - without.width_em).abs() < 1e-4,
                "{source}: {}, not {}",
                formula.width_em,
                without.width_em
            );
            // A row number is an em behind the rows, and that of a formula two.
            let gap = numbers.left_em - formula.width_em;
            assert!((0.9..2.1).contains(&gap), "{source}: {gap}");
            let signs = signs(&formula);
            let behind = signs
                .iter()
                .filter(|sign| sign.left() > numbers.left_em)
                .count();
            assert_eq!(
                signs.len() - behind,
                self::signs(&without).len(),
                "{source}"
            );
            assert!(behind >= 3, "{source}");
            let between = formula.width_em..numbers.left_em;
            assert!(
                !signs.iter().any(|sign| between.contains(&sign.right())),
                "{source}"
            );
        }
    }

    /// Where the signs of a formula are drawn, in em from the top left.
    fn signs(rendered: &RenderedMath) -> Vec<usvg::Rect> {
        fn collect(group: &usvg::Group, signs: &mut Vec<usvg::Rect>) {
            for node in group.children() {
                match node {
                    usvg::Node::Group(group) => collect(group, signs),
                    node => signs.push(node.abs_bounding_box()),
                }
            }
        }
        let tree = usvg::Tree::from_str(&rendered.svg, &usvg::Options::default());
        let tree = tree.expect("a picture");
        let to_em = rendered.picture_width_em() / tree.size().width();
        let to_em = usvg::Transform::from_scale(to_em, to_em);
        let mut signs = Vec::new();
        collect(tree.root(), &mut signs);
        let signs = signs.into_iter().filter_map(|sign| sign.transform(to_em));
        signs.collect()
    }

    #[test]
    fn no_formula_gets_higher_than_with_its_numbers_in_it() {
        let options = LayoutOptions {
            style: MathStyle::Display.into(),
            ..Default::default()
        };
        let sources = NUMBERED.iter().map(|(source, _)| *source);
        for source in sources.chain([r"a \tag{1}", r"x \tag*{Å}"]) {
            let whole = lay_out_boxes(&parse_to_draw(source).expect("a formula"), &options);
            let rendered = typeset(source);
            for (now, before) in [
                (rendered.height_em, whole.height),
                (rendered.depth_em, whole.depth),
            ] {
                let before = (before + EDGE_EM) as f32;
                assert!((now - before).abs() < 1e-4, "{source}: {now}, not {before}");
            }
        }
    }

    #[test]
    fn each_number_is_level_with_its_row() {
        let source =
            r"\begin{aligned} a &= \frac{b}{c} \tag{1} \\ &= d \\ &= e \tag{12} \end{aligned}";
        let (formula, numbers) = numbers(source);
        let mut signs = signs(&formula);
        signs.retain(|sign| sign.left() > numbers.left_em);
        // The parentheses and what is in them.
        assert_eq!(signs.len(), 3 + 4);
        for (signs, row) in [(&signs[..3], 0), (&signs[3..], 2)] {
            let row = formula.rows[row];
            for sign in signs {
                let middle = (sign.top() + sign.bottom()) / 2.;
                assert!(
                    (row.top_em..row.bottom_em).contains(&middle),
                    "{middle} in {row:?}"
                );
            }
            let right = signs.last().expect("a sign").right();
            assert!((numbers.right_em - right - 0.15).abs() < 0.1, "{right}");
        }
    }

    #[test]
    fn a_click_on_a_number_leads_to_it() {
        let source = r"a = b \tag{7}";
        let (formula, numbers) = numbers(source);
        let place =
            |x: f32| source_position(source, MathStyle::Display, x, formula.height_em - 0.3);
        let number = (numbers.left_em + numbers.right_em) / 2.;
        let seven = source.find('7');
        assert_eq!(place(number - 0.1), seven);
        assert_eq!(place(number + 0.1), seven.map(|seven| seven + 1));
        assert_eq!(place(0.), Some(0));
    }

    #[test]
    fn a_number_in_a_line_of_text_stays_in_its_formula() {
        let source = r"a = b \tag{7}";
        let rendered = render_to_svg(source, MathStyle::Inline, &MathTheme::default());
        let rendered = rendered.expect("a formula");
        assert_eq!(rendered.numbers, None);
        assert_eq!(rendered.svg.matches("<path").count(), 3 + 3);
    }

    #[test]
    fn the_pieces_are_those_of_the_formula() {
        for (source, _) in NUMBERED {
            let formula = typeset(source);
            let pieces =
                cut(source, MathStyle::Display, &MathTheme::default(), &[]).expect("pieces");
            assert_eq!(pieces.width_em, formula.width_em, "{source}");
            assert_eq!(pieces.height_em, formula.height_em, "{source}");
            assert_eq!(pieces.rows, formula.rows, "{source}");
            let right = pieces
                .signs
                .iter()
                .map(|sign| sign.area.right_em)
                .fold(0., f32::max);
            assert!(right <= formula.width_em + 0.05, "{source}: {right}");
        }
    }

    #[test]
    fn covered_rows_keep_their_place_and_hide_their_numbers() {
        let source = r"\begin{aligned} a &= b \tag{1} \\ &= c \tag{22} \end{aligned}";
        let covered = crate::cover_rows(source, 1).expect("rows to cover");
        let (whole, covered) = (numbers(source), numbers(&covered));
        assert_eq!(whole.0.width_em, covered.0.width_em);
        assert_eq!(whole.1, covered.1);
        let count = |(formula, numbers): (RenderedMath, NumbersPlace)| {
            let signs = signs(&formula).into_iter();
            signs.filter(|sign| sign.left() > numbers.left_em).count()
        };
        assert_eq!((count(whole), count(covered)), (3 + 4, 3));
    }
}
