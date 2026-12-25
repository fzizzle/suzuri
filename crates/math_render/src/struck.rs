//! Struck-out terms: `\cancelto{reason}{term}` and the placement of `\cancel`,
//! `\bcancel` and `\xcancel`.

use ratex_layout::{
    LayoutBox,
    layout_box::{BoxContent, VBoxChildKind},
};
use ratex_parser::{ParseNode, parse_node::Measurement};
use ratex_types::{Color, PathCommand};

const CANCELTO_STYLE: &str = "cancelto";
const ARROW_MARKER_HEX: &str = "#010203";
const ARROW_MARKER_COLOR: Color = Color::rgb(1.0 / 255.0, 2.0 / 255.0, 3.0 / 255.0);

/// RaTeX's horizontal pad on multi-character `\cancel`, `\bcancel` and `\xcancel`.
const RATEX_CANCEL_PAD_EM: f64 = 0.2;
/// How far the repaired strike reaches past either side of a multi-character term.
const CANCEL_PAD_EM: f64 = 0.05;
/// The room between the end of a strike and a power or an index beside it.
const SCRIPT_ROOM_EM: f64 = 0.15;

/// Arrow geometry in em, relative to the term's box `(width w, height h, depth d)`.
const ARROW_HEAD_LEN_EM: f64 = 0.18;
const ARROW_HEAD_DEG: f64 = 22.0;

/// Turns each `\htmlStyle{cancelto}{\cancel{...}}` produced by `\cancelto` into
/// an `Enclose` with label `\cancelto` and the marker border colour so RaTeX
/// lays out a 0.3 em invisible frame around the term. Powers and indices behind
/// the other struck terms get a little room.
pub(crate) fn name_arrows(nodes: &mut [ParseNode]) {
    for node in nodes {
        name_arrow(node);
    }
}

fn name_arrow(node: &mut ParseNode) {
    if let ParseNode::Html {
        attributes, body, ..
    } = node
        && attributes.get("style").map(String::as_str) == Some(CANCELTO_STYLE)
        && body.len() == 1
        && matches!(
            body.first(),
            Some(ParseNode::Enclose { label, .. }) if label == r"\cancel"
        )
        && let Some(mut enclose) = body.pop()
    {
        if let ParseNode::Enclose {
            label,
            border_color,
            ..
        } = &mut enclose
        {
            *label = r"\cancelto".to_string();
            *border_color = Some(ARROW_MARKER_HEX.to_string());
        }
        *node = enclose;
    }
    for child in crate::sign_places::children(node) {
        name_arrow(child);
    }
    // The arrows inside have their names by now, and their room with them.
    give_scripts_room(node);
}

/// The strike ends where a power or an index begins, and would touch it.
fn give_scripts_room(node: &mut ParseNode) {
    let ParseNode::SupSub {
        mode,
        base: Some(base),
        sup,
        sub,
        ..
    } = node
    else {
        return;
    };
    let (is_up, is_down) = ends_of_strike(base);
    if !(is_up && sup.is_some() || is_down && sub.is_some()) {
        return;
    }
    let room = ParseNode::Kern {
        mode: *mode,
        dimension: Measurement {
            number: SCRIPT_ROOM_EM,
            unit: "em".to_string(),
        },
        loc: None,
    };
    let term = std::mem::replace(base.as_mut(), room.clone());
    **base = ParseNode::OrdGroup {
        mode: *mode,
        body: vec![term, room],
        semisimple: None,
        loc: None,
    };
}

/// Whether the strike of the last term in `node` ends at its upper right corner,
/// and whether one ends at its lower right corner.
fn ends_of_strike(node: &ParseNode) -> (bool, bool) {
    match node {
        ParseNode::Enclose { label, .. } => match label.as_str() {
            r"\cancel" => (true, false),
            r"\bcancel" => (false, true),
            r"\xcancel" => (true, true),
            _ => (false, false),
        },
        ParseNode::OrdGroup { body, .. }
        | ParseNode::Html { body, .. }
        | ParseNode::Color { body, .. }
        | ParseNode::Styling { body, .. } => body.last().map_or((false, false), ends_of_strike),
        _ => (false, false),
    }
}

