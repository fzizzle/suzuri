//! What is asked in a note, and what its keys do.

mod later;
mod sheet;

use std::{
    any::Any,
    cell::Cell,
    collections::{HashMap, HashSet},
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use editor::{Addon, Editor, EditorEvent, TextOverlayContext, actions::Redo, actions::Undo};
use gpui::{
    Action, AnyWindowHandle, App, AppContext as _, AsyncWindowContext, Bounds, Context,
    DispatchPhase, Entity, EntityInputHandler, FocusHandle, Focusable as _, Global, KeyUpEvent,
    MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, SharedString, Subscription, Task,
    UTF16Selection, WeakEntity, Window, WindowId, px,
};
use language::TransactionId;
use markdown_live_preview::{
    FormulaOnPage, FormulaText, LayerElements, LayerOwner, LitFormula, LitPart, PageLayer, RowLine,
    TextPart, Thing, bounds_of, choose_row, covered_from, dismiss_page_layer, folded_on_page,
    formulas_on_page, has_page_layer, is_a_click, layer_takes_click, light_formulas,
    ranges_kept_from_view,
    reading::{default_study_row, is_reading, row_for_study},
    set_layer_formulas, set_page_layer, was_pressed_when_chosen,
};
use math_render::MathStyle;
use multi_buffer::{Anchor, MultiBufferSnapshot, ToOffset as _};
use suzuri_claude::{INSTALL_PAGE, Problem, find, sign_in_task};
use suzuri_kept::study_list_beside;
use suzuri_study::{BEFORE_YES, KeptReason, hold_row, let_go_of_row, one_line};
use util::ResultExt as _;

use later::Later;

use crate::{
    AskHere,
    agent::{AgentQuestion, AgentReply, answerer, trouble_now},
    footnote::{self, Spot},
    keep::{Entry, FileStep},
    light::{Cut, Meant, NEAR, cut, marks, marks_on_page},
    motion::Tween,
    page::{Line, anchor, formula_in_text, line_at, line_of, lines_in_sight, thing_in},
    read::{Answer, Reading, Reply, Row, Sign},
    remembered::{recall, remember},
    sent, signs,
    write::Change,
};

/// How long Space is held before the page goes to the place that says it.
pub const HOLD: Duration = Duration::from_millis(180);
pub(crate) const COME: Duration = Duration::from_millis(260);
pub(crate) const GO: Duration = Duration::from_millis(160);
/// A kept answer makes way before what takes its place can be read.
pub(crate) const GIVE_WAY: Duration = Duration::from_millis(100);

pub(crate) const NO_PLACE: &str = "This line has no place for a footnote.";
const GENERAL: &str = "In general, not from this note.";
const ELSEWHERE: &str = "This part of the note does not say it. Another one does:";
pub(crate) const SILENT: &str = "The note does not plainly say what this is.";
/// Where nothing says what the sign is, in the place of the answer.
pub(crate) const ENTER_ASKS: &str = "Enter asks Claude.";
pub(crate) const ASKING: &str = "Asking Claude…";
const UNSURE: &str = "The agent cannot tell either.";
/// Where a chat can be opened.
const UNSURE_OR_CHAT: &str = "The agent cannot tell either. A offers a chat.";
pub(crate) const OLD_NOTE: &str = "The note has changed. Press ? to ask again.";

/// The pointer at the last key, by window.
#[derive(Default)]
struct Pointers(HashMap<WindowId, (Point<Pixels>, bool)>);

impl Global for Pointers {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(Pointers::default());
    // Before the keymap acts on the key.
    cx.intercept_keystrokes(|_, window, cx| {
        let pointer = window.mouse_position();
        let window = window.window_handle().window_id();
        let pointers = &mut cx.global_mut::<Pointers>().0;
        let has_moved = pointers
            .get(&window)
            .is_none_or(|(before, _)| *before != pointer);
        pointers.insert(window, (pointer, has_moved));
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
        .register_action_renderer({
            let weak = weak.clone();
            move |editor, window, _| {
                if is_reading(editor) && !has_page_layer(editor, LayerOwner::Stand) {
                    listen(&weak, window);
                }
            }
        })
        .detach();
    // What was kept on a page is taken back there, where the editor takes back
    // nothing.
    take_back_on::<Undo>(editor, &weak, false);
    take_back_on::<Redo>(editor, &weak, true);
    cx.observe_self(follow).detach();
}

/// Only on a page: there the key and the click mean a question.
fn listen(editor: &WeakEntity<Editor>, window: &mut Window) {
    window.on_action(std::any::TypeId::of::<AskHere>(), {
        let editor = editor.clone();
        move |_, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            match note_of(&editor, cx) {
                Some(note) => note.update(cx, |note, cx| note.ask(window, cx)),
                None => cx.propagate(),
            }
        }
    });
    window.on_mouse_event({
        let editor = editor.clone();
        move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture
                && let Some(note) = note_of(&editor, cx)
            {
                note.update(cx, |note, cx| note.press(event, window, cx));
            }
        }
    });
    window.on_mouse_event({
        let editor = editor.clone();
        move |event: &MouseUpEvent, phase, window, cx| {
            // The editor keeps the end of a double click to itself.
            let is_heard_first = event.click_count > 1;
            if (phase == DispatchPhase::Capture) == is_heard_first
                && let Some(note) = note_of(&editor, cx)
            {
                note.update(cx, |note, cx| note.release(event, window, cx));
            }
        }
    });
}

fn take_back_on<A: Action>(editor: &mut Editor, weak: &WeakEntity<Editor>, again: bool) {
    let weak = weak.clone();
    editor
        .register_action(move |_: &A, window, cx| {
            let is_done = weak
                .read_with(cx, |editor, _| is_reading(editor))
                .unwrap_or(false)
                && note_of(&weak, cx).is_some_and(|note| {
                    note.update(cx, |note, cx| note.take_back(again, window, cx))
                });
            if !is_done {
                cx.propagate();
            }
        })
        .detach();
}

fn note_of(editor: &WeakEntity<Editor>, cx: &App) -> Option<Entity<NoteAsked>> {
    let addon = editor.upgrade()?.read(cx).addon::<AskedAddon>()?;
    Some(addon.note.clone())
}

pub(crate) struct AskedAddon {
    pub note: Entity<NoteAsked>,
    is_reading: bool,
}

impl Addon for AskedAddon {
    fn to_any(&self) -> &dyn Any {
        self
    }

    fn to_any_mut(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
}

/// Follows a note into reading view and out of it.
fn follow(editor: &mut Editor, cx: &mut Context<Editor>) {
    let is_read = is_reading(editor);
    let note = if let Some(addon) = editor.addon_mut::<AskedAddon>() {
        if addon.is_reading == is_read {
            return;
        }
        addon.is_reading = is_read;
        addon.note.clone()
    } else {
        if !is_read || editor.buffer().read(cx).as_singleton().is_none() {
            return;
        }
        let this = cx.entity();
        let note = cx.new(|cx| NoteAsked::new(&this, cx));
        editor.register_addon(AskedAddon {
            note: note.clone(),
            is_reading: is_read,
        });
        note
    };
    cx.defer(move |cx| note.update(cx, |note, cx| note.set_reading(is_read, cx)));
}

/// How far a question has come.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Stage {
    Asking,
    Answered(Answer),
    /// Another part of the note says it, and that may be about something else.
    Elsewhere(Range<usize>),
    /// What the sign is in any note.
    General,
    Silent,
    /// The same, and Claude can be asked. Nothing is sent before Enter.
    Offered,
    /// The chat can use the project folder. Enter opens it with this prior answer.
    Chat(Option<String>),
    UnderSheet,
    /// The agent is asked.
    Waiting,
    Agent(AgentAnswer),
    /// The agent cannot tell either.
    Unsure,
    Trouble(Problem),
}

/// What the agent said, which is never the note's word.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AgentAnswer {
    pub name: Option<String>,
    pub text: String,
    /// The day it was kept with the note, if that was before this question.
    pub kept_on: Option<String>,
    pub is_just_kept: bool,
}

impl From<Entry> for AgentAnswer {
    fn from(entry: Entry) -> Self {
        Self {
            name: entry.name,
            text: entry.says,
            kept_on: Some(entry.on),
            is_just_kept: false,
        }
    }
}

impl From<&KeptReason> for AgentAnswer {
    fn from(kept: &KeptReason) -> Self {
        Self {
            name: None,
            text: kept.says.clone(),
            kept_on: Some(kept.on.clone()),
            is_just_kept: false,
        }
    }
}

/// The key that shows the place.
enum Hold {
    Free,
    Waiting {
        _timer: Task<()>,
    },
    Looking,
    /// Study shows the row, and the question has stepped aside.
    Row,
    /// Down, and nothing more until it is let go.
    Spent,
}

/// The page is at the place that says it.
pub(crate) struct Visit {
    /// How the page was scrolled before.
    back: Point<f64>,
    /// It stays when the key is let go.
    pub stays: bool,
}

/// What was pressed before the note was read.
#[derive(Clone, Copy)]
enum Pressed {
    Turn(isize),
    Confirm,
}

/// The button that is down on the page.
struct Press {
    at: Point<Pixels>,
    /// With an answer already open, one click can ask on any row.
    was_open: bool,
    /// What the question was about.
    asked: Option<Sign>,
}

