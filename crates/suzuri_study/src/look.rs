//! The one look of a note and its one clock, the keys that open and close it, and which row it
//! looks at.
//!
//! Space held for a moment opens the look on the row that is meant: the row above comes down
//! and turns into it. A tap turns the page as it did, and where there is nothing to look at the
//! page turns at once. Nothing of the note moves: all is drawn over it, in a layer of its own.

mod carried;
pub(crate) mod elsewhere;
mod leans;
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

use self::{
    carried::Carrying,
    elsewhere::{FromElsewhere, looked_at},
    leans::{Leaning, Stage},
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

/// A figure that is read when first it is in sight of a look, and kept while the note stays as it
/// is. It is read again when a look opens on it after the file was saved anew.
struct Reading {
    /// `None` until it is read, or when it cannot be.
    figure: Option<Arc<Figure>>,
    /// When the file that was read had last been changed.
    changed: Option<SystemTime>,
    _task: Task<()>,
}

/// The figure that the names of a row speak of.
struct Shown {
    figure: Arc<Figure>,
    /// In whole pixels of the screen.
    picture: Bounds<f32>,
    /// What tells its pictures from those of another reading of it.
    name: String,
}

struct Cutting {
    source: SharedString,
    /// `None` while it is being cut.
    cut: Option<Option<Arc<Cut>>>,
    _task: Task<()>,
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

/// What a look is at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Row(RowAt),
    /// A line of text: that of this place in [`Study::leans`], the first one of it.
    Text(usize),
    /// A line that begins at this byte of the note, of which its own file says nothing.
    Elsewhere(usize),
}

impl Line {
    fn row(self) -> Option<RowAt> {
        match self {
            Line::Row(at) => Some(at),
            Line::Text(_) | Line::Elsewhere(_) => None,
        }
    }

    /// Where it starts in the note.
    fn start(self, study: &Study) -> usize {
        let place = match self {
            Line::Row(at) => crate::Place::Row(at),
            Line::Text(lean) => match study.leans.get(lean) {
                Some(lean) => lean.line.clone(),
                None => return 0,
            },
            Line::Elsewhere(start) => return start,
        };
        place.range(&study.formulas).start
    }
}

/// A line there is something to look at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stop {
    line: Line,
    /// The move that ends in it.
    step: Option<usize>,
    /// There are words for it that no move goes with.
    words: bool,
    /// It leans on something.
    leans: bool,
    /// It has signs with names.
    names: bool,
    /// It needs something from another place, which is ready.
    elsewhere: bool,
}

impl Stop {
    /// Its words are all there is. Most formulas have some, so they only count for a row that is
    /// meant, or where nothing else is near. Tab passes them by.
    fn is_words_alone(&self) -> bool {
        self.words && self.step.is_none() && !self.leans && !self.names && !self.elsewhere
    }
}

/// Whether a line of the list has anything to say about its sign.
fn says(name: &crate::Name) -> bool {
    !name.means.is_empty() || name.value.is_some() || name.sub.is_some() || name.fig.is_some()
}

/// The lines of the list that have something to say in a line of the note, each once.
fn entries_at(study: &Study, line: Line) -> Vec<usize> {
    line.row().map_or_else(Vec::new, |at| entries_of(study, at))
}

/// The lines of the list that have something to say in a row, each once.
fn entries_of(study: &Study, at: RowAt) -> Vec<usize> {
    let mut entries = study
        .formulas
        .get(at.formula)
        .and_then(|formula| formula.rows.get(at.row))
        .into_iter()
        .flat_map(|row| &row.marks)
        .filter_map(|mark| mark.entry)
        .filter(|&entry| study.names.get(entry).is_some_and(says))
        .collect::<Vec<_>>();
    entries.sort_unstable();
    entries.dedup();
    entries
}

/// Whether a second file gives anything to look at.
pub(crate) fn has_anything(study: &Study) -> bool {
    !study.steps.is_empty()
        || !study.leans.is_empty()
        || study.formulas.iter().enumerate().any(|(formula, read)| {
            (0..read.rows.len()).any(|row| {
                let at = RowAt { formula, row };
                !entries_of(study, at).is_empty() || words::has_words(study, at)
            })
        })
}

/// The part of a figure that each of these lines of the list speaks of. One that two of them claim
/// is quiet.
pub(crate) fn part_ids(study: &Study, entries: &[usize]) -> HashMap<usize, String> {
    let claimed = entries
        .iter()
        .filter_map(|&entry| Some((entry, study.names.get(entry)?.fig.clone()?)))
        .collect::<Vec<_>>();
    claimed
        .iter()
        .filter(|(_, id)| claimed.iter().filter(|(_, other)| other == id).count() == 1)
        .cloned()
        .collect()
}

/// Of the figures in sight, the one that has most of the parts `ids` speak of, and of those
/// with as many the one nearest to `row`.
fn figure_shown(
    figures: &HashMap<Arc<Path>, Reading>,
    editor: &Entity<Editor>,
    ids: &HashMap<usize, String>,
    row: Bounds<Pixels>,
    scale: f32,
    cx: &App,
) -> Option<Shown> {
    if ids.is_empty() {
        return None;
    }
    figures_on_page(editor, cx)
        .into_iter()
        .filter(|figure| figure.seen.intersects(&figure.picture))
        .filter_map(|figure| {
            let read = figures.get(&figure.file)?.figure.clone()?;
            let parts = ids.values().filter(|id| read.parts.contains_key(*id));
            let count = parts.count();
            let away = (figure.picture.center().y - row.center().y).abs();
            (count > 0).then_some((count, away, figure, read))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.as_f32().total_cmp(&a.1.as_f32())))
        .map(|(_, _, shown, figure)| {
            let at = |value: Pixels| (value.as_f32() * scale).round();
            Shown {
                name: format!(
                    "study-figure:{}:{:p}",
                    shown.file.display(),
                    Arc::as_ptr(&figure)
                ),
                figure,
                picture: Bounds::from_corners(
                    point(at(shown.picture.left()), at(shown.picture.top())),
                    point(at(shown.picture.right()), at(shown.picture.bottom())),
                ),
            }
        })
}

/// Where the rows of a note's formulas are on the page.
struct Page {
    formulas: Vec<FormulaOnPage>,
    rows: HashMap<RowAt, RowPlace>,
    seen: Bounds<Pixels>,
}