/// Replaces `\cancelto` frames with their arrow and term, and puts
/// multi-character `\cancel`, `\bcancel` and `\xcancel` terms back where they
/// belong.
pub(crate) fn draw_lines(lbox: &mut LayoutBox) {
    let outer_width = lbox.width;
    let color = lbox.color;
    match &mut lbox.content {
        BoxContent::HBox(children) => {
            repair_cancel(outer_width, children);
            for child in children {
                draw_lines(child);
            }
        }
        BoxContent::VBox(children) => {
            for child in children {
                match &mut child.kind {
                    VBoxChildKind::Box(inner) => draw_lines(inner),
                    VBoxChildKind::Kern(_) => {}
                }
            }
        }
        BoxContent::Fraction { numer, denom, .. } => {
            draw_lines(numer);
            draw_lines(denom);
        }
        BoxContent::SupSub { base, sup, sub, .. } => {
            draw_lines(base);
            if let Some(sup) = sup {
                draw_lines(sup);
            }
            if let Some(sub) = sub {
                draw_lines(sub);
            }
        }
        BoxContent::Radical { body, index, .. } => {
            draw_lines(body);
            if let Some(index) = index {
                draw_lines(index);
            }
        }
        BoxContent::OpLimits { base, sup, sub, .. } => {
            draw_lines(base);
            if let Some(sup) = sup {
                draw_lines(sup);
            }
            if let Some(sub) = sub {
                draw_lines(sub);
            }
        }
        BoxContent::Accent { base, accent, .. } => {
            draw_lines(base);
            draw_lines(accent);
        }
        BoxContent::LeftRight { left, right, inner } => {
            draw_lines(left);
            draw_lines(right);
            draw_lines(inner);
        }
        BoxContent::Array {
            cells, row_tags, ..
        } => {
            for row in cells {
                for cell in row {
                    draw_lines(cell);
                }
            }
            for tag in row_tags.iter_mut().flatten() {
                draw_lines(tag);
            }
        }
        BoxContent::Framed {
            body,
            padding,
            has_border,
            bg_color,
            border_color,
            ..
        } => {
            draw_lines(body);
            if !*has_border && bg_color.is_none() && *border_color == ARROW_MARKER_COLOR {
                let padding = *padding;
                let inner = std::mem::replace(body.as_mut(), LayoutBox::new_empty());
                let arrow = LayoutBox {
                    width: 0.0,
                    height: 0.0,
                    depth: 0.0,
                    content: BoxContent::SvgPath {
                        commands: arrow_commands(inner.width, inner.height, inner.depth),
                        fill: false,
                    },
                    color,
                };
                lbox.content = BoxContent::HBox(vec![LayoutBox::new_kern(padding), arrow, inner]);
            }
        }
        BoxContent::RaiseBox { body, .. }
        | BoxContent::Scaled { body, .. }
        | BoxContent::Angl { body, .. }
        | BoxContent::Overline { body, .. }
        | BoxContent::Underline { body, .. } => draw_lines(body),
        BoxContent::ProofTree { children, .. } => {
            for child in children {
                draw_lines(&mut child.box_);
            }
        }
        BoxContent::Glyph { .. }
        | BoxContent::GlyphRun { .. }
        | BoxContent::Rule { .. }
        | BoxContent::Kern
        | BoxContent::SvgPath { .. }
        | BoxContent::Empty => {}
    }
}

/// One unfilled path: the diagonal shaft through the term's box plus two
/// arrowhead strokes back from the tip.
fn arrow_commands(width: f64, height: f64, depth: f64) -> Vec<PathCommand> {
    let (x0, y0) = (-0.2, depth + 0.1);
    let (x1, y1) = (width + 0.2, -height - 0.2);
    let back = (y0 - y1).atan2(x0 - x1);
    let spread = ARROW_HEAD_DEG.to_radians();
    let (wx1, wy1) = (
        x1 + ARROW_HEAD_LEN_EM * (back + spread).cos(),
        y1 + ARROW_HEAD_LEN_EM * (back + spread).sin(),
    );
    let (wx2, wy2) = (
        x1 + ARROW_HEAD_LEN_EM * (back - spread).cos(),
        y1 + ARROW_HEAD_LEN_EM * (back - spread).sin(),
    );
    vec![
        PathCommand::MoveTo { x: x0, y: y0 },
        PathCommand::LineTo { x: x1, y: y1 },
        PathCommand::MoveTo { x: wx1, y: wy1 },
        PathCommand::LineTo { x: x1, y: y1 },
        PathCommand::LineTo { x: wx2, y: wy2 },
    ]
}

