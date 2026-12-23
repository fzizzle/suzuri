//! The engines that really hear and speak. They are in the program only when it
//! is built with `--cfg suzuri_speech`, as `script/build-voice-helper` does.

use std::{
    ffi::{CString, c_int},
    fs,
    os::unix::ffi::OsStrExt as _,
    path::{Path, PathBuf},
    ptr::{self, NonNull},
    slice,
    sync::{Mutex, PoisonError},
};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use serde::Deserialize;
use suzuri_voice_helper::{
    endpoint::Guess,
    protocol::{Language, Start, VoiceFile},
    server::{Activity, EngineGone, Engines, LanguageGuesser, Recogniser, Voice},
};
use transcribe_cpp::{
    Backend, BackendMask, LangIdOptions, LangIdSession, LangIdSessionOptions, Model, ModelOptions,
    RunOptions, Session, SessionOptions, TimestampKind, TranscriptStyle, VadSession,
    VadSessionOptions,
};

pub const NAME: &str = "speech";

/// What the measurements before this program was built were made with. `Clean`
/// would leave out what is said twice.
const TRANSCRIPT_STYLE: TranscriptStyle = TranscriptStyle::Verbatim;
/// Without one of these espeak-ng ends the whole program.
const ESPEAK_FILES: [&str; 4] = ["phontab", "phonindex", "phondata", "intonations"];
/// Where the parts are in the folder around the program's own one. On the Mac
/// that is `Contents` of the app, which has a fixed place for libraries.
const LIBRARIES: &str = if cfg!(target_os = "macos") {
    "Frameworks"
} else {
    "lib/voice"
};
const DATA: &str = if cfg!(target_os = "macos") {
    "Resources/suzuri-voice"
} else {
    "share/suzuri-voice"
};

pub fn speech_engines(start: &Start) -> Result<Engines> {
    transcribe_cpp::init_logging();
    let installation = Installation::find()?;
    installation.load_processor_code()?;
    let threads = c_int::try_from(start.threads)?.max(1);
    let espeak_data = installation.espeak_data()?;
    Ok(Engines {
        name: NAME,
        activity: Box::new(SpeechActivity::load(&start.activity)?),
        recogniser: Box::new(SpeechRecogniser::load(&start.recogniser, threads)?),
        guesser: match &start.language_guess {
            Some(model) => Some(Box::new(SpeechLanguageGuesser::load(model, threads)?)),
            None => None,
        },
        voices: start
            .voices
            .iter()
            .map(|voice| {
                let engine: Box<dyn Voice> = Box::new(PiperVoice::load(voice, &espeak_data)?);
                Ok((voice.language, engine))
            })
            .collect::<Result<_>>()?,
    })
}

/// Fails when a part that belongs to the program is missing, or when nothing in
/// it fits this processor.
pub fn check() -> Result<()> {
    let installation = Installation::find()?;
    installation.load_processor_code()?;
    installation.espeak_data()?;
    Ok(())
}

/// The folder around the program's own one, with all that belongs to it.
struct Installation(PathBuf);

impl Installation {
    fn find() -> Result<Self> {
        // The Mac tells the path as it was typed, which can be `./program`.
        let program = std::env::current_exe()
            .and_then(|program| program.canonicalize())
            .context("looking for the program's own folder")?;
        let folder = program
            .parent()
            .and_then(Path::parent)
            .context("the program has no folder around it")?;
        Ok(Self(folder.to_path_buf()))
    }

    /// The part that computes exists once for each generation of processors, and
    /// the best one is chosen here. Must come before any model.
    fn load_processor_code(&self) -> Result<()> {
        transcribe_cpp::init_backends_with(
            Some(self.0.join(LIBRARIES)),
            BackendMask::for_backend(measured_backend()),
        )
        .map_err(without_text)
        .context("loading the code for this processor")
    }

    fn espeak_data(&self) -> Result<PathBuf> {
        let folder = self.0.join(DATA).join("espeak-ng-data");
        for name in ESPEAK_FILES {
            ensure!(
                folder.join(name).is_file(),
                "{name} of espeak-ng is missing beside the speech program"
            );
        }
        Ok(folder)
    }
}

/// Errors are logged, and some of these carry the text that was understood.
fn without_text(error: transcribe_cpp::Error) -> anyhow::Error {
    anyhow!("{error}")
}

fn measured_backend() -> Backend {
    match std::env::var("SUZURI_MEASURE").as_deref() {
        Ok("metal") => Backend::Metal,
        _ => Backend::Cpu,
    }
}

fn load_model(path: &Path) -> Result<Model> {
    load_model_on(path, Backend::Cpu)
}

fn load_model_on(path: &Path, backend: Backend) -> Result<Model> {
    let options = ModelOptions {
        backend,
        ..ModelOptions::default()
    };
    Model::load_with(path, &options).map_err(without_text)
}