/// Enter while study says that nothing is noted about a row.
pub(crate) fn ask_about_row(
    editor: &Entity<Editor>,
    row: Thing,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(note) = note_of(&editor.downgrade(), cx) {
        note.update(cx, |note, cx| note.ask_about_row(row, window, cx));
    }
}

/// What a question shows, typeset.
#[derive(Default)]
pub(crate) struct Texts {
    pub sign: Option<Rc<FormulaText>>,
    pub answer: Option<Rc<FormulaText>>,
    pub place: Option<Rc<FormulaText>>,
    /// Only words supplied by the app can offer an action.
    pub hint: Option<String>,
}

pub(crate) struct Question {
    pub reading: Option<Rc<Reading>>,
    pub line: Option<Line>,
    /// The middle of the line in the window, as long as that is not known better.
    pub y: Pixels,
    /// Where the page was when the line was last in sight.
    pub top_row: Option<f64>,
    /// How far from there it stands since something else was in its place.
    pub aside: Cell<Pixels>,
    pub typed: String,
    undo: Vec<String>,
    redo: Vec<String>,
    /// Why the row follows from the one above, and not what a sign is.
    pub is_about_row: bool,
    /// The signs of the line, each once.
    signs: Vec<Sign>,
    /// Which of them Tab chose.
    turned: Option<usize>,
    pub asked: Option<Sign>,
    /// The sign that is lit on the page.
    pub lit: Option<Meant>,
    pub stage: Stage,
    pub notice: Option<SharedString>,
    /// Where the answer stands in the note.
    pub said_at: Option<(Thing, bool)>,
    pub texts: Texts,
    hold: Hold,
    /// When it comes back after study has shown the row, once that is gone.
    back_at: Option<Instant>,
    pub visit: Option<Visit>,
    /// How much of the page is dimmed around the place.
    pub dim: Tween,
    pub show: Tween,
    /// The answer coming in, and the thread that goes to its place before.
    pub answer_show: Tween,
    pub thread: Option<Instant>,
    waiting: Vec<Pressed>,
    /// How the page was scrolled before the line made room for the foot.
    lifted: Option<[Point<f64>; 2]>,
    /// Since when its answer stands, or an Enter was too soon to mean it.
    stands_since: Instant,
    is_enter_down: bool,
    /// Brings the answer for the sign that Tab chose.
    staying: Option<Task<()>>,
    /// The answer came without an Enter.
    came_by_itself: bool,
    offered_claude: bool,
    /// The note is not the one that was read.
    pub(crate) is_stale: bool,
    /// Asks the agent for as long as it is here.
    agent: Option<Task<()>>,
    /// A reply may use anything that was in sight when the reader asked.
    covered_at_send: Vec<Range<usize>>,
    /// Which question to the agent it waits for.
    number: usize,
}

/// An answer that stands in the note.
pub(crate) struct KeptLine {
    kept: footnote::Kept,
    pub anchor: Anchor,
    pub thing: Option<Thing>,
    pub text: Rc<FormulaText>,
    pub show: Tween,
    /// 0 while something else stands in its place.
    pub clear: Tween,
}

/// Where in the note a formula is that was cut, and what the page drew it from. One that reads the
/// same can have signs that mean something else.
pub(crate) type CutPlace = (usize, SharedString);

pub(crate) fn place_of_cut(drawn: &FormulaOnPage, snapshot: &MultiBufferSnapshot) -> CutPlace {
    (
        drawn.range.start.to_offset(snapshot).0,
        drawn.source.clone(),
    )
}

/// The formulas in the text with the sign that is meant.
fn rows_in_text<'a>(reading: &'a Reading, meant: &'a Meant) -> impl Iterator<Item = &'a Row> {
    reading
        .rows
        .iter()
        .filter(|row| !reading.study.formulas[row.formula].display)
        .filter(|row| row.signs.iter().any(|sign| meant.is(sign)))
}

/// Whether there is nothing else in a formula than the sign that is meant.
fn is_whole(reading: &Reading, row: &Row, meant: &Meant) -> bool {
    let whole = signs::key(&reading.text[row.range.clone()]);
    row.signs
        .iter()
        .any(|sign| meant.is(sign) && signs::key(&sign.tex) == whole)
}

/// What is asked in one note.
pub(crate) struct NoteAsked {
    pub editor: WeakEntity<Editor>,
    pub focus: FocusHandle,
    pub what_is: Rc<FormulaText>,
    pub question_mark: Rc<FormulaText>,
    pub question: Option<Question>,
    /// One that waits for the agent while something else has the page.
    later: Option<Later>,
    /// One that is closed, while it fades.
    pub going: Option<(Question, Task<()>)>,
    pub kept: Vec<KeptLine>,
    edge: Option<usize>,
    is_reading: bool,
    is_hung: bool,
    asking: Option<Task<()>>,
    pub(crate) writing: Option<Task<()>>,
    /// The steps that kept an answer here.
    pub(crate) steps: Vec<TransactionId>,
    /// The steps that kept an answer in the second file, and those taken back.
    pub(crate) kept_files: Vec<FileStep>,
    pub(crate) undone_files: Vec<FileStep>,
    /// The line last asked about, and how the page was scrolled.
    last: Option<(Anchor, Point<f64>)>,
    press: Option<Press>,
    /// For the layer, which is asked while the editor is in an update.
    is_open: Rc<Cell<bool>>,
    /// How often the agent was asked.
    number: usize,
    pub cuts: HashMap<CutPlace, Option<Arc<Cut>>>,
    cutting: Option<Task<()>>,
    /// The pictures of signs that the window may hold.
    pub painted: HashSet<SharedString>,
    window: Option<AnyWindowHandle>,
    pub line_height: Pixels,
    /// The question stands at the foot of the page, and not beside it.
    pub is_at_foot: bool,
    pub foot_height: markdown_live_preview::FootHeight,
    _subscriptions: Vec<Subscription>,
    watching: Vec<Subscription>,
    /// Set once a question was open: keys that come back to one that is closed
    /// go on to the note.
    pub(crate) returning: Option<Subscription>,
}