/// Repairs RaTeX's multi-character `\cancel`, `\bcancel` and `\xcancel`, which
/// shift their body right by `0.2` em while leaving the outer box at width `w`.
fn repair_cancel(outer_width: f64, children: &mut [LayoutBox]) {
    let [line_box, body_shifted] = children else {
        return;
    };
    let w = outer_width.max(0.01);
    let expected_line_w = w + 2.0 * RATEX_CANCEL_PAD_EM;
    if (line_box.width - expected_line_w).abs() > 1e-4 {
        return;
    }
    let BoxContent::SvgPath {
        commands,
        fill: false,
    } = &mut line_box.content
    else {
        return;
    };
    let is_cancel_path = matches!(commands.len(), 2 | 4)
        && commands.chunks_exact(2).all(|segment| {
            matches!(
                segment,
                [PathCommand::MoveTo { x: x0, .. }, PathCommand::LineTo { x: x1, .. }]
                    if (*x0 + RATEX_CANCEL_PAD_EM).abs() < 1e-4
                        && (*x1 - (w + RATEX_CANCEL_PAD_EM)).abs() < 1e-4
            )
        });
    if !is_cancel_path {
        return;
    }
    let BoxContent::HBox(body_children) = &mut body_shifted.content else {
        return;
    };
    let [kern, _inner] = body_children.as_mut_slice() else {
        return;
    };
    if !matches!(kern.content, BoxContent::Kern)
        || (kern.width + (w + RATEX_CANCEL_PAD_EM)).abs() > 1e-4
    {
        return;
    }

    for command in commands.iter_mut() {
        match command {
            PathCommand::MoveTo { x, .. } => *x = -CANCEL_PAD_EM,
            PathCommand::LineTo { x, .. } => *x = w + CANCEL_PAD_EM,
            _ => {}
        }
    }
    line_box.width = w;
    kern.width = -w;
}

#[cfg(test)]
mod tests {
    use ratex_layout::{LayoutOptions, to_display_list};
    use ratex_types::{DisplayItem, PathCommand, display_item::DisplayList};

    use crate::{
        MathStyle, MathTheme, lay_out_boxes, parse_to_draw, render_to_svg, sign_places::extent,
    };

    fn list(source: &str) -> DisplayList {
        let options = LayoutOptions {
            style: MathStyle::Display.into(),
            ..Default::default()
        };
        let nodes = parse_to_draw(source).unwrap_or_else(|e| panic!("{source} should parse: {e}"));
        to_display_list(&lay_out_boxes(&nodes, &options))
    }

    fn glyphs(source: &str) -> Vec<(u32, f64, f64, f64)> {
        list(source)
            .items
            .into_iter()
            .filter_map(|item| match item {
                DisplayItem::GlyphPath {
                    x,
                    y,
                    scale,
                    char_code,
                    ..
                } => Some((char_code, x, y, scale)),
                _ => None,
            })
            .collect()
    }

    fn union_extent(items: impl IntoIterator<Item = (f64, f64, f64, f64)>) -> (f64, f64, f64, f64) {
        items
            .into_iter()
            .reduce(|(l1, r1, t1, b1), (l2, r2, t2, b2)| {
                (l1.min(l2), r1.max(r2), t1.min(t2), b1.max(b2))
            })
            .expect("non-empty extent")
    }

    fn item_extent(item: &DisplayItem) -> (f64, f64, f64, f64) {
        extent(item, false).expect("item has extent")
    }

    fn point_to_box_distance(
        px: f64,
        py: f64,
        (left, right, top, bottom): (f64, f64, f64, f64),
    ) -> f64 {
        let dx = (left - px).max(px - right).max(0.0);
        let dy = (top - py).max(py - bottom).max(0.0);
        dx.hypot(dy)
    }

    #[test]
    fn a_struck_term_stands_where_it_would_without_its_line() {
        let plain = glyphs("a + xy + b");
        for command in [r"\cancel", r"\bcancel", r"\xcancel"] {
            let source = format!("a + {command}{{xy}} + b");
            let struck = glyphs(&source);
            assert_eq!(plain.len(), struck.len(), "{source}");
            for ((pc, px, py, _), (sc, sx, sy, _)) in plain.iter().zip(&struck) {
                assert_eq!(pc, sc, "{source}");
                assert!(
                    (px - sx).abs() < 0.01 && (py - sy).abs() < 0.01,
                    "{source}: char {:?} at ({sx:.4}, {sy:.4}), plain at ({px:.4}, {py:.4})",
                    char::from_u32(*pc)
                );
            }
        }
        // Single-character `\cancel` and `\sout` keep their placement as well.
        for (plain_src, struck_src) in [
            ("a + x + b", r"a + \cancel{x} + b"),
            ("a + xy + b", r"a + \sout{xy} + b"),
        ] {
            let plain = glyphs(plain_src);
            let struck = glyphs(struck_src);
            assert_eq!(plain.len(), struck.len(), "{struck_src}");
            for ((pc, px, py, _), (sc, sx, sy, _)) in plain.iter().zip(&struck) {
                assert_eq!(pc, sc, "{struck_src}");
                assert!((px - sx).abs() < 0.01 && (py - sy).abs() < 0.01);
            }
        }
    }

