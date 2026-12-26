//! An exam on a note: what of the note shows, what the keys do, and when it ends.
//!
//! The page itself shows the question, so that its formulas, tables and figures look as they
//! always do, and everything else of the note is off the page until the exam is over.

use std::{
    any::TypeId,
    cell::Cell,
    collections::BTreeSet,
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use db::uuid::Uuid;
use editor::{
    Addon, Bias, DisplayPoint, Editor, SelectionEffects, TextOverlayContext,
    display_map::DisplayRow,
};
use gpui::{
    Animation, AnimationExt as _, AnyElement, AnyWindowHandle, App, Context, DispatchPhase, Entity,
    Focusable as _, KeyContext, KeyDownEvent, KeyUpEvent, Keystroke, Pixels, SharedString,
    Subscription, Task, WeakEntity, Window, actions, ease_out_quint, point, px,
};
use markdown_live_preview::{
    FootHeight, LayerElements, LayerOwner, LineMark, NoteCovers, PageLayer, TextColumn,
    covered_from, drawn_end, foot_below_line, hide_on_page, hint_words, is_live_preview_enabled,
    lay_sheet_again, line_cut_at, note_editors, note_path,
    reading::{ToggleReadingMode, follow_window, is_page_on_its_way, is_reading, read},
    set_page_layer, show_and_cover_below, text_column,
};
use multi_buffer::{Anchor, MultiBufferOffset, MultiBufferSnapshot, ToPoint as _};
use text::Selection;
use ui::prelude::*;
use util::ResultExt as _;

use crate::{
    paint::{
        self, BESIDE_TEXT, Thread, WORDS_BESIDE_TEXT, background, line_of_keys, window_y_below,
    },
    questions::{self, ExamQuestion, all_but},
    storage::{Differed, ExamUnderWay, ExamsDb},
    time::{left_in_words, next_day, now, seconds},
};

actions!(
    clock,
    [
        /// Goes on to the next question of the exam, or to the next answer. Held down, it says how much time is left.
        GoOn,
        /// Goes to the next question of the exam.
        NextQuestion,
        /// Goes back to the question before.
        PreviousQuestion,
        /// Lays the sheet back over an answer of the exam that was not yours, to be asked again on the next day, or lifts it.
        MineWasDifferent
    ]
);

pub(crate) const PAPER: &str = "suzuri-exam-paper";
pub(crate) const LINE: &str = "suzuri-exam-line";
/// The sign that what is asked goes on below the page.
pub(crate) const MORE: &str = "suzuri-exam-more";

/// The sign that the statement stands above the page.
pub(crate) const ABOVE: &str = "suzuri-exam-above";

/// Where a line stands at the foot during an exam.
pub(crate) const SLOT: &str = "suzuri-exam-slot";
pub(crate) const FOOT: &str = "suzuri-exam-foot";
/// The words that the note does not say which part answers the question.
pub(crate) const WHOLE: &str = "suzuri-exam-whole";
/// The keys of an exam are bound in this context.
const KEY_CONTEXT: &str = "markdown_exam";

/// Pressed for longer than this, Space is held.
pub(crate) const HOLD: Duration = Duration::from_millis(220);
/// Whoever typed a letter less than this ago is still typing.
const TYPING: Duration = Duration::from_millis(1200);
/// The flame moves by about a pixel at a time.
const STEPS_OF_THREAD: u32 = 600;
const SHORTEST_STEP: Duration = Duration::from_secs(3);
const LONGEST_STEP: Duration = Duration::from_secs(30);
/// Over the last minute the flame sinks into the end of its thread.
const FLAME_SINKS: f32 = 60.;
/// For so long after its end an exam is there also when midnight has passed.
const SECONDS_IT_STAYS: i64 = 4 * 60 * 60;
const LINE_STAYS: Duration = Duration::from_secs(5);
const AROUND_PAPER: Pixels = px(10.);
const FRAMES_TO_SETTLE: usize = 4;
/// The line that says where the statement is comes after the first of them, and takes room.
const FRAMES_TO_BRING_QUESTION: usize = 6;
/// What the thread and a line of words take there, one above the other.
const ROOM_AT_FOOT: Pixels = px(140.);

#[derive(Clone, Copy, Debug)]
pub(crate) struct Timing {
    /// By the time of day, so that the sleep of the computer counts.
    pub started_at: SystemTime,
    pub length: Duration,
}

impl Timing {
    /// By the clock alone, which can have been put back.
    fn gone(&self, cx: &App) -> Duration {
        now(cx).duration_since(self.started_at).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Running,
    /// The thread has burned down, and the last question still shows.
    Over,
    Answers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    /// Escape was pressed, which could have been a slip.
    AsksToEnd,
    /// A key was pressed that would have led out of the exam and its answers.
    EndsWithEscape,
    WasLast,
    HowToMark,
    ComesTomorrow,
    NoAnswer,
    /// Something was typed, and there is no place for it.
    OnPaper,
}

/// How far an exam has come.
#[derive(Default)]
struct Reached {
    resuming: Option<ExamUnderWay>,
    current: usize,
    stage: Stage,
    compared: BTreeSet<usize>,
    differed: BTreeSet<usize>,
    is_held_back: bool,
}

/// Space, from when it goes down until it comes up.
enum Press {
    Down {
        /// While there is a time to show.
        _hold: Option<Task<()>>,
    },
    ShowsTime,
    /// What it was held for is over.
    Spent,
}

struct Exam {
    id: Option<Uuid>,
    /// Whether it has ended, for the other columns that show its cover.
    has_ended: Rc<Cell<bool>>,
    /// The path under which it is kept.
    kept_at: Option<String>,
    questions: Vec<ExamQuestion>,
    /// What each of them asks of its own, as the text had it when they were found.
    asked: Vec<String>,
    /// Text from elsewhere came in in which the questions cannot be told apart. All of the note
    /// stays covered until a text comes in that says them again.
    is_lost: bool,
    current: usize,
    timing: Timing,
    /// The most time that was seen to have gone, and when that was.
    seen: (Duration, Instant),
    stage: Stage,
    line: Option<Line>,
    /// The questions whose answers have been on the page.
    compared: BTreeSet<usize>,
    /// Those of them whose answer was not the reader's.
    differed: BTreeSet<usize>,
    /// After the exam: the question that showed is gone from the text, and the answer of the one
    /// that stands there now stays off the page until the reader asks for it.
    is_held_back: bool,
    /// The answer on the page was just covered or uncovered, which is seen to happen.
    paper_moves: bool,
    /// What the foot of the last drawn page offers before the next question.
    more_below: Cell<bool>,
    press: Option<Press>,
    /// When a letter was typed last.
    typed_at: Option<Instant>,
    /// Whether the note shows it. The window can turn to writing in the meantime.
    is_on_page: bool,
    place_before: Place,
    /// Where the note is, which can have another column in another window.
    window: AnyWindowHandle,
    _clock: Option<Task<()>>,
    /// Keeps the computer from falling asleep.
    _awake: Option<Task<()>>,
}

impl Exam {
    /// Never less than was seen before, whatever becomes of the clock.
    fn gone(&self, cx: &App) -> Duration {
        let (seen, at) = self.seen;
        let since = cx.background_executor().now().saturating_duration_since(at);
        self.timing.gone(cx).max(seen + since)
    }

    fn left(&self, cx: &App) -> Duration {
        self.timing.length.saturating_sub(self.gone(cx))
    }

    fn question(&self) -> Option<&ExamQuestion> {
        self.questions.get(self.current)
    }

    fn next_closes(&self) -> bool {
        self.shows_answer()
            && self.current + 1 >= self.questions.len()
            && !(self.is_held_back && self.question().is_some_and(|it| !it.answer.is_empty()))
    }

    fn shows_answer(&self) -> bool {
        self.stage == Stage::Answers
    }

    fn has_answer_on_page(&self) -> bool {
        self.shows_answer() && !self.is_held_back && !self.is_lost
    }

    /// What this question asks of its own, when what is given above that was on the page for the
    /// question before as well.
    fn own_part(&self) -> Option<Range<usize>> {
        let question = self.question()?;
        let before = self.questions.get(self.current.checked_sub(1)?)?;
        let part = question
            .shown
            .iter()
            .find(|part| part.end > question.named_at)?;
        let start = part.start.max(question.named_at);
        (before.starts_at() == question.starts_at() && start > question.starts_at())
            .then(|| start..question.asked_until())
    }

    /// Takes the questions as the note has them after text from elsewhere. Which one is asked,
    /// and which differed, goes by what they ask and not by where they stand.
    fn follow_text(&mut self, asked: &[String], questions: &[ExamQuestion], asks: &[String]) {
        // Of questions that ask the same, none can be told apart once their number changes.
        let found = |index: usize| {
            let words = asked.get(index)?;
            let before = (0..asked.len())
                .filter(|other| asked.get(*other) == Some(words))
                .collect::<Vec<_>>();
            let after = (0..asks.len())
                .filter(|other| asks.get(*other) == Some(words))
                .collect::<Vec<_>>();
            let which = before.iter().position(|other| *other == index)?;
            (before.len() == after.len())
                .then(|| after.get(which).copied())
                .flatten()
        };
        let last = questions.len().saturating_sub(1);
        match found(self.current) {
            Some(current) => self.current = current,
            None => {
                // Where it stood, by the nearest question that is still there.
                let nearest = (1..asked.len()).find_map(|away| {
                    let before = self.current.checked_sub(away).and_then(found);
                    before
                        .map(|index| index + 1)
                        .or_else(|| found(self.current + away).map(|index| index.saturating_sub(1)))
                });
                self.current = nearest.unwrap_or(self.current).min(last);
                self.is_held_back = self.shows_answer();
                self.line = None;
                self.paper_moves = false;
            }
        }
        for questions in [&mut self.compared, &mut self.differed] {
            *questions = questions.iter().filter_map(|index| found(*index)).collect();
        }
    }
}

/// What each of the questions asks by itself, to find it again in another text: without its
/// number, and without what is given above it, as before the list that it is in.
fn words_asked(text: &str, questions: &[ExamQuestion]) -> Vec<String> {
    let words = |question: &ExamQuestion| {
        let named_at = question.named_at;
        let own = question
            .shown
            .iter()
            .find(|range| range.contains(&named_at))
            .and_then(|range| text.get(named_at..range.end));
        match own {
            Some(own) => without_number(own, question),
            None => shown_text(text, question),
        }
    };
    questions.iter().map(words).collect()
}

fn shown_text(text: &str, question: &ExamQuestion) -> String {
    let shown = question.shown.iter();
    shown
        .filter_map(|range| text.get(range.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Without the marks of its first line, and the number or the letter that names it there.
fn without_number(own: &str, question: &ExamQuestion) -> String {
    let (first, rest) = own.split_once('\n').unwrap_or((own, ""));
    let mut words = first
        .trim_start_matches(['#', '>', '-', '+', ' ', '\t'])
        .split_whitespace()
        .collect::<Vec<_>>();
    let name = question.part.as_deref().unwrap_or(&question.number);
    let names_it = |word: &&str| {
        word.trim_matches(|sign: char| !sign.is_alphanumeric())
            .eq_ignore_ascii_case(name)
    };
    // The mark of a list item, whatever it counts: two items can have one number.
    let is_mark = |word: &&str| {
        word.strip_suffix(['.', ')']).is_some_and(|mark| {
            !mark.is_empty() && (mark.len() == 1 || mark.chars().all(|sign| sign.is_ascii_digit()))
        })
    };
    // Or the name, as in "**b)**" or "Question 2".
    if words.first().is_some_and(is_mark) {
        words.remove(0);
    } else if let Some(at) = words.iter().take(2).position(names_it) {
        words.remove(at);
    }
    format!("{}\n{rest}", words.join(" ")).trim().to_string()
}

/// Whether one of these questions would show what several asked before, as when a list is no
/// longer read as one and all of it is taken for one question.
fn shows_several(asked: &[String], text: &str, questions: &[ExamQuestion]) -> bool {
    questions.iter().any(|question| {
        let shown = shown_text(text, question);
        let found = asked
            .iter()
            .filter(|words| !words.is_empty() && shown.contains(words.as_str()))
            .collect::<Vec<_>>();
        // Words that are a part of others say nothing of their own.
        let mut apart = found
            .iter()
            .filter(|words| {
                !found
                    .iter()
                    .any(|other| other != *words && other.contains(words.as_str()))
            })
            .collect::<Vec<_>>();
        apart.sort_unstable();
        apart.dedup();
        apart.len() > 1
    })
}

/// Where the reader was in the note.
struct Place {
    selections: Arc<[Selection<Anchor>]>,
    /// The first line on the screen, and where in the window it was. `None` at the top.
    first_line: Option<(Anchor, Pixels)>,
}

impl Place {
    fn take(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) -> Self {
        let map = editor.display_snapshot(cx);
        let top = editor.scroll_position(cx).y;
        let row = DisplayRow(top.ceil() as u32).min(map.max_point().row());
        let first_line = (top > 0.)
            .then(|| map.display_point_to_anchor(DisplayPoint::new(row, 0), Bias::Left))
            .and_then(|line| {
                let y = editor.window_y_of_text(line, &map, window, cx)?.start;
                Some((line, y))
            });
        Self {
            selections: editor.selections.disjoint_anchors_arc(),
            first_line,
        }
    }

    fn restore(self, editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_anchors(self.selections.to_vec())
        });
        match self.first_line {
            Some((line, y)) => editor.scroll_text_to_window_y(line, y, cx),
            None => {
                editor.set_scroll_position(point(0., 0.), window, cx);
            }
        }
    }
}

/// The exam of this note, which another view of it has. It covers this one too.
struct Following {
    // Keep the live exam until its view has handed it over.
    owner: Entity<Editor>,
    has_ended: Rc<Cell<bool>>,
    _subscriptions: Vec<Subscription>,
}

/// What a note knows of exams.
#[derive(Default)]
pub(crate) struct Exams {
    pub(crate) asking_for_length: bool,
    exam: Option<Exam>,
    following: Option<Following>,
    /// Said at the foot of a note without an exam.
    said: Option<Said>,
    /// Each editor looks up once what is kept about its note.
    looked_up: bool,
    /// How high the foot was drawn last.
    foot_height: FootHeight,
}

enum Said {
    NoQuestions {
        _leaves: Task<()>,
    },
    /// The note has opened at a question that differed.
    ComesBack(SharedString),
}

impl Addon for Exams {
    fn extend_key_context(&self, context: &mut KeyContext, _: &App) {
        if self.exam.as_ref().is_some_and(|exam| exam.is_on_page) {
            context.add(KEY_CONTEXT);
        }
    }

    fn to_any(&self) -> &dyn std::any::Any {
        self
    }

    fn to_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

fn exam(editor: &Editor) -> Option<&Exam> {
    editor.addon::<Exams>()?.exam.as_ref()
}

fn exam_mut(editor: &mut Editor) -> Option<&mut Exam> {
    editor.addon_mut::<Exams>()?.exam.as_mut()
}

pub fn is_under_way(editor: &Editor) -> bool {
    exam(editor).is_some()
        || editor
            .addon::<Exams>()
            .and_then(|exams| exams.following.as_ref())
            .is_some_and(|following| !following.has_ended.get())
}

/// The path of a note on this computer, under which things about it are kept.
fn path(editor: &Editor, cx: &App) -> Option<String> {
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let file = buffer.read(cx).file()?.as_local()?;
    // A lossy copy of a path that is not UTF-8 would name another file.
    Some(file.abs_path(cx).to_str()?.to_string())
}

// --- The course of an exam ---

/// Set when an exam begins, moves to another view or ends, also when it covers nothing.
pub(super) struct ExamChanged;

impl gpui::Global for ExamChanged {}

pub(crate) fn begin(
    editor: &mut Editor,
    questions: Vec<ExamQuestion>,
    timing: Timing,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    // Two windows can ask for the length at the same time. A note has one exam.
    if is_under_way(editor) {
        return;
    }
    if let Some(owner) = owner_beside(editor, cx) {
        follow_exam(editor, owner, window, cx);
        return;
    }
    take_up(editor, questions, timing, Reached::default(), window, cx);
}

fn take_up(
    editor: &mut Editor,
    questions: Vec<ExamQuestion>,
    timing: Timing,
    reached: Reached,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let place_before = Place::take(editor, window, cx);
    let asked = words_asked(&editor.text(cx), &questions);
    let kept_at = path(editor, cx);
    let seen = (timing.gone(cx), cx.background_executor().now());
    let id = match &reached.resuming {
        Some(saved) => saved.id,
        None => Some(Uuid::now_v7()),
    };
    let current = reached.current.min(questions.len().saturating_sub(1));
    let awake = (reached.stage == Stage::Running).then(|| {
        let awake = cx.prevent_idle_sleep("A practice exam is under way");
        cx.spawn(async move |_, _| {
            if let Some(_guard) = awake.await.log_err() {
                std::future::pending::<()>().await;
            }
        })
    });
    let Some(exams) = editor.addon_mut::<Exams>() else {
        return;
    };
    exams.said = None;
    exams.following = None;
    exams.exam = Some(Exam {
        id,
        has_ended: Rc::default(),
        kept_at,
        questions,
        asked,
        is_lost: false,
        current,
        timing,
        seen,
        stage: reached.stage,
        line: None,
        compared: reached.compared,
        differed: reached.differed,
        is_held_back: reached.is_held_back,
        more_below: Cell::new(false),
        paper_moves: false,
        press: None,
        typed_at: None,
        is_on_page: true,
        place_before,
        window: window.window_handle(),
        _clock: None,
        _awake: awake,
    });
    start_clock(editor, timing, window, cx);
    say_about_answer(editor);
    note_compared(editor, cx);
    save_exam(editor, reached.resuming.is_none(), cx);
    show(editor, true, window, cx);
    cx.set_global(ExamChanged);
}

fn start_clock(editor: &mut Editor, timing: Timing, window: &Window, cx: &mut Context<Editor>) {
    if tick(editor, cx) {
        let clock = run_clock(timing, window, cx);
        if let Some(exam) = exam_mut(editor) {
            exam._clock = Some(clock);
        }
    }
}

/// Draws the thread anew from time to time, and ends the exam when it has burned down.
fn run_clock(timing: Timing, window: &Window, cx: &mut Context<Editor>) -> Task<()> {
    let step = (timing.length / STEPS_OF_THREAD).clamp(SHORTEST_STEP, LONGEST_STEP);
    cx.spawn_in(window, async move |editor, cx| {
        loop {
            let left = editor.read_with(cx, |editor, cx| Some(exam(editor)?.left(cx)));
            let Ok(Some(left)) = left else { return };
            cx.background_executor()
                .timer(left.clamp(Duration::from_millis(1), step))
                .await;
            if !editor.update(cx, tick).unwrap_or(false) {
                return;
            }
        }
    })
}

/// Returns whether there is time left.
fn tick(editor: &mut Editor, cx: &mut Context<Editor>) -> bool {
    let gone_now = exam(editor).map(|exam| (exam.gone(cx), exam.timing.gone(cx)));
    let now = cx.background_executor().now();
    let running = exam_mut(editor).filter(|exam| exam.stage == Stage::Running);
    let Some((exam, (gone, by_clock))) = running.zip(gone_now) else {
        return false;
    };
    exam.seen = (gone, now);
    let is_over = gone >= exam.timing.length;
    if is_over {
        exam.stage = Stage::Over;
        exam.line = None;
        exam._awake = None;
    }
    if is_over || gone > by_clock + SHORTEST_STEP {
        // For a restart, which has nothing but the clock.
        keep_under_way(editor, cx);
    }
    cx.notify();
    !is_over
}

/// Puts the question on the page, with its answer after the exam, and nothing else of the note.
fn show(editor: &mut Editor, from_its_top: bool, window: &mut Window, cx: &mut Context<Editor>) {
    let text = editor.text(cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(exam) = exam(editor).filter(|exam| exam.is_on_page) else {
        return;
    };
    let Some(question) = exam.question() else {
        return;
    };
    if exam.is_lost {
        // Where the questions were says nothing of this text.
        cover_all(editor, window, cx);
        hang_layer(editor, cx);
        return;
    }
    let mut shown = question.shown.clone();
    let shows_answer = exam.has_answer_on_page();
    if shows_answer {
        shown.extend(question.answer.iter().cloned());
    }
    let start = snapshot.anchor_after(MultiBufferOffset(question.starts_at()));
    let hidden = all_but(&text, &shown)
        .into_iter()
        .map(|range| {
            snapshot.anchor_before(MultiBufferOffset(range.start))
                ..snapshot.anchor_after(MultiBufferOffset(range.end))
        })
        .collect();
    hide_on_page(editor, hidden, window, cx);
    hang_layer(editor, cx);
    if from_its_top {
        editor.leave_opened_place();
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_anchor_ranges([start..start])
        });
        editor.set_scroll_position(point(0., 0.), window, cx);
        if shows_answer {
            bring_answer_over_frames(FRAMES_TO_SETTLE, window, cx);
        } else {
            bring_question_over_frames(FRAMES_TO_BRING_QUESTION, cx.weak_entity(), window);
        }
    }
}

fn bring_question_over_frames(frames: usize, editor: WeakEntity<Editor>, window: &Window) {
    window.on_next_frame(move |window, cx| {
        let Some(note) = editor.upgrade() else {
            return;
        };
        // Page Up leads away from there.
        if frames > 0 && !is_page_on_its_way(note.read(cx)) {
            bring_question(&note, window, cx);
            bring_question_over_frames(frames - 1, editor, window);
        }
    });
}

/// Moves the page up when a question does not fit on it below its statement, which has been read
/// for the question before. The end of the statement stays above it, from a whole line on.
fn bring_question(note: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let Some(part) = exam(note.read(cx))
        .filter(|exam| exam.is_on_page && !exam.is_lost && !exam.has_answer_on_page())
        .and_then(Exam::own_part)
    else {
        return;
    };
    let Some(bounds) = note.read(cx).last_bounds().copied() else {
        return;
    };
    let is_moved = note.update(cx, |editor, cx| editor.scroll_position(cx).y > 0.);
    let cut = line_cut_at(note, bounds.top() + px(1.), cx).filter(|_| is_moved);
    note.update(cx, |editor, cx| {
        let map = editor.display_snapshot(cx);
        let snapshot = map.buffer_snapshot();
        let start = snapshot.anchor_after(MultiBufferOffset(part.start));
        let end = snapshot.anchor_before(MultiBufferOffset(part.end));
        let top = editor.window_y_of_text(start, &map, window, cx);
        let bottom = window_y_below(editor, end, &map, window, cx);
        let Some((top, bottom)) = top.zip(bottom) else {
            return;
        };
        let foot = editor
            .addon::<Exams>()
            .map_or(px(0.), |exams| exams.foot_height.get());
        let free = bounds.bottom() - foot - bottom;
        // Room for the line that would be cut at the top.
        let line = (top.end - top.start) * 1.2;
        let by = match cut {
            _ if free < px(0.) => free - line,
            Some(cut) if cut <= free => cut,
            _ => return,
        };
        let y = (top.start + by).max(bounds.top());
        if (y - top.start).abs() > px(1.) {
            editor.scroll_text_to_window_y(start, y, cx);
        }
    });
}

/// What stands above the answer has its height only once it is drawn, and some of it is drawn only
/// when the page has moved.
fn bring_answer_over_frames(frames: usize, window: &mut Window, cx: &mut Context<Editor>) {
    if frames > 0 {
        cx.on_next_frame(window, move |editor, window, cx| {
            bring_answer(editor, window, cx);
            bring_answer_over_frames(frames - 1, window, cx);
        });
    }
}

/// Moves the page up when the answer does not fit on it below the question, where it could be
/// missed.
fn bring_answer(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some((start, end)) = exam(editor)
        .filter(|exam| exam.is_on_page && exam.has_answer_on_page())
        .and_then(|exam| {
            let answer = &exam.question()?.answer;
            Some((answer.first()?.start, answer.last()?.end))
        })
    else {
        return;
    };
    let map = editor.display_snapshot(cx);
    let snapshot = map.buffer_snapshot();
    let start = snapshot.anchor_after(MultiBufferOffset(start));
    let end = snapshot.anchor_before(MultiBufferOffset(end));
    let Some(bounds) = editor.last_bounds().copied() else {
        return;
    };
    let top = editor.window_y_of_text(start, &map, window, cx);
    let bottom = window_y_below(editor, end, &map, window, cx);
    let Some((top, bottom)) = top.zip(bottom) else {
        return;
    };
    let foot = editor
        .addon::<Exams>()
        .map_or(px(0.), |exams| exams.foot_height.get());
    let missing = bottom - (bounds.bottom() - foot.max(ROOM_AT_FOOT));
    let highest = bounds.top() + bounds.size.height * 0.3;
    if missing > px(0.) && top.start > highest {
        editor.scroll_text_to_window_y(start, (top.start - missing).max(highest), cx);
    }
}

fn hang_layer(editor: &mut Editor, cx: &mut Context<Editor>) {
    let covered = exam(editor)
        .filter(|exam| exam.has_answer_on_page() && exam.differed.contains(&exam.current))
        .and_then(Exam::question)
        .map(|question| {
            let buffer = editor.buffer().read(cx).snapshot(cx);
            question
                .answer
                .iter()
                .map(|part| {
                    buffer.anchor_before(MultiBufferOffset(part.start))
                        ..buffer.anchor_after(MultiBufferOffset(part.end))
                })
                .collect()
        })
        .unwrap_or_default();
    let layer = Rc::new(ExamLayer(cx.weak_entity(), covered));
    set_page_layer(editor, LayerOwner::Exam, Some(layer), cx);
}

fn go_to(editor: &mut Editor, question: usize, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(exam) = exam_mut(editor) else { return };
    exam.current = question;
    exam.paper_moves = false;
    exam.is_held_back = false;
    say_about_answer(editor);
    note_compared(editor, cx);
    keep_under_way(editor, cx);
    show(editor, true, window, cx);
}

/// Says that a question has no answer, or how to mark one before the first is marked.
fn say_about_answer(editor: &mut Editor) {
    let Some(exam) = exam_mut(editor) else { return };
    let has_answer = exam.question().is_some_and(|it| !it.answer.is_empty());
    let is_first = exam.compared.is_empty();
    exam.line = match exam.stage {
        Stage::Answers if !has_answer => Some(Line::NoAnswer),
        Stage::Answers if is_first => Some(Line::HowToMark),
        _ => None,
    };
}

/// What is kept from another exam about the question on the page is over once its answer shows.
fn note_compared(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(exam) = exam_mut(editor).filter(|exam| exam.has_answer_on_page()) else {
        return;
    };
    let has_answer = exam.question().is_some_and(|it| !it.answer.is_empty());
    if has_answer && exam.compared.insert(exam.current) {
        keep_differed(editor, cx);
    }
}

fn walk(editor: &mut Editor, is_forward: bool, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(exam) = exam_mut(editor).filter(|exam| !exam.is_lost) else {
        return;
    };
    let next = if is_forward {
        (exam.current + 1).min(exam.questions.len().saturating_sub(1))
    } else {
        exam.current.saturating_sub(1)
    };
    if next == exam.current {
        exam.line = None;
        cx.notify();
    } else {
        go_to(editor, next, window, cx);
    }
}

/// A click or Space reads the rest first. The numbered thread and arrows still
/// take the reader straight to another question.
fn read_on(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if exam(editor).is_some_and(|exam| exam.more_below.get() && exam.stage != Stage::Over) {
        window.dispatch_action(Box::new(editor::actions::MovePageDown::default()), cx);
    } else {
        go_on(editor, window, cx);
    }
}

fn go_on(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(exam) = exam_mut(editor).filter(|exam| !exam.is_lost) else {
        return;
    };
    let is_last = exam.current + 1 >= exam.questions.len();
    let has_answer = exam.question().is_some_and(|it| !it.answer.is_empty());
    if exam.is_held_back && has_answer {
        exam.is_held_back = false;
        note_compared(editor, cx);
        keep_under_way(editor, cx);
        show(editor, false, window, cx);
        bring_answer_over_frames(FRAMES_TO_SETTLE, window, cx);
        cx.notify();
        return;
    }
    match exam.stage {
        Stage::Running if is_last && exam.line != Some(Line::WasLast) => {
            exam.line = Some(Line::WasLast);
            cx.notify();
        }
        Stage::Running if is_last => show_answers(editor, window, cx),
        Stage::Over => show_answers(editor, window, cx),
        Stage::Answers if exam.next_closes() => end(editor, window, cx),
        Stage::Running | Stage::Answers => walk(editor, true, window, cx),
    }
}

fn show_answers(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(exam) = exam_mut(editor) else { return };
    exam.stage = Stage::Answers;
    exam._clock = None;
    exam._awake = None;
    go_to(editor, 0, window, cx);
}

fn mark_different(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(exam) = exam_mut(editor).filter(|exam| exam.has_answer_on_page()) else {
        return;
    };
    if exam.question().is_none_or(|it| it.answer.is_empty()) {
        return;
    }
    let is_marked = exam.differed.insert(exam.current);
    if !is_marked {
        exam.differed.remove(&exam.current);
    }
    exam.line = is_marked.then_some(Line::ComesTomorrow);
    exam.paper_moves = true;
    hang_layer(editor, cx);
    keep_differed(editor, cx);
    cx.notify();
}

/// Other views borrow the cover. Only its owner has a clock to stop.
fn end(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(exam) = editor
        .addon_mut::<Exams>()
        .and_then(|exams| exams.exam.take())
    else {
        return;
    };
    exam.has_ended.set(true);
    forget_under_way(editor, exam.id, cx);
    set_page_layer(editor, LayerOwner::Exam, None, cx);
    hide_on_page(editor, Vec::new(), window, cx);
    exam.place_before.restore(editor, window, cx);
    // After the cursor is back, which would otherwise be under the sheet.
    lay_sheet_again(editor, window, cx);
    follow_window(editor, window, cx);
    cx.set_global(ExamChanged);
}

// --- What is kept ---

fn keep_under_way(editor: &Editor, cx: &App) {
    save_exam(editor, false, cx);
}

/// Only a new exam may replace another window's place.
fn save_exam(editor: &Editor, starting: bool, cx: &App) {
    let Some(exam) = exam(editor) else { return };
    let Some((path, database)) = path(editor, cx).zip(ExamsDb::try_global(cx)) else {
        return;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let row = exam
        .question()
        .filter(|_| !exam.is_lost)
        .map(|it| row_named_at(it, &snapshot));
    let answers = match exam.stage {
        Stage::Running => 0,
        Stage::Over => -1,
        Stage::Answers => exam.compared.last().map_or(0, |last| *last as i64) + 1,
    };
    let gone = exam.gone(cx).as_secs() as i64;
    let under_way = ExamUnderWay {
        id: exam.id,
        // As if it had begun by the clock as it is now.
        started_at: seconds(exam.timing.started_at).min(seconds(now(cx)) - gone),
        seconds: exam.timing.length.as_secs() as i64,
        question: exam.current as i64,
        asked: row.and_then(|row| LineMark::at(&snapshot.text(), row)),
        answers,
        shown: exam.shows_answer().then(|| {
            if exam.has_answer_on_page() {
                exam.asked.get(exam.current).cloned().unwrap_or_default()
            } else {
                String::new()
            }
        }),
    };
    db::write_and_log(cx, move || async move {
        database.save_under_way(path, under_way, starting).await
    });
}

/// The note has another name or another folder now, and its exam goes with it.
fn keep_at_new_path(editor: &mut Editor, cx: &mut Context<Editor>) {
    let path = path(editor, cx);
    let Some(exam) = exam_mut(editor).filter(|exam| path.is_some() && exam.kept_at != path) else {
        return;
    };
    let id = exam.id;
    let before = std::mem::replace(&mut exam.kept_at, path.clone());
    let Some(database) = ExamsDb::try_global(cx) else {
        return;
    };
    if let Some((before, path)) = before.zip(path) {
        db::write_and_log(cx, move || async move {
            database.move_exam(before, path, id).await
        });
    }
}

fn forget_under_way(editor: &Editor, id: Option<Uuid>, cx: &App) {
    if let Some((path, database)) = path(editor, cx).zip(ExamsDb::try_global(cx)) {
        db::write_and_log(cx, move || async move { database.end(path, id).await });
    }
}

fn row_named_at(question: &ExamQuestion, snapshot: &MultiBufferSnapshot) -> u32 {
    let named_at = MultiBufferOffset(question.named_at);
    named_at.to_point(snapshot).row
}

fn keep_differed(editor: &Editor, cx: &App) {
    let Some(exam) = exam(editor) else { return };
    let Some((path, database)) = path(editor, cx).zip(ExamsDb::try_global(cx)) else {
        return;
    };
    let text = editor.text(cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let row = |index: &usize| {
        let question = exam.questions.get(*index)?;
        Some(row_named_at(question, &snapshot))
    };
    let compared = exam.compared.iter().filter_map(row).collect();
    let differed = exam.differed.iter().filter_map(row);
    let differed = differed
        .filter_map(|row| LineMark::at(&text, row))
        .collect();
    let due_at = next_day(seconds(now(cx)));
    let exam_id = exam.id;
    db::write_and_log(cx, move || async move {
        database
            .replace_differed(path, text, compared, differed, due_at, exam_id)
            .await
    });
}

/// Once the note is there: goes on with an exam that Suzuri was closed in the middle of, or opens
/// at a question that differed on another day.
pub(crate) fn look_up(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if !is_live_preview_enabled(editor, cx) {
        return;
    }
    let Some(exams) = editor.addon_mut::<Exams>().filter(|it| !it.looked_up) else {
        return;
    };
    exams.looked_up = true;
    if is_under_way(editor) {
        return;
    }
    // A new column asks this before it is in its pane.
    if let Some(owner) = owner_beside(editor, cx) {
        follow_exam(editor, owner, window, cx);
        return;
    }
    let Some(path) = path(editor, cx) else { return };
    let Some(database) = ExamsDb::try_global(cx) else {
        return;
    };
    let kept = cx.background_spawn(async move {
        anyhow::Ok((database.under_way(path.clone())?, database.differed(path)?))
    });
    cx.spawn_in(window, async move |editor, cx| {
        let (under_way, differed) = kept.await?;
        editor.update_in(cx, |editor, window, cx| {
            if is_under_way(editor) {
                return;
            }
            if let Some(under_way) = under_way
                && resume(editor, under_way, &differed, window, cx)
            {
                return;
            }
            ask_again(editor, differed, window, cx);
        })
    })
    .detach_and_log_err(cx);
}

/// The open view that has the exam of this note, in whatever window. The two windows do not hear of
/// a new name at the same moment, so the exam followed until now counts under any name.
fn owner_beside(editor: &Editor, cx: &Context<Editor>) -> Option<Entity<Editor>> {
    let following = editor
        .addon::<Exams>()
        .and_then(|exams| exams.following.as_ref());
    let owners = || {
        note_editors(cx).into_iter().filter(|other| {
            other.entity_id() != cx.entity_id()
                && exam(other.read(cx)).is_some()
                && is_open(other, cx)
        })
    };
    following
        .and_then(|following| {
            owners().find(|other| {
                exam(other.read(cx))
                    .is_some_and(|exam| Rc::ptr_eq(&following.has_ended, &exam.has_ended))
            })
        })
        .or_else(|| owners().find(|other| is_same_note(editor, other.read(cx), cx)))
}

fn is_same_note(editor: &Editor, other: &Editor, cx: &App) -> bool {
    // As the covers know it, which follow a link to its note.
    let known_path = |editor: &Editor| {
        let path = path(editor, cx)?;
        Some(note_path(path.as_ref(), editor.project(), cx))
    };
    editor.buffer().read(cx).as_singleton() == other.buffer().read(cx).as_singleton()
        || known_path(editor).is_some_and(|own| Some(own) == known_path(other))
}

fn is_open(note: &Entity<Editor>, cx: &App) -> bool {
    note.read(cx)
        .workspace()
        .is_some_and(|workspace| workspace.read(cx).pane_for(note).is_some())
}

/// Whether this view is still in a pane, and not only in the history.
fn is_open_here(editor: &Editor, cx: &Context<Editor>) -> bool {
    editor
        .workspace()
        .is_some_and(|workspace| workspace.read(cx).pane_for(&cx.entity()).is_some())
}

/// An exam belongs to its note. Every view of the note is covered by it, Escape ends it from each,
/// and when the view that has it closes, it goes on in another.
fn follow_owner(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if exam(editor).is_some() {
        return;
    }
    // A view in the history can still hear a new exam on this path.
    if !is_open_here(editor, cx) {
        if let Some(exams) = editor.addon_mut::<Exams>() {
            exams.following = None;
        }
        return;
    }
    if let Some(owner) = owner_beside(editor, cx) {
        follow_exam(editor, owner, window, cx);
        return;
    }
    let Some(following) = editor
        .addon::<Exams>()
        .and_then(|exams| exams.following.as_ref())
    else {
        return;
    };
    // A tab that moves to another pane is nowhere for a moment. Give
    // another column of its window the first chance to take the exam.
    let is_in_this_window =
        exam(following.owner.read(cx)).is_some_and(|exam| exam.window == window.window_handle());
    if is_in_this_window {
        cx.defer_in(window, check_owner);
    } else {
        cx.defer_in(window, |_, window, cx| cx.defer_in(window, check_owner));
    }
}

fn check_owner(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    if exam(editor).is_some() {
        return;
    }
    if let Some(owner) = owner_beside(editor, cx) {
        follow_exam(editor, owner, window, cx);
    } else {
        take_over(editor, window, cx);
    }
}

fn follow_exam(
    editor: &mut Editor,
    owner: Entity<Editor>,
    window: &Window,
    cx: &mut Context<Editor>,
) {
    let Some(exam) = exam(owner.read(cx)) else {
        return;
    };
    let has_ended = exam.has_ended.clone();
    let there = exam.window;
    let here = window.window_handle();
    let following = editor
        .addon::<Exams>()
        .and_then(|exams| exams.following.as_ref());
    if following.is_some_and(|following| {
        following.owner == owner && Rc::ptr_eq(&following.has_ended, &has_ended)
    }) {
        return;
    }
    let weak_owner = owner.downgrade();
    let has_exam_ended = has_ended.clone();
    let cancel = editor.register_action::<editor::actions::Cancel>(move |_, window, cx| {
        let cancel = |window: &mut Window, cx: &mut App| {
            !has_exam_ended.get()
                && weak_owner
                    .update(cx, |editor, cx| dismiss(editor, window, cx))
                    .unwrap_or(false)
        };
        let handled = if there != here {
            there
                .update(cx, |_, window, cx| cancel(window, cx))
                .unwrap_or(false)
        } else {
            cancel(window, cx)
        };
        if !handled {
            cx.propagate();
        }
    });
    // An exam can cover nothing, and then no cover tells that its view has closed.
    let mut subscriptions = vec![cancel];
    if let Some(workspace) = owner.read(cx).workspace() {
        let owner = owner.entity_id();
        subscriptions.push(cx.subscribe_in(
            &workspace,
            window,
            move |editor, _, event, window, cx| {
                if matches!(event, workspace::Event::ItemRemoved { item_id } if *item_id == owner) {
                    follow_owner(editor, window, cx);
                }
            },
        ));
    }
    let this = cx.weak_entity();
    subscriptions.push(cx.on_window_closed(move |cx, closed| {
        if there.window_id() == closed && there != here {
            here.update(cx, |_, window, cx| {
                this.update(cx, |editor, cx| follow_owner(editor, window, cx))
            })
            .flatten()
            .log_err();
        }
    }));
    if let Some(exams) = editor.addon_mut::<Exams>() {
        exams.following = Some(Following {
            owner,
            has_ended,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }
}

/// The view with the exam was closed in the middle of it.
fn take_over(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(following) = editor
        .addon_mut::<Exams>()
        .and_then(|exams| exams.following.take())
    else {
        return;
    };
    cx.notify();
    if following.has_ended.get() || !is_open_here(editor, cx) {
        return;
    }
    // Move the live exam before another frame can draw the answers. Its
    // saved place may lag behind, or the note may not parse at this moment.
    let moving = following.owner.update(cx, |owner, cx| {
        let exams = owner.addon_mut::<Exams>()?;
        let current = exams.exam.as_ref()?;
        if !Rc::ptr_eq(&following.has_ended, &current.has_ended) {
            return None;
        }
        let moving = exams.exam.take();
        set_page_layer(owner, LayerOwner::Exam, None, cx);
        hide_on_page(owner, Vec::new(), window, cx);
        moving
    });
    let Some(mut moving) = moving else { return };
    read(editor, window, cx);
    moving.place_before = Place::take(editor, window, cx);
    moving.window = window.window_handle();
    moving.press = None;
    moving.is_on_page = true;
    let timing = moving.timing;
    moving._clock = None;
    if let Some(exams) = editor.addon_mut::<Exams>() {
        exams.exam = Some(moving);
        exams.looked_up = true;
        exams.said = None;
    }
    // This view may know the note under another name.
    keep_at_new_path(editor, cx);
    // Two windows do not share a buffer. Check the question's
    // place in this text before using the ranges from the other one.
    find_again(editor, false, window, cx);
    start_clock(editor, timing, window, cx);
    show(editor, true, window, cx);
    cx.set_global(ExamChanged);
}

/// Returns false for an exam of another day, which nobody comes back to.
fn resume(
    editor: &mut Editor,
    under_way: ExamUnderWay,
    kept: &[Differed],
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> bool {
    // A second view follows the live exam. Starting a second clock from the saved place
    // would leave it on that question even after the reader ends the exam.
    if let Some(owner) = owner_beside(editor, cx) {
        follow_exam(editor, owner, window, cx);
        return true;
    }
    let timing = Timing {
        started_at: SystemTime::UNIX_EPOCH
            + Duration::from_secs(under_way.started_at.max(0) as u64),
        length: Duration::from_secs(under_way.seconds.max(0) as u64),
    };
    // An exam can begin on one day and end on the next.
    let ends_at = under_way.started_at + under_way.seconds;
    let is_of_today = seconds(now(cx)) < next_day(ends_at).max(ends_at + SECONDS_IT_STAYS);
    let shows_answers = under_way.answers > 0;
    let is_asked = under_way.answers == 0 && timing.gone(cx) < timing.length;
    let text = editor.text(cx);
    let questions = questions::find(&text);
    if questions.is_empty() || (!is_asked && !is_of_today) {
        forget_under_way(editor, under_way.id, cx);
        return false;
    }
    read(editor, window, cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    // The number of a question changes with the note.
    let index_of = |asked: &LineMark| {
        let row = asked.find(&text)?;
        let mut questions = questions.iter();
        questions.position(|question| row_named_at(question, &snapshot) == row)
    };
    let number = under_way.question.max(0) as usize;
    let found = under_way.asked.as_ref().map(index_of);
    let mut reached = Reached {
        current: found.flatten().unwrap_or(number).min(questions.len() - 1),
        ..Reached::default()
    };
    if !is_asked {
        reached.stage = Stage::Over;
    }
    if shows_answers {
        let answers = (under_way.answers as usize + reached.current).saturating_sub(number);
        reached.stage = Stage::Answers;
        reached.compared = (0..answers.min(questions.len()))
            .filter(|index| {
                questions
                    .get(*index)
                    .is_some_and(|it| !it.answer.is_empty())
            })
            .collect();
        // Where another question stands now, nobody has asked for its answer yet.
        // A numbered heading can stay the same while its question changes.
        // Saving this place must not count as having seen the replacement.
        let changed = under_way.shown.as_ref().is_some_and(|shown| {
            shown.is_empty() || words_asked(&text, &questions).get(reached.current) != Some(shown)
        });
        reached.is_held_back =
            changed || found == Some(None) || !reached.compared.contains(&reached.current);
        if reached.is_held_back {
            reached.compared.remove(&reached.current);
        }
        // What was marked in this exam. What is kept from another is about answers to come.
        reached.differed = kept
            .iter()
            .filter(|differed| {
                differed.exam_id == under_way.id
                    && (under_way.id.is_some() || differed.due_at > under_way.started_at)
            })
            .filter_map(|differed| index_of(&differed.asked))
            .filter(|index| reached.compared.contains(index))
            .collect();
    }
    reached.resuming = Some(under_way);
    take_up(editor, questions, timing, reached, window, cx);
    true
}

fn ask_again(
    editor: &mut Editor,
    differed: Vec<Differed>,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    let now = seconds(now(cx));
    let text = editor.text(cx);
    let questions = questions::find(&text);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let first = differed
        .into_iter()
        .filter(|differed| differed.due_at <= now)
        .filter_map(|differed| {
            let row = differed.asked.find(&text)?;
            let question = questions
                .iter()
                .find(|question| row_named_at(question, &snapshot) == row)?;
            Some((question, differed))
        })
        .min_by_key(|(question, _)| question.named_at);
    let Some((question, differed)) = first else {
        return;
    };
    let from = snapshot.anchor_after(MultiBufferOffset(question.starts_at()));
    let below = snapshot.anchor_before(MultiBufferOffset(question.asked_until()));
    read(editor, window, cx);
    show_and_cover_below(editor, from, below, window, cx);
    let when = if next_day(differed.due_at) > now {
        "Yesterday"
    } else {
        "The last time"
    };
    let place = if question.is_among_others() {
        format!("at question {}", question.name())
    } else {
        "here".to_string()
    };
    let text = format!("{when}, yours was different {place}.");
    say(editor, Said::ComesBack(text.into()), cx);
    // The note opens here once. The others get their turn after it.
    if let Some(database) = ExamsDb::try_global(cx) {
        db::write_and_log(cx, move || async move {
            database.forget_differed(differed.id).await
        });
    }
}

// --- A line on a note without an exam ---

fn say(editor: &mut Editor, said: Said, cx: &mut Context<Editor>) {
    if let Some(exams) = editor.addon_mut::<Exams>() {
        exams.said = Some(said);
        hang_layer(editor, cx);
    }
}

fn stop_saying(editor: &mut Editor, cx: &mut Context<Editor>) {
    if let Some(exams) = editor.addon_mut::<Exams>()
        && exams.said.take().is_some()
    {
        set_page_layer(editor, LayerOwner::Exam, None, cx);
    }
}

pub(crate) fn say_there_are_no_questions(editor: &mut Editor, cx: &mut Context<Editor>) {
    let leaves = cx.spawn(async move |editor, cx| {
        cx.background_executor().timer(LINE_STAYS).await;
        // The note can be closed by now.
        editor.update(cx, stop_saying).ok();
    });
    say(editor, Said::NoQuestions { _leaves: leaves }, cx);
}

// --- Keys, and what happens to the note ---

pub(crate) fn register(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Vec<Subscription> {
    editor.register_addon(Exams::default());
    let this = cx.entity();
    let focus_handle = editor.focus_handle(cx);
    let weak_editor = cx.weak_entity();
    // A note that another tab has open is there already, and tells nothing when it opens.
    cx.defer_in(window, |editor, window, cx| {
        let is_there = editor
            .buffer()
            .read(cx)
            .as_singleton()
            .is_some_and(|buffer| {
                let buffer = buffer.read(cx);
                buffer.language().is_some() && !buffer.is_parsing()
            });
        if is_there {
            look_up(editor, window, cx);
        }
    });
    vec![
        cx.observe_in(&this, window, |editor, _, window, cx| {
            follow(editor, window, cx)
        }),
        cx.observe_global_in::<NoteCovers>(window, follow_owner),
        cx.observe_global_in::<ExamChanged>(window, follow_owner),
        cx.subscribe_in(&this, window, |editor, _, event, window, cx| match event {
            editor::EditorEvent::Reparsed(_) => {
                find_again(editor, false, window, cx);
                look_up(editor, window, cx);
            }
            // Before a frame is drawn, and not only once the text is parsed.
            editor::EditorEvent::BufferEdited => {
                find_again(editor, true, window, cx);
            }
            editor::EditorEvent::FileHandleChanged => keep_at_new_path(editor, cx),
            _ => {}
        }),
        cx.on_blur(&focus_handle, window, |editor, window, cx| {
            let focus_handle = editor.focus_handle(cx);
            let Some(exam) = exam_mut(editor).filter(|exam| exam.is_on_page) else {
                return;
            };
            // Nobody tells a note that has lost the keys that Space came up.
            if exam.press.take().is_some() {
                cx.notify();
            }
            // The text of a callout takes the keys when it is clicked, and has those of reading.
            if focus_handle.contains_focused(window, cx) {
                window.focus(&focus_handle, cx);
            }
        }),
        editor.register_action_renderer(move |editor, window, _| {
            if !exam(editor).is_some_and(|exam| exam.is_on_page) {
                return;
            }
            let on = |action: TypeId,
                      act: fn(&mut Editor, &mut Window, &mut Context<Editor>),
                      window: &mut Window| {
                let weak_editor = weak_editor.clone();
                window.on_action(action, move |_, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        weak_editor
                            .update(cx, |editor, cx| act(editor, window, cx))
                            .log_err();
                    }
                });
            };
            on(TypeId::of::<GoOn>(), press, window);
            on(
                TypeId::of::<NextQuestion>(),
                |editor, window, cx| walk(editor, true, window, cx),
                window,
            );
            on(
                TypeId::of::<PreviousQuestion>(),
                |editor, window, cx| walk(editor, false, window, cx),
                window,
            );
            on(
                TypeId::of::<MineWasDifferent>(),
                |editor, _, cx| mark_different(editor, cx),
                window,
            );
            // Writing would show all of the note, and with it the answers. Before the note itself
            // hears of it.
            window.on_action(TypeId::of::<ToggleReadingMode>(), {
                let weak_editor = weak_editor.clone();
                move |_, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        weak_editor
                            .update(cx, |editor, cx| say_how_to_end(editor, cx))
                            .log_err();
                        cx.stop_propagation();
                    }
                }
            });
            window.on_key_event({
                let weak_editor = weak_editor.clone();
                move |event: &KeyDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && types_a_sign(&event.keystroke) {
                        weak_editor.update(cx, say_where_to_answer).log_err();
                    }
                }
            });
            let weak_editor = weak_editor.clone();
            window.on_key_event(move |event: &KeyUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && event.keystroke.key == "space" {
                    weak_editor
                        .update(cx, |editor, cx| release(editor, window, cx))
                        .log_err();
                }
            });
        }),
    ]
}

/// Whether it would write something other than a space.
fn types_a_sign(keystroke: &Keystroke) -> bool {
    let modifiers = &keystroke.modifiers;
    let is_command = modifiers.control || modifiers.platform || modifiers.function;
    let types = |text: &String| text.chars().any(|c| !c.is_whitespace() && !c.is_control());
    !is_command && keystroke.key_char.as_ref().is_some_and(types)
}

/// For who begins to type an answer.
fn say_where_to_answer(editor: &mut Editor, cx: &mut Context<Editor>) {
    let now = cx.background_executor().now();
    let Some(exam) = exam_mut(editor) else { return };
    exam.typed_at = Some(now);
    if exam.stage == Stage::Running && exam.line != Some(Line::OnPaper) {
        exam.line = Some(Line::OnPaper);
        cx.notify();
    }
}

/// A key that is held down comes again and again, and counts once.
fn press(editor: &mut Editor, _: &mut Window, cx: &mut Context<Editor>) {
    let now = cx.background_executor().now();
    let Some(exam) = exam_mut(editor).filter(|exam| exam.press.is_none()) else {
        return;
    };
    // The space between two words that somebody types.
    if exam
        .typed_at
        .is_some_and(|typed_at| now.saturating_duration_since(typed_at) < TYPING)
    {
        exam.press = Some(Press::Spent);
        return;
    }
    let hold = (exam.stage == Stage::Running).then(|| {
        cx.spawn(async move |editor, cx| {
            cx.background_executor().timer(HOLD).await;
            editor
                .update(cx, |editor, cx| {
                    if let Some(exam) = exam_mut(editor) {
                        exam.press = Some(Press::ShowsTime);
                        cx.notify();
                    }
                })
                // The note was closed in the meantime.
                .ok();
        })
    });
    exam.press = Some(Press::Down { _hold: hold });
}

fn release(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    match exam_mut(editor).and_then(|exam| exam.press.take()) {
        Some(Press::Down { .. }) => read_on(editor, window, cx),
        Some(Press::ShowsTime | Press::Spent) => cx.notify(),
        None => {}
    }
}

/// What Escape does. Returns whether it did something.
fn dismiss(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) -> bool {
    let Some(exam) = exam_mut(editor).filter(|exam| exam.is_on_page) else {
        let is_shortly_said = editor
            .addon::<Exams>()
            .is_some_and(|exams| matches!(exams.said, Some(Said::NoQuestions { .. })));
        stop_saying(editor, cx);
        // The same press lifts the sheet from a question that has come back.
        return is_shortly_said;
    };
    if matches!(exam.press, Some(Press::ShowsTime)) {
        exam.press = Some(Press::Spent);
        cx.notify();
    } else if exam.stage == Stage::Running && exam.line != Some(Line::AsksToEnd) {
        exam.line = Some(Line::AsksToEnd);
        cx.notify();
    } else {
        end(editor, window, cx);
    }
    true
}

fn say_how_to_end(editor: &mut Editor, cx: &mut Context<Editor>) {
    if let Some(exam) = exam_mut(editor) {
        exam.line = Some(match exam.stage {
            Stage::Running => Line::AsksToEnd,
            Stage::Over | Stage::Answers => Line::EndsWithEscape,
        });
        cx.notify();
    }
}

/// Goes with the window when it turns from reading to writing and back. The time goes on.
fn follow(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let is_read = is_reading(editor);
    if let Some(exam) = exam_mut(editor)
        && exam.is_on_page != is_read
    {
        exam.is_on_page = is_read;
        exam.press = None;
        if is_read {
            show(editor, true, window, cx);
        } else {
            set_page_layer(editor, LayerOwner::Exam, None, cx);
            hide_on_page(editor, Vec::new(), window, cx);
        }
    }
    let has_come_back = editor
        .addon::<Exams>()
        .is_some_and(|exams| matches!(exams.said, Some(Said::ComesBack(_))));
    // Once some of the answer is uncovered, the question has been answered.
    if has_come_back && covered_from(editor, cx).is_none() {
        stop_saying(editor, cx);
    }
}

/// The note can change on disk or in another view while it is read.
fn find_again(editor: &mut Editor, edited: bool, window: &mut Window, cx: &mut Context<Editor>) {
    if exam(editor).is_none() {
        return;
    }
    let text = editor.text(cx);
    let questions = questions::find(&text);
    // This view cannot edit the note. An unsaved change in another view needs the same
    // cover as a change on disk.
    let is_lost = questions.is_empty()
        || exam(editor).is_some_and(|exam| shows_several(&exam.asked, &text, &questions));
    // What came from elsewhere takes no cover away: all of it is kept off the page. What was
    // asked is remembered, to find it in the text that comes next.
    if is_lost {
        if let Some(exam) = exam_mut(editor) {
            exam.is_lost = true;
        }
        if exam(editor).is_some_and(|exam| exam.is_on_page) {
            cover_all(editor, window, cx);
        }
        return;
    }
    let asks = words_asked(&text, &questions);
    let Some(exam) = exam_mut(editor) else { return };
    // Text that was garbled for a while and is back as it was has to be put on the page again.
    let was_lost = std::mem::take(&mut exam.is_lost);
    if exam.questions == questions && exam.asked == asks && !edited && !was_lost {
        return;
    }
    let asked = std::mem::take(&mut exam.asked);
    exam.follow_text(&asked, &questions, &asks);
    exam.asked = asks;
    exam.questions = questions;
    keep_under_way(editor, cx);
    show(editor, false, window, cx);
}

fn cover_all(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let start = snapshot.anchor_before(MultiBufferOffset(0));
    let all = start..snapshot.anchor_after(snapshot.len());
    hide_on_page(editor, vec![all], window, cx);
}

// --- Drawing ---

struct ExamLayer(WeakEntity<Editor>, Vec<Range<Anchor>>);

impl ExamLayer {
    fn action<F>(&self, act: F) -> impl Fn(&mut Window, &mut App) + Clone + use<F>
    where
        F: Fn(&mut Editor, &mut Window, &mut Context<Editor>) + Clone + 'static,
    {
        let note = self.0.clone();
        move |window, cx| {
            note.update(cx, |editor, cx| {
                if exam(editor).is_some_and(|exam| exam.is_on_page && exam.press.is_none()) {
                    // The page below does not hear this click, and the next key belongs to it.
                    window.focus(&editor.focus_handle(cx), cx);
                    act(editor, window, cx);
                }
            })
            .ok();
        }
    }

    fn number(&self, index: usize) -> gpui::Stateful<gpui::Div> {
        let choose = self.action(move |editor, window, cx| {
            if exam(editor).is_some_and(|exam| {
                !exam.is_lost && index != exam.current && index < exam.questions.len()
            }) {
                go_to(editor, index, window, cx);
            }
        });
        h_flex()
            .id(("exam-question", index))
            .debug_selector(move || format!("exam-question-{index}"))
            .cursor_pointer()
            .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                if event.click_count() == 1 {
                    choose(window, cx);
                }
            })
    }

    fn directions(&self, exam: &Exam, short: bool, more: bool, cx: &App) -> gpui::Div {
        let key = |name| ui::text_for_keystroke(&Default::default(), name, cx);
        let space = key("space");
        let escape = key("escape");
        let running = exam.stage == Stage::Running;
        let mut line = h_flex()
            .gap_2()
            .text_sm()
            .text_color(cx.theme().colors().text_muted);
        if exam.line.is_some() || exam.stage == Stage::Over {
            line = line.debug_selector(|| LINE.into());
        }
        let message = match (exam.stage, exam.line) {
            (Stage::Over, _) => Some("Time is up."),
            (_, Some(Line::WasLast)) => Some("Last question."),
            (_, Some(Line::NoAnswer)) => Some("No answer in the note."),
            (_, Some(Line::OnPaper)) => Some("Answer on paper."),
            (_, Some(Line::ComesTomorrow)) => Some("Here again tomorrow."),
            _ => None,
        };
        if let Some(message) = message {
            line = line.child(message);
        }
        if exam.has_answer_on_page() && exam.question().is_some_and(|q| !q.answer.is_empty()) {
            let mark = if exam.differed.contains(&exam.current) {
                "undo"
            } else if short {
                "different"
            } else {
                "if yours was different"
            };
            line = line.child(hint_words(
                "exam-mark",
                format!("{} {mark}.", key("tab")),
                cx,
                self.action(|editor, _, cx| mark_different(editor, cx)),
            ));
        }
        let line = if !more && !exam.is_lost && exam.next_closes() {
            let close = if short {
                format!("{space} or {escape} closes.")
            } else {
                format!("{space} or {escape} returns to the note.")
            };
            line.child(hint_words("exam-close", close, cx, self.action(go_on)))
        } else {
            if !more && !exam.is_lost {
                let on = if exam.stage == Stage::Over || exam.line == Some(Line::WasLast) {
                    format!("{space} for answers.")
                } else if exam.is_held_back
                    && exam.question().is_some_and(|it| !it.answer.is_empty())
                {
                    format!("{space} for the answer.")
                } else if exam.shows_answer() {
                    format!("{space} for the next answer.")
                } else if exam.line.is_some() {
                    format!("{space} goes on.")
                } else if short {
                    format!("Click or {space} to go on.")
                } else {
                    format!("Click or press {space} to go on.")
                };
                line = line.child(hint_words("exam-on", on, cx, self.action(go_on)));
            }
            let close = if !running {
                format!("{escape} closes.")
            } else if exam.line == Some(Line::AsksToEnd) {
                if short {
                    format!("{escape} again to end.")
                } else {
                    format!("{escape} again ends the exam.")
                }
            } else if short {
                format!("{escape} ends it.")
            } else {
                format!("{escape} ends the exam.")
            };
            line.child(hint_words(
                "exam-close",
                close,
                cx,
                self.action(|editor, window, cx| {
                    dismiss(editor, window, cx);
                }),
            ))
        };
        let is_whole_solution =
            exam.has_answer_on_page() && exam.question().is_some_and(|it| it.is_whole_solution);
        v_flex()
            .when(is_whole_solution, |lines| {
                lines.child(
                    div()
                        .debug_selector(|| WHOLE.into())
                        .text_color(cx.theme().colors().text_muted)
                        .child("The note does not say which part answers this. Here is the whole solution."),
                )
            })
            .child(line)
    }

    fn mouse(&self, page: gpui::Div, height: Pixels, exam: &Exam) -> AnyElement {
        let on = self.action(go_on);
        let back = self.action(|editor, window, cx| walk(editor, false, window, cx));
        let close = self.action(|editor, window, cx| {
            dismiss(editor, window, cx);
        });
        let can_go_on = !exam.is_lost && !exam.next_closes();
        let can_go_back = !exam.is_lost && exam.current > 0;
        let leave = match (exam.stage, exam.line) {
            (Stage::Running, Some(Line::AsksToEnd)) => "End the exam",
            (Stage::Running, _) => "End the exam…",
            _ => "Close",
        };
        let menu = ui::right_click_menu("exam-menu").menu(move |window, cx| {
            ui::ContextMenu::build(window, cx, |menu, _, _| {
                menu.when(can_go_on, |menu| menu.entry("Next", None, on.clone()))
                    .when(can_go_back, |menu| menu.entry("Back", None, back.clone()))
                    .entry(leave, None, close.clone())
            })
        });
        let turn = self.action(read_on);
        let page = page
            .id("exam-page")
            .h(height)
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                // A double click would turn past a question, or bring the answers after the last.
                if event.click_count() == 1 {
                    turn(window, cx);
                }
            });
        div()
            .size_full()
            .block_mouse_except_scroll()
            .child(menu.trigger(move |open, _, _| {
                // A press beside the menu belongs to it, even over the hint at the foot.
                page.when(open, |page| {
                    page.child(gpui::deferred(div().absolute().inset_0().occlude()))
                })
            }))
            .into_any_element()
    }
}

