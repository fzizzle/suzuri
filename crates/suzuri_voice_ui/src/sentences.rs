//! Every sentence of the voice that is not Claude's, and what has to be there
//! before a talk can start.

use std::{fmt::Display, time::Duration};

use chrono::{DateTime, Local, TimeZone};
use gpui::SharedString;
use suzuri_voice::{
    context::Summary,
    helper::files::{DownloadProblem, FilesState},
    language::Language,
    partner::ModelChoice,
    talk::{self, EndReason, Ending},
};

use crate::{
    covers::NoHelp,
    timings::{ENDING_STAYS, NOTICE_STAYS, START_STAYS},
};

pub(crate) const DELETE_ALL_QUESTION: &str = "Delete every stored talk?";
pub(crate) const DELETE_ALL_DETAIL: &str = "This cannot be undone.";
pub(crate) const DELETE_ALL_ANSWERS: [&str; 2] = ["Delete", "Cancel"];

pub(crate) const WRITE_YOUR_QUESTION: &str = "Write your question";
/// Stands after what has come of an answer.
pub(crate) const BROKE_OFF: &str = "The answer broke off. Ask again.";

/// A longer list of notes ends in how many more there are.
const NAMED_NOTES: usize = 3;
const MEGABYTE: u64 = 1_000_000;

/// One sentence at the foot of the page, with what can be done about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StripNotice {
    pub sentence: SharedString,
    pub detail: Option<SharedString>,
    pub actions: Vec<NoticeAction>,
    /// How much of a download is done, from 0 to 1.
    pub progress: Option<f32>,
    /// Without it, it stands until something else takes its place.
    pub leaves_after: Option<Duration>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeAction {
    Copy,
    InstallClaudeCode,
    SignIn,
    Agree,
    Download,
    StopDownload,
    WriteInstead,
    NotNow,
}

impl NoticeAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy",
            Self::InstallClaudeCode => "How to install it",
            Self::SignIn => "Sign in",
            Self::Agree => "Go on",
            Self::Download => "Download",
            Self::StopDownload => "Stop",
            Self::WriteInstead => "Write instead",
            Self::NotNow => "Not now",
        }
    }
}

/// What the student has to be told.
#[derive(Clone, Debug, PartialEq)]
pub enum Condition {
    Talk(talk::Notice),
    Started(Summary),
    Ended(Ending),
    WhatIsSent {
        /// The name of the model.
        to: String,
    },
    SpeechFilesMissing {
        /// Still to be fetched.
        bytes: u64,
        /// The name of the model.
        to: String,
    },
    /// In bytes.
    Downloading {
        done: u64,
        total: u64,
    },
    DownloadFailed(DownloadProblem),
    /// The student was somewhere else when the download ended.
    SpeechFilesHere,
    NoSpeechProgram,
    CallRunning,
    NoHelp(NoHelp),
}

const NOT_SENT: &str = "Not sent: ";

impl StripNotice {
    pub(crate) fn unsent(&self) -> Option<&str> {
        self.detail.as_deref()?.strip_prefix(NOT_SENT)
    }

    fn new(sentence: impl Into<SharedString>) -> Self {
        Self {
            sentence: sentence.into(),
            ..Self::default()
        }
    }

    fn not_sent(self, said: &str) -> Self {
        self.detail(format!("{NOT_SENT}{said}"))
            .offer([NoticeAction::Copy])
    }

    fn detail(mut self, detail: String) -> Self {
        self.detail = Some(detail.into());
        self
    }

    fn offer<const COUNT: usize>(mut self, actions: [NoticeAction; COUNT]) -> Self {
        self.actions = actions.into();
        self
    }

    fn leave_after(mut self, time: Duration) -> Self {
        self.leaves_after = Some(time);
        self
    }

    /// For somebody who has Shift twice switched off.
    pub(crate) fn without_shift_twice(mut self) -> Self {
        if self.unsent().is_some() {
            return self;
        }
        const ENTRY: &str = "hoose Talk About This Note in the Document menu";
        for text in std::iter::once(&mut self.sentence).chain(&mut self.detail) {
            let with_entry = text.replace("Press Shift twice", &format!("C{ENTRY}"));
            *text = with_entry
                .replace("press Shift twice", &format!("c{ENTRY}"))
                .into();
        }
        self
    }
}

