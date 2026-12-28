//! What the app and the speech program say to each other.
//!
//! The app relies on two promises. Every `SpeechStarted` gets exactly one
//! `Heard`, with empty text for a cough or an error, unless `StopHearing` came
//! between. Every `Say` gets exactly one `Spoken`, also when the voice failed,
//! unless it was hushed.

use std::path::PathBuf;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};

pub const PROTOCOL: u32 = 2;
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
    /// From this much silence on, the text is made already. It is thrown away
    /// when the speech goes on before `pause_ms`.
    pub early_ms: u32,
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
            early_ms: 200,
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
    /// This clip goes on from the one before it, so one text is made from the
    /// sound of both. Too late once it was heard.
    GoesOn {
        utterance: UtteranceId,
    },
    /// Forgets the clip in progress, all that wait, and what a clip could go
    /// on from.
    StopHearing,
    /// Ends the current clip, keeping its answer.
    FinishHearing,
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
        /// Of all the sound the text was made from.
        speech_ms: u32,
        recognise_ms: u32,
        /// The text holds the clip before it too, and what that one went on from.
        goes_on: bool,
    },
    /// The answer to `StopHearing`.
    HearingStopped,
    /// All speech starts before the pause have been reported.
    HearingFinished,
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

// On the pipe a message is one byte for its kind, its length as four bytes,
// least significant first, and that many bytes. The length does the framing,
// so a text may hold anything.
const KIND_JSON: u8 = 1;
/// To the speech program: one byte of flags, then samples at `RATE`.
const KIND_SOUND: u8 = 2;
/// To the app: the piece as eight bytes, the rate as four, then samples.
const KIND_VOICE: u8 = 3;
const HEAD: usize = 5;
/// Far above any real message. A length beyond it means the stream is broken.
const LONGEST_MESSAGE: usize = 4 * 1024 * 1024;
const OWN_VOICE: u8 = 1;

/// Encodes one message for the speech program.
pub fn encode_to_helper(message: &ToHelper) -> Result<Vec<u8>> {
    match message {
        ToHelper::Request(request) => encode(KIND_JSON, &[&serde_json::to_vec(request)?]),
        ToHelper::Sound { own_voice, samples } => {
            let flags = if *own_voice { OWN_VOICE } else { 0 };
            encode(KIND_SOUND, &[&[flags], &sample_bytes(samples)])
        }
    }
}

/// Encodes one message for the app.
pub fn encode_from_helper(message: &FromHelper) -> Result<Vec<u8>> {
    match message {
        FromHelper::Reply(reply) => encode(KIND_JSON, &[&serde_json::to_vec(reply)?]),
        FromHelper::Voice {
            piece,
            rate,
            samples,
        } => encode(
            KIND_VOICE,
            &[
                &piece.to_le_bytes(),
                &rate.to_le_bytes(),
                &sample_bytes(samples),
            ],
        ),
    }
}

fn encode(kind: u8, payload: &[&[u8]]) -> Result<Vec<u8>> {
    let length = payload.iter().map(|part| part.len()).sum::<usize>();
    ensure!(
        length <= LONGEST_MESSAGE,
        "a message of {length} bytes is too long"
    );
    let mut bytes = Vec::with_capacity(HEAD + length);
    bytes.push(kind);
    bytes.extend_from_slice(&u32::try_from(length)?.to_le_bytes());
    for part in payload {
        bytes.extend_from_slice(part);
    }
    Ok(bytes)
}

fn sample_bytes(samples: &[i16]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect()
}

fn samples_from(bytes: &[u8]) -> Result<Vec<i16>> {
    let (samples, rest) = bytes.as_chunks::<2>();
    ensure!(rest.is_empty(), "sound that ends in the middle of a sample");
    Ok(samples
        .iter()
        .map(|sample| i16::from_le_bytes(*sample))
        .collect())
}

// The words of the parser's own error can quote the message, and what the
// student said must not reach a log.
fn message_from_json<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T> {
    serde_json::from_slice(bytes)
        .map_err(|error| anyhow!("unreadable message, at byte {}", error.column()))
}