/// Where the paper lies, from the top of the page.
struct Paper {
    rows: Range<Pixels>,
    is_laid: bool,
}

impl PageLayer for ExamLayer {
    fn covered_ranges(&self, _: &Editor) -> Vec<Range<Anchor>> {
        self.1.clone()
    }

    fn keeps_from_view(&self, editor: &Editor) -> bool {
        exam(editor).is_some_and(|exam| exam.is_on_page)
    }

    fn ends_the_page(&self) -> bool {
        true
    }

    fn keeps_reading(&self) -> bool {
        true
    }

    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        let column = text_column(page, editor, window, cx);
        let paper = editor.update(cx, |editor, cx| paper(editor, page, window, cx));
        let end = part_asked(editor.read(cx)).and_then(|part| asked_end(editor, part, window, cx));
        let Some(exams) = editor.read(cx).addon::<Exams>() else {
            return LayerElements::default();
        };
        let line = |text: &str| line_at_foot(div().child(line_of_keys(text, cx)), LINE, column, cx);
        let Some(exam) = &exams.exam else {
            let said = exams.said.as_ref().map(|said| match said {
                Said::NoQuestions { .. } => "There are no questions in this note to ask.",
                Said::ComesBack(text) => text.as_ref(),
            });
            return LayerElements {
                over_page: None,
                foot: said.map(line),
            };
        };

