//! Your line first: on the sheet laid over a note, the reader types the line they expect before
//! the worked one comes out above it. The lines are scrap paper. They stay while the note is
//! open, are never written to a file, and nothing is ever said about them.

mod paper;
mod read;
#[cfg(test)]
mod tests;
mod typeset;

use std::{any::TypeId, cell::Cell, rc::Rc};

use editor::{Addon, Editor};
use gpui::{
    App, AppContext as _, Context, DispatchPhase, Entity, EntityInputHandler as _, Focusable as _,
    KeystrokeEvent, Pixels, SharedString, Subscription, WeakEntity, Window,
};
use markdown_live_preview::{
    CoveredFormula, LayerOwner, bounds_of, covered_formula, covered_from, lay_sheet, lift_sheet,
    reading::is_reading, set_page_layer, thing_containing, uncover_next,
};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _};
use text::Point;

use paper::{Edge, Glide, PaperLayer};
use typeset::{Relation, Typeset};

pub fn init(cx: &mut App) {
    cx.observe_new(|editor: &mut Editor, window, cx| {
        let Some(window) = window.filter(|_| editor.mode().is_full()) else {
            return;
        };
        let note = cx.entity();
        let holds_note = Rc::new(Cell::new(false));
        let lines = cx.new(|cx| Lines::new(&note, holds_note.clone(), window, cx));
        let weak_lines = lines.downgrade();
        // Before Tab goes to the page, which would begin with a row of its own.
        let _tab = editor.register_action_renderer(move |_, window, _| {
            let weak_lines = weak_lines.clone();
            window.on_action(
                TypeId::of::<editor::actions::Tab>(),
                move |_, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        // Or the editor under this never gets a Tab.
                        cx.propagate();
                        return;
                    }
                    let is_laid = weak_lines
                        .update(cx, |lines, cx| lines.lay_again(window, cx))
                        .unwrap_or(false);
                    if is_laid {
                        cx.stop_propagation();
                    }
                },
            );
        });
        editor.register_addon(LinesAddon {
            lines,
            holds_note,
            _tab,
        });
    })
    .detach();
}

/// The lines of a note, for as long as the note is open.
pub fn lines_of(editor: &Editor) -> Option<Entity<Lines>> {
    Some(editor.addon::<LinesAddon>()?.lines.clone())
}

struct LinesAddon {
    lines: Entity<Lines>,
    holds_note: Rc<Cell<bool>>,
    _tab: Subscription,
}

impl Addon for LinesAddon {
    fn extend_key_context(&self, context: &mut gpui::KeyContext, _: &App) {
        if self.holds_note.get() {
            context.add("WorkedLine");
        }
    }

    fn holds_text(&self) -> bool {
        self.holds_note.get()
    }

    fn to_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub struct Lines {
    note: WeakEntity<Editor>,
    /// Where the sheet starts and the first formula under it.
    covered_from: Option<Point>,
    next: Option<CoveredFormula>,
    /// Up from the first letter on.
    paper: Option<Paper>,
    /// The paper as it was lifted, while it still slides away.
    leaving: Option<Paper>,
    /// What was typed for each formula.
    kept: Vec<(Place, Entity<Editor>)>,
    lifted: Option<Lifted>,
    has_layer: bool,
    /// While the paper is up, no command changes the note under it.
    holds_note: Rc<Cell<bool>>,
    _follow: Subscription,
}

/// A formula, or one row of it.
type Place = (Anchor, Option<usize>);

struct Paper {
    formula: CoveredFormula,
    /// Whether the worked line is out above the typed one.
    is_out: bool,
    relation: Option<Relation>,
    line: Entity<Editor>,
    text: String,
    /// `None` when the line stays as it was typed.
    typeset: Option<Rc<Typeset>>,
    /// The `=` that stands there before one is typed.
    waiting: Option<Rc<Typeset>>,
    /// Pictures of the line that are no longer drawn.
    old_pictures: Vec<SharedString>,
    /// Where the edge of the paper was drawn last.
    edge: Option<Edge>,
    /// Where the sign was drawn that the lines are lined up by, in the window.
    axis: Option<Pixels>,
    glide: Glide,
    #[cfg(test)]
    drawn: Option<paper::LineOnPaper>,
    _observe_line: Subscription,
    _keys: Subscription,
}

/// Where the sheet was when Escape lifted it.
struct Lifted {
    /// The last text over the sheet, or `None` when all of the note was out.
    below: Option<Anchor>,
    formula: CoveredFormula,
    is_out: bool,
}

impl Lines {
    fn new(
        note: &Entity<Editor>,
        holds_note: Rc<Cell<bool>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            note: note.downgrade(),
            covered_from: None,
            next: None,
            paper: None,
            leaving: None,
            kept: Vec::new(),
            lifted: None,
            has_layer: false,
            holds_note,
            _follow: cx.observe_in(note, window, |lines, note, window, cx| {
                lines.follow_sheet(&note, window, cx)
            }),
        }
    }

