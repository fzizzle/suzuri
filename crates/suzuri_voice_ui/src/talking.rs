//! Runs the talk. Every rule of the conversation is in `Talk`: here it is told
//! what happens, and what it answers is carried out. In this order: what the
//! student asks for, how a talk begins, the outputs one by one, sound, and what is
//! kept. The session with the model is in `session`.

use std::{
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::Result;
use collections::HashSet;
use db::{AppDatabase, kvp::KeyValueStore};
use editor::Editor;
use gpui::{App, Context, Entity, SharedString, Subscription, Task, WeakEntity};
use markdown_live_preview::{covered_from, thing_containing};
use multi_buffer::MultiBufferRow;
use settings::Settings as _;
use suzuri_voice::{
    claude_code,
    context::scan::scan,
    helper::files::FilesState,
    language::{Language, note_language},
    partner::{self, ModelChoice, Opening, Partner, PartnerEvents},
    reply::At,
    store::{GO_ON_WITHIN_SECONDS, TalkRow, TalksDb},
    talk::{Ending, Input, Output, State, Talk, TalkOptions, Turn},
};
use text::Point;
use util::ResultExt as _;

use crate::{
    StartedBy, TalkView, UserRequest, VoiceSettings,
    apply::{Page, input_of, tell},
    remember_quiet,
    sentences::{Condition, Readiness, next_step},
};

mod session;
#[cfg(test)]
mod tests;

use session::Session;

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
}

/// The driver, one for the app. Dropping it ends the talk and all that runs for it.
pub(crate) struct Talking {
    view: Entity<TalkView>,
    outside: Rc<dyn Outside>,
    /// The student wants to talk, and something has to be said or done first.
    wanted: Option<WantedTalk>,
    running: Option<RunningTalk>,
    /// How many sessions were opened, which gives each its number.
    sessions: usize,
    /// Those of `AGREED` that may not be written down yet.
    agreed: HashSet<String>,
    last_talk_id: i64,
    /// Everything for the database, one after the other. A talk that is still
    /// being stored would outlive the deletion of all talks.
    writing: Option<Task<()>>,
    _requests: Subscription,
}

struct WantedTalk {
    note: WeakEntity<Editor>,
    by: StartedBy,
    model: ModelChoice,
    /// None of them is sent before the talk begins.
    questions: Vec<SharedString>,
}

/// All of a talk that is on. When it is dropped, nothing of it goes on.
struct RunningTalk {
    talk: Talk,
    note: WeakEntity<Editor>,
    model: ModelChoice,
    page: Page,
    session: Session,
    microphone_is_open: bool,
    /// `None` for a note without a file, whose talks are not kept.
    row: Option<TalkRow>,
    /// Wakes the talk at `Talk::next_wake`.
    timer: Option<(Instant, Task<()>)>,
    signing_in: Option<Task<()>>,
    _note_closes: Subscription,
}

impl Talking {
    pub(crate) fn new(
        outside: Rc<dyn Outside>,
        view: Entity<TalkView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let requests = cx.subscribe(&view, |this, _, request, cx| this.requested(request, cx));
        Self {
            view,
            outside,
            wanted: None,
            running: None,
            sessions: 0,
            agreed: HashSet::default(),
            last_talk_id: 0,
            writing: None,
            _requests: requests,
        }
    }

    // What the student asks for.

