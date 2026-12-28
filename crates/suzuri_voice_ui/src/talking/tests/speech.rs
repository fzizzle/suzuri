//! Talks that are spoken. The speech program is the real server with stand-in
//! engines on a thread, and the devices are fakes that a test calls itself.

use std::{
    any::Any,
    f32::consts::TAU,
    io::{self, Read, Write},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
        mpsc as blocking,
    },
    task::Poll,
    thread,
    time::Instant,
};

use futures::{
    AsyncWrite, TryStreamExt as _,
    channel::{mpsc, oneshot},
};
use gpui::BackgroundExecutor;
use http_client::{AsyncBody, FakeHttpClient, Response};
use pretty_assertions::assert_eq;
use suzuri_voice::{
    helper::{
        Helper, HelperEvents,
        files::{FilesState, Purpose, SpeechFile, SpeechFiles},
    },
    sound::{
        SoundProblem,
        devices::{Devices, Format, Hear, Lost, Speak},
    },
};
use suzuri_voice_helper::{
    endpoint::Guess,
    protocol::{FromHelper, Reply, Start, encode_from_helper},
    server::{self, Engines, LanguageGuesser, Recogniser, Voice as SpeakingVoice},
    stand_in::stand_in_engines,
};
use tempfile::TempDir;

use super::*;
use crate::{
    question_field::FIELD,
    timings::{THINKING_PASS, THINKING_PASSES},
    words::NOTICE,
};

const CHANNELS: usize = 2;
/// 20 ms.
const STEP: usize = 960;
/// A voice that is given this breaks off without a sound.
const NOT_SPOKEN: &str = "This breaks the voice.";

/// What there is for speaking and listening, and what became of it.
pub(super) struct SpeechStandIn {
    pub(super) has_program: bool,
    /// What the next speech programs do.
    pub(super) program: ProgramKind,
    pub(super) programs: Vec<ProgramStandIn>,
    pub(super) devices: FakeDevices,
    understanding: Arc<Mutex<Understanding>>,
    folder: TempDir,
}

/// What passes through the recogniser of every speech program.
#[derive(Default)]
struct Understanding {
    /// In place of how long the sound was.
    text: Option<&'static str>,
    /// The one it was told to hear last.
    language: Option<Language>,
    /// What a long clip is taken for.
    guess: Option<Language>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ProgramKind {
    Works,
    CannotLoad,
    CannotRecognise,
    CannotStart,
    Older,
    NeverAnswers,
}

pub(super) struct ProgramStandIn {
    /// What it writes, which ends when this is closed.
    output: mpsc::UnboundedSender<io::Result<Vec<u8>>>,
    /// Is disconnected once the server has ended.
    runs: blocking::Receiver<()>,
    pub(super) start: Start,
}

impl ProgramStandIn {
    fn end(&self) {
        self.output.close_channel();
    }

    pub(super) fn has_ended(&self) -> bool {
        self.runs.try_recv() == Err(blocking::TryRecvError::Disconnected)
    }
}

const FILE_BYTES: usize = 1_000_000;
/// Of a million times the letter a.
const FILE_SHA256: &str = "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0";
const FILE_NAMES: [&str; 3] = ["recogniser", "activity", "voice"];

impl SpeechStandIn {
    pub(super) fn new() -> Self {
        Self {
            has_program: false,
            program: ProgramKind::Works,
            programs: Vec::new(),
            devices: FakeDevices::default(),
            understanding: Arc::default(),
            folder: tempfile::tempdir().expect("a folder"),
        }
    }

    pub(super) fn files(&self) -> SpeechFiles {
        let purposes = [
            Purpose::Recogniser,
            Purpose::Activity,
            Purpose::Voice {
                language: Language::English,
                gain_decibels: 0.,
            },
        ];
        let list = FILE_NAMES
            .into_iter()
            .zip(purposes)
            .map(|(name, purpose)| SpeechFile {
                name: name.into(),
                purpose,
                url: format!("https://files.example/{name}"),
                bytes: FILE_BYTES as u64,
                sha256: FILE_SHA256.into(),
            });
        SpeechFiles::at(self.folder.path().join("speech"), list.collect())
    }

    pub(super) fn remove_files(&self) {
        // Nothing depends on it.
        std::fs::remove_dir_all(self.folder.path()).ok();
    }

    fn write_files(&self, content: u8) {
        let folder = self.folder.path().join("speech");
        std::fs::create_dir_all(&folder).expect("a folder");
        for name in FILE_NAMES {
            std::fs::write(folder.join(name), vec![content; FILE_BYTES]).expect("written");
        }
    }

    pub(super) fn start(
        &mut self,
        start: Start,
        executor: &BackgroundExecutor,
    ) -> anyhow::Result<(Helper, HelperEvents)> {
        let kind = self.program;
        if kind == ProgramKind::CannotStart {
            anyhow::bail!("it cannot start");
        }
        // Without pipes, so that no other thread has to look at them.
        let (input, received_input) = blocking::channel();
        let (output, received_output) = mpsc::unbounded();
        let (is_running, runs) = blocking::channel();
        let their_output = output.clone();
        let understanding = self.understanding.clone();
        thread::spawn(move || {
            let input = Input {
                messages: received_input,
                rest: io::Cursor::default(),
            };
            if matches!(kind, ProgramKind::Older | ProgramKind::NeverAnswers) {
                let ready = Reply::Ready {
                    protocol: if kind == ProgramKind::Older {
                        1
                    } else {
                        suzuri_voice_helper::protocol::PROTOCOL
                    },
                    engines: "test".into(),
                    load_ms: 0,
                };
                let bytes = encode_from_helper(&FromHelper::Reply(ready)).expect("ready");
                their_output.unbounded_send(Ok(bytes)).ok();
                while input.messages.recv().is_ok() {}
                return;
            }
            let ends = their_output.clone();
            // It ends with an error when it cannot load, and when nobody listens.
            let engines = |start: &Start| engines(kind, start, understanding);
            server::run(input, Output(their_output), engines).ok();
            ends.close_channel();
            drop(is_running);
        });
        self.programs.push(ProgramStandIn {
            output,
            runs,
            start: start.clone(),
        });
        let output = received_output.into_async_read();
        Ok(Helper::over(output, ToThread(input), start, executor))
    }
}

fn engines(
    kind: ProgramKind,
    start: &Start,
    understanding: Arc<Mutex<Understanding>>,
) -> anyhow::Result<Engines> {
    if kind == ProgramKind::CannotLoad {
        anyhow::bail!("a file is damaged");
    }
    let mut engines = stand_in_engines(start)?;
    engines.recogniser = if kind == ProgramKind::CannotRecognise {
        Box::new(BrokenRecogniser)
    } else {
        Box::new(WatchedRecogniser {
            recogniser: engines.recogniser,
            understanding: understanding.clone(),
        })
    };
    engines.guesser = Some(Box::new(Guesser(understanding)));
    let voices = engines.voices.into_iter();
    engines.voices = voices
        .map(|(language, voice)| (language, Box::new(BreakingVoice(voice)) as Box<_>))
        .collect();
    Ok(engines)
}

struct WatchedRecogniser {
    recogniser: Box<dyn Recogniser>,
    understanding: Arc<Mutex<Understanding>>,
}

impl Recogniser for WatchedRecogniser {
    fn text(&mut self, sound: &[f32], language: Language) -> anyhow::Result<String> {
        let text = self.recogniser.text(sound, language)?;
        if text.is_empty() {
            return Ok(text);
        }
        let mut understanding = lock(&self.understanding);
        understanding.language = Some(language);
        Ok(understanding.text.map_or(text, str::to_string))
    }
}

struct Guesser(Arc<Mutex<Understanding>>);

impl LanguageGuesser for Guesser {
    fn guess(&mut self, _: &[f32]) -> anyhow::Result<Guess> {
        let guess = lock(&self.0).guess;
        Ok(Guess {
            language: guess.unwrap_or(Language::English),
            probability: if guess.is_some() { 1. } else { 0. },
            allowed_mass: 1.,
        })
    }
}

struct BrokenRecogniser;

impl Recogniser for BrokenRecogniser {
    fn text(&mut self, _: &[f32], _: Language) -> anyhow::Result<String> {
        Err(server::EngineGone("it broke".into()).into())
    }
}

struct BreakingVoice(Box<dyn SpeakingVoice>);

impl SpeakingVoice for BreakingVoice {
    fn speak(
        &mut self,
        text: &str,
        on_sound: &mut dyn FnMut(&[f32], u32) -> bool,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(text != NOT_SPOKEN, "it broke");
        self.0.speak(text, on_sound)
    }
}

struct Input {
    messages: blocking::Receiver<Vec<u8>>,
    rest: io::Cursor<Vec<u8>>,
}

impl Read for Input {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.rest.read(buffer)?;
            if count > 0 {
                return Ok(count);
            }
            match self.messages.recv() {
                Ok(message) => self.rest = io::Cursor::new(message),
                Err(blocking::RecvError) => return Ok(0),
            }
        }
    }
}