#[derive(Clone, Copy)]
struct RowPlace {
    /// In [`Page::formulas`].
    formula: usize,
    /// Which of the rows of that picture it is.
    index: usize,
    bounds: Bounds<Pixels>,
}

impl Page {
    fn new(study: &Study, editor: &Entity<Editor>, cx: &App) -> Self {
        let formulas = formulas_on_page(editor, cx);
        let seen = page_in_sight(editor, cx).unwrap_or_default();
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let mut rows = HashMap::new();
        for (at, drawn) in formulas.iter().enumerate() {
            let fences =
                drawn.range.start.to_offset(&snapshot).0..drawn.range.end.to_offset(&snapshot).0;
            let Some((formula, read)) = study.formulas.iter().enumerate().find(|(_, read)| {
                read.display && fences.start <= read.range.start && read.range.end <= fences.end
            }) else {
                continue;
            };
            let written = read
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| !row.range.is_empty())
                .map(|(row, _)| RowAt { formula, row })
                .collect::<Vec<_>>();
            if drawn.rows.is_empty() {
                if let [only] = written.as_slice() {
                    let place = RowPlace {
                        formula: at,
                        index: 0,
                        bounds: drawn.picture,
                    };
                    rows.insert(*only, place);
                }
                continue;
            }
            // Which row of the picture is which is only sure when there are as many.
            if drawn.rows.len() != written.len() {
                continue;
            }
            let em = drawn.picture.size.width / drawn.width_em;
            for (index, (row, place)) in written.iter().zip(drawn.rows.iter()).enumerate() {
                if index >= drawn.rows_shown {
                    break;
                }
                let bounds = Bounds::from_corners(
                    point(
                        drawn.picture.left(),
                        drawn.picture.top() + em * place.top_em,
                    ),
                    point(
                        drawn.picture.right(),
                        drawn.picture.top() + em * place.bottom_em,
                    ),
                );
                rows.insert(
                    *row,
                    RowPlace {
                        formula: at,
                        index,
                        bounds,
                    },
                );
            }
        }
        Self {
            formulas,
            rows,
            seen,
        }
    }

    fn is_in_sight(&self, row: RowAt) -> bool {
        self.rows.get(&row).is_some_and(|row| {
            row.bounds.top() >= self.seen.top() - px(0.5)
                && row.bounds.bottom() <= self.seen.bottom() + px(0.5)
        })
    }

    /// The rows wholly in sight that there is something to look at, in the order of the note. A
    /// move is only shown when the row it comes from is in sight too.
    fn rows_to_look_at(&self, study: &Study) -> Vec<(RowAt, Stop)> {
        let mut stops = self
            .rows
            .keys()
            .copied()
            .filter(|&at| self.is_in_sight(at))
            .filter_map(|at| {
                let step = study
                    .steps
                    .iter()
                    .position(|step| step.to == at && self.is_in_sight(step.from));
                let stop = Stop {
                    line: Line::Row(at),
                    step,
                    words: words::has_words(study, at),
                    leans: leans::is_leaning(study, at),
                    names: !entries_of(study, at).is_empty(),
                    elsewhere: false,
                };
                (step.is_some() || stop.words || stop.leans || stop.names).then_some((at, stop))
            })
            .collect::<Vec<_>>();
        stops.sort_by_key(|(at, _)| *at);
        stops
    }

    /// The row at `y` or nearest to it that there is something to look at, with how far it is.
    /// Either of those that have only words, or of the others.
    fn row_near(
        &self,
        study: &Study,
        y: Pixels,
        reach: Pixels,
        is_words_alone: bool,
    ) -> Option<(Stop, (f32, f32))> {
        let distance = |bounds: Bounds<Pixels>| distance(bounds, y);
        let nearest_formula = self
            .formulas
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| nearer(distance(a.picture), distance(b.picture)))
            .map(|(index, _)| index)?;
        let mut stops = self
            .rows_to_look_at(study)
            .into_iter()
            .filter(|(_, stop)| stop.is_words_alone() == is_words_alone)
            .filter_map(|(at, stop)| {
                let row = self.rows.get(&at)?;
                Some((stop, row.formula, distance(row.bounds)))
            })
            .collect::<Vec<_>>();
        stops.sort_by(|a, b| nearer(a.2, b.2));
        let in_nearest = stops.iter().find(|stop| stop.1 == nearest_formula);
        in_nearest
            .or_else(|| stops.iter().find(|stop| stop.2.0 <= reach.as_f32()))
            .map(|stop| (stop.0, stop.2))
    }

    /// The line at `y` or nearest to it that there is something to look at.
    fn stop_near(
        &self,
        study: &Study,
        editor: &Entity<Editor>,
        y: Pixels,
        reach: Pixels,
        cx: &App,
    ) -> Option<Stop> {
        let row = self.row_near(study, y, reach, false);
        let text = leans::text_in_sight(study, editor, self.seen, cx)
            .into_iter()
            .map(|(stop, bounds)| (stop, distance(bounds, y)))
            .filter(|(_, distance)| distance.0 <= reach.as_f32())
            .min_by(|a, b| nearer(a.1, b.1));
        match (row, text) {
            (Some(row), Some(text)) if nearer(text.1, row.1).is_lt() => Some(text.0),
            (Some((stop, _)), _) | (None, Some((stop, _))) => Some(stop),
            (None, None) => Some(self.row_near(study, y, reach, true)?.0),
        }
    }

    /// All that there is to look at in sight, in the order of the note.
    fn stops_in_sight(&self, study: &Study, editor: &Entity<Editor>, cx: &App) -> Vec<Stop> {
        let rows = self.rows_to_look_at(study);
        let text = leans::text_in_sight(study, editor, self.seen, cx);
        let mut stops = rows
            .into_iter()
            .map(|(_, stop)| stop)
            .chain(text.into_iter().map(|(stop, _)| stop))
            .collect::<Vec<_>>();
        stops.sort_by_key(|stop| stop.line.start(study));
        stops
    }
}

/// How far a box is from a height, and of two that are as near, how far its middle is.
fn distance(bounds: Bounds<Pixels>, y: Pixels) -> (f32, f32) {
    let outside = (bounds.top() - y).max(y - bounds.bottom()).max(px(0.));
    (outside.as_f32(), (bounds.center().y - y).abs().as_f32())
}

