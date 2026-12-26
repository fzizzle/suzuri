//! Both versions of a paragraph, typeset in the page: the one from here in its own place and the
//! other one right below it. The page opens there for as long as the reader looks, and closes
//! again. Nothing of it is in the note, its file or its Undo.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use editor::{
    Editor, TextOverlayContext,
    display_map::{DisplayRow, DisplaySnapshot, ToDisplayPoint as _},
};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Context, Entity, Hsla, Pixels, SharedString,
    TextAlign, WeakEntity, Window, canvas, fill, point, px, size,
};
use markdown_live_preview::{
    FormulaOnPage, FoundPiece, PieceFormulas, PieceInk, TextColumn, Thing, ThingKind, book_step,
    cached_display_formula, covered_from, formulas_on_page, is_live_preview_enabled,
    keep_drawn_at_cursor, text_column, text_on_page,
};
use math_render::{MathTheme, RowKind, draw_row, rows_to_open};
use multi_buffer::{MultiBufferOffset, ToOffset as _};
use text::{Anchor, BufferSnapshot, ToOffset as _, ToPoint as _};
use ui::prelude::*;
use util::ResultExt as _;

use super::{
    arrivals::offsets,
    strokes::{Label, TO_EDGE, TO_WORDS, WIDTH, bounds_on_page, inset, shape_words, stroke_x},
    two_versions::{TwoVersions, Which},
};

const OPENS: Duration = Duration::from_millis(300);
const CLOSES: Duration = Duration::from_millis(260);
const TURNS: Duration = Duration::from_millis(180);

/// What is left of the ink of the version that is not lit.
const QUIET: f32 = 0.55;
/// Of that of a reason in a book, whose ink is quiet already.
const QUIET_REASON: f32 = 0.7;
/// Between the two, in lines of text.
const GAP: f32 = 0.55;
/// What stays free above and below them when the page moves for them, in lines of text.
const ABOVE: f32 = 0.6;
const BELOW: f32 = 2.4;
/// A formula that is no higher is left out at the foot of the page where it would be cut.
const MOST_ROWS_LEFT_OUT: f32 = 4.;
/// How far a key for a page goes, in shares of the page.
const PAGE: f32 = 0.85;

/// Something on its way. It can be turned round wherever it is.
#[derive(Clone, Copy)]
struct Way {
    from: f32,
    to: f32,
    begins: Instant,
    lasts: Duration,
}

impl Way {
    fn at_rest(value: f32, now: Instant) -> Self {
        Self {
            from: value,
            to: value,
            begins: now,
            lasts: Duration::ZERO,
        }
    }

    fn go(&mut self, to: f32, lasts: Duration, now: Instant) {
        if self.to != to {
            *self = Self {
                from: self.at(now),
                to,
                begins: now,
                lasts,
            };
        }
    }

    fn at(&self, now: Instant) -> f32 {
        if !self.moves(now) {
            return self.to;
        }
        let gone = now.saturating_duration_since(self.begins).as_secs_f32();
        let rest = 1. - gone / self.lasts.as_secs_f32();
        self.to + (self.from - self.to) * rest.powi(3)
    }

    fn moves(&self, now: Instant) -> bool {
        self.from != self.to && now < self.begins + self.lasts
    }
}

/// A version as the page would set it.
struct Version {
    text: SharedString,
    /// None for what only the page itself can set. Its source is shown then.
    set: Option<FoundPiece>,
    /// If it is a formula and nothing else.
    latex: Option<SharedString>,
    /// Of such a formula, from the left of its picture and in em.
    equals: Option<f32>,
}

impl Version {
    fn new(text: &str, is_set: bool) -> Self {
        let latex = text.trim().strip_prefix("$$");
        let latex = latex.and_then(|latex| latex.strip_suffix("$$"));
        let latex = latex.filter(|latex| !latex.contains("$$") && !latex.trim().is_empty());
        let latex = latex.map(|latex| SharedString::from(latex.trim().to_string()));
        let set = (is_set && !needs_the_page(text)).then(|| FoundPiece::whole(text));
        Self {
            text: text.trim_end().to_string().into(),
            set: set.filter(|piece| !piece.is_empty()),
            equals: latex.as_ref().and_then(|latex| first_equals(latex)),
            latex,
        }
    }

    fn element(&self, column: TextColumn, ink: Hsla, window: &Window, cx: &App) -> AnyElement {
        let Some(piece) = &self.set else {
            return div()
                .w(column.width)
                .font(column.font(cx))
                .text_size(column.text_size(cx))
                .line_height(column.line_height(cx))
                .text_color(ink)
                .child(self.text.clone())
                .into_any_element();
        };
        let ink = PieceInk {
            text: ink,
            light: ink,
            is_italic: false,
        };
        piece.render(column, ink, window, cx)
    }

    fn height(&self, column: TextColumn, window: &mut Window, cx: &mut App) -> Pixels {
        let mut element = self.element(column, Hsla::default(), window, cx);
        let room = size(column.width.into(), AvailableSpace::MinContent);
        element.layout_as_root(room, window, cx).height
    }
}

/// A callout, a table, a picture or HTML.
fn needs_the_page(text: &str) -> bool {
    let starts = ["|", "> [!", ":::", "<"];
    let mut lines = text.lines().map(str::trim_start);
    text.contains("![") || lines.any(|line| starts.iter().any(|start| line.starts_with(start)))
}

/// Where the first equals sign or other relation stands in a formula of one row.
fn first_equals(latex: &str) -> Option<f32> {
    let rows = rows_to_open(latex)?;
    if rows.kind != RowKind::Single {
        return None;
    }
    let row = draw_row(latex, rows.kind, None, None, &MathTheme::default())?;
    row.relation().map(|(_, left)| left)
}

