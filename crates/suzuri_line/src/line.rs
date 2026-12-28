//! The line itself: the field, what stands under it, and its keys. It is a modal without a box, so
//! that no key reaches the note, and is drawn into the room that opens in the page.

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
    AnyElement, App, AppContext as _, AvailableSpace, Bounds, ContentMask, Context, DismissEvent,
    Entity, EntityId, EventEmitter, FocusHandle, Focusable, Font, FontStyle, FontWeight,
    HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point,
    Render, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    Subscription, Task, TaskExt as _, TextAlign, TextRun, TextStyleRefinement, WeakEntity, Window,
    canvas, div, fill, point, px, size,
};
use markdown_live_preview::{
    PieceFormulas, PieceInk, TextColumn, covered_from, empty_column, folded_on_page,
    is_live_preview_enabled, is_partly_off_page, is_same_note, note_editors, on_a_click,
    ranges_kept_from_view, uncover_below,
};
use multi_buffer::{Anchor, MultiBufferOffset, ToOffset as _};
use project::ProjectPath;
use project_panel::ProjectPanel;
use ui::ActiveTheme as _;
use util::{ResultExt as _, rel_path::RelPath};
use workspace::{
    DismissDecision, ItemHandle, ModalView, OpenOptions, Workspace,
    notifications::{NotifyResultExt as _, NotifyTaskExt as _},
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
    /// The notes that answer nothing now, as they were when the rows were asked for.
    kept_off: KeptOff,
    /// The ranges covered in the open note now, if a part of it is kept off the page.
    kept_here: Option<Vec<Range<usize>>>,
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
    _subscriptions: [Subscription; 3],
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
        ];
        // An exam can begin in another window while the line is open.
        for note in note_editors(cx) {
            cx.observe_in(&note, window, |this, _, window, cx| {
                if matches!(this.phase, Phase::Open) {
                    if let Some(page) = &mut this.page
                        && page.is_read(cx) != this.is_over_reading
                    {
                        this.is_over_reading = page.is_read(cx);
                        page.follow(cx);
                        this.measure_again = true;
                        cx.notify();
                    }
                    this.ask_anew_if_kept_off_changed(window, cx);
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
            kept_off: KeptOff::default(),
            kept_here: None,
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

    // --- What is asked ---

    fn text(&self, cx: &App) -> String {
        let text = self.input.read(cx).text(cx);
        match text.char_indices().nth(MOST_LETTERS) {
            Some((end, _)) => text[..end].to_string(),
            None => text,
        }
    }

    fn typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Open) {
            return;
        }
        self.is_confirmed = None;
        self.going = None;
        self.waiting = None;
        self.help_notice = None;
        self.new_note_chosen = false;
        // The offer was chosen for the word as it was then.
        if self.is_new_note(self.chosen) {
            self.chosen = 0;
        }
        self.list = None;
        self.read_wish(window, cx);
        self.ask(window, cx);
        self.tick_soon(window, cx);
        cx.notify();
    }

    fn read_wish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.text(cx);
        if help::asked(&typed).is_some() {
            self.take_back(window, cx);
            self.wish = None;
            // The row that the shorter word began at was not chosen by hand.
            self.chosen = 0;
            self.first = 0;
            return;
        }
        let kept_off = notes_kept_off(cx);
        let kept_here = self.here_covered(cx);
        let course = self.searchable_course(&kept_off.paths, kept_here.as_deref(), cx);
        let files = self.reader.read(cx).files().clone();
        let unsaved = self.unsaved_names(&kept_off, cx);
        let note = self.page.as_ref().map(|page| page.note.clone());
        let read = wishes::read(
            &typed,
            note.is_some(),
            |start| {
                course.has_word_beginning(start)
                    || files.has_word_beginning(start)
                    || unsaved.iter().any(|(_, name)| {
                        let mut words = words_of(name).into_iter();
                        words.any(|(_, word)| word.starts_with(start))
                    })
            },
            |deed| wishes::is_possible(deed, note.as_ref(), window, cx),
        );
        let Some(read) = read else {
            self.take_back(window, cx);
            self.wish = help::exact_wish(&typed, cx).map(|wish| ShownWish {
                wish,
                rest: String::new(),
                nothing: help::why_not_wish(wish, note.as_ref(), window, cx),
            });
            return;
        };
        if let Deed::List(list) = read.wish.deed
            && read.rest.is_empty()
        {
            self.take_back(window, cx);
            self.wish = None;
            self.list = Some(list);
            self.chosen = 0;
            self.first = 0;
            return;
        }
        if let Some(shown) = &mut self.wish
            && std::ptr::eq(shown.wish, read.wish)
        {
            shown.rest = read.rest;
            return;
        }
        self.take_back(window, cx);
        self.wish = Some(ShownWish {
            wish: read.wish,
            rest: read.rest,
            nothing: wishes::hindrance(read.wish.deed, window, cx),
        });
        if wishes::is_quick(read.wish.deed) {
            self.grant(window, cx);
        }
    }

    fn grant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.wish else {
            return;
        };
        let deed = shown.wish.deed;
        let note = self.page.as_ref().map(|page| &page.note);
        let below = self.page.as_ref().map(|page| page.cover_from);
        match wishes::grant(deed, note, below, window, cx) {
            Outcome::Granted(granted) => self.granted = Some((deed, granted)),
            Outcome::Nothing(why) => shown.nothing = Some(why),
        }
    }

    fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, granted)) = self.granted.take() {
            granted.take_back(window, cx);
        }
    }

    /// Looks for an answer beside the window. What is shown stays until there is one.
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Open) {
            return;
        }
        let typed = self.text(cx);
        if let Some(rest) = help::asked(&typed) {
            let note = self.page.as_ref().map(|page| page.note.clone());
            let items = help::items(rest, note.as_ref(), window, cx);
            if !items.is_empty() {
                self.take_back(window, cx);
                self.wish = None;
                self.asking = None;
                self.is_asking = false;
                self.waiting = None;
                self.said = None;
                self.help_missing = None;
                let mut rows = if help::is_question(&typed) {
                    Vec::new()
                } else {
                    self.files_called(&typed, cx)
                };
                rows.extend(items.into_iter().map(help_row));
                self.set_rows(rows, cx);
                return;
            }
            if help::is_question(&typed) {
                self.take_back(window, cx);
                self.wish = None;
                self.asking = None;
                self.is_asking = false;
                self.waiting = None;
                self.said = None;
                self.help_notice = None;
                self.help_missing = Some(rest.to_string());
                self.set_rows(Vec::new(), cx);
                return;
            }
        }
        self.help_missing = None;
        self.help_notice = None;
        if let Some(list) = self.list {
            self.asking = None;
            self.is_asking = false;
            self.waiting = None;
            self.said = None;
            self.asked = Arc::default();
            self.kept_here = self.here_covered(cx);
            match list {
                List::Recent => self.show_last_places(cx),
                List::Contents => self.show_contents(cx),
            }
            return;
        }
        if typed.trim().is_empty() {
            self.asking = None;
            self.is_asking = false;
            self.show_last_places(cx);
            return;
        }
        let (kept_off, kept_here) = (notes_kept_off(cx), self.here_covered(cx));
        let mut known = self.reader.read(cx).known();
        known.course = self.searchable_course(&kept_off.paths, kept_here.as_deref(), cx);
        (self.kept_off, self.kept_here) = (kept_off, kept_here);
        let here = self
            .here
            .clone()
            .or_else(|| self.page.as_ref().and_then(|page| path_of(&page.note, cx)));
        let unsaved = self.unsaved_notes(&typed, cx);
        self.is_asking = true;
        self.asking = Some(cx.spawn_in(window, async move |this, cx| {
            let reply = cx
                .background_spawn(async move {
                    let mut reply = Reply::find(&typed, here.as_deref(), &known);
                    let mut rows = reply.rows();
                    if !unsaved.is_empty() {
                        if reply.answer.said.is_some() {
                            rows.clear();
                        }
                        reply.answer.said = None;
                        reply.answer.is_open = false;
                        rows.retain(|row| row.key != RowKey::NewNote);
                        // A note that has just this name is meant before one that begins so.
                        let named = rows.iter().take_while(|row| is_called(row, &typed));
                        let named = named.count();
                        rows.splice(named..named, unsaved);
                    }
                    (reply, rows)
                })
                .await;
            let is_open = reply.0.is_open();
            let shown = this.update_in(cx, |this, window, cx| {
                this.is_asking = false;
                if is_open && this.is_confirmed.is_none() {
                    this.show_names(&reply.0, cx);
                    this.waiting = Some(reply);
                } else {
                    this.show(reply, window, cx);
                }
            });
            if shown.is_err() || !is_open {
                return;
            }
            cx.background_executor().timer(PATIENCE).await;
            this.update_in(cx, |this, window, cx| {
                if let Some(reply) = this.waiting.take() {
                    this.show(reply, window, cx);
                }
            })
            .ok();
        }));
    }

    fn unsaved_notes(&self, typed: &str, cx: &App) -> Vec<Row> {
        let query = words_of(typed);
        if query.is_empty() {
            return Vec::new();
        }
        self.unsaved_names(&self.kept_off, cx)
            .into_iter()
            .filter(|(_, name)| {
                let words = words_of(name);
                query
                    .iter()
                    .all(|(_, part)| words.iter().any(|(_, word)| word.starts_with(part)))
            })
            .map(|(note, name)| crate::row::unsaved_row(note, &name))
            .collect()
    }

    /// The open notes that are not saved yet, each once and by its first words. Of two views the
    /// one in this column is meant.
    fn unsaved_names(&self, kept_off: &KeptOff, cx: &App) -> Vec<(EntityId, String)> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let mut seen = HashSet::default();
        let pane = workspace.active_pane().read(cx);
        pane.items_of_type::<Editor>()
            .chain(workspace.items_of_type::<Editor>(cx))
            .filter_map(|editor| {
                let buffer = editor.read(cx).buffer().read(cx).as_singleton()?;
                if kept_off.unsaved.contains(&buffer.entity_id())
                    || !seen.insert(buffer.entity_id())
                {
                    return None;
                }
                let buffer = buffer.read(cx);
                if buffer.file().is_some() || buffer.language()?.name() != "Markdown" {
                    return None;
                }
                let first = buffer
                    .chars_at(0)
                    .skip_while(|letter| letter.is_whitespace())
                    .take_while(|letter| *letter != '\n')
                    .take(500)
                    .collect::<String>();
                let name = suzuri_notes::name_from_line(&first)?;
                Some((editor.entity_id(), name))
            })
            .collect()
    }

    /// What has the name is there, whatever else is typed.
    fn show_names(&mut self, reply: &Reply, cx: &mut Context<Self>) {
        if !reply.names.is_empty() {
            self.said = None;
            self.set_rows(reply.name_rows().collect(), cx);
        }
    }

    fn show(
        &mut self,
        (reply, rows): (Reply, Vec<Row>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // An exam or cover may have begun or changed while this was asked.
        if notes_kept_off(cx) != self.kept_off || self.here_covered(cx) != self.kept_here {
            self.ask_anew(window, cx);
            return;
        }
        if rows.is_empty() && reply.is_nothing() {
            return;
        }
        self.said = reply.answer.said;
        self.asked = reply.answer.asked;
        self.set_rows(rows, cx);
        if let Some(opens) = self.is_confirmed.take()
            && self.said.is_none()
        {
            self.enter(0, opens, window, cx);
        }
    }

    fn set_rows(&mut self, mut rows: Vec<Row>, cx: &mut Context<Self>) {
        by_name_alone(&mut rows, &self.kept_off.paths);
        let chosen = self.rows.get(self.chosen).map(|row| &row.key);
        // A row that was chosen by hand stays so when the same is found again.
        let chosen = chosen
            .filter(|_| self.chosen > 0)
            .and_then(|chosen| rows.iter().position(|row| row.key == *chosen));
        // The help begins at the first thing that can be done now, and a list at its own first row.
        let typed = self.text(cx);
        let typed = help::asked(&typed).unwrap_or_default();
        let is_list = self.list.is_some()
            || rows
                .last()
                .is_some_and(|row| matches!(row.target, Target::Help(_)));
        let first_choice = || {
            rows.iter()
                .position(|row| match (&row.target, &row.key) {
                    // A word typed whole is meant, and says itself why it cannot be done.
                    (Target::Help(item), _) => {
                        item.why_not.is_none() || typed.eq_ignore_ascii_case(item.word)
                    }
                    (_, RowKey::File(_)) => !is_list,
                    _ => true,
                })
                .unwrap_or(0)
        };
        self.chosen = chosen.unwrap_or_else(first_choice);
        self.rows = rows;
        self.new_note_waits =
            !self.new_note_chosen && self.is_new_note(self.chosen) && self.should_wait_new_note(cx);
        self.first = self.first.min(self.chosen);
        self.typeset(cx);
        cx.notify();
    }

    fn is_new_note(&self, index: usize) -> bool {
        self.rows
            .get(index)
            .is_some_and(|row| row.key == RowKey::NewNote)
    }

    /// Whether one Enter may not make a note of what was typed: something is covered, so that it
    /// may be on the page, or it is a wish or a heading of the open note, or begins one.
    fn should_wait_new_note(&self, cx: &App) -> bool {
        let typed = self.text(cx);
        !self.kept_off.paths.is_empty()
            || !self.kept_off.unsaved.is_empty()
            || self.kept_here.is_some()
            || wishes::is_wish_or_prefix(&typed)
            // A note from outside the folder is not among what was read, so ask it itself.
            || self.page.as_ref().is_some_and(|page| {
                let text = page.note.read(cx).buffer().read(cx).snapshot(cx).text();
                begins_heading(&typed, &text)
            })
    }

    fn here_covered(&self, cx: &mut App) -> Option<Vec<Range<usize>>> {
        let note = &self.page.as_ref()?.note;
        here_covered(note, cx)
    }

    fn searchable_course(
        &mut self,
        kept_off: &HashSet<Arc<Path>>,
        kept_here: Option<&[Range<usize>]>,
        cx: &mut App,
    ) -> Course {
        let all = self.reader.update(cx, |reader, cx| reader.course_now(cx));
        let mut course = all.clone().without(kept_off);
        if let (Some(page), Some(covered)) = (&self.page, kept_here)
            && let Some(path) = path_of(&page.note, cx)
        {
            let buffer = page.note.read(cx).buffer().read(cx).snapshot(cx);
            let edits = buffer.edit_count();
            let known = self
                .in_part
                .as_ref()
                .filter(|(read_at, read_for, _)| *read_at == edits && read_for == covered);
            let note = match known {
                Some((_, _, note)) => note.clone(),
                None => {
                    let folder = all
                        .note(&path)
                        .map(|note| note.folder.clone())
                        .unwrap_or_default();
                    let text = buffer.text();
                    let note = Arc::new(Note::uncovered_headings(path, folder, &text, covered));
                    self.in_part = Some((edits, covered.to_vec(), note.clone()));
                    note
                }
            };
            course.put(note);
        }
        course
    }

    fn typeset(&mut self, cx: &mut Context<Self>) {
        let pieces = self
            .rows
            .iter()
            .skip(self.first)
            .take(TYPESET_AHEAD)
            .map(|row| &row.piece);
        self.formulas.show(pieces, cx);
    }

    fn show_contents(&mut self, cx: &mut Context<Self>) {
        self.kept_off = notes_kept_off(cx);
        let Some(page) = &self.page else {
            return;
        };
        let text = page.note.read(cx).buffer().read(cx).snapshot(cx).text();
        let covered = self.kept_here.as_deref().unwrap_or_default();
        let mut rows = self.files_called(&self.text(cx), cx);
        let headings = crate::note::headings(&text);
        rows.extend(headings.into_iter().filter_map(|heading| {
            let range = heading.range;
            if covered
                .iter()
                .any(|kept| kept.start < range.end && range.start < kept.end)
            {
                return None;
            }
            Some(crate::row::heading_row(
                range.start,
                text.get(heading.title)?,
                text.get(range)?,
            ))
        }));
        self.set_rows(rows, cx);
    }

    /// The notes that are called as a list of the line is. They stand over it, one Up away.
    fn files_called(&self, typed: &str, cx: &App) -> Vec<Row> {
        let known = self.reader.read(cx).known();
        let named = Named::new(typed);
        let found = known.files.find(&named, true, &known.recent);
        found
            .iter()
            .filter(|found| found.is_note && Some(&found.path) != self.here.as_ref())
            .map(|found| crate::row::file_row(found, &named))
            .filter(|row| is_called(row, typed))
            .collect()
    }

    /// With nothing asked, the way back is there.
    fn show_last_places(&mut self, cx: &mut Context<Self>) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.kept_off = notes_kept_off(cx);
        let reader = self.reader.read(cx);
        let files = reader.files();
        let recent = self.list == Some(List::Recent);
        let mut rows = Vec::new();
        if recent {
            rows = self.files_called(&self.text(cx), cx);
        }
        let visited = reader
            .visited()
            .iter()
            .filter(|visited| Some(&visited.path) != self.here.as_ref())
            .filter(|visited| !self.kept_off.paths.contains(&visited.path))
            .filter_map(|visited| {
                let file = files.get(&visited.path)?;
                (!recent || file.is_note).then(|| visited_row(visited, &file.name, now))
            })
            .take(if recent { usize::MAX } else { LAST_PLACES });
        rows.extend(visited);
        self.said = None;
        self.set_rows(rows, cx);
    }

    /// Takes away all that is shown if a note has been kept off a page since it was asked for,
    /// or is no longer, and asks again. Whether that was so.
    fn ask_anew_if_kept_off_changed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let has_changed =
            notes_kept_off(cx) != self.kept_off || self.here_covered(cx) != self.kept_here;
        if has_changed {
            self.ask_anew(window, cx);
        }
        has_changed
    }

    fn ask_anew(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kept_off = notes_kept_off(cx);
        self.kept_here = self.here_covered(cx);
        self.waiting = None;
        self.said = None;
        self.row_glides.clear();
        self.set_rows(Vec::new(), cx);
        cx.defer_in(window, Self::ask);
    }

    // --- Keys ---

    fn select_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.help_notice = None;
        if self.wish.is_some() {
            // Down goes on to what the notes have.
            if !self.rows.is_empty() {
                self.take_back(window, cx);
                self.wish = None;
            }
        } else {
            if !self.new_note_waits && self.chosen + 1 < self.rows.len() {
                self.chosen += 1;
            }
            self.choose_new_note();
        }
        self.tick_soon(window, cx);
        cx.notify();
    }

    fn select_previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.help_notice = None;
        self.chosen = self.chosen.saturating_sub(1);
        self.choose_new_note();
        self.first = self.first.min(self.chosen);
        self.typeset(cx);
        self.tick_soon(window, cx);
        cx.notify();
    }

    /// The offer of a new note is meant once an arrow has gone to it.
    fn choose_new_note(&mut self) {
        if self.is_new_note(self.chosen) {
            self.new_note_waits = false;
            self.new_note_chosen = true;
        }
    }

    fn move_down(&mut self, _: &MoveDown, window: &mut Window, cx: &mut Context<Self>) {
        self.select_next(window, cx);
    }

    fn move_up(&mut self, _: &MoveUp, window: &mut Window, cx: &mut Context<Self>) {
        self.select_previous(window, cx);
    }

    fn move_page(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() || self.wish.is_some() {
            return;
        }
        let count = self.fitting.max(1);
        let shift = |index: usize| {
            if down {
                index + count
            } else {
                index.saturating_sub(count)
            }
        };
        self.chosen = shift(self.chosen).min(self.rows.len() - 1);
        self.first = shift(self.first).min(self.rows.len().saturating_sub(count));
        self.help_notice = None;
        self.choose_new_note();
        self.typeset(cx);
        self.tick_soon(window, cx);
        cx.notify();
    }

    /// The rows go with the wheel, and the choice stays where it is as long as it shows.
    fn turn_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Open)
            || self.wish.is_some()
            || self.fitting == 0
            || self.row_step <= px(0.)
        {
            return;
        }
        self.wheeled += event.delta.pixel_delta(window.line_height()).y;
        let rows = (self.wheeled / self.row_step) as i32;
        if rows == 0 {
            return;
        }
        self.wheeled -= self.row_step * rows as f32;
        let count = rows.unsigned_abs() as usize;
        let last_first = self.rows.len().saturating_sub(self.fitting);
        let first = if rows > 0 {
            self.first.saturating_sub(count)
        } else {
            (self.first + count).min(last_first).max(self.first)
        };
        if first == self.first {
            self.wheeled = px(0.);
            return;
        }
        self.first = first;
        self.chosen = self.chosen.max(first);
        self.choice_follows = true;
        self.help_notice = None;
        self.typeset(cx);
        self.tick_soon(window, cx);
        cx.notify();
    }

    /// A click on a hint does what it says.
    fn press(&mut self, press: Press, window: &mut Window, cx: &mut Context<Self>) {
        match press {
            Press::Enter => self.confirm_in(Opens::Here, window, cx),
            Press::Escape => self.cancel(&menu::Cancel, window, cx),
            // The rest, and not only the next row.
            Press::Down if self.wish.is_none() && !self.new_note_waits => {
                self.move_page(true, window, cx)
            }
            Press::Down => self.select_next(window, cx),
            Press::Help => self
                .input
                .update(cx, |input, cx| input.set_text("?", window, cx)),
        }
    }

    fn menu_next(&mut self, _: &menu::SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        self.select_next(window, cx);
    }

    fn menu_previous(
        &mut self,
        _: &menu::SelectPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_previous(window, cx);
    }

    fn cancel(&mut self, _: &menu::Cancel, window: &mut Window, cx: &mut Context<Self>) {
        self.take_back(window, cx);
        self.leave(window, cx);
        // Nothing was chosen, so what is typed next is for whoever had the keys.
        if let Some(side) = &self.side {
            side.focus(window, cx);
        }
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_in(Opens::Here, window, cx);
    }

    fn confirm_beside(
        &mut self,
        _: &menu::SecondaryConfirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_in(Opens::Beside, window, cx);
    }

    fn confirm_in(&mut self, opens: Opens, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.phase, Phase::Open) {
            return;
        }
        if self.wish.is_some() {
            self.confirm_wish(window, cx);
            return;
        }
        if let Some(reply) = self.waiting.take() {
            // Enter says that the word is whole. What is not there is told, and not begun.
            let has_name = !reply.0.names.is_empty();
            self.show(reply, window, cx);
            if has_name {
                self.enter(self.chosen, opens, window, cx);
            }
            self.tick_soon(window, cx);
            return;
        }
        if self.is_asking {
            self.is_confirmed = Some(opens);
            return;
        }
        self.enter(self.chosen, opens, window, cx);
    }

    /// Goes where Enter leads, which is not to a new note that waits for Down.
    fn enter(&mut self, index: usize, opens: Opens, window: &mut Window, cx: &mut Context<Self>) {
        // A click has no key to let go of. Only Enter can stand in for holding Space.
        if let Some(Target::Help(item)) = self.rows.get(index).map(|row| &row.target)
            && matches!(item.entry, help::Entry::Hint(hint) if hint.action == "study::LookAtRow")
            && item.why_not.is_none()
            && let Some(page) = self.page.as_ref().filter(|page| page.has_choice())
        {
            let note = page.note.clone();
            self.end(window, cx);
            window.defer(cx, move |window, cx| {
                suzuri_study::hold_row(&note, window, cx);
            });
            return;
        }
        if !(self.new_note_waits && self.is_new_note(index)) {
            self.go(index, opens, window, cx);
        }
    }

    fn confirm_wish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.wish else {
            return;
        };
        let deed = shown.wish.deed;
        if (deed == wishes::RENAME || deed == wishes::DELETE) && shown.nothing.is_none() {
            // The file can disappear between typing the command and pressing Enter.
            shown.nothing = wishes::hindrance(deed, window, cx);
            cx.notify();
        }
        if shown.nothing.is_some() {
            // The next words are meant for the name field, never the note.
            if deed != wishes::RENAME {
                self.leave(window, cx);
            }
        } else if let Some((deed, granted)) = self.granted.take() {
            granted.keep(deed, self.fs.clone(), cx);
            if let Some(page) = &mut self.page {
                page.is_laid_out_anew |= matches!(deed, Deed::Letters(_) | Deed::Width(_));
                if deed == Deed::Cover {
                    page.forget_choice();
                }
            }
            self.leave(window, cx);
        } else if matches!(deed, Deed::List(_)) {
            let word = shown.wish.phrases.first().copied().unwrap_or_default();
            self.input
                .update(cx, |input, cx| input.set_text(word, window, cx));
        } else if wishes::is_seen(deed) {
            // Keep the preview until Enter or Escape. A new command
            // replaces the old one instead of becoming a new note name.
            self.grant(window, cx);
            if matches!(deed, Deed::Letters(_) | Deed::Width(_)) {
                self.input.update(cx, |input, cx| {
                    input.select_all(&editor::actions::SelectAll, window, cx)
                });
            }
            self.tick_soon(window, cx);
            cx.notify();
        } else if deed == Deed::Uncover {
            if let Some(page) = &self.page {
                page.note.update(cx, |note, cx| {
                    uncover_below(note, window, cx);
                });
            }
            self.leave(window, cx);
        } else {
            self.do_command(deed, window, cx);
        }
    }

    fn do_command(&mut self, deed: Deed, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = wishes::action(deed, cx) else {
            return;
        };
        let workspace = self.workspace.clone();
        let has_page = self.page.is_some();
        self.end(window, cx);
        if deed == Deed::Command("markdown::AskMeLater")
            && let Some(page) = &self.page
        {
            // The question measures the last drawing. The first frame puts the row
            // back where it was before the line opened. Frame callbacks run before drawing.
            let focus = page.note.focus_handle(cx);
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |window, cx| {
                    if focus.is_focused(window) {
                        window.dispatch_action(action, cx);
                    }
                });
            });
            return;
        }
        window.defer(cx, move |window, cx| {
            // Without a note the keys may be at the side, where nobody knows the way back.
            if !has_page && let Some(workspace) = workspace.upgrade() {
                let pane = workspace.read(cx).active_pane().focus_handle(cx);
                pane.focus(window, cx);
            }
            if deed == wishes::RENAME || deed == wishes::DELETE {
                if let Some(workspace) = workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| change_file(workspace, deed, window, cx));
                }
                return;
            }
            // Toggle closes only a focused chat. Do not open it or close a neighbouring panel.
            if deed == Deed::Command("agent::Toggle") {
                let Some(workspace) = workspace.upgrade() else {
                    return;
                };
                let chat = workspace.read(cx).all_docks().into_iter().find_map(|dock| {
                    let panel = dock.read(cx).visible_panel()?;
                    (panel.persistent_name() == "AgentPanel")
                        .then(|| panel.activation_focus_handle(cx))
                });
                let Some(chat) = chat else { return };
                chat.focus(window, cx);
            }
            window.dispatch_action(action, cx);
        });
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

    /// Goes to a row whose file is still there. One that was deleted a moment ago can be in the
    /// list, and opening it would make an empty note of its name.
    fn go(&mut self, index: usize, opens: Opens, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index) else {
            return;
        };
        let path = match &row.target {
            Target::Place { path, .. } | Target::File { path, .. } => path.clone(),
            _ => return self.go_to_row(index, opens, window, cx),
        };
        let key = row.key.clone();
        let fs = self.fs.clone();
        self.going = Some(cx.spawn_in(window, async move |this, cx| {
            let is_there = fs.is_file(&path).await;
            this.update_in(cx, |this, window, cx| {
                // What is still open has its text, and can be gone to.
                if !is_there && !this.is_open(&path, cx) {
                    this.going = None;
                    this.help_notice = Some(if is_note(&path) {
                        "This note is no longer there."
                    } else {
                        "This file is no longer there."
                    });
                    cx.notify();
                } else if this.rows.get(index).is_some_and(|row| row.key == key) {
                    this.go_to_row(index, opens, window, cx);
                }
            })
            .log_err();
        }));
    }

    fn is_open(&self, path: &Path, cx: &App) -> bool {
        self.workspace.upgrade().is_some_and(|workspace| {
            let mut notes = workspace.read(cx).items_of_type::<Editor>(cx);
            notes.any(|note| path_of(&note, cx).as_deref() == Some(path))
        })
    }

    fn go_to_row(
        &mut self,
        index: usize,
        opens: Opens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ask_anew_if_kept_off_changed(window, cx) {
            return;
        }
        let Some(row) = self.rows.get(index) else {
            return;
        };
        if let Target::Help(item) = &row.target {
            let item = item.clone();
            self.do_item(item, window, cx);
            return;
        }
        // A heading, like an unsaved note, belongs to an open buffer. It may have no path.
        let opens = if matches!(row.target, Target::Heading { .. }) && self.kept_here.is_some() {
            // A fresh view would have no cover.
            Opens::Here
        } else {
            opens
        };
        // The same of a whole note that is covered: it is shown where its cover is.
        let covered = match &row.target {
            Target::Place { path, .. } | Target::File { path, .. }
                if self.kept_off.paths.contains(path) =>
            {
                Some(path.clone())
            }
            _ => None,
        };
        let opens = if covered.is_some() {
            Opens::Here
        } else {
            opens
        };
        if let Some(view) = covered.and_then(|path| self.view_in_other_column(&path, cx)) {
            self.end(window, cx);
            self.workspace
                .update(cx, |workspace, cx| {
                    workspace.activate_item(&view, true, true, window, cx)
                })
                .log_err();
            return;
        }
        let open_note = match &row.target {
            Target::Unsaved(id) => Some((*id, None)),
            Target::Heading { start, source } if opens == Opens::Beside => self
                .page
                .as_ref()
                .map(|page| (page.note.entity_id(), Some((*start, source.clone())))),
            _ => None,
        };
        if let Some((id, heading)) = open_note {
            self.end(window, cx);
            self.workspace
                .update(cx, |workspace, cx| {
                    let note = workspace
                        .items_of_type::<Editor>(cx)
                        .find(|note| note.entity_id() == id);
                    let Some(note) = note else { return };
                    if opens == Opens::Here {
                        workspace.activate_item(&note, true, true, window, cx);
                        return;
                    }
                    let Some(buffer) = note.read(cx).buffer().read(cx).as_singleton() else {
                        return;
                    };
                    let project = workspace.project().clone();
                    let copy = cx.new(|cx| Editor::for_buffer(buffer, Some(project), window, cx));
                    workspace.split_item(
                        workspace::SplitDirection::Right,
                        Box::new(copy.clone()),
                        window,
                        cx,
                    );
                    if let Some((start, source)) = heading {
                        let place = go_to(&copy, &source, start, false, window, cx);
                        copy.update(cx, |note, cx| note.show_heading(place.start, cx));
                    }
                })
                .log_err();
            return;
        }
        if opens == Opens::Beside {
            self.go_beside(row.target.clone(), window, cx);
            return;
        }
        let row_y = self
            .row_glides
            .get(&row.key)
            .map_or(0., |glide| glide.y.goal());
        let place = self.place(window, cx);
        // Without a margin the piece stands under where it comes from.
        let over_piece = place
            .filter(|(page, column)| !row.is_way && !has_margin(*column, *page))
            .map_or(px(0.), |(_, column)| whence_size(column, cx).1);
        let top = match &self.page {
            Some(page) => page.line_bottom(window, cx).unwrap_or_default(),
            None => place.map_or(px(0.), |(page, _)| page.top() + EMPTY_ABOVE),
        };
        let y = top + px(row_y) + over_piece;
        let target = row.target.clone();
        let origin = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).active_item_as::<Editor>(cx));
        let opened = match &target {
            Target::Heading { start, source } => {
                if let Some(page) = &self.page {
                    self.arrive(page.note.clone(), index, source, *start, y, window, cx);
                }
                return;
            }
            Target::Place { path, .. } | Target::File { path, .. } => {
                let path = path.to_path_buf();
                self.workspace.update(cx, |workspace, cx| {
                    workspace.open_abs_path(path, OpenOptions::default(), window, cx)
                })
            }
            Target::NewNote(name) => {
                let name = name.clone();
                self.workspace.update(cx, |workspace, cx| {
                    new_note(workspace, &name, Opens::Here, window, cx)
                })
            }
            Target::Help(_) | Target::Unsaved(_) => return,
        };
        let Some(opened) = opened.log_err() else {
            return;
        };
        let workspace = self.workspace.clone();
        self.going = Some(cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            let opened = if matches!(target, Target::NewNote(_)) {
                let Some(opened) = opened.log_err() else {
                    // The line stays, and says so itself.
                    this.update(cx, |this, cx| {
                        this.going = None;
                        this.help_notice = Some(crate::alone::NOT_MADE);
                        cx.notify();
                    })
                    .log_err();
                    return;
                };
                Some(opened)
            } else {
                opened.notify_workspace_async_err(workspace, cx)
            };
            this.update_in(cx, |this, window, cx| {
                let Some(item) = opened else {
                    this.leave(window, cx);
                    return;
                };
                item.item_focus_handle(cx).focus(window, cx);
                match (item.downcast::<Editor>(), target) {
                    (Some(note), Target::Place { source, start, .. }) => {
                        return this.arrive(note, index, &source, start, y, window, cx);
                    }
                    (Some(text), Target::File { place, .. }) => {
                        if let Some(place) = place {
                            let same_file = origin.as_ref() == Some(&text);
                            go_to_line(&text, place, same_file, window, cx);
                        }
                    }
                    _ => {}
                }
                this.end(window, cx);
            })
            .log_err();
        }));
    }

    /// The covered view of the note at `path`, unless this column has a view of it.
    fn view_in_other_column(&self, path: &Path, cx: &mut App) -> Option<Entity<Editor>> {
        let workspace = self.workspace.upgrade()?;
        let workspace = workspace.read(cx);
        let is_of_note = |view: &Entity<Editor>| path_of(view, cx).as_deref() == Some(path);
        let pane = workspace.active_pane().read(cx);
        let is_in_column = pane.items_of_type::<Editor>().any(|view| is_of_note(&view));
        if is_in_column {
            return None;
        }
        let views = workspace.items_of_type::<Editor>(cx);
        let views = views.filter(is_of_note).collect::<Vec<_>>();
        views
            .into_iter()
            .find(|view| is_partly_off_page(view.read(cx)) || under_sheet(view, cx).is_some())
    }

    /// The page closes first, while it is as wide as it was when it opened. What is found has no way
    /// to go there: it comes in on a page of its own.
    fn go_beside(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if let Target::Help(item) = target {
            self.do_item(item, window, cx);
            return;
        }
        self.end(window, cx);
        let opened = self.workspace.update(cx, |workspace, cx| match &target {
            Target::Place { path, .. } | Target::File { path, .. } => {
                workspace.split_abs_path(path.to_path_buf(), true, window, cx)
            }
            Target::NewNote(name) => new_note(workspace, name, Opens::Beside, window, cx),
            Target::Help(_) | Target::Heading { .. } | Target::Unsaved(_) => unreachable!(),
        });
        let Some(opened) = opened.log_err() else {
            return;
        };
        let (workspace, asked) = (self.workspace.clone(), self.asked.clone());
        // The line is gone by then.
        window
            .spawn(cx, async move |cx| {
                let opened = opened.await.notify_workspace_async_err(workspace, cx);
                let Some(text) = opened.and_then(|item| item.downcast::<Editor>()) else {
                    return;
                };
                cx.update(|window, cx| match target {
                    Target::Place {
                        source,
                        start,
                        under,
                        ..
                    } => {
                        let place = go_to(&text, &source, start, false, window, cx);
                        let heading = under.map(|back| before(&text, place.start, back, cx));
                        shine(&text, place, &asked, window, cx);
                        text.update(cx, |text, cx| match heading {
                            Some(heading) => text.show_heading(heading, cx),
                            None => text.request_autoscroll(Autoscroll::center(), cx),
                        });
                    }
                    Target::File {
                        place: Some(place), ..
                    } => go_to_line(&text, place, false, window, cx),
                    Target::File { place: None, .. }
                    | Target::NewNote(_)
                    | Target::Heading { .. }
                    | Target::Unsaved(_)
                    | Target::Help(_) => {}
                })
                .log_err();
            })
            .detach();
    }

    fn do_item(&mut self, item: help::Item, window: &mut Window, cx: &mut Context<Self>) {
        if let help::Entry::Hint(hint) = item.entry {
            if item.why_not.is_none()
                && hint.action == "asked::AskHere"
                && self.page.as_ref().is_some_and(|page| page.has_choice())
                && let Ok(action) = cx.build_action(hint.action, None)
            {
                self.end(window, cx);
                window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
            } else {
                self.leave(window, cx);
            }
            return;
        }
        if item.why_not.is_some() {
            cx.notify();
            return;
        }
        let help::Entry::Wish(wish) = item.entry else {
            cx.notify();
            return;
        };
        let deed = wish.deed;
        if matches!(deed, Deed::List(_)) {
            self.input
                .update(cx, |input, cx| input.set_text(item.word, window, cx));
        } else if wishes::is_seen(deed) {
            self.wish = Some(ShownWish {
                wish,
                rest: String::new(),
                nothing: None,
            });
            self.grant(window, cx);
            if let Some((deed, granted)) = self.granted.take() {
                self.wish = None;
                granted.keep(deed, self.fs.clone(), cx);
                if let Some(page) = &mut self.page {
                    page.is_laid_out_anew |= matches!(deed, Deed::Letters(_) | Deed::Width(_));
                    if deed == Deed::Cover {
                        page.forget_choice();
                    }
                }
                self.leave(window, cx);
            } else {
                self.help_notice = self.wish.take().and_then(|shown| shown.nothing);
                self.tick_soon(window, cx);
                cx.notify();
            }
        } else if deed == Deed::Uncover {
            if let Some(page) = &self.page {
                page.note.update(cx, |note, cx| {
                    uncover_below(note, window, cx);
                });
            }
            self.leave(window, cx);
        } else {
            self.do_command(deed, window, cx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn arrive(
        &mut self,
        note: Entity<Editor>,
        index: usize,
        source: &str,
        start: usize,
        y: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self.place(window, cx);
        if let Some(page) = &self.page {
            if page.note == note {
                page.close(cx);
            } else {
                page.put_back(window, cx);
            }
        }
        // Switching notes already put the old note in the history.
        let same_note = self.page.as_ref().is_some_and(|page| page.note == note);
        let place = go_to(&note, source, start, same_note, window, cx);
        let focus = note.focus_handle(cx);
        window.focus(&focus, cx);
        shine(&note, place.clone(), &self.asked, window, cx);

        let now = cx.background_executor().now();
        let lasts = self.motion(ARRIVES, cx);
        // The heading that was asked for is what the page is placed by.
        let (under, is_heading) = match self.rows.get(index).map(|row| &row.target) {
            Some(Target::Place { under, .. }) => (*under, under.is_some()),
            target => (None, matches!(target, Some(Target::Heading { .. }))),
        };
        let stands = under.map_or(place.start, |back| before(&note, place.start, back, cx));
        let goal = page.map_or(y, |(page, column)| {
            if is_heading {
                let top = markdown_live_preview::drawn_line(&note, stands, window, cx)
                    .map_or(y, |line| line.top());
                Editor::heading_y(top, page, column.line_height(cx))
            } else {
                y.min(page.top() + page.size.height * 0.22)
            }
        });
        let mut glide = Glide::at(y.into(), now);
        glide.go(goal.into(), now, lasts);
        let mut veil = Glide::at(1., now);
        veil.go(0., now, lasts);
        // Words that the page does not stand by have no place known to fly to.
        let flies = under.is_none() && index < self.rows.len();
        let row = flies.then(|| self.rows.swap_remove(index));
        let at = OpenPage::track(&note, stands, px(glide.value(now)), cx);
        self.phase = Phase::Arriving {
            at,
            note,
            place,
            row,
            y: glide,
            veil,
        };
        self.tick_soon(window, cx);
        cx.notify();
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
            page.open(px(self.applied), px(self.y.goal()), window, cx);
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
                    page.open(px(height), px(y), window, cx);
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

    // --- Drawing ---

    fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Drawing> {
        let now = cx.background_executor().now();
        let background = Hsla {
            a: 1.,
            ..cx.theme().colors().editor_background
        };
        if let Phase::Arriving {
            note,
            place,
            row,
            y,
            veil,
            ..
        } = &mut self.phase
        {
            let page = note.read(cx).drawn_text()?.bounds();
            let column = markdown_live_preview::drawn_column(note, window, cx)?;
            let mut veils = vec![(page, background.opacity(veil.value(now)))];
            let mut elements = Vec::new();
            if let Some(row) = row.as_ref().filter(|_| !veil.is_over(now)) {
                let own = markdown_live_preview::drawn_line(note, place.start, window, cx);
                let end = markdown_live_preview::drawn_line(note, place.end, window, cx);
                if let Some(own) = own.filter(|own| (own.top() - px(y.value(now))).abs() > px(1.)) {
                    // A short note does not go as far as that.
                    y.turn_to(own.top().into());
                }
                let mut piece = row.piece.render(column, ink(true, cx), window, cx);
                let available = size(column.width.into(), AvailableSpace::MinContent);
                let measured = piece.layout_as_root(available, window, cx);
                let place = point(column.left, px(y.value(now)));
                // It stands there once, and not a second time on its page under it, where the line of
                // the cursor may show its marks.
                let own = own.zip(end).map(|(own, end)| {
                    Bounds::from_corners(
                        point(page.left(), own.top()),
                        point(page.right(), end.bottom()),
                    )
                });
                let cover = own.into_iter().chain([Bounds::new(place, measured)]);
                veils.extend(cover.map(|bounds| (bounds, background)));
                elements.push((piece, place));
            }
            return Some(Drawing {
                veils,
                room: page,
                elements,
            });
        }

        if matches!(self.phase, Phase::Open) {
            self.ask_anew_if_kept_off_changed(window, cx);
        }
        let (page, column) = self.place(window, cx)?;
        let top = match &self.page {
            Some(open) => open.line_bottom(window, cx)?,
            None => page.top() + EMPTY_ABOVE,
        };
        let is_open = matches!(self.phase, Phase::Open);
        let text_size = column.text_size(cx);
        let shown = self.question.value(now);
        let mut elements = Vec::new();
        let mut height = ABOVE_QUESTION;
        if is_open {
            let question = self.question(column, window, cx);
            let question = div().opacity(shown).child(question);
            elements.push((
                question.into_any_element(),
                point(column.left, top + height),
            ));
        }
        height += (text_size * QUESTION_SIZE * QUESTION_LINE).round();

        let foot_height = ABOVE_FOOT + (text_size * FOOT_SIZE * FOOT_LINE).round();
        if is_open && self.wish.is_none() && !self.rows.is_empty() {
            // The page goes on to its place, and the rows are those that fit then.
            let goal_top = match &self.page {
                Some(_) => top + px(self.y.goal() - self.y.value(now)),
                None => top,
            };
            height += ABOVE_ROWS;
            let room = page.bottom() - goal_top - height - foot_height - BELOW;
            let (rows, rows_height) = self.rows_that_fit(column, page, room, window, cx);
            self.fitting = rows.len();
            self.row_step = rows_height / rows.len().max(1) as f32;
            let lasts = self.motion(ROWS_MOVE, cx);
            let mut glides = HashMap::default();
            for (key, row, y) in rows {
                let y = f32::from(height + y);
                let mut glide = self.row_glides.remove(&key).unwrap_or_else(|| {
                    let mut shown = Glide::at(0., now);
                    shown.go(1., now, lasts);
                    RowGlide {
                        y: Glide::at(y, now),
                        shown,
                    }
                });
                if (glide.y.goal() - y).abs() > 0.5 {
                    glide.y.go(y, now, lasts);
                }
                elements.push((row, point(page.left(), top + px(glide.y.value(now)))));
                glides.insert(key, glide);
            }
            self.row_glides = glides;
            height += rows_height;
        } else if is_open {
            self.row_glides.clear();
        }
        if is_open && let Some(foot) = self.foot(cx) {
            let foot = div()
                .opacity(shown)
                .child(self.draw_foot(foot, column, cx))
                .into_any_element();
            elements.push((foot, point(column.left, top + height + ABOVE_FOOT)));
        }
        // The results already leave room for these words. Keep that room
        // when an answer takes the place of the loading message.
        height += foot_height;
        height += if self.wish.is_some() {
            BELOW_WISH
        } else {
            BELOW
        };

        if is_open {
            let dimmed = if self.wish.is_some() { 0. } else { DIMMED };
            if self.dimmed.goal() != dimmed {
                self.dimmed.go(dimmed, now, self.motion(ROWS_MOVE, cx));
            }
            if (self.height.goal() - f32::from(height)).abs() > 0.5 {
                let is_first = self.height.goal() == 0.;
                let lasts = if is_first { OPENS } else { ROWS_MOVE };
                self.height.go(height.into(), now, self.motion(lasts, cx));
            }
            let rows = self.row_glides.values();
            let mut glides = rows
                .flat_map(|row| [row.y, row.shown])
                .chain([self.height, self.dimmed]);
            if glides.any(|glide| !glide.is_over(now)) || self.applied != self.height.goal() {
                self.tick_soon(window, cx);
            }
        }

        let dim = background.opacity(self.dimmed.value(now));
        let (veils, room) = match &self.page {
            Some(_) => {
                let end = (top + px(self.height.value(now))).min(page.bottom());
                let above = Bounds::from_corners(page.origin, point(page.right(), top));
                let room = Bounds::from_corners(point(page.left(), top), point(page.right(), end));
                let below = Bounds::from_corners(point(page.left(), end), page.bottom_right());
                (vec![(above, dim), (room, background), (below, dim)], room)
            }
            None => (vec![(page, background)], page),
        };
        Some(Drawing {
            veils,
            room,
            elements,
        })
    }

    /// The page, or the place of one, and the column of its text.
    fn place(&self, window: &Window, cx: &App) -> Option<(Bounds<Pixels>, TextColumn)> {
        match &self.page {
            Some(page) => Some((page.bounds(cx)?, page.column(window, cx)?)),
            None => {
                let page = self.empty_page(window, cx);
                Some((page, empty_column(page, cx)))
            }
        }
    }

    /// Where a page would be, if there were one.
    fn empty_page(&self, window: &Window, cx: &App) -> Bounds<Pixels> {
        let whole = Bounds::new(Point::default(), window.viewport_size());
        let pane = self.workspace.upgrade().and_then(|workspace| {
            let workspace = workspace.read(cx);
            workspace.bounding_box_for_pane(workspace.active_pane())
        });
        pane.unwrap_or(whole)
    }

    fn question(&self, column: TextColumn, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let font_size = column.text_size(cx) * QUESTION_SIZE;
        let rest = self
            .wish
            .as_ref()
            .filter(|wish| !wish.rest.is_empty())
            .map(|wish| {
                let typed = SharedString::from(self.text(cx));
                let width = width_of(&typed, column.font(cx), font_size, window);
                div()
                    .absolute()
                    .top_0()
                    // The cursor stands between them.
                    .left(width + px(3.))
                    .font(column.font(cx))
                    .text_size(font_size)
                    .text_color(cx.theme().colors().text_placeholder)
                    .child(wish.rest.clone())
            });
        div()
            .debug_selector(|| QUESTION.into())
            // The same key closes an empty line. Once there are words, keep them until Escape.
            .key_context(if self.input.read(cx).is_empty(cx) {
                "TheLine"
            } else {
                "TheLine StudyDraft"
            })
            .relative()
            .occlude()
            .w(column.width)
            .h((font_size * QUESTION_LINE).round())
            .line_height((font_size * QUESTION_LINE).round())
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::confirm_beside))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(
                cx.listener(|this, _: &MovePageDown, window, cx| this.move_page(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &MovePageUp, window, cx| this.move_page(false, window, cx)),
            )
            .on_action(cx.listener(Self::menu_next))
            .on_action(cx.listener(Self::menu_previous))
            .children(rest)
            .child(self.input.clone())
            .into_any_element()
    }

    /// The rows from the first one on that fit whole, each with its place under the first, and
    /// how high all of them are. The chosen one is always among them.
    fn rows_that_fit(
        &mut self,
        column: TextColumn,
        page: Bounds<Pixels>,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<(RowKey, AnyElement, Pixels)>, Pixels) {
        let help_layout = self.help_layout(column, window, cx);
        let first_before = self.first;
        let fitted = loop {
            let mut fitted = Vec::new();
            let mut end = px(0.);
            for index in self.first..self.rows.len() {
                let mut row = self.row(index, column, page, help_layout, window, cx);
                let available = size(page.size.width.into(), AvailableSpace::MinContent);
                let height = row.layout_as_root(available, window, cx).height;
                let help_group = |index: usize| match self.rows.get(index).map(|row| &row.target) {
                    Some(Target::Help(item)) => Some(item.group),
                    _ => None,
                };
                let is_way = |index: usize| self.rows.get(index).is_some_and(|row| row.is_way);
                let start = if fitted.is_empty() {
                    end
                } else if let (Some(previous), Some(current)) =
                    (help_group(index - 1), help_group(index))
                {
                    let extra = if previous != current {
                        BETWEEN_HELP_GROUPS
                    } else {
                        px(0.)
                    };
                    end + BETWEEN_HELP + extra
                } else if is_way(index - 1) && is_way(index) {
                    end + BETWEEN_WAYS
                } else {
                    end + BETWEEN_PIECES
                };
                if start + height > room && !fitted.is_empty() {
                    break;
                }
                end = start + height;
                if let Some(known) = self.rows.get(index) {
                    fitted.push((known.key.clone(), row, start));
                }
            }
            let end_of_shown = self.first + fitted.len();
            if self.choice_follows && self.chosen >= end_of_shown {
                self.chosen = end_of_shown.saturating_sub(1);
            }
            if self.chosen < end_of_shown || self.first >= self.chosen {
                break (fitted, end);
            }
            self.first += 1;
        };
        self.choice_follows = false;
        if self.first != first_before {
            self.typeset(cx);
        }
        fitted
    }

    fn help_layout(&self, column: TextColumn, window: &Window, cx: &App) -> Option<HelpLayout> {
        let font = column.font(cx);
        let text_size = column.text_size(cx);
        let (small, _) = whence_size(column, cx);
        let mut max_word = px(0.);
        let mut rows = Vec::new();
        for row in &self.rows {
            let Target::Help(item) = &row.target else {
                continue;
            };
            let word = width_of(
                &SharedString::from(item.word),
                font.clone(),
                text_size,
                window,
            );
            let sentence = width_of(
                &SharedString::from(item.sentence()),
                font.clone(),
                small,
                window,
            );
            let key = item
                .key
                .as_ref()
                .map_or(px(0.), |key| width_of(key, font.clone(), small, window));
            max_word = max_word.max(word);
            rows.push((sentence, key));
        }
        if rows.is_empty() {
            return None;
        }
        let sentence_x = max_word + HELP_SENTENCE_GAP;
        let is_stacked = rows.iter().any(|&(sentence, key)| {
            let key_part = if key > px(0.) {
                HELP_KEY_GAP + key
            } else {
                px(0.)
            };
            sentence_x + sentence + key_part > column.width
        });
        Some(HelpLayout {
            sentence_x,
            is_stacked,
        })
    }

    /// As wide as the page, with where it comes from in the margin.
    fn row(
        &self,
        index: usize,
        column: TextColumn,
        page: Bounds<Pixels>,
        help_layout: Option<HelpLayout>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.rows.get(index) else {
            return div().into_any_element();
        };
        let is_chosen = index == self.chosen && !(self.new_note_waits && self.is_new_note(index));
        let (small, small_line) = whence_size(column, cx);
        let margin = column.left - page.left();
        // The folder is told where it changes, and of files that stand under a page.
        let above = index
            .checked_sub(1)
            .filter(|_| index != self.first)
            .and_then(|above| self.rows.get(above));
        let course = row.whence.course.clone().filter(|course| {
            above.is_none_or(|above| {
                above.whence.course.as_ref() != Some(course) || row.file.is_some() && !above.is_way
            })
        });
        let on_line = (column.line_height(cx) - small_line) / 2. + small * 0.1;
        let colors = cx.theme().colors();
        let whence_color = if is_chosen {
            colors.text_muted
        } else {
            colors.text_placeholder
        };
        // Under the name of its note, the heading that a piece of a page stands under.
        let under = (!row.is_way && row.whence.place.len() > 1)
            .then(|| row.whence.place.last())
            .flatten();
        let whence = |lines: Vec<SharedString>| {
            div()
                .debug_selector(move || format!("{WHENCE}-{index}"))
                .font(column.font(cx))
                .italic()
                .text_size(small)
                .line_height(small_line)
                .text_color(whence_color)
                .children(lines.into_iter().map(|line| {
                    let shown = div().overflow_hidden().whitespace_nowrap();
                    // Where there is no room, a heading loses its end. A name loses its middle,
                    // and not its ends.
                    if under == Some(&line) {
                        shown.text_ellipsis().child(line)
                    } else {
                        shown.text_ellipsis_middle().child(line)
                    }
                }))
        };
        // Of the width of the margin, so that a long name is shortened and does not leave it.
        let in_margin = |lines: Vec<SharedString>| {
            div()
                .flex_none()
                .w(margin)
                .pl(FROM_EDGE)
                .pr(TO_MARGIN)
                // On the line of the first words beside it.
                .pt(on_line)
                .text_align(TextAlign::Right)
                .child(whence(lines))
        };
        let content = if let (Target::Help(item), Some(layout)) = (&row.target, help_layout) {
            let is_possible = item.why_not.is_none();
            let dim = |color: Hsla| {
                if is_possible {
                    color
                } else {
                    Hsla {
                        a: color.a * 0.6,
                        ..color
                    }
                }
            };
            let word_color = dim(if is_chosen {
                colors.text
            } else {
                colors.text_muted
            });
            let sentence_color = dim(colors.text_muted);
            let key_color = dim(if is_chosen {
                colors.text
            } else {
                colors.text_muted
            });
            let font = column.font(cx);
            let text_size = column.text_size(cx);
            let line_height = column.line_height(cx);
            let body = if layout.is_stacked {
                let word = div()
                    .debug_selector(move || {
                        if is_chosen {
                            HELP_WORD.into()
                        } else {
                            format!("{HELP_WORD}-{index}")
                        }
                    })
                    .max_w(column.width)
                    .font(font.clone())
                    .text_size(text_size)
                    .line_height(line_height)
                    .text_color(word_color)
                    .child(item.word);
                let key = item.key.clone().map(|key| {
                    div()
                        .debug_selector(move || {
                            if is_chosen {
                                HELP_KEY.into()
                            } else {
                                format!("{HELP_KEY}-{index}")
                            }
                        })
                        .flex_none()
                        .ml_auto()
                        .pt(on_line)
                        .font(font.clone())
                        .text_size(small)
                        .line_height(small_line)
                        .text_color(key_color)
                        .child(key)
                });
                let sentence = div()
                    .debug_selector(move || {
                        if is_chosen {
                            HELP_SENTENCE.into()
                        } else {
                            format!("{HELP_SENTENCE}-{index}")
                        }
                    })
                    .w(column.width)
                    .font(font)
                    .text_size(small)
                    .line_height(small_line)
                    .text_color(sentence_color)
                    .child(item.sentence());
                div()
                    .debug_selector(move || {
                        if is_chosen {
                            CHOSEN_ROW.into()
                        } else {
                            format!("{CHOSEN_ROW}-{index}")
                        }
                    })
                    .w(column.width)
                    .child(
                        div()
                            .w(column.width)
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .justify_between()
                            .gap_x(HELP_KEY_GAP)
                            .child(word)
                            .children(key),
                    )
                    .child(sentence)
            } else {
                let word = div()
                    .debug_selector(move || {
                        if is_chosen {
                            HELP_WORD.into()
                        } else {
                            format!("{HELP_WORD}-{index}")
                        }
                    })
                    .font(font.clone())
                    .text_size(text_size)
                    .line_height(line_height)
                    .text_color(word_color)
                    .child(item.word);
                let sentence = div()
                    .debug_selector(move || {
                        if is_chosen {
                            HELP_SENTENCE.into()
                        } else {
                            format!("{HELP_SENTENCE}-{index}")
                        }
                    })
                    .absolute()
                    .top(on_line)
                    .left(layout.sentence_x)
                    .font(font.clone())
                    .text_size(small)
                    .line_height(small_line)
                    .text_color(sentence_color)
                    .whitespace_nowrap()
                    .child(item.sentence());
                let key = item.key.clone().map(|key| {
                    div()
                        .debug_selector(move || {
                            if is_chosen {
                                HELP_KEY.into()
                            } else {
                                format!("{HELP_KEY}-{index}")
                            }
                        })
                        .absolute()
                        .top(on_line)
                        .right_0()
                        .font(font)
                        .text_size(small)
                        .line_height(small_line)
                        .text_color(key_color)
                        .whitespace_nowrap()
                        .child(key)
                });
                div()
                    .debug_selector(move || {
                        if is_chosen {
                            CHOSEN_ROW.into()
                        } else {
                            format!("{CHOSEN_ROW}-{index}")
                        }
                    })
                    .relative()
                    .w(column.width)
                    .min_h(line_height)
                    .child(word)
                    .child(sentence)
                    .children(key)
            };
            if has_margin(column, page) {
                div()
                    .flex()
                    .items_start()
                    .child(in_margin(course.into_iter().collect()))
                    .child(body)
            } else {
                div()
                    .pl(margin)
                    .children(course.map(|group| div().w(column.width).child(whence(vec![group]))))
                    .child(body)
            }
        } else {
            let mut piece = row.piece.render(column, ink(is_chosen, cx), window, cx);
            // How much of the row is taken by the name and what is said of it.
            let mut taken = px(0.);
            if let Some(file) = &row.file {
                taken = width_of(&file.name, column.font(cx), column.text_size(cx), window) + small;
                if let Some(beside) = file.beside.clone() {
                    let width = width_of(&beside, column.font(cx).italic(), small, window);
                    let beside = whence(vec![beside])
                        .absolute()
                        .top(on_line)
                        .left(taken)
                        .whitespace_nowrap();
                    piece = div()
                        .relative()
                        .child(piece)
                        .child(beside)
                        .into_any_element();
                    taken += width + small;
                }
            }
            let lines = course.into_iter().chain(row.whence.place.iter().cloned());
            if has_margin(column, page) {
                div()
                    .flex()
                    .items_start()
                    .child(in_margin(lines.collect()))
                    .child(piece)
            } else {
                let line = lines.map(|line| line.to_string()).collect::<Vec<_>>();
                let line = SharedString::from(line.join(" · "));
                let is_empty = line.is_empty();
                let width = width_of(&line, column.font(cx).italic(), small, window);
                let has_room = taken + width <= column.width;
                let whence = whence(vec![line]);
                // How long a heading is, is not known here: its note goes over it, as over a piece
                // of a page.
                if row.is_way
                    && !matches!(row.target, Target::Place { .. })
                    && (has_room || !matches!(row.target, Target::Unsaved(_)))
                {
                    div().pl(margin).child(
                        div()
                            .relative()
                            .w(column.width)
                            .child(piece)
                            .children(has_room.then(|| whence.absolute().right_0().top(on_line))),
                    )
                } else {
                    div()
                        .pl(margin)
                        .children((!is_empty).then(|| whence.w(column.width)))
                        .child(piece)
                }
            }
        };
        // A row that is new is not there yet, and it is measured only once.
        let now = cx.background_executor().now();
        let shown = match self.row_glides.get(&row.key) {
            Some(glide) => glide.shown.value(now),
            None if self.motion(ROWS_MOVE, cx).is_zero() => 1.,
            None => 0.,
        };
        content
            .opacity(shown * self.question.value(now))
            .id(("the-line-row", index))
            .debug_selector(move || format!("{ROW}-{index}"))
            .occlude()
            .w(page.size.width)
            .on_click(
                cx.listener(move |this, _, window, cx| this.go(index, Opens::Here, window, cx)),
            )
            .into_any_element()
    }

    fn foot(&self, cx: &App) -> Option<Foot> {
        if let Some(shown) = &self.wish {
            let mut foot = if let Some(nothing) = shown.nothing {
                words(nothing)
            } else if self.granted.is_some() {
                let done = wishes::done(shown.wish);
                with_keys(&format!(
                    "{done} **Enter** keeps it so, **Esc** gives it back."
                ))
            } else {
                with_keys(&format!("**Enter** {}.", shown.wish.sentence))
            };
            if !self.rows.is_empty() && self.said.is_none() {
                foot.extend(with_keys(" **↓** looks in your notes."));
            }
            return Some(foot);
        }
        if let Some(missing) = &self.help_missing {
            return Some(words(format!("There is no word for “{missing}” here.")));
        }
        if let Some(notice) = self.help_notice {
            return Some(words(notice));
        }
        if let Some(Target::Help(item)) = self.rows.get(self.chosen).map(|row| &row.target) {
            if let Some(why) = item.why_not {
                return Some(words(why));
            }
            let has_more = self.first + self.fitting < self.rows.len();
            return Some(match item.entry {
                help::Entry::Hint(hint) => {
                    if hint.action == "study::LookAtRow"
                        && self.page.as_ref().is_some_and(|page| page.has_choice())
                    {
                        return Some(with_keys(
                            "Hold **Enter** to see how the chosen row came about.",
                        ));
                    }
                    let how = if hint.action == "study::LookAtRow" {
                        "Hold"
                    } else {
                        "Press"
                    };
                    match &item.key {
                        Some(key) => with_keys(&format!("{how} **{key}** on the chosen row.")),
                        None => words("This works on a chosen row."),
                    }
                }
                help::Entry::Wish(_) if has_more => {
                    with_keys("**Enter** does it. **↓** shows the rest.")
                }
                help::Entry::Wish(_) => with_keys("**Enter** does it."),
            });
        }
        if self.rows.is_empty()
            && let Some(list) = self.list
        {
            return Some(words(match list {
                List::Contents if self.kept_here.is_some() => "A part of this note is covered.",
                List::Contents => "This note has no headings.",
                List::Recent => "No other notes were open lately.",
            }));
        }
        let has_rows = self
            .rows
            .first()
            .is_some_and(|row| row.key != RowKey::NewNote);
        let is_short = matches!(self.said, Some(Said::Missing(_) | Said::NotTogether));
        // Nothing of this note may mean that it is under the cover, and no more than that is said.
        if self.kept_here.is_some()
            && self.list != Some(List::Recent)
            && !self.text(cx).trim().is_empty()
            && (is_short || !self.has_row_of_page(cx))
        {
            let mut foot = words("A part of this note is covered.");
            if self.new_note_waits {
                foot.extend(with_keys(" **↓** to begin a new note."));
            } else if is_short && has_rows {
                foot.extend(words(" This has the rest."));
            }
            return Some(foot);
        }
        if let Some(what) = &self.said {
            let mut foot = said(what, has_rows);
            if self.new_note_waits {
                foot.extend(with_keys(" **↓** to begin a new note."));
            }
            return Some(foot);
        }
        if self.rows.is_empty() && self.reader.read(cx).is_reading() && !self.text(cx).is_empty() {
            return Some(words("Your notes are still being read."));
        }
        let has_more = self.first + self.fitting < self.rows.len();
        let is_empty = self.text(cx).trim().is_empty();
        match (has_more, is_empty) {
            (true, true) => Some(with_keys("**↓** shows the rest. **?** for help.")),
            (false, true) => Some(with_keys("**?** for help.")),
            (true, false) => Some(with_keys("**↓** shows the rest.")),
            (false, false) => None,
        }
    }

    /// Whether something of the note on the page was found.
    fn has_row_of_page(&self, cx: &App) -> bool {
        if self.list == Some(List::Contents) && !self.rows.is_empty() {
            return true;
        }
        let page = self.page.as_ref();
        let Some(own) = page.and_then(|page| path_of(&page.note, cx)) else {
            return false;
        };
        self.rows.iter().any(|row| {
            matches!(&row.target, Target::Place { path, .. } | Target::File { path, .. }
                if *path == own)
        })
    }

    fn draw_foot(&self, foot: Foot, column: TextColumn, cx: &Context<Self>) -> AnyElement {
        let size = column.text_size(cx) * FOOT_SIZE;
        let colors = cx.theme().colors();
        let pieces = hints(foot).into_iter().enumerate().map(|(index, piece)| {
            let (words, press) = piece;
            let shown = div()
                .id(("the-line-hint", index))
                .debug_selector(move || match press {
                    Some(press) => format!("{HINT}-{press:?}"),
                    None => format!("{HINT}-{index}"),
                })
                .child(styled(words));
            match press {
                Some(press) => shown
                    .cursor_pointer()
                    .hover(|shown| shown.text_color(colors.text))
                    .on_click(on_a_click(cx.listener(move |this, _, window, cx| {
                        this.press(press, window, cx)
                    }))),
                None => shown,
            }
        });
        div()
            .debug_selector(|| FOOT.into())
            // A click beside a hint is not one beside the line.
            .occlude()
            .flex()
            .flex_wrap()
            .justify_center()
            .w(column.width)
            .font(column.font(cx))
            .italic()
            .text_size(size)
            .line_height((size * FOOT_LINE).round())
            .text_align(TextAlign::Center)
            .text_color(colors.text_muted)
            .children(pieces)
            .into_any_element()
    }
}

/// The words of a foot, with the keys in it standing out.
fn styled(foot: Foot) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for (part, is_key) in foot {
        let start = text.len();
        text.push_str(&part);
        if is_key {
            let key = HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                font_style: Some(FontStyle::Normal),
                ..HighlightStyle::default()
            };
            highlights.push((start..text.len(), key));
        }
    }
    StyledText::new(text).with_highlights(highlights)
}

