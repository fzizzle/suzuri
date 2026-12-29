//! What is on the stand, and what its keys do.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use editor::{
    Editor, EditorEvent, SelectionEffects, TextOverlayContext, display_map::ToDisplayPoint as _,
    scroll::ScrollAnchor,
};
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable as _, KeyUpEvent, Pixels,
    Point, Subscription, Task, WeakEntity, Window,
};
use language::Selection;
use markdown_live_preview::{
    LayerElements, LayerOwner, LinkedFile, MeantBy, NoteCovers, PageLayer, RowLine, Thing,
    bounds_of, covered_from, find_linked_file, is_note_partly_off_page, leave_note_field,
    picture_source,
    reading::{is_reading, read, show_text},
    row_meant, set_layer_formulas, set_page_layer, thing_containing, thing_of_attention,
};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};
use util::ResultExt as _;
use workspace::{Toast, Workspace, notifications::NotificationId};

use crate::{
    book,
    draw::{Drawn, StepTexts},
    fit::Fit,
    motion::{Tween, UNSEEN},
    needs::{NeedKey, needs_for},
    steps::{Exercise, Figure, exercises},
};

/// How long Space is held before it shows the question; a shorter press goes on.
pub const HOLD: Duration = Duration::from_millis(220);

const FADE: Duration = Duration::from_millis(200);
const QUICK_FADE: Duration = Duration::from_millis(120);
const COME: Duration = Duration::from_millis(420);
const RISE: Duration = Duration::from_millis(330);
const GLIDE: Duration = Duration::from_millis(300);
const PAGE: Duration = Duration::from_millis(160);
const OPEN: Duration = Duration::from_millis(560);
/// How long a result takes to the side of the next step, and how long it is in
/// the way of what comes to the ledge.
const WALK: Duration = Duration::from_millis(1100);
const ON_LEDGE: Duration = Duration::from_millis(450);
/// The same for what comes to the side.
const UP_THE_SIDE: Duration = Duration::from_millis(700);
/// The part of its way after which it goes up; before that nothing at the side is
/// in its way.
pub(crate) const UP_FROM: f32 = 0.26;

/// How much of a step is uncovered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Shows {
    Task,
    Clue,
    Result,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub step: usize,
    pub shows: Shows,
    /// Which turn of a step that takes more than one, of what is said or of the result.
    pub leaf: usize,
}

/// What Space shows while it is held.
#[derive(Clone)]
pub(crate) enum Look {
    Question,
    Picture(PathBuf),
    /// A figure that only the page can draw: the page itself, open around it.
    Page(Thing),
}

/// What the key that goes on is doing, or the mouse on the words that say what it shows.
enum Space {
    Free,
    Down {
        _timer: Task<()>,
    },
    Looking,
    /// The mouse is held on the words. The key has no part in it.
    Pointing,
}

pub(crate) struct StepMotion {
    pub head: Tween,
    pub clue: Tween,
    pub result: Tween,
    /// The leaves it was last left at, and whether with its result.
    pub say_leaf: usize,
    pub result_leaf: usize,
    pub is_result: bool,
}

pub(crate) struct NeedMotion {
    pub key: NeedKey,
    pub show: Tween,
    /// Where it stands. `None` until it has been laid out.
    pub place: Option<[Tween; 2]>,
}

/// A result on its way to where the next step needs it.
pub(crate) struct Walk {
    pub key: NeedKey,
    pub gone: Tween,
}

pub(crate) struct Motion {
    /// The page under the stand going, and coming back.
    pub page: Tween,
    pub ledge: Tween,
    pub steps: Vec<StepMotion>,
    pub needs: Vec<NeedMotion>,
    /// When what goes at the side has gone, and what stays has moved up.
    pub side_is_clear: Instant,
    pub walks: Vec<Walk>,
    /// The new leaf coming.
    pub leaf: Tween,
    /// What gives way to the look.
    pub side: Tween,
    pub look: Tween,
}

