use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use suzuri_voice_helper::protocol::PieceId;

use super::{Position, SoundEvent};

/// Samples a second of all that is played, with one channel.
pub const PLAYBACK_RATE: u32 = 48_000;
/// 60 ms.
const FADE: usize = 2_880;
/// The loudspeaker asks for sound every few hundredths of a second. After so
/// long without a call there is none, and a fade would wait for the next one.
const NOT_RUNNING_AFTER: Duration = Duration::from_millis(500);
const LETTER: Duration = Duration::from_millis(65);

/// The queue of what is to be said, and where in it the listener is.
///
/// Every sample given to the device is counted, silence too. What is heard at
/// a moment is the count from before the last call, less what the device still
/// held then, plus the time since.
#[derive(Default)]
pub struct Playback {
    pieces: VecDeque<Piece>,
    fade: VecDeque<f32>,
    given: u64,
    /// The count behind the last sample that was not silence.
    sound_until: u64,
    last_call: Option<Call>,
    refused_through: Option<PieceId>,
}

#[derive(Clone, Copy)]
struct Call {
    at: Instant,
    delay: Duration,
    given_before: u64,
}

struct Piece {
    id: PieceId,
    waiting: VecDeque<f32>,
    length: u64,
    /// What is left of the silence after the piece, once all its sound has come.
    pause: Option<u64>,
    stretches: Vec<Stretch>,
    begun: Option<u64>,
    started: bool,
    /// It stays in the queue until its pause is over.
    ended: bool,
}

/// Sound given without a gap. A piece has several when it ran dry.
struct Stretch {
    /// Counted in all that was given to the device.
    start: u64,
    /// Counted in the piece.
    offset: u64,
    length: u64,
}

impl Playback {
    /// Adds to the end of a piece, which joins the queue if it is new.
    pub fn push(&mut self, piece: PieceId, samples: Vec<f32>) {
        if samples.is_empty() || self.refuses(piece) {
            return;
        }
        let piece = self.piece(piece);
        piece.length += samples.len() as u64;
        piece.waiting.extend(samples);
    }

    /// No more sound comes for the piece.
    pub fn finish(&mut self, piece: PieceId, pause_after: Duration) {
        if self.refuses(piece) {
            return;
        }
        self.piece(piece).pause = Some(samples_in(pause_after));
    }

    fn refuses(&self, piece: PieceId) -> bool {
        self.refused_through.is_some_and(|through| piece <= through)
    }

    fn piece(&mut self, id: PieceId) -> &mut Piece {
        let index = match self.pieces.iter().position(|piece| piece.id == id) {
            Some(index) => index,
            None => {
                self.pieces.push_back(Piece {
                    id,
                    waiting: VecDeque::new(),
                    length: 0,
                    pause: None,
                    stretches: Vec::new(),
                    begun: None,
                    started: false,
                    ended: false,
                });
                self.pieces.len() - 1
            }
        };
        &mut self.pieces[index]
    }

    pub fn has_to_play(&self) -> bool {
        self.pieces.iter().any(|piece| !piece.ended)
    }

    /// Fills the next stretch for the device, of which the first sample is
    /// heard after `delay`.
    pub fn fill(
        &mut self,
        out: &mut [f32],
        delay: Duration,
        now: Instant,
        events: &mut Vec<SoundEvent>,
    ) {
        self.last_call = Some(Call {
            at: now,
            delay,
            given_before: self.given,
        });

        let faded = self.fade.len().min(out.len());
        for (out, sample) in out.iter_mut().zip(self.fade.drain(..faded)) {
            *out = sample;
        }
        self.given += faded as u64;
        if faded > 0 {
            self.sound_until = self.given;
        }

        let mut left = &mut out[faded..];
        for piece in &mut self.pieces {
            if left.is_empty() {
                break;
            }
            let voiced = piece.give(left, self.given);
            if voiced > 0 {
                self.given += voiced as u64;
                self.sound_until = self.given;
                left = &mut left[voiced..];
            }
            if !piece.waiting.is_empty() {
                break;
            }
            let Some(pause) = &mut piece.pause else {
                break;
            };
            piece.begun.get_or_insert(self.given);
            let silent = (*pause).min(left.len() as u64) as usize;
            left[..silent].fill(0.0);
            *pause -= silent as u64;
            self.given += silent as u64;
            left = &mut left[silent..];
            if *pause > 0 {
                break;
            }
        }
        left.fill(0.0);
        self.given += left.len() as u64;

        self.tell(now, events);
    }

