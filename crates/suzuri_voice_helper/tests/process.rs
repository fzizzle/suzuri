//! The finished program, with its stand-in engines, over real pipes.

use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    path::PathBuf,
    process::{Child, ChildStdin, Command, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

use suzuri_voice_helper::{
    protocol::{
        Decoder, EndpointConfig, FromHelper, Language, RATE, Reply, Request, Start, ToHelper,
        encode_to_helper,
    },
    stand_in::{RECOGNISER_THAT_NEVER_ENDS, STRAY_LINE},
};

// Only a test that fails waits this long.
const PATIENCE: Duration = Duration::from_secs(5);

#[allow(
    clippy::disallowed_methods,
    reason = "no executor runs here that a child could block"
)]
fn command(arguments: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_suzuri-voice-helper"))
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

struct Program {
    child: Child,
    input: Option<ChildStdin>,
    messages: Receiver<FromHelper>,
    error_lines: Receiver<String>,
}

impl Drop for Program {
    fn drop(&mut self) {
        if let Err(error) = self.child.kill() {
            eprintln!("the program could not be stopped: {error}");
        }
    }
}

impl Program {
    fn start(recogniser: &str) -> Self {
        let mut child = command(&[]);
        let input = child.stdin.take();
        let mut output = child.stdout.take().unwrap();
        let errors = child.stderr.take().unwrap();

        let (sender, messages) = mpsc::channel();
        thread::spawn(move || {
            let mut decoder = Decoder::new();
            let mut buffer = [0; 4_096];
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
        let (sender, error_lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(errors).lines() {
                if sender.send(line.unwrap()).is_err() {
                    return;
                }
            }
        });

        let mut program = Self {
            child,
            input,
            messages,
            error_lines,
        };
        program.send(start_message(recogniser));
        assert!(matches!(
            program.message(),
            FromHelper::Reply(Reply::Ready { engines, .. }) if engines == "stand-in"
        ));
        program
    }

    fn send(&mut self, message: ToHelper) {
        let bytes = encode_to_helper(&message).unwrap();
        self.input.as_mut().unwrap().write_all(&bytes).unwrap();
    }

    fn question(&mut self) {
        for sample in [8_000, 0] {
            self.send(ToHelper::Sound {
                own_voice: false,
                samples: vec![sample; RATE as usize],
            });
        }
    }

    fn message(&self) -> FromHelper {
        self.messages.recv_timeout(PATIENCE).unwrap()
    }

    fn status_after_closing(&mut self) -> ExitStatus {
        self.input = None;
        exit_status(&mut self.child)
    }
}

fn start_message(recogniser: &str) -> ToHelper {
    ToHelper::Request(Request::Start(Start {
        recogniser: recogniser.into(),
        activity: PathBuf::new(),
        language_guess: None,
        voices: Vec::new(),
        language: Language::English,
        endpoint: EndpointConfig::default(),
        threads: 2,
    }))
}

fn exit_status(child: &mut Child) -> ExitStatus {
    let began = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(began.elapsed() < PATIENCE, "the program goes on");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn test_quits_when_its_input_closes() {
    let mut program = Program::start("");
    assert_eq!(program.status_after_closing().code(), Some(0));
}

#[test]
fn test_quits_while_busy() {
    let mut program = Program::start(RECOGNISER_THAT_NEVER_ENDS);
    program.question();
    assert_eq!(
        program.error_lines.recv_timeout(PATIENCE).unwrap(),
        STRAY_LINE,
        "recognition has begun"
    );
    assert_eq!(program.status_after_closing().code(), Some(0));
}

/// A shell stands for the app. What keeps the input open stands for another
/// program that was started at the same moment and got a copy of it.
#[cfg(target_os = "macos")]
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "no executor runs here that a child could block"
)]
fn test_ends_with_the_app_while_its_input_is_open() {
    use std::{fs, path::Path};

    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("app-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let input = folder.join("input");
    assert!(
        Command::new("/usr/bin/mkfifo")
            .arg(&input)
            .status()
            .unwrap()
            .success()
    );
    let mut app = Command::new("/bin/sh")
        .args(["-c", r#""$0" < "$1" & echo $!; read -r line"#])
        .arg(env!("CARGO_BIN_EXE_suzuri-voice-helper"))
        .arg(&input)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut kept_open = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&input)
        .unwrap();
    kept_open
        .write_all(&encode_to_helper(&start_message("")).unwrap())
        .unwrap();
    let mut output = BufReader::new(app.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let program: i32 = line.trim().parse().unwrap();
    // Its first message, so that it has begun.
    output.read_exact(&mut [0]).unwrap();

    app.kill().unwrap();
    app.wait().unwrap();
    let began = Instant::now();
    // SAFETY: signal 0 only asks whether the process exists.
    while unsafe { libc::kill(program, 0) } == 0 {
        assert!(began.elapsed() < PATIENCE, "the program goes on");
        thread::sleep(Duration::from_millis(5));
    }
    drop(kept_open);
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn test_speaks_and_listens_over_its_pipes() {
    let mut program = Program::start("");
    program.question();
    assert_eq!(
        program.message(),
        FromHelper::Reply(Reply::SpeechStarted { utterance: 1 })
    );
    assert!(matches!(
        program.message(),
        FromHelper::Reply(Reply::Heard { utterance: 1, text, .. }) if text == "heard 1.2 seconds"
    ));

    program.send(ToHelper::Request(Request::Say {
        piece: 1,
        text: "ten letters".into(),
        language: Language::French,
    }));
    let mut samples_heard = Vec::new();
    loop {
        match program.message() {
            FromHelper::Voice {
                piece,
                rate,
                samples,
            } => {
                assert_eq!((piece, rate), (1, 22_050));
                samples_heard.extend(samples);
            }
            FromHelper::Reply(reply) => {
                assert!(matches!(reply, Reply::Spoken { piece: 1, .. }));
                break;
            }
        }
    }
    assert_eq!(samples_heard.len(), 11 * 1_323);
    assert!(samples_heard.iter().any(|sample| *sample > 9_000));
}

#[test]
fn test_a_question_goes_on_over_its_pipes() {
    let mut program = Program::start("");
    program.question();
    for _ in 0..2 {
        program.message();
    }
    let sound = |program: &mut Program, sample| {
        program.send(ToHelper::Sound {
            own_voice: false,
            samples: vec![sample; RATE as usize],
        })
    };
    sound(&mut program, 8_000);
    assert_eq!(
        program.message(),
        FromHelper::Reply(Reply::SpeechStarted { utterance: 2 })
    );
    program.send(ToHelper::Request(Request::GoesOn { utterance: 2 }));
    sound(&mut program, 0);
    let FromHelper::Reply(Reply::Heard {
        utterance: 2,
        speech_ms,
        goes_on: true,
        ..
    }) = program.message()
    else {
        panic!("the second piece does not go on from the first");
    };
    assert!(speech_ms > 2_000);
}

#[test]
fn test_stray_prints_do_not_reach_the_app() {
    let mut program = Program::start("");
    program.question();
    program.send(ToHelper::Request(Request::FinishHearing));
    program.question();
    assert_eq!(
        program.error_lines.recv_timeout(PATIENCE).unwrap(),
        STRAY_LINE
    );
    loop {
        if let FromHelper::Reply(Reply::Heard { utterance: 2, .. }) = program.message() {
            break;
        }
    }
    assert_eq!(program.status_after_closing().code(), Some(0));
    // The thread that reads ends with the program, and panics on a stray byte.
    assert!(program.messages.recv_timeout(PATIENCE).is_err());
}

#[test]
fn test_ends_with_an_error_when_the_messages_make_no_sense() {
    let mut program = Program::start("");
    program
        .input
        .as_mut()
        .unwrap()
        .write_all(&[9, 0, 0, 0, 0])
        .unwrap();
    assert_eq!(exit_status(&mut program.child).code(), Some(1));
}

#[test]
fn test_check_names_its_engines() {
    let mut child = command(&["--check"]);
    let mut output = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .unwrap();
    assert_eq!(exit_status(&mut child).code(), Some(0));
    assert_eq!(output.lines().count(), 1);
    let description: serde_json::Value = serde_json::from_str(&output).unwrap();
    assert_eq!(description["engines"], "stand-in");
}
