use std::{
    mem,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use futures::channel::mpsc::UnboundedSender;
use suzuri_voice_helper::protocol::{FRAME, RATE};

use super::{
    MicrophoneSink, SoundEvent,
    devices::Format,
    echo::{ECHO_FRAME, Echo},
    resample::Resampler,
};

const LEVEL_EVERY: Duration = Duration::from_millis(33);
/// Below this the line is still.
const LEAST_LEVEL: f32 = 0.01;
/// So long nothing but exact zeros means that no sound arrives. A microphone
/// that works is never so quiet.
pub(super) const NO_SOUND_AFTER: Duration = Duration::from_secs(3);

/// Turns what the microphone gives into what the speech program takes, and
/// tells how loud it is. It runs in the callback of the device.
pub struct Capture {
    format: Format,
    echo: Echo,
    own_voice: Arc<AtomicBool>,
    sink: MicrophoneSink,
    events: UnboundedSender<SoundEvent>,
    /// One moment of all channels, which can be cut in two between callbacks.
    sum: f32,
    summed: u16,
    mono: Vec<f32>,
    resampler: Resampler,
    resampled: Vec<f32>,
    frame: Vec<i16>,
    loudest: f32,
    last_level: f32,
    level_sent: Option<Instant>,
    zeros: u64,
    no_sound: Arc<AtomicBool>,
}

impl Capture {
    pub fn new(
        format: Format,
        echo: Echo,
        own_voice: Arc<AtomicBool>,
        sink: MicrophoneSink,
        events: UnboundedSender<SoundEvent>,
    ) -> Self {
        Self {
            format,
            echo,
            own_voice,
            sink,
            events,
            sum: 0.0,
            summed: 0,
            mono: Vec::new(),
            resampler: Resampler::new(format.rate, RATE),
            resampled: Vec::new(),
            frame: Vec::with_capacity(FRAME),
            loudest: 0.0,
            last_level: 0.0,
            level_sent: None,
            zeros: 0,
            no_sound: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Says in `flag` whether `NoSoundArriving` was sent last. Whoever sees
    /// another reason for it sets the flag too, so that it is said once and
    /// taken back once.
    pub(super) fn saying_no_sound_in(mut self, flag: Arc<AtomicBool>) -> Self {
        self.no_sound = flag;
        self
    }

    /// Takes any number of samples, with the channels side by side.
    pub fn push(&mut self, samples: &[f32], now: Instant) {
        self.watch_for_zeros(samples);

        let channels = self.format.channels.max(1);
        self.mono.clear();
        for sample in samples {
            self.sum += sample;
            self.summed += 1;
            if self.summed == channels {
                self.mono.push(self.sum / channels as f32);
                self.sum = 0.0;
                self.summed = 0;
            }
        }
        self.resampler.push(&self.mono, &mut self.resampled);

        let mut resampled = mem::take(&mut self.resampled);
        let mut frames = resampled.chunks_exact(ECHO_FRAME);
        for frame in &mut frames {
            self.clean(frame);
        }
        let rest = frames.remainder().len();
        resampled.drain(..resampled.len() - rest);
        self.resampled = resampled;

        self.send_level(now);
    }

    fn watch_for_zeros(&mut self, samples: &[f32]) {
        if samples.iter().any(|sample| *sample != 0.0) {
            self.zeros = 0;
            if self.no_sound.swap(false, Ordering::Relaxed) {
                self.events.unbounded_send(SoundEvent::SoundArriving).ok();
            }
            return;
        }
        self.zeros += samples.len() as u64;
        let limit =
            NO_SOUND_AFTER.as_secs() * self.format.rate as u64 * self.format.channels as u64;
        if self.zeros >= limit && !self.no_sound.swap(true, Ordering::Relaxed) {
            self.events.unbounded_send(SoundEvent::NoSoundArriving).ok();
        }
    }

    fn clean(&mut self, samples: &[f32]) {
        let mut frame = [0; ECHO_FRAME];
        for (sample, cleaned) in samples.iter().zip(&mut frame) {
            *cleaned = to_i16(*sample);
        }
        self.echo.heard(&mut frame);

        let own_voice = self.own_voice.load(Ordering::Relaxed);
        if !own_voice {
            let power = frame
                .iter()
                .map(|sample| (*sample as f32 / 32_768.0).powi(2))
                .sum::<f32>();
            self.loudest = self.loudest.max(level((power / ECHO_FRAME as f32).sqrt()));
        }

        let mut left = frame.as_slice();
        while !left.is_empty() {
            let (now, later) = left.split_at(left.len().min(FRAME - self.frame.len()));
            self.frame.extend_from_slice(now);
            left = later;
            if self.frame.len() == FRAME {
                (self.sink)(&self.frame, own_voice);
                self.frame.clear();
            }
        }
    }

    fn send_level(&mut self, now: Instant) {
        if self
            .level_sent
            .is_some_and(|sent| now.saturating_duration_since(sent) < LEVEL_EVERY)
        {
            return;
        }
        let mut level = mem::take(&mut self.loudest);
        if level < LEAST_LEVEL {
            if self.last_level == 0.0 {
                return;
            }
            level = 0.0;
        }
        self.last_level = level;
        self.level_sent = Some(now);
        self.events.unbounded_send(SoundEvent::Level(level)).ok();
    }
}

/// How high the line stands for a loudness: 0 at -45 dB and below, 1 at -15 dB.
pub fn level(rms: f32) -> f32 {
    let decibels = 20.0 * rms.max(1e-6).log10();
    ((decibels + 45.0) / 30.0).clamp(0.0, 1.0)
}

pub(super) fn to_i16(sample: f32) -> i16 {
    (sample * 32_767.0) as i16
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use futures::channel::mpsc::{UnboundedReceiver, unbounded};
    use parking_lot::Mutex;
    use rand::{Rng as _, SeedableRng as _, rngs::StdRng};

    use super::*;

    struct Heard {
        capture: Capture,
        events: UnboundedReceiver<SoundEvent>,
        frames: Arc<Mutex<Vec<(usize, bool)>>>,
        own_voice: Arc<AtomicBool>,
        now: Instant,
    }

    impl Heard {
        fn new(rate: u32, channels: u16) -> Self {
            let (sender, events) = unbounded();
            let frames = Arc::new(Mutex::new(Vec::new()));
            let own_voice = Arc::new(AtomicBool::new(false));
            let sink = {
                let frames = frames.clone();
                Box::new(move |samples: &[i16], own_voice| {
                    frames.lock().push((samples.len(), own_voice));
                })
            };
            Self {
                capture: Capture::new(
                    Format { rate, channels },
                    Echo::default(),
                    own_voice.clone(),
                    sink,
                    sender,
                ),
                events,
                frames,
                own_voice,
                now: Instant::now(),
            }
        }

        /// In pieces of 10 ms, with the clock moving along.
        fn hear(&mut self, samples: &[f32]) {
            let format = self.capture.format;
            let piece = format.rate as usize / 100 * format.channels as usize;
            for samples in samples.chunks(piece) {
                self.capture.push(samples, self.now);
                self.now += Duration::from_millis(10);
            }
        }

        fn events(&mut self) -> Vec<SoundEvent> {
            std::iter::from_fn(|| self.events.try_recv().ok()).collect()
        }

        fn levels(&mut self) -> Vec<f32> {
            self.events()
                .into_iter()
                .filter_map(|event| match event {
                    SoundEvent::Level(level) => Some(level),
                    _ => None,
                })
                .collect()
        }
    }

    fn noise(seconds: usize, rate: u32, decibels: f32) -> Vec<f32> {
        let mut random = StdRng::seed_from_u64(3);
        // Even noise between -1 and 1 has an RMS of 1/√3.
        let strength = 10_f32.powf(decibels / 20.0) * 3_f32.sqrt();
        (0..seconds * rate as usize)
            .map(|_| strength * random.random_range(-1.0..1.0))
            .collect()
    }

    fn loud_speech(seconds: usize, rate: u32) -> Vec<f32> {
        (0..seconds * rate as usize)
            .map(|index| {
                let time = index as f32 / rate as f32;
                let syllable = (2.0 * PI * 4.0 * time).sin().abs();
                let buzz = (1..12)
                    .map(|harmonic| (2.0 * PI * 140.0 * harmonic as f32 * time).sin())
                    .sum::<f32>();
                0.12 * syllable * buzz
            })
            .collect()
    }

    #[test]
    fn test_the_level_runs_from_45_to_15_decibels() {
        let at = |decibels: f32| level(10_f32.powf(decibels / 20.0));
        assert_eq!(level(0.0), 0.0);
        assert!(at(-45.0).abs() < 1e-4);
        assert!((at(-30.0) - 0.5).abs() < 1e-4);
        assert!((at(-15.0) - 1.0).abs() < 1e-4);
        assert_eq!(at(0.0), 1.0);
    }

    #[test]
    fn test_quiet_sends_no_levels() {
        let mut heard = Heard::new(48_000, 1);
        heard.hear(&noise(10, 48_000, -55.0));
        let levels = heard.levels();
        assert!(
            levels.len() <= 1 && levels.iter().all(|level| *level == 0.0),
            "{levels:?}"
        );
    }

    #[test]
    fn test_levels_are_limited() {
        let mut heard = Heard::new(48_000, 1);
        heard.hear(&loud_speech(1, 48_000));
        let levels = heard.levels();
        assert!((10..=31).contains(&levels.len()), "{}", levels.len());
        assert!(levels.iter().all(|level| (0.0..=1.0).contains(level)));
        assert!(levels.iter().any(|level| *level > 0.3));

        heard.hear(&vec![0.0; 48_000]);
        let levels = heard.levels();
        assert_eq!(levels.last(), Some(&0.0));
        assert_eq!(levels.iter().filter(|level| **level == 0.0).count(), 1);
    }

    #[test]
    fn test_the_line_never_bends_for_our_own_voice() {
        let mut heard = Heard::new(48_000, 1);
        heard.own_voice.store(true, Ordering::Relaxed);
        heard.hear(&loud_speech(1, 48_000));
        assert!(heard.levels().iter().all(|level| *level == 0.0));
        let frames = heard.frames.lock();
        assert!(!frames.is_empty());
        assert!(frames.iter().all(|(_, own_voice)| *own_voice));
    }

    #[test]
    fn test_frames_are_512_samples() {
        for channels in [1, 2, 4] {
            for piece in [1, 7, 441, 1_024, 100_000] {
                let mut heard = Heard::new(48_000, channels);
                let samples = vec![0.1; 48_000 * channels as usize];
                for samples in samples.chunks(piece) {
                    heard.capture.push(samples, heard.now);
                }
                let frames = heard.frames.lock();
                // One second less the delay of the filter, in whole 10 ms.
                assert_eq!(frames.len(), 30, "{channels} channels, {piece} samples");
                assert!(frames.iter().all(|(samples, _)| *samples == FRAME));
            }
        }
    }

    #[test]
    fn test_only_zeros_is_no_sound() {
        let mut heard = Heard::new(48_000, 2);
        heard.hear(&vec![0.0; 2 * 48_000 * 29 / 10]);
        assert_eq!(heard.events(), []);
        heard.hear(&vec![0.0; 2 * 48_000 * 6]);
        assert_eq!(heard.events(), [SoundEvent::NoSoundArriving]);
        heard.hear(&[0.0, 0.0001]);
        assert_eq!(heard.events(), [SoundEvent::SoundArriving]);
    }
}
