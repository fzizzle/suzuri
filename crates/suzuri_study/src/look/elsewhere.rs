//! What a line needs from another place than its note's own file: another part of Suzuri finds it,
//! has it ready before anybody asks and draws it. A look goes through it after all that the note's
//! own file says. What is not ready when the key goes down does not come while it is held, and
//! where nothing is ready Space does what it would do without it: it answers from the note's own
//! file alone, and where that has nothing and no row is meant, the page turns. Where Claude can be
//! asked, such a held key answers for the row that ? would ask about, and only a tap turns the page.

use markdown_live_preview::{on_a_click_in_window, reading::show_text};

use super::{
    leans::{CardLook, Lit, anchors, bounds_of_line, in_page},
    *,
};
use crate::Place;

/// How long the page and the pointer have to rest before what the line there needs is made ready.
const RESTED: Duration = Duration::from_millis(120);

/// Another part of Suzuri that has things for the lines of one note.
pub trait Elsewhere: 'static {
    /// Another number whenever it may know more of the note, or something else, than before.
    fn revision(&self, cx: &App) -> usize;

    /// The nearest line of the note that needs something, at most `reach` away from a height of
    /// the window. As bytes of the note.
    fn line_near(&self, y: Pixels, reach: Pixels, cx: &App) -> Option<Range<usize>>;

    /// Has ready what the line at this place needs, or without one what the next lines may need.
    /// Nothing waits for it.
    fn prepare(&self, line: Option<usize>, window: &mut Window, cx: &mut App);

    /// The key goes down at a line. Tells how many things are ready for it, which are all that
    /// come until it is let go.
    fn hold(&self, line: usize, cx: &mut App) -> usize;

    /// Shows one of these things instead of the one before, or none. Tells how long that takes.
    fn show(&self, thing: Option<usize>, cx: &mut App) -> Duration;

    /// Takes all of it off the page at once.
    fn drop_all(&self, cx: &mut App);

    /// The arrow keys, for a thing that is longer than the window. 1 is down.
    fn scroll(&self, direction: f32, cx: &mut App);

    /// Where the line is in the window, as long as it is in sight.
    fn bounds(&self, cx: &App) -> Option<Bounds<Pixels>>;

    /// Draws what is shown, coming or going, with the whole text area to itself. The rest of the
    /// page is dimmed already.
    fn draw(
        &self,
        page: &TextOverlayContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement>;

    /// Whether the thing that is shown was drawn at a point of the window.
    fn is_at(&self, position: Point<Pixels>) -> bool;

    /// Goes to the thing that is shown. Gives the place if it is in this note, and opens anything
    /// else by itself.
    fn go(&self, window: &mut Window, cx: &mut App) -> Option<Range<usize>>;
}

type Open = Rc<dyn Fn(&Entity<Editor>, &mut App) -> Option<Rc<dyn Elsewhere>>>;

#[derive(Default)]
struct Other {
    open: Option<Open>,
    /// The note in which something from elsewhere is shown.
    shown_in: WeakNote,
}

type WeakNote = Option<WeakEntity<NoteStudy>>;

impl Global for Other {}

/// `open` is asked once for each note that is read.
pub fn look_elsewhere(
    cx: &mut App,
    open: impl Fn(&Entity<Editor>, &mut App) -> Option<Rc<dyn Elsewhere>> + 'static,
) {
    cx.default_global::<Other>().open = Some(Rc::new(open));
}

