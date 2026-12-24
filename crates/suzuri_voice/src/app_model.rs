//! A model that is set up in Suzuri as the partner. Such a model keeps nothing
//! between two questions, so the whole talk goes with each of them.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use futures::{FutureExt as _, StreamExt as _, channel::mpsc, select_biased};
use gpui::{App, AsyncApp, Task};
use language_model::{
    AuthenticateError, CompletionIntent, Event, LanguageModel, LanguageModelCompletionError,
    LanguageModelCompletionEvent, LanguageModelImage, LanguageModelProvider, LanguageModelRegistry,
    LanguageModelRequest, LanguageModelRequestMessage, MessageContent, ProviderErrorCategory, Role,
    SelectedModel,
};
use util::ResultExt as _;

use crate::partner::{
    Message, MessagePart, Opening, Partner, PartnerEvent, PartnerEvents, Problem, TurnId,
};

/// How long the list of models may take after the sign-in. Ollama and others
/// fetch it by themselves, and `authenticate` does not wait for that.
const LIST_WAIT: Duration = Duration::from_secs(5);

const EFFORT: &str = "low";

const WITHOUT_EYES: &str = "You cannot see the figures; say so if one is needed.";

/// A talk with a model of the app. Dropping it stops the running request.
pub struct AppModel {
    session: Rc<RefCell<Session>>,
    _opening: Task<()>,
}

struct Session {
    events: mpsc::UnboundedSender<PartnerEvent>,
    /// `None` until the model is found, and for good if there is none.
    model: Option<FoundModel>,
    /// One for the whole talk, so that a provider finds what it has cached.
    thread_id: String,
    talk: Vec<LanguageModelRequestMessage>,
    running: Option<Running>,
    waiting: Option<(TurnId, Message)>,
    request: Option<Task<()>>,
    cx: AsyncApp,
}

struct Running {
    turn: TurnId,
    said: String,
}

#[derive(Clone)]
struct FoundModel {
    provider: Arc<dyn LanguageModelProvider>,
    model: LanguageModel,
}

pub(crate) fn open(
    provider: &str,
    model: &str,
    opening: Opening,
    cx: &mut App,
) -> (Box<dyn Partner>, PartnerEvents) {
    let (app_model, events) = AppModel::open(provider, model, opening, cx);
    (Box::new(app_model), events)
}

impl AppModel {
    /// Sends nothing to the model yet: a request would cost money, and the note
    /// goes with every question anyway.
    fn open(provider: &str, model: &str, opening: Opening, cx: &mut App) -> (Self, PartnerEvents) {
        let (events, received_events) = mpsc::unbounded();
        let session = Rc::new(RefCell::new(Session {
            events,
            model: None,
            thread_id: uuid::Uuid::new_v4().to_string(),
            talk: Vec::new(),
            running: None,
            waiting: None,
            request: None,
            cx: cx.to_async(),
        }));
        let selected = SelectedModel {
            provider: provider.to_string().into(),
            model: model.to_string().into(),
        };
        let find = cx.spawn({
            let session = Rc::downgrade(&session);
            async move |cx| {
                let found = find(&selected, cx).await;
                let Some(session) = session.upgrade() else {
                    return;
                };
                match found {
                    Ok(model) => {
                        session.borrow_mut().begin(model, opening);
                        Session::send_waiting(&session);
                    }
                    Err(problem) => session.borrow().send(PartnerEvent::Failed {
                        turn: None,
                        problem,
                    }),
                }
            }
        });
        let app_model = Self {
            session,
            _opening: find,
        };
        (app_model, received_events)
    }
}

impl Partner for AppModel {
    fn ask(&mut self, turn: TurnId, message: Message) {
        self.session.borrow_mut().waiting = Some((turn, message));
        Session::send_waiting(&self.session);
    }

    fn stop(&mut self) {
        let mut session = self.session.borrow_mut();
        session.waiting = None;
        if let Some(running) = session.running.take() {
            session.request = None;
            session.keep(running.said);
        }
    }
}

impl Session {
    fn begin(&mut self, model: FoundModel, opening: Opening) {
        let has_eyes = model.model.supports_images();
        let mut instructions = opening.instructions;
        if !has_eyes {
            instructions = format!("{}\n\n{WITHOUT_EYES}", instructions.trim_end());
        }
        let mut first = message(Role::User, contents(opening.message, has_eyes));
        first.cache = true;
        self.talk = vec![
            message(Role::System, vec![instructions.into()]),
            first,
            message(Role::Assistant, vec!["ok".into()]),
        ];
        self.model = Some(model);
        self.send(PartnerEvent::Ready);
    }

    fn send(&self, event: PartnerEvent) {
        self.events.unbounded_send(event).log_err();
    }

