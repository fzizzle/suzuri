//! What the voice draws on the note a talk is about. It shows what it is told
//! to and says what the student did. It knows no rules of the conversation.

use std::rc::Rc;

use editor::{Editor, TextOverlayContext};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement as _,
    SharedString, WeakEntity, Window, WindowId, div,
};
use markdown_live_preview::{LayerElements, PageLayer, set_page_layer};

/// The voice's part of a note, for tests to find.
pub(crate) const PAGE: &str = "suzuri-voice-page";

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

/// One for the whole app, as there is one talk at a time.
#[derive(Default)]
pub struct TalkView {
    note: Option<WeakEntity<Editor>>,
    window: Option<WindowId>,
    is_talking: bool,
    is_speaking: bool,
}

impl EventEmitter<UserRequest> for TalkView {}

impl TalkView {
    /// Draws on this note from now on, and on no other.
    pub fn attach(&mut self, note: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        self.detach(cx);
        self.note = Some(note.downgrade());
        self.window = Some(window.window_handle().window_id());
        note.update(cx, |note, cx| {
            set_page_layer(note, Some(Rc::new(TalkLayer)), cx)
        });
        cx.notify();
    }

    pub fn detach(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.note.take() else {
            return;
        };
        self.window = None;
        if let Some(note) = note.upgrade() {
            note.update(cx, |note, cx| set_page_layer(note, None, cx));
        }
        cx.notify();
    }

    /// Whether a talk is on, as whoever runs it says.
    pub fn set_talking(&mut self, is_talking: bool, cx: &mut Context<Self>) {
        if self.is_talking != is_talking {
            self.is_talking = is_talking;
            self.offers_changed(cx);
        }
    }

    pub fn set_speaking(&mut self, is_speaking: bool, cx: &mut Context<Self>) {
        if self.is_speaking != is_speaking {
            self.is_speaking = is_speaking;
            self.offers_changed(cx);
        }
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
            .is_none_or(|own_window| own_window == window.window_handle().window_id())
    }

    /// Whether the talk that is on is about this note, in whichever pane.
    pub(crate) fn is_about(&self, note: &Entity<Editor>, cx: &App) -> bool {
        let Some(own_note) = &self.note else {
            return self.is_talking;
        };
        let buffer = |note: &Entity<Editor>| note.read(cx).buffer().read(cx).as_singleton();
        self.is_talking
            && own_note
                .upgrade()
                .is_some_and(|own_note| own_note == *note || buffer(&own_note) == buffer(note))
    }

    /// Starts a talk about `note`, the note in front, or ends the one that is
    /// on. Does nothing with neither. Returns whether it did something.
    pub(crate) fn toggle(&mut self, note: Option<Entity<Editor>>, cx: &mut Context<Self>) -> bool {
        match note {
            Some(note) if !self.is_about(&note, cx) => cx.emit(UserRequest::Start {
                note,
                by: StartedBy::Voice,
            }),
            _ if self.is_talking => cx.emit(UserRequest::End),
            _ => return false,
        }
        true
    }

    /// Ends the talk and takes everything off the page at once.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        if self.is_talking {
            cx.emit(UserRequest::End);
        }
        self.set_speaking(false, cx);
        self.set_talking(false, cx);
        self.detach(cx);
    }

    /// Which commands are offered is worked out when the window is drawn.
    fn offers_changed(&self, cx: &mut Context<Self>) {
        cx.notify();
        cx.refresh_windows();
    }
}

struct TalkLayer;

impl PageLayer for TalkLayer {
    fn draw(
        &self,
        _page: &TextOverlayContext,
        _note: &Entity<Editor>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> LayerElements {
        LayerElements {
            over_page: Some(page()),
            foot: None,
        }
    }

    fn dismiss(&self, _window: &mut Window, _cx: &mut App) -> bool {
        false
    }
}

fn page() -> AnyElement {
    div().debug_selector(|| PAGE.into()).into_any_element()
}