    /// What is typed at the moment, or `None` when no line is.
    pub fn typed(&self) -> Option<&str> {
        Some(&self.paper.as_ref()?.text)
    }

    /// The sheet was laid, moved or lifted by something else than a line.
    fn follow_sheet(&mut self, note: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.look_under_sheet(note, cx) {
            return;
        }
        if self.paper.is_some() {
            let formula = self.next.clone().filter(|_| self.covered_from.is_some());
            match formula {
                Some(formula) => self.go_to(formula, false, window, cx),
                None => self.put_paper_away(cx),
            }
        }
        self.show_layer(cx);
    }

    /// Whether the sheet is somewhere else than before.
    fn look_under_sheet(&mut self, note: &Entity<Editor>, cx: &mut Context<Self>) -> bool {
        let covered_from = note.update(cx, |note, cx| covered_from(note, cx));
        if covered_from == self.covered_from {
            return false;
        }
        self.covered_from = covered_from;
        self.next = note.update(cx, |note, cx| covered_formula(note, cx));
        true
    }

    fn show_layer(&mut self, cx: &mut Context<Self>) {
        let has_layer = self.next.is_some() || self.paper.is_some() || self.leaving.is_some();
        if self.has_layer == has_layer {
            return;
        }
        self.has_layer = has_layer;
        let layer = has_layer.then(|| PaperLayer::new(cx.weak_entity()));
        self.note
            .update(cx, |note, cx| {
                set_page_layer(note, LayerOwner::Lines, layer, cx);
            })
            .ok();
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.note.update(cx, |_, cx| cx.notify()).ok();
    }

    /// Whether a letter that is typed now is one of a line and not one of the note.
    fn takes_letters(&self) -> bool {
        self.paper.is_some()
            || self
                .next
                .as_ref()
                .is_some_and(|formula| formula.pieces_before == 0)
    }

