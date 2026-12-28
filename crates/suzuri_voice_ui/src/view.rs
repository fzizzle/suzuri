//! What the voice draws on the note a talk is about. It shows what it is told
//! to and says what the student did. It knows no rules of the conversation.

use std::{ops::Range, rc::Rc, time::Duration};

use editor::{Editor, EditorEvent, TextOverlayContext};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, DispatchPhase, Entity,
    EntityId, EventEmitter, Focusable as _, HitboxBehavior, Hsla, InteractiveElement as _,
    IntoElement as _, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, Window, canvas, div, point, px, size,
};
use markdown_live_preview::{
    LayerElements, LayerOwner, NoteKey, PageLayer, Thing, ThingKind, bounds_of, chosen_row,
    is_same_note, reading::is_reading, set_layer_formulas, set_page_layer, text_column, thing_at,
    thing_containing, thing_nearest, thing_of_attention,
};
use multi_buffer::{Anchor, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use suzuri_voice::{claude_code::INSTALL_PAGE, context::Rows};
use ui::{ActiveTheme as _, Icon, IconName, StyledTypography as _, h_flex, v_flex};
use util::ResultExt as _;

use crate::{
    covers::rows_kept_from_view,
    drafts::Drafts,
    line::{Line, LineDrawing, LineLook, LinePlace},
    question_field::{self, FieldPlace},
    sentences::{NoticeAction, StripNotice},
    strip_keys::{self, StripKeys},
    timings::{LEVEL_EVERY, SCROLL_SETTLES, WORDS_LEAVE, WORDS_STAY},
    words::{Fade, NoticeStrip, WordStrip, Words},
};

/// The voice's part of a note, for tests to find.
pub(crate) const PAGE: &str = "suzuri-voice-page";

/// All that the voice draws has the colour of this player, which is neither
/// that of the cursor nor that of links.
const VOICE_PLAYER: usize = 2;

/// How far down the page one reads when nothing says where.
const READING_HEIGHT: f32 = 0.4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Microphone {
    On,
    Off,
    Missing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Listening,
    Hearing,
    Thinking(Microphone),
    Speaking(Microphone),
    NoAudio(Microphone),
    InWriting,
    WrittenAnswer,
    Paused,
    NeedsAttention,
}

impl Status {
    fn labels(self) -> (Microphone, &'static str) {
        use Microphone::{Off, On};
        match self {
            Self::Listening => (On, "Listening"),
            Self::Hearing => (On, "Speech detected"),
            Self::Thinking(mic) => (mic, "Thinking"),
            Self::Speaking(mic) => (mic, "Speaking"),
            Self::NoAudio(mic) => (mic, "No audio"),
            Self::InWriting => (Off, "In writing"),
            Self::WrittenAnswer => (Off, "Written answer"),
            Self::Paused => (Off, "Paused"),
            Self::NeedsAttention => (Off, "Needs attention"),
        }
    }
}

/// What the student did, for whoever runs the talk.
#[derive(Clone, Debug, PartialEq)]
pub enum UserRequest {
    /// Start a talk about this note, in place of the one going on, if any.
    Start {
        note: Entity<Editor>,
        by: StartedBy,
    },
    End,
    StopSpeech,
    PutAwayUnsent,
    Write(SharedString),
    Quiet(bool),
    Pause,
    Resume,
    Agree,
    Download,
    StopDownload,
    SignIn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartedBy {
    Voice,
    Writing,
}

/// One talk at a time. Earlier notes can still have their own unsent words.
#[derive(Default)]
pub struct TalkView {
    note: Option<WeakEntity<Editor>>,
    window: Option<AnyWindowHandle>,
    note_events: Option<Subscription>,
    is_talking: bool,
    pub(crate) is_covered: bool,
    /// Nothing is heard or spoken in the talk that is on.
    is_in_writing: bool,
    is_speaking: bool,
    line: Line,
    status: Option<Status>,
    /// Moves the line along with the microphone, only while it bends.
    follows_level: Option<Task<()>>,
    subject: Subject,
    /// Runs from a scroll until the page has come to rest.
    scroll_settles: Option<Task<()>>,
    /// An answer or a notice, with any unsent words below it.
    pub(crate) words: Option<WordStrip>,
    pub(crate) notice: Option<NoticeStrip>,
    pub(crate) unsent: Option<NoticeStrip>,
    pub(crate) waiting: Vec<Entity<TalkView>>,
    /// The last written answer, and how far it is scrolled. It is read on from there
    /// when something else has stood in its place.
    last_answer: Option<(Words, ScrollHandle)>,
    /// Takes the words or the notice away after a while.
    strip_leaves: Option<Task<()>>,
    /// The cursor was moved, or something was written, since the strip was drawn.
    has_cursor_worked: bool,
    /// The student works under the strip, which is off the page until the cursor
    /// is somewhere else.
    gives_way: bool,
    /// The student put the news of the download away. It does not come back with
    /// every megabyte.
    is_download_hidden: bool,
    /// The student put the words away with Escape. A sentence that is cut because
    /// of that does not bring them back.
    are_words_put_away: bool,
    /// The written answer that the student put away with Escape. The talk still
    /// counts it as what stands there, and shows it again after a notice or when
    /// the student comes back to the note.
    answer_put_away: Option<Words>,
    keys: StripKeys,
    /// Lets the note give the keyboard to the strip.
    next_part: Option<Subscription>,
    field: Option<Field>,
    drafts: Drafts,
    /// The note that a question was last written about.
    asked_about: Option<NoteKey>,
    /// What was sent, until something of the answer has come.
    sent: Option<Sent>,
    /// How often this was drawn on a note.
    #[cfg(test)]
    pub(crate) drawings: usize,
}

/// A question, and the note it was written about.
pub(crate) struct Sent {
    note: NoteKey,
    question: String,
}

/// The field a question is written in.
struct Field {
    note: WeakEntity<Editor>,
    place: Option<FieldPlace>,
}

/// What is being talked about, which the line lies beside.
#[derive(Default)]
struct Subject {
    beside: Option<Thing>,
    clicked: Option<Thing>,
    /// The row that was chosen when this was last drawn. The arrows choose one too.
    chosen: Option<Thing>,
    pointed_at: Option<Thing>,
    /// Finding a thing reads the whole note, so it is done only after something
    /// has happened, and in the frame that shows it.
    is_stale: bool,
    was_edited: bool,
    has_cursor_moved: bool,
}

impl EventEmitter<UserRequest> for TalkView {}

impl TalkView {
    /// Draws on this note from now on, and on no other.
    pub fn attach(&mut self, note: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        self.detach(cx);
        let same = |own: Entity<Editor>| is_same_note(own.read(cx), note.read(cx), cx);
        if let Some(i) = self
            .waiting
            .iter()
            .position(|v| v.read(cx).note().is_some_and(same))
        {
            self.unsent = self.waiting.swap_remove(i).update(cx, |view, cx| {
                let words = view.unsent.take();
                view.detach(cx);
                words
            });
        }
        self.note = Some(note.downgrade());
        self.window = Some(window.window_handle());
        self.note_events = Some(cx.subscribe(note, Self::note_event));
        self.next_part = Some(strip_keys::register(note, cx));
        self.subject.is_stale = true;
        self.hang_layer(note, true, cx);
        self.typeset_words(cx);
        cx.notify();
    }

    pub fn detach(&mut self, cx: &mut Context<Self>) {
        self.give_keyboard_back(cx);
        self.is_covered = false;
        let Some(note) = self.note.take() else {
            return;
        };
        let window = self.window.take();
        self.note_events = None;
        self.next_part = None;
        self.keys = StripKeys::default();
        self.follows_level = None;
        self.scroll_settles = None;
        self.subject = Subject::default();
        self.line.forget_page();
        let unsent = self.unsent.take();
        self.waiting.retain(|v| v.read(cx).unsent.is_some());
        if let Some(note) = note.upgrade() {
            if unsent.is_some() {
                let until_closed = cx.observe_release(&note, |view, _, cx| {
                    view.waiting.retain(|v| v.read(cx).note().is_some());
                });
                self.waiting.push(cx.new(|cx| Self {
                    note: Some(note.downgrade()),
                    window,
                    unsent,
                    note_events: Some(Subscription::join(
                        until_closed,
                        cx.subscribe(&note, Self::note_event),
                    )),
                    next_part: Some(strip_keys::register(&note, cx)),
                    ..Self::default()
                }));
            }
            self.hang_layer(&note, false, cx);
            if self.is_written_on(&note) {
                self.hang_layer(&note, true, cx);
            }
        }
        cx.notify();
    }

    fn hang_layer(&self, note: &Entity<Editor>, is_needed: bool, cx: &mut Context<Self>) {
        let waiting = || self.waiting.iter().find(|v| v.read(cx).is_drawn_on(note));
        let view = is_needed
            .then(|| cx.weak_entity())
            .or_else(|| waiting().map(Entity::downgrade));
        let layer = view.map(|view| {
            Rc::new(TalkLayer {
                view,
                note: note.entity_id(),
            }) as Rc<dyn PageLayer>
        });
        note.update(cx, |note, cx| {
            set_page_layer(note, LayerOwner::Voice, layer, cx)
        });
    }

    /// Makes room for the field at the foot of this note, with or without a talk
    /// about it.
    pub(crate) fn open_field(&mut self, note: &Entity<Editor>, cx: &mut Context<Self>) {
        if let Some(before) = self.field.as_ref().and_then(|field| field.note.upgrade()) {
            self.close_field(&before, cx);
            // What drew the field before has to close.
            cx.notify();
        }
        if self.is_drawn_on(note) {
            self.yield_foot(cx);
        }
        self.field = Some(Field {
            note: note.downgrade(),
            place: None,
        });
        if !self.is_drawn_on(note) {
            self.hang_layer(note, true, cx);
        }
        Self::bring_to_foot(note, cx);
    }

    /// Unsent words wait under a question field or another tool until it closes.
    fn yield_foot(&mut self, cx: &mut Context<Self>) {
        if !self.is_talking {
            self.give_question_back(cx);
            self.empty_strip(cx);
        }
    }

    fn bring_to_foot(note: &Entity<Editor>, cx: &mut App) {
        note.update(cx, |editor, cx| {
            markdown_live_preview::bring_to_foot(editor, LayerOwner::Voice, cx);
        });
    }

    pub(crate) fn close_field(&mut self, note: &Entity<Editor>, cx: &mut Context<Self>) {
        if !self.is_written_on(note) {
            return;
        }
        self.field = None;
        if !self.is_drawn_on(note) {
            self.hang_layer(note, false, cx);
        }
        note.update(cx, |_, cx| cx.notify());
    }

    pub(crate) fn field_is_at(&mut self, place: FieldPlace) {
        if let Some(field) = &mut self.field {
            field.place = Some(place);
        }
    }

    pub(crate) fn place_of_field(&self) -> Option<FieldPlace> {
        self.field.as_ref()?.place
    }

    /// Asks a question about `note`, in a talk that is started for it if there is
    /// none.
    pub(crate) fn write(
        &mut self,
        note: &Entity<Editor>,
        question: SharedString,
        cx: &mut Context<Self>,
    ) {
        let key = NoteKey::of(note.read(cx), cx);
        self.drafts.set(key.clone(), String::new(), cx);
        self.asked_about = Some(key);
        if !self.is_about(note, cx) {
            cx.emit(UserRequest::Start {
                note: note.clone(),
                by: StartedBy::Writing,
            });
        }
        cx.emit(UserRequest::Write(question));
    }

    pub(crate) fn question_is_sent(&mut self, question: &str, cx: &App) {
        let Some(note) = self.asked_about.clone() else {
            return;
        };
        let mut question = question.to_string();
        if let Some(before) = self.sent.take() {
            if before.note.is_same(&note, cx) {
                // The talk asks what is not answered yet once more, with this after it.
                question = format!("{} {question}", before.question);
            } else {
                self.keep_unanswered(before.note, before.question, cx);
            }
        }
        self.sent = Some(Sent { note, question });
    }

    pub(crate) fn answer_has_begun(&mut self) {
        self.sent = None;
    }

    /// What was sent gets no answer, and stands in the field when that opens.
    pub(crate) fn give_question_back(&mut self, cx: &mut Context<Self>) {
        if let Some(sent) = self.sent.take() {
            self.keep_unanswered(sent.note, sent.question, cx);
            cx.notify();
        }
    }

    /// What has been begun in the field since comes first.
    fn keep_unanswered(&mut self, note: NoteKey, question: String, cx: &App) {
        if self.drafts.of(&note, cx).is_empty() {
            self.drafts.set(note, question, cx);
        }
    }

    pub(crate) fn will_return_question(&self, note: &NoteKey, cx: &App) -> bool {
        self.drafts.of(note, cx).is_empty()
            && self
                .sent
                .as_ref()
                .is_some_and(|sent| sent.note.is_same(note, cx))
    }

    /// Only subtract words just returned by ending the talk. A waiting draft
    /// can begin with exactly the same letters.
    pub(crate) fn return_question(
        &mut self,
        note: NoteKey,
        words: &str,
        returned: bool,
        cx: &mut Context<Self>,
    ) {
        self.empty_strip(cx);
        let draft = self.drafts.of(&note, cx);
        let more = if returned {
            words.strip_prefix(draft).unwrap_or(words).trim_start()
        } else {
            words
        };
        if !more.is_empty() {
            let text = if draft.is_empty() {
                more.to_owned()
            } else {
                format!("{draft}\n{more}")
            };
            self.drafts.set(note, text, cx);
        }
    }

    /// What was written about `note` and not sent.
    pub(crate) fn draft(&self, note: &Entity<Editor>, cx: &App) -> String {
        self.drafts
            .of(&NoteKey::of(note.read(cx), cx), cx)
            .to_string()
    }

    pub(crate) fn keep_draft(&mut self, note: &Entity<Editor>, draft: String, cx: &App) {
        self.drafts.set(NoteKey::of(note.read(cx), cx), draft, cx);
    }

    pub(crate) fn sent(&mut self) -> &mut Option<Sent> {
        &mut self.sent
    }

    fn is_drawn_on(&self, note: &Entity<Editor>) -> bool {
        let own_note = self.note.as_ref();
        own_note.is_some_and(|own_note| own_note.entity_id() == note.entity_id())
    }

    pub(crate) fn is_written_on(&self, note: &Entity<Editor>) -> bool {
        let field = self.field.as_ref();
        field.is_some_and(|field| field.note.entity_id() == note.entity_id())
    }

    /// Whether a talk is on, as whoever runs it says.
    pub fn set_talking(&mut self, is_talking: bool, cx: &mut Context<Self>) {
        if self.is_talking != is_talking {
            self.is_talking = is_talking;
            self.status = None;
            self.offers_changed(cx);
        }
    }

    /// Whether speech can still be asked for in the talk that is on.
    pub(crate) fn set_in_writing(&mut self, is_in_writing: bool) {
        self.is_in_writing = is_in_writing;
    }

    pub fn set_speaking(&mut self, is_speaking: bool, cx: &mut Context<Self>) {
        if self.is_speaking != is_speaking {
            self.is_speaking = is_speaking;
            self.offers_changed(cx);
        }
    }

    pub(crate) fn set_status(&mut self, status: Status, cx: &mut App) {
        if self.status.replace(status) != Some(status) {
            self.redraw(cx);
        }
    }

    /// What the line says. `None` takes it off the page.
    pub fn set_look(&mut self, look: Option<LineLook>, cx: &mut Context<Self>) {
        if self.line.look() == look {
            return;
        }
        self.line.set_look(look, cx.background_executor().now());
        self.subject.is_stale = true;
        if look.is_none() {
            self.follows_level = None;
            self.scroll_settles = None;
        }
        // The student speaks and has read enough.
        if look == Some(LineLook::Hearing)
            && let Some(strip) = &self.notice
            && strip.notice.leaves_after.is_some()
        {
            self.clear_notice(cx);
        }
        self.redraw(cx);
    }

    #[cfg(test)]
    pub(crate) fn look(&self) -> Option<LineLook> {
        self.line.look()
    }

    /// What the microphone hears, from 0 to 1, as often as it is known.
    pub fn set_level(&mut self, level: f32, cx: &mut Context<Self>) {
        if self.note.is_none() || self.line.look().is_none() {
            return;
        }
        self.line
            .set_level(if cx.reduce_motion() { 0. } else { level });
        if self.follows_level.is_some() || !self.line.follows_level() {
            return;
        }
        self.follows_level = Some(cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(LEVEL_EVERY).await;
                let goes_on = view.update(cx, |view, cx| {
                    // It may have been switched on since the last level.
                    if cx.reduce_motion() {
                        view.line.set_level(0.);
                    }
                    view.line.step_level();
                    view.redraw(cx);
                    let goes_on = view.line.follows_level();
                    if !goes_on {
                        view.follows_level = None;
                    }
                    goes_on
                });
                if !matches!(goes_on, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// What Claude is talking about, if it is in this note.
    pub fn point_at(&mut self, thing: Option<Thing>, cx: &mut Context<Self>) {
        self.subject.pointed_at = thing;
        self.find_subject_again(cx);
    }

    /// What the student means by "this", which is what the line lies beside.
    pub fn this(&self, cx: &mut App) -> Option<Thing> {
        let note = self.note()?;
        if self.line.look().is_some()
            && !self.subject.is_stale
            && !self.is_choice_new(&note, cx)
            && let Some(beside) = &self.subject.beside
            // Until the page has settled it can be scrolled away.
            && bounds_of(&note, beside, cx).is_some()
            && !is_in(
                &note,
                beside,
                &rows_kept_from_view(note.read(cx), note.entity_id(), cx),
                cx,
            )
        {
            return Some(beside.clone());
        }
        self.find_subject(&note, cx)
    }

    /// Shows these words in place of what was at the foot of the page. Without
    /// any, it takes away the words that are there.
    pub fn show_words(&mut self, words: Words, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.are_words_put_away) && words.cut {
            return;
        }
        if self.answer_put_away.as_ref() == Some(&words) {
            // The answer would have taken the place of this.
            if !self.has_news_of_download() {
                self.clear_notice(cx);
            }
            return;
        }
        if !words.is_empty() {
            self.answer_put_away = None;
        }
        let fade = Fade::in_place_of(self.strip_fade().copied(), cx.background_executor().now());
        let mut words = WordStrip::new(words, self.words.take(), fade);
        if words.is_none() && self.notice.is_some() {
            return;
        }
        if let Some(answer) = words.as_mut().filter(|words| words.stays()) {
            match &self.last_answer {
                Some((before, scroll)) if before == answer.words() => {
                    answer.scroll = scroll.clone();
                }
                _ => self.last_answer = Some((answer.words().clone(), answer.scroll.clone())),
            }
        }
        self.strip_leaves = None;
        self.show_over_cursor();
        self.notice = None;
        self.keep_keyboard(cx);
        self.words = words;
        self.typeset_words(cx);
        self.redraw(cx);
    }

    /// Nothing more is said for now. The words leave after a while, unless they
    /// are a written answer.
    pub fn words_finished(&mut self, cx: &mut Context<Self>) {
        let can_leave = |words: &WordStrip| !words.stays() && !words.fade.is_leaving();
        if self.words.as_ref().is_some_and(can_leave) {
            self.clear_strip_after(WORDS_STAY, cx);
        }
    }

    /// Takes the words off the page.
    pub fn clear_words(&mut self, cx: &mut Context<Self>) {
        if self.words.is_some() {
            self.clear_strip(cx);
        }
    }

    pub(crate) fn show_unsent(&mut self, parts: &[String], cx: &mut Context<Self>) {
        if self
            .unsent
            .as_ref()
            .map_or(&[][..], |strip| strip.notice.interrupted.as_slice())
            == parts
        {
            return;
        }
        self.unsent = (!parts.is_empty()).then(|| NoticeStrip {
            notice: StripNotice::interrupted(parts),
            scroll: Some(ScrollHandle::new()),
            fade: Fade::in_place_of(None, cx.background_executor().now()),
        });
        self.keep_keyboard(cx);
        self.redraw(cx);
    }

    fn put_away_unsent(&mut self, cx: &mut Context<Self>) {
        self.show_unsent(&[], cx);
        if self.is_talking {
            cx.emit(UserRequest::PutAwayUnsent);
        } else if self.strip_fade().is_none() {
            self.detach(cx);
        }
    }

    fn actions(&self) -> impl Iterator<Item = NoticeAction> + '_ {
        self.notice
            .iter()
            .chain(&self.unsent)
            .filter(|strip| !strip.fade.is_leaving())
            .flat_map(|strip| strip.notice.actions.iter().copied())
    }

    /// Shows a notice in place of what was at the foot of the page, or takes the
    /// one that is there away. News of the download waits until there is room.
    pub fn show_notice(&mut self, notice: Option<StripNotice>, cx: &mut Context<Self>) {
        let Some(notice) = notice else {
            self.clear_notice(cx);
            return;
        };
        if notice.progress.is_some() {
            let is_taken = !self.has_news_of_download()
                && self.strip_fade().is_some_and(|fade| !fade.is_leaving());
            if is_taken || self.is_download_hidden {
                return;
            }
        }
        if notice.progress.is_none() || !self.has_news_of_download() {
            self.show_over_cursor();
        }
        let fade = Fade::in_place_of(self.strip_fade().copied(), cx.background_executor().now());
        if self.words.take().is_some() {
            self.typeset_words(cx);
        }
        self.strip_leaves = None;
        if let Some(time) = notice.leaves_after {
            self.clear_strip_after(time, cx);
        }
        self.are_words_put_away = false;
        self.notice = Some(NoticeStrip {
            notice,
            fade,
            scroll: None,
        });
        self.keep_keyboard(cx);
        self.redraw(cx);
    }

    /// What is new is to be seen first of all, wherever the cursor is.
    fn show_over_cursor(&mut self) {
        self.has_cursor_worked = false;
        self.gives_way = false;
    }

    /// Whether what stands at the foot, and is so high, is in the way of somebody
    /// who writes there.
    fn is_in_the_way(
        &mut self,
        height: Pixels,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        cx: &App,
    ) -> bool {
        let has_cursor_worked = std::mem::take(&mut self.has_cursor_worked);
        let top = page.text_bounds.size.height - height;
        let is_over_cursor = seen_cursor(page, note, cx)
            .is_some_and(|cursor_y| cursor_y + page.line_height - top > px(0.5));
        // The field has the keyboard while it is open.
        self.gives_way =
            is_over_cursor && self.field.is_none() && (self.gives_way || has_cursor_worked);
        self.gives_way
    }

    fn clear_notice(&mut self, cx: &mut Context<Self>) {
        if self.notice.is_some() {
            self.clear_strip(cx);
        }
    }

    /// Whether nothing is on a page but a notice that leaves by itself.
    pub(crate) fn has_room_for_news(&self) -> bool {
        self.note().is_none()
            || self
                .notice
                .as_ref()
                .is_some_and(|strip| strip.notice.leaves_after.is_some())
    }

    fn has_news_of_download(&self) -> bool {
        self.notice
            .as_ref()
            .is_some_and(|strip| strip.notice.progress.is_some())
    }

    /// The student chose something that can be done about the notice.
    pub(crate) fn press(
        &mut self,
        action: NoticeAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.actions().any(|offered| offered == action) {
            return;
        }
        let request = match action {
            NoticeAction::Copy => {
                if let Some(strip) = &self.unsent {
                    let text = strip.notice.interrupted.join(" ");
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    self.put_away_unsent(cx);
                }
                return;
            }
            NoticeAction::InstallClaudeCode => {
                cx.open_url(INSTALL_PAGE);
                return;
            }
            // These say what is wrong until it is not any more.
            NoticeAction::SignIn => {
                cx.emit(UserRequest::SignIn);
                return;
            }
            NoticeAction::WriteInstead => {
                if let Some(note) = self.note()
                    && let Some(workspace) = note.read(cx).workspace()
                {
                    // What gets it back when the field closes.
                    window.focus(&note.focus_handle(cx), cx);
                    // The field reads this view.
                    window.defer(cx, move |window, cx| {
                        workspace.update(cx, |workspace, cx| {
                            question_field::open(note, workspace, window, cx)
                        });
                    });
                }
                return;
            }
            NoticeAction::Agree => UserRequest::Agree,
            NoticeAction::Download => {
                self.is_download_hidden = false;
                UserRequest::Download
            }
            NoticeAction::StopDownload => UserRequest::StopDownload,
            NoticeAction::NotNow => UserRequest::End,
        };
        self.clear_strip(cx);
        cx.emit(request);
    }

    /// Puts away what is at the foot of the page. Returns whether there was
    /// something.
    fn dismiss(&mut self, cx: &mut Context<Self>) -> bool {
        if self.unsent.is_some() && !self.gives_way && !self.is_speaking {
            self.put_away_unsent(cx);
            return true;
        }
        if self.note.is_none() || self.strip_fade().is_none_or(|fade| fade.is_leaving()) {
            return false;
        }
        // What cannot be seen is not what the key is for, unless it sounds.
        if self.gives_way && !self.is_speaking {
            return false;
        }
        self.is_download_hidden |= self.has_news_of_download();
        let answer = self.words.as_ref().filter(|strip| strip.stays());
        let answer = answer.map(|strip| strip.words().clone());
        let is_answer = answer.is_some();
        self.answer_put_away = answer.or(self.answer_put_away.take());
        self.clear_strip(cx);
        if !self.is_talking {
            self.give_question_back(cx);
        }
        self.are_words_put_away |= self.is_speaking;
        // Nothing sounds with a written answer, but the line lies there for it.
        if self.is_speaking || is_answer {
            cx.emit(UserRequest::StopSpeech);
        }
        true
    }

    /// Whether the last written answer is off the page because of that.
    pub(crate) fn is_answer_put_away(&self) -> bool {
        self.answer_put_away.is_some()
    }

    /// The action that the keyboard is on.
    pub(crate) fn chosen_action(&self, window: &Window) -> Option<usize> {
        match self.keys.chosen(window)? {
            None => Some(0),
            Some(action) => self.actions().position(|a| a == action),
        }
    }

    /// Gives the keyboard to the first thing that can be done about the notice, or
    /// to a written answer that is longer than its place. Returns whether there is
    /// one and it did not have it before.
    pub(crate) fn focus_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.is_covered || self.field.is_some() {
            return false;
        }
        let has_actions = self.actions().next().is_some();
        let has_more = self
            .words
            .as_ref()
            .is_some_and(|words| !words.fade.is_leaving() && words.can_scroll());
        if !(has_actions || has_more) || self.keys.chosen(window).is_some() {
            return false;
        }
        self.show_over_cursor();
        let first = self.actions().next();
        self.keys.choose(first, window, cx);
        true
    }

    pub(crate) fn choose_next_action(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.actions().count();
        if let Some(chosen) = self.chosen_action(window)
            && count > 0
        {
            let step = if forward { 1 } else { count - 1 };
            let next = self.actions().nth((chosen + step) % count);
            self.keys.choose(next, window, cx);
        }
    }

    pub(crate) fn scroll_strip(
        &mut self,
        key: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_scrolled = self.words.as_ref().is_some_and(|words| words.scroll(key))
            || self
                .unsent
                .as_ref()
                .and_then(|strip| strip.scroll.as_ref())
                .is_some_and(|scroll| {
                    let line = window.text_style().font_size.to_pixels(window.rem_size())
                        * crate::words::SAID_LINE;
                    crate::words::scroll_by_key(scroll, key, line)
                });
        if is_scrolled {
            self.redraw(cx);
        }
        is_scrolled
    }

    pub(crate) fn press_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Some(action)) = self.keys.chosen(window) {
            self.press(action, window, cx);
        }
    }

    pub(crate) fn give_keyboard_back(&mut self, cx: &mut Context<Self>) {
        self.keep_keyboard_within(&[], cx);
    }

    fn keep_keyboard(&mut self, cx: &mut Context<Self>) {
        let actions = self.actions().collect::<Vec<_>>();
        self.keep_keyboard_within(&actions, cx);
    }

    fn keep_keyboard_within(&mut self, actions: &[NoticeAction], cx: &mut Context<Self>) {
        if let (Some(window), Some(note)) = (self.window, self.note()) {
            self.keys
                .keep_within(actions, note.focus_handle(cx), window, cx);
        }
    }

    fn strip_fade(&mut self) -> Option<&mut Fade> {
        match (&mut self.words, &mut self.notice) {
            (Some(words), _) => Some(&mut words.fade),
            (None, Some(notice)) => Some(&mut notice.fade),
            (None, None) => None,
        }
    }

    fn clear_strip_after(&mut self, time: Duration, cx: &mut Context<Self>) {
        self.strip_leaves = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(time).await;
            view.update(cx, |view, cx| view.clear_strip(cx)).log_err();
        }));
    }

    fn clear_strip(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(fade) = self.strip_fade().filter(|fade| !fade.is_leaving()) else {
            return;
        };
        if cx.reduce_motion() {
            self.empty_strip(cx);
            return;
        }
        fade.leave(now);
        self.keep_keyboard(cx);
        self.strip_leaves = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(WORDS_LEAVE).await;
            view.update(cx, |view, cx| view.empty_strip(cx)).log_err();
        }));
        self.redraw(cx);
    }

    fn empty_strip(&mut self, cx: &mut Context<Self>) {
        self.words = None;
        self.notice = None;
        self.keep_keyboard(cx);
        self.strip_leaves = None;
        self.typeset_words(cx);
        self.redraw(cx);
        // The last thing to read has gone, and there is no talk that goes on.
        if !self.is_talking && self.unsent.is_none() {
            self.detach(cx);
        }
    }

    /// Has the note typeset the formulas of the words that are on it now.
    fn typeset_words(&self, cx: &mut Context<Self>) {
        let Some(note) = self.note() else {
            return;
        };
        let (texts, formulas) = match &self.words {
            Some(words) => words.formulas(),
            None => Default::default(),
        };
        note.update(cx, |note, cx| {
            set_layer_formulas(note, LayerOwner::Voice, &texts, formulas, cx)
        });
    }

    /// The note that is drawn on.
    pub fn note(&self) -> Option<Entity<Editor>> {
        self.note.as_ref()?.upgrade()
    }

    pub fn is_talking(&self) -> bool {
        self.is_talking
    }

    pub fn is_speaking(&self) -> bool {
        self.is_speaking
    }

    /// Whether the note that is drawn on is in this window. Without such a note
    /// no window is the wrong one.
    pub(crate) fn is_in(&self, window: &Window) -> bool {
        self.window
            .is_none_or(|own_window| own_window == window.window_handle())
    }

    /// Whether the talk that is on is about this note, in whichever pane.
    pub(crate) fn is_about(&self, note: &Entity<Editor>, cx: &App) -> bool {
        let Some(own_note) = &self.note else {
            return self.is_talking;
        };
        let own_note = own_note.upgrade();
        // Asked from a window of another folder, the talk moves there, where it can be seen.
        self.is_talking
            && own_note.is_some_and(|own_note| {
                own_note.read(cx).project() == note.read(cx).project()
                    && is_same_note(own_note.read(cx), note.read(cx), cx)
            })
    }

    /// Starts a talk about `note`, the note in front, or ends the one that is
    /// on. One in writing goes on aloud first, unless a question is being written.
    /// Does nothing with neither. Returns whether it did something.
    pub(crate) fn toggle(&mut self, note: Option<Entity<Editor>>, cx: &mut Context<Self>) -> bool {
        if let Some(note) = note {
            let same_talk = self.is_about(&note, cx);
            let bring_back = same_talk && self.is_covered;
            if bring_back {
                Self::bring_to_foot(&note, cx);
            }
            // A resting talk begun in writing needs both its place and speech.
            if !same_talk || self.is_in_writing && self.field.is_none() {
                cx.emit(UserRequest::Start {
                    note,
                    by: StartedBy::Voice,
                });
                return true;
            }
            if bring_back {
                return true;
            }
        }
        if self.is_talking {
            cx.emit(UserRequest::End);
        }
        self.is_talking
    }

    /// Ends the talk and takes everything off the page at once.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        if self.is_talking {
            cx.emit(UserRequest::End);
        }
        self.set_speaking(false, cx);
        self.set_talking(false, cx);
        self.set_in_writing(false);
        self.set_look(None, cx);
        self.unsent = None;
        self.empty_strip(cx);
        self.is_download_hidden = false;
        self.answer_put_away = None;
        self.last_answer = None;
        self.detach(cx);
    }

    /// Which commands are offered is worked out when the window is drawn.
    fn offers_changed(&self, cx: &mut Context<Self>) {
        cx.notify();
        cx.refresh_windows();
    }

    /// A pane keeps what it has drawn until its own note changes, and not when
    /// something does that the note has only read.
    fn redraw(&self, cx: &mut App) {
        if let Some(note) = &self.note {
            cx.notify(note.entity_id());
        }
    }

    fn find_subject_again(&mut self, cx: &mut Context<Self>) {
        self.subject.is_stale = true;
        self.redraw(cx);
    }

    fn note_event(&mut self, _: Entity<Editor>, event: &EditorEvent, cx: &mut Context<Self>) {
        match event {
            EditorEvent::SelectionsChanged { .. } => {
                self.has_cursor_worked = true;
                self.subject.has_cursor_moved = true;
                self.find_subject_again(cx);
            }
            EditorEvent::BufferEdited | EditorEvent::Reparsed(_) => {
                self.subject.was_edited = true;
                self.find_subject_again(cx);
            }
            EditorEvent::ScrollPositionChanged { .. } if self.line.look().is_some() => {
                self.scroll_settles = Some(cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(SCROLL_SETTLES).await;
                    view.update(cx, |view, cx| {
                        view.scroll_settles = None;
                        view.find_subject_again(cx);
                    })
                    .log_err();
                }));
            }
            _ => {}
        }
    }

    fn clicked(&mut self, note: &Entity<Editor>, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.subject.clicked = thing_at(note, at, cx);
        self.find_subject_again(cx);
    }

    /// The first of these that is on screen: what is selected, what was clicked
    /// last, what the cursor is in, what Claude pointed at last, and what is
    /// nearest to where one reads. While Claude speaks, what it points at comes
    /// before all of them.
    fn find_subject(&self, note: &Entity<Editor>, cx: &mut App) -> Option<Thing> {
        let kept = rows_kept_from_view(note.read(cx), note.entity_id(), cx);
        let attention = thing_of_attention(note, cx).filter(|thing| !is_in(note, thing, &kept, cx));
        let on_screen = |thing: &Option<Thing>| {
            thing.clone().filter(|thing| {
                bounds_of(note, thing, cx).is_some() && !is_in(note, thing, &kept, cx)
            })
        };
        let pointed_at = on_screen(&self.subject.pointed_at);
        if self.line.look() == Some(LineLook::Speaking) && pointed_at.is_some() {
            return pointed_at;
        }
        if attention
            .as_ref()
            .is_some_and(|thing| is_selected(note, thing, cx))
        {
            return attention;
        }
        on_screen(&self.subject.clicked)
            .or(attention)
            .or(pointed_at)
            .or_else(|| {
                let page = note.read(cx).drawn_text()?.bounds();
                thing_nearest(note, page.top() + page.size.height * READING_HEIGHT, cx)
                    .filter(|thing| !is_in(note, thing, &kept, cx))
            })
    }

    /// Brings what was clicked and pointed at up to date with the note.
    fn keep_up(&mut self, note: &Entity<Editor>, cx: &mut App) {
        let subject = &mut self.subject;
        if std::mem::take(&mut subject.was_edited) {
            for thing in [&mut subject.clicked, &mut subject.pointed_at] {
                *thing = thing.take().and_then(|thing| found_again(note, thing, cx));
            }
        }
        // A click puts the cursor where it was made. Once the cursor goes on
        // from there, the click is what the student was at before. A chosen row
        // says nothing of the cursor: until the button is let go, it is the one
        // from before the click.
        if std::mem::take(&mut subject.has_cursor_moved)
            && chosen_row(note.read(cx)).is_none()
            && let Some(clicked) = &subject.clicked
            && let Some(attention) = thing_of_attention(note, cx)
            && !overlap(clicked, &attention, &text_of(note, cx))
        {
            subject.clicked = None;
        }
    }

    /// Whether another row is chosen than when this was last drawn, or none any
    /// more. The note says nothing when that happens, but it is drawn again.
    fn is_choice_new(&self, note: &Entity<Editor>, cx: &App) -> bool {
        match (&self.subject.chosen, chosen_row(note.read(cx))) {
            (Some(before), Some(chosen)) => !before.is_same(chosen, &text_of(note, cx)),
            (before, chosen) => before.is_some() || chosen.is_some(),
        }
    }

    /// A row that is chosen now is what the student was at last, also once it is
    /// let go.
    fn follow_choice(&mut self, note: &Entity<Editor>, cx: &App) {
        if !self.is_choice_new(note, cx) {
            return;
        }
        let chosen = chosen_row(note.read(cx)).cloned();
        if chosen.is_some() {
            self.subject.clicked = chosen.clone();
        }
        self.subject.chosen = chosen;
        self.subject.is_stale = true;
    }

    /// Whether the line is seen beside something at `range` of the note it is on.
    fn is_line_beside(&self, range: &Range<Anchor>, text: &MultiBufferSnapshot, cx: &App) -> bool {
        let now = cx.background_executor().now();
        self.line.at(now, cx.reduce_motion()).is_some()
            && self.subject.beside.as_ref().is_some_and(|beside| {
                beside.range.start.to_offset(text) < range.end.to_offset(text)
                    && range.start.to_offset(text) < beside.range.end.to_offset(text)
            })
    }

    /// Finds what the line lies beside. Returns whether that is another thing
    /// than before.
    fn choose_subject(&mut self, note: &Entity<Editor>, cx: &mut App) -> bool {
        let subject = self.find_subject(note, cx);
        let is_same = match (&self.subject.beside, &subject) {
            (Some(before), Some(subject)) => before.is_same(subject, &text_of(note, cx)),
            (before, subject) => before.is_none() && subject.is_none(),
        };
        self.subject.beside = subject;
        !is_same
    }

    fn draw_line(
        &mut self,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        foot: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<LineDrawing> {
        let now = cx.background_executor().now();
        self.follow_choice(note, cx);
        let is_stale = std::mem::take(&mut self.subject.is_stale);
        if is_stale {
            self.keep_up(note, cx);
        }
        if self.line.look().is_some() {
            let mut is_another_thing = is_stale && self.choose_subject(note, cx);
            let mut place = self.place_of_line(page, note, foot, cx);
            // It can also get out of sight without a scroll, in a smaller window.
            if place.is_none()
                && !is_stale
                && self.scroll_settles.is_none()
                && self.subject.beside.is_some()
            {
                is_another_thing = self.choose_subject(note, cx);
                place = self.place_of_line(page, note, foot, cx);
            }
            // The microphone is never open without a sign of it.
            if place.is_none() && self.scroll_settles.is_none() {
                place = Some(place_beside_nothing(page, note, foot, cx));
            }
            self.line.lie_at(place, is_another_thing, now);
        }
        let reduce_motion = cx.reduce_motion();
        if self.line.needs_frame(now, reduce_motion) {
            window.request_animation_frame();
        }
        self.line.at(now, reduce_motion)
    }

    fn place_of_line(
        &self,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        foot: Pixels,
        cx: &App,
    ) -> Option<LinePlace> {
        let thing = self.subject.beside.as_ref()?;
        let bounds = above_foot(bounds_of(note, thing, cx)?, page, foot);
        let room = bounds.left() - page.text_bounds.left();
        let edge = note
            .read(cx)
            .last_bounds()
            .map_or(page.text_bounds.left(), |bounds| bounds.left());
        Some(LinePlace::beside(bounds, thing.kind, room, edge))
    }

    fn draw(
        &mut self,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayerElements {
        #[cfg(test)]
        {
            self.drawings += 1;
        }
        let mut elements = LayerElements::default();
        let has_field = self.is_written_on(note);
        let mut foot = px(0.);
        let status_height = self.status.map_or(px(0.), |_| window.rem_size() * 1.65);
        if has_field {
            let column = text_column(page, note, window, cx);
            elements.foot = Some(question_field::make_room(column, cx.weak_entity(), window));
            foot = question_field::height(window);
        } else if self.is_drawn_on(note)
            && !self.is_covered
            && let Some((strip, height)) = self.draw_strip(page, note, window, cx)
            && !self.is_in_the_way(height + status_height, page, note, cx)
        {
            elements.foot = Some(strip);
            foot = height;
        }
        if self.is_drawn_on(note) && !self.is_covered {
            if let Some(status) = self.status {
                let (microphone, activity) = status.labels();
                let (mic, icon) = match microphone {
                    Microphone::On => ("Mic on", IconName::Mic),
                    Microphone::Off => ("Mic off", IconName::MicMute),
                    Microphone::Missing => ("No microphone", IconName::MicMute),
                };
                let label = |text: &'static str| div().debug_selector(|| text.into()).child(text);
                let row = h_flex().h(status_height).px_2().gap_1p5().justify_end();
                let row = row.font_ui(cx).text_ui(cx).bg(crate::words::background(cx));
                let row = row.id("microphone").role(Role::Status);
                let row = row
                    .aria_label(format!("{mic}, {activity}"))
                    .child(Icon::new(icon))
                    .child(label(mic))
                    .child("·")
                    .child(label(activity));
                let limit = page.text_bounds.size.height - status_height;
                let cursor = seen_cursor(page, note, cx);
                let row = if foot == px(0.) && cursor.is_some_and(|y| y > limit - page.line_height)
                {
                    row.absolute().right_0().bottom(limit)
                } else {
                    foot += status_height;
                    row.w_full()
                };
                let strip = v_flex().children(elements.foot.take()).child(row);
                elements.foot = Some(strip.into_any_element());
            }
            let line = self.draw_line(page, note, foot, window, cx);
            elements.over_page = Some(self.over_page(line, page, note, cx));
        }
        elements
    }

    /// The strip, and how much of the page it hides.
    fn draw_strip(
        &mut self,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, Pixels)> {
        self.keys.forget_unused(window);
        let now = cx.background_executor().now();
        let unsent = self.unsent.as_ref().map(|strip| strip.fade);
        let mut fades = self.strip_fade().copied().into_iter().chain(unsent);
        if fades.any(|fade| fade.needs_frame(now, cx.reduce_motion())) {
            window.request_animation_frame();
        }
        let mut elements = v_flex();
        let mut height = px(0.);
        if let Some(words) = &mut self.words {
            let focus = self.keys.handle(None, window);
            let (element, h) = words.draw(page, note, now, focus, window, cx);
            elements = elements.child(element);
            height += h;
        }
        let (color, view) = (voice_color(cx), cx.weak_entity());
        for notice in self.notice.iter().chain(&self.unsent) {
            let (element, h) = notice.draw(page, note, now, color, &self.keys, &view, window, cx);
            elements = elements.child(element);
            height += h;
        }
        (height > px(0.)).then(|| (elements.into_any_element(), height))
    }

    /// The line, on an element that sees clicks and lets them through.
    fn over_page(
        &self,
        line: Option<LineDrawing>,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = cx.weak_entity();
        let note = note.clone();
        let color = voice_color(cx);
        let drawing = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                if let (Some(line), Some(color)) = (line, color) {
                    line.paint(color, window);
                }
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && event.button == MouseButton::Left
                        && hitbox.is_hovered(window)
                    {
                        view.update(cx, |view, cx| view.clicked(&note, event.position, cx))
                            .log_err();
                    }
                });
            },
        )
        .size_full();
        div()
            .debug_selector(|| PAGE.into())
            .w(page.text_bounds.size.width)
            .h(page.text_bounds.size.height)
            .child(drawing)
            .into_any_element()
    }
}

