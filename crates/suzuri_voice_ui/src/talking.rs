//! Runs the talk. Every rule of the conversation is in `Talk`: here it is told
//! what happens, and what it answers is carried out. In this order: what the
//! student asks for, how a talk begins, the outputs one by one, and what is kept.
//! The session with the model is in `session`, listening and speaking in `speech`,
//! the files that both need in `download`, and following the note in `place`.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::Result;
use collections::HashSet;
use db::{AppDatabase, kvp::KeyValueStore};
use editor::Editor;
use gpui::{App, AppContext as _, Context, Entity, SharedString, Subscription, Task, WeakEntity};
use markdown_live_preview::{NoteKey, thing_containing};
use multi_buffer::MultiBufferRow;
use settings::Settings as _;
use suzuri_voice::{
    claude_code,
    context::scan::scan,
    helper::{
        self, Helper, HelperEvents,
        files::{FilesState, SpeechFiles},
    },
    language::{Language, note_language},
    partner::{self, ModelChoice, Opening, Partner, PartnerEvents},
    reply::At,
    sound::devices::{Devices, SystemDevices},
    store::{GO_ON_WITHIN_SECONDS, TalkRow, TalksDb},
    talk::{Ending, Input, Notice, Output, Show, State, Talk, TalkOptions, Trouble, Turn},
};
use suzuri_voice_helper::protocol::Start;
use text::Point;
use util::ResultExt as _;

use crate::{
    StartedBy, TalkView, UserRequest, VoiceSettings,
    apply::{Page, input_of, tell},
    covers::{Covers, NoHelp, no_help},
    follow::{call_is_running, note_to_start_with},
    question_field, remember_quiet,
    sentences::{Condition, Readiness, next_step},
};

mod download;
mod place;
mod session;
mod speech;
#[cfg(test)]
mod tests;

use download::Download;
use place::FollowedNote;
use session::Session;
use speech::{Speech, WithoutFiles};

/// So long Claude is given for the next piece of an answer.
const PATIENCE: Duration = Duration::from_secs(30);
/// Another model can run on this computer, and take long to read a note.
const PATIENCE_WITH_OTHERS: Duration = Duration::from_secs(120);

/// Whom the student has agreed to send notes to.
const AGREED: &str = "suzuri_voice_agreed_to_send";

/// What the driver needs from outside the app. Tests put something else there.
pub trait Outside: 'static {
    fn claude_is_there(&self) -> bool;
    fn open_partner(
        &self,
        choice: &ModelChoice,
        opening: Opening,
        cx: &mut App,
    ) -> (Box<dyn Partner>, PartnerEvents);
    fn unix_seconds(&self) -> i64;
    fn speech_program(&self) -> Option<PathBuf>;
    fn speech_files(&self) -> SpeechFiles;
    fn start_helper(
        &self,
        program: &Path,
        start: Start,
        cx: &App,
    ) -> Result<(Helper, HelperEvents)>;
    fn devices(&self, cx: &App) -> Box<dyn Devices>;
}

pub(crate) struct System;

impl Outside for System {
    fn claude_is_there(&self) -> bool {
        claude_code::find().is_some()
    }

    fn open_partner(
        &self,
        choice: &ModelChoice,
        opening: Opening,
        cx: &mut App,
    ) -> (Box<dyn Partner>, PartnerEvents) {
        partner::open(choice, opening, cx)
    }

    fn unix_seconds(&self) -> i64 {
        chrono::Utc::now().timestamp()
    }

    fn speech_program(&self) -> Option<PathBuf> {
        helper::helper_program()
    }

    fn speech_files(&self) -> SpeechFiles {
        SpeechFiles::installed()
    }

    fn start_helper(
        &self,
        program: &Path,
        start: Start,
        cx: &App,
    ) -> Result<(Helper, HelperEvents)> {
        Helper::start(program, start, cx)
    }

    fn devices(&self, cx: &App) -> Box<dyn Devices> {
        Box::new(SystemDevices::from_settings(cx))
    }
}