/// The notes of which a part is kept from the reader in an open editor: off the page, as during an
/// exam, under paper, or under a sheet. They answer nothing until that is over, since what answers
/// could be what is kept.
#[derive(Default, PartialEq)]
struct KeptOff {
    paths: HashSet<Arc<Path>>,
    unsaved: HashSet<EntityId>,
}

fn notes_kept_off(cx: &mut App) -> KeptOff {
    let mut kept_off = KeptOff::default();
    for note in note_editors(cx) {
        if is_partly_off_page(note.read(cx)) || under_sheet(&note, cx).is_some() {
            if let Some(path) = path_of(&note, cx) {
                let project = note.read(cx).project();
                kept_off
                    .paths
                    .insert(markdown_live_preview::note_path(&path, project, cx).into());
                kept_off.paths.insert(path);
            } else if let Some(buffer) = note.read(cx).buffer().read(cx).as_singleton()
                && buffer.read(cx).file().is_none()
            {
                kept_off.unsaved.insert(buffer.entity_id());
            }
        }
    }
    crate::reader::include_other_names(&mut kept_off.paths, cx);
    kept_off
}

/// The bytes of `note` from where its sheet lies to its end, if it has one.
fn under_sheet(note: &Entity<Editor>, cx: &mut App) -> Option<Range<usize>> {
    note.update(cx, |note, cx| {
        let from = covered_from(note, cx)?;
        let snapshot = note.buffer().read(cx).snapshot(cx);
        Some(from.to_offset(&snapshot).0..snapshot.len().0)
    })
}