    /// How far the nearest line through a term is from the ink of the scripts,
    /// which are the small signs.
    fn air_beside_scripts(source: &str) -> f64 {
        let drawn = list(source);
        let scripts = drawn.items.iter().filter(
            |item| matches!(item, DisplayItem::GlyphPath { scale, .. } if (*scale - 0.7).abs() < 1e-4),
        );
        let scripts: Vec<_> = scripts.map(item_extent).collect();
        assert!(!scripts.is_empty(), "{source}");
        let mut nearest = f64::INFINITY;
        for item in &drawn.items {
            let DisplayItem::Path {
                x,
                y,
                commands,
                fill: false,
                ..
            } = item
            else {
                continue;
            };
            let mut from = (0.0, 0.0);
            for command in commands {
                match command {
                    PathCommand::MoveTo { x, y } => from = (*x, *y),
                    PathCommand::LineTo { x: to_x, y: to_y } => {
                        for step in 0..=200 {
                            let share = f64::from(step) / 200.0;
                            let at_x = x + from.0 + (to_x - from.0) * share;
                            let at_y = y + from.1 + (to_y - from.1) * share;
                            for script in &scripts {
                                nearest = nearest.min(point_to_box_distance(at_x, at_y, *script));
                            }
                        }
                        from = (*to_x, *to_y);
                    }
                    _ => panic!("{source}: a line is straight"),
                }
            }
        }
        nearest
    }

    #[test]
    fn a_power_does_not_touch_the_line_through_its_term() {
        for source in [
            r"\cancel{\dfrac{a}{b}}^{(2)}",
            r"\cancel{k a_1}^{(2)}",
            r"\cancel{x}^2",
            r"\cancel{A}^{(3)}",
            r"\bcancel{k a}_{0}",
            r"\xcancel{k a}^{(2)}_{0}",
            r"{\cancel{k a}}^{(2)}",
            r"\htmlStyle{color:#0a0100}{\cancel{k a}}^{(2)}",
        ] {
            let air = air_beside_scripts(source);
            assert!((0.09..0.3).contains(&air), "{source}: {air:.3}");
        }
        // Where the line ends at the other corner, all is where it was.
        let first = |source: &str| {
            let scripts = glyphs(source).into_iter().filter(|glyph| glyph.3 < 0.9);
            scripts.map(|glyph| glyph.1).fold(f64::INFINITY, f64::min)
        };
        let plain = first("{k a}_{0}");
        assert!((first(r"\cancel{k a}_{0}") - plain).abs() < 1e-6);
        assert!((first(r"\sout{k a}_{0}") - plain).abs() < 1e-6);
    }