/// Where the paragraph was when it was drawn last, in the window.
#[derive(Clone, Copy)]
struct Seen {
    top: Pixels,
    /// Of the paragraph as it stands in the page, and as [`Version`] sets it.
    height: Pixels,
    set_height: Pixels,
    /// Where it is drawn. In a book that is not where its lines are.
    at: Bounds<Pixels>,
    page: Bounds<Pixels>,
    line_height: Pixels,
}

enum Phase {
    Open,
    /// The other version goes, and the page closes.
    Leaves,
    /// The other version goes to where the one from here was, `way` above it. The paragraph and
    /// the room under it were as high as `whole`.
    Kept {
        whole: Pixels,
        way: Pixels,
        /// Where the one from here was drawn, `y` from the top of the paragraph.
        was: Bounds<Pixels>,
    },
}

/// Where the other version is in the window.
struct OtherDrawn {
    /// The room that the page has for it.
    room: Range<Pixels>,
    top: Pixels,
    line_height: Pixels,
}

struct Both {
    id: usize,
    range: Range<Anchor>,
    here: Version,
    theirs: Rc<Version>,
    /// When the other one was written.
    written: Option<SystemTime>,
    phase: Phase,
    /// How far the page is open, from 0 to 1.
    open: Way,
    /// 0 is the version from here, 1 the other one.
    lit: Way,
    /// How far the version that is kept is on its way to its place.
    kept: Way,
    /// Of the other version.
    height: Pixels,
    /// Where that was drawn, unless it is on its way to the place of the one from here.
    other: Option<OtherDrawn>,
    /// The column that both were measured in last, its size of text, and the height of the version
    /// from here. None while a formula is still to come.
    measured: Option<(Pixels, Pixels, Pixels)>,
    /// How far the other formula stands from the middle, for the equals signs.
    aside: Pixels,
    /// Below the other version, as the page has it below the one from here.
    after: Pixels,
    /// A derivation is set like a book there: formulas at the left, and their reasons beside them.
    is_in_book: bool,
    /// How far such a reason stands in.
    stands_in: Pixels,
    /// The opening of the page as it was set last, which is there with the next frame.
    opening: Option<(editor::Anchor, f32)>,
    seen: Option<Seen>,
    /// Where the top of the paragraph is to be in the window while something moves.
    y: Option<Way>,
    /// Where it was before, and where it was taken.
    moved: Option<(Pixels, Pixels)>,
    /// The version that is lit now is to come into sight.
    is_wanted: bool,
    /// The page was open already, and the paragraph stays where it is while that changes.
    is_held: bool,
    /// Nobody has answered yet.
    is_asked: bool,
}

impl Both {
    fn gap(line_height: Pixels) -> Pixels {
        (line_height * GAP).round()
    }

    fn moves(&self, now: Instant) -> bool {
        let y = self.y.is_some_and(|y| y.moves(now));
        y || [&self.open, &self.lit, &self.kept]
            .iter()
            .any(|way| way.moves(now))
    }

    /// How far the page is to be open now under the paragraph, which is so high.
    fn room(&self, paragraph: Pixels, line_height: Pixels, now: Instant) -> Pixels {
        let room = match self.phase {
            Phase::Kept { whole, .. } => (whole - paragraph) * (1. - self.kept.at(now)),
            _ => (Self::gap(line_height) + self.height + self.after) * self.open.at(now),
        };
        room.max(px(0.))
    }

    fn is_over(&self, now: Instant) -> bool {
        !self.moves(now)
            && match self.phase {
                Phase::Open => false,
                Phase::Leaves | Phase::Kept { .. } => true,
            }
    }

    /// Where the paragraph goes when the page closes: back to where it was, if nobody has scrolled
    /// since. A page that was taken past it shows its end again.
    fn go_home(&mut self, lasts: Duration, now: Instant) {
        let Some(seen) = self.seen else {
            return;
        };
        let least = seen.page.top() + seen.line_height * 2. - seen.height;
        let home = match self.moved.take() {
            Some((before, taken)) if (seen.top - taken).abs() < px(2.) => before,
            _ => seen.top.max(least),
        };
        let is_kept = matches!(self.phase, Phase::Kept { .. });
        if !is_kept && (home - seen.top).abs() < px(1.) {
            self.y = None;
            return;
        }
        let mut y = Way::at_rest(seen.top.into(), now);
        y.go(home.into(), lasts, now);
        self.y = Some(y);
    }
}

/// Whether the page is open for somebody else than whoever set `own`.
fn is_another(current: Option<(editor::Anchor, f32)>, own: Option<(editor::Anchor, f32)>) -> bool {
    current.is_some() && current != own
}

/// How far the page has to go up so that what is between `top` and `bottom` is in sight, or its
/// beginning if it is too long for that.
fn up_by(top: Pixels, bottom: Pixels, page: Bounds<Pixels>, line_height: Pixels) -> Pixels {
    let first = page.top() + line_height * ABOVE;
    let last = page.bottom() - line_height * BELOW;
    if top < first {
        return top - first;
    }
    (bottom - last).max(px(0.)).min(top - first)
}

