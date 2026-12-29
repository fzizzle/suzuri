//! Claude Code as the partner. `Wire` knows the lines the program reads and
//! writes, and nothing else does. `ClaudeCode` runs the program around it.

mod once;
#[cfg(test)]
mod tests;
mod wire;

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
use futures::{
    AsyncBufRead, AsyncBufReadExt as _, AsyncWriteExt as _, StreamExt as _,
    channel::{mpsc, oneshot},
    io::BufReader,
};
use gpui::{App, AppContext as _, BackgroundExecutor, ForegroundExecutor, Task};
use task::{HideStrategy, SpawnInTerminal, TaskId};
use tempfile::TempDir;
use util::ResultExt as _;

use crate::{
    partner::{
        self, Message, MessagePart, Opening, Partner, PartnerEvent, PartnerEvents, Problem, TurnId,
    },
    program::{Pipes, Program},
};

pub use once::{Answered, OneQuestion, ask_once};
use wire::Wire;

/// Older ones do not know `client_composed`, and would read a file that a note
/// only names.
const OLDEST_VERSION: [u32; 3] = [2, 1, 248];

pub const INSTALL_PAGE: &str = "https://code.claude.com/docs/en/setup";

/// How long a stopped turn may take to end. After that the session is given up.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// How long Claude Code waits for an answer to begin, besides the time it takes
/// to send everything. By itself it waits for minutes in a network that swallows
/// what is sent, and an opening cannot be stopped. What comes later is thrown
/// away and asked for again, so this may not be shorter than the 30 seconds the
/// talk waits for an answer. Claude Code takes one second off.
const ANSWER_WAIT: Duration = Duration::from_secs(31);
/// In bytes per second. The whole talk is sent with every question, pictures too.
const SLOW_CONNECTION: usize = 32 * 1024;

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

/// An npm package is a script for the `node` that stands beside it, and an app
/// started from the Finder may not have that folder on its `PATH`.
fn command_for(program: &Path, path: Option<OsString>) -> Command {
    let mut command = util::command::new_std_command(program);
    let mut folders: Vec<PathBuf> = path.iter().flat_map(std::env::split_paths).collect();
    if let Some(folder) = program.parent()
        && !folders.iter().any(|known| known == folder)
    {
        folders.push(folder.to_path_buf());
        if let Some(path) = std::env::join_paths(folders).log_err() {
            command.env("PATH", path);
        }
    }
    command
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
        // The page in the browser may have been closed by mistake.
        allow_concurrent_runs: true,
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

/// Starts a talk and sends the opening. Whatever goes wrong comes as an event.
pub fn open(model: &str, opening: Opening, cx: &App) -> (Box<dyn Partner>, PartnerEvents) {
    open_with(installed(), folder(), model, opening, cx)
}

/// The same with another program, or with the real one in another surrounding.
#[cfg(any(test, feature = "test-support"))]
pub fn open_program(
    command: Command,
    model: &str,
    opening: Opening,
    cx: &App,
) -> (Box<dyn Partner>, PartnerEvents) {
    open_with(Some(command), folder(), model, opening, cx)
}

fn installed() -> Option<Command> {
    find().map(|program| command_for(&program, std::env::var_os("PATH")))
}

fn folder() -> Result<Folder> {
    empty_folder(folder_for_running(), util::paths::home_dir())
}

fn open_with(
    command: Option<Command>,
    folder: Result<Folder>,
    model: &str,
    opening: Opening,
    cx: &App,
) -> (Box<dyn Partner>, PartnerEvents) {
    let setup = Setup {
        model,
        instructions: &opening.instructions,
        // Few, so that being offline is known soon.
        retries: 2,
        answer_wait: answer_wait(&opening.message),
    };
    let mut wire = Wire::default();
    let first_lines = wire.open(&opening.message);
    match start(command, folder, setup, wire, first_lines, cx) {
        Ok((claude_code, events)) => (Box::new(claude_code), events),
        Err(problem) => partner::failed(problem),
    }
}

/// What differs between a talk and one question.
struct Setup<'a> {
    model: &'a str,
    instructions: &'a str,
    retries: u32,
    answer_wait: Duration,
}

/// `first_lines` are what `wire` has already given to be written.
fn start(
    command: Option<Command>,
    folder: Result<Folder>,
    setup: Setup,
    wire: Wire,
    first_lines: Vec<String>,
    cx: &App,
) -> Result<(ClaudeCode, PartnerEvents), Problem> {
    let command = command.ok_or(Problem::NotInstalled)?;
    folder
        .and_then(|folder| ClaudeCode::start(command, folder, setup, wire, first_lines, cx))
        .map_err(|error| {
            // The whole error would hold the instructions, which are long.
            let cause = error.root_cause();
            log::error!("Claude Code did not start: {cause}");
            let is_missing = cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == ErrorKind::NotFound);
            if is_missing {
                Problem::NotInstalled
            } else {
                Problem::Other(cause.to_string())
            }
        })
}