        let left = exam.left(cx);
        let burned = 1. - left.as_secs_f32() / exam.timing.length.as_secs_f32().max(1.);
        let thread = Thread::new(
            &exam.questions,
            exam.current,
            (!exam.shows_answer()).then_some(burned),
            (left.as_secs_f32() / FLAME_SINKS).min(1.),
        );
        let words = matches!(exam.press, Some(Press::ShowsTime))
            .then(|| SharedString::from(left_in_words(left, exam.timing.length)));
        let is_beside = column.left >= BESIDE_TEXT + px(24.);
        let words_are_beside = is_beside && column.left >= WORDS_BESIDE_TEXT;
        let (words_beside, words_below) = if words_are_beside {
            (words, None)
        } else {
            (None, words)
        };

        let mut over_page = div().size_full().relative().font(column.font(cx));
        if let Some(paper) = paper {
            over_page = over_page.child(draw_paper(paper, exam, column, page, is_beside, cx));
        }
        let number = |index| self.number(index);
        let lying = if is_beside {
            over_page = over_page.child(thread.upright(
                page.text_bounds,
                column.left,
                words_beside,
                number,
                cx,
            ));
            None
        } else {
            let margin = column.left.max(px(20.));
            Some(thread.lying(page.text_bounds.size.width, margin, number, cx))
        };