/// Where a paragraph stands in the window, also when it is out of sight. The room that was opened
/// under it does not count.
fn place_of(
    editor: &mut Editor,
    range: Range<usize>,
    line_height: Pixels,
    cx: &mut Context<Editor>,
) -> Option<Range<Pixels>> {
    let top = editor.last_bounds()?.top();
    let map = editor.display_snapshot(cx);
    let note = map.buffer_snapshot();
    if range.end > note.len().0 {
        return None;
    }
    let row_of = |offset: usize| {
        let anchor = note.anchor_before(MultiBufferOffset(offset));
        anchor.to_display_point(&map).row()
    };
    let block_at = |row: DisplayRow| {
        let mut blocks = map.blocks_in_range(row..DisplayRow(row.0 + 1));
        map.is_block_line(row).then(|| blocks.next()).flatten()
    };
    let y = |row: u32| map.visual_y_for_row(f64::from(row));
    let (first, last) = (row_of(range.start), row_of(range.end));
    let start = match block_at(first) {
        Some((row, _)) => y(row.0),
        None => y(first.0) + f64::from(map.row_space(first).above),
    };
    let end = match block_at(last) {
        Some((row, block)) => {
            let opened = editor.opening(cx).filter(|(anchor, _)| {
                let at = anchor.to_display_point(&map).row();
                (row.0..row.0 + block.height()).contains(&at.0)
            });
            y(row.0 + block.height()) - opened.map_or(0., |(_, height)| f64::from(height))
        }
        None => y(last.0 + 1) - f64::from(map.row_space(last).below),
    };
    let scrolled = y_of_scroll(editor, &map, cx);
    let at = |y: f64| top + line_height * (y - scrolled) as f32;
    Some(at(start)..at(end))
}

fn y_of_scroll(editor: &Editor, map: &DisplaySnapshot, cx: &mut Context<Editor>) -> f64 {
    map.visual_y_for_row(editor.scroll_position(cx).y)
}

/// Scrolls by so much, in pixels, and not at all if it is as good as nothing.
fn scroll_by(
    editor: &mut Editor,
    distance: Pixels,
    line_height: Pixels,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    if distance.abs() < px(0.25) {
        return;
    }
    let map = editor.display_snapshot(cx);
    let y = y_of_scroll(editor, &map, cx) + f64::from(distance / line_height);
    let mut position = editor.scroll_position(cx);
    position.y = map.row_for_visual_y(y.max(0.));
    editor.set_scroll_position(position, window, cx);
}

/// What there is of both versions in one page of a note.
pub(super) struct Spread {
    versions: Entity<TwoVersions>,
    editor: WeakEntity<Editor>,
    both: RefCell<Option<Both>>,
    is_ticking: Cell<bool>,
    /// The other versions of all that is asked, so that they are typeset before they are wanted.
    theirs: RefCell<Vec<(usize, Rc<Version>)>>,
    formulas: RefCell<PieceFormulas>,
}

/// What [`Spread::draw`] gives to the page.
pub(super) struct DrawnSpread {
    /// The question that has its strokes from here.
    pub id: Option<usize>,
    pub element: AnyElement,
    /// Whether the margin says which is which.
    pub has_names: bool,
}

/// What was drawn last, in the window.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DrawnBoth {
    pub here: Range<Pixels>,
    pub other: Range<Pixels>,
    pub opened: Pixels,
    /// From the middle of the column.
    pub aside: Pixels,
    pub lit: f32,
    pub is_typeset: bool,
    pub names: Vec<String>,
}

#[cfg(test)]
thread_local! {
    pub(super) static BOTH: RefCell<Option<DrawnBoth>> = const { RefCell::new(None) };
}

impl Spread {
    pub(super) fn new(versions: Entity<TwoVersions>, editor: &Context<Editor>) -> Self {
        let editor = editor.weak_entity();
        Self {
            versions,
            formulas: RefCell::new(PieceFormulas::new(editor.clone())),
            editor,
            both: RefCell::default(),
            is_ticking: Cell::new(false),
            theirs: RefCell::default(),
        }
    }

    /// Whether both are on the page, so that the keys for a page turn them.
    pub(super) fn is_open(&self, cx: &App) -> bool {
        let both = self.both.borrow();
        both.as_ref()
            .is_some_and(|both| matches!(both.phase, Phase::Open))
            && !self
                .editor
                .upgrade()
                .is_some_and(|editor| self.is_lent(editor.read(cx), cx))
    }

    /// Whether somebody else has the room in the page for now, as the line of the whole window
    /// does. Both wait as they are until it is given back.
    pub(super) fn is_lent(&self, editor: &Editor, cx: &App) -> bool {
        let both = self.both.borrow();
        both.as_ref()
            .is_some_and(|both| is_another(editor.opening(cx), both.opening))
    }

    /// Goes where the questions, the look at one of them and the answers have gone.
    pub(super) fn follow(&self, editor: &mut Editor, cx: &mut Context<Editor>) {
        let is_set = is_live_preview_enabled(editor, cx);
        self.typeset(is_set, cx);
        self.go_on(is_set, editor, cx);
        self.show_formulas(cx);
    }