    fn tell(&mut self, now: Instant, events: &mut Vec<SoundEvent>) {
        let Some(heard) = self.heard(now) else {
            return;
        };
        for piece in self.pieces.iter_mut().filter(|piece| !piece.ended) {
            if !piece.started {
                if piece.begun.is_none_or(|begun| begun as i64 > heard) {
                    break;
                }
                piece.started = true;
                events.push(SoundEvent::PieceStarted { piece: piece.id });
            }
            if piece.pause.is_none() || !piece.waiting.is_empty() || piece.end() as i64 > heard {
                break;
            }
            piece.ended = true;
            events.push(SoundEvent::PieceEnded { piece: piece.id });
        }
        while self
            .pieces
            .front()
            .is_some_and(|piece| piece.ended && piece.pause == Some(0))
        {
            self.pieces.pop_front();
        }
    }

    /// How far the listener is in all that was given. Negative until the
    /// first sample is through the device.
    fn heard(&self, now: Instant) -> Option<i64> {
        let call = self.last_call?;
        let since = now.saturating_duration_since(call.at);
        let heard =
            call.given_before as i64 + samples_in(since) as i64 - samples_in(call.delay) as i64;
        Some(heard.min(self.given as i64))
    }

    /// Falls silent within 60 ms and forgets every piece up to `through`,
    /// also those that are still to come. Says where the voice was.
    pub fn stop(&mut self, through: PieceId, now: Instant) -> Option<Position> {
        let position = self.position(now);
        self.refused_through = self.refused_through.max(Some(through));

        let running = self
            .last_call
            .is_some_and(|call| now.saturating_duration_since(call.at) < NOT_RUNNING_AFTER);
        let playing = self
            .pieces
            .iter()
            .find(|piece| !piece.waiting.is_empty() || piece.pause.is_none())
            .filter(|piece| piece.id <= through && !piece.stretches.is_empty());
        if !running {
            self.fade.clear();
        } else if self.fade.is_empty()
            && let Some(playing) = playing
        {
            self.fade = playing
                .waiting
                .iter()
                .copied()
                .chain(std::iter::repeat(0.0))
                .take(FADE)
                .enumerate()
                .map(|(index, sample)| sample * (1.0 - (index + 1) as f32 / FADE as f32))
                .collect();
        }
        self.pieces.retain(|piece| piece.id > through);
        position
    }

    /// The piece that is heard now, and how much of it.
    pub fn position(&self, now: Instant) -> Option<Position> {
        let heard = self.heard(now)?;
        let piece = self
            .pieces
            .iter()
            .rev()
            .find(|piece| piece.begun.is_some_and(|begun| begun as i64 <= heard))
            .filter(|piece| !piece.ended)?;
        let played = piece
            .stretches
            .iter()
            .rev()
            .find_map(|stretch| {
                let heard = heard.checked_sub_unsigned(stretch.start)?;
                (heard >= 0).then(|| stretch.offset + (heard as u64).min(stretch.length))
            })
            .unwrap_or_default();
        Some(Position {
            piece: piece.id,
            played: time_of(played),
            of: piece.pause.map(|_| time_of(piece.length)),
        })
    }

    /// Whether a voice is on its way to the ear, or there.
    pub fn sounding(&self, now: Instant) -> bool {
        self.heard(now)
            .is_some_and(|heard| heard.max(0) < self.sound_until as i64)
    }
}

impl Piece {
    /// Copies as much sound as there is room for, and says how much it was.
    fn give(&mut self, out: &mut [f32], given: u64) -> usize {
        let count = self.waiting.len().min(out.len());
        if count == 0 {
            return 0;
        }
        for (out, sample) in out.iter_mut().zip(self.waiting.drain(..count)) {
            *out = sample;
        }
        self.begun.get_or_insert(given);
        match self.stretches.last_mut() {
            Some(last) if last.start + last.length == given => last.length += count as u64,
            last => {
                let offset = last.map_or(0, |last| last.offset + last.length);
                self.stretches.push(Stretch {
                    start: given,
                    offset,
                    length: count as u64,
                });
            }
        }
        count
    }

