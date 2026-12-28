//! The covers on the page: what a sheet leaves empty lies under a piece of ruled paper on the
//! screen too, and is uncovered one step at a time beside the sheet that was written on.
//!
//! A cover lies over the text, so that nothing moves when it comes and goes. Only what a callout
//! holds is taken off the page instead, because there is no telling where in it a step is drawn.

use std::{any::TypeId, ops::Range, rc::Rc, time::Duration};

use editor::{Addon, DisplayPoint, Editor, EditorEvent, TextOverlayContext};
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, Context, DispatchPhase, ElementId,
    Entity, Focusable as _, KeyContext, Pixels, SharedString, Subscription, WeakEntity, Window,
    actions, ease_out_quint, px,
};
use markdown_live_preview::{
    FormulaOnPage, LayerElements, LayerOwner, LineMark, PageLayer, TextColumn, dismiss_page_layer,
    formulas_on_page, hide_on_page, is_text_from_elsewhere, lay_sheet_again, on_a_click,
    put_sheet_aside, reading::is_reading, set_page_layer, text_column,
};
use multi_buffer::{
    Anchor, AnchorRangeExt as _, MultiBufferOffset, MultiBufferSnapshot, ToOffset as _,
    ToPoint as _,
};
use suzuri_clock::{background, line_of_keys, window_y_below};
use ui::prelude::*;
use util::ResultExt as _;
use workspace::notifications::NotificationId;

use crate::{
    print::SheetToast,
    steps::{self, Exercise, exercise_at},
    storage::SheetsDb,
};

actions!(
    paper,
    [
        /// Uncovers the next step, to compare it with the sheet that was written on.
        UncoverNextStep,
        /// Covers the step again that was uncovered last. The next sheet leaves it empty.
        MineWentWrong
    ]
);

pub(crate) const COVER: &str = "suzuri-paper-cover";
pub(crate) const FORMULA_COVER: &str = "suzuri-paper-formula-cover";
pub(crate) const LINE: &str = "suzuri-paper-line";
const KEY_CONTEXT: &str = "markdown_paper";
/// 8 mm on a common screen, as on the sheet.
const BETWEEN_RULES: Pixels = px(30.);
/// How much of the colour of the text the rules of a cover have, over the page. A theme's border
/// can be as good as the page, so the rules take their colour from the text.
const RULE_SHARE: f32 = 0.22;
const AROUND_COVER: Pixels = px(10.);
/// A fraction in the last line of a working hangs below that line.
const BELOW_LAST_LINE: Pixels = px(5.);
const FADE: Duration = Duration::from_millis(220);

#[derive(Clone, Debug, PartialEq)]
struct Cover {
    exercise: ExerciseMark,
    named_at: Anchor,
    working: Range<Anchor>,
    is_in_quote: bool,
    is_laid: bool,
    /// It went wrong on the sheet that is being checked, so that Space goes past it.
    went_wrong: bool,
}

/// By what an exercise is found again in a text that came from elsewhere.
#[derive(Clone, Debug, PartialEq)]
struct ExerciseMark {
    /// Before and after what may be written right there.
    starts_at: [Anchor; 2],
    /// The line that it begins with. Another one can read the same.
    begins_with: SharedString,
}

impl ExerciseMark {
    fn new(exercise: &Exercise, text: &str, snapshot: &MultiBufferSnapshot) -> Self {
        let start = exercise.range.start;
        let from_here = text.get(start..).unwrap_or_default();
        Self {
            starts_at: [
                snapshot.anchor_before(MultiBufferOffset(start)),
                snapshot.anchor_after(MultiBufferOffset(start)),
            ],
            begins_with: from_here
                .lines()
                .next()
                .unwrap_or_default()
                .to_string()
                .into(),
        }
    }

    /// Where it starts now. All that it could be, when it is not where it was.
    fn find(&self, text: &str, snapshot: &MultiBufferSnapshot) -> Vec<usize> {
        let places = self.starts_at.map(|place| place.to_offset(snapshot).0);
        let reads_the_same = |at: usize| {
            text.get(at..)
                .and_then(|from_here| from_here.lines().next())
                .is_some_and(|line| line == self.begins_with.as_ref())
        };
        let is_start = |at: usize| exercise_at(text, at).range.start == at;
        let same = places.into_iter().find(|at| reads_the_same(*at));
        if let Some(place) = same.or_else(|| places.into_iter().find(|at| is_start(*at))) {
            return vec![place];
        }
        let starts = text.match_indices('\n').map(|(at, _)| at + 1);
        [0].into_iter()
            .chain(starts)
            .filter(|at| reads_the_same(*at))
            .collect()
    }
}

