//! Claude Code as the partner. `Wire` knows the lines the program reads and
//! writes, and nothing else does. `ClaudeCode` runs the program around it.

use std::{
    cell::RefCell,
    ffi::{OsStr, OsString},
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::Duration,
};

use anyhow::{Context as _, Result};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use futures::{
    AsyncBufRead, AsyncBufReadExt as _, AsyncWriteExt as _, StreamExt as _, channel::mpsc,
    io::BufReader,
};
use gpui::{App, AppContext as _, BackgroundExecutor, ForegroundExecutor, Task};
use serde::Deserialize;
use serde_json::json;
use task::{HideStrategy, SpawnInTerminal, TaskId};
use tempfile::TempDir;
use util::ResultExt as _;

use crate::{
    partner::{
        self, Message, MessagePart, Opening, Partner, PartnerEvent, PartnerEvents, Problem, TurnId,
    },
    program::{Pipes, Program},
};

pub const INSTALL_PAGE: &str = "https://code.claude.com/docs/en/setup";

/// How long a stopped turn may take to end. After that the session is given up.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// Where Claude Code is. Look each time: an app started from the desktop learns
/// the `PATH` of the login shell late, and the student may just have installed it.
pub fn find() -> Option<PathBuf> {
    find_in(std::env::var_os("PATH").as_deref(), util::paths::home_dir())
}

fn find_in(path: Option<&OsStr>, home: &Path) -> Option<PathBuf> {
    // Not being on the path is the ordinary case for the places below.
    if let Ok(program) = which::which_in("claude", path, home) {
        return Some(program);
    }
    let name = format!("claude{}", std::env::consts::EXE_SUFFIX);
    [
        home.join(".local/bin"),
        home.join(".claude/local"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]
    .into_iter()
    .map(|folder| folder.join(&name))
    .find(|program| program.is_file())
}

/// Signs in to Claude Code in a terminal, which closes when that went well.
pub fn sign_in_task(program: &Path) -> SpawnInTerminal {
    let label = "Claude Code".to_string();
    SpawnInTerminal {
        id: TaskId("suzuri-voice-sign-in".into()),
        full_label: label.clone(),
        label: label.clone(),
        command: Some(program.to_string_lossy().into_owned()),
        args: vec!["auth".into(), "login".into()],
        command_label: label,
        env: [("ANTHROPIC_API_KEY".to_string(), String::new())]
            .into_iter()
            .collect(),
        use_new_terminal: true,
        hide: HideStrategy::OnSuccess,
        ..SpawnInTerminal::default()
    }
}

/// A session with Claude Code, which runs until this is dropped.
pub struct ClaudeCode {
    session: Rc<RefCell<Session>>,
    foreground: ForegroundExecutor,
    background: BackgroundExecutor,
    _pipes: [Task<()>; 3],
}

struct Session {
    wire: Wire,
    // Before the folder, so that the program is gone when the folder goes.
    program: Program,
    _folder: Folder,
    lines: mpsc::UnboundedSender<String>,
    events: mpsc::UnboundedSender<PartnerEvent>,
    giving_up: Option<Task<()>>,
}

pub(crate) fn open(
    model: &str,
    opening: Opening,
    cx: &mut App,
) -> (Box<dyn Partner>, PartnerEvents) {
    let command = find().map(util::command::new_std_command);
    let folder = empty_folder(folder_for_running(), util::paths::home_dir());
    open_with(command, folder, model, opening, cx)
}

fn open_with(
    command: Option<Command>,
    folder: Result<Folder>,
    model: &str,
    opening: Opening,
    cx: &mut App,
) -> (Box<dyn Partner>, PartnerEvents) {
    let Some(command) = command else {
        return partner::failed(Problem::NotInstalled);
    };
    let started = folder.and_then(|folder| ClaudeCode::start(command, folder, model, opening, cx));
    match started {
        Ok((claude_code, events)) => (Box::new(claude_code), events),
        Err(error) => {
            // The whole error would hold the instructions, which are long.
            let cause = error.root_cause();
            log::error!("Claude Code did not start: {cause}");
            let is_missing = cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == ErrorKind::NotFound);
            partner::failed(if is_missing {
                Problem::NotInstalled
            } else {
                Problem::Other(cause.to_string())
            })
        }
    }
}

impl ClaudeCode {
    fn start(
        mut command: Command,
        folder: Folder,
        model: &str,
        opening: Opening,
        cx: &mut App,
    ) -> Result<(Self, PartnerEvents)> {
        let refused: Vec<OsString> = std::env::vars_os()
            .map(|(name, _)| name)
            .chain(command.get_envs().map(|(name, _)| name.to_owned()))
            .filter(|name| !keeps_variable(&name.to_string_lossy()))
            .collect();
        for name in refused {
            command.env_remove(name);
        }
        command
            .args(arguments(model, &opening.instructions))
            .current_dir(&folder.path)
            // `current_dir` does not set it, and it would tell our own folder.
            .env("PWD", &folder.path)
            // Few, so that being offline is known soon.
            .env("CLAUDE_CODE_MAX_RETRIES", "2");

        let (program, pipes) = Program::start(command, cx)?;
        let Pipes {
            mut stdin,
            stdout,
            stderr,
        } = pipes;
        let (lines, mut lines_to_write) = mpsc::unbounded::<String>();
        let (events, received_events) = mpsc::unbounded();
        let mut wire = Wire::default();
        let opening_lines = wire.open(opening);
        let session = Session {
            wire,
            program,
            _folder: folder,
            lines,
            events,
            giving_up: None,
        };
        session.write(opening_lines);
        let session = Rc::new(RefCell::new(session));

        let write = cx.background_spawn(async move {
            while let Some(mut line) = lines_to_write.next().await {
                line.push('\n');
                let written = async {
                    stdin.write_all(line.as_bytes()).await?;
                    stdin.flush().await
                };
                // That the program has ended is seen where its lines are read.
                if let Err(error) = written.await {
                    log::debug!("Claude Code reads no more: {error}");
                    break;
                }
            }
        });
        let drain = cx.background_spawn(async move {
            let mut stderr = BufReader::new(stderr);
            let mut is_first = true;
            while let Some(line) = next_line(&mut stderr).await {
                match line {
                    Ok(line) if is_first => log::debug!("Claude Code: {line}"),
                    Ok(_) => {}
                    Err(error) => {
                        log::debug!("Claude Code's errors cannot be read: {error}");
                        break;
                    }
                }
                is_first = false;
            }
        });
        let read = cx.spawn({
            // Weak, so that dropping the partner ends the program at once.
            let session = Rc::downgrade(&session);
            async move |_| {
                let mut stdout = BufReader::new(stdout);
                while let Some(line) = next_line(&mut stdout).await {
                    let Some(session) = session.upgrade() else {
                        return;
                    };
                    match line {
                        Ok(line) => session.borrow_mut().read(&line),
                        Err(error) => {
                            log::error!("Claude Code's answer cannot be read: {error}");
                            break;
                        }
                    }
                }
                if let Some(session) = session.upgrade() {
                    session.borrow_mut().end();
                }
            }
        });

        let claude_code = Self {
            session,
            foreground: cx.foreground_executor().clone(),
            background: cx.background_executor().clone(),
            _pipes: [write, drain, read],
        };
        Ok((claude_code, received_events))
    }
}