fn nearer(a: (f32, f32), b: (f32, f32)) -> Ordering {
    a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
}

/// Tells where a range of the note is in the LaTeX that the page drew the formula from, which may
/// have other spaces: at one place, or at several when the page has cut it in its middle. `None`
/// when that is not the text the file was read from. Whoever looks for a sign on the page asks this,
/// and does not look in the text of the note.
pub fn places_in<'a>(
    formula: &'a Formula,
    drawn: &'a FormulaOnPage,
) -> Option<impl Fn(&Range<usize>) -> Vec<Range<usize>> + use<'a>> {
    let redrawn = drawn.redrawn.as_deref();
    let text = redrawn.map_or(&drawn.source, |_| &drawn.written);
    let place = place_in(formula, text)?;
    Some(move |range: &Range<usize>| match (place(range), redrawn) {
        (Some(range), Some(redrawn)) => redrawn.places_of(&range),
        (range, _) => range.into_iter().collect(),
    })
}

/// The same for the text of the note, spaces aside.
fn place_in<'a>(
    formula: &'a Formula,
    text: &str,
) -> Option<impl Fn(&Range<usize>) -> Option<Range<usize>> + use<'a>> {
    let solid = |text: &str| {
        text.char_indices()
            .filter(|(_, character)| !character.is_whitespace())
            .collect::<Vec<_>>()
    };
    let (read, shown) = (solid(&formula.source), solid(text));
    if !read.iter().map(|c| c.1).eq(shown.iter().map(|c| c.1)) {
        return None;
    }
    Some(move |range: &Range<usize>| {
        let range = formula.in_source(range);
        let first = read.partition_point(|(at, _)| *at < range.start);
        let end = read.partition_point(|(at, _)| *at < range.end);
        let last = end.checked_sub(1).filter(|last| *last >= first)?;
        let &(start, _) = shown.get(first)?;
        let &(end, character) = shown.get(last)?;
        Some(start..end + character.len_utf8())
    })
}

/// What a formula is cut at: the names of the second file, the relation of each row, and the words
/// that are `cited` in it. `None` when what the page drew is not the text the file was read from.
fn marks_of(formula: &Formula, cited: &[Range<usize>], drawn: &FormulaOnPage) -> Option<Vec<Mark>> {
    let places = places_in(formula, drawn)?;
    let mut marks: Vec<Mark> = Vec::new();
    for row in &formula.rows {
        for mark in &row.marks {
            // A sign that the list's tokens found is not written in the file's copy of the row,
            // and does not move.
            let tie = if mark.found {
                Tie::Sign
            } else {
                Tie::Name(mark.name.clone())
            };
            for range in places(&mark.range) {
                // Two steps can name exactly the same piece differently.
                // Keep both names so it can arrive by one and leave by the other.
                match marks.iter_mut().find(|other| {
                    other.range == range
                        && !matches!((&other.tie, &tie),
                        (Tie::Name(a), Tie::Name(b)) if a != b)
                }) {
                    Some(other) => {
                        other.entry = other.entry.or(mark.entry);
                        if matches!(tie, Tie::Name(_)) {
                            other.tie = tie.clone();
                        }
                    }
                    None => marks.push(Mark {
                        tie: tie.clone(),
                        range,
                        entry: mark.entry,
                    }),
                }
            }
        }
        let equals = row.equals.iter().flat_map(&places);
        marks.extend(equals.map(|range| Mark {
            tie: Tie::Equals,
            range,
            entry: None,
        }));
    }
    for range in cited.iter().flat_map(&places) {
        if !marks.iter().any(|other| other.range == range) {
            marks.push(Mark {
                tie: Tie::Cited,
                range,
                entry: None,
            });
        }
    }
    Some(marks)
}

/// `is_one_row`: the rows it is drawn in are one row of the note.
pub(crate) fn cut(source: &str, is_one_row: bool, mut marks: Vec<Mark>) -> Option<Cut> {
    let theme = MathTheme {
        text_color: gpui::black(),
        font_size: 64.,
    };
    let at = |marks: &[Mark]| {
        let ranges = marks
            .iter()
            .map(|mark| mark.range.clone())
            .collect::<Vec<_>>();
        math_render::cut(source, MathStyle::Display, &theme, &ranges)
    };
    // What cannot be told apart is given up bit by bit: first the words that point somewhere, then
    // the relation, then the signs that only have names, then everything.
    let mut pieces = at(&marks);
    for keep in [
        (|mark: &Mark| mark.tie != Tie::Cited) as fn(&Mark) -> bool,
        |mark| mark.tie != Tie::Equals,
        |mark| mark.tie != Tie::Sign,
        |_| false,
    ] {
        if pieces.is_some() {
            break;
        }
        marks.retain(keep);
        pieces = at(&marks);
    }
    let mut pieces = pieces?;
    let lines = if is_one_row {
        std::mem::take(&mut pieces.rows)
    } else {
        Vec::new()
    };
    Some(Cut {
        pieces,
        marks,
        lines,
    })
}

/// The reason with its formulas told apart from its words.
fn parts(why: &str) -> Vec<TextPart> {
    why.split('$')
        .enumerate()
        .filter(|(_, part)| !part.is_empty())
        .map(|(index, part)| {
            let part = SharedString::from(part.to_string());
            if index % 2 == 0 {
                TextPart::Text(part)
            } else {
                TextPart::Formula(part)
            }
        })
        .collect()
}

/// The formula as it was cut, `Some(None)` when it cannot be, and `None` until that is known.
fn cut_of(
    cuts: &HashMap<usize, Cutting>,
    formula: usize,
    source: &SharedString,
) -> Option<Option<Arc<Cut>>> {
    let cutting = cuts
        .get(&formula)
        .filter(|cutting| cutting.source == *source)?;
    cutting.cut.clone()
}

struct StudyLayer(WeakEntity<NoteStudy>);

impl PageLayer for StudyLayer {
    fn draw(
        &self,
        page: &TextOverlayContext,
        _editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        self.0
            .update(cx, |note, cx| note.draw(page, window, cx))
            .unwrap_or_default()
    }