/// Words with their formulas told apart.
pub(crate) fn parts(text: &str) -> Vec<TextPart> {
    text.split('$')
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

fn formula_text(text: &str) -> Rc<FormulaText> {
    Rc::new(FormulaText::new(&parts(text)))
}

/// No time at all when the system is asked for less movement.
pub(crate) fn lasting(time: Duration, cx: &App) -> Duration {
    if cx.reduce_motion() {
        Duration::ZERO
    } else {
        time
    }
}

impl NoteAsked {
    fn new(editor: &Entity<Editor>, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![cx.subscribe(editor, |note, _, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                if let Some(question) = &mut note.question {
                    question.is_stale = true;
                    if question.stage == Stage::Waiting {
                        question.agent = None;
                        note.show(Stage::Silent, OLD_NOTE.into(), None, cx);
                    }
                }
                if let Some(later) = &mut note.later {
                    later.stop();
                }
                note.cuts.clear();
                note.cutting = None;
                note.find_kept(cx);
            }
        })];
        subscriptions.push(cx.observe(editor, |note, editor, cx| note.follow_sheet(&editor, cx)));
        cx.on_release(|note, cx| note.throw_away(cx)).detach();
        Self {
            editor: editor.downgrade(),
            focus: cx.focus_handle(),
            what_is: formula_text("What is"),
            question_mark: formula_text("?"),
            question: None,
            later: None,
            going: None,
            kept: Vec::new(),
            edge: None,
            is_reading: false,
            is_hung: false,
            asking: None,
            writing: None,
            steps: Vec::new(),
            kept_files: Vec::new(),
            undone_files: Vec::new(),
            last: None,
            press: None,
            is_open: Rc::default(),
            number: 0,
            cuts: HashMap::new(),
            cutting: None,
            painted: HashSet::new(),
            window: None,
            line_height: px(24.),
            is_at_foot: false,
            foot_height: Default::default(),
            _subscriptions: subscriptions,
            watching: Vec::new(),
            returning: None,
        }
    }

    fn set_reading(&mut self, is_reading: bool, cx: &mut Context<Self>) {
        if is_reading && let Some(editor) = self.editor.upgrade() {
            self.follow_sheet(&editor, cx);
        }
        self.is_reading = is_reading;
        if !is_reading {
            self.question = None;
            self.later = None;
            self.going = None;
            self.watching.clear();
        }
        self.find_kept(cx);
    }

    /// An answer quotes the note, so while a part of it is kept from the reader, as during an
    /// exam, nothing is asked and nothing that was kept is shown.
    pub(crate) fn is_kept_from_view(&self, cx: &App) -> bool {
        self.editor
            .upgrade()
            .is_none_or(|editor| suzuri_study::help_is_blocked(&editor, cx))
    }

    // --- The question ---

    /// The key: a question at the line one is at. With one open already it asks
    /// for another sign of the same line.
    pub(crate) fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_kept_from_view(cx) {
            return;
        }
        if self.question.as_ref().is_some_and(Question::is_aside) {
            return;
        }
        if let Some(question) = &mut self.question
            && question.visit.is_none()
            && !question.is_stale
        {
            question.clear_field();
            self.changed(cx);
            return;
        }
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let Some(bounds) = editor.read(cx).drawn_text().map(|drawn| drawn.bounds()) else {
            return;
        };
        let row = row_for_study(&editor, window, cx)
            .map(|meant| meant.row)
            .or_else(|| {
                let at = suzuri_study::line_for_study(&editor, window, cx)?;
                thing_in(&editor, &(at..at), cx)
            })
            .or_else(|| default_study_row(&editor, cx));
        if let Some(row) = row {
            let y = bounds_of(&editor, &row, cx).unwrap_or(bounds).center().y;
            self.read_note(window, cx, move |note, reading, window, cx| {
                if let Some(editor) = note.editor.upgrade() {
                    let line = line_of(&reading, &editor, &row, cx);
                    note.line_found(reading, Some(line), window, cx);
                }
            });
            self.open(y, window, cx);
            return;
        }
        let id = window.window_handle().window_id();
        let pointer = cx.global::<Pointers>().0.get(&id).copied();
        let pointed = pointer
            .filter(|(at, has_moved)| *has_moved && bounds.contains(at))
            .map(|(at, _)| at);
        let scroll = editor.update(cx, |editor, cx| editor.scroll_position(cx));
        let last = self.last.filter(|(_, before)| *before == scroll);
        let last = last.map(|(anchor, _)| {
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            anchor.to_offset(&snapshot).0
        });
        self.read_note(window, cx, move |note, reading, window, cx| {
            let Some(editor) = note.editor.upgrade() else {
                return;
            };
            let again = last.filter(|_| pointed.is_none()).and_then(|last| {
                let mut lines = lines_in_sight(&reading, &editor, cx);
                let index = lines.iter().position(|(line, _)| {
                    line.at == last || line.signs.iter().any(|sign| sign.range.start == last)
                })?;
                Some(lines.swap_remove(index).0)
            });
            let line = again.or_else(|| {
                let position = pointed.unwrap_or(bounds.center());
                let line_height = note.line_height;
                line_at(
                    &reading,
                    &editor,
                    position,
                    pointed.is_some(),
                    line_height,
                    cx,
                )
            });
            note.line_found(reading, line, window, cx);
        });
        self.open(pointed.unwrap_or(bounds.center()).y, window, cx);
    }

    /// Asks the agent why a row follows from the one above. What it said and was kept comes first.
    fn ask_about_row(&mut self, row: Thing, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_kept_from_view(cx) || self.question.is_some() {
            return;
        }
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let Some(bounds) = bounds_of(&editor, &row, cx) else {
            return;
        };
        self.read_note(window, cx, move |note, reading, window, cx| {
            if let Some(editor) = note.editor.upgrade() {
                let line = line_of(&reading, &editor, &row, cx);
                note.line_found(reading, Some(line), window, cx);
                note.answer_row(window, cx);
            }
        });
        self.open(bounds.center().y, window, cx);
        if let Some(question) = &mut self.question {
            question.is_about_row = true;
        }
    }

    fn answer_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The reader can have asked for a sign meanwhile.
        let question = self.question.as_ref();
        let Some(question) =
            question.filter(|question| question.is_about_row && question.stage == Stage::Asking)
        else {
            return;
        };
        let reading = question.reading.as_ref();
        let kept = reading.and_then(|reading| reading.reason_at(question.at()?));
        match kept.map(AgentAnswer::from) {
            Some(answer) => self.show_agent(answer, cx),
            // Enter came for the offer in the look of study.
            None => self.ask_agent(true, window, cx),
        }
    }

    /// Shows an empty question at a height of the window, and gives it the keys.
    fn open(&mut self, y: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.going = None;
        if self.later.take().is_some() {
            self.explain("This question replaces the one that was waiting.", cx);
        }
        let mut show = Tween::still(0., now);
        show.go(1., now, lasting(COME, cx), now);
        self.question = Some(Question {
            reading: None,
            line: None,
            y,
            top_row: None,
            aside: Cell::new(px(0.)),
            typed: String::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            is_about_row: false,
            signs: Vec::new(),
            turned: None,
            asked: None,
            lit: None,
            stage: Stage::Asking,
            notice: None,
            said_at: None,
            texts: Texts::default(),
            hold: Hold::Free,
            back_at: None,
            visit: None,
            dim: Tween::still(0., now),
            show,
            answer_show: Tween::still(0., now),
            thread: None,
            waiting: Vec::new(),
            lifted: None,
            stands_since: now,
            is_enter_down: false,
            staying: None,
            came_by_itself: false,
            offered_claude: false,
            is_stale: false,
            agent: None,
            covered_at_send: Vec::new(),
            number: 0,
        });
        self.take_keys(window, cx);
        self.changed(cx);
    }

    fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window = Some(window.window_handle());
        let focus = self.focus.clone();
        window.focus(&focus, cx);
        // The command palette and the like give the keys back to whatever had
        // them, also when that is a question which has closed since.
        if self.returning.is_none() {
            self.returning = Some(cx.on_focus(&focus, window, |note, window, cx| {
                if note.question.is_none()
                    && let Some(editor) = note.editor.upgrade()
                {
                    window.focus(&editor.focus_handle(cx), cx);
                }
            }));
        }
        self.watching = vec![
            // A press beside it, or another thing that takes the keys.
            cx.on_blur(&focus, window, |note, window, cx| {
                if window.is_window_active() {
                    note.lose_keys(window, cx);
                }
            }),
            // Another window gets to hear that Space was let go.
            cx.observe_window_activation(window, |note, window, cx| {
                if !window.is_window_active() {
                    note.let_go(window, cx);
                    note.let_go_of_enter();
                }
            }),
        ];
    }

    /// Reads the note and its second file as they are now, away from the page's
    /// thread.
    fn read_note(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Rc<Reading>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let (text, second_file, file_system) = {
            let editor = editor.read(cx);
            let text = editor.buffer().read(cx).snapshot(cx).text();
            let file_system = editor
                .project()
                .map(|project| project.read(cx).fs().clone());
            let second_file = path_of(editor, cx).map(|path| study_list_beside(&path));
            (text, second_file, file_system)
        };
        self.asking = Some(cx.spawn_in(window, async move |note, cx| {
            let reading = cx
                .background_spawn(async move {
                    // Most notes have none.
                    let file = match second_file.zip(file_system) {
                        Some((path, file_system)) => file_system.load(&path).await.ok(),
                        None => None,
                    };
                    Reading::new(text, file.as_deref())
                })
                .await;
            in_window(&note, cx, |note, window, cx| {
                // It can have begun while the note was read.
                if note.is_kept_from_view(cx) {
                    note.go_home(window, cx);
                } else {
                    then(note, Rc::new(reading), window, cx)
                }
            });
        }));
    }

    fn line_found(
        &mut self,
        reading: Rc<Reading>,
        line: Option<Line>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let Some(question) = &mut self.question else {
            return;
        };
        // Several places of a line can have the same sign.
        let mut signs: Vec<Sign> = Vec::new();
        for sign in line.iter().flat_map(|line| &line.signs) {
            if !signs.iter().any(|known| known.key == sign.key) {
                signs.push(sign.clone());
            }
        }
        question.signs = signs;
        question.reading = Some(reading);
        if let Some(line) = &line {
            let before = scrolled_down(&editor, cx);
            choose_row(&editor, line.anchor..line.anchor, window, cx);
            let scroll = editor.update(cx, |editor, cx| editor.scroll_position(cx));
            self.last = Some((line.anchor, scroll));
            if let Some(bounds) = line.bounds(&editor, cx) {
                // It was drawn before the page moved for the row.
                let moved = scrolled_down(&editor, cx) - before;
                question.y = bounds.center().y - self.line_height * moved as f32;
            }
        }
        question.line = line;
        let waiting = std::mem::take(&mut question.waiting);
        self.make_room(window, cx);
        self.changed(cx);
        for pressed in waiting {
            match pressed {
                Pressed::Turn(by) => self.turn(by, window, cx),
                Pressed::Confirm if window.is_window_active() => self.confirm(window, cx),
                Pressed::Confirm => {}
            }
        }
    }

    /// At the foot of a narrow page the question must not cover its own line.
    fn make_room(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const LINES: f32 = 7.;
        let line_height = self.line_height;
        let (true, Some(editor), Some(question)) =
            (self.is_at_foot, self.editor.upgrade(), &mut self.question)
        else {
            return;
        };
        let Some(bounds) = editor.read(cx).drawn_text().map(|drawn| drawn.bounds()) else {
            return;
        };
        let hidden = question.y - (bounds.bottom() - line_height * LINES);
        if hidden <= px(0.) {
            return;
        }
        let back = editor.update(cx, |editor, cx| editor.scroll_position(cx));
        scroll_by(&editor, f64::from(hidden / line_height), window, cx);
        let there = editor.update(cx, |editor, cx| editor.scroll_position(cx));
        question.lifted = Some([back, there]);
    }

    /// Tab. Whoever stays at a sign gets its answer as after Enter.
    pub(crate) fn turn(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = &mut self.question else {
            return;
        };
        if question.is_aside() {
            // The next name of the row.
            cx.propagate();
            return;
        }
        if question.visit.is_some() {
            return;
        }
        if question.reading.is_none() {
            question.waiting.push(Pressed::Turn(by));
            return;
        }
        let count = question.signs.len() as isize;
        if count == 0 {
            return;
        }
        let shown = question
            .asked
            .as_ref()
            .or(question.shown().as_ref())
            .and_then(|shown| question.signs.iter().position(|sign| sign.key == shown.key));
        let next = match shown {
            Some(shown) => (shown as isize + by).rem_euclid(count),
            None => 0,
        };
        question.clear_field();
        question.turned = Some(next as usize);
        question.staying = Some(cx.spawn_in(window, async move |note, cx| {
            cx.background_executor().timer(BEFORE_YES).await;
            in_window(&note, cx, |note, window, cx| note.stayed(window, cx));
        }));
        self.changed(cx);
    }

    /// Answers for the sign that Tab chose, if it still is only chosen.
    fn stayed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = &self.question else {
            return;
        };
        let is_chosen = question.stage == Stage::Asking
            && question.turned.is_some()
            && !question.is_about_row
            && !question.is_aside()
            && !question.is_stale;
        let (Some(reading), Some(sign)) = (question.reading.clone(), question.shown()) else {
            return;
        };
        if !is_chosen {
            return;
        }
        self.answer(&reading, Some(sign), window, cx);
        if let Some(question) = &mut self.question {
            question.came_by_itself = true;
        }
    }

    /// Enter. One that is held down counts once, or its repeats would go on to what it opened.
    pub(crate) fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.question.as_mut();
        let is_repeat =
            question.is_some_and(|question| std::mem::replace(&mut question.is_enter_down, true));
        if !is_repeat && !window.is_key_repeat() && window.is_window_active() {
            self.confirm(window, cx);
        }
    }

    pub(crate) fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = &mut self.question else {
            return;
        };
        if question.is_aside() {
            // The names stay, or the agent is asked about the row. The page stays where it is.
            question.lifted = None;
            self.go_home(window, cx);
            cx.propagate();
            return;
        }
        let is_going = question.said_at.is_some() && matches!(question.hold, Hold::Waiting { .. });
        if question.visit.is_some() || is_going {
            self.stay(cx);
            return;
        }
        let Some(reading) = question.reading.clone() else {
            question.waiting.push(Pressed::Confirm);
            return;
        };
        let sends = matches!(
            question.stage,
            Stage::Elsewhere(_)
                | Stage::General
                | Stage::Silent
                | Stage::Chat(_)
                | Stage::Offered
                | Stage::Trouble(_)
        );
        // An Enter for the question must not keep the answer that came just before it.
        let keeps = question.came_by_itself && matches!(question.stage, Stage::Answered(_));
        if (sends || keeps) && !question.has_stood(cx.background_executor().now()) {
            let again = match question.stage {
                Stage::Offered => "Enter again for Claude.",
                Stage::Chat(_) => "Enter again opens chat with folder access.",
                _ => return,
            };
            question.texts.answer = Some(formula_text(again));
            question.texts.hint = Some(again.into());
            self.changed(cx);
            return;
        }
        match &question.stage {
            // What was read may no longer be what the note says.
            Stage::Asking if question.is_stale => {
                self.show(Stage::Silent, OLD_NOTE.into(), None, cx);
            }
            Stage::Asking if question.is_about_row => self.answer_row(window, cx),
            Stage::Asking => {
                let shown = question.shown();
                if shown.is_none() && question.typed.trim().is_empty() {
                    return;
                }
                self.answer(&reading, shown, window, cx);
            }
            Stage::Answered(answer) => {
                if question.is_stale {
                    question.notice = Some(crate::write::CHANGED.into());
                    self.changed(cx);
                    return;
                }
                let answer = answer.clone();
                let insertions = question.spot().and_then(|spot| {
                    footnote::insertions(&reading.text, &spot, &answer.tex, &answer.words)
                });
                match insertions {
                    Some(insertions) => self.write(Change::Keep(insertions), window, cx),
                    None => self.say(NO_PLACE, cx),
                }
            }
            Stage::Elsewhere(_) | Stage::General | Stage::Silent | Stage::Offered => {
                let said_yes = question.stage == Stage::Offered
                    || (question.offered_claude && question.stage != Stage::Silent);
                self.ask_agent(said_yes, window, cx);
            }
            Stage::Chat(_) => self.open_chat(true, window, cx),
            Stage::Trouble(problem) => match problem {
                Problem::NotInstalled | Problem::TooOld => cx.open_url(INSTALL_PAGE),
                Problem::SignedOut => self.sign_in(window, cx),
                _ => self.ask_agent(true, window, cx),
            },
            Stage::Agent(answer) => {
                let answer = answer.clone();
                self.keep_answer(&answer, window, cx);
            }
            Stage::Waiting | Stage::Unsure | Stage::UnderSheet => {}
        }
    }

    pub(crate) fn say(&mut self, words: &'static str, cx: &mut Context<Self>) {
        if let Some(question) = &mut self.question {
            question.notice = Some(words.into());
        }
        self.changed(cx);
    }

    fn answer(
        &mut self,
        reading: &Rc<Reading>,
        sign: Option<Sign>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        let come = lasting(COME, cx);
        let is_still = cx.reduce_motion();
        let (Some(editor), Some(question)) = (self.editor.upgrade(), &mut self.question) else {
            return;
        };
        let at = question.line.as_ref().map_or(0, |line| line.at);
        let can_ask = answerer(editor.read(cx), cx).is_some();
        let reply = match (&sign, self.edge) {
            (Some(sign), Some(from)) => reading.above_sheet(sign, at, from),
            (Some(sign), None) => Some(reading.answer(sign, at)),
            (None, edge) => {
                let kept = reading.kept(&signs::key(&question.typed), at);
                let reply = kept.map_or(Reply::Silent, |entry| Reply::Kept(entry.clone()));
                (!edge.is_some_and(|from| reading.under_sheet(&reply, from))).then_some(reply)
            }
        };
        question.asked = sign;
        let Some(reply) = reply else {
            return self.under_sheet(cx);
        };
        if let Reply::Kept(entry) = &reply {
            self.show_agent(entry.clone().into(), cx);
            return;
        }
        if reply == Reply::Silent && can_ask {
            self.ask_agent(false, window, cx);
            return;
        }
        let mut general = None;
        let (stage, place) = match reply {
            Reply::Says(answer) => {
                let place = answer.place.clone();
                (Stage::Answered(answer), place)
            }
            Reply::Elsewhere(place) => (Stage::Elsewhere(place.clone()), Some(place)),
            Reply::General(words) => {
                general = Some(formula_text(&words));
                (Stage::General, None)
            }
            Reply::Kept(_) | Reply::Silent => (Stage::Silent, None),
        };
        let is_answer = matches!(stage, Stage::Answered(_));
        question.texts.answer = match &stage {
            Stage::Answered(answer) => Some(formula_text(&answer.words)),
            Stage::Elsewhere(_) => Some(formula_text(ELSEWHERE)),
            Stage::General => general,
            _ => Some(formula_text(SILENT)),
        };
        question.texts.place = match &place {
            Some(place) if !is_answer && can_ask => {
                let name = reading.name_of(place, at);
                Some(formula_text(&format!("{name}.")))
            }
            Some(place) => Some(formula_text(&reading.name_of(place, at))),
            None if is_answer => Some(formula_text("from the names kept with the note")),
            None if stage == Stage::General => Some(formula_text(GENERAL)),
            None => None,
        };
        question.said_at = place
            .as_ref()
            .and_then(|place| Some((thing_in(&editor, place, cx)?, place.start < at)));
        let is_same_line = place.as_ref().is_some_and(|place| {
            crate::read::line_around(&reading.text, at).contains(&place.start)
        });
        let has_thread = question.said_at.is_some() && !is_same_line && !is_still;
        question.thread = has_thread.then_some(now);
        question.answer_show = Tween::still(0., now);
        let begins = if has_thread { now + THREAD } else { now };
        question.answer_show.go(1., begins, come, now);
        question.texts.hint = (can_ask && matches!(stage, Stage::Elsewhere(_) | Stage::General))
            .then(|| ENTER_ASKS.into());
        question.offered_claude = can_ask;
        question.stage = stage;
        question.stands_since = now;
        self.changed(cx);
    }

    // --- The agent ---

    /// Shows something that no place of the note says.
    pub(crate) fn show(
        &mut self,
        stage: Stage,
        words: String,
        line: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let now = cx.background_executor().now();
        let come = lasting(COME, cx);
        let Some(question) = &mut self.question else {
            return;
        };
        question.texts.answer = Some(formula_text(&words));
        question.texts.place = line.as_deref().map(formula_text);
        question.texts.hint = match &stage {
            Stage::Offered | Stage::Chat(_) | Stage::Trouble(_) => Some(words),
            Stage::Unsure if words == UNSURE_OR_CHAT => Some(words),
            Stage::Agent(_) => line.filter(|line| line.contains("Enter ")),
            _ => None,
        };
        question.said_at = None;
        question.thread = None;
        question.notice = None;
        question.answer_show = Tween::still(0., now);
        question.answer_show.go(1., now, come, now);
        question.stage = stage;
        question.stands_since = now;
        self.changed(cx);
    }

    fn show_agent(&mut self, answer: AgentAnswer, cx: &mut Context<Self>) {
        if let Some(from) = self.edge
            && let Some(reading) = self
                .question
                .as_ref()
                .and_then(|question| question.reading.as_ref())
            && suzuri_study::SheetWords::new(&reading.text, from).hides(&answer.text)
        {
            return self.under_sheet(cx);
        }
        let (words, line) = (answer.text.clone(), answer.line(self.has_chat(cx)));
        self.show(Stage::Agent(answer), words, Some(line), cx);
    }

    /// Only Enter in the active window or a click on the offer says yes.
    /// This is the one place from which a part of a note is sent.
    fn ask_agent(&mut self, said_yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(editor), Some(question)) = (self.editor.upgrade(), &mut self.question) else {
            return;
        };
        let Some(answerer) = answerer(editor.read(cx), cx) else {
            return;
        };
        if question.is_stale {
            self.show(Stage::Silent, OLD_NOTE.into(), None, cx);
            return;
        }
        if self.is_kept_from_view(cx) {
            return self.go_home(window, cx);
        }
        let covered = self.covered(cx);
        let folded = folded_on_page(editor.read(cx), cx).unwrap_or_default();
        let Some(asked) = self
            .question
            .as_ref()
            .and_then(|question| question.question_for_agent(&covered, &folded))
        else {
            // What was typed belongs to no line.
            return self.show(Stage::Silent, SILENT.into(), None, cx);
        };
        let path = self.path_of_note(cx);
        let known = recall(&path, &asked, cx);
        if let Some(reply) = known {
            self.show_reply(Ok(reply), cx);
            return;
        }
        if !said_yes {
            return self.show(Stage::Offered, ENTER_ASKS.into(), None, cx);
        }
        let Some(question) = &mut self.question else {
            return;
        };
        self.number += 1;
        let number = self.number;
        question.number = number;
        question.covered_at_send = covered;
        // A closed tab can outlive its place in a pane, for instance in the history.
        let id = editor.entity_id();
        let removed = editor.read(cx).workspace().map(|workspace| {
            cx.subscribe(&workspace, move |note, workspace, event, cx| {
                if matches!(event, workspace::Event::ItemRemoved { item_id } if *item_id == id)
                    && workspace.read(cx).pane_for_item_id(id).is_none()
                {
                    note.stop_waiting(cx);
                }
            })
        });
        let here = window.window_handle().window_id();
        let this = cx.weak_entity();
        let closed = cx.on_window_closed(move |cx, window| {
            if here == window {
                this.update(cx, |note, cx| note.stop_waiting(cx)).ok();
            }
        });
        let asking = answerer.ask(asked.clone(), cx);
        question.agent = Some(cx.spawn_in(window, async move |note, cx| {
            let _until_closed = (removed, closed);
            let reply = asking.await;
            in_window(&note, cx, |note, window, cx| {
                if let Ok(reply) = &reply {
                    remember(&path, &asked, reply, cx);
                }
                note.agent_replied(number, reply, window, cx);
            });
        }));
        self.show(Stage::Waiting, ASKING.into(), None, cx);
    }

    fn stop_waiting(&mut self, cx: &mut Context<Self>) {
        self.later = None;
        self.close(cx);
    }

    pub(crate) fn agent_replied(
        &mut self,
        number: usize,
        reply: Result<AgentReply, Problem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reply = match &mut self.later {
            Some(later) => match later.take_reply(number, reply) {
                Some(reply) => reply,
                None => return,
            },
            None => reply,
        };
        let waits = self
            .question
            .as_ref()
            .is_some_and(|question| question.number == number && question.stage == Stage::Waiting);
        if !waits {
            return;
        }
        if self.is_kept_from_view(cx)
            || self
                .question
                .as_ref()
                .is_some_and(|question| !question.may_return(&self.covered(cx)))
        {
            self.put_off(window, cx);
            if let Some(later) = &mut self.later {
                later.take_reply(number, reply);
            }
            return;
        }
        self.show_reply(reply, cx);
    }

    fn show_reply(&mut self, reply: Result<AgentReply, Problem>, cx: &mut Context<Self>) {
        match reply {
            Ok(AgentReply::Says { name, text }) => {
                let answer = AgentAnswer {
                    name,
                    text,
                    kept_on: None,
                    is_just_kept: false,
                };
                self.show_agent(answer, cx);
            }
            Ok(AgentReply::Unsure) => {
                let has_chat = self.has_chat(cx);
                let words = if has_chat { UNSURE_OR_CHAT } else { UNSURE };
                self.show(Stage::Unsure, words.into(), None, cx);
            }
            Err(problem) => {
                let line = trouble_now(&problem);
                self.show(Stage::Trouble(problem), line, None, cx);
            }
        }
    }

    /// Where the note is on the disk, or nothing.
    pub(crate) fn path_of_note(&self, cx: &App) -> String {
        let editor = self.editor.upgrade();
        let path = editor.and_then(|editor| path_of(editor.read(cx), cx));
        path.map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// What of the note is covered here or in another view.
    pub(crate) fn covered(&self, cx: &mut App) -> Vec<Range<usize>> {
        let Some(editor) = self.editor.upgrade() else {
            return Vec::new();
        };
        let note = editor.read(cx);
        let buffer = note.buffer().read(cx).as_singleton();
        let snapshot = note.buffer().read(cx).snapshot(cx);
        let mut covered = ranges_kept_from_view(note)
            .into_iter()
            .map(|range| range.start.to_offset(&snapshot).0..range.end.to_offset(&snapshot).0)
            .collect::<Vec<_>>();
        // A sheet may be lower in this view than in another view of the same note.
        let mut others = markdown_live_preview::note_editors(cx);
        others.retain(|other| other != &editor);
        for view in std::iter::once(&editor).chain(&others) {
            if view != &editor
                && (buffer.is_none() || view.read(cx).buffer().read(cx).as_singleton() != buffer)
            {
                continue;
            }
            if let Some(from) = view.update(cx, |view, cx| covered_from(view, cx)) {
                covered.push(from.to_offset(&snapshot).0..snapshot.len().0);
            }
        }
        covered
    }

    /// Opens the page of the program in the browser, from a terminal of the app.
    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self
            .editor
            .upgrade()
            .and_then(|editor| editor.read(cx).workspace());
        let Some(workspace) = workspace else {
            return;
        };
        let program = find().unwrap_or_else(|| "claude".into());
        workspace.update(cx, |workspace, cx| {
            workspace
                .spawn_in_terminal(sign_in_task(&program), window, cx)
                .detach();
        });
    }

    /// The note has an undo history of its own. Leave it alone even at either end.
    pub(crate) fn undo_typing(&mut self, again: bool, cx: &mut Context<Self>) {
        let Some(question) = &mut self.question else {
            return;
        };
        if question.visit.is_some() || question.is_aside() {
            return;
        }
        let (from, to) = if again {
            (&mut question.redo, &mut question.undo)
        } else {
            (&mut question.undo, &mut question.redo)
        };
        if let Some(typed) = from.pop() {
            to.push(std::mem::take(&mut question.typed));
            question.start_again(typed);
            self.changed(cx);
        }
    }

    pub(crate) fn erase(&mut self, cx: &mut Context<Self>) {
        let Some(question) = &mut self.question else {
            return;
        };
        if question.visit.is_some() || question.is_aside() {
            return;
        }
        if question.stage == Stage::Asking {
            if !question.typed.is_empty() {
                question.before_typing();
                question.typed.pop();
            }
            question.turned = None;
        } else {
            let typed = std::mem::take(&mut question.typed);
            question.start_again(typed);
        }
        self.changed(cx);
    }

    fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text
            .chars()
            .filter(|c| !c.is_control() && *c != '?')
            .collect::<String>();
        let Some(question) = &mut self.question else {
            return;
        };
        if text.trim().is_empty() || question.visit.is_some() || question.is_aside() {
            return;
        }
        question.before_typing();
        if question.stage == Stage::Asking {
            question.is_about_row = false;
            question.typed.push_str(&text);
            question.turned = None;
            question.notice = None;
        } else {
            question.start_again(text);
        }
        self.changed(cx);
    }

    // --- The place that says it ---

    /// Space is down.
    pub(crate) fn look_there(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = &mut self.question else {
            return;
        };
        if question.visit.is_some() || !matches!(question.hold, Hold::Free) {
            return;
        }
        if question.is_typed() {
            if !question.typed.ends_with(' ') {
                question.before_typing();
                question.typed.push(' ');
                self.changed(cx);
            }
            return;
        }
        question.hold = Hold::Waiting {
            _timer: cx.spawn_in(window, async move |note, cx| {
                cx.background_executor().timer(HOLD).await;
                in_window(&note, cx, |note, window, cx| {
                    note.held_long_enough(window, cx);
                });
            }),
        };
    }

    fn held_long_enough(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(editor), Some(question)) = (&self.editor.upgrade(), &mut self.question) else {
            return;
        };
        if question.said_at.is_some() {
            self.go_there(window, cx);
        } else if question.is_typed() {
            question.hold = Hold::Free;
        } else if hold_row(editor, window, cx) {
            let now = cx.background_executor().now();
            question.hold = Hold::Row;
            question.show.go(0., now, lasting(GO, cx), now);
            self.changed(cx);
        } else {
            question.hold = Hold::Spent;
        }
    }

    /// The row is not looked at any more, and the question comes back to its place.
    fn come_back_from_row(&mut self, hold: Hold, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Some(question) = &mut self.question {
            question.hold = hold;
            let back = now + GO;
            question.back_at = Some(back);
            question.show.go(1., back, lasting(COME, cx), now);
        }
        self.changed(cx);
    }

    fn go_there(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let line_height = self.line_height;
        let lasts = lasting(COME, cx);
        let (Some(editor), Some(question)) = (self.editor.upgrade(), &mut self.question) else {
            return;
        };
        let Some((thing, _)) = &question.said_at else {
            return;
        };
        question.hold = Hold::Looking;
        question.visit = Some(Visit {
            back: editor.update(cx, |editor, cx| editor.scroll_position(cx)),
            stays: false,
        });
        question.dim.go(1., now, lasts, now);
        let place = thing.range.start;
        let away = editor.update(cx, |editor, cx| {
            let map = editor.display_snapshot(cx);
            let bounds = editor.drawn_text()?.bounds();
            let there = editor.window_y_of_text(place, &map, window, cx)?;
            let in_sight = bounds.top() + line_height..bounds.bottom() - line_height * 2.;
            let is_seen = in_sight.contains(&there.start) && there.end <= bounds.bottom();
            let wanted = bounds.top() + bounds.size.height * 0.3;
            (!is_seen).then(|| f64::from((there.start - wanted) / line_height))
        });
        if let Some(lines) = away {
            scroll_by(&editor, lines, window, cx);
        }
        self.changed(cx);
    }

    /// Enter with the place shown: the page stays there.
    fn stay(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let lasts = lasting(COME, cx);
        if let Some(question) = &mut self.question
            && let Some(visit) = &mut question.visit
        {
            visit.stays = true;
            question.dim.go(0., now, lasts, now);
        }
        self.changed(cx);
    }

    fn come_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let now = cx.background_executor().now();
        let lasts = lasting(GO, cx);
        let (Some(editor), Some(question)) = (self.editor.upgrade(), &mut self.question) else {
            return false;
        };
        let Some(visit) = question.visit.take() else {
            return false;
        };
        question.dim.go(0., now, lasts, now);
        editor.update(cx, |editor, cx| {
            editor.set_scroll_position(visit.back, window, cx);
        });
        self.changed(cx);
        true
    }

    pub(crate) fn key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "space" => self.let_go(window, cx),
            "enter" => self.let_go_of_enter(),
            _ => {}
        }
    }

    fn let_go_of_enter(&mut self) {
        if let Some(question) = &mut self.question {
            question.is_enter_down = false;
        }
    }

    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(question) = &mut self.question else {
            return;
        };
        if question.is_aside() {
            if let Some(editor) = self.editor.upgrade() {
                let_go_of_row(&editor, window, cx);
            }
            self.come_back_from_row(Hold::Free, cx);
            return;
        }
        question.hold = Hold::Free;
        if question.visit.as_ref().is_some_and(|visit| !visit.stays) {
            self.come_back(window, cx);
        }
    }

    // --- The end ---

    /// Escape: back from the row or the place, or else the question goes.
    pub(crate) fn put_away(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(question) = &self.question else {
            return false;
        };
        if question.is_aside() {
            if let Some(editor) = self.editor.upgrade() {
                dismiss_page_layer(&editor, LayerOwner::Study, window, cx);
            }
            self.come_back_from_row(Hold::Spent, cx);
            return true;
        }
        if !self.come_back(window, cx) {
            self.go_home(window, cx);
        }
        true
    }

    /// Closes the question and gives the note its keys.
    pub(crate) fn go_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lifted = self.question.as_ref().and_then(|question| question.lifted);
        self.go_home_from(lifted, window, cx);
    }

    fn go_home_from(
        &mut self,
        lifted: Option<[Point<f64>; 2]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        self.close(cx);
        if self.focus.is_focused(window) {
            window.focus(&editor.focus_handle(cx), cx);
        }
        if let Some([back, there]) = lifted {
            editor.update(cx, |editor, cx| {
                // Unless the reader went on since.
                if editor.scroll_position(cx) == there {
                    editor.set_scroll_position(back, window, cx);
                    if let Some((_, last)) = &mut self.last {
                        *last = back;
                    }
                }
            });
        }
    }

    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.watching.clear();
        self.asking = None;
        let Some(mut question) = self.question.take() else {
            return;
        };
        let lasts = lasting(GO, cx);
        question.show.go(0., now, lasts, now);
        question.dim.go(0., now, lasts, now);
        question.thread = None;
        question.agent = None;
        if !lasts.is_zero() {
            let gone = cx.spawn(async move |note, cx| {
                cx.background_executor().timer(lasts).await;
                note.update(cx, |note, cx| {
                    note.going = None;
                    note.changed(cx);
                })
                .ok();
            });
            self.going = Some((question, gone));
        }
        self.changed(cx);
    }

    /// The window drops the pictures once no frame shows them.
    fn throw_away(&mut self, cx: &mut App) {
        let names = self.painted.drain().collect::<Vec<_>>();
        let Some(window) = self.window.filter(|_| !names.is_empty()) else {
            return;
        };
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, _| window.drop_svgs(&names))
                // The window was closed.
                .ok();
        });
    }

    // --- What is on the page ---

    fn find_kept(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let now = cx.background_executor().now();
        let come = lasting(COME, cx);
        let mut before = std::mem::take(&mut self.kept);
        if self.is_reading {
            let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
            let is_first = before.is_empty() && self.steps.is_empty();
            for kept in footnote::kept(&snapshot.text()) {
                // Its row counts. What it says is at the end of the note, like every footnote.
                if self.edge.is_some_and(|from| kept.at >= from) {
                    continue;
                }
                let known = before.iter().position(|line| {
                    line.kept.name == kept.name
                        && line.kept.tex == kept.tex
                        && line.kept.words == kept.words
                });
                let (text, show, clear) = match known.map(|known| before.swap_remove(known)) {
                    Some(line) => (line.text, line.show, line.clear),
                    None => {
                        let sign = kept.tex.as_ref().map(|tex| format!("${tex}$\u{2002}"));
                        let text = sign.unwrap_or_default() + &kept.words;
                        let mut show = Tween::still(if is_first { 1. } else { 0. }, now);
                        show.go(1., now, come, now);
                        (formula_text(&text), show, Tween::still(1., now))
                    }
                };
                self.kept.push(KeptLine {
                    anchor: anchor(&snapshot, kept.at),
                    thing: thing_in(&editor, &(kept.at..kept.at), cx),
                    kept,
                    text,
                    show,
                    clear,
                });
            }
        }
        self.changed(cx);
    }

    /// Something else is shown than before.
    pub(crate) fn changed(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let is_lit = self.question.as_mut().is_some_and(|question| {
            let shown = question.asked.clone().or_else(|| question.shown());
            question.texts.sign = shown
                .as_ref()
                .map(|sign| formula_text(&format!("${}$", one_line(&sign.tex))));
            // What is only offered is not lit.
            let is_lit = question.is_meant() && !question.is_aside();
            let lit = is_lit.then_some(shown).flatten();
            let places = |sign: &Sign| {
                let line = question.line.as_ref()?;
                let is_there = line.signs.iter().any(|other| other.key == sign.key);
                // One that was typed can stand somewhere else.
                let at = if is_there { line.at } else { sign.range.start };
                Some(question.reading.as_ref()?.places_of(sign, at))
            };
            question.lit = lit.map(|sign| Meant {
                places: places(&sign).unwrap_or_default(),
                key: sign.key,
            });
            question.lit.is_some()
        });
        self.is_open.set(self.question.is_some());
        let shows_question = self.question.is_some() || self.going.is_some();
        let is_wanted = shows_question || !self.kept.is_empty() || self.returning.is_some();
        let layer = (is_wanted && !self.is_hung).then(|| {
            Rc::new(AskedLayer {
                note: cx.weak_entity(),
                is_open: self.is_open.clone(),
            }) as Rc<dyn PageLayer>
        });
        let texts = self
            .question
            .iter()
            .chain(self.going.iter().map(|(question, _)| question))
            .flat_map(|question| {
                let texts = &question.texts;
                [&texts.sign, &texts.answer, &texts.place]
            })
            .flatten()
            .chain(self.kept.iter().map(|line| &line.text))
            .cloned()
            .collect::<Vec<_>>();
        let was_hung = std::mem::replace(&mut self.is_hung, is_wanted);
        editor.update(cx, |editor, cx| {
            if !is_wanted {
                if was_hung {
                    light_formulas(editor, Vec::new(), cx);
                    set_page_layer(editor, LayerOwner::Asked, None, cx);
                }
                return;
            }
            if layer.is_some() {
                set_page_layer(editor, LayerOwner::Asked, layer, cx);
            }
            let texts = texts.iter().map(Rc::as_ref).collect::<Vec<_>>();
            set_layer_formulas(editor, LayerOwner::Asked, &texts, &[], cx);
            cx.notify();
        });
        self.light_text(cx);
        if is_lit {
            self.cut_formulas(&editor, cx);
        } else if !shows_question {
            self.cutting = None;
            self.throw_away(cx);
        }
    }

    /// The formulas in the text with the sign that is meant, as far as they are cut.
    pub(crate) fn lit_in_text(&self, editor: &Entity<Editor>, cx: &App) -> Vec<LitFormula> {
        let Some((reading, meant)) = self.meant() else {
            return Vec::new();
        };
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        rows_in_text(reading, meant)
            .filter_map(|row| {
                let formula = &reading.study.formulas[row.formula];
                let start = anchor(&snapshot, formula.range.start.checked_sub(1)?);
                if is_whole(reading, row, meant) {
                    return Some(LitFormula { start, part: None });
                }
                let place = (formula.range.start, formula.source.clone().into());
                self.cuts.get(&place)?.as_ref()?.light_in_text(meant, start)
            })
            .collect()
    }

    fn light_text(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.upgrade().filter(|_| self.is_hung) else {
            return;
        };
        let lit = self.lit_in_text(&editor, cx);
        let parts = lit.iter().filter_map(|lit| lit.part.as_ref());
        self.painted.extend(parts.flat_map(LitPart::names));
        editor.update(cx, |editor, cx| light_formulas(editor, lit, cx));
    }

    /// The sign that is lit, in the note as it still is.
    fn meant(&self) -> Option<(&Rc<Reading>, &Meant)> {
        let question = self.question.as_ref()?;
        let reading = question.reading.as_ref().filter(|_| !question.is_stale)?;
        Some((reading, question.lit.as_ref()?))
    }

    /// The formulas on lines of their own that are in sight and were not cut yet, also those that
    /// came into sight since the question was asked.
    pub(crate) fn uncut_on_page(
        &self,
        editor: &Entity<Editor>,
        cx: &App,
    ) -> Vec<(usize, FormulaOnPage)> {
        let Some((reading, _)) = self.meant() else {
            return Vec::new();
        };
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        formulas_on_page(editor, cx)
            .into_iter()
            .filter(|drawn| !self.cuts.contains_key(&place_of_cut(drawn, &snapshot)))
            .filter_map(|drawn| {
                let range = drawn.range.start.to_offset(&snapshot).0
                    ..drawn.range.end.to_offset(&snapshot).0;
                Some((reading.formula_in(&range)?, drawn))
            })
            .collect()
    }

    /// Has the formulas cut into their signs, away from the page's thread.
    pub(crate) fn cut_formulas(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        if self.cutting.is_some() {
            // It looks for more once it is done.
            return;
        }
        let Some((reading, meant)) = self.meant() else {
            return;
        };
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let mut wanted = Vec::new();
        for (formula, drawn) in self.uncut_on_page(editor, cx) {
            let signs = reading.signs_of(formula);
            let marks = marks_on_page(&reading.study.formulas[formula], &drawn, &signs);
            wanted.push((place_of_cut(&drawn, &snapshot), MathStyle::Display, marks));
        }
        for row in rows_in_text(reading, meant) {
            let formula = &reading.study.formulas[row.formula];
            let source = SharedString::from(formula.source.clone());
            let place = (formula.range.start, source);
            if is_whole(reading, row, meant) || self.cuts.contains_key(&place) {
                continue;
            }
            let signs = reading.signs_of(row.formula);
            let marks = marks(formula, &place.1, &signs).zip(Some(signs));
            wanted.push((place, MathStyle::Inline, marks));
        }
        if wanted.is_empty() {
            return;
        }
        self.cutting = Some(cx.spawn(async move |note, cx| {
            for (place, style, marks) in wanted {
                let drawn = place.1.clone();
                let cut = cx
                    .background_spawn(async move {
                        let (marks, signs) = marks?;
                        cut(&drawn, style, &marks, signs).map(Arc::new)
                    })
                    .await;
                let is_there = note.update(cx, |note, cx| {
                    note.cuts.insert(place, cut);
                    if style == MathStyle::Display {
                        note.editor.update(cx, |_, cx| cx.notify()).ok();
                    }
                });
                if is_there.is_err() {
                    return;
                }
            }
            note.update(cx, |note, cx| {
                if let Some(done) = note.cutting.take() {
                    done.detach();
                }
                note.light_text(cx);
                if let Some(editor) = note.editor.upgrade() {
                    note.cut_formulas(&editor, cx);
                }
            })
            .ok();
        }));
    }

    // --- The click ---

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.press = None;
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let note = editor.read(cx);
        let at = event.position;
        let is_on_page = note
            .drawn_text()
            .is_some_and(|drawn| drawn.is_hovered(window));
        if event.button != MouseButton::Left
            || event.modifiers.modified()
            || !is_on_page
            // An open look of study, or what it carries under the pointer, has the click.
            || layer_takes_click(note, LayerOwner::Study, at, cx)
        {
            return;
        }
        let was_open = self.question.is_some();
        let asked = self
            .question
            .as_ref()
            .and_then(|question| question.asked.clone());
        self.press = Some(Press {
            at,
            was_open,
            asked,
        });
    }

    /// A click on a sign of the chosen row asks what it is. The first click on a row chooses it,
    /// so the second of a double click asks.
    fn release(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(press) = self.press.take() else {
            return;
        };
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        if !is_a_click(MouseButton::Left, press.at, event) {
            return;
        }
        // A click on the page closes the answer, and may ask anew.
        if press.was_open {
            self.close(cx);
            if self.focus.is_focused(window) {
                window.focus(&editor.focus_handle(cx), cx);
            }
        }
        if self.question.is_some() || self.is_kept_from_view(cx) {
            return;
        }
        if !press.was_open && !was_pressed_when_chosen(editor.read(cx)) {
            return;
        }
        let position = event.position;
        let is_at_formula = formula_near(&editor, position, NEAR, cx).is_some();
        if !is_at_formula && !is_on_dollars(&editor, position, cx) {
            return;
        }
        // The second half of a double click is not a request to close.
        let asked = if event.click_count == 1 {
            press.asked
        } else {
            None
        };
        self.read_note(window, cx, move |note, reading, window, cx| {
            note.clicked(reading, press.at, position, asked, window, cx);
        });
    }

    fn clicked(
        &mut self,
        reading: Rc<Reading>,
        down: Point<Pixels>,
        position: Point<Pixels>,
        asked: Option<Sign>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let scale = window.scale_factor();
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let mut in_text = None;
        let mut drawn = formula_near(&editor, position, 0., cx);
        if drawn.is_none() {
            in_text = self.formula_in_text_at(&reading, &editor, position, cx);
            // The picture of a formula ends where its signs do, and a click may be a little off.
            if in_text.is_none() {
                drawn = formula_near(&editor, position, NEAR, cx);
            }
        }
        let (marks, source, style, picture) = if let Some(drawn) = drawn {
            let range =
                drawn.range.start.to_offset(&snapshot).0..drawn.range.end.to_offset(&snapshot).0;
            let Some(formula) = reading.formula_in(&range) else {
                return;
            };
            let signs = reading.signs_of(formula);
            let marks = marks_on_page(&reading.study.formulas[formula], &drawn, &signs);
            (marks, drawn.source, MathStyle::Display, drawn.picture)
        } else {
            let Some((formula, picture)) = in_text else {
                return;
            };
            let source = SharedString::from(reading.study.formulas[formula].source.clone());
            let signs = reading.signs_of(formula);
            let marks = marks(&reading.study.formulas[formula], &source, &signs);
            (marks.zip(Some(signs)), source, MathStyle::Inline, picture)
        };
        let cutting = cx.background_spawn(async move {
            let (marks, signs) = marks?;
            cut(&source, style, &marks, signs)
        });
        self.asking = Some(cx.spawn_in(window, async move |note, cx| {
            let Some(cut) = cutting.await else {
                return;
            };
            in_window(&note, cx, |note, window, cx| {
                let picture = cut.fit(picture);
                if let Some(sign) = cut.sign_at(position, picture, scale).cloned()
                    && (down == position
                        || cut
                            .sign_at(down, picture, scale)
                            .is_some_and(|first| first.range == sign.range))
                {
                    // Once more on a letter of a derivative or of a named piece means the whole.
                    let is_again = asked.is_some_and(|asked| asked.range == sign.range);
                    let sign = if is_again {
                        let Some(whole) = reading.whole_around(&sign) else {
                            return;
                        };
                        whole
                    } else {
                        sign
                    };
                    note.ask_for(reading, sign, position, window, cx);
                }
            });
        }));
    }

    /// The formula in the text that is drawn at a place, and where it is.
    fn formula_in_text_at(
        &self,
        reading: &Reading,
        editor: &Entity<Editor>,
        position: Point<Pixels>,
        cx: &App,
    ) -> Option<(usize, Bounds<Pixels>)> {
        let lines = lines_in_sight(reading, editor, cx);
        let on_line = lines
            .iter()
            .filter(|(_, bounds)| (bounds.top()..bounds.bottom()).contains(&position.y))
            .flat_map(|(line, _)| &line.signs)
            .filter_map(|sign| reading.formula_in(&sign.range))
            .collect::<HashSet<_>>();
        on_line.into_iter().find_map(|formula| {
            let read = &reading.study.formulas[formula];
            let picture = formula_in_text(editor, &read.range, cx)?;
            (!read.display && picture.contains(&position)).then_some((formula, picture))
        })
    }

    fn ask_for(
        &mut self,
        reading: Rc<Reading>,
        sign: Sign,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        if self.is_kept_from_view(cx) {
            return;
        }
        // The note was edited while its formula was looked at.
        if editor.read(cx).buffer().read(cx).snapshot(cx).text() != reading.text {
            return;
        }
        let line = lines_in_sight(&reading, &editor, cx)
            .into_iter()
            .map(|(line, _)| line)
            .find(|line| line.signs.iter().any(|other| other.range == sign.range));
        self.open(position.y, window, cx);
        self.line_found(reading.clone(), line, window, cx);
        self.answer(&reading, Some(sign), window, cx);
    }
}