/// The driver, one for the app. Dropping it ends the talk and all that runs for it.
pub(crate) struct Talking {
    view: Entity<TalkView>,
    outside: Rc<dyn Outside>,
    /// The student wants to talk, and something has to be said or done first.
    wanted: Option<WantedTalk>,
    running: Option<RunningTalk>,
    download: Option<Download>,
    /// How many sessions were opened, which gives each its number.
    sessions: usize,
    /// Those of `AGREED` that may not be written down yet.
    agreed: HashSet<String>,
    last_talk_id: i64,
    /// Everything for the database, one after the other. A talk that is still
    /// being stored would outlive the deletion of all talks.
    writing: Option<Task<()>>,
    _requests: Subscription,
    _quits: Subscription,
    _wakes: Subscription,
}

struct WantedTalk {
    note: WeakEntity<Editor>,
    key: NoteKey,
    by: StartedBy,
    model: ModelChoice,
    /// None of them is sent before the talk begins.
    questions: Vec<SharedString>,
    /// The notice on the page says what is sent.
    is_told_what_is_sent: bool,
    /// Looks at the speech files on the disk, or whether a call is over.
    looks: Option<Task<()>>,
}

impl WantedTalk {
    fn note(&self, cx: &App) -> Option<Entity<Editor>> {
        self.note
            .upgrade()
            .filter(|note| self.key.is_same(&NoteKey::of(note.read(cx), cx), cx))
    }
}

/// All of a talk that is on. When it is dropped, nothing of it goes on.
struct RunningTalk {
    talk: Talk,
    /// The editor that the talk is drawn in, one of those with the note.
    note: WeakEntity<Editor>,
    followed: FollowedNote,
    model: ModelChoice,
    /// Answers are written and not spoken.
    quiet: bool,
    page: Page,
    session: Session,
    speech: Speech,
    /// `None` for a note without a file, whose talks are not kept.
    row: Option<TalkRow>,
    /// Wakes the talk at `Talk::next_wake`.
    timer: Option<(Instant, Task<()>)>,
    /// One for each terminal, as any of them can be the one that works.
    signing_in: Vec<Task<()>>,
}

impl Talking {
    pub(crate) fn new(
        outside: Rc<dyn Outside>,
        view: Entity<TalkView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let requests = cx.subscribe(&view, |this, _, request, cx| this.requested(request, cx));
        let this = cx.weak_entity();
        let wakes = cx.on_system_wake(move |cx| {
            this.update(cx, |this, cx| this.computer_woke(cx)).log_err();
        });
        Self {
            view,
            outside,
            wanted: None,
            running: None,
            download: None,
            sessions: 0,
            agreed: HashSet::default(),
            last_talk_id: 0,
            writing: None,
            _requests: requests,
            _quits: cx.on_app_quit(Self::quit),
            _wakes: wakes,
        }
    }

    // What the student asks for.

    fn requested(&mut self, request: &UserRequest, cx: &mut Context<Self>) {
        match request {
            UserRequest::Start { note, by } => self.start(note, *by, cx),
            UserRequest::Agree => self.agree(cx),
            UserRequest::SignIn => self.sign_in(cx),
            UserRequest::Download => self.download_requested(cx),
            UserRequest::StopDownload => self.stop_download(cx),
            UserRequest::Write(question) => {
                self.view
                    .update(cx, |view, cx| view.question_is_sent(question, cx));
                if self.running.is_some() {
                    self.handle(Input::Typed(question.to_string()), cx);
                } else if let Some(wanted) = &mut self.wanted {
                    wanted.questions.push(question.clone());
                } else {
                    self.give_up_wanted(cx);
                }
            }
            UserRequest::Resume if !self.is_note_in_front(cx) => {}
            // "Not now". There is no talk to look back on.
            UserRequest::End if self.running.is_none() => self.give_up_wanted(cx),
            UserRequest::End
            | UserRequest::PutAwayUnsent
            | UserRequest::StopSpeech
            | UserRequest::Quiet(_)
            | UserRequest::Pause
            | UserRequest::Resume => {
                if let Some(input) = input_of(request) {
                    self.handle(input, cx);
                }
            }
        }
    }

    fn start(&mut self, note: &Entity<Editor>, by: StartedBy, cx: &mut Context<Self>) {
        if let Some(why) = no_help(note, cx) {
            self.refuse(note, why, cx);
            return;
        }
        // A second question can be written before the first has started the talk.
        if let Some(running) = &self.running
            && self.view.read(cx).is_about(note, cx)
        {
            if by == StartedBy::Voice && !running.speech.is_on {
                self.turn_speech_on(WithoutFiles::OpenField, cx);
            }
            return;
        }
        // What the student has put away with the notice is not sent later on.
        let still_asks = self.is_asking(cx);
        let questions = self
            .wanted
            .take()
            .filter(|wanted| still_asks && wanted.key.is_same(&NoteKey::of(note.read(cx), cx), cx))
            .map_or_else(Vec::new, |wanted| wanted.questions);

        self.handle(Input::End, cx);
        self.view.update(cx, |view, cx| {
            view.detach(cx);
            view.close(cx);
        });
        self.want(note, by, questions, cx);
    }

