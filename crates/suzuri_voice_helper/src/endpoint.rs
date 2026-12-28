use crate::protocol::{EndpointConfig, Language, RATE};

/// A guess from less speech than this is often wrong.
const LEAST_SPEECH_FOR_LANGUAGE_MS: u32 = 4_000;
const LEAST_LANGUAGE_PROBABILITY: f32 = 0.9;
const LEAST_ALLOWED_MASS: f32 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub enum Endpoint {
    Started,
    /// The question may be over. An `Ended` with the same `speech_ms` follows
    /// when it is, and otherwise speech goes on.
    Paused {
        audio: Vec<f32>,
        speech_ms: u32,
    },
    /// `audio` is empty when there was too little speech for a question.
    Ended {
        audio: Vec<f32>,
        speech_ms: u32,
    },
}

/// Finds where a question starts and where it is over. Time is counted in
/// samples, never by the clock, so sound may arrive faster than it was spoken.
pub struct Endpointer {
    config: EndpointConfig,
    /// The clip in progress, or the last moments of silence.
    sound: Vec<f32>,
    /// Samples since the first speaking frame. Zero while nobody speaks.
    since_speech_began: usize,
    speech: usize,
    quiet: usize,
    started: bool,
    /// The silence at the end has been told.
    paused: bool,
}

impl Endpointer {
    pub fn new(config: EndpointConfig) -> Self {
        Self {
            config,
            sound: Vec::new(),
            since_speech_began: 0,
            speech: 0,
            quiet: 0,
            started: false,
            paused: false,
        }
    }

    /// Takes the next frame, how likely it holds speech, and whether our own
    /// voice sounds. Every `Started` is followed by one `Ended`, with any number
    /// of `Paused` between them.
    pub fn frame(&mut self, frame: &[f32], probability: f32, own_voice: bool) -> Option<Endpoint> {
        self.sound.extend_from_slice(frame);
        let threshold = if self.since_speech_began > 0 {
            self.config.end
        } else {
            self.config.start
        };
        let speaking = probability >= threshold;
        if !speaking && !self.started {
            self.wait_for_speech(samples(self.config.before_ms));
            return None;
        }

        self.since_speech_began += frame.len();
        if speaking {
            self.speech += frame.len();
            self.quiet = 0;
            self.paused = false;
        } else {
            self.quiet += frame.len();
        }

        if !self.started {
            let start_ms = if own_voice {
                self.config.start_ms_over_voice
            } else {
                self.config.start_ms
            };
            self.started = self.speech >= samples(start_ms);
            return self.started.then_some(Endpoint::Started);
        }
        let over = self.quiet >= samples(self.config.pause_ms)
            || self.since_speech_began >= samples(self.config.longest_ms);
        if over {
            return Some(self.end());
        }
        let pause = !speaking
            && !self.paused
            && self.quiet >= samples(self.config.early_ms)
            && self.is_long_enough();
        self.paused |= pause;
        pause.then(|| Endpoint::Paused {
            audio: self.sound.clone(),
            speech_ms: milliseconds(self.speech),
        })
    }

    fn is_long_enough(&self) -> bool {
        self.speech >= samples(self.config.least_speech_ms)
    }

    pub(crate) fn finish(&mut self) -> Option<Endpoint> {
        let last = self.started.then(|| self.end());
        self.forget();
        last
    }

    /// Drops the clip in progress. It gets no `Ended`.
    pub fn forget(&mut self) {
        self.wait_for_speech(0);
    }

    fn end(&mut self) -> Endpoint {
        let speech_ms = milliseconds(self.speech);
        let audio = if self.is_long_enough() {
            self.sound.clone()
        } else {
            Vec::new()
        };
        // Only silence is kept for the next clip, or a word would be heard twice.
        self.wait_for_speech(self.quiet.min(samples(self.config.before_ms)));
        Endpoint::Ended { audio, speech_ms }
    }

    fn wait_for_speech(&mut self, sound_to_keep: usize) {
        self.sound
            .drain(..self.sound.len().saturating_sub(sound_to_keep));
        self.since_speech_began = 0;
        self.speech = 0;
        self.quiet = 0;
        self.started = false;
        self.paused = false;
    }
}

pub(crate) fn samples(milliseconds: u32) -> usize {
    (u64::from(milliseconds) * u64::from(RATE) / 1_000) as usize
}