    fn go_on(&self, is_set: bool, editor: &mut Editor, cx: &mut Context<Editor>) {
        let now = cx.background_executor().now();
        let calm = cx.reduce_motion();
        let lasts = |time: Duration| if calm { Duration::ZERO } else { time };
        let page = cx.entity_id();
        let versions = self.versions.read(cx);
        let Some(text) = versions.text(cx) else {
            return;
        };
        let look = versions.look().filter(|(_, look)| look.editor == page);
        let look = look.and_then(|(open, look)| {
            Some((
                open.id,
                open.range.clone(),
                versions.here(open, cx)?,
                open.question.written,
                look,
            ))
        });
        let is_lent = self.is_lent(editor, cx);
        let mut slot = self.both.borrow_mut();
        if let Some((id, range, here, written, look)) = look {
            let lit = f32::from(look.which == Which::Elsewhere);
            let is_new = slot
                .as_ref()
                .is_none_or(|both| both.id != id || !matches!(both.phase, Phase::Open));
            if !is_new {
                if let Some(both) = slot.as_mut()
                    && both.lit.to != lit
                {
                    both.lit.go(lit, lasts(TURNS), now);
                    both.is_wanted = true;
                }
                return;
            }
            let theirs = self.theirs.borrow();
            let Some((_, theirs)) = theirs.iter().find(|(of, _)| *of == id) else {
                return;
            };
            let before = slot.take();
            let opening = before.as_ref().and_then(|both| both.opening);
            let is_held = before.is_some();
            let before = before.filter(|both| both.id == id);
            let mut open = before
                .as_ref()
                .map_or(Way::at_rest(0., now), |both| both.open);
            open.go(1., lasts(OPENS), now);
            keep_drawn_at_cursor(editor, cx);
            *slot = Some(Both {
                id,
                range,
                here: Version::new(&here, is_set),
                theirs: theirs.clone(),
                written,
                phase: Phase::Open,
                open,
                lit: Way::at_rest(lit, now),
                kept: Way::at_rest(0., now),
                measured: None,
                height: before.as_ref().map_or(px(0.), |both| both.height),
                other: None,
                aside: before.as_ref().map_or(px(0.), |both| both.aside),
                after: before.as_ref().map_or(px(0.), |both| both.after),
                is_in_book: false,
                stands_in: px(0.),
                opening,
                seen: None,
                y: None,
                moved: None,
                is_wanted: false,
                is_held,
                is_asked: true,
            });
            drop(slot);
            self.versions
                .update(cx, |versions, _| versions.page_opens(page));
            return;
        }

        let Some(both) = slot.as_mut() else {
            return;
        };
        let versions = self.versions.read(cx);
        let is_asked = versions.open().iter().any(|open| open.id == both.id);
        let answer = versions.answer_to(both.id);
        match both.phase {
            Phase::Open if answer == Some(Which::Elsewhere) => {
                // Nothing goes to its place in room that is somebody else's.
                if is_lent || !both.is_kept(&text, lasts(OPENS), now, editor, cx) {
                    both.phase = Phase::Leaves;
                    both.open = Way::at_rest(0., now);
                }
            }
            Phase::Open => {
                both.phase = Phase::Leaves;
                both.open.go(0., lasts(CLOSES), now);
                both.lit.go(0., lasts(CLOSES), now);
                both.is_asked = is_asked;
                both.go_home(lasts(CLOSES), now);
            }
            Phase::Leaves => {}
            // Undo was quicker.
            Phase::Kept { .. } if is_asked => {
                both.phase = Phase::Leaves;
                both.open = Way::at_rest(0., now);
            }
            Phase::Kept { .. } => {}
        }
    }

    fn typeset(&self, is_set: bool, cx: &mut App) {
        let asked = self.versions.read(cx).open().iter();
        let asked = asked
            .map(|open| (open.id, open.question.theirs.clone()))
            .collect::<Vec<_>>();
        let mut theirs = self.theirs.borrow_mut();
        let is_known = theirs.len() == asked.len()
            && theirs.iter().zip(&asked).all(|((id, version), asked)| {
                (id, version.text.as_ref(), version.is_as_set(is_set))
                    == (&asked.0, asked.1.trim_end(), true)
            });
        if is_known {
            return;
        }
        *theirs = asked
            .into_iter()
            .map(|(id, theirs)| (id, Rc::new(Version::new(&theirs, is_set))))
            .collect();
    }

    fn show_formulas(&self, cx: &mut App) {
        let (theirs, both) = (self.theirs.borrow(), self.both.borrow());
        let versions = theirs.iter().map(|(_, version)| &**version);
        let shown = both.iter().flat_map(|both| [&both.here, &*both.theirs]);
        let pieces = versions.chain(shown);
        let pieces = pieces.filter_map(|version| version.set.as_ref());
        self.formulas.borrow_mut().show(pieces, cx);
    }

    /// Everything is as if nobody had looked.
    pub(super) fn put_away_later(self: &Rc<Self>, cx: &mut App) {
        if self.both.borrow().is_none() {
            return;
        }
        let this = self.clone();
        cx.defer(move |cx| this.end(cx));
    }

    fn end(&self, cx: &mut App) {
        // Not while the room is lent: it comes back, and this is asked for again.
        if let Some(editor) = self.editor.upgrade()
            && self.is_lent(editor.read(cx), cx)
        {
            return;
        }
        let Some(both) = self.both.take() else {
            return;
        };
        self.editor
            .update(cx, |editor, cx| {
                if editor.opening(cx) == both.opening {
                    editor.set_opening(None, cx);
                }
                cx.notify();
            })
            // The note was closed.
            .ok();
        self.versions.update(cx, |versions, cx| {
            versions.page_closed(self.editor.entity_id(), cx)
        });
    }

    /// Turns the page, but not so far that nothing of the two is in sight.
    pub(super) fn turn_page(&self, is_down: bool, cx: &mut App) {
        let now = cx.background_executor().now();
        let calm = cx.reduce_motion();
        if let Some(both) = self.both.borrow_mut().as_mut()
            && let Some(seen) = both.seen
        {
            let far = seen.page.size.height * PAGE;
            let mut y = Way::at_rest(seen.top.into(), now);
            let whole = seen.height + Both::gap(seen.line_height) + both.height;
            let edge = seen.line_height * 3.;
            let to = match is_down {
                true => (seen.top - far)
                    .max(seen.page.top() + edge - whole)
                    .min(seen.top),
                false => (seen.top + far)
                    .min(seen.page.bottom() - edge)
                    .max(seen.top),
            };
            let lasts = if calm { Duration::ZERO } else { OPENS };
            y.go(to.into(), lasts, now);
            both.y = Some(y);
        }
        self.editor.update(cx, |_, cx| cx.notify()).ok();
    }