/// The byte ranges kept from view in `note`, here or in any other open view of the same note.
/// `None` when nothing in the note is kept from view.
pub(crate) fn here_covered(note: &Entity<Editor>, cx: &mut App) -> Option<Vec<Range<usize>>> {
    let others = note_editors(cx)
        .into_iter()
        .filter(|other| other != note && is_same_note(note.read(cx), other.read(cx), cx));
    let views = std::iter::once(note.clone())
        .chain(others)
        .collect::<Vec<_>>();
    let own = note.read(cx).buffer().read(cx).as_singleton();
    let mut is_covered = false;
    let mut ranges = Vec::new();
    for view in views {
        let Some(covered) = covered_in_view(&view, cx) else {
            continue;
        };
        is_covered = true;
        // A window of its own can have other words in it, unsaved ones. Nobody can then say which
        // of these lines its covers mean.
        let theirs = view.read(cx).buffer().read(cx).as_singleton();
        if theirs != own
            && theirs.map(|theirs| theirs.read(cx).text())
                != own.as_ref().map(|own| own.read(cx).text())
        {
            ranges.push(0..note.read(cx).buffer().read(cx).snapshot(cx).len().0);
        } else {
            ranges.extend(covered);
        }
    }
    if !is_covered {
        return None;
    }
    ranges.sort_by_key(|range| (range.start, range.end));
    Some(ranges)
}

