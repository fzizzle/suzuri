//! A formula edited where it stands. The row with the cursor stays drawn, its source stands under
//! it in small letters, and one cursor goes through both.
//!
//! The text is the note's own and is changed by the editor's own means, so undo, search, saving and
//! a change from the disk are what they always are. What is here only follows the selection and the
//! text: which row the cursor is in, and how that row is drawn now. The widget over the formula
//! stays where it is, and is only drawn otherwise. See `picture`.
//!
//! A row opens only if it is known of each of its signs what draws it. With several cursors, a
//! selection over more than a row, or Vim, a formula shows its source as before.

mod keys;
mod picture;

use std::{
    borrow::Cow,
    cell::RefCell,
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use editor::{Editor, SelectionEffects};
use gpui::{
    AnyWindowHandle, App, Bounds, Context, Focusable as _, MouseDownEvent, Pixels, SharedString,
    WeakEntity, Window,
};
use math_render::{
    DrawnRow, EDGE_EM, MathStyle, MathTheme, NumbersPlace, OpenRows, RowKind, RowPlace, WrittenRow,
    draw_row, rows_to_open,
};
use multi_buffer::{
    Anchor, MultiBuffer, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _, ToPoint as _,
};
use settings::Settings as _;
use text::TransactionId;
use util::ResultExt as _;
use vim_mode_setting::{HelixModeSetting, VimModeSetting};

use crate::{
    BlockMarker, BlockRenderKind, BodyMapping, CalloutParent, LivePreviewAddon, MATH_LAYOUT_EM,
    MarkdownLivePreviewSettings, MarkerSet, MathCache, MathEntry, MathKey, aim, callout_parent,
    formula_ink::FormulaInk, question_strip, selection_offset_ranges, still_page,
};

pub(crate) use keys::{register, type_in_row};
pub(crate) use picture::draw;

/// How long after it was closed a formula is asked again whether it can be forgotten.
const LINGERS: Duration = Duration::from_millis(500);

/// The formula with the open row, and those that were just closed and are still going back.
#[derive(Default)]
pub(crate) struct OpenRow {
    formulas: Vec<OpenFormula>,
    window: Option<AnyWindowHandle>,
}

impl OpenRow {
    pub(crate) fn new(window: &Window) -> Self {
        Self {
            formulas: Vec::new(),
            window: Some(window.window_handle()),
        }
    }

    fn open(&self) -> Option<&OpenFormula> {
        self.formulas.iter().find(|formula| formula.is_open())
    }

    fn open_mut(&mut self) -> Option<&mut OpenFormula> {
        self.formulas.iter_mut().find(|formula| formula.is_open())
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open().is_some()
    }

    /// See [`editor::Addon::cursor_in_block`].
    pub(crate) fn cursor(&self) -> Option<Bounds<Pixels>> {
        self.open()?.motion.borrow().cursor
    }

    /// Adds a formula, in the place of one that is still closing over the same text.
    fn add(&mut self, mut formula: OpenFormula, snapshot: &MultiBufferSnapshot) {
        let start = formula.range.start.to_offset(snapshot);
        let is_replaced = |other: &mut OpenFormula| other.range.start.to_offset(snapshot) == start;
        for mut other in self.formulas.extract_if(.., is_replaced) {
            let pictures = other.take_pictures();
            formula.motion.get_mut().thrown_away.extend(pictures);
        }
        self.formulas.push(formula);
    }

    fn at(&self, start: MultiBufferOffset, snapshot: &MultiBufferSnapshot) -> Option<&OpenFormula> {
        self.formulas
            .iter()
            .find(|formula| formula.range.start.to_offset(snapshot) == start)
    }
}

struct OpenFormula {
    /// The rows of the note it is written in, delimiters included.
    range: Range<Anchor>,
    /// The callout or quote that it is drawn in, and else the same.
    widget: Range<Anchor>,
    /// How many quote marks its lines begin with. They are not part of it.
    quote_depth: usize,
    /// What is between the delimiters.
    source: Range<Anchor>,
    kind: RowKind,
    base: Base,
    /// Where the first `&` of every row is, from the left of the base. It is set when the formula
    /// opens and stays, so that the equals signs do not move while one writes.
    axis_em: f32,
    rows: Vec<Row>,
    /// Which of them has the cursor.
    open: usize,
    /// The selection in the text of that row.
    tail: usize,
    head: usize,
    carried: Option<Carried>,
    closed_at: Option<Instant>,
    /// Where the button went down in it, for selecting by moving on.
    pressed_at: Option<gpui::Point<Pixels>>,
    motion: RefCell<picture::Motion>,
}

/// The picture of the whole formula from before it was opened. The rows that are not touched are
/// strips of it.
struct Base {
    ink: FormulaInk,
    width_em: f32,
    height_em: f32,
    /// Behind the formula in the picture, and not in `width_em`.
    numbers: Option<NumbersPlace>,
    places: Vec<RowPlace>,
}

struct Row {
    /// All between the row breaks around it.
    cell: Range<Anchor>,
    text_start: Anchor,
    text: String,
    line_break: String,
    /// Which place in the base it has, if it was there.
    place: Option<usize>,
    /// As it is drawn by itself, which it is once it was opened. What cannot be drawn for the
    /// moment keeps the drawing it had.
    drawing: Option<Rc<DrawnRow>>,
    /// Where the left of that drawing is, from the left of the base.
    x_em: f32,
    pictures: RefCell<Option<picture::RowPictures>>,
}

impl Row {
    fn is_drawn_as_written(&self) -> bool {
        self.drawing
            .as_ref()
            .is_some_and(|drawing| drawing.text() == self.text)
    }

    /// The drawing, if the cursor can be shown in it.
    fn certain_drawing(&self) -> Option<&DrawnRow> {
        self.drawing
            .as_deref()
            .filter(|drawing| drawing.is_certain && drawing.text() == self.text)
    }
}

/// A row that Enter made of the one above it.
#[derive(Clone)]
struct Carried {
    /// Where that is what Enter wrote.
    range: Range<Anchor>,
    /// All that Enter wrote: the row with its line break, or the whole derivation it made of a
    /// single formula.
    written: String,
    /// What stood there before.
    replaced: String,
    /// Of the note when Enter had written it.
    version: clock::Global,
    /// Where the row begins, and what it says.
    text_start: Anchor,
    text: String,
    transaction: Option<TransactionId>,
    /// Where the page was before.
    scroll: gpui::Point<f64>,
}

/// The one selection of the note.
#[derive(Clone, Copy)]
struct Selected {
    tail: usize,
    head: usize,
}

impl Selected {
    fn start(&self) -> usize {
        self.tail.min(self.head)
    }

    fn end(&self) -> usize {
        self.tail.max(self.head)
    }
}

/// A row as it is written now.
struct WrittenNow {
    cell: Range<usize>,
    text_start: usize,
    text: String,
    line_break: String,
}

impl WrittenNow {
    /// Space that was just typed at the end belongs to the row, or the cursor would not be in it.
    fn new(row: &WrittenRow, source: &str, cursor: usize) -> Self {
        let mut text = row.text.clone();
        if text.is_empty() {
            let is_in_cell = row.cell.start <= cursor && cursor <= row.cell.end;
            if is_in_cell {
                text = cursor..cursor;
            }
        } else if text.end < cursor
            && cursor <= row.cell.end
            && !source[text.end..cursor].contains('\n')
        {
            text.end = cursor;
        }
        Self {
            cell: row.cell.clone(),
            text_start: text.start,
            text: source[text].to_string(),
            line_break: source[row.line_break.clone()].to_string(),
        }
    }

    fn is_same(&self, row: &Row) -> bool {
        self.text == row.text && self.line_break == row.line_break
    }
}

fn theme() -> MathTheme {
    // The colour comes from the element that shows the picture.
    MathTheme {
        text_color: gpui::black(),
        font_size: MATH_LAYOUT_EM,
    }
}

/// The place of the row in a formula that has no other.
fn only_row(width_em: f32, height_em: f32, baseline_fraction: f32) -> RowPlace {
    let edge = EDGE_EM as f32;
    RowPlace {
        top_em: edge,
        bottom_em: height_em - edge,
        left_em: edge,
        baseline_em: height_em * (1. - baseline_fraction),
        axis_em: 0.,
        right_em: width_em - edge,
        ink_top_em: edge,
        ink_bottom_em: height_em - edge,
    }
}

impl OpenFormula {
    fn is_open(&self) -> bool {
        self.closed_at.is_none()
    }

    /// Opens a formula that is drawn, in the row that `pick` chooses. `None` when it cannot be
    /// opened there, and has to show its source.
    fn read(
        place: &PlaceInNote,
        source: &SharedString,
        snapshot: &MultiBufferSnapshot,
        cx: &App,
        pick: impl FnOnce(&[WrittenRow], &[RowPlace], usize) -> Option<usize>,
    ) -> Option<Self> {
        let PlaceInNote {
            range,
            widget,
            quote_depth,
        } = place.clone();
        let text: String = snapshot.text_for_range(range.clone()).collect();
        let written = written_source(&text)?;
        if aim::without_quote_marks(written, quote_depth) != source.as_ref() {
            return None;
        }
        let start = range.start.to_offset(snapshot).0 + text.find(written)?;
        let end = start + written.len();
        let written = with_blank_quote_marks(written, quote_depth);
        let key = MathKey {
            source: source.clone(),
            style: MathStyle::Display,
        };
        let MathEntry::Ready {
            ink,
            width_em,
            height_em,
            baseline_fraction,
            rows: places,
            numbers,
            ..
        } = cx.try_global::<MathCache>()?.entries.get(&key)?
        else {
            return None;
        };

        let OpenRows { kind, mut rows } = rows_to_open(&written)?;
        if rows.len() > 1 && rows.last().is_some_and(|row| row.text.is_empty()) {
            rows.pop();
            // The engine leaves it out as well, with what would be before it.
            if let Some(row) = rows.last_mut() {
                row.line_break.start = row.line_break.end;
            }
        }
        if rows.iter().any(|row| row.text.is_empty()) {
            return None;
        }
        let places = match kind {
            RowKind::Single => vec![only_row(*width_em, *height_em, *baseline_fraction)],
            RowKind::Aligned | RowKind::Gathered => places.to_vec(),
        };
        if places.len() != rows.len() {
            return None;
        }
        let open = pick(&rows, &places, start)?;
        let rows = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                Row::new(
                    &WrittenNow::new(row, &written, 0),
                    start,
                    Some(index),
                    snapshot,
                )
            })
            .collect();
        let mut formula = Self {
            range,
            widget,
            quote_depth,
            source: snapshot.anchor_before(MultiBufferOffset(start))
                ..snapshot.anchor_after(MultiBufferOffset(end)),
            kind,
            axis_em: places.first()?.axis_em,
            base: Base {
                ink: ink.clone(),
                width_em: *width_em,
                height_em: *height_em,
                numbers: *numbers,
                places,
            },
            rows,
            open,
            tail: 0,
            head: 0,
            carried: None,
            closed_at: None,
            pressed_at: None,
            motion: RefCell::new(picture::Motion::new(cx.background_executor().now())),
        };
        formula.draw_open_row();
        formula.rows[open].certain_drawing()?;
        Some(formula)
    }

    /// Takes in what is selected and written now. `false` when the row with the cursor is not one
    /// that can be open.
    fn follow(&mut self, selected: Selected, snapshot: &MultiBufferSnapshot, now: Instant) -> bool {
        let start = self.source.start.to_offset(snapshot).0;
        let end = self.source.end.to_offset(snapshot).0;
        if selected.start() < start || end < selected.end() {
            return false;
        }
        let source: String = snapshot
            .text_for_range(MultiBufferOffset(start)..MultiBufferOffset(end))
            .collect();
        let source = with_blank_quote_marks(&source, self.quote_depth);
        let head = selected.head - start;
        let (first, last) = (selected.start() - start, selected.end() - start);

        let previously_open = self.rows.get(self.open).map(|row| row.text_start);
        if let Some(OpenRows { kind, mut rows }) = rows_to_open(&source) {
            let Some(open) = rows
                .iter()
                .position(|row| row.cell.start <= first && last <= row.cell.end)
            else {
                return false;
            };
            if rows.len() > open + 1 && rows.last().is_some_and(|row| row.text.is_empty()) {
                rows.pop();
                if let Some(row) = rows.last_mut() {
                    row.line_break.start = row.line_break.end;
                }
            }
            let written = rows
                .iter()
                .map(|row| WrittenNow::new(row, &source, head))
                .collect::<Vec<_>>();
            self.take_rows(&written, kind, start, snapshot);
            self.open = open;
        } else {
            // Something in the row is not finished, such as a brace that is still open, and hides
            // where the rows end. That one row is between the same places as before.
            let Some(row) = self.rows.get_mut(self.open) else {
                return false;
            };
            let cell = row.cell.start.to_offset(snapshot).0..row.cell.end.to_offset(snapshot).0;
            if selected.start() < cell.start || cell.end < selected.end() {
                return false;
            }
            let text = &source[cell.start - start..cell.end - start];
            let written = text.trim_start();
            let from = cell.start + text.len() - written.len();
            row.text = written.trim_end().to_string();
            row.text_start = snapshot.anchor_before(MultiBufferOffset(from));
        }

        let Some(row) = self.rows.get(self.open) else {
            return false;
        };
        let text_start = row.text_start.to_offset(snapshot).0;
        let in_text = |offset: usize| {
            let offset = offset.saturating_sub(text_start).min(row.text.len());
            row.text.floor_char_boundary(offset)
        };
        (self.tail, self.head) = (in_text(selected.tail), in_text(selected.head));
        let is_other_row =
            previously_open.is_none_or(|previous| previous.to_offset(snapshot).0 != text_start);
        self.draw_open_row();
        if is_other_row || !self.is_open() {
            // One that is being written stays open whatever it is for the moment.
            let is_empty = self.rows[self.open].text.trim().is_empty();
            if !is_empty && self.rows[self.open].certain_drawing().is_none() {
                return false;
            }
            self.motion.get_mut().open_source(now);
        }
        true
    }

    /// Puts the rows as they are written now in the place of those that were there. Each that is
    /// still written the same keeps its drawing.
    fn take_rows(
        &mut self,
        written: &[WrittenNow],
        kind: RowKind,
        start: usize,
        snapshot: &MultiBufferSnapshot,
    ) {
        let old = std::mem::take(&mut self.rows);
        let is_other_kind = kind != self.kind;
        let (same_before, same_after) = if is_other_kind {
            (0, 0)
        } else {
            let before = old
                .iter()
                .zip(written)
                .take_while(|(old, new)| new.is_same(old))
                .count();
            let rest = old.len().min(written.len()) - before;
            let after = old
                .iter()
                .rev()
                .zip(written.iter().rev())
                .take(rest)
                .take_while(|(old, new)| new.is_same(old))
                .count();
            (before, after)
        };
        let changed_old = old.len() - same_after;
        let changed_new = written.len() - same_after;
        let mut old = old.into_iter().map(Some).collect::<Vec<_>>();
        let mut rows = Vec::with_capacity(written.len());
        for (index, now) in written.iter().enumerate() {
            let old_index = if index < changed_new {
                Some(index).filter(|index| *index < changed_old)
            } else {
                Some(index - changed_new + changed_old)
            };
            let old_row = old_index.and_then(|index| old.get_mut(index)?.take());
            let is_same = index < same_before || index >= changed_new;
            let mut row = Row::new(now, start, None, snapshot);
            if let Some(old_row) = old_row {
                row.place = old_row.place;
                row.drawing = old_row.drawing;
                row.x_em = old_row.x_em;
                row.pictures = old_row.pictures;
            }
            rows.push(row);
            if !is_same {
                if is_other_kind && index == 0 {
                    self.change_kind(kind, &mut rows);
                }
                if let Some(row) = rows.last_mut() {
                    self.draw_row(row, None);
                }
            }
        }
        // The pictures of rows that are gone are thrown away with the next frame.
        for row in old.into_iter().flatten() {
            self.motion.get_mut().throw_away(row.pictures.take());
        }
        self.rows = rows;
        self.open = self.open.min(self.rows.len().saturating_sub(1));
    }

    /// Enter makes a derivation of a single formula, and undoing that a formula of it again. The
    /// first row stays where it is.
    fn change_kind(&mut self, kind: RowKind, rows: &mut [Row]) {
        self.kind = kind;
        let Some(row) = rows.first_mut() else {
            return;
        };
        let Some(drawing) = draw_row(&row.text, kind, row.line_break(), None, &theme()) else {
            return;
        };
        row.x_em = self.x_of(&drawing, row, true);
        self.axis_em = row.x_em + drawing.axis_em;
        row.drawing = Some(Rc::new(drawing));
    }

    fn draw_open_row(&mut self) {
        let head = self.head;
        let Some(mut row) = self.rows.get_mut(self.open).map(Row::take) else {
            return;
        };
        let is_drawn = row
            .drawing
            .as_ref()
            .is_some_and(|drawing| drawing.is_of(&row.text, Some(head)));
        if !is_drawn {
            self.draw_row(&mut row, Some(head));
        }
        self.rows[self.open] = row;
    }

    fn draw_row(&self, row: &mut Row, cursor: Option<usize>) {
        if let Some(drawing) = draw_row(&row.text, self.kind, row.line_break(), cursor, &theme()) {
            row.x_em = self.x_of(&drawing, row, false);
            row.drawing = Some(Rc::new(drawing));
        }
    }

    /// Where the left of a new drawing of `row` is. At the axis, or where nothing has one, so that
    /// the equals sign stays, or else the first sign.
    fn x_of(&self, drawing: &DrawnRow, row: &Row, ignores_axis: bool) -> f32 {
        if self.kind == RowKind::Aligned && !ignores_axis {
            return self.axis_em - drawing.axis_em;
        }
        if let Some(old) = &row.drawing {
            return match (old.relation(), drawing.relation()) {
                (Some((_, old)), Some((_, new))) => row.x_em + old - new,
                _ => row.x_em + old.left_em - drawing.left_em,
            };
        }
        match row.place.and_then(|place| self.base.places.get(place)) {
            // The base is this very drawing.
            Some(_) if self.kind == RowKind::Single => 0.,
            Some(place) => place.left_em - drawing.left_em,
            None => (self.base.width_em - drawing.width_em) / 2.,
        }
    }

    /// The drawing of a row by itself and where its left is, whether or not it was opened.
    fn drawing_of(&self, row: usize) -> Option<(Rc<DrawnRow>, f32)> {
        let row = self.rows.get(row)?;
        if let Some(drawing) = &row.drawing {
            return row
                .is_drawn_as_written()
                .then(|| (drawing.clone(), row.x_em));
        }
        let drawing = draw_row(&row.text, self.kind, row.line_break(), None, &theme())?;
        let left = self.x_of(&drawing, row, false);
        Some((Rc::new(drawing), left))
    }

    /// The row Enter made, as long as nothing was written over it.
    fn unwritten_row(&self, snapshot: &MultiBufferSnapshot) -> Option<usize> {
        let carried = self.carried.as_ref()?;
        let start = carried.text_start.to_offset(snapshot);
        self.rows.iter().position(|row| {
            row.text_start.to_offset(snapshot) == start
                && row.text.trim_end() == carried.text.trim_end()
        })
    }

    fn close(&mut self, now: Instant) {
        self.closed_at = Some(now);
        self.pressed_at = None;
        self.motion.get_mut().cursor = None;
    }

    /// The formula as it is written now, without the marks of the quote it is in.
    fn key(&self, snapshot: &MultiBufferSnapshot) -> MathKey {
        let source: String = snapshot.text_for_range(self.source.clone()).collect();
        MathKey {
            source: aim::without_quote_marks(&source, self.quote_depth)
                .into_owned()
                .into(),
            style: MathStyle::Display,
        }
    }

    /// Where a place in the text of a row is in the note.
    fn offset_in_note(&self, row: usize, offset: usize, snapshot: &MultiBufferSnapshot) -> usize {
        self.rows.get(row).map_or(0, |row| {
            row.text_start.to_offset(snapshot).0 + offset.min(row.text.len())
        })
    }
}

