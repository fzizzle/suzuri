pub mod capture;
pub mod devices;
pub mod echo;
#[cfg(target_os = "macos")]
mod permission;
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
    /// Another program has it for itself.
    MicrophoneBusy,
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
    /// A loudspeaker is open and plays after `Problem(NoSpeaker)`.
    LoudspeakerBack,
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
/// dropped, and nothing is heard from that moment on.
///
/// Each has a thread of its own that opens it, because that can take long, and
/// keeps it, because a stream is best left on the thread that made it. With one
/// thread for both, the microphone would stay open while a loudspeaker is slow.
pub struct Sound {
    player: Player,
    closed: Arc<Mutex<bool>>,
    keepers: [mpsc::Sender<Message>; 2],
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
        let microphone = mpsc::channel();
        let speaker = mpsc::channel();
        let shared = Shared {
            devices: Arc::new(Mutex::new(devices)),
            sink: Arc::new(Mutex::new(sink)),
            playback: Arc::new(Mutex::new(Playback::default())),
            echo: Echo::default(),
            own_voice: Arc::new(AtomicBool::new(false)),
            closed: Arc::new(Mutex::new(false)),
            events: event_sender,
            timings,
        };
        let sound = Self {
            player: Player {
                playback: shared.playback.clone(),
                resampling: Arc::new(Mutex::new(None)),
            },
            closed: shared.closed.clone(),
            keepers: [microphone.0.clone(), speaker.0.clone()],
        };

        // Only one device opens at a time, and without a loudspeaker a talk
        // can still go on, so the microphone comes first.
        let then = {
            let shared = shared.clone();
            move || shared.keep(Side::Speaker, speaker, || {})
        };
        shared.keep(Side::Microphone, microphone, then);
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
        *self.closed.lock() = true;
        // A player may live on in a task that still hands over sound.
        self.stop(PieceId::MAX);
        for keeper in &self.keepers {
            // Fails only when the thread is gone, and then its device is closed.
            keeper.send(Message::Close).ok();
        }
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
    /// How often it looks whether the device has called at all. With PipeWire
    /// and no source or sink, opening can work and nothing arrive or leave.
    look: Duration,
    no_sound: Duration,
    /// So long the voice waits for a loudspeaker that does not call.
    not_playing: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            retry: Duration::from_secs(2),
            look: Duration::from_secs(1),
            no_sound: capture::NO_SOUND_AFTER,
            not_playing: Duration::from_secs(3),
        }
    }
}

enum Message {
    Close,
    Lost { opening: u64, problem: SoundProblem },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Microphone,
    Speaker,
}

/// What the threads of the two devices have in common.
#[derive(Clone)]
struct Shared {
    devices: Arc<Mutex<Box<dyn Devices>>>,
    sink: Arc<Mutex<MicrophoneSink>>,
    playback: Arc<Mutex<Playback>>,
    echo: Echo,
    own_voice: Arc<AtomicBool>,
    closed: Arc<Mutex<bool>>,
    events: UnboundedSender<SoundEvent>,
    timings: Timings,
}

impl Shared {
    /// Starts the thread of one device. `then` runs after the first try to
    /// open it.
    fn keep(
        self,
        side: Side,
        (messages, received): (mpsc::Sender<Message>, mpsc::Receiver<Message>),
        then: impl FnOnce() + Send + 'static,
    ) {
        let events = self.events.clone();
        let (name, problem) = match side {
            Side::Microphone => ("VoiceMicrophone", SoundProblem::NoMicrophone),
            Side::Speaker => ("VoiceSpeaker", SoundProblem::NoSpeaker),
        };
        let thread = thread::Builder::new().name(name.into()).spawn(move || {
            let mut keeper = Keeper::new(self, side, messages);
            keeper.open();
            then();
            keeper.run(received);
        });
        if let Err(error) = thread {
            log::error!("Could not start the thread {name}: {error}");
            events.unbounded_send(SoundEvent::Problem(problem)).ok();
        }
    }
}

/// Keeps one device open.
struct Keeper {
    shared: Shared,
    side: Side,
    messages: mpsc::Sender<Message>,
    device: Option<Box<dyn Any>>,
    /// Counts the attempts, so that the end of an earlier device is not taken
    /// for the end of this one.
    opening: u64,
    opened_at: Instant,
    try_at: Option<Instant>,
    told: Option<SoundProblem>,
    called: Arc<AtomicBool>,
    last_call: Instant,
    no_sound: Arc<AtomicBool>,
}

