//! SUZURI: The diagrams that were drawn last, whichever text they are in. A block of a note is made
//! anew when the text above it changes, when it was covered, or in a second view of the note. Its
//! diagram takes a while to draw, and until then the block would show its source and move the page.

use std::{
    collections::VecDeque,
    sync::{Arc, Weak},
};

use gpui::{App, Global};
use mermaid_render::MermaidTheme;

use crate::mermaid::{CachedMermaidDiagram, ParsedMarkdownMermaidDiagramContents};

/// How many are kept that no text shows now. Their pictures can be large.
const KEPT: usize = 8;

/// All that the picture depends on.
#[derive(Clone, PartialEq)]
pub(crate) struct Drawing {
    pub(crate) contents: ParsedMarkdownMermaidDiagramContents,
    pub(crate) theme: MermaidTheme,
    pub(crate) zoom: f32,
}

#[derive(Default)]
struct DrawnDiagrams {
    all: Vec<(Drawing, Weak<CachedMermaidDiagram>)>,
    last: VecDeque<Arc<CachedMermaidDiagram>>,
}

impl Global for DrawnDiagrams {}

pub(crate) fn find(drawing: &Drawing, cx: &App) -> Option<Arc<CachedMermaidDiagram>> {
    let drawn = cx.try_global::<DrawnDiagrams>()?;
    let (_, diagram) = drawn.all.iter().find(|(other, _)| other == drawing)?;
    diagram.upgrade()
}

pub(crate) fn add(drawing: Drawing, diagram: Arc<CachedMermaidDiagram>, cx: &mut App) {
    let drawn = cx.default_global::<DrawnDiagrams>();
    drawn
        .all
        .retain(|(other, diagram)| *other != drawing && diagram.strong_count() > 0);
    drawn.all.push((drawing, Arc::downgrade(&diagram)));
    drawn.last.push_back(diagram);
    if drawn.last.len() > KEPT
        && let Some(oldest) = drawn.last.pop_front()
    {
        oldest.drop_images(cx);
    }
}