impl Row {
    fn new(
        written: &WrittenNow,
        start: usize,
        place: Option<usize>,
        snapshot: &MultiBufferSnapshot,
    ) -> Self {
        let cell = &written.cell;
        Self {
            cell: snapshot.anchor_before(MultiBufferOffset(start + cell.start))
                ..snapshot.anchor_after(MultiBufferOffset(start + cell.end)),
            text_start: snapshot.anchor_before(MultiBufferOffset(start + written.text_start)),
            text: written.text.clone(),
            line_break: written.line_break.clone(),
            place,
            drawing: None,
            x_em: 0.,
            pictures: RefCell::default(),
        }
    }

    fn line_break(&self) -> Option<&str> {
        (!self.line_break.is_empty()).then_some(self.line_break.as_str())
    }

    /// Leaves an empty row in its place, so that the formula can be read while this one changes.
    fn take(&mut self) -> Self {
        let empty = Self {
            cell: self.cell.clone(),
            text_start: self.text_start,
            text: String::new(),
            line_break: String::new(),
            place: None,
            drawing: None,
            x_em: 0.,
            pictures: RefCell::default(),
        };
        std::mem::replace(self, empty)
    }
}

/// Where a formula is that is drawn by the editor of the note, or of a callout in it.
#[derive(Clone)]
struct PlaceInNote {
    range: Range<Anchor>,
    widget: Range<Anchor>,
    quote_depth: usize,
}