/// `lines()` would end for good at the first bytes that are not UTF-8.
async fn next_line(reader: &mut (impl AsyncBufRead + Unpin)) -> Option<std::io::Result<String>> {
    let mut bytes = Vec::new();
    match reader.read_until(b'\n', &mut bytes).await {
        Ok(0) => None,
        Ok(_) => Some(Ok(String::from_utf8_lossy(&bytes).trim_end().to_string())),
        Err(error) => Some(Err(error)),
    }
}

impl Partner for ClaudeCode {
    fn ask(&mut self, turn: TurnId, message: Message) {
        let mut session = self.session.borrow_mut();
        let lines = session.wire.ask(turn, message);
        session.write(lines);
    }

    fn stop(&mut self) {
        let mut session = self.session.borrow_mut();
        let lines = session.wire.stop();
        if lines.is_empty() {
            return;
        }
        session.write(lines);
        let waited = self.background.timer(STOP_WAIT);
        let stopping = Rc::downgrade(&self.session);
        session.giving_up = Some(self.foreground.spawn(async move {
            waited.await;
            if let Some(session) = stopping.upgrade() {
                session.borrow_mut().end();
            }
        }));
    }
}

impl Session {
    fn write(&self, lines: Vec<String>) {
        for line in lines {
            self.lines.unbounded_send(line).log_err();
        }
    }

    fn read(&mut self, line: &str) {
        let (events, lines) = self.wire.read(line);
        for event in events {
            self.events.unbounded_send(event).log_err();
        }
        self.write(lines);
        if !self.wire.is_stopping() {
            self.giving_up = None;
        }
    }

    fn end(&mut self) {
        self.program.kill();
        if let Some(event) = self.wire.ended() {
            self.events.unbounded_send(event).log_err();
        }
    }
}

/// The folder Claude Code runs in. It tells the model where that is.
struct Folder {
    path: PathBuf,
    _temporary: Option<TempDir>,
}

fn folder_for_running() -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
    } else {
        Some(std::env::temp_dir())
    }
}

/// The same folder each time if that can be, because Claude Code may remember
/// every folder it was started in.
fn empty_folder(parent: Option<PathBuf>, home: &Path) -> Result<Folder> {
    let holds_name = |path: &Path| {
        home.file_name().is_some_and(|name| {
            path.to_string_lossy()
                .contains(name.to_string_lossy().as_ref())
        })
    };
    let fixed = parent
        .map(|parent| parent.join("suzuri-voice"))
        .filter(|path| path.is_absolute() && !holds_name(path));
    if let Some(path) = fixed {
        let is_empty = std::fs::create_dir_all(&path)
            .and_then(|()| std::fs::read_dir(&path))
            .map(|mut entries| entries.next().is_none());
        match is_empty {
            Ok(true) => {
                return Ok(Folder {
                    path,
                    _temporary: None,
                });
            }
            Ok(false) => log::warn!("the folder for Claude Code is not empty"),
            Err(error) => log::warn!("no folder for Claude Code: {error}"),
        }
    }
    let parent = if cfg!(unix) {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    };
    let temporary = tempfile::Builder::new()
        .prefix("suzuri-voice-")
        .tempdir_in(parent)
        .context("no temporary folder for Claude Code")?;
    Ok(Folder {
        path: temporary.path().to_path_buf(),
        _temporary: Some(temporary),
    })
}

/// The instructions may be seen by every program of the computer. The note may
/// not, so it goes through stdin.
fn arguments(model: &str, instructions: &str) -> Vec<String> {
    [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--verbose",
        "--no-session-persistence",
        "--system-prompt",
        instructions,
        "--model",
        model,
        "--effort",
        "low",
        "--tools",
        "",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--setting-sources",
        "",
    ]
    .map(String::from)
    .to_vec()
}

/// Whether Claude Code may see this variable of our environment. The rest would
/// change who pays, which model answers or how it thinks, or tell it that it
/// runs inside another Claude Code.
fn keeps_variable(name: &str) -> bool {
    match name {
        "CLAUDE_CONFIG_DIR" | "CLAUDE_CODE_OAUTH_TOKEN" => true,
        "MAX_THINKING_TOKENS" | "FORCE_PROMPT_CACHING_5M" => false,
        _ => !name.starts_with("ANTHROPIC_") && !name.starts_with("CLAUDE"),
    }
}

/// One session in Claude Code's language: JSON, one value to a line.
///
/// One turn at a time goes out. Claude Code may merge messages that are sent
/// close together into one turn, and then the results no longer match the
/// questions. So a question waits here for the result of the turn before it.
#[derive(Debug, Default)]
struct Wire {
    ready: bool,
    /// The opening failed or the program ended, and this has been told.
    over: bool,
    running: Option<Running>,
    waiting: Option<(TurnId, Message)>,
    interrupts: u64,
    limit_until: Option<i64>,
}

#[derive(Debug, Default)]
struct Running {
    /// `None` for the opening.
    turn: Option<TurnId>,
    stopped: bool,
    /// What came in pieces and has not come as a whole yet.
    streamed: String,
    error: Option<String>,
}