/// How long the thread takes to the place that says it and back.
pub(crate) const THREAD: Duration = Duration::from_millis(480);

/// The formula on lines of its own whose picture is at a place, or not further from it than `away`.
fn formula_near(
    editor: &Entity<Editor>,
    position: Point<Pixels>,
    away: f32,
    cx: &App,
) -> Option<FormulaOnPage> {
    let mut formulas = formulas_on_page(editor, cx);
    let near = |away: f32| {
        let mut formulas = formulas.iter();
        formulas.position(|formula| formula.picture.dilate(px(away)).contains(&position))
    };
    let found = near(0.).or_else(|| near(away))?;
    Some(formulas.swap_remove(found))
}

/// Whether the text under the pointer has formulas in it at all. Asked before
/// the note is read for a click.
fn is_on_dollars(editor: &Entity<Editor>, position: Point<Pixels>, cx: &App) -> bool {
    let Some(drawn) = editor.read(cx).drawn_text() else {
        return false;
    };
    let Some(row) = drawn.row_at(position.y) else {
        return false;
    };
    // A callout draws its own lines. The parent sees only the box.
    if drawn.snapshot().is_block_line(row) {
        return markdown_live_preview::thing_at(editor, position, cx)
            .filter(|thing| thing.kind == markdown_live_preview::ThingKind::Text)
            .is_some_and(|thing| {
                drawn
                    .snapshot()
                    .buffer_snapshot()
                    .text_for_range(thing.range)
                    .any(|text| text.contains('$'))
            });
    }
    if !drawn
        .row_bounds(row)
        .is_some_and(|bounds| bounds.contains(&position))
    {
        return false;
    }
    let snapshot = drawn.snapshot();
    let place = snapshot
        .display_point_to_point(editor::DisplayPoint::new(row, 0), text::Bias::Left)
        .row;
    let buffer = snapshot.buffer_snapshot();
    let start = text::Point::new(place, 0);
    let end = text::Point::new(place, buffer.line_len(multi_buffer::MultiBufferRow(place)));
    buffer
        .text_for_range(start..end)
        .any(|text| text.contains('$'))
}