    fn takes_click(&self, position: Point<Pixels>, cx: &App) -> bool {
        self.0
            .read_with(cx, |note, _| note.takes_click(position))
            .unwrap_or(false)
    }

    fn row_line(&self, cx: &App) -> RowLine {
        self.0
            .read_with(cx, |note, _| note.row_line())
            .unwrap_or_default()
    }

    fn drawn_beside(&self, cx: &App) -> Vec<Bounds<Pixels>> {
        self.0
            .read_with(cx, |note, _| note.beside.clone())
            .unwrap_or_default()
    }

    fn holds_foot(&self, cx: &App) -> bool {
        self.0
            .read_with(cx, |note, _| note.card_at_foot)
            .unwrap_or(false)
    }

    fn put_aside(&self, _: &mut Window, cx: &mut App) {
        self.0.update(cx, |note, cx| note.close_all(cx)).ok();
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        self.0
            .update(cx, |note, cx| {
                note.dismiss(cx) || note.come_back(window, cx) || note.send_away(cx)
            })
            .unwrap_or(false)
    }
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

    /// Reads the figures in sight that have not been read, or were saved since, away from the
    /// page's thread. What was read before is shown until then.
    fn read_figures(&mut self, study: &Study, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let Some(file_system) = editor
            .read(cx)
            .project()
            .map(|project| project.read(cx).fs().clone())
        else {
            return;
        };
        let ids = study
            .names
            .iter()
            .filter_map(|name| name.fig.clone())
            .collect::<Vec<_>>();
        // A lit part is painted in one colour, so another theme needs no new reading.
        let page = page_colors(cx);
        for figure in figures_on_page(editor, cx) {
            if !figure.seen.intersects(&figure.picture) {
                continue;
            }
            let reading = self
                .figures
                .entry(figure.file.clone())
                .or_insert_with(|| Reading {
                    figure: None,
                    changed: None,
                    _task: Task::ready(()),
                });
            let last = reading.changed;
            let read = cx.background_spawn({
                let (file, ids, file_system) =
                    (figure.file.clone(), ids.clone(), file_system.clone());
                async move {
                    let metadata = file_system.metadata(&file).await.ok()??;
                    let changed = metadata.mtime.timestamp_for_user();
                    if last == Some(changed) {
                        return None;
                    }
                    let text = file_system.load(&file).await.ok()?;
                    Some((changed, Arc::new(figure::read(&text, &ids, &page))))
                }
            });
            let file = figure.file;
            reading._task = cx.spawn(async move |note, cx| {
                let Some((changed, read)) = read.await else {
                    return;
                };
                note.update(cx, |note, cx| {
                    if let Some(reading) = note.figures.get_mut(&file) {
                        reading.figure = Some(read);
                        reading.changed = Some(changed);
                        note.redraw(cx);
                    }
                })
                .ok();
            });
        }
    }

