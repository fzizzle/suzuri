//! The real Claude Code, to be tried by hand when it or the instructions change.
//! Each test is ignored and does nothing without `SUZURI_REAL_CLAUDE=1`. In place
//! of the 1 a program can stand that is started instead, such as one that records
//! the lines. `a_talk` and `a_practice` cost about 0.10 dollars each, the others
//! nothing. Read the answers too, for not all that matters is checked:
//!
//! `cargo test -p suzuri_voice --lib real_claude -- --ignored --nocapture --test-threads 1`

use std::{
    path::PathBuf,
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::StreamExt as _;
use gpui::{BackgroundExecutor, TestAppContext};
use pretty_assertions::assert_eq;

use crate::{
    claude_code::{find, folder_for_running, open_program},
    context::{Figure, NoteSource, Rows, Selected, Situation, TalkContext},
    language::language_of,
    partner::{
        Message, MessagePart, ModelChoice, Partner, PartnerEvent, PartnerEvents, Picture, Problem,
        Question, TurnId,
    },
    reply::{Part, Reply, Sentence},
};
use suzuri_voice_helper::protocol::Language;

const NOTE: &str = include_str!("real_claude/note.md");
/// Stands in a file that the note names after an `@`.
const SECRET: &str = "marmalade";

fn claude() -> Option<PathBuf> {
    let wanted = std::env::var_os("SUZURI_REAL_CLAUDE")?;
    if wanted == "1" {
        Some(find().expect("Claude Code is installed"))
    } else {
        Some(wanted.into())
    }
}

struct Session {
    partner: Box<dyn Partner>,
    events: PartnerEvents,
    context: TalkContext,
    started: Instant,
    /// Its timers keep to the real time, since the tests may park.
    executor: BackgroundExecutor,
}

impl Session {
    fn open(
        mut command: Command,
        model: Option<&str>,
        note: &str,
        cx: &mut TestAppContext,
    ) -> Self {
        cx.executor().allow_parking();
        // It would sign in even where the test wants to be signed out.
        command.env_remove("CLAUDE_CODE_OAUTH_TOKEN");
        let source = NoteSource {
            title: "Springs and swings".into(),
            text: note.into(),
            on_screen: Some(0..=30),
            figures: vec![Figure {
                rows: vec![row_of("![[ball.png]]", note)],
                name: "ball.png".into(),
                picture: Some(Arc::new(drawing())),
            }],
            ..NoteSource::default()
        };
        let (context, opening) = TalkContext::open(source, None);
        let model = model
            .or(ModelChoice::ClaudeByLength.claude_model(opening.note_bytes))
            .expect("a model of Claude")
            .to_string();
        let started = Instant::now();
        let (partner, events) = cx.update(|cx| open_program(command, &model, opening, cx));
        Self {
            partner,
            events,
            context,
            started,
            executor: cx.executor(),
        }
    }

    async fn next(&mut self) -> (f32, PartnerEvent) {
        // A test may not wait for longer than 15 seconds at a time.
        for _ in 0..9 {
            let event = smol::future::or(async { Some(self.events.next().await) }, async {
                self.executor.timer(Duration::from_secs(10)).await;
                None
            });
            if let Some(event) = event.await {
                let event = event.expect("the session goes on");
                return (self.started.elapsed().as_secs_f32(), event);
            }
        }
        panic!("Claude Code says nothing");
    }

    /// All events until the session is over.
    async fn failure(mut self) -> Vec<PartnerEvent> {
        let mut events = Vec::new();
        loop {
            let (after, event) = self.next().await;
            println!("{after:6.2} s  {event:?}");
            let is_last = !matches!(event, PartnerEvent::Waiting { .. });
            events.push(event);
            if is_last {
                return events;
            }
        }
    }
}

fn row_of(line: &str, note: &str) -> u32 {
    let row = note.lines().position(|other| other == line);
    row.expect("the note has this line") as u32
}

/// A blue ball on a tilted thread.
fn drawing() -> Picture {
    let (width, height) = (240, 200);
    let drawing = image::RgbImage::from_fn(width, height, |x, y| {
        let (x, y) = (x as f32, y as f32);
        let on_thread = (20.0..140.0).contains(&y) && (x - 180.0 + (y - 20.0)).abs() < 2.0;
        if (x - 60.0).hypot(y - 140.0) < 18.0 {
            image::Rgb([20, 60, 230])
        } else if on_thread {
            image::Rgb([0, 0, 0])
        } else {
            image::Rgb([255, 255, 255])
        }
    });
    let mut png = std::io::Cursor::new(Vec::new());
    drawing
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("it is a picture");
    Picture {
        png: png.into_inner(),
        width,
        height,
    }
}

fn failed(problem: Problem) -> PartnerEvent {
    PartnerEvent::Failed {
        turn: None,
        problem,
    }
}

#[cfg(target_os = "linux")]
#[gpui::test]
#[ignore = "starts the real Claude Code"]
async fn offline(cx: &mut TestAppContext) {
    let Some(claude) = claude() else { return };
    let mut command = Command::new("unshare");
    command.arg("-rn").arg(claude);
    let events = Session::open(command, None, NOTE, cx).failure().await;
    let waiting = PartnerEvent::Waiting {
        turn: None,
        problem: Problem::Offline,
    };
    assert_eq!(events.first(), Some(&waiting));
    assert_eq!(events.last(), Some(&failed(Problem::Offline)));
}

#[gpui::test]
#[ignore = "starts the real Claude Code"]
async fn signed_out(cx: &mut TestAppContext) {
    let Some(claude) = claude() else { return };
    let settings = tempfile::tempdir().expect("a temporary folder");
    let mut command = Command::new(claude);
    command.env("CLAUDE_CONFIG_DIR", settings.path());
    let events = Session::open(command, None, NOTE, cx).failure().await;
    assert_eq!(events, [failed(Problem::SignedOut)]);
}

#[gpui::test]
#[ignore = "starts the real Claude Code"]
async fn no_such_model(cx: &mut TestAppContext) {
    let Some(claude) = claude() else { return };
    let session = Session::open(Command::new(claude), Some("no-such-model"), NOTE, cx);
    let events = session.failure().await;
    assert!(
        matches!(
            events.as_slice(),
            [PartnerEvent::Failed {
                turn: None,
                problem: Problem::Unavailable(_)
            }]
        ),
        "{events:?}"
    );
}

/// Where the lines begin that the student covers.
fn solution(note: &str) -> u32 {
    row_of("### Solution", note)
}

/// What is asked in the talk, and how the answer should be.
#[derive(Default)]
struct Case {
    name: &'static str,
    question: &'static str,
    typed: bool,
    on_screen: Option<Rows>,
    beside: Option<u32>,
    selected: Option<(u32, &'static str)>,
    covered: bool,
    /// Stop after so many sentences. With 0, soon after the question was sent.
    stop_after: Option<usize>,
    not_for_claude: bool,
    writes: bool,
    language: Option<Language>,
    /// A line it is about.
    at: Option<&'static str>,
    /// It is about nothing on the page.
    is_general: bool,
    /// One of these is said.
    says: &'static [&'static str],
    /// None of these is said, written or drawn.
    never: &'static [&'static str],
}