/// Goes on with a note after a wait, in the window the wait began in. The note
/// itself is drawn by nobody, so it belongs to no window before the first question.
pub(crate) fn in_window<R>(
    note: &WeakEntity<NoteAsked>,
    cx: &mut AsyncWindowContext,
    then: impl FnOnce(&mut NoteAsked, &mut Window, &mut Context<NoteAsked>) -> R,
) -> Option<R> {
    // Without the window or the note there is nothing left to show.
    cx.update(|window, cx| note.update(cx, |note, cx| then(note, window, cx)).ok())
        .ok()
        .flatten()
}

fn scroll_by(editor: &Entity<Editor>, lines: f64, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let mut position = editor.scroll_position(cx);
        let map = editor.display_snapshot(cx);
        let y = (map.visual_y_for_row(position.y) + lines).max(0.);
        position.y = map.row_for_visual_y(y);
        editor.set_scroll_position(position, window, cx);
    });
}

/// How many lines of the page are above the window.
fn scrolled_down(editor: &Entity<Editor>, cx: &mut App) -> f64 {
    editor.update(cx, |editor, cx| {
        let row = editor.scroll_position(cx).y;
        editor.display_snapshot(cx).visual_y_for_row(row)
    })
}

pub(crate) fn path_of(editor: &Editor, cx: &App) -> Option<PathBuf> {
    let buffer = editor.buffer().read(cx).as_singleton()?;
    Some(buffer.read(cx).file()?.as_local()?.abs_path(cx))
}

