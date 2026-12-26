//! What one part of a note hands to the next. When the reader goes on with Space and the next part
//! begins, the last result it will use waits beside the text, small. When its line is reached it
//! goes down to it, and the words that point to it are lit for a moment. At most one thing waits,
//! Escape sends it away for this part, and nothing of the note moves. Beside a page without a
//! margin nothing waits: it would lie on text that is still to be read.
//!
//! Space held means the place where it was found: the page shows that until the key is let go.

use gpui::prelude::FluentBuilder as _;
use markdown_live_preview::{is_page_on_its_way, reading::show_text, text_on_page};
use multi_buffer::MultiBufferOffset;

use super::{
    leans::{
        Card, CardLook, Lit, Where, anchors, bounds_of_rows, in_sight, is_within, leans_at, row_of,
        rows_of_text, widest_in_sight,
    },
    *,
};
use crate::{Place, moves::cubic_in_out, paint::PAGE_DIM};

/// How long the page is left alone after a turn before anything comes, so that nothing flickers
/// past while somebody leafs through.
const SETTLED: Duration = Duration::from_millis(220);
/// How often a page that is still on its way then is looked at again.
const MOVING: Duration = Duration::from_millis(30);

/// Times in milliseconds.
const COME: Range<f32> = 0.0..380.;
/// It comes lit, and is ink after that.
const INK: Range<f32> = 800.0..1200.;
const GO_DOWN: Range<f32> = 90.0..580.;
const LIGHT: Range<f32> = 0.0..200.;
const LIGHT_GOES: Range<f32> = 1300.0..1700.;
const AWAY: Duration = Duration::from_millis(180);

/// From the top of the page to what waits there.
const TOP: Pixels = px(40.);
/// A part has begun when its heading is this far up the page.
const BEGUN: f32 = 0.68;

/// The page is blank while it is taken to another place, and comes back after that.
const TAKEN: Duration = Duration::from_millis(60);
const SHOWS: f32 = 220.;

/// What is carried through a note.
#[derive(Default)]
pub(super) struct Carrying {
    thing: Option<Carried>,
    visit: Option<Visit>,
    /// Where the parts begin for which Escape was pressed.
    sent_away: HashSet<usize>,
    /// Until the page has settled after a turn.
    settling: Option<Task<()>>,
}

struct Carried {
    /// In [`Study::leans`].
    lean: usize,
    card: Card,
    /// When it was drawn first.
    came: Option<Instant>,
    /// Where that was: it stays there, whatever is covered above it later.
    top: Option<Pixels>,
    landed: Option<Landed>,
    /// Since Escape was pressed.
    leaves: Option<(Instant, Task<()>)>,
    /// How large it is, for the width and the sizes of its formulas.
    fits: Option<(FitsFor, Option<Fit>)>,
    /// Where it was drawn last.
    drawn_at: Option<Bounds<Pixels>>,
}

struct Landed {
    at: Instant,
    /// Where it waited.
    from: Option<Pixels>,
}

type FitsFor = (Pixels, Pixels, Pixels, FormulaSizes);

/// Of the size it has at best, its height, and that of its first line.
type Fit = (f32, Pixels, Pixels);

/// The place where a result was found, shown while Space is held.
struct Visit {
    lean: usize,
    /// `None` until the key has been down long enough.
    opened: Option<Instant>,
    way_back: Option<WayBack>,
    /// Since the key was let go.
    ends: Option<Instant>,
    /// Tab was pressed: the other things of the line come after it.
    goes_on: bool,
    _ending: Option<Task<()>>,
}

impl Carrying {
    pub(super) fn is_empty(&self) -> bool {
        self.thing.is_none() && self.visit.is_none()
    }

    /// Where what is carried stands.
    pub(super) fn drawn_at(&self) -> Option<Bounds<Pixels>> {
        self.thing.as_ref()?.drawn_at
    }

    pub(super) fn is_visiting(&self) -> bool {
        self.visit.is_some()
    }

    /// Whether the page is, or was until just now, where the thing was found.
    pub(super) fn is_away(&self) -> bool {
        self.visit
            .as_ref()
            .is_some_and(|visit| visit.opened.is_some())
    }