impl PlaceInNote {
    fn of(formula: &Range<Anchor>) -> Self {
        Self {
            range: formula.clone(),
            widget: formula.clone(),
            quote_depth: 0,
        }
    }

    /// Where what the body of a callout or quote draws at `range` is written.
    fn in_callout(
        range: &Range<Anchor>,
        body: &MultiBufferSnapshot,
        parent: &CalloutParent,
        snapshot: &MultiBufferSnapshot,
    ) -> Option<Self> {
        let quote_depth = match parent.mapping {
            BodyMapping::Embed => return None,
            BodyMapping::CalloutQuote | BodyMapping::PlainQuote { .. } => 1,
            BodyMapping::Quarto { .. } => 0,
        };
        let start = parent.position(range.start.to_point(body), snapshot);
        let end = parent.position(range.end.to_point(body), snapshot);
        Some(Self {
            range: snapshot.anchor_before(start)..snapshot.anchor_after(end),
            widget: parent.range.clone(),
            quote_depth,
        })
    }

    /// The editor of the note, and where a formula that `editor` draws is in it. `None` in a
    /// callout that is itself in one.
    fn find(
        editor: &WeakEntity<Editor>,
        range: &Range<Anchor>,
        cx: &App,
    ) -> Option<(WeakEntity<Editor>, Self)> {
        let Some(parent) = callout_parent(editor, cx) else {
            return Some((editor.clone(), Self::of(range)));
        };
        if callout_parent(&parent.editor, cx).is_some() {
            return None;
        }
        let snapshot_of = |editor: &WeakEntity<Editor>| {
            Some(editor.upgrade()?.read(cx).buffer().read(cx).snapshot(cx))
        };
        let place = Self::in_callout(
            range,
            &snapshot_of(editor)?,
            &parent,
            &snapshot_of(&parent.editor)?,
        )?;
        Some((parent.editor, place))
    }
}

