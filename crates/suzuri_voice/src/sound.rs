pub mod capture;
pub mod devices;
pub mod echo;
pub mod playback;
pub mod resample;

use std::time::Duration;

use suzuri_voice_helper::protocol::PieceId;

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