impl ClaudeCode {
    fn start(
        mut command: Command,
        folder: Folder,
        setup: Setup,
        wire: Wire,
        first_lines: Vec<String>,
        cx: &App,
    ) -> Result<(Self, PartnerEvents)> {
        let mut asks_version = util::command::new_std_command(command.get_program());
        asks_version.args(command.get_args()).arg("--version");
        for (name, value) in command.get_envs() {
            if let Some(value) = value {
                asks_version.env(name, value);
            }
        }
        prepare(&mut asks_version, &folder);
        let version = version_of(asks_version, cx)?;

        prepare(&mut command, &folder);
        command
            .args(arguments(setup.model, setup.instructions))
            .env("CLAUDE_CODE_MAX_RETRIES", setup.retries.to_string())
            // The numbered note would go with it. A full session is told instead,
            // and the talk begins a new one.
            .env("DISABLE_AUTO_COMPACT", "1")
            .env("API_TIMEOUT_MS", setup.answer_wait.as_millis().to_string());

        let (program, pipes) = Program::start(command, cx)?;
        let Pipes {
            mut stdin,
            stdout,
            stderr,
        } = pipes;
        let (lines, mut lines_to_write) = mpsc::unbounded::<String>();
        let (events, received_events) = mpsc::unbounded();
        let session = Session {
            wire,
            program,
            _folder: folder,
            lines,
            events,
            giving_up: None,
        };
        session.write(first_lines);
        let session = Rc::new(RefCell::new(session));

        let (is_new_enough, may_write) = oneshot::channel();
        let check = cx.spawn({
            let session = Rc::downgrade(&session);
            async move |_| {
                let version = version.await;
                if version.is_some_and(|version| version >= OLDEST_VERSION) {
                    // The program may have ended meanwhile.
                    is_new_enough.send(()).ok();
                } else if let Some(session) = session.upgrade() {
                    log::error!("Claude Code is too old, or did not tell its version: {version:?}");
                    session.borrow_mut().end(if version.is_some() {
                        Problem::TooOld
                    } else {
                        Problem::Unusable
                    });
                }
            }
        });
        let write = cx.background_spawn(async move {
            // Nothing of the note goes to a program that is too old.
            if may_write.await.is_err() {
                return;
            }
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
            let mut last = None;
            while let Some(line) = next_line(&mut stderr).await {
                match line {
                    Ok(line) => {
                        if last.is_none() {
                            log::debug!("Claude Code: {line}");
                        }
                        last = Some(line);
                    }
                    Err(error) => {
                        log::debug!("Claude Code's errors cannot be read: {error}");
                        break;
                    }
                }
            }
            last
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
                let Some(session) = session.upgrade() else {
                    return;
                };
                if session.borrow().wire.has_spoken {
                    session.borrow_mut().end(Problem::Stopped);
                    return;
                }
                // It ends with the program, and says why that could not run.
                session.borrow().program.kill();
                let reason = drain.await.unwrap_or_default();
                log::error!("Claude Code ended before it said anything: {reason}");
                session.borrow_mut().end(Problem::Unusable);
            }
        });

        let claude_code = Self {
            session,
            foreground: cx.foreground_executor().clone(),
            background: cx.background_executor().clone(),
            _pipes: [check, write, read],
        };
        Ok((claude_code, received_events))
    }
}

/// Has the program run in the folder, and see only what it may see of our
/// environment.
fn prepare(command: &mut Command, folder: &Folder) {
    // Start from an empty environment. A shell or an editor may have exported
    // the whole note, a project path or the directory it was launched from.
    let mut allowed = std::env::vars_os()
        .filter(|(name, _)| keeps_variable(&name.to_string_lossy()))
        .collect::<std::collections::BTreeMap<_, _>>();
    for (name, value) in command.get_envs() {
        let keep = keeps_variable(&name.to_string_lossy());
        #[cfg(test)]
        let keep = keep || name == "NOTES" || name == "SAID";
        if keep && let Some(value) = value {
            allowed.insert(name.to_owned(), value.to_owned());
        } else {
            allowed.remove(name);
        }
    }
    command.env_clear().envs(allowed);
    command
        .current_dir(&folder.path)
        // `current_dir` does not set it, and it would tell our own folder.
        .env("PWD", &folder.path);
}

/// What the program says its version is, if it says one.
fn version_of(command: Command, cx: &App) -> Result<Task<Option<[u32; 3]>>> {
    let (program, pipes) = Program::start(command, cx)?;
    Ok(cx.spawn(async move |_| {
        // A warning would find nobody to read it, and end the program.
        let _stderr = pipes.stderr;
        let mut stdout = BufReader::new(pipes.stdout);
        let mut version = None;
        while version.is_none()
            && let Some(line) = next_line(&mut stdout).await
        {
            version = version_in(&line.log_err()?);
        }
        drop(program);
        version
    }))
}