/// Finds the messages in a stream of bytes. After an error the stream has lost
/// its framing, and every further call gives the error again.
#[derive(Default)]
pub struct Decoder {
    waiting: Vec<u8>,
    /// How much of `waiting` has been handed out.
    taken: usize,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.waiting.drain(..self.taken);
        self.taken = 0;
        self.waiting.extend_from_slice(bytes);
    }

    pub fn next_to_helper(&mut self) -> Result<Option<ToHelper>> {
        self.next(|kind, payload| match kind {
            KIND_JSON => Ok(ToHelper::Request(message_from_json(payload)?)),
            KIND_SOUND => {
                let (flags, samples) = payload.split_first().context("sound without its flags")?;
                Ok(ToHelper::Sound {
                    own_voice: flags & OWN_VOICE != 0,
                    samples: samples_from(samples)?,
                })
            }
            kind => bail!("message of kind {kind}, which no app sends"),
        })
    }

    pub fn next_from_helper(&mut self) -> Result<Option<FromHelper>> {
        self.next(|kind, payload| match kind {
            KIND_JSON => Ok(FromHelper::Reply(message_from_json(payload)?)),
            KIND_VOICE => {
                let (piece, rest) = payload
                    .split_first_chunk()
                    .context("voice without a piece")?;
                let (rate, samples) = rest.split_first_chunk().context("voice without a rate")?;
                Ok(FromHelper::Voice {
                    piece: PieceId::from_le_bytes(*piece),
                    rate: u32::from_le_bytes(*rate),
                    samples: samples_from(samples)?,
                })
            }
            kind => bail!("message of kind {kind}, which no speech program sends"),
        })
    }

    fn next<T>(&mut self, read: impl FnOnce(u8, &[u8]) -> Result<T>) -> Result<Option<T>> {
        let waiting = self.waiting.get(self.taken..).unwrap_or_default();
        let Some(([kind, length @ ..], rest)) = waiting.split_first_chunk::<HEAD>() else {
            return Ok(None);
        };
        let length = u32::from_le_bytes(*length) as usize;
        ensure!(
            length <= LONGEST_MESSAGE,
            "a message of {length} bytes is too long"
        );
        let Some(payload) = rest.get(..length) else {
            return Ok(None);
        };
        let message = read(*kind, payload)?;
        self.taken += HEAD + length;
        Ok(Some(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages_to_helper() -> Vec<ToHelper> {
        let mut messages: Vec<ToHelper> = [
            Request::Start(Start {
                recogniser: "/speech/recogniser.gguf".into(),
                activity: "/speech/activity.gguf".into(),
                language_guess: Some("/speech/language.gguf".into()),
                voices: vec![VoiceFile {
                    language: Language::French,
                    model: "/speech/voice.onnx".into(),
                    config: "/speech/voice.onnx.json".into(),
                    gain_decibels: -1.5,
                }],
                language: Language::English,
                endpoint: EndpointConfig::default(),
                threads: 2,
            }),
            Request::Say {
                piece: u64::MAX,
                text: "The deflection is L cubed over 48 E I.".into(),
                language: Language::English,
            },
            Request::Hush { through: 7 },
            Request::HearIn {
                language: Language::French,
            },
            Request::GoesOn { utterance: 2 },
            Request::StopHearing,
            Request::FinishHearing,
            Request::Quit,
        ]
        .into_iter()
        .map(ToHelper::Request)
        .collect();
        for own_voice in [false, true] {
            messages.push(ToHelper::Sound {
                own_voice,
                samples: vec![0, 1, -1, i16::MIN, i16::MAX],
            });
        }
        messages.push(ToHelper::Sound {
            own_voice: false,
            samples: Vec::new(),
        });
        messages
    }

    fn messages_from_helper() -> Vec<FromHelper> {
        let mut messages: Vec<FromHelper> = [
            Reply::Ready {
                protocol: PROTOCOL,
                engines: "stand-in".into(),
                load_ms: 812,
            },
            Reply::SpeechStarted { utterance: 1 },
            Reply::Heard {
                utterance: 1,
                text: "Pourquoi le moment est-il nul ici ?".into(),
                language: Language::French,
                speech_ms: 1_400,
                recognise_ms: 95,
                goes_on: true,
            },
            Reply::HearingStopped,
            Reply::HearingFinished,
            Reply::Spoken {
                piece: 3,
                first_sound_ms: 48,
            },
        ]
        .into_iter()
        .map(FromHelper::Reply)
        .collect();
        for component in [
            Component::Recogniser,
            Component::Activity,
            Component::LanguageGuess,
            Component::Voice,
        ] {
            messages.push(FromHelper::Reply(Reply::Failed {
                component,
                message: "the model is gone".into(),
            }));
        }
        messages.push(FromHelper::Voice {
            piece: u64::MAX,
            rate: 22_050,
            samples: vec![0, 1, -1, i16::MIN, i16::MAX],
        });
        messages
    }

    fn stream<T>(messages: &[T], encode: fn(&T) -> Result<Vec<u8>>) -> Vec<u8> {
        messages
            .iter()
            .flat_map(|message| encode(message).unwrap())
            .collect()
    }

    fn decode<T>(
        stream: &[u8],
        at_once: usize,
        next: fn(&mut Decoder) -> Result<Option<T>>,
    ) -> Vec<T> {
        let mut decoder = Decoder::new();
        let mut messages = Vec::new();
        for bytes in stream.chunks(at_once) {
            decoder.push(bytes);
            while let Some(message) = next(&mut decoder).unwrap() {
                messages.push(message);
            }
        }
        messages
    }

    #[test]
    fn test_every_message_survives_the_trip() {
        for message in messages_to_helper() {
            let bytes = encode_to_helper(&message).unwrap();
            let decoded = decode(&bytes, bytes.len(), Decoder::next_to_helper);
            assert_eq!(decoded, [message]);
        }
        for message in messages_from_helper() {
            let bytes = encode_from_helper(&message).unwrap();
            let decoded = decode(&bytes, bytes.len(), Decoder::next_from_helper);
            assert_eq!(decoded, [message]);
        }
    }

    #[test]
    fn test_messages_split_at_any_byte() {
        let messages = messages_to_helper();
        let bytes = stream(&messages, encode_to_helper);
        for at_once in [1, 3, 4_096] {
            assert_eq!(decode(&bytes, at_once, Decoder::next_to_helper), messages);
        }
        let messages = messages_from_helper();
        let bytes = stream(&messages, encode_from_helper);
        for at_once in [1, 3, 4_096] {
            assert_eq!(decode(&bytes, at_once, Decoder::next_from_helper), messages);
        }
    }

    #[test]
    fn test_a_message_that_is_too_long_is_an_error() {
        let mut decoder = Decoder::new();
        decoder.push(&[KIND_JSON]);
        decoder.push(&(LONGEST_MESSAGE as u32 + 1).to_le_bytes());
        assert!(decoder.next_to_helper().is_err());
        assert!(decoder.waiting.capacity() < 1_024);

        let too_long = FromHelper::Voice {
            piece: 1,
            rate: 22_050,
            samples: vec![0; LONGEST_MESSAGE / 2],
        };
        assert!(encode_from_helper(&too_long).is_err());
    }

    #[test]
    fn test_an_unknown_kind_is_an_error() {
        let mut decoder = Decoder::new();
        decoder.push(&[9, 0, 0, 0, 0]);
        assert!(decoder.next_to_helper().is_err());
        assert!(decoder.next_from_helper().is_err());
    }

    #[test]
    fn test_a_message_for_the_other_side_is_an_error() {
        let mut decoder = Decoder::new();
        decoder.push(
            &encode_to_helper(&ToHelper::Sound {
                own_voice: false,
                samples: vec![1],
            })
            .unwrap(),
        );
        assert!(decoder.next_from_helper().is_err());
    }

    #[test]
    fn test_text_with_line_breaks_and_accents() {
        let message = ToHelper::Request(Request::Say {
            piece: 1,
            text: "é\n@at 42".into(),
            language: Language::French,
        });
        let bytes = encode_to_helper(&message).unwrap();
        assert_eq!(decode(&bytes, 1, Decoder::next_to_helper), [message]);
    }

    #[test]
    fn test_sound_of_odd_length_is_an_error() {
        let mut decoder = Decoder::new();
        decoder.push(&[KIND_SOUND, 4, 0, 0, 0, 0, 1, 2, 3]);
        assert!(decoder.next_to_helper().is_err());

        let mut decoder = Decoder::new();
        decoder.push(&[KIND_VOICE, 13, 0, 0, 0]);
        decoder.push(&[0; 13]);
        assert!(decoder.next_from_helper().is_err());
    }

    #[test]
    fn test_an_error_does_not_quote_the_message() {
        let payload = br#"{"type":"heard","utterance":"my private words"}"#;
        let mut decoder = Decoder::new();
        decoder.push(&encode(KIND_JSON, &[payload]).unwrap());
        let error = decoder.next_from_helper().unwrap_err();
        assert!(!format!("{error:#}").contains("private"));
    }

    #[test]
    fn test_sound_without_its_head_is_an_error() {
        let mut decoder = Decoder::new();
        decoder.push(&[KIND_SOUND, 0, 0, 0, 0]);
        assert!(decoder.next_to_helper().is_err());

        let mut decoder = Decoder::new();
        decoder.push(&[KIND_VOICE, 4, 0, 0, 0, 1, 2, 3, 4]);
        assert!(decoder.next_from_helper().is_err());
    }
}