    /// No talk begins, and what was asked for it can be read and asked again.
    pub(super) fn give_up_wanted(&mut self, cx: &mut Context<Self>) {
        self.wanted = None;
        if self.running.is_none() {
            self.view.update(cx, |view, cx| view.give_question_back(cx));
        }
    }

    /// Ends the talk and says why, in the place where the answers stand.
    fn refuse(&mut self, note: &Entity<Editor>, why: NoHelp, cx: &mut Context<Self>) {
        self.handle(Input::End, cx);
        self.give_up_wanted(cx);
        if self.view.read(cx).note().as_ref() == Some(note) || self.attach(note, cx) {
            let model = ModelChoice::parse(&VoiceSettings::get_global(cx).model);
            tell(&self.view, &Condition::NoHelp(why), &model, cx);
        }
    }

    /// Whether the talk had to end because nothing of its note may be sent now.
    fn ends_without_help(&mut self, cx: &mut Context<Self>) -> bool {
        let note = self.running.as_ref().and_then(|talk| talk.note.upgrade());
        let refused = note.and_then(|note| Some((no_help(&note, cx)?, note)));
        let Some((why, note)) = refused else {
            return false;
        };
        self.refuse(&note, why, cx);
        true
    }

    /// Whether a notice stands on the page that the student has to answer first.
    fn is_asking(&self, cx: &App) -> bool {
        let notice = self.view.read(cx).notice.as_ref();
        notice.is_some_and(|notice| !notice.fade.is_leaving())
    }

    fn want(
        &mut self,
        note: &Entity<Editor>,
        by: StartedBy,
        questions: Vec<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.wanted = Some(WantedTalk {
            note: note.downgrade(),
            key: NoteKey::of(note.read(cx), cx),
            by,
            model: ModelChoice::parse(&VoiceSettings::get_global(cx).model),
            questions,
            is_told_what_is_sent: false,
            looks: None,
        });
        self.start_when_ready(cx);
    }

    fn agree(&mut self, cx: &mut Context<Self>) {
        self.remember_agreement(cx);
        self.start_when_ready(cx);
    }

    fn remember_agreement(&mut self, cx: &mut Context<Self>) {
        let wanted = self.wanted.as_ref();
        let Some(wanted) = wanted.filter(|wanted| wanted.is_told_what_is_sent) else {
            return;
        };
        if wanted.note(cx).is_none() {
            self.give_up_wanted(cx);
            return;
        }
        let recipient = recipient(&wanted.model);
        self.agreed.insert(recipient.clone());
        if let Some(store) = key_value_store(cx) {
            let write = async move {
                let store = store.scoped(AGREED);
                store.write(recipient, "true".to_string()).await
            };
            self.write_down(write, cx);
        }
    }

    fn sign_in(&mut self, cx: &mut Context<Self>) {
        let note = self.running.as_ref().and_then(|talk| talk.note.upgrade());
        let Some(note) = note else {
            return;
        };
        let program = claude_code::find().unwrap_or_else(|| "claude".into());
        let task = claude_code::sign_in_task(&program);
        let terminal = cx.with_window(note.entity_id(), |window, cx| {
            let workspace = note.read(cx).workspace()?;
            Some(workspace.update(cx, |workspace, cx| {
                workspace.spawn_in_terminal(task, window, cx)
            }))
        });
        let Some(terminal) = terminal.flatten() else {
            return;
        };
        let signing_in = cx.spawn(async move |this, cx| {
            let status = terminal.await.and_then(|status| status.log_err());
            if status.is_some_and(|status| status.success()) {
                this.update(cx, |this, cx| this.handle(Input::TryAgain, cx))
                    .log_err();
            }
        });
        if let Some(running) = &mut self.running {
            running.signing_in.push(signing_in);
        }
    }