/// The first word like `2.1.248`.
fn version_in(line: &str) -> Option<[u32; 3]> {
    line.split_whitespace().find_map(|word| {
        let mut numbers = word.splitn(3, '.').map(|number| {
            let end = number.find(|character: char| !character.is_ascii_digit());
            number.get(..end.unwrap_or(number.len()))?.parse().ok()
        });
        Some([numbers.next()??, numbers.next()??, numbers.next()??])
    })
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
                session.borrow_mut().end(Problem::Stopped);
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

    fn end(&mut self, problem: Problem) {
        self.program.kill();
        if let Some(event) = self.wire.ended(problem) {
            self.events.unbounded_send(event).log_err();
        }
    }
}

/// The folder Claude Code runs in. It tells the model where that is.
struct Folder {
    path: PathBuf,
    _temporary: Option<TempDir>,
}

pub fn folder_for_running() -> Option<PathBuf> {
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
            Ok(true)
                if !path.is_symlink()
                    && path.canonicalize().is_ok_and(|real| !holds_name(&real)) =>
            {
                return Ok(Folder {
                    path,
                    _temporary: None,
                });
            }
            Ok(_) => log::warn!("the folder for Claude Code cannot be used"),
            Err(error) => log::warn!("no folder for Claude Code: {error}"),
        }
    }
    let parent = if cfg!(unix) && !cfg!(test) {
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

fn answer_wait(message: &Message) -> Duration {
    let size = message.parts.iter().map(|part| match part {
        MessagePart::Text(text) => text.len(),
        // As base64.
        MessagePart::Picture(picture) => picture.png.len() / 3 * 4,
    });
    ANSWER_WAIT + Duration::from_secs((size.sum::<usize>() / SLOW_CONNECTION) as u64)
}

/// Keep the program, sign-in, system libraries and network settings it needs.
fn keeps_variable(name: &str) -> bool {
    // Windows has "Path" and "SystemRoot".
    let name = if cfg!(windows) {
        name.to_ascii_uppercase()
    } else {
        name.to_string()
    };
    matches!(
        name.as_str(),
        "PATH"
            | "HOME"
            | "USER"
            | "TMPDIR"
            | "TMP"
            | "TEMP"
            | "USERPROFILE"
            | "SYSTEMROOT"
            | "WINDIR"
            | "APPDATA"
            | "LOCALAPPDATA"
            | "PATHEXT"
            | "COMSPEC"
            | "CLAUDE_CONFIG_DIR"
            | "CLAUDE_CODE_OAUTH_TOKEN"
            | "LANG"
            | "LC_ALL"
            | "LC_CTYPE"
            | "LC_MESSAGES"
            | "SSL_CERT_FILE"
            | "SSL_CERT_DIR"
            | "NODE_EXTRA_CA_CERTS"
            | "HTTPS_PROXY"
            | "HTTP_PROXY"
            | "NO_PROXY"
            | "http_proxy"
            | "https_proxy"
            | "no_proxy"
            | "ALL_PROXY"
            | "all_proxy"
            | "DBUS_SESSION_BUS_ADDRESS"
            | "XDG_RUNTIME_DIR"
            | "XDG_CONFIG_HOME"
            | "XDG_DATA_HOME"
            | "XDG_STATE_HOME"
            | "XDG_CACHE_HOME"
            | "NIX_SSL_CERT_FILE"
            | "NIX_LD"
            | "NIX_LD_LIBRARY_PATH"
            | "VOLTA_HOME"
            | "ASDF_DATA_DIR"
            | "MISE_DATA_DIR"
    )
}

#[cfg(test)]
#[test]
fn environment_is_private() {
    let folder = tempfile::tempdir().expect("folder");
    let folder = Folder {
        path: folder.path().to_owned(),
        _temporary: Some(folder),
    };
    let mut command = Command::new("stand-in");
    for name in [
        "OLDPWD",
        "INIT_CWD",
        "NOTE",
        "LOGNAME",
        "PROJECT_DIR",
        "EDITOR",
    ] {
        command.env(name, "private-folder");
    }
    prepare(&mut command, &folder);
    let leaks = command
        .get_envs()
        .filter_map(|(name, value)| {
            (value == Some(std::ffi::OsStr::new("private-folder"))).then_some(name)
        })
        .collect::<Vec<_>>();
    assert!(leaks.is_empty(), "{leaks:?}");
}

/// Without these the program looks signed out or offline, or does not start.
#[cfg(test)]
#[test]
fn environment_has_what_sign_in_and_network_need() {
    let missing = [
        // The keychain of a Mac has the sign-in under this name.
        "USER",
        "ALL_PROXY",
        "all_proxy",
        "TMPDIR",
        // Where they were moved, the program and its files are there.
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "NIX_SSL_CERT_FILE",
        "NIX_LD",
        "NIX_LD_LIBRARY_PATH",
        "VOLTA_HOME",
        "ASDF_DATA_DIR",
        "MISE_DATA_DIR",
    ]
    .into_iter()
    .filter(|name| !keeps_variable(name))
    .collect::<Vec<_>>();
    assert!(missing.is_empty(), "{missing:?}");
    // Windows writes it so, and does not mind.
    assert_eq!(keeps_variable("Path"), cfg!(windows));
}