/// What is seen of these bounds above the foot of the page, or the last row there
/// when that is nothing.
fn above_foot(bounds: Bounds<Pixels>, page: &TextOverlayContext, foot: Pixels) -> Bounds<Pixels> {
    let lowest = page.text_bounds.bottom() - foot;
    if bounds.bottom() <= lowest {
        return bounds;
    }
    let least_height = bounds.size.height.min(page.line_height);
    let top = bounds.top().min(lowest - least_height);
    Bounds::from_corners(
        point(bounds.left(), top.max(page.text_bounds.top())),
        point(bounds.right(), lowest),
    )
}

/// A row high where the text begins, by the cursor or where one reads.
fn place_beside_nothing(
    page: &TextOverlayContext,
    note: &Entity<Editor>,
    foot: Pixels,
    cx: &App,
) -> LinePlace {
    let height = page.text_bounds.size.height * READING_HEIGHT;
    let row_y = seen_cursor(page, note, cx).unwrap_or(height).max(px(0.));
    let row = Bounds::new(
        page.text_bounds.origin + point(page.margin, row_y),
        size(px(0.), page.line_height),
    );
    let row = above_foot(row, page, foot);
    LinePlace::beside(row, ThingKind::Text, page.margin, page.text_bounds.left())
}

/// The row of the cursor, unless the note is read. A click on a page leaves one
/// behind that nobody sees.
fn seen_cursor(page: &TextOverlayContext, note: &Entity<Editor>, cx: &App) -> Option<Pixels> {
    page.cursor_y.filter(|_| !is_reading(note.read(cx)))
}

