//! The figure beside a formula: each part that a name speaks of, drawn alone for lighting it,
//! where it can be meant, and where the figure says its value. The file is read and split away from
//! the page's thread. What is not there once, or is no SVG, is quiet.

use std::{collections::HashMap, ops::Range, sync::Arc};

use gpui::{Bounds, Point, point, size};
use suzuri_ink::PageColors;
use usvg::roxmltree::{Document, Node, ParsingOptions};

/// Which end of the words stands at the place the figure marks for them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Anchor {
    Start,
    Middle,
    End,
}

/// All places are in shares of the figure's width and height.
#[derive(Debug)]
pub(crate) struct Part {
    /// The figure with nothing to be seen but this part, its surfaces only tinted.
    pub(crate) picture: Arc<[u8]>,
    /// The part itself, and `touch-<id>` which makes it easier to hit.
    pub(crate) touch: Vec<Bounds<f32>>,
    /// The empty `said-<id>`.
    pub(crate) said: Option<(Point<f32>, Anchor)>,
}

#[derive(Debug, Default)]
pub(crate) struct Figure {
    pub(crate) parts: HashMap<String, Part>,
}

/// The parts with these ids of the figure that `text` is. `page` is the page it stands on: a
/// colour that the figure only names is worked out for it, or the part would be empty.
pub(crate) fn read(text: &str, ids: &[String], page: &PageColors) -> Figure {
    let resolved = suzuri_ink::resolve(text, page);
    let text = resolved.as_deref().unwrap_or(text);
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let Ok(document) = Document::parse_with_options(text, options) else {
        return Figure::default();
    };
    let root = document.root_element();
    // A style of our own goes last, where it counts before an earlier one of the same weight.
    let Some(end) = text[root.range()]
        .rfind("</")
        .map(|at| root.range().start + at)
        .filter(|_| root.tag_name().name() == "svg")
    else {
        return Figure::default();
    };
    let elements = |id: &str| {
        document
            .descendants()
            .filter(|node| node.attribute("id") == Some(id))
            .collect::<Vec<_>>()
    };
    let ids = ids
        .iter()
        // What could not stand in a style as it is written is left alone.
        .filter(|id| !id.contains(['"', '\\', '<', '&', '\n']))
        .filter(|id| elements(id).len() == 1)
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return Figure::default();
    }

    let places = places(text, end, &ids, &elements);
    let parts = ids
        .into_iter()
        .map(|id| {
            let one = format!("[id=\"{id}\"]");
            let style = format!(
                "<style>svg{{visibility:hidden}}{one}{{visibility:visible;fill-opacity:.25}}\
                 {one} text{{fill-opacity:1}}marker *{{visibility:visible}}</style>"
            );
            let (touch, said) = places.get(id).cloned().unwrap_or_default();
            let part = Part {
                picture: format!("{}{style}{}", &text[..end], &text[end..])
                    .into_bytes()
                    .into(),
                touch,
                said,
            };
            (id.clone(), part)
        })
        .collect();
    Figure { parts }
}

type Places = (Vec<Bounds<f32>>, Option<(Point<f32>, Anchor)>);