/// The text with blanks in the place of the quote marks that its lines begin with, which are as
/// long and mean nothing in a formula. The first line has them before the formula.
fn with_blank_quote_marks(text: &str, depth: usize) -> Cow<'_, str> {
    if depth == 0 {
        return Cow::Borrowed(text);
    }
    let mut lines = text.split_inclusive('\n');
    let mut blank = lines.next().unwrap_or_default().to_string();
    for line in lines {
        let rest = question_strip::unquoted(line, depth).1;
        blank.extend(std::iter::repeat_n(' ', line.len() - rest.len()));
        blank.push_str(rest);
    }
    Cow::Owned(blank)
}

/// Whether formulas open row by row in this note.
fn is_on(editor: &Editor, cx: &App) -> bool {
    MarkdownLivePreviewSettings::get_global(cx).open_row
        && !VimModeSetting::is_enabled(cx)
        && !HelixModeSetting::is_enabled(cx)
        && !editor.read_only(cx)
        && still_page::selections_open_source(editor)
        && editor.addon::<LivePreviewAddon>().is_some_and(|addon| {
            addon.markers.is_some() && addon.callout.is_none() && !addon.reveal_requires_focus
        })
}

/// The selection, if it is one that a row can be open for.
fn selected(editor: &Editor, snapshot: &MultiBufferSnapshot, cx: &App) -> Option<Selected> {
    if !is_on(editor, cx) || selection_offset_ranges(editor, snapshot).len() != 1 {
        return None;
    }
    let selection = editor.selections.newest_anchor();
    Some(Selected {
        tail: selection.tail().to_offset(snapshot).0,
        head: selection.head().to_offset(snapshot).0,
    })
}