    fn tick_soon(self: &Rc<Self>, window: &Window) {
        if self.is_ticking.replace(true) {
            return;
        }
        let this = Rc::downgrade(self);
        window.on_next_frame(move |window, cx| {
            if let Some(this) = this.upgrade() {
                this.is_ticking.set(false);
                this.tick(window, cx);
            }
        });
    }

    /// Opens or closes the page a little more, and takes it along.
    fn tick(&self, window: &mut Window, cx: &mut App) {
        let now = cx.background_executor().now();
        let Some(text) = self.versions.read(cx).text(cx) else {
            return;
        };
        if let Some(editor) = self.editor.upgrade()
            && self.is_lent(editor.read(cx), cx)
        {
            return;
        }
        let mut slot = self.both.borrow_mut();
        let Some(both) = slot.as_mut() else {
            return;
        };
        let is_over = both.is_over(now);
        let range = offsets(&both.range, &text);
        let done = self.editor.update(cx, |editor, cx| {
            // It has not been drawn yet.
            let Some(seen) = both.seen else {
                return Some(());
            };
            // The room is gone, and the next drawing closes the look.
            if editor.opening(cx) != both.opening {
                return Some(());
            }
            let line_height = seen.line_height;
            let place = place_of(editor, range.clone(), line_height, cx)?;
            let room = both.room(place.end - place.start, line_height, now);
            if !is_over {
                both.set_opening(range.end, room, line_height, editor, cx);
            } else {
                both.opening = None;
                editor.set_opening(None, cx);
            }
            if let Some(y) = both.y {
                let place = place_of(editor, range, line_height, cx)?;
                scroll_by(editor, place.start - px(y.at(now)), line_height, window, cx);
                if !both.moves(now) {
                    both.y = None;
                }
            }
            cx.notify();
            Some(())
        });
        drop(slot);
        let is_lost = !matches!(done, Ok(Some(())));
        if is_over || is_lost {
            self.end(cx);
        }
    }

    /// How far above `y`, a height in the window, the line of the other version begins that `y`
    /// cuts, if any. `None` where the other version is not.
    pub(super) fn line_cut_at(&self, y: Pixels) -> Option<Option<Pixels>> {
        let both = self.both.borrow();
        let both = both.as_ref()?;
        let other = both
            .other
            .as_ref()
            .filter(|other| other.room.contains(&y))?;
        let into = y - other.top;
        if into <= px(1.) || into >= both.height - px(1.) {
            return Some(None);
        }
        let rows = both.height / other.line_height;
        let is_text =
            both.theirs.latex.is_none() && (rows - rows.round()).abs() * other.line_height < px(1.);
        let above = if is_text {
            other.line_height * (into / other.line_height).fract()
        } else {
            into
        };
        let is_cut = above > px(1.) && other.line_height - above > px(1.);
        let is_left_out = if is_text {
            is_cut
        } else {
            rows <= MOST_ROWS_LEFT_OUT
        };
        Some(is_left_out.then_some(above))
    }