    /// A formula is cut when it is first looked at, and kept while the note stays as it is.
    fn start_cut(&mut self, formula: usize, drawn: &FormulaOnPage, cx: &mut Context<Self>) {
        let source = drawn.source.clone();
        if self
            .cuts
            .get(&formula)
            .is_some_and(|cutting| cutting.source == source)
        {
            return;
        }
        let marks = self.study.as_ref().and_then(|study| {
            let cited = leans::cited_in(study, formula);
            marks_of(study.formulas.get(formula)?, &cited, drawn)
        });
        let Some(marks) = marks else {
            return;
        };
        let is_one_row = drawn.rows.is_empty();
        let cutting = cx.background_spawn({
            let source = source.clone();
            async move { cut(&source, is_one_row, marks).map(Arc::new) }
        });
        let task = cx.spawn(async move |note, cx| {
            let cut = cutting.await;
            note.update(cx, |note, cx| {
                if let Some(cutting) = note.cuts.get_mut(&formula) {
                    cutting.cut = Some(cut);
                    note.redraw(cx);
                }
            })
            .ok();
        });
        self.cuts.insert(
            formula,
            Cutting {
                source,
                cut: None,
                _task: task,
            },
        );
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

    fn draw(
        &mut self,
        page: &TextOverlayContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        self.beside.clear();
        self.card_at_foot = false;
        #[cfg(test)]
        {
            self.drawn.clear();
            self.reason_at = None;
            self.card_at = None;
            self.lit_words.clear();
            self.lit_formulas.clear();
            self.reasons_at.clear();
            self.carried_at = None;
        }
        if self.is_kept_from_view(cx) {
            let note = cx.entity();
            window.defer(cx, move |_, cx| {
                note.update(cx, |note, cx| note.close_all(cx));
            });
            return LayerElements::default();
        }
        if self.carrying.is_visiting() && !matches!(self.key, Key::Waiting { .. }) {
            return self.draw_visit(page, window, cx);
        }
        let now = cx.background_executor().now();
        let look = self.look.as_ref().filter(|look| look.opened.is_some());
        let presence = look.map_or(0., |look| look.presence.at(now));
        let under = self.draw_carried(page, presence, window, cx);
        self.beside.extend(self.carrying.drawn_at());
        let over = self.draw_look(page, window, cx);
        let elements = LayerElements {
            over_page: match (under.over_page, over.over_page) {
                (Some(under), Some(over)) => Some(
                    div()
                        .relative()
                        .w(page.text_bounds.size.width)
                        .h(page.text_bounds.size.height)
                        .child(div().absolute().inset_0().child(under))
                        .child(div().absolute().inset_0().child(over))
                        .into_any_element(),
                ),
                (under, over) => under.or(over),
            },
            foot: over.foot.or(under.foot),
        };
        let elements = self.with_elsewhere(elements, page, window, cx);
        self.with_nothing(elements, page, window, cx)
    }

    fn draw_look(
        &mut self,
        page: &TextOverlayContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        let nothing = LayerElements::default();
        if self.look.is_none() {
            return self.draw_arrival(page, window, cx);
        }
        let (Some(study), Some(editor), Some(look)) = (
            self.study.clone(),
            self.editor.upgrade(),
            self.look.as_mut(),
        ) else {
            return nothing;
        };
        let Some(opened) = look.opened else {
            return nothing;
        };
        if look.stage == Stage::Elsewhere {
            return self.draw_around(page, &editor, window, cx);
        }
        if look.leaning.is_some() {
            return self.draw_leans(page, &study, &editor, opened, window, cx);
        }
        let Some(row) = look.stop.line.row() else {
            return nothing;
        };
        let layout = Page::new(&study, &editor, cx);
        let step = look.step.and_then(|step| study.steps.get(step));
        let Some(to) = layout.rows.get(&row).copied() else {
            self.drop_after_drawing(window, cx);
            return nothing;
        };
        let from = match step {
            Some(step) => {
                let Some(from) = layout.rows.get(&step.from).copied() else {
                    self.drop_after_drawing(window, cx);
                    return nothing;
                };
                Some(from)
            }
            None => None,
        };
        let Some(target) = layout.formulas.get(to.formula) else {
            return nothing;
        };
        let above = from.and_then(|from| layout.formulas.get(from.formula));
        let origins = [
            above.unwrap_or(target).picture.origin,
            target.picture.origin,
        ];
        let has_moved = look.origins.is_some_and(|before| {
            before
                .iter()
                .zip(&origins)
                .any(|(a, b)| (a.x - b.x).abs() > px(0.5) || (a.y - b.y).abs() > px(0.5))
        });
        if has_moved {
            self.drop_after_drawing(window, cx);
            return nothing;
        }
        look.origins = Some(origins);

        let now = cx.background_executor().now();
        let is_still = cx.reduce_motion();
        let scale = window.scale_factor();
        let presence = look.presence.at(now);
        let dimming = 1. - (1. - presence) * (1. - presence);
        let t = milliseconds(now, opened);
        let colors = colors(above.unwrap_or(target).paper, target.paper, cx);

        // The rows looked at are clear, the others of their formulas a little dimmer.
        let pixels = |row: Bounds<Pixels>, dim| {
            let at = |y: Pixels| (y.as_f32() * scale).round();
            (at(row.top()), at(row.bottom()), dim)
        };
        let from_row = step.map(|step| step.from);
        look.bands = Bands(
            layout
                .rows
                .iter()
                .filter(|(at, _)| {
                    at.formula == row.formula
                        || from_row.is_some_and(|from| from.formula == at.formula)
                })
                .map(|(at, place)| {
                    let is_looked_at = *at == row || Some(*at) == from_row;
                    pixels(place.bounds, if is_looked_at { 0. } else { ROW_DIM })
                })
                .collect(),
        );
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
        let text = page.text_bounds;
        let on_screen = |bounds: Bounds<Pixels>| {
            Bounds::from_corners(
                point(
                    bounds.left().as_f32() * scale,
                    bounds.top().as_f32() * scale,
                ),
                point(
                    bounds.right().as_f32() * scale,
                    bounds.bottom().as_f32() * scale,
                ),
            )
        };
        let before = look
            .former
            .as_ref()
            .map_or(&look.bands, |former| &former.bands);
        let boxes = tinted_boxes(&editor, cx);
        let page_paper = cx.theme().colors().editor_background;
        // The figure that the names speak of stays as it is.
        let part_ids = look
            .naming
            .is_some()
            .then(|| part_ids(&study, &look.words.keys().copied().collect::<Vec<_>>()))
            .unwrap_or_default();
        let figure = figure_shown(&self.figures, &editor, &part_ids, to.bounds, scale, cx);
        // It was dimmed with the page while the move was looked at.
        let still_dimmed = match look.naming.as_ref().and_then(|naming| naming.since) {
            Some(since) if step.is_some() => 1. - ramp(milliseconds(now, since), 0.0..200.),
            _ => 0.,
        };
        let clear = figure.as_ref().map(|shown| Hole {
            bounds: shown.picture,
            left: still_dimmed,
        });

        let mut beside = reason::beside(&editor, &layout, to, scale, cx);
        let above_beside = from.filter(|from| from.formula != to.formula);
        beside.extend(
            above_beside
                .into_iter()
                .flat_map(|from| reason::beside(&editor, &layout, from, scale, cx)),
        );

        let naming_since = look
            .naming
            .as_ref()
            .map(|naming| naming.since.unwrap_or(opened));
        // The move gives way to the names that are asked for after it.
        let move_left = match naming_since {
            Some(since) if step.is_some() => {
                1. - now.saturating_duration_since(since).as_secs_f32() / FORMER.as_secs_f32()
            }
            _ => 1.,
        }
        .max(0.);

        // The words of the reason, where they stand in the note.
        let in_place = look
            .said
            .as_ref()
            .and_then(|said| InPlace::new(said, &editor, layout.seen, cx));
        let plan = look.plan.as_ref().map(|(_, plan)| plan.as_ref());
        let why_during = match &in_place {
            // Without a move there is nothing to wait for.
            _ if step.is_none() => reason::AT_ONCE,
            Some(words) => words.during(plan, is_still, scale),
            None => reason::during(is_still),
        };
        let why_until = look.why.as_ref().map_or(0., |_| why_during.end);
        let why_opacity = ramp(t, why_during);
        let words_lit = why_opacity * presence * move_left;
        let holes = in_place
            .iter()
            .flat_map(|words| words.holes(words_lit, scale))
            .chain(clear)
            .collect::<Vec<_>>();

        let mut strokes = paint::dim(
            on_screen(text),
            before,
            &look.bands,
            turned,
            dimming,
            &boxes,
            scale,
            page_paper,
            &holes,
            &reason::even(&beside, before, &look.bands),
        );
        if let Some(former) = &look.former {
            let left =
                1. - now.saturating_duration_since(former.at).as_secs_f32() / FORMER.as_secs_f32();
            if left > 0. {
                strokes.extend(faded(former.strokes.clone(), left * presence));
            }
        }

        let mut content = Vec::new();

        // The move.
        let column = text_column(page, &editor, window, cx);
        if let (Some(step), Some(from), Some(above)) = (step, from, above) {
            let plan_for = PlanFor {
                pictures: [above.picture, target.picture],
                scale: scale.to_bits(),
            };
            let is_planned = look
                .plan
                .as_ref()
                .is_some_and(|(made, _)| *made == plan_for);
            if !is_planned
                && let (Some(Some(above_cut)), Some(Some(to_cut))) = (
                    cut_of(&self.cuts, step.from.formula, &above.source),
                    cut_of(&self.cuts, step.to.formula, &target.source),
                )
            {
                let above_side =
                    Side::new(above_cut, above.picture, from.bounds, from.index, scale);
                let target_side = Side::new(to_cut, target.picture, to.bounds, to.index, scale);
                let plan = Plan::new(
                    &above_side,
                    &target_side,
                    study
                        .formulas
                        .get(step.to.formula)
                        .and_then(|formula| formula.rows.get(step.to.row))
                        .is_some_and(|row| row.leaves_left_unsaid),
                    step.fades,
                    step.from.formula != step.to.formula,
                    scale,
                    room_for(target, page, column, scale),
                );
                look.plan = Some((plan_for, Rc::new(plan)));
            }
        }
        let mut landed = f32::MAX;
        if let Some((_, plan)) = &look.plan {
            landed = plan.landed(is_still);
            if move_left > 0. {
                content.extend(faded(plan.strokes(t, is_still, colors), move_left));
            }
        }

        // The names.
        let (font, note_size) = text_font(&editor, cx);
        let words = look.words.clone();
        let theme = cx.theme().colors();
        let inks = Inks {
            ink: theme.editor_foreground,
            lit: theme.text_accent,
            paper: target.paper,
        };
        let mut naming_until = 0.;
        let (mut covers, mut named_row, mut named) = (Vec::new(), Vec::new(), Vec::new());
        let mut labels = Vec::new();
        let mut label_places = Vec::new();
        // A reason that has to go for the names is not lit over them.
        let mut words_left = 1.;
        if let (Some(naming), Some(since)) = (&mut look.naming, naming_since) {
            let texts = words.values().flat_map(Words::texts).collect::<Vec<_>>();
            let names_for = NamesFor {
                picture: target.picture,
                seen: target.seen,
                area: text,
                scale: scale.to_bits(),
                formulas: formula_sizes(&texts, &[], cx),
                figure: figure.as_ref().map(|shown| shown.picture),
            };
            let is_laid = naming
                .laid
                .as_ref()
                .is_some_and(|(made, _)| *made == names_for);
            if !is_laid && let Some(cut) = cut_of(&self.cuts, row.formula, &target.source) {
                // A formula that cannot be cut names nothing.
                let laid = cut.map(|cut| {
                    let side = Side::new(cut, target.picture, to.bounds, to.index, scale);
                    let given = |entry: usize| {
                        study
                            .names
                            .get(entry)
                            .is_some_and(|name| name.written.starts_with('@'))
                    };
                    let mut parts = names::parts(&side, given);
                    names::keep(
                        &mut parts,
                        |entry| {
                            words
                                .get(&entry)
                                .is_some_and(|words| words.texts().next().is_some())
                        },
                        |entry| part_ids.contains_key(&entry),
                    );
                    let edge = text.left() + column.left + column.width;
                    let rows = pieces::rows_of(target, &boxes, edge);
                    let rows = rows.map(|(row, number)| (on_screen(row), number.map(on_screen)));
                    let rows = rows.collect::<Vec<_>>();
                    let on_page = pieces::on_page(&editor, target.picture, edge, scale, cx);
                    Laid::new(
                        Setting {
                            side: &side,
                            parts,
                            words: &words,
                            column,
                            boxes: &boxes,
                            font: font.clone(),
                            note_size,
                            area: on_screen(text),
                            seen: on_screen(target.seen),
                            beside: &beside,
                            figure: figure.as_ref().map(|shown| shown.picture),
                            lead: &on_page.lead,
                            around: &on_page.groups,
                            rows: &rows,
                            scale,
                        },
                        window,
                        cx,
                    )
                });
                naming.laid = laid.map(|laid| (names_for, Rc::new(laid)));
            }
            if let Some((_, laid)) = &naming.laid {
                let t = milliseconds(now, since);
                let gone = now.saturating_duration_since(naming.turned).as_secs_f32();
                let light = Light {
                    lit: naming.lit,
                    before: naming.before,
                    turned: (gone / names::TURNS.as_secs_f32()).min(1.),
                };
                // Signs that a move leaves are still in its colour, and a row that was looked past
                // is still dimmed: there it comes softly.
                let strength = if step.is_some() { 1. - move_left } else { 1. };
                named_row = laid.row(t, is_still, light, inks, presence, strength * turned);
                covers = laid.covers(t, is_still, &boxes, page_paper, clear);
                named = laid.wires(t, is_still, light, inks);
                naming.targets.clone_from(&laid.targets);
                if let Some(shown) = &figure {
                    naming
                        .targets
                        .extend(figure_targets(shown, laid, &part_ids, 4. * scale));
                }
                let mut places = in_place.iter().flat_map(InPlace::bounds);
                let is_hidden = |place: Bounds<Pixels>| laid.left_of(on_screen(place), t, is_still);
                words_left = places.by_ref().map(is_hidden).fold(1., f32::min);
                let said = laid.words(t, is_still, light, inks, presence, &words, window, cx);
                #[cfg(test)]
                {
                    self.named_in = said.iter().map(|(.., color)| *color).collect();
                }
                labels.extend(said.into_iter().map(|(bounds, label, _)| (bounds, label)));
                label_places = laid.places().collect();
                if let Some(shown) = &figure {
                    let (strokes, said) = light_figure(
                        shown, laid, light, &part_ids, &words, inks, column, &font, note_size,
                        presence, scale, window, cx,
                    );
                    named.extend(strokes);
                    #[cfg(test)]
                    {
                        self.said_at = said.as_ref().map(|(bounds, _)| *bounds);
                    }
                    labels.extend(said);
                }
                naming_until = names::landed(laid.parts.labels.len(), is_still) - t;
                if light.turned < 1. {
                    naming_until = naming_until.max(1.);
                }
            }
        }
        look.last = [&*content, &*covers, &*named_row, &*named].concat();
        strokes.extend(faded(content, presence));
        strokes.extend(faded(covers, presence));
        // The signs go back to the ink of the page by themselves.
        strokes.extend(named_row);
        strokes.extend(faded(named, presence));

        // The pictures of a row that was left are not needed any more.
        let mut needed = HashSet::new();
        if let Some((_, plan)) = &look.plan {
            needed.extend(plan.sprite_names().cloned());
        }
        if let Some((_, laid)) = look.naming.as_ref().and_then(|naming| naming.laid.as_ref()) {
            needed.extend(laid.sprite_names().cloned());
        }
        let former = look.former.iter().flat_map(|former| &former.strokes);
        for stroke in former.chain(&strokes) {
            if let Stroke::Sign { sprite, .. } = stroke {
                needed.insert(sprite.name.clone());
            }
        }
        let unneeded = self
            .painted
            .iter()
            .filter(|name| !needed.contains(*name))
            .cloned()
            .collect::<Vec<_>>();
        if !unneeded.is_empty() {
            window.drop_svgs(&unneeded);
            for name in &unneeded {
                self.painted.remove(name);
            }
            #[cfg(test)]
            self.dropped.extend(unneeded);
        }
        for stroke in &strokes {
            if let Stroke::Sign { sprite, .. } = stroke
                && !self.painted.contains(&sprite.name)
            {
                self.painted.insert(sprite.name.clone());
            }
        }

        let is_dimming = presence < 1. || self.leaving.is_some();
        let is_playing = look.plan.is_some() && t < landed.min(100_000.) && move_left > 0.;
        let is_said = t >= why_until || move_left <= 0.;
        if is_dimming || is_playing || !is_said || look.former.is_some() || naming_until > 0. {
            window.request_animation_frame();
        }

        let slide = if is_still {
            0.
        } else {
            -8. * (1. - quart_out(why_opacity))
        };
        let said = look
            .why
            .clone()
            .filter(|_| in_place.is_none())
            .and_then(|why| {
                let reach = look.plan.as_ref().map(|(_, plan)| plan.reach());
                let around = reason::Around {
                    layout: &layout,
                    boxes: &boxes,
                    from: from.unwrap_or(to),
                    to,
                    reach: reach.map(|reach| logical(reach, scale)),
                    by: look.by.clone(),
                };
                reason::say(
                    &why,
                    page,
                    &editor,
                    around,
                    why_opacity * presence,
                    px(slide),
                    window,
                    cx,
                )
            });
        // Where it stands under or over the row, the names take its place. After a move it has been
        // read by then, and without one it goes to the foot of the page.
        let is_covered = look.naming.is_some() && said.as_ref().is_some_and(|said| !said.is_beside);
        let foot = look.why.as_ref().filter(|_| is_covered && step.is_none());
        let foot = foot.map(|why| {
            let words = reason::words(
                why,
                look.by.as_ref(),
                &font,
                column,
                note_size,
                1.,
                window,
                cx,
            );
            reason::foot(words, column, text, cx)
                .opacity(why_opacity * presence)
                .into_any_element()
        });
        let said = said.filter(|_| !is_covered);
        // Its place is told before it comes, so that what stands there has gone by then.
        self.beside.extend(
            said.iter()
                .filter(|said| said.is_beside)
                .map(|said| said.bounds),
        );
        self.beside.extend(labels.iter().map(|(bounds, _)| *bounds));
        let said = said.filter(|_| why_opacity * presence > 0.);
        let reason = said.map(|said| {
            strokes.extend(said.ground);
            (said.element, said.bounds)
        });
        let words_at = in_place
            .iter()
            .flat_map(InPlace::bounds)
            .collect::<Vec<_>>();
        let words_lit = words_lit.min(words_left);
        let lit_formulas = in_place.as_ref().map_or_else(Vec::new, |words| {
            words.formulas(words_lit, column, note_size, inks.ink, cx)
        });
        let words = in_place.map(|words| words.lit(words_lit, scale, inks.ink));
        #[cfg(test)]
        {
            self.drawn.clone_from(&strokes);
            self.reason_at = reason.as_ref().map(|(_, bounds)| *bounds);
            let lit = words.iter().flat_map(|lit| &lit.words);
            self.lit_words = lit.map(|(words, _)| words.bounds).collect();
            self.lit_formulas = lit_formulas.iter().map(|(bounds, _)| *bounds).collect();
            self.named_at.clone_from(&label_places);
        }

        let mut kept_by = vec![to.bounds];
        kept_by.extend(from.map(|from| from.bounds));
        kept_by.extend(reason.as_ref().map(|(_, bounds)| *bounds));
        kept_by.extend(words_at);
        kept_by.extend(label_places);
        let is_open = self.leaving.is_none();
        let note = cx.weak_entity();
        let painting = canvas(
            |_, _, _| {},
            move |_, (), window, cx| {
                paint::paint(&strokes, window, cx);
                if !is_open {
                    return;
                }
                window.on_mouse_event({
                    let note = note.clone();
                    move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            note.update(cx, |note, cx| note.pointed(event.position, scale, cx))
                                .log_err();
                        }
                    }
                });
                // A click on a thing keeps the look, and one anywhere else sends it away.
                let found = note.clone();
                on_a_click_in_window(
                    note.entity_id(),
                    window,
                    move |position, _, cx| {
                        let thing = found.read_with(cx, |note, _| note.thing_at(position, scale));
                        match thing.ok()? {
                            Some(thing) => Some((Some(thing), true)),
                            None => (!kept_by.iter().any(|one| one.contains(&position)))
                                .then_some((None, false)),
                        }
                    },
                    move |thing, _, _, cx| {
                        note.update(cx, |note, cx| match thing {
                            Some(thing) => note.clicked(thing, cx),
                            None => {
                                note.dismiss(cx);
                            }
                        })
                        .log_err();
                    },
                );
            },
        )
        .size_full();
        let at = |bounds: Bounds<Pixels>| {
            div()
                .absolute()
                .left(bounds.left() - text.left())
                .top(bounds.top() - text.top())
                .w(bounds.size.width)
        };
        let over_page = div()
            .relative()
            .w(text.size.width)
            .h(text.size.height)
            .child(painting)
            .children(words.map(|lit| lit.painted().absolute().inset_0()))
            .children(
                lit_formulas
                    .into_iter()
                    .map(|(bounds, formula)| at(bounds).child(formula)),
            )
            .children(
                labels
                    .into_iter()
                    .map(|(bounds, label)| at(bounds).child(label)),
            )
            .children(reason.map(|(element, bounds)| at(bounds).child(element)));
        LayerElements {
            over_page: Some(over_page.into_any_element()),
            foot,
        }
    }
}

