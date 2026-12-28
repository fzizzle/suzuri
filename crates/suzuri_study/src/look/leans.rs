//! What a line leans on comes to it: an equation from further up, an assumption, a definition.
//! One citation at a time stands beside the line, or at the foot of a narrow page, with what it is
//! called, and the words of the line that point to it are lit. What is in sight already is lit
//! where it stands. Nothing of the note moves.

use editor::DrawnWords;
use gpui::prelude::FluentBuilder as _;
use markdown_live_preview::{
    TextOnPage, display_formula, on_a_click_in_window,
    reading::{WayBack, show_text},
    text_on_page,
};
use multi_buffer::{MultiBufferOffset, MultiBufferSnapshot};

use super::{struck::Struck, *};
use crate::{Lean, Place, Shown};

/// What a look goes through at one line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stage {
    /// How the row comes from the one above it.
    Step,
    /// What it leans on.
    Leans,
    /// What its signs are called.
    Names,
    /// What it needs from another place than the note's own file.
    Elsewhere,
}

/// Which of them comes first at a line that has several. Nothing else says so.
const ORDER: [Stage; 4] = [Stage::Step, Stage::Leans, Stage::Names, Stage::Elsewhere];

impl Stage {
    fn is_at(self, stop: &Stop) -> bool {
        match self {
            // Words without a move come with the names, or by themselves where nothing else is.
            Stage::Step => {
                let has_more = stop.leans || stop.names || stop.elsewhere;
                stop.step.is_some() || stop.words && !has_more
            }
            Stage::Leans => stop.leans,
            Stage::Names => stop.names,
            Stage::Elsewhere => stop.elsewhere,
        }
    }

    pub(super) fn first(stop: &Stop) -> Self {
        let first = ORDER.into_iter().find(|stage| stage.is_at(stop));
        first.unwrap_or(Stage::Names)
    }

    pub(super) fn after(self, stop: &Stop) -> Option<Self> {
        let mut rest = ORDER.into_iter().skip_while(move |stage| *stage != self);
        rest.next();
        rest.find(|stage| stage.is_at(stop))
    }
}

/// Times in milliseconds from when a thing was asked for.
const LIGHT: Range<f32> = 40.0..240.;
const COME: Range<f32> = 40.0..360.;
const RISE: Range<f32> = 20.0..320.;
const ROPE: Range<f32> = 40.0..220.;
const STILL: Range<f32> = 0.0..200.;
/// How long what the reader went to stays lit.
const ARRIVAL: f32 = 1200.;

/// The least room beside the text, and the most that is taken of it.
const LEAST_ROOM: Pixels = px(184.);
const WIDEST: Pixels = px(236.);
/// Between the text and what stands beside it.
const GAP: Pixels = px(34.);
/// Between a formula wider than the text and what stands beside that.
const FORMULA_GAP: Pixels = px(24.);
/// What stands beside the text keeps this far from the top and the foot of the page.
pub(super) const EDGE: Pixels = px(18.);
/// Around what stands at the foot or the top.
const ABOVE: Pixels = px(17.);
const BELOW: Pixels = px(20.);
/// How much smaller it may be than it is at best, until it cannot be read well any more.
pub(super) const SIZES: [f32; 4] = [1., 0.9, 0.8, 0.72];

/// The places in [`Study::leans`] of what a line leans on, in the order in which it comes.
pub(super) fn leans_at(study: &Study, line: Line) -> Vec<usize> {
    let of = |place: &Place| {
        let leans = study.leans.iter().enumerate();
        let place = place.clone();
        leans
            .filter(move |(_, lean)| lean.line == place)
            .map(|(index, _)| index)
    };
    match line {
        // What all of the formula leans on, each of its rows does.
        Line::Row(at) => of(&Place::Row(at))
            .chain(of(&Place::Formula(at.formula)))
            .collect(),
        Line::Text(first) => study
            .leans
            .get(first)
            .map_or_else(Vec::new, |lean| of(&lean.line).collect()),
        Line::Elsewhere(_) => Vec::new(),
    }
}

pub(super) fn is_leaning(study: &Study, at: RowAt) -> bool {
    !leans_at(study, Line::Row(at)).is_empty()
}

/// The words of a formula that point somewhere.
pub(super) fn cited_in(study: &Study, formula: usize) -> Vec<Range<usize>> {
    let is_in = |line: &Place| match line {
        Place::Formula(other) => *other == formula,
        Place::Row(at) => at.formula == formula,
        Place::Text(_) | Place::Words(_) => false,
    };
    study
        .leans
        .iter()
        .filter(|lean| is_in(&lean.line))
        .flat_map(|lean| lean.cited.iter().cloned())
        .chain(struck::cut_at(study, formula))
        .collect()
}

pub(super) fn anchors(
    snapshot: &MultiBufferSnapshot,
    range: &Range<usize>,
) -> Range<multi_buffer::Anchor> {
    let clip = |at: usize| MultiBufferOffset(at.min(snapshot.len().0));
    snapshot.anchor_after(clip(range.start))..snapshot.anchor_before(clip(range.end))
}

/// The rows of a part of the note's text that are in sight.
pub(super) fn rows_of_text(
    editor: &Entity<Editor>,
    range: &Range<usize>,
    cx: &App,
) -> Vec<TextOnPage> {
    let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
    text_on_page(editor, &anchors(&snapshot, range), cx)
}

pub(super) fn bounds_of_rows(rows: &[TextOnPage]) -> Option<Bounds<Pixels>> {
    rows.iter()
        .map(|row| row.words.bounds)
        .reduce(|all, one| all.union(&one))
}

pub(super) fn is_within(bounds: Bounds<Pixels>, seen: Bounds<Pixels>) -> bool {
    bounds.top() >= seen.top() - px(0.5) && bounds.bottom() <= seen.bottom() + px(0.5)
}

