//! The line itself: the field, what stands under it, and its keys. It is a modal without a box, so
//! that no key reaches the note, and is drawn into the room that opens in the page.

mod draw;
mod find;
mod go;
mod keys;

use self::draw::has_margin;
use self::draw::whence_size;

use std::{
    cell::Cell,
    ops::Range,
    path::Path,
    rc::Rc,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use collections::{HashMap, HashSet};
use editor::{
    Editor, EditorEvent, HighlightKey,
    actions::{MovePageDown, MovePageUp},
    scroll::Autoscroll,
};
use fs::Fs;
use gpui::{
    AnyElement, App, AppContext, AvailableSpace, Bounds, ContentMask, Context, DismissEvent,
    Entity, EntityId, EventEmitter, FocusHandle, Focusable, Font, FontStyle, FontWeight,
    HighlightStyle, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, Point, Render,
    ScrollEvent, SharedString, StatefulInteractiveElement, Styled, StyledText, Subscription, Task,
    TaskExt, TextAlign, TextRun, TextStyleRefinement, WeakEntity, Window, canvas, div, fill, point,
    px, size,
};
use markdown_live_preview::{
    NoteCovers, PieceFormulas, PieceInk, TextColumn, covered_in_any_view, covered_in_view,
    empty_column, folded_on_page, is_anything_covered, is_live_preview_enabled, on_a_click,
    text_is_covered, uncover_below,
};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset};
use project::ProjectPath;
use project_panel::ProjectPanel;
use ui::ActiveTheme;
use util::{ResultExt, rel_path::RelPath};
use workspace::{
    DismissDecision, ItemHandle, ModalView, OpenOptions, Workspace,
    notifications::{NotifyResultExt, NotifyTaskExt},
};
use zed_actions::editor::{MoveDown, MoveUp};

use crate::{
    course::{Asked, Course, Said},
    files::{Named, TypedPlace},
    glide::Glide,
    help,
    note::{Note, Part, parts},
    page::{OpenPage, before, go_to},
    reader::{CourseReader, is_note, open_file, path_of, reader_of},
    reply::Reply,
    row::{Foot, Press, Row, RowKey, Target, help_row, hints, said, visited_row, with_keys, words},
    wishes::{self, Deed, Granted, List, Outcome, Wish},
    words::words_of,
};

pub(crate) const QUESTION: &str = "the-line-question";
pub(crate) const ROW: &str = "the-line-row";
pub(crate) const CHOSEN_ROW: &str = "the-line-chosen";
pub(crate) const FOOT: &str = "the-line-foot";
pub(crate) const HINT: &str = "the-line-hint";
/// Where a row is from, written beside it or over it.
pub(crate) const WHENCE: &str = "the-line-whence";
pub(crate) const HELP_WORD: &str = "the-line-help-word";
pub(crate) const HELP_SENTENCE: &str = "the-line-help-sentence";
pub(crate) const HELP_KEY: &str = "the-line-help-key";
const PLACEHOLDER: &str = "Where to, or what?";

/// The letters of the question beside those of the note, and the height of its line.
const QUESTION_SIZE: f32 = 1.62;
const QUESTION_LINE: f32 = 1.24;
const ABOVE_QUESTION: Pixels = px(34.);
const ABOVE_ROWS: Pixels = px(34.);
const BETWEEN_PIECES: Pixels = px(30.);
const BETWEEN_WAYS: Pixels = px(11.);
const BETWEEN_HELP: Pixels = px(4.);
const BETWEEN_HELP_GROUPS: Pixels = px(14.);
const HELP_SENTENCE_GAP: Pixels = px(24.);
const HELP_KEY_GAP: Pixels = px(16.);
const ABOVE_FOOT: Pixels = px(24.);
const BELOW: Pixels = px(34.);
/// Before the next paragraph, which goes on under a wish.
const BELOW_WISH: Pixels = px(30.);
/// With less room beside the column, where a piece comes from stands over it.
const LEAST_MARGIN: Pixels = px(170.);
const TO_MARGIN: Pixels = px(34.);
/// What is written in the margin keeps this far from the edge of the page.
const FROM_EDGE: Pixels = px(16.);