    fn requested(&mut self, request: &UserRequest, cx: &mut Context<Self>) {
        match request {
            UserRequest::Start { note, by } => self.start(note, *by, cx),
            UserRequest::Agree => self.agree(cx),
            UserRequest::SignIn => self.sign_in(cx),
            UserRequest::Download | UserRequest::StopDownload => {
                self.speech_files_requested(cx);
            }
            UserRequest::Write(question) if self.running.is_none() => {
                if let Some(wanted) = &mut self.wanted {
                    wanted.questions.push(question.clone());
                }
            }
            // "Not now". There is no talk to look back on.
            UserRequest::End if self.running.is_none() => self.wanted = None,
            UserRequest::Write(_)
            | UserRequest::End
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
        // A second question can be written before the first has started the talk.
        if self.running.is_some() && self.view.read(cx).is_about(note, cx) {
            return;
        }
        // What the student has put away with the notice is not sent later on.
        let still_asks = self.view.read(cx).notice.as_ref();
        let still_asks = still_asks.is_some_and(|notice| !notice.fade.is_leaving());
        let questions = self
            .wanted
            .take()
            .filter(|wanted| still_asks && wanted.note == *note)
            .map_or_else(Vec::new, |wanted| wanted.questions);

        self.handle(Input::End, cx);
        self.view.update(cx, |view, cx| view.close(cx));
        self.wanted = Some(WantedTalk {
            note: note.downgrade(),
            by,
            model: ModelChoice::parse(&VoiceSettings::get_global(cx).model),
            questions,
        });
        self.start_when_ready(cx);
    }

    fn agree(&mut self, cx: &mut Context<Self>) {
        let Some(wanted) = &self.wanted else {
            return;
        };
        let recipient = recipient(&wanted.model);
        self.agreed.insert(recipient.clone());
        if let Some(store) = key_value_store(cx) {
            let write = async move {
                let store = store.scoped(AGREED);
                store.write(recipient, "true".to_string()).await
            };
            self.write_down(write, cx);
        }
        self.start_when_ready(cx);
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
            running.signing_in = Some(signing_in);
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
        let Some(wanted) = &self.wanted else {
            return;
        };
        let Some(note) = wanted.note.upgrade() else {
            self.wanted = None;
            return;
        };
        if self.view.read(cx).note().as_ref() != Some(&note) {
            let view = self.view.clone();
            let is_attached = cx.with_window(note.entity_id(), |window, cx| {
                view.update(cx, |view, cx| view.attach(&note, window, cx));
            });
            if is_attached.is_none() {
                log::warn!("The note to talk about is in no window");
                return;
            }
        }
        let (speech_program, speech_files) = self.speech_is_there();
        let readiness = Readiness {
            model: wanted.model.clone(),
            claude_code: self.outside.claude_is_there(),
            speech_program,
            speech_files,
            wants_speech: wanted.by == StartedBy::Voice,
            told_what_is_sent: self.has_agreed(&wanted.model, cx),
        };
        if let Some(condition) = next_step(&readiness) {
            tell(&self.view, &condition, &readiness.model, cx);
            return;
        }
        if let Some(wanted) = self.wanted.take() {
            self.begin(&note, wanted.model, cx);
            for question in wanted.questions {
                self.handle(Input::Typed(question.into()), cx);
            }
        }
    }

    fn has_agreed(&self, model: &ModelChoice, cx: &App) -> bool {
        let recipient = recipient(model);
        self.agreed.contains(&recipient)
            || key_value_store(cx).is_some_and(|store| {
                let agreed = store.scoped(AGREED).read(&recipient);
                agreed.log_err().flatten().is_some()
            })
    }

    fn begin(&mut self, note: &Entity<Editor>, model: ModelChoice, cx: &mut Context<Self>) {
        let text = note.read(cx).buffer().read(cx).snapshot(cx).text();
        let (row, earlier) = self.stored_talk(note, cx);
        let options = TalkOptions {
            language: note_language(&scan(&text)).unwrap_or(Language::English),
            quiet: VoiceSettings::get_global(cx).quiet,
            speech: false,
            earlier,
            patience: match &model {
                ModelChoice::ClaudeByLength | ModelChoice::Claude(_) => PATIENCE,
                ModelChoice::App { .. } => PATIENCE_WITH_OTHERS,
            },
        };
        let (talk, outputs) = Talk::start(options, cx.background_executor().now());
        self.running = Some(RunningTalk {
            talk,
            note: note.downgrade(),
            page: Page::new(self.view.clone(), model.clone()),
            model,
            session: Session::default(),
            microphone_is_open: false,
            row,
            timer: None,
            signing_in: None,
            _note_closes: cx.observe_release(note, |this, _, cx| this.handle(Input::End, cx)),
        });
        self.view.update(cx, |view, cx| view.set_talking(true, cx));
        self.carry_out_all(outputs, cx);
    }

    // The talk is told what happens, and what it answers is carried out.

    fn handle(&mut self, input: Input, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        if matches!(&input, Input::Typed(text) | Input::Heard { text, .. } if !text.is_empty()) {
            running.page.new_words_come();
        }
        let now = cx.background_executor().now();
        let outputs = running.talk.handle(input, now);
        self.carry_out_all(outputs, cx);
    }

    fn carry_out_all(&mut self, outputs: Vec<Output>, cx: &mut Context<Self>) {
        for output in outputs {
            self.carry_out(output, cx);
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
            | Output::StopSound => self.carry_out_sound(output),
        }
    }

    /// Brings the line and the session in step with where the talk stands.
    fn follow_state(&mut self, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        let state = running.talk.state();
        running.page.follow(state, running.microphone_is_open, cx);
        if state == State::Stuck {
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
        let Some(row) = context.row_of(at.line, &snapshot.text()) else {
            return;
        };
        let covered_from = note.update(cx, |note, cx| covered_from(note, cx));
        if covered_from.is_some_and(|covered_from| covered_from.row <= row) {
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

    fn remember_quiet(&self, quiet: bool, cx: &mut Context<Self>) {
        let note = self.running.as_ref().and_then(|talk| talk.note.upgrade());
        let project = note.and_then(|note| note.read(cx).project().cloned());
        if let Some(project) = project {
            remember_quiet(quiet, project.read(cx).fs().clone(), cx);
        }
    }

    fn end(&mut self, ending: Ending, cx: &mut Context<Self>) {
        let Some(running) = self.running.take() else {
            return;
        };
        let model = running.model.clone();
        drop(running);
        self.view.update(cx, |view, cx| {
            view.set_look(None, cx);
            view.set_speaking(false, cx);
            view.set_talking(false, cx);
            if view.note().is_none() {
                // The note has gone, or may not be talked about any more.
                view.close(cx);
            }
        });
        tell(&self.view, &Condition::Ended(ending), &model, cx);
    }

    // Sound and the speech program. Everything that needs them comes here and goes
    // nowhere else. There is no speech program yet, so every talk is in writing.

    /// Whether there is a speech program, and its files.
    fn speech_is_there(&self) -> (bool, FilesState) {
        (false, FilesState::Missing { have: 0, of: 0 })
    }

    fn speech_files_requested(&mut self, cx: &mut Context<Self>) {
        if let Some(running) = &mut self.running {
            running.page.tell(&Condition::NoSpeechProgram, cx);
        }
    }

    fn carry_out_sound(&mut self, output: Output) {
        if let Output::Microphone(is_open) = output
            && let Some(running) = &mut self.running
        {
            running.microphone_is_open = is_open;
        }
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
        // Two talks can begin within a second.
        self.last_talk_id = (now * 1000).max(self.last_talk_id + 1);
        let row = TalkRow {
            id: self.last_talk_id,
            abs_path,
            began_at: now,
        };
        (Some(row), Vec::new())
    }

    fn keep(&mut self, turn: Turn, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        running.page.turn_is_over(cx);
        if let Some(row) = running.row.clone()
            && let Some(database) = TalksDb::try_global(cx)
        {
            let now = self.outside.unix_seconds();
            self.write_down(async move { database.keep(row, turn, now).await }, cx);
        }
    }

    fn write_down(
        &mut self,
        write: impl Future<Output = Result<()>> + 'static,
        cx: &mut Context<Self>,
    ) {
        let before = self.writing.take();
        self.writing = Some(cx.spawn(async move |_, _| {
            if let Some(before) = before {
                before.await;
            }
            write.await.log_err();
        }));
    }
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
    let buffer = note.read(cx).buffer().read(cx).as_singleton()?;
    let file = buffer.read(cx).file()?.clone();
    let path = file.as_local()?.abs_path(cx);
    Some(Path::to_string_lossy(&path).into_owned())
}