/// Follows the selection and the text. It comes before a pass, which leaves the widget of the
/// formula with the open row where it is.
pub(crate) fn refresh(editor: &mut Editor, cx: &mut Context<Editor>) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let selected = selected(editor, &snapshot, cx);
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    if selected.is_none() && !addon.open_row.is_open() {
        return;
    }
    let mut formulas = std::mem::take(&mut addon.open_row.formulas);
    let markers = addon.markers.clone();
    let now = cx.background_executor().now();
    let is_still_there = |formula: &OpenFormula| {
        let start = formula.range.start.to_offset(&snapshot);
        markers.as_ref().is_some_and(|markers| {
            markers
                .blocks
                .iter()
                .any(|block| draws_formula_at(block, start, &snapshot))
        })
    };

    // The open one first, or a formula that is still closing could take the cursor from it.
    formulas.sort_by_key(|formula| !formula.is_open());
    let was_open = formulas.iter().any(OpenFormula::is_open);
    let mut open = None;
    for (index, formula) in formulas.iter_mut().enumerate() {
        let is_followed = open.is_none()
            && !formula.motion.borrow().is_done
            && is_still_there(formula)
            && selected.is_some_and(|selected| formula.follow(selected, &snapshot, now));
        if is_followed {
            formula.closed_at = None;
            open = Some(index);
        } else if formula.is_open() {
            formula.close(now);
        }
    }
    if open.is_none()
        && let Some(selected) = selected
        && let Some(formula) = find(selected, editor, &snapshot, now, cx)
    {
        let mut all = OpenRow {
            formulas,
            window: None,
        };
        all.add(formula, &snapshot);
        formulas = all.formulas;
        open = Some(formulas.len() - 1);
    }

    let mut unwritten = Vec::new();
    for formula in &mut formulas {
        match formula.unwritten_row(&snapshot) {
            Some(row) if formula.is_open() && row == formula.open => {}
            Some(_) => unwritten.extend(formula.carried.take()),
            None if formula.carried.as_ref().is_some_and(|carried| {
                carried.range.start.to_offset(&snapshot) == carried.range.end.to_offset(&snapshot)
            }) =>
            {
                // It was undone.
                formula.carried = None;
            }
            None => {}
        }
    }
    let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
        return;
    };
    addon.open_row.formulas = formulas;
    if open.is_some() || was_open {
        cx.notify();
    }
    if was_open && open.is_none() {
        forget_closed(cx);
    }
    if !unwritten.is_empty() {
        for carried in unwritten {
            take_back(editor, carried, cx);
        }
        refresh(editor, cx);
    }
}

