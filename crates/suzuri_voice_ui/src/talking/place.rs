//! The talk and its note: the talk goes along when the note is in another editor,
//! pauses while it is not in front, and ends with it. It also ends for a call.

use std::time::Duration;

use editor::Editor;
use gpui::{Context, Entity, Subscription, Task};
use suzuri_voice::talk::{Input, State};
use util::ResultExt as _;

use super::Talking;
use crate::{
    StartedBy, UserRequest,
    follow::{Followed, Following, Place, call_is_running, place_of_note},
    sentences::{Condition, notice},
};

/// Nothing tells that a call has begun, and not every end of one is told.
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
        let events = cx.subscribe(&following, |this, _, event, cx| match event {
            Followed::PlaceMayHaveChanged => this.look_for_note(cx),
            Followed::ComputerWoke => this.computer_woke(cx),
        });
        Some(FollowedNote {
            following,
            _events: events,
        })
    }

    pub(super) fn is_note_in_front(&self, cx: &mut Context<Self>) -> bool {
        let place = self.place_of_note(cx);
        matches!(place, Some(Place::InFront(_)))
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
        match (is_in_front, is_away) {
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
    /// they ask for it soon, the talk goes on from where it was.
    pub(super) fn computer_woke(&mut self, cx: &mut Context<Self>) {
        let running = self.running.as_ref();
        if running.is_some_and(|running| running.speech.is_on) {
            self.handle(Input::End, cx);
        }
    }

    // Two cannot listen at once, and a call comes first.

    fn make_room_for_call(&mut self, note: &Entity<Editor>, cx: &mut Context<Self>) {
        self.handle(Input::End, cx);
        // It says why, and begins again after the call.
        self.want(note, StartedBy::Voice, Vec::new(), cx);
    }

    /// The talk that is wanted has to wait.
    pub(super) fn start_after_call(&mut self, cx: &mut Context<Self>) {
        let starts = wait_for_call(false, Self::start_if_still_asked, cx);
        if let Some(wanted) = &mut self.wanted {
            wanted.looks = Some(starts);
        }
    }

    fn start_if_still_asked(&mut self, cx: &mut Context<Self>) {
        // The student may have put it away with the notice.
        let is_still_asked = self.is_asking(cx);
        self.take_call_off(cx);
        if is_still_asked {
            self.start_when_ready(cx);
        } else {
            self.wanted = None;
        }
    }

    pub(super) fn take_call_off(&self, cx: &mut Context<Self>) {
        let running = self.running.as_ref().map(|running| &running.model);
        let model = running.or(self.wanted.as_ref().map(|wanted| &wanted.model));
        let Some(call) = model.map(|model| notice(&Condition::CallRunning, model)) else {
            return;
        };
        self.view.update(cx, |view, cx| {
            if view
                .notice
                .as_ref()
                .is_some_and(|strip| strip.notice == call)
            {
                view.show_notice(None, cx);
            }
        });
    }
}

/// Does something when a call has begun, or when none is running any more.
pub(super) fn wait_for_call(
    is_to_run: bool,
    then: impl FnOnce(&mut Talking, &mut Context<Talking>) + 'static,
    cx: &mut Context<Talking>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(CALL_EVERY).await;
            match this.read_with(cx, |_, cx| call_is_running(cx) == is_to_run) {
                Ok(true) => break,
                Ok(false) => {}
                Err(_) => return,
            }
        }
        this.update(cx, then).log_err();
    })
}
