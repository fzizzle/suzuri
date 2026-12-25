//! The one look of a note and its one clock, the keys that open and close it, and which row it
//! looks at.
//!
//! Space held for a moment opens the look on the row at the pointer: the row above comes down
//! and turns into it. A tap turns the page as it did, and where there is nothing to look at the
//! page turns at once. Nothing of the note moves: all is drawn over it, in a layer of its own.

use std::{
    any::Any,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use editor::{Addon, Editor, EditorEvent, TextOverlayContext};
use gpui::{
    Action as _, AnyElement, AnyWindowHandle, App, AppContext as _, AvailableSpace, Bounds,
    Context, DispatchPhase, Entity, Focusable as _, Global, IntoElement as _, KeyUpEvent,
    MouseDownEvent, ParentElement as _, Pixels, Point, SharedString, Styled as _, Subscription,
    Task, WeakEntity, Window, WindowId, canvas, div, point, px, size,
};
use markdown_live_preview::{
    FormulaOnPage, FormulaText, LayerElements, LayerOwner, PageLayer, TextPart, formulas_on_page,
    reading::{is_reading, measures::Measures},
    set_layer_formulas, set_page_layer, text_column, text_font, tinted_boxes,
};
use math_render::{MathStyle, MathTheme};
use multi_buffer::ToOffset as _;
use theme::ActiveTheme as _;
use util::ResultExt as _;

use crate::{
    Formula, KeepLook, LookAtRow, NextRow, RowAt, Study,
    file::{AFTER_AN_EDIT, follow_folder, second_file_of},
    moves::{Colors, Cut, Mark, Plan, Side, Stroke, Tie, WHY, quart_out, ramp},
    paint::{self, Bands, ROW_DIM},
};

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
            move |_: &KeepLook, _, cx| {
                if !act(&weak, cx, |note, _| note.keep()) {
                    cx.propagate();
                }
            }
        })
        .detach();
    editor
        .register_action_renderer(move |_, window, _| {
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
    /// Its place in [`Study::steps`].
    step: usize,
    /// When the move began. `None` while Space has not been down long enough.
    opened: Option<Instant>,
    presence: Presence,
    /// The look stays when the key is let go.
    stays: bool,
    /// Where the two formulas were when it opened; when they are elsewhere the page has moved.
    origins: Option<[Point<Pixels>; 2]>,
    plan: Option<(PlanFor, Rc<Plan>)>,
    bands: Bands,
    former: Option<Former>,
    why: Option<Rc<FormulaText>>,
}

/// What a plan was made for.
#[derive(PartialEq)]
struct PlanFor {
    pictures: [Bounds<Pixels>; 2],
    scale: u32,
}

/// The row that Tab left, as it was, on its way out.
struct Former {
    plan: Option<Rc<Plan>>,
    colors: Option<Colors>,
    at: Instant,
    /// How far its move was.
    t: f32,
    bands: Bands,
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
    pub(crate) reading_file: Option<Task<()>>,
    pub(crate) watching: Option<Task<()>>,
    is_reading: bool,
    cuts: HashMap<usize, Cutting>,
    key: Key,
    /// The name of the key that is down.
    held_key: String,
    look: Option<Look>,
    leaving: Option<Task<()>>,
    /// Watches the window while a key is down or a look is open.
    watching_keys: Vec<Subscription>,
    /// The pictures of pieces that the window may hold.
    painted: HashSet<SharedString>,
    window: Option<AnyWindowHandle>,
    _subscriptions: Vec<Subscription>,
    /// What was last drawn, and what has been thrown away.
    #[cfg(test)]
    pub(crate) drawn: Vec<Stroke>,
    #[cfg(test)]
    pub(crate) reason_at: Option<Bounds<Pixels>>,
    #[cfg(test)]
    pub(crate) dropped: Vec<SharedString>,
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
        let seen = formulas
            .first()
            .map_or_else(Bounds::default, |formula| formula.seen);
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

    /// The steps both of whose rows are wholly in sight.
    fn steps_in_sight<'a>(&'a self, study: &'a Study) -> impl Iterator<Item = usize> + 'a {
        study
            .steps
            .iter()
            .enumerate()
            .filter(|(_, step)| self.is_in_sight(step.from) && self.is_in_sight(step.to))
            .map(|(index, _)| index)
    }

    /// The step of the row at `y` or nearest to it.
    fn step_near(&self, study: &Study, y: Pixels, reach: Pixels) -> Option<usize> {
        let distance = |bounds: Bounds<Pixels>| {
            let outside = (bounds.top() - y).max(y - bounds.bottom()).max(px(0.));
            // Of two that are as near, the one whose middle is.
            (outside.as_f32(), (bounds.center().y - y).abs().as_f32())
        };
        let nearer = |a: (f32, f32), b: (f32, f32)| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1));
        let nearest_formula = self
            .formulas
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| nearer(distance(a.picture), distance(b.picture)))
            .map(|(index, _)| index)?;
        let mut steps = self
            .steps_in_sight(study)
            .filter_map(|step| {
                let row = self.rows.get(&study.steps.get(step)?.to)?;
                Some((step, row.formula, distance(row.bounds)))
            })
            .collect::<Vec<_>>();
        steps.sort_by(|a, b| nearer(a.2, b.2));
        let in_nearest = steps.iter().find(|step| step.1 == nearest_formula);
        in_nearest
            .or_else(|| steps.iter().find(|step| step.2.0 <= reach.as_f32()))
            .map(|step| step.0)
    }
}