    /// Ends the talk that is on, so that it does not store itself again.
    pub(crate) fn delete_all_talks(&mut self, cx: &mut Context<Self>) {
        self.handle(Input::End, cx);
        if let Some(database) = TalksDb::try_global(cx) {
            self.write_down(async move { database.delete_all().await }, cx);
        }
    }

    // How a talk begins.

    fn start_when_ready(&mut self, cx: &mut Context<Self>) {
        let Some(wanted) = &mut self.wanted else {
            return;
        };
        // They are not looked at while they are being fetched, nor for a talk in
        // writing.
        if wanted.by == StartedBy::Writing || self.download.is_some() {
            self.start_with(FilesState::Missing { have: 0, of: 0 }, cx);
            return;
        }
        let files = self.outside.speech_files();
        let state = cx.background_spawn(async move { files.state() });
        wanted.looks = Some(cx.spawn(async move |this, cx| {
            let state = state.await;
            this.update(cx, |this, cx| this.start_with(state, cx))
                .log_err();
        }));
    }

    fn start_with(&mut self, speech_files: FilesState, cx: &mut Context<Self>) {
        let Some(wanted) = &self.wanted else {
            return;
        };
        let wants_speech = wanted.by == StartedBy::Voice;
        let note = wanted.note(cx).and_then(|note| match wanted.by {
            StartedBy::Writing => Some(note),
            // It can take long until the files are there, and the student goes on
            // working meanwhile.
            StartedBy::Voice => note_to_start_with(&note, cx),
        });
        let Some(note) = note else {
            self.give_up_wanted(cx);
            return;
        };
        if let Some(why) = no_help(&note, cx) {
            self.refuse(&note, why, cx);
            return;
        }
        let speech_program = self.outside.speech_program().is_some();
        let can_speak = speech_program && speech_files == FilesState::Ready;
        let is_in_writing = wants_speech && !can_speak && starts_quiet(&note, cx);
        let readiness = Readiness {
            model: wanted.model.clone(),
            claude_code: self.outside.claude_is_there(),
            speech_program,
            speech_files,
            wants_speech: wants_speech && !is_in_writing,
            told_what_is_sent: self.has_agreed(&wanted.model, cx),
        };
        let condition = next_step(&readiness);
        if is_in_writing && !matches!(condition, Some(Condition::Talk(_))) {
            // The talk begins with what is written there.
            self.give_up_wanted(cx);
            open_question_field(&note, &self.view, cx);
            return;
        }
        if self.view.read(cx).note().as_ref() != Some(&note) && !self.attach(&note, cx) {
            log::warn!("The note to talk about is in no window");
            return;
        }
        match condition {
            Some(Condition::SpeechFilesMissing { .. }) if self.download.is_some() => {
                self.show_download(cx);
            }
            Some(condition) => {
                if let Some(wanted) = &mut self.wanted {
                    wanted.is_told_what_is_sent = matches!(
                        condition,
                        Condition::WhatIsSent { .. } | Condition::SpeechFilesMissing { .. }
                    );
                }
                tell(&self.view, &condition, &readiness.model, cx);
            }
            None if wants_speech && call_is_running(cx) => {
                tell(&self.view, &Condition::CallRunning, &readiness.model, cx);
                self.start_after_call(cx);
            }
            None => {
                if let Some(wanted) = self.wanted.take() {
                    self.begin(&note, wanted.model, wants_speech, cx);
                    for question in wanted.questions {
                        self.handle(Input::Typed(question.into()), cx);
                    }
                }
            }
        }
    }

    /// Returns whether it worked, which needs a window.
    fn attach(&self, note: &Entity<Editor>, cx: &mut Context<Self>) -> bool {
        let is_attached = cx.with_window(note.entity_id(), |window, cx| {
            self.view
                .update(cx, |view, cx| view.attach(note, window, cx));
        });
        is_attached.is_some()
    }

    fn has_agreed(&self, model: &ModelChoice, cx: &App) -> bool {
        let recipient = recipient(model);
        self.agreed.contains(&recipient)
            || key_value_store(cx).is_some_and(|store| {
                let agreed = store.scoped(AGREED).read(&recipient);
                agreed.log_err().flatten().is_some()
            })
    }