/// The part of the figure that the thing which is meant speaks of, drawn over the figure, and what
/// the figure says of it.
fn light_figure(
    shown: &Shown,
    laid: &Laid,
    light: Light,
    part_ids: &HashMap<usize, String>,
    words: &HashMap<usize, Words>,
    inks: Inks,
    column: TextColumn,
    font: &Font,
    size: Pixels,
    presence: f32,
    scale: f32,
    window: &mut Window,
    cx: &mut App,
) -> (Vec<Stroke>, Option<(Bounds<Pixels>, Div)>) {
    let lit = ids_of(laid, part_ids, light.lit);
    let before = ids_of(laid, part_ids, light.before);
    let going = before.iter().filter(|id| !lit.contains(id));
    // A part that goes out keeps the colour it had.
    let color = laid.colour_of(light.lit, inks);
    let had = laid.colour_of(light.before, inks);
    let strokes = lit
        .iter()
        .map(|id| {
            if before.contains(id) {
                (id, mix(had, color, light.turned), 1.)
            } else {
                (id, color, light.turned)
            }
        })
        .chain(going.map(|id| (id, had, 1. - light.turned)))
        .filter_map(|(id, color, strength)| {
            let part = shown.figure.parts.get(*id)?;
            (strength > 0.).then(|| Stroke::Sign {
                sprite: Sprite {
                    name: format!("{}:{id}", shown.name).into(),
                    data: part.picture.clone(),
                    place: shown.picture,
                },
                offset: point(0., 0.),
                scale: 1.,
                color: color.opacity(strength),
            })
        })
        .collect();

    let said = light.lit.and_then(|thing| laid.parts.things.get(thing));
    let said = said.and_then(|thing| {
        let (at, anchor) = lit
            .iter()
            .find_map(|id| shown.figure.parts.get(*id)?.said)?;
        let words = words.get(&thing.entry)?;
        let element = names::said(
            words,
            thing.is_term,
            font,
            size * 0.88,
            column,
            color,
            window,
            cx,
        )?;
        let element = element.opacity(light.turned * presence);
        let extent = names::measure(element, None, window, cx);
        let element = names::said(
            words,
            thing.is_term,
            font,
            size * 0.88,
            column,
            color,
            window,
            cx,
        )?
        .opacity(light.turned * presence);
        let back = match anchor {
            Anchor::Start => 0.,
            Anchor::Middle => 0.5,
            Anchor::End => 1.,
        };
        let picture = shown.picture;
        let origin = point(
            px((picture.left() + at.x * picture.size.width) / scale) - extent.width * back,
            px((picture.top() + at.y * picture.size.height) / scale) - extent.height / 2.,
        );
        Some((Bounds::new(origin, extent), element))
    });
    (strokes, said)
}