    fn send_waiting(session: &Rc<RefCell<Self>>) {
        let mut this = session.borrow_mut();
        if this.running.is_some() {
            return;
        }
        let Some(found) = this.model.clone() else {
            return;
        };
        let Some((turn, question)) = this.waiting.take() else {
            return;
        };
        let question = contents(question, found.model.supports_images());
        this.talk.push(message(Role::User, question));
        this.running = Some(Running {
            turn,
            said: String::new(),
        });
        let request = request(&this.talk, &this.thread_id, &found.model);
        let answer = this.cx.spawn({
            // Weak, so that dropping the partner stops the request at once.
            let session = Rc::downgrade(session);
            async move |cx| answer(session, turn, found, request, cx).await
        });
        this.request = Some(answer);
    }

    fn text(&mut self, turn: TurnId, text: String) {
        if text.is_empty() {
            return;
        }
        if let Some(running) = &mut self.running
            && running.turn == turn
        {
            running.said.push_str(&text);
            self.send(PartnerEvent::Text { turn, text });
        }
    }

    /// Ends the turn, if it has not ended before.
    fn finish(session: &Rc<RefCell<Self>>, turn: TurnId, problem: Option<Problem>) {
        let mut this = session.borrow_mut();
        let Some(running) = this.running.take_if(|running| running.turn == turn) else {
            return;
        };
        if problem.is_some() && running.said.is_empty() {
            // It is as if it was never asked, since the next one tells all that is
            // new in the note again. Only offline is it asked again by itself,
            // and if the student went on speaking, that one says it replaces the
            // last. That must not be read as the one before, which was answered.
            let follows_an_answer = this
                .talk
                .iter()
                .nth_back(1)
                .is_some_and(|before| before.role == Role::Assistant);
            if problem != Some(Problem::Offline) || !follows_an_answer {
                this.talk.pop();
            }
        } else {
            this.keep(running.said);
        }
        this.send(match problem {
            Some(problem) => PartnerEvent::Failed {
                turn: Some(turn),
                problem,
            },
            None => PartnerEvent::Done { turn },
        });
        drop(this);
        Self::send_waiting(session);
    }

    fn keep(&mut self, said: String) {
        if !said.trim().is_empty() {
            self.talk.push(message(Role::Assistant, vec![said.into()]));
        }
    }
}

/// The model, once its provider is signed in and lists it.
async fn find(selected: &SelectedModel, cx: &mut AsyncApp) -> Result<FoundModel, Problem> {
    let unknown = || {
        let sentence = format!(
            "{}/{} is not set up in Suzuri.",
            selected.provider, selected.model.0
        );
        Problem::Unavailable(sentence)
    };
    let registry = cx.update(|cx| LanguageModelRegistry::global(cx));
    let provider = registry
        .read_with(cx, |registry, _| registry.provider(&selected.provider))
        .filter(|_| !selected.model.0.is_empty())
        .ok_or_else(unknown)?;

    let signed_out =
        || Problem::Unavailable(provider.missing_credentials_error_message().to_string());

    let (changed, mut changes) = mpsc::unbounded();
    let _subscription = cx.subscribe(&registry, {
        let provider = selected.provider.clone();
        move |_, event, _| {
            if matches!(event, Event::ProviderStateChanged(id) if *id == provider) {
                changed.unbounded_send(()).log_err();
            }
        }
    });

    // Nobody has signed in yet if the agent was never opened.
    if !cx.update(|cx| provider.is_authenticated(cx)) {
        match cx.update(|cx| provider.authenticate(cx)).await {
            Ok(()) => {}
            // This is what a program on the same computer says that does not run.
            Err(AuthenticateError::ConnectionRefused) => return Err(Problem::Offline),
            Err(error) => {
                log::error!("no sign-in to {}: {error:#}", selected.provider);
                return Err(signed_out());
            }
        }
    }

    let mut deadline = cx.background_executor().timer(LIST_WAIT).fuse();
    loop {
        let model = registry.update(cx, |registry, cx| registry.select_model(selected, cx));
        let is_listed = model.is_some();
        if let Some(model) = model
            && cx.update(|cx| provider.is_authenticated(cx))
        {
            return Ok(FoundModel { provider, model });
        }
        select_biased! {
            _ = changes.next() => {}
            // The sign-in may end well without a key. That looks the same as a model
            // from the settings of Ollama whose own list has not come yet.
            _ = deadline => return Err(if is_listed { signed_out() } else { unknown() }),
        }
    }
}

/// Not `stream_completion_text`: that one drops an error that comes first.
async fn answer(
    session: Weak<RefCell<Session>>,
    turn: TurnId,
    found: FoundModel,
    request: LanguageModelRequest,
    cx: &mut AsyncApp,
) {
    let FoundModel { provider, model } = found;
    let fail = |error: LanguageModelCompletionError| {
        log::error!("no answer from {}: {error}", model.provider_name);
        if let Some(session) = session.upgrade() {
            let problem = problem_of(error, provider.as_ref(), SystemTime::now());
            Session::finish(&session, turn, Some(problem));
        }
    };
    let mut events = match provider.stream_completion(&model, request, cx).await {
        Ok(events) => events,
        Err(error) => return fail(error),
    };
    while let Some(event) = events.next().await {
        let event = match event {
            Ok(event) => event,
            Err(error) => return fail(error),
        };
        let Some(session) = session.upgrade() else {
            return;
        };
        match event {
            LanguageModelCompletionEvent::Text(text) => session.borrow_mut().text(turn, text),
            // The rest is still read, or the connection could not be used again.
            LanguageModelCompletionEvent::Stop(_) => Session::finish(&session, turn, None),
            _ => {}
        }
    }
    if let Some(session) = session.upgrade() {
        Session::finish(&session, turn, None);
    }
}

