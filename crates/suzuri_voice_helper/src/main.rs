//! The program that listens and speaks, started by the app. Messages go over
//! standard input and output, everything else to standard error. What was said
//! is never written anywhere but into a message.

#[cfg(suzuri_speech)]
mod engines;
#[cfg(target_os = "macos")]
mod parent;

use std::io::Write;

use anyhow::{Context as _, Result, anyhow};
use suzuri_voice_helper::{protocol::PROTOCOL, server};

#[cfg(suzuri_speech)]
use engines::{NAME, speech_engines as load_engines};
#[cfg(not(suzuri_speech))]
use suzuri_voice_helper::stand_in::{NAME, stand_in_engines as load_engines};

fn main() {
    let result = match std::env::args().nth(1).as_deref() {
        None => serve(),
        Some("--check") => check(),
        Some(argument) => Err(anyhow!("unknown argument {argument}")),
    };
    let status = match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error:#}");
            1
        }
    };
    // SAFETY: `_exit` only ends the process. An ordinary return would run the
    // clean-up of the speech libraries while other threads still compute.
    unsafe { libc::_exit(status) }
}

fn serve() -> Result<()> {
    log::set_logger(&StandardError).context("setting up the log")?;
    log::set_max_level(log::LevelFilter::Info);
    // Without one of its threads the program would look alive and never answer.
    // The words of the panic stay out, because they can quote a text.
    std::panic::set_hook(Box::new(|panic| {
        match panic.location() {
            Some(location) => eprintln!("panicked at {location}"),
            None => eprintln!("panicked"),
        }
        std::process::abort();
    }));
    #[cfg(target_os = "macos")]
    if let Err(error) = parent::end_with_it() {
        log::warn!("only the end of the input will end the program: {error:#}");
    }
    let messages = take_standard_output()?;
    server::run(std::io::stdin().lock(), messages, load_engines)
}

/// Speech libraries print to standard output, which would break the messages.
/// From here on that goes to standard error.
#[cfg(unix)]
fn take_standard_output() -> Result<std::fs::File> {
    use std::os::fd::AsFd as _;

    let messages = std::io::stdout().as_fd().try_clone_to_owned()?;
    // SAFETY: both are the standard descriptors, open since the program began.
    if unsafe { libc::dup2(libc::STDERR_FILENO, libc::STDOUT_FILENO) } == -1 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(messages.into())
}

#[cfg(not(unix))]
fn take_standard_output() -> Result<std::io::Stdout> {
    Ok(std::io::stdout())
}

fn check() -> Result<()> {
    let mut output = take_standard_output()?;
    #[cfg(suzuri_speech)]
    engines::check()?;
    let description = serde_json::json!({
        "engines": NAME,
        "protocol": PROTOCOL,
    });
    writeln!(output, "{description}")?;
    output.flush()?;
    Ok(())
}

struct StandardError;

impl log::Log for StandardError {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        // The library tells at length how it loads its models.
        let is_chatter =
            metadata.target() == "transcribe_cpp" && metadata.level() > log::Level::Warn;
        metadata.level() <= log::max_level() && !is_chatter
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("{}: {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}