pub(super) fn init(cx: &mut App) {
    // The arrows have no action of their own here: they move the note as long as nothing from
    // elsewhere is shown.
    cx.intercept_keystrokes(|event, _, cx| {
        let direction = match event.keystroke.key.as_str() {
            "up" => -1.,
            "down" => 1.,
            _ => return,
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        let shown_in = cx.try_global::<Other>();
        let shown_in = shown_in.and_then(|other| other.shown_in.as_ref()?.upgrade());
        if shown_in
            .is_some_and(|note| note.update(cx, |note, cx| note.scroll_elsewhere(direction, cx)))
        {
            cx.stop_propagation();
        }
    })
    .detach();
}

/// Called whenever the page is painted: it may be at another place now.
pub(super) fn follow_page(editor: &WeakEntity<Editor>, window: &mut Window, cx: &mut App) {
    let look_around = {
        let editor = editor.clone();
        move |window: &mut Window, cx: &mut App| {
            act(&editor, cx, |note, cx| {
                note.look_around(window, cx);
                true
            });
        }
    };
    window.on_mouse_event({
        let look_around = look_around.clone();
        move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                look_around(window, cx);
            }
        }
    });
    // Only after the frame it is known where everything is.
    window.defer(cx, look_around);
}

/// What decides which line the key would mean.
#[derive(Clone, PartialEq)]
struct Rest {
    seen: Bounds<Pixels>,
    scrolled: Point<f64>,
    y: Pixels,
    is_pointed: bool,
    /// Where the chosen row begins. The pointer decides nothing then.
    chosen: Option<multi_buffer::Anchor>,
    ink: Hsla,
    revision: usize,
}

#[derive(Default)]
pub(crate) struct FromElsewhere {
    pub(super) source: Option<Rc<dyn Elsewhere>>,
    /// What it was made ready for last.
    rested: Option<Rest>,
    resting: Option<Task<()>>,
    /// Which thing is shown, or was last.
    thing: usize,
    /// How many there are while the key is down.
    count: usize,
    /// Until a struck row has closed.
    coming: Option<Task<()>>,
}

impl FromElsewhere {
    pub(crate) fn is_there(&self) -> bool {
        self.source.is_some()
    }

    /// Whether the thing that is shown was drawn at a point of the window.
    pub(super) fn is_at(&self, position: Point<Pixels>) -> bool {
        self.source
            .as_ref()
            .is_some_and(|source| source.is_at(position))
    }
}

/// A line that only something from elsewhere is for.
fn line_elsewhere(offset: usize) -> Stop {
    Stop {
        line: Line::Elsewhere(offset),
        step: None,
        words: false,
        leans: false,
        names: false,
        elsewhere: true,
    }
}

impl NoteStudy {
    pub(super) fn open_elsewhere(&mut self, cx: &mut Context<Self>) {
        let open = cx
            .try_global::<Other>()
            .and_then(|other| other.open.clone());
        self.from_elsewhere = FromElsewhere {
            source: open
                .zip(self.editor.upgrade())
                .and_then(|(open, editor)| open(&editor, cx)),
            ..FromElsewhere::default()
        };
        self.redraw(cx);
    }

    pub(super) fn close_elsewhere(&mut self) {
        self.from_elsewhere = FromElsewhere::default();
    }

    /// The second file says something else now.
    pub(super) fn look_around_again(&mut self) {
        self.from_elsewhere.rested = None;
    }

    // --- Before the key goes down ---

    fn rest(&self, window: &Window, cx: &mut App) -> Option<Rest> {
        let source = self.from_elsewhere.source.as_ref()?;
        if !self.is_reading || self.look.is_some() {
            return None;
        }
        let editor = self.editor.upgrade()?;
        let seen = page_in_sight(&editor, cx)?;
        let before = cx
            .global::<Keys>()
            .pointers
            .get(&window.window_handle().window_id());
        let has_moved = before != Some(&window.mouse_position());
        let chosen = self.chosen_at(cx);
        let (y, is_pointed) = looked_at(seen, has_moved && chosen.is_none(), window);
        Some(Rest {
            seen,
            y,
            is_pointed,
            chosen,
            revision: source.revision(cx),
            ink: cx.theme().colors().text,
            scrolled: editor.update(cx, |editor, cx| editor.scroll_position(cx)),
        })
    }