/// What a formula is cut at: the names of the second file, and the relation of each row. `None`
/// when what the page drew is not the text the file was read from.
fn marks_of(formula: &Formula, drawn: &str) -> Option<Vec<Mark>> {
    let solid = |text: &str| {
        text.char_indices()
            .filter(|(_, character)| !character.is_whitespace())
            .collect::<Vec<_>>()
    };
    let (read, shown) = (solid(&formula.source), solid(drawn));
    if !read.iter().map(|c| c.1).eq(shown.iter().map(|c| c.1)) {
        return None;
    }
    let place = |range: &Range<usize>| {
        let range = formula.in_source(range);
        let first = read.partition_point(|(at, _)| *at < range.start);
        let end = read.partition_point(|(at, _)| *at < range.end);
        let last = end.checked_sub(1).filter(|last| *last >= first)?;
        let &(start, _) = shown.get(first)?;
        let &(end, character) = shown.get(last)?;
        Some(start..end + character.len_utf8())
    };
    let mut marks = Vec::new();
    for row in &formula.rows {
        // A sign that the list's tokens found is not written in the file's copy of the row, and
        // does not move.
        for mark in row.marks.iter().filter(|mark| !mark.found) {
            if let Some(range) = place(&mark.range) {
                marks.push(Mark {
                    tie: Tie::Name(mark.name.clone()),
                    range,
                });
            }
        }
        if let Some(range) = row.equals.as_ref().and_then(place) {
            marks.push(Mark {
                tie: Tie::Equals,
                range,
            });
        }
    }
    Some(marks)
}

pub(crate) fn cut(source: &str, mut marks: Vec<Mark>) -> Option<Cut> {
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
    let pieces = match at(&marks) {
        Some(pieces) => pieces,
        None => {
            marks.retain(|mark| mark.tie != Tie::Equals);
            match at(&marks) {
                Some(pieces) => pieces,
                None => {
                    marks.clear();
                    at(&marks)?
                }
            }
        }
    };
    Some(Cut { pieces, marks })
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

    fn dismiss(&self, _: &mut Window, cx: &mut App) -> bool {
        self.0
            .update(cx, |note, cx| note.dismiss(cx))
            .unwrap_or(false)
    }
}