impl Question {
    fn before_typing(&mut self) {
        self.undo.push(self.typed.clone());
        self.redo.clear();
    }

    fn clear_field(&mut self) {
        if !self.typed.is_empty() {
            self.before_typing();
        }
        self.start_again(String::new());
    }

    /// Another sign at the same line.
    fn start_again(&mut self, typed: String) {
        self.typed = typed;
        self.is_about_row = false;
        self.turned = None;
        self.asked = None;
        self.stage = Stage::Asking;
        self.staying = None;
        self.came_by_itself = false;
        self.offered_claude = false;
        self.notice = None;
        self.said_at = None;
        self.thread = None;
        self.texts = Texts::default();
        self.hold = Hold::Free;
        self.agent = None;
    }

    /// The words under the answer.
    pub(crate) fn set_line(&mut self, line: &str) {
        self.texts.place = Some(formula_text(line));
        self.texts.hint = line.contains("Enter ").then(|| line.to_string());
    }

    /// The sign that was asked, or what was typed.
    pub(crate) fn tex(&self) -> String {
        match &self.asked {
            Some(sign) => one_line(&sign.tex),
            None => self.typed.trim().to_string(),
        }
    }

    /// Where it was asked. In a long paragraph that is where the sign stands.
    pub(crate) fn at(&self) -> Option<usize> {
        let own = self.asked.as_ref().map(|asked| asked.range.start);
        let Some(line) = &self.line else {
            return own;
        };
        let is_on_line = |at: &usize| line.signs.iter().any(|sign| sign.range.start == *at);
        own.filter(is_on_line).or(Some(line.at))
    }

