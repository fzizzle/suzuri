//! What the speech program does with the messages it gets. The engines are
//! traits, so all of this is tested without a speech library.

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    io::{ErrorKind, Read, Write},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Instant,
};

use anyhow::{Context as _, Result, anyhow, bail};

use crate::{
    endpoint::{Endpoint, Endpointer, Guess, language_can_change, language_heard, samples},
    protocol::{
        Component, Decoder, FRAME, FromHelper, Language, PROTOCOL, PieceId, RATE, Reply, Request,
        Start, ToHelper, UtteranceId, encode_from_helper,
    },
};

/// Tells whether someone speaks.
pub trait Activity: Send {
    /// How likely this frame of `FRAME` samples holds speech.
    fn probability(&mut self, frame: &[f32]) -> Result<f32>;
}

/// Turns a clip into text. An error counts as nothing understood, and only an
/// `EngineGone` or several errors in a row are told to the app. What was said
/// must not stand in the error.
pub trait Recogniser: Send {
    fn text(&mut self, audio: &[f32], language: Language) -> Result<String>;
}

pub trait LanguageGuesser: Send {
    fn guess(&mut self, audio: &[f32]) -> Result<Guess>;
}

/// Speaks one text. `on_sound` gets samples and their rate, and answers
/// whether to go on. What is spoken must not stand in the error.
pub trait Voice: Send {
    fn speak(&mut self, text: &str, on_sound: &mut dyn FnMut(&[f32], u32) -> bool) -> Result<()>;
}

pub struct Engines {
    pub name: &'static str,
    pub activity: Box<dyn Activity>,
    pub recogniser: Box<dyn Recogniser>,
    pub guesser: Option<Box<dyn LanguageGuesser>>,
    pub voices: HashMap<Language, Box<dyn Voice>>,
}

/// The error of an engine that will not work again, whatever it gets next.
#[derive(Debug)]
pub struct EngineGone(pub String);

impl std::fmt::Display for EngineGone {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for EngineGone {}

/// So many errors in a row are not about the clip any more.
const ERRORS_UNTIL_GONE: u32 = 3;
/// Samples in one message of voice. A hush is looked for between two of them.
const VOICE_CHUNK: usize = 4_096;
/// Quieter samples at the start of a voice are the silence it begins with.
const VOICE_BEGINS_AT: f32 = 0.006;
const KEPT_BEFORE_VOICE_MS: usize = 15;
/// Between two clips that are recognised as one.
const SILENCE_BETWEEN_CLIPS_MS: u32 = 200;

/// Answers messages until the input closes or `Quit` arrives, and does not
/// wait for work that is still going on then.
pub fn run(
    input: impl Read,
    output: impl Write + Send + 'static,
    load: impl FnOnce(&Start) -> Result<Engines>,
) -> Result<()> {
    let mut input = Input::new(input);
    let start = match input.next()? {
        None | Some(ToHelper::Request(Request::Quit)) => return Ok(()),
        Some(ToHelper::Request(Request::Start(start))) => start,
        Some(_) => bail!("a message came before the start"),
    };

    let loading = Instant::now();
    let mut engines = load(&start).context("loading the speech engines")?;
    warm_up(&mut engines, start.language);
    let shared = Arc::new(Shared {
        output: Mutex::new(Box::new(output)),
        heavy_work: Mutex::new(()),
        hearing: Mutex::new(Hearing {
            longest: samples(start.endpoint.longest_ms),
            ..Hearing::default()
        }),
        first_wanted_piece: AtomicU64::new(0),
        closing: AtomicBool::new(false),
    });
    shared.reply(Reply::Ready {
        protocol: PROTOCOL,
        engines: engines.name.into(),
        load_ms: milliseconds_since(loading),
    })?;

    let (sounds, sounds_to_hear) = mpsc::channel();
    let (clips, clips_to_recognise) = mpsc::channel();
    let (pieces, pieces_to_speak) = mpsc::channel();
    let listener = Listener {
        shared: shared.clone(),
        activity: engines.activity,
        endpointer: Endpointer::new(start.endpoint),
        clips: clips.clone(),
        utterance: 0,
        errors: Errors::default(),
    };
    let recognition = Recognition {
        shared: shared.clone(),
        recogniser: engines.recogniser,
        guesser: engines.guesser,
        language: start.language,
        early: None,
        recogniser_errors: Errors::default(),
        guesser_errors: Errors::default(),
    };
    let speaker = Speaker {
        shared: shared.clone(),
        voices: engines.voices,
        gains: start
            .voices
            .iter()
            .map(|voice| (voice.language, 10_f32.powf(voice.gain_decibels / 20.0)))
            .collect(),
    };
    spawn("listen", move || listener.run(sounds_to_hear))?;
    spawn("recognise", move || recognition.run(clips_to_recognise))?;
    spawn("speak", move || speaker.run(pieces_to_speak))?;

    let result = pass_on(&mut input, &shared, &sounds, &clips, &pieces);
    shared.closing.store(true, Ordering::SeqCst);
    result
}

fn pass_on(
    input: &mut Input<impl Read>,
    shared: &Shared,
    sounds: &Sender<ToHear>,
    clips: &Sender<ToRecognise>,
    pieces: &Sender<ToSay>,
) -> Result<()> {
    while let Some(message) = input.next()? {
        let passed_on = match message {
            ToHelper::Sound { own_voice, samples } => {
                sounds.send(ToHear::Sound { own_voice, samples }).is_ok()
            }
            ToHelper::Request(Request::FinishHearing) => sounds.send(ToHear::Finish).is_ok(),
            ToHelper::Request(Request::StopHearing) => sounds.send(ToHear::Stop).is_ok(),
            ToHelper::Request(Request::HearIn { language }) => {
                clips.send(ToRecognise::ChangeLanguage(language)).is_ok()
            }
            ToHelper::Request(Request::Say {
                piece,
                text,
                language,
            }) => pieces
                .send(ToSay {
                    piece,
                    text,
                    language,
                })
                .is_ok(),
            ToHelper::Request(Request::Hush { through }) => {
                shared
                    .first_wanted_piece
                    .fetch_max(through.saturating_add(1), Ordering::SeqCst);
                true
            }
            ToHelper::Request(Request::GoesOn { utterance }) => {
                lock(&shared.hearing).goes_on(utterance);
                true
            }
            ToHelper::Request(Request::Quit) => return Ok(()),
            ToHelper::Request(Request::Start(_)) => bail!("started twice"),
        };
        if !passed_on {
            bail!("a part of the speech program has stopped");
        }
    }
    Ok(())
}

struct Input<R> {
    source: R,
    decoder: Decoder,
    buffer: Vec<u8>,
}

impl<R: Read> Input<R> {
    fn new(source: R) -> Self {
        Self {
            source,
            decoder: Decoder::new(),
            buffer: vec![0; 64 * 1024],
        }
    }

    /// `None` once the input is closed.
    fn next(&mut self) -> Result<Option<ToHelper>> {
        loop {
            if let Some(message) = self.decoder.next_to_helper()? {
                return Ok(Some(message));
            }
            match self.source.read(&mut self.buffer) {
                Ok(0) => return Ok(None),
                Ok(length) => self
                    .decoder
                    .push(self.buffer.get(..length).unwrap_or_default()),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error).context("reading from the app"),
            }
        }
    }
}