fn voice_color(cx: &App) -> Option<Hsla> {
    let players = &cx.theme().players().0;
    // A theme need not have three.
    let player = players.get(VOICE_PLAYER).or(players.first())?;
    Some(player.cursor)
}

fn text_of(note: &Entity<Editor>, cx: &App) -> MultiBufferSnapshot {
    note.read(cx).buffer().read(cx).snapshot(cx)
}

fn overlap(thing: &Thing, other: &Thing, text: &MultiBufferSnapshot) -> bool {
    thing.range.start.to_offset(text) <= other.range.end.to_offset(text)
        && other.range.start.to_offset(text) <= thing.range.end.to_offset(text)
}

/// Whether the student has selected something in the thing they are at, or the
/// thing itself.
fn is_selected(note: &Entity<Editor>, attention: &Thing, cx: &App) -> bool {
    // Nothing else has the attention on a page.
    if is_reading(note.read(cx)) {
        return true;
    }
    let text = text_of(note, cx);
    let selection = note.read(cx).selections.newest_anchor().range();
    let start = selection.start.to_offset(&text);
    let end = selection.end.to_offset(&text);
    // The cursor stays where it was when a picture or a cell is selected.
    let is_cursor_elsewhere = start < attention.range.start.to_offset(&text)
        || attention.range.end.to_offset(&text) < end;
    let is_widget = matches!(attention.kind, ThingKind::Picture | ThingKind::Table);
    start != end || is_widget && is_cursor_elsewhere
}

