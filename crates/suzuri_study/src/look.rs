//! The one look of a note and its one clock, the keys that open and close it, and which row it
//! looks at.
//!
//! Space held for a moment opens the look on the row that is meant: the row above comes down
//! and turns into it. A tap turns the page as it did, and where there is nothing to look at the
//! page turns at once. Nothing of the note moves: all is drawn over it, in a layer of its own.

mod carried;
mod cut;
mod draw;
pub(crate) mod elsewhere;
mod figures;
mod leans;
mod page;
mod pieces;
mod reason;
mod row;
mod struck;
pub(crate) mod unknown;
mod words;

use std::{
    any::Any,
    cmp::Ordering,
    collections::{HashMap, HashSet},
    ops::Range,
    path::Path,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use editor::{Addon, Editor, EditorEvent, TextOverlayContext};
use gpui::{
    Action as _, AnyElement, AnyWindowHandle, App, AppContext as _, AvailableSpace, Bounds,
    Context, Corners, DispatchPhase, Div, Entity, Focusable as _, Font, Global, Hsla,
    IntoElement as _, KeyUpEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, SharedString,
    Styled as _, Subscription, Task, WeakEntity, Window, WindowId, canvas, div, point, px, size,
};
use markdown_live_preview::{
    FormulaOnPage, FormulaSizes, FormulaText, LayerElements, LayerOwner, MeantBy, PageLayer,
    RowLine, RowMeant, TextColumn, TextPart, Thing, TintedBox, figures_on_page, formula_sizes,
    formulas_on_page, on_a_click_in_window, page_colors, page_in_sight,
    reading::{WayBack, default_study_row, is_reading, measures::Measures, row_for_study},
    set_layer_formulas, set_page_layer, text_column, text_font, tinted_boxes,
};
use math_render::{MathStyle, MathTheme};
use multi_buffer::ToOffset as _;
use theme::ActiveTheme as _;
use util::ResultExt as _;

#[cfg(test)]
pub(crate) use self::cut::cut;
pub use self::cut::places_in;
pub(crate) use self::page::{has_anything, part_ids};
use self::{
    carried::Carrying,
    cut::{Cutting, cut_of, parts},
    draw::{StudyLayer, colors, faded, milliseconds},
    elsewhere::{FromElsewhere, looked_at},
    figures::{Reading, Shown, figure_shown, figure_targets, light_figure},
    leans::{Leaning, Stage},
    page::{Line, Page, RowPlace, Stop, distance, entries_at, entries_of, nearer},
    reason::InPlace,
    unknown::{Nothing, Silence},
};
use crate::{
    Formula, KeepLook, LookAtRow, NextRow, RowAt, Study,
    figure::{self, Anchor, Figure},
    file::{AFTER_AN_EDIT, follow_folder, second_file_of},
    moves::{
        Colors, Cut, Mark, Plan, Side, Sprite, Stroke, Tie, WHY, logical, mix, quart_out, ramp,
    },
    names::{self, Inks, Laid, Light, Next, Setting, Words},
    paint::{self, Bands, Hole, ROW_DIM},
};

/// About how wide the number of a formula is, with some air before it.
const NUMBER_EM: f32 = 3.;
/// How long Space is held before a look opens; a shorter press turns the page.
pub(crate) const HOLD: Duration = Duration::from_millis(180);
/// How long the page takes to dim, and to come back.
const DIMMING: Duration = Duration::from_millis(250);
pub(crate) const FADING: Duration = Duration::from_millis(150);
/// Tab: how long the row left takes to fade, and when the next one begins.
const FORMER: Duration = Duration::from_millis(120);
const SWITCH: Duration = Duration::from_millis(200);
/// When the formula nearest to where one looks has no row to show, one of another formula is
/// taken if it is within this many lines.
const REACH: f32 = 4.;

/// The last key pressed, and whether the pointer had moved since the one before.
#[derive(Default)]
struct Keys {
    key: String,
    has_pointer_moved: bool,
    pointers: HashMap<WindowId, Point<Pixels>>,
}

impl Global for Keys {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(Keys::default());
    // Before the keymap acts on the key, so that the action knows of both.
    cx.intercept_keystrokes(|event, window, cx| {
        let pointer = window.mouse_position();
        let window = window.window_handle().window_id();
        let keys = cx.global_mut::<Keys>();
        keys.key.clone_from(&event.keystroke.key);
        keys.has_pointer_moved = keys.pointers.insert(window, pointer) != Some(pointer);
    })
    .detach();
    elsewhere::init(cx);
    cx.observe_new(register).detach();
}

fn register(editor: &mut Editor, window: Option<&mut Window>, cx: &mut Context<Editor>) {
    if window.is_none() {
        return;
    }
    let weak = cx.weak_entity();
    editor
        .register_action({
            let weak = weak.clone();
            move |_: &LookAtRow, window, cx| {
                if !act(&weak, cx, |note, cx| note.space_down(window, cx)) {
                    cx.propagate();
                }
            }
        })
        .detach();
    editor
        .register_action({
            let weak = weak.clone();
            move |_: &NextRow, window, cx| {
                if !act(&weak, cx, |note, cx| note.next_row(window, cx)) {
                    cx.propagate();
                }
            }
        })
        .detach();
    editor
        .register_action({
            let weak = weak.clone();
            move |_: &KeepLook, window, cx| {
                if !act(&weak, cx, |note, cx| note.keep(window, cx)) {
                    cx.propagate();
                }
            }
        })
        .detach();
    editor
        .register_action_renderer(move |_, window, cx| {
            elsewhere::follow_page(&weak, window, cx);
            let weak = weak.clone();
            window.on_key_event(move |event: &KeyUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble {
                    act(&weak, cx, |note, cx| {
                        note.key_up(&event.keystroke.key, window, cx);
                        true
                    });
                }
            });
        })
        .detach();
    cx.observe_self(follow).detach();
}