/// How much of the page is taken away while something is looked for.
const DIMMED: f32 = 0.74;

const OPENS: Duration = Duration::from_millis(340);
const QUESTION_WAITS: Duration = Duration::from_millis(160);
const QUESTION_COMES: Duration = Duration::from_millis(280);
const ROWS_MOVE: Duration = Duration::from_millis(260);
const ARRIVES: Duration = Duration::from_millis(450);
const LIGHT_STAYS: Duration = Duration::from_millis(1500);
const LIGHT_GOES: Duration = Duration::from_millis(700);
/// How long a word may be unfinished before something is said about it.
const PATIENCE: Duration = Duration::from_millis(500);
const EMPTY_ABOVE: Pixels = px(120.);
const FOOT_SIZE: f32 = 0.84;
const FOOT_LINE: f32 = 1.5;

const MOST_LETTERS: usize = 400;
const LAST_PLACES: usize = 4;
/// Pieces that are typeset beside those that are shown, for the next press of Down.
const TYPESET_AHEAD: usize = 8;

/// Where what was chosen opens.
#[derive(Clone, Copy, PartialEq)]
enum Opens {
    Here,
    /// At the right of the note, which stays.
    Beside,
}

enum Phase {
    Open,
    /// The page closes over the line.
    Leaving,
    /// What was found stays where it is, and its page comes in around it.
    Arriving {
        note: Entity<Editor>,
        place: Range<Anchor>,
        row: Option<Row>,
        y: Glide,
        at: Rc<Cell<Pixels>>,
        veil: Glide,
    },
    Over,
}

struct ShownWish {
    wish: &'static Wish,
    /// What is missing of its word.
    rest: String,
    /// Why nothing happens.
    nothing: Option<&'static str>,
}

struct RowGlide {
    /// From the end of the text over the line.
    y: Glide,
    shown: Glide,
}

#[derive(Clone, Copy)]
struct HelpLayout {
    sentence_x: Pixels,
    is_stacked: bool,
}

pub struct TheLine {
    workspace: WeakEntity<Workspace>,
    fs: Arc<dyn Fs>,
    page: Option<OpenPage>,
    /// What had the keys, if it was a pane at the side, such as the chat.
    side: Option<FocusHandle>,
    /// The file that is open, a note or not.
    here: Option<Arc<Path>>,
    input: Entity<Editor>,
    reader: Entity<CourseReader>,
    rows: Vec<Row>,
    /// The open note by the headings that show, with the count of its edits and the ranges it was
    /// read for, so that a long note is not read at every letter.
    in_part: Option<(usize, Vec<Range<usize>>, Arc<Note>)>,
    asked: Arc<Asked>,
    said: Option<Said>,
    chosen: usize,
    /// The offer of a new note is not chosen and Enter does nothing: Down chooses it.
    new_note_waits: bool,
    /// Down or Up was pressed onto that offer since the last letter was typed.
    new_note_chosen: bool,
    /// The first row that is shown.
    first: usize,
    /// How many are shown.
    fitting: usize,
    /// How far one of them is from the next, taken together.
    row_step: Pixels,
    /// What the wheel was turned and has not moved the rows yet.
    wheeled: Pixels,
    /// The wheel moved the rows, so the chosen one is one of those that show.
    choice_follows: bool,
    /// What may be told too early.
    waiting: Option<(Reply, Vec<Row>)>,
    /// Enter was pressed before there was an answer.
    is_confirmed: Option<Opens>,
    is_asking: bool,
    asking: Option<Task<()>>,
    /// What was chosen is being opened.
    going: Option<Task<()>>,
    wish: Option<ShownWish>,
    list: Option<List>,
    granted: Option<(Deed, Granted)>,
    /// What `? xyz` asked for when no entry matched it.
    help_missing: Option<String>,
    /// Why a help entry did nothing when Enter was pressed.
    help_notice: Option<&'static str>,
    formulas: PieceFormulas,
    phase: Phase,
    /// How far the page is open.
    height: Glide,
    /// Where the text over the line stands in the window.
    y: Glide,
    dimmed: Glide,
    question: Glide,
    row_glides: HashMap<RowKey, RowGlide>,
    /// The height that the page was given last.
    applied: f32,
    is_ticking: bool,
    is_over_reading: bool,
    measure_again: bool,
    _subscriptions: [Subscription; 4],
}