    /// The place of a visit is a look over the page; the card only takes what is on it.
    pub(super) fn takes_click(&self, position: Point<Pixels>) -> bool {
        self.is_away()
            || self
                .thing
                .as_ref()
                .and_then(|thing| thing.drawn_at)
                .is_some_and(|card| card.contains(&position))
    }

    pub(super) fn texts(&self) -> impl Iterator<Item = &FormulaText> {
        self.thing.iter().flat_map(|thing| thing.card.texts())
    }

    pub(super) fn formulas(&self) -> Vec<SharedString> {
        let thing = self.thing.as_ref();
        thing.map_or_else(Vec::new, |thing| thing.card.formula())
    }
}

/// Where the rows of the page are in the note, from the start of the first one to the end of the
/// last one.
fn drawn_range(editor: &Entity<Editor>, cx: &App) -> Option<Range<usize>> {
    let drawn = editor.read(cx).drawn_text()?;
    let (rows, map) = (drawn.visible_rows(), drawn.snapshot());
    // Of what is drawn as one thing, all belongs to it.
    let at = |row, bias| {
        let point = editor::DisplayPoint::new(row, 0);
        map.clip_point(point, bias).to_offset(map, bias).0
    };
    let end = map.buffer_snapshot().len().0;
    let last = if rows.end > map.max_point().row() {
        end
    } else {
        at(rows.end, editor::Bias::Right)
    };
    Some(at(rows.start, editor::Bias::Left)..last)
}

/// Whether a line that is not in sight stands above the page. A callout is drawn as one thing, and
/// when it is taller than the page only what follows the line in it can tell.
fn has_been_read(line: &Range<usize>, editor: &Entity<Editor>, cx: &App) -> bool {
    let Some(drawn) = drawn_range(editor, cx) else {
        return false;
    };
    if line.start < drawn.start {
        return true;
    }
    if line.start >= drawn.end {
        return false;
    }
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let after = MultiBufferOffset(line.end)..MultiBufferOffset(drawn.end.max(line.end));
    let after = snapshot.text_for_range(after).collect::<String>();
    let mut start = line.end;
    after.split_inclusive('\n').any(|row| {
        let words = row.trim_start_matches(['>', ' ', '\t']);
        let range = start + row.len() - words.len()..start + row.trim_end().len();
        start += row.len();
        !range.is_empty() && !rows_of_text(editor, &range, cx).is_empty()
    })
}

/// What of a place is drawn.
fn bounds_of(
    place: &Place,
    study: &Study,
    layout: &Page,
    editor: &Entity<Editor>,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    match place {
        Place::Row(at) => Some(layout.rows.get(at)?.bounds),
        Place::Formula(_) => {
            let row = layout.rows.get(&row_of(place, layout)?)?;
            Some(layout.formulas.get(row.formula)?.picture)
        }
        Place::Text(_) | Place::Words(_) => {
            bounds_of_rows(&rows_of_text(editor, &place.range(&study.formulas), cx))
        }
    }
}

/// The words of its line that point to a thing, or else its first row, as far as they are drawn.
fn pointing_to(
    lean: usize,
    study: &Study,
    layout: &Page,
    editor: &Entity<Editor>,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let lean = study.leans.get(lean)?;
    match (&lean.line, lean.cited.first()) {
        (Place::Text(_), Some(cited)) => {
            Some(rows_of_text(editor, cited, cx).first()?.words.bounds)
        }
        (Place::Text(line), None) => {
            let first = line.start..line.start + 1;
            Some(rows_of_text(editor, &first, cx).first()?.words.bounds)
        }
        (line, _) => bounds_of(line, study, layout, editor, cx),
    }
}