/// What the page keeps from the student now: what is folded on it, and what is covered.
pub(crate) fn hidden_in_view(view: &Entity<Editor>, cx: &mut App) -> Vec<Range<usize>> {
    let mut hidden = covered_in_view(view, cx).unwrap_or_default();
    hidden.extend(folded_on_page(view.read(cx), cx).unwrap_or_default());
    hidden
}

/// The same for this one view.
pub(crate) fn covered_in_view(view: &Entity<Editor>, cx: &mut App) -> Option<Vec<Range<usize>>> {
    let under = under_sheet(view, cx);
    let editor = view.read(cx);
    if !is_partly_off_page(editor) {
        return under.map(|under| vec![under]);
    }
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let len = snapshot.len().0;
    let kept = ranges_kept_from_view(editor);
    if kept.is_empty() {
        return Some(vec![0..len]);
    }
    let kept = kept.into_iter().map(|range| {
        let start = range.start.to_offset(&snapshot).0.min(len);
        start..range.end.to_offset(&snapshot).0.min(len)
    });
    Some(
        under
            .into_iter()
            .chain(kept)
            .filter(|range| !range.is_empty())
            .collect(),
    )
}

/// Whether the row is a file that has this name, and not one that begins so.
fn is_called(row: &Row, typed: &str) -> bool {
    let words = |text: &str| words_of(text).into_iter().map(|(_, word)| word);
    let Target::File { path, .. } = &row.target else {
        return false;
    };
    path.file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| words(name).eq(words(typed)))
}

