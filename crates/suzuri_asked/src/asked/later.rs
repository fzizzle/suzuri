//! A question can still wait for the agent when something else takes the page, such as the line or
//! an exam. It goes on out of sight, and stands there again once the reader is back in the note.

use super::*;

pub(super) struct Later {
    question: Question,
    /// What came for it meanwhile.
    reply: Option<Result<AgentReply, Problem>>,
}

impl Later {
    /// Keeps a reply that is for this question, and gives back any other.
    pub(super) fn take_reply(
        &mut self,
        number: usize,
        reply: Result<AgentReply, Problem>,
    ) -> Option<Result<AgentReply, Problem>> {
        if self.question.number != number {
            return Some(reply);
        }
        if !self.question.is_stale {
            self.reply = Some(reply);
        }
        None
    }

    /// The note is not the one that was asked about.
    pub(super) fn stop(&mut self) {
        self.question.is_stale = true;
        self.question.agent = None;
        self.reply = None;
    }
}

impl NoteAsked {
    /// Something else has the keys now. A click beside the question gives it up.
    pub(super) fn lose_keys(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Removing the foot can return focus to the editor before put_off runs.
        // That is not a click beside the question.
        let is_beside = self.editor.upgrade().is_some_and(|editor| {
            editor.focus_handle(cx).is_focused(window)
                && markdown_live_preview::layer_at_foot(editor.read(cx))
                    .is_none_or(|owner| owner == LayerOwner::Asked)
        });
        // A press on the page takes the keys, and says nothing yet: letting go decides.
        if is_beside && self.press.is_some() {
            return;
        }
        if !is_beside {
            self.set_aside(cx);
        }
        self.close(cx);
    }

    /// Closes the question. The agent goes on with one that it was asked.
    pub(crate) fn put_off(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lifted = self.question.as_ref().and_then(|question| question.lifted);
        self.set_aside(cx);
        self.go_home_from(lifted, window, cx);
    }

    fn set_aside(&mut self, cx: &mut Context<Self>) {
        let is_waiting =
            |question: &mut Question| question.stage == Stage::Waiting || question.is_typed();
        if let Some(question) = self.question.take_if(is_waiting) {
            self.later = Some(Later {
                question,
                reply: None,
            });
            self.changed(cx);
        }
    }

    pub(super) fn explain(&self, words: &'static str, cx: &mut App) {
        use workspace::{Toast, notifications::NotificationId};
        if let Some(workspace) = self
            .editor
            .upgrade()
            .and_then(|editor| editor.read(cx).workspace())
        {
            workspace.update(cx, |workspace, cx| {
                workspace.show_toast(
                    Toast::new(NotificationId::unique::<Self>(), words).autohide(),
                    cx,
                );
            });
        }
    }

    /// Called while the page is drawn.
    pub(crate) fn come_back_later(
        &self,
        page: &TextOverlayContext,
        editor: &Entity<Editor>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(later) = &self.later else { return };
        let has_room = self.question.is_none() && editor.focus_handle(cx).is_focused(window);
        if !has_room || (!later.question.is_stale && !later.question.is_in_sight(page, editor, cx))
        {
            return;
        }
        let note = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            note.update(cx, |note, cx| note.come_back_now(window, cx))
                .ok();
        });
    }

    fn come_back_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_in_note = self.editor.upgrade().is_some_and(|editor| {
            editor.focus_handle(cx).is_focused(window)
                && markdown_live_preview::layer_at_foot(editor.read(cx)).is_none()
        });
        if self.question.is_some() || !is_in_note || self.is_kept_from_view(cx) {
            return;
        }
        // When the line itself went away there is nowhere to put a question.
        if let Some(later) = &self.later
            && later.question.is_stale
            && let Some(editor) = self.editor.upgrade()
            && later
                .question
                .line
                .as_ref()
                .is_none_or(|line| line.bounds(&editor, cx).is_none())
        {
            self.later = None;
            self.explain(OLD_NOTE, cx);
            return;
        }
        // A sheet can have been laid over its line.
        let covered = self.covered(cx);
        let is_free = |later: &mut Later| later.question.may_return(&covered);
        let Some(Later {
            mut question,
            reply,
        }) = self.later.take_if(is_free)
        else {
            return;
        };
        let now = cx.background_executor().now();
        question.show = Tween::still(0., now);
        question.show.go(1., now, lasting(COME, cx), now);
        question.lifted = None;
        question.hold = Hold::Free;
        question.top_row = None;
        question.is_enter_down = false;
        let is_stale = question.is_stale;
        self.going = None;
        self.question = Some(question);
        self.take_keys(window, cx);
        self.make_room(window, cx);
        match reply {
            _ if is_stale => self.show(Stage::Silent, OLD_NOTE.into(), None, cx),
            Some(reply) => self.show_reply(reply, cx),
            None => self.changed(cx),
        }
    }
}

impl Question {
    /// A sheet in either view may now cover the answer, even with its sign still visible.
    pub(super) fn may_return(&self, covered: &[Range<usize>]) -> bool {
        self.at().is_some_and(|at| !self.is_covered(at, covered))
            && covered.iter().all(|range| {
                self.covered_at_send
                    .iter()
                    .any(|old| old.start <= range.start && range.end <= old.end)
            })
    }

    fn is_in_sight(&self, page: &TextOverlayContext, editor: &Entity<Editor>, cx: &App) -> bool {
        let seen = markdown_live_preview::page_in_sight(editor, cx).unwrap_or(page.text_bounds);
        let line = self.line.as_ref();
        let bounds = line.and_then(|line| line.bounds(editor, cx));
        bounds.is_some_and(|bounds| bounds.intersect(&seen).size.height > px(0.5))
    }
}