/// `model` is the one that answers in this talk.
pub fn notice(condition: &Condition, model: &ModelChoice) -> StripNotice {
    match condition {
        Condition::Talk(notice) => talk_notice(notice, model),
        Condition::Started(summary) => StripNotice::new(started(summary)).leave_after(START_STAYS),
        Condition::Ended(ending) => {
            let sentence = match ending.reason {
                // It would take the place of the reason otherwise.
                EndReason::ClaudeStopped => stopped(model),
                EndReason::ClaudeUnusable => return unusable(),
                EndReason::Asked | EndReason::Silence | EndReason::Away => ended(ending),
            };
            match &ending.not_sent {
                // It stays until it is put away, to be read and said again.
                Some(said) => StripNotice::new(sentence).not_sent(said),
                None => StripNotice::new(sentence).leave_after(ENDING_STAYS),
            }
        }
        Condition::WhatIsSent { to } => {
            StripNotice::new(what_is_sent(to)).offer([NoticeAction::Agree, NoticeAction::NotNow])
        }
        Condition::SpeechFilesMissing { bytes, to } => StripNotice::new(format!(
            "Talking needs speech files on this computer: {} MB, once.",
            megabytes(*bytes).max(1)
        ))
        .detail(format!("Your voice stays here. {}", what_is_sent(to)))
        .offer([NoticeAction::Download, NoticeAction::NotNow]),
        Condition::Downloading { done, total } => {
            let of = megabytes(*total);
            let (done, progress) = if done < total {
                let share = *done as f32 / *total as f32;
                ((done / MEGABYTE).min(of), share)
            } else {
                (of, if *total == 0 { 0. } else { 1. })
            };
            StripNotice {
                progress: Some(progress),
                ..StripNotice::new(
                    "Fetching the speech files. Go on working, the line appears when it is ready.",
                )
                .detail(format!("{done} of {of} MB"))
                .offer([NoticeAction::StopDownload])
            }
        }
        Condition::DownloadFailed(problem) => StripNotice::new(match problem {
            DownloadProblem::NoSpace { bytes } => format!(
                "There is not enough room on the disk: {} MB are needed.",
                megabytes(*bytes).max(1)
            ),
            DownloadProblem::Offline => {
                "No internet. The speech files could not be fetched.".to_string()
            }
            _ => "The speech files could not be fetched.".to_string(),
        })
        .offer([NoticeAction::Download]),
        Condition::SpeechFilesHere => {
            StripNotice::new("The speech files are here. Press Shift twice to talk.")
        }
        Condition::NoSpeechProgram => {
            StripNotice::new("This version cannot listen or speak. You can write your question.")
                .offer([NoticeAction::WriteInstead])
        }
        Condition::CallRunning => {
            StripNotice::new("A call is using the microphone. Talking starts when it is over.")
        }
        Condition::NoHelp(NoHelp::Exam) => {
            StripNotice::new("No help during an exam.").leave_after(NOTICE_STAYS)
        }
        // It lies under the dark until the reader is back.
        Condition::NoHelp(NoHelp::GoodNight) => {
            StripNotice::new("No help under the Good Night sheet.")
        }
        Condition::NoHelp(NoHelp::CoveredElsewhere) => {
            StripNotice::new("This page is covered in another window.").leave_after(NOTICE_STAYS)
        }
    }
}