/// The last result from an earlier part that the first line to come in this one uses.
fn next_carried(
    study: &Study,
    sent_away: &HashSet<usize>,
    editor: &Entity<Editor>,
    cx: &App,
) -> Option<usize> {
    let handed = study.leans.iter().enumerate();
    let mut handed = handed
        .filter_map(|(index, lean)| Some((index, lean, lean.handed?)))
        .filter(|(_, _, part)| !sent_away.contains(part))
        .peekable();
    handed.peek()?;
    let drawn = drawn_range(editor, cx)?;
    let layout = Page::new(study, editor, cx);
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    let has_begun = |part: usize| {
        if part < drawn.start {
            return true;
        }
        let heading = part..part + 1;
        text_on_page(editor, &anchors(&snapshot, &heading), cx)
            .first()
            .is_some_and(|row| {
                let up_to = layout.seen.top() + layout.seen.size.height * BEGUN;
                row.words.bounds.top() <= up_to
            })
    };
    let mut line: Option<&Place> = None;
    let mut last: Option<(usize, usize)> = None;
    for (index, lean, part) in handed {
        if line.is_some_and(|line| *line != lean.line) {
            break;
        }
        let is_reached = pointing_to(index, study, &layout, editor, cx)
            .is_some_and(|pointing| is_within(pointing, layout.seen));
        if !is_reached
            && (!has_begun(part) || has_been_read(&lean.line.range(&study.formulas), editor, cx))
        {
            continue;
        }
        // It is no use beside the text while it can be read in its place.
        let from = lean.from.range(&study.formulas);
        if bounds_of(&lean.from, study, &layout, editor, cx)
            .is_some_and(|bounds| bounds.intersects(&layout.seen))
        {
            continue;
        }
        line = Some(&lean.line);
        if last.is_none_or(|(_, start)| from.start > start) {
            last = Some((index, from.start));
        }
    }
    last.map(|(index, _)| index)
}