    #[test]
    fn the_line_goes_through_its_term_and_no_further() {
        let term_width = list("xy").width;
        for command in [r"\cancel", r"\bcancel", r"\xcancel"] {
            let source = format!("a + {command}{{xy}} + b");
            let drawn = list(&source);
            let paths: Vec<_> = drawn
                .items
                .iter()
                .filter(|item| matches!(item, DisplayItem::Path { fill: false, .. }))
                .collect();
            assert_eq!(paths.len(), 1, "{source}");
            let (line_left, line_right, _, _) = item_extent(paths[0]);
            let term_left = drawn
                .items
                .iter()
                .find_map(|item| match item {
                    DisplayItem::GlyphPath { x, char_code, .. } if *char_code == 'x' as u32 => {
                        Some(*x)
                    }
                    _ => None,
                })
                .expect("x glyph");
            let term_right = term_left + term_width;
            assert!(
                line_left >= term_left - 0.06 && line_left <= term_left,
                "{source}: line_left={line_left:.4}, term_left={term_left:.4}"
            );
            assert!(
                line_right <= term_right + 0.06 && line_right >= term_right,
                "{source}: line_right={line_right:.4}, term_right={term_right:.4}"
            );
            let pluses: Vec<_> = drawn
                .items
                .iter()
                .filter(|item| {
                    matches!(item, DisplayItem::GlyphPath { char_code, .. } if *char_code == '+' as u32)
                })
                .map(item_extent)
                .collect();
            assert_eq!(pluses.len(), 2, "{source}");
            assert!(
                pluses[0].1 < line_left && line_right < pluses[1].0,
                "{source}: line ({line_left:.4}..{line_right:.4}) touches neighbours"
            );
        }

        // Single-character `\cancel` keeps its 0.2 em vertical extension.
        let single = list(r"\cancel{x}");
        let path = single
            .items
            .iter()
            .find(|item| matches!(item, DisplayItem::Path { fill: false, .. }))
            .expect("cancel path");
        let glyph = single
            .items
            .iter()
            .find(|item| matches!(item, DisplayItem::GlyphPath { .. }))
            .expect("x glyph");
        let (_, _, line_top, line_bottom) = item_extent(path);
        let (_, _, glyph_top, glyph_bottom) = item_extent(glyph);
        assert!(line_top <= glyph_top - 0.15, "{line_top} vs {glyph_top}");
        assert!(
            line_bottom >= glyph_bottom + 0.15,
            "{line_bottom} vs {glyph_bottom}"
        );
    }

    #[test]
    fn an_arrow_goes_up_through_the_term_to_its_reason() {
        for (source, reason_chars, term_chars) in [
            (r"\cancelto{(1)}{\dfrac{a}{b}}", "()1", "ab"),
            (r"\cancelto{0}{x}", "0", "x"),
        ] {
            let drawn = list(source);
            let paths: Vec<_> = drawn
                .items
                .iter()
                .filter(|item| matches!(item, DisplayItem::Path { fill: false, .. }))
                .collect();
            assert_eq!(paths.len(), 1, "{source}");
            let DisplayItem::Path { x, y, commands, .. } = paths[0] else {
                unreachable!();
            };
            // Shaft end is the second command (LineTo to the tip).
            let PathCommand::LineTo {
                x: tip_dx,
                y: tip_dy,
            } = commands[1]
            else {
                panic!("{source}: expected LineTo tip");
            };
            let (tip_x, tip_y) = (x + tip_dx, y + tip_dy);

            let term_box = union_extent(
                drawn
                    .items
                    .iter()
                    .filter(|item| match item {
                        DisplayItem::GlyphPath { char_code, .. } => {
                            char::from_u32(*char_code).is_some_and(|ch| term_chars.contains(ch))
                        }
                        DisplayItem::Line { .. } => true,
                        _ => false,
                    })
                    .map(item_extent),
            );
            let mut reason_scales = Vec::new();
            let reason_box = union_extent(drawn.items.iter().filter_map(|item| match item {
                DisplayItem::GlyphPath {
                    char_code, scale, ..
                } if char::from_u32(*char_code).is_some_and(|ch| reason_chars.contains(ch)) => {
                    reason_scales.push(*scale);
                    Some(item_extent(item))
                }
                _ => None,
            }));

            assert!(
                tip_x > term_box.1 && tip_y < term_box.2,
                "{source}: tip ({tip_x:.3}, {tip_y:.3}) should be right of {:.3} and above {:.3}",
                term_box.1,
                term_box.2
            );
            let distance = point_to_box_distance(tip_x, tip_y, reason_box);
            assert!(
                distance > 0.0 && distance < 0.25,
                "{source}: tip-to-reason distance {distance:.4} should be in (0, 0.25)"
            );
            assert!(!reason_scales.is_empty(), "{source}");
            for scale in reason_scales {
                assert!(
                    (scale - 0.7).abs() < 1e-4,
                    "{source}: reason scale {scale} != 0.7"
                );
            }
        }
    }