    fn begin(
        &mut self,
        note: &Entity<Editor>,
        model: ModelChoice,
        speech: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(followed) = self.follow(note, cx) else {
            log::warn!("The note to talk about is in no window");
            return;
        };
        Self::keep_tab(note, cx);
        let text = note.read(cx).buffer().read(cx).snapshot(cx).text();
        let (row, earlier) = self.stored_talk(note, cx);
        let quiet = starts_quiet(note, cx);
        let options = TalkOptions {
            language: note_language(&scan(&text)).unwrap_or(Language::English),
            quiet,
            speech,
            earlier,
            patience: match &model {
                ModelChoice::ClaudeByLength | ModelChoice::Claude(_) => PATIENCE,
                ModelChoice::App { .. } => PATIENCE_WITH_OTHERS,
            },
        };
        let (mut talk, outputs) = Talk::start(options, cx.background_executor().now());
        if let Some(strip) = &self.view.read(cx).unsent {
            talk.not_sent.clone_from(&strip.notice.interrupted);
        }
        self.running = Some(RunningTalk {
            talk,
            note: note.downgrade(),
            followed,
            quiet,
            page: Page::new(self.view.clone(), model.clone()),
            model,
            session: Session::default(),
            speech: Speech::new(speech),
            row,
            timer: None,
            signing_in: Vec::new(),
        });
        self.view.update(cx, |view, cx| view.set_talking(true, cx));
        self.carry_out_all(outputs, cx);
        if let Some(running) = &mut self.running
            && quiet
            && running.speech.sound_is_open()
        {
            // The talk says so only when it changes.
            running.page.tell(&Condition::Talk(Notice::Quiet), cx);
        }
        self.look_for_note(cx);
    }

    /// `None` without a talk.
    pub(crate) fn is_quiet(&self) -> Option<bool> {
        self.running.as_ref().map(|running| running.quiet)
    }

    /// Not everything that an entity holds is dropped when the app quits. What was
    /// said last is still kept.
    fn quit(&mut self, cx: &mut Context<Self>) -> impl Future<Output = ()> + use<> {
        self.wanted = None;
        self.download = None;
        self.handle(Input::End, cx);
        let writing = self.writing.take();
        async move {
            if let Some(writing) = writing {
                writing.await;
            }
        }
    }

    // The talk is told what happens, and what it answers is carried out.

    fn handle(&mut self, input: Input, cx: &mut Context<Self>) {
        // Recognition can finish after a cover has paused the talk. At
        // rest it would discard the question before the session can say why.
        if matches!(&input, Input::Heard { text, .. } if !text.is_empty())
            && self.ends_without_help(cx)
        {
            return;
        }
        let can_stop_the_voice = matches!(
            input,
            Input::SpeechStarted
                | Input::Heard { .. }
                | Input::Typed(_)
                | Input::Hush
                | Input::SetQuiet(_)
                | Input::NoteLeft
                | Input::End
        );
        let speech = self.running.as_ref().map(|running| &running.speech);
        if can_stop_the_voice && let Some(reached) = speech.and_then(Speech::voice_has_reached) {
            self.tell_talk(reached, cx);
        }
        self.tell_talk(input, cx);
    }

    fn tell_talk(&mut self, input: Input, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        match &input {
            Input::SpeechReady => running.speech.is_on = true,
            Input::Trouble(Trouble::SpeechProgramStopped) => running.speech.is_on = false,
            _ => {}
        }
        if matches!(&input, Input::Typed(text) | Input::Heard { text, .. } if !text.is_empty()) {
            running.page.new_words_come();
        }
        let now = cx.background_executor().now();
        let was_asked = running.talk.is_asked();
        let outputs = running.talk.handle(input, now);
        self.carry_out_all(outputs, cx);
        let running = self.running.as_ref();
        if was_asked && running.is_some_and(|running| !running.talk.is_asked()) {
            self.view.update(cx, |view, cx| view.give_question_back(cx));
        }
    }

    fn carry_out_all(&mut self, outputs: Vec<Output>, cx: &mut Context<Self>) {
        for output in outputs {
            self.carry_out(output, cx);
        }
        let speech = self.running.as_mut().map(|running| &mut running.speech);
        if let Some(input) = speech.and_then(|speech| speech.next_input.take()) {
            self.handle(input, cx);
        }
        self.follow_state(cx);
        self.set_timer(cx);
    }