/// The talk knows when a notice is not true any more, so only those leave by
/// themselves that are true for a moment or that nothing can be done about.
fn talk_notice(notice: &talk::Notice, model: &ModelChoice) -> StripNotice {
    let name = name_of(model);
    match notice {
        talk::Notice::NotSent(said) => {
            StripNotice::new("The talk paused while you were speaking.").not_sent(said)
        }
        talk::Notice::NotInstalled => {
            StripNotice::new("Talking needs Claude Code on this computer.")
                .detail("When it is installed, press Shift twice.".to_string())
                .offer([NoticeAction::InstallClaudeCode])
        }
        talk::Notice::SignIn => {
            StripNotice::new(format!("Sign in to {name} to talk about this page."))
                .offer([NoticeAction::SignIn, NoticeAction::NotNow])
        }
        talk::Notice::Unavailable(reason) => {
            log::warn!("{name} cannot be reached: {reason}");
            StripNotice::new(format!(
                "{name} cannot be reached with this account or model."
            ))
        }
        talk::Notice::Offline { asks_later: true } => StripNotice::new(
            "No internet. Your question is kept, and asked when you are back online.",
        ),
        talk::Notice::Offline { asks_later: false } => {
            StripNotice::new("No internet. The talk goes on when you are back online.")
        }
        talk::Notice::Busy => StripNotice::new(format!("{name} is busy. Ask again in a moment."))
            .leave_after(NOTICE_STAYS),
        talk::Notice::Limit { until } => {
            let until = until.and_then(|until| Local.timestamp_opt(until, 0).single());
            StripNotice::new(limit(name, until, Local::now())).leave_after(NOTICE_STAYS)
        }
        talk::Notice::NoAnswer => {
            StripNotice::new("No answer came. Ask again.").leave_after(NOTICE_STAYS)
        }
        talk::Notice::NotReached => {
            StripNotice::new(format!("{name} cannot be reached. Try again in a moment."))
                .leave_after(NOTICE_STAYS)
        }
        talk::Notice::TooLong => {
            StripNotice::new("This note is too long to talk about.").leave_after(NOTICE_STAYS)
        }
        talk::Notice::ClaudeStopped => StripNotice::new(stopped(model)).leave_after(NOTICE_STAYS),
        talk::Notice::ClaudeUnusable => unusable(),
        talk::Notice::NoMicrophone => {
            StripNotice::new("No microphone found.").offer([NoticeAction::WriteInstead])
        }
        talk::Notice::MicrophoneBusy => {
            StripNotice::new("Another program is using the microphone.")
                .offer([NoticeAction::WriteInstead])
        }
        talk::Notice::MicrophoneRefused => StripNotice::new(
            "Suzuri may not use the microphone. You can change that in the system settings.",
        )
        .offer([NoticeAction::WriteInstead]),
        talk::Notice::NoSoundArriving => {
            StripNotice::new("No sound is arriving from the microphone.")
                .offer([NoticeAction::WriteInstead])
        }
        talk::Notice::NoSpeaker => {
            StripNotice::new("No loudspeaker found. The answers are written.")
                .leave_after(NOTICE_STAYS)
        }
        talk::Notice::NoVoice => {
            StripNotice::new("The voice does not work. The answers are written.")
                .leave_after(NOTICE_STAYS)
        }
        talk::Notice::SpeechProgramStopped => {
            StripNotice::new("The speech program stopped. You can still write your question.")
                .offer([NoticeAction::WriteInstead])
        }
        // The talk goes on in writing, so there is no "Not now", which ends it.
        talk::Notice::NeedsSpeechFiles => {
            StripNotice::new("Talking needs speech files on this computer.")
                .offer([NoticeAction::Download])
        }
        talk::Notice::Quiet => {
            StripNotice::new("Quiet: writing, not speaking.").leave_after(NOTICE_STAYS)
        }
        talk::Notice::Speaking => StripNotice::new("Speaking again.").leave_after(NOTICE_STAYS),
        talk::Notice::Listening(language) => StripNotice::new(match language {
            Language::English => "Listening in English.",
            Language::French => "Listening in French.",
        })
        .leave_after(NOTICE_STAYS),
    }
}

/// What the student knows the model by.
fn name_of(model: &ModelChoice) -> &str {
    match model {
        ModelChoice::ClaudeByLength | ModelChoice::Claude(_) => "Claude",
        ModelChoice::App { model, .. } => model,
    }
}

fn stopped(model: &ModelChoice) -> String {
    let name = match model {
        ModelChoice::ClaudeByLength | ModelChoice::Claude(_) => "Claude Code",
        ModelChoice::App { model, .. } => model,
    };
    format!("{name} stopped. Press Shift twice to start again.")
}

/// It stands until the student does something, as the way out is outside Suzuri.
fn unusable() -> StripNotice {
    StripNotice::new("This Claude Code does not work with Suzuri. Update it and press Shift twice.")
        .offer([NoticeAction::InstallClaudeCode])
}

fn what_is_sent(to: &str) -> String {
    format!("{to} gets your words, this note with its figures, and the notes it links to.")
}

fn started(summary: &Summary) -> String {
    let title = match summary.title.trim() {
        "" => "this note",
        title => title,
    };
    let figures = match summary.pictures {
        0 => None,
        1 => Some("its figure".to_string()),
        count => Some(format!("its {} figures", in_words(count))),
    };
    let notes = match summary.notes.as_slice() {
        [] => None,
        [note] => Some(format!("the note {note}")),
        [notes @ .., last] if notes.len() < NAMED_NOTES => {
            Some(format!("the notes {} and {last}", notes.join(", ")))
        }
        [first, second, others @ ..] => Some(format!(
            "the notes {first}, {second} and {} more",
            in_words(others.len())
        )),
    };
    let what_else = match (figures, notes) {
        (None, None) => String::new(),
        (Some(one), None) | (None, Some(one)) => format!(", and {one}"),
        (Some(figures), Some(notes)) => format!(", {figures}, and {notes}"),
    };
    format!("I have {title} open{what_else}. What are you looking at?")
}