struct SpeechActivity(VadSession);

impl SpeechActivity {
    fn load(model: &Path) -> Result<Self> {
        let session = load_model(model)
            .and_then(|model| {
                model
                    .vad_session_with(&VadSessionOptions { n_threads: 1 })
                    .map_err(without_text)
            })
            .context("loading the model that tells whether someone speaks")?;
        Ok(Self(session))
    }
}

impl Activity for SpeechActivity {
    fn probability(&mut self, frame: &[f32]) -> Result<f32> {
        let result = self.0.stream_feed(frame).map_err(without_text)?;
        result
            .probs
            .last()
            .copied()
            .context("a frame got no probability")
    }
}

struct SpeechRecogniser(Session);

impl SpeechRecogniser {
    fn load(model: &Path, threads: c_int) -> Result<Self> {
        let options = SessionOptions {
            n_threads: threads,
            ..SessionOptions::default()
        };
        let session = load_model_on(model, measured_backend())
            .and_then(|model| model.session_with(&options).map_err(without_text))
            .context("loading the model that understands speech")?;
        Ok(Self(session))
    }
}

impl Recogniser for SpeechRecogniser {
    fn text(&mut self, audio: &[f32], language: Language) -> Result<String> {
        let options = RunOptions {
            // Always given: the model's own guess is among 14 languages and is
            // not told.
            language: Some(language.code().into()),
            timestamps: TimestampKind::None,
            transcript_style: TRANSCRIPT_STYLE,
            ..RunOptions::default()
        };
        let transcript = self.0.run(audio, &options).map_err(without_text)?;
        Ok(transcript.text)
    }
}

struct SpeechLanguageGuesser {
    session: LangIdSession,
    options: LangIdOptions,
}

impl SpeechLanguageGuesser {
    const LANGUAGES: [Language; 2] = [Language::English, Language::French];

    fn load(model: &Path, threads: c_int) -> Result<Self> {
        let session = load_model(model)
            .and_then(|model| {
                model
                    .langid_session_with(&LangIdSessionOptions { n_threads: threads })
                    .map_err(without_text)
            })
            .context("loading the model that tells languages apart")?;
        let codes = Self::LANGUAGES.map(|language| language.code().to_string());
        Ok(Self {
            session,
            options: LangIdOptions {
                allowed: Some(codes.into()),
            },
        })
    }
}

impl LanguageGuesser for SpeechLanguageGuesser {
    fn guess(&mut self, audio: &[f32]) -> Result<Guess> {
        let result = self
            .session
            .run(audio, &self.options)
            .map_err(without_text)?;
        let best = result.candidates.first().context("no language came out")?;
        let language = Self::LANGUAGES
            .into_iter()
            .find(|language| language.code() == best.code)
            .context("a language came out that was not allowed")?;
        Ok(Guess {
            language,
            probability: best.p,
            allowed_mass: result.allowed_mass,
        })
    }
}

/// What libpiper's `piper.h` declares, as far as it is used here. There is no
/// `piper_free`: it also shuts down espeak-ng, which the other voice needs, so
/// the voices stay until the program ends.
mod piper {
    use std::ffi::{c_char, c_int, c_void};

    pub const OK: c_int = 0;
    pub const DONE: c_int = 1;

    #[repr(C)]
    pub struct Synthesizer {
        _private: [u8; 0],
    }

    #[repr(C)]
    pub struct AudioChunk {
        pub samples: *const f32,
        pub num_samples: usize,
        pub sample_rate: c_int,
        pub is_last: bool,
        pub phonemes: *const u32,
        pub num_phonemes: usize,
        pub phoneme_ids: *const c_int,
        pub num_phoneme_ids: usize,
        pub alignments: *const c_int,
        pub num_alignments: usize,
    }

    // It is C++ and lets exceptions out, which is only defined behaviour with an
    // ABI that may unwind.
    #[link(name = "piper")]
    unsafe extern "C-unwind" {
        pub fn piper_create(
            model_path: *const c_char,
            config_path: *const c_char,
            espeak_data_path: *const c_char,
        ) -> *mut Synthesizer;
        /// `options` may be null, for the settings in the voice's own file. It is
        /// then the first speaker who speaks, also in a file with several: for
        /// another one `VoiceFile` would have to name the speaker.
        pub fn piper_synthesize_start(
            synthesizer: *mut Synthesizer,
            text: *const c_char,
            options: *const c_void,
        ) -> c_int;
        pub fn piper_synthesize_next(
            synthesizer: *mut Synthesizer,
            chunk: *mut AudioChunk,
        ) -> c_int;
    }
}

/// espeak-ng keeps its voice and its text for the whole process, and libpiper
/// uses it while creating a voice and at the start of a text.
static ESPEAK: Mutex<()> = Mutex::new(());