/// The thing after an edit. What is typed at the end of a paragraph or a row
/// has joined it, also when it is the next one.
fn found_again(note: &Entity<Editor>, thing: Thing, cx: &App) -> Option<Thing> {
    let text = text_of(note, cx);
    let start = thing.range.start;
    if start.to_offset(&text) >= thing.range.end.to_offset(&text) {
        return None;
    }
    match thing.kind {
        ThingKind::Text | ThingKind::FormulaRow { .. } => thing_containing(note, start..start, cx),
        _ => Some(thing),
    }
}

struct TalkLayer {
    view: WeakEntity<TalkView>,
    /// The note it hangs on, which is not always the one with the line.
    note: EntityId,
}

impl PageLayer for TalkLayer {
    fn draw(
        &self,
        page: &TextOverlayContext,
        note: &Entity<Editor>,
        window: &mut Window,
        cx: &mut App,
    ) -> LayerElements {
        self.view
            .update(cx, |view, cx| view.draw(page, note, window, cx))
            .log_err()
            .unwrap_or_default()
    }

    fn holds_foot(&self, cx: &App) -> bool {
        self.view.upgrade().is_some_and(|view| {
            let view = view.read(cx);
            // The notice that a resting talk ended waits its turn, too.
            (view.is_talking || view.unsent.is_some() || view.is_covered && view.notice.is_some())
                && view
                    .note
                    .as_ref()
                    .is_some_and(|note| note.entity_id() == self.note)
        })
    }