    fn end(&self) -> u64 {
        self.stretches
            .last()
            .map(|last| last.start + last.length)
            .or(self.begun)
            .unwrap_or_default()
    }
}

/// How many bytes of a text had been said, always at the edge of a letter.
/// Before the length of the piece is known, every letter counts the same time.
pub fn spoken_until(text: &str, position: &Position) -> usize {
    let letters = match position.of {
        Some(of) if position.played >= of => return text.len(),
        Some(of) => text.chars().count() as u128 * position.played.as_nanos() / of.as_nanos(),
        None => position.played.as_nanos() / LETTER.as_nanos(),
    };
    text.char_indices()
        .nth(letters as usize)
        .map_or(text.len(), |(index, _)| index)
}

fn samples_in(time: Duration) -> u64 {
    (time.as_nanos() * PLAYBACK_RATE as u128 / 1_000_000_000) as u64
}

fn time_of(samples: u64) -> Duration {
    Duration::from_nanos(samples * 1_000_000_000 / PLAYBACK_RATE as u64)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const RATE: usize = PLAYBACK_RATE as usize;
    const MS: usize = RATE / 1000;

    /// A loudspeaker that asks for 10 ms at a time.
    struct Speaker {
        playback: Playback,
        now: Instant,
        delay: Duration,
        events: Vec<SoundEvent>,
    }

    impl Speaker {
        fn new(delay: u64) -> Self {
            Self {
                playback: Playback::default(),
                now: Instant::now(),
                delay: Duration::from_millis(delay),
                events: Vec::new(),
            }
        }

        fn fill(&mut self, samples: usize) -> Vec<f32> {
            let mut out = vec![9.0; samples];
            self.playback
                .fill(&mut out, self.delay, self.now, &mut self.events);
            self.now += Duration::from_nanos(samples as u64 * 1_000_000_000 / RATE as u64);
            out
        }

        fn play(&mut self, milliseconds: usize) -> Vec<f32> {
            (0..milliseconds / 10)
                .flat_map(|_| self.fill(10 * MS))
                .collect()
        }

        fn events(&mut self) -> Vec<SoundEvent> {
            std::mem::take(&mut self.events)
        }

        fn stop(&mut self, through: PieceId) -> Option<Position> {
            self.playback.stop(through, self.now)
        }
    }

    fn ramp(samples: usize) -> Vec<f32> {
        (0..samples).map(|index| (index + 1) as f32 / 1e6).collect()
    }

    fn started(piece: PieceId) -> SoundEvent {
        SoundEvent::PieceStarted { piece }
    }

    fn ended(piece: PieceId) -> SoundEvent {
        SoundEvent::PieceEnded { piece }
    }

    fn ms(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    #[test]
    fn test_pieces_follow_each_other() {
        let mut speaker = Speaker::new(0);
        let first = ramp(1_234);
        let second = ramp(777);
        speaker.playback.push(1, first[..500].to_vec());
        speaker.playback.push(1, first[500..].to_vec());
        speaker.playback.finish(1, ms(150));
        speaker.playback.push(2, second.clone());
        speaker.playback.finish(2, ms(150));

        let mut expected = first;
        expected.extend(vec![0.0; 150 * MS]);
        expected.extend(second);
        expected.resize(300 * MS, 0.0);
        assert_eq!(speaker.play(300), expected);
        assert_eq!(
            speaker.events(),
            [started(1), ended(1), started(2), ended(2)]
        );
    }

    #[test]
    fn test_started_is_when_it_is_heard() {
        let mut speaker = Speaker::new(40);
        speaker.playback.push(1, ramp(RATE));
        speaker.play(40);
        assert_eq!(speaker.events(), []);
        speaker.play(10);
        assert_eq!(speaker.events(), [started(1)]);
    }

    #[test]
    fn test_ended_after_finish_only() {
        let mut speaker = Speaker::new(0);
        speaker.playback.push(1, ramp(20 * MS));
        speaker.play(100);
        assert_eq!(speaker.events(), [started(1)]);
        assert_eq!(
            speaker.playback.position(speaker.now),
            Some(Position {
                piece: 1,
                played: ms(20),
                of: None
            })
        );

        speaker.playback.push(1, ramp(20 * MS));
        assert_eq!(speaker.play(100)[..20 * MS], ramp(20 * MS));
        assert_eq!(speaker.events(), []);
        speaker.playback.finish(1, ms(150));
        speaker.play(400);
        assert_eq!(speaker.events(), [ended(1)]);
    }

    #[test]
    fn test_an_empty_piece_starts_and_ends() {
        let mut speaker = Speaker::new(20);
        speaker.playback.push(1, ramp(10 * MS));
        speaker.playback.finish(1, Duration::ZERO);
        speaker.playback.push(2, Vec::new());
        speaker.playback.finish(2, Duration::ZERO);
        speaker.play(200);
        assert_eq!(
            speaker.events(),
            [started(1), ended(1), started(2), ended(2)]
        );
    }

    #[test]
    fn test_stop_fades_in_60_ms() {
        let mut speaker = Speaker::new(0);
        speaker.playback.push(1, vec![0.5; RATE]);
        speaker.playback.finish(1, ms(150));
        speaker.playback.push(2, vec![0.5; RATE]);
        speaker.play(100);
        speaker.stop(2);

        let after = speaker.play(1_000);
        assert!(after[..FADE - 1].iter().all(|sample| *sample > 0.0));
        assert!(after[..FADE].is_sorted_by(|a, b| a > b));
        assert!(after[FADE - 1..].iter().all(|sample| *sample == 0.0));
        assert_eq!(speaker.events(), [started(1)]);
        assert_eq!(speaker.playback.position(speaker.now), None);
    }

    #[test]
    fn test_the_fade_does_not_click() {
        let tone = (0..RATE)
            .map(|index| (index as f32 * 220.0 * std::f32::consts::TAU / RATE as f32).sin())
            .collect::<Vec<_>>();
        let largest_step = |samples: &[f32]| {
            samples
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).abs())
                .fold(0.0, f32::max)
        };
        let allowed = largest_step(&tone) + 1.0 / FADE as f32 + 1e-6;
        let mut speaker = Speaker::new(0);
        speaker.playback.push(1, tone);
        let mut all = speaker.play(120);
        speaker.stop(1);
        all.extend(speaker.play(120));
        assert!(largest_step(&all) <= allowed);
    }

    #[test]
    fn test_stop_says_where_it_was() {
        let mut speaker = Speaker::new(40);
        speaker.playback.push(7, ramp(2 * RATE));
        speaker.playback.finish(7, ms(150));
        speaker.play(1_000);
        assert_eq!(
            speaker.stop(7),
            Some(Position {
                piece: 7,
                played: ms(960),
                of: Some(ms(2_000))
            })
        );
    }

    #[test]
    fn test_stop_just_after_a_change_names_the_earlier_piece() {
        let mut speaker = Speaker::new(40);
        speaker.playback.push(1, ramp(100 * MS));
        speaker.playback.finish(1, Duration::ZERO);
        speaker.playback.push(2, ramp(100 * MS));
        speaker.play(110);
        assert_eq!(
            speaker.stop(2),
            Some(Position {
                piece: 1,
                played: ms(70),
                of: Some(ms(100))
            })
        );
    }

    #[test]
    fn test_stop_with_nothing_playing_is_none() {
        let mut speaker = Speaker::new(0);
        assert_eq!(speaker.stop(0), None);
        speaker.playback.push(1, ramp(10 * MS));
        speaker.playback.finish(1, Duration::ZERO);
        speaker.play(50);
        assert_eq!(speaker.stop(1), None);
        assert!(speaker.play(100).iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn test_a_piece_added_after_stop_is_clean() {
        let mut speaker = Speaker::new(0);
        speaker.playback.push(1, vec![0.5; RATE]);
        speaker.play(100);
        speaker.stop(1);
        speaker.playback.push(2, ramp(100 * MS));
        speaker.playback.finish(2, Duration::ZERO);
        let after = speaker.play(300);
        assert_eq!(after[FADE..][..100 * MS], ramp(100 * MS));
    }

    #[test]
    fn test_a_late_piece_after_stop_is_silent() {
        let mut speaker = Speaker::new(0);
        speaker.stop(3);
        speaker.playback.push(3, vec![0.5; 100 * MS]);
        speaker.playback.finish(3, ms(150));
        speaker.playback.push(2, vec![0.5; 100 * MS]);
        assert!(speaker.play(200).iter().all(|sample| *sample == 0.0));
        assert_eq!(speaker.events(), []);

        speaker.playback.push(4, ramp(100 * MS));
        speaker.playback.finish(4, ms(150));
        assert_eq!(speaker.play(300)[..100 * MS], ramp(100 * MS));
        assert_eq!(speaker.events(), [started(4), ended(4)]);
    }

    #[test]
    fn test_a_piece_behind_the_stopped_ones_stays() {
        let mut speaker = Speaker::new(0);
        speaker.playback.push(1, vec![0.5; RATE]);
        speaker.playback.finish(1, ms(150));
        speaker.playback.push(2, ramp(100 * MS));
        speaker.playback.finish(2, Duration::ZERO);
        speaker.play(100);
        speaker.stop(1);
        assert_eq!(speaker.play(200)[FADE..][..100 * MS], ramp(100 * MS));
    }

    #[test]
    fn test_a_fade_does_not_wait_for_a_new_loudspeaker() {
        let mut speaker = Speaker::new(0);
        speaker.playback.push(1, vec![0.5; RATE]);
        speaker.play(100);
        speaker.now += ms(2_000);
        speaker.stop(1);
        assert!(speaker.play(100).iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn test_time_between_fills_counts() {
        let mut speaker = Speaker::new(0);
        speaker.playback.push(1, ramp(RATE));
        speaker.play(100);
        let start = speaker.now - ms(10);
        let played = |after| {
            speaker
                .playback
                .position(start + ms(after))
                .map(|position| position.played)
        };
        assert_eq!(played(0), Some(ms(90)));
        assert_eq!(played(4), Some(ms(94)));
        assert_eq!(played(10), Some(ms(100)));
        assert_eq!(played(5_000), Some(ms(100)));
    }

    #[test]
    fn test_sounding_lasts_until_it_is_heard() {
        let mut speaker = Speaker::new(40);
        assert!(!speaker.playback.sounding(speaker.now));
        speaker.play(50);
        assert!(!speaker.playback.sounding(speaker.now));
        speaker.playback.push(1, vec![0.5; 100 * MS]);
        speaker.play(100);
        assert!(speaker.playback.sounding(speaker.now + ms(10)));
        speaker.play(30);
        assert!(speaker.playback.sounding(speaker.now));
        speaker.play(20);
        assert!(!speaker.playback.sounding(speaker.now));
    }

    #[test]
    fn spoken_until_stays_in_the_text() {
        let text = "La flèche dépend de la portée, élevée au cube à l’été.";
        let at = |played, of| {
            let position = Position {
                piece: 1,
                played: ms(played),
                of,
            };
            spoken_until(text, &position)
        };
        for played in 0..5_000 {
            for of in [None, Some(ms(3_000)), Some(Duration::ZERO)] {
                let spoken = at(played, of);
                assert!(spoken <= text.len() && text.is_char_boundary(spoken));
            }
        }
        assert_eq!(at(0, None), 0);
        assert_eq!(at(0, Some(ms(3_000))), 0);
        assert!(at(1_500, Some(ms(3_000))).abs_diff(text.len() / 2) <= 3);
        assert_eq!(at(3_000, Some(ms(3_000))), text.len());
        assert_eq!(at(10 * 65, None), "La flèche ".len());
        assert_eq!(at(60_000, None), text.len());
        assert_eq!(
            spoken_until(
                "",
                &Position {
                    piece: 1,
                    played: ms(5),
                    of: None
                }
            ),
            0
        );
    }
}