    pub(super) fn draw(
        self: &Rc<Self>,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<DrawnSpread> {
        let now = cx.background_executor().now();
        let versions = self.versions.read(cx);
        let text = versions.text(cx)?;
        let mut slot = self.both.borrow_mut();
        let both = slot.as_mut()?;
        let current = editor.update(cx, |editor, cx| editor.opening(cx));
        if is_another(current, both.opening) {
            // The line of the whole window opens the page too, and there is room for one of them.
            return None;
        }
        if current != both.opening {
            // No opening at all: the room is gone.
            drop(slot);
            let this = self.clone();
            cx.defer(move |cx| {
                this.versions.update(cx, TwoVersions::close_look);
                this.end(cx);
            });
            return None;
        }

        let line_height = page.line_height;
        let gap = Both::gap(line_height);
        let column = text_column(page, editor, window, cx);
        let range = offsets(&both.range, &text);
        let covered = editor.update(cx, |editor, cx| covered_from(editor, cx));
        if covered.is_some_and(|from| range.end.to_point(&text) > from) {
            drop(slot);
            self.put_away_later(cx);
            return None;
        }
        let place = editor.update(cx, |editor, cx| {
            place_of(editor, range.clone(), line_height, cx)
        })?;
        let origin = page.text_bounds.origin;
        both.look_for_book(&range, origin.x + column.left, column.width, editor, cx);
        // Where the lines of the paragraph begin and end.
        let mut lane = column;
        lane.left += both.stands_in;
        lane.width -= both.stands_in;
        let set_height = both.measure(lane, window, cx);
        let (top, height) = (place.start, place.end - place.start);
        let is_kept = matches!(both.phase, Phase::Kept { .. });
        let version = if is_kept { &*both.theirs } else { &both.here };
        let formula = version
            .latex
            .as_ref()
            .and_then(|_| formula_in(&range, editor, cx));
        let lines = Bounds::new(point(origin.x + lane.left, top), size(lane.width, height));
        let at = match &formula {
            Some(formula) if both.is_in_book => formula.picture,
            _ => lines,
        };
        if !is_kept {
            both.after = match both.here.latex {
                _ if both.is_in_book => gap,
                Some(_) => ((height - set_height) / 2.).clamp(px(0.), line_height * 1.5),
                None => px(0.),
            };
        }
        both.seen = Some(Seen {
            top,
            height,
            set_height,
            at,
            page: page.text_bounds,
            line_height,
        });
        both.lead(gap, cx.reduce_motion(), now);
        if let Some(formula) = formula.as_ref().filter(|_| !is_kept) {
            both.stand_under(formula, origin.x + column.left, column, cx);
        }

        let opened = both.opening.map_or(px(0.), |(_, rows)| line_height * rows);
        let wanted = both.room(height, line_height, now);
        let is_going = both.moves(now) || both.y.is_some() || both.is_over(now);
        if is_going || (wanted - opened).abs() > px(0.25) {
            self.tick_soon(window);
        }

        let colors = cx.theme().colors();
        let (ink, ground) = (colors.editor_foreground, colors.editor_background);
        let muted = colors.text_muted;
        let (lit, kept) = (both.lit.at(now), both.kept.at(now));
        let is_reason = both.stands_in > px(0.);
        let (of_text, least) = match is_reason {
            true => (muted, QUIET_REASON),
            false => (ink, QUIET),
        };
        let quiet = |lit: f32| least + (1. - least) * lit;
        let bleed = px(6.).min(page.margin);

        // What goes is gone when the other one is half way.
        let fades = (1. - kept * 2.).max(0.);

        let mut area = div().size_full().relative();
        let other_top;
        both.other = None;
        // In the colour of the page.
        let over = |bounds: Bounds<Pixels>, strength: f32| {
            let quad = fill(bounds, ground.opacity(strength));
            let paint = canvas(|_, _, _| {}, move |_, _, window, _| window.paint_quad(quad));
            paint.absolute().size_full()
        };
        let around = at.dilate(match both.is_in_book && formula.is_some() {
            true => px(2.),
            false => px(0.),
        });
        let around = Bounds::from_corners(
            point(around.left() - bleed, around.top()),
            point(around.right() + bleed, around.bottom()),
        );
        if let Phase::Kept { way, was, .. } = both.phase {
            // The page has the new version there already, and shows it when the way is over.
            let picture = formula.as_ref().map(|formula| formula.picture);
            let goes_to = picture.map_or(
                point(px(0.), top + (height - both.height).max(px(0.)) / 2.),
                |picture| {
                    let middle = origin.x + column.left + column.width / 2.;
                    point(
                        picture.center().x - middle,
                        picture.center().y - both.height / 2.,
                    )
                },
            );
            other_top = top + way + (goes_to.y - top - way) * kept;
            let aside = both.aside + (goes_to.x - both.aside) * kept;
            let first = around.top().min(top);
            let mut lane_was = lane;
            lane_was.width = was.size.width;
            let place = div()
                .absolute()
                .left(column.left - bleed)
                .top(first - origin.y)
                .w(column.width + bleed * 2.)
                .h(place.end + opened - first)
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left(bleed + was.left() - origin.x - column.left)
                        .top(top + was.top() - first)
                        .opacity(least * fades)
                        .child(both.here.element(lane_was, of_text, window, cx)),
                )
                .child(
                    div()
                        .absolute()
                        .left(bleed + both.stands_in + aside)
                        .top(other_top - first)
                        .child(both.theirs.element(lane, of_text, window, cx)),
                );
            area = area.child(over(around, 1.)).child(place);
        } else {
            other_top = place.end + gap;
            both.other = Some(OtherDrawn {
                room: place.end..place.end + opened,
                top: other_top,
                line_height: column.line_height(cx),
            });
            // A veil is what makes the text under it quiet.
            let veil = 1. - quiet(1. - lit);
            let other = both.theirs.element(lane, of_text, window, cx);
            let other = div()
                .id("suzuri-other-version")
                .debug_selector(|| "suzuri-other-version".into())
                .absolute()
                .left(column.left - bleed)
                .top(place.end - origin.y)
                .w(column.width + bleed * 2.)
                .h(opened)
                .overflow_hidden()
                .block_mouse_except_scroll()
                .child(
                    div()
                        .absolute()
                        .left(bleed + both.stands_in + both.aside)
                        .top(gap)
                        .opacity(both.open.at(now) * quiet(lit))
                        .child(other),
                );
            area = area
                .children((veil > 0.).then(|| over(around, veil)))
                .child(other);
        }

        // Beside each of them its stroke, which the two strokes beside the paragraph come apart to,
        // and in the margin whose it is.
        let there = if is_kept {
            1. - kept
        } else {
            both.open.at(now)
        };
        let was = match both.phase {
            Phase::Kept { was, .. } => Some(was + point(px(0.), top)),
            _ => bounds_on_page(range.clone(), editor, cx),
        };
        let here_bounds = was.unwrap_or(Bounds::from_corners(
            point(origin.x + column.left, top),
            point(origin.x + column.left + column.width, top + height),
        ));
        let other_bounds = Bounds::new(
            point(origin.x + column.left, other_top),
            size(column.width, both.height),
        );
        let ends = |bounds: &Bounds<Pixels>| {
            let inset = inset(bounds);
            (bounds.top() + inset, bounds.bottom() - inset)
        };
        let (here_ends, other_ends) = (ends(&here_bounds), ends(&other_bounds));
        let mix = |from: Pixels, to: Pixels| from + (to - from) * there;
        let x = stroke_x(page);
        let mut strokes = Vec::new();
        let mut stroke = |left: Pixels, (top, bottom): (Pixels, Pixels), color: Hsla| {
            let clip = page.text_bounds;
            let (top, bottom) = (top.max(clip.top()), bottom.min(clip.bottom()));
            if top < bottom {
                let corners = (point(left, top), point(left + WIDTH, bottom));
                strokes.push(fill(Bounds::from_corners(corners.0, corners.1), color));
            }
        };
        let apart = super::double_strokes::APART;
        if is_kept {
            stroke(x, here_ends, ink.opacity(QUIET * fades));
            stroke(x, other_ends, ink.opacity(there));
        } else {
            let whole = if both.is_asked { 1. } else { there };
            let beside = |lit: f32| ink.opacity(whole * (1. - (1. - QUIET) * (1. - lit) * there));
            stroke(x, here_ends, beside(1. - lit));
            let second = (
                mix(here_ends.0, other_ends.0),
                mix(here_ends.1, other_ends.1),
            );
            stroke(mix(x - apart, x), second, beside(lit));
        }

        let names = [
            ("here".to_string(), &here_bounds, &both.here, 1. - lit),
            (whose(both.written), &other_bounds, &*both.theirs, lit),
        ];
        let space = page.margin - TO_WORDS - TO_EDGE;
        let mut labels = Vec::new();
        for (words, bounds, version, lit) in names {
            let there = if is_kept { fades } else { there };
            let color = mixed(muted, ink, lit * 0.7).opacity(there);
            let Some((lines, words_height)) = shape_words(&words, space, editor, color, window, cx)
            else {
                labels.clear();
                break;
            };
            let all = words_height * lines.len() as f32;
            let ideal = if version.latex.is_some() {
                bounds.center().y - all / 2.
            } else {
                first_line(&range, bounds, &here_bounds, page, editor, cx)
                    - lines.first().map_or(px(0.), |line| {
                        (words_height - line.ascent - line.descent) / 2. + line.ascent
                    })
            };
            // Beside a version that is taller than the page they stay in sight.
            let least = page.text_bounds.top() + px(4.);
            labels.push(Label {
                lines,
                line_height: words_height,
                right: origin.x + page.margin - TO_WORDS,
                top: ideal.max(least).min((bounds.bottom() - all).max(ideal)),
            });
        }
        let has_names = labels.len() == 2;

        #[cfg(test)]
        BOTH.set(Some(DrawnBoth {
            here: top..place.end,
            other: other_top..other_top + both.height,
            opened,
            aside: both.aside,
            lit,
            is_typeset: [&both.here, &*both.theirs]
                .iter()
                .all(|version| version.set.as_ref().is_some_and(|set| set.is_typeset(cx))),
            names: labels
                .iter()
                .map(|label| {
                    let words = label.lines.iter().map(|line| line.text.trim_end());
                    words.collect::<Vec<_>>().join(" ")
                })
                .collect(),
        }));

        let margin = canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                for stroke in strokes {
                    window.paint_quad(stroke);
                }
                for label in labels {
                    let mut top = label.top;
                    for line in label.lines {
                        let origin = point(label.right - line.width(), top);
                        line.paint(origin, label.line_height, TextAlign::Left, None, window, cx)
                            .log_err();
                        top += label.line_height;
                    }
                }
            },
        );
        Some(DrawnSpread {
            id: (!is_kept).then_some(both.id),
            element: area.child(margin.absolute().size_full()).into_any_element(),
            has_names,
        })
    }
}