/// Rust cannot catch a C++ exception. Ending here is better than going on
/// without the thread it passed through; the app starts the program again.
fn ending_at_an_exception<T>(call: impl FnOnce() -> T) -> T {
    struct End;
    impl Drop for End {
        fn drop(&mut self) {
            eprintln!("the voice library has thrown an exception");
            std::process::abort();
        }
    }
    let end = End;
    let result = call();
    std::mem::forget(end);
    result
}

/// The part of a voice's settings without which libpiper throws, or needs more
/// than espeak-ng.
#[derive(Deserialize)]
struct VoiceSettings {
    #[serde(rename = "num_speakers")]
    _speakers: i64,
    phoneme_type: Option<String>,
}

struct PiperVoice(NonNull<piper::Synthesizer>);

// SAFETY: a synthesizer is ordinary memory that belongs to no thread, and only
// `speak` uses it, through `&mut self`. What all voices share is behind `ESPEAK`.
unsafe impl Send for PiperVoice {}

impl PiperVoice {
    fn load(voice: &VoiceFile, espeak_data: &Path) -> Result<Self> {
        Self::load_files(voice, espeak_data)
            .with_context(|| format!("loading the voice for {}", voice.language.code()))
    }

    fn load_files(voice: &VoiceFile, espeak_data: &Path) -> Result<Self> {
        ensure!(voice.model.is_file(), "its model is missing");
        let settings = fs::read(&voice.config).context("opening its settings")?;
        let settings: VoiceSettings =
            serde_json::from_slice(&settings).context("reading its settings")?;
        ensure!(
            settings.phoneme_type.is_none_or(|kind| kind == "espeak"),
            "it does not use espeak-ng"
        );

        let model = c_path(&voice.model)?;
        let config = c_path(&voice.config)?;
        let espeak_data = c_path(espeak_data)?;
        let _espeak = ESPEAK.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: three strings that end with a NUL and live until the call
        // returns. libpiper copies what it keeps of them.
        let synthesizer = ending_at_an_exception(|| unsafe {
            piper::piper_create(model.as_ptr(), config.as_ptr(), espeak_data.as_ptr())
        });
        NonNull::new(synthesizer)
            .map(Self)
            .context("libpiper could not open it")
    }

    fn start(&mut self, text: &str) -> Result<()> {
        // The words of the error stay out, because it holds the text.
        let text = CString::new(text).map_err(|_| anyhow!("a text with a NUL in it"))?;
        let _espeak = ESPEAK.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: the synthesizer is never freed and `&mut self` makes this its
        // only use. The text lives until the call returns, and is not kept.
        let status = ending_at_an_exception(|| unsafe {
            piper::piper_synthesize_start(self.0.as_ptr(), text.as_ptr(), ptr::null())
        });
        match status {
            piper::OK => Ok(()),
            // It says so only when espeak-ng does not take the voice.
            status => Err(EngineGone(format!("espeak-ng refuses the voice ({status})")).into()),
        }
    }
}

impl Voice for PiperVoice {
    fn speak(&mut self, text: &str, on_sound: &mut dyn FnMut(&[f32], u32) -> bool) -> Result<()> {
        self.start(text)?;
        loop {
            let mut chunk = piper::AudioChunk {
                samples: ptr::null(),
                num_samples: 0,
                sample_rate: 0,
                is_last: false,
                phonemes: ptr::null(),
                num_phonemes: 0,
                phoneme_ids: ptr::null(),
                num_phoneme_ids: 0,
                alignments: ptr::null(),
                num_alignments: 0,
            };
            // SAFETY: as in `start`, and the chunk is ours and laid out as in
            // `piper.h`.
            let status = ending_at_an_exception(|| unsafe {
                piper::piper_synthesize_next(self.0.as_ptr(), &mut chunk)
            });
            let is_last = match status {
                piper::OK => false,
                piper::DONE => true,
                status => {
                    return Err(EngineGone(format!("the voice makes no sound ({status})")).into());
                }
            };
            // The last chunk holds sound too, so it is used before the loop ends.
            if !chunk.samples.is_null() && chunk.num_samples > 0 {
                // SAFETY: libpiper points at so many samples of its own, which
                // stay as they are until its next call. That comes after the
                // slice is gone, because `on_sound` cannot reach this voice.
                let samples = unsafe { slice::from_raw_parts(chunk.samples, chunk.num_samples) };
                let rate = u32::try_from(chunk.sample_rate).unwrap_or_default();
                if rate == 0 {
                    bail!("the voice has no sample rate");
                }
                if !on_sound(samples, rate) {
                    return Ok(());
                }
            }
            if is_last {
                return Ok(());
            }
        }
    }
}

fn c_path(path: &Path) -> Result<CString> {
    CString::new(path.as_os_str().as_bytes()).context("a path with a NUL in it")
}