        let over_page = self.mouse(over_page, page.text_bounds.size.height, exam);
        let has_statement = !exam.has_answer_on_page() && exam.own_part().is_some();
        let short = page.text_bounds.size.width - column.left < px(660.);
        let foot_height = exams.foot_height.clone();
        let top_of_line = page.text_bounds.bottom() - foot_height.get();
        let is_more = end.is_some_and(|end| end > top_of_line + px(1.));
        let more = is_more && exam.stage != Stage::Over;
        exam.more_below.set(more);
        let brief = exam.shows_answer() || (short && exam.line.is_some());
        let directions = words_below
            .map(|words| paint::words_at_foot(words, cx))
            .unwrap_or_else(|| self.directions(exam, short, more, cx));
        let above =
            has_statement && editor.update(cx, |editor, cx| editor.scroll_position(cx).y > 0.);
        let mut line = h_flex().text_sm().gap_2();
        if is_more || above {
            let focus = editor.focus_handle(cx);
            let (id, name) = if is_more {
                (MORE, "pagedown")
            } else {
                (ABOVE, "pageup")
            };
            let key = if cfg!(target_os = "macos") {
                let arrow = if is_more { "down" } else { "up" };
                format!(
                    "Fn+{}",
                    ui::text_for_keystroke(&Default::default(), arrow, cx)
                )
            } else {
                ui::text_for_keystroke(&Default::default(), name, cx)
            };
            let words = if more {
                let space = ui::text_for_keystroke(&Default::default(), "space", cx);
                if brief {
                    format!("{space} or {key} for more.")
                } else {
                    format!("Click, {space} or {key} shows the rest.")
                }
            } else if is_more {
                format!("{key} shows the rest.")
            } else {
                format!("{key} for statement.")
            };
            line = line.child(hint_words(id, words, cx, move |window, cx| {
                if is_more {
                    focus.dispatch_action(&editor::actions::MovePageDown::default(), window, cx);
                } else {
                    focus.dispatch_action(&editor::actions::MovePageUp::default(), window, cx);
                }
            }));
        }
        let foot = v_flex()
            .debug_selector(|| FOOT.into())
            .w_full()
            .font(column.font(cx))
            .child(line_at_foot(line.child(directions), SLOT, column, cx))
            .children(lying);
        let room = line_cut_at(editor, top_of_line, cx);
        let foot = foot_below_line(foot.into_any_element(), foot_height, room, cx);
        LayerElements {
            over_page: Some(over_page),
            foot: Some(foot),
        }
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        self.0
            .update(cx, |editor, cx| dismiss(editor, window, cx))
            .log_err()
            .unwrap_or(false)
    }
}