/// Whether `typed` is how a heading of `text` begins, or all of it.
fn begins_heading(typed: &str, text: &str) -> bool {
    let typed_words = words_of(typed);
    let Some(((_, last), before)) = typed_words.split_last() else {
        return false;
    };
    let is_whole = typed.ends_with(char::is_whitespace);
    text.lines()
        .filter(|line| line.starts_with('#'))
        .any(|line| {
            let title = words_of(line);
            title.len() > before.len()
                && title
                    .iter()
                    .zip(before)
                    .all(|((_, one), (_, other))| one == other)
                && title.get(before.len()).is_some_and(|(_, word)| {
                    word == last || !is_whole && word.starts_with(last.as_str())
                })
        })
}

/// A note that is kept off may be opened by its name, and no more: not at a line of it, and not
/// its study file, which quotes it.
fn by_name_alone(rows: &mut Vec<Row>, kept_off: &HashSet<Arc<Path>>) {
    rows.retain(|row| {
        let Target::File { path, .. } = &row.target else {
            return true;
        };
        let mut kept = kept_off.iter();
        !kept.any(|note| suzuri_note_text::study_list_beside(note) == **path)
    });
    for row in rows {
        if let Target::File { path, place } = &mut row.target
            && kept_off.contains(path)
            && place.take().is_some()
            && let Some(file) = &mut row.file
        {
            file.beside = None;
        }
    }
}