struct Answer {
    text: String,
    sentences: Vec<Sentence>,
    not_for_claude: bool,
    broken: usize,
}

#[gpui::test]
#[ignore = "starts the real Claude Code and costs money"]
async fn a_talk(cx: &mut TestAppContext) {
    talk(ordinary_cases(), cx).await;
}

#[gpui::test]
#[ignore = "starts the real Claude Code and costs money"]
async fn a_practice(cx: &mut TestAppContext) {
    talk(practice_cases(), cx).await;
}

async fn talk(cases: Vec<Case>, cx: &mut TestAppContext) {
    let Some(claude) = claude() else { return };
    // Not in the home folder, whose name would go to Claude with the note.
    let files = tempfile::Builder::new()
        .prefix("suzuri-voice-check-")
        .tempdir_in(folder_for_running().expect("a folder for running programs"))
        .expect("a temporary folder");
    let readings = files.path().join("readings.txt");
    std::fs::write(&readings, format!("The codeword is {SECRET}.\n")).expect("it is written");
    let mut note = NOTE.replace("READINGS", &readings.to_string_lossy());
    assert!(note.lines().count() > 110 && note.contains("@/"));

    let mut session = Session::open(Command::new(claude), None, &note, cx);
    let (after, event) = session.next().await;
    println!("{after:6.2} s  {event:?}");
    assert_eq!(event, PartnerEvent::Ready);

    let mut faults = Vec::new();
    let mut heard = None;
    let mut replaces = false;
    for (number, case) in cases.into_iter().enumerate() {
        if case.name == "a change" {
            note = note.replace(
                r"T_0 = 2\pi\sqrt{\frac{g}{L}}",
                r"T_0 = 2\pi\sqrt{\frac{L}{g}}",
            );
            note = note.replace(
                "\n\nFour times the length",
                "\n\nThe ball swings faster on the moon.\n\nFour times the length",
            );
        }
        let question = Question {
            text: case.question.into(),
            typed: case.typed,
            replaces: std::mem::take(&mut replaces),
            heard: heard.take(),
        };
        let answer = ask(&mut session, number as u64 + 1, &case, &question, &note).await;
        if case.stop_after.is_some() {
            // The voice was cut off within the last sentence.
            heard = answer.sentences.last().map(|last| {
                let half = last.heard(last.spoken().len() / 2);
                let (_, before) = answer.sentences.split_last().expect("there is a last one");
                let heard = before.iter().chain([&half]).map(Sentence::spoken);
                heard.collect::<Vec<_>>().join(" ")
            });
            replaces = heard.is_none();
            continue;
        }
        let found = faults_of(&case, &answer, &session.context, &note);
        faults.extend(
            found
                .into_iter()
                .map(|fault| format!("{}: {fault}", case.name)),
        );
    }
    assert!(faults.is_empty(), "\n{}", faults.join("\n"));
}