impl NoteStudy {
    /// Space has turned the page, or is about to.
    pub(super) fn has_read_on(&mut self, cx: &mut Context<Self>) {
        let is_handed = |study: &Rc<Study>| study.leans.iter().any(|lean| lean.handed.is_some());
        if !self.study.as_ref().is_some_and(is_handed) {
            return;
        }
        self.carrying.settling = Some(cx.spawn(async move |note, cx| {
            let mut pause = SETTLED;
            loop {
                cx.background_executor().timer(pause).await;
                pause = MOVING;
                let is_moving = note.update(cx, |note, cx| {
                    let editor = note.editor.upgrade();
                    let is_moving =
                        editor.is_some_and(|editor| is_page_on_its_way(editor.read(cx)));
                    if !is_moving {
                        note.carry_on(cx);
                    }
                    is_moving
                });
                if !is_moving.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    fn carry_on(&mut self, cx: &mut Context<Self>) {
        let (Some(study), Some(editor)) = (self.study.clone(), self.editor.upgrade()) else {
            return;
        };
        if !self.is_reading
            || self.look.is_some()
            || self.carrying.visit.is_some()
            || self.is_kept_from_view(cx)
        {
            return;
        }
        // What is by its line stays there as long as that can be read.
        if self.carrying.thing.as_ref().is_some_and(|thing| {
            thing.landed.is_some() && thing.leaves.is_none() && thing.drawn_at.is_some()
        }) {
            return;
        }
        let next = next_carried(&study, &self.carrying.sent_away, &editor, cx);
        let waiting = self.carrying.thing.as_ref().map(|thing| thing.lean);
        if next == waiting {
            return;
        }
        self.carrying.thing = next.and_then(|lean| {
            Some(Carried {
                lean,
                card: Card::new(study.leans.get(lean)?),
                came: None,
                top: None,
                landed: None,
                leaves: None,
                fits: None,
                drawn_at: None,
            })
        });
        self.keep_layer(cx);
        self.redraw(cx);
    }

    /// Nothing is carried any more, and what was sent away may come again.
    pub(super) fn carry_nothing(&mut self, cx: &mut Context<Self>) {
        let was_empty = self.carrying.is_empty();
        self.carrying = Carrying::default();
        if !was_empty {
            self.keep_layer(cx);
        }
    }

    /// Takes what is carried off the page at once, and a visit to its place with it.
    pub(super) fn put_down_carried(&mut self, cx: &mut Context<Self>) {
        if matches!(self.key, Key::Waiting { .. } | Key::Looking) {
            self.key = Key::Spent;
        }
        self.carrying.thing = None;
        self.carrying.visit = None;
        self.carrying.settling = None;
        self.keep_layer(cx);
    }

    /// Escape: what is carried goes, and nothing comes in its place in this part.
    pub(super) fn send_away(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(study) = self.study.clone() else {
            return false;
        };
        let Some(thing) = &mut self.carrying.thing else {
            return false;
        };
        if thing.drawn_at.is_none() || thing.leaves.is_some() {
            return false;
        }
        let part = study.leans.get(thing.lean).and_then(|lean| lean.handed);
        self.carrying.sent_away.extend(part);
        let gone = cx.spawn(async move |note, cx| {
            cx.background_executor().timer(AWAY).await;
            note.update(cx, |note, cx| {
                note.carrying.thing = None;
                note.keep_layer(cx);
                note.redraw(cx);
            })
            .ok();
        });
        thing.leaves = Some((cx.background_executor().now(), gone));
        self.redraw(cx);
        true
    }

    /// Whether Space held now means the place where the thing that is carried was found, and not a
    /// look at `stop`: the pointer is on it, there is nothing else to look at, or it already
    /// stands by the line that leans on it. When a row is meant, that it has nothing to look at is
    /// no reason, and when it is chosen the pointer is none.
    pub(super) fn means_carried(
        &self,
        stop: Option<&Stop>,
        row: Option<&RowMeant>,
        window: &Window,
        cx: &App,
    ) -> bool {
        let (Some(thing), Some(study)) = (&self.carrying.thing, &self.study) else {
            return false;
        };
        let Some(at) = thing.drawn_at.filter(|_| thing.leaves.is_none()) else {
            return false;
        };
        let is_pointed = row.is_none_or(|row| row.by == MeantBy::Pointer)
            && cx.global::<Keys>().has_pointer_moved
            && at.contains(&window.mouse_position());
        let stands_by = |stop: &Stop| {
            thing.landed.is_some()
                && Stage::first(stop) == Stage::Leans
                && leans_at(study, stop.line).contains(&thing.lean)
                // A row with several struck terms opens with all of their reasons.
                && struck::together(study, stop.line).is_empty()
        };
        is_pointed || stop.map_or(row.is_none(), stands_by)
    }

    pub(super) fn prepare_visit(&mut self) {
        self.carrying.visit = self.carrying.thing.as_ref().map(|thing| Visit {
            lean: thing.lean,
            opened: None,
            way_back: None,
            ends: None,
            goes_on: false,
            _ending: None,
        });
    }

    /// The key has been down long enough: the page is taken to where the thing was found.
    pub(super) fn begin_visit(&mut self, cx: &mut Context<Self>) {
        let (Some(study), Some(editor), Some(handle)) =
            (self.study.clone(), self.editor.upgrade(), self.window)
        else {
            return;
        };
        let Some(visit) = &mut self.carrying.visit else {
            return;
        };
        let Some(from) = study.leans.get(visit.lean).map(|lean| lean.from.clone()) else {
            return;
        };
        visit.opened = Some(cx.background_executor().now());
        let note = cx.weak_entity();
        cx.defer(move |cx| {
            let way_back = handle.update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    let snapshot = editor.buffer().read(cx).snapshot(cx);
                    let way_back = WayBack::take(editor, window, cx);
                    let range = from.range(&study.formulas);
                    show_text(editor, anchors(&snapshot, &range).start, window, cx);
                    way_back
                })
            });
            note.update(cx, |note, cx| {
                if let Some(visit) = &mut note.carrying.visit {
                    visit.way_back = way_back.log_err();
                }
                note.redraw(cx);
            })
            .ok();
        });
    }

    /// The key was let go before it had been down long enough.
    pub(super) fn drop_visit(&mut self) {
        self.carrying.visit = None;
    }

    /// Back to where the reader was. `goes_on` for Tab: the other things of the line come then.
    pub(super) fn end_visit(&mut self, goes_on: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(visit) = &mut self.carrying.visit else {
            return;
        };
        if visit.ends.is_some() {
            return;
        }
        visit.ends = Some(now);
        visit.goes_on = goes_on;
        if let Some((way_back, handle)) = visit.way_back.take().zip(self.window) {
            let editor = self.editor.clone();
            cx.defer(move |cx| {
                handle
                    .update(cx, |_, window, cx| {
                        editor
                            .update(cx, |editor, cx| {
                                way_back.follow(editor, window, cx);
                                cx.notify();
                            })
                            .ok();
                    })
                    .log_err();
            });
        }
        visit._ending = Some(cx.spawn(async move |note, cx| {
            cx.background_executor().timer(TAKEN + FADING).await;
            note.update(cx, |note, cx| note.visit_is_over(cx)).ok();
        }));
        self.redraw(cx);
    }

    fn visit_is_over(&mut self, cx: &mut Context<Self>) {
        let Some(visit) = self.carrying.visit.take() else {
            return;
        };
        self.throw_away(cx);
        if visit.goes_on
            && matches!(self.key, Key::Looking)
            && let (Some(study), Some(editor)) = (self.study.clone(), self.editor.upgrade())
            && let Some(lean) = study.leans.get(visit.lean)
        {
            let stops = Page::new(&study, &editor, cx).stops_in_sight(&study, &editor, cx);
            let stop = stops.into_iter().find(|stop| match stop.line {
                Line::Row(at) => {
                    lean.line == Place::Row(at) || lean.line == Place::Formula(at.formula)
                }
                Line::Text(first) => {
                    study.leans.get(first).map(|other| &other.line) == Some(&lean.line)
                }
                Line::Elsewhere(_) => false,
            });
            if let Some(stop) = stop {
                self.look_at_others(stop, visit.lean, cx);
            }
        }
        self.keep_layer(cx);
        self.redraw(cx);
    }

    /// Tab, in a visit: on to the other things that the line leans on, if it has any.
    pub(super) fn visit_others(&mut self, cx: &mut Context<Self>) {
        let (Some(study), Some(visit)) = (&self.study, &self.carrying.visit) else {
            return;
        };
        let line = study.leans.get(visit.lean).map(|lean| &lean.line);
        let count = study
            .leans
            .iter()
            .filter(|lean| Some(&lean.line) == line)
            .count();
        if count > 1 && visit.opened.is_some() {
            self.end_visit(true, cx);
        }
    }

    /// Enter, in a visit: the reader stays there, and Escape brings them back.
    pub(super) fn stay_at_visit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(visit) = self
            .carrying
            .visit
            .take_if(|visit| visit.ends.is_none() && visit.way_back.is_some())
        else {
            return false;
        };
        let place = self.study.as_ref().and_then(|study| {
            let lean = study.leans.get(visit.lean)?;
            Some(lean.from.clone())
        });
        self.ways_back.extend(visit.way_back);
        self.arrived = place.zip(Some(cx.background_executor().now()));
        self.key = Key::Spent;
        self.keep_layer(cx);
        self.redraw(cx);
        true
    }