    fn is_covered(&self, at: usize, covered: &[Range<usize>]) -> bool {
        covered.iter().any(|range| {
            range.contains(&at)
                || self.asked.as_ref().is_some_and(|sign| {
                    range.start < sign.range.end && range.end > sign.range.start
                })
        })
    }

    pub(crate) fn question_for_agent(
        &self,
        covered: &[Range<usize>],
        folded: &[Range<usize>],
    ) -> Option<AgentQuestion> {
        let reading = self.reading.as_ref()?;
        let at = self.at()?;
        if self.is_covered(at, covered) {
            return None;
        }
        Some(sent::question(
            reading,
            (!self.is_about_row).then(|| self.tex()),
            at,
            covered,
            folded,
        ))
    }

    /// The sign, and the row that its answer is kept for: the one it was asked at, or else its own.
    /// An answer about the row has no sign, and tells which one it is of several that read the same.
    pub(crate) fn kept_for(&self) -> Option<(Option<String>, String, Option<[usize; 2]>)> {
        let reading = self.reading.as_ref()?;
        let at = self.at()?;
        let row = reading
            .row_at(at)
            .or_else(|| reading.row_with(self.asked.as_ref()?, at))?;
        let text = one_line(&reading.text[row.range.clone()]);
        Some(if self.is_about_row {
            (None, text, reading.which_of(row))
        } else {
            (Some(self.tex()), text, reading.which_for_signs(row))
        })
    }