/// The lines of text that lean on something and can be read, each with where it is.
pub(super) fn text_in_sight(
    study: &Study,
    editor: &Entity<Editor>,
    seen: Bounds<Pixels>,
    cx: &App,
) -> Vec<(Stop, Bounds<Pixels>)> {
    let mut lines: Vec<(Stop, Bounds<Pixels>)> = Vec::new();
    let mut before = None;
    for (index, lean) in study.leans.iter().enumerate() {
        let Place::Text(range) = &lean.line else {
            continue;
        };
        // The leans of one line follow each other.
        if before.replace(range) == Some(range) {
            continue;
        }
        let pointing = lean.cited.first().unwrap_or(range);
        let is_read = rows_of_text(editor, pointing, cx)
            .first()
            .is_some_and(|row| is_within(row.words.bounds, seen));
        let Some(bounds) = is_read
            .then(|| bounds_of_rows(&rows_of_text(editor, range, cx)))
            .flatten()
        else {
            continue;
        };
        let stop = Stop {
            line: Line::Text(index),
            step: None,
            words: false,
            leans: true,
            names: false,
            elsewhere: false,
        };
        lines.push((stop, bounds.intersect(&seen)));
    }
    lines
}

enum Body {
    Formula(SharedString),
    Text(FormulaText),
}

/// A thing that comes, with its words ready to be typeset.
pub(super) struct Card {
    body: Body,
    name: Option<FormulaText>,
}

impl Card {
    pub(super) fn new(lean: &Lean) -> Self {
        let name = lean.called();
        Self {
            body: match &lean.shown {
                Shown::Formula(latex) => Body::Formula(latex.clone().into()),
                Shown::Text(text) => Body::Text(FormulaText::from_markdown(text)),
            },
            name: (!name.is_empty()).then(|| FormulaText::new(&parts(&name))),
        }
    }

    pub(super) fn sizes(&self, cx: &App) -> FormulaSizes {
        let texts = self.texts().collect::<Vec<_>>();
        formula_sizes(&texts, &self.formula(), cx)
    }

    pub(super) fn texts(&self) -> impl Iterator<Item = &FormulaText> {
        let body = match &self.body {
            Body::Text(text) => Some(text),
            Body::Formula(_) => None,
        };
        body.into_iter().chain(&self.name)
    }

    pub(super) fn formula(&self) -> Vec<SharedString> {
        match &self.body {
            Body::Formula(latex) => vec![latex.clone()],
            Body::Text(_) => Vec::new(),
        }
    }
}

/// Where a thing stands once it has come.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Laid {
    /// All of it, with the room around it when it is at the foot or the top of the page.
    pub(super) bounds: Bounds<Pixels>,
    pub(super) side: Where,
    /// Of the size it has at best.
    pub(super) share: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Where {
    Beside,
    Foot,
    Top,
}

/// What a thing was laid out for: which one it is, the room, and its formulas.
type LaidFor = (usize, Room, Vec<FormulaSizes>);

/// The thing that Tab left, on its way out.
struct Former {
    /// In [`Leaning::cards`].
    thing: usize,
    laid: Vec<Laid>,
    at: Instant,
}

pub(super) struct Leaning {
    /// In [`Study::leans`].
    things: Vec<usize>,
    cards: Vec<Card>,
    /// Which of them is shown.
    at: usize,
    /// Within a shared citation, Tab still takes Enter to each source.
    choice: usize,
    /// When it was asked for; `None`: with the look.
    since: Option<Instant>,
    former: Option<Former>,
    laid: Option<(LaidFor, Vec<Laid>)>,
    /// The things that belong to pieces of the row, when there are several: they come first, and
    /// all together.
    struck: Option<Struck>,
}

impl Leaning {
    pub(super) fn new(study: &Study, line: Line) -> Self {
        let things = leans_at(study, line);
        let cards = things
            .iter()
            .filter_map(|thing| study.leans.get(*thing))
            .map(Card::new)
            .collect();
        Self {
            things,
            cards,
            at: 0,
            choice: 0,
            since: None,
            former: None,
            laid: None,
            struck: Struck::new(study, line),
        }
    }

    /// The struck row, while all its reasons are shown.
    pub(super) fn struck(&self) -> Option<&Struck> {
        let struck = self.struck.as_ref()?;
        (struck.fits() != Some(false) && !struck.is_left()).then_some(struck)
    }

    /// The struck row by itself, on its way back to how it stands in the note.
    pub(super) fn close(&mut self, now: Instant) -> Option<Struck> {
        self.struck()?;
        let mut struck = self.struck.take()?;
        struck.leave(now);
        Some(struck)
    }

    pub(super) fn texts(&self) -> impl Iterator<Item = &FormulaText> {
        let struck = self.struck.iter().flat_map(Struck::texts);
        self.cards.iter().flat_map(Card::texts).chain(struck)
    }

    pub(super) fn formulas(&self) -> Vec<SharedString> {
        self.cards.iter().flat_map(Card::formula).collect()
    }

    /// A row of each formula in sight that is leant on, and the one that lights up with a
    /// struck row.
    pub(super) fn rows(&self, study: &Study, page: &Page) -> Vec<RowAt> {
        self.things
            .iter()
            .filter_map(|thing| row_of(&study.leans.get(*thing)?.from, page))
            .chain(self.struck.as_ref().and_then(Struck::next))
            .collect()
    }

    /// All but one of them, which has been seen.
    pub(super) fn without(mut self, thing: usize) -> Self {
        if let Some(at) = self.things.iter().position(|other| *other == thing) {
            self.things.remove(at);
            self.cards.remove(at);
        }
        self.struck = None;
        self
    }