/// Where each part is and where its words go. The figure is laid out once more with the unpainted
/// parts painted, and with a dot where each empty text stands.
fn places<'a, 'input: 'a>(
    text: &str,
    end: usize,
    ids: &[&String],
    elements: &impl Fn(&str) -> Vec<Node<'a, 'input>>,
) -> HashMap<String, Places> {
    let mut changes: Vec<(Range<usize>, String)> = Vec::new();
    let mut anchors = HashMap::new();
    let mut style = String::new();
    for id in ids {
        style.push_str(&format!(
            "[id=\"touch-{id}\"],[id=\"touch-{id}\"] *{{fill:#000}}"
        ));
        let said = format!("said-{id}");
        if let Some(node) = elements(&said).first() {
            let number = |name| {
                node.attribute(name)
                    .and_then(|value: &str| value.split_whitespace().next())
                    .and_then(|value| value.parse::<f32>().ok())
                    .unwrap_or(0.)
            };
            let transform = node.attribute("transform").unwrap_or_default();
            changes.push((
                node.range(),
                format!(
                    "<rect id=\"{said}\" x=\"{}\" y=\"{}\" width=\"1\" height=\"1\" \
                     transform=\"{transform}\" fill=\"#000\"/>",
                    number("x"),
                    number("y"),
                ),
            ));
            let anchor = node
                .ancestors()
                .find_map(|node| node.attribute("text-anchor"));
            anchors.insert(
                said,
                match anchor {
                    Some("middle") => Anchor::Middle,
                    Some("end") => Anchor::End,
                    _ => Anchor::Start,
                },
            );
        }
    }
    changes.push((end..end, format!("<style>{style}</style>")));
    changes.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    let mut probe = text.to_string();
    for (range, with) in changes {
        probe.replace_range(range, &with);
    }

    let Ok(tree) = usvg::Tree::from_str(&probe, &gpui::usvg_options_without_files()) else {
        return HashMap::new();
    };
    let whole = tree.size();
    let shares = |id: &str| {
        let around = tree.node_by_id(id)?.abs_stroke_bounding_box();
        Some(Bounds::new(
            point(around.x() / whole.width(), around.y() / whole.height()),
            size(
                around.width() / whole.width(),
                around.height() / whole.height(),
            ),
        ))
    };
    ids.iter()
        .map(|id| {
            let touch = [(*id).clone(), format!("touch-{id}")]
                .iter()
                .filter_map(|id| shares(id))
                .collect();
            let said = format!("said-{id}");
            let said = shares(&said).zip(anchors.get(&said).copied());
            (
                (*id).clone(),
                (touch, said.map(|(at, anchor)| (at.origin, anchor))),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROD: &str = r##"<?xml version="1.0"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" width="400" height="200">
  <path id="rod" d="M20 50H120" stroke="#000" stroke-width="4" fill="none"/>
  <g id="load" transform="translate(100 0)"><rect x="40" y="20" width="20" height="40"/></g>
  <rect id="touch-load" x="130" y="10" width="40" height="60" fill="none"/>
  <g transform="translate(10 0)"><text id="said-load" x="150" y="80" text-anchor="middle"/></g>
  <circle id="twice" r="4"/><circle id="twice" r="4"/>
  <defs><marker id="head" markerWidth="20" markerHeight="20" refX="10" refY="10" markerUnits="userSpaceOnUse"><path d="M0 0L20 10L0 20z"/></marker></defs>
  <path id="pull" d="M10 80H60" stroke="#000" marker-end="url(#head)"/>
  <path d="M10 10H60" stroke="#000" marker-end="url(#head)"/>
</svg>"##;

    fn read_ids(ids: &[&str]) -> Figure {
        let ids = ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        read(ROD, &ids, &PageColors::white_paper())
    }

    fn near(share: Bounds<f32>, expected: [f32; 4]) {
        let found = [
            share.origin.x,
            share.origin.y,
            share.size.width,
            share.size.height,
        ];
        assert!(
            found
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 0.01),
            "{found:?} for {expected:?}"
        );
    }

    #[test]
    fn a_part_is_found_where_it_is_and_drawn_alone() {
        let figure = read_ids(&["rod", "load"]);
        let load = &figure.parts["load"];
        // Itself, and the unpainted shape that makes it easier to hit.
        assert_eq!(load.touch.len(), 2);
        near(load.touch[0], [0.7, 0.2, 0.1, 0.4]);
        near(load.touch[1], [0.65, 0.1, 0.2, 0.6]);
        let (at, anchor) = load.said.expect("the figure marks a place");
        assert!(
            (at.x - 0.8).abs() < 0.01 && (at.y - 0.8).abs() < 0.01,
            "{at:?}"
        );
        assert_eq!(anchor, Anchor::Middle);

        let renderer = usvg::Tree::from_data(&load.picture, &usvg::Options::default());
        let alone = renderer.expect("it is still a figure");
        let mut pixels = resvg::tiny_skia::Pixmap::new(400, 200).expect("a picture");
        resvg::render(&alone, Default::default(), &mut pixels.as_mut());
        let opacity = |x, y| pixels.pixel(x, y).expect("inside").alpha();
        // The load is tinted, the rod and the rest are not there.
        assert!((50..80).contains(&opacity(300, 80)), "{}", opacity(300, 80));
        assert_eq!(opacity(120, 100), 0);
    }

    #[test]
    fn an_arrow_has_its_own_head_and_no_other_is_drawn() {
        let figure = read_ids(&["pull"]);
        let alone = usvg::Tree::from_data(&figure.parts["pull"].picture, &usvg::Options::default());
        let mut pixels = resvg::tiny_skia::Pixmap::new(400, 200).expect("a picture");
        resvg::render(
            &alone.expect("a figure"),
            Default::default(),
            &mut pixels.as_mut(),
        );
        let opacity = |x, y| pixels.pixel(x, y).expect("inside").alpha();
        // Just off the line, where only the head reaches: at its end, and at the other line's.
        assert!(opacity(116, 170) > 0, "its head");
        assert_eq!(opacity(116, 30), 0, "another's head");
    }

    #[test]
    fn a_part_with_named_colours_is_drawn() {
        const NAMED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" width="400" height="200">
  <style>svg{--ink:#1b1b2b;fill:none;stroke:var(--ink)} .heavy{stroke-width:8}</style>
  <path id="rod" class="heavy" d="M20 50H120"/>
</svg>"##;
        let figure = read(NAMED, &["rod".into()], &PageColors::white_paper());
        let rod = &figure.parts["rod"];
        near(rod.touch[0], [0.1, 0.46, 0.5, 0.08]);
        let alone = usvg::Tree::from_data(&rod.picture, &usvg::Options::default());
        let mut pixels = resvg::tiny_skia::Pixmap::new(400, 200).expect("a picture");
        resvg::render(
            &alone.expect("a figure"),
            Default::default(),
            &mut pixels.as_mut(),
        );
        assert_eq!(pixels.pixel(140, 100).expect("inside").alpha(), 255);
    }

    #[test]
    fn what_is_not_there_once_is_quiet() {
        assert!(read_ids(&["nowhere", "twice"]).parts.is_empty());
        let page = PageColors::white_paper();
        assert!(
            read("not a figure", &["rod".into()], &page)
                .parts
                .is_empty()
        );
        assert!(read_ids(&["rod"]).parts["rod"].said.is_none());
    }
}