fn message(role: Role, content: Vec<MessageContent>) -> LanguageModelRequestMessage {
    LanguageModelRequestMessage {
        role,
        content,
        cache: false,
        reasoning_details: None,
    }
}

fn contents(message: Message, has_eyes: bool) -> Vec<MessageContent> {
    let mut contents = Vec::new();
    for part in message.parts {
        match part {
            MessagePart::Text(text) => add(&mut contents, text.into()),
            MessagePart::Picture(picture) if has_eyes => {
                let image = LanguageModelImage {
                    source: BASE64_STANDARD.encode(&picture.png).into(),
                };
                add(&mut contents, MessageContent::Image(image));
            }
            MessagePart::Picture(_) => {}
        }
    }
    contents
}

/// Several providers write all texts of a message one after the other, with
/// nothing between them.
fn add(contents: &mut Vec<MessageContent>, content: MessageContent) {
    if let Some(MessageContent::Text(text)) = contents.last_mut()
        && !text.ends_with('\n')
    {
        text.push('\n');
    }
    contents.push(content);
}

fn request(
    talk: &[LanguageModelRequestMessage],
    thread_id: &str,
    model: &LanguageModel,
) -> LanguageModelRequest {
    let mut messages: Vec<LanguageModelRequestMessage> = Vec::with_capacity(talk.len());
    for message in talk.iter().cloned() {
        match messages.last_mut() {
            // A question that was stopped before its answer. Many local models
            // refuse a talk in which the two do not take turns.
            Some(last) if last.role == message.role => {
                for content in message.content {
                    add(&mut last.content, content);
                }
            }
            _ => messages.push(message),
        }
    }
    if let Some(last) = messages.last_mut() {
        last.cache = true;
    }
    let knows_effort = model
        .supported_effort_levels()
        .iter()
        .any(|level| level.value.as_ref() == EFFORT);
    LanguageModelRequest {
        thread_id: Some(thread_id.to_string()),
        intent: Some(CompletionIntent::UserPrompt),
        messages,
        thinking_allowed: !model.supports_disabling_thinking_at_effort(Some(EFFORT)),
        thinking_effort: knows_effort.then(|| EFFORT.to_string()),
        ..LanguageModelRequest::default()
    }
}