/// The parts of the figure that are there for a thing, in shares of the figure.
fn ids_of<'a>(
    laid: &Laid,
    part_ids: &'a HashMap<usize, String>,
    thing: Option<usize>,
) -> Vec<&'a String> {
    let Some(thing) = thing.and_then(|thing| laid.parts.things.get(thing)) else {
        return Vec::new();
    };
    // A term without a part of its own has those of the signs in it.
    match part_ids.get(&thing.entry) {
        Some(id) => vec![id],
        None => thing
            .labels
            .iter()
            .filter_map(|&label| part_ids.get(&laid.parts.labels.get(label)?.entry))
            .collect(),
    }
}

/// Where the mouse can mean a thing on the figure, the smallest first. A part means a term before
/// one of its signs.
fn figure_targets(
    shown: &Shown,
    laid: &Laid,
    part_ids: &HashMap<usize, String>,
    margin: f32,
) -> Vec<(Bounds<f32>, usize)> {
    let mut targets = Vec::new();
    for id in part_ids.values() {
        let Some(part) = shown.figure.parts.get(id) else {
            continue;
        };
        let things = &laid.parts.things;
        let means = |term: bool| {
            (0..things.len()).find(|&thing| {
                things[thing].is_term == term && ids_of(laid, part_ids, Some(thing)).contains(&id)
            })
        };
        let Some(thing) = means(true).or_else(|| means(false)) else {
            continue;
        };
        let picture = shown.picture;
        targets.extend(part.touch.iter().map(|share| {
            let bounds = Bounds::new(
                point(
                    picture.left() + share.origin.x * picture.size.width,
                    picture.top() + share.origin.y * picture.size.height,
                ),
                size(
                    share.size.width * picture.size.width,
                    share.size.height * picture.size.height,
                ),
            );
            (bounds.dilate(margin), thing)
        }));
    }
    targets.sort_by(|a, b| {
        let area = |bounds: &Bounds<f32>| bounds.size.width * bounds.size.height;
        area(&a.0).total_cmp(&area(&b.0))
    });
    targets
}