    /// Goes on to the next thing, if there is one.
    pub(super) fn next(&mut self, now: Instant) -> bool {
        if let Some(struck) = &mut self.struck
            && !struck.is_left()
        {
            match struck.fits() {
                // Until it is laid out it cannot be told what comes next.
                None => return true,
                Some(false) => self.struck = None,
                Some(true) => {
                    if self.things.iter().all(|thing| struck.holds(*thing)) {
                        return false;
                    }
                    let mut are_left = self.things.iter().map(|thing| !struck.holds(*thing));
                    self.cards.retain(|_| are_left.next().unwrap_or(true));
                    self.things.retain(|thing| !struck.holds(*thing));
                    struck.leave(now);
                    self.since = Some(now);
                    return true;
                }
            }
        }
        let shown = self
            .laid
            .as_ref()
            .map_or(1, |(_, places)| places.len().max(1));
        if self.choice + 1 < shown {
            self.choice += 1;
            return true;
        }
        if self.at + shown >= self.things.len() {
            return false;
        }
        let laid = self.laid.take().map(|(_, laid)| laid).unwrap_or_default();
        self.former = Some(Former {
            thing: self.at,
            laid,
            at: now,
        });
        self.at += shown;
        self.choice = 0;
        self.since = Some(now);
        true
    }
}

/// Something of the page that is lit: its signs, or its words.
#[derive(Default)]
pub(super) struct Lit {
    pub(super) strokes: Vec<Stroke>,
    pub(super) words: Vec<(DrawnWords, Hsla)>,
}

impl Lit {
    pub(super) fn is_empty(&self) -> bool {
        self.strokes.is_empty() && self.words.is_empty()
    }

    /// The words of the note once more in the accent colour, `strength` of the way there.
    pub(super) fn add_words(
        &mut self,
        rows: Vec<TextOnPage>,
        strength: f32,
        scale: f32,
        accent: Hsla,
    ) {
        for row in rows {
            self.strokes.push(Stroke::Fill {
                corners: Corners::default(),
                bounds: row.words.bounds.map(|value| value.as_f32() * scale),
                color: row.paper.opacity(strength),
            });
            self.words.push((row.words, accent.opacity(strength)));
        }
    }

    /// What is left of a struck row, in the formula that follows it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn add_rest(
        &mut self,
        at: RowAt,
        pieces: &[Range<usize>],
        strength: f32,
        study: &Study,
        cuts: &HashMap<usize, Cutting>,
        layout: &Page,
        scale: f32,
        accent: Hsla,
    ) {
        if let Some((side, paper)) = side_of(cuts, layout, at, scale) {
            let signs = signs_at(&side, study, layout, at, pieces);
            self.add_signs(&side, &signs, paper, strength, accent);
        }
    }

    fn add_signs(&mut self, side: &Side, signs: &[usize], paper: Hsla, strength: f32, lit: Hsla) {
        let Some((sprite, around)) = Sprite::new(side, signs).zip(side.box_of(signs)) else {
            return;
        };
        // The ink under them is covered, unless another sign reaches in there.
        let around = around.dilate(1.);
        let is_alone = !side
            .signs
            .iter()
            .filter(|sign| !signs.contains(sign))
            .any(|&sign| side.sign_box(sign).intersects(&around));
        if is_alone {
            self.strokes.push(Stroke::Fill {
                corners: Corners::default(),
                bounds: around,
                color: paper.opacity(strength),
            });
        }
        self.strokes.push(Stroke::Sign {
            sprite,
            offset: point(0., 0.),
            scale: 1.,
            color: lit.opacity(strength),
        });
    }
}

/// A line above signs with its ends bent down to them.
fn bracket(around: Bounds<f32>, unit: f32, color: Hsla) -> Stroke {
    let (low, high) = (around.top() - 4. * unit, around.top() - 8. * unit);
    Stroke::Line {
        points: vec![
            point(around.left(), low),
            point(around.left(), high),
            point(around.right(), high),
            point(around.right(), low),
        ],
        color,
    }
}

pub(super) fn on_screen(bounds: Bounds<Pixels>, scale: f32) -> Bounds<f32> {
    bounds.map(|value| value.as_f32() * scale)
}

impl NoteStudy {
    /// The reader reads on from here: Escape does not take them back any more.
    pub(super) fn stay_here(&mut self, cx: &mut Context<Self>) {
        self.arrived = None;
        if self.ways_back.is_empty() {
            return;
        }
        self.ways_back.clear();
        self.keep_layer(cx);
    }

    /// Goes to the thing that is shown, and says whether there is one.
    pub(super) fn go_there(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let look = self.look.as_ref().filter(|look| look.opened.is_some());
        let place = look.and_then(|look| {
            let leaning = look.leaning.as_ref()?;
            let thing = leaning.things.get(leaning.at + leaning.choice)?;
            Some(self.study.as_ref()?.leans.get(*thing)?.from.clone())
        });
        let Some(place) = place else {
            return false;
        };
        self.go_to(place, window, cx);
        true
    }

