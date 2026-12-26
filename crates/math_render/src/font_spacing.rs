//! The room around operators inside a font command, such as `\mathrm{A + B \to C}`.
//!
//! TeX and KaTeX set the room by what the symbols are, in every font. RaTeX sets the group of a
//! font command without any. So before the layout the font is handed on to the parts of its group,
//! and each operator stands beside them as the operator it is.

use ratex_parser::{ParseNode, parse_node::AtomFamily};

pub(crate) fn space_operators_in_fonts(nodes: &mut [ParseNode]) {
    for node in nodes {
        space_operators(node);
    }
}

fn space_operators(node: &mut ParseNode) {
    if let ParseNode::Font { font, body, .. } = node
        && let Some(spaced) = with_font_on_parts(font, body)
    {
        *node = spaced;
    }
    for child in children(node) {
        space_operators(child);
    }
}

/// The group in `body` with `font` on each of its parts, if there are operators in it.
fn with_font_on_parts(font: &str, body: &mut ParseNode) -> Option<ParseNode> {
    let ParseNode::OrdGroup {
        mode,
        body,
        semisimple,
        loc,
    } = body
    else {
        return None;
    };
    if body.len() < 2 || body.iter().all(takes_font) {
        return None;
    }
    let mode = *mode;
    let in_font = |body: Vec<ParseNode>| ParseNode::Font {
        mode,
        font: font.to_string(),
        body: Box::new(ParseNode::OrdGroup {
            mode,
            body,
            semisimple: None,
            loc: None,
        }),
        loc: None,
    };
    let mut parts = Vec::new();
    let mut letters = Vec::new();
    for part in std::mem::take(body) {
        if takes_font(&part) {
            letters.push(part);
            continue;
        }
        if !letters.is_empty() {
            parts.push(in_font(std::mem::take(&mut letters)));
        }
        parts.push(match operator_class(&part) {
            Some(class) => ParseNode::MClass {
                mode,
                mclass: class.to_string(),
                body: vec![in_font(vec![part])],
                is_character_box: false,
                loc: None,
            },
            None => part,
        });
    }
    if !letters.is_empty() {
        parts.push(in_font(letters));
    }
    Some(ParseNode::OrdGroup {
        mode,
        body: parts,
        semisimple: *semisimple,
        loc: loc.clone(),
    })
}

/// Whether a font command sets `node` in its font, as something without room around it. All but
/// operators and these are laid out the same with and without the command.
fn takes_font(node: &ParseNode) -> bool {
    match node {
        ParseNode::MathOrd { .. } | ParseNode::TextOrd { .. } | ParseNode::OrdGroup { .. } => true,
        ParseNode::SupSub { .. } => operator_class(node).is_none(),
        _ => false,
    }
}

fn operator_class(node: &ParseNode) -> Option<&'static str> {
    match node {
        ParseNode::Atom { family, .. } => Some(match family {
            AtomFamily::Bin => "mbin",
            AtomFamily::Rel => "mrel",
            AtomFamily::Open => "mopen",
            AtomFamily::Close => "mclose",
            AtomFamily::Punct => "mpunct",
            AtomFamily::Inner => "minner",
        }),
        ParseNode::SupSub { base, .. } => operator_class(base.as_deref()?),
        _ => None,
    }
}