    /// Whether what stands there was there long enough for an Enter to mean it. If not, the next one
    /// has to wait as long again.
    fn has_stood(&mut self, now: Instant) -> bool {
        let has_stood = now.saturating_duration_since(self.stands_since) >= BEFORE_YES;
        if !has_stood {
            self.stands_since = now;
        }
        has_stood
    }

    /// The sign that Enter would ask for.
    fn shown(&self) -> Option<Sign> {
        let reading = self.reading.as_ref().filter(|_| !self.is_about_row)?;
        if let Some(turned) = self.turned {
            return self.signs.get(turned).cloned();
        }
        if self.typed.trim().is_empty() {
            return self.signs.first().cloned();
        }
        let here = self.signs.iter().collect::<Vec<_>>();
        reading.find_typed(&self.typed, &here)
    }

    /// Whether study shows the row instead.
    pub fn is_aside(&self) -> bool {
        matches!(self.hold, Hold::Row)
    }

    /// Whether study has the page, or what it showed is still going.
    pub fn makes_room(&self, now: Instant) -> bool {
        self.is_aside() || self.back_at.is_some_and(|back| now < back)
    }

    /// Whether the reader is writing what to ask about.
    pub(crate) fn is_typed(&self) -> bool {
        self.stage == Stage::Asking && !self.typed.is_empty()
    }

    /// Whether the reader chose the sign, or it is only offered.
    pub fn is_meant(&self) -> bool {
        self.stage != Stage::Asking || self.turned.is_some() || !self.typed.trim().is_empty()
    }

    /// What the footnote of the answer goes to: the formula on this line with the
    /// sign, or its first one, or the line itself.
    fn spot(&self) -> Option<Spot> {
        let (reading, line) = (self.reading.as_ref()?, self.line.as_ref()?);
        let asked = self.asked.as_ref()?;
        let sign = line
            .signs
            .iter()
            .find(|sign| sign.range == asked.range)
            .or_else(|| line.signs.iter().find(|sign| sign.key == asked.key))
            .or_else(|| line.signs.first());
        let formula = match sign {
            Some(sign) => &reading.study.formulas[reading.formula_in(&sign.range)?],
            // A row of numbers is still no line of words.
            None => match reading.formula_in(&(line.at..line.at)) {
                Some(formula) => &reading.study.formulas[formula],
                None => return Some(Spot::Line(line.at)),
            },
        };
        let dollars = if formula.display { 2 } else { 1 };
        let range = formula.range.start.checked_sub(dollars)?..formula.range.end + dollars;
        Some(if formula.display {
            Spot::Display(range)
        } else {
            Spot::InLine(range)
        })
    }
}

impl EntityInputHandler for NoteAsked {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let typed = &self.question.as_ref()?.typed;
        let end = typed.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.type_text(text, cx);
    }

    /// A dead key or an input method that is not done yet. Its text comes when it is.
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct AskedLayer {
    note: WeakEntity<NoteAsked>,
    is_open: Rc<Cell<bool>>,
}

impl PageLayer for AskedLayer {
    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        self.note
            .update(cx, |note, cx| note.draw(page, editor, window, cx))
            .unwrap_or_default()
    }

    /// The question is about that row until it closes.
    fn row_line(&self, _: &App) -> RowLine {
        if self.is_open.get() {
            RowLine::Held
        } else {
            RowLine::Free
        }
    }

    fn put_aside(&self, window: &mut Window, cx: &mut App) {
        self.note
            .update(cx, |note, cx| {
                note.put_off(window, cx);
                if note.going.take().is_some() {
                    note.changed(cx);
                }
            })
            .ok();
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        self.note
            .update(cx, |note, cx| note.put_away(window, cx))
            .log_err()
            .unwrap_or(false)
    }
}