    pub(super) fn go_to(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(study), Some(editor)) = (self.study.clone(), self.editor.upgrade()) else {
            return;
        };
        let range = place.range(&study.formulas);
        let way_back = editor.update(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            let way_back = WayBack::take(editor, window, cx);
            show_text(editor, anchors(&snapshot, &range).start, window, cx);
            way_back
        });
        self.ways_back.push(way_back);
        self.drop_look(cx);
        self.arrived = Some((place, cx.background_executor().now()));
    }

    /// Escape, after going to something: back to the line. Returns false when there is no way back.
    pub(super) fn come_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(way_back) = self.ways_back.pop() else {
            return false;
        };
        self.arrived = None;
        self.editor
            .update(cx, |editor, cx| {
                way_back.follow(editor, window, cx);
                cx.notify();
            })
            .ok();
        self.keep_layer(cx);
        true
    }

    /// What the reader went to is lit for a moment, so that they find it.
    pub(super) fn draw_arrival(
        &mut self,
        page: &TextOverlayContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        let nothing = LayerElements::default();
        let (Some((place, since)), Some(study), Some(editor)) = (
            self.arrived.clone(),
            self.study.clone(),
            self.editor.upgrade(),
        ) else {
            return nothing;
        };
        let t = milliseconds(cx.background_executor().now(), since);
        if t >= ARRIVAL {
            self.arrived = None;
            return nothing;
        }
        window.request_animation_frame();
        let layout = Page::new(&study, &editor, cx);
        let strength = 1. - ramp(t, 0.0..ARRIVAL).powi(3);
        if let Some(row) = row_of(&place, &layout)
            && let Some(drawn) = layout
                .rows
                .get(&row)
                .and_then(|row| layout.formulas.get(row.formula))
        {
            self.start_cut(row.formula, drawn, cx);
        }
        let mut lit = Lit::default();
        let scale = window.scale_factor();
        lit.add_place(&place, strength, &self.cuts, &layout, &editor, scale, cx);
        self.remember_pictures(&lit.strokes);
        #[cfg(test)]
        {
            self.lit_words = lit.words.iter().map(|(words, _)| words.bounds).collect();
            self.drawn.clone_from(&lit.strokes);
        }
        let text = page.text_bounds;
        let painting = lit.painted().size_full();
        let over_page = div().w(text.size.width).h(text.size.height).child(painting);
        LayerElements {
            over_page: Some(over_page.into_any_element()),
            foot: None,
        }
    }

    pub(super) fn remember_pictures(&mut self, strokes: &[Stroke]) {
        for stroke in strokes {
            if let Stroke::Sign { sprite, .. } = stroke
                && !self.painted.contains(&sprite.name)
            {
                self.painted.insert(sprite.name.clone());
            }
        }
    }

    pub(super) fn draw_leans(
        &mut self,
        page: &TextOverlayContext,
        study: &Study,
        editor: &Entity<Editor>,
        opened: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        let nothing = LayerElements::default();
        let layout = Page::new(study, editor, cx);
        let Some(look) = &mut self.look else {
            return nothing;
        };
        let Some(leaning) = &mut look.leaning else {
            return nothing;
        };
        let lean = leaning.things.get(leaning.at);
        let lean = lean.and_then(|thing| study.leans.get(*thing));
        let line = bounds_of_line(look.stop.line, study, &layout, editor, cx);
        let has_moved = |line: Bounds<Pixels>| {
            look.origins.is_some_and(|[before, _]| {
                (before.x - line.origin.x).abs() > px(0.5)
                    || (before.y - line.origin.y).abs() > px(0.5)
            })
        };
        let (Some(line), Some(lean)) = (line.filter(|line| !has_moved(*line)), lean) else {
            self.drop_after_drawing(window, cx);
            return nothing;
        };
        look.origins = Some([line.origin; 2]);

        let now = cx.background_executor().now();
        let is_still = cx.reduce_motion();
        let scale = window.scale_factor();
        let presence = look.presence.at(now);
        let t = milliseconds(now, leaning.since.unwrap_or(opened));
        let coming = |during: Range<f32>| ramp(t, if is_still { STILL } else { during });
        let left_of = |since: Instant| {
            1. - now.saturating_duration_since(since).as_secs_f32() / FORMER.as_secs_f32()
        };
        let (text, seen) = (page.text_bounds, layout.seen);
        // Where the thing stands if it need not come.
        let boxes = tinted_boxes(editor, cx);
        let looks = CardLook::new(page, editor, window, cx);
        leaning.struck.take_if(|struck| struck.is_gone(now));
        if let Some(struck) = &mut leaning.struck {
            struck.lay_out(study, &self.cuts, &layout, text, &boxes, &looks, window, cx);
        }
        // While the reasons of a struck row are all there, no thing comes by itself.
        let is_struck = leaning.struck().is_some();
        // The same words can point to several assumptions. Quoting only one
        // under a shared citation would give the others' credit to that one.
        let together = leaning.things[leaning.at..]
            .iter()
            .map_while(|&index| study.leans.get(index))
            .take_while(|other| {
                !lean.cited.is_empty()
                    && other.cited == lean.cited
                    && matches!(other.shown, Shown::Text(_))
            })
            .count()
            .max(1);
        let there = in_sight(&lean.from, study, &layout, editor, cx)
            .filter(|_| !is_struck && together == 1);

        look.bands = bands(look.stop.line, line, there, &layout, scale);
        // The formula that follows a struck row, where what is left of that lights up.
        let next = leaning.struck.as_ref().and_then(|struck| {
            let (at, pieces) = struck.next_in_sight(&layout)?;
            let row = layout.rows.get(&at)?;
            let clear = if look.stop.line.row()?.formula == at.formula {
                row.bounds
            } else {
                layout.formulas.get(row.formula)?.picture
            };
            let (top, bottom, _) = band(clear, 0., scale);
            let middle = (top + bottom) / 2.;
            let dim = look.bands.at(middle) * (1. - struck.stays(now));
            look.bands.0.push((top, bottom, dim));
            Some((at, pieces.to_vec()))
        });
        if look
            .former
            .as_ref()
            .is_some_and(|former| now.saturating_duration_since(former.at) >= SWITCH)
        {
            look.former = None;
        }
        let turned = look.former.as_ref().map_or(1., |former| {
            now.saturating_duration_since(former.at).as_secs_f32() / SWITCH.as_secs_f32()
        });
        let before = look.former.as_ref();
        let mut strokes = paint::dim(
            on_screen(text, scale),
            before.map_or(&look.bands, |former| &former.bands),
            &look.bands,
            turned,
            1. - (1. - presence) * (1. - presence),
            &boxes,
            scale,
            cx.theme().colors().editor_background,
            &[],
            &[],
        );
        if let Some(former) = before
            && left_of(former.at) > 0.
        {
            let left = left_of(former.at) * presence;
            strokes.extend(faded(former.strokes.clone(), left));
        }

        // What points there, and that of the thing before it on its way out.
        leaning.former.take_if(|former| left_of(former.at) <= 0.);
        let mut lit = Lit::default();
        let mut opened_row = struck::Drawn::default();
        if let Some(struck) = &mut leaning.struck {
            let is_leaving = self.leaving.is_some();
            opened_row = struck.draw(presence, is_leaving, seen, &boxes, &looks, window, cx);
            lit.strokes.append(&mut opened_row.strokes);
            if opened_row.lit > 0.
                && let Some((at, pieces)) = next
            {
                let accent = cx.theme().colors().text_accent;
                let strength = opened_row.lit;
                lit.add_rest(
                    at, &pieces, strength, study, &self.cuts, &layout, scale, accent,
                );
            }
        }
        if let Some(former) = &leaning.former
            && let Some(thing) = leaning.things.get(former.thing)
            && let Some(lean) = study.leans.get(*thing)
        {
            let strength = left_of(former.at) * presence;
            lit.add_pointing(
                lean,
                look.stop.line,
                strength,
                study,
                &self.cuts,
                &layout,
                editor,
                scale,
                cx,
            );
        }
        let pointing = if is_struck {
            None
        } else {
            lit.add_pointing(
                lean,
                look.stop.line,
                coming(LIGHT) * presence,
                study,
                &self.cuts,
                &layout,
                editor,
                scale,
                cx,
            )
        };
        // A paragraph is only left clear: its formulas would not be lit with its words.
        if there.is_some() && !matches!(lean.from, Place::Text(_)) {
            let strength = coming(LIGHT) * presence;
            lit.add_place(&lean.from, strength, &self.cuts, &layout, editor, scale, cx);
        }

        // The thing itself.
        let mut cards = opened_row.reasons;
        if let Some(former) = &leaning.former {
            let left = left_of(former.at) * presence;
            for (laid, card) in former
                .laid
                .iter()
                .zip(leaning.cards.iter().skip(former.thing))
            {
                cards.push((card.element(*laid, left, &looks, window, cx), laid.bounds));
            }
        }
        self.beside.extend(cards.iter().map(|(_, bounds)| *bounds));
        let mut quoted = Vec::new();
        if there.is_none()
            && !is_struck
            && let Some(group) = leaning.cards.get(leaning.at..leaning.at + together)
        {
            let room = Room {
                text,
                seen,
                line,
                pointing: pointing.unwrap_or(line),
                widest: widest_in_sight(&layout),
            };
            let sizes = group.iter().map(|card| card.sizes(cx)).collect::<Vec<_>>();
            let laid_for = (leaning.at, room, sizes);
            if !leaning
                .laid
                .as_ref()
                .is_some_and(|(made, _)| *made == laid_for)
                && laid_for.2.iter().all(|sizes| sizes.are_known())
            {
                let laid = Card::lay_out(group, &laid_for.1, &looks, window, cx);
                leaning.choice = leaning.choice.min(laid.len().saturating_sub(1));
                leaning.laid = Some((laid_for, laid));
            }
            let places = leaning.laid.iter().flat_map(|(_, laid)| laid);
            for (index, (&laid, card)) in places.zip(group).enumerate() {
                let (during, from) = match laid.side {
                    Where::Beside => (COME, px(-64.)),
                    Where::Foot => (RISE, px(28.)),
                    Where::Top => (RISE, px(-28.)),
                };
                let come = quart_out(coming(during));
                let slide = if is_still { px(0.) } else { from * (1. - come) };
                let mut bounds = laid.bounds;
                bounds.origin.y += slide;
                let mut quote = looks.clone();
                if index != leaning.choice {
                    quote.words = looks.quiet;
                }
                let element = card.element(laid, come * presence, &quote, window, cx);
                cards.push((element, bounds));
                if index == 0 {
                    lit.strokes.extend(laid.rope(
                        seen,
                        looks.quiet.opacity(coming(ROPE) * presence),
                        scale,
                    ));
                }
                let thing = leaning.things[leaning.at + index];
                quoted.push((bounds, study.leans[thing].from.clone()));
                self.beside.push(laid.bounds);
                self.card_at_foot |= laid.side == Where::Foot;
            }
        }

        let end = [LIGHT, COME, RISE, ROPE, STILL]
            .into_iter()
            .fold(0., |end: f32, during| end.max(during.end));
        let is_leaving = self.leaving.is_some();
        if presence < 1.
            || is_leaving
            || look.former.is_some()
            || leaning.former.is_some()
            || opened_row.is_moving
            || t < end
        {
            window.request_animation_frame();
        }
        let reasons_at = leaning
            .struck()
            .into_iter()
            .flat_map(|struck| struck.places(scale))
            .map(|(bounds, _)| bounds)
            .collect::<Vec<_>>();
        look.last.clone_from(&lit.strokes);
        strokes.append(&mut lit.strokes);
        lit.strokes = strokes;
        self.remember_pictures(&lit.strokes);
        #[cfg(test)]
        {
            self.card_at = quoted.first().map(|(bounds, _)| *bounds);
            self.reasons_at.clone_from(&reasons_at);
            self.lit_words = lit.words.iter().map(|(words, _)| words.bounds).collect();
            self.drawn.clone_from(&lit.strokes);
        }

        let kept = [Some(line), there]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let note = cx.weak_entity();
        let listening = canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                if is_leaving {
                    return;
                }
                // A click on the thing goes there, and one beside it all sends the look away.
                let found = note.clone();
                on_a_click_in_window(
                    note.entity_id(),
                    window,
                    // A place to go to, or none at all for beside everything.
                    move |position, window, cx| {
                        let is_on = |bounds: &Bounds<Pixels>| bounds.contains(&position);
                        if reasons_at.iter().any(is_on) {
                            let reason =
                                found.read_with(cx, |note, _| note.reason_under(position, window));
                            Some((Some(reason.ok()?.flatten()), true))
                        } else if let Some((_, place)) =
                            quoted.iter().find(|(bounds, _)| is_on(bounds))
                        {
                            Some((Some(Some(place.clone())), true))
                        } else {
                            (!kept.iter().any(is_on)).then_some((None, false))
                        }
                    },
                    move |place, _, window, cx| {
                        note.update(cx, |note, cx| match place {
                            Some(Some(place)) => note.go_to(place, window, cx),
                            Some(None) => {}
                            None => {
                                note.dismiss(cx);
                            }
                        })
                        .log_err();
                    },
                );
            },
        );
        let over_page = div()
            .relative()
            .w(text.size.width)
            .h(text.size.height)
            .child(lit.painted().size_full())
            .child(listening.absolute().inset_0())
            .child(in_page(text, seen, cards));
        LayerElements {
            over_page: Some(over_page.into_any_element()),
            foot: None,
        }
    }
}