/// The formula that is drawn where the selection is now.
fn find(
    selected: Selected,
    editor: &Editor,
    snapshot: &MultiBufferSnapshot,
    now: Instant,
    cx: &App,
) -> Option<OpenFormula> {
    let addon = editor.addon::<LivePreviewAddon>()?;
    let is_around = |range: &Range<Anchor>| {
        let start = range.start.to_offset(snapshot).0;
        let end = range.end.to_offset(snapshot).0;
        start <= selected.start() && selected.end() <= end
    };
    // One that shows its source goes on doing so until the cursor leaves it.
    let block = addon
        .applied_blocks
        .iter()
        .find(|block| !block.below && !block.held && is_around(&block.range))?;
    // Under a sheet that shows only its first rows, a formula stays as it is drawn.
    if addon
        .sheet
        .as_ref()
        .is_some_and(|sheet| sheet.shows_part_of(&block.range, snapshot))
    {
        return None;
    }
    let (place, source) = match &block.kind {
        BlockRenderKind::Math { source } => (PlaceInNote::of(&block.range), source.clone()),
        BlockRenderKind::Callout { .. } | BlockRenderKind::Quote if !block.collapsed => {
            let start = block.range.start.to_offset(snapshot);
            addon.callout_bodies.iter().find_map(|body| {
                let state = body.state.lock();
                if state.parent.range.start.to_offset(snapshot) != start {
                    return None;
                }
                let body = state.editor.as_ref()?.read(cx);
                let body_snapshot = body.buffer().read(cx).snapshot(cx);
                let addon = body.addon::<LivePreviewAddon>()?;
                addon.applied_blocks.iter().find_map(|block| {
                    let BlockRenderKind::Math { source } = &block.kind else {
                        return None;
                    };
                    let place = PlaceInNote::in_callout(
                        &block.range,
                        &body_snapshot,
                        &state.parent,
                        snapshot,
                    )?;
                    is_around(&place.range).then(|| (place, source.clone()))
                })
            })?
        }
        _ => return None,
    };
    // What undo leads back into changed before the note was read again.
    let text: String = snapshot.text_for_range(place.range.clone()).collect();
    let source = written_source(&text)
        .map(|written| aim::without_quote_marks(written, place.quote_depth).into_owned())
        .unwrap_or(source)
        .into();
    let mut formula = OpenFormula::read(&place, &source, snapshot, cx, |rows, _, start| {
        rows.iter().position(|row| {
            start + row.text.start <= selected.start() && selected.end() <= start + row.text.end
        })
    })?;
    formula.follow(selected, snapshot, now).then_some(formula)
}