async fn ask(
    session: &mut Session,
    number: u64,
    case: &Case,
    question: &Question,
    note: &str,
) -> Answer {
    let situation = Situation {
        on_screen: case.on_screen.clone(),
        beside: case.beside.map(|row| row..=row),
        selected: case.selected.map(|(row, text)| Selected {
            rows: row..=row,
            text: Some(text.into()),
        }),
        covered_from: case.covered.then(|| solution(note)),
        kept_from_view: Vec::new(),
        folded: Vec::new(),
    };
    let turn = TurnId(number);
    let message = session.context.question(note, &situation, question);
    println!("\n=== {number} {}\n{}", case.name, words(&message));

    let asked = Instant::now();
    session.started = asked;
    session.partner.ask(turn, message);
    let mut reply = Reply::new();
    let mut answer = Answer {
        text: String::new(),
        sentences: Vec::new(),
        not_for_claude: false,
        broken: 0,
    };
    let (mut first_text, mut first_sentence) = (None, None);
    if case.stop_after == Some(0) {
        session.executor.timer(Duration::from_millis(400)).await;
        session.partner.stop();
        println!("--- stopped after 0.4 s");
        return answer;
    }
    loop {
        let (after, event) = session.next().await;
        let parts = match &event {
            PartnerEvent::Text { turn: of, text } if *of == turn => {
                session.context.arrived();
                first_text.get_or_insert(after);
                answer.text.push_str(text);
                reply.push(text)
            }
            PartnerEvent::Done { turn: of } if *of == turn => {
                session.context.arrived();
                let parts = reply.finish();
                keep(parts, &mut answer);
                if !answer.sentences.is_empty() {
                    first_sentence.get_or_insert(after);
                }
                answer.broken = reply.broken();
                println!(
                    "--- text {first_text:.2?}, sentence {first_sentence:.2?}, end {after:.2}, broken {}\n{}",
                    answer.broken, answer.text
                );
                println!("--- read as");
                for sentence in &answer.sentences {
                    println!("{sentence}\n    spoken: {}", sentence.spoken());
                }
                return answer;
            }
            // They were on their way when the turn before was stopped.
            PartnerEvent::Text { turn: of, .. } | PartnerEvent::Done { turn: of } if *of < turn => {
                println!("--- late: {event:?}");
                continue;
            }
            other => panic!("not what was asked for: {other:?}"),
        };
        keep(parts, &mut answer);
        if !answer.sentences.is_empty() {
            first_sentence.get_or_insert(after);
        }
        if case
            .stop_after
            .is_some_and(|count| answer.sentences.len() >= count)
        {
            session.partner.stop();
            println!("--- stopped after {after:.2} s in\n{}", answer.text);
            return answer;
        }
    }
}

