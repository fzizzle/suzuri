pub mod capture;
pub mod devices;
pub mod echo;
pub mod playback;
pub mod resample;

use std::{
    any::Any,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use parking_lot::Mutex;
use suzuri_voice_helper::protocol::{PieceId, RATE};

use capture::Capture;
use devices::{Devices, Format, Hear, Lost, Speak};
use echo::{ECHO_FRAME, Echo};
use playback::{PLAYBACK_RATE, Playback};
use resample::Resampler;

pub use playback::spoken_until;

/// 10 ms of what is played.
const PLAYBACK_FRAME: usize = PLAYBACK_RATE as usize / 100;
/// So long after our own voice was heard, the room can still echo it.
const ECHO_LASTS: Duration = Duration::from_millis(200);

/// Takes 512 samples at a time, and whether our own voice sounds.
pub type MicrophoneSink = Box<dyn FnMut(&[i16], bool) + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundProblem {
    NoMicrophone,
    MicrophoneRefused,
    NoSpeaker,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SoundEvent {
    /// The microphone is open. Also sent when it has come back.
    Listening,
    /// From 0 to 1.
    Level(f32),
    /// The piece is heard, not merely queued.
    PieceStarted {
        piece: PieceId,
    },
    PieceEnded {
        piece: PieceId,
    },
    NoSoundArriving,
    SoundArriving,
    Problem(SoundProblem),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub piece: PieceId,
    pub played: Duration,
    /// The length of the piece, known once all of its sound has come.
    pub of: Option<Duration>,
}

/// The microphone and the loudspeaker of one talk. Both are closed when it is
/// dropped.
///
/// A thread of its own opens the devices, because that can take long, and
/// keeps them, because a stream is best left on the thread that made it.
pub struct Sound {
    player: Player,
    messages: mpsc::Sender<Message>,
}

impl Sound {
    /// Returns at once. Everything that goes wrong comes as an event, and is
    /// tried again until this is dropped.
    pub fn open(
        devices: Box<dyn Devices>,
        sink: MicrophoneSink,
    ) -> (Self, UnboundedReceiver<SoundEvent>) {
        Self::open_with(devices, sink, Timings::default())
    }

    fn open_with(
        devices: Box<dyn Devices>,
        sink: MicrophoneSink,
        timings: Timings,
    ) -> (Self, UnboundedReceiver<SoundEvent>) {
        let (event_sender, events) = unbounded();
        let (messages, received) = mpsc::channel();
        let playback = Arc::new(Mutex::new(Playback::default()));
        let sound = Self {
            player: Player {
                playback: playback.clone(),
                resampling: Arc::new(Mutex::new(None)),
            },
            messages: messages.clone(),
        };

        let thread = thread::Builder::new().name("VoiceSound".into()).spawn({
            let events = event_sender.clone();
            move || {
                Keeper {
                    devices,
                    sink: Arc::new(Mutex::new(sink)),
                    playback,
                    echo: Echo::default(),
                    own_voice: Arc::new(AtomicBool::new(false)),
                    events,
                    messages,
                    timings,
                    microphone: Opened::default(),
                    speaker: Opened::default(),
                    microphone_called: Arc::new(AtomicBool::new(false)),
                    last_call: Instant::now(),
                    no_sound: Arc::new(AtomicBool::new(false)),
                }
                .run(received)
            }
        });
        if let Err(error) = thread {
            log::error!("Could not start the thread for the sound: {error}");
            event_sender
                .unbounded_send(SoundEvent::Problem(SoundProblem::NoMicrophone))
                .ok();
        }
        (sound, events)
    }

    pub fn player(&self) -> Player {
        self.player.clone()
    }

    /// What is heard at this moment.
    pub fn position(&self) -> Option<Position> {
        self.player.playback.lock().position(Instant::now())
    }

    /// Fades out within 60 ms. A piece up to `through` that comes later is
    /// not played.
    pub fn stop(&self, through: PieceId) {
        self.player.playback.lock().stop(through, Instant::now());
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        // A player may live on in a task that still hands over sound.
        self.stop(PieceId::MAX);
        // Fails only when the thread is gone, and then all is closed.
        self.messages.send(Message::Close).ok();
    }
}

/// Puts the voice into the queue, from any thread.
#[derive(Clone)]
pub struct Player {
    playback: Arc<Mutex<Playback>>,
    resampling: Arc<Mutex<Option<Resampling>>>,
}

struct Resampling {
    piece: PieceId,
    rate: u32,
    resampler: Resampler,
}

impl Player {
    pub fn play(&self, piece: PieceId, rate: u32, samples: &[i16]) {
        let samples = samples
            .iter()
            .map(|sample| *sample as f32 / 32_768.0)
            .collect::<Vec<_>>();
        let mut resampled = Vec::new();
        {
            let mut resampling = self.resampling.lock();
            let current = resampling
                .take()
                .filter(|current| current.piece == piece && current.rate == rate)
                .unwrap_or_else(|| Resampling {
                    piece,
                    rate,
                    resampler: Resampler::new(rate, PLAYBACK_RATE),
                });
            resampling
                .insert(current)
                .resampler
                .push(&samples, &mut resampled);
        }
        self.playback.lock().push(piece, resampled);
    }

    /// Everything of the piece has been played or is in the queue.
    pub fn finish(&self, piece: PieceId, pause_after: Duration) {
        let mut rest = Vec::new();
        if let Some(mut current) = self.resampling.lock().take()
            && current.piece == piece
        {
            current.resampler.finish(&mut rest);
        }
        let mut playback = self.playback.lock();
        playback.push(piece, rest);
        playback.finish(piece, pause_after);
    }
}

#[derive(Clone, Copy)]
struct Timings {
    /// Not shorter, because every search makes ALSA print.
    retry: Duration,
    /// How often it looks whether the microphone has called at all. With
    /// PipeWire and no source, opening can work and nothing arrive.
    look: Duration,
    no_sound: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            retry: Duration::from_secs(2),
            look: Duration::from_secs(1),
            no_sound: capture::NO_SOUND_AFTER,
        }
    }
}

