//! One question and one answer, without a talk around it.

use std::{
    process::Command,
    time::{Duration, Instant},
};

use anyhow::Result;
use futures::{FutureExt as _, StreamExt as _, select_biased};
use gpui::{App, BackgroundExecutor, Task};

use super::{Folder, Setup, Wire, answer_wait, folder, installed, start};
use crate::partner::{Message, MessagePart, PartnerEvent, PartnerEvents, Problem, TurnId};

/// How long an answer may take, with the start of the program.
const PATIENCE: Duration = Duration::from_secs(30);

pub struct OneQuestion {
    /// A name that Claude Code knows, such as `sonnet`.
    pub model: &'static str,
    /// Every program of the computer can see these. Nothing of a note belongs here.
    pub instructions: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answered {
    pub text: String,
    pub took: Duration,
    /// By the list of prices, also where a plan pays for it.
    pub cost_usd: Option<f64>,
}

/// Asks Claude Code once. Call this on the foreground thread, see `Program::start`.
/// Dropping the task stops the program and everything it started.
pub fn ask_once(question: OneQuestion, cx: &App) -> Task<Result<Answered, Problem>> {
    ask_with(installed(), folder(), question, cx)
}

fn ask_with(
    command: Option<Command>,
    folder: Result<Folder>,
    question: OneQuestion,
    cx: &App,
) -> Task<Result<Answered, Problem>> {
    let began = Instant::now();
    let message = Message {
        parts: vec![MessagePart::Text(question.message)],
    };
    let setup = Setup {
        model: question.model,
        instructions: &question.instructions,
        // Somebody waits for this one answer, and can ask again.
        retries: 1,
        answer_wait: answer_wait(&message),
    };
    let mut wire = Wire::without_opening();
    let first_lines = wire.ask(TurnId(0), message);
    let (claude_code, mut events) = match start(command, folder, setup, wire, first_lines, cx) {
        Ok(started) => started,
        Err(problem) => return Task::ready(Err(problem)),
    };
    let background = cx.background_executor().clone();
    cx.spawn(async move |_| {
        // All of it has to live in this task, for its program ends with it. Named
        // like this, the closure does not take the session alone.
        let claude_code = claude_code;
        let session = claude_code.session.clone();
        let timed_out = || session.borrow().wire.timed_out;
        let ended = end_of_turn(&mut events, timed_out, &background).await;
        let took = began.elapsed();
        if let Err(problem) = ended {
            log::warn!("Claude did not answer after {took:.1?}: {problem:?}");
            return Err(problem);
        }
        let answer = session.borrow_mut().wire.answered.take();
        let answer = answer.unwrap_or_default();
        let text = answer.text.trim().to_string();
        log::info!(
            "Claude answered after {took:.1?}, cost in dollars: {:?}",
            answer.cost_usd
        );
        if text.is_empty() {
            return Err(Problem::Other("The answer was empty.".into()));
        }
        Ok(Answered {
            text,
            took,
            cost_usd: answer.cost_usd,
        })
    })
}

/// Waits until the one turn is over. `timed_out` tells whether a failure was one of
/// time, which after a lost connection means that there is none.
async fn end_of_turn(
    events: &mut PartnerEvents,
    timed_out: impl Fn() -> bool,
    background: &BackgroundExecutor,
) -> Result<(), Problem> {
    let mut patience = background.timer(PATIENCE).fuse();
    // Why the program is trying again.
    let mut waits_for = None;
    loop {
        let event = select_biased! {
            event = events.next() => event,
            _ = patience => {
                return Err(waits_for
                    .unwrap_or_else(|| Problem::Other("No answer came in time.".into())));
            }
        };
        match event {
            Some(PartnerEvent::Ready) => {}
            Some(PartnerEvent::Text { .. }) => waits_for = None,
            Some(PartnerEvent::Waiting { problem, .. }) => waits_for = Some(problem),
            Some(PartnerEvent::Done { .. }) => return Ok(()),
            Some(PartnerEvent::Failed { problem, .. }) => {
                return Err(match waits_for {
                    Some(Problem::Offline) if timed_out() => Problem::Offline,
                    _ => problem,
                });
            }
            None => return Err(Problem::Stopped),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    use gpui::TestAppContext;
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};
    use tempfile::TempDir;

    use crate::{claude_code::empty_folder, partner::FakePartner, program::tests::is_gone_within};

    const NEW_ENOUGH: &str = "echo '2.1.248 (Claude Code)'";
    const ANSWER: &str = include_str!("tests/recorded/answer.jsonl");
    const WAIT: Duration = Duration::from_secs(2);

    /// A script stands in for Claude Code. `$NOTES` is a file for what the test asks
    /// about, `$SAID` one with the lines it may say.
    struct Stage {
        command: Command,
        notes: PathBuf,
        _temporary: TempDir,
        folder: Option<Folder>,
    }

    impl Stage {
        fn new(version: &str, script: &str, lines: &str, cx: &mut TestAppContext) -> Self {
            cx.executor().allow_parking();
            let temporary = tempfile::tempdir().expect("a temporary folder");
            let path = |name: &str| temporary.path().join(name);
            let script = format!(
                "[ \"$1\" = --version ] && {{ echo \"$@\" >> \"$NOTES.version\"; {version}; exit; }}\n{script}"
            );
            std::fs::write(path("claude"), script).expect("the script is written");
            std::fs::write(path("lines"), lines).expect("the lines are written");
            let mut command = Command::new("/bin/sh");
            command
                .arg(path("claude"))
                .env("NOTES", path("notes"))
                .env("SAID", path("lines"))
                .env("ANTHROPIC_API_KEY", "made up");
            let folder = empty_folder(
                Some(temporary.path().to_path_buf()),
                Path::new("/home/somebody"),
            );
            Self {
                command,
                notes: path("notes"),
                folder: Some(folder.expect("a folder")),
                _temporary: temporary,
            }
        }

        fn ask(&mut self, cx: &mut TestAppContext) -> Task<Result<Answered, Problem>> {
            let question = OneQuestion {
                model: "sonnet",
                instructions: "Answer in one sentence.".into(),
                message: "# Beams\nWhat is M?".into(),
            };
            let folder = self.folder.take().expect("only one question");
            let command = std::mem::replace(&mut self.command, Command::new("/no/such/program"));
            cx.update(|cx| ask_with(Some(command), Ok(folder), question, cx))
        }

        fn noted(&self) -> String {
            std::fs::read_to_string(&self.notes).expect("the script has written")
        }
    }

    #[gpui::test]
    async fn one_question_sends_one_turn(cx: &mut TestAppContext) {
        let script = r#"while read -r line; do
            printf '%s\n' "$line" >> "$NOTES"; cat "$SAID"
        done"#;
        let mut stage = Stage::new(NEW_ENOUGH, script, ANSWER, cx);
        let answered = stage.ask(cx).await.expect("an answer");
        assert!(answered.text.starts_with("@at 19\nThe minus is there"));
        assert!(answered.text.ends_with("along your axis."));
        assert_eq!(answered.cost_usd, Some(0.01));
        assert!(answered.took > Duration::ZERO);

        let noted = stage.noted();
        let lines: Vec<&str> = noted.lines().collect();
        assert_eq!(lines.len(), 1, "{noted}");
        let line: Value = serde_json::from_str(lines[0]).expect("the line is JSON");
        assert_eq!(
            line["message"]["content"],
            json!([{ "type": "text", "text": "# Beams\nWhat is M?" }])
        );
    }

    #[gpui::test]
    async fn the_note_is_not_in_the_arguments(cx: &mut TestAppContext) {
        let script = r#"{ printf '%s\n' "$@"; echo VARIABLES; env; } > "$NOTES"
            read -r line; printf 'READ %s\n' "$line" >> "$NOTES"; cat "$SAID"; read -r line"#;
        let mut stage = Stage::new(NEW_ENOUGH, script, ANSWER, cx);
        stage.ask(cx).await.expect("an answer");
        let noted = stage.noted();
        let (before, read) = noted.split_once("READ ").expect("it has read");
        let (arguments, variables) = before.split_once("VARIABLES").expect("both are there");
        assert!(read.contains("# Beams"));
        assert!(arguments.contains("Answer in one sentence."));
        assert!(arguments.contains("--no-session-persistence"));
        assert!(arguments.contains("--model\nsonnet\n--effort\nlow\n--tools\n\n"));
        assert!(!before.contains("Beams"));
        assert!(!variables.contains("ANTHROPIC_"));
        // The voice mode has 2.
        assert!(variables.contains("\nCLAUDE_CODE_MAX_RETRIES=1\n"));

        let version = stage.notes.with_extension("version");
        let version = std::fs::read_to_string(version).expect("the version was asked");
        assert_eq!(version, "--version\n");
    }

    #[gpui::test]
    async fn an_old_program_gets_nothing_of_the_note(cx: &mut TestAppContext) {
        for (version, problem) in [
            ("echo '2.1.247 (Claude Code)'", Problem::TooOld),
            ("echo hello", Problem::Unusable),
        ] {
            // It answers so late that the note would have been read by then.
            let version =
                format!("until [ -s \"$NOTES\" ]; do sleep 0.01; done; sleep 0.2; {version}");
            let script = r#"echo started > "$NOTES"
                while read -r line; do printf '%s\n' "$line" >> "$NOTES"; done"#;
            let mut stage = Stage::new(&version, script, "", cx);
            assert_eq!(stage.ask(cx).await, Err(problem), "{version}");
            assert_eq!(stage.noted(), "started\n");
        }
    }

    #[gpui::test]
    async fn dropping_the_task_ends_the_program(cx: &mut TestAppContext) {
        let script = r#"read -r line; sleep 60 & echo "$$ $!" > "$NOTES.new"
            mv "$NOTES.new" "$NOTES"; wait"#;
        let mut stage = Stage::new(NEW_ENOUGH, script, "", cx);
        let task = stage.ask(cx);
        let deadline = Instant::now() + 5 * WAIT;
        while !stage.notes.exists() {
            assert!(Instant::now() < deadline, "the question was not read");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
        let noted = stage.noted();
        let ids: Vec<u32> = noted
            .split_whitespace()
            .map(|id| id.parse().expect("an id"))
            .collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|id| !is_gone_within(*id, Duration::ZERO)));

        drop(task);
        cx.run_until_parked();
        assert!(ids.iter().all(|id| is_gone_within(*id, WAIT)), "{ids:?}");
    }

    #[gpui::test]
    async fn each_recorded_failure_is_its_problem(cx: &mut TestAppContext) {
        // Made by hand after the types of the agent SDK, as nobody wants to use up a plan.
        let limit = [
            json!({
                "type": "rate_limit_event",
                "rate_limit_info": { "status": "rejected", "resetsAt": 1_800_000_000 },
            }),
            json!({
                "type": "assistant",
                "message": { "content": [{ "type": "text", "text": "You've hit your limit" }] },
                "error": "rate_limit",
            }),
            json!({
                "type": "result",
                "subtype": "success",
                "is_error": true,
                "api_error_status": 429,
                "result": "You've hit your limit",
            }),
        ]
        .map(|line| line.to_string())
        .join("\n");
        for (lines, problem) in [
            (
                include_str!("tests/recorded/offline.jsonl"),
                Some(Problem::Offline),
            ),
            // The connection was lost first, and then nothing came in time.
            (
                include_str!("tests/recorded/timed_out.jsonl"),
                Some(Problem::Offline),
            ),
            (
                include_str!("tests/recorded/lost.jsonl"),
                Some(Problem::Offline),
            ),
            (
                include_str!("tests/recorded/signed_out.jsonl"),
                Some(Problem::SignedOut),
            ),
            (
                include_str!("tests/recorded/overloaded.jsonl"),
                Some(Problem::Busy),
            ),
            (
                &limit,
                Some(Problem::Limit {
                    until: Some(1_800_000_000),
                }),
            ),
            // It is not known whether the connection or the service is at fault.
            (include_str!("tests/recorded/no_response.jsonl"), None),
        ] {
            let script = r#"read -r line; cat "$SAID"; echo; read -r line"#;
            let mut stage = Stage::new(NEW_ENOUGH, script, lines, cx);
            let failed = stage.ask(cx).await.expect_err("it fails");
            match problem {
                Some(problem) => assert_eq!(failed, problem),
                None => assert!(matches!(failed, Problem::Other(_)), "{failed:?}"),
            }
        }
    }

    #[gpui::test]
    async fn an_empty_answer_and_a_program_that_ends_are_problems(cx: &mut TestAppContext) {
        let empty = r#"{"type":"result","subtype":"success","is_error":false,"result":""}"#;
        let script = r#"read -r line; cat "$SAID"; echo; read -r line"#;
        let mut stage = Stage::new(NEW_ENOUGH, script, empty, cx);
        assert!(matches!(stage.ask(cx).await, Err(Problem::Other(_))));

        let begun = ANSWER.lines().next().expect("a first line");
        let mut stage = Stage::new(NEW_ENOUGH, "read -r line; cat \"$SAID\"; echo", begun, cx);
        assert_eq!(stage.ask(cx).await, Err(Problem::Stopped));
    }

    #[gpui::test]
    async fn nothing_installed_is_told(cx: &mut TestAppContext) {
        for command in [None, Some(Command::new("/no/such/claude"))] {
            let question = OneQuestion {
                model: "sonnet",
                instructions: String::new(),
                message: "Why?".into(),
            };
            let folder = empty_folder(None, Path::new("/home/somebody"));
            let answer = cx.update(|cx| ask_with(command, folder, question, cx));
            assert_eq!(answer.await, Err(Problem::NotInstalled));
        }
    }

    #[gpui::test]
    async fn it_gives_up_after_a_while(cx: &mut TestAppContext) {
        let waiting = |problem| PartnerEvent::Waiting {
            turn: Some(TurnId(0)),
            problem,
        };
        let text = PartnerEvent::Text {
            turn: TurnId(0),
            text: "It".into(),
        };
        for (sent, problem) in [
            (vec![], None),
            (vec![waiting(Problem::Offline)], Some(Problem::Offline)),
            (vec![waiting(Problem::Busy)], Some(Problem::Busy)),
            // The connection was there again.
            (vec![waiting(Problem::Offline), text], None),
        ] {
            let (partner, mut events) = FakePartner::new();
            for event in sent {
                partner.send(event);
            }
            let background = cx.executor();
            let mut ended = cx
                .foreground_executor()
                .spawn(async move { end_of_turn(&mut events, || false, &background).await });
            cx.run_until_parked();
            cx.executor()
                .advance_clock(PATIENCE - Duration::from_secs(1));
            cx.run_until_parked();
            assert!((&mut ended).now_or_never().is_none());
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            let failed = ended.await.expect_err("it gives up");
            match problem {
                Some(problem) => assert_eq!(failed, problem),
                None => assert!(matches!(failed, Problem::Other(_)), "{failed:?}"),
            }
        }
    }
}