/// The parts of `node` that can hold a font command.
pub(crate) fn children(node: &mut ParseNode) -> Vec<&mut ParseNode> {
    match node {
        ParseNode::OrdGroup { body, .. }
        | ParseNode::Color { body, .. }
        | ParseNode::Styling { body, .. }
        | ParseNode::Sizing { body, .. }
        | ParseNode::LeftRight { body, .. }
        | ParseNode::Phantom { body, .. }
        | ParseNode::MClass { body, .. }
        | ParseNode::Href { body, .. }
        | ParseNode::HBox { body, .. }
        | ParseNode::Pmb { body, .. }
        | ParseNode::Tag { body, .. }
        | ParseNode::Html { body, .. }
        | ParseNode::HtmlMathMl { html: body, .. }
        | ParseNode::Op {
            body: Some(body), ..
        } => body.iter_mut().collect(),
        ParseNode::Array { body, .. } => body.iter_mut().flatten().collect(),
        ParseNode::MathChoice {
            display,
            text,
            script,
            scriptscript,
            ..
        } => display
            .iter_mut()
            .chain(text)
            .chain(script)
            .chain(scriptscript)
            .collect(),
        ParseNode::SupSub { base, sup, sub, .. } => [base, sup, sub]
            .into_iter()
            .flatten()
            .map(|node| &mut **node)
            .collect(),
        ParseNode::GenFrac { numer, denom, .. } => vec![numer, denom],
        ParseNode::Sqrt { body, index, .. } => std::iter::once(body)
            .chain(index)
            .map(|node| &mut **node)
            .collect(),
        ParseNode::XArrow { body, below, .. } => std::iter::once(body)
            .chain(below)
            .map(|node| &mut **node)
            .collect(),
        ParseNode::Font { body, .. }
        | ParseNode::Accent { base: body, .. }
        | ParseNode::AccentUnder { base: body, .. }
        | ParseNode::HorizBrace { base: body, .. }
        | ParseNode::Overline { body, .. }
        | ParseNode::Underline { body, .. }
        | ParseNode::VPhantom { body, .. }
        | ParseNode::Smash { body, .. }
        | ParseNode::Enclose { body, .. }
        | ParseNode::Lap { body, .. }
        | ParseNode::RaiseBox { body, .. }
        | ParseNode::VCenter { body, .. } => vec![body],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use crate::{MathStyle, MathTheme, render_to_svg};

    fn width(source: &str) -> f32 {
        render_to_svg(source, MathStyle::Display, &MathTheme::default())
            .expect("formula should render")
            .width_em
    }

    /// The room is that of the same formula with the font on each part of it.
    #[test]
    fn operators_in_a_font_have_their_room() {
        // A thick space is 5/18 em and a medium one 4/18 em, each on both sides.
        let relation = 10. / 18.;
        let addition = 8. / 18.;
        let glyphs = |source: &str| width(source);
        let tight = glyphs(r"\mathrm{CH_4{+}2O_2{\to}CO_2{+}2H_2O}");
        for source in [
            r"\mathrm{CH_4+2O_2\to CO_2+2H_2O}",
            r"\mathrm{CH_4 + 2O_2 \rightarrow CO_2 + 2H_2O}",
            r"\mathrm{CH_4}+2\mathrm{O_2}\to\mathrm{CO_2}+2\mathrm{H_2O}",
            r"\text{CH}_4 + 2\text{O}_2 \to \text{CO}_2 + 2\text{H}_2\text{O}",
        ] {
            let room = width(source) - tight;
            assert!(
                (room - relation - 2. * addition).abs() < 0.01,
                "{source}: {room} em of room"
            );
        }
        // Signs, units and names keep standing together.
        assert_eq!(width(r"\mathrm{-1}"), width(r"\mathrm{{-}1}"));
        assert_eq!(width(r"\mathrm{kJ}"), width(r"\mathrm{k}\mathrm{J}"));
        assert!(width(r"\mathbf{a+b}") > width(r"\mathbf{a{+}b}") + 0.4);
        assert!(width(r"\frac{\mathrm{a=b}}{2}") > width(r"\frac{\mathrm{a{=}b}}{2}") + 0.5);
    }

    #[test]
    fn chemistry_has_the_room_of_mhchem() {
        // From KaTeX 0.16 with mhchem: the plain formula, and the room mhchem adds.
        let plain =
            width(r"\mathrm{CH_4}+2\,\mathrm{O_2}\longrightarrow\mathrm{CO_2}+2\,\mathrm{H_2O}");
        for source in [
            r"\ce{CH4 + 2O2 -> CO2 + 2H2O}",
            r"\ce{CH4 + 2 O2 -> CO2 + 2 H2O}",
        ] {
            let width = width(source);
            assert!((width - plain).abs() < 0.3, "{source}: {width} and {plain}");
        }
    }
}