impl Version {
    fn is_as_set(&self, is_set: bool) -> bool {
        self.set.is_some() == (is_set && !needs_the_page(&self.text))
    }
}

impl Both {
    /// Has the page go to where both are in sight, or the one that is lit now.
    fn lead(&mut self, gap: Pixels, is_calm: bool, now: Instant) {
        let Some(seen) = self.seen.filter(|_| matches!(self.phase, Phase::Open)) else {
            return;
        };
        let (page, line_height) = (seen.page, seen.line_height);
        let other = seen.top + seen.height + gap;
        let is_first = self.moved.is_none();
        let by = if is_first {
            // As much of both as there is room for. Whoever is in the middle of a long one stays.
            up_by(seen.top, other + self.height, page, line_height).max(px(0.))
        } else if std::mem::take(&mut self.is_wanted) {
            match self.lit.to == 1. {
                true => up_by(other, other + self.height, page, line_height),
                false => up_by(seen.top, seen.top + seen.height, page, line_height),
            }
        } else {
            return;
        };
        let by = if by.abs() < px(1.) { px(0.) } else { by };
        let to = seen.top - by;
        if is_first || by != px(0.) {
            let lasts = if is_calm { Duration::ZERO } else { OPENS };
            let mut y = Way::at_rest(seen.top.into(), now);
            y.go(to.into(), lasts, now);
            if self.is_held || by != px(0.) {
                self.y = Some(y);
            }
            let before = self.moved.map_or(seen.top, |(before, _)| before);
            self.moved = Some((before, to));
        }
    }

    /// Puts the first equals signs of two formulas under each other, if both have one and there is
    /// room for that. Else both stand in the middle, or in a book at the left.
    fn stand_under(&mut self, here: &FormulaOnPage, left: Pixels, column: TextColumn, cx: &App) {
        let other = self.theirs.latex.as_ref();
        let Some(other) = other.and_then(|latex| cached_display_formula(latex, cx)) else {
            return;
        };
        let width = (column.formula_em(cx) * other.width_em).min(column.width);
        let middle = left + (column.width - width) / 2.;
        let here_equals = match self.here.latex.as_ref() == Some(&here.source) {
            true => self.here.equals,
            false => first_equals(&here.source),
        };
        let under = here_equals
            .zip(self.theirs.equals)
            .map(|(here_equals, equals)| {
                let em = here.picture.size.width / here.width_em.max(0.01);
                here.picture.left() + em * here_equals - width / other.width_em.max(0.01) * equals
            });
        let last = left + column.width - width;
        let stands = match self.is_in_book {
            true => under.unwrap_or(here.picture.left()).min(last).max(left),
            false => under
                .filter(|under| (left..=last).contains(under))
                .unwrap_or(middle),
        };
        self.aside = stands - middle;
    }