    #[test]
    fn no_two_struck_terms_touch() {
        let drawn = list(r"\cancelto{(1)}{\dfrac{a}{b}} + \cancelto{(3)}{v}");
        let paths: Vec<_> = drawn
            .items
            .iter()
            .filter(|item| matches!(item, DisplayItem::Path { fill: false, .. }))
            .map(item_extent)
            .collect();
        assert_eq!(paths.len(), 2);

        let plus = drawn
            .items
            .iter()
            .find(|item| matches!(item, DisplayItem::GlyphPath { char_code, .. } if *char_code == '+' as u32))
            .map(item_extent)
            .expect("plus sign");
        let reason_1 = union_extent(
            drawn
                .items
                .iter()
                .filter(|item| {
                    matches!(item, DisplayItem::GlyphPath { scale, x, .. } if (*scale - 0.7).abs() < 1e-4 && *x < plus.0)
                })
                .map(item_extent),
        );
        let reason_3 = union_extent(
            drawn
                .items
                .iter()
                .filter(|item| {
                    matches!(item, DisplayItem::GlyphPath { scale, x, .. } if (*scale - 0.7).abs() < 1e-4 && *x > plus.1)
                })
                .map(item_extent),
        );

        assert!(paths[0].1 < reason_1.0, "arrow 1 reaches reason 1");
        assert!(reason_1.1 < plus.0, "reason 1 reaches +");
        assert!(plus.1 < paths[1].0, "+ reaches arrow 2");
        assert!(paths[1].1 < reason_3.0, "arrow 2 reaches reason 3");
    }

    #[test]
    fn a_reason_has_room_in_its_row() {
        let source =
            r"\begin{aligned} a &= \dfrac{p}{q} \\ b &= \cancelto{(1)}{\dfrac{c}{d}} \end{aligned}";
        let drawn = list(source);
        let upper_bottom = drawn
            .items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    DisplayItem::GlyphPath { char_code, .. }
                        if matches!(char::from_u32(*char_code), Some('a' | 'p' | 'q'))
                )
            })
            .map(|item| item_extent(item).3)
            .fold(f64::NEG_INFINITY, f64::max);
        let arrow_top = drawn
            .items
            .iter()
            .find(|item| matches!(item, DisplayItem::Path { fill: false, .. }))
            .map(|item| item_extent(item).2)
            .expect("arrow");
        let reason_top = drawn
            .items
            .iter()
            .filter(|item| matches!(item, DisplayItem::GlyphPath { scale, .. } if (*scale - 0.7).abs() < 1e-4))
            .map(|item| item_extent(item).2)
            .fold(f64::INFINITY, f64::min);
        assert!(
            arrow_top > upper_bottom,
            "arrow top {arrow_top:.4} reaches upper row bottom {upper_bottom:.4}"
        );
        assert!(
            reason_top > upper_bottom,
            "reason top {reason_top:.4} reaches upper row bottom {upper_bottom:.4}"
        );
    }

    #[test]
    fn the_long_balance_draws() {
        let source = concat!(
            r"c\Big(\cancelto{(1)}{\dfrac{\partial T}{\partial t}} + ",
            r"\cancelto{\text{flat}}{v_1\,\dfrac{\partial T}{\partial x}} + ",
            r"\cancelto{(3)}{v_2\,\dfrac{\partial T}{\partial y}} + ",
            r"\cancelto{(3)}{v_3\,\dfrac{\partial T}{\partial z}}\Big) = ",
            r"\cancelto{(5)}{-\dfrac{\partial q}{\partial x}} + ",
            r"\cancelto{(6)}{c s_x} + ",
            r"k\Big(\cancelto{\text{flat}}{\dfrac{\partial^2 T}{\partial x^2}} + ",
            r"\dfrac{\partial^2 T}{\partial y^2} + ",
            r"\cancelto{(4)}{\dfrac{\partial^2 T}{\partial z^2}}\Big)",
        );
        let rendered = render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .expect("long balance should render");
        assert!(rendered.unknown.is_empty(), "{:?}", rendered.unknown);
        let arrows = list(source)
            .items
            .iter()
            .filter(|item| matches!(item, DisplayItem::Path { fill: false, .. }))
            .count();
        assert_eq!(arrows, 8);
    }

    #[test]
    fn a_power_may_follow() {
        let theme = MathTheme::default();
        let powered = render_to_svg(r"\cancelto{0}{x}^2", MathStyle::Display, &theme)
            .expect("power may follow cancelto");
        assert!(powered.unknown.is_empty());

        let bare = render_to_svg(r"\cancelto 0 x", MathStyle::Display, &theme)
            .expect("unbraced cancelto should draw");
        let braced = render_to_svg(r"\cancelto{0}{x}", MathStyle::Display, &theme)
            .expect("braced cancelto should draw");
        assert!(bare.unknown.is_empty());
        assert_eq!(bare.svg, braced.svg);
    }
}