fn ink(is_chosen: bool, cx: &App) -> PieceInk {
    let colors = cx.theme().colors();
    PieceInk {
        text: if is_chosen {
            colors.text
        } else {
            colors.text_muted
        },
        light: colors
            .text_accent
            .opacity(if is_chosen { 1. } else { 0.75 }),
        is_italic: false,
    }
}

/// Where a piece comes from is written smaller: the size of its letters and of its line.
fn whence_size(column: TextColumn, cx: &App) -> (Pixels, Pixels) {
    let small = (column.text_size(cx) * 0.76).clamp(px(13.), px(22.));
    (small, (small * 1.3).round())
}

fn width_of(text: &SharedString, font: Font, size: Pixels, window: &Window) -> Pixels {
    let run = TextRun {
        len: text.len(),
        font,
        ..TextRun::default()
    };
    let text = text.clone();
    let line = window.text_system().shape_line(text, size, &[run], None);
    line.width
}

fn has_margin(column: TextColumn, page: Bounds<Pixels>) -> bool {
    column.left - page.left() >= LEAST_MARGIN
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

impl Render for TheLine {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A change of look requests the hold at input. Its results need
        // GPUI layout, available here before the page chooses its scroll.
        if std::mem::take(&mut self.measure_again) && matches!(self.phase, Phase::Open) {
            self.stay_under_row(window, cx);
        }
        if let Some((_, column)) = self.place(window, cx) {
            let font = column.font(cx);
            let size = column.text_size(cx) * QUESTION_SIZE;
            let is_empty = self.input.read(cx).is_empty(cx);
            self.input.update(cx, |input, _| {
                input.set_text_style_refinement(TextStyleRefinement {
                    font_family: Some(font.family),
                    font_features: Some(font.features),
                    font_fallbacks: font.fallbacks,
                    font_weight: Some(font.weight),
                    font_style: Some(if is_empty {
                        FontStyle::Italic
                    } else {
                        FontStyle::Normal
                    }),
                    font_size: Some(size.into()),
                    line_height: Some((size * QUESTION_LINE).round().into()),
                    ..TextStyleRefinement::default()
                });
            });
        }
        let this = cx.entity();
        let for_wheel = this.clone();
        // The note is laid out before what is over it, so only from there on is its place that of
        // this frame.
        canvas(
            move |_, window, cx| {
                let mut drawing = this.update(cx, |this, cx| this.draw(window, cx))?;
                let mask = ContentMask {
                    bounds: drawing.room,
                };
                window.with_content_mask(Some(mask), |window| {
                    for (element, origin) in &mut drawing.elements {
                        let available =
                            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
                        element.prepaint_as_root(*origin, available, window, cx);
                    }
                });
                Some(drawing)
            },
            move |_, drawing: Option<Drawing>, window, cx| {
                let Some(mut drawing) = drawing else {
                    return;
                };
                let room = drawing.room;
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase.bubble() && room.contains(&event.position) {
                        for_wheel.update(cx, |this, cx| this.turn_wheel(event, window, cx));
                        cx.stop_propagation();
                    }
                });
                for (bounds, color) in drawing.veils {
                    window.paint_quad(fill(bounds, color));
                }
                let mask = ContentMask {
                    bounds: drawing.room,
                };
                window.with_content_mask(Some(mask), |window| {
                    for (element, _) in &mut drawing.elements {
                        element.paint(window, cx);
                    }
                });
            },
        )
    }
}

