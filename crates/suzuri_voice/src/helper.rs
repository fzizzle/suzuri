//! The app's side of the speech program, which holds the models for listening
//! and speaking and is a program of its own.

pub mod files;

use std::{
    collections::VecDeque,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use futures::{
    AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _,
    StreamExt as _,
    channel::mpsc::{self, UnboundedReceiver, UnboundedSender},
    future::{self, Either},
    io::BufReader,
};
use gpui::{App, BackgroundExecutor, Task};
use parking_lot::Mutex;
use suzuri_voice_helper::protocol::{
    Component, Decoder, FRAME, FromHelper, Language, PROTOCOL, PieceId, RATE, Reply, Request,
    Start, ToHelper, UtteranceId, encode_to_helper,
};
use util::ResultExt as _;

use crate::{
    program::{Pipes, Program},
    sound::MicrophoneSink,
};

/// How long the speech program may take to load its models.
const START_WAIT: Duration = Duration::from_secs(30);
/// So many frames of sound wait for the speech program, which are 15 s while it
/// loads, because the student may speak already, and 2 s from then on.
const MOST_SOUND_WHILE_LOADING: usize = 15 * RATE as usize / FRAME;
const MOST_SOUND: usize = 64;
const READ_AT_ONCE: usize = 64 * 1024;
/// The variables of the student are not its business, and some of them could
/// make it load the wrong libraries.
const KEPT_VARIABLES: [&str; 4] = ["PATH", "HOME", "LANG", "TMPDIR"];

#[derive(Clone, Debug, PartialEq)]
pub enum HelperEvent {
    Ready,
    SpeechStarted,
    HearingFinished,
    /// Exactly one for every `SpeechStarted`, unless `stop_hearing` came
    /// between. The text is empty for a cough or an error.
    Heard {
        text: String,
        language: Language,
        /// The text holds the clip before it too.
        goes_on: bool,
    },
    Voice {
        piece: PieceId,
        rate: u32,
        samples: Vec<i16>,
    },
    /// All sound of this piece has come. Exactly one for every `say`, unless it
    /// was hushed.
    Spoken {
        piece: PieceId,
    },
    Failed {
        component: Component,
        message: String,
    },
    /// The speech program has ended or is of no use. Always the last event.
    /// Drop the `Helper` then, because the program may still run.
    Gone {
        before_ready: bool,
    },
}

pub type HelperEvents = UnboundedReceiver<HelperEvent>;

/// Where the speech program is, which is beside the app.
pub fn helper_program() -> Option<PathBuf> {
    let app = std::env::current_exe()
        .context("looking for the speech program")
        .log_err();
    // After an update the name of a running app is not right any more, but its
    // folder is.
    let folder = app.as_deref().and_then(Path::parent);
    program_in(std::env::var_os("SUZURI_VOICE_HELPER"), folder)
}

fn program_in(chosen: Option<OsString>, folder: Option<&Path>) -> Option<PathBuf> {
    let name = format!("suzuri-voice-helper{}", std::env::consts::EXE_SUFFIX);
    let program = match chosen.filter(|chosen| !chosen.is_empty()) {
        Some(chosen) => PathBuf::from(chosen),
        None => folder?.join(name),
    };
    program.is_file().then_some(program)
}

/// The running speech program. Dropping it ends the program.
pub struct Helper {
    state: Arc<Mutex<State>>,
    _program: Option<Program>,
    _tasks: Vec<Task<()>>,
}

impl Helper {
    pub fn start(program: &Path, start: Start, cx: &App) -> Result<(Self, HelperEvents)> {
        let mut command = Command::new(program);
        command.env_clear();
        for name in KEPT_VARIABLES {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        // Only the cause, because the error quotes the whole command.
        let (program, pipes) = Program::start(command, cx)
            .map_err(|error| anyhow!("starting the speech program: {}", error.root_cause()))?;
        let Pipes {
            stdin,
            stdout,
            stderr,
        } = pipes;
        let executor = cx.background_executor();
        let (mut helper, events) = Self::over(stdout, stdin, start, executor);
        helper._program = Some(program);
        let state = helper.state.clone();
        helper
            ._tasks
            .push(executor.spawn(log_errors_of_program(stderr, state)));
        Ok((helper, events))
    }

    /// Without a program of its own, for tests.
    pub fn over(
        reader: impl AsyncRead + Unpin + Send + 'static,
        writer: impl AsyncWrite + Unpin + Send + 'static,
        start: Start,
        executor: &BackgroundExecutor,
    ) -> (Self, HelperEvents) {
        // One place is enough: whoever writes looks at everything that waits.
        let (wake, woken) = mpsc::channel(0);
        let (events, received_events) = mpsc::unbounded();
        let state = Arc::new(Mutex::new(State {
            requests: VecDeque::from([Request::Start(start)]),
            sounds: VecDeque::new(),
            most_sounds: MOST_SOUND_WHILE_LOADING,
            sound_was_dropped: false,
            wake,
            is_ready: false,
            is_over: false,
            last_said: None,
            hushed_through: None,
            stops_on_their_way: 0,
            last_started: None,
        }));
        let write = executor.spawn(write(writer, woken, state.clone()));
        let read = executor.spawn({
            let state = state.clone();
            let executor = executor.clone();
            async move {
                if let Err(error) = read(reader, &events, &state, &executor).await {
                    log::error!("the speech program is given up: {error:#}");
                }
                let mut state = state.lock();
                state.close();
                let gone = HelperEvent::Gone {
                    before_ready: !state.is_ready,
                };
                send_event(&events, gone);
            }
        });
        let helper = Self {
            state,
            _program: None,
            _tasks: vec![write, read],
        };
        (helper, received_events)
    }

    /// Each piece needs a higher number than the one before it.
    pub fn say(&self, piece: PieceId, text: String, language: Language) {
        let mut state = self.state.lock();
        state.last_said = state.last_said.max(Some(piece));
        state.request(Request::Say {
            piece,
            text,
            language,
        });
    }

    /// Drops everything that was given to `say`. No voice of it comes any more.
    pub fn hush(&self) {
        let mut state = self.state.lock();
        if state.hushed_through == state.last_said {
            return;
        }
        state.hushed_through = state.last_said;
        state
            .requests
            .retain(|request| !matches!(request, Request::Say { .. }));
        if let Some(through) = state.last_said {
            state.request(Request::Hush { through });
        }
    }

    pub fn hear_in(&self, language: Language) {
        self.state.lock().request(Request::HearIn { language });
    }

    /// Follows the last samples already queued, before those of a new microphone.
    pub fn finish_hearing(&self) {
        let mut state = self.state.lock();
        state
            .sounds
            .push_back(ToHelper::Request(Request::FinishHearing));
        state.wake();
    }

    /// Forgets all that was said to the microphone so far.
    pub fn stop_hearing(&self) {
        let mut state = self.state.lock();
        state.sounds.clear();
        state.last_started = None;
        state.stops_on_their_way += 1;
        state.request(Request::StopHearing);
    }

    /// The last clip that started goes on from the one before it. When that is
    /// too late, or the clip cannot be joined, its `Heard` says so.
    pub fn goes_on(&self) {
        let mut state = self.state.lock();
        if let Some(utterance) = state.last_started {
            state.request(Request::GoesOn { utterance });
        }
    }

    pub fn microphone_sink(&self) -> MicrophoneSink {
        let state = self.state.clone();
        Box::new(move |samples, own_voice| state.lock().sound(samples, own_voice))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // A microphone may still hold its sink.
        self.state.lock().close();
    }
}

struct State {
    requests: VecDeque<Request>,
    /// Sent after the requests.
    sounds: VecDeque<ToHelper>,
    most_sounds: usize,
    sound_was_dropped: bool,
    wake: mpsc::Sender<()>,
    is_ready: bool,
    is_over: bool,
    last_said: Option<PieceId>,
    hushed_through: Option<PieceId>,
    /// `StopHearing` without its answer. What is heard until then is forgotten.
    stops_on_their_way: usize,
    last_started: Option<UtteranceId>,
}

impl State {
    fn request(&mut self, request: Request) {
        if !self.is_over {
            self.requests.push_back(request);
            self.wake();
        }
    }

    fn sound(&mut self, samples: &[i16], own_voice: bool) {
        if self.is_over {
            return;
        }
        // Not at once, or the end of what was said while it loaded would be lost.
        if self.is_ready && self.sounds.len() < MOST_SOUND {
            self.most_sounds = MOST_SOUND;
        }
        if self.sounds.len() < self.most_sounds {
            self.sounds.push_back(ToHelper::Sound {
                own_voice,
                samples: samples.to_vec(),
            });
            self.wake();
        } else if !self.sound_was_dropped {
            self.sound_was_dropped = true;
            log::warn!("the speech program is too slow, and does not hear everything");
        }
    }

    fn wake(&mut self) {
        // Full means that it is woken already. Disconnected means that the pipe
        // is closed, which is seen where the program's messages are read.
        self.wake.try_send(()).ok();
    }

    fn next(&mut self) -> Option<ToHelper> {
        match self.requests.pop_front() {
            Some(request) => Some(ToHelper::Request(request)),
            None => self.sounds.pop_front(),
        }
    }

    fn close(&mut self) {
        self.is_over = true;
        self.requests.clear();
        self.sounds.clear();
        self.wake.close_channel();
    }

    /// What the app should know of a message.
    fn event(&mut self, message: FromHelper) -> Result<Option<HelperEvent>> {
        let is_hushed = |piece| Some(piece) <= self.hushed_through;
        let is_forgotten = self.stops_on_their_way > 0;
        let event = match message {
            FromHelper::Voice { piece, .. } | FromHelper::Reply(Reply::Spoken { piece, .. })
                if is_hushed(piece) =>
            {
                return Ok(None);
            }
            FromHelper::Voice {
                piece,
                rate,
                samples,
            } => HelperEvent::Voice {
                piece,
                rate,
                samples,
            },
            FromHelper::Reply(reply) => match reply {
                Reply::Ready {
                    protocol,
                    engines,
                    load_ms,
                } => {
                    ensure!(
                        protocol == PROTOCOL,
                        "it speaks protocol {protocol} and the app {PROTOCOL}"
                    );
                    log::info!("the speech program ({engines}) was loaded in {load_ms} ms");
                    self.is_ready = true;
                    HelperEvent::Ready
                }
                Reply::HearingFinished => HelperEvent::HearingFinished,
                Reply::HearingStopped => {
                    self.stops_on_their_way = self.stops_on_their_way.saturating_sub(1);
                    return Ok(None);
                }
                Reply::SpeechStarted { .. } | Reply::Heard { .. } if is_forgotten => {
                    return Ok(None);
                }
                Reply::SpeechStarted { utterance } => {
                    self.last_started = Some(utterance);
                    HelperEvent::SpeechStarted
                }
                Reply::Heard {
                    text,
                    language,
                    goes_on,
                    ..
                } => HelperEvent::Heard {
                    text,
                    language,
                    goes_on,
                },
                Reply::Spoken { piece, .. } => HelperEvent::Spoken { piece },
                Reply::Failed { component, message } => HelperEvent::Failed { component, message },
            },
        };
        Ok(Some(event))
    }
}

fn send_event(events: &UnboundedSender<HelperEvent>, event: HelperEvent) {
    // Fails only when nobody wants the events any more.
    events.unbounded_send(event).ok();
}

/// Reads until the program ends, and gives an error when it is of no use.
async fn read(
    mut reader: impl AsyncRead + Unpin,
    events: &UnboundedSender<HelperEvent>,
    state: &Mutex<State>,
    executor: &BackgroundExecutor,
) -> Result<()> {
    let mut decoder = Decoder::new();
    let mut buffer = vec![0; READ_AT_ONCE];
    let mut loading = executor.timer(START_WAIT);
    loop {
        let read = reader.read(&mut buffer);
        let length = if state.lock().is_ready {
            read.await
        } else {
            match future::select(read, &mut loading).await {
                Either::Left((length, _)) => length,
                Either::Right(_) => bail!("it was not ready after {} s", START_WAIT.as_secs()),
            }
        }
        .context("reading its messages")?;
        if length == 0 {
            return Ok(());
        }
        decoder.push(buffer.get(..length).unwrap_or_default());
        while let Some(message) = decoder.next_from_helper()? {
            // Under the lock, so that nothing comes once `hush` has returned.
            let mut state = state.lock();
            if let Some(event) = state.event(message)? {
                send_event(events, event);
            }
        }
    }
}

async fn write(
    mut writer: impl AsyncWrite + Unpin,
    mut woken: mpsc::Receiver<()>,
    state: Arc<Mutex<State>>,
) {
    loop {
        let next = state.lock().next();
        let Some(message) = next else {
            match woken.next().await {
                Some(()) => continue,
                None => return,
            }
        };
        let Some(bytes) = encode_to_helper(&message).log_err() else {
            continue;
        };
        let written = async {
            writer.write_all(&bytes).await?;
            writer.flush().await
        };
        // That the program has ended is seen where its messages are read.
        if let Err(error) = written.await {
            log::debug!("the speech program reads no more: {error}");
            return;
        }
    }
}

/// Reads all there is, because the program ends when it finds this pipe closed.
async fn log_errors_of_program(stderr: impl AsyncRead + Unpin, state: Arc<Mutex<State>>) {
    let mut stderr = BufReader::new(stderr);
    let mut bytes = Vec::new();
    let mut last = None;
    loop {
        bytes.clear();
        match stderr.read_until(b'\n', &mut bytes).await {
            Ok(0) => break,
            Ok(_) => {
                // The speech libraries write here too, and not always in UTF-8.
                let line = String::from_utf8_lossy(&bytes).trim_end().to_string();
                log::debug!("speech program: {line}");
                last = Some(line);
            }
            Err(error) => {
                log::debug!("the errors of the speech program cannot be read: {error}");
                break;
            }
        }
    }
    if let Some(reason) = last
        && !state.lock().is_ready
    {
        log::error!("the speech program could not start: {reason}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        io::{PipeReader, PipeWriter, Read as _, Write as _},
        sync::mpsc as blocking,
        thread,
    };

    use gpui::TestAppContext;
    use smol::Async;
    use suzuri_voice_helper::{
        protocol::{EndpointConfig, encode_from_helper},
        server,
        stand_in::stand_in_engines,
    };

    use super::*;

    fn start() -> Start {
        Start {
            recogniser: PathBuf::new(),
            activity: PathBuf::new(),
            language_guess: None,
            voices: Vec::new(),
            language: Language::English,
            endpoint: EndpointConfig::default(),
            threads: 2,
        }
    }

    /// A helper whose program is `server`, on a thread and at the other end of
    /// two pipes.
    fn helper(
        server: impl FnOnce(PipeReader, PipeWriter) + Send + 'static,
        cx: &TestAppContext,
    ) -> (Helper, HelperEvents) {
        cx.executor().allow_parking();
        let (their_input, input) = std::io::pipe().unwrap();
        let (output, their_output) = std::io::pipe().unwrap();
        thread::spawn(move || server(their_input, their_output));
        Helper::over(
            Async::new(output).unwrap(),
            Async::new(input).unwrap(),
            start(),
            &cx.executor(),
        )
    }

    /// The other end, played by a test.
    struct Script {
        input: PipeReader,
        output: PipeWriter,
        decoder: Decoder,
    }

    impl Script {
        fn new(input: PipeReader, output: PipeWriter) -> Self {
            Self {
                input,
                output,
                decoder: Decoder::new(),
            }
        }

        fn ready(input: PipeReader, output: PipeWriter) -> Self {
            let mut script = Self::new(input, output);
            assert!(matches!(
                script.next(),
                Some(ToHelper::Request(Request::Start(_)))
            ));
            script.reply(ready(PROTOCOL));
            script
        }

        /// `None` once the app has closed its end.
        fn next(&mut self) -> Option<ToHelper> {
            let mut buffer = [0; 1_024];
            loop {
                if let Some(message) = self.decoder.next_to_helper().unwrap() {
                    return Some(message);
                }
                let length = self.input.read(&mut buffer).unwrap();
                if length == 0 {
                    return None;
                }
                self.decoder.push(&buffer[..length]);
            }
        }

        #[track_caller]
        fn expect(&mut self, request: Request) {
            assert_eq!(self.next(), Some(ToHelper::Request(request)));
        }

        fn send(&mut self, message: FromHelper) {
            let bytes = encode_from_helper(&message).unwrap();
            self.output.write_all(&bytes).unwrap();
        }

        fn reply(&mut self, reply: Reply) {
            self.send(FromHelper::Reply(reply));
        }

        fn speak(&mut self, piece: PieceId) {
            self.send(FromHelper::Voice {
                piece,
                rate: RATE,
                samples: vec![1; 10],
            });
            self.reply(Reply::Spoken {
                piece,
                first_sound_ms: 0,
            });
        }

        fn wait_for_the_end(mut self) {
            while self.next().is_some() {}
        }
    }

    fn ready(protocol: u32) -> Reply {
        Reply::Ready {
            protocol,
            engines: "script".into(),
            load_ms: 1,
        }
    }

    fn reply_heard(utterance: UtteranceId) -> Reply {
        Reply::Heard {
            utterance,
            text: "Why?".into(),
            language: Language::English,
            speech_ms: 500,
            recognise_ms: 1,
            goes_on: false,
        }
    }

    fn heard(text: &str, goes_on: bool) -> Option<HelperEvent> {
        Some(HelperEvent::Heard {
            text: text.into(),
            language: Language::English,
            goes_on,
        })
    }

    fn say(piece: PieceId) -> Request {
        Request::Say {
            piece,
            text: "text".into(),
            language: Language::English,
        }
    }

    fn speech(sink: &mut MicrophoneSink, frames: usize) {
        for _ in 0..frames {
            sink(&[8_000; FRAME], false);
        }
    }

    fn silence(sink: &mut MicrophoneSink) {
        for _ in 0..20 {
            sink(&[0; FRAME], false);
        }
    }

    async fn is_voice_of(events: &mut HelperEvents, wanted: PieceId) -> bool {
        matches!(events.next().await, Some(HelperEvent::Voice { piece, .. }) if piece == wanted)
    }

    #[gpui::test]
    async fn test_say_and_hear_through_the_real_server(cx: &mut TestAppContext) {
        let (helper, mut events) = helper(
            |input, output| server::run(input, output, stand_in_engines).unwrap(),
            cx,
        );
        assert_eq!(events.next().await, Some(HelperEvent::Ready));

        let mut sink = helper.microphone_sink();
        speech(&mut sink, 30);
        assert_eq!(events.next().await, Some(HelperEvent::SpeechStarted));
        silence(&mut sink);
        assert_eq!(events.next().await, heard("heard 1.2 seconds", false));

        speech(&mut sink, 30);
        assert_eq!(events.next().await, Some(HelperEvent::SpeechStarted));
        helper.goes_on();
        silence(&mut sink);
        assert_eq!(events.next().await, heard("heard 3.0 seconds", true));

        helper.say(1, "ten letters".into(), Language::French);
        assert!(is_voice_of(&mut events, 1).await);
        loop {
            match events.next().await {
                Some(HelperEvent::Voice { piece: 1, .. }) => {}
                other => {
                    assert_eq!(other, Some(HelperEvent::Spoken { piece: 1 }));
                    break;
                }
            }
        }
    }

    #[gpui::test]
    async fn test_no_voice_after_hush(cx: &mut TestAppContext) {
        let (helper, mut events) = helper(
            |input, output| {
                let mut script = Script::ready(input, output);
                script.expect(say(1));
                script.speak(1);
                script.expect(Request::Hush { through: 1 });
                script.speak(1);
                script.expect(say(2));
                script.speak(2);
                script.wait_for_the_end();
            },
            cx,
        );
        assert_eq!(events.next().await, Some(HelperEvent::Ready));
        // There is nothing to hush yet, so nothing is sent.
        helper.hush();
        helper.say(1, "text".into(), Language::English);
        assert!(is_voice_of(&mut events, 1).await);
        assert_eq!(events.next().await, Some(HelperEvent::Spoken { piece: 1 }));
        helper.hush();
        helper.hush();
        cx.run_until_parked();
        helper.say(2, "text".into(), Language::English);
        assert!(is_voice_of(&mut events, 2).await);
        assert_eq!(events.next().await, Some(HelperEvent::Spoken { piece: 2 }));
    }

    #[gpui::test]
    async fn test_gone_comes_once_and_last(cx: &mut TestAppContext) {
        let (helper, mut events) = helper(
            |input, output| {
                let mut script = Script::ready(input, output);
                let bytes = encode_from_helper(&FromHelper::Reply(reply_heard(1))).unwrap();
                script.output.write_all(&bytes[..bytes.len() / 2]).unwrap();
            },
            cx,
        );
        assert_eq!(events.next().await, Some(HelperEvent::Ready));
        assert_eq!(
            events.next().await,
            Some(HelperEvent::Gone {
                before_ready: false
            })
        );
        assert_eq!(events.next().await, None);

        speech(&mut helper.microphone_sink(), 10);
        helper.say(1, "text".into(), Language::English);
        let state = helper.state.lock();
        assert!(state.sounds.is_empty() && state.requests.is_empty());
    }

    #[gpui::test]
    async fn test_gone_before_ready(cx: &mut TestAppContext) {
        let (_helper, mut events) = helper(|_, _| {}, cx);
        let gone = HelperEvent::Gone { before_ready: true };
        assert_eq!(events.next().await, Some(gone));
        assert_eq!(events.next().await, None);
    }

    #[gpui::test]
    async fn test_a_start_that_hangs_ends(cx: &mut TestAppContext) {
        let (_helper, mut events) = helper(
            |input, output| Script::new(input, output).wait_for_the_end(),
            cx,
        );
        cx.executor().advance_clock(START_WAIT / 2);
        cx.run_until_parked();
        assert!(events.try_recv().is_err());
        cx.executor().advance_clock(START_WAIT / 2);
        let gone = HelperEvent::Gone { before_ready: true };
        assert_eq!(events.next().await, Some(gone));
        assert_eq!(events.next().await, None);
    }

    #[gpui::test]
    async fn test_silence_after_the_start_is_no_reason_to_end(cx: &mut TestAppContext) {
        let (helper, mut events) = helper(
            |input, output| {
                let mut script = Script::ready(input, output);
                script.expect(say(1));
                script.speak(1);
                script.wait_for_the_end();
            },
            cx,
        );
        assert_eq!(events.next().await, Some(HelperEvent::Ready));
        cx.executor().advance_clock(START_WAIT * 2);
        helper.say(1, "text".into(), Language::English);
        assert!(is_voice_of(&mut events, 1).await);
    }

    #[gpui::test]
    async fn test_a_helper_that_does_not_read_costs_no_memory(cx: &mut TestAppContext) {
        let (go_on, wait) = blocking::channel::<()>();
        let (read, was_read) = blocking::channel();
        let (helper, mut events) = helper(
            move |input, output| {
                let mut script = Script::ready(input, output);
                wait.recv().unwrap();
                while let Some(message) = script.next() {
                    if read.send(message).is_err() {
                        break;
                    }
                }
            },
            cx,
        );
        assert_eq!(events.next().await, Some(HelperEvent::Ready));
        let mut sink = helper.microphone_sink();
        for _ in 0..1_000 {
            sink(&[1; FRAME], false);
            cx.run_until_parked();
        }
        assert_eq!(helper.state.lock().sounds.len(), MOST_SOUND);

        helper.say(1, "text".into(), Language::English);
        helper.hear_in(Language::French);
        go_on.send(()).unwrap();
        cx.run_until_parked();
        let wanted = [
            say(1),
            Request::HearIn {
                language: Language::French,
            },
        ];
        let mut requests = Vec::new();
        let mut sounds_after = 0;
        while sounds_after < MOST_SOUND {
            cx.run_until_parked();
            // The writer needs this thread, so it must not wait here.
            match was_read.try_recv() {
                Ok(ToHelper::Request(request)) => requests.push(request),
                Ok(ToHelper::Sound { .. }) if requests.is_empty() => {}
                Ok(ToHelper::Sound { .. }) => {
                    assert_eq!(requests, wanted);
                    sounds_after += 1;
                }
                Err(_) => cx.executor().timer(Duration::from_millis(1)).await,
            }
        }
    }

    #[gpui::test]
    async fn test_a_different_protocol_is_refused(cx: &mut TestAppContext) {
        let (_helper, mut events) = helper(
            |input, output| {
                let mut script = Script::new(input, output);
                script.reply(ready(PROTOCOL + 1));
                script.wait_for_the_end();
            },
            cx,
        );
        let gone = HelperEvent::Gone { before_ready: true };
        assert_eq!(events.next().await, Some(gone));
        assert_eq!(events.next().await, None);
    }

    #[gpui::test]
    async fn test_words_said_while_it_loads_are_heard(cx: &mut TestAppContext) {
        let (go_on, wait) = blocking::channel::<()>();
        let (helper, mut events) = helper(
            move |input, output| {
                server::run(input, output, |start| {
                    wait.recv()?;
                    stand_in_engines(start)
                })
                .unwrap()
            },
            cx,
        );
        let mut sink = helper.microphone_sink();
        speech(&mut sink, 160);
        silence(&mut sink);
        cx.run_until_parked();
        assert!(events.try_recv().is_err());
        go_on.send(()).unwrap();
        assert_eq!(events.next().await, Some(HelperEvent::Ready));
        assert_eq!(events.next().await, Some(HelperEvent::SpeechStarted));
        assert_eq!(events.next().await, heard("heard 5.3 seconds", false));
    }

    #[gpui::test]
    async fn test_what_waited_while_it_loaded_is_not_cut(cx: &mut TestAppContext) {
        let (helper, _events) = helper(|_, _| {}, cx);
        let mut sink = helper.microphone_sink();
        speech(&mut sink, 1_000);
        let waiting = || helper.state.lock().sounds.len();
        assert_eq!(waiting(), MOST_SOUND_WHILE_LOADING);

        helper.state.lock().is_ready = true;
        for _ in 0..10 {
            helper.state.lock().next();
        }
        // The start is the first of the ten.
        speech(&mut sink, 9);
        assert_eq!(waiting(), MOST_SOUND_WHILE_LOADING);
        helper.state.lock().sounds.truncate(MOST_SOUND - 1);
        speech(&mut sink, 9);
        assert_eq!(waiting(), MOST_SOUND);
    }

    #[gpui::test]
    async fn test_nothing_of_a_forgotten_clip_arrives(cx: &mut TestAppContext) {
        let (helper, mut events) = helper(
            |input, output| {
                let mut script = Script::ready(input, output);
                script.reply(Reply::SpeechStarted { utterance: 1 });
                script.expect(Request::StopHearing);
                script.reply(reply_heard(1));
                script.reply(Reply::SpeechStarted { utterance: 2 });
                script.reply(reply_heard(2));
                script.reply(Reply::HearingStopped);
                script.expect(say(1));
                script.speak(1);
                script.reply(Reply::SpeechStarted { utterance: 3 });
                script.expect(Request::GoesOn { utterance: 3 });
                script.reply(reply_heard(3));
                script.wait_for_the_end();
            },
            cx,
        );
        // No clip has started, so nothing is sent.
        helper.goes_on();
        assert_eq!(events.next().await, Some(HelperEvent::Ready));
        assert_eq!(events.next().await, Some(HelperEvent::SpeechStarted));
        speech(&mut helper.microphone_sink(), 10);
        helper.stop_hearing();
        // Neither the sound nor the clip from before counts any more.
        helper.goes_on();
        helper.say(1, "text".into(), Language::English);
        assert!(is_voice_of(&mut events, 1).await);
        assert_eq!(events.next().await, Some(HelperEvent::Spoken { piece: 1 }));
        assert_eq!(events.next().await, Some(HelperEvent::SpeechStarted));
        helper.goes_on();
        assert_eq!(events.next().await, heard("Why?", false));
    }

    #[test]
    fn test_the_program_is_looked_for_beside_the_app() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("suzuri-voice-helper");
        assert_eq!(program_in(None, Some(folder.path())), None);
        std::fs::write(&program, "").unwrap();
        assert_eq!(program_in(None, Some(folder.path())), Some(program.clone()));
        assert_eq!(
            program_in(Some("".into()), Some(folder.path())),
            Some(program)
        );
        assert_eq!(program_in(None, None), None);

        let other = folder.path().join("other");
        assert_eq!(
            program_in(Some(other.clone().into()), Some(folder.path())),
            None
        );
        std::fs::write(&other, "").unwrap();
        assert_eq!(
            program_in(Some(other.clone().into()), Some(folder.path())),
            Some(other)
        );
    }

    fn program_of(folder: &Path, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;

        let program = folder.join("program");
        std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        program
    }

    #[gpui::test]
    async fn test_it_starts_a_program_without_the_student_s_variables(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let folder = tempfile::tempdir().unwrap();
        let program = program_of(folder.path(), "env > \"$0.variables\"");
        let (_helper, mut events) = cx
            .update(|cx| Helper::start(&program, start(), cx))
            .unwrap();
        let gone = HelperEvent::Gone { before_ready: true };
        assert_eq!(events.next().await, Some(gone));

        let variables = std::fs::read_to_string(folder.path().join("program.variables")).unwrap();
        assert!(variables.contains("PATH="));
        for line in variables.lines() {
            let name = line.split('=').next().unwrap();
            let of_the_shell = ["PWD", "OLDPWD", "SHLVL", "_"];
            assert!(
                KEPT_VARIABLES.contains(&name) || of_the_shell.contains(&name),
                "{name} was handed over"
            );
        }
    }

    #[gpui::test]
    async fn test_its_errors_are_read_to_the_end(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let folder = tempfile::tempdir().unwrap();
        // A line that is not UTF-8, and then more than a pipe holds.
        let script = r#"printf '\377\n' >&2
head -c 200000 /dev/zero >&2 && echo > "$0.wrote_all""#;
        let program = program_of(folder.path(), script);
        let (_helper, mut events) = cx
            .update(|cx| Helper::start(&program, start(), cx))
            .unwrap();
        let gone = HelperEvent::Gone { before_ready: true };
        assert_eq!(events.next().await, Some(gone));
        assert!(folder.path().join("program.wrote_all").exists());
    }

    #[gpui::test]
    fn test_a_program_that_cannot_start_is_an_error_without_the_command(cx: &mut TestAppContext) {
        let program = Path::new("/no/such/program");
        let error = cx
            .update(|cx| Helper::start(program, start(), cx))
            .err()
            .unwrap();
        assert!(!format!("{error:#}").contains("/no/such"));
    }
}