    fn foot_changed(&self, covered: bool, _: &mut Window, cx: &mut App) {
        self.view
            .update(cx, |view, cx| {
                if view
                    .note
                    .as_ref()
                    .is_none_or(|note| note.entity_id() != self.note)
                {
                    return;
                }
                if covered {
                    view.give_keyboard_back(cx);
                    view.yield_foot(cx);
                    if view.note.is_none() {
                        cx.emit(UserRequest::End);
                        return;
                    }
                }
                view.is_covered = covered;
                if view.is_talking {
                    cx.emit(if covered {
                        UserRequest::Pause
                    } else {
                        UserRequest::Resume
                    });
                }
                view.redraw(cx);
            })
            .ok();
    }

    fn has_line_beside(
        &self,
        range: &Range<Anchor>,
        snapshot: &MultiBufferSnapshot,
        cx: &App,
    ) -> bool {
        self.view.upgrade().is_some_and(|view| {
            let view = view.read(cx);
            let line_on = view.note.as_ref().map(|note| note.entity_id());
            !view.is_covered
                && line_on == Some(self.note)
                && view.is_line_beside(range, snapshot, cx)
        })
    }

    fn dismiss(&self, _: &mut Window, cx: &mut App) -> bool {
        self.view
            .update(cx, |view, cx| view.dismiss(cx))
            .log_err()
            .unwrap_or_default()
    }
}