    /// Resolves to the height of the version from here.
    fn measure(&mut self, lane: TextColumn, window: &mut Window, cx: &mut App) -> Pixels {
        let text_size = lane.text_size(cx);
        if let Some((width, size, height)) = self.measured
            && (width, size) == (lane.width, text_size)
        {
            return height;
        }
        self.height = self.theirs.height(lane, window, cx);
        let height = self.here.height(lane, window, cx);
        let is_done = [&self.here, &*self.theirs].iter().all(|version| {
            let mut set = version.set.iter();
            set.all(|set| set.is_typeset(cx))
        });
        self.measured = is_done.then_some((lane.width, text_size, height));
        height
    }

    /// Whether the paragraph is a step of a derivation that is set like a book, once it is in sight.
    fn look_for_book(
        &mut self,
        range: &Range<usize>,
        left: Pixels,
        width: Pixels,
        editor: &Entity<Editor>,
        cx: &App,
    ) {
        if self.is_in_book || !matches!(self.phase, Phase::Open) {
            return;
        }
        let range = anchors_of(range, editor, cx);
        let is_formula = self.here.latex.is_some();
        let line = Thing {
            range: range.clone(),
            kind: match is_formula {
                true => ThingKind::Formula,
                false => ThingKind::Text,
            },
        };
        self.is_in_book = book_step(editor, &line, cx).is_some();
        if self.is_in_book && !is_formula {
            let first = text_on_page(editor, &range, cx).into_iter().next();
            let stands_in = first.map(|first| first.words.bounds.left() - left);
            // In a narrow window a reason stands above its formula, as wide as any text.
            let stands_in = stands_in.filter(|stands_in| *stands_in > width * 0.2);
            self.stands_in = stands_in.unwrap_or_default();
        }
    }

    /// The text of the note is the other version now. Whether it still is.
    fn is_kept(
        &mut self,
        text: &BufferSnapshot,
        lasts: Duration,
        now: Instant,
        editor: &mut Editor,
        cx: &mut Context<Editor>,
    ) -> bool {
        let end = self.range.end.to_offset(text);
        let kept = self.theirs.text.as_ref();
        let whole = text.text();
        // The end of the old paragraph is that of the new one, with the blanks after it.
        let written = whole.get(..end).unwrap_or_default().trim_end();
        let (Some(seen), Some(start)) = (self.seen, written.len().checked_sub(kept.len())) else {
            return false;
        };
        if !written.ends_with(kept) {
            return false;
        }
        self.range = text.anchor_after(start)..text.anchor_before(written.len());
        let way = seen.height + Self::gap(seen.line_height);
        // The room that the page has round a formula, it has round this one too.
        let becomes = self.height + (seen.height - seen.set_height).max(px(0.));
        let whole = way + self.height + self.after;
        let was = Bounds::new(
            point(
                seen.at.left(),
                seen.at.center().y - seen.set_height / 2. - seen.top,
            ),
            size(seen.at.size.width, seen.set_height),
        );
        self.phase = Phase::Kept { whole, way, was };
        self.kept.go(1., lasts, now);
        self.go_home(lasts, now);
        let end = written.len();
        let room = self.room(becomes, seen.line_height, now);
        self.set_opening(end, room, seen.line_height, editor, cx);
        true
    }

    fn set_opening(
        &mut self,
        end: usize,
        room: Pixels,
        line_height: Pixels,
        editor: &mut Editor,
        cx: &mut Context<Editor>,
    ) {
        let note = editor.buffer().read(cx).snapshot(cx);
        let end = MultiBufferOffset(end.min(note.len().0));
        let rows = room / line_height;
        self.opening = (rows > 0.).then(|| (note.anchor_before(end), rows));
        editor.set_opening(self.opening, cx);
    }
}

pub(super) fn whose(written: Option<SystemTime>) -> String {
    let Some(written) = written else {
        return "from elsewhere".into();
    };
    let now = chrono::DateTime::<chrono::Local>::from(SystemTime::now());
    format!("from elsewhere, {}", super::ago::ago(written.into(), now))
}

fn mixed(from: Hsla, to: Hsla, share: f32) -> Hsla {
    let (from, to) = (gpui::Rgba::from(from), gpui::Rgba::from(to));
    let mix = |from: f32, to: f32| from + (to - from) * share;
    gpui::Rgba {
        r: mix(from.r, to.r),
        g: mix(from.g, to.g),
        b: mix(from.b, to.b),
        a: mix(from.a, to.a),
    }
    .into()
}

fn anchors_of(range: &Range<usize>, editor: &Entity<Editor>, cx: &App) -> Range<editor::Anchor> {
    let note = editor.read(cx).buffer().read(cx).snapshot(cx);
    note.anchor_after(MultiBufferOffset(range.start))
        ..note.anchor_before(MultiBufferOffset(range.end))
}

/// The formula that the paragraph is.
fn formula_in(range: &Range<usize>, editor: &Entity<Editor>, cx: &App) -> Option<FormulaOnPage> {
    let note = editor.read(cx).buffer().read(cx).snapshot(cx);
    let mut formulas = formulas_on_page(editor, cx).into_iter();
    formulas.find(|formula| range.contains(&formula.range.start.to_offset(&note).0))
}

/// The baseline of the first line of a version. The other one has it as far below its top as the
/// one in the page.
fn first_line(
    range: &Range<usize>,
    bounds: &Bounds<Pixels>,
    here: &Bounds<Pixels>,
    page: &TextOverlayContext,
    editor: &Entity<Editor>,
    cx: &App,
) -> Pixels {
    let anchors = anchors_of(range, editor, cx);
    let first = text_on_page(editor, &anchors, cx).into_iter().next();
    let first = first.map(|first| first.words.baseline - here.top());
    let first = first.filter(|first| *first < page.line_height * 1.5);
    bounds.top() + first.unwrap_or(page.line_height * 0.7)
}