enum Message {
    Close,
    Lost {
        side: Side,
        opening: u64,
        problem: SoundProblem,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Microphone,
    Speaker,
}

struct Opened {
    device: Option<Box<dyn Any>>,
    /// Counts the attempts, so that the end of an earlier device is not taken
    /// for the end of this one.
    opening: u64,
    opened_at: Option<Instant>,
    try_at: Option<Instant>,
    told: Option<SoundProblem>,
}

impl Default for Opened {
    fn default() -> Self {
        Self {
            device: None,
            opening: 0,
            opened_at: None,
            try_at: Some(Instant::now()),
            told: None,
        }
    }
}

struct Keeper {
    devices: Box<dyn Devices>,
    sink: Arc<Mutex<MicrophoneSink>>,
    playback: Arc<Mutex<Playback>>,
    echo: Echo,
    own_voice: Arc<AtomicBool>,
    events: UnboundedSender<SoundEvent>,
    messages: mpsc::Sender<Message>,
    timings: Timings,
    microphone: Opened,
    speaker: Opened,
    microphone_called: Arc<AtomicBool>,
    last_call: Instant,
    no_sound: Arc<AtomicBool>,
}

impl Keeper {
    fn run(mut self, received: mpsc::Receiver<Message>) {
        loop {
            for side in [Side::Microphone, Side::Speaker] {
                let try_at = self.opened(side).try_at;
                if try_at.is_some_and(|try_at| try_at <= Instant::now()) {
                    self.open(side);
                }
                // The end may have come while this device was opening.
                while let Ok(message) = received.try_recv() {
                    if !self.handle(message) {
                        return;
                    }
                }
            }
            self.look_at_the_microphone();

            let now = Instant::now();
            let wait = [self.microphone.try_at, self.speaker.try_at]
                .into_iter()
                .flatten()
                .map(|try_at| try_at.saturating_duration_since(now))
                .fold(self.timings.look, Duration::min);
            match received.recv_timeout(wait) {
                Ok(message) => {
                    if !self.handle(message) {
                        return;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Whether to go on.
    fn handle(&mut self, message: Message) -> bool {
        match message {
            Message::Close => return false,
            Message::Lost {
                side,
                opening,
                problem,
            } => {
                let retry = self.timings.retry;
                let opened = self.opened(side);
                if opened.opening != opening || opened.device.is_none() {
                    return true;
                }
                opened.device = None;
                // At once, unless the device goes away as fast as it comes.
                let now = Instant::now();
                let lasted = opened.opened_at.map(|at| now.saturating_duration_since(at));
                opened.try_at = Some(match lasted {
                    Some(lasted) if lasted < retry => now + retry,
                    _ => now,
                });
                if side == Side::Speaker {
                    self.own_voice.store(false, Ordering::Relaxed);
                }
                self.tell(side, problem);
            }
        }
        true
    }

    fn open(&mut self, side: Side) {
        let opened = self.opened(side);
        opened.opening += 1;
        opened.try_at = None;
        let opening = opened.opening;
        let lost = self.lost(side, opening);
        let result = match side {
            Side::Microphone => {
                let hear = self.hear();
                self.devices.microphone(hear, lost)
            }
            Side::Speaker => {
                let speak = self.speak();
                self.devices.speaker(speak, lost)
            }
        };

        let now = Instant::now();
        let retry = self.timings.retry;
        let opened = self.opened(side);
        match result {
            Ok(device) => {
                opened.device = Some(device);
                opened.opened_at = Some(now);
                opened.told = None;
                if side == Side::Microphone {
                    self.last_call = now;
                    self.events.unbounded_send(SoundEvent::Listening).ok();
                }
            }
            Err(problem) => {
                opened.try_at = Some(now + retry);
                self.tell(side, problem);
            }
        }
    }

    fn opened(&mut self, side: Side) -> &mut Opened {
        match side {
            Side::Microphone => &mut self.microphone,
            Side::Speaker => &mut self.speaker,
        }
    }

    fn tell(&mut self, side: Side, problem: SoundProblem) {
        let told = &mut self.opened(side).told;
        if *told != Some(problem) {
            *told = Some(problem);
            self.events
                .unbounded_send(SoundEvent::Problem(problem))
                .ok();
        }
    }

    fn lost(&self, side: Side, opening: u64) -> Lost {
        let messages = self.messages.clone();
        Box::new(move |problem| {
            // Fails only when the thread has closed the device already.
            messages
                .send(Message::Lost {
                    side,
                    opening,
                    problem,
                })
                .ok();
        })
    }

    fn hear(&mut self) -> Box<dyn FnOnce(Format) -> Hear> {
        self.no_sound = Arc::new(AtomicBool::new(false));
        let no_sound = self.no_sound.clone();
        let called = self.microphone_called.clone();
        let echo = self.echo.clone();
        let own_voice = self.own_voice.clone();
        let events = self.events.clone();
        let sink = self.sink.clone();
        Box::new(move |format| {
            let sink: MicrophoneSink =
                Box::new(move |samples, own_voice| (sink.lock())(samples, own_voice));
            let mut capture =
                Capture::new(format, echo, own_voice, sink, events).saying_no_sound_in(no_sound);
            Box::new(move |samples| {
                called.store(true, Ordering::Relaxed);
                capture.push(samples, Instant::now());
            })
        })
    }

    fn speak(&self) -> Box<dyn FnOnce(Format) -> Speak> {
        let playback = self.playback.clone();
        let echo = self.echo.clone();
        let own_voice = self.own_voice.clone();
        let events = self.events.clone();
        Box::new(move |format| {
            let mut loudspeaker = Loudspeaker::new(format, playback, echo, own_voice, events);
            Box::new(move |out, delay| loudspeaker.fill(out, delay, Instant::now()))
        })
    }

    fn look_at_the_microphone(&mut self) {
        let now = Instant::now();
        if self.microphone.device.is_none() || self.microphone_called.swap(false, Ordering::Relaxed)
        {
            self.last_call = now;
        } else if now.saturating_duration_since(self.last_call) >= self.timings.no_sound
            && !self.no_sound.swap(true, Ordering::Relaxed)
        {
            self.events.unbounded_send(SoundEvent::NoSoundArriving).ok();
        }
    }
}

/// What the callback of the loudspeaker needs.
struct Loudspeaker {
    format: Format,
    playback: Arc<Mutex<Playback>>,
    echo: Echo,
    own_voice: Arc<AtomicBool>,
    last_sounding: Option<Instant>,
    events: UnboundedSender<SoundEvent>,
    new_events: Vec<SoundEvent>,
    to_device: Resampler,
    /// At the rate of the device, not yet given to it.
    waiting: Vec<f32>,
    to_echo: Resampler,
    echoing: Vec<f32>,
}

impl Loudspeaker {
    fn new(
        format: Format,
        playback: Arc<Mutex<Playback>>,
        echo: Echo,
        own_voice: Arc<AtomicBool>,
        events: UnboundedSender<SoundEvent>,
    ) -> Self {
        Self {
            format,
            playback,
            echo,
            own_voice,
            last_sounding: None,
            events,
            new_events: Vec::new(),
            to_device: Resampler::new(PLAYBACK_RATE, format.rate),
            waiting: Vec::new(),
            to_echo: Resampler::new(PLAYBACK_RATE, RATE),
            echoing: Vec::new(),
        }
    }

    fn fill(&mut self, out: &mut [f32], delay: Duration, now: Instant) {
        let channels = self.format.channels.max(1) as usize;
        let moments = out.len() / channels;
        while self.waiting.len() < moments {
            let ahead =
                Duration::from_secs_f64(self.waiting.len() as f64 / self.format.rate.max(1) as f64);
            let mut voice = [0.0; PLAYBACK_FRAME];
            self.playback
                .lock()
                .fill(&mut voice, delay + ahead, now, &mut self.new_events);
            self.to_device.push(&voice, &mut self.waiting);
            self.to_echo.push(&voice, &mut self.echoing);
        }

        for (out, sample) in out.chunks_mut(channels).zip(&self.waiting) {
            out.fill(*sample);
        }
        self.waiting.drain(..moments);

        let frames = self.echoing.chunks_exact(ECHO_FRAME);
        let rest = frames.remainder().len();
        for samples in frames {
            let mut frame = [0; ECHO_FRAME];
            for (sample, frame) in samples.iter().zip(&mut frame) {
                *frame = capture::to_i16(*sample);
            }
            self.echo.played(&mut frame);
        }
        self.echoing.drain(..self.echoing.len() - rest);

        if self.playback.lock().sounding(now) {
            self.last_sounding = Some(now);
        }
        let own_voice = self
            .last_sounding
            .is_some_and(|last| now.saturating_duration_since(last) < ECHO_LASTS);
        self.own_voice.store(own_voice, Ordering::Relaxed);

        for event in self.new_events.drain(..) {
            self.events.unbounded_send(event).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, sync::atomic::AtomicUsize};

    use super::*;

    /// Devices that hold on to the callbacks, for the test to call.
    #[derive(Clone, Default)]
    struct FakeDevices(Arc<FakeState>);

    #[derive(Default)]
    struct FakeState {
        microphone: Mutex<FakeDevice<Hear>>,
        speaker: Mutex<FakeDevice<Speak>>,
        /// Opening waits for this.
        gate: Mutex<()>,
        open: AtomicUsize,
    }

    struct FakeDevice<Callback> {
        format: Format,
        failures: VecDeque<SoundProblem>,
        openings: usize,
        callback: Option<Callback>,
        lost: Option<Lost>,
    }

    impl<Callback> Default for FakeDevice<Callback> {
        fn default() -> Self {
            Self {
                format: Format {
                    rate: 48_000,
                    channels: 2,
                },
                failures: VecDeque::new(),
                openings: 0,
                callback: None,
                lost: None,
            }
        }
    }

    impl<Callback> FakeDevice<Callback> {
        fn open(
            &mut self,
            make: Box<dyn FnOnce(Format) -> Callback>,
            lost: Lost,
        ) -> Result<(), SoundProblem> {
            self.openings += 1;
            if let Some(problem) = self.failures.pop_front() {
                return Err(problem);
            }
            self.callback = Some(make(self.format));
            self.lost = Some(lost);
            Ok(())
        }
    }

    struct Open(Arc<FakeState>);

    impl Open {
        fn new(state: &Arc<FakeState>) -> Box<dyn Any> {
            state.open.fetch_add(1, Ordering::SeqCst);
            Box::new(Self(state.clone()))
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            self.0.open.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl Devices for FakeDevices {
        fn microphone(
            &mut self,
            make: Box<dyn FnOnce(Format) -> Hear>,
            lost: Lost,
        ) -> Result<Box<dyn Any>, SoundProblem> {
            drop(self.0.gate.lock());
            self.0.microphone.lock().open(make, lost)?;
            Ok(Open::new(&self.0))
        }

        fn speaker(
            &mut self,
            make: Box<dyn FnOnce(Format) -> Speak>,
            lost: Lost,
        ) -> Result<Box<dyn Any>, SoundProblem> {
            self.0.speaker.lock().open(make, lost)?;
            Ok(Open::new(&self.0))
        }
    }

    struct Talk {
        sound: Sound,
        events: UnboundedReceiver<SoundEvent>,
        heard: Arc<Mutex<Vec<i16>>>,
    }

    impl FakeDevices {
        fn start(&self) -> Talk {
            self.start_with(Timings {
                retry: Duration::from_millis(1),
                look: Duration::from_millis(1),
                no_sound: Duration::from_secs(60),
            })
        }

        fn start_with(&self, timings: Timings) -> Talk {
            let heard = Arc::new(Mutex::new(Vec::new()));
            let sink = Box::new({
                let heard = heard.clone();
                move |samples: &[i16], _| heard.lock().extend_from_slice(samples)
            });
            let (sound, events) = Sound::open_with(Box::new(self.clone()), sink, timings);
            Talk {
                sound,
                events,
                heard,
            }
        }

        fn wait_until_both_are_open(&self) {
            wait_for(|| (self.0.open.load(Ordering::SeqCst) == 2).then_some(()));
        }

        fn hear(&self, samples: &[f32]) {
            let mut microphone = self.0.microphone.lock();
            (microphone.callback.as_mut().expect("no microphone"))(samples);
        }

        fn play(&self, samples: usize) -> Vec<f32> {
            let mut out = vec![9.0; samples];
            let mut speaker = self.0.speaker.lock();
            (speaker.callback.as_mut().expect("no loudspeaker"))(&mut out, Duration::ZERO);
            out
        }
    }

    impl Talk {
        fn next_event(&mut self) -> SoundEvent {
            wait_for(|| self.events.try_recv().ok())
        }
    }

    /// The thread under test is a real one, so this waits in real time.
    fn wait_for<T>(mut look: impl FnMut() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(found) = look() {
                return found;
            }
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "nothing happened"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn tone(rate: u32, seconds: f32) -> Vec<i16> {
        (0..(rate as f32 * seconds) as usize)
            .map(|index| {
                let turn = 440.0 * std::f32::consts::TAU * index as f32 / rate as f32;
                (8_000.0 * turn.sin()) as i16
            })
            .collect()
    }

    #[test]
    fn test_opening_returns_at_once() {
        let devices = FakeDevices::default();
        let gate = devices.0.gate.lock();
        let mut talk = devices.start();
        assert!(talk.events.try_recv().is_err());
        assert_eq!(devices.0.open.load(Ordering::SeqCst), 0);
        drop(gate);
        assert_eq!(talk.next_event(), SoundEvent::Listening);
    }

    #[test]
    fn test_sound_goes_round() {
        for (rate, channels) in [(48_000, 2), (44_100, 2), (44_100, 1), (48_000, 6)] {
            let devices = FakeDevices::default();
            devices.0.speaker.lock().format = Format { rate, channels };
            let mut talk = devices.start();
            assert_eq!(talk.next_event(), SoundEvent::Listening);
            devices.wait_until_both_are_open();

            let student = tone(48_000, 0.5)
                .into_iter()
                .flat_map(|sample| [sample as f32 / 32_768.0; 2])
                .collect::<Vec<_>>();
            devices.hear(&student);
            assert!(talk.heard.lock().iter().any(|sample| *sample != 0));

            let player = talk.sound.player();
            for samples in tone(22_050, 0.5).chunks(1_000) {
                player.play(1, 22_050, samples);
            }
            player.finish(1, Duration::ZERO);
            let channels = channels as usize;
            let mut played = Vec::new();
            for _ in 0..60 {
                played.extend(devices.play(rate as usize / 100 * channels));
            }
            for moment in played.chunks(channels) {
                assert!(moment.iter().all(|sample| *sample == moment[0]));
            }
            let first = played.iter().step_by(channels).collect::<Vec<_>>();
            let power = first.iter().map(|sample| **sample * **sample).sum::<f32>();
            let expected = (8_000_f32 / 32_768.0).powi(2) / 2.0 * rate as f32 * 0.5;
            assert!(
                (power / expected - 1.0).abs() < 0.03,
                "{rate}: {power} for {expected}"
            );

            let pieces = std::iter::from_fn(|| talk.events.try_recv().ok())
                .filter(|event| !matches!(event, SoundEvent::Level(_)))
                .collect::<Vec<_>>();
            assert_eq!(
                pieces,
                [
                    SoundEvent::PieceStarted { piece: 1 },
                    SoundEvent::PieceEnded { piece: 1 }
                ]
            );
        }
    }

    #[test]
    fn test_our_own_voice_is_known_to_the_microphone() {
        let devices = FakeDevices::default();
        let flags = Arc::new(Mutex::new(Vec::new()));
        let sink = Box::new({
            let flags = flags.clone();
            move |_: &[i16], own_voice| flags.lock().push(own_voice)
        });
        let (sound, _events) = Sound::open(Box::new(devices.clone()), sink);
        devices.wait_until_both_are_open();

        devices.play(960);
        devices.hear(&[0.1; 9_600]);
        assert!(!flags.lock().is_empty() && !flags.lock().contains(&true));
        flags.lock().clear();

        sound.player().play(1, 48_000, &tone(48_000, 1.0));
        devices.play(960);
        devices.hear(&[0.1; 9_600]);
        assert!(!flags.lock().is_empty() && !flags.lock().contains(&false));
    }

    #[test]
    fn test_stop_silences_what_was_on_its_way() {
        let devices = FakeDevices::default();
        let talk = devices.start();
        devices.wait_until_both_are_open();
        let player = talk.sound.player();
        player.play(3, 48_000, &tone(48_000, 1.0));
        assert!(devices.play(9_600).iter().any(|sample| *sample != 0.0));
        assert_eq!(
            talk.sound.position().map(|position| position.piece),
            Some(3)
        );

        talk.sound.stop(3);
        player.play(3, 48_000, &tone(48_000, 1.0));
        player.finish(3, Duration::ZERO);
        // The fade, and what the loudspeaker had taken ahead.
        devices.play(2 * (2_880 + PLAYBACK_FRAME));
        assert!(devices.play(9_600).iter().all(|sample| *sample == 0.0));
        assert_eq!(talk.sound.position(), None);
    }

    #[test]
    fn test_closing_lets_go_of_both() {
        let devices = FakeDevices::default();
        let talk = devices.start();
        devices.wait_until_both_are_open();
        let player = talk.sound.player();
        drop(talk);
        let start = Instant::now();
        wait_for(|| (devices.0.open.load(Ordering::SeqCst) == 0).then_some(()));
        assert!(start.elapsed() < Duration::from_secs(1));

        player.play(1, 48_000, &tone(48_000, 0.1));
        assert!(devices.play(960).iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn test_closing_while_the_microphone_opens() {
        let devices = FakeDevices::default();
        let gate = devices.0.gate.lock();
        let talk = devices.start();
        drop(talk.sound);
        drop(gate);
        wait_for(|| (Arc::strong_count(&devices.0) == 1).then_some(()));
        assert_eq!(devices.0.speaker.lock().openings, 0);
    }

    #[test]
    fn test_a_microphone_that_comes_back() {
        let devices = FakeDevices::default();
        devices.0.microphone.lock().failures =
            [SoundProblem::NoMicrophone, SoundProblem::NoMicrophone].into();
        let mut talk = devices.start();
        assert_eq!(
            talk.next_event(),
            SoundEvent::Problem(SoundProblem::NoMicrophone)
        );
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        assert_eq!(devices.0.microphone.lock().openings, 3);
    }

    #[test]
    fn test_a_microphone_that_is_pulled_out() {
        let devices = FakeDevices::default();
        let mut talk = devices.start();
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        devices.wait_until_both_are_open();

        let mut lost = devices
            .0
            .microphone
            .lock()
            .lost
            .take()
            .expect("no microphone");
        lost(SoundProblem::NoMicrophone);
        assert_eq!(
            talk.next_event(),
            SoundEvent::Problem(SoundProblem::NoMicrophone)
        );
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        devices.wait_until_both_are_open();

        // The old one has nothing to say about the new one.
        lost(SoundProblem::NoMicrophone);
        thread::sleep(Duration::from_millis(20));
        assert!(talk.events.try_recv().is_err());
        assert_eq!(devices.0.microphone.lock().openings, 2);
    }

    #[test]
    fn test_no_loudspeaker_still_listens() {
        let devices = FakeDevices::default();
        devices.0.speaker.lock().failures = vec![SoundProblem::NoSpeaker; 100_000].into();
        let mut talk = devices.start();
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        assert_eq!(
            talk.next_event(),
            SoundEvent::Problem(SoundProblem::NoSpeaker)
        );
        devices.hear(&[0.1; 9_600]);
        assert!(!talk.heard.lock().is_empty());
    }

    #[test]
    fn test_a_microphone_that_never_calls_is_no_sound() {
        let devices = FakeDevices::default();
        let mut talk = devices.start_with(Timings {
            retry: Duration::from_millis(1),
            look: Duration::from_millis(1),
            no_sound: Duration::from_millis(5),
        });
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        assert_eq!(talk.next_event(), SoundEvent::NoSoundArriving);
        devices.hear(&[0.1; 960]);
        assert_eq!(talk.next_event(), SoundEvent::SoundArriving);
    }
}