    fn look_around(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.from_elsewhere.resting.is_some() {
            return;
        }
        let Some(mut before) = self.rest(window, cx) else {
            return;
        };
        if self.from_elsewhere.rested.as_ref() == Some(&before) {
            return;
        }
        self.from_elsewhere.resting = Some(cx.spawn_in(window, async move |note, cx| {
            loop {
                cx.background_executor().timer(RESTED).await;
                // Nothing is drawn by the note itself, so that it has no window of its own.
                let is_moving = cx.update(|window, cx| {
                    note.update(cx, |note, cx| {
                        let now = note.rest(window, cx);
                        if let Some(now) = &now
                            && *now != before
                        {
                            before = now.clone();
                            return true;
                        }
                        note.from_elsewhere.resting = None;
                        if now.is_some() {
                            note.from_elsewhere.rested = now;
                            note.make_ready(window, cx);
                        }
                        false
                    })
                });
                if !matches!(is_moving, Ok(Ok(true))) {
                    break;
                }
            }
        }));
    }

    fn make_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.from_elsewhere.source.clone() else {
            return;
        };
        let has_moved = self
            .from_elsewhere
            .rested
            .as_ref()
            .is_some_and(|rest| rest.is_pointed);
        let row = self.row_meant(window, cx);
        let meant = self.line_meant(row.as_ref(), has_moved, window, cx);
        source.prepare(meant.line, window, cx);
    }

    // --- Which line ---

    /// The line that the key means: what the note's own file has there, and whether something from
    /// elsewhere is ready for it.
    pub(super) fn choose_with_elsewhere(
        &mut self,
        row: Option<&RowMeant>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Meant {
        let has_moved = cx.global::<Keys>().has_pointer_moved;
        let mut meant = self.line_meant(row, has_moved, window, cx);
        self.from_elsewhere.count = 0;
        if let (Some(source), Some(line)) = (self.from_elsewhere.source.clone(), meant.line) {
            self.from_elsewhere.count = source.hold(line, cx);
        }
        self.from_elsewhere.thing = 0;
        if self.from_elsewhere.count > 0 {
            match &mut meant.stop {
                Some(stop) if meant.is_own => stop.elsewhere = true,
                stop => *stop = meant.line.map(line_elsewhere),
            }
        }
        meant
    }

    /// Of a row that is meant only what is in it counts. Without one, what the note's own file has
    /// is meant from some lines away, as ever, unless the pointer is right on another line. Farther
    /// away the line itself is meant.
    pub(super) fn line_meant(
        &self,
        row: Option<&RowMeant>,
        has_pointer_moved: bool,
        window: &Window,
        cx: &App,
    ) -> Meant {
        let own = match row {
            Some(row) => self.stop_in(row, window, cx),
            None => self.choose(has_pointer_moved, window, cx),
        };
        let start = own
            .zip(self.study.as_ref())
            .map(|(stop, study)| stop.line.start(study));
        let mut meant = Meant {
            own,
            stop: own,
            line: start,
            is_own: true,
        };
        let (Some(source), Some(study), Some(editor)) = (
            self.from_elsewhere
                .source
                .as_ref()
                .filter(|_| self.is_reading),
            self.study.as_ref(),
            self.editor.upgrade(),
        ) else {
            return meant;
        };
        if let Some(row) = row {
            if own.is_none() {
                meant.line = self.line_elsewhere_in(row, source.as_ref(), window, cx);
                meant.is_own = false;
            }
            return meant;
        }
        let Some(seen) = page_in_sight(&editor, cx) else {
            return meant;
        };
        let (y, is_pointed) = looked_at(seen, has_pointer_moved, window);
        let reach = Measures::new(cx).line_height() * REACH;
        let away = own.filter(|stop| !stop.is_words_alone()).and_then(|stop| {
            let page = Page::new(study, &editor, cx);
            let bounds = bounds_of_line(stop.line, study, &page, &editor, cx)?;
            Some(px(distance(bounds, y).0))
        });
        let found = if away.is_none_or(|away| away > reach) {
            source.line_near(y, if is_pointed { px(0.) } else { reach }, cx)
        } else if is_pointed && away.is_some_and(|away| away > px(0.)) {
            source.line_near(y, px(0.), cx)
        } else {
            None
        };
        if let Some(found) = found
            && !start.is_some_and(|start| (found.start..=found.end).contains(&start))
        {
            meant.line = Some(found.start);
            meant.is_own = false;
        }
        meant
    }

    // --- While it is held ---

    fn is_elsewhere(&self) -> bool {
        self.look
            .as_ref()
            .is_some_and(|look| look.stage == Stage::Elsewhere && look.opened.is_some())
    }

    fn show_from_elsewhere(&mut self, thing: Option<usize>, cx: &mut Context<Self>) -> Duration {
        let Some(source) = self.from_elsewhere.source.clone() else {
            return Duration::ZERO;
        };
        self.from_elsewhere.coming = None;
        if let Some(thing) = thing {
            self.from_elsewhere.thing = thing;
            cx.default_global::<Other>().shown_in = Some(cx.weak_entity());
        }
        let lasts = source.show(thing, cx);
        self.redraw(cx);
        lasts
    }

    /// Comes, or comes back on its way out, if the look is at it.
    pub(super) fn come_from_elsewhere(&mut self, cx: &mut Context<Self>) {
        if self.is_elsewhere() {
            self.show_from_elsewhere(Some(self.from_elsewhere.thing), cx);
        }
    }

    /// Goes, and tells how long the look has to stay for that.
    pub(super) fn leave_elsewhere(&mut self, cx: &mut Context<Self>) -> Duration {
        if self.is_elsewhere() {
            self.show_from_elsewhere(None, cx)
        } else {
            Duration::ZERO
        }
    }

    pub(super) fn drop_from_elsewhere(&mut self, cx: &mut Context<Self>) {
        self.from_elsewhere.coming = None;
        if let Some(source) = self.from_elsewhere.source.clone()
            && self.look.is_some()
        {
            source.drop_all(cx);
        }
    }

    /// Tab, as long as there is another thing from elsewhere for this line.
    pub(super) fn next_from_elsewhere(&mut self, cx: &mut Context<Self>) -> bool {
        let is_open = self.leaving.is_none()
            && (matches!(self.key, Key::Looking)
                || self.look.as_ref().is_some_and(|look| look.stays));
        let next = self.from_elsewhere.thing + 1;
        if !is_open || !self.is_elsewhere() || next >= self.from_elsewhere.count {
            return false;
        }
        self.show_from_elsewhere(Some(next), cx);
        true
    }

    /// Tab, with no other line to go on to.
    pub(super) fn first_from_elsewhere(&mut self, cx: &mut Context<Self>) {
        if self.is_elsewhere() {
            self.show_from_elsewhere(Some(0), cx);
        }
    }

    /// The look has just turned to something else.
    pub(super) fn turn_elsewhere(
        &mut self,
        was_elsewhere: bool,
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        let opened = if self.is_elsewhere() {
            self.from_elsewhere.thing = 0;
            let former = self.look.as_ref().and_then(|look| look.former.as_ref());
            if former.is_some_and(|former| former.closing.is_some()) && !cx.reduce_motion() {
                // The line sets out from where its signs stand in the note.
                self.from_elsewhere.coming = Some(cx.spawn(async move |note, cx| {
                    cx.background_executor().timer(FORMER).await;
                    note.update(cx, |note, cx| note.come_from_elsewhere(cx))
                        .ok();
                }));
            } else {
                self.come_from_elsewhere(cx);
            }
            now
        } else if was_elsewhere {
            let lasts = self.show_from_elsewhere(None, cx);
            now + lasts.max(SWITCH)
        } else {
            return;
        };
        if let Some(look) = &mut self.look {
            look.opened = Some(opened);
        }
    }

    fn scroll_elsewhere(&mut self, direction: f32, cx: &mut Context<Self>) -> bool {
        let Some(source) = self.from_elsewhere.source.clone() else {
            return false;
        };
        if !self.is_elsewhere() || self.leaving.is_some() {
            return false;
        }
        source.scroll(direction, cx);
        self.redraw(cx);
        true
    }

    /// Enter. Returns false if nothing from elsewhere is shown.
    pub(super) fn go_elsewhere(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.from_elsewhere.coming.is_some() {
            self.come_from_elsewhere(cx);
        }
        let source = self
            .from_elsewhere
            .source
            .clone()
            .filter(|_| self.is_elsewhere());
        let (Some(source), Some(editor)) = (source, self.editor.upgrade()) else {
            return false;
        };
        let place = source.go(window, cx);
        if let Some(range) = &place {
            let way_back = editor.update(cx, |editor, cx| {
                let snapshot = editor.buffer().read(cx).snapshot(cx);
                let way_back = WayBack::take(editor, window, cx);
                show_text(editor, anchors(&snapshot, range).start, window, cx);
                way_back
            });
            self.ways_back.push(way_back);
        }
        self.drop_look(cx);
        self.arrived = place.map(|range| (Place::Text(range), cx.background_executor().now()));
        true
    }

    // --- Drawing ---

    /// The page around the line dims, as it does for everything else.
    pub(super) fn draw_around(
        &mut self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        let nothing = LayerElements::default();
        let line = self
            .from_elsewhere
            .source
            .as_ref()
            .and_then(|source| source.bounds(cx));
        let Some(look) = &mut self.look else {
            return nothing;
        };
        let has_moved = |line: Bounds<Pixels>| {
            look.origins
                .is_some_and(|[before, _]| (before.y - line.origin.y).abs() > px(0.5))
        };
        let Some(line) = line.filter(|line| !has_moved(*line)) else {
            self.drop_after_drawing(window, cx);
            return nothing;
        };
        look.origins = Some([line.origin; 2]);
        let now = cx.background_executor().now();
        let scale = window.scale_factor();
        let presence = look.presence.at(now);
        let at = |y: Pixels| (y.as_f32() * scale).round();
        look.bands = Bands(vec![(
            at(line.top() - px(2.)),
            at(line.bottom() + px(2.)),
            0.,
        )]);
        look.former
            .take_if(|former| now.saturating_duration_since(former.at) >= SWITCH);
        let turned = look.former.as_ref().map_or(1., |former| {
            now.saturating_duration_since(former.at).as_secs_f32() / SWITCH.as_secs_f32()
        });
        let study = self.study.clone();
        let study = study.as_deref();
        let layout = study.map(|study| Page::new(study, editor, cx));
        let boxes = tinted_boxes(editor, cx);
        let mut lit = Lit::default();
        let mut reasons = Vec::new();
        if let Some(former) = &mut look.former
            && let Some((study, layout)) = study.zip(layout.as_ref())
        {
            former.closing.take_if(|struck| struck.is_gone(now));
            if let Some(struck) = &mut former.closing {
                former.strokes.clear();
                let looks = CardLook::new(page, editor, window, cx);
                let (is_leaving, seen) = (self.leaving.is_some(), layout.seen);
                let drawn = struck.draw(presence, is_leaving, seen, &boxes, &looks, window, cx);
                lit.strokes = drawn.strokes;
                reasons = drawn.reasons;
                if let Some((at, pieces)) = struck.next_in_sight(layout) {
                    let accent = cx.theme().colors().text_accent;
                    lit.add_rest(
                        at, pieces, drawn.lit, study, &self.cuts, layout, scale, accent,
                    );
                }
            }
        }
        let before = look.former.as_ref();
        // The line itself is clear from the first frame on. It would grow dark for a moment if its
        // signs that are drawn over it went out faster than what hides it.
        let bands_before = before.map(|former| {
            let line = look.bands.0.iter().copied();
            Bands(former.bands.0.iter().copied().chain(line).collect())
        });
        let mut strokes = paint::dim(
            page.text_bounds.map(|value| value.as_f32() * scale),
            bands_before.as_ref().unwrap_or(&look.bands),
            &look.bands,
            turned,
            1. - (1. - presence) * (1. - presence),
            &boxes,
            scale,
            cx.theme().colors().editor_background,
            &[],
            &[],
        );
        strokes.append(&mut lit.strokes);
        if let Some(former) = before {
            let gone = now.saturating_duration_since(former.at).as_secs_f32();
            let left = (1. - gone / FORMER.as_secs_f32()).max(0.);
            strokes.extend(faded(former.strokes.clone(), left * presence));
        }
        if presence < 1. || self.leaving.is_some() || look.former.is_some() {
            window.request_animation_frame();
        }
        look.last.clear();
        self.remember_pictures(&strokes);
        #[cfg(test)]
        self.drawn.clone_from(&strokes);
        lit.strokes = strokes;
        let over_page = div()
            .relative()
            .w(page.text_bounds.size.width)
            .h(page.text_bounds.size.height)
            .child(lit.painted().size_full())
            .children(layout.map(|layout| in_page(page.text_bounds, layout.seen, reasons)));
        LayerElements {
            over_page: Some(over_page.into_any_element()),
            foot: None,
        }
    }

    /// Lays what is from elsewhere over everything else, also while it still goes.
    pub(super) fn with_elsewhere(
        &mut self,
        under: LayerElements,
        page: &TextOverlayContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        let Some(source) = self
            .from_elsewhere
            .source
            .clone()
            .filter(|_| self.look.is_some())
        else {
            return under;
        };
        let Some(over) = source.draw(page, window, cx) else {
            return under;
        };
        // The line and what is beside it take the whole page.
        self.beside.push(page.text_bounds);
        let note = cx.weak_entity();
        let is_listening = self.is_elsewhere() && self.leaving.is_none();
        let thing = self.from_elsewhere.thing;
        // A click on the thing goes there, and one beside it sends the look away.
        let listening = canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                if !is_listening {
                    return;
                }
                on_a_click_in_window(
                    note.entity_id(),
                    window,
                    move |position, _, _| Some(((thing, source.is_at(position)), true)),
                    move |(_, is_on_it), _, window, cx| {
                        note.update(cx, |note, cx| {
                            if is_on_it {
                                note.go_elsewhere(window, cx);
                            } else {
                                note.dismiss(cx);
                            }
                        })
                        .log_err();
                    },
                );
            },
        );
        LayerElements {
            over_page: Some(
                div()
                    .relative()
                    .w(page.text_bounds.size.width)
                    .h(page.text_bounds.size.height)
                    .children(
                        under
                            .over_page
                            .map(|under| div().absolute().inset_0().child(under)),
                    )
                    .child(listening.absolute().inset_0())
                    .child(div().absolute().inset_0().child(over))
                    .into_any_element(),
            ),
            foot: under.foot,
        }
    }
}

/// The line that the key means.
pub(super) struct Meant {
    /// What the note's own file alone has there.
    pub(super) own: Option<Stop>,
    pub(super) stop: Option<Stop>,
    /// Where it begins, as bytes of the note.
    pub(super) line: Option<usize>,
    /// The line is the one of `own`.
    is_own: bool,
}

/// The height of the window that is meant, and whether the pointer means it.
pub(super) fn looked_at(seen: Bounds<Pixels>, has_moved: bool, window: &Window) -> (Pixels, bool) {
    let pointer = window.mouse_position();
    if has_moved && seen.contains(&pointer) {
        (pointer.y, true)
    } else {
        (seen.center().y, false)
    }
}