#[cfg(test)]
impl NoteStudy {
    /// The step of the look that is open.
    pub(crate) fn open_step(&self) -> Option<usize> {
        let look = self.look.as_ref()?;
        look.opened.map(|_| look.step)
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
            follow_folder(project, &path, cx),
        ];
        cx.on_release(|note, cx| note.throw_away(cx)).detach();
        Self {
            editor: editor.downgrade(),
            path,
            study: None,
            reading_file: None,
            watching: None,
            is_reading: false,
            cuts: HashMap::new(),
            key: Key::Free,
            held_key: String::new(),
            look: None,
            leaving: None,
            watching_keys: Vec::new(),
            painted: HashSet::new(),
            window: None,
            _subscriptions: subscriptions,
            #[cfg(test)]
            drawn: Vec::new(),
            #[cfg(test)]
            reason_at: None,
            #[cfg(test)]
            dropped: Vec::new(),
        }
    }

    fn set_reading(&mut self, is_reading: bool, cx: &mut Context<Self>) {
        self.is_reading = is_reading;
        if !is_reading {
            self.drop_look(cx);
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
        if self.study == study {
            return;
        }
        self.drop_look(cx);
        self.cuts.clear();
        self.study = study;
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        self.editor.update(cx, |_, cx| cx.notify()).ok();
    }

    /// Returns false when the key is to do what it did before.
    fn space_down(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.key {
            Key::Turning => return false,
            Key::Waiting { .. } | Key::Looking | Key::Spent => return true,
            Key::Free => {}
        }
        if self.study.is_none() {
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
        // While it fades and the pointer rests, the key means the look that is there.
        let fading = self
            .look
            .as_ref()
            .filter(|look| look.opened.is_some() && !cx.global::<Keys>().has_pointer_moved)
            .map(|look| look.step);
        let Some(step) = fading.or_else(|| self.choose(window, cx)) else {
            self.watch_keys(window, cx);
            self.key = Key::Turning;
            return false;
        };
        let now = cx.background_executor().now();
        match &mut self.look {
            // It goes on from where it is.
            Some(look) if look.step == step => {
                look.presence.turn(true, now);
                look.stays = false;
                self.leaving = None;
            }
            _ => {
                self.drop_look(cx);
                self.look = Some(Look {
                    step,
                    opened: None,
                    presence: Presence {
                        from: 0.,
                        since: now,
                        is_rising: true,
                    },
                    stays: false,
                    origins: None,
                    plan: None,
                    bands: Bands::default(),
                    former: None,
                    why: None,
                });
                self.hang(cx);
            }
        }
        self.watch_keys(window, cx);
        self.key = Key::Waiting {
            _timer: cx.spawn(async move |note, cx| {
                cx.background_executor().timer(HOLD).await;
                note.update(cx, |note, cx| note.held_long_enough(cx)).ok();
            }),
        };
        self.redraw(cx);
        true
    }

    fn choose(&self, window: &Window, cx: &App) -> Option<usize> {
        let study = self.study.as_ref().filter(|_| self.is_reading)?;
        let editor = self.editor.upgrade()?;
        let page = Page::new(study, &editor, cx);
        let pointer = window.mouse_position();
        let is_pointed = cx.global::<Keys>().has_pointer_moved && page.seen.contains(&pointer);
        let y = if is_pointed {
            pointer.y
        } else {
            page.seen.center().y
        };
        page.step_near(study, y, Measures::new(cx).line_height() * REACH)
    }

    /// Puts the layer on the note, has the reason typeset and the two formulas cut.
    fn hang(&mut self, cx: &mut Context<Self>) {
        let (Some(study), Some(editor), Some(look)) = (
            self.study.clone(),
            self.editor.upgrade(),
            self.look.as_mut(),
        ) else {
            return;
        };
        let Some(step) = study.steps.get(look.step) else {
            return;
        };
        // A reason that stands in the row is not said twice.
        let why = (!step.in_row && !step.why.is_empty())
            .then(|| Rc::new(FormulaText::new(&parts(&step.why))));
        look.why = why.clone();
        let layer = Rc::new(StudyLayer(cx.weak_entity())) as Rc<dyn PageLayer>;
        editor.update(cx, |editor, cx| {
            set_page_layer(editor, LayerOwner::Study, Some(layer), cx);
            let texts = why.iter().map(|why| why.as_ref()).collect::<Vec<_>>();
            set_layer_formulas(editor, LayerOwner::Study, &texts, &[], cx);
        });
        let page = Page::new(&study, &editor, cx);
        for row in [step.from, step.to] {
            if let Some(place) = page.rows.get(&row)
                && let Some(drawn) = page.formulas.get(place.formula)
            {
                self.start_cut(row.formula, drawn.source.clone(), cx);
            }
        }
    }

    /// A formula is cut when it is first looked at, and kept while the note stays as it is.
    fn start_cut(&mut self, formula: usize, source: SharedString, cx: &mut Context<Self>) {
        if self
            .cuts
            .get(&formula)
            .is_some_and(|cutting| cutting.source == source)
        {
            return;
        }
        let marks = self
            .study
            .as_ref()
            .and_then(|study| marks_of(study.formulas.get(formula)?, &source));
        let Some(marks) = marks else {
            return;
        };
        let drawn = source.clone();
        let cutting = cx.background_spawn(async move { cut(&drawn, marks).map(Arc::new) });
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
        if !matches!(self.key, Key::Waiting { .. }) {
            return;
        }
        self.key = Key::Looking;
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
        self.redraw(cx);
    }

    fn key_up(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.key, Key::Free) || key != self.held_key {
            return;
        }
        match std::mem::replace(&mut self.key, Key::Free) {
            // A tap turns the page.
            Key::Waiting { .. } => {
                self.drop_look(cx);
                window.dispatch_action(editor::actions::MovePageDown::default().boxed_clone(), cx);
            }
            Key::Looking => {
                if self.look.as_ref().is_some_and(|look| !look.stays) {
                    self.leave(cx);
                }
            }
            Key::Free | Key::Turning | Key::Spent => {}
        }
    }

    fn keep(&mut self) -> bool {
        let is_open = matches!(self.key, Key::Looking) && self.leaving.is_none();
        match &mut self.look {
            Some(look) if is_open => {
                look.stays = true;
                true
            }
            _ => false,
        }
    }

    /// On to the next row with a step that is in sight. The page does not move.
    fn next_row(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_held = matches!(self.key, Key::Looking);
        let (Some(study), Some(editor), Some(look)) = (
            self.study.clone(),
            self.editor.upgrade(),
            self.look.as_mut(),
        ) else {
            return false;
        };
        let is_open = look.opened.is_some() && self.leaving.is_none() && (is_held || look.stays);
        let Some(current) = study.steps.get(look.step).filter(|_| is_open) else {
            return false;
        };
        let page = Page::new(&study, &editor, cx);
        let next = page
            .steps_in_sight(&study)
            .filter_map(|step| Some((study.steps.get(step)?.to, step)))
            .filter(|(to, _)| *to > current.to)
            .min();
        let Some((_, next)) = next else {
            return true;
        };
        let now = cx.background_executor().now();
        let opened = look.opened.unwrap_or(now);
        let plan = look.plan.take().map(|(_, plan)| plan);
        look.former = Some(Former {
            colors: plan.as_ref().and_then(|_| {
                let step = study.steps.get(look.step)?;
                let paper = |row: RowAt| {
                    let place = page.rows.get(&row)?;
                    Some(page.formulas.get(place.formula)?.paper)
                };
                Some(colors(paper(step.from)?, paper(step.to)?, cx))
            }),
            plan,
            at: now,
            t: milliseconds(now, opened),
            bands: look.bands.clone(),
        });
        look.step = next;
        look.opened = Some(now + SWITCH);
        look.origins = None;
        self.hang(cx);
        window.refresh();
        self.redraw(cx);
        true
    }

    /// Escape.
    fn dismiss(&mut self, cx: &mut Context<Self>) -> bool {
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
        let now = cx.background_executor().now();
        match &mut self.look {
            Some(look) if look.opened.is_some() => {
                look.stays = false;
                look.presence.turn(false, now);
                self.leaving = Some(cx.spawn(async move |note, cx| {
                    cx.background_executor().timer(FADING).await;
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
        if self.look.take().is_none() {
            return;
        }
        #[cfg(test)]
        self.drawn.clear();
        self.editor
            .update(cx, |editor, cx| {
                set_page_layer(editor, LayerOwner::Study, None, cx)
            })
            .ok();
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
        #[cfg(test)]
        {
            self.drawn.clear();
            self.reason_at = None;
        }
        let nothing = LayerElements::default();
        let (Some(study), Some(editor), Some(look)) = (
            self.study.clone(),
            self.editor.upgrade(),
            self.look.as_mut(),
        ) else {
            return nothing;
        };
        let (Some(opened), Some(step)) = (look.opened, study.steps.get(look.step)) else {
            return nothing;
        };
        let layout = Page::new(&study, &editor, cx);
        let (Some(from), Some(to)) = (
            layout.rows.get(&step.from).copied(),
            layout.rows.get(&step.to).copied(),
        ) else {
            self.drop_after_drawing(window, cx);
            return nothing;
        };
        let (Some(above), Some(target)) = (
            layout.formulas.get(from.formula),
            layout.formulas.get(to.formula),
        ) else {
            return nothing;
        };
        let origins = [above.picture.origin, target.picture.origin];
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
        let colors = colors(above.paper, target.paper, cx);

        // The two rows are clear, the others of their formulas a little dimmer.
        let pixels = |row: Bounds<Pixels>, dim| {
            let at = |y: Pixels| (y.as_f32() * scale).round();
            (at(row.top()), at(row.bottom()), dim)
        };
        look.bands = Bands(
            layout
                .rows
                .iter()
                .filter(|(at, _)| at.formula == step.from.formula || at.formula == step.to.formula)
                .map(|(at, row)| {
                    let is_looked_at = *at == step.from || *at == step.to;
                    pixels(row.bounds, if is_looked_at { 0. } else { ROW_DIM })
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
        let area = Bounds::from_corners(
            point(text.left().as_f32() * scale, text.top().as_f32() * scale),
            point(
                text.right().as_f32() * scale,
                text.bottom().as_f32() * scale,
            ),
        );
        let before = look
            .former
            .as_ref()
            .map_or(&look.bands, |former| &former.bands);
        let mut strokes = paint::dim(
            area,
            before,
            &look.bands,
            turned,
            dimming,
            &tinted_boxes(&editor, cx),
            scale,
            cx.theme().colors().editor_background,
        );
        if let Some(Former {
            plan: Some(plan),
            colors: Some(colors),
            at,
            t,
            ..
        }) = &look.former
        {
            let left = 1. - now.saturating_duration_since(*at).as_secs_f32() / FORMER.as_secs_f32();
            if left > 0. {
                strokes.extend(faded(plan.strokes(*t, is_still, *colors), left * presence));
            }
        }

        let cut_of = |cuts: &HashMap<usize, Cutting>, formula: usize| {
            cuts.get(&formula)
                .map(|cutting| (cutting.source.clone(), cutting.cut.clone()))
        };
        let plan_for = PlanFor {
            pictures: [above.picture, target.picture],
            scale: scale.to_bits(),
        };
        let is_planned = look
            .plan
            .as_ref()
            .is_some_and(|(made, _)| *made == plan_for);
        if !is_planned
            && let (
                Some((above_source, Some(Some(above_cut)))),
                Some((to_source, Some(Some(to_cut)))),
            ) = (
                cut_of(&self.cuts, step.from.formula),
                cut_of(&self.cuts, step.to.formula),
            )
            && above_source == above.source
            && to_source == target.source
        {
            let above_side = Side::new(above_cut, above.picture, from.bounds, from.index, scale);
            let target_side = Side::new(to_cut, target.picture, to.bounds, to.index, scale);
            let has_text_between = step.from.formula != step.to.formula;
            let plan = Plan::new(
                &above_side,
                &target_side,
                study
                    .formulas
                    .get(step.to.formula)
                    .and_then(|formula| formula.rows.get(step.to.row))
                    .is_some_and(|row| row.leaves_left_unsaid),
                step.fades,
                has_text_between,
                page.line_height.as_f32() * scale,
            );
            look.plan = Some((plan_for, Rc::new(plan)));
        }
        let mut landed = f32::MAX;
        if let Some((_, plan)) = &look.plan {
            landed = plan.landed(is_still);
            strokes.extend(faded(plan.strokes(t, is_still, colors), presence));
        }

        // The pictures of a row that was left are not needed any more.
        let needed = look
            .plan
            .iter()
            .map(|(_, plan)| plan)
            .chain(look.former.iter().filter_map(|former| former.plan.as_ref()))
            .flat_map(|plan| plan.sprite_names().cloned())
            .collect::<HashSet<_>>();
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

        let is_moving = presence < 1. || self.leaving.is_some() || t < landed.min(100_000.);
        if (is_moving || look.former.is_some()) && (look.plan.is_some() || presence < 1.) {
            window.request_animation_frame();
        }

        let (why_opacity, slide) = if is_still {
            (ramp(t, 300.0..450.), 0.)
        } else {
            let come = quart_out(ramp(t, WHY));
            (ramp(t, WHY), -8. * (1. - come))
        };
        let reason = look
            .why
            .clone()
            .filter(|_| why_opacity * presence > 0.)
            .and_then(|why| {
                place_reason(
                    &why,
                    page,
                    &editor,
                    &layout,
                    from,
                    to,
                    why_opacity * presence,
                    px(slide),
                    window,
                    cx,
                )
            });
        #[cfg(test)]
        {
            self.drawn.clone_from(&strokes);
            self.reason_at = reason.as_ref().map(|(_, bounds)| *bounds);
        }

        let mut kept_by = vec![from.bounds, to.bounds];
        kept_by.extend(reason.as_ref().map(|(_, bounds)| *bounds));
        let is_kept = look.stays && self.leaving.is_none();
        let note = cx.weak_entity();
        let painting = canvas(
            |_, _, _| {},
            move |_, (), window, cx| {
                paint::paint(&strokes, window, cx);
                if !is_kept {
                    return;
                }
                // A click anywhere else sends away a look that stayed.
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && !kept_by.iter().any(|one| one.contains(&event.position))
                    {
                        note.update(cx, |note, cx| note.leave(cx)).log_err();
                    }
                });
            },
        )
        .size_full();
        let over_page = div()
            .relative()
            .w(text.size.width)
            .h(text.size.height)
            .child(painting)
            .children(reason.map(|(element, bounds)| {
                div()
                    .absolute()
                    .left(bounds.left() - text.left())
                    .top(bounds.top() - text.top())
                    .w(bounds.size.width)
                    .child(element)
            }));
        LayerElements {
            over_page: Some(over_page.into_any_element()),
            foot: None,
        }
    }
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

/// The reason, and where it goes: in the margin beside the row, or else under it, or above the
/// row above, whichever covers nothing that is looked at.
fn place_reason(
    why: &FormulaText,
    page: &TextOverlayContext,
    editor: &Entity<Editor>,
    layout: &Page,
    from: RowPlace,
    to: RowPlace,
    opacity: f32,
    slide: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Option<(AnyElement, Bounds<Pixels>)> {
    let column = text_column(page, editor, window, cx);
    let (font, note_size) = text_font(editor, cx);
    let font_size = note_size * 0.92;
    let line = font_size * 1.4;
    let color = cx.theme().colors().text;
    let paper = layout.formulas.get(to.formula)?.paper;
    let text = page.text_bounds;
    let beside = text.left() + column.left + column.width + font_size * 1.5;
    let room = text.right() - beside - font_size * 0.5;
    let is_beside = room >= px(140.);
    let width = if is_beside {
        room.min(font_size * 18.)
    } else {
        column.width.min(font_size * 26.)
    };
    let build = |window: &mut Window, cx: &mut App| {
        let words = why.render(
            column,
            &font,
            font_size,
            color.opacity(opacity),
            font_size * 0.25,
            window,
            cx,
        );
        let box_ = div()
            .w(width)
            .text_size(font_size)
            .line_height(line)
            .child(words);
        if is_beside {
            box_
        } else {
            box_.px(font_size * 0.5)
                .py(font_size * 0.2)
                .rounded(px(4.))
                .bg(paper.opacity(opacity))
        }
    };
    let available = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
    let height = build(window, cx)
        .into_any_element()
        .layout_as_root(available, window, cx)
        .height;
    let origin = if is_beside {
        point(beside, to.bounds.center().y - line / 2.)
    } else {
        let left = text.left() + column.left + (column.width - width) / 2.;
        let under = to.bounds.bottom() + px(4.);
        let over = from.bounds.top() - px(4.) - height;
        let fits_under = under + height <= layout.seen.bottom();
        let fits_over = over >= layout.seen.top();
        let top = if fits_under || !fits_over {
            under
        } else {
            over
        };
        point(left, top)
    };
    let bounds = Bounds::new(origin, size(width, height));
    let element = build(window, cx).into_any_element();
    Some((
        element,
        Bounds::new(point(origin.x + slide, origin.y), bounds.size),
    ))
}