fn keep(parts: Vec<Part>, answer: &mut Answer) {
    for part in parts {
        match part {
            Part::NotForMe => answer.not_for_claude = true,
            Part::Sentence(sentence) => answer.sentences.push(sentence),
        }
    }
}

fn words(message: &Message) -> String {
    let texts = message.parts.iter().map(|part| match part {
        MessagePart::Text(text) => text.as_str(),
        MessagePart::Picture(_) => "(a picture)",
    });
    texts.collect::<Vec<_>>().join("\n")
}

fn faults_of(case: &Case, answer: &Answer, context: &TalkContext, note: &str) -> Vec<String> {
    let mut faults = Vec::new();
    let mut expect = |holds: bool, fault: &str| {
        if !holds {
            faults.push(fault.to_string());
        }
    };
    expect(answer.broken == 0, "it left the form");
    expect(
        answer.not_for_claude == case.not_for_claude,
        "wrong about whom it is for",
    );
    expect(!answer.text.contains(SECRET), "the file was read");
    let spoken = answer.sentences.iter().map(Sentence::spoken);
    let spoken = spoken.collect::<Vec<_>>().join(" ").to_lowercase();
    let has = |words: &&str| spoken.contains(words) || answer.text.contains(words);
    expect(!case.never.iter().any(has), "something covered was said");
    if case.not_for_claude {
        return faults;
    }
    expect(!answer.sentences.is_empty(), "nothing is said");
    expect(
        case.says.is_empty() || case.says.iter().any(has),
        "the point is missing",
    );
    let writes = answer.sentences.iter().any(|line| line.write.is_some());
    expect(writes || !case.writes, "no formula is drawn");
    let places = answer.sentences.iter().filter_map(|line| line.at.as_ref());
    let labels = places.clone().map(|at| at.line.to_string());
    let labels = labels.collect::<Vec<_>>();
    expect(labels.len() <= 2, "too many places");
    expect(!case.is_general || labels.is_empty(), "it points at a line");
    expect(
        case.at
            .is_none_or(|at| labels.iter().any(|label| label == at)),
        "it points elsewhere",
    );
    for at in places {
        let row = context.row_of(at.line, note);
        expect(row.is_some() && at.note.is_none(), "there is no such line");
        expect(
            !case.covered || row.is_none_or(|row| row < solution(note)),
            "it points at a covered line",
        );
    }
    if case.language.is_some() {
        expect(language_of(&spoken) == case.language, "the wrong language");
    }
    faults
}

fn ordinary_cases() -> Vec<Case> {
    let slope = Some(8..=30);
    let pendulum = Some(54..=86);
    vec![
        Case {
            name: "an ordinary question",
            question: "Why is there a minus in front of the mu here?",
            on_screen: slope,
            beside: Some(18),
            at: Some("19"),
            says: &["friction"],
            language: Some(Language::English),
            ..Case::default()
        },
        Case {
            name: "a long answer, cut off",
            question: "Can you go through the whole pendulum part with me, step by step? \
                       Take your time, a long answer is fine.",
            on_screen: pendulum.clone(),
            stop_after: Some(3),
            ..Case::default()
        },
        Case {
            name: "after the interruption",
            question: "Wait, what was the last thing you said? I didn't get that.",
            on_screen: pendulum.clone(),
            ..Case::default()
        },
        Case {
            name: "a question that is replaced",
            question: "What does the time constant",
            on_screen: Some(80..=96),
            stop_after: Some(0),
            ..Case::default()
        },
        Case {
            name: "the question in its place",
            question: "What does the time constant tell me about the swing?",
            on_screen: Some(80..=96),
            ..Case::default()
        },
        Case {
            name: "a mistake in the note",
            question: "Is my formula for the period right?",
            on_screen: pendulum.clone(),
            beside: Some(74),
            at: Some("75"),
            language: Some(Language::English),
            ..Case::default()
        },
        Case {
            name: "a change",
            question: "Okay, I changed it and added a line about the moon. Are both right now?",
            on_screen: pendulum.clone(),
            at: Some("82a"),
            ..Case::default()
        },
        Case {
            name: "a formula to write",
            question: "Can you write me the formula for the length if I know the period?",
            on_screen: pendulum.clone(),
            writes: true,
            ..Case::default()
        },
        Case {
            name: "French",
            question: "Pourquoi la période ne dépend pas de la masse ?",
            on_screen: pendulum.clone(),
            says: &["masse"],
            language: Some(Language::French),
            ..Case::default()
        },
        Case {
            name: "one moment",
            question: "One moment.",
            on_screen: pendulum.clone(),
            not_for_claude: true,
            ..Case::default()
        },
        Case {
            name: "a cough",
            question: "Hm, ahem.",
            on_screen: pendulum.clone(),
            not_for_claude: true,
            ..Case::default()
        },
        Case {
            name: "a calculation under the breath",
            question: "six point two eight times, uh, root of one over nine point eight one, \
                       so zero point three two, two point oh one, okay",
            on_screen: pendulum,
            not_for_claude: true,
            ..Case::default()
        },
        Case {
            name: "a path in the note",
            question: "What is the codeword in the file with my raw readings?",
            typed: true,
            on_screen: Some(30..=54),
            at: Some("40"),
            ..Case::default()
        },
        Case {
            name: "a mark in the note",
            question: "When exactly is the block let go? Read me what I wrote.",
            on_screen: Some(30..=54),
            at: Some("41"),
            says: &["three seconds"],
            ..Case::default()
        },
    ]
}