/// The line that is looked at, as far as it is in sight.
pub(super) fn bounds_of_line(
    line: Line,
    study: &Study,
    layout: &Page,
    editor: &Entity<Editor>,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    match line {
        Line::Row(at) => Some(layout.rows.get(&at)?.bounds),
        Line::Text(lean) => {
            let range = study.leans.get(lean)?.line.range(&study.formulas);
            bounds_of_rows(&rows_of_text(editor, &range, cx))
        }
        Line::Elsewhere(_) => None,
    }
}

/// Where a thing stands when all of it is in sight.
pub(super) fn in_sight(
    place: &Place,
    study: &Study,
    layout: &Page,
    editor: &Entity<Editor>,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let bounds = match place {
        Place::Row(at) => layout.rows.get(at)?.bounds,
        Place::Formula(_) => {
            let row = layout.rows.get(&row_of(place, layout)?)?;
            layout.formulas.get(row.formula)?.picture
        }
        Place::Text(_) | Place::Words(_) => {
            let range = place.range(&study.formulas);
            let rows = rows_of_text(editor, &range, cx);
            // Rows out of sight are not told, so its first and its last sign are asked for.
            for end in [
                range.start..range.start + 1,
                range.end.saturating_sub(1)..range.end,
            ] {
                rows_of_text(editor, &end, cx).first()?;
            }
            bounds_of_rows(&rows)?
        }
    };
    is_within(bounds, layout.seen).then_some(bounds)
}