/// The first use of an engine is slow. An error is no reason to stop here,
/// because silence is an odd clip; one that stays shows with the first question.
fn warm_up(engines: &mut Engines, language: Language) {
    fn log_error<T>(engine: &str, result: Result<T>) {
        if let Err(error) = result {
            log::warn!("{engine} failed before the first question: {error:#}");
        }
    }
    let silence = vec![0.0; RATE as usize];
    log_error("activity", engines.activity.probability(&silence[..FRAME]));
    log_error("recogniser", engines.recogniser.text(&silence, language));
    if let Some(guesser) = &mut engines.guesser {
        log_error("language guess", guesser.guess(&silence));
    }
    for voice in engines.voices.values_mut() {
        log_error("voice", voice.speak("ok", &mut |_, _| true));
    }
}

fn spawn(name: &'static str, work: impl FnOnce() -> Result<()> + Send + 'static) -> Result<()> {
    thread::Builder::new().name(name.into()).spawn(move || {
        if let Err(error) = work() {
            log::error!("{name} has stopped: {error:#}");
        }
    })?;
    Ok(())
}

struct Shared {
    output: Mutex<Box<dyn Write + Send>>,
    /// Held while recognising and while speaking, so the two never compute at
    /// the same time.
    heavy_work: Mutex<()>,
    /// Never held while something is written or computed.
    hearing: Mutex<Hearing>,
    first_wanted_piece: AtomicU64,
    closing: AtomicBool,
}

impl Shared {
    fn send(&self, message: &FromHelper) -> Result<()> {
        write_message(&mut **lock(&self.output), message)
    }

    fn reply(&self, reply: Reply) -> Result<()> {
        self.send(&FromHelper::Reply(reply))
    }

    fn reply_failed(&self, component: Component, error: &anyhow::Error) -> Result<()> {
        self.reply(failed(component, error))
    }

    fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    fn wants_clip(&self, clip: &Clip) -> bool {
        !self.is_closing() && lock(&self.hearing).round == clip.round
    }