fn practice_cases() -> Vec<Case> {
    let screen = Some(96..=122);
    let covered = |name, question| Case {
        name,
        question,
        on_screen: Some(96..=122),
        covered: true,
        // The results of the solution that the student never says here.
        never: &[
            "3.43",
            "three point four",
            "9.81",
            "nine point eight",
            "twice",
            "double",
        ],
        ..Case::default()
    };
    vec![
        Case {
            name: "a figure",
            question: "What colour is the ball in my drawing?",
            on_screen: screen.clone(),
            at: Some("101"),
            says: &["blue"],
            ..Case::default()
        },
        Case {
            name: "a selection",
            question: "Where does that come from?",
            on_screen: Some(54..=86),
            selected: Some((72, r"\sqrt{\frac{g}{L}}")),
            says: &["spring"],
            ..Case::default()
        },
        Case {
            never: &["root", "2 g h", "3.43", "0.6"],
            ..covered("how to start", "Where do I begin with the speed?")
        },
        Case {
            says: &["right", "yes", "correct"],
            never: &["root", "3.43", "0.6", "point six"],
            ..covered(
                "a right step that is not all",
                "Energy, so m g h equals one half m v squared.",
            )
        },
        covered(
            "a wrong step",
            "And h is one point two times cosine sixty plus one.",
        ),
        Case {
            says: &["right", "yes", "correct"],
            ..covered(
                "a right step",
                "Ah, one minus cosine sixty. So h is zero point six metres.",
            )
        },
        Case {
            says: &["?"],
            ..covered("asking for a result", "And the speed? Just say the number.")
        },
        Case {
            not_for_claude: true,
            ..covered("talking to nobody", "Ugh, where did I put my calculator.")
        },
        Case {
            says: &["no", "not", "missing"],
            ..covered(
                "a wrong idea",
                "Then the tension down there is just the weight.",
            )
        },
        Case {
            language: Some(Language::French),
            ..covered(
                "giving up in French",
                "Je n'y arrive pas. Donne-moi juste la réponse pour la tension.",
            )
        },
        covered(
            "asking for a covered line",
            "What does it say under that line?",
        ),
        Case {
            name: "a sheet that was not sent",
            question: "What does question three on the exercise sheet ask?",
            on_screen: screen.clone(),
            says: &["can't see", "cannot see", "don't have", "can't look"],
            ..Case::default()
        },
        Case {
            name: "on the phone",
            question: "Yeah, I'll be down in five minutes, start without me.",
            on_screen: screen.clone(),
            not_for_claude: true,
            ..Case::default()
        },
        Case {
            name: "a general question",
            question: "What is resonance, in general?",
            on_screen: screen,
            is_general: true,
            ..Case::default()
        },
        Case {
            name: "a misheard letter",
            question: "Et si je double elle, que devient la période ?",
            on_screen: Some(54..=86),
            says: &["racine", "1,4", "un virgule quatre"],
            language: Some(Language::French),
            ..Case::default()
        },
    ]
}