/// Whether the note of this editor took it.
fn act(
    editor: &WeakEntity<Editor>,
    cx: &mut App,
    action: impl FnOnce(&mut NoteStudy, &mut Context<NoteStudy>) -> bool,
) -> bool {
    let note = editor.upgrade().and_then(|editor| {
        let addon = editor.read(cx).addon::<StudyAddon>()?;
        Some(addon.note.clone())
    });
    note.is_some_and(|note| note.update(cx, action))
}

/// Where Space would find an explanation when no row has been chosen or pointed at.
pub fn line_for_study(editor: &Entity<Editor>, window: &Window, cx: &App) -> Option<usize> {
    let note = editor.read(cx).addon::<StudyAddon>()?.note.read(cx);
    let moved = cx.global::<Keys>().has_pointer_moved;
    note.line_meant(None, moved, window, cx).line
}

/// Shows at once what Space held shows, for a layer that has the keys itself and has told a tap
/// from it. Returns whether it shows anything.
pub fn hold_row(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) -> bool {
    act(&editor.downgrade(), cx, |note, cx| {
        note.space_down(window, cx);
        note.held_long_enough(cx);
        let is_looking = matches!(note.key, Key::Looking);
        if !is_looking {
            note.key = Key::Free;
        }
        is_looking
    })
}

/// The key of [`hold_row`] is let go.
pub fn let_go_of_row(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    act(&editor.downgrade(), cx, |note, cx| {
        let key = note.held_key.clone();
        note.key_up(&key, window, cx);
        true
    });
}

pub(crate) struct StudyAddon {
    pub(crate) note: Entity<NoteStudy>,
    is_reading: bool,
}

impl Addon for StudyAddon {
    fn to_any(&self) -> &dyn Any {
        self
    }

    fn to_any_mut(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
}

/// Follows a note into reading mode and out of it. The first time it is read, what studies it
/// is set up.
fn follow(editor: &mut Editor, cx: &mut Context<Editor>) {
    let reading = is_reading(editor);
    let note = if let Some(addon) = editor.addon_mut::<StudyAddon>() {
        if addon.is_reading == reading {
            return;
        }
        addon.is_reading = reading;
        addon.note.clone()
    } else {
        if !reading {
            return;
        }
        let Some(path) = second_file_of(editor, cx) else {
            return;
        };
        let Some(project) = editor.project().cloned() else {
            return;
        };
        let this = cx.entity();
        let note = cx.new(|cx| NoteStudy::new(&this, &project, path, cx));
        editor.register_addon(StudyAddon {
            note: note.clone(),
            is_reading: reading,
        });
        note
    };
    cx.defer(move |cx| note.update(cx, |note, cx| note.set_reading(reading, cx)));
}

/// What is going on with the key that looks.
enum Key {
    Free,
    /// It turned the page, and goes on turning it while it is down.
    Turning,
    /// Down, and not yet for long enough.
    Waiting {
        /// The row that is meant, when there is nothing to show for it, and why.
        silent: Option<(Thing, Silence)>,
        _timer: Task<()>,
    },
    /// Down, with the look open.
    Looking,
    /// Down, and nothing more until it is let go.
    Spent,
}

/// From one value to 0 or 1 at a steady pace, so that turning back never jumps.
#[derive(Clone, Copy)]
struct Presence {
    from: f32,
    since: Instant,
    is_rising: bool,
}

impl Presence {
    fn at(&self, now: Instant) -> f32 {
        let gone = now.saturating_duration_since(self.since).as_secs_f32();
        if self.is_rising {
            (self.from + gone / DIMMING.as_secs_f32()).min(1.)
        } else {
            (self.from - gone / FADING.as_secs_f32()).max(0.)
        }
    }

