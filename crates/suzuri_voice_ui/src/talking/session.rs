//! The session with the model: the note is read for it, questions go to it, and
//! what it says goes to the talk.

use editor::Editor;
use futures::StreamExt as _;
use gpui::{AppContext as _, Context, Entity, Task};
use markdown_live_preview::NoteKey;
use multi_buffer::ToPoint as _;
use suzuri_voice::{
    context::TalkContext,
    partner::{Opening, Partner, PartnerEvent, Problem, Question, TurnId},
    talk::{Input, State, earlier_text},
};
use util::ResultExt as _;

use super::Talking;
use crate::{
    covers::Covers,
    gather::{covered_paths, gather, note_view},
    sentences::Condition,
};

/// A session with the model, from the moment the note is read for it.
#[derive(Default)]
pub(super) struct Session {
    /// 0 for none.
    number: usize,
    /// Outlives the partner, since what has come of an answer is still shown at
    /// its places.
    pub(super) context: Option<TalkContext>,
    partner: Option<Box<dyn Partner>>,
    /// It came before the note was read.
    waiting: Option<(TurnId, Question)>,
    /// What the partner was asked, until something comes of it or it is given up.
    on_its_way: Option<Question>,
    /// The newest turn, until something of its answer has come.
    unanswered: Option<TurnId>,
    /// Reads the note.
    _reading: Option<Task<()>>,
    /// Listens to the partner.
    _events: Option<Task<()>>,
}

impl Session {
    fn is_on(&self, number: usize) -> bool {
        self.number == number && self.partner.is_some()
    }

    /// The question that would be lost if the session ended now.
    pub(super) fn take_unanswered(&mut self) -> Option<Question> {
        let waiting = self.waiting.take().map(|(_, question)| question);
        waiting.or(self.on_its_way.take())
    }
}

impl Talking {
    pub(super) fn open_session(&mut self, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        let Some(note) = running.note.upgrade() else {
            return;
        };
        running.session = Session::default();
        // Keep the greeting local. The note and its links are read only
        // when there is a question, after any edits made while listening.
        if !running.page.was_used() && running.talk.state() == State::Listening {
            let buffer = note.read(cx).buffer().read(cx).as_singleton();
            let title = buffer
                .and_then(|buffer| {
                    buffer
                        .read(cx)
                        .file()
                        .map(|file| crate::gather::title(file.file_name(cx)))
                })
                .unwrap_or_else(|| "Untitled".to_string());
            let summary = suzuri_voice::context::Summary {
                title,
                pictures: 0,
                notes: Vec::new(),
            };
            running.page.tell(&Condition::Started(summary), cx);
        }
    }

    // The talk may move to another view while gathering. A reload in either
    // view can change the file without changing a single word.
    fn can_send(
        &mut self,
        from: Option<Entity<Editor>>,
        asking: Option<&Question>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(running) = &self.running else {
            return false;
        };
        let key = &running.followed.following.read(cx).key;
        let changed = |note: Entity<Editor>| !key.is_same(&NoteKey::of(note.read(cx), cx), cx);
        if running.note.upgrade().is_none_or(changed) || from.is_some_and(changed) {
            let waiting = running
                .session
                .waiting
                .as_ref()
                .map(|(_, question)| question);
            let question = asking.or(waiting).cloned();
            let key = key.clone();
            let returned = self.view.read(cx).will_return_question(&key, cx);
            self.handle(Input::End, cx);
            if let Some(question) = question {
                self.view.update(cx, |view, cx| {
                    view.return_question(key, &question.text, returned && question.typed, cx)
                });
            }
            return false;
        }
        !self.ends_without_help(cx)
    }

    fn read_for_talk(&mut self, turn: TurnId, question: Question, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        let Some(note) = running.note.upgrade() else {
            return;
        };
        self.sessions += 1;
        let number = self.sessions;
        let edits = note.read(cx).buffer().read(cx).snapshot(cx).edit_count();
        let covered_notes = covered_paths(cx);
        let covers = note.update(cx, |note, cx| Covers::of(note, cx));
        let source = gather(&note, cx);
        let note = note.downgrade();
        let earlier = earlier_text(running.talk.turns());
        let reading = cx.spawn(async move |this, cx| {
            let source = source.await;
            let open = async move { TalkContext::open(source, earlier.as_deref()) };
            let (context, opening) = cx.background_spawn(open).await;
            this.update(cx, |this, cx| {
                let active = this.running.as_ref().map(|talk| talk.session.number);
                if active != Some(number) || !this.can_send(note.upgrade(), None, cx) {
                    return;
                }
                let Some(running) = &mut this.running else {
                    return;
                };
                let Some((turn, question)) = running.session.waiting.take() else {
                    return;
                };
                // Resolving a link or drawing can take time. If the note
                // changed, start over before handing anything to the program.
                let Some(current) = running.note.upgrade() else {
                    return;
                };
                if current.downgrade() != note
                    || covered_paths(cx) != covered_notes
                    || current.update(cx, |note, cx| Covers::of(note, cx)) != covers
                    || current.read(cx).buffer().read(cx).snapshot(cx).edit_count() != edits
                {
                    this.read_for_talk(turn, question, cx);
                    return;
                }
                running.session.context = Some(context);
                this.open_partner(opening, cx);
                this.ask(turn, question, cx);
            })
            .log_err();
        });
        running.session = Session {
            number,
            waiting: Some((turn, question)),
            _reading: Some(reading),
            ..Session::default()
        };
    }