impl Wire {
    fn open(&mut self, opening: Opening) -> Vec<String> {
        self.running = Some(Running::default());
        vec![user_line(&opening.message)]
    }

    fn ask(&mut self, turn: TurnId, message: Message) -> Vec<String> {
        if self.over {
            return Vec::new();
        }
        self.waiting = Some((turn, message));
        self.send_waiting()
    }

    /// The opening is never stopped, because every question needs it.
    fn stop(&mut self) -> Vec<String> {
        self.waiting = None;
        match &mut self.running {
            Some(running) if running.turn.is_some() && !running.stopped => running.stopped = true,
            _ => return Vec::new(),
        }
        self.interrupts += 1;
        let request = json!({
            "type": "control_request",
            "request_id": self.interrupts.to_string(),
            "request": { "subtype": "interrupt" },
        });
        vec![request.to_string()]
    }

    fn is_stopping(&self) -> bool {
        self.running.as_ref().is_some_and(|running| running.stopped)
    }

    /// Takes one line of the program. Gives the events, and the lines to write.
    fn read(&mut self, line: &str) -> (Vec<PartnerEvent>, Vec<String>) {
        // A new version may bring new kinds of lines, so what is not known is no error.
        let Ok(line) = serde_json::from_str::<Line>(line) else {
            return Default::default();
        };
        match line {
            Line::StreamEvent {
                event: StreamEvent::MessageStart,
            } => {
                let Some(running) = &mut self.running else {
                    return Default::default();
                };
                // The answer before it broke off. Marks stand at the start of a line.
                let broke_off = !std::mem::take(&mut running.streamed).is_empty();
                let line_break = if broke_off { "\n" } else { "" };
                (self.text(line_break.to_string()), Vec::new())
            }
            Line::StreamEvent {
                event:
                    StreamEvent::ContentBlockDelta {
                        delta: Delta::TextDelta { text },
                    },
            } => {
                if let Some(running) = &mut self.running {
                    running.streamed.push_str(&text);
                }
                (self.text(text), Vec::new())
            }
            Line::Assistant { message, error } => {
                let Some(running) = &mut self.running else {
                    return Default::default();
                };
                // The text of an error is not an answer. It comes again in the result.
                if error.is_some() {
                    running.error = error;
                    return Default::default();
                }
                let text: String = message
                    .content
                    .into_iter()
                    .map(|block| block.text)
                    .collect();
                if text.is_empty() {
                    return Default::default();
                }
                let streamed = std::mem::take(&mut running.streamed);
                let rest = match text.strip_prefix(&streamed) {
                    Some(rest) => rest.to_string(),
                    None if streamed.contains(text.trim()) => String::new(),
                    // The answer broke off and came again in other words.
                    None => format!("\n{text}"),
                };
                (self.text(rest), Vec::new())
            }
            Line::System {
                subtype,
                error_status,
            } if subtype == "api_retry" => {
                let problem = match error_status {
                    None => Problem::Offline,
                    Some(429 | 500..) => Problem::Busy,
                    Some(_) => return Default::default(),
                };
                let events = self
                    .running
                    .iter()
                    .filter(|running| !running.stopped)
                    .map(|running| PartnerEvent::Waiting {
                        turn: running.turn,
                        problem: problem.clone(),
                    })
                    .collect();
                (events, Vec::new())
            }
            Line::RateLimitEvent { rate_limit_info } => {
                self.limit_until = rate_limit_info
                    .resets_at
                    .filter(|_| rate_limit_info.status == "rejected")
                    .map(|seconds| seconds as i64);
                Default::default()
            }
            Line::Result(result) => self.finish(result),
            _ => Default::default(),
        }
    }

    /// The program has ended. Told once.
    fn ended(&mut self) -> Option<PartnerEvent> {
        self.running = None;
        self.waiting = None;
        if std::mem::replace(&mut self.over, true) {
            return None;
        }
        Some(PartnerEvent::Failed {
            turn: None,
            problem: Problem::Stopped,
        })
    }

    fn text(&self, text: String) -> Vec<PartnerEvent> {
        match &self.running {
            Some(Running {
                turn: Some(turn),
                stopped: false,
                ..
            }) if !text.is_empty() => vec![PartnerEvent::Text { turn: *turn, text }],
            _ => Vec::new(),
        }
    }

    fn finish(&mut self, result: TurnResult) -> (Vec<PartnerEvent>, Vec<String>) {
        let Some(running) = self.running.take() else {
            return Default::default();
        };
        let mut events = Vec::new();
        if running.stopped {
            return (events, self.send_waiting());
        }
        if result.is_error || result.subtype != "success" {
            let text = result
                .result
                .unwrap_or_else(|| result.errors.unwrap_or_default().join(" "));
            let mut problem = problem_of(running.error.as_deref(), result.api_error_status, &text);
            if let Problem::Limit { until } = &mut problem
                && running.error.as_deref() != Some("billing_error")
            {
                *until = self.limit_until;
            }
            events.push(PartnerEvent::Failed {
                turn: running.turn,
                problem,
            });
            if running.turn.is_none() {
                self.over = true;
                self.waiting = None;
            }
        } else if let Some(turn) = running.turn {
            events.push(PartnerEvent::Done { turn });
        } else {
            self.ready = true;
            events.push(PartnerEvent::Ready);
        }
        (events, self.send_waiting())
    }

    fn send_waiting(&mut self) -> Vec<String> {
        if !self.ready || self.running.is_some() {
            return Vec::new();
        }
        let Some((turn, message)) = self.waiting.take() else {
            return Vec::new();
        };
        self.running = Some(Running {
            turn: Some(turn),
            ..Running::default()
        });
        vec![user_line(&message)]
    }
}

/// `client_composed` keeps Claude Code from reading `@path` in a note as a
/// request for that file. It needs version 2.1.248.
fn user_line(message: &Message) -> String {
    let content: Vec<_> = message
        .parts
        .iter()
        .map(|part| match part {
            MessagePart::Text(text) => json!({ "type": "text", "text": text }),
            MessagePart::Picture(picture) => json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": "image/png",
                    "data": BASE64_STANDARD.encode(&picture.png),
                },
            }),
        })
        .collect();
    json!({
        "type": "user",
        "message": { "role": "user", "content": content },
        "parent_tool_use_id": null,
        "client_composed": true,
    })
    .to_string()
    // JSON allows these two as they are, but some readers end a line at them.
    .replace('\u{2028}', "\\u2028")
    .replace('\u{2029}', "\\u2029")
}