/// What is between the delimiters of a formula.
fn written_source(formula: &str) -> Option<&str> {
    let formula = formula.trim();
    [("$$", "$$"), (r"\[", r"\]")]
        .into_iter()
        .find_map(|(open, close)| formula.strip_prefix(open)?.strip_suffix(close))
}

/// Whether a block is the formula that starts there, or the callout or quote with it.
fn draws_formula_at(
    block: &BlockMarker,
    start: MultiBufferOffset,
    snapshot: &MultiBufferSnapshot,
) -> bool {
    let block_start = block.range.start.to_offset(snapshot);
    match block.kind {
        BlockRenderKind::Math { .. } => block_start == start,
        BlockRenderKind::Callout { .. } | BlockRenderKind::Quote => {
            block_start <= start && start <= block.range.end.to_offset(snapshot)
        }
        _ => false,
    }
}

/// Which of the blocks has the open row.
pub(crate) fn open_block(
    editor: &Editor,
    markers: &MarkerSet,
    snapshot: &MultiBufferSnapshot,
) -> Option<usize> {
    let formula = editor.addon::<LivePreviewAddon>()?.open_row.open()?;
    let start = formula.range.start.to_offset(snapshot);
    markers
        .blocks
        .iter()
        .position(|block| draws_formula_at(block, start, snapshot))
}

/// Takes a row that Enter made and nobody wrote out of the text again, and out of what can be
/// undone. Only if what Enter wrote still stands there to the letter: anything else in it was
/// written by somebody, here or in another program, and then all of it stays.
fn take_back(editor: &mut Editor, carried: Carried, cx: &mut Context<Editor>) {
    editor.buffer().clone().update(cx, |buffer, cx| {
        let as_enter_wrote_it = |buffer: &MultiBuffer, cx: &App| {
            let snapshot = buffer.snapshot(cx);
            let range =
                carried.range.start.to_offset(&snapshot)..carried.range.end.to_offset(&snapshot);
            let text: String = snapshot.text_for_range(range.clone()).collect();
            (text == carried.written).then_some(range)
        };
        let Some(range) = as_enter_wrote_it(buffer, cx) else {
            return;
        };
        // Undoing takes away the letters that Enter wrote, and not others that say the same.
        let is_untouched = buffer.as_singleton().is_some_and(|buffer| {
            let buffer = buffer.read(cx);
            let range = buffer.anchor_before(range.start.0)..buffer.anchor_after(range.end.0);
            !buffer.has_edits_since_in_range(&carried.version, range)
        });
        if let Some(transaction) = carried.transaction.filter(|_| is_untouched) {
            buffer.undo_transaction(transaction, cx);
            buffer.forget_transaction(transaction, cx);
        }
        // The step can be gone, as when the note was read from the disk again.
        if let Some(range) = as_enter_wrote_it(buffer, cx) {
            buffer.finalize_last_transaction(cx);
            buffer.edit([(range, carried.replaced.as_str())], None, cx);
            buffer.finalize_last_transaction(cx);
        }
    });
}

/// Forgets the formulas that are closed once they are drawn as a whole again.
fn forget_closed(cx: &mut Context<Editor>) {
    cx.spawn(async move |editor, cx| {
        loop {
            cx.background_executor().timer(LINGERS).await;
            let is_over = editor.update(cx, |editor, cx| {
                let now = cx.background_executor().now();
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
                    return true;
                };
                let mut thrown_away = Vec::new();
                let mut is_over = true;
                addon.open_row.formulas.retain_mut(|formula| {
                    let Some(closed_at) = formula.closed_at else {
                        return true;
                    };
                    let is_typeset = formula.is_typeset(&snapshot, cx);
                    if now.duration_since(closed_at) < LINGERS || !is_typeset {
                        is_over = false;
                        return true;
                    }
                    thrown_away.extend(formula.take_pictures());
                    false
                });
                if let Some(window) = addon.open_row.window
                    && !thrown_away.is_empty()
                {
                    // Not in the middle of a change of this editor.
                    cx.defer(move |cx| {
                        window
                            .update(cx, |_, window, _| window.drop_svgs(&thrown_away))
                            // The window was closed, and its pictures with it.
                            .ok();
                    });
                    cx.notify();
                }
                is_over
            });
            // It is also over when the note was closed.
            if is_over.unwrap_or(true) {
                break;
            }
        }
    })
    .detach();
}