    /// The page where the thing was found, with all but that dimmed.
    pub(super) fn draw_visit(
        &mut self,
        page: &TextOverlayContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        let nothing = LayerElements::default();
        let (Some(study), Some(editor), Some(visit)) = (
            self.study.clone(),
            self.editor.upgrade(),
            self.carrying.visit.as_ref(),
        ) else {
            return nothing;
        };
        let (Some(opened), Some(lean)) = (visit.opened, study.leans.get(visit.lean)) else {
            return nothing;
        };
        let now = cx.background_executor().now();
        let taken = TAKEN.as_secs_f32() * 1000.;
        let ends = visit.ends.map(|ends| milliseconds(now, ends));
        let layout = Page::new(&study, &editor, cx);
        let scale = window.scale_factor();
        let mut lit = Lit::default();
        let mut bands = Bands::default();
        // How much of the page is hidden, 1 being all of it.
        let hidden = if let Some(t) = ends {
            window.request_animation_frame();
            1. - ramp(t, taken..taken + FADING.as_secs_f32() * 1000.)
        } else {
            let t = milliseconds(now, opened);
            let shown = quart_out(ramp(t, taken..taken + SHOWS));
            let there = in_sight(&lean.from, &study, &layout, &editor, cx);
            if t < taken + SHOWS {
                window.request_animation_frame();
            }
            if let Some(there) = there
                && t > taken
            {
                let at = |y: Pixels| (y.as_f32() * scale).round();
                let clear = (at(there.top() - px(2.)), at(there.bottom() + px(2.)));
                bands = Bands(vec![(clear.0, clear.1, 1. - shown)]);
                if let Some(row) = row_of(&lean.from, &layout)
                    && let Some(place) = layout.rows.get(&row)
                    && let Some(drawn) = layout.formulas.get(place.formula)
                {
                    self.start_cut(row.formula, drawn, cx);
                }
                lit.add_place(&lean.from, shown, &self.cuts, &layout, &editor, scale, cx);
            }
            1. - (1. - PAGE_DIM) * shown
        };
        let text = page.text_bounds;
        // The bands are told as parts of what the page is dimmed by.
        for band in &mut bands.0 {
            band.2 = (band.2 * PAGE_DIM / hidden.max(0.01)).min(PAGE_DIM);
        }
        let mut strokes = paint::dim(
            text.map(|value| value.as_f32() * scale),
            &bands,
            &bands,
            1.,
            hidden / PAGE_DIM,
            &tinted_boxes(&editor, cx),
            scale,
            cx.theme().colors().editor_background,
            &[],
            &[],
        );
        strokes.append(&mut lit.strokes);
        lit.strokes = strokes;
        self.remember_pictures(&lit.strokes);
        #[cfg(test)]
        self.drawn.clone_from(&lit.strokes);
        let over_page = div().w(text.size.width).h(text.size.height);
        LayerElements {
            over_page: Some(
                over_page
                    .child(lit.painted().size_full())
                    .into_any_element(),
            ),
            foot: None,
        }
    }