/// The last part on the page of what is asked, or of its answer where that shows.
fn part_asked(editor: &Editor) -> Option<Range<usize>> {
    let exam = exam(editor).filter(|exam| exam.is_on_page && !exam.is_lost)?;
    let question = exam.question()?;
    let answer = question.answer.last().filter(|_| exam.has_answer_on_page());
    let parts = question.shown.last().into_iter().chain(answer);
    parts.max_by_key(|part| part.end).cloned()
}

/// Where that ends, from the top of the window.
fn asked_end(
    editor: &Entity<Editor>,
    part: Range<usize>,
    window: &Window,
    cx: &mut App,
) -> Option<Pixels> {
    let map = editor.update(cx, |editor, cx| editor.display_snapshot(cx));
    let snapshot = map.buffer_snapshot();
    let start = snapshot.anchor_after(MultiBufferOffset(part.start));
    let end = snapshot.anchor_before(MultiBufferOffset(part.end));
    // Only of what is drawn it is known where the space under it begins.
    drawn_end(editor, &(start..end), cx).or_else(|| {
        editor.update(cx, |editor, cx| {
            window_y_below(editor, end, &map, window, cx)
        })
    })
}

fn line_at_foot(
    line: gpui::Div,
    selector: &'static str,
    column: TextColumn,
    cx: &App,
) -> AnyElement {
    div()
        .debug_selector(move || selector.into())
        .w_full()
        .pl(column.left)
        .pr(column.left.min(px(24.)))
        .pt_2()
        .pb_4()
        .bg(background(cx))
        .font(column.font(cx))
        // All that can stand here is as high, so that the page above does not change with it.
        .child(line.min_h(column.line_height(cx)))
        .into_any_element()
}