    fn carry_out(&mut self, output: Output, cx: &mut Context<Self>) {
        match output {
            Output::Open => self.open_session(cx),
            Output::Ask { turn, question } => {
                if let Some(running) = &mut self.running {
                    running.page.asks(&question.text);
                }
                // From here on "this" is what the student means by it, and not
                // what the last answer was about.
                self.follow_state(cx);
                self.ask(turn, question, cx);
            }
            Output::StopPartner => self.stop_partner(),
            Output::MoveLine(at) => self.move_line(&at, cx),
            // The files may well be there, when the talk began in writing.
            Output::Show(Show::Notice(Notice::NeedsSpeechFiles)) => {
                self.turn_speech_on(WithoutFiles::SaySo, cx);
            }
            Output::Show(show) => {
                if let Some(running) = &mut self.running {
                    running.page.show(show, cx);
                }
            }
            Output::Quiet(quiet) => self.remember_quiet(quiet, cx),
            Output::Keep(turn) => self.keep(turn, cx),
            Output::End(ending) => self.end(ending, cx),
            Output::Microphone(_)
            | Output::Listen(_)
            | Output::GoesOn
            | Output::Say { .. }
            | Output::StopSound => self.carry_out_sound(output, cx),
        }
    }

    /// Brings the line and the session in step with where the talk stands.
    fn follow_state(&mut self, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        running
            .page
            .follow(&running.talk, running.speech.sound_is_open(), cx);
        let is_in_writing = !running.speech.is_on;
        self.view
            .update(cx, |view, _| view.set_in_writing(is_in_writing));
        if running.talk.state() == State::Stuck {
            // It opens another one when the student has done something. This one
            // would leave its program waiting until then.
            running.session = Session::default();
        }
    }

    fn set_timer(&mut self, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        let wake = running.talk.next_wake();
        if running.timer.as_ref().map(|(at, _)| *at) == wake {
            return;
        }
        running.timer = wake.map(|at| {
            let time = at.saturating_duration_since(cx.background_executor().now());
            let timer = cx.background_executor().timer(time);
            let task = cx.spawn(async move |this, cx| {
                timer.await;
                this.update(cx, |this, cx| {
                    if let Some(running) = &mut this.running {
                        running.timer = None;
                    }
                    this.handle(Input::Tick, cx);
                })
                .log_err();
            });
            (at, task)
        });
    }

    /// Points at a line of the open note. The line on the page stays where it is
    /// when the place is in another note, or is not to be seen in this one.
    fn move_line(&mut self, at: &At, cx: &mut Context<Self>) {
        let Some(running) = self.running.as_ref().filter(|_| at.note.is_none()) else {
            return;
        };
        let (Some(note), Some(context)) = (running.note.upgrade(), &running.session.context) else {
            return;
        };
        let snapshot = note.read(cx).buffer().read(cx).snapshot(cx);
        let covers = note.update(cx, |note, cx| Covers::of(note, cx));
        let sent = covers.for_talk(&snapshot.text());
        let Some(row) = context.row_of(at.line, &sent) else {
            return;
        };
        if covers.touch(&(row..=row)) {
            return;
        }
        let end = Point::new(row, snapshot.line_len(MultiBufferRow(row)));
        let line: String = snapshot.text_for_range(Point::new(row, 0)..end).collect();
        // The marks of a quote belong to all of it and not to this line.
        let text = line
            .trim_start_matches(|character: char| character == '>' || character.is_whitespace());
        let start = Point::new(row, (line.len() - text.len()) as u32);
        let range = snapshot.anchor_before(start)..snapshot.anchor_after(end);
        if let Some(thing) = thing_containing(&note, range, cx) {
            self.view
                .update(cx, |view, cx| view.point_at(Some(thing), cx));
        }
    }

    fn remember_quiet(&mut self, quiet: bool, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        running.quiet = quiet;
        let note = running.note.upgrade();
        let project = note.and_then(|note| note.read(cx).project().cloned());
        if let Some(project) = project {
            remember_quiet(quiet, project.read(cx).fs().clone(), cx);
        }
    }

    fn end(&mut self, ending: Ending, cx: &mut Context<Self>) {
        let Some(mut running) = self.running.take() else {
            return;
        };
        let model = running.model.clone();
        let not_sent = std::mem::take(&mut running.talk.not_sent);
        drop(running);
        self.view.update(cx, |view, cx| {
            view.show_unsent(&not_sent, cx);
            view.set_level(0., cx);
            view.set_look(None, cx);
            view.set_speaking(false, cx);
            view.set_talking(false, cx);
            view.set_in_writing(false);
            view.give_question_back(cx);
            if view.note().is_none() {
                // The note has gone, or may not be talked about any more.
                view.close(cx);
            }
        });
        tell(&self.view, &Condition::Ended(ending), &model, cx);
    }