fn go_to_line(
    text: &Entity<Editor>,
    place: TypedPlace,
    record_history: bool,
    window: &mut Window,
    cx: &mut App,
) {
    text.update(cx, |text, cx| {
        let Some(buffer) = text.buffer().read(cx).as_singleton() else {
            return;
        };
        let (line, letter) = (place.line.saturating_sub(1), place.letter.saturating_sub(1));
        let place = buffer.read(cx).point_from_external_input(line, letter);
        if record_history {
            text.go_to_singleton_buffer_point(place, window, cx);
        } else {
            text.go_to_singleton_buffer_point_silently(place, window, cx);
        }
    });
}

/// Lets the words that were asked for shine for a while on the page they were found on.
fn shine(
    note: &Entity<Editor>,
    place: Range<Anchor>,
    asked: &Asked,
    window: &mut Window,
    cx: &mut App,
) {
    let ranges = {
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let start = place.start.to_offset(&snapshot);
        let source = snapshot.text_for_range(place).collect::<String>();
        let mut ranges = Vec::new();
        let mut offset = 0;
        for part in parts(&source) {
            let Part::Text(text) = part else {
                continue;
            };
            // The parts are slices of the source, in its order.
            offset += source[offset..].find(text).unwrap_or(0);
            for (range, word) in words_of(text) {
                if asked.lights_word(&word) {
                    let at = |place: usize| MultiBufferOffset(start.0 + offset + place);
                    ranges.push(
                        snapshot.anchor_after(at(range.start))
                            ..snapshot.anchor_before(at(range.end)),
                    );
                }
            }
            offset += text.len();
        }
        ranges
    };
    if ranges.is_empty() {
        return;
    }
    let has_motion = !cx.reduce_motion();
    let light = move |note: &mut Editor, share: f32, cx: &mut Context<Editor>| {
        let colors = cx.theme().colors();
        let color = colors.text.blend(colors.text_accent.opacity(share));
        note.highlight_text(
            HighlightKey::PickerPreview,
            ranges.clone(),
            HighlightStyle::color(color),
            cx,
        );
    };
    note.update(cx, |note, cx| light(note, 1., cx));
    let note = note.downgrade();
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(LIGHT_STAYS).await;
            const STEPS: u32 = 20;
            for step in 1..STEPS {
                if !has_motion {
                    break;
                }
                cx.background_executor().timer(LIGHT_GOES / STEPS).await;
                let share = 1. - step as f32 / STEPS as f32;
                note.update(cx, |note, cx| light(note, share, cx))?;
            }
            note.update(cx, |note, cx| {
                note.clear_highlights(HighlightKey::PickerPreview, cx);
            })
        })
        .detach_and_log_err(cx);
}