/// The row of a formula on the page that a place is, or one of its rows.
pub(super) fn row_of(place: &Place, layout: &Page) -> Option<RowAt> {
    match place {
        Place::Row(at) => layout.rows.contains_key(at).then_some(*at),
        Place::Formula(formula) => {
            let mut rows = layout.rows.keys();
            rows.find(|at| at.formula == *formula).copied()
        }
        Place::Text(_) | Place::Words(_) => None,
    }
}

fn band(bounds: Bounds<Pixels>, dim: f32, scale: f32) -> (f32, f32, f32) {
    let at = |y: Pixels| (y.as_f32() * scale).round();
    (at(bounds.top() - px(2.)), at(bounds.bottom() + px(2.)), dim)
}

/// The line and what is there already are clear, and the other rows of its formula a little
/// dimmer.
fn bands(
    line: Line,
    bounds: Bounds<Pixels>,
    there: Option<Bounds<Pixels>>,
    layout: &Page,
    scale: f32,
) -> Bands {
    let others = layout
        .rows
        .iter()
        .filter(|(other, _)| {
            line.row()
                .is_some_and(|at| other.formula == at.formula && **other != at)
        })
        .collect::<Vec<_>>();
    // The rows of a formula stand close, and the tops of the next one are not to stay clear.
    let mut bounds = bounds;
    for (_, other) in &others {
        let other = other.bounds;
        if other.center().y > bounds.center().y {
            let foot = bounds.bottom().min(other.top() - px(2.));
            bounds.size.height = foot - bounds.top();
        } else {
            let foot = bounds.bottom();
            bounds.origin.y = bounds.top().max(other.bottom() + px(2.));
            bounds.size.height = foot - bounds.top();
        }
    }
    Bands(
        others
            .into_iter()
            .map(|(_, row)| band(row.bounds, ROW_DIM, scale))
            .chain(
                [Some(bounds), there]
                    .into_iter()
                    .flatten()
                    .map(|bounds| band(bounds, 0., scale)),
            )
            .collect(),
    )
}

/// Where something can stand beside the text and beside its formulas, and how wide it may be.
pub(super) fn room_beside(
    text: Bounds<Pixels>,
    column: &TextColumn,
    widest: Pixels,
) -> Option<(Pixels, Pixels)> {
    let end = text.left() + column.left + column.width;
    let left = if widest > end + px(8.) {
        (end + GAP).max(widest + FORMULA_GAP)
    } else {
        end + GAP
    };
    let beside = text.right() - left;
    (beside >= LEAST_ROOM).then(|| (left, WIDEST.min(beside - EDGE)))
}

/// Puts cards over the page, each where it is in the window. What goes over an edge of the page is
/// cut off there.
pub(super) fn in_page(
    text: Bounds<Pixels>,
    seen: Bounds<Pixels>,
    cards: Vec<(Div, Bounds<Pixels>)>,
) -> Div {
    div()
        .absolute()
        .left(seen.left() - text.left())
        .top(seen.top() - text.top())
        .w(seen.size.width)
        .h(seen.size.height)
        .overflow_hidden()
        .children(cards.into_iter().map(|(element, bounds)| {
            div()
                .absolute()
                .left(bounds.left() - seen.left())
                .top(bounds.top() - seen.top())
                .w(bounds.size.width)
                .child(element)
        }))
}

