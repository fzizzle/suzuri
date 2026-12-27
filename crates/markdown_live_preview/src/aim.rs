//! A press on a sign of a drawn formula puts the cursor at that sign in the source: before it when
//! the left half was pressed, after it when it was the right half.

use std::{borrow::Cow, cell::Cell, ops::Range, rc::Rc};

use editor::Editor;
use gpui::{App, Bounds, MouseDownEvent, Pixels, Point, SharedString, WeakEntity, Window};
use multi_buffer::{Anchor, ToOffset as _};

use crate::{
    callout_block::note_editor, equation_numbers::NumbersAtEdge, formulas::MathKey, question_strip,
    reading, sheet, tables::cell_math_ranges,
};

/// Whether a press on what is drawn shows the source there, with the cursor in it.
pub(crate) fn shows_source(
    editor: &WeakEntity<Editor>,
    event: &MouseDownEvent,
    window: &Window,
    cx: &App,
) -> bool {
    !window.default_prevented()
        && event.click_count == 1
        && !event.modifiers.modified()
        && !reading::is_read(editor, cx)
        && note_editor(editor, cx)
            .read_with(cx, |note, _| !sheet::keeps_page_drawn(note))
            .unwrap_or(false)
}

/// A formula as it is drawn in this frame.
#[derive(Clone)]
pub(crate) struct DrawnFormula {
    key: MathKey,
    width_em: f32,
    height_em: f32,
    /// Where in its picture a place on the page is, when its number is drawn apart.
    in_picture: Option<Rc<dyn Fn(f32) -> f32>>,
    /// `None` until it has been laid out.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl DrawnFormula {
    pub(crate) fn new(key: MathKey, width_em: f32, height_em: f32) -> Self {
        Self {
            key,
            width_em,
            height_em,
            in_picture: None,
            bounds: Rc::default(),
        }
    }

    pub(crate) fn with_numbers(mut self, numbers: Option<&NumbersAtEdge>) -> Self {
        self.in_picture = numbers.map(|numbers| Rc::new(numbers.in_picture()) as _);
        self
    }

    /// For `on_children_prepainted` of the element whose first child is the drawing.
    pub(crate) fn follow(&self) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let bounds = self.bounds.clone();
        move |children, _, _| bounds.set(children.first().copied())
    }

    pub(crate) fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.bounds.get()
    }

    pub(crate) fn source(&self) -> SharedString {
        self.key.source.clone()
    }

    pub(crate) fn selector(&self) -> impl FnOnce() -> String + 'static {
        let source = self.key.source.clone();
        move || format!("mdlp-formula-{source}")
    }

    /// The place in the LaTeX for a point in the window.
    fn offset_at(&self, position: Point<Pixels>) -> Option<usize> {
        let bounds = self.bounds.get().filter(|bounds| {
            bounds.size.width > Pixels::ZERO && bounds.size.height > Pixels::ZERO
        })?;
        let position = position - bounds.origin;
        let x = position.x / bounds.size.width * self.width_em;
        math_render::source_position(
            &self.key.source,
            self.key.style,
            self.in_picture
                .as_ref()
                .map_or(x, |in_picture| in_picture(x)),
            position.y / bounds.size.height * self.height_em,
        )
    }

    /// Aims a press on the formula, or beside it, for the editor that draws it for the text of
    /// `range`. The press itself is left to the editor.
    pub(crate) fn aim(
        &self,
        editor: &WeakEntity<Editor>,
        range: &Range<Anchor>,
        event: &MouseDownEvent,
        window: &Window,
        cx: &mut App,
    ) {
        if !shows_source(editor, event, window, cx) {
            return;
        }
        let Some(offset) = self.offset_at(event.position) else {
            return;
        };
        editor
            .update(cx, |editor, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let text: String = snapshot.text_for_range(range.clone()).collect();
                // `None` once the text was edited after the formula was drawn.
                if let Some(place) = place_in_text(&text, &self.key.source, offset) {
                    let place = range.start.to_offset(&snapshot) + place;
                    editor.aim_press(event.position, snapshot.anchor_before(place));
                }
            })
            // The editor was closed.
            .ok();
    }

    /// Which sign is pressed of a formula in a table cell. It is the `index`th of the formulas in
    /// the cell that are written like it.
    pub(crate) fn pressed(&self, index: usize, event: &MouseDownEvent) -> Option<PressedSign> {
        let offset = self.offset_at(event.position)?;
        Some(PressedSign {
            source: self.key.source.clone(),
            index,
            offset,
        })
    }
}

/// Takes up to `depth` quote marks off every line of a formula but the first, which has them before
/// the formula. A mark more than that is mathematics.
pub(crate) fn without_quote_marks(formula: &str, depth: usize) -> Cow<'_, str> {
    if depth == 0 {
        return Cow::Borrowed(formula);
    }
    let mut lines = formula.split_inclusive('\n');
    let mut text = lines.next().unwrap_or_default().to_string();
    for line in lines {
        text.push_str(question_strip::unquoted(line, depth).1);
    }
    Cow::Owned(text)
}

/// Where the sign at `offset` of a formula with this source is in the text it is written in. The
/// source of one in a quote leaves out the marks at the start of its lines.
pub(crate) fn place_in_text(text: &str, source: &str, offset: usize) -> Option<usize> {
    let mut depth = 0;
    loop {
        let unquoted = without_quote_marks(text, depth);
        let start = unquoted
            .match_indices(source)
            .map(|(start, _)| start)
            .find(|start| {
                let before = &unquoted[..*start];
                ["$", "\\(", "\\["]
                    .iter()
                    .any(|delimiter| before.ends_with(delimiter))
            });
        if let Some(start) = start {
            let place = start + offset;
            let line = unquoted[..place].matches('\n').count();
            let marks = text
                .split_inclusive('\n')
                .zip(unquoted.split_inclusive('\n'))
                .take(line + 1)
                .map(|(written, unquoted)| written.len() - unquoted.len())
                .sum::<usize>();
            return Some(place + marks);
        }
        // Without another mark to take off there is nothing left to try.
        if depth > 0 && without_quote_marks(text, depth - 1).len() == unquoted.len() {
            return None;
        }
        depth += 1;
    }
}

/// What a press of either button on a formula does where it is drawn among other pieces of a line. The number says
/// how many before it are written like it.
pub(crate) type OnFormulaPress =
    Rc<dyn Fn(&DrawnFormula, usize, &MouseDownEvent, &mut Window, &mut App)>;

/// A sign of a formula in a table cell.
pub(crate) struct PressedSign {
    source: SharedString,
    index: usize,
    offset: usize,
}

impl PressedSign {
    /// Where the sign is in the text of the cell.
    pub(crate) fn place_in(&self, cell: &str) -> Option<usize> {
        cell_math_ranges(cell)
            .into_iter()
            .map(|(_, source)| source)
            .filter(|source| cell[source.clone()].replace(r"\|", "|") == self.source.as_ref())
            .nth(self.index)
            .map(|source| {
                // A table escape takes a byte in the note but none in the drawing.
                // The left side of a bar still belongs before its backslash.
                let mut offset = self.offset;
                for (escape, _) in cell[source.clone()].match_indices(r"\|") {
                    if escape >= offset {
                        break;
                    }
                    offset += 1;
                }
                source.start + offset
            })
    }
}
