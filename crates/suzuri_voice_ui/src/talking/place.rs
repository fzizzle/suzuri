//! The talk and its note: the talk goes along when the note is in another editor,
//! pauses while it is not in front, and ends with it. It also ends for a call.

use std::time::Duration;

use editor::Editor;
use gpui::{App, Context, Entity, Subscription, Task};
use suzuri_voice::{
    partner::ModelChoice,
    talk::{Input, State},
};
use util::ResultExt as _;

use super::Talking;
use crate::{
    StartedBy, TalkView, UserRequest,
    follow::{Following, Place, PlaceMayHaveChanged, call_is_running, place_of_note},
    sentences::{Condition, notice},
};

const CALL_EVERY: Duration = Duration::from_secs(1);

/// Dropping it lets go of everything that watches the note.
pub(super) struct FollowedNote {
    pub(super) following: Entity<Following>,
    _events: Subscription,
}

impl Talking {
    /// `None` for a note that is in no window.
    pub(super) fn follow(
        &self,
        note: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> Option<FollowedNote> {
        let following = Following::new(note, cx)?;
        let events = cx.subscribe(&following, |this, _, _: &PlaceMayHaveChanged, cx| {
            this.look_for_note(cx)
        });
        Some(FollowedNote {
            following,
            _events: events,
        })
    }

    /// As editing the note does. The next note that a click opens would take the
    /// place of a preview, and close the note instead of only leaving it.
    pub(super) fn keep_tab(note: &Entity<Editor>, cx: &mut Context<Self>) {
        let workspace = note.read(cx).workspace();
        let pane = workspace.and_then(|workspace| workspace.read(cx).pane_for(note));
        if let Some(pane) = pane {
            pane.update(cx, |pane, cx| {
                pane.unpreview_item_if_preview(note.entity_id());
                cx.notify();
            });
        }
    }

    pub(super) fn is_note_in_front(&self, cx: &mut Context<Self>) -> bool {
        let place = self.place_of_note(cx);
        matches!(place, Some(Place::InFront(_))) && !self.view.read(cx).is_covered
    }

    fn place_of_note(&self, cx: &mut Context<Self>) -> Option<Place> {
        let following = self.running.as_ref()?.followed.following.clone();
        Some(place_of_note(&following, cx))
    }

    /// Brings the talk in step with where its note is.
    pub(super) fn look_for_note(&mut self, cx: &mut Context<Self>) {
        let Some(place) = self.place_of_note(cx) else {
            return;
        };
        let (note, is_in_front) = match place {
            Place::InFront(note) => (note, true),
            Place::Behind(note) => (note, false),
            Place::Gone => return self.end_with_note(cx),
        };
        if !self.carry_to(&note, cx) {
            return self.end_with_note(cx);
        }
        let Some(running) = &self.running else {
            return;
        };
        if is_in_front && running.speech.is_on && call_is_running(cx) {
            return self.make_room_for_call(&note, cx);
        }
        let is_away = running.talk.state() == State::Away;
        match (is_in_front && !self.view.read(cx).is_covered, is_away) {
            (true, true) => self.requested(&UserRequest::Resume, cx),
            (false, false) => self.requested(&UserRequest::Pause, cx),
            (true, false) | (false, true) => {}
        }
    }

    /// Returns whether the talk is about the note in this editor now.
    fn carry_to(&mut self, note: &Entity<Editor>, cx: &mut Context<Self>) -> bool {
        let Some(running) = &self.running else {
            return false;
        };
        if running.note == *note {
            return true;
        }
        let Some(followed) = self.follow(note, cx) else {
            return false;
        };
        if let Some(running) = &mut self.running {
            running.note = note.downgrade();
            running.followed = followed;
        }
        self.attach(note, cx)
    }

    fn end_with_note(&mut self, cx: &mut Context<Self>) {
        self.handle(Input::End, cx);
        self.view.update(cx, |view, cx| view.close(cx));
    }

    /// How long it slept is not known, and somebody else may sit before it now. If
    /// they ask for it soon, the talk goes on from where it was. What still waits to
    /// open the microphone is given up too, as a call can be lost in sleep.
    pub(super) fn computer_woke(&mut self, cx: &mut Context<Self>) {
        let running = self.running.as_ref();
        if running.is_some_and(|running| running.speech.is_on) {
            self.handle(Input::End, cx);
        }
        // Any other notice needs an answer or says what is going on.
        if self.is_call_said(cx) || !self.is_asking(cx) {
            self.give_up_wanted(cx);
        }
        if let Some(running) = &mut self.running {
            running.speech.looks = None;
        }
        self.take_call_off(cx);
    }

    // Two cannot listen at once, and a call comes first.

    fn make_room_for_call(&mut self, note: &Entity<Editor>, cx: &mut Context<Self>) {
        let running = self.running.as_mut();
        let question = running.and_then(|running| running.session.take_unanswered());
        let is_typed = question.as_ref().is_some_and(|question| question.typed);
        // It is asked again by itself, and does not go back into the field.
        let take_sent = |view: &mut TalkView, _: &mut Context<TalkView>| view.sent().take();
        let sent = is_typed.then(|| self.view.update(cx, take_sent)).flatten();
        self.handle(Input::End, cx);
        self.view.update(cx, |view, _| *view.sent() = sent);
        let by = match &question {
            // This needs no microphone, and is answered beside the call.
            Some(question) if question.typed => StartedBy::Writing,
            // It says why, and begins again after the call.
            _ => StartedBy::Voice,
        };
        let questions = question.into_iter().map(|question| question.text.into());
        self.want(note, by, questions.collect(), cx);
    }

    /// The talk that is wanted has to wait.
    pub(super) fn start_after_call(&mut self, cx: &mut Context<Self>) {
        let starts = |this: &mut Self, cx: &mut Context<Self>| {
            if this.take_call_off(cx) {
                this.start_when_ready(cx);
            } else {
                this.give_up_wanted(cx);
            }
        };
        let starts = wait_until(Self::is_call_over, starts, cx);
        if let Some(wanted) = &mut self.wanted {
            wanted.looks = Some(starts);
        }
    }

    /// Whether nothing has to wait for the end of a call any more. When the notice
    /// has gone, the student has put it away or done something else, and nothing
    /// would tell that the microphone is about to open.
    pub(super) fn is_call_over(&self, cx: &App) -> bool {
        !call_is_running(cx) || !self.is_call_said(cx)
    }

    fn is_call_said(&self, cx: &App) -> bool {
        // It does not name the model.
        let call = notice(&Condition::CallRunning, &ModelChoice::ClaudeByLength);
        let strip = self.view.read(cx).notice.as_ref();
        strip.is_some_and(|strip| strip.notice == call && !strip.fade.is_leaving())
    }

    /// Returns whether it was still said.
    pub(super) fn take_call_off(&mut self, cx: &mut Context<Self>) -> bool {
        let is_said = self.is_call_said(cx);
        if is_said {
            self.view.update(cx, |view, cx| view.show_notice(None, cx));
        }
        if let Some(running) = &mut self.running {
            running.page.bring_answer_back(cx);
        }
        is_said
    }
}

/// Nothing tells that a call has begun, and not every end of one is told, so this
/// looks again and again.
pub(super) fn wait_until(
    happens: impl Fn(&Talking, &App) -> bool + 'static,
    then: impl FnOnce(&mut Talking, &mut Context<Talking>) + 'static,
    cx: &mut Context<Talking>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(CALL_EVERY).await;
            match this.read_with(cx, |this, cx| happens(this, cx)) {
                Ok(true) => break,
                Ok(false) => {}
                Err(_) => return,
            }
        }
        this.update(cx, then).log_err();
    })
}