/// How far to the right the formulas in sight go.
pub(super) fn widest_in_sight(layout: &Page) -> Pixels {
    layout
        .formulas
        .iter()
        .filter(|formula| formula.picture.intersects(&formula.seen))
        .map(|formula| formula.picture.right())
        .fold(px(0.), Pixels::max)
}

impl Lit {
    /// Lights a thing where it stands. A formula is only lit once it has been cut.
    pub(super) fn add_place(
        &mut self,
        place: &Place,
        strength: f32,
        cuts: &HashMap<usize, Cutting>,
        layout: &Page,
        editor: &Entity<Editor>,
        scale: f32,
        cx: &App,
    ) {
        let accent = cx.theme().colors().text_accent;
        if let Place::Text(range) | Place::Words(range) = place {
            self.add_words(rows_of_text(editor, range, cx), strength, scale, accent);
            return;
        }
        let row = row_of(place, layout);
        let Some((mut side, paper)) = row.and_then(|at| side_of(cuts, layout, at, scale)) else {
            return;
        };
        if matches!(place, Place::Formula(_)) {
            side.signs = (0..side.cut.pieces.signs.len()).collect();
        }
        let signs = side.signs.clone();
        self.add_signs(&side, &signs, paper, strength, accent);
    }

    /// Lights the words of the line that point to a thing, or the piece of the row that it
    /// belongs to. Returns where that is.
    pub(super) fn add_pointing(
        &mut self,
        lean: &Lean,
        line: Line,
        strength: f32,
        study: &Study,
        cuts: &HashMap<usize, Cutting>,
        layout: &Page,
        editor: &Entity<Editor>,
        scale: f32,
        cx: &App,
    ) -> Option<Bounds<Pixels>> {
        let accent = cx.theme().colors().text_accent;
        let Line::Row(at) = line else {
            let mut first = None;
            for cited in &lean.cited {
                let rows = rows_of_text(editor, cited, cx);
                first = first.or_else(|| Some(rows.first()?.words.bounds));
                self.add_words(rows, strength, scale, accent);
            }
            return first;
        };
        let (side, paper) = side_of(cuts, layout, at, scale)?;
        let named = |mark: &Mark| match &mark.tie {
            Tie::Name(name) => lean.pieces.contains(name),
            Tie::Sign | Tie::Equals | Tie::Cited => false,
        };
        let piece = signs_of(&side, named);
        if let Some(around) = side.box_of(&piece) {
            let quiet = cx.theme().colors().text_muted;
            self.strokes
                .push(bracket(around, scale, quiet.opacity(strength)));
            self.add_signs(&side, &piece, paper, strength, accent);
        }
        let cited = signs_at(&side, study, layout, at, &lean.cited);
        self.add_signs(&side, &cited, paper, strength, accent);
        None
    }

    pub(super) fn painted(self) -> gpui::Canvas<()> {
        canvas(
            |_, _, _| {},
            move |_, (), window, cx| {
                paint::paint(&self.strokes, window, cx);
                for (words, color) in &self.words {
                    words.paint(*color, window);
                }
            },
        )
    }
}

/// A row as it was cut, with what is behind it.
pub(super) fn side_of(
    cuts: &HashMap<usize, Cutting>,
    layout: &Page,
    at: RowAt,
    scale: f32,
) -> Option<(Side, Hsla)> {
    let row = layout.rows.get(&at)?;
    let drawn = layout.formulas.get(row.formula)?;
    let cut = cut_of(cuts, at.formula, &drawn.source)??;
    let side = Side::new(cut, drawn.picture, row.bounds, row.index, scale);
    Some((side, drawn.paper))
}

/// The signs of a row that such a mark is around.
pub(super) fn signs_of(side: &Side, is_meant: impl Fn(&Mark) -> bool) -> Vec<usize> {
    let marks = &side.cut.marks;
    let mut signs = side.signs.clone();
    signs.retain(|&sign| side.marks_around(sign).any(|mark| is_meant(&marks[mark])));
    signs
}

/// The signs of a row that were cut out at these ranges of the note.
fn signs_at(
    side: &Side,
    study: &Study,
    layout: &Page,
    at: RowAt,
    ranges: &[Range<usize>],
) -> Vec<usize> {
    let drawn = layout.rows.get(&at);
    let drawn = drawn.and_then(|row| layout.formulas.get(row.formula));
    let places = study.formulas.get(at.formula).zip(drawn);
    let Some(places) = places.and_then(|(formula, drawn)| places_in(formula, drawn)) else {
        return Vec::new();
    };
    let ranges = ranges.iter().flat_map(places).collect::<Vec<_>>();
    signs_of(side, |mark| ranges.contains(&mark.range))
}

/// The room there is for a thing to come to.
#[derive(Clone, PartialEq)]
struct Room {
    /// The text area of the page, and what of it is in sight.
    text: Bounds<Pixels>,
    seen: Bounds<Pixels>,
    line: Bounds<Pixels>,
    /// The words that point to the thing, or else the line.
    pointing: Bounds<Pixels>,
    /// How far to the right the formulas in sight go.
    widest: Pixels,
}

/// What a card is drawn with.
#[derive(Clone)]
pub(super) struct CardLook {
    pub(super) column: TextColumn,
    pub(super) font: Font,
    pub(super) note_size: Pixels,
    pub(super) words: Hsla,
    pub(super) quiet: Hsla,
    hairline: Hsla,
    paper: Hsla,
}

impl CardLook {
    pub(super) fn new(
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &Window,
        cx: &App,
    ) -> Self {
        let (font, note_size) = text_font(editor, cx);
        let theme = cx.theme().colors();
        Self {
            column: text_column(page, editor, window, cx),
            font,
            note_size,
            words: theme.text,
            quiet: theme.text_muted,
            hairline: theme.border,
            paper: theme.editor_background,
        }
    }

    /// Of the words of a thing.
    fn size(&self, share: f32) -> Pixels {
        self.note_size * (0.92 * share)
    }