    /// What waits, or stands by its line. It makes way for a look that is `presence` there.
    pub(super) fn draw_carried(
        &mut self,
        page: &TextOverlayContext,
        presence: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        let nothing = LayerElements::default();
        let (Some(study), Some(editor), Some(thing)) = (
            self.study.clone(),
            self.editor.upgrade(),
            self.carrying.thing.as_mut(),
        ) else {
            return nothing;
        };
        let was_at = thing.drawn_at.take();
        let Some(lean) = study.leans.get(thing.lean) else {
            return nothing;
        };
        let layout = Page::new(&study, &editor, cx);
        let line = bounds_of(&lean.line, &study, &layout, &editor, cx)
            .filter(|line| line.intersects(&layout.seen));
        let is_above =
            line.is_none() && has_been_read(&lean.line.range(&study.formulas), &editor, cx);
        if is_above || (thing.landed.is_some() && line.is_none()) {
            self.forget_after_drawing(window, cx);
            return nothing;
        }
        // While it can be read in its place it is of no use here.
        if bounds_of(&lean.from, &study, &layout, &editor, cx)
            .is_some_and(|bounds| bounds.intersects(&layout.seen))
        {
            return nothing;
        }

        let now = cx.background_executor().now();
        let is_still = cx.reduce_motion();
        let (text, seen) = (page.text_bounds, layout.seen);
        let mut looks = CardLook::new(page, &editor, window, cx);
        let Some((left, width)) = leans::room_beside(text, &looks.column, widest_in_sight(&layout))
        else {
            return nothing;
        };
        let height = seen.size.height - TOP * 2.;
        let sizes = thing.card.sizes(cx);
        if !sizes.are_known() {
            return nothing;
        }
        let fits_for = (width, height, looks.note_size, sizes);
        if thing
            .fits
            .as_ref()
            .is_none_or(|(made, _)| *made != fits_for)
        {
            let fit = thing.card.fit(width, height, &looks, window, cx);
            thing.fits = Some((fits_for, fit));
        }
        let Some((share, height, first)) = thing.fits.as_ref().and_then(|(_, fit)| *fit) else {
            return nothing;
        };

        let waits_at = *thing.top.get_or_insert(seen.top() + TOP);
        let pointing = pointing_to(thing.lean, &study, &layout, &editor, cx);
        if pointing.is_some_and(|pointing| is_within(pointing, seen)) && thing.landed.is_none() {
            thing.landed = Some(Landed {
                at: now,
                // What comes when its line is there already stands by it at once.
                from: was_at.map(|bounds| bounds.top()),
            });
            if let Some(row) = row_of(&lean.line, &layout)
                && let Some(place) = layout.rows.get(&row)
                && let Some(drawn) = layout.formulas.get(place.formula)
            {
                self.start_cut(row.formula, drawn, cx);
            }
        }
        let Some(thing) = self.carrying.thing.as_mut() else {
            return nothing;
        };
        let t = milliseconds(now, *thing.came.get_or_insert(now));
        let come = quart_out(ramp(t, COME));
        let mut shine = 1. - ramp(t, INK);
        let mut top = waits_at;
        let mut is_moving = t < INK.end;
        let mut lit = Lit::default();
        if let Some(landed) = &thing.landed {
            let t = milliseconds(now, landed.at);
            is_moving |= t < LIGHT_GOES.end;
            if let Some(line) = line {
                // When only another row of its line is still in sight, it stays at that edge.
                let middle = match pointing {
                    Some(pointing) => pointing.center().y,
                    None if line.center().y < seen.center().y => seen.top(),
                    None => seen.bottom(),
                };
                let by_line = (middle - first / 2.)
                    .min(seen.bottom() - leans::EDGE - height)
                    .max(seen.top() + leans::EDGE);
                let down = match landed.from {
                    Some(_) if !is_still => cubic_in_out(ramp(t, GO_DOWN)),
                    _ => 1.,
                };
                let from = landed.from.unwrap_or(by_line);
                top = from + (by_line - from) * down;
            }
            // It is lit again on its way.
            if landed.from.is_some() {
                shine = shine.max(ramp(t, LIGHT) * (1. - ramp(t, LIGHT_GOES)));
            }
        }

        let mut opacity = come * (1. - presence);
        let mut raised = if is_still {
            px(0.)
        } else {
            px(24.) * (1. - come)
        };
        if let Some((since, _)) = &thing.leaves {
            let gone = quart_out(ramp(
                milliseconds(now, *since),
                0.0..AWAY.as_secs_f32() * 1000.,
            ));
            opacity *= 1. - gone;
            if !is_still {
                raised += px(16.) * gone;
            }
            is_moving = true;
        }
        if is_moving {
            window.request_animation_frame();
        }
        if opacity <= 0. {
            return nothing;
        }

        let accent = cx.theme().colors().text_accent;
        looks.words = looks.words.blend(accent.opacity(shine));
        if let Some(landed) = &thing.landed {
            let t = milliseconds(now, landed.at);
            let strength = ramp(t, LIGHT) * (1. - ramp(t, LIGHT_GOES)) * opacity;
            let line = match &lean.line {
                Place::Text(_) | Place::Words(_) => Some(Line::Text(thing.lean)),
                line => row_of(line, &layout).map(Line::Row),
            };
            if let Some(line) = line.filter(|_| strength > 0.) {
                lit.add_pointing(
                    lean,
                    line,
                    strength,
                    &study,
                    &self.cuts,
                    &layout,
                    &editor,
                    window.scale_factor(),
                    cx,
                );
            }
        }
        let bounds = Bounds::new(point(left, top), size(width, height));
        thing.drawn_at = Some(bounds);
        #[cfg(test)]
        {
            self.carried_at = Some(bounds);
            self.lit_words = lit.words.iter().map(|(words, _)| words.bounds).collect();
        }
        let laid = leans::Laid {
            bounds,
            side: Where::Beside,
            share,
        };
        let card = thing.card.element(laid, opacity, &looks, window, cx);
        self.remember_pictures(&lit.strokes);
        let mut drawn = bounds;
        drawn.origin.y -= raised;
        let over_page = div()
            .relative()
            .w(text.size.width)
            .h(text.size.height)
            .when(!lit.is_empty(), |over| {
                over.child(lit.painted().size_full())
            })
            .child(leans::in_page(text, seen, vec![(card, drawn)]));
        LayerElements {
            over_page: Some(over_page.into_any_element()),
            foot: None,
        }
    }

    /// Its line has been read.
    fn forget_after_drawing(&self, window: &mut Window, cx: &mut Context<Self>) {
        let note = cx.entity();
        window.defer(cx, move |_, cx| {
            note.update(cx, |note, cx| {
                note.carrying.thing = None;
                note.keep_layer(cx);
            });
        });
    }
}