    fn turn(&mut self, is_rising: bool, now: Instant) {
        *self = Self {
            from: self.at(now),
            since: now,
            is_rising,
        };
    }
}

struct Look {
    /// The line that is looked at.
    stop: Stop,
    /// What of it is shown now.
    stage: Stage,
    /// The move that ends in it, as a place in [`Study::steps`], while that is shown.
    step: Option<usize>,
    /// When it began. `None` while Space has not been down long enough.
    opened: Option<Instant>,
    presence: Presence,
    /// The look stays when the key is let go.
    stays: bool,
    /// Tab has taken it to another line than the one it opened at.
    has_gone_on: bool,
    /// Where the formulas were when it opened; when they are elsewhere the page has moved.
    origins: Option<[Point<Pixels>; 2]>,
    plan: Option<(PlanFor, Rc<Plan>)>,
    bands: Bands,
    former: Option<Former>,
    why: Option<Rc<FormulaText>>,
    /// Where its words stand in the note.
    said: Option<Range<usize>>,
    /// The line under it, where the agent said it.
    by: Option<SharedString>,
    /// The words of the names of the row, by their line in the list.
    words: Rc<HashMap<usize, Words>>,
    /// Set while the names of the row are up.
    naming: Option<Naming>,
    /// Set while what the line leans on is up.
    leaning: Option<Leaning>,
    /// What was last drawn over the dimmed page.
    last: Vec<Stroke>,
}

impl Look {
    fn new(study: &Study, stop: Stop, now: Instant) -> Self {
        let stage = Stage::first(&stop);
        Self {
            stop,
            stage,
            step: stop.step.filter(|_| stage == Stage::Step),
            opened: None,
            presence: Presence {
                from: 0.,
                since: now,
                is_rising: true,
            },
            stays: false,
            has_gone_on: false,
            origins: None,
            plan: None,
            bands: Bands::default(),
            former: None,
            why: None,
            said: None,
            by: None,
            words: Rc::default(),
            naming: (stage == Stage::Names).then(|| Naming::new(None, None, now)),
            leaning: (stage == Stage::Leans).then(|| Leaning::new(study, stop.line)),
            last: Vec::new(),
        }
    }
}

struct Naming {
    /// When they were asked for; `None`: with the look.
    since: Option<Instant>,
    /// Which thing of the row is meant, and which was before.
    lit: Option<usize>,
    before: Option<usize>,
    turned: Instant,
    laid: Option<(NamesFor, Rc<Laid>)>,
    /// What Tab or a click meant last: it is meant again when the pointer goes off.
    chosen: Option<usize>,
    /// Where the mouse can mean a thing, as it was last drawn, in pixels of the screen.
    targets: Vec<(Bounds<f32>, usize)>,
    /// Where the pointer last was, and what it was over.
    pointer: Option<Point<Pixels>>,
    pointing: Option<usize>,
    /// Until the pointer has rested there.
    resting: Option<Task<()>>,
}

/// How long the pointer rests on a thing before it is meant, and off all of them before what was
/// chosen is meant again.
const RESTS: Duration = Duration::from_millis(90);
const GOES: Duration = Duration::from_millis(260);

impl Naming {
    fn new(since: Option<Instant>, lit: Option<usize>, now: Instant) -> Self {
        Self {
            since,
            lit,
            before: None,
            turned: now,
            laid: None,
            chosen: lit,
            targets: Vec::new(),
            pointer: None,
            pointing: None,
            resting: None,
        }
    }

    fn show(&mut self, thing: Option<usize>, now: Instant) {
        if self.lit != thing {
            self.before = self.lit;
            self.lit = thing;
            self.turned = now;
        }
    }

    fn target(&self, position: Point<Pixels>, scale: f32) -> Option<usize> {
        let at = point(position.x.as_f32() * scale, position.y.as_f32() * scale);
        self.targets
            .iter()
            .find(|(bounds, _)| bounds.contains(&at))
            .map(|(_, thing)| *thing)
    }
}

/// What names were laid out for.
#[derive(PartialEq)]
struct NamesFor {
    picture: Bounds<Pixels>,
    seen: Bounds<Pixels>,
    area: Bounds<Pixels>,
    scale: u32,
    formulas: FormulaSizes,
    figure: Option<Bounds<f32>>,
}

/// What a plan was made for.
#[derive(PartialEq)]
struct PlanFor {
    pictures: [Bounds<Pixels>; 2],
    scale: u32,
}

/// The row that Tab left, as it was, on its way out.
struct Former {
    strokes: Vec<Stroke>,
    at: Instant,
    bands: Bands,
    /// A struck row that closes before what is from elsewhere comes. It is drawn instead of the
    /// strokes.
    closing: Option<struck::Struck>,
}

/// What studies one note.
pub(crate) struct NoteStudy {
    pub(crate) editor: WeakEntity<Editor>,
    /// Of its second file.
    pub(crate) path: std::path::PathBuf,
    /// What that says, unless the note has been edited since.
    pub(crate) study: Option<Rc<Study>>,
    whole: Option<Rc<Study>>,
    edge: Option<usize>,
    pub(crate) reading_file: Option<Task<()>>,
    pub(crate) watching: Option<Task<()>>,
    is_reading: bool,
    cuts: HashMap<usize, Cutting>,
    figures: HashMap<Arc<Path>, Reading>,
    key: Key,
    /// The name of the key that is down.
    held_key: String,
    look: Option<Look>,
    /// Said while Space is held on a row that there is nothing to show for.
    nothing: Option<Nothing>,
    leaving: Option<Task<()>>,
    /// Where the reader was before each thing they went to, for Escape.
    ways_back: Vec<WayBack>,
    /// What they went to last, and when, which is lit for a moment.
    arrived: Option<(crate::Place, Instant)>,
    /// What one part of the note hands to the next.
    carrying: Carrying,
    /// What its lines need from another place.
    pub(crate) from_elsewhere: FromElsewhere,
    /// Watches the window while a key is down or a look is open.
    watching_keys: Vec<Subscription>,
    /// The pictures of pieces that the window may hold.
    painted: HashSet<SharedString>,
    window: Option<AnyWindowHandle>,
    /// Where the last frame has something that reaches into the margin, or has a place for it. What
    /// other layers have there keeps clear of that.
    beside: Vec<Bounds<Pixels>>,
    card_at_foot: bool,
    _subscriptions: Vec<Subscription>,
    /// What was last drawn, and what has been thrown away.
    #[cfg(test)]
    pub(crate) drawn: Vec<Stroke>,
    #[cfg(test)]
    pub(crate) reason_at: Option<Bounds<Pixels>>,
    /// Where the names were last put, and what the figure says.
    #[cfg(test)]
    pub(crate) named_at: Vec<Bounds<Pixels>>,
    /// The colours of what the names mean.
    #[cfg(test)]
    pub(crate) named_in: Vec<Hsla>,
    #[cfg(test)]
    pub(crate) said_at: Option<Bounds<Pixels>>,
    #[cfg(test)]
    pub(crate) dropped: Vec<SharedString>,
    /// How often Space was held on a row of which nothing is known.
    #[cfg(test)]
    pub(crate) unknown_held: usize,
    /// Where what a line leans on was last put, and the words of the note that were lit.
    #[cfg(test)]
    pub(crate) card_at: Option<Bounds<Pixels>>,
    #[cfg(test)]
    pub(crate) lit_words: Vec<Bounds<Pixels>>,
    #[cfg(test)]
    pub(crate) lit_formulas: Vec<Bounds<Pixels>>,
    /// Where the reasons of a struck row were last put.
    #[cfg(test)]
    pub(crate) reasons_at: Vec<Bounds<Pixels>>,
    /// Where what is handed to this part was last put.
    #[cfg(test)]
    pub(crate) carried_at: Option<Bounds<Pixels>>,
}

#[cfg(test)]
impl NoteStudy {
    /// The step of the look that is open.
    pub(crate) fn open_step(&self) -> Option<usize> {
        let look = self.look.as_ref()?;
        look.opened.and(look.step)
    }