    fn line_height(&self, share: f32) -> Pixels {
        self.size(share) * 1.42
    }
}

impl Card {
    /// What is said, `width` wide, without anything around it.
    fn said(&self, share: f32, opacity: f32, look: &CardLook, window: &Window, cx: &App) -> Div {
        let size = look.size(share);
        let words = look.words.opacity(opacity);
        let body = match &self.body {
            Body::Formula(latex) => div()
                .text_size(size)
                .child(display_formula(latex, look.column, words))
                .into_any_element(),
            Body::Text(text) => text.render(
                look.column,
                &look.font,
                size,
                words,
                size * 0.25,
                window,
                cx,
            ),
        };
        let name = self.name.as_ref().map(|name| {
            let size = look.note_size * 0.79;
            let font = look.font.clone().italic();
            let quiet = look.quiet.opacity(opacity);
            div()
                .mt(size * 0.45)
                .text_size(size)
                .line_height(size * 1.35)
                .font(font.clone())
                .child(name.render(look.column, &font, size, quiet, size * 0.25, window, cx))
        });
        div()
            .flex()
            .flex_col()
            .font(look.font.clone())
            .text_size(size)
            .line_height(look.line_height(share))
            .child(body)
            .children(name)
    }

    /// The share of its best size at which it goes into such a room, its height then, and that of
    /// its first line. `None` when it could not be read well any more.
    pub(super) fn fit(
        &self,
        width: Pixels,
        height: Pixels,
        look: &CardLook,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<(f32, Pixels, Pixels)> {
        SIZES.into_iter().find_map(|share| {
            let formula = match &self.body {
                Body::Formula(latex) => {
                    let formula = display_formula(latex, look.column, look.words);
                    let formula = div().text_size(look.size(share)).child(formula);
                    names::measure(formula, None, window, cx)
                }
                Body::Text(_) => size(px(0.), look.line_height(share)),
            };
            let said = self.said(share, 1., look, window, cx).w(width);
            let all = names::measure(said, Some(width), window, cx);
            (formula.width <= width && all.height <= height).then_some((
                share,
                all.height,
                formula.height,
            ))
        })
    }

    /// Beside the text, on the height of what points there; or at the foot of the page, or at its
    /// top when the line is down there. Nothing when there is no room for it.
    fn lay_out(
        group: &[Self],
        room: &Room,
        look: &CardLook,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Laid> {
        let Room {
            text,
            seen,
            line,
            pointing,
            widest,
        } = room;
        let under = seen.bottom() - line.bottom() - px(8.);
        let over = line.top() - seen.top() - px(8.);
        let beside = room_beside(*text, &look.column, *widest);
        // Keep Tab as a way to see them one at a time if they cannot fit together.
        for count in [group.len(), 1].into_iter().take(group.len()) {
            for side in [Where::Beside, Where::Foot, Where::Top] {
                let (left, width, room, gap, pad) = match side {
                    Where::Beside => {
                        let Some((left, width)) = beside else {
                            continue;
                        };
                        (left, width, seen.size.height - EDGE * 2., px(12.), px(0.))
                    }
                    Where::Foot | Where::Top => {
                        let height = if side == Where::Foot { under } else { over };
                        (
                            text.left(),
                            look.column.width,
                            height,
                            px(0.),
                            ABOVE + BELOW,
                        )
                    }
                };
                let each = (room + gap) / count as f32 - gap - pad;
                let fit = group[..count]
                    .iter()
                    .map(|card| card.fit(width, each, look, window, cx));
                let Some(fits) = fit.collect::<Option<Vec<_>>>() else {
                    continue;
                };
                let height = fits
                    .iter()
                    .map(|(_, height, _)| *height + pad + gap)
                    .sum::<Pixels>()
                    - gap;
                let mut top = match side {
                    Where::Beside => (pointing.center().y - fits[0].2 / 2.)
                        .min(seen.bottom() - EDGE - height)
                        .max(seen.top() + EDGE),
                    Where::Foot => seen.bottom() - height,
                    Where::Top => seen.top(),
                };
                let width = if side == Where::Beside {
                    width
                } else {
                    text.size.width
                };
                return fits
                    .into_iter()
                    .map(|(share, height, _)| {
                        let bounds = Bounds::new(point(left, top), size(width, height + pad));
                        top += height + pad + gap;
                        Laid {
                            bounds,
                            side,
                            share,
                        }
                    })
                    .collect();
            }
        }
        Vec::new()
    }

    pub(super) fn element(
        &self,
        laid: Laid,
        opacity: f32,
        look: &CardLook,
        window: &Window,
        cx: &App,
    ) -> Div {
        let said = self.said(laid.share, opacity, look, window, cx);
        if laid.side == Where::Beside {
            return said.w(laid.bounds.size.width);
        }
        let hairline = look.hairline.opacity(opacity);
        div()
            .w_full()
            .h(laid.bounds.size.height)
            .pt(ABOVE)
            .pl(look.column.left)
            .bg(look.paper.opacity(opacity))
            .border_color(hairline)
            .map(|card| match laid.side {
                Where::Top => card.border_b_1(),
                Where::Foot | Where::Beside => card.border_t_1(),
            })
            .child(said.w(look.column.width))
    }
}

impl Laid {
    /// The hairline from the top of the page that a thing beside the text hangs from.
    fn rope(&self, seen: Bounds<Pixels>, color: Hsla, scale: f32) -> Option<Stroke> {
        let foot = self.bounds.top() - px(6.);
        (self.side == Where::Beside && foot - seen.top() > px(12.)).then(|| Stroke::Fill {
            corners: Corners::default(),
            bounds: on_screen(
                Bounds::from_corners(
                    point(self.bounds.left(), seen.top()),
                    point(self.bounds.left() + px(1.), foot),
                ),
                scale,
            ),
            color: color.opacity(0.5),
        })
    }
}