/// How far to the left and to the right the row above may reach where it comes down: as far as the
/// page is seen, but not into the number of the row.
fn room_for(
    target: &FormulaOnPage,
    page: &TextOverlayContext,
    column: TextColumn,
    scale: f32,
) -> Range<f32> {
    let text = page.text_bounds;
    let right = if target.written.contains(r"\tag") {
        let em = target.picture.size.width / target.width_em;
        text.left() + column.left + column.width - em * NUMBER_EM
    } else {
        text.right()
    };
    text.left().as_f32() * scale..right.as_f32() * scale
}

fn milliseconds(now: Instant, since: Instant) -> f32 {
    match now.checked_duration_since(since) {
        Some(gone) => gone.as_secs_f32() * 1000.,
        None => -since.duration_since(now).as_secs_f32() * 1000.,
    }
}

fn colors(above_paper: gpui::Hsla, target_paper: gpui::Hsla, cx: &App) -> Colors {
    let theme = cx.theme().colors();
    Colors {
        ink: theme.editor_foreground,
        lit: theme.text_accent,
        above_paper,
        target_paper,
    }
}

fn faded(strokes: Vec<Stroke>, presence: f32) -> impl Iterator<Item = Stroke> {
    strokes.into_iter().map(move |mut stroke| {
        let (Stroke::Fill { color, .. } | Stroke::Sign { color, .. } | Stroke::Line { color, .. }) =
            &mut stroke;
        color.a *= presence;
        stroke
    })
}