impl Cover {
    fn new(
        step: &steps::Step,
        exercise: &ExerciseMark,
        is_laid: bool,
        went_wrong: bool,
        snapshot: &MultiBufferSnapshot,
    ) -> Self {
        Self {
            exercise: exercise.clone(),
            named_at: snapshot.anchor_before(MultiBufferOffset(step.named_at)),
            working: snapshot.anchor_after(MultiBufferOffset(step.working.start))
                ..snapshot.anchor_before(MultiBufferOffset(step.working.end)),
            is_in_quote: step.is_in_quote,
            is_laid,
            went_wrong,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    HowToCheck,
    HowToKeep,
    IsKept,
    AllChecked,
    AllCheckedButKept,
}

impl Line {
    fn text(self) -> &'static str {
        match self {
            Self::HowToCheck => "**Space** uncovers the next step, to compare it with your sheet.",
            Self::HowToKeep => "**Tab** if yours went wrong. **Space** goes on.",
            Self::IsKept => "The next sheet leaves this step empty again.",
            Self::AllChecked => "Every step is checked. **Tab** if this one went wrong.",
            Self::AllCheckedButKept => {
                "Every step is checked. The next sheet leaves the covered ones empty again."
            }
        }
    }
}

struct Covers {
    /// In the order of the note. They can be of several exercises.
    steps: Vec<Cover>,
    /// The first one of the exercise that was covered last.
    first: usize,
    current: Option<usize>,
    /// The one that is seen to come or go.
    moving: Option<usize>,
    line: Option<Line>,
}

/// What a note knows of sheets.
#[derive(Default)]
pub(crate) struct Sheets {
    covers: Option<Covers>,
}

impl Addon for Sheets {
    fn extend_key_context(&self, context: &mut KeyContext, _: &App) {
        if self.covers.is_some() {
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

fn covers(editor: &Editor) -> Option<&Covers> {
    editor.addon::<Sheets>()?.covers.as_ref()
}

fn covers_mut(editor: &mut Editor) -> Option<&mut Covers> {
    editor.addon_mut::<Sheets>()?.covers.as_mut()
}

/// The path of a note on this computer, under which things about it are kept.
pub(crate) fn path(editor: &Editor, cx: &App) -> Option<String> {
    let buffer = editor.buffer().read(cx).as_singleton()?;
    let file = buffer.read(cx).file()?.as_local()?;
    // A lossy copy of a path that is not UTF-8 would name another file.
    Some(file.abs_path(cx).to_str()?.to_string())
}

/// The place that is being read: that of the cursor when it is on the screen, or the first line
/// there.
fn place(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) -> usize {
    let map = editor.display_snapshot(cx);
    let snapshot = map.buffer_snapshot();
    let cursor = editor.selections.newest_anchor().head();
    let bounds = editor.last_bounds().copied();
    let is_on_screen = editor
        .window_y_of_text(cursor, &map, window, cx)
        .zip(bounds)
        .is_some_and(|(y, bounds)| y.end > bounds.top() && y.start < bounds.bottom());
    if is_on_screen {
        return cursor.to_offset(snapshot).0;
    }
    let top = editor.scroll_position(cx).y.ceil() as u32;
    let row = editor::display_map::DisplayRow(top).min(map.max_point().row());
    map.display_point_to_anchor(DisplayPoint::new(row, 0), editor::Bias::Left)
        .to_offset(snapshot)
        .0
}

/// The exercise being read, and which of its steps are covered.
pub(crate) fn exercise(
    editor: &mut Editor,
    window: &Window,
    cx: &mut Context<Editor>,
) -> (Exercise, Vec<bool>) {
    let text = editor.text(cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let covered_at: Vec<usize> = covers(editor)
        .map(|covers| covers.steps.iter())
        .into_iter()
        .flatten()
        .filter(|step| step.is_laid)
        .map(|step| step.named_at.to_offset(&snapshot).0)
        .collect();
    let exercise = exercise_at(&text, place(editor, window, cx));
    let is_covered = exercise
        .steps
        .iter()
        .map(|step| covered_at.contains(&step.named_at))
        .collect();
    (exercise, is_covered)
}

// --- Covering and uncovering ---

/// Lays covers on the steps of `exercise` that `is_covered` says so of.
pub(crate) fn lay(
    editor: &mut Editor,
    exercise: &Exercise,
    is_covered: &[bool],
    is_for_checking: bool,
    window: &mut Window,
    cx: &mut Context<Editor>,
) {
    // The keys are for the covers while they lie, and not for a sheet laid by hand.
    if is_covered.contains(&true) {
        put_sheet_aside(editor, window, cx);
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let mark = ExerciseMark::new(exercise, &editor.text(cx), &snapshot);
    let steps = exercise.steps.iter().zip(is_covered);
    let steps = steps.map(|(step, is_laid)| Cover::new(step, &mark, *is_laid, false, &snapshot));
    // What is covered in other exercises stays so.
    let at = |cover: &Cover| cover.named_at.to_offset(&snapshot).0;
    let others = covers(editor).map_or(&[][..], |covers| &covers.steps);
    let others = others
        .chunk_by(|a, b| a.exercise == b.exercise)
        .filter(|steps| steps.iter().any(|step| step.is_laid))
        .flatten()
        .filter(|step| !exercise.range.contains(&at(step)))
        .cloned();
    let mut steps: Vec<Cover> = steps.chain(others).collect();
    steps.sort_by_key(at);
    let first = steps.partition_point(|step| at(step) < exercise.range.start);
    let Some(sheets) = editor.addon_mut::<Sheets>() else {
        return;
    };
    sheets.covers = Some(Covers {
        steps,
        first,
        current: None,
        moving: None,
        line: is_for_checking.then_some(Line::HowToCheck),
    });
    let layer = Rc::new(PaperLayer(cx.weak_entity()));
    set_page_layer(editor, LayerOwner::Paper, Some(layer), cx);
    show(editor, window, cx);
}

/// Lays the covers on a text that came from elsewhere. Unless its exercise is in the same steps,
/// all of them are covered.
fn cover_anew(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let Some(covers) = covers(editor) else {
        return;
    };
    let Some(first_laid) = covers.steps.iter().find(|step| step.is_laid) else {
        return;
    };
    let mark = first_laid.exercise.clone();
    let first_laid = first_laid.named_at.to_offset(&snapshot).0;
    let text = editor.text(cx);
    let mut are_all_same = true;
    let mut steps: Vec<Cover> = Vec::new();
    for before in covers.steps.chunk_by(|a, b| a.exercise == b.exercise) {
        let Some(laid) = before.iter().find(|step| step.is_laid) else {
            are_all_same = false;
            continue;
        };
        let mut starts = laid.exercise.find(&text, &snapshot);
        if starts.is_empty() {
            starts.push(laid.named_at.to_offset(&snapshot).0);
        }
        for start in starts {
            let exercise = exercise_at(&text, start);
            let is_same_steps = exercise.steps.len() == before.len()
                && exercise.steps.iter().zip(before).all(|(now, before)| {
                    // The line that names it is where it was.
                    now.named_at == before.named_at.to_offset(&snapshot).0
                });
            are_all_same &= is_same_steps;
            let mark = ExerciseMark::new(&exercise, &text, &snapshot);
            for (index, step) in exercise.steps.iter().enumerate() {
                let before = before.get(index).filter(|_| is_same_steps);
                let is_laid = before.is_none_or(|before| before.is_laid);
                let went_wrong = before.is_some_and(|before| before.went_wrong);
                steps.push(Cover::new(step, &mark, is_laid, went_wrong, &snapshot));
            }
        }
    }
    steps.sort_by_key(|step| step.named_at.to_offset(&snapshot).0);
    steps.dedup_by(|a, b| a.named_at == b.named_at);
    if steps.is_empty() {
        // Nothing says where the working is now.
        let start = MultiBufferOffset(first_laid);
        steps.push(Cover {
            exercise: mark,
            named_at: snapshot.anchor_before(start),
            working: snapshot.anchor_before(start)..snapshot.anchor_after(snapshot.len()),
            is_in_quote: true,
            is_laid: true,
            went_wrong: false,
        });
    }
    if let Some(covers) = covers_mut(editor) {
        covers.current = covers.current.filter(|_| are_all_same);
        covers.first = covers.first.min(steps.len().saturating_sub(1));
        covers.moving = None;
        covers.steps = steps;
    }
    show(editor, window, cx);
}

/// Closes what reads the whole note and would show what is about to be covered: a look of study,
/// and a stand over the note. The keys are for the note then.
pub(crate) fn close_what_reads_all(note: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    dismiss_page_layer(note, LayerOwner::Study, window, cx);
    if dismiss_page_layer(note, LayerOwner::Stand, window, cx) {
        window.focus(&note.focus_handle(cx), cx);
    }
}

/// Covers the step being read, or the first one on the screen that is not covered yet.
pub(crate) fn cover_this_step(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let (exercise, is_covered) = exercise(editor, window, cx);
    if exercise.steps.is_empty() {
        return;
    }
    let map = editor.display_snapshot(cx);
    let snapshot = map.buffer_snapshot();
    let is_of_this_exercise = covers(editor).is_some_and(|covers| {
        let named_at = covers
            .steps
            .iter()
            .map(|step| step.named_at.to_offset(snapshot).0);
        let named_at = named_at.filter(|at| exercise.range.contains(at));
        named_at.eq(exercise.steps.iter().map(|step| step.named_at))
    });
    if !is_of_this_exercise {
        lay(editor, &exercise, &is_covered, false, window, cx);
    }
    let cursor = editor.selections.newest_anchor().head().to_offset(snapshot);
    let Some((covers, bounds)) = covers(editor).zip(editor.last_bounds().copied()) else {
        return;
    };
    let open: Vec<(usize, Cover)> = covers
        .steps
        .iter()
        .cloned()
        .enumerate()
        .filter(|(_, step)| !step.is_laid)
        .collect();
    let on_screen: Vec<(usize, bool)> = open
        .into_iter()
        .filter_map(|(index, step)| {
            let top = editor.window_y_of_text(step.named_at, &map, window, cx)?;
            let bottom = window_y_below(editor, step.working.end, &map, window, cx)?;
            let has_cursor = step.named_at.to_offset(snapshot) <= cursor
                && cursor <= step.working.end.to_offset(snapshot);
            (bottom > bounds.top() && top.start < bounds.bottom()).then_some((index, has_cursor))
        })
        .collect();
    let step = on_screen
        .iter()
        .find(|(_, has_cursor)| *has_cursor)
        .or(on_screen.first());
    if let Some((step, _)) = step {
        set_cover(editor, *step, true, window, cx);
        if let Some(covers) = covers_mut(editor) {
            covers.current = None;
            covers.line = None;
        }
    }
}

fn set_cover(
    editor: &mut Editor,
    step: usize,
    is_laid: bool,
    window: &Window,
    cx: &mut Context<Editor>,
) {
    let Some(covers) = covers_mut(editor) else {
        return;
    };
    covers.moving = Some(step);
    covers.current = Some(step);
    if let Some(cover) = covers.steps.get_mut(step) {
        cover.is_laid = is_laid;
        cover.went_wrong = false;
    }
    show(editor, window, cx);
}

/// Takes what is covered inside of quotes off the page.
fn show(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) {
    let hidden = covers(editor)
        .map(|covers| covers.steps.iter())
        .into_iter()
        .flatten()
        .filter(|step| step.is_laid && step.is_in_quote)
        .map(|step| step.working.clone())
        .collect();
    hide_on_page(editor, hidden, window, cx);
    cx.notify();
}

fn uncover_next(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(covers) = covers_mut(editor) else {
        return;
    };
    let is_next = |step: &Cover| step.is_laid && !step.went_wrong;
    let below = covers.current.map_or(covers.first, |current| current + 1);
    let mut from_here = (below..covers.steps.len()).chain(0..below);
    let Some(next) = from_here.find(|index| covers.steps.get(*index).is_some_and(is_next)) else {
        let has_kept = covers.steps.iter().any(|step| step.went_wrong);
        // Said once. Then Space is for reading again.
        if has_kept && covers.line != Some(Line::AllCheckedButKept) {
            covers.line = Some(Line::AllCheckedButKept);
            cx.notify();
        } else {
            give_page_back(editor, window, cx);
        }
        return;
    };
    uncover(editor, next, window, cx);
}

fn uncover(editor: &mut Editor, step: usize, window: &mut Window, cx: &mut Context<Editor>) {
    // Who compares has the sheet in hand already.
    if let Some(workspace) = editor.workspace() {
        window.defer(cx, move |_, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.dismiss_toast(&NotificationId::unique::<SheetToast>(), cx);
            });
        });
    }
    set_cover(editor, step, false, window, cx);
    remember(editor, step, false, cx);
    let Some(covers) = covers_mut(editor) else {
        return;
    };
    let is_last = !covers
        .steps
        .iter()
        .any(|step| step.is_laid && !step.went_wrong);
    covers.line = Some(if is_last {
        Line::AllChecked
    } else {
        Line::HowToKeep
    });
    bring(editor, step, window, cx);
}

/// Covers the step again that was uncovered last, or takes that back.
fn cover_again(editor: &mut Editor, window: &Window, cx: &mut Context<Editor>) {
    let Some(covers) = covers(editor) else { return };
    let Some(current) = covers.current else {
        return;
    };
    let Some(is_laid) = covers.steps.get(current).map(|step| step.is_laid) else {
        return;
    };
    set_cover(editor, current, !is_laid, window, cx);
    remember(editor, current, !is_laid, cx);
    if let Some(covers) = covers_mut(editor) {
        if let Some(step) = covers.steps.get_mut(current) {
            step.went_wrong = !is_laid;
        }
        covers.line = Some(if is_laid {
            Line::HowToKeep
        } else {
            Line::IsKept
        });
    }
}

/// Moves the page when the step does not stand on it whole.
fn bring(editor: &mut Editor, step: usize, window: &mut Window, cx: &mut Context<Editor>) {
    let map = editor.display_snapshot(cx);
    let Some(step) = covers(editor).and_then(|covers| covers.steps.get(step).cloned()) else {
        return;
    };
    let top = editor.window_y_of_text(step.named_at, &map, window, cx);
    let bottom = window_y_below(editor, step.working.end, &map, window, cx);
    let Some(((top, bottom), bounds)) = top.zip(bottom).zip(editor.last_bounds().copied()) else {
        return;
    };
    let highest = bounds.top() + bounds.size.height * 0.12;
    // The line at the foot takes some of the page.
    let missing = bottom - (bounds.bottom() - px(70.));
    if top.start < bounds.top() {
        editor.scroll_text_to_window_y(step.named_at, highest, cx);
    } else if missing > px(0.) && top.start > highest {
        let y = (top.start - missing).max(highest);
        editor.scroll_text_to_window_y(step.named_at, y, cx);
    }
}

/// Takes all covers away. What went wrong is remembered.
pub(crate) fn give_page_back(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(sheets) = editor.addon_mut::<Sheets>() else {
        return;
    };
    if sheets.covers.take().is_none() {
        return;
    }
    set_page_layer(editor, LayerOwner::Paper, None, cx);
    // An exam that has begun keeps other things off the page.
    if !suzuri_clock::is_under_way(editor) {
        hide_on_page(editor, Vec::new(), window, cx);
        lay_sheet_again(editor, window, cx);
    }
    cx.notify();
}

/// Whether the next sheet leaves the step empty, whatever is covered then.
fn remember(editor: &Editor, step: usize, is_asked_again: bool, cx: &App) {
    let Some((path, database)) = path(editor, cx).zip(SheetsDb::try_global(cx)) else {
        return;
    };
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let mark = covers(editor)
        .and_then(|covers| covers.steps.get(step))
        .and_then(|step| LineMark::at(&editor.text(cx), step.named_at.to_point(&snapshot).row));
    let Some(LineMark {
        line,
        before,
        heading,
        row,
    }) = mark
    else {
        return;
    };
    db::write_and_log(cx, move || async move {
        if is_asked_again {
            database.ask_again(path, line, before, heading, row).await
        } else {
            database.forget(path, line, before, heading).await
        }
    });
}

// --- Keys, and what happens to the note ---

pub(crate) fn register(
    editor: &mut Editor,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Vec<Subscription> {
    editor.register_addon(Sheets::default());
    let this = cx.entity();
    let weak_editor = cx.weak_entity();
    vec![
        cx.observe_in(&this, window, |editor, _, window, cx| {
            let is_free = is_reading(editor) && !suzuri_clock::is_under_way(editor);
            if covers(editor).is_some() && !is_free {
                give_page_back(editor, window, cx);
            }
        }),
        cx.subscribe_in(&this, window, |editor, _, event, window, cx| {
            if matches!(event, EditorEvent::BufferEdited) {
                // An edit in a second view is not yet a change on disk.
                // This view cannot write while it is reading.
                if is_reading(editor) || is_text_from_elsewhere(editor, cx) {
                    cover_anew(editor, window, cx);
                } else {
                    give_page_back(editor, window, cx);
                }
            }
        }),
        editor.register_action_renderer(move |editor, window, _| {
            if covers(editor).is_none() {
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
            on(TypeId::of::<UncoverNextStep>(), uncover_next, window);
            on(
                TypeId::of::<MineWentWrong>(),
                |editor, window, cx| cover_again(editor, window, cx),
                window,
            );
        }),
    ]
}

// --- Drawing ---

struct PaperLayer(WeakEntity<Editor>);

impl PageLayer for PaperLayer {
    fn keeps_from_view(&self, editor: &Editor) -> bool {
        covers(editor).is_some_and(|covers| covers.steps.iter().any(|step| step.is_laid))
    }

    fn covered_ranges(&self, editor: &Editor) -> Vec<Range<Anchor>> {
        let steps = covers(editor).into_iter().flat_map(|covers| &covers.steps);
        steps
            .filter(|step| step.is_laid)
            .map(|step| step.working.clone())
            .collect()
    }

    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        let column = text_column(page, editor, window, cx);
        let formulas = formulas_on_page(editor, cx);
        let places = editor.update(cx, |editor, cx| places(editor, &formulas, page, window, cx));
        let Some(covers) = covers(editor.read(cx)) else {
            return LayerElements::default();
        };
        let mut over_page = div().size_full().relative().font(column.font(cx));
        for place in places {
            let is_moving = covers.moving == Some(place.step);
            let is_laid = covers.steps.get(place.step).is_some_and(|it| it.is_laid);
            if (is_laid || is_moving) && !place.is_in_quote {
                let cover = draw_cover(&place, column, page, cx)
                    .id(("suzuri-paper-cover", place.step))
                    .when(is_laid, |cover| {
                        let editor = self.0.clone();
                        let step = place.step;
                        cover.occlude().cursor_pointer().on_click(on_a_click(
                            move |_, window, cx| {
                                editor
                                    .update(cx, |editor, cx| uncover(editor, step, window, cx))
                                    .log_err();
                            },
                        ))
                    });
                over_page = over_page.child(if is_moving {
                    let id = SharedString::from(format!("paper-{}-{is_laid}", place.step));
                    cover
                        .with_animation(
                            ElementId::from(id),
                            Animation::new(FADE).with_easing(ease_out_quint()),
                            move |cover, passed| {
                                cover.opacity(if is_laid { passed } else { 1. - passed })
                            },
                        )
                        .into_any_element()
                } else {
                    cover.into_any_element()
                });
            }
            if covers.current == Some(place.step) {
                over_page = over_page.child(
                    div()
                        .absolute()
                        .left(column.left - px(20.))
                        .top(place.name.start)
                        .w(px(2.))
                        .h(place.name.end - place.name.start)
                        .rounded_full()
                        .bg(cx.theme().colors().text_accent),
                );
            }
        }
        LayerElements {
            over_page: Some(over_page.into_any_element()),
            foot: covers
                .line
                .map(|line| line_at_foot(line.text(), column, cx)),
        }
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        self.0
            .update(cx, |editor, cx| {
                let is_there = covers(editor).is_some();
                give_page_back(editor, window, cx);
                is_there
            })
            .log_err()
            .unwrap_or(false)
    }
}

/// Where a step stands, from the top of the page.
struct Place {
    step: usize,
    name: Range<Pixels>,
    /// What of the line that names it is working already: its height, and how far in it starts.
    beside_name: Option<(Range<Pixels>, Pixels)>,
    below: Range<Pixels>,
    /// The formulas of it that begin higher than `below`: in a derivation that is set like a page
    /// of a book they stand to the left of the line that names the step.
    beside_line: Vec<Bounds<Pixels>>,
    is_in_quote: bool,
}

fn places(
    editor: &mut Editor,
    formulas: &[FormulaOnPage],
    page: &TextOverlayContext,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Vec<Place> {
    let Some(steps) = covers(editor).map(|covers| covers.steps.clone()) else {
        return Vec::new();
    };
    let map = editor.display_snapshot(cx);
    let snapshot = map.buffer_snapshot();
    let page_top = page.text_bounds.top();
    let page_height = page.text_bounds.size.height;
    let mut places = Vec::new();
    for (index, step) in steps.into_iter().enumerate() {
        let rows = |editor: &Editor, at: Anchor, cx: &mut Context<Editor>| {
            let y = editor.window_y_of_text(at, &map, window, cx)?;
            Some(y.start - page_top..y.end - page_top)
        };
        let Some(((name, first), last)) = rows(editor, step.named_at, cx)
            .zip(rows(editor, step.working.start, cx))
            .zip(window_y_below(editor, step.working.end, &map, window, cx))
        else {
            continue;
        };
        let last = last - page_top;
        if last < px(0.) || name.start > page_height {
            continue;
        }
        let starts_in_line = snapshot
            .chars_at(step.working.start)
            .take_while(|character| *character != '\n')
            .any(|character| !character.is_whitespace());
        let beside_name = if starts_in_line && !step.is_in_quote {
            let start = map
                .point_to_display_point(step.working.start.to_point(snapshot), editor::Bias::Left);
            let snapshot = editor.snapshot(window, cx);
            let mut x_of = |point| {
                editor
                    .display_to_pixel_point(point, &snapshot, window, cx)
                    .map(|point| point.x)
            };
            let line = x_of(DisplayPoint::new(start.row(), 0));
            let indent = x_of(start).zip(line).map(|(x, line)| x - line);
            indent.map(|indent| (first.clone(), indent))
        } else {
            None
        };
        let working = step.working.to_offset(snapshot);
        let beside_line = formulas
            .iter()
            .filter(|formula| {
                let start = formula.range.start.to_offset(snapshot);
                working.start <= start && start < working.end && !step.is_in_quote
            })
            .map(|formula| formula.picture - page.text_bounds.origin)
            .filter(|picture| picture.top() < first.end)
            .collect();
        places.push(Place {
            step: index,
            name,
            beside_name,
            beside_line,
            below: first.end..last.max(first.end),
            is_in_quote: step.is_in_quote,
        });
    }
    places
}

fn draw_cover(place: &Place, column: TextColumn, page: &TextOverlayContext, cx: &App) -> gpui::Div {
    let paper = background(cx);
    let left = (column.left - AROUND_COVER).max(px(0.));
    let width = (column.width + AROUND_COVER * 2.).min(page.text_bounds.size.width - left);
    let rule = paper.blend(cx.theme().colors().editor_foreground.opacity(RULE_SHARE));
    let inset = column.left - left;
    let top = place
        .beside_name
        .as_ref()
        .map_or(place.below.start, |(line, _)| line.start);
    let mut cover = div()
        .debug_selector(|| COVER.into())
        .absolute()
        .left(left)
        .top(top)
        .w(width)
        .h(place.below.end - top + BELOW_LAST_LINE);
    if let Some((line, indent)) = &place.beside_name {
        cover = cover.child(
            div()
                .absolute()
                .left(inset + *indent)
                .right_0()
                .top_0()
                .h(line.end - line.start)
                .bg(paper),
        );
    }
    for picture in &place.beside_line {
        cover = cover.child(
            div()
                .debug_selector(|| FORMULA_COVER.into())
                .absolute()
                .left_0()
                .top(picture.top() - top)
                .w(picture.right() - left)
                .h(place.below.start - picture.top())
                .bg(paper),
        );
    }
    let height = place.below.end - place.below.start;
    let count = (height / BETWEEN_RULES).floor() as usize;
    cover.child(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(height + BELOW_LAST_LINE)
            .bg(paper)
            .children((0..count).map(|index| {
                div()
                    .absolute()
                    .left(inset)
                    .right(inset)
                    .bottom(BELOW_LAST_LINE + BETWEEN_RULES * index as f32)
                    .h(px(1.))
                    .bg(rule)
            })),
    )
}

fn line_at_foot(text: &str, column: TextColumn, cx: &App) -> AnyElement {
    div()
        .debug_selector(|| LINE.into())
        .w_full()
        .pl(column.left)
        .pr(column.left.min(px(24.)))
        .pt_2()
        .pb_4()
        .bg(background(cx))
        .font(column.font(cx))
        .child(line_of_keys(text, cx))
        .into_any_element()
}
