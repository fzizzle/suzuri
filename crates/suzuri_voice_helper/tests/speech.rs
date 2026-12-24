//! The finished program with its real engines: what it says, it has to
//! understand. No device is opened. `script/build-voice-helper` makes the
//! program and `script/fetch-speech-files` fetches the files; where they are is
//! told by `SUZURI_VOICE_HELPER` and `SUZURI_SPEECH_FILES`.

use std::{
    f64::consts::PI,
    io::{Read as _, Write as _},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;
use suzuri_voice_helper::protocol::{
    Decoder, EndpointConfig, FRAME, FromHelper, Language, PieceId, RATE, Reply, Request, Start,
    ToHelper, VoiceFile, encode_to_helper,
};

/// Only a test that fails waits this long. It is enough for a processor that is
/// imitated by another program.
const PATIENCE: Duration = Duration::from_secs(600);
/// So long after all sound was sent, nothing more can come.
const NOTHING_MORE: Duration = Duration::from_secs(2);
const MOST_MEMORY_MEGABYTES: u64 = 1_500;
/// The share of the words that has to be understood.
const WELL_UNDERSTOOD: f32 = 0.8;
/// Enough to tell one short sentence from another. In so few words, two that are
/// misheard are already a quarter, and a voice sounds different each time.
const RECOGNISABLE: f32 = 0.5;

const ENGLISH: &str =
    "The bending moment is largest in the middle of the beam when the load is in the middle.";
const FRENCH: &str =
    "Le moment fléchissant est le plus grand au milieu quand la charge est placée au milieu.";
const TWO_QUESTIONS: [&str; 2] = [
    "Where is the moment largest?",
    "And why is it zero at the support?",
];
const LONG_FRENCH: &str = "Le moment fléchissant est le plus grand au milieu de la poutre quand la \
     charge est placée exactement au milieu entre les deux appuis de cette poutre.";

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Purpose {
    Recogniser,
    Activity,
    LanguageGuess,
    Voice,
    VoiceConfig,
    VoiceCard,
}

/// One entry of the list the app downloads from.
#[derive(Deserialize)]
struct SpeechFile {
    name: String,
    purpose: Purpose,
    language: Option<Language>,
    gain_decibels: Option<f32>,
}

fn start_message(language: Language) -> Start {
    let folder = PathBuf::from(std::env::var_os("SUZURI_SPEECH_FILES").unwrap());
    let list: Vec<SpeechFile> = serde_json::from_str(include_str!(
        "../../suzuri_voice/src/helper/speech_files.json"
    ))
    .unwrap();
    let file = |purpose, language| {
        list.iter()
            .find(|file| file.purpose == purpose && file.language == language)
            .unwrap()
    };
    let path = |purpose, language| folder.join(&file(purpose, language).name);
    Start {
        recogniser: path(Purpose::Recogniser, None),
        activity: path(Purpose::Activity, None),
        language_guess: Some(path(Purpose::LanguageGuess, None)),
        voices: [Language::English, Language::French]
            .map(|language| VoiceFile {
                language,
                model: path(Purpose::Voice, Some(language)),
                config: path(Purpose::VoiceConfig, Some(language)),
                gain_decibels: file(Purpose::Voice, Some(language)).gain_decibels.unwrap(),
            })
            .into(),
        language,
        endpoint: EndpointConfig::default(),
        threads: 2,
    }
}

struct Program {
    child: Child,
    input: ChildStdin,
    messages: Receiver<FromHelper>,
    load_ms: u32,
    last_piece: PieceId,
}

impl Drop for Program {
    fn drop(&mut self) {
        if let Err(error) = self.child.kill().and_then(|()| self.child.wait()) {
            eprintln!("the program could not be stopped: {error}");
        }
    }
}

struct Speech {
    /// At `RATE`, without the silence around it.
    samples: Vec<i16>,
    first_sound_ms: u32,
}

impl Speech {
    fn seconds(&self) -> f32 {
        self.samples.len() as f32 / RATE as f32
    }
}

struct Heard {
    text: String,
    language: Language,
    speech_ms: u32,
    recognise_ms: u32,
}

impl Program {
    #[allow(
        clippy::disallowed_methods,
        reason = "no executor runs here that a child could block"
    )]
    fn start(language: Language) -> Self {
        let mut child = Command::new(std::env::var_os("SUZURI_VOICE_HELPER").unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap();
        let (sender, messages) = mpsc::channel();
        thread::spawn(move || {
            let mut decoder = Decoder::new();
            let mut buffer = vec![0; 64 * 1024];
            loop {
                let length = output.read(&mut buffer).unwrap();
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
            child,
            input,
            messages,
            load_ms: 0,
            last_piece: 0,
        };
        program.send(ToHelper::Request(Request::Start(start_message(language))));
        let FromHelper::Reply(Reply::Ready {
            engines, load_ms, ..
        }) = program.message()
        else {
            panic!("the program is not ready");
        };
        assert_eq!(engines, "speech");
        program.load_ms = load_ms;
        program
    }

    fn send(&mut self, message: ToHelper) {
        self.input
            .write_all(&encode_to_helper(&message).unwrap())
            .unwrap();
    }

    fn message(&self) -> FromHelper {
        self.messages.recv_timeout(PATIENCE).unwrap()
    }

    fn say(&mut self, text: &str, language: Language) -> Speech {
        self.last_piece += 1;
        let wanted = self.last_piece;
        self.send(ToHelper::Request(Request::Say {
            piece: wanted,
            text: text.into(),
            language,
        }));
        let mut sound = Vec::new();
        let mut sound_rate = 0;
        loop {
            match self.message() {
                FromHelper::Voice {
                    piece,
                    rate,
                    samples,
                } => {
                    assert_eq!(piece, wanted);
                    sound_rate = rate;
                    sound.extend(samples);
                }
                FromHelper::Reply(Reply::Spoken {
                    piece,
                    first_sound_ms,
                }) => {
                    assert_eq!(piece, wanted);
                    return Speech {
                        samples: without_silence_around(resampled(&sound, sound_rate)),
                        first_sound_ms,
                    };
                }
                message => panic!("{message:?} while speaking"),
            }
        }
    }

    /// Everything that is heard in this sound.
    fn hear(&mut self, samples: &[i16]) -> Vec<Heard> {
        for frame in samples.chunks(FRAME) {
            self.send(ToHelper::Sound {
                own_voice: false,
                samples: frame.to_vec(),
            });
        }
        let mut started = 0;
        let mut all = Vec::new();
        loop {
            let patience = if all.len() < started || all.is_empty() {
                PATIENCE
            } else {
                NOTHING_MORE
            };
            match self.messages.recv_timeout(patience) {
                Ok(FromHelper::Reply(Reply::SpeechStarted { .. })) => started += 1,
                Ok(FromHelper::Reply(Reply::Heard {
                    text,
                    language,
                    speech_ms,
                    recognise_ms,
                    ..
                })) => all.push(Heard {
                    text,
                    language,
                    speech_ms,
                    recognise_ms,
                }),
                Ok(message) => panic!("{message:?} while listening"),
                Err(RecvTimeoutError::Timeout) if patience == NOTHING_MORE => {
                    assert_eq!(started, all.len());
                    return all;
                }
                Err(error) => panic!("nothing was heard: {error}"),
            }
        }
    }
}

struct Usage {
    megabytes: u64,
    most_megabytes: u64,
    threads: u64,
}

#[cfg(target_os = "linux")]
fn usage_of(process: u32) -> Usage {
    let status = std::fs::read_to_string(format!("/proc/{process}/status")).unwrap();
    let number = |name: &str| -> u64 {
        let line = status
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .unwrap();
        line.split_whitespace().next().unwrap().parse().unwrap()
    };
    Usage {
        megabytes: number("VmRSS") / 1_000,
        most_megabytes: number("VmHWM") / 1_000,
        threads: number("Threads"),
    }
}

/// What Activity Monitor shows as memory.
#[cfg(target_os = "macos")]
fn usage_of(process: u32) -> Usage {
    use std::mem::{MaybeUninit, size_of};

    let process = i32::try_from(process).unwrap();
    let mut usage = MaybeUninit::<libc::rusage_info_v4>::zeroed();
    let mut task = MaybeUninit::<libc::proc_taskinfo>::zeroed();
    let task_size = i32::try_from(size_of::<libc::proc_taskinfo>()).unwrap();
    // SAFETY: each call gets a buffer of the kind that its constant names. Both
    // hold numbers only, for which zeros are good values too.
    let (usage, task) = unsafe {
        let status =
            libc::proc_pid_rusage(process, libc::RUSAGE_INFO_V4, usage.as_mut_ptr().cast());
        assert_eq!(status, 0);
        let size = libc::proc_pidinfo(
            process,
            libc::PROC_PIDTASKINFO,
            0,
            task.as_mut_ptr().cast(),
            task_size,
        );
        assert_eq!(size, task_size);
        (usage.assume_init(), task.assume_init())
    };
    Usage {
        megabytes: usage.ri_phys_footprint / 1_000_000,
        most_megabytes: usage.ri_lifetime_max_phys_footprint / 1_000_000,
        threads: u64::try_from(task.pti_threadnum).unwrap(),
    }
}

fn silence(seconds: f32) -> Vec<i16> {
    vec![0; (seconds * RATE as f32) as usize]
}

/// The pieces with silence between them, and half a second of it around all.
fn with_silence(pieces: &[&Speech], seconds_between: f32) -> Vec<i16> {
    let sounds: Vec<_> = pieces
        .iter()
        .map(|piece| piece.samples.as_slice())
        .collect();
    let middle = sounds.join(silence(seconds_between).as_slice());
    [silence(0.5), middle, silence(0.5)].concat()
}

/// A voice ends with silence of a length that is its own.
fn without_silence_around(samples: Vec<i16>) -> Vec<i16> {
    let is_loud = |sample: &i16| sample.unsigned_abs() > 200;
    let first = samples.iter().position(is_loud).expect("it is silent");
    let last = samples.iter().rposition(is_loud).unwrap();
    samples[first..=last].to_vec()
}

/// To `RATE`, through a low-pass filter, because sound above half of it would
/// come back as noise.
fn resampled(samples: &[i16], rate: u32) -> Vec<i16> {
    const ZERO_CROSSINGS: f64 = 16.0;
    let step = f64::from(rate) / f64::from(RATE);
    let cutoff = (1.0 / step).min(1.0) * 0.95;
    let reach = ZERO_CROSSINGS / cutoff;
    let length = (samples.len() as f64 / step) as usize;
    (0..length)
        .map(|index| {
            let centre = index as f64 * step;
            let first = (centre - reach).ceil().max(0.0) as usize;
            let last = ((centre + reach) as usize).min(samples.len() - 1);
            let sum = (first..=last)
                .map(|source| {
                    let distance = source as f64 - centre;
                    let window = 0.5 + 0.5 * (PI * distance / reach).cos();
                    let angle = PI * distance * cutoff;
                    let wave = if angle == 0.0 {
                        1.0
                    } else {
                        angle.sin() / angle
                    };
                    f64::from(samples[source]) * cutoff * wave * window
                })
                .sum::<f64>();
            sum as i16
        })
        .collect()
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// How much of what was said was understood, in the right order.
fn share_understood(said: &str, heard: &str) -> f32 {
    let (said, heard) = (words(said), words(heard));
    let mut row = vec![0; heard.len() + 1];
    for word in &said {
        let mut diagonal = 0;
        for (index, other) in heard.iter().enumerate() {
            let above = row[index + 1];
            row[index + 1] = if word == other {
                diagonal + 1
            } else {
                above.max(row[index])
            };
            diagonal = above;
        }
    }
    row[heard.len()] as f32 / said.len() as f32
}

fn assert_understood(said: &str, heard: &Heard) {
    assert_share_understood(said, heard, WELL_UNDERSTOOD);
}

fn assert_share_understood(said: &str, heard: &Heard, least: f32) {
    let share = share_understood(said, &heard.text);
    println!(
        "  {:.0} in 100 words, {} ms of speech became text in {} ms: {}",
        share * 100.0,
        heard.speech_ms,
        heard.recognise_ms,
        heard.text
    );
    assert!(share >= least);
}

fn says_and_hears(text: &str, language: Language) {
    let mut program = Program::start(language);
    let speech = program.say(text, language);
    println!(
        "{language:?}: {:.1} s of sound, the first after {} ms",
        speech.seconds(),
        speech.first_sound_ms
    );
    assert!((1.0..8.0).contains(&speech.seconds()));
    assert!(speech.samples.iter().any(|sample| *sample > 3_000));
    let heard = program.hear(&with_silence(&[&speech], 0.0));
    assert_eq!(heard.len(), 1);
    assert_eq!(heard[0].language, language);
    assert_understood(text, &heard[0]);
}

#[test]
fn test_compares_words() {
    assert_eq!(
        share_understood("one two three four", "One, three four!"),
        0.75
    );
    assert_eq!(share_understood("one two", "two one"), 0.5);
    assert_eq!(share_understood("la flèche", "La Flèche."), 1.0);
    assert_eq!(share_understood("one", ""), 0.0);

    let [first, second] = TWO_QUESTIONS;
    // This has happened.
    assert!(share_understood(second, "And why is it Sarah, the support?") >= RECOGNISABLE);
    assert!(share_understood(first, second) < RECOGNISABLE);
    assert!(share_understood(second, first) < RECOGNISABLE);
}

#[test]
fn test_resamples() {
    let tone = |rate: u32, pitch: f64| {
        (0..rate)
            .map(|index| {
                (10_000.0 * (2.0 * PI * pitch * f64::from(index) / f64::from(rate)).sin()) as i16
            })
            .collect::<Vec<_>>()
    };
    let resampled_tone = resampled(&tone(22_050, 440.0), 22_050);
    assert_eq!(resampled_tone.len(), RATE as usize);
    for (sample, wanted) in resampled_tone
        .iter()
        .zip(tone(RATE, 440.0))
        .skip(100)
        .take(15_000)
    {
        assert!((sample - wanted).abs() < 100, "{sample} for {wanted}");
    }
    let too_high = resampled(&tone(22_050, 10_000.0), 22_050);
    assert!(
        too_high[100..15_000]
            .iter()
            .all(|sample| sample.abs() < 200)
    );
}

#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "no executor runs here that a child could block"
)]
fn test_the_build_script_replaces_only_its_own_piper() {
    use std::{env, fs, os::unix::fs::PermissionsExt as _, path::Path};

    const REFUSAL: &str = "was not made by this script";

    let folder =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("piper-{}", std::process::id()));
    let programs = folder.join("programs");
    fs::create_dir_all(&programs).unwrap();
    // Before anything is fetched or built, the script ends here.
    let git = programs.join("git");
    fs::write(&git, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let mut path = programs.into_os_string();
    path.push(":");
    path.push(env::var_os("PATH").unwrap());

    let piper = folder.join("piper");
    let complaint = || {
        let output = Command::new(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../script/build-voice-helper"),
        )
        .arg(folder.join("prefix"))
        .env("PATH", &path)
        .env("SUZURI_PIPER_DIR", &piper)
        .output()
        .unwrap();
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    };

    fs::create_dir(&piper).unwrap();
    let of_an_empty_folder = complaint();
    fs::write(piper.join("something-else"), "").unwrap();
    let of_a_strange_folder = complaint();
    let is_kept = piper.join("something-else").is_file();
    fs::write(piper.join("built-by"), "an older script").unwrap();
    let of_its_own_folder = complaint();
    fs::remove_dir_all(&folder).unwrap();

    assert!(
        !of_an_empty_folder.contains(REFUSAL),
        "{of_an_empty_folder}"
    );
    assert!(
        of_a_strange_folder.contains(REFUSAL),
        "{of_a_strange_folder}"
    );
    assert!(is_kept);
    assert!(!of_its_own_folder.contains(REFUSAL), "{of_its_own_folder}");
}

#[test]
#[ignore = "needs the speech program and its files"]
fn test_says_and_hears_english() {
    says_and_hears(ENGLISH, Language::English);
}

#[test]
#[ignore = "needs the speech program and its files"]
fn test_says_and_hears_french() {
    says_and_hears(FRENCH, Language::French);
}

/// Without espeak-ng's Greek dictionary it would be passed over in silence.
#[test]
#[ignore = "needs the speech program and its files"]
fn test_the_french_voice_says_a_greek_letter() {
    let mut program = Program::start(Language::French);
    let speech = program.say("σ", Language::French);
    println!("{:.1} s of sound", speech.seconds());
    assert!(speech.seconds() > 0.3);
}

#[test]
#[ignore = "needs the speech program and its files"]
fn test_a_long_french_sentence_changes_the_language() {
    let mut program = Program::start(Language::English);
    let speech = program.say(LONG_FRENCH, Language::French);
    println!("{:.1} s of French to English ears", speech.seconds());
    assert!(speech.seconds() > 5.0);
    let heard = program.hear(&with_silence(&[&speech], 0.0));
    assert_eq!(heard.len(), 1);
    assert_eq!(heard[0].language, Language::French);
    assert_understood(LONG_FRENCH, &heard[0]);
}

#[test]
#[ignore = "needs the speech program and its files"]
fn test_a_short_gap_joins_and_a_long_one_splits() {
    let mut program = Program::start(Language::English);
    let pieces = TWO_QUESTIONS.map(|text| program.say(text, Language::English));
    let pieces = [&pieces[0], &pieces[1]];

    let heard = program.hear(&with_silence(&pieces, 0.2));
    assert_eq!(heard.len(), 1);
    assert_understood(&TWO_QUESTIONS.join(" "), &heard[0]);

    let heard = program.hear(&with_silence(&pieces, 0.8));
    assert_eq!(heard.len(), 2);
    for (text, heard) in TWO_QUESTIONS.iter().zip(&heard) {
        assert_share_understood(text, heard, RECOGNISABLE);
    }
}

#[test]
#[ignore = "needs the speech program and its files"]
fn test_both_voices_live_together() {
    let mut program = Program::start(Language::English);
    for (text, language) in [
        (ENGLISH, Language::English),
        (FRENCH, Language::French),
        (ENGLISH, Language::English),
    ] {
        let speech = program.say(text, language);
        assert!((1.0..8.0).contains(&speech.seconds()));
        program.send(ToHelper::Request(Request::HearIn { language }));
        let heard = program.hear(&with_silence(&[&speech], 0.0));
        assert_eq!(heard.len(), 1);
        assert_understood(text, &heard[0]);
    }
}

#[test]
#[ignore = "needs the speech program and its files"]
fn test_uses_little() {
    let started = Instant::now();
    let mut program = Program::start(Language::English);
    println!(
        "ready after {:.2} s, of that {} ms loading",
        started.elapsed().as_secs_f32(),
        program.load_ms
    );
    for (text, language) in [
        (ENGLISH, Language::English),
        (LONG_FRENCH, Language::French),
    ] {
        let speech = program.say(text, language);
        let heard = program.hear(&with_silence(&[&speech], 0.0));
        println!(
            "{language:?}: {:.1} s of sound, the first after {} ms, text in {} ms",
            speech.seconds(),
            speech.first_sound_ms,
            heard[0].recognise_ms
        );
    }
    let usage = usage_of(program.child.id());
    println!(
        "memory {} MB, at most {} MB, {} threads",
        usage.megabytes, usage.most_megabytes, usage.threads
    );
    assert!(usage.most_megabytes < MOST_MEMORY_MEGABYTES);
}