/// What one frame draws, each at its place in the window.
struct Drawing {
    veils: Vec<(Bounds<Pixels>, Hsla)>,
    /// Nothing is drawn outside of it.
    room: Bounds<Pixels>,
    elements: Vec<(AnyElement, Point<Pixels>)>,
}

/// Renames the open note or puts it in the trash, as the list of files does it.
fn change_file(
    workspace: &mut Workspace,
    deed: Deed,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(item) = workspace.active_item(cx) else {
        return;
    };
    let Some(place) = item.project_path(cx) else {
        return;
    };
    // The file list can only rename a file that already exists.
    if deed == wishes::RENAME && item.is_new_note(cx) && item.is_dirty(cx) {
        let save = workspace.save_active_item(workspace::SaveIntent::Save, window, cx);
        cx.spawn_in(window, async move |workspace, cx| {
            save.await?;
            workspace.update_in(cx, |workspace, window, cx| {
                if workspace
                    .active_item(cx)
                    .is_some_and(|active| active.item_id() == item.item_id())
                    && item.project_path(cx).as_ref() == Some(&place)
                    && !item.is_new_note(cx)
                    && !item.has_conflict(cx)
                    && !item.is_dirty(cx)
                {
                    change_file(workspace, deed, window, cx);
                }
            })?;
            anyhow::Ok(())
        })
        .detach_and_notify_err(cx.weak_entity(), window, cx);
        return;
    }
    let Some(files) = workspace.panel::<ProjectPanel>(cx) else {
        return;
    };
    let is_new_name = deed == wishes::RENAME;
    if is_new_name {
        workspace.open_panel::<ProjectPanel>(window, cx);
    }
    files.update(cx, |files, cx| {
        if !files.choose(&place, cx) {
            return;
        }
        if is_new_name {
            files.rename(&project_panel::Rename, window, cx);
        } else {
            files.ask_to_trash(window, cx);
        }
    });
}

pub fn empty_message(workspace: &Workspace, window: &Window, cx: &App) -> Option<AnyElement> {
    if workspace.panes().len() != 1
        || workspace.active_modal::<TheLine>(cx).is_some()
        || !suzuri_notes::is_folder_of_notes(workspace.project().read(cx), cx)
    {
        return None;
    }
    let open = crate::Open::default();
    let binding = window
        .highest_precedence_binding_for_action_in_context(&open, workspace.key_context(cx))
        .or_else(|| {
            // On Linux the menu gets the first chance at this key.
            cx.key_bindings()
                .borrow()
                .bindings_for_action(&open)
                .next_back()
                .cloned()
        })?;
    let key = help::key_text(&binding, cx.platform_info().is_mac());
    Some(
        div()
            .debug_selector(|| "the-empty-pane-words".into())
            .text_color(cx.theme().colors().text_muted)
            .child(format!("{key} finds a note"))
            .into_any_element(),
    )
}

pub fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let note = workspace
        .active_item_as::<Editor>(cx)
        .filter(|note| is_live_preview_enabled(note.read(cx), cx) || path_of(note, cx).is_some());
    // Leaving a field puts the caret beside it. Do that before drawing the Line,
    // so the old selection does not keep a formula open for one more frame.
    if let Some(note) = &note
        && note.read(cx).a_field_has_the_keys(window, cx)
        && note
            .update(cx, |editor, cx| {
                markdown_live_preview::leave_note_field(editor, window, cx)
            })
            .is_none()
    {
        return;
    }
    let here = open_file(workspace, cx);
    let reader = reader_of(workspace.project(), cx);
    let fs = workspace.app_state().fs.clone();
    let weak_workspace = cx.weak_entity();
    let is_at_side = workspace.all_docks().into_iter().any(|dock| {
        let panel = dock.read(cx).visible_panel();
        panel.is_some_and(|panel| panel.panel_focus_handle(cx).contains_focused(window, cx))
    });
    let side = window.focused(cx).filter(|_| is_at_side);
    workspace.toggle_modal(window, cx, |window, cx| {
        let mut line = TheLine::new(weak_workspace, note, here, reader, fs, window, cx);
        line.side = side;
        line
    });
}