    // What is kept.

    /// The talk that goes on, with its turns, or a new one. Nothing for a note
    /// without a file.
    fn stored_talk(&mut self, note: &Entity<Editor>, cx: &App) -> (Option<TalkRow>, Vec<Turn>) {
        let Some(abs_path) = path_of(note, cx) else {
            return (None, Vec::new());
        };
        let now = self.outside.unix_seconds();
        let latest = TalksDb::try_global(cx)
            .and_then(|database| database.latest(abs_path.clone()).log_err().flatten())
            .filter(|talk| now - talk.last_at < GO_ON_WITHIN_SECONDS);
        if let Some(talk) = latest {
            let row = TalkRow {
                id: talk.id,
                abs_path,
                began_at: talk.began_at,
            };
            return (Some(row), talk.turns);
        }
        (Some(self.new_row(abs_path)), Vec::new())
    }

    fn new_row(&mut self, abs_path: String) -> TalkRow {
        let now = self.outside.unix_seconds();
        // Two talks can begin within a second.
        self.last_talk_id = (now * 1000).max(self.last_talk_id + 1);
        TalkRow {
            id: self.last_talk_id,
            abs_path,
            began_at: now,
        }
    }

    /// The note may have been saved for the first time or renamed since the last
    /// turn. What is kept from then on is found with the file that it is in now.
    fn row_now(&mut self, cx: &App) -> Option<TalkRow> {
        let running = self.running.as_ref()?;
        let row = running.row.clone();
        // A closed note has no path any more, and still its last turn is kept.
        let path = running.note.upgrade().and_then(|note| path_of(&note, cx));
        let is_known = |path: &String| row.as_ref().is_some_and(|row| row.abs_path == *path);
        match path.filter(|path| !is_known(path)) {
            Some(path) => Some(self.new_row(path)),
            None => row,
        }
    }

    fn keep(&mut self, turn: Turn, cx: &mut Context<Self>) {
        let row = self.row_now(cx);
        let Some(running) = &mut self.running else {
            return;
        };
        running.row = row.clone();
        running.page.turn_is_over(cx);
        if let Some(row) = row
            && let Some(database) = TalksDb::try_global(cx)
        {
            let now = self.outside.unix_seconds();
            self.write_down(async move { database.keep(row, turn, now).await }, cx);
        }
    }

    fn write_down(
        &mut self,
        write: impl Future<Output = Result<()>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let before = self.writing.take();
        // Nothing runs on the foreground thread while the app waits to quit.
        self.writing = Some(cx.background_spawn(async move {
            if let Some(before) = before {
                before.await;
            }
            write.await.log_err();
        }));
    }
}

/// Opens the field for a question about this note, if it is not open already.
fn open_question_field(note: &Entity<Editor>, view: &Entity<TalkView>, cx: &mut App) {
    if view.read(cx).is_written_on(note) {
        return;
    }
    cx.with_window(note.entity_id(), |window, cx| {
        if let Some(workspace) = note.read(cx).workspace() {
            workspace.update(cx, |workspace, cx| {
                question_field::open(note.clone(), workspace, window, cx)
            });
        }
    });
}

/// A screen reader speaks already.
fn starts_quiet(note: &Entity<Editor>, cx: &mut App) -> bool {
    VoiceSettings::get_global(cx).quiet
        || cx
            .with_window(note.entity_id(), |window, _| window.is_a11y_active())
            .unwrap_or(false)
}

/// Who gets the note. Another model of the same provider is no news.
fn recipient(model: &ModelChoice) -> String {
    match model {
        ModelChoice::ClaudeByLength | ModelChoice::Claude(_) => "claude".to_string(),
        ModelChoice::App { provider, .. } => format!("provider:{provider}"),
    }
}

/// Unlike `global`, does not panic when the app has no database.
fn key_value_store(cx: &App) -> Option<KeyValueStore> {
    cx.try_global::<AppDatabase>()
        .map(KeyValueStore::from_app_db)
}

fn path_of(note: &Entity<Editor>, cx: &App) -> Option<String> {
    let file = NoteKey::of(note.read(cx), cx).file(cx)?;
    Some(file.to_string_lossy().into_owned())
}
