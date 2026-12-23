//! What the app and the speech program say to each other.
//!
//! The app relies on two promises. Every `SpeechStarted` gets exactly one
//! `Heard`, with empty text for a cough or an error, unless `StopHearing` came
//! between. Every `Say` gets exactly one `Spoken`, also when the voice failed,
//! unless it was hushed.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const PROTOCOL: u32 = 1;
/// Samples a second of the sound that goes to the speech program.
pub const RATE: u32 = 16_000;
/// Samples in one frame, which is 32 ms.
pub const FRAME: usize = 512;

/// One thing to say. Always rising, never used twice.
pub type PieceId = u64;
/// One stretch of the student's speech.
pub type UtteranceId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    English,
    French,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::French => "fr",
        }
    }
}

/// When a question starts and when it is over.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EndpointConfig {
    /// The probability from which a frame counts as speech.
    pub start: f32,
    /// The probability below which speech counts as silence again.
    pub end: f32,
    pub start_ms: u32,
    /// In place of `start_ms` while our own voice sounds.
    pub start_ms_over_voice: u32,
    pub pause_ms: u32,
    pub least_speech_ms: u32,
    /// How much sound from before the first speaking frame is kept.
    pub before_ms: u32,
    pub longest_ms: u32,
}

impl Default for EndpointConfig {
    fn default() -> Self {
        Self {
            start: 0.5,
            end: 0.35,
            start_ms: 96,
            start_ms_over_voice: 192,
            pause_ms: 350,
            least_speech_ms: 250,
            before_ms: 300,
            longest_ms: 60_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceFile {
    pub language: Language,
    pub model: PathBuf,
    pub config: PathBuf,
    /// Added to everything this voice says, because the voices are not equally loud.
    pub gain_decibels: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub recogniser: PathBuf,
    pub activity: PathBuf,
    pub language_guess: Option<PathBuf>,
    pub voices: Vec<VoiceFile>,
    pub language: Language,
    pub endpoint: EndpointConfig,
    pub threads: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Start(Start),
    Say {
        piece: PieceId,
        text: String,
        language: Language,
    },
    /// Drops every piece up to and including this one.
    Hush {
        through: PieceId,
    },
    HearIn {
        language: Language,
    },
    /// Forgets the clip in progress and all that wait.
    StopHearing,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Component {
    Recogniser,
    Activity,
    LanguageGuess,
    Voice,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    Ready {
        protocol: u32,
        engines: String,
        load_ms: u32,
    },
    SpeechStarted {
        utterance: UtteranceId,
    },
    Heard {
        utterance: UtteranceId,
        text: String,
        language: Language,
        speech_ms: u32,
        recognise_ms: u32,
    },
    /// The answer to `StopHearing`.
    HearingStopped,
    /// All sound of this piece has been sent.
    Spoken {
        piece: PieceId,
        first_sound_ms: u32,
    },
    Failed {
        component: Component,
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ToHelper {
    Request(Request),
    Sound { own_voice: bool, samples: Vec<i16> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FromHelper {
    Reply(Reply),
    Voice {
        piece: PieceId,
        rate: u32,
        samples: Vec<i16>,
    },
}