/// What went wrong. Only here are the errors of the app's models known.
fn problem_of(
    error: LanguageModelCompletionError,
    provider: &dyn LanguageModelProvider,
    now: SystemTime,
) -> Problem {
    use LanguageModelCompletionError as Error;

    match error {
        Error::NoApiKey { .. } => {
            Problem::Unavailable(provider.missing_credentials_error_message().to_string())
        }
        Error::ProviderRejection {
            category,
            message,
            retry_after,
            ..
        } => match category {
            ProviderErrorCategory::PromptTooLarge { .. } => Problem::TooLong,
            ProviderErrorCategory::Authentication => {
                Problem::Unavailable(provider.authentication_error_message().to_string())
            }
            ProviderErrorCategory::Permission | ProviderErrorCategory::EndpointNotFound => {
                Problem::Unavailable(message)
            }
            ProviderErrorCategory::PaymentRequired => Problem::Limit { until: None },
            ProviderErrorCategory::RateLimit => Problem::Limit {
                until: retry_after.and_then(|wait| {
                    let until = now.checked_add(wait)?.duration_since(UNIX_EPOCH).ok()?;
                    i64::try_from(until.as_secs()).ok()
                }),
            },
            ProviderErrorCategory::Overloaded
            | ProviderErrorCategory::Timeout
            | ProviderErrorCategory::InternalServer => Problem::Busy,
            ProviderErrorCategory::InvalidEncryptedContent
            | ProviderErrorCategory::ContentPolicy
            | ProviderErrorCategory::InvalidRequest
            | ProviderErrorCategory::Conflict
            | ProviderErrorCategory::Other => Problem::Other(message),
        },
        Error::HttpSend { .. } | Error::ApiReadResponseError { .. } => Problem::Offline,
        Error::ModelUnavailable { .. } | Error::DataRetentionConsentRequired { .. } => {
            Problem::Unavailable(error.to_string())
        }
        // Ollama and others do not name the errors of the connection.
        Error::Other(error) if error.chain().any(|cause| cause.is::<std::io::Error>()) => {
            Problem::Offline
        }
        Error::SerializeRequest { .. }
        | Error::BuildRequestBody { .. }
        | Error::DeserializeResponse { .. }
        | Error::StreamEndedUnexpectedly { .. }
        | Error::Other(_) => Problem::Other(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use anyhow::anyhow;
    use futures::future::BoxFuture;
    use gpui::{AppContext as _, Entity, TestAppContext};
    use language_model::{
        LanguageModelClient, LanguageModelCompletionStream, LanguageModelEffortLevel,
        LanguageModelId, LanguageModelProviderId, LanguageModelProviderName,
        LanguageModelProviderState, ProviderSettingsView, StopReason, TokenUsage,
        fake_provider::FakeLanguageModelProvider,
    };
    use pretty_assertions::assert_eq;

    use crate::partner::{ModelChoice, Picture, open};

    const INSTRUCTIONS: &str = "Answer in one sentence.";

    fn opening() -> Opening {
        Opening {
            instructions: INSTRUCTIONS.into(),
            message: Message {
                parts: vec![
                    MessagePart::Text("1| # Beams".into()),
                    MessagePart::Text("The figure on line 3:".into()),
                    MessagePart::Picture(Arc::new(Picture {
                        png: vec![1, 2, 3],
                        width: 1,
                        height: 1,
                    })),
                    MessagePart::Text("Just say: ok".into()),
                ],
            },
            note_bytes: 10,
        }
    }

    fn message(text: &str) -> Message {
        Message {
            parts: vec![MessagePart::Text(text.into())],
        }
    }

    fn text(turn: u64, text: &str) -> PartnerEvent {
        PartnerEvent::Text {
            turn: TurnId(turn),
            text: text.into(),
        }
    }

    fn done(turn: u64) -> PartnerEvent {
        PartnerEvent::Done { turn: TurnId(turn) }
    }

    fn failed(turn: Option<u64>, problem: Problem) -> PartnerEvent {
        PartnerEvent::Failed {
            turn: turn.map(TurnId),
            problem,
        }
    }

    fn unavailable(sentence: &str) -> PartnerEvent {
        failed(None, Problem::Unavailable(sentence.into()))
    }

    /// A talk with a model that the test answers for.
    struct Stage<'a> {
        provider: Arc<FakeLanguageModelProvider>,
        model: LanguageModel,
        partner: Box<dyn Partner>,
        events: PartnerEvents,
        cx: &'a mut TestAppContext,
    }

    impl<'a> Stage<'a> {
        fn new(cx: &'a mut TestAppContext) -> Self {
            Self::with(|_| {}, cx)
        }

        fn with(change: impl FnOnce(&mut LanguageModel), cx: &'a mut TestAppContext) -> Self {
            let provider = cx.update(LanguageModelRegistry::test);
            let model = provider.update_model("fake", change);
            let (partner, events) = open_model("fake/fake", cx);
            let mut stage = Self {
                provider,
                model,
                partner,
                events,
                cx,
            };
            assert_eq!(stage.events(), [PartnerEvent::Ready]);
            stage
        }

        fn events(&mut self) -> Vec<PartnerEvent> {
            events(&mut self.events, self.cx)
        }

        fn ask(&mut self, turn: u64, question: &str) {
            self.partner.ask(TurnId(turn), message(question));
            self.cx.run_until_parked();
        }

        fn stop(&mut self) {
            self.partner.stop();
            self.cx.run_until_parked();
        }

        /// The last request, which must be the only one that still runs.
        fn request(&self) -> LanguageModelRequest {
            let mut requests = self
                .provider
                .pending_completions_for(&self.model)
                .into_iter()
                .filter(|request| !self.provider.is_stream_closed(&self.model, request));
            let request = requests.next().expect("a request was sent");
            assert_eq!(requests.count(), 0);
            request
        }

        fn answer(&mut self, text: &str) {
            self.provider.send_last_text(&self.model, text);
            self.provider.end_last(&self.model);
            self.cx.run_until_parked();
        }
    }

    fn open_model(setting: &str, cx: &mut TestAppContext) -> (Box<dyn Partner>, PartnerEvents) {
        cx.update(|cx| open(&ModelChoice::parse(setting), opening(), cx))
    }

    fn events(events: &mut PartnerEvents, cx: &mut TestAppContext) -> Vec<PartnerEvent> {
        cx.run_until_parked();
        std::iter::from_fn(|| events.try_recv().ok()).collect()
    }

    /// Who says what, a picture as `<picture>`, and a star where the cache is wanted.
    fn told(request: &LanguageModelRequest) -> Vec<(String, String)> {
        request
            .messages
            .iter()
            .map(|message| {
                let star = if message.cache { "*" } else { "" };
                let said = message
                    .content
                    .iter()
                    .map(|content| match content {
                        MessageContent::Text(text) => text.as_str(),
                        MessageContent::Image(image) => {
                            assert_eq!(image.source.as_ref(), "AQID");
                            "<picture>"
                        }
                        _ => panic!("only texts and pictures are sent"),
                    })
                    .collect();
                (format!("{}{star}", message.role), said)
            })
            .collect()
    }

    fn lines<const N: usize>(lines: [(&str, &str); N]) -> Vec<(String, String)> {
        lines
            .into_iter()
            .map(|(role, text)| (role.to_string(), text.to_string()))
            .collect()
    }

    const SYSTEM: (&str, &str) = (
        "system",
        "Answer in one sentence.\n\nYou cannot see the figures; say so if one is needed.",
    );
    const OPENING: (&str, &str) = ("user*", "1| # Beams\nThe figure on line 3:\nJust say: ok");
    const OK: (&str, &str) = ("assistant", "ok");

    #[gpui::test]
    fn ready_comes_without_a_request(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        assert_eq!(stage.provider.completion_count(), 0);
    }

    #[gpui::test]
    fn a_request_holds_the_talk(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.ask(1, "Why?");
        let first = stage.request();
        assert_eq!(
            told(&first),
            lines([SYSTEM, OPENING, OK, ("user*", "Why?")])
        );
        assert_eq!(first.intent, Some(CompletionIntent::UserPrompt));
        assert_eq!(first.temperature, None);
        assert!(first.tools.is_empty());
        assert!(!first.thinking_allowed);
        assert_eq!(first.thinking_effort, None);

        stage.answer("Both sides cancel.");
        stage.ask(2, "Again?");
        let second = stage.request();
        assert_eq!(
            told(&second),
            lines([
                SYSTEM,
                OPENING,
                OK,
                ("user", "Why?"),
                ("assistant", "Both sides cancel."),
                ("user*", "Again?"),
            ])
        );
        assert!(first.thread_id.is_some());
        assert_eq!(first.thread_id, second.thread_id);
    }

    #[gpui::test]
    fn it_thinks_as_little_as_the_model_can(cx: &mut TestAppContext) {
        let mut stage = Stage::with(
            |model| {
                model.supports_thinking = true;
                model.supports_disabling_thinking = false;
                model.supported_effort_levels = ["low", "high"]
                    .map(|level| LanguageModelEffortLevel {
                        name: level.into(),
                        value: level.into(),
                        is_default: level == "high",
                        supports_disabling_thinking: None,
                    })
                    .into();
            },
            cx,
        );
        stage.ask(1, "Why?");
        let request = stage.request();
        assert!(request.thinking_allowed);
        assert_eq!(request.thinking_effort.as_deref(), Some("low"));
    }

    #[gpui::test]
    fn text_and_done_arrive_with_the_turn(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.ask(1, "Why?");
        let Stage {
            provider, model, ..
        } = &stage;
        let thought = LanguageModelCompletionEvent::Thinking {
            text: "Which line is meant?".into(),
            signature: None,
        };
        provider.send_last_event(model, thought);
        provider.send_last_text(model, "");
        provider.send_last_text(model, "Both");
        provider.send_last_text(model, " sides.");
        assert_eq!(stage.events(), [text(1, "Both"), text(1, " sides.")]);

        // What comes after the end neither ends it again nor counts as an answer.
        let Stage {
            provider, model, ..
        } = &stage;
        provider.send_last_event(
            model,
            LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
        );
        assert_eq!(stage.events(), [done(1)]);
        let Stage {
            provider, model, ..
        } = &stage;
        provider.send_last_event(
            model,
            LanguageModelCompletionEvent::UsageUpdate(TokenUsage::default()),
        );
        provider.send_last_error(model, anyhow!("too late"));
        provider.end_last(model);
        assert_eq!(stage.events(), []);

        stage.ask(2, "Again?");
        stage.answer("Yes.");
        assert_eq!(stage.events(), [text(2, "Yes."), done(2)]);
    }

    #[gpui::test]
    fn a_refusal_is_an_empty_answer(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.ask(1, "Why?");
        stage.provider.send_last_event(
            &stage.model,
            LanguageModelCompletionEvent::Stop(StopReason::Refusal(None)),
        );
        assert_eq!(stage.events(), [done(1)]);
    }

    #[gpui::test]
    fn stopping_keeps_what_was_said(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.ask(1, "Why?");
        let request = stage.request();
        stage.provider.send_last_text(&stage.model, "Both sides");
        assert_eq!(stage.events(), [text(1, "Both sides")]);

        stage.stop();
        assert!(stage.provider.is_stream_closed(&stage.model, &request));
        assert_eq!(stage.events(), []);

        stage.ask(2, "And here?");
        assert_eq!(
            told(&stage.request()),
            lines([
                SYSTEM,
                OPENING,
                OK,
                ("user", "Why?"),
                ("assistant", "Both sides"),
                ("user*", "And here?"),
            ])
        );
        stage.answer("Yes.");
        assert_eq!(stage.events(), [text(2, "Yes."), done(2)]);
    }

    /// The ordinary case: the student goes on after a pause.
    #[gpui::test]
    fn an_unanswered_question_goes_with_the_next(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        for (turn, question) in [(1, "Why"), (2, "Why is"), (3, "Why is this zero?")] {
            stage.ask(turn, question);
            if turn < 3 {
                stage.stop();
            }
        }
        assert_eq!(
            told(&stage.request()),
            lines([
                SYSTEM,
                OPENING,
                OK,
                ("user*", "Why\nWhy is\nWhy is this zero?"),
            ])
        );
    }

    #[gpui::test]
    fn a_question_waits_for_the_running_one(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.ask(1, "Why?");
        stage.ask(2, "Which?");
        stage.ask(3, "How?");
        assert_eq!(
            told(&stage.request()).last(),
            Some(&("user*".into(), "Why?".into()))
        );

        stage.answer("Both sides cancel.");
        assert_eq!(stage.events(), [text(1, "Both sides cancel."), done(1)]);
        assert_eq!(
            told(&stage.request()).last(),
            Some(&("user*".into(), "How?".into()))
        );

        stage.ask(4, "Where?");
        stage.stop();
        assert_eq!(stage.provider.pending_completions().len(), 1);
        assert_eq!(stage.events(), []);
    }

    #[gpui::test]
    fn what_comes_late_is_not_part_of_the_next_answer(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.ask(1, "Why?");
        stage.ask(2, "Which?");
        let end = LanguageModelCompletionEvent::Stop(StopReason::EndTurn);
        stage.provider.send_last_event(&stage.model, end.clone());
        stage.provider.send_last_text(&stage.model, "Late.");
        stage.provider.send_last_event(&stage.model, end);
        assert_eq!(stage.events(), [done(1)]);

        stage.answer("This one.");
        assert_eq!(stage.events(), [text(2, "This one."), done(2)]);
    }

    #[gpui::test]
    fn a_question_waits_for_the_model(cx: &mut TestAppContext) {
        let provider = cx.update(LanguageModelRegistry::test);
        let (mut partner, mut received) = open_model("fake/fake", cx);
        partner.ask(TurnId(1), message("Why?"));
        assert_eq!(provider.completion_count(), 0);
        assert_eq!(events(&mut received, cx), [PartnerEvent::Ready]);
        assert_eq!(provider.completion_count(), 1);

        let (mut partner, mut received) = open_model("fake/fake", cx);
        partner.ask(TurnId(1), message("Why?"));
        partner.stop();
        assert_eq!(events(&mut received, cx), [PartnerEvent::Ready]);
        assert_eq!(provider.completion_count(), 1);
    }

    #[gpui::test]
    fn no_pictures_for_a_model_without_eyes(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.ask(1, "Why?");
        assert_eq!(told(&stage.request())[..2], lines([SYSTEM, OPENING]));
        drop(stage);

        let mut stage = Stage::with(|model| model.supports_images = true, cx);
        stage.ask(1, "Why?");
        assert_eq!(
            told(&stage.request())[..2],
            lines([
                ("system", INSTRUCTIONS),
                (
                    "user*",
                    "1| # Beams\nThe figure on line 3:\n<picture>Just say: ok"
                ),
            ])
        );
    }

    #[gpui::test]
    fn an_error_as_the_very_first_event_is_reported(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.ask(1, "Why?");
        stage
            .provider
            .send_last_error(&stage.model, rejection(ProviderErrorCategory::Overloaded));
        assert_eq!(stage.events(), [failed(Some(1), Problem::Busy)]);

        stage.provider.forbid_requests();
        stage.ask(2, "Why?");
        assert_eq!(
            stage.events(),
            [failed(
                Some(2),
                Problem::Other("requests are forbidden".into())
            )]
        );
    }

    #[gpui::test]
    fn a_failed_question_is_forgotten_and_a_broken_answer_is_not(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        for turn in [1, 2] {
            stage.ask(turn, "Why?");
            let error = rejection(ProviderErrorCategory::Overloaded);
            stage.provider.send_last_error(&stage.model, error);
            stage.provider.end_last(&stage.model);
            assert_eq!(stage.events(), [failed(Some(turn), Problem::Busy)]);
        }
        stage.ask(3, "Why?");
        assert_eq!(
            told(&stage.request()),
            lines([SYSTEM, OPENING, OK, ("user*", "Why?")])
        );

        stage.provider.send_last_text(&stage.model, "Both sides");
        let error = rejection(ProviderErrorCategory::Overloaded);
        stage.provider.send_last_error(&stage.model, error);
        assert_eq!(
            stage.events(),
            [text(3, "Both sides"), failed(Some(3), Problem::Busy)]
        );
        stage.ask(4, "And?");
        assert_eq!(
            told(&stage.request())[3..],
            lines([
                ("user", "Why?"),
                ("assistant", "Both sides"),
                ("user*", "And?"),
            ])
        );
    }

    /// The next one may say that it replaces the last question. Without the lost
    /// one that would be the question before, which was answered.
    #[gpui::test]
    fn a_question_lost_offline_is_kept_once(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.ask(1, "Why?");
        stage.answer("Both sides cancel.");
        assert_eq!(stage.events(), [text(1, "Both sides cancel."), done(1)]);
        for turn in [2, 3, 4] {
            stage.ask(turn, "And here?");
            let error = LanguageModelCompletionError::HttpSend {
                provider: LanguageModelProviderName::new("Fake"),
                host: "example.com".into(),
                error: anyhow!("no route"),
            };
            stage.provider.send_last_error(&stage.model, error);
            stage.provider.end_last(&stage.model);
            assert_eq!(stage.events(), [failed(Some(turn), Problem::Offline)]);
        }
        stage.ask(5, "And here, on the left?");
        assert_eq!(
            told(&stage.request())[3..],
            lines([
                ("user", "Why?"),
                ("assistant", "Both sides cancel."),
                ("user*", "And here?\nAnd here, on the left?"),
            ])
        );
    }

    #[gpui::test]
    fn dropping_it_stops_the_request(cx: &mut TestAppContext) {
        let mut stage = Stage::new(cx);
        stage.ask(1, "Why?");
        let request = stage.request();
        let Stage {
            provider,
            model,
            partner,
            mut events,
            cx,
        } = stage;
        drop(partner);
        cx.run_until_parked();
        assert!(provider.is_stream_closed(&model, &request));
        assert!(matches!(events.try_recv(), Err(mpsc::TryRecvError::Closed)));
    }

    fn rejection(category: ProviderErrorCategory) -> LanguageModelCompletionError {
        rejection_with(category, None)
    }

    fn rejection_with(
        category: ProviderErrorCategory,
        retry_after: Option<Duration>,
    ) -> LanguageModelCompletionError {
        LanguageModelCompletionError::ProviderRejection {
            provider: LanguageModelProviderName::new("Fake"),
            status: None,
            code: None,
            message: "Not now.".into(),
            retry_after,
            category,
        }
    }

    #[test]
    fn errors_are_named() {
        use LanguageModelCompletionError as Error;
        use ProviderErrorCategory as Category;

        let name = LanguageModelProviderName::new("Fake");
        let provider = FakeLanguageModelProvider::default();
        let refused = || std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
        let other = || Problem::Other("Not now.".into());
        let unavailable = || Problem::Unavailable("Not now.".into());
        for (error, problem) in [
            (
                Error::NoApiKey {
                    provider: name.clone(),
                },
                Problem::Unavailable(provider.missing_credentials_error_message().to_string()),
            ),
            (
                rejection(Category::Authentication),
                Problem::Unavailable(provider.authentication_error_message().to_string()),
            ),
            (rejection(Category::Permission), unavailable()),
            (rejection(Category::EndpointNotFound), unavailable()),
            (
                Error::ModelUnavailable {
                    provider: name.clone(),
                    model: LanguageModelId::from("small".to_string()),
                },
                Problem::Unavailable("Fake no longer offers the model small".into()),
            ),
            (
                Error::HttpSend {
                    provider: name.clone(),
                    host: "example.com".into(),
                    error: anyhow!("no route"),
                },
                Problem::Offline,
            ),
            (
                Error::ApiReadResponseError {
                    provider: name,
                    error: refused(),
                },
                Problem::Offline,
            ),
            (
                Error::Other(anyhow::Error::from(refused()).context("no connection to Ollama")),
                Problem::Offline,
            ),
            (Error::Other(anyhow!("Not now.")), other()),
            (
                rejection(Category::RateLimit),
                Problem::Limit { until: None },
            ),
            (
                rejection_with(Category::RateLimit, Some(Duration::from_secs(60))),
                Problem::Limit { until: Some(1060) },
            ),
            (
                rejection(Category::PaymentRequired),
                Problem::Limit { until: None },
            ),
            (rejection(Category::Overloaded), Problem::Busy),
            (rejection(Category::Timeout), Problem::Busy),
            (rejection(Category::InternalServer), Problem::Busy),
            (
                rejection(Category::PromptTooLarge { tokens: Some(9) }),
                Problem::TooLong,
            ),
            (rejection(Category::InvalidRequest), other()),
            (rejection(Category::Other), other()),
        ] {
            let what = format!("{error:?}");
            let now = UNIX_EPOCH + Duration::from_secs(1000);
            assert_eq!(problem_of(error, &provider, now), problem, "{what}");
        }
    }

    #[gpui::test]
    fn an_unknown_model(cx: &mut TestAppContext) {
        let provider = cx.update(LanguageModelRegistry::test);
        for (setting, waits) in [
            ("nobody/small", false),
            ("fake/", false),
            ("fake/small", true),
        ] {
            let (mut partner, mut received) = open_model(setting, cx);
            partner.ask(TurnId(1), message("Why?"));
            if waits {
                assert_eq!(events(&mut received, cx), []);
                cx.executor().advance_clock(LIST_WAIT);
            }
            assert_eq!(
                events(&mut received, cx),
                [unavailable(&format!("{setting} is not set up in Suzuri."))]
            );
            partner.ask(TurnId(2), message("Why?"));
            partner.stop();
            assert_eq!(events(&mut received, cx), []);
        }
        assert_eq!(provider.completion_count(), 0);
    }

    /// A provider that nobody has signed in to yet.
    struct SignedOut {
        fake: FakeLanguageModelProvider,
        account: Entity<Account>,
        sign_in: fn(&mut Account) -> Result<(), AuthenticateError>,
    }

    #[derive(Default)]
    struct Account {
        is_signed_in: bool,
        lists_models: bool,
    }

    impl LanguageModelProviderState for SignedOut {
        type ObservableEntity = Account;

        fn observable_entity(&self) -> Option<Entity<Account>> {
            Some(self.account.clone())
        }
    }

    impl LanguageModelClient for SignedOut {
        fn stream_completion(
            &self,
            model: &LanguageModel,
            request: LanguageModelRequest,
            cx: &AsyncApp,
        ) -> BoxFuture<'static, Result<LanguageModelCompletionStream, LanguageModelCompletionError>>
        {
            self.fake.stream_completion(model, request, cx)
        }
    }

    impl LanguageModelProvider for SignedOut {
        fn id(&self) -> LanguageModelProviderId {
            LanguageModelProviderId::new("late")
        }

        fn name(&self) -> LanguageModelProviderName {
            LanguageModelProviderName::new("Late")
        }

        fn default_model(&self, _: &App) -> Option<LanguageModel> {
            None
        }

        fn default_fast_model(&self, _: &App) -> Option<LanguageModel> {
            None
        }

        fn provided_models(&self, cx: &App) -> Vec<LanguageModel> {
            if self.account.read(cx).lists_models {
                self.fake.provided_models(cx)
            } else {
                Vec::new()
            }
        }

        fn is_authenticated(&self, cx: &App) -> bool {
            self.account.read(cx).is_signed_in
        }

        fn authenticate(&self, cx: &mut App) -> Task<Result<(), AuthenticateError>> {
            Task::ready(self.account.update(cx, |account, cx| {
                cx.notify();
                (self.sign_in)(account)
            }))
        }

        fn settings_view(&self, _: &mut App) -> Option<ProviderSettingsView> {
            None
        }
    }

    fn open_signed_out(
        sign_in: fn(&mut Account) -> Result<(), AuthenticateError>,
        cx: &mut TestAppContext,
    ) -> (Entity<Account>, Box<dyn Partner>, PartnerEvents) {
        let account = cx.new(|_| Account::default());
        cx.update(|cx| {
            LanguageModelRegistry::test(cx);
            let provider = Arc::new(SignedOut {
                fake: FakeLanguageModelProvider::default(),
                account: account.clone(),
                sign_in,
            });
            LanguageModelRegistry::global(cx)
                .update(cx, |registry, cx| registry.register_provider(provider, cx));
        });
        let (partner, events) = open_model("late/fake", cx);
        (account, partner, events)
    }

    #[gpui::test]
    fn it_signs_in_first(cx: &mut TestAppContext) {
        let (_account, _partner, mut received) = open_signed_out(
            |account| {
                account.is_signed_in = true;
                account.lists_models = true;
                Ok(())
            },
            cx,
        );
        assert_eq!(events(&mut received, cx), [PartnerEvent::Ready]);
    }

    /// As with Ollama, which counts as signed in when its models are known. Those
    /// that stand in the settings are listed before.
    #[gpui::test]
    fn it_waits_for_the_list_of_models(cx: &mut TestAppContext) {
        let sign_ins: [fn(&mut Account) -> Result<(), AuthenticateError>; 2] = [
            |_| Ok(()),
            |account| {
                account.lists_models = true;
                Ok(())
            },
        ];
        for sign_in in sign_ins {
            let (account, _partner, mut received) = open_signed_out(sign_in, cx);
            assert_eq!(events(&mut received, cx), []);

            cx.executor().advance_clock(LIST_WAIT / 2);
            account.update(cx, |account, cx| {
                account.is_signed_in = true;
                account.lists_models = true;
                cx.notify();
            });
            assert_eq!(events(&mut received, cx), [PartnerEvent::Ready]);
        }
    }

    #[gpui::test]
    fn a_failed_sign_in_is_told(cx: &mut TestAppContext) {
        let no_key = unavailable(
            "No API key is configured for Late. \
             Add your key in Settings > AI > LLM Providers to continue.",
        );
        let cases: [(fn(&mut Account) -> Result<(), AuthenticateError>, _, _); 3] = [
            (
                |_| Err(AuthenticateError::CredentialsNotFound),
                false,
                no_key.clone(),
            ),
            (
                |account| {
                    account.lists_models = true;
                    Ok(())
                },
                true,
                no_key,
            ),
            (
                |_| Err(AuthenticateError::ConnectionRefused),
                false,
                failed(None, Problem::Offline),
            ),
        ];
        for (sign_in, waits, expected) in cases {
            let (_account, _partner, mut received) = open_signed_out(sign_in, cx);
            if waits {
                assert_eq!(events(&mut received, cx), []);
                cx.executor().advance_clock(LIST_WAIT);
            }
            assert_eq!(events(&mut received, cx), [expected]);
        }
    }
}