/// Makes a note of this name beside the one that is open, as the list of files does.
fn new_note(
    workspace: &mut Workspace,
    name: &str,
    opens: Opens,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Task<anyhow::Result<Box<dyn ItemHandle>>> {
    let project = workspace.project().clone();
    let open = workspace
        .active_item(cx)
        .and_then(|item| item.project_path(cx));
    let folder = open
        .as_ref()
        .and_then(|open| project.read(cx).worktree_for_id(open.worktree_id, cx))
        .or_else(|| project.read(cx).visible_worktrees(cx).next());
    let Some(folder) = folder else {
        return Task::ready(Err(anyhow::anyhow!("no folder is open")));
    };
    let folder = folder.read(cx);
    if folder.is_single_file() {
        // The files of another computer are not written from here.
        if !folder.is_local() {
            return Task::ready(Err(anyhow::anyhow!(crate::alone::NOT_MADE)));
        }
        let is_in_split = matches!(opens, Opens::Beside);
        let note = folder.abs_path();
        return crate::alone::new_note(note, name, is_in_split, workspace, window, cx);
    }
    let typed = match RelPath::from_unix_str(name) {
        Ok(typed) => typed,
        Err(error) => return Task::ready(Err(error)),
    };
    let open = open.filter(|open| open.worktree_id == folder.id());
    let path = suzuri_notes::new_note_path(
        typed,
        open.as_ref().map(|open| &*open.path),
        &folder.snapshot(),
    );
    // Its file is made when it is saved, so that nothing is left of a note without a word.
    let path = ProjectPath {
        worktree_id: folder.id(),
        path,
    };
    match opens {
        Opens::Here => workspace.open_path(path, None, true, window, cx),
        Opens::Beside => workspace.split_path(path, window, cx),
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