struct Output(mpsc::UnboundedSender<io::Result<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let sent = self.0.unbounded_send(Ok(bytes.to_vec()));
        sent.map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct ToThread(blocking::Sender<Vec<u8>>);

impl AsyncWrite for ToThread {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let sent = self.0.send(bytes.to_vec());
        Poll::Ready(
            sent.map(|()| bytes.len())
                .map_err(|_| io::ErrorKind::BrokenPipe.into()),
        )
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// Devices that hold on to the callbacks. What they do is not seen by the real
/// ones, and no time passes in them.
#[derive(Clone, Default)]
pub(super) struct FakeDevices(Arc<DevicesState>);

#[derive(Default)]
struct DevicesState {
    microphone: Mutex<Option<Hear>>,
    lose_microphone: Mutex<Option<Lost>>,
    speaker: Mutex<Option<Speak>>,
    microphone_openings: AtomicUsize,
    /// Devices that are open now.
    open: AtomicUsize,
    has_no_speaker: Mutex<bool>,
    refused: Mutex<bool>,
}

struct OpenDevice(Arc<DevicesState>);

impl OpenDevice {
    fn new(state: &Arc<DevicesState>) -> Box<dyn Any> {
        state.open.fetch_add(1, Ordering::SeqCst);
        Box::new(Self(state.clone()))
    }
}

impl Drop for OpenDevice {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

const FORMAT: Format = Format {
    rate: 48_000,
    channels: CHANNELS as u16,
};

impl Devices for FakeDevices {
    fn may_use_microphone(&mut self) -> bool {
        !*lock(&self.0.refused)
    }

    fn microphone(
        &mut self,
        make: Box<dyn FnOnce(Format) -> Hear>,
        lost: Lost,
    ) -> Result<Box<dyn Any>, SoundProblem> {
        self.0.microphone_openings.fetch_add(1, Ordering::SeqCst);
        *lock(&self.0.microphone) = Some(make(FORMAT));
        *lock(&self.0.lose_microphone) = Some(lost);
        Ok(OpenDevice::new(&self.0))
    }

    fn speaker(
        &mut self,
        make: Box<dyn FnOnce(Format) -> Speak>,
        _: Lost,
    ) -> Result<Box<dyn Any>, SoundProblem> {
        if *lock(&self.0.has_no_speaker) {
            return Err(SoundProblem::NoSpeaker);
        }
        *lock(&self.0.speaker) = Some(make(FORMAT));
        Ok(OpenDevice::new(&self.0))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakeDevices {
    pub(super) fn openings(&self) -> usize {
        self.0.microphone_openings.load(Ordering::SeqCst)
    }

    pub(super) fn are_open(&self) -> bool {
        self.0.open.load(Ordering::SeqCst) == 2
    }

    pub(super) fn are_closed(&self) -> bool {
        self.0.open.load(Ordering::SeqCst) == 0
    }

    fn hear(&self, samples: &[f32]) {
        let samples = samples.iter().flat_map(|sample| [*sample; CHANNELS]);
        if let Some(microphone) = &mut *lock(&self.0.microphone) {
            microphone(&samples.collect::<Vec<_>>());
        }
    }

    /// Returns whether it could be heard.
    pub(super) fn play(&self) -> bool {
        let mut out = vec![0.; STEP * CHANNELS];
        if let Some(speaker) = &mut *lock(&self.0.speaker) {
            speaker(&mut out, Duration::ZERO);
        }
        out.iter().any(|sample| *sample != 0.)
    }
}

/// Someone who says "a", over and over.
fn speech(step: usize) -> Vec<f32> {
    let samples = (step * STEP..).take(STEP);
    let samples = samples.map(|index| {
        let time = index as f32 / 48_000.;
        let turn = TAU * (130. * time + 5. * (TAU * 0.7 * time).sin());
        let buzz = (1..=12).map(|harmonic| (turn * harmonic as f32).sin() / harmonic as f32);
        let syllable = 0.3 + 0.7 * (TAU * 3.7 * time).sin().abs();
        0.3 * syllable * buzz.sum::<f32>()
    });
    samples.collect()
}

/// A room is never as quiet as a microphone that gives nothing.
fn quiet_room() -> Vec<f32> {
    let samples = (0..STEP).map(|index| if index % 2 == 0 { 1e-4 } else { -1e-4 });
    samples.collect()
}

impl Desk<'_> {
    /// Nobody has ever talked here, and the speech files are missing.
    pub(super) async fn first_aloud(cx: &mut TestAppContext) -> Desk<'_> {
        cx.executor().allow_parking();
        let desk = Desk::first(cx).await;
        desk.outside.borrow_mut().speech.has_program = true;
        desk
    }

    /// Everything is there for talking aloud.
    pub(super) async fn aloud(cx: &mut TestAppContext) -> Desk<'_> {
        cx.executor().allow_parking();
        let desk = Desk::new(cx).await;
        {
            let speech = &mut desk.outside.borrow_mut().speech;
            speech.has_program = true;
            speech.write_files(b'a');
        }
        desk
    }

    pub(super) fn devices(&self) -> FakeDevices {
        self.outside.borrow().speech.devices.clone()
    }

    pub(super) fn programs(&self) -> usize {
        self.outside.borrow().speech.programs.len()
    }

    fn end_program(&self) {
        let outside = self.outside.borrow();
        let program = outside.speech.programs.last();
        program.expect("a speech program runs").end();
    }

    fn end_paused_program(&mut self) {
        self.end_program();
        self.until("the paused program ends", |desk| {
            let driver = desk.driver();
            driver.read_with(desk.cx, |driver, _| {
                let running = driver.running.as_ref().expect("a talk is on");
                !running.speech.has_program()
            })
        });
    }

    /// The server and the devices are on threads of their own, so this waits for
    /// what they do and not for a time.
    #[track_caller]
    pub(super) fn until(&mut self, what: &str, mut happens: impl FnMut(&mut Self) -> bool) {
        let start = Instant::now();
        loop {
            self.cx.run_until_parked();
            if happens(self) {
                draw(self.cx);
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "never: {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Starts a talk aloud, and waits until it can be heard.
    #[track_caller]
    pub(super) fn start_aloud(&mut self) {
        self.start(StartedBy::Voice);
        self.until("the devices are open", |desk| desk.devices().are_open());
    }

    #[track_caller]
    fn speak_until(&mut self, what: &str, mut happens: impl FnMut(&mut Self) -> bool) {
        let devices = self.devices();
        let mut step = 0;
        self.until(what, |desk| {
            devices.hear(&speech(step));
            step += 1;
            devices.play();
            desk.cx.run_until_parked();
            happens(desk)
        });
    }

    #[track_caller]
    pub(super) fn be_quiet_until(
        &mut self,
        what: &str,
        mut happens: impl FnMut(&mut Self) -> bool,
    ) {
        let devices = self.devices();
        self.until(what, |desk| {
            devices.hear(&quiet_room());
            devices.play();
            desk.cx.run_until_parked();
            happens(desk)
        });
    }

    /// Long enough not to be taken for a cough.
    #[track_caller]
    fn speak_a_sentence(&mut self) {
        let mut steps = 0;
        self.speak_until("speech is noticed", |desk| {
            steps += usize::from(look(desk) == Some(LineLook::Hearing));
            steps > 50
        });
    }

    /// Asks a question aloud.
    #[track_caller]
    pub(super) fn ask_aloud(&mut self) {
        let asked = self.questions();
        self.speak_a_sentence();
        self.be_quiet_until("the question is asked", |desk| desk.questions() > asked);
    }

    #[track_caller]
    pub(super) fn listen_until_shown(&mut self, sentence: &str) {
        self.be_quiet_until(sentence, |desk| {
            desk.sentence().as_deref() == Some(sentence)
        });
    }

    /// In how many frames the page is drawn in so many seconds in a quiet room,
    /// on a screen with 50 frames a second.
    fn drawings_in(&mut self, seconds: f32) -> usize {
        const STEPS_IN_A_SECOND: f32 = 50.;
        let devices = self.devices();
        let drawings = |desk: &mut Self| desk.desk.view.read_with(desk.cx, |view, _| view.drawings);
        let mut drawn = 0;
        for _ in 0..(seconds * STEPS_IN_A_SECOND) as usize {
            let before = drawings(self);
            devices.hear(&quiet_room());
            self.cx
                .executor()
                .advance_clock(Duration::from_secs_f32(1. / STEPS_IN_A_SECOND));
            self.cx.run_until_parked();
            self.cx.update(|window, cx| window.simulate_next_frame(cx));
            self.cx.run_until_parked();
            // A screen shows several drawings of one step once.
            drawn += usize::from(drawings(self) > before);
        }
        drawn
    }

    /// Whether anything of a talk still runs or is open.
    #[track_caller]
    pub(super) fn everything_ends(&mut self) {
        self.until("the devices are closed", |desk| desk.devices().are_closed());
        self.until("the programs have ended", |desk| {
            let outside = desk.outside.borrow();
            outside
                .speech
                .programs
                .iter()
                .all(ProgramStandIn::has_ended)
        });
    }

    pub(super) fn talk_state(&mut self) -> Option<State> {
        let driver = self.driver();
        driver.read_with(self.cx, |driver, _| {
            driver.running.as_ref().map(|running| running.talk.state())
        })
    }

    pub(super) fn last_question(&mut self) -> String {
        let words = self.words().expect("the question is shown");
        plain(&words.said)
    }

    /// A server for the speech files that sends one for every permission.
    pub(super) fn serve_files(&mut self) -> Server {
        let (permit, permits) = blocking::channel::<oneshot::Receiver<u16>>();
        let permits = Arc::new(Mutex::new(permits));
        let requests = Arc::new(AtomicUsize::new(0));
        let client = FakeHttpClient::create({
            let requests = requests.clone();
            move |_| {
                requests.fetch_add(1, Ordering::SeqCst);
                let permitted = lock(&permits).try_recv();
                async move {
                    let status = permitted?.await?;
                    let content = vec![b'a'; FILE_BYTES];
                    let response = Response::builder().status(status);
                    Ok(response.body(AsyncBody::from(content))?)
                }
            }
        });
        self.cx.update(|_, cx| cx.set_http_client(client));
        let senders = (0..8).map(|_| {
            let (sender, receiver) = oneshot::channel();
            permit.send(receiver).expect("the server is there");
            sender
        });
        Server {
            permits: senders.collect(),
            requests,
        }
    }
}

pub(super) struct Server {
    /// Each is given with the status of the answer.
    permits: std::collections::VecDeque<oneshot::Sender<u16>>,
    requests: Arc<AtomicUsize>,
}

impl Server {
    fn answer_next(&mut self, status: u16) {
        let permit = self.permits.pop_front().expect("few files are sent");
        permit.send(status).expect("a file was asked for");
    }

    fn send_next(&mut self) {
        self.answer_next(200);
    }

    fn refuse_next(&mut self) {
        self.answer_next(404);
    }

    pub(super) fn send_all(&mut self) {
        for permit in self.permits.drain(..) {
            // Nobody asks for more than there is.
            permit.send(200).ok();
        }
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

const FETCHING: &str =
    "Fetching the speech files. Go on working, the line appears when it is ready.";
const QUIET: &str = "Quiet: writing, not speaking.";
const NO_VOICE: &str = "The voice does not work. The answers are written.";
const STOPPED: &str = "The speech program stopped. You can still write your question.";
const FILES_ARE_HERE: &str = "The speech files are here. Press Shift twice to talk.";
const NEEDS_FILES: &str = "Talking needs speech files on this computer.";
const NOT_FETCHED: &str = "The speech files could not be fetched.";

#[gpui::test]
async fn test_a_spoken_question_is_answered_aloud(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    assert_eq!(look(&mut desk), Some(LineLook::Listening));
    assert_eq!(
        desk.notice().as_deref(),
        Some("I have Cooling open. What are you looking at?")
    );
    let start = desk.outside.borrow().speech.programs[0].start.clone();
    assert_eq!(start.language, Language::English);

    desk.ask_aloud();
    let (turn, question) = desk.asked().pop().expect("it was asked");
    assert!(question.contains("heard "), "{question}");
    assert_eq!(look(&mut desk), Some(LineLook::Thinking));
    let said = desk.words().expect("the question is shown").said;
    assert!(plain(&said).starts_with("heard "), "{said:?}");

    // Each sentence is shown when it can be heard, and not before.
    let text = "@at 5\nIt leaves there.\n@at 11\nThe air takes it.\n".to_string();
    desk.event(PartnerEvent::Text { turn, text });
    desk.event(PartnerEvent::Done { turn });
    assert_eq!(desk.sentence().as_deref(), Some(""));
    let devices = desk.devices();
    let mut is_heard = false;
    desk.until("the voice is heard", |_| {
        is_heard |= devices.play();
        is_heard
    });
    desk.listen_until_shown("It leaves there.");
    assert_eq!(look(&mut desk), Some(LineLook::Speaking));
    assert_eq!(desk.beside(), "The heat leaves through both faces.");
    desk.listen_until_shown("The air takes it.");
    assert_eq!(desk.beside(), "The air is still.");
    assert_eq!(desk.stored("Cooling.md"), None, "it is still being said");

    desk.be_quiet_until("it listens again", |desk| {
        look(desk) == Some(LineLook::Listening)
    });
    let stored = desk.stored("Cooling.md").expect("the talk is stored");
    assert_eq!(stored.turns.len(), 1);
    assert!(!stored.turns[0].typed && !stored.turns[0].cut);

    desk.ask_for(UserRequest::End);
    desk.everything_ends();
}

#[gpui::test]
async fn test_going_on_after_a_pause_makes_one_question(cx: &mut TestAppContext) {
    let seconds = |question: &str| {
        let seconds = question
            .strip_prefix("heard ")
            .and_then(|rest| rest.strip_suffix(" seconds"))
            .and_then(|seconds| seconds.parse::<f32>().ok());
        seconds.unwrap_or_else(|| panic!("not one text: {question}"))
    };
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    let first = seconds(&desk.last_question());
    desk.ask_aloud();
    // More than a second was said after the pause.
    let both = seconds(&desk.last_question());
    assert!(both > first + 1., "{first} and then {both}");
}

const FRENCH_NOTE: &str = "\
# Le refroidissement

La plaque se refroidit lentement, et la chaleur part par les deux faces.
";

#[gpui::test]
async fn test_a_french_note_is_listened_to_in_french(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.note = desk
        .desk
        .open_text("Refroidissement.md", FRENCH_NOTE, desk.cx)
        .await;
    desk.start_aloud();
    desk.end_program();
    desk.until("another one runs", |desk| desk.programs() == 2);
    let outside = desk.outside.borrow();
    let programs = outside.speech.programs.iter();
    let languages: Vec<_> = programs.map(|program| program.start.language).collect();
    assert_eq!(languages, [Language::French; 2]);
}

#[gpui::test]
async fn test_the_running_program_is_told_of_another_language(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let understanding = desk.outside.borrow().speech.understanding.clone();
    desk.start_aloud();
    lock(&understanding).text = Some("In French.");
    desk.speak_a_sentence();
    desk.be_quiet_until("it is understood", |desk| {
        look(desk) == Some(LineLook::Listening)
    });
    assert_eq!(lock(&understanding).language, Some(Language::English));
    assert_eq!(desk.asked().len(), 0, "it is said to the app");

    lock(&understanding).text = None;
    desk.ask_aloud();
    assert_eq!(lock(&understanding).language, Some(Language::French));
    assert_eq!(desk.programs(), 1);
}

#[gpui::test]
async fn test_speaking_over_it_cuts_the_sentence(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    let sentence = "The heat goes through the plate and leaves on both of its faces at once.";
    desk.answer(&format!("{sentence}\nThe air takes it.\n"));
    desk.listen_until_shown(sentence);
    let devices = desk.devices();
    let mut steps_heard = 0;
    desk.until("some words are heard", |_| {
        steps_heard += usize::from(devices.play());
        steps_heard > 50
    });

    // The loudspeaker waits meanwhile, as the voice would be over too soon.
    let mut step = 0;
    desk.until("the sentence is cut", |desk| {
        devices.hear(&speech(step));
        step += 1;
        desk.cx.run_until_parked();
        desk.words().is_some_and(|words| words.cut)
    });
    let cut = desk.sentence().expect("the words that were heard");
    let heard = cut
        .strip_suffix(" —")
        .expect("a dash at the end")
        .to_string();
    assert!(
        heard.len() > 5 && heard.len() < sentence.len() && sentence.starts_with(&heard),
        "{heard}"
    );
    // The fade is over within 60 ms, and then there is nothing.
    for _ in 0..4 {
        devices.play();
    }
    for _ in 0..50 {
        assert!(!devices.play(), "it goes on speaking");
    }

    desk.speak_a_sentence();
    let asked = desk.asked().len();
    desk.be_quiet_until("the next question", |desk| desk.asked().len() > asked);
    let (_, message) = desk.asked().pop().expect("it was asked");
    assert!(message.contains(&heard), "{message}");
    assert!(!message.contains("The air takes it."), "{message}");
}

#[gpui::test]
async fn test_a_voice_that_fails_does_not_hold_the_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    desk.answer(&format!("{NOT_SPOKEN}\nThe air takes it.\n"));
    desk.listen_until_shown(NOT_SPOKEN);
    desk.listen_until_shown("The air takes it.");
    let devices = desk.devices();
    let mut is_heard = false;
    desk.until("the second one is heard", |_| {
        is_heard |= devices.play();
        is_heard
    });
    desk.be_quiet_until("it listens again", |desk| {
        look(desk) == Some(LineLook::Listening)
    });
    let stored = desk.stored("Cooling.md").expect("the turn is kept");
    assert_eq!(stored.turns[0].answer.len(), 2);
    assert_eq!(desk.programs(), 1);
}

#[gpui::test]
async fn test_a_voice_that_always_fails_leaves_writing(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    let (turn, _) = desk.asked().pop().expect("it was asked");
    let text = format!("{NOT_SPOKEN}\n").repeat(4);
    desk.event(PartnerEvent::Text { turn, text });
    desk.be_quiet_until("it is said", |desk| {
        desk.notice().as_deref() == Some(NO_VOICE)
    });
    desk.event(PartnerEvent::Done { turn });
    assert!(desk.words().expect("the answer is written").stays);
    assert_eq!(desk.sentence(), Some([NOT_SPOKEN; 4].join(" ")));

    desk.ask_aloud();
    desk.answer("It leaves there.\nThe air takes it.\n");
    assert!(desk.words().expect("the answer is written").stays);
}

#[gpui::test]
async fn test_a_new_speech_program_hears_the_language_that_was_heard(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let understanding = desk.outside.borrow().speech.understanding.clone();
    desk.start_aloud();
    lock(&understanding).guess = Some(Language::French);
    let mut steps = 0;
    desk.speak_until("more than four seconds are said", |_| {
        steps += 1;
        steps > 250
    });
    desk.be_quiet_until("the question is asked", |desk| !desk.asked().is_empty());
    assert_eq!(lock(&understanding).language, Some(Language::French));

    desk.ask_for(UserRequest::Pause);
    desk.until("the devices are closed", |desk| desk.devices().are_closed());
    desk.end_paused_program();
    desk.ask_for(UserRequest::Resume);
    desk.until("another one runs", |desk| desk.programs() == 2);
    let start = desk.outside.borrow().speech.programs[1].start.clone();
    assert_eq!(start.language, Language::French);
}

#[gpui::test]
async fn test_the_speech_program_is_started_again_once(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    desk.answer("The heat goes through the plate and leaves on both faces.\n");
    desk.listen_until_shown("The heat goes through the plate and leaves on both faces.");
    desk.end_program();
    desk.until("another one runs", |desk| desk.programs() == 2);
    assert_eq!(desk.devices().openings(), 1, "the microphone stays open");

    // What was not said to its end is said by the new one, and it hears.
    desk.be_quiet_until("the turn is over", |desk| {
        desk.stored("Cooling.md").is_some()
    });
    desk.ask_aloud();
    let turn = desk.asked().pop().expect("it was asked").0;
    desk.end_program();
    desk.until("it is said", |desk| {
        desk.notice().as_deref() == Some(STOPPED)
    });
    assert_eq!(desk.programs(), 2);
    let text = "It leaves there.\nThe air takes it.\n".to_string();
    desk.event(PartnerEvent::Text { turn, text });
    desk.event(PartnerEvent::Done { turn });
    let words = desk.words().expect("the answer is written");
    assert!(words.stays);
    assert_eq!(plain(&words.sentence), "It leaves there. The air takes it.");
    desk.everything_ends();
    assert!(desk.is_talking());

    // After a minute it is worth another try.
    desk.wait(60);
    desk.start(StartedBy::Voice);
    desk.until("it listens again", |desk| {
        desk.devices().are_open() && look(desk) == Some(LineLook::Listening)
    });
    desk.ask_aloud();
    desk.end_program();
    desk.until("a fourth one runs", |desk| desk.programs() == 4);
}

#[gpui::test]
async fn test_damaged_files_are_offered_again(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    {
        let speech = &mut desk.outside.borrow_mut().speech;
        speech.write_files(b'b');
        speech.program = ProgramKind::CannotLoad;
    }
    desk.start(StartedBy::Voice);
    desk.until("the files are offered", |desk| {
        desk.notice().as_deref() == Some(NEEDS_FILES)
    });
    assert_eq!(desk.programs(), 1, "it would end again");
    assert!(desk.is_talking());
    desk.everything_ends();

    let mut server = desk.serve_files();
    desk.outside.borrow_mut().speech.program = ProgramKind::Works;
    desk.press(NoticeAction::Download);
    server.send_all();
    desk.until("it listens", |desk| desk.devices().are_open());
    assert_eq!(server.requests(), FILE_NAMES.len());
    assert_eq!(look(&mut desk), Some(LineLook::Listening));
    desk.ask_aloud();

    // With files that are whole it can only be said.
    desk.ask_for(UserRequest::End);
    desk.outside.borrow_mut().speech.program = ProgramKind::CannotLoad;
    desk.start(StartedBy::Voice);
    desk.until("it is said", |desk| {
        desk.notice().as_deref() == Some(STOPPED)
    });
    desk.wait(1);
    assert_eq!(desk.notice().as_deref(), Some(STOPPED));
}

#[gpui::test]
async fn test_damaged_files_are_offered_beside_a_written_answer(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    {
        let speech = &mut desk.outside.borrow_mut().speech;
        speech.write_files(b'b');
        speech.program = ProgramKind::CannotLoad;
    }
    desk.write("Why?");
    desk.answer("Because.\n");
    // The second time they have been removed, and nothing is started.
    for _ in 0..2 {
        desk.start(StartedBy::Voice);
        desk.until("the files are offered", |desk| {
            desk.notice().as_deref() == Some(NEEDS_FILES)
        });
        assert_eq!(desk.programs(), 1);
        desk.wait(6);
        assert_eq!(desk.sentence().as_deref(), Some("Because."));
    }

    let mut server = desk.serve_files();
    desk.outside.borrow_mut().speech.program = ProgramKind::Works;
    desk.start(StartedBy::Voice);
    desk.until("the files are offered", |desk| {
        desk.notice().as_deref() == Some(NEEDS_FILES)
    });
    desk.press(NoticeAction::Download);
    // While they are on their way there is nothing to offer.
    desk.start(StartedBy::Voice);
    draw(desk.cx);
    assert!(desk.cx.debug_bounds(FIELD).is_some());
    server.send_all();
    desk.until("it listens", |desk| desk.devices().are_open());
}

#[gpui::test]
async fn test_a_first_use_from_nothing_to_listening(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    let mut server = desk.serve_files();
    desk.start(StartedBy::Voice);
    assert_eq!(
        desk.notice().as_deref(),
        Some("Talking needs speech files on this computer: 3 MB, once.")
    );
    assert_eq!((desk.programs(), server.requests()), (0, 0));

    desk.press(NoticeAction::Download);
    assert_eq!(desk.notice().as_deref(), Some(FETCHING));
    assert_eq!(server.requests(), 1);
    // It is reported ten times a second and no more.
    for _ in 0..2 {
        desk.wait_a_moment();
        server.send_next();
        draw(desk.cx);
    }
    assert_eq!(desk.detail().as_deref(), Some("1 of 3 MB"));
    assert_eq!((desk.programs(), desk.sessions()), (0, 0));
    assert!(!desk.is_talking());

    // The student agreed to what is sent with the download.
    server.send_all();
    desk.until("it listens", |desk| desk.devices().are_open());
    assert_eq!(look(&mut desk), Some(LineLook::Listening));
    assert_eq!(desk.sessions(), 0);
    assert_ne!(desk.notice().as_deref(), Some(FETCHING));
    desk.ask_aloud();
    assert_eq!(desk.sessions(), 1);
}

#[gpui::test]
async fn test_the_download_with_reduced_motion(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    desk.cx.update(|_, cx| cx.set_reduce_motion(true));
    let mut server = desk.serve_files();
    desk.start(StartedBy::Voice);
    // The notice is gone at once, and the note with it.
    desk.press(NoticeAction::Download);
    assert_eq!(desk.notice().as_deref(), Some(FETCHING));

    // Put away, it does not come back with every megabyte.
    desk.escape();
    assert_eq!(desk.notice(), None);
    server.send_next();
    draw(desk.cx);
    assert_eq!(desk.notice(), None);
    desk.start(StartedBy::Voice);
    assert_eq!(desk.notice().as_deref(), Some(FETCHING), "it is asked for");
    assert_eq!(server.requests(), 2, "there is one download");
    server.send_all();
    desk.until("it listens", |desk| desk.devices().are_open());
}

#[gpui::test]
async fn test_a_download_that_was_stopped_says_nothing(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    let mut server = desk.serve_files();
    desk.start(StartedBy::Voice);
    desk.press(NoticeAction::Download);
    desk.wait_a_moment();
    server.send_next();
    // The report is on its way when it is stopped.
    desk.press(NoticeAction::StopDownload);
    desk.wait_a_moment();
    assert_eq!(desk.notice(), None);
    assert_eq!(desk.cx.debug_bounds(view::PAGE), None);
    let driver = desk.driver();
    assert!(driver.read_with(desk.cx, |driver, _| driver.download.is_none()));
    desk.wait(60);
    assert_eq!((desk.notice(), desk.is_talking()), (None, false));
}

#[gpui::test]
async fn test_a_download_ends_when_the_voice_is_switched_off(cx: &mut TestAppContext) {
    for sends_all in [false, true] {
        let mut desk = Desk::first_aloud(cx).await;
        let mut server = desk.serve_files();
        desk.start(StartedBy::Voice);
        desk.press(NoticeAction::Download);
        set_user_settings(json!({ "disable_ai": true }), desk.cx);
        desk.wait_a_moment();
        if sends_all {
            server.send_all();
        } else {
            server.send_next();
        }
        draw(desk.cx);
        let driver = desk.driver();
        assert!(driver.read_with(desk.cx, |driver, _| driver.download.is_none()));
        assert_eq!((desk.notice(), desk.is_talking()), (None, false));
        assert_eq!(desk.devices().openings(), 0);
    }
}

#[gpui::test]
async fn test_only_what_was_said_is_agreed_to(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    let mut server = desk.serve_files();
    desk.start(StartedBy::Voice);
    desk.press(NoticeAction::Download);
    set_user_settings(
        json!({ "cursor_blink": false, "voice": { "model": "ollama/qwen3:8b" } }),
        desk.cx,
    );
    // Somebody else would get the note now, and the notice does not say so.
    desk.start(StartedBy::Voice);
    assert_eq!(desk.notice().as_deref(), Some(FETCHING));
    server.send_all();
    let notice = "qwen3:8b gets your words, this note with its figures, and the notes it links to.";
    desk.until("it is said", |desk| {
        desk.notice().as_deref() == Some(notice)
    });
    assert!(!desk.is_talking());
    desk.press(NoticeAction::Agree);
    desk.until("it listens", |desk| desk.devices().are_open());
}

#[gpui::test]
async fn test_a_download_that_fails_is_offered_again(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    let refuses = FakeHttpClient::create(|_| async {
        Ok(Response::builder().status(404).body(AsyncBody::empty())?)
    });
    desk.cx.update(|_, cx| cx.set_http_client(refuses));
    desk.start(StartedBy::Voice);
    desk.press(NoticeAction::Download);
    assert_eq!(desk.notice().as_deref(), Some(NOT_FETCHED));

    let mut server = desk.serve_files();
    desk.press(NoticeAction::Download);
    server.send_all();
    desk.until("it listens", |desk| desk.devices().are_open());
}

#[gpui::test]
async fn test_a_written_answer_comes_back_after_a_failed_download(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    let mut server = desk.serve_files();
    desk.start(StartedBy::Voice);
    desk.press(NoticeAction::Download);
    desk.write("Why?");
    desk.answer("Because.\n");
    server.refuse_next();
    draw(desk.cx);
    assert_eq!(desk.notice().as_deref(), Some(NOT_FETCHED));
    desk.wait(6);
    assert_eq!(desk.sentence().as_deref(), Some("Because."));

    // The offer went with the notice, so it is made again. It fails a second time
    // while the answer is off the page.
    desk.start(StartedBy::Voice);
    desk.until("the files are offered", |desk| {
        desk.notice().as_deref() == Some(NEEDS_FILES)
    });
    desk.press(NoticeAction::Download);
    server.refuse_next();
    draw(desk.cx);
    assert_eq!(desk.notice().as_deref(), Some(NOT_FETCHED));
    desk.wait(6);
    assert_eq!(desk.sentence().as_deref(), Some("Because."));

    // It does not come back in the place of what came after it.
    desk.start(StartedBy::Voice);
    desk.until("the files are offered", |desk| {
        desk.notice().as_deref() == Some(NEEDS_FILES)
    });
    desk.write("And then?");
    desk.wait(6);
    assert_eq!(desk.last_question(), "And then?");
    assert_eq!(desk.sentence().as_deref(), Some(""));
    assert_eq!(desk.devices().openings(), 0);
}

#[gpui::test]
async fn test_a_download_that_ends_elsewhere_opens_nothing(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    let mut server = desk.serve_files();
    desk.start(StartedBy::Voice);
    desk.press(NoticeAction::Download);
    desk.desk.open("Other.md", desk.cx).await;
    server.send_all();
    let driver = desk.driver();
    desk.until("the files are there", |desk| {
        driver.read_with(desk.cx, |driver, _| driver.download.is_none())
    });
    desk.wait_a_moment();
    assert!(!desk.is_talking());
    assert_eq!((desk.programs(), desk.sessions()), (0, 0));
    assert_eq!(desk.devices().openings(), 0);
    assert_eq!(
        desk.outside.borrow().speech.files().state(),
        FilesState::Ready
    );

    // It is still to be read when the student is back.
    desk.wait(60);
    desk.note = desk.desk.open("Cooling.md", desk.cx).await;
    assert_eq!(desk.notice().as_deref(), Some(FILES_ARE_HERE));
    assert!(desk.cx.debug_bounds(NOTICE).is_some());
    desk.start_aloud();
    assert_eq!((desk.programs(), desk.sessions()), (1, 0));
}

#[gpui::test]
async fn test_a_download_that_ends_after_the_talk_says_so(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    let mut server = desk.serve_files();
    desk.start(StartedBy::Voice);
    desk.press(NoticeAction::Download);
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.ask_for(UserRequest::End);
    desk.wait(9);
    desk.wait_a_moment();
    assert_eq!(desk.notice(), None);
    server.send_all();
    desk.until("it is said", |desk| {
        desk.notice().as_deref() == Some(FILES_ARE_HERE)
    });
    assert!(!desk.is_talking());
    assert_eq!(desk.devices().openings(), 0);
}

#[gpui::test]
async fn test_write_instead_during_the_download(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    let mut server = desk.serve_files();
    desk.start(StartedBy::Voice);
    desk.press(NoticeAction::Download);
    desk.write("Why?");
    assert_eq!(desk.asked().len(), 1);
    desk.answer("Because.\n");
    desk.wait_a_moment();
    server.send_next();
    draw(desk.cx);
    assert_eq!(desk.sentence().as_deref(), Some("Because."), "it is read");
    assert_eq!(desk.devices().openings(), 0);

    server.send_all();
    desk.until("it listens", |desk| desk.devices().are_open());
    // It hears, although the written answer still stands there.
    assert_eq!(look(&mut desk), Some(LineLook::Listening));
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
    assert_eq!(desk.sessions(), 1);
    desk.ask_aloud();
    assert_eq!(desk.asked().len(), 2);
}

#[gpui::test]
async fn test_quiet_opens_no_loudspeaker_sound_and_says_so(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    set_user_settings(
        json!({ "cursor_blink": false, "voice": { "quiet": true } }),
        desk.cx,
    );
    desk.start_aloud();
    assert_eq!(desk.notice().as_deref(), Some(QUIET));
    desk.ask_aloud();
    desk.answer("It leaves there.\nThe air takes it.\n");
    let words = desk.words().expect("the answer is written");
    assert!(words.stays);
    assert_eq!(look(&mut desk), Some(LineLook::Listening));
    let devices = desk.devices();
    for _ in 0..50 {
        desk.cx.run_until_parked();
        assert!(!devices.play());
    }
}

#[gpui::test]
async fn test_without_a_speech_program_it_can_be_written_to(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.outside.borrow_mut().speech.program = ProgramKind::CannotStart;
    desk.start(StartedBy::Voice);
    desk.until("it is said", |desk| {
        desk.notice().as_deref() == Some(STOPPED)
    });
    assert!(desk.is_talking());
    assert_eq!(desk.devices().openings(), 0);
    desk.write("Why?");
    desk.answer("Because.\n");
    assert_eq!(desk.sentence().as_deref(), Some("Because."));

    desk.ask_for(UserRequest::End);
    desk.outside.borrow_mut().speech.has_program = false;
    desk.start(StartedBy::Voice);
    desk.until("it is said", |desk| desk.notice().is_some());
    let notice = desk.notice().expect("it is said");
    assert!(notice.starts_with("This version cannot listen"), "{notice}");
    desk.write("Why not?");
    assert!(desk.is_talking());
}

#[gpui::test]
async fn test_a_recogniser_that_breaks_leaves_writing(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.outside.borrow_mut().speech.program = ProgramKind::CannotRecognise;
    desk.start_aloud();
    desk.speak_a_sentence();
    desk.be_quiet_until("it is said", |desk| {
        desk.notice().as_deref() == Some(STOPPED)
    });
    // The program is of no use any more, and none is started.
    desk.everything_ends();
    assert_eq!(desk.programs(), 1);
    desk.write("Why?");
    desk.answer("Because.\n");
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
}

#[gpui::test]
async fn test_what_is_still_said_keeps_its_place_when_the_model_stops(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    let (turn, _) = desk.asked().pop().expect("it was asked");
    let text = "@at 5\nIt leaves there.\n@at 11\nThe air takes it.\n".to_string();
    desk.event(PartnerEvent::Text { turn, text });
    let problem = Problem::Stopped;
    desk.event(PartnerEvent::Failed {
        turn: None,
        problem,
    });
    assert!(desk.is_dropped(0));
    desk.listen_until_shown("It leaves there.");
    assert_eq!(desk.beside(), "The heat leaves through both faces.");
    desk.listen_until_shown("The air takes it.");
    assert_eq!(desk.beside(), "The air is still.");
    desk.be_quiet_until("the turn is over", |desk| {
        look(desk) == Some(LineLook::Listening)
    });
    desk.ask_aloud();
    assert_eq!(desk.sessions(), 2);
}

#[gpui::test]
async fn test_toggling_quiet_in_a_spoken_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    let sentence = "The heat goes through the plate and leaves on both of its faces at once.";
    desk.answer(&format!("{sentence}\n"));
    desk.listen_until_shown(sentence);
    desk.cx.dispatch_action(crate::ToggleQuiet);
    draw(desk.cx);
    let stays = desk.words().map(|words| words.stays);
    assert!(desk.notice().as_deref() == Some(QUIET) || stays == Some(true));
    let devices = desk.devices();
    for _ in 0..4 {
        devices.play();
    }
    for _ in 0..50 {
        desk.cx.run_until_parked();
        assert!(!devices.play(), "it goes on speaking");
    }
    assert_eq!(look(&mut desk), Some(LineLook::Listening));

    desk.cx.dispatch_action(crate::ToggleQuiet);
    draw(desk.cx);
    assert_eq!(desk.notice().as_deref(), Some("Speaking again."));
    desk.ask_aloud();
    desk.answer("It leaves there.\n");
    let mut is_heard = false;
    desk.until("the voice is heard", |_| {
        is_heard |= devices.play();
        is_heard
    });
    assert_eq!(desk.devices().openings(), 1);
}

#[gpui::test]
async fn test_toggling_quiet_in_a_written_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    assert_eq!(look(&mut desk), Some(LineLook::Speaking));
    desk.cx.dispatch_action(crate::ToggleQuiet);
    draw(desk.cx);
    assert_eq!(desk.notice().as_deref(), Some(QUIET));
    assert_eq!(desk.devices().openings(), 0);

    // The files are there, so that it can speak as is asked of it.
    desk.cx.dispatch_action(crate::ToggleQuiet);
    draw(desk.cx);
    desk.until("it listens", |desk| desk.devices().are_open());
    assert_eq!(desk.notice(), None);
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
    desk.ask_for(UserRequest::End);

    // Without them they are offered, and nothing can end the talk by mistake.
    for name in FILE_NAMES {
        let folder = desk.outside.borrow().speech.folder.path().join("speech");
        std::fs::remove_file(folder.join(name)).expect("it was there");
    }
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.ask_for(UserRequest::Quiet(true));
    desk.ask_for(UserRequest::Quiet(false));
    assert_eq!(desk.notice().as_deref(), Some(NEEDS_FILES));
    assert!(desk.is_talking());
    assert_eq!(desk.devices().openings(), 1);
}

#[gpui::test]
async fn test_shift_twice_in_a_written_talk_speaks_or_opens_the_field(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.start(StartedBy::Voice);
    desk.until("it listens", |desk| desk.devices().are_open());
    assert_eq!(desk.sessions(), 1, "it is the same talk");
    assert!(desk.is_talking());
    desk.ask_for(UserRequest::End);

    desk.outside.borrow_mut().speech.has_program = false;
    desk.write("Why?");
    desk.answer("Because.\n");
    desk.start(StartedBy::Voice);
    draw(desk.cx);
    assert!(desk.cx.debug_bounds(FIELD).is_some());
    assert!(desk.is_talking());
    assert_eq!(desk.sentence().as_deref(), Some("Because."));
    // It is open already.
    desk.start(StartedBy::Voice);
    assert!(desk.cx.debug_bounds(FIELD).is_some());
}

#[gpui::test]
async fn test_quiet_without_speech_files_opens_the_field(cx: &mut TestAppContext) {
    let mut desk = Desk::first_aloud(cx).await;
    set_user_settings(
        json!({ "cursor_blink": false, "voice": { "quiet": true } }),
        desk.cx,
    );
    desk.start(StartedBy::Voice);
    draw(desk.cx);
    assert!(desk.cx.debug_bounds(FIELD).is_some());
    assert_eq!((desk.notice(), desk.is_talking()), (None, false));
    desk.cx.simulate_input("Why?");
    desk.cx.dispatch_action(menu::Confirm);
    draw(desk.cx);
    desk.press(NoticeAction::Agree);
    assert!(desk.asked()[0].1.ends_with("Why?"));
    assert_eq!(desk.devices().openings(), 0);
}

#[gpui::test]
async fn test_the_microphone_is_open_only_in_front(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.ask_aloud();
    let sentence = "The heat goes through the plate and leaves on both of its faces at once.";
    desk.answer(&format!("{sentence}\n"));
    desk.listen_until_shown(sentence);
    draw(desk.cx);
    assert!(desk.cx.debug_bounds("Mic on").is_some());
    desk.ask_for(UserRequest::Pause);
    desk.until("the devices are closed", |desk| desk.devices().are_closed());
    draw(desk.cx);
    assert!(desk.cx.debug_bounds("Mic off").is_some());
    assert_eq!(desk.programs(), 1);

    // The voice goes on in another loudspeaker, with the same program.
    desk.ask_for(UserRequest::Resume);
    desk.until("they are open again", |desk| desk.devices().are_open());
    assert_eq!((desk.programs(), desk.devices().openings()), (1, 2));
    desk.listen_until_shown(sentence);
    desk.be_quiet_until("the turn is over", |desk| {
        look(desk) == Some(LineLook::Listening)
    });

    draw(desk.cx);
    assert!(desk.cx.debug_bounds("Mic on").is_some());

    // Whatever wants to listen when the note is not in front does not.
    desk.note = desk.desk.open("Other.md", desk.cx).await;
    desk.until("the devices are closed", |desk| desk.devices().are_closed());
    desk.ask_for(UserRequest::Resume);
    assert_eq!(desk.talk_state(), Some(State::Away));
    desk.desk.open("Cooling.md", desk.cx).await;
    desk.until("they are open again", |desk| desk.devices().are_open());
    desk.cx.deactivate_window();
    desk.until("the devices are closed", |desk| desk.devices().are_closed());
    desk.ask_for(UserRequest::Resume);
    assert_eq!(desk.talk_state(), Some(State::Away));
    assert_eq!(desk.devices().openings(), 3);
}

#[gpui::test]
async fn when_the_microphone_is_refused_or_lost_the_sign_says_so(cx: &mut TestAppContext) {
    let mut wrong = Vec::new();
    for lost in [false, true] {
        let mut desk = Desk::aloud(cx).await;
        let devices = desk.devices();
        if lost {
            desk.start_aloud();
        }
        *lock(&devices.0.refused) = true;
        if lost {
            let mut lost = lock(&devices.0.lose_microphone);
            (lost.as_mut().expect("it was open"))(SoundProblem::NoMicrophone);
        } else {
            desk.start(StartedBy::Voice);
        }
        desk.until("the microphone is unavailable", |desk| {
            desk.notice()
                .is_some_and(|text| text.contains("microphone"))
        });
        for activity in ["No audio", "Thinking"] {
            if activity == "Thinking" {
                desk.write("Why?");
                draw(desk.cx);
            }
            if desk.cx.debug_bounds("No microphone").is_none()
                || desk.cx.debug_bounds("Mic on").is_some()
                || desk.cx.debug_bounds(activity).is_none()
            {
                wrong.push((lost, activity));
            }
        }
        *lock(&devices.0.refused) = false;
        desk.until("the microphone reopens", |desk| desk.devices().are_open());
        desk.until("the sign follows", |desk| {
            draw(desk.cx);
            desk.cx.debug_bounds("Mic on").is_some()
        });
        assert!(desk.cx.debug_bounds("No microphone").is_none());
        desk.cx.update(|window, _| window.remove_window());
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[gpui::test]
async fn test_a_microphone_that_is_lost(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    let lose = |desk: &Desk| {
        let devices = desk.devices();
        let mut lost = lock(&devices.0.lose_microphone);
        (lost.as_mut().expect("it was open"))(SoundProblem::NoMicrophone);
    };
    lose(&desk);
    desk.until("it is said", |desk| {
        desk.notice().as_deref() == Some("No microphone found.")
    });
    assert_eq!(look(&mut desk), Some(LineLook::CannotHear));
    desk.until("it is back", |desk| look(desk) == Some(LineLook::Listening));
    desk.wait_a_moment();
    assert_eq!(desk.notice(), None);
    desk.ask_aloud();
}

#[gpui::test]
async fn test_without_a_loudspeaker_the_answers_are_written(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    *lock(&desk.devices().0.has_no_speaker) = true;
    desk.start(StartedBy::Voice);
    desk.until("it is said", |desk| {
        desk.notice().as_deref() == Some("No loudspeaker found. The answers are written.")
    });
    desk.ask_aloud();
    desk.answer("Because.\n");
    assert!(desk.words().expect("the answer").stays);
    assert_eq!(look(&mut desk), Some(LineLook::Listening));

    *lock(&desk.devices().0.has_no_speaker) = false;
    desk.until("it is back", |desk| desk.devices().are_open());
    desk.ask_aloud();
    desk.answer("It leaves there.\n");
    desk.listen_until_shown("It leaves there.");
    assert_eq!(look(&mut desk), Some(LineLook::Speaking));
}

#[gpui::test]
async fn only_the_sound_before_the_tool_opens_can_become_words(cx: &mut TestAppContext) {
    use super::place::stand;
    for spoke_before in [false, true] {
        let mut desk = Desk::aloud(cx).await;
        let understanding = desk.outside.borrow().speech.understanding.clone();
        lock(&understanding).text = Some("Why is this?");
        desk.start_aloud();
        if spoke_before {
            desk.speak_a_sentence();
        }
        let devices = desk.devices();
        let mut old = lock(&devices.0.microphone).take().expect("a microphone");
        stand(&mut desk, true);
        desk.until("the devices are closed", |_| devices.are_closed());
        // A driver can still call the old callback after closing.
        for step in 0..160 {
            let frame = if step < 80 {
                speech(step)
            } else {
                quiet_room()
            };
            old(&frame
                .into_iter()
                .flat_map(|sample| [sample; CHANNELS])
                .collect::<Vec<_>>());
        }
        stand(&mut desk, false);
        desk.until("a new microphone opens", |_| devices.are_open());
        if spoke_before {
            desk.until("the last clip is recognised", |desk| {
                desk.detail().is_some()
            });
        }
        lock(&understanding).text = Some("Where does heat go?");
        desk.ask_aloud();
        assert_eq!(desk.questions(), 1);
        assert!(desk.asked()[0].1.ends_with("Where does heat go?"));
        assert_eq!(
            desk.detail().as_deref(),
            spoke_before.then_some("Not sent: Why is this?")
        );
        desk.cx.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
async fn ending_before_recognition_says_what_could_not_be_heard(cx: &mut TestAppContext) {
    for (spoke, back, lost) in [
        (true, false, false),
        (true, true, false),
        (false, true, false),
        (true, true, true),
    ] {
        let mut desk = Desk::aloud(cx).await;
        desk.outside.borrow_mut().speech.program = ProgramKind::NeverAnswers;
        desk.start_aloud();
        if spoke {
            desk.driver().update(desk.cx, |talk, cx| {
                talk.handle(suzuri_voice::talk::Input::SpeechStarted, cx)
            });
        }
        super::place::stand(&mut desk, true);
        if lost {
            desk.outside.borrow_mut().speech.program = ProgramKind::Works;
            desk.end_paused_program();
        }
        if back {
            super::place::stand(&mut desk, false);
        }
        if lost {
            desk.until("another program starts", |desk| {
                desk.programs() == 2 && desk.devices().are_open()
            });
            desk.ask_aloud();
        }
        desk.ask_for(UserRequest::End);
        if !back {
            super::place::stand(&mut desk, false);
        }
        desk.wait_a_moment();
        let notice = desk.notice().expect("a closing notice");
        assert_eq!(
            notice.contains("The last sentence was not understood."),
            spoke && !lost,
            "{notice}"
        );
        assert_eq!(desk.questions(), usize::from(lost));
        desk.everything_ends();
        desk.cx.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
async fn a_helper_that_never_answers_a_pause_does_not_hold_the_talk(cx: &mut TestAppContext) {
    for still_away in [false, true] {
        let mut desk = Desk::aloud(cx).await;
        desk.outside.borrow_mut().speech.program = ProgramKind::NeverAnswers;
        desk.start_aloud();
        desk.driver().update(desk.cx, |talk, cx| {
            talk.handle(suzuri_voice::talk::Input::SpeechStarted, cx)
        });
        super::place::stand(&mut desk, true);
        if !still_away {
            super::place::stand(&mut desk, false);
        }
        desk.wait(31);
        if still_away {
            super::place::stand(&mut desk, false);
        }
        desk.wait_a_moment();
        assert_eq!(desk.notice().as_deref(), Some(STOPPED));
        assert_eq!(desk.talk_state(), Some(State::CannotHear));
        desk.write("Why?");
        assert_eq!(desk.questions(), 1);
        desk.cx.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
async fn an_older_helper_leaves_the_talk_in_writing(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.outside.borrow_mut().speech.program = ProgramKind::Older;
    desk.start(StartedBy::Voice);
    desk.until("the helper is refused", |desk| {
        desk.notice().as_deref() == Some(STOPPED)
    });
    desk.write("Why?");
    assert_eq!(desk.questions(), 1);
}

/// The student leaves the note while they speak and comes back at once. What is
/// still on its way from before would be a clip that never ends.
#[gpui::test]
async fn test_nothing_heard_before_a_pause_counts_after_it(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    // Both requests come before anybody has looked at what the program says.
    let sent = {
        let outside = desk.outside.borrow();
        let program = outside.speech.programs.last().expect("one runs");
        let started = Reply::SpeechStarted { utterance: 1 };
        let bytes = encode_from_helper(&FromHelper::Reply(started)).expect("a message");
        program.output.unbounded_send(Ok(bytes))
    };
    sent.expect("the talk listens to it");
    for _ in 0..2 {
        // Some of it is under way, and how much depends on the seed.
        desk.cx.executor().tick();
    }
    let view = desk.desk.view.clone();
    view.update(desk.cx, |_, cx| {
        cx.emit(UserRequest::Pause);
        cx.emit(UserRequest::Resume);
    });
    desk.until("it listens again", |desk| desk.devices().are_open());
    desk.be_quiet_until("nobody is heard", |desk| {
        look(desk) == Some(LineLook::Listening)
    });
}

#[gpui::test]
async fn test_a_talk_sends_nothing_of_the_note_before_a_question(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    for ends_without in [true, false] {
        desk.start_aloud();
        desk.wait(30);
        assert_eq!(look(&mut desk), Some(LineLook::Listening));
        assert_eq!(desk.sessions(), 0, "nobody has asked anything");
        if ends_without {
            desk.ask_for(UserRequest::End);
            desk.everything_ends();
            assert_eq!(desk.sessions(), 0);
        }
    }

    // What was changed meanwhile goes with the first question.
    desk.change("slowly", "fast");
    desk.ask_aloud();
    assert_eq!((desk.sessions(), desk.questions()), (1, 1));
    let opening = text_of(&desk.session().opening.message);
    let (_, question) = desk.asked().pop().expect("it was asked");
    assert!(opening.contains("The plate cools"), "{opening}");
    let newest = format!("{opening}{question}");
    assert!(newest.contains("The plate cools fast."), "{newest}");
    desk.answer("It leaves there.\n");
    desk.listen_until_shown("It leaves there.");
    assert_eq!((desk.sessions(), desk.questions()), (1, 1));
}

#[gpui::test]
async fn test_ending_closes_everything(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    for ending in 0..4 {
        desk.start_aloud();
        desk.ask_aloud();
        desk.answer("It leaves there.\n");
        match ending {
            0 => desk.ask_for(UserRequest::End),
            1 => {
                set_user_settings(json!({ "disable_ai": true }), desk.cx);
                set_user_settings(json!({ "cursor_blink": false }), desk.cx);
            }
            2 => {
                desk.cx.update(|_, cx| crate::delete_all_talks(cx));
                draw(desk.cx);
            }
            _ => {
                desk.cx.update(|_, cx| {
                    cx.remove_global::<Voice>();
                });
            }
        }
        desk.everything_ends();
        assert_eq!(desk.programs(), ending + 1);
        assert_eq!(desk.devices().openings(), ending + 1);
    }
}

#[gpui::test]
async fn only_the_words_that_never_reached_the_partner_are_left(cx: &mut TestAppContext) {
    use suzuri_voice::talk::Input;
    let mut desk = Desk::aloud(cx).await;
    for (sent, more, left) in [
        (true, "Why is this? Stop listening.", None),
        (
            true,
            "Why is this? Okay. Stop listening.",
            Some("Not sent: Okay."),
        ),
        (
            false,
            "Why is this? Stop listening.",
            Some("Not sent: Why is this?"),
        ),
        (
            false,
            "Why is this? And this? Stop listening.",
            Some("Not sent: Why is this? And this?"),
        ),
    ] {
        let previous = desk.questions();
        desk.start_aloud();
        for (text, goes_on) in [("Why is this?", false), (more, true)] {
            desk.driver().update(desk.cx, |talk, cx| {
                talk.handle(Input::SpeechStarted, cx);
                talk.handle(
                    Input::Heard {
                        text: text.into(),
                        language: Language::English,
                        goes_on,
                    },
                    cx,
                );
            });
            if sent || goes_on {
                desk.wait(1);
            }
        }
        assert_eq!(desk.questions(), previous + usize::from(sent));
        assert!(!desk.is_talking());
        assert_eq!(desk.detail().as_deref(), left, "{more}");
        if left.is_some() {
            desk.press(NoticeAction::Copy);
        }
    }
}

impl Desk<'_> {
    fn half(&mut self, text: &str) {
        use suzuri_voice::talk::Input;
        self.driver().update(self.cx, |talk, cx| {
            talk.handle(Input::SpeechStarted, cx);
            talk.handle(Input::SpeechStarted, cx);
            talk.handle(
                Input::Heard {
                    text: text.into(),
                    language: Language::English,
                    goes_on: false,
                },
                cx,
            );
        });
        draw(self.cx);
        assert!(self.last_question().ends_with(text));
    }

    fn interrupt(&mut self) {
        self.half("Why is this?");
        super::place::stand(self, true);
        super::place::stand(self, false);
        self.wait_a_moment();
    }
}

#[gpui::test]
async fn escape_silences_the_voice_before_putting_away_unsent_words(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.write("Where does heat go?");
    desk.answer("It leaves there.\nThe air takes it.\nThat is all of it.\n");
    desk.listen_until_shown("It leaves there.");
    desk.interrupt();
    desk.listen_until_shown("The air takes it.");
    desk.escape();
    assert_ne!(desk.talk_state(), Some(State::Speaking));
    assert_eq!(desk.detail().as_deref(), Some("Not sent: Why is this?"));
    desk.escape();
    assert_eq!(desk.detail(), None);
}

#[gpui::test]
async fn copy_keeps_the_keyboard_when_another_notice_comes_or_goes(cx: &mut TestAppContext) {
    for change in ["quiet", "refused", "gone"] {
        let mut desk = Desk::aloud(cx).await;
        desk.cx.update(|_, cx| {
            let keys = settings::KeymapFile::load_asset_allow_partial_failure(
                settings::DEFAULT_KEYMAP_PATH,
                cx,
            );
            cx.bind_keys(keys.expect("the keymap is read"));
        });
        let note = desk.note.clone();
        let text = |desk: &mut Desk| note.read_with(desk.cx, |note, cx| note.text(cx));
        let before = text(&mut desk);
        desk.start_aloud();
        desk.interrupt();
        if change == "gone" {
            desk.ask_for(UserRequest::Quiet(true));
        }
        desk.cx
            .update(|window, cx| window.focus(&note.focus_handle(cx), cx));
        draw(desk.cx);
        desk.cx.simulate_keystrokes("f6");
        match change {
            "refused" => {
                let devices = desk.devices();
                *lock(&devices.0.refused) = true;
                let mut lost = lock(&devices.0.lose_microphone).take().unwrap();
                lost(SoundProblem::NoMicrophone);
                desk.until("the other button appears", |desk| {
                    desk.cx.debug_bounds("Write instead").is_some()
                });
            }
            "quiet" => desk.ask_for(UserRequest::Quiet(true)),
            _ => desk.wait(9),
        }
        draw(desk.cx);
        desk.cx.simulate_keystrokes("enter");
        desk.wait_a_moment();
        assert_eq!(text(&mut desk), before, "{change}");
        assert!(desk.cx.debug_bounds(FIELD).is_none());
        assert_eq!(
            desk.cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("Why is this?"),
            "{change}"
        );
        assert!(desk.cx.debug_bounds("unsent-text").is_none());
        desk.cx.update(|window, _| window.remove_window());
    }
}

#[gpui::test]
async fn unsent_fits_in_a_narrow_column(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.cx
        .simulate_resize(gpui::size(gpui::px(360.), gpui::px(500.)));
    desk.start_aloud();
    desk.interrupt();
    let copy = desk.cx.debug_bounds("Copy").unwrap();
    let words = desk.cx.debug_bounds("unsent-text").unwrap();
    assert!(copy.right() <= words.right(), "{copy:?} beside {words:?}");
}

#[gpui::test]
async fn what_remains_of_an_interrupted_question(cx: &mut TestAppContext) {
    use super::place::stand;
    use Between::*;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Between {
        Speaking,
        Written,
        AnswerWhileAway,
        Refused,
        Offline,
        SignedOut,
        More,
        Again,
        EndAway,
        Timeout,
        EndBack,
        EndCopy,
        EndAgain,
        Closed,
        Disabled,
        EndWrite,
        Call,
        Longer,
        EndKey,
        EndVoice,
        Command,
        Copy,
        Dismiss,
        Asked,
        Other,
        OtherNote,
        RefusedOnOtherNote,
    }

    let mut wrong = Vec::new();
    for case in [
        Speaking,
        Written,
        AnswerWhileAway,
        Refused,
        Offline,
        SignedOut,
        More,
        Again,
        EndAway,
        Timeout,
        EndBack,
        EndCopy,
        EndAgain,
        Closed,
        Disabled,
        EndWrite,
        Call,
        Longer,
        EndKey,
        EndVoice,
        Command,
        Copy,
        Dismiss,
        Asked,
        Other,
        OtherNote,
        RefusedOnOtherNote,
    ] {
        let mut desk = Desk::aloud(cx).await;
        let call = desk.have_calls();
        desk.start_aloud();
        if matches!(case, Written | AnswerWhileAway) {
            desk.ask_for(UserRequest::Quiet(true));
        }
        if matches!(
            case,
            Speaking | Written | AnswerWhileAway | Offline | SignedOut
        ) {
            desk.write("Where does heat go?");
        }
        if matches!(case, Speaking | Written) {
            desk.answer("It leaves there.\nThe air takes it.\nThat is all of it.\n");
            if case == Speaking {
                desk.listen_until_shown("It leaves there.");
            }
        }
        let question = "Why is this?";
        desk.half(if case == Command {
            "Stop listening."
        } else {
            question
        });
        let asked = desk.questions();
        if case == EndKey {
            desk.ask_for(UserRequest::End);
        } else {
            stand(&mut desk, true);
            assert!(desk.cx.debug_bounds("unsent-text").is_none());
            match case {
                EndAway => desk.ask_for(UserRequest::End),
                Timeout => desk.wait(601),
                AnswerWhileAway => desk.answer("Into the air.\n"),
                Refused => *lock(&desk.devices().0.refused) = true,
                Offline => desk.fail(Problem::Offline),
                SignedOut => desk.fail(Problem::SignedOut),
                _ => {}
            }
            stand(&mut desk, false);
            desk.wait_a_moment();
        }
        match case {
            Refused => desk.until("the microphone is refused", |desk| {
                desk.notice().is_some_and(|s| s.contains("microphone"))
            }),
            Speaking => desk.listen_until_shown("The air takes it."),
            More | Again => {
                if case == More {
                    desk.half("And the plate?");
                }
                stand(&mut desk, true);
                stand(&mut desk, false);
            }
            EndBack | EndCopy | EndAgain | EndWrite => {
                desk.ask_for(UserRequest::End);
                desk.wait_a_moment();
                match case {
                    EndCopy => desk.press(NoticeAction::Copy),
                    EndAgain => desk.start_aloud(),
                    EndWrite => desk.write("What is its area?"),
                    _ => {}
                }
            }
            Closed => {
                let pane = desk.active_pane();
                desk.close_tab(&pane).await;
                desk.note = desk.desk.open("Cooling.md", desk.cx).await;
            }
            Disabled => {
                set_user_settings(json!({ "disable_ai": true }), desk.cx);
                desk.wait(1);
                set_user_settings(json!({ "disable_ai": false }), desk.cx);
            }
            Call => {
                call.set(true);
                desk.wait(3);
                call.set(false);
            }
            Longer => desk.write("Why is this? I mean the beam."),
            EndVoice => {
                lock(&desk.outside.borrow().speech.understanding).text = Some("Stop listening.");
                desk.speak_a_sentence();
                desk.be_quiet_until("the talk ends", |desk| !desk.is_talking());
            }
            Copy => desk.press(NoticeAction::Copy),
            Dismiss => desk.escape(),
            Asked => desk.write(question),
            Other => desk.write("What is its area?"),
            OtherNote | RefusedOnOtherNote => {
                let refused = case == RefusedOnOtherNote;
                desk.ask_for(UserRequest::End);
                desk.note = desk.desk.open("Other.md", desk.cx).await;
                if refused {
                    desk.cx.dispatch_action(suzuri_evening::GoodNight);
                    draw(desk.cx);
                    desk.start(StartedBy::Voice);
                    desk.wait_a_moment();
                    assert_eq!(
                        desk.notice().as_deref(),
                        Some("No help under the Good Night sheet.")
                    );
                    desk.cx.dispatch_action(suzuri_evening::GoodNight);
                    desk.wait_a_moment();
                } else {
                    desk.start_aloud();
                }
                assert!(desk.cx.debug_bounds("unsent-text").is_none(), "{case:?}");
                desk.note = desk.desk.open("Cooling.md", desk.cx).await;
                desk.wait_a_moment();
                assert!(desk.cx.debug_bounds("unsent-text").is_some(), "{case:?}");
                desk.start_aloud();
            }
            _ => {}
        }
        desk.wait(9);
        let expected = match case {
            Command | Copy | EndCopy | Dismiss | Asked | Longer | Closed | Disabled => None,
            More => Some("Not sent: Why is this? And the plate?"),
            _ => Some("Not sent: Why is this?"),
        };
        let visible = desk.cx.debug_bounds("unsent-text").is_some();
        let detail = desk.detail();
        if case == Refused {
            assert!(desk.notice().is_some_and(|s| s.contains("microphone")));
            assert!(desk.cx.debug_bounds("Write instead").is_some());
        }
        if matches!(case, Copy | EndCopy) {
            assert_eq!(
                desk.cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some(question)
            );
        }
        if visible != expected.is_some() || detail.as_deref() != expected {
            wrong.push((case, visible, detail));
        }
        if case != Offline {
            assert_eq!(
                desk.questions(),
                asked + usize::from(matches!(case, Asked | Longer | EndWrite | Other)),
                "{case:?}"
            );
        }
        desk.cx.update(|window, _| window.remove_window());
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[gpui::test]
async fn the_words_that_were_not_sent_wait_under_the_field_and_other_tools(
    cx: &mut TestAppContext,
) {
    let mut desk = Desk::aloud(cx).await;
    let understanding = desk.outside.borrow().speech.understanding.clone();
    desk.start_aloud();
    lock(&understanding).text = Some("The load is ten. Stop listening.");
    desk.speak_a_sentence();
    desk.be_quiet_until("the talk ends", |desk| !desk.is_talking());
    let left = desk.detail();
    assert_eq!(left.as_deref(), Some("Not sent: The load is ten."));

    desk.cx.dispatch_action(crate::WriteQuestion);
    draw(desk.cx);
    desk.cx.simulate_input("Why?");
    assert_eq!(desk.draft(), "Why?");
    assert_eq!(desk.detail(), left);

    // The words are on the page again when the field has gone.
    desk.cx.dispatch_action(menu::Cancel);
    desk.wait_a_moment();
    assert!(desk.cx.debug_bounds("unsent-text").is_some());

    super::place::stand(&mut desk, true);
    assert!(desk.cx.debug_bounds("unsent-text").is_none());
    super::place::stand(&mut desk, false);
    desk.wait_a_moment();
    assert_eq!(desk.detail(), left);
    assert!(desk.cx.debug_bounds("unsent-text").is_some());
}

#[gpui::test]
async fn test_saying_goodbye_closes_the_microphone_and_keeps_the_talk(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    let understanding = desk.outside.borrow().speech.understanding.clone();
    let sentence = "The heat goes through the plate and leaves on both of its faces at once.";
    for (moment, kept) in [
        (State::Listening, 1),
        // Nothing of an answer was heard, so there is nothing more to keep.
        (State::Thinking, 1),
        (State::Speaking, 2),
    ] {
        lock(&understanding).text = None;
        desk.start_aloud();
        desk.ask_aloud();
        match moment {
            State::Listening => {
                desk.answer("It leaves there.\n");
                desk.listen_until_shown("It leaves there.");
                desk.be_quiet_until("it listens again", |desk| {
                    desk.talk_state() == Some(State::Listening)
                });
            }
            State::Speaking => {
                desk.answer(&format!("{sentence}\n"));
                desk.listen_until_shown(sentence);
            }
            _ => {}
        }
        assert_eq!(desk.talk_state(), Some(moment));

        lock(&understanding).text = Some("The load is ten. Ok, stop listening please.");
        desk.speak_a_sentence();
        desk.be_quiet_until("the talk ends", |desk| !desk.is_talking());
        assert_eq!(
            desk.detail().as_deref(),
            Some("Not sent: The load is ten. Ok,"),
            "{moment:?}"
        );
        desk.press(NoticeAction::Copy);
        desk.everything_ends();
        let stored = desk.stored("Cooling.md").expect("the talk is kept");
        assert_eq!(stored.turns.len(), kept, "{moment:?}");
    }
}

#[gpui::test]
async fn test_the_page_is_drawn_only_while_something_on_it_moves(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    // What was read is told first.
    desk.drawings_in(6.);
    assert_eq!(desk.notice(), None);
    assert_eq!(desk.talk_state(), Some(State::Listening));
    assert_eq!(desk.drawings_in(60.), 0, "it listens in silence");

    desk.ask_aloud();
    assert_eq!(desk.talk_state(), Some(State::Thinking));
    let passes = (THINKING_PASS * THINKING_PASSES).as_secs_f32();
    let drawings = desk.drawings_in(passes);
    let frames = (passes * 50.) as usize;
    assert!(drawings >= frames * 9 / 10, "{drawings} of {frames}");
    desk.drawings_in(0.5);
    assert_eq!(desk.drawings_in(15.), 0, "the line has come to rest");
    assert_eq!(desk.talk_state(), Some(State::Thinking));

    desk.answer("Because.\n");
    desk.listen_until_shown("Because.");
    desk.be_quiet_until("it was said", |desk| {
        desk.talk_state() == Some(State::Listening)
    });
    desk.drawings_in(8.);
    assert_eq!(desk.drawings_in(60.), 0, "it listens again");
}

#[gpui::test]
async fn the_opening_is_current_when_the_student_speaks(cx: &mut TestAppContext) {
    let mut desk = Desk::aloud(cx).await;
    desk.start_aloud();
    desk.wait(3);
    desk.change("slowly", "quickly");
    desk.ask_aloud();
    let opening = text_of(&desk.session().opening.message);
    assert!(
        !opening.contains("slowly") && opening.contains("quickly"),
        "{opening}"
    );
    assert_eq!(desk.questions(), 1);
}