    fn open_partner(&mut self, opening: Opening, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        let session = &mut running.session;
        let (partner, mut events) = self.outside.open_partner(&running.model, opening, cx);
        let number = session.number;
        session.partner = Some(partner);
        session._events = Some(cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                let goes_on = this.update(cx, |this, cx| this.partner_says(number, event, cx));
                if !matches!(goes_on, Ok(true)) {
                    break;
                }
            }
        }));
    }

    pub(super) fn ask(&mut self, turn: TurnId, question: Question, cx: &mut Context<Self>) {
        if !self.can_send(None, Some(&question), cx) {
            return;
        }
        let Some(running) = &mut self.running else {
            return;
        };
        let session = &mut running.session;
        let (Some(partner), Some(context)) = (&mut session.partner, &mut session.context) else {
            self.read_for_talk(turn, question, cx);
            return;
        };
        let Some(note) = running.note.upgrade() else {
            return;
        };
        let this = self.view.update(cx, |view, cx| {
            let this = view.this(cx);
            // The answer is about this until it names a place of its own. That of
            // the answer before is over.
            view.point_at(this.clone(), cx);
            this
        });
        let beside = this.map(|this| {
            let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
            this.range.start.to_point(&snapshot).row..=this.range.end.to_point(&snapshot).row
        });
        let now = note.update(cx, |note, cx| note_view(note, beside, cx));
        let message = context.question(&now.text, &now.situation, &question);
        partner.ask(turn, message);
        session.on_its_way = Some(question);
        running.talk.sent(turn);
        session.unanswered = Some(turn);
        self.follow_state(cx);
    }

    pub(super) fn stop_partner(&mut self) {
        if let Some(running) = &mut self.running {
            running.session.take_unanswered();
            if let Some(partner) = &mut running.session.partner {
                partner.stop();
            }
        }
    }

    /// Returns whether there is more to listen to. Events that were sent before
    /// the session was given up can come after that.
    fn partner_says(&mut self, number: usize, event: PartnerEvent, cx: &mut Context<Self>) -> bool {
        if self.ends_without_help(cx) {
            return false;
        }
        let session = self.running.as_mut().map(|running| &mut running.session);
        let Some(session) = session.filter(|session| session.is_on(number)) else {
            return false;
        };
        let own_turn = session.unanswered;
        match &event {
            PartnerEvent::Text { turn, .. } | PartnerEvent::Done { turn } => {
                if own_turn == Some(*turn)
                    && let Some(context) = &mut session.context
                {
                    session.unanswered = None;
                    session.on_its_way = None;
                    context.arrived();
                }
            }
            // If the talk asks it again, it comes here once more.
            PartnerEvent::Failed { turn, .. } if turn.is_some() && *turn == own_turn => {
                session.on_its_way = None;
            }
            // The session is gone, and its program would only wait.
            PartnerEvent::Failed { turn: None, .. } => {
                session.partner = None;
                session.on_its_way = None;
            }
            PartnerEvent::Ready
            | PartnerEvent::Waiting { .. }
            | PartnerEvent::Failed { turn: Some(_), .. } => {}
        }
        let has_no_access = matches!(
            &event,
            PartnerEvent::Failed {
                turn,
                problem: Problem::NotInstalled | Problem::SignedOut | Problem::Unavailable(_),
            } if turn.is_some() && *turn == session.unanswered
        );
        self.handle(Input::Partner(event), cx);
        if has_no_access
            && let Some(running) = &mut self.running
            && running.talk.state() == State::Away
        {
            // It is of no more use, which `State::Stuck` tells only once the student
            // is back at the note.
            running.session = Session::default();
        }
        let running = self.running.as_ref();
        running.is_some_and(|running| running.session.is_on(number))
    }
}