    fn wants_piece(&self, piece: PieceId) -> bool {
        !self.is_closing() && piece >= self.first_wanted_piece.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
struct Hearing {
    /// Goes up with every `StopHearing`. A clip of an earlier round is dropped.
    round: u64,
    last_started: UtteranceId,
    /// The last one that is answered or forgotten.
    last_done: UtteranceId,
    /// Those that go on from the one before them.
    going_on: BTreeSet<UtteranceId>,
    /// What the next clip could go on from: the sound of the last text.
    kept: Option<ClipSound>,
    /// In samples.
    longest: usize,
}

impl Hearing {
    fn goes_on(&mut self, utterance: UtteranceId) {
        if utterance > self.last_done && utterance <= self.last_started {
            self.going_on.insert(utterance);
        }
    }

    fn stop(&mut self) {
        self.round += 1;
        self.last_done = self.last_started;
        self.going_on.clear();
        self.kept = None;
    }

    /// The sound this clip goes on from.
    fn before(&self, clip: &Clip) -> Option<&ClipSound> {
        let kept = self.kept.as_ref()?;
        let together =
            kept.samples.len() + samples(SILENCE_BETWEEN_CLIPS_MS) + clip.sound.samples.len();
        let goes_on = self.going_on.contains(&clip.utterance)
            && !clip.sound.samples.is_empty()
            && together <= self.longest;
        goes_on.then_some(kept)
    }

    fn heard(&mut self, clip: Clip, understood: &Understood) {
        self.last_done = clip.utterance;
        self.going_on.remove(&clip.utterance);
        // After a cough, or a clip that was not understood, the student can
        // still go on from the question before it.
        if understood.text().is_empty() {
            return;
        }
        match &mut self.kept {
            Some(kept) if understood.goes_on => kept.append(&clip.sound),
            kept => *kept = Some(clip.sound),
        }
    }
}

fn failed(component: Component, error: &anyhow::Error) -> Reply {
    Reply::Failed {
        component,
        message: format!("{error:#}"),
    }
}

fn write_message(output: &mut dyn Write, message: &FromHelper) -> Result<()> {
    output
        .write_all(&encode_from_helper(message)?)
        .and_then(|()| output.flush())
        .context("writing to the app")
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn milliseconds_since(start: Instant) -> u32 {
    u32::try_from(start.elapsed().as_millis()).unwrap_or(u32::MAX)
}

/// Decides when the errors of an engine are worth telling the app, which is
/// once for each time it breaks.
#[derive(Default)]
struct Errors {
    in_a_row: u32,
    told: bool,
}

impl Errors {
    fn worked(&mut self) {
        *self = Self::default();
    }

    fn is_news(&mut self, error: &anyhow::Error) -> bool {
        self.in_a_row = self.in_a_row.saturating_add(1);
        let gone = self.in_a_row >= ERRORS_UNTIL_GONE || error.is::<EngineGone>();
        let news = gone && !self.told;
        self.told |= gone;
        news
    }
}

enum ToHear {
    Sound { own_voice: bool, samples: Vec<i16> },
    Stop,
    Finish,
}

enum ToRecognise {
    Clip(Clip),
    ChangeLanguage(Language),
    ForgetPrevious,
}

struct Clip {
    round: u64,
    utterance: UtteranceId,
    sound: ClipSound,
    /// Otherwise speech may still go on, and its text is only made to have it
    /// ready.
    is_over: bool,
}

impl Clip {
    fn is_same_speech(&self, utterance: UtteranceId, speech_ms: u32) -> bool {
        self.utterance == utterance && self.sound.speech_ms == speech_ms
    }
}

#[derive(Clone)]
struct ClipSound {
    /// Empty when there was too little speech.
    samples: Vec<f32>,
    speech_ms: u32,
}

impl ClipSound {
    fn append(&mut self, next: &Self) {
        let silence = samples(SILENCE_BETWEEN_CLIPS_MS);
        self.samples.resize(self.samples.len() + silence, 0.0);
        self.samples.extend_from_slice(&next.samples);
        self.speech_ms += next.speech_ms;
    }
}

struct ToSay {
    piece: PieceId,
    text: String,
    language: Language,
}

struct Listener {
    shared: Arc<Shared>,
    activity: Box<dyn Activity>,
    endpointer: Endpointer,
    clips: Sender<ToRecognise>,
    utterance: UtteranceId,
    errors: Errors,
}

impl Listener {
    fn run(mut self, sounds: Receiver<ToHear>) -> Result<()> {
        let mut waiting = Vec::new();
        for sound in sounds {
            if self.shared.is_closing() {
                break;
            }
            match sound {
                ToHear::Sound { own_voice, samples } => {
                    waiting.extend(samples.iter().map(|sample| f32::from(*sample) / 32_768.0));
                    let frames = waiting.chunks_exact(FRAME);
                    let rest = frames.remainder().len();
                    for frame in frames {
                        self.hear(frame, own_voice)?;
                    }
                    waiting.drain(..waiting.len() - rest);
                }
                ToHear::Finish => {
                    waiting.clear();
                    if let Some(Endpoint::Ended { audio, speech_ms }) = self.endpointer.finish() {
                        self.recognise(audio, speech_ms, true)?;
                    }
                    // On the recogniser's queue, after the last clip can set kept.
                    self.clips
                        .send(ToRecognise::ForgetPrevious)
                        .map_err(|_| anyhow!("nobody recognises any more"))?;
                    self.shared.reply(Reply::HearingFinished)?;
                }
                ToHear::Stop => {
                    waiting.clear();
                    self.endpointer.forget();
                    // First, so that no `Heard` of an earlier clip can be
                    // written after this answer.
                    lock(&self.shared.hearing).stop();
                    self.shared.reply(Reply::HearingStopped)?;
                }
            }
        }
        Ok(())
    }

    fn hear(&mut self, frame: &[f32], own_voice: bool) -> Result<()> {
        let probability = match self.activity.probability(frame) {
            Ok(probability) => {
                self.errors.worked();
                probability
            }
            // Silence in its place lets a question that has begun end.
            Err(error) => {
                if self.errors.is_news(&error) {
                    self.shared.reply_failed(Component::Activity, &error)?;
                }
                0.0
            }
        };
        match self.endpointer.frame(frame, probability, own_voice) {
            None => Ok(()),
            Some(Endpoint::Started) => {
                self.utterance += 1;
                lock(&self.shared.hearing).last_started = self.utterance;
                self.shared.reply(Reply::SpeechStarted {
                    utterance: self.utterance,
                })
            }
            Some(Endpoint::Paused { audio, speech_ms }) => self.recognise(audio, speech_ms, false),
            Some(Endpoint::Ended { audio, speech_ms }) => self.recognise(audio, speech_ms, true),
        }
    }

    fn recognise(&self, samples: Vec<f32>, speech_ms: u32, is_over: bool) -> Result<()> {
        let round = lock(&self.shared.hearing).round;
        self.clips
            .send(ToRecognise::Clip(Clip {
                round,
                utterance: self.utterance,
                sound: ClipSound { samples, speech_ms },
                is_over,
            }))
            .map_err(|_| anyhow!("nobody recognises any more"))
    }
}

/// What came out of a clip. It counts only once it is told to the app.
struct Understood {
    text: Result<String>,
    language: Language,
    speech_ms: u32,
    recognise_ms: u32,
    goes_on: bool,
}

impl Understood {
    fn text(&self) -> &str {
        self.text.as_deref().unwrap_or_default()
    }
}

struct EarlyText {
    utterance: UtteranceId,
    speech_ms: u32,
    /// Whether the clip was to go on from the one before it.
    with_before: bool,
    understood: Understood,
}

struct Recognition {
    shared: Arc<Shared>,
    recogniser: Box<dyn Recogniser>,
    guesser: Option<Box<dyn LanguageGuesser>>,
    language: Language,
    early: Option<EarlyText>,
    recogniser_errors: Errors,
    guesser_errors: Errors,
}

impl Recognition {
    fn run(mut self, clips: Receiver<ToRecognise>) -> Result<()> {
        let mut waiting = VecDeque::new();
        while let Some(work) = waiting.pop_front().or_else(|| clips.recv().ok()) {
            if self.shared.is_closing() {
                break;
            }
            let clip = match work {
                ToRecognise::Clip(clip) => clip,
                ToRecognise::ForgetPrevious => {
                    lock(&self.shared.hearing).kept = None;
                    self.early = None;
                    continue;
                }
                ToRecognise::ChangeLanguage(language) => {
                    self.language = language;
                    self.early = None;
                    continue;
                }
            };
            waiting.extend(clips.try_iter());
            let is_outdated = !clip.is_over
                && waiting.iter().any(|later| match later {
                    ToRecognise::Clip(later) => {
                        !later.is_same_speech(clip.utterance, clip.sound.speech_ms)
                    }
                    ToRecognise::ChangeLanguage(_) | ToRecognise::ForgetPrevious => true,
                });
            if !is_outdated {
                self.hear(clip)?;
            }
        }
        Ok(())
    }

    fn hear(&mut self, clip: Clip) -> Result<()> {
        let shared = self.shared.clone();
        loop {
            let before = lock(&shared.hearing).before(&clip).cloned();
            let with_before = before.is_some();
            let early = self.early.take().filter(|early| {
                clip.is_same_speech(early.utterance, early.speech_ms)
                    && early.with_before == with_before
            });
            let understood = match early {
                Some(early) => early.understood,
                None => match self.understand(&clip, before)? {
                    Some(understood) => understood,
                    None => return Ok(()),
                },
            };
            if !clip.is_over {
                self.early = Some(EarlyText {
                    utterance: clip.utterance,
                    speech_ms: clip.sound.speech_ms,
                    with_before,
                    understood,
                });
                return Ok(());
            }

            // Looked at under the lock, so that it cannot be forgotten between
            // the look and the writing.
            let mut output = lock(&shared.output);
            let utterance = clip.utterance;
            {
                let mut hearing = lock(&shared.hearing);
                if shared.is_closing() || hearing.round != clip.round {
                    return Ok(());
                }
                // That it goes on may be told while it is being recognised.
                if hearing.before(&clip).is_some() != with_before {
                    continue;
                }
                hearing.heard(clip, &understood);
            }
            return self.answer(&mut **output, utterance, understood);
        }
    }

    fn answer(
        &mut self,
        output: &mut dyn Write,
        utterance: UtteranceId,
        understood: Understood,
    ) -> Result<()> {
        self.language = understood.language;
        let text = match understood.text {
            Ok(text) => text,
            Err(error) => {
                if self.recogniser_errors.is_news(&error) {
                    let failed = failed(Component::Recogniser, &error);
                    write_message(output, &FromHelper::Reply(failed))?;
                } else {
                    log::warn!("a clip was not understood: {error:#}");
                }
                String::new()
            }
        };
        let heard = Reply::Heard {
            utterance,
            text,
            language: understood.language,
            speech_ms: understood.speech_ms,
            recognise_ms: understood.recognise_ms,
            goes_on: understood.goes_on,
        };
        write_message(output, &FromHelper::Reply(heard))
    }

    /// `None` when the clip was forgotten meanwhile.
    fn understand(&mut self, clip: &Clip, before: Option<ClipSound>) -> Result<Option<Understood>> {
        if clip.sound.samples.is_empty() {
            return Ok(Some(Understood {
                text: Ok(String::new()),
                language: self.language,
                speech_ms: clip.sound.speech_ms,
                recognise_ms: 0,
                goes_on: false,
            }));
        }
        let shared = self.shared.clone();
        let _busy = lock(&shared.heavy_work);
        if !shared.wants_clip(clip) {
            return Ok(None);
        }
        let started = Instant::now();
        if let Some(mut together) = before {
            together.append(&clip.sound);
            let understood = self.recognise(&together, true, started)?;
            match &understood.text {
                Ok(text) if !text.is_empty() => return Ok(Some(understood)),
                Ok(_) => {}
                Err(error) => log::warn!("two clips were not understood as one: {error:#}"),
            }
        }
        self.recognise(&clip.sound, false, started).map(Some)
    }

    fn recognise(
        &mut self,
        sound: &ClipSound,
        goes_on: bool,
        started: Instant,
    ) -> Result<Understood> {
        let language = self.language_of(sound)?;
        let text = self.recogniser.text(&sound.samples, language);
        if text.is_ok() {
            self.recogniser_errors.worked();
        }
        Ok(Understood {
            text: text.map(|text| text.trim().to_string()),
            language,
            speech_ms: sound.speech_ms,
            recognise_ms: milliseconds_since(started),
            goes_on,
        })
    }

    fn language_of(&mut self, sound: &ClipSound) -> Result<Language> {
        let Some(guesser) = &mut self.guesser else {
            return Ok(self.language);
        };
        if !language_can_change(sound.speech_ms) {
            return Ok(self.language);
        }
        match guesser.guess(&sound.samples) {
            Ok(guess) => {
                self.guesser_errors.worked();
                return Ok(language_heard(self.language, sound.speech_ms, Some(guess)));
            }
            Err(error) if self.guesser_errors.is_news(&error) => {
                self.shared.reply_failed(Component::LanguageGuess, &error)?;
            }
            Err(error) => log::warn!("no guess of the language: {error:#}"),
        }
        Ok(self.language)
    }
}

struct Speaker {
    shared: Arc<Shared>,
    voices: HashMap<Language, Box<dyn Voice>>,
    gains: HashMap<Language, f32>,
}

impl Speaker {
    fn run(mut self, pieces: Receiver<ToSay>) -> Result<()> {
        let shared = self.shared.clone();
        for ToSay {
            piece,
            text,
            language,
        } in pieces
        {
            if shared.is_closing() {
                break;
            }
            // Speech libraries take the text as a C string, which ends at a NUL.
            let text = text.replace('\0', "");
            let mut first_sound_ms = None;
            if !text.trim().is_empty() {
                let _busy = lock(&shared.heavy_work);
                if !shared.wants_piece(piece) {
                    continue;
                }
                let mut sound = PieceSound {
                    shared: &shared,
                    piece,
                    gain: self.gains.get(&language).copied().unwrap_or(1.0),
                    started: Instant::now(),
                    first_sound_ms: None,
                    beginning: Vec::new(),
                    write_error: None,
                };
                let result = match self.voices.get_mut(&language) {
                    Some(voice) => {
                        voice.speak(&text, &mut |samples, rate| sound.add(samples, rate))
                    }
                    None => Err(anyhow!("there is no voice for '{}'", language.code())),
                };
                first_sound_ms = sound.first_sound_ms;
                if let Some(error) = sound.write_error {
                    return Err(error);
                }
                if let Err(error) = result
                    && shared.wants_piece(piece)
                {
                    shared.reply_failed(Component::Voice, &error)?;
                }
            }
            if shared.wants_piece(piece) {
                shared.reply(Reply::Spoken {
                    piece,
                    first_sound_ms: first_sound_ms.unwrap_or(0),
                })?;
            }
        }
        Ok(())
    }
}

/// Sends the sound of one piece as it is made, without the silence that the
/// voices begin with.
struct PieceSound<'a> {
    shared: &'a Shared,
    piece: PieceId,
    gain: f32,
    started: Instant,
    first_sound_ms: Option<u32>,
    /// The end of the silence, until the voice begins.
    beginning: Vec<f32>,
    write_error: Option<anyhow::Error>,
}

impl PieceSound<'_> {
    /// Whether the voice should go on.
    fn add(&mut self, samples: &[f32], rate: u32) -> bool {
        if self.first_sound_ms.is_some() {
            return self.send(samples, rate);
        }
        let mut beginning = std::mem::take(&mut self.beginning);
        beginning.extend_from_slice(samples);
        let kept = rate as usize * KEPT_BEFORE_VOICE_MS / 1_000;
        let begins_at = beginning
            .iter()
            .position(|sample| sample.abs() > VOICE_BEGINS_AT);
        beginning.drain(..begins_at.unwrap_or(beginning.len()).saturating_sub(kept));
        if begins_at.is_some() {
            self.first_sound_ms = Some(milliseconds_since(self.started));
            self.send(&beginning, rate)
        } else {
            self.beginning = beginning;
            self.shared.wants_piece(self.piece)
        }
    }

    fn send(&mut self, samples: &[f32], rate: u32) -> bool {
        for chunk in samples.chunks(VOICE_CHUNK) {
            if !self.shared.wants_piece(self.piece) {
                return false;
            }
            let voice = FromHelper::Voice {
                piece: self.piece,
                rate,
                samples: chunk
                    .iter()
                    .map(|sample| (sample * self.gain * 32_767.0) as i16)
                    .collect(),
            };
            if let Err(error) = self.shared.send(&voice) {
                self.write_error = Some(error);
                return false;
            }
        }
        self.shared.wants_piece(self.piece)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::PipeWriter,
        path::PathBuf,
        sync::atomic::AtomicUsize,
        thread::{JoinHandle, sleep},
        time::Duration,
    };

    use super::*;
    use crate::{
        protocol::{EndpointConfig, VoiceFile, encode_to_helper},
        stand_in::stand_in_engines,
    };

    // Only a test that fails waits this long.
    const PATIENCE: Duration = Duration::from_secs(10);

    struct Hears<F>(F);

    impl<F: FnMut(&[f32], Language) -> Result<String> + Send> Recogniser for Hears<F> {
        fn text(&mut self, audio: &[f32], language: Language) -> Result<String> {
            if audio.iter().all(|sample| *sample == 0.0) {
                return Ok(String::new());
            }
            (self.0)(audio, language)
        }
    }

    struct Speaks<F>(F);

    impl<F: FnMut(&str, &mut dyn FnMut(&[f32], u32) -> bool) -> Result<()> + Send> Voice for Speaks<F> {
        fn speak(
            &mut self,
            text: &str,
            on_sound: &mut dyn FnMut(&[f32], u32) -> bool,
        ) -> Result<()> {
            if text == "ok" {
                return Ok(());
            }
            (self.0)(text, on_sound)
        }
    }

    struct Guesses<F>(F);

    impl<F: FnMut(&[f32]) -> Guess + Send> LanguageGuesser for Guesses<F> {
        fn guess(&mut self, audio: &[f32]) -> Result<Guess> {
            Ok((self.0)(audio))
        }
    }

    struct BrokenActivity;

    impl Activity for BrokenActivity {
        fn probability(&mut self, _frame: &[f32]) -> Result<f32> {
            bail!("the model is gone")
        }
    }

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

    struct Program {
        input: Option<PipeWriter>,
        messages: Receiver<FromHelper>,
        server: Option<JoinHandle<Result<()>>>,
    }

    impl Program {
        /// The stand-in engines as `change` leaves them, ready to be asked.
        fn with(change: impl FnOnce(&mut Engines) + Send + 'static) -> Self {
            Self::started(start(), change)
        }

        fn started(start: Start, change: impl FnOnce(&mut Engines) + Send + 'static) -> Self {
            let (their_input, input) = std::io::pipe().unwrap();
            let (mut our_output, output) = std::io::pipe().unwrap();
            let server = thread::spawn(move || {
                run(their_input, output, |start| {
                    let mut engines = stand_in_engines(start)?;
                    change(&mut engines);
                    Ok(engines)
                })
            });
            let (sender, messages) = mpsc::channel();
            thread::spawn(move || {
                let mut decoder = Decoder::new();
                let mut buffer = [0; 4_096];
                loop {
                    let length = our_output.read(&mut buffer).unwrap();
                    if length == 0 {
                        break;
                    }
                    decoder.push(&buffer[..length]);
                    while let Some(message) = decoder.next_from_helper().unwrap() {
                        if sender.send(message).is_err() {
                            return;
                        }
                    }
                }
            });
            let mut program = Self {
                input: Some(input),
                messages,
                server: Some(server),
            };
            program.request(Request::Start(start));
            assert!(matches!(
                program.reply(),
                Reply::Ready {
                    protocol: PROTOCOL,
                    ..
                }
            ));
            program
        }

        fn send(&mut self, message: &ToHelper) {
            let bytes = encode_to_helper(message).unwrap();
            self.input.as_mut().unwrap().write_all(&bytes).unwrap();
        }

        fn request(&mut self, request: Request) {
            self.send(&ToHelper::Request(request));
        }

        fn say(&mut self, piece: PieceId, text: &str) {
            self.request(Request::Say {
                piece,
                text: text.into(),
                language: Language::English,
            });
        }

        fn sound(&mut self, milliseconds: usize, sample: i16) {
            // Not in whole frames, as a microphone could give it.
            for chunk in vec![sample; milliseconds * RATE as usize / 1_000].chunks(500) {
                self.send(&ToHelper::Sound {
                    own_voice: false,
                    samples: chunk.to_vec(),
                });
            }
        }

        fn speech(&mut self, milliseconds: usize) {
            self.sound(milliseconds, 8_000);
        }

        fn silence(&mut self, milliseconds: usize) {
            self.sound(milliseconds, 0);
        }

        fn question(&mut self, milliseconds: usize) {
            self.speech(milliseconds);
            self.silence(500);
        }

        fn message(&self) -> FromHelper {
            self.messages.recv_timeout(PATIENCE).unwrap()
        }

        #[track_caller]
        fn reply(&self) -> Reply {
            match self.message() {
                FromHelper::Reply(reply) => reply,
                FromHelper::Voice { piece, .. } => panic!("voice of piece {piece}"),
            }
        }

        /// The next `Heard`, after its `SpeechStarted`.
        #[track_caller]
        fn heard(&self) -> (UtteranceId, String, Language) {
            let Reply::SpeechStarted { utterance: started } = self.reply() else {
                panic!("no start");
            };
            match self.reply() {
                Reply::Heard {
                    utterance,
                    text,
                    language,
                    ..
                } => {
                    assert_eq!(utterance, started);
                    (utterance, text, language)
                }
                other => panic!("{other:?} in place of what was heard"),
            }
        }

        /// The voice of each piece until `last` is spoken, and the pieces spoken.
        fn spoken_until(&self, last: PieceId) -> (HashMap<PieceId, Vec<i16>>, Vec<PieceId>) {
            let mut voices = HashMap::<_, Vec<_>>::new();
            let mut spoken = Vec::new();
            while spoken.last() != Some(&last) {
                match self.message() {
                    FromHelper::Voice { piece, samples, .. } => {
                        voices.entry(piece).or_default().extend(samples)
                    }
                    FromHelper::Reply(Reply::Spoken { piece, .. }) => spoken.push(piece),
                    FromHelper::Reply(other) => panic!("{other:?} in place of a voice"),
                }
            }
            (voices, spoken)
        }

        /// Returns once everything sent so far has been read.
        fn stop_hearing(&mut self) {
            self.request(Request::StopHearing);
            assert_eq!(self.reply(), Reply::HearingStopped);
        }

        fn close(mut self) -> Result<()> {
            self.input = None;
            self.server.take().unwrap().join().unwrap()
        }
    }

    #[test]
    fn test_speech_becomes_one_heard() {
        let mut program = Program::with(|_| {});
        program.question(1_000);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 1 });
        let Reply::Heard {
            utterance,
            text,
            language,
            speech_ms,
            ..
        } = program.reply()
        else {
            panic!("nothing heard");
        };
        assert_eq!(utterance, 1);
        assert_eq!(text, "heard 1.2 seconds");
        assert_eq!(language, Language::English);
        assert_eq!(speech_ms, 1_024);
        program.stop_hearing();
        program.close().unwrap();
    }

    #[test]
    fn test_a_cough_is_heard_as_nothing() {
        let mut program = Program::with(|_| {});
        program.question(150);
        assert_eq!(program.heard(), (1, String::new(), Language::English));
        program.question(1_000);
        assert_eq!(program.heard().0, 2);
    }

    #[test]
    fn test_a_failing_recogniser_still_answers() {
        let mut program = Program::with(|engines| {
            engines.recogniser = Box::new(Hears(|_: &[f32], _| {
                Err(EngineGone("the model is gone".into()).into())
            }));
        });
        program.question(1_000);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 1 });
        assert_eq!(
            program.reply(),
            Reply::Failed {
                component: Component::Recogniser,
                message: "the model is gone".into()
            }
        );
        assert!(
            matches!(program.reply(), Reply::Heard { utterance: 1, text, .. } if text.is_empty())
        );
        program.question(1_000);
        assert_eq!(program.heard(), (2, String::new(), Language::English));
    }

    #[test]
    fn test_a_clip_that_gets_stuck_is_not_a_failure() {
        let mut clips = 0;
        let mut program = Program::with(move |engines| {
            engines.recogniser = Box::new(Hears(move |_: &[f32], _| {
                clips += 1;
                if clips == 3 {
                    return Ok(" understood\n".into());
                }
                bail!("the text has no end")
            }));
        });
        for text in ["", "", "understood", "", ""] {
            program.question(1_000);
            assert_eq!(program.heard().1, text);
        }
        program.question(1_000);
        assert!(matches!(program.reply(), Reply::SpeechStarted { .. }));
        assert!(
            matches!(
                program.reply(),
                Reply::Failed {
                    component: Component::Recogniser,
                    ..
                }
            ),
            "three errors in a row are not about the clip"
        );
        assert!(matches!(program.reply(), Reply::Heard { text, .. } if text.is_empty()));
    }

    #[test]
    fn test_a_broken_activity_is_told_once() {
        let mut program = Program::with(|engines| engines.activity = Box::new(BrokenActivity));
        program.question(1_000);
        assert_eq!(
            program.reply(),
            Reply::Failed {
                component: Component::Activity,
                message: "the model is gone".into()
            }
        );
        program.stop_hearing();
    }

    #[test]
    fn test_listening_goes_on_while_recognising() {
        let (go_on, wait) = mpsc::channel::<()>();
        let mut program = Program::with(move |engines| {
            engines.recogniser = Box::new(Hears(move |_: &[f32], _| {
                wait.recv()?;
                Ok("understood".into())
            }));
        });
        program.question(1_000);
        program.question(1_000);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 1 });
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 2 });
        for number in 1..=2 {
            go_on.send(()).unwrap();
            assert!(
                matches!(program.reply(), Reply::Heard { utterance, .. } if utterance == number)
            );
        }
    }

    #[test]
    fn test_hush_drops_what_waits() {
        let (go_on, wait) = mpsc::channel::<()>();
        let mut program = Program::with(move |engines| {
            let voice = Speaks(
                move |_: &str, on_sound: &mut dyn FnMut(&[f32], u32) -> bool| {
                    wait.recv()?;
                    on_sound(&[0.5; 100], RATE);
                    Ok(())
                },
            );
            engines.voices.insert(Language::English, Box::new(voice));
        });
        for piece in 1..=3 {
            program.say(piece, "text");
        }
        program.request(Request::Hush { through: 3 });
        program.stop_hearing();
        program.say(4, "text");
        go_on.send(()).unwrap();
        // Whether piece 1 had begun is up to the threads; then it takes one turn.
        go_on.send(()).unwrap();
        let (voices, spoken) = program.spoken_until(4);
        assert_eq!(voices.keys().collect::<Vec<_>>(), [&4]);
        assert_eq!(spoken, [4]);
    }

    #[test]
    fn test_hush_stops_a_piece_in_the_middle() {
        let (go_on, wait) = mpsc::channel::<()>();
        let chunks = Arc::new(AtomicUsize::new(0));
        let mut program = Program::with({
            let chunks = chunks.clone();
            move |engines| {
                let voice = Speaks(
                    move |text: &str, on_sound: &mut dyn FnMut(&[f32], u32) -> bool| {
                        for _ in 0..100 {
                            chunks.fetch_add(1, Ordering::SeqCst);
                            if !on_sound(&[0.5; 100], RATE) {
                                break;
                            }
                            if text == "long" {
                                wait.recv()?;
                            }
                        }
                        Ok(())
                    },
                );
                engines.voices.insert(Language::English, Box::new(voice));
            }
        });
        program.say(1, "long");
        assert!(matches!(
            program.message(),
            FromHelper::Voice { piece: 1, .. }
        ));
        program.request(Request::Hush { through: 1 });
        program.stop_hearing();
        go_on.send(()).unwrap();
        program.say(2, "short");
        let (voices, spoken) = program.spoken_until(2);
        assert_eq!(voices.keys().collect::<Vec<_>>(), [&2]);
        assert_eq!(spoken, [2]);
        // The hush can be there already when the voice comes back from the first.
        let of_long = chunks.load(Ordering::SeqCst) - 100;
        assert!((1..=2).contains(&of_long), "{of_long} chunks");
    }

    #[test]
    fn test_a_piece_may_have_the_number_zero() {
        let mut program = Program::with(|_| {});
        program.say(0, "text");
        assert_eq!(program.spoken_until(0).1, [0]);
    }

    #[test]
    fn test_recogniser_and_voice_never_work_together() {
        let busy = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let work = {
            let most = most.clone();
            move || {
                most.fetch_max(busy.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                sleep(Duration::from_millis(5));
                busy.fetch_sub(1, Ordering::SeqCst);
            }
        };
        let mut program = Program::with(move |engines| {
            let work_of_voice = work.clone();
            engines.recogniser = Box::new(Hears(move |_: &[f32], _| {
                work();
                Ok("understood".into())
            }));
            let voice = Speaks(move |_: &str, _: &mut dyn FnMut(&[f32], u32) -> bool| {
                work_of_voice();
                Ok(())
            });
            engines.voices.insert(Language::English, Box::new(voice));
        });
        for piece in 0..10 {
            program.say(piece, "text");
            program.question(500);
        }
        let (mut spoken, mut heard) = (0, 0);
        while spoken < 10 || heard < 10 {
            match program.reply() {
                Reply::Spoken { .. } => spoken += 1,
                Reply::Heard { .. } => heard += 1,
                _ => {}
            }
        }
        assert_eq!(most.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn test_empty_text_and_nul_characters() {
        let (texts, spoken_texts) = mpsc::channel();
        let mut program = Program::with(move |engines| {
            let voice = Speaks(move |text: &str, _: &mut dyn FnMut(&[f32], u32) -> bool| {
                texts.send(text.to_string())?;
                Ok(())
            });
            engines.voices.insert(Language::English, Box::new(voice));
        });
        for (piece, text) in [(1, ""), (2, "\0"), (3, "a\0b")] {
            program.say(piece, text);
        }
        assert_eq!(program.spoken_until(3).1, [1, 2, 3]);
        assert_eq!(spoken_texts.try_iter().collect::<Vec<_>>(), ["ab"]);
    }

    #[test]
    fn test_a_failing_voice_still_answers() {
        let mut program = Program::with(|engines| {
            let voice = Speaks(
                |text: &str, on_sound: &mut dyn FnMut(&[f32], u32) -> bool| {
                    if text == "bad" {
                        bail!("no sound for this");
                    }
                    on_sound(&[0.5; 100], RATE);
                    Ok(())
                },
            );
            engines.voices.insert(Language::English, Box::new(voice));
            engines.voices.remove(&Language::French);
        });
        program.say(1, "bad");
        assert_eq!(
            program.reply(),
            Reply::Failed {
                component: Component::Voice,
                message: "no sound for this".into()
            }
        );
        assert_eq!(
            program.reply(),
            Reply::Spoken {
                piece: 1,
                first_sound_ms: 0
            }
        );
        program.request(Request::Say {
            piece: 2,
            text: "bonjour".into(),
            language: Language::French,
        });
        assert!(matches!(
            program.reply(),
            Reply::Failed {
                component: Component::Voice,
                ..
            }
        ));
        assert!(matches!(program.reply(), Reply::Spoken { piece: 2, .. }));
        program.say(3, "good");
        let (voices, spoken) = program.spoken_until(3);
        assert_eq!(voices[&3].len(), 100);
        assert_eq!(spoken, [3]);
    }

    #[test]
    fn test_a_voice_begins_without_its_silence_and_with_its_gain() {
        let mut start = start();
        start.voices.push(VoiceFile {
            language: Language::English,
            model: PathBuf::new(),
            config: PathBuf::new(),
            gain_decibels: 6.0206,
        });
        let mut program = Program::started(start, |engines| {
            let voice = Speaks(
                |text: &str, on_sound: &mut dyn FnMut(&[f32], u32) -> bool| {
                    let mut sound = vec![0.001; 3_000];
                    sound.extend([0.25; 10_000]);
                    sound.extend([0.0; 1_000]);
                    if text == "loud" {
                        sound.fill(-0.75);
                    }
                    for chunk in sound.chunks(700) {
                        on_sound(chunk, RATE);
                    }
                    Ok(())
                },
            );
            engines.voices.insert(Language::English, Box::new(voice));
        });
        program.say(1, "text");
        let voice = &program.spoken_until(1).0[&1];
        let kept = 15 * 16;
        assert_eq!(voice.len(), kept + 11_000);
        assert!(voice[..kept].iter().all(|sample| *sample < 100));
        assert!((voice[kept] - 16_383).abs() <= 2, "{}", voice[kept]);
        assert_eq!(voice.last(), Some(&0));

        program.say(2, "loud");
        let voice = &program.spoken_until(2).0[&2];
        assert_eq!(voice.len(), 14_000);
        assert_eq!(voice[0], i16::MIN);
    }

    #[test]
    fn test_a_changed_language_is_kept() {
        let mut program = Program::with(|engines| {
            engines.guesser = Some(Box::new(Guesses(|_: &[f32]| Guess {
                language: Language::French,
                probability: 0.95,
                allowed_mass: 0.9,
            })));
            engines.recogniser = Box::new(Hears(|_: &[f32], language: Language| {
                Ok(language.code().into())
            }));
        });
        program.question(1_000);
        assert_eq!(program.heard(), (1, "en".into(), Language::English));
        program.question(5_000);
        assert_eq!(program.heard(), (2, "fr".into(), Language::French));
        program.question(1_000);
        assert_eq!(program.heard(), (3, "fr".into(), Language::French));
        program.request(Request::HearIn {
            language: Language::English,
        });
        program.question(1_000);
        assert_eq!(program.heard(), (4, "en".into(), Language::English));
    }

    #[test]
    fn test_stop_hearing_forgets_the_clip() {
        let (go_on, wait) = mpsc::channel::<()>();
        let (begun, has_begun) = mpsc::channel::<()>();
        let mut program = Program::with(move |engines| {
            engines.recogniser = Box::new(Hears(move |_: &[f32], _| {
                begun.send(())?;
                wait.recv()?;
                Ok("understood".into())
            }));
        });
        program.speech(500);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 1 });
        program.stop_hearing();
        program.silence(1_000);

        program.question(500);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 2 });
        has_begun.recv_timeout(PATIENCE).unwrap();
        program.question(500);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 3 });
        program.stop_hearing();
        go_on.send(()).unwrap();

        program.question(500);
        go_on.send(()).unwrap();
        assert_eq!(program.heard(), (4, "understood".into(), Language::English));
    }

    #[test]
    fn test_messages_in_a_wrong_order_end_the_program() {
        let bytes = encode_to_helper(&ToHelper::Request(Request::StopHearing)).unwrap();
        assert!(run(bytes.as_slice(), std::io::sink(), stand_in_engines).is_err());
        assert!(run([9; 20].as_slice(), std::io::sink(), stand_in_engines).is_err());
        assert!(run([].as_slice(), std::io::sink(), stand_in_engines).is_ok());

        let mut program = Program::with(|_| {});
        program.request(Request::Start(start()));
        assert!(program.close().is_err());
    }

    #[test]
    fn test_quit_ends_the_program() {
        let mut program = Program::with(|_| {});
        program.request(Request::Quit);
        assert!(program.server.take().unwrap().join().unwrap().is_ok());
    }

    /// How long each stretch of one sample lasts, in milliseconds. Without the
    /// silence the clip begins and ends with.
    fn stretches(audio: &[f32]) -> Vec<(i16, usize)> {
        let mut stretches = Vec::<(i16, usize)>::new();
        for sample in audio {
            let sample = (sample * 32_768.0) as i16;
            match stretches.last_mut() {
                Some((last, length)) if *last == sample => *length += 1,
                _ => stretches.push((sample, 1)),
            }
        }
        for (_, length) in &mut stretches {
            *length /= RATE as usize / 1_000;
        }
        let is_room =
            |stretch: Option<&(i16, usize)>| stretch.is_some_and(|(sample, _)| *sample == ROOM);
        if is_room(stretches.last()) {
            stretches.pop();
        }
        if is_room(stretches.first()) {
            stretches.remove(0);
        }
        stretches
    }

    /// The silence of a room, which can be told from silence that was made.
    const ROOM: i16 = 1;
    /// How long each piece of speech is: 30 frames.
    const PIECE_MS: u32 = 960;

    /// Understands each piece as the sample it is made of, and tells which
    /// sound it was given.
    fn understands_samples(
        given: Sender<Vec<(i16, usize)>>,
    ) -> impl FnMut(&[f32], Language) -> Result<String> + Send {
        move |audio, _| {
            let stretches = stretches(audio);
            let text = stretches
                .iter()
                .filter(|(sample, _)| *sample > ROOM)
                .map(|(sample, _)| sample.to_string())
                .collect::<Vec<_>>();
            given.send(stretches)?;
            Ok(text.join(" "))
        }
    }

    #[derive(Debug, PartialEq)]
    struct Heard {
        utterance: UtteranceId,
        text: String,
        speech_ms: u32,
        goes_on: bool,
    }

    fn heard(utterance: UtteranceId, text: &str, speech_ms: u32, goes_on: bool) -> Heard {
        Heard {
            utterance,
            text: text.into(),
            speech_ms,
            goes_on,
        }
    }

    impl Program {
        fn that_understands_samples(start: Start) -> (Self, Receiver<Vec<(i16, usize)>>) {
            let (given, sounds) = mpsc::channel();
            let program = Self::started(start, |engines| {
                engines.recogniser = Box::new(Hears(understands_samples(given)));
            });
            (program, sounds)
        }

        /// Understands each sound only once it is told to go on.
        fn that_waits(start: Start) -> (Self, Receiver<Vec<(i16, usize)>>, Sender<()>) {
            let (go_on, wait) = mpsc::channel();
            let (given, sounds) = mpsc::channel();
            let program = Self::started(start, |engines| {
                let mut understand = understands_samples(given);
                engines.recogniser = Box::new(Hears(move |audio: &[f32], language| {
                    let text = understand(audio, language);
                    wait.recv()?;
                    text
                }));
            });
            (program, sounds, go_on)
        }

        /// Speech, and enough silence to end the clip.
        #[track_caller]
        fn piece(&mut self, sample: i16, utterance: UtteranceId, goes_on: bool) {
            self.sound(PIECE_MS as usize, sample);
            assert_eq!(self.reply(), Reply::SpeechStarted { utterance });
            if goes_on {
                self.request(Request::GoesOn { utterance });
            }
            self.sound(704, ROOM);
        }

        /// A piece in a clip that has begun.
        fn rest_of_a_clip(&mut self, sample: i16) {
            self.sound(PIECE_MS as usize, sample);
            self.sound(704, ROOM);
        }

        #[track_caller]
        fn understood(&self) -> Heard {
            match self.reply() {
                Reply::Heard {
                    utterance,
                    text,
                    speech_ms,
                    goes_on,
                    ..
                } => Heard {
                    utterance,
                    text,
                    speech_ms,
                    goes_on,
                },
                other => panic!("{other:?} in place of what was heard"),
            }
        }

        /// Returns once every request sent so far has been read, when no other
        /// answer is on its way.
        #[track_caller]
        fn requests_are_read(&mut self, piece: PieceId) {
            self.say(piece, "");
            assert!(matches!(self.reply(), Reply::Spoken { .. }));
        }
    }

    #[test]
    fn test_two_pieces_become_one_text() {
        let (mut program, sounds) = Program::that_understands_samples(start());
        program.piece(8_000, 1, false);
        assert_eq!(program.understood(), heard(1, "8000", PIECE_MS, false));
        assert_eq!(sounds.recv().unwrap(), [(8_000, 960)]);
        program.piece(4_000, 2, true);
        assert_eq!(
            program.understood(),
            heard(2, "8000 4000", 2 * PIECE_MS, true)
        );
        assert_eq!(
            sounds.recv().unwrap(),
            [
                (8_000, 960),
                (ROOM, 352),
                (0, 200),
                (ROOM, 300),
                (4_000, 960)
            ]
        );
    }

    #[test]
    fn test_three_pieces() {
        let (mut program, _sounds) = Program::that_understands_samples(start());
        program.piece(8_000, 1, false);
        program.understood();
        program.piece(4_000, 2, true);
        program.understood();
        program.piece(2_000, 3, true);
        assert_eq!(
            program.understood(),
            heard(3, "8000 4000 2000", 3 * PIECE_MS, true)
        );
    }

    #[test]
    fn test_goes_on_that_comes_late() {
        let (mut program, sounds, go_on) = Program::that_waits(start());
        program.piece(8_000, 1, false);
        go_on.send(()).unwrap();
        program.understood();
        sounds.recv().unwrap();

        program.piece(4_000, 2, false);
        assert_eq!(sounds.recv().unwrap(), [(4_000, 960)]);
        program.request(Request::GoesOn { utterance: 2 });
        program.requests_are_read(1);
        go_on.send(()).unwrap();
        go_on.send(()).unwrap();
        assert_eq!(
            program.understood(),
            heard(2, "8000 4000", 2 * PIECE_MS, true)
        );

        for utterance in [0, 1, 2, 3, 9] {
            program.request(Request::GoesOn { utterance });
        }
        program.requests_are_read(2);
        program.piece(2_000, 3, false);
        go_on.send(()).unwrap();
        assert_eq!(program.understood(), heard(3, "2000", PIECE_MS, false));
        program.stop_hearing();
    }

    #[test]
    fn test_goes_on_that_comes_while_the_whole_clip_is_recognised() {
        let mut start = start();
        // No early text, which would be made again in any case.
        start.endpoint.early_ms = start.endpoint.pause_ms;
        let (mut program, sounds, go_on) = Program::that_waits(start);
        program.piece(8_000, 1, false);
        go_on.send(()).unwrap();
        program.understood();
        sounds.recv().unwrap();

        program.piece(4_000, 2, false);
        assert_eq!(sounds.recv().unwrap(), [(4_000, 960)]);
        program.request(Request::GoesOn { utterance: 2 });
        program.requests_are_read(1);
        go_on.send(()).unwrap();
        go_on.send(()).unwrap();
        assert_eq!(
            program.understood(),
            heard(2, "8000 4000", 2 * PIECE_MS, true)
        );
        // Nothing else was told of this clip.
        program.stop_hearing();
    }

    #[test]
    fn finishing_keeps_the_last_clip_out_of_the_next_question() {
        let (mut program, sounds, go_on) = Program::that_waits(start());
        program.sound(PIECE_MS as usize, 8_000);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 1 });
        program.request(Request::FinishHearing);
        assert_eq!(program.reply(), Reply::HearingFinished);
        assert_eq!(sounds.recv().unwrap(), [(8_000, 960)]);
        program.piece(4_000, 2, true);
        go_on.send(()).unwrap();
        assert_eq!(program.understood(), heard(1, "8000", PIECE_MS, false));
        assert_eq!(sounds.recv().unwrap(), [(4_000, 960)]);
        go_on.send(()).unwrap();
        assert_eq!(program.understood(), heard(2, "4000", PIECE_MS, false));
    }

    #[test]
    fn test_without_goes_on_a_clip_stands_alone() {
        let (mut program, _sounds) = Program::that_understands_samples(start());
        program.piece(8_000, 1, false);
        program.understood();
        program.piece(4_000, 2, true);
        assert!(program.understood().goes_on);
        program.piece(2_000, 3, false);
        assert_eq!(program.understood(), heard(3, "2000", PIECE_MS, false));
        program.piece(1_000, 4, true);
        assert_eq!(
            program.understood(),
            heard(4, "2000 1000", 2 * PIECE_MS, true)
        );
    }

    #[test]
    fn test_too_long_together_stands_alone() {
        let mut start = start();
        start.endpoint.longest_ms = 2_500;
        let (mut program, _sounds) = Program::that_understands_samples(start);
        program.piece(8_000, 1, false);
        program.understood();
        program.piece(4_000, 2, true);
        assert_eq!(program.understood(), heard(2, "4000", PIECE_MS, false));
    }

    #[test]
    fn test_stop_hearing_forgets_the_kept_sound() {
        let (mut program, _sounds) = Program::that_understands_samples(start());
        program.piece(8_000, 1, false);
        program.understood();
        program.stop_hearing();
        program.piece(4_000, 2, true);
        assert_eq!(program.understood(), heard(2, "4000", PIECE_MS, false));
    }

    #[test]
    fn test_a_joined_clip_that_cannot_be_understood() {
        let (given, sounds) = mpsc::channel();
        let mut program = Program::with(|engines| {
            let mut understand = understands_samples(given);
            engines.recogniser = Box::new(Hears(move |audio: &[f32], language| {
                let text = understand(audio, language)?;
                if text.starts_with("8000 ") {
                    bail!("the text has no end");
                }
                Ok(text)
            }));
        });
        for round in 0..2 {
            program.piece(8_000, 2 * round + 1, false);
            program.understood();
            sounds.recv().unwrap();
            program.piece(4_000, 2 * round + 2, true);
            assert_eq!(
                program.understood(),
                heard(2 * round + 2, "4000", PIECE_MS, false)
            );
            assert_eq!(sounds.recv().unwrap().first(), Some(&(8_000, 960)));
            assert_eq!(sounds.recv().unwrap(), [(4_000, 960)]);
        }
        program.piece(2_000, 5, true);
        assert_eq!(
            program.understood(),
            heard(5, "4000 2000", 2 * PIECE_MS, true)
        );
    }

    #[test]
    fn test_a_cough_does_not_break_what_goes_on() {
        let (mut program, _sounds) = Program::that_understands_samples(start());
        program.piece(8_000, 1, false);
        program.understood();
        program.sound(160, 4_000);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 2 });
        program.request(Request::GoesOn { utterance: 2 });
        program.sound(704, ROOM);
        assert_eq!(program.understood(), heard(2, "", 160, false));
        program.piece(2_000, 3, true);
        assert_eq!(
            program.understood(),
            heard(3, "8000 2000", 2 * PIECE_MS, true)
        );
    }

    #[test]
    fn test_text_is_ready_when_the_pause_ends() {
        let (mut program, sounds) = Program::that_understands_samples(start());
        program.sound(960, 8_000);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 1 });
        program.sound(224, ROOM);
        assert_eq!(sounds.recv_timeout(PATIENCE).unwrap(), [(8_000, 960)]);
        program.requests_are_read(1);
        program.sound(128, ROOM);
        assert_eq!(program.understood(), heard(1, "8000", PIECE_MS, false));
        assert!(sounds.try_recv().is_err());
    }

    #[test]
    fn test_early_text_is_thrown_away() {
        let (mut program, sounds) = Program::that_understands_samples(start());
        program.sound(960, 8_000);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 1 });
        program.sound(256, ROOM);
        assert_eq!(sounds.recv_timeout(PATIENCE).unwrap(), [(8_000, 960)]);
        program.sound(960, 4_000);
        program.sound(704, ROOM);
        assert_eq!(
            program.understood(),
            heard(1, "8000 4000", 2 * PIECE_MS, false)
        );
        assert_eq!(
            sounds.recv().unwrap(),
            [(8_000, 960), (ROOM, 256), (4_000, 960)]
        );
        program.stop_hearing();
        assert!(sounds.try_recv().is_err());
    }

    #[test]
    fn test_text_of_an_outdated_pause_is_not_made() {
        let (mut program, sounds, go_on) = Program::that_waits(start());
        program.piece(8_000, 1, false);
        sounds.recv_timeout(PATIENCE).unwrap();
        program.sound(960, 4_000);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 2 });
        program.sound(256, ROOM);
        program.rest_of_a_clip(2_000);
        program.sound(960, 1_000);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 3 });
        for _ in 0..3 {
            go_on.send(()).unwrap();
        }
        assert_eq!(program.understood().text, "8000");
        assert_eq!(program.understood().text, "4000 2000");
        assert_eq!(
            sounds.recv().unwrap(),
            [(4_000, 960), (ROOM, 256), (2_000, 960)]
        );
        program.stop_hearing();
        assert!(sounds.try_recv().is_err());
    }

    #[test]
    fn test_the_language_rule_still_holds() {
        let guess_from = |audio: &[f32]| Guess {
            language: if stretches(audio).iter().any(|(sample, _)| *sample == 4_000) {
                Language::English
            } else {
                Language::French
            },
            probability: 0.95,
            allowed_mass: 0.9,
        };
        let mut program = Program::with(move |engines| {
            engines.guesser = Some(Box::new(Guesses(guess_from)));
            engines.recogniser = Box::new(Hears(|_: &[f32], language: Language| {
                Ok(language.code().into())
            }));
        });
        // The early text is French, but only what was heard counts.
        program.sound(4_160, 8_000);
        assert_eq!(program.reply(), Reply::SpeechStarted { utterance: 1 });
        program.sound(256, ROOM);
        program.rest_of_a_clip(4_000);
        assert_eq!(program.understood(), heard(1, "en", 5_120, false));
        program.piece(8_000, 2, false);
        assert_eq!(program.understood(), heard(2, "en", PIECE_MS, false));

        for (utterance, text) in [(3, "en"), (4, "en"), (5, "en"), (6, "fr")] {
            program.piece(8_000, utterance, true);
            assert_eq!(program.understood().text, text);
        }
        program.piece(8_000, 7, false);
        assert_eq!(program.understood(), heard(7, "fr", PIECE_MS, false));
    }
}