    /// The line to type in. It is made, and the paper is up, from the first letter on.
    fn line_to_type_in(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Editor>> {
        if self.paper.is_none() {
            let formula = self
                .next
                .clone()
                .filter(|formula| formula.pieces_before == 0)?;
            self.put_paper_up(formula, false, window, cx);
        }
        let line = self.paper.as_ref()?.line.clone();
        window.focus(&line.focus_handle(cx), cx);
        Some(line)
    }

    fn put_paper_up(
        &mut self,
        formula: CoveredFormula,
        is_out: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = self.line_for(&formula, window, cx);
        let lines = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            lines
                .update(cx, |lines, cx| lines.take_key(event, window, cx))
                .ok();
        });
        let observe_line = cx.observe(&line, |lines, line, cx| lines.line_changed(&line, cx));
        self.leaving = None;
        self.lifted = None;
        self.holds_note.set(true);
        self.paper = Some(Paper {
            relation: Relation::of(&formula.source, formula.row),
            old_pictures: Vec::new(),
            formula,
            is_out,
            line: line.clone(),
            text: String::new(),
            typeset: None,
            waiting: Typeset::new("=").map(Rc::new),
            edge: None,
            axis: None,
            glide: Glide::appearing(cx),
            #[cfg(test)]
            drawn: None,
            _observe_line: observe_line,
            _keys: keys,
        });
        self.line_changed(&line, cx);
        self.show_layer(cx);
    }

    /// Sets the paper to a formula, with what was typed for it before.
    fn go_to(
        &mut self,
        formula: CoveredFormula,
        is_out: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = self.line_for(&formula, window, cx);
        let Some(paper) = &mut self.paper else {
            return;
        };
        paper.relation = Relation::of(&formula.source, formula.row);
        paper.formula = formula;
        paper.is_out = is_out;
        paper.glide = Glide::from_edge(paper.edge, cx);
        if paper.line != line {
            if paper.line.focus_handle(cx).is_focused(window) {
                window.focus(&line.focus_handle(cx), cx);
            }
            paper._observe_line =
                cx.observe(&line, |lines, line, cx| lines.line_changed(&line, cx));
            paper.line = line.clone();
        }
        self.line_changed(&line, cx);
    }

    fn line_changed(&mut self, line: &Entity<Editor>, cx: &mut Context<Self>) {
        let text = line.read(cx).text(cx);
        if let Some(paper) = &mut self.paper
            && paper.text != text
        {
            let typeset = Typeset::new(&text).map(Rc::new);
            if let Some(old) = std::mem::replace(&mut paper.typeset, typeset) {
                paper.old_pictures.push(old.path.clone());
            }
            paper.text = text;
            if let Some(glide) = paper.glide.back_into_sight(paper.edge, cx) {
                paper.glide = glide;
            }
        }
        self.redraw(cx);
    }

    /// The line of a formula, with an undo history of its own: another attempt must never come
    /// back in this one.
    fn line_for(
        &mut self,
        formula: &CoveredFormula,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Editor> {
        if let Some(snapshot) = self.snapshot(cx) {
            let start = formula.range.start.to_offset(&snapshot);
            if let Some((_, line)) = self.kept.iter().find(|((anchor, row), _)| {
                *row == formula.row && anchor.to_offset(&snapshot) == start
            }) {
                return line.clone();
            }
        }
        // Each line is an editor, so one that nobody wrote in is not kept.
        self.kept.retain(|(_, line)| has_been_written_in(line, cx));
        let line = cx.new(|cx| {
            let mut line = Editor::single_line(window, cx);
            line.set_use_autoclose(false);
            line.set_show_edit_predictions(Some(false), window, cx);
            line
        });
        self.kept
            .push(((formula.range.start, formula.row), line.clone()));
        line
    }

    fn snapshot(&self, cx: &App) -> Option<MultiBufferSnapshot> {
        Some(self.note.upgrade()?.read(cx).buffer().read(cx).snapshot(cx))
    }

    fn put_paper_away(&mut self, cx: &mut Context<Self>) {
        self.holds_note.set(false);
        self.leaving = self.paper.take().filter(|_| !cx.reduce_motion());
        if let Some(paper) = &mut self.leaving {
            paper.glide = Glide::leaving(cx);
        }
        self.show_layer(cx);
        self.redraw(cx);
    }

    /// Gives the keys back to the note, if the line has them.
    fn focus_note(&self, window: &mut Window, cx: &mut Context<Self>) {
        let had_focus = self
            .paper
            .as_ref()
            .or(self.leaving.as_ref())
            .is_some_and(|paper| paper.line.focus_handle(cx).is_focused(window));
        if had_focus && let Some(note) = self.note.upgrade() {
            window.focus(&note.focus_handle(cx), cx);
        }
    }

    /// Uncovers or covers something, without the page moving for it at once: that goes together
    /// with the edge of the paper.
    fn move_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Editor, &mut Window, &mut Context<Editor>),
    ) {
        let Some(note) = self.note.upgrade() else {
            return;
        };
        note.update(cx, |note, cx| {
            let position = note.scroll_position(cx);
            change(note, window, cx);
            if note.scroll_position(cx) != position {
                note.set_scroll_position(position, window, cx);
            }
        });
        self.look_under_sheet(&note, cx);
    }

    fn uncover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.move_sheet(window, cx, |note, window, cx| {
            uncover_next(note, window, cx);
        });
    }

    fn uncover_down_to_next_formula(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(next) = &self.next
            && next.pieces_before > 0
        {
            let before = self.covered_from;
            self.uncover(window, cx);
            if self.covered_from == before {
                return;
            }
        }
    }

    /// The worked line comes out, and the next time it goes on to the next one.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(paper) = &self.paper else {
            return;
        };
        if paper.is_out {
            self.uncover_down_to_next_formula(window, cx);
            match self.next.clone() {
                Some(next) => self.go_to(next, false, window, cx),
                None => {
                    self.move_sheet(window, cx, |note, window, cx| {
                        lift_sheet(note, window, cx);
                    });
                    self.focus_note(window, cx);
                    self.put_paper_away(cx);
                }
            }
            return;
        }
        // There may be text in between that the reader has not read. Without a line it is what
        // comes next.
        let stops_before = paper.formula.pieces_before > 0 && paper.text.trim().is_empty();
        self.uncover_down_to_next_formula(window, cx);
        if !stops_before {
            self.uncover(window, cx);
        }
        self.settle(!stops_before, cx);
    }

    fn down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(paper) = &self.paper else {
            return;
        };
        let is_formula_next = |next: &CoveredFormula| next.pieces_before == 0;
        if !paper.is_out && paper.formula.pieces_before == 0 {
            self.uncover(window, cx);
            self.settle(true, cx);
        } else if self.covered_from.is_some() {
            if !self.next.as_ref().is_some_and(is_formula_next) {
                self.uncover(window, cx);
            }
            match self.next.clone() {
                Some(next) => {
                    self.go_to(next, false, window, cx);
                }
                None => self.settle(true, cx),
            }
        }
    }

    fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((paper, snapshot)) = self.paper.as_ref().zip(self.snapshot(cx)) else {
            return;
        };
        let start = if paper.is_out {
            Some(start_of(&paper.formula, &snapshot))
        } else if let Some(previous) = paper.formula.row.and_then(|row| row.checked_sub(1)) {
            // In writing the displayed part can still be a single block.
            let mut formula = paper.formula.clone();
            formula.row = Some(previous);
            Some(start_of(&formula, &snapshot))
        } else {
            self.last_shown(&snapshot).and_then(|below| {
                let below = snapshot.anchor_before(below);
                let last = thing_containing(&self.note.upgrade()?, below..below, cx)?;
                Some(last.range.start.to_offset(&snapshot))
            })
        };
        let Some(below) = start.and_then(|start| last_text_before(start, &snapshot)) else {
            return;
        };
        let was_out = paper.is_out;
        self.lay(snapshot.anchor_before(below), window, cx);
        if was_out {
            self.settle(false, cx);
        } else if let Some(next) = self.next.clone() {
            self.go_to(next, false, window, cx);
        }
    }

    fn lay(&mut self, below: Anchor, window: &mut Window, cx: &mut Context<Self>) {
        self.move_sheet(window, cx, |note, window, cx| {
            lay_sheet(note, below, window, cx);
        });
    }

    /// The paper goes to its new edge with the line that is on it.
    fn settle(&mut self, is_out: bool, cx: &mut Context<Self>) {
        if let Some(paper) = &mut self.paper {
            paper.formula.pieces_before = 0;
            paper.is_out = is_out;
            paper.glide = Glide::from_edge(paper.edge, cx);
        }
        self.redraw(cx);
    }

    fn last_shown(&self, snapshot: &MultiBufferSnapshot) -> Option<MultiBufferOffset> {
        last_text_before(self.covered_from?.to_offset(snapshot), snapshot)
    }

    /// Lifts the sheet with the line. False when there is none.
    fn lift(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((paper, snapshot)) = self.paper.as_ref().zip(self.snapshot(cx)) else {
            return false;
        };
        let below = self.last_shown(&snapshot);
        let lifted = Lifted {
            below: below.map(|below| snapshot.anchor_before(below)),
            formula: paper.formula.clone(),
            is_out: paper.is_out,
        };
        self.focus_note(window, cx);
        self.put_paper_away(cx);
        self.move_sheet(window, cx, |note, window, cx| {
            lift_sheet(note, window, cx);
        });
        self.lifted = Some(lifted);
        self.show_layer(cx);
        true
    }

    /// Whether what stood over the sheet, or the formula under it when all of the note was out,
    /// is still in sight.
    fn is_in_sight(&self, lifted: &Lifted, cx: &App) -> bool {
        let Some(note) = self.note.upgrade() else {
            return false;
        };
        let at = lifted.below.unwrap_or(lifted.formula.range.start);
        thing_containing(&note, at..at, cx)
            .and_then(|thing| bounds_of(&note, &thing, cx))
            .is_some()
    }

    /// Lays the sheet where Escape lifted it, with its line. Only on a page that is read, as Tab
    /// writes in the other view, and only while that place is in sight: after reading on, the
    /// sheet would come where nobody looks.
    fn lay_again(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_free = self.paper.is_none() && self.covered_from.is_none();
        // A field on the page has a Tab of its own.
        let is_read = self
            .note
            .read_with(cx, |note, cx| {
                is_reading(note) && note.focus_handle(cx).is_focused(window)
            })
            .unwrap_or(false);
        let is_here = is_free
            && is_read
            && self
                .lifted
                .as_ref()
                .is_some_and(|lifted| self.is_in_sight(lifted, cx));
        let Some(lifted) = self.lifted.take_if(|_| is_here) else {
            return false;
        };
        if let Some(below) = lifted.below {
            self.lay(below, window, cx);
        }
        self.put_paper_up(lifted.formula, lifted.is_out, window, cx);
        self.line_to_type_in(window, cx);
        true
    }

    /// The page has keys of its own that would be found before the line gets its letter, such as
    /// Space. After a click on the page the keys still belong to the line.
    fn take_key(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((paper, note)) = self.paper.as_ref().zip(self.note.upgrade()) else {
            return;
        };
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }
        let line = paper.line.clone();
        let is_in_line = line.focus_handle(cx).is_focused(window);
        if !is_in_line && !note.focus_handle(cx).is_focused(window) {
            return;
        }
        let key = event.keystroke.key.as_str();
        if key == "space" {
            // An input method has a use of its own for it.
            let is_composing =
                line.update(cx, |line, cx| line.marked_text_range(window, cx).is_some());
            if is_composing {
                return;
            }
            window.focus(&line.focus_handle(cx), cx);
            line.update(cx, |line, cx| line.handle_input(" ", window, cx));
            cx.stop_propagation();
        } else if !is_in_line
            && matches!(
                key,
                "backspace"
                    | "delete"
                    | "enter"
                    | "tab"
                    | "left"
                    | "right"
                    | "up"
                    | "down"
                    | "home"
                    | "end"
            )
        {
            window.focus(&line.focus_handle(cx), cx);
            cx.stop_propagation();
            let keystroke = event.keystroke.clone();
            window.defer(cx, move |window, cx| {
                window.dispatch_keystroke(keystroke, cx);
            });
        }
    }

    fn slid_away(&mut self, cx: &mut Context<Self>) {
        self.leaving = None;
        self.show_layer(cx);
    }
}