impl Keeper {
    fn new(shared: Shared, side: Side, messages: mpsc::Sender<Message>) -> Self {
        let now = Instant::now();
        Self {
            shared,
            side,
            messages,
            device: None,
            opening: 0,
            opened_at: now,
            try_at: None,
            told: None,
            called: Arc::new(AtomicBool::new(false)),
            last_call: now,
            no_sound: Arc::new(AtomicBool::new(false)),
        }
    }

    fn run(mut self, received: mpsc::Receiver<Message>) {
        loop {
            let look = self.shared.timings.look;
            let wait = self.try_at.map_or(look, |try_at| {
                try_at.saturating_duration_since(Instant::now()).min(look)
            });
            match received.recv_timeout(wait) {
                Ok(Message::Close) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Ok(Message::Lost { opening, problem }) => self.lose(opening, problem),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if self.try_at.is_some_and(|try_at| try_at <= Instant::now()) {
                self.open();
            }
            match self.side {
                Side::Microphone => self.look_at_the_microphone(),
                Side::Speaker => self.look_at_the_loudspeaker(),
            }
        }
    }

    fn lose(&mut self, opening: u64, problem: SoundProblem) {
        if self.opening != opening || self.device.is_none() {
            return;
        }
        self.device = None;
        // At once, unless the device goes away as fast as it comes.
        let now = Instant::now();
        let retry = self.shared.timings.retry;
        let at_once = now.saturating_duration_since(self.opened_at) >= retry;
        self.try_at = Some(if at_once { now } else { now + retry });
        match self.side {
            Side::Microphone => {
                // The next one sends no level before it hears something.
                self.send(SoundEvent::Level(0.0));
                self.tell(problem);
            }
            Side::Speaker => {
                self.shared.own_voice.store(false, Ordering::Relaxed);
                // Mostly another one takes over at once, and no event could
                // take the problem back. If none does, opening tells it.
                if !at_once {
                    self.tell(problem);
                }
            }
        }
    }

    fn open(&mut self) {
        self.try_at = None;
        self.opening += 1;
        let devices = self.shared.devices.clone();
        let mut devices = devices.lock();
        let is_closed = || *self.shared.closed.lock();
        if is_closed() {
            return;
        }
        let is_allowed = self.side == Side::Speaker || devices.may_use_microphone();
        // The end may have come while the other device was opening, or while the
        // question for the microphone was on the screen.
        if is_closed() {
            return;
        }
        let lost = self.lost();
        let result = match self.side {
            Side::Microphone if !is_allowed => Err(SoundProblem::MicrophoneRefused),
            Side::Microphone => devices.microphone(self.hear(), lost),
            Side::Speaker => devices.speaker(self.speak(), lost),
        };
        drop(devices);

        let now = Instant::now();
        match result {
            Ok(device) => {
                self.device = Some(device);
                self.opened_at = now;
                // Opening may have taken longer than a device may be silent.
                self.last_call = now;
                let was_told = self.told.take().is_some();
                match self.side {
                    Side::Microphone => self.send(SoundEvent::Listening),
                    Side::Speaker if was_told => self.send(SoundEvent::LoudspeakerBack),
                    Side::Speaker => {}
                }
            }
            Err(problem) => {
                self.try_at = Some(now + self.shared.timings.retry);
                self.tell(problem);
            }
        }
    }

    fn send(&self, event: SoundEvent) {
        // Fails only when nobody listens any more.
        self.shared.events.unbounded_send(event).ok();
    }

    fn tell(&mut self, problem: SoundProblem) {
        if self.told != Some(problem) {
            self.told = Some(problem);
            self.send(SoundEvent::Problem(problem));
        }
    }

    fn lost(&self) -> Lost {
        let messages = self.messages.clone();
        let opening = self.opening;
        Box::new(move |problem| {
            // Fails only when the thread has closed the device already.
            messages.send(Message::Lost { opening, problem }).ok();
        })
    }

    fn hear(&mut self) -> Box<dyn FnOnce(Format) -> Hear> {
        self.no_sound = Arc::new(AtomicBool::new(false));
        let no_sound = self.no_sound.clone();
        let called = self.called.clone();
        let Shared {
            sink,
            echo,
            own_voice,
            closed,
            events,
            ..
        } = self.shared.clone();
        Box::new(move |format| {
            let sink: MicrophoneSink =
                Box::new(move |samples, own_voice| (sink.lock())(samples, own_voice));
            let mut capture =
                Capture::new(format, echo, own_voice, sink, events).saying_no_sound_in(no_sound);
            Box::new(move |samples| {
                // Locked to the end, so that nothing is on its way any more
                // when dropping the Sound returns.
                let closed = closed.lock();
                if *closed {
                    return;
                }
                called.store(true, Ordering::Relaxed);
                capture.push(samples, Instant::now());
            })
        })
    }

    fn speak(&self) -> Box<dyn FnOnce(Format) -> Speak> {
        let Shared {
            playback,
            echo,
            own_voice,
            events,
            ..
        } = self.shared.clone();
        let called = self.called.clone();
        Box::new(move |format| {
            let mut loudspeaker = Loudspeaker::new(format, playback, echo, own_voice, events);
            Box::new(move |out, delay| {
                called.store(true, Ordering::Relaxed);
                loudspeaker.fill(out, delay, Instant::now())
            })
        })
    }

    fn look_at_the_microphone(&mut self) {
        let now = Instant::now();
        if self.device.is_none() || self.called.swap(false, Ordering::Relaxed) {
            self.last_call = now;
        } else if now.saturating_duration_since(self.last_call) >= self.shared.timings.no_sound
            && !self.no_sound.swap(true, Ordering::Relaxed)
        {
            self.send(SoundEvent::NoSoundArriving);
        }
    }

    fn look_at_the_loudspeaker(&mut self) {
        let now = Instant::now();
        if self.device.is_none() {
            self.last_call = now;
        } else if self.called.swap(false, Ordering::Relaxed) {
            self.last_call = now;
            if self.told.take().is_some() {
                self.send(SoundEvent::LoudspeakerBack);
            }
        } else if !self.shared.playback.lock().has_to_play() {
            self.last_call = now;
        } else if now.saturating_duration_since(self.last_call) >= self.shared.timings.not_playing {
            self.shared.own_voice.store(false, Ordering::Relaxed);
            self.tell(SoundProblem::NoSpeaker);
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
        /// The question whether the microphone may be used waits for this.
        question: Mutex<()>,
        was_asked: AtomicBool,
        is_refused: AtomicBool,
        /// Opening the microphone waits for this.
        gate: Mutex<()>,
        /// Opening the loudspeaker waits for this.
        speaker_gate: Mutex<()>,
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
        fn may_use_microphone(&mut self) -> bool {
            self.0.was_asked.store(true, Ordering::SeqCst);
            drop(self.0.question.lock());
            !self.0.is_refused.load(Ordering::SeqCst)
        }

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
            drop(self.0.speaker_gate.lock());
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
                not_playing: Duration::from_secs(60),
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

    impl<Callback> FakeDevice<Callback> {
        fn lose(&mut self, problem: SoundProblem) {
            (self.lost.as_mut().expect("not open"))(problem);
        }
    }

    impl Talk {
        fn next_event(&mut self) -> SoundEvent {
            wait_for(|| self.events.try_recv().ok())
        }

        fn events(&mut self) -> Vec<SoundEvent> {
            std::iter::from_fn(|| self.events.try_recv().ok()).collect()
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

    /// The Mac asks in a window of its own, which can take the note out of sight
    /// and so end the sound.
    #[test]
    fn test_a_yes_after_the_end_opens_nothing() {
        let devices = FakeDevices::default();
        let question = devices.0.question.lock();
        let talk = devices.start();
        wait_for(|| devices.0.was_asked.load(Ordering::SeqCst).then_some(()));
        drop(talk.sound);
        drop(question);
        wait_for(|| (Arc::strong_count(&devices.0) == 1).then_some(()));
        assert_eq!(devices.0.microphone.lock().openings, 0);
        assert_eq!(devices.0.speaker.lock().openings, 0);
    }

    #[test]
    fn test_a_microphone_that_is_allowed_later() {
        let devices = FakeDevices::default();
        devices.0.is_refused.store(true, Ordering::SeqCst);
        let mut talk = devices.start();
        assert_eq!(
            talk.next_event(),
            SoundEvent::Problem(SoundProblem::MicrophoneRefused)
        );
        assert_eq!(devices.0.microphone.lock().openings, 0);
        devices.0.is_refused.store(false, Ordering::SeqCst);
        assert_eq!(talk.next_event(), SoundEvent::Listening);
    }

    #[test]
    fn test_closing_while_the_loudspeaker_opens() {
        let devices = FakeDevices::default();
        let gate = devices.0.speaker_gate.lock();
        let mut talk = devices.start();
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        let student = tone(48_000, 0.2)
            .into_iter()
            .map(|sample| sample as f32 / 32_768.0)
            .collect::<Vec<_>>();
        devices.hear(&student);
        assert!(!talk.heard.lock().is_empty());
        assert!(!talk.events().is_empty());
        talk.heard.lock().clear();

        let Talk {
            sound,
            mut events,
            heard,
        } = talk;
        drop(sound);
        devices.hear(&student);
        assert!(heard.lock().is_empty());
        assert!(events.try_recv().is_err());
        // The loudspeaker is still opening, and the microphone closes.
        wait_for(|| (devices.0.open.load(Ordering::SeqCst) == 0).then_some(()));

        drop(gate);
        wait_for(|| (Arc::strong_count(&devices.0) == 1).then_some(()));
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
        assert_eq!(talk.next_event(), SoundEvent::Level(0.0));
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
    fn test_another_loudspeaker_takes_over() {
        let timings = Timings {
            retry: Duration::ZERO,
            look: Duration::from_millis(1),
            no_sound: Duration::from_secs(60),
            not_playing: Duration::from_secs(60),
        };
        let devices = FakeDevices::default();
        let mut talk = devices.start_with(timings);
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        devices.wait_until_both_are_open();
        let player = talk.sound.player();
        player.play(1, 48_000, &tone(48_000, 1.0));
        player.finish(1, Duration::ZERO);
        assert!(devices.play(48_000).iter().any(|sample| *sample != 0.0));

        devices.0.speaker.lock().lose(SoundProblem::NoSpeaker);
        wait_for(|| (devices.0.speaker.lock().openings == 2).then_some(()));
        for _ in 0..10 {
            devices.play(9_600);
        }
        assert_eq!(
            talk.events(),
            [
                SoundEvent::PieceStarted { piece: 1 },
                SoundEvent::PieceEnded { piece: 1 }
            ]
        );
    }

    #[test]
    fn test_a_loudspeaker_that_stays_away_is_told_once() {
        let mut timings = Timings {
            retry: Duration::ZERO,
            look: Duration::from_millis(1),
            no_sound: Duration::from_secs(60),
            not_playing: Duration::from_secs(60),
        };
        let devices = FakeDevices::default();
        let mut talk = devices.start_with(timings);
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        devices.wait_until_both_are_open();
        {
            let mut speaker = devices.0.speaker.lock();
            speaker.failures = [SoundProblem::NoSpeaker, SoundProblem::NoSpeaker].into();
            speaker.lose(SoundProblem::NoSpeaker);
        }
        assert_eq!(
            talk.next_event(),
            SoundEvent::Problem(SoundProblem::NoSpeaker)
        );
        assert_eq!(talk.next_event(), SoundEvent::LoudspeakerBack);
        assert_eq!(devices.0.speaker.lock().openings, 4);

        // Lost as soon as it was open, so the next try has to wait.
        timings.retry = Duration::from_secs(60);
        let devices = FakeDevices::default();
        let mut talk = devices.start_with(timings);
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        devices.wait_until_both_are_open();
        devices.0.speaker.lock().lose(SoundProblem::NoSpeaker);
        assert_eq!(
            talk.next_event(),
            SoundEvent::Problem(SoundProblem::NoSpeaker)
        );
        assert_eq!(devices.0.speaker.lock().openings, 1);
    }

    #[test]
    fn test_a_loudspeaker_that_comes_back() {
        let devices = FakeDevices::default();
        devices.0.speaker.lock().failures =
            [SoundProblem::NoSpeaker, SoundProblem::NoSpeaker].into();
        let mut talk = devices.start();
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        assert_eq!(
            talk.next_event(),
            SoundEvent::Problem(SoundProblem::NoSpeaker)
        );
        assert_eq!(talk.next_event(), SoundEvent::LoudspeakerBack);
        assert_eq!(devices.0.speaker.lock().openings, 3);
    }

    #[test]
    fn test_a_loudspeaker_that_never_calls_is_none() {
        let devices = FakeDevices::default();
        let mut talk = devices.start_with(Timings {
            retry: Duration::from_millis(1),
            look: Duration::from_millis(1),
            no_sound: Duration::from_secs(60),
            not_playing: Duration::from_millis(5),
        });
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        devices.wait_until_both_are_open();
        // Nothing has to be played, so nothing is known.
        thread::sleep(Duration::from_millis(30));
        assert_eq!(talk.events(), []);

        talk.sound.player().play(1, 48_000, &tone(48_000, 0.1));
        assert_eq!(
            talk.next_event(),
            SoundEvent::Problem(SoundProblem::NoSpeaker)
        );
        talk.sound.stop(1);
        thread::sleep(Duration::from_millis(30));
        assert_eq!(talk.events(), [], "it is told once");
        devices.play(960);
        assert_eq!(talk.next_event(), SoundEvent::LoudspeakerBack);
    }

    #[test]
    fn test_a_loudspeaker_that_opens_slowly_is_not_missing() {
        let devices = FakeDevices::default();
        let mut talk = devices.start_with(Timings {
            retry: Duration::ZERO,
            look: Duration::from_millis(1),
            no_sound: Duration::from_secs(60),
            not_playing: Duration::from_secs(1),
        });
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        devices.wait_until_both_are_open();
        talk.sound.player().play(1, 48_000, &tone(48_000, 0.1));
        let gate = devices.0.speaker_gate.lock();
        devices.0.speaker.lock().lose(SoundProblem::NoSpeaker);
        thread::sleep(Duration::from_millis(1_200));
        drop(gate);
        wait_for(|| (devices.0.speaker.lock().openings == 2).then_some(()));
        devices.play(960);
        thread::sleep(Duration::from_millis(30));
        assert_eq!(talk.events(), [SoundEvent::PieceStarted { piece: 1 }]);
    }

    #[test]
    fn test_a_microphone_that_never_calls_is_no_sound() {
        let devices = FakeDevices::default();
        let mut talk = devices.start_with(Timings {
            retry: Duration::from_millis(1),
            look: Duration::from_millis(1),
            no_sound: Duration::from_millis(5),
            not_playing: Duration::from_secs(60),
        });
        assert_eq!(talk.next_event(), SoundEvent::Listening);
        assert_eq!(talk.next_event(), SoundEvent::NoSoundArriving);
        devices.hear(&[0.1; 960]);
        assert_eq!(talk.next_event(), SoundEvent::SoundArriving);
    }

    #[cfg(not(any(all(target_os = "windows", target_env = "gnu"), target_os = "freebsd")))]
    #[test]
    fn test_our_own_voice_is_taken_out_of_the_microphone() {
        const STEP: usize = 2 * PLAYBACK_FRAME;
        let voice = echo::tests::speech(8)
            .into_iter()
            .map(capture::to_i16)
            .collect::<Vec<_>>();
        // The microphone hears the loudspeaker 80 ms later.
        let mut in_the_room = vec![0.0; 8 * STEP];
        let [played, not_played] = [true, false].map(|play| {
            let devices = FakeDevices::default();
            let talk = devices.start();
            devices.wait_until_both_are_open();
            if play {
                talk.sound.player().play(1, RATE, &voice);
            }
            for step in 0..800 {
                let out = devices.play(STEP);
                if play {
                    in_the_room.extend(out);
                }
                let heard = in_the_room[step * STEP..][..STEP]
                    .iter()
                    .map(|sample| sample / 3.0)
                    .collect::<Vec<_>>();
                devices.hear(&heard);
            }
            let heard = talk.heard.lock();
            echo::tests::power(&heard[3 * RATE as usize..])
        });
        let gain = 10.0 * (not_played / played.max(1.0)).log10();
        assert!(gain >= 10.0, "only {gain} dB");
    }
}