impl OpenFormula {
    /// Whether the picture of the whole, as it is written now, is there or will never be.
    fn is_typeset(&self, snapshot: &MultiBufferSnapshot, cx: &App) -> bool {
        !matches!(
            cx.try_global::<MathCache>()
                .and_then(|cache| cache.entries.get(&self.key(snapshot))),
            Some(MathEntry::Pending)
        )
    }

    /// Every picture that was made for it alone.
    fn take_pictures(&mut self) -> Vec<SharedString> {
        let mut pictures = self.motion.get_mut().take_thrown_away();
        pictures.extend(self.base.ink.paths());
        for row in &self.rows {
            pictures.extend(
                row.pictures
                    .take()
                    .into_iter()
                    .flat_map(|pictures| pictures.paths()),
            );
        }
        pictures
    }
}

/// A press on a formula that is drawn as a whole: opens the row that was pressed, with the cursor
/// at the sign. Returns whether it did.
pub(crate) fn press_whole(
    editor: &WeakEntity<Editor>,
    range: &Range<Anchor>,
    source: &SharedString,
    picture: Bounds<Pixels>,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if !aim::shows_source(editor, event, window, cx)
        || picture.size.width <= Pixels::ZERO
        || picture.size.height <= Pixels::ZERO
    {
        return false;
    }
    let at = event.position - picture.origin;
    let Some((note, place)) = PlaceInNote::find(editor, range, cx) else {
        return false;
    };
    note.update(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        if !is_on(editor, cx) {
            return false;
        }
        let mut point = None;
        let formula = OpenFormula::read(&place, source, &snapshot, cx, |_, places, _| {
            let (width, height) = whole_size(source, cx)?;
            let x = at.x / picture.size.width * width;
            let y = at.y / picture.size.height * height;
            let row = nearest_row(places.iter().map(|row| (row.top_em, row.bottom_em)), y)?;
            point = Some((x, y - places.get(row)?.baseline_em));
            Some(row)
        });
        let (Some(formula), Some((x, y))) = (formula, point) else {
            return false;
        };
        let row = &formula.rows[formula.open];
        let Some(offset) = row
            .certain_drawing()
            .and_then(|drawing| drawing.offset_at(x - row.x_em, y))
        else {
            return false;
        };
        let place = formula.offset_in_note(formula.open, offset, &snapshot);
        let Some(addon) = editor.addon_mut::<LivePreviewAddon>() else {
            return false;
        };
        // It is drawn already, so the change of the selection only has to follow it.
        for other in &mut addon.open_row.formulas {
            if other.is_open() {
                other.close(cx.background_executor().now());
            }
        }
        let formula = OpenFormula {
            pressed_at: Some(event.position),
            ..formula
        };
        addon.open_row.add(formula, &snapshot);
        window.focus(&editor.focus_handle(cx), cx);
        let place = MultiBufferOffset(place);
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([place..place]);
        });
        window.prevent_default();
        cx.stop_propagation();
        true
    })
    .log_err()
    .unwrap_or(false)
}

fn whole_size(source: &SharedString, cx: &App) -> Option<(f32, f32)> {
    let key = MathKey {
        source: source.clone(),
        style: MathStyle::Display,
    };
    match cx.try_global::<MathCache>()?.entries.get(&key)? {
        MathEntry::Ready {
            width_em,
            height_em,
            ..
        } => Some((*width_em, *height_em)),
        _ => None,
    }
}

/// The one that `y` is in, or else the one it is nearest to.
fn nearest_row(rows: impl Iterator<Item = (f32, f32)>, y: f32) -> Option<usize> {
    rows.enumerate()
        .map(|(index, (top, bottom))| (index, (top - y).max(y - bottom).max(0.)))
        .min_by(|(_, one), (_, other)| one.total_cmp(other))
        .map(|(index, _)| index)
}

/// The open row, for the tests.
#[cfg(test)]
pub(crate) struct OpenNow {
    pub(crate) row: usize,
    pub(crate) text: String,
    pub(crate) head: usize,
    pub(crate) is_drawn: bool,
    /// Where the `&` of every row is that is drawn by itself.
    pub(crate) axes: Vec<f32>,
    pub(crate) pictures: usize,
}

#[cfg(test)]
pub(crate) fn open_now(editor: &Editor) -> Option<OpenNow> {
    let formula = editor.addon::<LivePreviewAddon>()?.open_row.open()?;
    let row = &formula.rows[formula.open];
    Some(OpenNow {
        row: formula.open,
        text: row.text.clone(),
        head: formula.head,
        is_drawn: row.is_drawn_as_written(),
        axes: formula
            .rows
            .iter()
            .filter_map(|row| Some(row.x_em + row.drawing.as_ref()?.axis_em))
            .collect(),
        pictures: formula
            .rows
            .iter()
            .filter_map(|row| Some(row.pictures.borrow().as_ref()?.paths().len()))
            .sum(),
    })
}