fn ended(ending: &Ending) -> String {
    let questions = match ending.questions {
        0 => "No questions".to_string(),
        1 => "One question".to_string(),
        count => format!("{} questions", capitalized(in_words(count))),
    };
    let seconds = ending.lasted.as_secs() as usize;
    let time = match seconds {
        0..60 => "under a minute".to_string(),
        60..90 => "one minute".to_string(),
        _ => format!("{} minutes", in_words((seconds + 30) / 60)),
    };
    format!("{questions} in {time}.")
}

fn capitalized(word: String) -> String {
    let mut letters = word.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => word,
    }
}

fn in_words(count: usize) -> String {
    const WORDS: [&str; 13] = [
        "no", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
        "eleven", "twelve",
    ];
    WORDS
        .get(count)
        .map_or_else(|| count.to_string(), |word| word.to_string())
}

fn megabytes(bytes: u64) -> u64 {
    (bytes + MEGABYTE / 2) / MEGABYTE
}

/// A plan can have a limit for the week, which ends on another day.
fn limit<Zone: TimeZone<Offset: Display>>(
    name: &str,
    until: Option<DateTime<Zone>>,
    now: DateTime<Zone>,
) -> String {
    let Some(until) = until.filter(|until| *until > now) else {
        return format!("Your {name} plan is used up for now.");
    };
    let format = if until.date_naive() == now.date_naive() {
        "%H:%M"
    } else {
        "%A, %H:%M"
    };
    format!(
        "Your {name} plan is used up until {}.",
        until.format(format)
    )
}

/// What is there when somebody wants to talk.
#[derive(Clone, Debug, PartialEq)]
pub struct Readiness {
    pub model: ModelChoice,
    pub claude_code: bool,
    pub speech_program: bool,
    pub speech_files: FilesState,
    /// Not for a talk in writing.
    pub wants_speech: bool,
    pub told_what_is_sent: bool,
}