/// Whether some of a thing stands on one of these rows.
fn is_in(note: &Entity<Editor>, thing: &Thing, rows: &[Rows], cx: &App) -> bool {
    if rows.is_empty() {
        return false;
    }
    let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
    let start = thing.range.start.to_point(&snapshot).row;
    let end = thing.range.end.to_point(&snapshot).row;
    rows.iter()
        .any(|rows| *rows.start() <= end && start <= *rows.end())
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, time::Duration};

    use editor::SelectionEffects;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use markdown_live_preview::reading::ToggleReadingMode;
    use multi_buffer::MultiBufferOffset;

    use super::*;
    use crate::{
        sentences::{Condition, notice},
        tests::{TestDesk, ask_about, draw, hide_gutter, set_user_settings},
        timings::{LINE_APPEARS, LINE_MOVES},
        words::{NOTICE, STRIP},
    };

    const FRAME: Duration = Duration::from_millis(16);

    /// Paragraphs of one line, far more than fit in a window.
    fn long_note() -> String {
        (0..120)
            .map(|number| format!("Paragraph {number}.\n\n"))
            .collect()
    }

    async fn open<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (TestDesk, Entity<Editor>, &'a mut VisualTestContext) {
        let (desk, cx) = TestDesk::new(cx).await;
        let note = desk.open_text("Made up.md", text, cx).await;
        (desk, note, cx)
    }

    /// A talk that listens, with its line at rest.
    async fn listen<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (TestDesk, Entity<Editor>, &'a mut VisualTestContext) {
        let (desk, note, cx) = open(text, cx).await;
        desk.start(&note, cx);
        look(LineLook::Listening, &desk, cx);
        rest(cx);
        (desk, note, cx)
    }

    fn look(look: LineLook, desk: &TestDesk, cx: &mut VisualTestContext) {
        desk.update_view(cx, |view, _, cx| view.set_look(Some(look), cx));
    }

    fn wait(time: Duration, cx: &mut VisualTestContext) {
        cx.executor().advance_clock(time);
        draw(cx);
    }

    /// Long enough for the page to have settled and for the line to have come
    /// to rest.
    fn rest(cx: &mut VisualTestContext) {
        wait(SCROLL_SETTLES, cx);
        wait(LINE_MOVES, cx);
    }

    fn range_of(text: &str, note: &Entity<Editor>, cx: &mut VisualTestContext) -> Range<Anchor> {
        cx.read(|cx| {
            let snapshot = text_of(note, cx);
            let start = snapshot.text().find(text).expect("it is in the note");
            snapshot.anchor_after(MultiBufferOffset(start))
                ..snapshot.anchor_before(MultiBufferOffset(start + text.len()))
        })
    }

    fn thing(text: &str, note: &Entity<Editor>, cx: &mut VisualTestContext) -> Thing {
        let range = range_of(text, note, cx);
        cx.read(|cx| thing_containing(note, range, cx))
            .unwrap_or_else(|| panic!("{text:?} is no thing"))
    }

    fn bounds(text: &str, note: &Entity<Editor>, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        let thing = thing(text, note, cx);
        cx.read(|cx| bounds_of(note, &thing, cx))
            .unwrap_or_else(|| panic!("{text:?} is not on screen"))
    }

    fn select(range: Range<Anchor>, note: &Entity<Editor>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            note.update(cx, |note, cx| {
                note.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                    selections.select_ranges([range])
                });
            });
        });
        draw(cx);
    }

    fn put_cursor(text: &str, note: &Entity<Editor>, cx: &mut VisualTestContext) {
        let range = range_of(text, note, cx);
        select(range.start..range.start, note, cx);
    }

    fn scroll_to(row: f64, note: &Entity<Editor>, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            note.update(cx, |note, cx| {
                note.set_scroll_position(point(0., row), window, cx);
            });
        });
        draw(cx);
    }

    fn click(at: Point<Pixels>, cx: &mut VisualTestContext) {
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.simulate_click(at, Modifiers::none());
        draw(cx);
    }

    fn line(desk: &TestDesk, cx: &mut VisualTestContext) -> Option<LineDrawing> {
        cx.read(|cx| {
            let now = cx.background_executor().now();
            desk.view.read(cx).line.at(now, cx.reduce_motion())
        })
    }

    #[track_caller]
    fn assert_beside(
        text: &str,
        desk: &TestDesk,
        note: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) {
        let bounds = bounds(text, note, cx);
        let line = line(desk, cx).expect("the line is on the page");
        assert!(
            bounds.top() <= line.start.y && line.end.y <= bounds.bottom(),
            "{line:?} is not beside {text:?} at {bounds:?}"
        );
        assert!(line.start.x < bounds.left());
        let thing = thing(text, note, cx);
        let this = this(desk, cx).expect("there is something to talk about");
        assert!(cx.read(|cx| this.is_same(&thing, &text_of(note, cx))));
    }

    fn this(desk: &TestDesk, cx: &mut VisualTestContext) -> Option<Thing> {
        desk.view.update(cx, |view, cx| view.this(cx))
    }

    fn frames(cx: &mut VisualTestContext) -> usize {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let frames = window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
            frames
        })
    }

    #[gpui::test]
    async fn test_no_frame_is_asked_for_at_rest(cx: &mut TestAppContext) {
        let (desk, note, cx) = open(&long_note(), cx).await;
        desk.start(&note, cx);
        frames(cx);
        look(LineLook::Listening, &desk, cx);
        assert!(frames(cx) > 0, "it grows");
        cx.executor().advance_clock(LINE_APPEARS);
        frames(cx);
        for _ in 0..3 {
            assert_eq!(frames(cx), 0);
            cx.executor().advance_clock(FRAME);
        }
        assert!(line(&desk, cx).is_some());

        look(LineLook::Thinking, &desk, cx);
        assert!(frames(cx) > 0, "it reads");
        look(LineLook::Speaking, &desk, cx);
        frames(cx);
        assert_eq!(frames(cx), 0);
    }

    #[gpui::test]
    async fn test_the_line_follows_the_level_at_most_thirty_times_a_second(
        cx: &mut TestAppContext,
    ) {
        let (desk, note, cx) = listen(&long_note(), cx).await;
        // The blinking cursor redraws the note too.
        set_user_settings(serde_json::json!({ "cursor_blink": false }), cx);
        look(LineLook::Hearing, &desk, cx);
        frames(cx);
        let redraws = Rc::new(Cell::new(0));
        let _observed = cx.update(|_, cx| {
            let redraws = redraws.clone();
            cx.observe(&note, move |_, _| redraws.set(redraws.get() + 1))
        });
        for tick in 0..200 {
            let level = 0.5 + 0.4 * (tick as f32 / 9.).sin();
            desk.view.update(cx, |view, cx| view.set_level(level, cx));
            cx.executor().advance_clock(Duration::from_millis(5));
            cx.run_until_parked();
        }
        assert!((25..=31).contains(&redraws.get()), "{}", redraws.get());
        let bent = line(&desk, cx).expect("the line is on the page");
        assert!(bent.control.x < bent.start.x);

        desk.view.update(cx, |view, cx| view.set_level(0., cx));
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let straight = line(&desk, cx).expect("the line is on the page");
        assert_eq!(straight.control.x, straight.start.x);
        redraws.set(0);
        cx.executor().advance_clock(Duration::from_secs(5));
        cx.run_until_parked();
        assert_eq!(redraws.get(), 0);
        assert!(cx.read(|cx| desk.view.read(cx).follows_level.is_none()));
        frames(cx);
        assert_eq!(frames(cx), 0);
    }

    const NOTE: &str = indoc::indoc! {r"
        The first paragraph.

        $$
        \begin{aligned}
        a &= b \\
          &= c + d
        \end{aligned}
        $$

        > [!note] Remember
        > The rod is long.
        >
        > The plate is wide.

        The last paragraph.
    "};

    /// On the first sign of what this text is in.
    fn click_on(text: &str, note: &Entity<Editor>, cx: &mut VisualTestContext) {
        let bounds = bounds(text, note, cx);
        click(bounds.origin + point(px(4.), bounds.size.height / 2.), cx);
    }

    #[gpui::test]
    async fn test_the_line_lies_beside_what_was_clicked(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(NOTE, cx).await;
        assert_beside("The first", &desk, &note, cx);
        let row = thing("&= c + d", &note, cx);
        assert_eq!(row.kind, ThingKind::FormulaRow { index: 1 });
        // The cursor alone would be in the formula as a whole.
        click_on("&= c + d", &note, cx);
        rest(cx);
        assert_beside("&= c + d", &desk, &note, cx);
        click_on("The last", &note, cx);
        rest(cx);
        assert_beside("The last", &desk, &note, cx);
        click_on("The plate", &note, cx);
        rest(cx);
        assert_beside("The plate", &desk, &note, cx);

        // From here on the student is somewhere else.
        put_cursor("The first", &note, cx);
        rest(cx);
        assert_beside("The first", &desk, &note, cx);
    }

    #[gpui::test]
    async fn test_the_line_lies_beside_what_was_clicked_on_a_page(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(NOTE, cx).await;
        cx.simulate_resize(size(px(1400.), px(900.)));
        // The same column while the note is written.
        hide_gutter(cx);
        for mode in ["writing", "reading"] {
            let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn"));
            assert!(page.text_left() > page.bounds().left() + px(100.), "{mode}");
            for text in ["The last", "The plate", "&= c + d", "The first"] {
                click_on(text, &note, cx);
                rest(cx);
                assert_beside(text, &desk, &note, cx);
                let left = bounds(text, &note, cx).left();
                let line = line(&desk, cx).expect("the line is on the page");
                assert!(
                    left - line.start.x < px(20.),
                    "{mode}: it is close to {text:?}"
                );
            }
            cx.dispatch_action(ToggleReadingMode);
            draw(cx);
            rest(cx);
        }
        let text = note.read_with(cx, |note, cx| note.text(cx));
        assert_eq!(text, NOTE, "a click on a page changes nothing");
    }

    /// The line beside the row that a key means, which has the colour of links.
    fn row_line(cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
        cx.update(|window, cx| {
            let color = cx.theme().colors().text_accent;
            let scale = window.scale_factor();
            let quads = window.painted_quads().into_iter();
            quads
                .filter(|quad| {
                    let painted = quad.background.as_solid();
                    painted.is_some_and(|it| it.a > 0. && it.alpha(color.a) == color)
                })
                .map(|quad| quad.bounds.map(|value| px(value.0 / scale)))
                .find(|bounds| bounds.size.width == px(2.))
        })
    }

    #[gpui::test]
    async fn test_there_is_one_line_beside_a_chosen_row(cx: &mut TestAppContext) {
        let (desk, note, cx) = open(NOTE, cx).await;
        cx.update(|_, cx| {
            let path = settings::DEFAULT_KEYMAP_PATH;
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(path, cx);
            cx.bind_keys(keys.expect("the keymap is read"));
        });
        cx.simulate_resize(size(px(1400.), px(900.)));
        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
        let chosen = |cx: &mut VisualTestContext| {
            cx.read(|cx| {
                let row = chosen_row(note.read(cx))?;
                let text = text_of(&note, cx);
                let row = text.text_for_range(row.range.clone()).collect::<String>();
                Some(row.trim_end_matches("\\\\").trim().to_string())
            })
        };
        click_on("a &= b", &note, cx);
        rest(cx);
        assert!(row_line(cx).is_some());

        // Never both in one frame, from here on.
        let follow = |cx: &mut VisualTestContext| {
            let mut frames_with_none = 0;
            for _ in 0..40 {
                wait(FRAME, cx);
                let lines = (row_line(cx), line(&desk, cx));
                assert!(lines.0.is_none() || lines.1.is_none(), "{lines:?}");
                frames_with_none += usize::from(lines == (None, None));
            }
            assert!(frames_with_none <= 1, "{frames_with_none}");
        };
        desk.start(&note, cx);
        look(LineLook::Listening, &desk, cx);
        follow(cx);
        assert_beside("a &= b", &desk, &note, cx);

        // The arrows and the mouse choose as ever, and the line goes along.
        cx.simulate_keystrokes("down");
        let row = thing("&= c + d", &note, cx);
        let meant = this(&desk, cx).expect("there is something to talk about");
        assert!(cx.read(|cx| meant.is_same(&row, &text_of(&note, cx))));
        follow(cx);
        assert_eq!(chosen(cx).as_deref(), Some("&= c + d"));
        assert_beside("&= c + d", &desk, &note, cx);
        click_on("a &= b", &note, cx);
        follow(cx);
        assert_eq!(chosen(cx).as_deref(), Some("a &= b"));
        assert_beside("a &= b", &desk, &note, cx);

        // What Claude points at is somewhere else: then both say something.
        let last = thing("The last", &note, cx);
        desk.update_view(cx, |view, _, cx| view.point_at(Some(last), cx));
        look(LineLook::Speaking, &desk, cx);
        rest(cx);
        assert_beside("The last", &desk, &note, cx);
        let beside = row_line(cx).expect("the row that a key means");
        let row = bounds("a &= b", &note, cx);
        assert!(beside.top() < row.bottom() && row.top() < beside.bottom());
        look(LineLook::Listening, &desk, cx);
        follow(cx);
        assert_beside("a &= b", &desk, &note, cx);

        // The talk is over, and the row has its line again.
        desk.update_view(cx, |view, _, cx| view.set_look(None, cx));
        follow(cx);
        assert!(line(&desk, cx).is_none() && row_line(cx).is_some());

        // A row that is let go is still what the student was at.
        look(LineLook::Listening, &desk, cx);
        rest(cx);
        cx.simulate_keystrokes("down");
        cx.update(|_, cx| {
            note.update(cx, |note, cx| {
                markdown_live_preview::let_go_of_row(note, cx);
            })
        });
        rest(cx);
        assert_eq!(chosen(cx), None);
        assert_beside("&= c + d", &desk, &note, cx);
    }

    #[gpui::test]
    async fn test_the_selection_comes_first(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(NOTE, cx).await;
        click_on("The plate", &note, cx);
        let last = range_of("last", &note, cx);
        select(last, &note, cx);
        rest(cx);
        assert_beside("The last", &desk, &note, cx);
    }

    #[gpui::test]
    async fn test_the_cursor_off_screen_is_passed_over(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(&long_note(), cx).await;
        put_cursor("Paragraph 3.", &note, cx);
        rest(cx);
        assert_beside("Paragraph 3.", &desk, &note, cx);

        scroll_to(100., &note, cx);
        rest(cx);
        let page = cx.read(|cx| note.read(cx).drawn_text().expect("drawn").bounds());
        let line = line(&desk, cx).expect("the line is on the page");
        let height = (line.start.y - page.top()) / page.size.height;
        assert!(
            (height - READING_HEIGHT).abs() < 0.05,
            "at {height} of the page"
        );
    }

    #[gpui::test]
    async fn test_what_claude_points_at(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(&long_note(), cx).await;
        let sixth = thing("Paragraph 6.", &note, cx);
        desk.update_view(cx, |view, _, cx| view.point_at(Some(sixth), cx));
        rest(cx);
        assert_beside("Paragraph 0.", &desk, &note, cx);

        look(LineLook::Speaking, &desk, cx);
        let before = line(&desk, cx).expect("the line is on the page");
        rest(cx);
        assert_beside("Paragraph 6.", &desk, &note, cx);
        assert_ne!(line(&desk, cx), Some(before), "it travelled");

        // What the student means is not what Claude was at, also before the
        // next frame.
        let first = thing("Paragraph 0.", &note, cx);
        let meant = desk.view.update(cx, |view, cx| {
            view.set_look(Some(LineLook::Hearing), cx);
            view.this(cx)
        });
        let meant = meant.expect("there is something to talk about");
        assert!(cx.read(|cx| meant.is_same(&first, &text_of(&note, cx))));
        look(LineLook::Speaking, &desk, cx);

        // Out of sight it is passed over, and the page stays where it is.
        let far = thing("Paragraph 110.", &note, cx);
        desk.update_view(cx, |view, _, cx| view.point_at(Some(far), cx));
        rest(cx);
        assert_beside("Paragraph 0.", &desk, &note, cx);
        let scrolled = note.update(cx, |note, cx| note.scroll_position(cx));
        assert_eq!(scrolled, point(0., 0.));

        // What it pointed at last still counts when nothing else is here.
        look(LineLook::Listening, &desk, cx);
        let row = cx.read(|cx| {
            let snapshot = text_of(&note, cx);
            snapshot
                .text()
                .find("Paragraph 110.")
                .map(|start| snapshot.offset_to_point(MultiBufferOffset(start)).row)
        });
        scroll_to(f64::from(row.expect("it is in the note")) - 1., &note, cx);
        rest(cx);
        assert_beside("Paragraph 110.", &desk, &note, cx);
    }

    #[gpui::test]
    async fn test_the_line_is_there_when_nothing_written_is_in_sight(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen("", cx).await;
        let page = cx.read(|cx| note.read(cx).drawn_text().expect("drawn").bounds());
        let at_the_cursor = line(&desk, cx).expect("the microphone is open");
        assert!(this(&desk, cx).is_none(), "it is beside nothing");
        assert!(at_the_cursor.start.y < page.top() + px(40.));
        assert!(at_the_cursor.start.y < at_the_cursor.end.y);

        let text = format!("{}\n\n\n", long_note());
        let long = desk.open_text("Long.md", &text, cx).await;
        desk.start(&long, cx);
        let last_row = cx.read(|cx| text_of(&long, cx).max_point().row);
        scroll_to(f64::from(last_row), &long, cx);
        rest(cx);
        assert!(this(&desk, cx).is_none());
        let line = line(&desk, cx).expect("the microphone is open");
        let height = (line.start.y - page.top()) / page.size.height;
        assert!((height - READING_HEIGHT).abs() < 0.05, "at {height}");
        assert!(line.start.x > page.left());
        frames(cx);
        assert_eq!(frames(cx), 0);
    }

    /// About so many rows of the window.
    fn answer(rows: usize) -> Words {
        Words {
            sentence: vec![markdown_live_preview::TextPart::Text(
                "The load bends the beam and the beam resists it. "
                    .repeat(rows * 5)
                    .into(),
            )],
            stays: true,
            ..Words::default()
        }
    }

    /// Of the long note, from its start.
    fn paragraphs_on_screen(note: &Entity<Editor>, cx: &mut VisualTestContext) -> usize {
        let is_on_screen = |number: &usize| {
            let thing = thing(&format!("Paragraph {number}."), note, cx);
            cx.read(|cx| bounds_of(note, &thing, cx).is_some())
        };
        (0..120).take_while(is_on_screen).count()
    }

    fn strip(cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
        cx.debug_bounds(STRIP)
    }

    #[gpui::test]
    async fn test_the_line_is_never_under_the_words(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(&long_note(), cx).await;
        let low = format!("Paragraph {}.", paragraphs_on_screen(&note, cx) - 2);
        put_cursor(&low, &note, cx);
        rest(cx);
        assert_beside(&low, &desk, &note, cx);
        let before = line(&desk, cx);

        desk.update_view(cx, |view, _, cx| view.show_words(answer(3), cx));
        wait(LINE_MOVES, cx);
        let strip = strip(cx).expect("the answer is shown");
        let thing = thing(&low, &note, cx);
        let hidden = bounds(&low, &note, cx);
        assert!(hidden.top() > strip.top(), "{low} at {hidden:?}, {strip:?}");
        let above = line(&desk, cx).expect("the line is on the page");
        assert!(above.end.y <= strip.top(), "{above:?} and {strip:?}");
        // It is still what the student means.
        let this = this(&desk, cx).expect("there is something to talk about");
        assert!(cx.read(|cx| this.is_same(&thing, &text_of(&note, cx))));

        desk.update_view(cx, |view, _, cx| view.clear_words(cx));
        wait(WORDS_LEAVE, cx);
        assert_eq!(line(&desk, cx), before);
    }

    #[gpui::test]
    async fn test_the_words_give_way_to_somebody_who_writes_under_them(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(&long_note(), cx).await;
        let low = paragraphs_on_screen(&note, cx) - 3;
        put_cursor(&format!("Paragraph {low}."), &note, cx);
        desk.update_view(cx, |view, _, cx| view.show_words(answer(5), cx));
        wait(LINE_MOVES, cx);
        let top = strip(cx)
            .expect("it is read before the student goes on")
            .top();
        assert!(bounds(&format!("Paragraph {low}."), &note, cx).top() > top);
        let scrolled = note.update(cx, |note, cx| note.scroll_position(cx));

        cx.update(|window, cx| window.focus(&note.focus_handle(cx), cx));
        cx.simulate_input("a");
        draw(cx);
        assert_eq!(strip(cx), None);
        assert_eq!(
            note.update(cx, |note, cx| note.scroll_position(cx)),
            scrolled
        );
        // Escape is not meant for what cannot be seen.
        assert!(!desk.view.update(cx, |view, cx| view.dismiss(cx)));
        put_cursor("Paragraph 0.", &note, cx);
        assert!(strip(cx).is_some(), "it is there again");

        // A notice does so too, and what is new is shown wherever the cursor is.
        put_cursor(&format!("Paragraph {}.", low + 1), &note, cx);
        assert_eq!(strip(cx), None);
        let missing = notice(
            &Condition::NoSpeechProgram,
            &suzuri_voice::partner::ModelChoice::ClaudeByLength,
        );
        desk.update_view(cx, |view, _, cx| view.show_notice(Some(missing), cx));
        assert!(cx.debug_bounds(NOTICE).is_some());
        put_cursor(&format!("Paragraph {}.", low + 2), &note, cx);
        assert_eq!(cx.debug_bounds(NOTICE), None);
        assert!(line(&desk, cx).is_some());
    }

    #[gpui::test]
    async fn unsent_words_give_way_even_after_the_talk_moves(cx: &mut TestAppContext) {
        let (desk, note, cx) = open(&long_note(), cx).await;
        desk.start(&note, cx);
        desk.update_view(cx, |view, _, cx| {
            view.show_unsent(&["The load is ten.".into()], cx)
        });
        for waiting in [false, true] {
            if waiting {
                let other = desk.open("Other.md", cx).await;
                desk.start(&other, cx);
                desk.open("Made up.md", cx).await;
            }
            let mut resize = |width| {
                cx.simulate_resize(size(px(width), px(800.)));
                draw(cx);
                cx.debug_bounds("unsent-strip")
                    .expect("the words are visible")
            };
            let wide = resize(1200.);
            let narrow = resize(540.);
            assert!(narrow.size.width < wide.size.width);
            let under = (0..paragraphs_on_screen(&note, cx))
                .map(|n| format!("Paragraph {n}."))
                .find(|text| bounds(text, &note, cx).bottom() > narrow.top() + px(1.))
                .expect("a line under the words");
            put_cursor(&under, &note, cx);
            assert_eq!(
                cx.debug_bounds("unsent-strip"),
                None,
                "{under}, waiting={waiting}"
            );
            scroll_to(12., &note, cx);
            assert!(cx.debug_bounds("unsent-strip").is_some());
            scroll_to(0., &note, cx);
            put_cursor("Paragraph 0.", &note, cx);
        }
    }

    #[gpui::test]
    async fn test_the_words_on_a_question_asked_again_give_way(cx: &mut TestAppContext) {
        const ASKED: &str = "mdlp-question-strip";
        let (desk, cx) = TestDesk::new(cx).await;
        ask_about("Paragraph 0.", "Asked.md", cx).await;
        let note = desk.open_text("Asked.md", &long_note(), cx).await;
        desk.start(&note, cx);
        desk.update_view(cx, |view, _, cx| view.show_words(answer(5), cx));
        wait(LINE_MOVES, cx);
        assert_eq!(cx.debug_bounds(ASKED), None);
        let words = strip(cx).expect("the answer is shown");

        // The first line under the words.
        let under = (0..120)
            .map(|index| format!("Paragraph {index}."))
            .find(|text| bounds(text, &note, cx).bottom() > words.top() + px(1.))
            .expect("the page goes on");
        put_cursor(&under, &note, cx);
        assert_eq!(strip(cx), None, "{under} can be read");
        assert!(cx.debug_bounds(ASKED).is_some());
        put_cursor("Paragraph 0.", &note, cx);
        assert_eq!(strip(cx), Some(words));
    }

    #[gpui::test]
    async fn test_the_line_is_not_under_a_pinned_question(cx: &mut TestAppContext) {
        const PINNED: &str = "mdlp-question-strip";
        let (desk, cx) = TestDesk::new(cx).await;
        set_user_settings(
            serde_json::json!({ "markdown_live_preview": { "pinned_question": true } }),
            cx,
        );
        let text = format!("## Exercise 1\n\nFind it.\n\n### Step\n\n{}", long_note());
        let note = desk.open_text("Made up.md", &text, cx).await;
        desk.start(&note, cx);
        look(LineLook::Listening, &desk, cx);
        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
        rest(cx);
        scroll_to(20., &note, cx);
        rest(cx);
        let pinned = cx.debug_bounds(PINNED).expect("the question is pinned");
        let hidden = (0..120)
            .map(|index| format!("Paragraph {index}."))
            .rfind(|text| {
                let thing = thing(text, &note, cx);
                cx.read(|cx| bounds_of(&note, &thing, cx))
                    .is_some_and(|bounds| bounds.top() < pinned.bottom() + px(60.))
            })
            .expect("there is a paragraph under the question");
        click_on(&hidden, &note, cx);
        rest(cx);
        assert_beside(&hidden, &desk, &note, cx);

        let row = cx.read(|cx| {
            let text = text_of(&note, cx);
            let start = text.text().find(&hidden).expect("it is in the note");
            MultiBufferOffset(start).to_point(&text).row
        });
        scroll_to(f64::from(row), &note, cx);
        rest(cx);
        let pinned = cx.debug_bounds(PINNED).expect("the question is pinned");
        let line = line(&desk, cx).expect("the microphone is open");
        assert!(line.start.y >= pinned.bottom(), "{line:?} and {pinned:?}");
    }

    #[gpui::test]
    async fn test_the_words_stay_on_a_page_that_nobody_writes_in(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(&long_note(), cx).await;
        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
        rest(cx);
        let low = format!("Paragraph {}.", paragraphs_on_screen(&note, cx) - 1);
        let above_foot = |foot: &'static str, cx: &mut VisualTestContext| {
            wait(LINE_MOVES, cx);
            let foot = cx.debug_bounds(foot).expect("it is there").top();
            let line = line(&desk, cx).expect("the line is on the page");
            assert!(line.end.y <= foot, "{line:?} and {foot:?}");
        };
        click_on(&low, &note, cx);
        rest(cx);
        assert_beside(&low, &desk, &note, cx);
        desk.update_view(cx, |view, _, cx| view.show_words(answer(5), cx));
        above_foot(STRIP, cx);

        // What is found leaves a cursor there, which is not seen on a page.
        put_cursor(&low, &note, cx);
        above_foot(STRIP, cx);
        let missing = notice(
            &Condition::NoSpeechProgram,
            &suzuri_voice::partner::ModelChoice::ClaudeByLength,
        );
        desk.update_view(cx, |view, _, cx| view.show_notice(Some(missing), cx));
        put_cursor(&low, &note, cx);
        above_foot(NOTICE, cx);
        assert!(desk.view.update(cx, |view, cx| view.dismiss(cx)));

        // Whoever goes back to writing there has it out of the way.
        desk.update_view(cx, |view, _, cx| view.show_words(answer(5), cx));
        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
        rest(cx);
        let low = format!("Paragraph {}.", paragraphs_on_screen(&note, cx) - 2);
        put_cursor(&low, &note, cx);
        assert_eq!(strip(cx), None);
    }

    #[gpui::test]
    async fn test_the_line_on_a_page_with_nothing_in_sight(cx: &mut TestAppContext) {
        let text = format!("{}{}", long_note(), "\n".repeat(80));
        let (desk, note, cx) = listen(&text, cx).await;
        cx.dispatch_action(ToggleReadingMode);
        draw(cx);
        let last_row = cx.read(|cx| text_of(&note, cx).max_point().row);
        scroll_to(f64::from(last_row), &note, cx);
        select(Anchor::Max..Anchor::Max, &note, cx);
        rest(cx);
        assert!(this(&desk, cx).is_none());
        let page = note.read_with(cx, |note, _| note.drawn_text().expect("drawn"));
        let line = line(&desk, cx).expect("the microphone is open");
        let height = (line.start.y - page.bounds().top()) / page.bounds().size.height;
        assert!((height - READING_HEIGHT).abs() < 0.05, "at {height}");
        let left = page.text_left() - line.start.x;
        assert!(left > px(0.) && left < px(20.), "{left} beside the column");
    }

    #[gpui::test]
    async fn test_the_line_waits_until_scrolling_stops(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(&long_note(), cx).await;
        put_cursor("Paragraph 1.", &note, cx);
        rest(cx);
        let before = line(&desk, cx).expect("the line is on the page");
        scroll_to(1., &note, cx);
        let along = line(&desk, cx).expect("the line is on the page");
        assert!(along.start.y < before.start.y, "it goes with the text");

        let beside = |cx: &mut VisualTestContext| {
            cx.read(|cx| desk.view.read(cx).subject.beside.clone())
                .expect("the line has a thing")
        };
        let first = beside(cx);
        scroll_to(60., &note, cx);
        // Nobody means a thing that is out of their sight.
        let meant = this(&desk, cx).expect("there is something to talk about");
        cx.read(|cx| {
            assert!(!meant.is_same(&first, &text_of(&note, cx)));
            assert!(bounds_of(&note, &meant, cx).is_some());
        });
        wait(Duration::from_millis(249), cx);
        assert!(cx.read(|cx| beside_is(&desk, &first, &note, cx)));
        assert_eq!(line(&desk, cx), None, "it went out of sight with the text");
        wait(Duration::from_millis(1), cx);
        assert!(!cx.read(|cx| beside_is(&desk, &first, &note, cx)));
        wait(LINE_APPEARS, cx);
        assert!(line(&desk, cx).is_some());
    }

    fn beside_is(desk: &TestDesk, thing: &Thing, note: &Entity<Editor>, cx: &App) -> bool {
        let beside = desk.view.read(cx).subject.beside.as_ref();
        beside.is_some_and(|beside| beside.is_same(thing, &text_of(note, cx)))
    }

    #[gpui::test]
    async fn test_a_paragraph_that_is_split_is_followed_by_its_start(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen("One paragraph.\n\nAnother here.\n", cx).await;
        let other = thing("Another", &note, cx);
        desk.update_view(cx, |view, _, cx| view.point_at(Some(other), cx));
        look(LineLook::Speaking, &desk, cx);
        let end = range_of("Another here.", &note, cx).end;
        cx.update(|_, cx| note.update(cx, |note, cx| note.edit([(end..end, "\n\nA third.")], cx)));
        draw(cx);
        rest(cx);
        assert_beside("Another", &desk, &note, cx);
    }

    #[gpui::test]
    async fn test_a_smaller_window_does_not_lose_the_line(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(&long_note(), cx).await;
        put_cursor("Paragraph 12.", &note, cx);
        rest(cx);
        assert_beside("Paragraph 12.", &desk, &note, cx);
        cx.simulate_resize(size(px(900.), px(300.)));
        draw(cx);
        rest(cx);
        assert!(line(&desk, cx).is_some());
    }

    #[gpui::test]
    async fn test_with_reduced_motion_nothing_travels(cx: &mut TestAppContext) {
        let (desk, note, cx) = listen(&long_note(), cx).await;
        cx.update(|_, cx| cx.set_reduce_motion(true));
        put_cursor("Paragraph 4.", &note, cx);
        assert_beside("Paragraph 4.", &desk, &note, cx);
        frames(cx);
        assert_eq!(frames(cx), 0);

        look(LineLook::Hearing, &desk, cx);
        desk.update_view(cx, |view, _, cx| view.set_level(1., cx));
        assert!(cx.read(|cx| desk.view.read(cx).follows_level.is_none()));
        let hearing = line(&desk, cx).expect("the line is on the page");
        assert_eq!(hearing.width, px(3.5));
        assert_eq!(hearing.control.x, hearing.start.x);

        desk.update_view(cx, |view, _, cx| view.set_look(None, cx));
        assert_eq!(line(&desk, cx), None);
        frames(cx);
        assert_eq!(frames(cx), 0);
    }

    #[gpui::test]
    async fn test_reduced_motion_switched_on_while_the_line_bends(cx: &mut TestAppContext) {
        let (desk, _, cx) = listen(&long_note(), cx).await;
        for level_afterwards in [Some(0.6), Some(0.), None] {
            cx.update(|_, cx| cx.set_reduce_motion(false));
            look(LineLook::Hearing, &desk, cx);
            desk.update_view(cx, |view, _, cx| view.set_level(0.6, cx));
            wait(LEVEL_EVERY * 10, cx);
            assert!(cx.read(|cx| desk.view.read(cx).follows_level.is_some()));

            cx.update(|_, cx| cx.set_reduce_motion(true));
            if let Some(level) = level_afterwards {
                desk.update_view(cx, |view, _, cx| view.set_level(level, cx));
            }
            look(LineLook::Listening, &desk, cx);
            wait(Duration::from_secs(1), cx);
            assert!(
                cx.read(|cx| desk.view.read(cx).follows_level.is_none()),
                "after {level_afterwards:?}"
            );
            frames(cx);
            assert_eq!(frames(cx), 0);
        }
    }

    fn places(note: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
        cx.read(|cx| {
            let drawn = note.read(cx).drawn_text().expect("drawn");
            let rows = drawn.visible_rows();
            (rows.start.0..rows.end.0)
                .filter_map(|row| drawn.row_bounds(editor::display_map::DisplayRow(row)))
                .collect()
        })
    }

    #[gpui::test]
    async fn test_the_note_does_not_move_when_the_line_comes_and_goes(cx: &mut TestAppContext) {
        let (desk, note, cx) = open(&long_note(), cx).await;
        let before = places(&note, cx);
        assert!(before.len() > 5);
        desk.start(&note, cx);
        look(LineLook::Listening, &desk, cx);
        assert_eq!(places(&note, cx), before);
        rest(cx);
        assert!(line(&desk, cx).is_some());
        assert_eq!(places(&note, cx), before);

        desk.update_view(cx, |view, _, cx| view.set_look(None, cx));
        assert!(line(&desk, cx).is_some(), "it fades");
        rest(cx);
        assert_eq!(line(&desk, cx), None);
        desk.update_view(cx, |view, _, cx| view.close(cx));
        assert_eq!(places(&note, cx), before);
    }

    #[gpui::test]
    async fn test_a_level_costs_nothing_when_voice_is_off(cx: &mut TestAppContext) {
        let (desk, note, cx) = open(&long_note(), cx).await;
        let set_level = |cx: &mut VisualTestContext| {
            desk.view.update(cx, |view, cx| view.set_level(1., cx));
            cx.read(|cx| desk.view.read(cx).follows_level.is_some())
        };
        assert!(!set_level(cx));
        assert_eq!(cx.debug_bounds(PAGE), None);

        desk.start(&note, cx);
        assert!(!set_level(cx), "a talk in writing has no line");
        look(LineLook::Hearing, &desk, cx);
        assert!(set_level(cx));
        desk.update_view(cx, |view, _, cx| view.close(cx));
        assert!(!set_level(cx));
        assert_eq!(cx.debug_bounds(PAGE), None);
        frames(cx);
        assert_eq!(frames(cx), 0);
    }
}