impl TheLine {
    fn new(
        workspace: WeakEntity<Workspace>,
        note: Option<Entity<Editor>>,
        here: Option<Arc<Path>>,
        reader: Entity<CourseReader>,
        fs: Arc<dyn Fs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = Editor::single_line(window, cx);
            input.set_placeholder_text(PLACEHOLDER, window, cx);
            input
        });
        let page = note.and_then(|note| OpenPage::new(&note, window, cx));
        reader.update(cx, |reader, cx| reader.read_now(cx));
        let subscriptions = [
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &EditorEvent, window, cx| {
                    if matches!(event, EditorEvent::BufferEdited) {
                        this.typed(window, cx);
                    }
                },
            ),
            // Formulas that are ready, and the blinking of the cursor.
            cx.observe(&input, |_, _, cx| cx.notify()),
            // The notes may still be read while something is asked.
            cx.observe_in(&reader, window, |this, _, window, cx| {
                if this.going.is_none() {
                    this.ask(window, cx);
                }
            }),
            // An exam can begin in another window while the line is open. What is shown could quote
            // what is covered now.
            cx.observe_global_in::<NoteCovers>(window, |this, window, cx| {
                if matches!(this.phase, Phase::Open) {
                    this.ask_anew(window, cx);
                }
            }),
        ];
        if let Some(page) = &page {
            cx.observe_in(&page.note, window, |this, _, _, cx| {
                if matches!(this.phase, Phase::Open)
                    && let Some(page) = &mut this.page
                    && page.is_read(cx) != this.is_over_reading
                {
                    this.is_over_reading = page.is_read(cx);
                    page.follow(cx);
                    this.measure_again = true;
                    cx.notify();
                }
            })
            .detach();
        }
        let now = cx.background_executor().now();
        let y_before = page.as_ref().map_or(px(0.), |page| page.y_before);
        let formulas = PieceFormulas::new(input.downgrade());
        let mut this = Self {
            workspace,
            fs,
            side: None,
            here,
            input,
            reader,
            rows: Vec::new(),
            in_part: None,
            asked: Arc::default(),
            said: None,
            chosen: 0,
            new_note_waits: false,
            new_note_chosen: false,
            first: 0,
            fitting: 0,
            row_step: px(0.),
            wheeled: px(0.),
            choice_follows: false,
            waiting: None,
            is_confirmed: None,
            is_asking: false,
            asking: None,
            going: None,
            wish: None,
            list: None,
            granted: None,
            help_missing: None,
            help_notice: None,
            formulas,
            phase: Phase::Open,
            height: Glide::at(0., now),
            y: Glide::at(y_before.into(), now),
            dimmed: Glide::at(0., now),
            question: Glide::at(0., now),
            row_glides: HashMap::default(),
            applied: 0.,
            is_ticking: false,
            measure_again: false,
            is_over_reading: page.as_ref().is_some_and(|page| page.is_read(cx)),
            _subscriptions: subscriptions,
            page,
        };
        let motion = |lasts| this.motion(lasts, cx);
        let (opens, comes) = (motion(OPENS), motion(QUESTION_COMES));
        if let Some(page) = &this.page {
            this.y.go(page.y_open.into(), now, opens);
        }
        this.dimmed.go(DIMMED, now, opens);
        this.question.go_after(QUESTION_WAITS, 1., now, comes);
        this.show_last_places(cx);
        this.tick_soon(window, cx);
        this
    }

    /// None for those who asked their computer for less of it.
    fn motion(&self, lasts: Duration, cx: &App) -> Duration {
        if cx.reduce_motion() {
            Duration::ZERO
        } else {
            lasts
        }
    }

    // --- Going away ---

    /// Closes the page over the line, and leaves everything as it was.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self
            .page
            .as_ref()
            .filter(|_| matches!(self.phase, Phase::Open))
        else {
            self.end(window, cx);
            return;
        };
        let now = cx.background_executor().now();
        let lasts = self.motion(OPENS, cx);
        // Keys that follow at once are for the note.
        page.focus(window, cx);
        self.y.go(page.y_before.into(), now, lasts);
        self.height.go(0., now, lasts);
        self.dimmed.go(0., now, lasts);
        self.asking = None;
        self.going = None;
        self.phase = Phase::Leaving;
        if lasts.is_zero() {
            self.end(window, cx);
        } else {
            self.tick_soon(window, cx);
            cx.notify();
        }
    }

    fn end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The modal would otherwise give the keys back to the side pane it came from.
        if self.input.focus_handle(cx).is_focused(window)
            && let Some(page) = &self.page
        {
            page.focus(window, cx);
        }
        self.put_back(window, cx);
        cx.emit(DismissEvent);
    }

    /// Leaves the note as it was found. Does nothing the second time.
    fn put_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.take_back(window, cx);
        self.asking = None;
        self.going = None;
        self.formulas.show([], cx);
        let phase = std::mem::replace(&mut self.phase, Phase::Over);
        if let Some(page) = &self.page {
            match phase {
                Phase::Open | Phase::Leaving => page.put_back(window, cx),
                Phase::Arriving { .. } | Phase::Over => {}
            }
        }
    }

    // --- Motion ---

    /// A change of look has its own new text size. Measure the Line once
    /// and give its existing animation a goal in the new coordinates.
    fn stay_under_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draw(window, cx);
        let now = cx.background_executor().now();
        self.height = Glide::at(self.height.goal(), now);
        self.y = Glide::at(self.y.goal(), now);
        self.applied = self.height.goal();
        if let Some(page) = &self.page {
            page.open(px(self.applied), px(self.y.goal()), cx);
        }
    }

    fn tick_soon(&mut self, window: &Window, cx: &Context<Self>) {
        if self.is_ticking {
            return;
        }
        self.is_ticking = true;
        let this = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            // It may be closed by now.
            this.update(cx, |this, cx| this.tick(window, cx)).ok();
        });
    }

    /// Moves the page. Nothing runs once all is at its place.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_ticking = false;
        let now = cx.background_executor().now();
        let is_moving = match &self.phase {
            Phase::Open | Phase::Leaving => {
                if let Some(page) = &self.page {
                    let (height, y) = (self.height.value(now), self.y.value(now));
                    page.open(px(height), px(y), cx);
                    self.applied = height;
                } else {
                    self.applied = self.height.goal();
                }
                let rows = self.row_glides.values();
                let glides = rows.flat_map(|row| [row.y, row.shown]);
                let glides = glides.chain([self.height, self.y, self.dimmed, self.question]);
                glides.into_iter().any(|glide| !glide.is_over(now))
            }
            Phase::Arriving { at, y, veil, .. } => {
                at.set(px(y.value(now)));
                !y.is_over(now) || !veil.is_over(now)
            }
            Phase::Over => return,
        };
        cx.notify();
        if is_moving {
            self.tick_soon(window, cx);
        } else if !matches!(self.phase, Phase::Open) {
            self.end(window, cx);
        }
    }
}

/// What the page keeps from the student now: what is folded on it, and what is covered.
pub(crate) fn hidden_in_view(view: &Entity<Editor>, cx: &App) -> Vec<Range<usize>> {
    let view = view.read(cx);
    let mut hidden = covered_in_view(view, cx);
    hidden.extend(folded_on_page(view, cx).unwrap_or_default());
    hidden
}

impl EventEmitter<DismissEvent> for TheLine {}

impl ModalView for TheLine {
    fn on_before_dismiss(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DismissDecision {
        self.put_back(window, cx);
        DismissDecision::Dismiss(true)
    }
}

impl Focusable for TheLine {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

#[cfg(test)]
impl TheLine {
    pub(crate) fn help_items(&self) -> Vec<help::Item> {
        self.rows
            .iter()
            .filter_map(|row| match &row.target {
                Target::Help(item) => Some(item.clone()),
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