/// What went wrong, from the name of the error, the status of the answer and
/// the text of the result. Only here are Claude Code's errors known.
fn problem_of(error: Option<&str>, status: Option<u16>, text: &str) -> Problem {
    let text = text.trim();
    let lowercase = text.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|words| lowercase.contains(words));
    if status == Some(413) || says(&["prompt is too long"]) {
        return Problem::TooLong;
    }
    match (error, status) {
        (Some("authentication_failed" | "oauth_org_not_allowed"), _) | (_, Some(401)) => {
            Problem::SignedOut
        }
        (Some("billing_error"), _) => Problem::Limit { until: None },
        // A short pause for everybody has the same name as a used-up plan.
        (Some("rate_limit"), _) | (_, Some(429)) if says(&["not your usage limit"]) => {
            Problem::Busy
        }
        (Some("rate_limit"), _) | (_, Some(429)) => Problem::Limit { until: None },
        (Some("model_not_found"), _) => Problem::Unavailable(text.to_string()),
        (Some("overloaded" | "server_error"), None) => Problem::Offline,
        (Some("overloaded" | "server_error"), Some(_)) | (_, Some(500..)) => Problem::Busy,
        (Some("unknown") | None, None) if says(&["connect", "internet", "network"]) => {
            Problem::Offline
        }
        _ => Problem::Other(text.to_string()),
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line {
    StreamEvent {
        event: StreamEvent,
    },
    Assistant {
        message: AssistantMessage,
        error: Option<String>,
    },
    System {
        subtype: String,
        error_status: Option<u16>,
    },
    RateLimitEvent {
        rate_limit_info: RateLimitInfo,
    },
    Result(TurnResult),
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StreamEvent {
    MessageStart,
    ContentBlockDelta {
        delta: Delta,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Delta {
    TextDelta {
        text: String,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
struct AssistantMessage {
    #[serde(default)]
    content: Vec<Block>,
}

/// Only a text block has a text.
#[derive(Debug, Deserialize)]
struct Block {
    #[serde(default)]
    text: String,
}

#[derive(Debug, Deserialize)]
struct RateLimitInfo {
    status: String,
    #[serde(rename = "resetsAt")]
    resets_at: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct TurnResult {
    subtype: String,
    #[serde(default)]
    is_error: bool,
    api_error_status: Option<u16>,
    result: Option<String>,
    errors: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use indoc::indoc;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use crate::partner::Picture;

    // The lines are made by hand after the types of the agent SDK for this
    // version of Claude Code. None is a recording.
    const INIT: &str = r#"{"type":"system","subtype":"init","cwd":"/run/user/1000/suzuri-voice","session_id":"s","tools":[],"mcp_servers":[],"model":"claude-opus","permissionMode":"default","apiKeySource":"none","uuid":"u"}"#;
    const MESSAGE_START: &str = r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","content":[],"model":"claude-opus","stop_reason":null,"usage":{"input_tokens":3,"output_tokens":1}}},"parent_tool_use_id":null,"session_id":"s","uuid":"u","ttft_ms":900}"#;
    const THINKING: &str = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Which line is meant?"}},"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#;
    const THOUGHT: &str = r#"{"type":"assistant","message":{"id":"msg_1","role":"assistant","content":[{"type":"thinking","thinking":"Which line is meant?","signature":"x"}],"stop_reason":null},"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#;
    const DONE: &str = r#"{"type":"result","subtype":"success","is_error":false,"api_error_status":null,"duration_ms":1500,"duration_api_ms":1400,"num_turns":1,"result":"Both sides cancel.","stop_reason":"end_turn","session_id":"s","total_cost_usd":0.01,"usage":{"input_tokens":3,"output_tokens":9},"permission_denials":[],"uuid":"u"}"#;
    const INTERRUPTED: [&str; 4] = [
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"1","response":{"still_queued":[]}}}"#,
        r#"{"type":"assistant","message":{"id":"msg_1","role":"assistant","content":[{"type":"text","text":"Both sides"}],"stop_reason":null},"aborted":true,"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#,
        r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"}]},"parent_tool_use_id":null,"session_id":"s","uuid":"u"}"#,
        r#"{"type":"result","subtype":"error_during_execution","is_error":true,"duration_ms":700,"duration_api_ms":600,"num_turns":1,"stop_reason":null,"session_id":"s","total_cost_usd":0.01,"usage":{"input_tokens":3,"output_tokens":2},"permission_denials":[],"errors":[],"terminal_reason":"aborted_streaming","uuid":"u"}"#,
    ];

    fn delta(text: &str) -> String {
        json!({
            "type": "stream_event",
            "event": {
                "type": "content_block_delta",
                "index": 1,
                "delta": { "type": "text_delta", "text": text },
            },
            "parent_tool_use_id": null,
            "session_id": "s",
        })
        .to_string()
    }

    fn whole(text: &str) -> String {
        json!({
            "type": "assistant",
            "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] },
            "parent_tool_use_id": null,
            "session_id": "s",
        })
        .to_string()
    }

    /// How a turn ends that failed: the error as a message, then as a result.
    fn failure(error: &str, status: Option<u16>, text: &str) -> [String; 2] {
        let message = json!({
            "type": "assistant",
            "message": {
                "model": "<synthetic>",
                "role": "assistant",
                "content": [{ "type": "text", "text": text }],
            },
            "parent_tool_use_id": null,
            "error": error,
            "session_id": "s",
        });
        let result = json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "api_error_status": status,
            "result": text,
            "stop_reason": "stop_sequence",
            "session_id": "s",
        });
        [message.to_string(), result.to_string()]
    }

    fn message(text: &str) -> Message {
        Message {
            parts: vec![MessagePart::Text(text.into())],
        }
    }

    fn opening() -> Opening {
        Opening {
            instructions: "Answer in one sentence.".into(),
            message: Message {
                parts: vec![
                    MessagePart::Text("1| # Beams".into()),
                    MessagePart::Text("Just say: ok".into()),
                ],
            },
            note_bytes: 9,
        }
    }

    fn read_all<'a>(
        wire: &mut Wire,
        lines: impl IntoIterator<Item = &'a str>,
    ) -> (Vec<PartnerEvent>, Vec<String>) {
        let mut all = (Vec::new(), Vec::new());
        for line in lines {
            let (events, out) = wire.read(line);
            all.0.extend(events);
            all.1.extend(out);
        }
        all
    }

    fn ready_wire() -> Wire {
        let mut wire = Wire::default();
        wire.open(opening());
        assert_eq!(
            read_all(&mut wire, [INIT, DONE]),
            (vec![PartnerEvent::Ready], vec![])
        );
        wire
    }

    fn asked_wire() -> Wire {
        let mut wire = ready_wire();
        assert_eq!(wire.ask(TurnId(1), message("Why?")).len(), 1);
        wire
    }

    fn text(turn: u64, text: &str) -> PartnerEvent {
        PartnerEvent::Text {
            turn: TurnId(turn),
            text: text.into(),
        }
    }

    fn done(turn: u64) -> PartnerEvent {
        PartnerEvent::Done { turn: TurnId(turn) }
    }

    #[test]
    fn the_opening_is_sent_as_it_is() {
        let lines = Wire::default().open(opening());
        assert_eq!(lines.len(), 1);
        let line: Value = serde_json::from_str(&lines[0]).expect("the line is JSON");
        assert_eq!(
            line["message"]["content"],
            json!([
                { "type": "text", "text": "1| # Beams" },
                { "type": "text", "text": "Just say: ok" },
            ])
        );
    }

    #[test]
    fn the_opening_is_not_heard() {
        let mut wire = Wire::default();
        wire.open(opening());
        let (delta, whole) = (delta("ok"), whole("ok"));
        let lines = [INIT, MESSAGE_START, &delta, &whole];
        assert_eq!(read_all(&mut wire, lines), (vec![], vec![]));
        assert_eq!(wire.read(DONE), (vec![PartnerEvent::Ready], vec![]));
    }

    #[test]
    fn a_turn_streams() {
        let mut wire = asked_wire();
        let (first, second, whole) = (
            delta("Both sides "),
            delta("cancel."),
            whole("Both sides cancel."),
        );
        let lines = [
            INIT,
            MESSAGE_START,
            THINKING,
            THOUGHT,
            &first,
            &second,
            &whole,
            DONE,
        ];
        assert_eq!(
            read_all(&mut wire, lines),
            (
                vec![text(1, "Both sides "), text(1, "cancel."), done(1)],
                vec![]
            )
        );
    }

    #[test]
    fn a_question_waits_for_the_opening() {
        let mut wire = Wire::default();
        wire.open(opening());
        assert!(wire.ask(TurnId(1), message("Why?")).is_empty());
        let (events, lines) = wire.read(DONE);
        assert_eq!(events, [PartnerEvent::Ready]);
        assert_eq!(lines, [user_line(&message("Why?"))]);
        assert_eq!(wire.read(DONE), (vec![done(1)], vec![]));
    }

    #[test]
    fn stopping_and_asking() {
        let mut wire = asked_wire();
        wire.read(&delta("Both sides"));
        assert!(!wire.is_stopping());

        let lines = wire.stop();
        assert_eq!(
            lines,
            [r#"{"type":"control_request","request_id":"1","request":{"subtype":"interrupt"}}"#]
        );
        assert!(wire.is_stopping());
        assert!(wire.stop().is_empty());
        assert!(wire.ask(TurnId(2), message("And then?")).is_empty());

        assert_eq!(wire.read(&delta(" cancel")), (vec![], vec![]));
        assert_eq!(
            read_all(&mut wire, INTERRUPTED),
            (vec![], vec![user_line(&message("And then?"))])
        );
        assert!(!wire.is_stopping());

        let answer = delta("Then integrate.");
        assert_eq!(
            read_all(&mut wire, [answer.as_str(), DONE]),
            (vec![text(2, "Then integrate."), done(2)], vec![])
        );

        wire.ask(TurnId(3), message("Why?"));
        assert!(wire.stop()[0].contains(r#""request_id":"2""#));
    }

    #[test]
    fn only_the_last_waiting_question_is_sent() {
        let mut wire = asked_wire();
        assert!(wire.ask(TurnId(2), message("And then?")).is_empty());
        assert!(wire.ask(TurnId(3), message("And after?")).is_empty());
        assert_eq!(
            wire.read(DONE),
            (vec![done(1)], vec![user_line(&message("And after?"))])
        );
        assert_eq!(wire.read(DONE), (vec![done(3)], vec![]));
    }

    #[test]
    fn stopping_drops_a_question_that_waits() {
        let mut wire = Wire::default();
        wire.open(opening());
        wire.ask(TurnId(1), message("Why?"));
        assert!(wire.stop().is_empty());
        assert!(!wire.is_stopping());
        assert_eq!(wire.read(DONE), (vec![PartnerEvent::Ready], vec![]));
        assert!(wire.stop().is_empty());
    }

    #[test]
    fn text_that_was_not_streamed_is_not_lost() {
        let answer = whole("Both sides cancel.");
        let start = delta("Both sides");
        for (lines, events) in [
            (vec![answer.as_str()], vec![text(1, "Both sides cancel.")]),
            (
                vec![&start, &answer],
                vec![text(1, "Both sides"), text(1, " cancel.")],
            ),
            // One message may hold several blocks, each of which comes by itself.
            (
                vec![&start, &answer, &answer],
                vec![
                    text(1, "Both sides"),
                    text(1, " cancel."),
                    text(1, "Both sides cancel."),
                ],
            ),
        ] {
            assert_eq!(read_all(&mut asked_wire(), lines), (events, vec![]));
        }
    }

    #[test]
    fn an_answer_that_begins_again_is_not_lost() {
        let start = delta("Both sides");
        let other = whole("@at 12\nThe two terms cancel.");
        let (again, answer) = (delta("Both sides cancel."), whole("Both sides cancel."));
        let (padded, spaces) = (delta("\nBoth sides cancel.\n"), whole("Both sides cancel."));
        for (lines, events) in [
            // Without streaming, in other words. A mark is only read at the start of a line.
            (
                vec![start.as_str(), &other, DONE],
                vec![
                    text(1, "Both sides"),
                    text(1, "\n@at 12\nThe two terms cancel."),
                    done(1),
                ],
            ),
            // Streamed again from its beginning.
            (
                vec![MESSAGE_START, &start, MESSAGE_START, &again, &answer, DONE],
                vec![
                    text(1, "Both sides"),
                    text(1, "\n"),
                    text(1, "Both sides cancel."),
                    done(1),
                ],
            ),
            // The same answer is not given twice for the space around it.
            (
                vec![&padded, &spaces, DONE],
                vec![text(1, "\nBoth sides cancel.\n"), done(1)],
            ),
        ] {
            assert_eq!(read_all(&mut asked_wire(), lines), (events, vec![]));
        }
    }

    #[test]
    fn errors_are_named() {
        let limit = |until| Problem::Limit { until };
        for (error, status, words, problem) in [
            (
                "authentication_failed",
                None,
                "Not logged in · Please run /login",
                Problem::SignedOut,
            ),
            (
                "rate_limit",
                Some(429),
                "You've hit your limit",
                limit(Some(1_800_000_000)),
            ),
            (
                "rate_limit",
                Some(429),
                "Server is temporarily limiting requests (not your usage limit)",
                Problem::Busy,
            ),
            (
                "billing_error",
                Some(400),
                "Credit balance is too low",
                limit(None),
            ),
            ("overloaded", Some(529), "API Error: 529", Problem::Busy),
            ("server_error", Some(500), "API Error: 500", Problem::Busy),
            ("server_error", None, "API Error", Problem::Offline),
            (
                "unknown",
                None,
                "Unable to connect to API. Check your internet connection",
                Problem::Offline,
            ),
            (
                "invalid_request",
                Some(400),
                "Prompt is too long",
                Problem::TooLong,
            ),
            (
                "model_not_found",
                Some(404),
                "This model may not exist.",
                Problem::Unavailable("This model may not exist.".into()),
            ),
            (
                "account_on_hold",
                Some(403),
                "This account is on hold.",
                Problem::Other("This account is on hold.".into()),
            ),
        ] {
            let mut wire = asked_wire();
            wire.read(
                r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1800000000,"rateLimitType":"five_hour"},"session_id":"s"}"#,
            );
            let lines = failure(error, status, words);
            let failed = PartnerEvent::Failed {
                turn: Some(TurnId(1)),
                problem,
            };
            assert_eq!(
                read_all(&mut wire, lines.iter().map(String::as_str)),
                (vec![failed], vec![]),
                "{error}"
            );
            assert_eq!(wire.ask(TurnId(2), message("Again?")).len(), 1);
        }
    }

    #[test]
    fn a_failed_opening_is_told_once() {
        let mut wire = Wire::default();
        wire.open(opening());
        wire.ask(TurnId(1), message("Why?"));
        let lines = failure("authentication_failed", None, "Not logged in");
        let failed = PartnerEvent::Failed {
            turn: None,
            problem: Problem::SignedOut,
        };
        assert_eq!(
            read_all(&mut wire, lines.iter().map(String::as_str)),
            (vec![failed], vec![])
        );
        assert!(wire.ask(TurnId(2), message("Why?")).is_empty());
        assert_eq!(wire.ended(), None);
    }

    #[test]
    fn the_end_of_the_program_is_told_once() {
        let mut wire = asked_wire();
        let failed = PartnerEvent::Failed {
            turn: None,
            problem: Problem::Stopped,
        };
        assert_eq!(wire.ended(), Some(failed));
        assert_eq!(wire.ended(), None);
        assert!(wire.ask(TurnId(2), message("Why?")).is_empty());
        assert!(wire.stop().is_empty());
    }

    #[test]
    fn waiting_offline() {
        let retry = |status: Option<u16>| {
            json!({
                "type": "system",
                "subtype": "api_retry",
                "attempt": 1,
                "max_retries": 2,
                "retry_delay_ms": 600,
                "error_status": status,
                "error": "server_error",
                "session_id": "s",
            })
            .to_string()
        };
        let waiting = |turn, problem| (vec![PartnerEvent::Waiting { turn, problem }], vec![]);

        let mut wire = Wire::default();
        wire.open(opening());
        assert_eq!(wire.read(&retry(None)), waiting(None, Problem::Offline));

        let mut wire = asked_wire();
        let turn = Some(TurnId(1));
        assert_eq!(wire.read(&retry(None)), waiting(turn, Problem::Offline));
        assert_eq!(wire.read(&retry(Some(529))), waiting(turn, Problem::Busy));
        // It asks for a new token by itself.
        assert_eq!(wire.read(&retry(Some(401))), (vec![], vec![]));

        wire.stop();
        assert_eq!(wire.read(&retry(None)), (vec![], vec![]));
    }

    #[test]
    fn unknown_lines_are_ignored() {
        let mut wire = asked_wire();
        for line in [
            "",
            "Warning: something",
            "{",
            "[]",
            "{}",
            r#"{"type":"prompt_suggestion","suggestion":"Why?"}"#,
            r#"{"type":"system","subtype":"status","status":"requesting"}"#,
            r#"{"type":"stream_event","event":{"type":"ping"}}"#,
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"1"}}"#,
        ] {
            assert_eq!(wire.read(line), (vec![], vec![]), "{line}");
        }
        assert_eq!(wire.read(DONE), (vec![done(1)], vec![]));
        assert_eq!(wire.read(DONE), (vec![], vec![]));
    }

    #[test]
    fn user_lines_are_one_line() {
        let text = "See @lab.md\nand \"this\"\u{2028}too";
        let line = user_line(&Message {
            parts: vec![
                MessagePart::Text(text.into()),
                MessagePart::Picture(Arc::new(Picture {
                    png: vec![0, 1, 2, 255],
                    width: 1,
                    height: 1,
                })),
            ],
        });
        assert!(!line.contains(['\n', '\r', '\u{2028}']));
        assert_eq!(
            serde_json::from_str::<Value>(&line).expect("the line is JSON"),
            json!({
                "type": "user",
                "message": {
                    "role": "user",
                    "content": [
                        { "type": "text", "text": text },
                        {
                            "type": "image",
                            "source": {
                                "type": "base64",
                                "media_type": "image/png",
                                "data": "AAEC/w==",
                            },
                        },
                    ],
                },
                "parent_tool_use_id": null,
                "client_composed": true,
            })
        );
    }

    #[test]
    fn arguments_are_exact() {
        let expected = indoc! {"
            -p
            --input-format
            stream-json
            --output-format
            stream-json
            --include-partial-messages
            --verbose
            --no-session-persistence
            --system-prompt
            Answer briefly.
            --model
            opus
            --effort
            low
            --tools

            --strict-mcp-config
            --disable-slash-commands
            --setting-sources
        "};
        let arguments = arguments("opus", "Answer briefly.");
        assert_eq!(arguments.join("\n"), expected);
        assert_eq!(arguments.len(), 20);
    }

    #[test]
    fn variables() {
        for name in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "CLAUDECODE",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_EFFORT",
            "MAX_THINKING_TOKENS",
            "FORCE_PROMPT_CACHING_5M",
        ] {
            assert!(!keeps_variable(name), "{name}");
        }
        for name in [
            "CLAUDE_CONFIG_DIR",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "PATH",
            "HOME",
        ] {
            assert!(keeps_variable(name), "{name}");
        }
    }

    #[test]
    fn find_looks_beside_the_path() {
        let home = tempfile::tempdir().expect("a temporary folder");
        let program = home
            .path()
            .join(".local/bin")
            .join(format!("claude{}", std::env::consts::EXE_SUFFIX));
        std::fs::create_dir_all(program.parent().expect("it is in a folder"))
            .expect("the folder is made");
        std::fs::write(&program, "").expect("the file is written");
        assert_eq!(
            find_in(Some(OsStr::new("")), home.path()),
            Some(program.clone())
        );
        assert_eq!(find_in(None, home.path()), Some(program));
    }

    #[test]
    fn sign_in_runs_login() {
        let task = sign_in_task(Path::new("/opt/bin/claude"));
        assert_eq!(task.command.as_deref(), Some("/opt/bin/claude"));
        assert_eq!(task.args, ["auth", "login"]);
        assert_eq!(
            task.env.get("ANTHROPIC_API_KEY").map(String::as_str),
            Some("")
        );
    }

    #[test]
    fn the_folder_is_empty_and_has_no_name() {
        let parent = tempfile::tempdir().expect("a temporary folder");
        let home = Path::new("/home/somebody");
        let fixed = parent.path().join("suzuri-voice");
        let folder = |parent: Option<&Path>| {
            let folder = empty_folder(parent.map(Path::to_path_buf), home).expect("a folder");
            let mut entries = std::fs::read_dir(&folder.path).expect("the folder can be read");
            assert!(entries.next().is_none());
            assert!(!folder.path.to_string_lossy().contains("somebody"));
            folder
        };

        assert_eq!(folder(Some(parent.path())).path, fixed);
        // It stays, and serves again.
        assert_eq!(folder(Some(parent.path())).path, fixed);

        std::fs::write(fixed.join("left.txt"), "").expect("the file is written");
        let temporary = folder(Some(parent.path()));
        assert_ne!(temporary.path, fixed);
        let path = temporary.path.clone();
        drop(temporary);
        assert!(!path.exists());

        let named = parent.path().join("somebody");
        assert!(!folder(Some(&named)).path.starts_with(&named));
        assert!(!named.exists());
        folder(None);
    }

    #[cfg(unix)]
    mod running {
        use super::*;
        use gpui::TestAppContext;
        use pretty_assertions::assert_eq;

        use crate::program::tests::is_gone_within;

        /// Answers the opening. `$NOTES` is a file for what the test asks about.
        const START: &str = r#"
            say() { printf '%s\n' "$1"; }
            text() {
                say '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"'"$1"'"}}}'
            }
            result() { say '{"type":"result","subtype":"success","is_error":false,"result":""}'; }
            read -r opening
            result
        "#;

        struct Stage {
            partner: Box<dyn Partner>,
            events: PartnerEvents,
            notes: PathBuf,
            folder: PathBuf,
            _temporary: TempDir,
        }

        /// A session in which a script stands in for Claude Code.
        fn stage(script: &str, cx: &mut TestAppContext) -> Stage {
            cx.executor().allow_parking();
            let temporary = tempfile::tempdir().expect("a temporary folder");
            let (notes, file) = (
                temporary.path().join("notes"),
                temporary.path().join("claude"),
            );
            std::fs::write(&file, script).expect("the script is written");
            let folder = empty_folder(
                Some(temporary.path().to_path_buf()),
                Path::new("/home/somebody"),
            )
            .expect("a folder");
            let folder_path = folder.path.clone();

            let mut command = Command::new("/bin/sh");
            command
                .arg(&file)
                .env("NOTES", &notes)
                .env("ANTHROPIC_API_KEY", "made up")
                .env("ANTHROPIC_CUSTOM_HEADERS", "made up")
                .env("CLAUDECODE", "1")
                .env("CLAUDE_CONFIG_DIR", "/config");
            let (partner, events) =
                cx.update(|cx| open_with(Some(command), Ok(folder), "opus", opening(), cx));
            Stage {
                partner,
                events,
                notes,
                folder: folder_path,
                _temporary: temporary,
            }
        }

        impl Stage {
            async fn next(&mut self) -> Option<PartnerEvent> {
                self.events.next().await
            }

            fn noted(&self) -> String {
                std::fs::read_to_string(&self.notes).expect("the script has written")
            }

            fn noted_id(&self) -> u32 {
                self.noted()
                    .trim()
                    .parse()
                    .expect("the script wrote its id")
            }
        }

        fn stopped() -> PartnerEvent {
            PartnerEvent::Failed {
                turn: None,
                problem: Problem::Stopped,
            }
        }

        #[gpui::test]
        async fn it_opens_and_answers(cx: &mut TestAppContext) {
            let script = format!("{START} while read -r line; do text 'It cancels.'; result; done");
            let mut stage = stage(&script, cx);
            stage.partner.ask(TurnId(1), message("Why?"));
            assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
            assert_eq!(stage.next().await, Some(text(1, "It cancels.")));
            assert_eq!(stage.next().await, Some(done(1)));

            stage.partner.ask(TurnId(2), message("Again?"));
            assert_eq!(stage.next().await, Some(text(2, "It cancels.")));
            assert_eq!(stage.next().await, Some(done(2)));
        }

        #[gpui::test]
        async fn the_note_goes_through_stdin(cx: &mut TestAppContext) {
            let script = format!(
                r#"printf '%s\n' "$@" > "$NOTES" {START} printf 'READ %s\n' "$opening" >> "$NOTES"; read -r line; result"#
            );
            let mut stage = stage(&script, cx);
            assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
            stage.partner.ask(TurnId(1), message("Why?"));
            assert_eq!(stage.next().await, Some(done(1)));

            let noted = stage.noted();
            let (arguments, read) = noted.split_once("READ ").expect("both have been written");
            assert!(arguments.contains("Answer in one sentence."));
            assert!(!arguments.contains("# Beams"));
            assert!(read.contains("# Beams"));
        }

        #[gpui::test]
        async fn the_environment_is_clean(cx: &mut TestAppContext) {
            // The shell sets PWD by itself, so on Linux look at what it was given.
            let script = format!(
                r#"if [ -r /proc/$$/environ ]; then tr '\000' '\n' < /proc/$$/environ; else env; fi > "$NOTES" {START} read -r line"#
            );
            let mut stage = stage(&script, cx);
            assert_eq!(stage.next().await, Some(PartnerEvent::Ready));

            let noted = stage.noted();
            let folder = format!("PWD={}", stage.folder.display());
            let has = |line: &str| noted.lines().any(|noted| noted == line);
            assert!(!noted.contains("ANTHROPIC_"));
            assert!(!noted.contains("CLAUDECODE"));
            assert!(has("CLAUDE_CONFIG_DIR=/config"));
            assert!(has("CLAUDE_CODE_MAX_RETRIES=2"));
            assert!(has(&folder));
        }

        #[gpui::test]
        async fn a_program_that_ends_is_reported_once(cx: &mut TestAppContext) {
            let script = format!("{START} read -r line; text 'It'; exit 1");
            let mut stage = stage(&script, cx);
            stage.partner.ask(TurnId(1), message("Why?"));
            assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
            assert_eq!(stage.next().await, Some(text(1, "It")));
            assert_eq!(stage.next().await, Some(stopped()));

            stage.partner.stop();
            stage.partner.ask(TurnId(2), message("Why?"));
            drop(stage.partner);
            assert_eq!(stage.events.next().await, None);
        }

        #[gpui::test]
        async fn a_broken_byte_ends_nothing(cx: &mut TestAppContext) {
            // Both pipes get one, and stderr then more than a pipe holds.
            let script = format!(
                r#"
                printf 'oh \377\n' >&2
                count=0
                while [ $count -lt 3000 ]; do
                    echo 'a line that is as long as a line of a warning often is' >&2
                    count=$((count + 1))
                done
                {START}
                read -r line
                printf 'oh \377\n'
                text "$(printf 'It \377')"
                text ' cancels.'
                result
                read -r line"#
            );
            let mut stage = stage(&script, cx);
            assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
            stage.partner.ask(TurnId(1), message("Why?"));
            assert_eq!(stage.next().await, Some(text(1, "It \u{fffd}")));
            assert_eq!(stage.next().await, Some(text(1, " cancels.")));
            assert_eq!(stage.next().await, Some(done(1)));
        }

        #[gpui::test]
        async fn a_stopped_session_goes_on(cx: &mut TestAppContext) {
            let script = format!(
                r#"{START}
                while read -r line; do
                    case "$line" in
                        *interrupt*) result ;;
                        *Again*) text 'Yes.'; result ;;
                        *) text 'It' ;;
                    esac
                done"#
            );
            let mut stage = stage(&script, cx);
            stage.partner.ask(TurnId(1), message("Why?"));
            assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
            assert_eq!(stage.next().await, Some(text(1, "It")));

            stage.partner.stop();
            stage.partner.ask(TurnId(2), message("Again?"));
            assert_eq!(stage.next().await, Some(text(2, "Yes.")));
            assert_eq!(stage.next().await, Some(done(2)));

            cx.executor().advance_clock(STOP_WAIT * 2);
            cx.run_until_parked();
            assert!(stage.events.try_recv().is_err());
        }

        #[gpui::test]
        async fn an_unanswered_stop_ends_the_session(cx: &mut TestAppContext) {
            let script = format!(
                r#"echo $$ > "$NOTES" {START} read -r line; text 'It'; while read -r line; do :; done"#
            );
            let mut stage = stage(&script, cx);
            stage.partner.ask(TurnId(1), message("Why?"));
            assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
            assert_eq!(stage.next().await, Some(text(1, "It")));

            stage.partner.stop();
            cx.executor().advance_clock(STOP_WAIT / 2);
            cx.run_until_parked();
            assert!(stage.events.try_recv().is_err());

            cx.executor().advance_clock(STOP_WAIT);
            assert_eq!(stage.next().await, Some(stopped()));
            assert!(is_gone_within(stage.noted_id(), STOP_WAIT));
        }

        #[gpui::test]
        async fn dropping_it_ends_the_program(cx: &mut TestAppContext) {
            let script = format!(r#"echo $$ > "$NOTES" {START} sleep 60"#);
            let mut stage = stage(&script, cx);
            assert_eq!(stage.next().await, Some(PartnerEvent::Ready));
            let id = stage.noted_id();
            assert!(!is_gone_within(id, Duration::ZERO));

            drop(stage.partner);
            assert!(is_gone_within(id, STOP_WAIT));
        }

        #[gpui::test]
        async fn no_program_is_not_installed(cx: &mut TestAppContext) {
            let folder = || empty_folder(None, Path::new("/home/somebody"));
            let not_installed = PartnerEvent::Failed {
                turn: None,
                problem: Problem::NotInstalled,
            };
            for command in [None, Some(Command::new("/no/such/claude"))] {
                let (mut partner, mut events) =
                    cx.update(|cx| open_with(command, folder(), "opus", opening(), cx));
                assert_eq!(events.next().await.as_ref(), Some(&not_installed));
                partner.ask(TurnId(1), message("Why?"));
                partner.stop();
            }
        }
    }
}
