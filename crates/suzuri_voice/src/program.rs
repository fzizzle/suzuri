//! A program that ends for certain: when it is dropped, when the app quits, and
//! when the app crashes.

use std::{
    process::{Command, Stdio},
    sync::Arc,
};

use anyhow::{Result, bail};
use gpui::{App, Subscription};
use parking_lot::Mutex;
use smol::process::{ChildStderr, ChildStdin, ChildStdout};
use util::{ResultExt as _, process::Child};

/// The ends of the program's pipes. Drain `stderr` always, or the program
/// blocks when that pipe is full. Dropping `stdin` tells it to end by itself.
pub struct Pipes {
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    pub stderr: ChildStderr,
}

/// A running program with all it has started. Dropping it kills the whole group.
pub struct Program {
    id: u32,
    process: Process,
    _quit: Subscription,
}

impl Program {
    /// Call this on the foreground thread only. On Linux the program dies with
    /// the thread that started it, and a background thread may end at any time.
    pub fn start(command: Command, cx: &App) -> Result<(Self, Pipes)> {
        let (process, id, pipes) = spawn(command)?;
        // What an entity holds is not surely dropped when the app quits.
        let quit = cx.on_app_quit({
            let process = process.clone();
            move |_| {
                process.kill();
                std::future::ready(())
            }
        });
        let program = Self {
            id,
            process,
            _quit: quit,
        };
        Ok((program, pipes))
    }

    pub fn kill(&self) {
        self.process.kill();
    }

    pub fn id(&self) -> u32 {
        self.id
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Empty once it was killed, so that its id is never used again.
#[derive(Clone)]
struct Process(Arc<Mutex<Option<Child>>>);

impl Process {
    fn kill(&self) {
        if let Some(mut child) = self.0.lock().take() {
            child.kill().log_err();
        }
    }
}

fn spawn(mut command: Command) -> Result<(Process, u32, Pipes)> {
    die_with_this_thread(&mut command);
    let mut child = Child::spawn(command, Stdio::piped(), Stdio::piped(), Stdio::piped())?;
    let id = child.id();
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let process = Process(Arc::new(Mutex::new(Some(child))));
    let (Some(stdin), Some(stdout), Some(stderr)) = (stdin, stdout, stderr) else {
        process.kill();
        bail!("a program was started without its pipes");
    };
    let pipes = Pipes {
        stdin,
        stdout,
        stderr,
    };
    Ok((process, id, pipes))
}

/// For the case that the app is killed and no code of ours runs any more.
/// Elsewhere the program has to end when its stdin ends. On the Mac the speech
/// program also watches the app itself.
#[cfg(target_os = "linux")]
fn die_with_this_thread(command: &mut Command) {
    use std::os::unix::process::CommandExt as _;

    // SAFETY: prctl may be called between fork and exec, and nothing is allocated.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn die_with_this_thread(_command: &mut Command) {}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use futures::{AsyncBufReadExt as _, AsyncReadExt as _, io::BufReader};
    use gpui::TestAppContext;

    const WAIT: Duration = Duration::from_secs(2);

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    /// A process that has ended but was not waited for still has an id. It does
    /// not count.
    #[cfg(not(target_os = "macos"))]
    fn is_alive(id: u32) -> bool {
        // SAFETY: signal 0 only asks whether the process exists.
        if unsafe { libc::kill(id as i32, 0) } != 0 {
            return false;
        }
        if cfg!(target_os = "linux") {
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{id}/stat")) else {
                return false;
            };
            let state = stat
                .rsplit(')')
                .next()
                .and_then(|rest| rest.trim().chars().next());
            return !matches!(state, Some('Z' | 'X') | None);
        }
        true
    }

    #[cfg(target_os = "macos")]
    fn is_alive(id: u32) -> bool {
        let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
        // SAFETY: the buffer is as large as it is said to be, and is not read. The
        // system fills it only for a process that has not ended.
        let size = unsafe {
            libc::proc_pidinfo(
                id as i32,
                libc::PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size_of::<libc::proc_bsdinfo>() as i32,
            )
        };
        size > 0
    }

    pub(crate) fn is_gone_within(id: u32, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        while is_alive(id) {
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    async fn first_number(stdout: ChildStdout) -> u32 {
        let mut line = String::new();
        BufReader::new(stdout)
            .read_line(&mut line)
            .await
            .expect("the program writes a line");
        line.trim().parse().expect("the line is a number")
    }

    #[gpui::test]
    async fn dropping_stops_the_whole_group(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (program, pipes) = cx
            .update(|cx| Program::start(shell("sleep 60 & echo $!; wait"), cx))
            .expect("the shell starts");
        let id = program.id();
        let grandchild = first_number(pipes.stdout).await;
        assert!(is_alive(id));
        assert!(is_alive(grandchild));

        drop(program);
        assert!(is_gone_within(grandchild, WAIT));
        assert!(is_gone_within(id, WAIT));
    }

    #[gpui::test]
    async fn kill_twice_is_harmless(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (program, _pipes) = cx
            .update(|cx| Program::start(shell("sleep 60"), cx))
            .expect("the shell starts");
        program.kill();
        assert!(is_gone_within(program.id(), WAIT));
        program.kill();
        drop(program);
    }

    #[gpui::test]
    async fn closing_stdin_ends_a_reader(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (program, pipes) = cx
            .update(|cx| Program::start(Command::new("cat"), cx))
            .expect("cat starts");
        let Pipes {
            stdin, mut stdout, ..
        } = pipes;
        assert!(is_alive(program.id()));

        drop(stdin);
        let mut rest = Vec::new();
        stdout
            .read_to_end(&mut rest)
            .await
            .expect("the pipe is closed cleanly");
        assert!(rest.is_empty());
        assert!(is_gone_within(program.id(), WAIT));
    }

    #[gpui::test]
    async fn quitting_the_app_stops_it(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (program, _pipes) = cx
            .update(|cx| Program::start(shell("sleep 60"), cx))
            .expect("the shell starts");
        assert!(is_alive(program.id()));

        cx.quit();
        assert!(is_gone_within(program.id(), WAIT));
    }

    /// Stands for the app being killed, when no code of ours runs any more.
    #[cfg(target_os = "linux")]
    #[test]
    fn it_dies_with_the_thread_that_started_it() {
        let (process, id, _pipes) = std::thread::spawn(|| spawn(shell("sleep 60")))
            .join()
            .expect("the thread does not panic")
            .expect("the shell starts");
        let gone = is_gone_within(id, WAIT);
        process.kill();
        assert!(gone);
    }

    #[gpui::test]
    fn a_missing_program_is_an_error(cx: &mut TestAppContext) {
        let started = cx.update(|cx| Program::start(Command::new("/no/such/program"), cx));
        assert!(started.is_err());
    }
}