/// What has to be said or done first. With `None` the talk can start.
pub fn next_step(readiness: &Readiness) -> Option<Condition> {
    let needs_claude_code = !matches!(readiness.model, ModelChoice::App { .. });
    let to = name_of(&readiness.model).to_string();
    if needs_claude_code && !readiness.claude_code {
        return Some(Condition::Talk(talk::Notice::NotInstalled));
    }
    if readiness.wants_speech {
        if !readiness.speech_program {
            return Some(Condition::NoSpeechProgram);
        }
        if let FilesState::Missing { have, of } = readiness.speech_files {
            // It also says what is sent.
            return Some(Condition::SpeechFilesMissing {
                bytes: of.saturating_sub(have),
                to,
            });
        }
    }
    (!readiness.told_what_is_sent).then_some(Condition::WhatIsSent { to })
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, TimeDelta};
    use pretty_assertions::assert_eq;
    use suzuri_voice::talk::Notice;

    use super::*;

    const CLAUDE: ModelChoice = ModelChoice::ClaudeByLength;

    fn summary(title: &str, pictures: usize, notes: &[&str]) -> Condition {
        Condition::Started(Summary {
            title: title.into(),
            pictures,
            notes: notes.iter().map(|note| note.to_string()).collect(),
        })
    }

    fn ended(questions: usize, seconds: u64) -> Condition {
        Condition::Ended(Ending {
            reason: EndReason::Asked,
            questions,
            lasted: Duration::from_secs(seconds),
            not_sent: None,
        })
    }

    #[test]
    fn each_condition_has_its_sentence() {
        let sent = "gets your words, this note with its figures, and the notes it links to.";
        let cases: Vec<(Condition, &str, Option<String>, &[&str])> = vec![
            (
                Condition::Talk(Notice::NotSent("Why?".into())),
                "The talk paused while you were speaking.",
                Some("Not sent: Why?".into()),
                &["Copy"],
            ),
            (
                Condition::Talk(Notice::NotInstalled),
                "Talking needs Claude Code on this computer.",
                Some("When it is installed, press Shift twice.".into()),
                &["How to install it"],
            ),
            (
                Condition::Talk(Notice::SignIn),
                "Sign in to Claude to talk about this page.",
                None,
                &["Sign in", "Not now"],
            ),
            (
                Condition::Talk(Notice::Unavailable("model: raw text".into())),
                "Claude cannot be reached with this account or model.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::Offline { asks_later: true }),
                "No internet. Your question is kept, and asked when you are back online.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::Offline { asks_later: false }),
                "No internet. The talk goes on when you are back online.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::Busy),
                "Claude is busy. Ask again in a moment.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::Limit { until: None }),
                "Your Claude plan is used up for now.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::NoAnswer),
                "No answer came. Ask again.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::NotReached),
                "Claude cannot be reached. Try again in a moment.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::TooLong),
                "This note is too long to talk about.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::ClaudeStopped),
                "Claude Code stopped. Press Shift twice to start again.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::ClaudeUnusable),
                "This Claude Code does not work with Suzuri. Update it and press Shift twice.",
                None,
                &["How to install it"],
            ),
            (
                Condition::Talk(Notice::MicrophoneBusy),
                "Another program is using the microphone.",
                None,
                &["Write instead"],
            ),
            (
                Condition::Talk(Notice::NoMicrophone),
                "No microphone found.",
                None,
                &["Write instead"],
            ),
            (
                Condition::Talk(Notice::MicrophoneRefused),
                "Suzuri may not use the microphone. You can change that in the system settings.",
                None,
                &["Write instead"],
            ),
            (
                Condition::Talk(Notice::NoSoundArriving),
                "No sound is arriving from the microphone.",
                None,
                &["Write instead"],
            ),
            (
                Condition::Talk(Notice::NoSpeaker),
                "No loudspeaker found. The answers are written.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::NoVoice),
                "The voice does not work. The answers are written.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::SpeechProgramStopped),
                "The speech program stopped. You can still write your question.",
                None,
                &["Write instead"],
            ),
            (
                Condition::Talk(Notice::NeedsSpeechFiles),
                "Talking needs speech files on this computer.",
                None,
                &["Download"],
            ),
            (
                Condition::Talk(Notice::Quiet),
                "Quiet: writing, not speaking.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::Speaking),
                "Speaking again.",
                None,
                &[],
            ),
            (
                Condition::Talk(Notice::Listening(Language::French)),
                "Listening in French.",
                None,
                &[],
            ),
            (
                Condition::WhatIsSent {
                    to: "Claude".into(),
                },
                "Claude gets your words, this note with its figures, and the notes it links to.",
                None,
                &["Go on", "Not now"],
            ),
            (
                Condition::SpeechFilesMissing {
                    bytes: 459_700_000,
                    to: "Claude".into(),
                },
                "Talking needs speech files on this computer: 460 MB, once.",
                Some(format!("Your voice stays here. Claude {sent}")),
                &["Download", "Not now"],
            ),
            (
                Condition::Downloading {
                    done: 245_900_000,
                    total: 460_000_000,
                },
                "Fetching the speech files. Go on working, the line appears when it is ready.",
                Some("245 of 460 MB".into()),
                &["Stop"],
            ),
            (
                Condition::DownloadFailed(DownloadProblem::NoSpace { bytes: 489_121_276 }),
                "There is not enough room on the disk: 489 MB are needed.",
                None,
                &["Download"],
            ),
            (
                Condition::DownloadFailed(DownloadProblem::Offline),
                "No internet. The speech files could not be fetched.",
                None,
                &["Download"],
            ),
            (
                Condition::DownloadFailed(DownloadProblem::Refused { status: 503 }),
                "The speech files could not be fetched.",
                None,
                &["Download"],
            ),
            (
                Condition::SpeechFilesHere,
                "The speech files are here. Press Shift twice to talk.",
                None,
                &[],
            ),
            (
                Condition::NoSpeechProgram,
                "This version cannot listen or speak. You can write your question.",
                None,
                &["Write instead"],
            ),
            (
                Condition::CallRunning,
                "A call is using the microphone. Talking starts when it is over.",
                None,
                &[],
            ),
            (
                Condition::NoHelp(NoHelp::Exam),
                "No help during an exam.",
                None,
                &[],
            ),
            (
                Condition::NoHelp(NoHelp::GoodNight),
                "No help under the Good Night sheet.",
                None,
                &[],
            ),
            (
                Condition::NoHelp(NoHelp::CoveredElsewhere),
                "This page is covered in another window.",
                None,
                &[],
            ),
        ];
        for (condition, sentence, detail, actions) in cases {
            let notice = notice(&condition, &CLAUDE);
            assert_eq!(notice.sentence, sentence);
            assert_eq!(notice.detail.map(String::from), detail, "{sentence}");
            let labels = notice.actions.iter().map(|action| action.label());
            assert_eq!(labels.collect::<Vec<_>>(), actions, "{sentence}");
        }
    }

    /// A new notice of the talk does not compile here until it has a sentence.
    #[test]
    fn every_talk_notice_has_a_sentence() {
        let waits_for_the_talk = |notice: &Notice| match notice {
            Notice::NotSent(_)
            | Notice::NotInstalled
            | Notice::SignIn
            | Notice::Unavailable(_)
            | Notice::Offline { .. }
            | Notice::ClaudeUnusable
            | Notice::NoMicrophone
            | Notice::MicrophoneBusy
            | Notice::MicrophoneRefused
            | Notice::NoSoundArriving
            | Notice::SpeechProgramStopped
            | Notice::NeedsSpeechFiles => true,
            Notice::Busy
            | Notice::Limit { .. }
            | Notice::NoAnswer
            | Notice::NotReached
            | Notice::TooLong
            | Notice::ClaudeStopped
            | Notice::NoSpeaker
            | Notice::NoVoice
            | Notice::Quiet
            | Notice::Speaking
            | Notice::Listening(_) => false,
        };
        for talk_notice in [
            Notice::NotSent("Why?".into()),
            Notice::NotInstalled,
            Notice::SignIn,
            Notice::Unavailable("raw text".into()),
            Notice::Offline { asks_later: true },
            Notice::Offline { asks_later: false },
            Notice::Busy,
            Notice::Limit { until: Some(0) },
            Notice::NoAnswer,
            Notice::NotReached,
            Notice::TooLong,
            Notice::ClaudeStopped,
            Notice::ClaudeUnusable,
            Notice::NoMicrophone,
            Notice::MicrophoneBusy,
            Notice::MicrophoneRefused,
            Notice::NoSoundArriving,
            Notice::NoSpeaker,
            Notice::NoVoice,
            Notice::SpeechProgramStopped,
            Notice::NeedsSpeechFiles,
            Notice::Quiet,
            Notice::Speaking,
            Notice::Listening(Language::English),
            Notice::Listening(Language::French),
        ] {
            let waits = waits_for_the_talk(&talk_notice);
            let shown = notice(&Condition::Talk(talk_notice), &CLAUDE);
            assert!(shown.sentence.ends_with('.'), "{shown:?}");
            assert!(!shown.sentence.contains("raw"), "{shown:?}");
            assert_eq!(shown.leaves_after.is_none(), waits, "{shown:?}");
        }
    }

    #[test]
    fn another_model_is_not_called_claude() {
        let model = ModelChoice::parse("ollama/qwen3:8b");
        let stopped = Ending {
            reason: EndReason::ClaudeStopped,
            questions: 1,
            lasted: Duration::from_secs(60),
            not_sent: None,
        };
        for (condition, sentence) in [
            (
                Condition::Talk(Notice::Busy),
                "qwen3:8b is busy. Ask again in a moment.",
            ),
            (
                Condition::Talk(Notice::Unavailable("a long message".into())),
                "qwen3:8b cannot be reached with this account or model.",
            ),
            (
                Condition::Talk(Notice::SignIn),
                "Sign in to qwen3:8b to talk about this page.",
            ),
            (
                Condition::Talk(Notice::Limit { until: None }),
                "Your qwen3:8b plan is used up for now.",
            ),
            (
                Condition::Talk(Notice::ClaudeStopped),
                "qwen3:8b stopped. Press Shift twice to start again.",
            ),
            (
                Condition::Ended(stopped),
                "qwen3:8b stopped. Press Shift twice to start again.",
            ),
        ] {
            assert_eq!(notice(&condition, &model).sentence, sentence);
        }
    }

    #[test]
    fn the_start_names_what_was_read() {
        for (condition, sentence) in [
            (summary("Beams", 0, &[]), "I have Beams open."),
            (
                summary("Exercise 2", 1, &[]),
                "I have Exercise 2 open, and its figure.",
            ),
            (
                summary("Beams", 2, &["Method"]),
                "I have Beams open, its two figures, and the note Method.",
            ),
            (
                summary("Beams", 0, &["Method", "Steps", "Loads"]),
                "I have Beams open, and the notes Method, Steps and Loads.",
            ),
            (
                summary("Beams", 0, &["Method", "Steps", "Loads", "Plates"]),
                "I have Beams open, and the notes Method, Steps and two more.",
            ),
            (summary(" ", 0, &[]), "I have this note open."),
        ] {
            let notice = notice(&condition, &CLAUDE);
            assert_eq!(
                notice.sentence,
                format!("{sentence} What are you looking at?")
            );
            assert_eq!(notice.leaves_after, Some(Duration::from_secs(4)));
        }
    }

    #[test]
    fn the_end_is_counted_in_words() {
        for (questions, seconds, sentence) in [
            (6, 300, "Six questions in five minutes."),
            (1, 60, "One question in one minute."),
            (1, 59, "One question in under a minute."),
            (2, 95, "Two questions in two minutes."),
            (0, 600, "No questions in ten minutes."),
            (12, 720, "Twelve questions in twelve minutes."),
            (13, 3_900, "13 questions in 65 minutes."),
        ] {
            let notice = notice(&ended(questions, seconds), &CLAUDE);
            assert_eq!(notice.sentence, sentence);
            assert_eq!(notice.actions, []);
            assert_eq!(notice.leaves_after, Some(Duration::from_secs(8)));
        }
        let ending = Ending {
            reason: EndReason::ClaudeStopped,
            questions: 6,
            lasted: Duration::from_secs(300),
            not_sent: None,
        };
        let stopped = notice(&Condition::Ended(ending), &CLAUDE);
        assert_eq!(
            stopped.sentence,
            "Claude Code stopped. Press Shift twice to start again."
        );

        // What was said before the words that ended it stays with the sentence.
        let ending = Ending {
            reason: EndReason::Asked,
            questions: 1,
            lasted: Duration::from_secs(60),
            not_sent: Some("The load is 10 kN.".into()),
        };
        let left = notice(&Condition::Ended(ending), &CLAUDE);
        assert_eq!(left.sentence, "One question in one minute.");
        assert_eq!(left.detail.as_deref(), Some("Not sent: The load is 10 kN."));
        assert_eq!(left.leaves_after, None);
    }

    #[test]
    fn a_program_that_does_not_work_is_said_until_it_is_replaced() {
        let ending = Ending {
            reason: EndReason::ClaudeUnusable,
            questions: 0,
            lasted: Duration::from_secs(2),
            not_sent: None,
        };
        let ended = notice(&Condition::Ended(ending), &CLAUDE);
        let during_the_talk = notice(&Condition::Talk(Notice::ClaudeUnusable), &CLAUDE);
        assert_eq!(ended, during_the_talk);
        assert_eq!(ended.leaves_after, None);
    }

    #[test]
    fn without_shift_twice_the_menu_is_named() {
        let named = |condition: &Condition| notice(condition, &CLAUDE).without_shift_twice();
        let stopped = named(&Condition::Talk(Notice::ClaudeStopped));
        assert_eq!(
            stopped.sentence,
            "Claude Code stopped. Choose Talk About This Note in the Document menu to start again."
        );
        let missing = named(&Condition::Talk(Notice::NotInstalled));
        assert_eq!(
            missing.detail.expect("what to do then"),
            "When it is installed, choose Talk About This Note in the Document menu."
        );
        for condition in [
            Condition::SpeechFilesHere,
            Condition::Talk(Notice::ClaudeUnusable),
        ] {
            let sentence = named(&condition).sentence;
            assert!(!sentence.contains("Shift"), "{sentence}");
        }
        let busy = Condition::Talk(Notice::Busy);
        assert_eq!(named(&busy), notice(&busy, &CLAUDE));
    }

    #[test]
    fn the_limit_names_the_day_when_it_is_another() {
        let zone = FixedOffset::east_opt(3_600).expect("an hour");
        let now = zone
            .with_ymd_and_hms(2026, 3, 4, 13, 5, 0)
            .single()
            .expect("a time");
        let until = |hours: i64, minutes: i64| {
            Some(now + TimeDelta::hours(hours) + TimeDelta::minutes(minutes))
        };
        for (until, sentence) in [
            (until(2, 15), "Your Claude plan is used up until 15:20."),
            (
                until(20, 0),
                "Your Claude plan is used up until Thursday, 09:05.",
            ),
            (until(0, -1), "Your Claude plan is used up for now."),
            (None, "Your Claude plan is used up for now."),
        ] {
            assert_eq!(limit("Claude", until, now), sentence);
        }
    }

    #[test]
    fn sizes_are_said_in_megabytes() {
        let downloading = |done, total| notice(&Condition::Downloading { done, total }, &CLAUDE);
        for (done, total, detail, progress) in [
            (0, 460_000_000, "0 of 460 MB", 0.),
            (230_000_000, 460_000_000, "230 of 460 MB", 0.5),
            (460_000_000, 459_600_000, "460 of 460 MB", 1.),
            (459_700_000, 460_000_000, "459 of 460 MB", 0.999_347_8),
            (0, 0, "0 of 0 MB", 0.),
        ] {
            let notice = downloading(done, total);
            assert_eq!(notice.detail.expect("the size"), detail);
            let shown = notice.progress.expect("the share");
            assert!((shown - progress).abs() < 1e-6, "{shown} of {progress}");
            assert_eq!(notice.leaves_after, None);
        }
        let missing = |bytes| {
            let to = "Claude".into();
            notice(&Condition::SpeechFilesMissing { bytes, to }, &CLAUDE).sentence
        };
        assert!(missing(400).contains(": 1 MB, once."));
        assert!(missing(489_121_276).contains(": 489 MB, once."));
    }

    fn nothing_is_there() -> Readiness {
        Readiness {
            model: ModelChoice::ClaudeByLength,
            claude_code: false,
            speech_program: true,
            speech_files: FilesState::Missing { have: 40, of: 460 },
            wants_speech: true,
            told_what_is_sent: false,
        }
    }

    #[test]
    fn the_first_use_steps_come_in_order() {
        let mut readiness = nothing_is_there();
        assert_eq!(
            next_step(&readiness),
            Some(Condition::Talk(Notice::NotInstalled))
        );
        readiness.claude_code = true;
        let missing = Some(Condition::SpeechFilesMissing {
            bytes: 420,
            to: "Claude".into(),
        });
        assert_eq!(next_step(&readiness), missing);
        // The first talk was in writing, or the download was stopped.
        readiness.told_what_is_sent = true;
        assert_eq!(next_step(&readiness), missing);
        readiness.speech_files = FilesState::Ready;
        assert_eq!(next_step(&readiness), None);

        readiness.told_what_is_sent = false;
        assert_eq!(
            next_step(&readiness),
            Some(Condition::WhatIsSent {
                to: "Claude".into()
            })
        );
        readiness.speech_program = false;
        assert_eq!(next_step(&readiness), Some(Condition::NoSpeechProgram));
    }

    #[test]
    fn writing_needs_no_speech_files() {
        let mut readiness = Readiness {
            claude_code: true,
            speech_program: false,
            wants_speech: false,
            ..nothing_is_there()
        };
        assert_eq!(
            next_step(&readiness),
            Some(Condition::WhatIsSent {
                to: "Claude".into()
            })
        );
        readiness.told_what_is_sent = true;
        assert_eq!(next_step(&readiness), None);
    }

    #[test]
    fn another_model_needs_no_claude_code_and_is_named() {
        let mut readiness = Readiness {
            model: ModelChoice::parse("ollama/qwen3:8b"),
            wants_speech: false,
            ..nothing_is_there()
        };
        let step = next_step(&readiness).expect("it has to be said");
        assert_eq!(
            notice(&step, &readiness.model).sentence,
            "qwen3:8b gets your words, this note with its figures, and the notes it links to."
        );
        readiness.wants_speech = true;
        let step = next_step(&readiness).expect("the files are missing");
        let detail = notice(&step, &readiness.model)
            .detail
            .expect("what is sent");
        assert!(detail.contains("qwen3:8b gets your words"), "{detail}");
        assert!(!detail.contains("Claude"), "{detail}");

        readiness.model = ModelChoice::parse("haiku");
        assert_eq!(
            next_step(&readiness),
            Some(Condition::Talk(Notice::NotInstalled))
        );
        readiness.claude_code = true;
        readiness.wants_speech = false;
        assert_eq!(
            next_step(&readiness),
            Some(Condition::WhatIsSent {
                to: "Claude".into()
            })
        );
    }

    #[test]
    fn nothing_is_sent_before_it_was_said() {
        for model in ["auto", "haiku", "ollama/qwen3:8b"] {
            for number in 0..16 {
                let is_set = |bit: u32| number & (1 << bit) != 0;
                let readiness = Readiness {
                    model: ModelChoice::parse(model),
                    claude_code: is_set(0),
                    speech_program: is_set(1),
                    speech_files: if is_set(2) {
                        FilesState::Ready
                    } else {
                        FilesState::Missing { have: 0, of: 460 }
                    },
                    wants_speech: is_set(3),
                    told_what_is_sent: false,
                };
                assert_ne!(next_step(&readiness), None, "{readiness:?}");
            }
        }
    }
}