pub(crate) struct Stand {
    pub editor: WeakEntity<Editor>,
    pub focus: FocusHandle,
    exercise: Exercise,
    pub texts: Vec<StepTexts>,
    pub question: Vec<Drawn>,
    pub pictures: HashMap<String, PathBuf>,
    pub at: Place,
    /// Where the reader was: the step, how far the page was scrolled, and where the
    /// heading of the step and the edge of the sheet were in the window.
    pub entry: Place,
    /// The stand was opened from a note that was being written.
    from_writing: bool,
    scroll: ScrollAnchor,
    selections: Arc<[Selection<Anchor>]>,
    pub head_was_at: Option<Point<Pixels>>,
    pub sheet_was_at: Option<Pixels>,
    space: Space,
    /// Stays while it fades.
    pub look: Option<Look>,
    /// Which one it is of those that Tab goes through.
    look_turn: usize,
    pub motion: Motion,
    pub fit: Option<Fit>,
    /// Where each result was last drawn in the window, on the ledge and at the side.
    pub on_ledge: Rc<RefCell<HashMap<NeedKey, Bounds<Pixels>>>>,
    pub at_side: Rc<RefCell<HashMap<NeedKey, Bounds<Pixels>>>>,
    /// The page is coming back.
    pub closing: Option<Task<()>>,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

pub(crate) fn open(
    workspace: &mut Workspace,
    note: &Entity<Editor>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    // Looking for a step must never select the table itself.
    let Some(at) = note.update(cx, |editor, cx| leave_note_field(editor, window, cx)) else {
        return;
    };
    let text = note.read(cx).buffer().read(cx).snapshot(cx).text();
    let exercises = exercises(&text);
    // Of a note that is being written, the step with the cursor is the one at work.
    let from_writing = !is_reading(note.read(cx));
    let at_cursor = if from_writing {
        step_at_cursor(note, at, &exercises, cx)
    } else {
        None
    };
    let Some((index, step)) = at_cursor.or_else(|| step_being_read(note, &exercises, window, cx))
    else {
        let id = NotificationId::Named("the-stand".into());
        let toast = Toast::new(id, "This note has no numbered steps to put on the stand.");
        workspace.show_toast(toast.autohide(), cx);
        return;
    };
    // The stand lies on a page.
    if from_writing {
        note.update(cx, |editor, cx| read(editor, window, cx));
        if !is_reading(note.read(cx)) {
            return;
        }
    }
    markdown_live_preview::prepare_for_study(note, window, cx);
    let stand = cx.new(|cx| {
        Stand::new(
            note,
            text,
            exercises,
            (index, step),
            from_writing,
            window,
            cx,
        )
    });
    let focus = stand.read(cx).focus.clone();
    note.update(cx, |editor, cx| {
        let layer = Rc::new(StandLayer(stand.clone()));
        set_page_layer(editor, LayerOwner::Stand, Some(layer), cx);
    });
    stand.update(cx, |stand, cx| stand.ask_for_formulas(cx));
    window.focus(&focus, cx);
}

/// The step in whose text the cursor stands.
fn step_at_cursor(
    note: &Entity<Editor>,
    cursor: Anchor,
    exercises: &[Exercise],
    cx: &App,
) -> Option<(usize, usize)> {
    let editor = note.read(cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    // At the very end of the note it is still in the last step.
    let last = snapshot.len().0.saturating_sub(1);
    let cursor = cursor.to_offset(&snapshot).0.min(last);
    exercises.iter().enumerate().find_map(|(index, exercise)| {
        let mut steps = exercise.steps.iter();
        let step = steps.position(|step| step.range.contains(&cursor))?;
        Some((index, step))
    })
}

/// The step of the chosen row, else the first step the sheet lies on, else the one with what is
/// selected, else the row under the pointer, else the first that begins in the upper half of the
/// window, or the one that fills it.
fn step_being_read(
    note: &Entity<Editor>,
    exercises: &[Exercise],
    window: &mut Window,
    cx: &mut App,
) -> Option<(usize, usize)> {
    let steps = exercises
        .iter()
        .enumerate()
        .flat_map(|(index, exercise)| {
            let steps = exercise.steps.iter().enumerate();
            steps.map(move |(step, read)| ((index, step), read))
        })
        .collect::<Vec<_>>();
    // Which row is meant cannot be asked while the editor is in an update.
    let meant = row_meant(note, window, cx);
    let selected = thing_of_attention(note, cx);
    note.update(cx, |editor, cx| {
        let map = editor.display_snapshot(cx);
        let snapshot = map.buffer_snapshot();
        let step_of = |thing: &Thing| {
            let start = thing.range.start.to_offset(snapshot).0;
            steps
                .iter()
                .find(|(_, step)| step.range.contains(&start))
                .map(|(which, _)| *which)
        };
        if let Some(meant) = meant.as_ref().filter(|meant| meant.by == MeantBy::Choice)
            && let Some(step) = step_of(&meant.row)
        {
            return Some(step);
        }
        let covered = covered_from(editor, cx).map(|point| point.to_offset(snapshot).0);
        if let Some(from) = covered
            && let Some(step) = steps.iter().find(|(_, step)| from <= step.worked_at)
        {
            return Some(step.0);
        }
        if let Some(thing) = selected
            && let Some(step) = step_of(&thing)
        {
            return Some(step);
        }
        if let Some(meant) = meant.as_ref().filter(|meant| meant.by == MeantBy::Pointer)
            && let Some(step) = step_of(&meant.row)
        {
            return Some(step);
        }
        let bounds = *editor.last_bounds()?;
        let mut top_of = |place: usize| {
            let place = snapshot.anchor_after(MultiBufferOffset(place));
            Some(editor.window_y_of_text(place, &map, window, cx)?.start)
        };
        let tops = steps
            .iter()
            .map(|(_, step)| top_of(step.range.start))
            .collect::<Vec<_>>();
        let upper_half = bounds.top()..bounds.center().y;
        let is_in_sight = |top: &Option<Pixels>| top.is_some_and(|top| upper_half.contains(&top));
        let index = tops.iter().position(is_in_sight).or_else(|| {
            let is_above = |top: &Option<Pixels>| top.is_some_and(|top| top < upper_half.start);
            let above = tops.iter().rposition(is_above)?;
            let end = top_of(steps[above].1.range.end)?;
            // Another exercise may have begun since.
            Some(if end < bounds.top() { above + 1 } else { above })
        });
        let step = steps.get(index.unwrap_or(0)).or_else(|| steps.last())?;
        Some(step.0)
    })
}

impl Stand {
    fn new(
        note: &Entity<Editor>,
        text: String,
        exercises: Vec<Exercise>,
        (index, step): (usize, usize),
        from_writing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut exercise = exercises[index].clone();
        // Both linked pictures and drawings on the page obey the sheet.
        // Leave worked figures alone: the reader asks for those explicitly.
        if let Some(from) = note.update(cx, |editor, cx| {
            let from = covered_from(editor, cx)?;
            Some(from.to_offset(&editor.buffer().read(cx).snapshot(cx)).0)
        }) {
            exercise
                .question_figure
                .take_if(|figure| figure.range.end > from);
            for step in &mut exercise.steps {
                step.figure.take_if(|figure| figure.range.end > from);
            }
        }
        let now = cx.background_executor().now();
        let focus = cx.focus_handle();
        let editor_focus = note.focus_handle(cx);
        let buffer = note.read(cx).buffer().clone();
        let subscriptions = vec![
            // Another text than the one the steps were found in.
            cx.subscribe_in(note, window, |stand, _, event: &EditorEvent, window, cx| {
                if matches!(event, EditorEvent::BufferEdited) {
                    stand.put_away(window, cx);
                }
            }),
            cx.subscribe_in(&buffer, window, |stand, _, event, window, cx| {
                if matches!(event, multi_buffer::Event::Reloaded) {
                    stand.put_away(window, cx);
                }
            }),
            // The stand reads the whole note, so it goes once a part is covered, also in another
            // window or by Good Night.
            cx.observe_global_in::<NoteCovers>(window, |stand, window, cx| {
                let note = stand.editor.upgrade();
                if note.is_some_and(|note| is_note_partly_off_page(&note, cx)) {
                    stand.put_away(window, cx);
                }
            }),
            // Coming back to the note is coming back to the stand on it.
            cx.on_focus(&editor_focus, window, |stand, window, cx| {
                if stand.closing.is_none() {
                    window.focus(&stand.focus, cx);
                }
            }),
            // Another window gets to hear that Space was let go.
            cx.observe_window_activation(window, |stand, window, cx| {
                if !window.is_window_active() {
                    stand.space = Space::Free;
                    stand.end_look(window, cx);
                }
            }),
        ];
        // From writing there is no place on a page to come from, and none of the page is to
        // show on the way.
        let (head_was_at, sheet_was_at) = if from_writing {
            (None, None)
        } else {
            Self::on_page(note, &exercise, step, window, cx)
        };
        let mut tasks = vec![Self::keep_screen_on(cx)];
        tasks.extend(Self::read_second_file(note, text, exercises, index, cx));
        tasks.extend(Self::find_pictures(note, &exercise, cx));
        let entry = Place {
            step,
            shows: Shows::Task,
            leaf: 0,
        };
        let unseen = Tween::still(0., now);
        let mut stand = Self {
            editor: note.downgrade(),
            focus,
            texts: exercise.steps.iter().map(StepTexts::new).collect(),
            question: exercise.question.iter().map(Drawn::new).collect(),
            pictures: HashMap::new(),
            at: entry,
            entry,
            from_writing,
            scroll: note.update(cx, |editor, cx| {
                let map = editor.display_snapshot(cx);
                editor.scroll_manager.native_anchor(&map, cx)
            }),
            selections: note.read(cx).selections.disjoint_anchors_arc(),
            head_was_at,
            sheet_was_at,
            space: Space::Free,
            look: None,
            look_turn: 0,
            motion: Motion {
                page: unseen,
                ledge: unseen,
                steps: exercise
                    .steps
                    .iter()
                    .map(|_| StepMotion {
                        head: unseen,
                        clue: unseen,
                        result: unseen,
                        say_leaf: 0,
                        result_leaf: 0,
                        is_result: false,
                    })
                    .collect(),
                needs: Vec::new(),
                side_is_clear: now,
                walks: Vec::new(),
                leaf: Tween::still(1., now),
                side: Tween::still(1., now),
                look: unseen,
            },
            exercise,
            fit: None,
            on_ledge: Rc::default(),
            at_side: Rc::default(),
            closing: None,
            _tasks: tasks,
            _subscriptions: subscriptions,
        };
        let motion = &mut stand.motion;
        let cover = if from_writing {
            Duration::ZERO
        } else {
            lasting(PAGE, cx)
        };
        motion.page.go(1., now, cover, now);
        motion.ledge.go(1., now, lasting(OPEN, cx), now);
        let begins = now + lasting(PAGE / 2, cx);
        motion.steps[step]
            .head
            .go(1., begins, lasting(OPEN, cx), now);
        stand
    }

    /// Where the heading of the step and the edge of the sheet are now.
    fn on_page(
        note: &Entity<Editor>,
        exercise: &Exercise,
        step: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> (Option<Point<Pixels>>, Option<Pixels>) {
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let start = MultiBufferOffset(exercise.steps[step].range.start);
        let start = snapshot.anchor_after(start);
        let head = thing_containing(note, start..start, cx)
            .and_then(|thing| bounds_of(note, &thing, cx))
            .map(|bounds| bounds.origin);
        let sheet = note.update(cx, |editor, cx| {
            let from = snapshot.anchor_after(covered_from(editor, cx)?);
            let map = editor.display_snapshot(cx);
            Some(editor.window_y_of_text(from, &map, window, cx)?.start)
        });
        (head, sheet)
    }

    fn keep_screen_on(cx: &mut Context<Self>) -> Task<()> {
        let asked = cx.prevent_idle_sleep("The stand is read from a distance");
        cx.spawn(async move |_, _| {
            // Not every system can; then the screen does what it always does.
            let _guard = asked.await.log_err();
            std::future::pending::<()>().await;
        })
    }

    fn read_second_file(
        note: &Entity<Editor>,
        text: String,
        exercises: Vec<Exercise>,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        let editor = note.read(cx);
        let buffer = editor.buffer().read(cx).as_singleton()?;
        let path = buffer.read(cx).file()?.as_local()?.abs_path(cx);
        let fs = editor.project()?.read(cx).fs().clone();
        let note = note.clone();
        Some(cx.spawn(async move |stand, cx| {
            // Most notes have none, and then the note says what it can.
            let file = fs.load(&suzuri_note_text::study_list_beside(&path)).await;
            let file = file.unwrap_or_default();
            let Ok(pictures) = stand.update(cx, |_, cx| book::find_pictures(&note, &file, cx))
            else {
                return;
            };
            let pictures = pictures.await;
            let needs = cx
                .background_spawn(async move {
                    needs_for(&text, &file, &exercises[index], &exercises, &pictures)
                })
                .await;
            stand
                .update(cx, |stand, cx| {
                    for (texts, needs) in stand.texts.iter_mut().zip(needs) {
                        texts.set_needs(needs, |file| picture_source(&note, file, cx));
                    }
                    stand.fit = None;
                    stand.ask_for_formulas(cx);
                    stand.turn(cx);
                })
                .log_err();
        }))
    }

    fn find_pictures(
        note: &Entity<Editor>,
        exercise: &Exercise,
        cx: &mut Context<Self>,
    ) -> Vec<Task<()>> {
        let mut names = exercise
            .steps
            .iter()
            .flat_map(|step| &step.worked)
            .filter_map(|piece| match &piece.kind {
                crate::steps::PieceKind::Figure(figure) => Some(figure),
                _ => None,
            })
            .chain(
                exercise
                    .steps
                    .iter()
                    .filter_map(|step| step.figure.as_ref()),
            )
            .chain(&exercise.question_figure)
            .filter_map(|figure| figure.picture.clone())
            .collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        names
            .into_iter()
            .map(|name| {
                let path = find_linked_file(note, LinkedFile::File(name.clone()), cx);
                cx.spawn(async move |stand, cx| {
                    if let Some(path) = path.await {
                        stand
                            .update(cx, |stand, cx| {
                                stand.pictures.insert(name, path);
                                stand.redraw(cx);
                            })
                            .log_err();
                    }
                })
            })
            .collect()
    }

    /// Has the preview keep what it has typeset, and typeset what the page does not show.
    fn ask_for_formulas(&self, cx: &mut Context<Self>) {
        let (texts, display) = self.formulas();
        self.editor
            .update(cx, |editor, cx| {
                set_layer_formulas(editor, LayerOwner::Stand, &texts, &display, cx);
                cx.notify();
            })
            .log_err();
    }

    pub fn redraw(&self, cx: &mut Context<Self>) {
        self.editor.update(cx, |_, cx| cx.notify()).log_err();
    }

    // --- Keys ---

    pub fn space_down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() || !matches!(self.space, Space::Free) {
            return;
        }
        let timer = cx.spawn_in(window, async move |stand, cx| {
            cx.background_executor().timer(HOLD).await;
            stand
                .update_in(cx, |stand, window, cx| {
                    stand.look_while(Space::Looking, window, cx);
                })
                .log_err();
        });
        self.space = Space::Down { _timer: timer };
    }

    pub fn key_up(&mut self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "space" || matches!(self.space, Space::Pointing) {
            return;
        }
        match std::mem::replace(&mut self.space, Space::Free) {
            Space::Free | Space::Pointing => {}
            Space::Down { .. } => self.go_on(window, cx),
            Space::Looking => self.end_look(window, cx),
        }
    }

    fn look_while(&mut self, held: Space, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(look) = self.looks(cx).into_iter().next() {
            self.space = held;
            self.look_turn = 0;
            self.show(look, window, cx);
        }
    }

    /// The mouse went down on the words that say what Space shows. A press there can only
    /// mean that, so it does not wait as the key does.
    pub fn point_at_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_none() && matches!(self.space, Space::Free) {
            self.look_while(Space::Pointing, window, cx);
        }
    }

    /// The mouse was let go, wherever it was by then.
    pub fn mouse_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.space, Space::Pointing) {
            self.space = Space::Free;
            self.end_look(window, cx);
        }
    }

    /// The number of turns of a step, before its result is asked for or with it.
    pub fn leaves(&self, step: usize, shows: Shows) -> usize {
        let fit = self.fit.as_ref().and_then(|fit| fit.steps.get(step));
        fit.map_or(1, |fit| match shows {
            Shows::Result => fit.result_leaves.len(),
            Shows::Task | Shows::Clue => fit.say_leaves.len(),
        })
    }

    pub fn click(&mut self, clue: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() || !matches!(self.space, Space::Free) {
            return;
        }
        if clue {
            self.at.leaf = self.leaves(self.at.step, Shows::Task).saturating_sub(1);
        }
        self.go_on(window, cx);
    }

    /// The words at the foot tell the reader when the next click returns to the note.
    pub fn next_place(&self) -> Option<Place> {
        let Place { step, shows, leaf } = self.at;
        let texts = &self.texts[step];
        if shows != Shows::Clue && leaf + 1 < self.leaves(step, shows) {
            Some(Place {
                leaf: leaf + 1,
                ..self.at
            })
        } else if shows == Shows::Task && texts.clue.is_some() {
            Some(Place {
                shows: Shows::Clue,
                ..self.at
            })
        } else if shows != Shows::Result && !texts.worked.is_empty() {
            Some(Place {
                step,
                shows: Shows::Result,
                leaf: 0,
            })
        } else if step + 1 < self.texts.len() {
            Some(Place {
                step: step + 1,
                shows: Shows::Task,
                leaf: 0,
            })
        } else {
            None
        }
    }

    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = self.next_place() else {
            self.close(window, cx);
            return;
        };
        let before = self.at;
        if next.step != before.step {
            self.send_result_on(cx);
        }
        self.at = next;
        if next.step == before.step && next.shows == before.shows {
            self.turn_leaf(cx);
        } else {
            self.turn(cx);
        }
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        let Place { step, shows, leaf } = self.at;
        if shows != Shows::Clue && leaf > 0 {
            self.at.leaf -= 1;
            self.turn_leaf(cx);
            return;
        }
        let has_clue = self.texts[step].clue.is_some();
        self.at.shows = match shows {
            Shows::Result => {
                self.at.leaf = self.leaves(step, Shows::Task) - 1;
                if has_clue { Shows::Clue } else { Shows::Task }
            }
            Shows::Clue => Shows::Task,
            Shows::Task if step > 0 => {
                self.at.step -= 1;
                let before = &self.texts[step - 1];
                // One that only has its words is there once on the way back as well.
                let shows = match (before.worked.is_empty(), before.clue.is_some()) {
                    (false, _) => Shows::Result,
                    (true, true) => Shows::Clue,
                    (true, false) => Shows::Task,
                };
                self.at.leaf = self.leaves(step - 1, shows) - 1;
                shows
            }
            Shows::Task => return,
        };
        self.turn(cx);
    }

    fn turn_leaf(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.motion.leaf = Tween::still(0., now);
        self.motion.leaf.go(1., now, lasting(FADE, cx), now);
        self.turn(cx);
    }

    /// Covers the result. While Space is held it goes from the figure of the step to that of the
    /// question, to its words, and back.
    pub fn tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.space, Space::Looking | Space::Pointing) {
            let looks = self.looks(cx);
            if looks.len() > 1 {
                self.look_turn = (self.look_turn + 1) % looks.len();
                self.show(looks[self.look_turn].clone(), window, cx);
            }
            return;
        }
        self.at.shows = Shows::Task;
        self.at.leaf = 0;
        self.turn(cx);
    }

    // --- The look ---

    /// What Space shows first while it is held, in words.
    pub fn held(&self) -> Option<&'static str> {
        let own = &self.exercise.steps[self.at.step].figure;
        if own.is_some() || self.exercise.question_figure.is_some() {
            Some("the drawing")
        } else {
            (!self.question.is_empty()).then_some("the question")
        }
    }

    /// What there is to see while Space is held, in the order in which Tab brings it.
    fn looks(&self, cx: &mut App) -> Vec<Look> {
        let own = self.exercise.steps[self.at.step].figure.as_ref();
        let asked = self.exercise.question_figure.as_ref();
        let asked = asked.filter(|asked| {
            // The same drawing can stand in both places.
            own.is_none_or(|own| own.picture.is_none() || own.picture != asked.picture)
        });
        let figures = own.into_iter().chain(asked);
        let mut looks = figures
            .filter_map(|figure| self.figure(figure, cx))
            .collect::<Vec<_>>();
        if !self.question.is_empty() {
            looks.push(Look::Question);
        }
        looks
    }

    fn figure(&self, figure: &Figure, cx: &mut App) -> Option<Look> {
        let path = figure
            .picture
            .as_ref()
            .and_then(|name| self.pictures.get(name));
        match path {
            Some(path) => Some(Look::Picture(path.clone())),
            None => self.on_page_look(figure, cx),
        }
    }

    fn on_page_look(&self, figure: &Figure, cx: &mut App) -> Option<Look> {
        let editor = self.editor.upgrade()?;
        let snapshot = editor.read(cx).buffer().read(cx).snapshot(cx);
        let covered = editor.update(cx, |editor, cx| covered_from(editor, cx));
        if covered.is_some_and(|from| from.to_offset(&snapshot).0 <= figure.range.start) {
            return None;
        }
        let start = snapshot.anchor_after(MultiBufferOffset(figure.range.start));
        thing_containing(&editor, start..start, cx).map(Look::Page)
    }

    fn show(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) {
        if let Look::Page(thing) = &look {
            let start = thing.range.start;
            self.editor
                .update(cx, |editor, cx| {
                    let map = editor.display_snapshot(cx);
                    let row = start.to_display_point(&map).row();
                    let top = map.visual_y_for_row(f64::from(row.0)) - 2.;
                    let mut scroll = editor.scroll_position(cx);
                    scroll.y = map.row_for_visual_y(top.max(0.));
                    editor.set_scroll_position(scroll, window, cx);
                })
                .log_err();
        }
        let now = cx.background_executor().now();
        self.look = Some(look);
        let motion = &mut self.motion;
        motion.side.go(0., now, lasting(QUICK_FADE, cx), now);
        // Another look in the place of the one before begins anew.
        motion.look = Tween::still(0., now);
        let begins = motion.side.ends().max(now);
        motion.look.go(1., begins, lasting(FADE, cx), now);
        self.redraw(cx);
    }

    fn end_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let motion = &mut self.motion;
        motion.look.go(0., now, lasting(QUICK_FADE, cx), now);
        let begins = motion.look.ends().max(now);
        motion.side.go(1., begins, lasting(FADE, cx), now);
        if matches!(self.look, Some(Look::Page(_))) {
            self.look = None;
            self.scroll_back(window, cx);
        }
        self.redraw(cx);
    }

    fn scroll_back(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| {
                editor.set_scroll_anchor(self.scroll, window, cx);
            })
            .log_err();
    }

    // --- Movement ---

    /// The result goes over to the next step if that needs it.
    fn send_result_on(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let from = self.at.step;
        if self.at.shows != Shows::Result || cx.reduce_motion() {
            return;
        }
        let is_there = |key: &NeedKey| {
            let need = self.motion.needs.iter().find(|need| need.key == *key);
            need.is_some_and(|need| need.show.at(now) >= UNSEEN)
        };
        // Only what is on the leaf in sight can set off from it.
        let leaf = self.fit.as_ref().and_then(|fit| {
            let step = fit.steps.get(from)?;
            step.result_leaves.get(self.at.leaf)
        });
        let in_sight = leaf.map_or(0..0, |leaf| leaf.worked.clone());
        let walks = self.texts[from + 1]
            .needs
            .iter()
            // What waits for the result of that step does not go there before it.
            .filter(|need| !need.with_result)
            .map(|need| &need.key)
            .filter(|key| {
                matches!(key, NeedKey::Found(step, piece)
                    if *step == from && in_sight.contains(piece))
            })
            .filter(|key| self.on_ledge.borrow().contains_key(key) && !is_there(key))
            .map(|key| Walk {
                key: key.clone(),
                gone: Tween::still(0., now),
            })
            .collect::<Vec<_>>();
        self.motion.walks.extend(walks);
    }

    /// Has everything go from where it is to where it now belongs. What comes
    /// waits until what was in its place has gone.
    fn turn(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let [fade, quick, come, rise, glide, on_ledge, up_the_side] =
            [FADE, QUICK_FADE, COME, RISE, GLIDE, ON_LEDGE, UP_THE_SIDE]
                .map(|time| lasting(time, cx));
        let at = self.at;
        let motion = &mut self.motion;

        for walk in &mut motion.walks {
            let NeedKey::Found(from, _) = walk.key else {
                continue;
            };
            let to = if at.step > from { 1. } else { 0. };
            let way = (to - walk.gone.at(now)).abs();
            walk.gone.go_evenly(to, WALK.mul_f32(way), now);
        }

        let mut clear = now;
        for (index, step) in motion.steps.iter_mut().enumerate() {
            let is_here = index == at.step;
            for (thing, stays) in [
                (&mut step.head, is_here),
                (&mut step.clue, is_here && at.shows >= Shows::Clue),
                (&mut step.result, is_here && at.shows == Shows::Result),
            ] {
                if stays {
                    continue;
                }
                if thing.at(now) < UNSEEN {
                    *thing = Tween::still(0., now);
                } else {
                    thing.go(0., now, fade, now);
                }
                if !is_here {
                    clear = clear.max(thing.ends());
                }
            }
        }
        let is_walking_off = |walk: &&Walk| walk.gone.target() == 1. && walk.gone.moves(now);
        let clear_after = |time: Duration| {
            motion
                .walks
                .iter()
                .filter(is_walking_off)
                .map(|walk| walk.gone.begins() + time)
                .fold(clear, Instant::max)
        };
        let ledge_is_clear = clear_after(on_ledge);
        let walks_are_down = motion
            .walks
            .iter()
            .filter(|walk| walk.gone.target() == 0.)
            .map(|walk| now + WALK.mul_f32((walk.gone.at(now) - UP_FROM).max(0.)))
            .fold(now, Instant::max);
        let walks_are_by = clear_after(up_the_side).max(walks_are_down);
        let when = |thing: &Tween, clear: Instant| {
            if thing.at(now) < UNSEEN { clear } else { now }
        };
        let step = &mut motion.steps[at.step];
        step.is_result = at.shows == Shows::Result;
        if step.is_result {
            step.result_leaf = at.leaf;
        } else {
            step.say_leaf = at.leaf;
        }
        let begins = when(&step.head, clear);
        step.head.go(1., begins, come, now);
        if at.shows >= Shows::Clue && self.texts[at.step].clue.is_some() {
            let begins = when(&step.clue, clear);
            step.clue.go(1., begins, rise, now);
        }
        if at.shows == Shows::Result {
            let begins = when(&step.result, ledge_is_clear);
            step.result.go(1., begins, rise, now);
        }

        let wanted = self.texts[at.step]
            .needs
            .iter()
            .filter(|need| !need.with_result || at.shows == Shows::Result)
            .map(|need| &need.key)
            .collect::<Vec<_>>();
        let mut side_is_clear = now;
        let mut stays = false;
        for need in &mut motion.needs {
            if wanted.contains(&&need.key) {
                stays |= need.show.at(now) >= UNSEEN;
            } else if need.show.at(now) >= UNSEEN {
                need.show.go(0., now, quick, now);
                side_is_clear = side_is_clear.max(need.show.ends());
            } else {
                need.show = Tween::still(0., now);
            }
        }
        motion.side_is_clear = side_is_clear;
        let clear = walks_are_by.max(side_is_clear + if stays { glide } else { Duration::ZERO });
        for key in wanted {
            let index = motion.needs.iter().position(|need| need.key == *key);
            let index = index.unwrap_or_else(|| {
                motion.needs.push(NeedMotion {
                    key: key.clone(),
                    show: Tween::still(0., now),
                    place: None,
                });
                motion.needs.len() - 1
            });
            let need = &mut motion.needs[index];
            if motion.walks.iter().any(|walk| walk.key == *key) {
                // The walk itself brings it.
                need.show = Tween::still(1., now);
            } else {
                let begins = when(&need.show, clear);
                need.show.go(1., begins, come, now);
            }
        }
        self.redraw(cx);
    }

    /// Lets go of what has arrived, and sends what the step needs to its places.
    pub fn settle(&mut self, now: Instant, cx: &App) {
        let motion = &mut self.motion;
        motion.walks.retain(|walk| walk.gone.moves(now));
        if motion.look.target() == 0. && !motion.look.moves(now) {
            self.look = None;
        }
        if !motion.steps[self.entry.step].head.moves(now) {
            self.head_was_at = None;
        }
        let Some(fit) = &self.fit else {
            return;
        };
        let places = &fit.steps[self.at.step].needs;
        for (need, (place, _)) in self.texts[self.at.step].needs.iter().zip(places) {
            let Some(motion) = self
                .motion
                .needs
                .iter_mut()
                .find(|motion| motion.key == need.key)
            else {
                continue;
            };
            let place = [place.x, place.y].map(Pixels::as_f32);
            match &mut motion.place {
                Some(from) if motion.show.at(now) >= UNSEEN => {
                    for (from, to) in from.iter_mut().zip(place) {
                        let begins = self.motion.side_is_clear.max(now);
                        from.go(to, begins, lasting(GLIDE, cx), now);
                    }
                }
                _ => motion.place = Some(place.map(|to| Tween::still(to, now))),
            }
        }
    }

    /// The step nearest to this one that needs it, and its place there.
    pub fn find_need(&self, key: &NeedKey) -> Option<(usize, usize)> {
        let index = |step: usize| {
            let index = self.texts[step]
                .needs
                .iter()
                .position(|need| need.key == *key)?;
            Some((step, index))
        };
        let mut steps = (0..self.texts.len()).collect::<Vec<_>>();
        steps.sort_by_key(|step| step.abs_diff(self.at.step));
        steps.into_iter().find_map(index)
    }

    /// Whether anything is on its way, and with it whether there is a next frame.
    pub fn moves(&self, now: Instant) -> bool {
        let motion = &self.motion;
        let steps = motion.steps.iter();
        [
            &motion.page,
            &motion.ledge,
            &motion.leaf,
            &motion.side,
            &motion.look,
        ]
        .into_iter()
        .chain(steps.flat_map(|step| [&step.head, &step.clue, &step.result]))
        .chain(motion.walks.iter().map(|walk| &walk.gone))
        .chain(motion.needs.iter().flat_map(|need| {
            need.place
                .iter()
                .flatten()
                .chain(std::iter::once(&need.show))
        }))
        .any(|tween| tween.moves(now))
    }

    // --- The end ---

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() {
            return;
        }
        self.give_note_back(window, cx);
        let now = cx.background_executor().now();
        let page = lasting(PAGE, cx);
        self.motion.page.go(0., now, page, now);
        self.closing = Some(cx.spawn_in(window, async move |stand, cx| {
            if page > Duration::ZERO {
                cx.background_executor().timer(page).await;
            }
            stand.update(cx, |stand, cx| stand.take_off(cx)).log_err();
        }));
        self.redraw(cx);
    }

    /// At once, and without a sheet: the note is not the one that was opened.
    pub fn put_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_none() {
            self.closing = Some(Task::ready(()));
            self.give_note_back(window, cx);
        }
        self.take_off(cx);
    }

    /// With the place and the cursor where the reader left them, and with the keys.
    fn give_note_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Keys that are not the stand's own still move the cursor under it.
        self.editor
            .update(cx, |editor, cx| {
                if editor.selections.disjoint_anchors_arc() != self.selections {
                    let selections = self.selections.to_vec();
                    // By offsets: anchors in a folded part or a widget would select all of it.
                    editor.change_selections(SelectionEffects::no_scroll(), window, cx, |change| {
                        change.select(selections);
                    });
                }
            })
            .log_err();
        self.scroll_back(window, cx);
        // Going back to writing takes the cursor to what is in sight, so the page shows the
        // place where it was left.
        if self.from_writing {
            self.editor
                .update(cx, |editor, cx| {
                    let cursor = editor.selections.newest_anchor().head();
                    show_text(editor, cursor, window, cx);
                })
                .log_err();
        }
        self.space = Space::Free;
        if let Some(editor) = self.editor.upgrade()
            && self.focus.is_focused(window)
        {
            window.focus(&editor.focus_handle(cx), cx);
        }
    }

    fn take_off(&self, cx: &mut Context<Self>) {
        let editor = self.editor.clone();
        // The layer holds the stand.
        cx.defer(move |cx| {
            editor
                .update(cx, |editor, cx| {
                    set_page_layer(editor, LayerOwner::Stand, None, cx);
                })
                .log_err();
        });
    }
}

/// No time at all when the system is asked for less movement.
fn lasting(time: Duration, cx: &App) -> Duration {
    if cx.reduce_motion() {
        Duration::ZERO
    } else {
        time
    }
}

struct StandLayer(Entity<Stand>);

impl PageLayer for StandLayer {
    fn draw(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        if cx
            .try_global::<crate::KeptAway>()
            .is_some_and(|kept| (kept.0)(editor.read(cx)))
        {
            return LayerElements::default();
        }
        self.0
            .update(cx, |stand, cx| stand.draw(page, editor, window, cx))
            .unwrap_or_default()
    }

    fn row_line(&self, _cx: &App) -> RowLine {
        RowLine::Hidden
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) -> bool {
        self.0.update(cx, |stand, cx| {
            let is_open = stand.closing.is_none();
            // Another takes the page, and goes to its own place on it.
            stand.from_writing = false;
            stand.close(window, cx);
            is_open
        })
    }
}