    /// The row whose names are open, which of its things is meant, and how many there are.
    pub(crate) fn open_names(&self) -> Option<(RowAt, Option<usize>, usize)> {
        let look = self.look.as_ref().filter(|look| look.opened.is_some())?;
        let naming = look.naming.as_ref()?;
        let (_, laid) = naming.laid.as_ref()?;
        Some((look.stop.line.row()?, naming.lit, laid.parts.things.len()))
    }

    pub(crate) fn presence(&self, now: Instant) -> Option<f32> {
        self.look.as_ref().map(|look| look.presence.at(now))
    }

    /// No look, no picture of a piece and no watch on the window.
    pub(crate) fn holds_nothing(&self) -> bool {
        self.look.is_none() && self.painted.is_empty() && self.leaving.is_none()
    }
}

impl NoteStudy {
    fn new(
        editor: &Entity<Editor>,
        project: &Entity<project::Project>,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.subscribe(editor, |note, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    note.edited(cx);
                }
            }),
            cx.observe(editor, |note, editor, cx| note.follow_sheet(&editor, cx)),
            follow_folder(project, cx),
        ];
        cx.on_release(|note, cx| note.throw_away(cx)).detach();
        Self {
            editor: editor.downgrade(),
            path,
            study: None,
            whole: None,
            edge: None,
            reading_file: None,
            watching: None,
            is_reading: false,
            cuts: HashMap::new(),
            figures: HashMap::new(),
            key: Key::Free,
            held_key: String::new(),
            look: None,
            nothing: None,
            leaving: None,
            ways_back: Vec::new(),
            arrived: None,
            carrying: Carrying::default(),
            from_elsewhere: FromElsewhere::default(),
            watching_keys: Vec::new(),
            painted: HashSet::new(),
            window: None,
            beside: Vec::new(),
            card_at_foot: false,
            _subscriptions: subscriptions,
            #[cfg(test)]
            drawn: Vec::new(),
            #[cfg(test)]
            reason_at: None,
            #[cfg(test)]
            named_at: Vec::new(),
            #[cfg(test)]
            named_in: Vec::new(),
            #[cfg(test)]
            said_at: None,
            #[cfg(test)]
            dropped: Vec::new(),
            #[cfg(test)]
            unknown_held: 0,
            #[cfg(test)]
            card_at: None,
            #[cfg(test)]
            lit_words: Vec::new(),
            #[cfg(test)]
            lit_formulas: Vec::new(),
            #[cfg(test)]
            reasons_at: Vec::new(),
            #[cfg(test)]
            carried_at: None,
        }
    }

    fn set_reading(&mut self, is_reading: bool, cx: &mut Context<Self>) {
        self.is_reading = is_reading;
        if is_reading && let Some(editor) = self.editor.upgrade() {
            self.follow_sheet(&editor, cx);
        }
        if is_reading {
            self.open_elsewhere(cx);
        }
        if !is_reading {
            self.stay_here(cx);
            self.carry_nothing(cx);
            self.drop_look(cx);
            self.close_elsewhere();
            self.cuts.clear();
        } else if self.study.is_none() {
            self.read_file(None, cx);
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.study_read(None, cx);
        self.reading_file = None;
        if self.is_reading {
            self.read_file(Some(AFTER_AN_EDIT), cx);
        }
    }

    pub(crate) fn study_read(&mut self, study: Option<Rc<Study>>, cx: &mut Context<Self>) {
        if self.whole == study {
            return;
        }
        self.whole = study;
        self.read_above_sheet(cx);
    }

    fn follow_sheet(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let edge = crate::sheet_edge(editor, cx);
        if self.edge != edge {
            self.edge = edge;
            self.read_above_sheet(cx);
        }
    }

    fn read_above_sheet(&mut self, cx: &mut Context<Self>) {
        let study = match (&self.whole, self.edge, self.editor.upgrade()) {
            (Some(whole), Some(edge), Some(editor)) => {
                let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
                Some(Rc::new(whole.above_sheet(&snapshot.text(), edge)))
            }
            _ => self.whole.clone(),
        };
        self.stay_here(cx);
        self.carry_nothing(cx);
        self.drop_look(cx);
        self.cuts.clear();
        self.figures.clear();
        self.study = study;
        self.look_around_again();
        self.redraw(cx);
    }

    /// What the looks show is taken from all over the note, so while a part of it is kept from
    /// the reader, as during an exam, nothing of it is shown.
    fn is_kept_from_view(&self, cx: &App) -> bool {
        self.editor
            .upgrade()
            .is_none_or(|editor| crate::help_is_blocked(&editor, cx))
    }

    /// Closes all that is open. What was sent away stays away.
    fn close_all(&mut self, cx: &mut Context<Self>) {
        self.stay_here(cx);
        self.put_down_carried(cx);
        self.drop_look(cx);
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.editor.update(cx, |_, cx| cx.notify()).ok();
    }

    /// Returns false when the key is to do what it did before.
    fn space_down(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.key {
            Key::Turning => {
                self.has_read_on(cx);
                return false;
            }
            Key::Waiting { .. } | Key::Looking | Key::Spent => return true,
            Key::Free => {}
        }
        let Some(editor) = self.editor.upgrade() else {
            return false;
        };
        let row = self.row_meant(window, cx);
        let ask = row.is_none() && unknown::asks_row(editor.read(cx), cx).is_some();
        if (self.study.is_none() && row.is_none() && !ask) || self.is_kept_from_view(cx) {
            return false;
        }
        self.window = Some(window.window_handle());
        self.held_key.clone_from(&cx.global::<Keys>().key);
        let is_kept = self.look.as_ref().is_some_and(|look| look.stays);
        if is_kept && self.leaving.is_none() {
            self.leave(cx);
            self.key = Key::Spent;
            return true;
        }
        // While it fades and the pointer rests, the key means the look that is there, but for a row
        // that is chosen.
        let is_chosen = row.as_ref().is_some_and(|row| row.by == MeantBy::Choice);
        let fading = self
            .look
            .as_ref()
            .filter(|look| look.opened.is_some() && !cx.global::<Keys>().has_pointer_moved)
            .filter(|_| !is_chosen)
            .map(|look| look.stop);
        let (own, stop) = match fading {
            Some(stop) => (Some(stop), Some(stop)),
            None => {
                let meant = self.choose_with_elsewhere(row.as_ref(), window, cx);
                (meant.own, meant.stop)
            }
        };
        if self.means_carried(own.as_ref(), row.as_ref(), window, cx) {
            self.drop_look(cx);
            self.prepare_visit();
            self.wait_for_hold(None, window, cx);
            return true;
        }
        let Some(stop) = stop else {
            // Where no row is meant, a held key can still ask about the same row as ?.
            let row = row
                .map(|meant| meant.row)
                .or_else(|| default_study_row(&editor, cx).filter(|_| ask));
            if let Some(row) = row {
                self.drop_look(cx);
                let silence = self.why_silent(&row, &editor, cx);
                self.wait_for_hold(Some((row, silence)), window, cx);
                return true;
            }
            self.watch_keys(window, cx);
            self.key = Key::Turning;
            self.stay_here(cx);
            self.has_read_on(cx);
            return false;
        };
        let now = cx.background_executor().now();
        match &mut self.look {
            // It goes on from where it is.
            Some(look) if look.stop.line == stop.line => {
                look.presence.turn(true, now);
                look.stays = false;
                self.leaving = None;
                self.come_from_elsewhere(cx);
            }
            _ => {
                self.drop_look(cx);
                let Some(study) = self.study.clone() else {
                    return false;
                };
                self.look = Some(Look::new(&study, stop, now));
                self.hang(cx);
            }
        }
        self.wait_for_hold(None, window, cx);
        self.redraw(cx);
        true
    }

    /// Tells a tap from a key that is held.
    fn wait_for_hold(
        &mut self,
        silent: Option<(Thing, Silence)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.watch_keys(window, cx);
        self.key = Key::Waiting {
            silent,
            _timer: cx.spawn(async move |note, cx| {
                cx.background_executor().timer(HOLD).await;
                note.update(cx, |note, cx| note.held_long_enough(cx)).ok();
            }),
        };
    }

    /// Opens a look at what a line leans on besides `thing`, while Space is still held.
    fn look_at_others(&mut self, stop: Stop, thing: usize, cx: &mut Context<Self>) {
        let Some(study) = self.study.clone() else {
            return;
        };
        let now = cx.background_executor().now();
        let mut look = Look::new(&study, stop, now);
        look.stage = Stage::Leans;
        look.step = None;
        look.naming = None;
        look.leaning = Some(Leaning::new(&study, stop.line).without(thing));
        look.opened = Some(now);
        self.look = Some(look);
        self.hang(cx);
    }

    fn choose(&self, has_pointer_moved: bool, window: &Window, cx: &App) -> Option<Stop> {
        let study = self.study.as_ref().filter(|_| self.is_reading)?;
        let editor = self.editor.upgrade()?;
        let page = Page::new(study, &editor, cx);
        let (y, _) = looked_at(page.seen, has_pointer_moved, window);
        let reach = Measures::new(cx).line_height() * REACH;
        page.stop_near(study, &editor, y, reach, cx)
    }

    /// Puts the layer on the note, has the words typeset and the formulas cut.
    fn hang(&mut self, cx: &mut Context<Self>) {
        let (Some(study), Some(editor), Some(look)) = (
            self.study.clone(),
            self.editor.upgrade(),
            self.look.as_mut(),
        ) else {
            return;
        };
        let step = look.step.and_then(|step| study.steps.get(step));
        let reason = words::reason_of(&study, look.stop.line, step, |range| {
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            let words = snapshot.text_for_range(leans::anchors(&snapshot, range));
            words.collect::<String>()
        });
        let words = entries_at(&study, look.stop.line)
            .into_iter()
            .filter_map(|entry| Some((entry, Words::new(study.names.get(entry)?, parts))))
            .collect::<HashMap<_, _>>();
        let why = reason.as_ref().map(|reason| parts(&reason.words));
        look.why = why.map(|why| Rc::new(FormulaText::new(&why)));
        (look.said, look.by) = reason.map_or((None, None), |reason| (reason.said, reason.by));
        look.words = Rc::new(words);
        let line = look.stop.line;
        self.keep_layer(cx);
        let page = Page::new(&study, &editor, cx);
        let leaning = self.look.as_ref().and_then(|look| look.leaning.as_ref());
        let leant_on = leaning.map_or_else(Vec::new, |leaning| leaning.rows(&study, &page));
        let rows = step.map(|step| step.from).into_iter().chain(line.row());
        for row in rows.chain(leant_on) {
            if let Some(place) = page.rows.get(&row)
                && let Some(drawn) = page.formulas.get(place.formula)
            {
                self.start_cut(row.formula, drawn, cx);
            }
        }
        if !part_ids(&study, &entries_at(&study, line)).is_empty() {
            self.read_figures(&study, &editor, cx);
        }
    }

    /// The layer hangs on the note as long as there is something to draw or Escape has something
    /// to do, with all that is typeset for it.
    fn keep_layer(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let is_idle = self.look.is_none() && self.nothing.is_none();
        if is_idle && self.ways_back.is_empty() && self.carrying.is_empty() {
            editor.update(cx, |editor, cx| {
                set_page_layer(editor, LayerOwner::Study, None, cx)
            });
            self.throw_away(cx);
            #[cfg(test)]
            {
                self.carried_at = None;
            }
            return;
        }
        let layer = Rc::new(StudyLayer(cx.weak_entity())) as Rc<dyn PageLayer>;
        let look = self.look.as_ref();
        let leaning = look.and_then(|look| look.leaning.as_ref());
        let closing = look.and_then(|look| look.former.as_ref()?.closing.as_ref());
        let texts = look
            .into_iter()
            .flat_map(|look| {
                let words = look.words.values().flat_map(Words::texts);
                look.why.iter().map(|why| why.as_ref()).chain(words)
            })
            .chain(leaning.into_iter().flat_map(Leaning::texts))
            .chain(closing.into_iter().flat_map(struck::Struck::texts))
            .chain(self.carrying.texts())
            .collect::<Vec<_>>();
        let mut display = leaning.map_or_else(Vec::new, Leaning::formulas);
        display.extend(self.carrying.formulas());
        editor.update(cx, |editor, cx| {
            set_page_layer(editor, LayerOwner::Study, Some(layer), cx);
            set_layer_formulas(editor, LayerOwner::Study, &texts, &display, cx);
        });
    }

    fn held_long_enough(&mut self, cx: &mut Context<Self>) {
        let Key::Waiting { silent, .. } = &mut self.key else {
            return;
        };
        let silent = silent.take();
        self.key = Key::Looking;
        if let Some((row, silence)) = silent {
            #[cfg(test)]
            {
                self.unknown_held += usize::from(silence == Silence::Unknown);
            }
            match silence {
                Silence::Unknown => self.offer_to_ask(&row, unknown::NOTHING, cx),
                Silence::Unshown => self.offer_to_ask(&row, unknown::UNSHOWN, cx),
                Silence::Covered => self.say_nothing(&row, crate::UNDER_SHEET, false, cx),
                Silence::AboveIsOff => self.held_without_above(&row, cx),
            }
            return;
        }
        if self.carrying.is_visiting() {
            self.begin_visit(cx);
            self.redraw(cx);
            return;
        }
        let now = cx.background_executor().now();
        if let Some(look) = &mut self.look
            && look.opened.is_none()
        {
            look.opened = Some(now);
            look.presence = Presence {
                from: 0.,
                since: now,
                is_rising: true,
            };
        }
        self.come_from_elsewhere(cx);
        self.redraw(cx);
    }

    fn key_up(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if key == "enter" {
            self.let_go_of_enter();
        }
        if matches!(self.key, Key::Free) || key != self.held_key {
            return;
        }
        match std::mem::replace(&mut self.key, Key::Free) {
            // A tap turns the page.
            Key::Waiting { .. } => {
                self.stay_here(cx);
                self.drop_visit();
                self.drop_look(cx);
                window.dispatch_action(editor::actions::MovePageDown::default().boxed_clone(), cx);
                self.has_read_on(cx);
            }
            Key::Looking => {
                self.say_no_more(cx);
                self.end_visit(false, cx);
                if self.look.as_ref().is_some_and(|look| !look.stays) {
                    self.leave(cx);
                }
            }
            Key::Free | Key::Turning | Key::Spent => {}
        }
    }

    /// Enter has the look stay, or goes to what the line leans on.
    fn keep(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_open = matches!(self.key, Key::Looking) && self.leaving.is_none();
        if (window.is_window_active() && self.ask_the_agent(window, cx)) || self.stay_at_visit(cx) {
            return true;
        }
        if self.leaving.is_none() {
            // Over a struck row Enter goes to the reason under the pointer, and does nothing
            // anywhere else.
            if let Some(reason) = self.reason_under(window.mouse_position(), window) {
                if let Some(place) = reason {
                    self.go_to(place, window, cx);
                }
                return true;
            }
            if self.go_there(window, cx) || self.go_elsewhere(window, cx) {
                return true;
            }
        }
        match &mut self.look {
            Some(look) if is_open => {
                look.stays = true;
                true
            }
            _ => false,
        }
    }

    /// The next thing of the line that is looked at, or else the next line in sight. The page does
    /// not move.
    fn next_row(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_held = matches!(self.key, Key::Looking);
        if is_held && self.carrying.is_visiting() {
            self.visit_others(cx);
            return true;
        }
        if self.next_from_elsewhere(cx) {
            return true;
        }
        let (Some(study), Some(editor), Some(look)) = (
            self.study.clone(),
            self.editor.upgrade(),
            self.look.as_mut(),
        ) else {
            return false;
        };
        let is_open = look.opened.is_some() && self.leaving.is_none() && (is_held || look.stays);
        if !is_open {
            return false;
        }
        let now = cx.background_executor().now();
        match &mut look.naming {
            Some(naming) => {
                // Until they are laid out it cannot be told how many there are.
                let Some((_, laid)) = &naming.laid else {
                    return true;
                };
                if let Next::Thing(next) = names::after(naming.lit, laid.parts.things.len()) {
                    naming.show(Some(next), now);
                    naming.chosen = Some(next);
                    naming.resting = None;
                    self.redraw(cx);
                    return true;
                }
            }
            None => {
                if look
                    .leaning
                    .as_mut()
                    .is_some_and(|leaning| leaning.next(now))
                {
                    self.redraw(cx);
                    return true;
                }
            }
        }
        let after = look.stage.after(&look.stop);
        // The move has played; the names of its row come to where it stands.
        if look.step.is_some() && after == Some(Stage::Names) {
            look.stage = Stage::Names;
            look.naming = Some(Naming::new(Some(now), Some(0), now));
            self.redraw(cx);
            return true;
        }
        let (stop, stage) = if let Some(stage) = after {
            (look.stop, stage)
        } else {
            let here = look.stop.line.start(&study);
            let page = Page::new(&study, &editor, cx);
            let next = page
                .stops_in_sight(&study, &editor, cx)
                .into_iter()
                .find(|stop| stop.line.start(&study) > here && !stop.is_words_alone());
            let Some(stop) = next else {
                self.first_from_elsewhere(cx);
                return true;
            };
            (stop, Stage::first(&stop))
        };
        // Names that come after something else are gone through at once.
        let first_name = after.map(|_| 0);
        let leaning = look.leaning.as_mut();
        look.former = Some(Former {
            strokes: std::mem::take(&mut look.last),
            at: now,
            bands: look.bands.clone(),
            closing: leaning
                .filter(|_| stage == Stage::Elsewhere)
                .and_then(|leaning| leaning.close(now)),
        });
        look.has_gone_on |= look.stop.line != stop.line;
        look.stop = stop;
        let was_elsewhere = look.stage == Stage::Elsewhere;
        look.stage = stage;
        look.step = stop.step.filter(|_| stage == Stage::Step);
        look.opened = Some(now + SWITCH);
        look.origins = None;
        look.plan = None;
        look.naming = (stage == Stage::Names).then(|| Naming::new(None, first_name, now));
        look.leaning = (stage == Stage::Leans).then(|| Leaning::new(&study, stop.line));
        self.hang(cx);
        self.turn_elsewhere(was_elsewhere, now, cx);
        window.refresh();
        self.redraw(cx);
        true
    }

    /// The pointer moved while a look is open. Resting on a sign, a name or a part of the figure
    /// means it.
    fn pointed(&mut self, position: Point<Pixels>, scale: f32, cx: &mut Context<Self>) {
        let Some(naming) = self.look.as_mut().and_then(|look| look.naming.as_mut()) else {
            return;
        };
        if naming.pointer == Some(position) {
            return;
        }
        naming.pointer = Some(position);
        let over = naming.target(position, scale);
        if naming.pointing == over {
            return;
        }
        naming.pointing = over;
        let wait = if over.is_some() { RESTS } else { GOES };
        naming.resting = Some(cx.spawn(async move |note, cx| {
            cx.background_executor().timer(wait).await;
            note.update(cx, |note, cx| {
                let now = cx.background_executor().now();
                if let Some(naming) = note.look.as_mut().and_then(|look| look.naming.as_mut()) {
                    naming.show(over.or(naming.chosen), now);
                    note.redraw(cx);
                }
            })
            .ok();
        }));
    }

    /// The sign, name or part of the figure at a point.
    fn thing_at(&self, position: Point<Pixels>, scale: f32) -> Option<usize> {
        self.look.as_ref()?.naming.as_ref()?.target(position, scale)
    }

    /// A click on a thing keeps the look, as Enter does.
    fn clicked(&mut self, thing: usize, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(look) = &mut self.look else {
            return;
        };
        let Some(naming) = &mut look.naming else {
            return;
        };
        naming.show(Some(thing), now);
        naming.chosen = Some(thing);
        naming.resting = None;
        look.stays = true;
        self.redraw(cx);
    }

    /// Whether a click there is one for what study has on the page: any click while a look is
    /// open, and one on what is carried to a line. Of what is from elsewhere only the thing
    /// itself takes one.
    fn takes_click(&self, position: Point<Pixels>) -> bool {
        self.look.as_ref().is_some_and(|look| {
            look.opened.is_some()
                && (look.stage != Stage::Elsewhere || self.from_elsewhere.is_at(position))
        }) || self.carrying.takes_click(position)
    }

    /// Escape.
    fn dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        if self.carrying.is_visiting() && matches!(self.key, Key::Waiting { .. } | Key::Looking) {
            self.key = Key::Spent;
            self.end_visit(false, cx);
            return true;
        }
        if self.say_no_more(cx) {
            self.key = Key::Spent;
            return true;
        }
        if self.look.is_none() || self.leaving.is_some() {
            return false;
        }
        if matches!(self.key, Key::Waiting { .. } | Key::Looking) {
            self.key = Key::Spent;
        }
        self.leave(cx);
        true
    }

    /// The look fades away.
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.take_choice_along(cx);
        let now = cx.background_executor().now();
        let lasts = self.leave_elsewhere(cx).max(FADING);
        match &mut self.look {
            Some(look) if look.opened.is_some() => {
                look.stays = false;
                look.presence.turn(false, now);
                self.leaving = Some(cx.spawn(async move |note, cx| {
                    cx.background_executor().timer(lasts).await;
                    note.update(cx, |note, cx| note.drop_look(cx)).ok();
                }));
                self.redraw(cx);
            }
            _ => self.drop_look(cx),
        }
    }

    /// Takes the look off the page at once.
    fn drop_look(&mut self, cx: &mut Context<Self>) {
        self.leaving = None;
        if matches!(self.key, Key::Waiting { .. } | Key::Looking) {
            self.key = Key::Spent;
        }
        self.drop_nothing(cx);
        self.drop_from_elsewhere(cx);
        if self.look.take().is_none() {
            return;
        }
        #[cfg(test)]
        self.drawn.clear();
        self.keep_layer(cx);
        self.throw_away(cx);
    }

    /// The window drops the pictures once no frame shows them.
    fn throw_away(&mut self, cx: &mut App) {
        if self.painted.is_empty() {
            return;
        }
        let names = self.painted.drain().collect::<Vec<_>>();
        #[cfg(test)]
        self.dropped.extend(names.iter().cloned());
        let Some(window) = self.window else {
            return;
        };
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, _| window.drop_svgs(&names))
                .log_err();
        });
    }

    /// A look and a held key end when the window loses the keys.
    fn watch_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let focus = editor.read(cx).focus_handle(cx);
        self.watching_keys = vec![
            cx.observe_window_activation(window, |note, window, cx| {
                if !window.is_window_active() {
                    note.lose_keys(cx);
                }
            }),
            cx.on_focus_out(&focus, window, |note, _, _, cx| note.lose_keys(cx)),
        ];
    }

    fn lose_keys(&mut self, cx: &mut Context<Self>) {
        self.key = Key::Free;
        self.say_no_more(cx);
        self.end_visit(false, cx);
        if self.look.is_some() && self.leaving.is_none() {
            self.leave(cx);
        }
    }

    /// The page moved under the look, or a row of it is gone from the page.
    fn drop_after_drawing(&self, window: &mut Window, cx: &mut Context<Self>) {
        let note = cx.entity();
        window.defer(cx, move |_, cx| {
            note.update(cx, |note, cx| note.drop_look(cx));
        });
    }
}