/// The paper over the answer on the page, while it lies there or is being lifted.
fn paper(
    editor: &mut Editor,
    page: &TextOverlayContext,
    window: &Window,
    cx: &mut Context<Editor>,
) -> Option<Paper> {
    let exam = exam(editor).filter(|exam| exam.has_answer_on_page())?;
    let is_laid = exam.differed.contains(&exam.current);
    if !is_laid && !exam.paper_moves {
        return None;
    }
    let answer = &exam.question()?.answer;
    let (start, end) = (answer.first()?.start, answer.last()?.end);
    let map = editor.display_snapshot(cx);
    let snapshot = map.buffer_snapshot();
    let start = snapshot.anchor_after(MultiBufferOffset(start));
    let end = snapshot.anchor_before(MultiBufferOffset(end));
    let top = editor.window_y_of_text(start, &map, window, cx)?.start;
    let bottom = window_y_below(editor, end, &map, window, cx)?;
    let above = page.text_bounds.top();
    Some(Paper {
        rows: top - above - AROUND_PAPER..bottom - above + AROUND_PAPER,
        is_laid,
    })
}

fn draw_paper(
    paper: Paper,
    exam: &Exam,
    column: TextColumn,
    page: &TextOverlayContext,
    is_beside: bool,
    cx: &App,
) -> AnyElement {
    let colors = cx.theme().colors();
    let Paper { rows, is_laid } = paper;
    let (left, width) = if is_beside {
        (column.left - AROUND_PAPER, column.width + AROUND_PAPER * 2.)
    } else {
        (px(0.), page.text_bounds.size.width)
    };
    let sheet = div()
        .debug_selector(|| PAPER.into())
        .absolute()
        .top_0()
        .w(width)
        .h_full()
        .bg(background(cx).blend(colors.element_background))
        .border_t_1()
        .border_color(colors.border);
    let sheet = if exam.paper_moves {
        let id = SharedString::from(format!("exam-paper-{}-{is_laid}", exam.current));
        let time = if is_laid { 360 } else { 260 };
        let animation = Animation::new(Duration::from_millis(time)).with_easing(ease_out_quint());
        sheet
            .with_animation(id, animation, move |sheet, passed| {
                let away = if is_laid { 1. - passed } else { passed };
                sheet.left(-width * away)
            })
            .into_any_element()
    } else {
        sheet.left_0().into_any_element()
    };
    div()
        .absolute()
        .left(left)
        .top(rows.start)
        .w(width)
        .h(rows.end - rows.start)
        .overflow_hidden()
        .child(sheet)
        .into_any_element()
}