fn milliseconds(samples: usize) -> u32 {
    (samples as u64 * 1_000 / u64::from(RATE)) as u32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guess {
    pub language: Language,
    /// How likely this language is among those the app knows.
    pub probability: f32,
    /// How likely the speech is in one of the languages the app knows at all.
    pub allowed_mass: f32,
}

/// Whether a guess could change the language, so that it is worth making one.
pub fn language_can_change(speech_ms: u32) -> bool {
    speech_ms >= LEAST_SPEECH_FOR_LANGUAGE_MS
}

/// The language to recognise a clip in.
pub fn language_heard(current: Language, speech_ms: u32, guess: Option<Guess>) -> Language {
    match guess {
        Some(guess)
            if language_can_change(speech_ms)
                && guess.probability >= LEAST_LANGUAGE_PROBABILITY
                && guess.allowed_mass >= LEAST_ALLOWED_MASS =>
        {
            guess.language
        }
        _ => current,
    }
}

#[cfg(test)]
mod tests {
    use rand::{Rng as _, SeedableRng as _, rngs::StdRng};

    use super::*;
    use crate::protocol::FRAME;

    const QUIET: f32 = 0.05;
    const SPEECH: f32 = 0.9;

    /// Without the pauses, which have a test of their own.
    fn feed(
        endpointer: &mut Endpointer,
        frames: usize,
        probability: f32,
        own_voice: bool,
    ) -> Vec<Endpoint> {
        let mut endpoints = feed_with_pauses(endpointer, frames, probability, own_voice);
        endpoints.retain(|endpoint| !matches!(endpoint, Endpoint::Paused { .. }));
        endpoints
    }

    fn endpointer() -> Endpointer {
        Endpointer::new(EndpointConfig::default())
    }

    fn feed_with_pauses(
        endpointer: &mut Endpointer,
        frames: usize,
        probability: f32,
        own_voice: bool,
    ) -> Vec<Endpoint> {
        (0..frames)
            .filter_map(|_| endpointer.frame(&[probability; FRAME], probability, own_voice))
            .collect()
    }

    #[track_caller]
    fn ended(endpoints: &[Endpoint]) -> (&[f32], u32) {
        match endpoints {
            [Endpoint::Ended { audio, speech_ms }] => (audio, *speech_ms),
            other => panic!("expected one end, got {} endpoints", other.len()),
        }
    }

    #[test]
    fn test_a_pause_of_350_ms_ends_a_question() {
        let mut endpointer = endpointer();
        assert_eq!(
            feed(&mut endpointer, 30, SPEECH, false),
            [Endpoint::Started]
        );
        assert_eq!(feed(&mut endpointer, 10, QUIET, false), []);
        assert_eq!(feed(&mut endpointer, 10, SPEECH, false), []);
        assert_eq!(feed(&mut endpointer, 10, QUIET, false), []);
        let end = feed(&mut endpointer, 1, QUIET, false);
        let (audio, speech_ms) = ended(&end);
        assert_eq!(speech_ms, 40 * 32);
        assert_eq!(audio.len(), 61 * FRAME);
        assert_eq!(feed(&mut endpointer, 100, QUIET, false), []);
    }

    #[test]
    fn test_a_pause_is_told_once_before_the_end() {
        let mut endpointer = endpointer();
        feed_with_pauses(&mut endpointer, 20, SPEECH, false);
        for speech in [20, 30] {
            assert_eq!(feed_with_pauses(&mut endpointer, 6, QUIET, false), []);
            let pause = feed_with_pauses(&mut endpointer, 1, QUIET, false);
            let [Endpoint::Paused { audio, speech_ms }] = pause.as_slice() else {
                panic!("no pause after 224 ms of silence");
            };
            assert_eq!(*speech_ms, speech * 32);
            assert_eq!(audio.first(), Some(&SPEECH));
            assert_eq!(audio.last(), Some(&QUIET));
            assert_eq!(feed_with_pauses(&mut endpointer, 3, QUIET, false), []);
            if speech == 20 {
                assert_eq!(feed_with_pauses(&mut endpointer, 10, SPEECH, false), []);
            }
        }
        let end = feed_with_pauses(&mut endpointer, 1, QUIET, false);
        assert_eq!(ended(&end).1, 30 * 32);
    }

    #[test]
    fn test_a_cough_has_no_pause() {
        let mut endpointer = endpointer();
        feed_with_pauses(&mut endpointer, 7, SPEECH, false);
        let endpoints = feed_with_pauses(&mut endpointer, 11, QUIET, false);
        assert!(ended(&endpoints).0.is_empty());
    }

    #[test]
    fn test_the_beginning_is_not_cut_off() {
        let mut endpointer = endpointer();
        for number in 0..50 {
            endpointer.frame(&[number as f32; FRAME], QUIET, false);
        }
        feed(&mut endpointer, 20, SPEECH, false);
        let end = feed(&mut endpointer, 11, QUIET, false);
        let (audio, _) = ended(&end);
        let before = 300 * 16;
        assert_eq!(audio.len(), before + 31 * FRAME);
        assert_eq!(audio[0], 40.0);
        assert_eq!(audio[before - 1], 49.0);
        assert_eq!(audio[before], SPEECH);
    }

    #[test]
    fn test_a_click_does_not_start() {
        let mut endpointer = endpointer();
        for _ in 0..20 {
            assert_eq!(feed(&mut endpointer, 2, SPEECH, false), []);
            assert_eq!(feed(&mut endpointer, 1, QUIET, false), []);
        }
    }

    #[test]
    fn test_a_moment_of_doubt_does_not_break_the_start() {
        let mut endpointer = endpointer();
        assert_eq!(feed(&mut endpointer, 1, SPEECH, false), []);
        assert_eq!(feed(&mut endpointer, 1, 0.4, false), []);
        assert_eq!(feed(&mut endpointer, 1, SPEECH, false), [Endpoint::Started]);

        endpointer.forget();
        assert_eq!(feed(&mut endpointer, 100, 0.4, false), []);
    }

    #[test]
    fn test_talking_over_the_voice_needs_longer() {
        let mut endpointer = endpointer();
        assert_eq!(feed(&mut endpointer, 3, SPEECH, true), []);
        assert_eq!(feed(&mut endpointer, 1, QUIET, true), []);
        assert_eq!(feed(&mut endpointer, 5, SPEECH, true), []);
        assert_eq!(feed(&mut endpointer, 1, SPEECH, true), [Endpoint::Started]);
    }

    #[test]
    fn test_a_cough_ends_empty() {
        let mut endpointer = endpointer();
        assert_eq!(feed(&mut endpointer, 7, SPEECH, false), [Endpoint::Started]);
        assert_eq!(
            feed(&mut endpointer, 11, QUIET, false),
            [Endpoint::Ended {
                audio: Vec::new(),
                speech_ms: 224
            }]
        );
        feed(&mut endpointer, 8, SPEECH, false);
        let end = feed(&mut endpointer, 11, QUIET, false);
        assert!(!ended(&end).0.is_empty());
    }

    #[test]
    fn test_every_start_has_one_end() {
        let mut random = StdRng::seed_from_u64(7);
        let mut endpointer = endpointer();
        let mut going = false;
        let mut questions = 0;
        let mut probability = QUIET;
        let mut check = |endpoint: Option<Endpoint>| match endpoint {
            Some(Endpoint::Started) => {
                assert!(!going, "a start within a question");
                going = true;
            }
            Some(Endpoint::Ended { .. }) => {
                assert!(going, "an end without a start");
                going = false;
                questions += 1;
            }
            Some(Endpoint::Paused { .. }) => assert!(going, "a pause without a start"),
            None => {}
        };
        for _ in 0..10_000 {
            if random.random_bool(0.1) {
                probability = random.random_range(0.0..1.0);
            }
            check(endpointer.frame(&[0.0; FRAME], probability, random.random_bool(0.3)));
        }
        for _ in 0..11 {
            check(endpointer.frame(&[0.0; FRAME], QUIET, false));
        }
        assert!(!going);
        assert!(questions > 50, "only {questions} questions");
    }

    #[test]
    fn test_long_speech_is_cut_at_a_minute() {
        let mut endpointer = endpointer();
        feed(&mut endpointer, 20, QUIET, false);
        assert_eq!(
            feed(&mut endpointer, 1_874, SPEECH, false),
            [Endpoint::Started]
        );
        let end = feed(&mut endpointer, 1, SPEECH, false);
        let (audio, speech_ms) = ended(&end);
        assert_eq!(speech_ms, 60_000);
        assert_eq!(audio.len(), 300 * 16 + 1_875 * FRAME);

        assert_eq!(
            feed(&mut endpointer, 20, SPEECH, false),
            [Endpoint::Started]
        );
        let end = feed(&mut endpointer, 11, QUIET, false);
        let (audio, _) = ended(&end);
        assert_eq!(audio.len(), 31 * FRAME, "nothing is heard twice");
    }

    #[test]
    fn test_forgetting_a_clip() {
        let mut endpointer = endpointer();
        assert_eq!(
            feed(&mut endpointer, 20, SPEECH, false),
            [Endpoint::Started]
        );
        endpointer.forget();
        assert_eq!(feed(&mut endpointer, 20, QUIET, false), []);
        assert_eq!(
            feed(&mut endpointer, 20, SPEECH, false),
            [Endpoint::Started]
        );
        endpointer.forget();
        assert_eq!(
            feed(&mut endpointer, 20, SPEECH, false),
            [Endpoint::Started]
        );
        let end = feed(&mut endpointer, 11, QUIET, false);
        assert_eq!(ended(&end).0.len(), 31 * FRAME);
    }

    #[test]
    fn test_language_changes_only_after_a_long_clear_sentence() {
        let guess = |probability, allowed_mass| {
            Some(Guess {
                language: Language::French,
                probability,
                allowed_mass,
            })
        };
        let heard = |speech_ms, guess| language_heard(Language::English, speech_ms, guess);
        assert_eq!(heard(3_900, guess(0.95, 0.9)), Language::English);
        assert_eq!(heard(4_000, guess(0.95, 0.9)), Language::French);
        assert_eq!(heard(4_000, guess(0.8, 0.9)), Language::English);
        assert_eq!(heard(4_000, guess(0.95, 0.3)), Language::English);
        assert_eq!(heard(4_000, None), Language::English);
        assert!(!language_can_change(3_999));
        assert!(language_can_change(4_000));
    }
}