/// Whether there is something in the line, or was and can be brought back.
fn has_been_written_in(line: &Entity<Editor>, cx: &App) -> bool {
    let line = line.read(cx);
    !line.is_empty(cx)
        || line.buffer().read(cx).as_singleton().is_some_and(|buffer| {
            let buffer = buffer.read(cx);
            buffer.peek_undo_stack().is_some() || buffer.peek_redo_stack().is_some()
        })
}

/// Where the worked line is written.
fn start_of(formula: &CoveredFormula, snapshot: &MultiBufferSnapshot) -> MultiBufferOffset {
    let start = formula.range.start.to_offset(snapshot);
    let row = formula.row.filter(|row| *row > 0).and_then(|row| {
        let end = formula.range.end.to_offset(snapshot);
        let written = snapshot.text_for_range(start..end).collect::<String>();
        let source = written.find(formula.source.as_str())?;
        let row = *math_render::row_starts(&formula.source).get(row)?;
        Some(MultiBufferOffset(start.0 + source + row))
    });
    row.unwrap_or(start)
}

fn last_text_before(
    end: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> Option<MultiBufferOffset> {
    let mut start = end;
    for sign in snapshot.reversed_chars_at(end) {
        start.0 -= sign.len_utf8();
        if !sign.is_whitespace() {
            return Some(start);
        }
    }
    None
}
