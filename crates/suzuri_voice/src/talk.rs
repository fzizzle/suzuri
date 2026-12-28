//! Every rule of the conversation, without a window, a clock or a network: inputs
//! go in, outputs come out, and whoever owns the `Talk` carries them out in order.

use std::{
    collections::VecDeque,
    mem,
    time::{Duration, Instant},
};

use crate::{
    language::{Language, language_of},
    partner::{PartnerEvent, Problem, Question, TurnId},
    reply::{At, Part, Reply, Sentence},
};

/// How many turns of an earlier talk a new session is told about.
const EARLIER_TURNS: usize = 20;
/// So long without a word ends a talk.
const SILENCE: Duration = Duration::from_secs(600);
/// So long away from the note ends a talk.
const AWAY: Duration = Duration::from_secs(600);
/// Without a connection it is tried again after this.
const RETRY: Duration = Duration::from_secs(5);
/// Claude Code that stops twice within this is not started again.
const RESTART: Duration = Duration::from_secs(60);
/// So long a notice stands in the place of a written answer.
const NOTICE: Duration = Duration::from_secs(6);
/// The words of a clip have come by then. It lasts 60 s at most.
const CLIP: Duration = Duration::from_secs(90);
const NO_ANSWER: Problem = Problem::Other(String::new());

/// New for every `Say`, also when a sentence is said again, because the speech
/// program and the player refuse the ones they have dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SentenceId(pub u64);

#[derive(Clone, Debug, PartialEq)]
pub struct TalkOptions {
    pub language: Language,
    /// Claude writes and does not speak.
    pub quiet: bool,
    /// The microphone and the voice are wanted and there.
    pub speech: bool,
    /// The turns of a talk that goes on.
    pub earlier: Vec<Turn>,
    /// So long without any text of an answer, and none comes. It depends on the
    /// model: one on this computer can take long to read a note.
    pub patience: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Listening,
    Hearing,
    Thinking,
    Speaking,
    CannotHear,
    Away,
    Stuck,
    Ended,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    SpeechStarted,
    PutAwayUnsent,
    HearingFinished,
    InterruptedWords {
        text: String,
        goes_on: bool,
    },
    /// Exactly one for every `SpeechStarted`, with empty text for a cough or an error.
    Heard {
        text: String,
        /// The one the recogniser is set to.
        language: Language,
        /// The text holds that of the clip before it too, and what that one went
        /// on from.
        goes_on: bool,
    },
    /// The first one, when the sentence begins to sound, has 0.
    SoundReached {
        id: SentenceId,
        /// In bytes of `Sentence::spoken`.
        spoken: usize,
    },
    SoundFinished(SentenceId),
    Trouble(Trouble),
    MicrophoneBack,
    /// After `Trouble::NoSpeaker` or `Trouble::NoVoice`.
    LoudspeakerBack,
    SpeechProgramRestarted,
    /// Speech can be used from now on, in a talk that began without it.
    SpeechReady,
    Typed(String),
    /// Shift, once.
    Hush,
    SetQuiet(bool),
    End,
    NoteLeft,
    NoteBack,
    /// The student has signed in or installed what was missing.
    TryAgain,
    Partner(PartnerEvent),
    /// The time of `Talk::next_wake` has come.
    Tick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    NoMicrophone,
    MicrophoneBusy,
    MicrophoneRefused,
    NoSoundArriving,
    NoSpeaker,
    /// The loudspeaker is there, and nothing comes from the speech program to say.
    NoVoice,
    SpeechProgramStopped,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// Open a session with the note and `Talk::turns`, in place of the old one.
    Open,
    Ask {
        turn: TurnId,
        question: Question,
    },
    StopPartner,
    Microphone(bool),
    Listen(Language),
    /// The clip that began last goes on from the one before it. One text is to be
    /// made of the sound of both.
    GoesOn,
    /// Said after those before it.
    Say {
        id: SentenceId,
        sentence: Sentence,
        language: Language,
    },
    /// Also forgets the sentences that wait.
    StopSound,
    MoveLine(At),
    Show(Show),
    /// To be remembered for the next talk.
    Quiet(bool),
    /// The turn is over and can be stored.
    Keep(Turn),
    /// Always the last one.
    End(Ending),
}

/// Each one takes the place of what was shown before, and the last one counts. A
/// written answer stays until the next question that is meant for Claude: when
/// something else has stood in its place, the answer is shown once more.
#[derive(Clone, Debug, PartialEq)]
pub enum Show {
    Question(String),
    Sentence(Sentence),
    /// The part of the sentence on screen that was heard.
    Cut(Sentence),
    /// The sentence that was heard last. No more will come of the answer.
    BrokenOff(Sentence),
    Answer(WrittenAnswer),
    Notice(Notice),
    Nothing,
}

/// All of it. The question goes with it, as another one may have come since.
#[derive(Clone, Debug, PartialEq)]
pub struct WrittenAnswer {
    pub question: String,
    pub sentences: Vec<Sentence>,
    /// No more will come of it.
    pub broke_off: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    NotInstalled,
    SignIn,
    Unavailable(String),
    Offline {
        /// A question waits, and is asked when the connection is back.
        asks_later: bool,
    },
    Busy,
    Limit {
        /// In seconds since the start of 1970.
        until: Option<i64>,
    },
    /// To a question. Without one it is `NotReached`.
    NoAnswer,
    NotReached,
    TooLong,
    ClaudeStopped,
    ClaudeUnusable,
    NoMicrophone,
    MicrophoneBusy,
    MicrophoneRefused,
    NoSoundArriving,
    NoSpeaker,
    NoVoice,
    SpeechProgramStopped,
    NeedsSpeechFiles,
    Quiet,
    Speaking,
    Listening(Language),
}

/// A question and what was heard or read of its answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    pub question: String,
    pub typed: bool,
    pub answer: Vec<Sentence>,
    /// The answer was interrupted.
    pub cut: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ending {
    pub reason: EndReason,
    /// Without those of the earlier talk.
    pub questions: usize,
    pub lasted: Duration,
    /// Words the student has yet to ask or put away.
    pub not_sent: Vec<String>,
    pub still_recognising: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    Asked,
    Silence,
    Away,
    ClaudeStopped,
    ClaudeUnusable,
}

#[derive(Debug)]
struct Interrupted {
    over: Option<Vec<String>>,
    before: String,
    pending: usize,
}

#[derive(Debug)]
pub struct Talk {
    started: Instant,
    ended: bool,
    /// The microphone and the voice are wanted and there.
    speech: bool,
    patience: Duration,
    /// What was last given as `Output::Microphone`.
    microphone: bool,
    quiet: bool,
    /// The one heard last, for sentences that do not show their own.
    language: Language,
    /// Those that have begun and whose words are not known yet. Nothing is decided
    /// while there are any.
    clips: VecDeque<Clip>,
    /// Words the microphone could have picked up when this utterance began.
    /// None in silence, some but empty between two sentences.
    over: Option<Vec<String>>,
    /// The voice and the unfinished sentence at each microphone closure.
    interrupted: VecDeque<Interrupted>,
    /// What was heard since the last question went out.
    unsent: Vec<Said>,
    /// These are for the student alone. They never go into the next question.
    pub not_sent: Vec<String>,
    /// What was understood last. A text that goes on holds it once more.
    last_text: String,
    /// It is part of the question, and neither an echo nor a command.
    last_text_counts: bool,
    /// What was heard of an answer that was stopped, for the next question.
    heard_before: Option<String>,
    answer: Option<Answer>,
    last_turn: u64,
    last_sentence: u64,
    turns: Vec<Turn>,
    earlier_turns: usize,
    /// What the page shows, or would show if the student were not away.
    page: Option<Show>,
    /// Since when `page` is this notice.
    notice_since: Option<Instant>,
    /// The last answer, if it was written. A question takes its place only when it
    /// turns out to be meant for Claude.
    written: Option<WrittenAnswer>,
    last_words_at: Instant,
    away_since: Option<Instant>,
    /// Why nothing is heard although the microphone is wanted.
    deaf: Option<Trouble>,
    /// Why nothing is said aloud although that is wanted.
    mute: Option<Trouble>,
    /// Questions can be asked. If not, a new session has to be opened first.
    session_is_open: bool,
    session_has_answered: bool,
    /// Claude cannot be reached until the student has done something.
    stuck: Option<Notice>,
    /// What keeps Claude from answering, while it is tried again.
    connection: Option<Problem>,
    retry_at: Option<Instant>,
    /// What went wrong. It is dealt with when the answer that has come is over.
    pending: Option<Problem>,
    last_stop: Option<Instant>,
    stopped_twice: bool,
}

/// Something the microphone hears.
#[derive(Debug)]
struct Clip {
    began: Instant,
    /// `Output::GoesOn` was given for it.
    goes_on: bool,
    /// Its words are waited for. Not after the microphone was lost, when they can
    /// come late or never.
    holds: bool,
}

/// A part of a question. The texts of clips that went on from each other are one.
#[derive(Clone, Debug)]
struct Said {
    text: String,
    typed: bool,
}

/// What the student can say to the app and not to Claude.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Quiet(bool),
    Stop,
    Language(Language),
}

impl Command {
    /// Only when it is all that was said after the question. `text` holds both, and
    /// the question may be understood otherwise this time, but not in more words.
    fn read_after(question: &str, text: &str) -> Option<Self> {
        let last = last_sentence(text);
        let before = text.strip_suffix(last)?;
        let nothing_else_is_new = letters_and_digits(before) == letters_and_digits(question)
            || words(before).len() <= words(question).len();
        Self::read(last).filter(|_| nothing_else_is_new)
    }

    /// Only when it is all that was said. With a question mark it is a question.
    fn read(text: &str) -> Option<Self> {
        if text.contains('?') {
            return None;
        }
        match words(text).join(" ").as_str() {
            "quiet" | "be quiet" | "quiet mode" | "silence" | "tais toi" | "mode silencieux" => {
                Some(Self::Quiet(true))
            }
            "speak" | "speak again" | "parle" | "parle moi" => Some(Self::Quiet(false)),
            "stop" | "stop it" | "stop talking" | "arrête" | "arrête toi" => Some(Self::Stop),
            "speak english" | "in english" | "parle anglais" | "en anglais" => {
                Some(Self::Language(Language::English))
            }
            "speak french" | "in french" | "parle français" | "en français" => {
                Some(Self::Language(Language::French))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    /// The question could not be asked, or has to be asked again.
    Unasked,
    Running {
        /// The last sign of it.
        since: Instant,
    },
    /// No more will come, and it is not complete.
    Broken,
    Complete,
}

/// The answer to the last question, until it is over.
#[derive(Debug)]
struct Answer {
    turn: TurnId,
    question: Question,
    /// The parts of `question`.
    said: Vec<Said>,
    /// A new text for the last spoken part, from somebody who went on. Not asked yet.
    restated: Option<String>,
    /// The session has been asked it.
    is_known: bool,
    progress: Progress,
    reply: Reply,
    not_for_me: bool,
    sentences: Vec<Sentence>,
    /// It is shown whole at its end. Once that is settled it stays so.
    written: bool,
    /// How many of `sentences` are over.
    finished: usize,
    /// Those after the finished ones that were given to the voice.
    given_to_voice: VecDeque<SentenceId>,
    /// The first of `given_to_voice` can be heard.
    sounds: bool,
    /// How much of the first unfinished sentence was heard, in bytes.
    reached: usize,
    /// How often that sentence was stopped by somebody speaking.
    interruptions: usize,
}

impl Answer {
    fn new(question: Question, said: Vec<Said>) -> Self {
        Self {
            turn: TurnId(0),
            question,
            said,
            restated: None,
            is_known: false,
            progress: Progress::Unasked,
            reply: Reply::new(),
            not_for_me: false,
            sentences: Vec::new(),
            written: false,
            finished: 0,
            given_to_voice: VecDeque::new(),
            sounds: false,
            reached: 0,
            interruptions: 0,
        }
    }

    fn is_running(&self) -> bool {
        matches!(self.progress, Progress::Running { .. })
    }

    fn is_over(&self) -> bool {
        let no_more_comes = matches!(self.progress, Progress::Broken | Progress::Complete);
        self.not_for_me || no_more_comes && (self.written || self.finished == self.sentences.len())
    }

    /// Also while it waits to be said again.
    fn is_being_heard(&self) -> bool {
        let has_begun =
            self.sounds || self.finished > 0 || self.interruptions > 0 || self.reached > 0;
        has_begun && !self.written
    }

    fn last_spoken(&self) -> Option<&str> {
        self.restated.as_deref().or_else(|| last_spoken(&self.said))
    }

    fn said_so_far(&self) -> Vec<Said> {
        let mut said = self.said.clone();
        if let Some(text) = &self.restated
            && let Some(last) = said.iter_mut().rfind(|said| !said.typed)
        {
            last.text.clone_from(text);
        }
        said
    }

    fn heard_part(&self) -> Vec<Sentence> {
        let mut heard: Vec<_> = self.sentences.iter().take(self.finished).cloned().collect();
        if let Some(sentence) = self.sentences.get(self.finished) {
            let part = sentence.heard(self.reached);
            if !part.pieces.is_empty() {
                heard.push(part);
            }
        }
        heard
    }

    /// The words that an echo of the voice could hold.
    fn words_in_the_air(&self) -> Vec<String> {
        if !self.sounds {
            return Vec::new();
        }
        self.sentences
            .iter()
            .take(self.finished + 1)
            .skip(self.finished.saturating_sub(1))
            .flat_map(|sentence| words(&sentence.spoken()))
            .collect()
    }

    fn finish_next(&mut self) {
        self.finished += 1;
        self.sounds = false;
        self.reached = 0;
        self.interruptions = 0;
    }
}

fn last_spoken(said: &[Said]) -> Option<&str> {
    let last = said.iter().rfind(|said| !said.typed)?;
    Some(&last.text)
}

impl Talk {
    pub fn start(options: TalkOptions, now: Instant) -> (Self, Vec<Output>) {
        let talk = Self {
            started: now,
            ended: false,
            speech: options.speech,
            patience: options.patience,
            microphone: options.speech,
            quiet: options.quiet,
            language: options.language,
            clips: VecDeque::new(),
            over: None,
            interrupted: VecDeque::new(),
            unsent: Vec::new(),
            not_sent: Vec::new(),
            last_text: String::new(),
            last_text_counts: false,
            heard_before: None,
            answer: None,
            last_turn: 0,
            last_sentence: 0,
            earlier_turns: options.earlier.len(),
            turns: options.earlier,
            page: None,
            notice_since: None,
            written: None,
            last_words_at: now,
            away_since: None,
            deaf: None,
            mute: None,
            session_is_open: true,
            session_has_answered: false,
            stuck: None,
            connection: None,
            retry_at: None,
            pending: None,
            last_stop: None,
            stopped_twice: false,
        };
        let outputs = vec![
            Output::Open,
            Output::Listen(options.language),
            Output::Microphone(options.speech),
        ];
        (talk, outputs)
    }

    pub fn handle(&mut self, input: Input, now: Instant) -> Vec<Output> {
        let mut outputs = Vec::new();
        if self.ended {
            return outputs;
        }
        // The timer can be late, and then it is too late to come back.
        if self.away_since.is_some() {
            self.time_passes(now, &mut outputs);
        }
        if !self.ended {
            self.take(input, now, &mut outputs);
        }
        if !self.ended {
            self.time_passes(now, &mut outputs);
        }
        if matches!(self.page, Some(Show::Notice(_))) {
            self.notice_since.get_or_insert(now);
        }
        outputs
    }

    fn take(&mut self, input: Input, now: Instant, outputs: &mut Vec<Output>) {
        match input {
            Input::HearingFinished => {
                self.interrupted.pop_front();
            }
            Input::InterruptedWords { text, goes_on } => self.keep_late(&text, goes_on),
            Input::PutAwayUnsent => self.not_sent.clear(),
            Input::SpeechStarted => self.speech_started(now, outputs),
            Input::Heard {
                text,
                language,
                goes_on,
            } => self.heard(&text, language, goes_on, now, outputs),
            Input::Typed(text) => {
                if holds_words(&text) {
                    self.last_words_at = now;
                    self.interrupt(outputs);
                    self.get_unstuck(outputs);
                    self.unsent.push(Said {
                        text: text.trim().to_string(),
                        typed: true,
                    });
                    self.ask(now, outputs);
                }
            }
            Input::Hush => {
                if self.away_since.is_none()
                    && self.answer.as_ref().is_some_and(Answer::is_being_heard)
                {
                    self.stop(now, outputs);
                }
            }
            Input::SoundReached { id, spoken } => self.sound_reached(id, spoken, outputs),
            Input::SoundFinished(id) => self.sound_finished(id, now, outputs),
            Input::Partner(event) => self.partner(event, now, outputs),
            Input::Trouble(trouble) => self.trouble(trouble, now, outputs),
            Input::MicrophoneBack => {
                if self.microphone
                    && let Some(trouble) = self.deaf.take()
                {
                    self.take_off(trouble.notice(), outputs);
                }
            }
            Input::LoudspeakerBack => {
                if let Some(trouble) = self.mute.take() {
                    self.take_off(trouble.notice(), outputs);
                }
            }
            Input::SpeechProgramRestarted => {
                if self.speech {
                    self.clips.clear();
                    self.interrupted.clear();
                    self.stop_sound(outputs);
                    outputs.push(Output::Listen(self.language));
                    self.decide(now, outputs);
                }
            }
            Input::TryAgain => {
                if self.stuck.is_some() {
                    self.last_words_at = now;
                    self.get_unstuck(outputs);
                    self.send(now, outputs);
                }
            }
            Input::SetQuiet(quiet) => {
                // The setting that this writes comes back as an input.
                if quiet != self.quiet {
                    self.set_quiet(quiet, now, outputs);
                }
            }
            Input::End => {
                self.keep_unsent();
                self.end(EndReason::Asked, now, outputs);
            }
            Input::SpeechReady => {
                if !self.speech {
                    self.speech = true;
                    self.deaf = None;
                    self.last_words_at = now;
                    outputs.push(Output::Listen(self.language));
                    self.set_microphone(outputs);
                    self.take_off(Notice::NeedsSpeechFiles, outputs);
                    self.take_off(Notice::SpeechProgramStopped, outputs);
                }
            }
            Input::NoteLeft => {
                if self.away_since.is_none() {
                    self.leave(now, outputs);
                }
            }
            Input::NoteBack => {
                if self.away_since.take().is_some() {
                    self.last_words_at = now;
                    self.set_microphone(outputs);
                    self.show_page_again(outputs);
                    self.go_on(now, outputs);
                }
            }
            Input::Tick => {}
        }
    }

    /// When to send `Input::Tick`.
    pub fn next_wake(&self) -> Option<Instant> {
        if self.ended {
            return None;
        }
        let (ends_at, _) = self.ends_at();
        let others = [
            self.gives_up_at(),
            self.tries_again_at(),
            self.answer_comes_back_at(),
        ];
        others.into_iter().flatten().chain([ends_at]).min()
    }

    pub fn state(&self) -> State {
        if self.ended {
            State::Ended
        } else if self.away_since.is_some() {
            State::Away
        } else if self.stuck.is_some() {
            State::Stuck
        } else if self.is_hearing() {
            State::Hearing
        } else {
            match &self.answer {
                Some(answer) if answer.is_being_heard() => State::Speaking,
                Some(_) if self.connection.is_none() => State::Thinking,
                _ if self.deaf.is_some() => State::CannotHear,
                _ => State::Listening,
            }
        }
    }

    /// The loudspeaker can still be open. Silence alone does not mean the
    /// microphone is missing.
    pub fn microphone_is_missing(&self) -> bool {
        matches!(
            self.deaf,
            Some(Trouble::NoMicrophone | Trouble::MicrophoneBusy | Trouble::MicrophoneRefused)
        )
    }

    /// All that were kept, those of the earlier talk first.
    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }

    fn speaks(&self) -> bool {
        self.speech && !self.quiet && self.mute.is_none()
    }

    fn is_hearing(&self) -> bool {
        self.clips.iter().any(|clip| clip.holds)
    }

    fn ends_at(&self) -> (Instant, EndReason) {
        match self.away_since {
            Some(since) => (since + AWAY, EndReason::Away),
            None => {
                let silent_until = self.last_words_at + SILENCE;
                // Whoever is speaking may well ask something.
                let last_clip = self.clips.iter().rfind(|clip| clip.holds);
                let ends_at =
                    last_clip.map_or(silent_until, |clip| silent_until.max(clip.began + CLIP));
                (ends_at, EndReason::Silence)
            }
        }
    }

    fn gives_up_at(&self) -> Option<Instant> {
        match self.answer.as_ref()?.progress {
            // Whoever is speaking may well go on from the question.
            Progress::Running { since } if !self.is_hearing() => Some(since + self.patience),
            _ => None,
        }
    }

    fn tries_again_at(&self) -> Option<Instant> {
        self.retry_at
            .filter(|_| !self.is_hearing() && self.away_since.is_none())
    }

    /// Not while the notice waits for the student or for the connection.
    fn answer_comes_back_at(&self) -> Option<Instant> {
        let can_leave =
            self.away_since.is_none() && self.stuck.is_none() && self.connection.is_none();
        self.notice_since
            .filter(|_| can_leave && self.written.is_some())
            .map(|since| since + NOTICE)
    }

    fn time_passes(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        let (ends_at, reason) = self.ends_at();
        if now >= ends_at {
            self.keep_unsent();
            self.end(reason, now, outputs);
            return;
        }
        if self.answer_comes_back_at().is_some_and(|at| now >= at) {
            self.clear_page(outputs);
        }
        if self.gives_up_at().is_some_and(|at| now >= at) {
            outputs.push(Output::StopPartner);
            let problem = self.connection.clone().unwrap_or(NO_ANSWER);
            self.break_off(problem, now, outputs);
        }
        if self.tries_again_at().is_some_and(|at| now >= at) {
            self.send(now, outputs);
        }
    }

    fn end(&mut self, reason: EndReason, now: Instant, outputs: &mut Vec<Output>) {
        self.interrupt(outputs);
        if let Some(answer) = self.answer.take() {
            self.keep_heard_part(answer, outputs);
        }
        self.ended = true;
        outputs.push(Output::End(Ending {
            reason,
            questions: self.turns.len() - self.earlier_turns,
            lasted: now.duration_since(self.started),
            not_sent: mem::take(&mut self.not_sent),
            still_recognising: self.is_hearing()
                || self.interrupted.iter().any(|pause| pause.pending > 0),
        }));
    }

    fn show(&mut self, show: Show, outputs: &mut Vec<Output>) {
        if self.away_since.is_none() {
            outputs.push(Output::Show(show.clone()));
        }
        self.page = Some(show);
        self.notice_since = None;
    }

    /// Once is enough while it stands there.
    fn notify(&mut self, notice: Notice, outputs: &mut Vec<Output>) {
        let show = Show::Notice(notice);
        if self.page.as_ref() != Some(&show) {
            self.show(show, outputs);
        }
    }

    /// Takes a notice off the page that is not true any more.
    fn take_off(&mut self, notice: Notice, outputs: &mut Vec<Output>) {
        if self.page == Some(Show::Notice(notice)) {
            self.clear_page(outputs);
        }
    }

    /// Shows what stays on the page when nothing else has to be there.
    fn clear_page(&mut self, outputs: &mut Vec<Output>) {
        let show = self.what_stays().unwrap_or(Show::Nothing);
        self.show(show, outputs);
    }

    fn what_stays(&self) -> Option<Show> {
        match self.unanswered() {
            Some(answer) => Some(Show::Question(answer.question.text.clone())),
            None => self.written.clone().map(Show::Answer),
        }
    }

    fn keep_words(&mut self, words: &str) {
        let words = ending(words, true).unwrap_or(words).trim();
        if holds_words(words) && Command::read(words).is_none() {
            self.not_sent.push(words.to_string());
        }
    }

    fn keep_late(&mut self, text: &str, goes_on: bool) {
        let Some(pause) = self.interrupted.front_mut() else {
            return;
        };
        pause.pending = pause.pending.saturating_sub(1);
        let before = &mut pause.before;
        if is_echo(text, &pause.over) || !holds_words(text) {
            return;
        }
        let more = if goes_on {
            after_sent(text, before)
        } else {
            text
        };
        let together = format!("{before} {more}");
        let left = ending(&together, true);
        let shown = self.not_sent.last() == Some(before);
        *before = more.to_owned();
        if shown && (left.is_some() || Command::read(&together).is_some()) {
            self.not_sent.pop();
            self.keep_words(&together);
        } else if left != Some("") {
            self.keep_words(more);
        }
    }

    fn keep_unsent(&mut self) {
        let over = self.over.take();
        self.unsent.retain(|part| !is_echo(&part.text, &over));
        let mut left = joined(&self.unsent);
        self.unsent.clear();
        if let Some(answer) = &mut self.answer
            && let Some(words) = answer.restated.take()
        {
            let sent = last_spoken(&answer.said).unwrap_or_default();
            let more = after_sent(&words, sent);
            left = format!("{more} {left}").trim().to_string();
        }
        self.keep_words(&left);
    }

    fn leave(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        if self.over.is_none() {
            self.over = self.answer.as_ref().map(Answer::words_in_the_air);
        }
        self.stop_sound(outputs);
        self.away_since = Some(now);
        self.set_microphone(outputs);
        self.keep_unsent();
        // The page is cleared, and still it is known what has to come back.
        outputs.push(Output::Show(Show::Nothing));
        let comes_back = matches!(
            &self.page,
            Some(Show::Notice(notice))
                if self.stuck.as_ref() == Some(notice)
                    || self.connection.as_ref().is_some_and(|problem| notice.is_of(problem))
        );
        if !comes_back {
            self.page = None;
        }
    }

    fn show_page_again(&mut self, outputs: &mut Vec<Output>) {
        let show = match self.page.take() {
            Some(show @ Show::Notice(_)) => Some(show),
            _ => self.what_stays(),
        };
        if let Some(show) = show {
            self.show(show, outputs);
        }
    }

    fn set_microphone(&mut self, outputs: &mut Vec<Output>) {
        let microphone = self.speech && self.away_since.is_none() && self.stuck.is_none();
        if microphone != self.microphone {
            self.microphone = microphone;
            if !microphone && self.speech {
                let sent = self.unanswered().and_then(Answer::last_spoken);
                let before = last_spoken(&self.unsent).or(sent).unwrap_or_default();
                self.interrupted.push_back(Interrupted {
                    over: self.over.clone(),
                    before: before.to_owned(),
                    pending: self.clips.len(),
                });
            }
            self.clips.clear();
            // The loudspeaker closes with it. Both are opened anew, and tell anew
            // what is wrong.
            self.deaf = None;
            self.mute = None;
            outputs.push(Output::Microphone(microphone));
        }
    }

    fn trouble(&mut self, trouble: Trouble, now: Instant, outputs: &mut Vec<Output>) {
        if trouble == Trouble::SpeechProgramStopped {
            self.interrupted.clear();
            if !mem::take(&mut self.speech) {
                return;
            }
            self.stop_sound(outputs);
            self.set_microphone(outputs);
            self.deaf = Some(trouble);
        } else if !self.microphone {
            // It comes late, from devices that are closed.
            return;
        } else if matches!(trouble, Trouble::NoSpeaker | Trouble::NoVoice) {
            self.mute = Some(trouble);
            self.stop_sound(outputs);
        } else {
            self.deaf = Some(trouble);
            for clip in &mut self.clips {
                clip.holds = false;
            }
        }
        self.decide(now, outputs);
        // Afterwards, because an answer that is written from here on is shown now.
        let is_of_no_matter = self.mute == Some(trouble) && self.quiet;
        if !self.ended && self.stuck.is_none() && !is_of_no_matter {
            self.notify(trouble.notice(), outputs);
        }
    }

    fn set_quiet(&mut self, quiet: bool, now: Instant, outputs: &mut Vec<Output>) {
        if quiet {
            self.interrupt(outputs);
        }
        self.quiet = quiet;
        outputs.push(Output::Quiet(quiet));
        self.show_quiet(outputs);
        self.go_on(now, outputs);
    }

    fn show_quiet(&mut self, outputs: &mut Vec<Output>) {
        if self.stuck.is_some() {
            return;
        }
        let notice = if self.quiet {
            Notice::Quiet
        } else if self.deaf == Some(Trouble::SpeechProgramStopped) {
            Notice::SpeechProgramStopped
        } else if !self.speech {
            Notice::NeedsSpeechFiles
        } else {
            self.mute.map_or(Notice::Speaking, Trouble::notice)
        };
        self.show(Show::Notice(notice), outputs);
    }

    fn speech_started(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        if !self.microphone {
            return;
        }
        if !self.is_hearing() {
            self.over = self
                .answer
                .as_ref()
                .filter(|answer| answer.is_being_heard())
                .map(Answer::words_in_the_air);
        }
        self.clips.push_back(Clip {
            began: now,
            goes_on: false,
            holds: true,
        });
        let is_unanswered = self
            .unanswered()
            .is_some_and(|answer| !answer.question.typed);
        self.interrupt(outputs);
        if is_unanswered || !self.unsent.is_empty() {
            self.let_last_clip_go_on(outputs);
        }
    }

    fn let_last_clip_go_on(&mut self, outputs: &mut Vec<Output>) {
        if let Some(clip) = self.clips.back_mut()
            && !mem::replace(&mut clip.goes_on, true)
        {
            outputs.push(Output::GoesOn);
        }
    }

    fn heard(
        &mut self,
        text: &str,
        language: Language,
        goes_on: bool,
        now: Instant,
        outputs: &mut Vec<Output>,
    ) {
        if self.away_since.is_some() {
            return self.keep_late(text, goes_on);
        }
        let Some(clip) = self.clips.pop_front() else {
            return;
        };
        let text = text.trim();
        let part = last_spoken(&self.unsent).or_else(|| self.unanswered()?.last_spoken());
        let is_same =
            |before: &str| goes_on && letters_and_digits(text) == letters_and_digits(before);
        let is_new = holds_words(text) && !is_same(&self.last_text) && !part.is_some_and(is_same);
        let replaces = goes_on && self.last_text_counts && part.is_some();
        if !text.is_empty() {
            self.last_text = text.to_string();
            self.last_text_counts = replaces || is_new;
        }
        if is_new && is_echo(text, &self.over) {
            // An echo can complete a request to stop, but is never a question.
            self.add_text(text.to_string(), false);
            self.last_text_counts = false;
        } else if is_new {
            self.language = language;
            self.last_words_at = now;
            if !clip.holds {
                self.interrupt(outputs);
            }
            self.add_text(text.to_string(), replaces);
            if self.is_hearing() {
                self.show_unsent(outputs);
                // Only now, because after a cough it would go on from a question
                // that was answered long ago.
                self.let_last_clip_go_on(outputs);
            }
        }
        self.decide(now, outputs);
    }

    fn add_text(&mut self, text: String, replaces: bool) {
        let last = self.unsent.iter_mut().rfind(|said| !said.typed);
        match (last, &mut self.answer) {
            (Some(last), _) if replaces => last.text = text,
            (None, Some(answer)) if replaces => answer.restated = Some(text),
            _ => self.unsent.push(Said { text, typed: false }),
        }
    }

    /// Does what the student said, once all of it is known.
    fn decide(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        if self.is_hearing() {
            return;
        }
        let over = self.over.take();
        if over.is_some() {
            // A request to stop may cross clips. Only drop echoes outside it.
            let all = joined(&self.unsent);
            let mut left = ending(&all, false).unwrap_or(&all).len();
            self.unsent.retain_mut(|part| {
                let prefix = left.min(part.text.len());
                left = left.saturating_sub(part.text.len() + 1);
                if is_echo(&part.text, &over) {
                    part.text.drain(..prefix);
                }
                !part.text.is_empty()
            });
        }
        let unanswered = self.unanswered();
        let restated = unanswered.and_then(|answer| answer.restated.as_deref());
        let parts = self.unsent.iter().map(|part| part.text.as_str());
        let spoken: Vec<_> = restated.into_iter().chain(parts).collect();
        let spoken = spoken.join(" ");
        if let Some(before) = ending(&spoken, over.is_none()) {
            let left = match unanswered {
                Some(answer) if !answer.is_known => {
                    let waiting = match answer.said.as_slice() {
                        [before @ .., _] if restated.is_some() => joined(before),
                        all => joined(all),
                    };
                    format!("{waiting} {before}").trim().to_string()
                }
                Some(answer) if restated.is_some() => {
                    let sent = last_spoken(&answer.said).unwrap_or_default();
                    after_sent(before, sent).to_string()
                }
                _ => before.to_string(),
            };
            if holds_words(&left) {
                self.not_sent.push(left);
            }
            self.end(EndReason::Asked, now, outputs);
            return;
        }
        let command = match restated {
            None => Command::read(&spoken),
            Some(text) if self.unsent.is_empty() => {
                let question = unanswered.and_then(|answer| last_spoken(&answer.said));
                Command::read_after(question.unwrap_or_default(), text)
            }
            Some(_) => None,
        };
        let echo = is_echo(&spoken, &over);
        if command.is_some() || echo {
            if !mem::take(&mut self.unsent).is_empty() {
                self.last_text_counts = false;
            }
            if let Some(answer) = &mut self.answer {
                answer.restated = None;
            }
            // The first half of a command may stand there as a question.
            if matches!(self.page, Some(Show::Question(_))) && self.page != self.what_stays() {
                self.clear_page(outputs);
            }
            if let Some(command) = command.filter(|_| !echo) {
                self.obey(command, now, outputs);
            } else {
                self.go_on(now, outputs);
            }
        } else if restated.is_some() || !self.unsent.is_empty() {
            self.ask(now, outputs);
        } else {
            self.go_on(now, outputs);
        }
    }

    fn obey(&mut self, command: Command, now: Instant, outputs: &mut Vec<Output>) {
        match command {
            Command::Quiet(quiet) if quiet != self.quiet => self.set_quiet(quiet, now, outputs),
            Command::Quiet(_) => {
                self.show_quiet(outputs);
                self.go_on(now, outputs);
            }
            Command::Stop => self.stop(now, outputs),
            Command::Language(language) => {
                if language != self.language {
                    self.language = language;
                    outputs.push(Output::Listen(language));
                }
                self.notify(Notice::Listening(language), outputs);
                self.go_on(now, outputs);
            }
        }
    }

    fn show_unsent(&mut self, outputs: &mut Vec<Output>) {
        let mut said = self.unanswered().map_or_else(Vec::new, Answer::said_so_far);
        said.extend_from_slice(&self.unsent);
        said.retain(|part| !is_echo(&part.text, &self.over));
        self.show(Show::Question(joined(&said)), outputs);
    }

    /// The last question, when nothing was heard of its answer. What is said now
    /// goes on from it.
    fn unanswered(&self) -> Option<&Answer> {
        self.answer
            .as_ref()
            .filter(|answer| answer.heard_part().is_empty())
    }

    fn ask(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        self.connection = None;
        self.pending = None;
        self.make_question(outputs);
        self.send(now, outputs);
    }

    /// Makes one question of all that was said since the last one was answered.
    fn make_question(&mut self, outputs: &mut Vec<Output>) {
        let mut said = mem::take(&mut self.unsent);
        said.retain(|part| part.typed || !is_echo(&part.text, &self.over));
        let mut heard = self.heard_before.take();
        let mut replaces = false;
        if let Some(unanswered) = self.unanswered() {
            said.splice(0..0, unanswered.said_so_far());
            heard = unanswered.question.heard.clone();
            replaces = unanswered.is_known;
        }
        if let Some(part) = self.stop_answer(outputs) {
            heard = Some(part);
        }
        let question = Question {
            text: joined(&said),
            typed: said.iter().any(|said| said.typed),
            replaces,
            heard,
        };
        if question.typed {
            self.written = None;
        }
        // After `Keep`, which lets the words on the page leave after a while.
        self.show(Show::Question(question.text.clone()), outputs);
        self.answer = Some(Answer::new(question, said));
    }

    /// The note may still be loading when the talk gives out an Ask.
    pub fn sent(&mut self, turn: TurnId) {
        if let Some(answer) = &mut self.answer
            && answer.turn == turn
        {
            answer.is_known = true;
            if !self.not_sent.is_empty() {
                let sent = words(&answer.question.text);
                self.not_sent.retain(|part| {
                    let part = words(part);
                    part.is_empty() || !sent.windows(part.len()).any(|said| said == part)
                });
            }
        }
    }

    /// Opens a session if there is none, and asks the question if one waits.
    fn send(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        self.retry_at = None;
        self.open_session(outputs);
        if let Some(answer) = &mut self.answer
            && answer.progress == Progress::Unasked
        {
            self.last_turn += 1;
            answer.turn = TurnId(self.last_turn);
            answer.progress = Progress::Running { since: now };
            answer.reply = Reply::new();
            outputs.push(Output::Ask {
                turn: answer.turn,
                question: answer.question.clone(),
            });
        }
    }

    fn open_session(&mut self, outputs: &mut Vec<Output>) {
        if mem::replace(&mut self.session_is_open, true) {
            return;
        }
        outputs.push(Output::Open);
        self.session_has_answered = false;
        if let Some(answer) = &mut self.answer {
            // The new session has not heard of the question before.
            answer.is_known = false;
            answer.question.replaces = false;
        }
    }

    fn get_unstuck(&mut self, outputs: &mut Vec<Output>) {
        if let Some(notice) = self.stuck.take() {
            self.open_session(outputs);
            self.set_microphone(outputs);
            self.take_off(notice, outputs);
        }
    }

    fn stop(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        self.interrupt(outputs);
        if self.answer.is_none() {
            return;
        }
        let is_kept = self.unanswered().is_none();
        self.heard_before = self.stop_answer(outputs);
        if !self.unsent.is_empty() {
            self.show_unsent(outputs);
        } else if !is_kept {
            // Without a `Keep` nothing else would take the words off the page.
            self.clear_page(outputs);
        }
        if self.session_is_open {
            self.connection = None;
            self.retry_at = None;
        }
        if let Some(problem) = self.pending.take() {
            self.meet(problem, is_kept, now, outputs);
        }
    }

    /// Takes back what the voice was given. The sentence that sounded is not
    /// finished, so it can be said again. Gives whether one sounded.
    fn stop_sound(&mut self, outputs: &mut Vec<Output>) -> bool {
        let Some(answer) = &mut self.answer else {
            return false;
        };
        if answer.given_to_voice.is_empty() {
            return false;
        }
        answer.given_to_voice.clear();
        outputs.push(Output::StopSound);
        mem::take(&mut answer.sounds)
    }

    /// Stops the sound because the student does something.
    fn interrupt(&mut self, outputs: &mut Vec<Output>) {
        if self.stop_sound(outputs)
            && let Some(answer) = &mut self.answer
        {
            answer.interruptions += 1;
            if let Some(sentence) = answer.sentences.get(answer.finished) {
                let cut = sentence.heard(answer.reached);
                self.show(Show::Cut(cut), outputs);
            }
        }
    }

    /// Ends the answer before its end. Gives what was heard of it, if that was a
    /// part and not all or nothing.
    fn stop_answer(&mut self, outputs: &mut Vec<Output>) -> Option<String> {
        let answer = self.answer.take()?;
        if answer.is_running() {
            outputs.push(Output::StopPartner);
        }
        self.keep_heard_part(answer, outputs)
    }

    fn keep_heard_part(&mut self, answer: Answer, outputs: &mut Vec<Output>) -> Option<String> {
        let heard = answer.heard_part();
        if heard.is_empty() {
            return None;
        }
        // Somebody may speak on the last syllable.
        let cut = answer.progress != Progress::Complete || heard != answer.sentences;
        let text = spoken_together(&heard);
        self.keep(answer.question, heard, cut, outputs);
        cut.then_some(text)
    }

    fn partner(&mut self, event: PartnerEvent, now: Instant, outputs: &mut Vec<Output>) {
        // What still comes from a session that is over does not matter.
        if !self.session_is_open {
            return;
        }
        match event {
            PartnerEvent::Ready => self.connected(outputs),
            PartnerEvent::Text { turn, text } => {
                self.read(turn, |reply| reply.push(&text), false, now, outputs)
            }
            PartnerEvent::Done { turn } => self.read(turn, Reply::finish, true, now, outputs),
            PartnerEvent::Waiting { turn, problem } => {
                if turn.is_some() && !self.is_running(turn) {
                    return;
                }
                if let Some(answer) = &mut self.answer {
                    if answer.is_running() {
                        answer.progress = Progress::Running { since: now };
                    }
                    if answer.is_being_heard() {
                        return;
                    }
                }
                self.connection = Some(problem.clone());
                self.notify(Notice::of(problem, self.is_asked()), outputs);
            }
            PartnerEvent::Failed { turn, problem } => {
                if turn.is_some() && !self.is_running(turn) {
                    return;
                }
                if turn.is_none() {
                    self.session_is_open = false;
                }
                if problem == Problem::Stopped {
                    self.session_is_open = false;
                    let before = self.last_stop.replace(now);
                    self.stopped_twice =
                        before.is_some_and(|before| now.duration_since(before) < RESTART);
                }
                self.break_off(problem, now, outputs);
            }
        }
    }

    fn is_running(&self, turn: Option<TurnId>) -> bool {
        self.answer
            .as_ref()
            .is_some_and(|answer| answer.is_running() && Some(answer.turn) == turn)
    }

    fn connected(&mut self, outputs: &mut Vec<Output>) {
        if let Some(problem) = self.connection.take() {
            self.take_off_news_of(&problem, outputs);
        }
    }

    fn take_off_news_of(&mut self, problem: &Problem, outputs: &mut Vec<Output>) {
        if matches!(&self.page, Some(Show::Notice(notice)) if notice.is_of(problem)) {
            self.clear_page(outputs);
        }
    }

    /// Whether the student waits for an answer.
    pub fn is_asked(&self) -> bool {
        self.answer.is_some() || !self.unsent.is_empty()
    }

    /// No more will come of the answer. What has come is still said.
    fn break_off(&mut self, problem: Problem, now: Instant, outputs: &mut Vec<Output>) {
        match &mut self.answer {
            Some(answer) if answer.progress != Progress::Unasked => {
                if answer.is_running() {
                    answer.progress = Progress::Broken;
                }
                self.pending = Some(problem);
                self.go_on(now, outputs);
            }
            _ => self.meet(problem, false, now, outputs),
        }
    }

    /// Does what can be done about a problem. A question that waits is asked again
    /// if that can help. When a part of the answer has come, no question waits, and
    /// the page may say already that it broke off.
    fn meet(
        &mut self,
        mut problem: Problem,
        broke_off: bool,
        now: Instant,
        outputs: &mut Vec<Output>,
    ) {
        if problem == Problem::Offline && self.answer.is_none() && self.session_is_open {
            problem = NO_ANSWER;
        }
        let notice = Notice::of(problem.clone(), self.is_asked());
        let connection = self.connection.take();
        self.retry_at = None;
        match &problem {
            Problem::NotInstalled | Problem::SignedOut | Problem::Unavailable(_) => {
                let is_restated = self
                    .unanswered()
                    .is_some_and(|answer| answer.restated.is_some());
                if is_restated || !self.unsent.is_empty() {
                    self.make_question(outputs);
                }
                self.session_is_open = false;
                self.stuck = Some(notice.clone());
                self.set_microphone(outputs);
            }
            Problem::Offline => {
                self.connection = Some(Problem::Offline);
                self.retry_at = Some(now + RETRY);
            }
            Problem::Stopped | Problem::TooLong if self.can_begin_anew(&problem) => {
                if let Some(problem) = connection {
                    self.take_off_news_of(&problem, outputs);
                }
                self.session_is_open = false;
                self.open_session(outputs);
                if self.is_hearing() {
                    // Whoever is speaking may well go on from the question.
                    self.retry_at = Some(now);
                } else {
                    self.send(now, outputs);
                }
                return;
            }
            Problem::Stopped | Problem::TooOld | Problem::Unusable => {
                let reason = if problem == Problem::Stopped {
                    EndReason::ClaudeStopped
                } else {
                    EndReason::ClaudeUnusable
                };
                self.notify(notice, outputs);
                self.keep_unsent();
                self.end(reason, now, outputs);
                return;
            }
            Problem::Busy | Problem::Limit { .. } | Problem::TooLong | Problem::Other(_) => {
                self.session_is_open &= problem != Problem::TooLong;
                if let Some(answer) = self.answer.take() {
                    self.heard_before = answer.question.heard;
                }
                if broke_off && matches!(problem, Problem::TooLong | Problem::Other(_)) {
                    return;
                }
            }
        }
        self.notify(notice, outputs);
    }

    /// Whether a new session can help. One that has answered was full of the talk,
    /// and a new one is told only of the end of it.
    fn can_begin_anew(&self, problem: &Problem) -> bool {
        match problem {
            Problem::Stopped => !self.stopped_twice,
            Problem::TooLong => self.session_has_answered && self.answer.is_some(),
            _ => false,
        }
    }

    fn read(
        &mut self,
        turn: TurnId,
        read: impl FnOnce(&mut Reply) -> Vec<Part>,
        done: bool,
        now: Instant,
        outputs: &mut Vec<Output>,
    ) {
        if !self.is_running(Some(turn)) {
            return;
        }
        self.connected(outputs);
        let Some(answer) = &mut self.answer else {
            return;
        };
        answer.progress = if done {
            Progress::Complete
        } else {
            Progress::Running { since: now }
        };
        for part in read(&mut answer.reply) {
            match part {
                Part::NotForMe => answer.not_for_me = true,
                Part::Sentence(sentence) => {
                    self.written = None;
                    answer.sentences.push(sentence);
                }
            }
        }
        self.session_has_answered |= done;
        self.go_on(now, outputs);
    }

    /// Does all that can be done with the answer now: say what has come, write it,
    /// or bring it to its end.
    fn go_on(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        let speaks = self.speaks();
        let is_hearing = self.is_hearing();
        let Some(answer) = &mut self.answer else {
            return;
        };
        answer.written |= !speaks && !answer.sentences.is_empty();
        let has_come = !answer.sentences.is_empty() || answer.not_for_me;
        let is_lost = answer.progress == Progress::Broken && !has_come;
        // Nobody has to be there for a question to be asked again.
        if is_hearing || self.away_since.is_some() && !is_lost {
            return;
        }
        if !answer.written {
            self.give_to_voice(outputs);
        }
        let Some(mut answer) = self.answer.take_if(|answer| answer.is_over()) else {
            return;
        };
        let mut broke_off = false;
        if is_lost {
            answer.progress = Progress::Unasked;
            self.answer = Some(answer);
        } else if answer.not_for_me && !answer.question.typed {
            self.clear_page(outputs);
        } else if answer.sentences.is_empty() {
            self.show(Show::Notice(Notice::NoAnswer), outputs);
        } else {
            broke_off = answer.progress != Progress::Complete;
            if answer.written {
                let mut places = answer
                    .sentences
                    .iter()
                    .filter_map(|sentence| sentence.at.clone());
                outputs.extend(places.next().map(Output::MoveLine));
                let written = WrittenAnswer {
                    question: answer.question.text.clone(),
                    sentences: answer.sentences.clone(),
                    broke_off,
                };
                self.written = Some(written.clone());
                self.show(Show::Answer(written), outputs);
            } else if broke_off && let Some(last) = answer.sentences.last() {
                self.show(Show::BrokenOff(last.clone()), outputs);
            }
            if broke_off {
                self.heard_before = Some(spoken_together(&answer.sentences));
            }
            self.keep(answer.question, answer.sentences, broke_off, outputs);
        }
        if let Some(problem) = self.pending.take() {
            self.meet(problem, broke_off, now, outputs);
        }
    }

    fn give_to_voice(&mut self, outputs: &mut Vec<Output>) {
        while let Some(answer) = &mut self.answer
            && let Some(sentence) = answer
                .sentences
                .get(answer.finished + answer.given_to_voice.len())
        {
            let is_next = answer.given_to_voice.is_empty();
            // Said again once. A second time would keep a noisy room waiting.
            let was_said_again = is_next && answer.interruptions > 1;
            if sentence.pieces.is_empty() || was_said_again {
                if !is_next {
                    return;
                }
                self.show_next(outputs);
                if let Some(answer) = &mut self.answer {
                    answer.finish_next();
                }
                continue;
            }
            self.last_sentence += 1;
            let id = SentenceId(self.last_sentence);
            answer.given_to_voice.push_back(id);
            outputs.push(Output::Say {
                id,
                sentence: sentence.clone(),
                language: language_of(&sentence.spoken()).unwrap_or(self.language),
            });
        }
    }

    fn show_next(&mut self, outputs: &mut Vec<Output>) {
        let next = self
            .answer
            .as_ref()
            .and_then(|answer| answer.sentences.get(answer.finished))
            .cloned();
        if let Some(sentence) = next {
            outputs.extend(sentence.at.clone().map(Output::MoveLine));
            self.show(Show::Sentence(sentence), outputs);
        }
    }

    fn keep(
        &mut self,
        question: Question,
        answer: Vec<Sentence>,
        cut: bool,
        outputs: &mut Vec<Output>,
    ) {
        let turn = Turn {
            question: question.text,
            typed: question.typed,
            answer,
            cut,
        };
        self.turns.push(turn.clone());
        outputs.push(Output::Keep(turn));
    }

    /// The answer whose next sentence went to the voice as `id`.
    fn answer_saying(&mut self, id: SentenceId) -> Option<&mut Answer> {
        self.answer
            .as_mut()
            .filter(|answer| answer.given_to_voice.front() == Some(&id))
    }

    fn sound_reached(&mut self, id: SentenceId, spoken: usize, outputs: &mut Vec<Output>) {
        let Some(answer) = self.answer_saying(id) else {
            return;
        };
        answer.reached = answer.reached.max(spoken);
        if !mem::replace(&mut answer.sounds, true) {
            self.show_next(outputs);
        }
    }

    fn sound_finished(&mut self, id: SentenceId, now: Instant, outputs: &mut Vec<Output>) {
        let Some(answer) = self.answer_saying(id) else {
            return;
        };
        answer.given_to_voice.pop_front();
        // A sentence that the voice failed to say ends without a beginning.
        if !answer.sounds {
            self.show_next(outputs);
        }
        if let Some(answer) = &mut self.answer {
            answer.finish_next();
        }
        self.last_words_at = now;
        self.go_on(now, outputs);
    }
}

impl Trouble {
    fn notice(self) -> Notice {
        match self {
            Self::NoMicrophone => Notice::NoMicrophone,
            Self::MicrophoneBusy => Notice::MicrophoneBusy,
            Self::MicrophoneRefused => Notice::MicrophoneRefused,
            Self::NoSoundArriving => Notice::NoSoundArriving,
            Self::NoSpeaker => Notice::NoSpeaker,
            Self::NoVoice => Notice::NoVoice,
            Self::SpeechProgramStopped => Notice::SpeechProgramStopped,
        }
    }
}

impl Notice {
    /// `is_asked` when a question waits.
    fn of(problem: Problem, is_asked: bool) -> Self {
        match problem {
            Problem::NotInstalled => Self::NotInstalled,
            Problem::SignedOut => Self::SignIn,
            Problem::Unavailable(message) => Self::Unavailable(message),
            Problem::Offline => Self::Offline {
                asks_later: is_asked,
            },
            Problem::Busy => Self::Busy,
            Problem::Limit { until } => Self::Limit { until },
            Problem::TooLong => Self::TooLong,
            Problem::Stopped => Self::ClaudeStopped,
            Problem::TooOld | Problem::Unusable => Self::ClaudeUnusable,
            Problem::Other(_) if is_asked => Self::NoAnswer,
            Problem::Other(_) => Self::NotReached,
        }
    }

    /// Also when it was told before there was a question.
    fn is_of(&self, problem: &Problem) -> bool {
        [true, false]
            .into_iter()
            .any(|is_asked| *self == Self::of(problem.clone(), is_asked))
    }
}

fn holds_words(text: &str) -> bool {
    text.contains(char::is_alphanumeric)
}

/// Keep the byte positions in the original speech for the words left on screen.
fn spoken_words(text: &str) -> impl Iterator<Item = (usize, String)> + '_ {
    let separator = |c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '’');
    let mut rest = text;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
        let start = text.len() - rest.len();
        let (word, more) = rest.split_at(rest.find(separator).unwrap_or(rest.len()));
        rest = more;
        let word = word.trim_end_matches(['\'', '’']);
        (!word.is_empty()).then(|| {
            let word = word.to_lowercase().replace('’', "'");
            // Read as the long word. The text keeps what was said.
            let word = if word == "mic" {
                "microphone".into()
            } else {
                word
            };
            (start, word)
        })
    })
}

fn words(text: &str) -> Vec<String> {
    spoken_words(text).map(|(_, word)| word).collect()
}

fn after_sent<'a>(mut text: &'a str, sent: &str) -> &'a str {
    let mut previous = spoken_words(sent);
    while !text.is_empty() {
        let end = crate::reply::sentence_end(text, false).unwrap_or(text.len());
        let mut sentence = spoken_words(&text[..end]);
        if sentence.any(|(_, word)| previous.next().is_none_or(|(_, sent)| sent != word)) {
            break;
        }
        text = text[end..].trim_start();
    }
    text
}

/// Whether `verb` can stand before the subject of a question. All that end in "n't" can.
fn is_helping(verb: &str) -> bool {
    let plain = [
        "do", "does", "did", "can", "could", "would", "will", "should",
    ];
    verb.ends_with("n't") || plain.contains(&verb)
}

/// A recogniser can turn a pause into a comma, a question mark or nothing.
/// In doubt, close the microphone and leave the earlier words on screen.
fn ending(text: &str, may_be_goodbye: bool) -> Option<&str> {
    let tokens = spoken_words(text).collect::<Vec<_>>();
    let words: Vec<_> = tokens.iter().map(|(_, word)| word.as_str()).collect();
    let mut said = words.as_slice();
    let mut goodbye = false;
    loop {
        said = match said {
            [
                rest @ ..,
                "please" | "ok" | "okay" | "thanks" | "claude" | "now" | "merci" | "maintenant",
            ]
            | [rest @ .., "thank", "you"]
            | [rest @ .., "s'il", "te", "plaît"] => rest,
            [rest @ .., "thanks", "that's", "it"]
            | [rest @ .., "thank", "you", "that's", "it"]
            | [rest @ .., "good", "bye"]
            | [rest @ .., "goodbye" | "bye"]
            | [rest @ .., "that", "is", "all"]
            | [rest @ .., "that's", "all"]
            | [rest @ .., "we", "are", "done"]
            | [rest @ .., "we're", "done"]
            | [rest @ .., "au", "revoir"]
            | [rest @ .., "c'est", "tout"] => {
                goodbye = true;
                rest
            }
            // Alone it ends nothing, but it can follow the request.
            [rest @ .., "that's", "it"] if !rest.is_empty() => rest,
            _ => break,
        };
    }
    let mut before = match said {
        [rest @ .., "stop", "listening"]
        | [rest @ .., "stop", "listening" | "talking", "to", "me"]
        | [rest @ .., "stop" | "end", "the", "talk" | "conversation"]
        | [rest @ .., "end", "this", "talk"]
        | [rest @ .., "end", "talk"]
        | [rest @ .., "exit" | "leave", "speak" | "voice", "mode"]
        | [rest @ .., "turn", "off", "the" | "your", "microphone"]
        | [rest @ .., "turn", "the" | "your", "microphone", "off"]
        | [rest @ .., "arrête", "d'écouter"]
        | [rest @ .., "arrête", "de", "m'écouter"]
        | [rest @ .., "microphone", "off"] => rest,
        [] if goodbye && may_be_goodbye => return Some(""),
        _ => return None,
    };
    let question = |word: &str| matches!(word, "how" | "why" | "when");
    match before {
        [.., "do", "not"] | [.., "don't" | "never"] => return None,
        [.., how, "to"] if question(how) => return None,
        [.., how, "is" | "was", "the" | "my" | "your"] if question(how) => return None,
        [.., how, verb, _] | [.., how, verb, "the" | "a" | "my" | "your", _]
            if question(how) && is_helping(verb) =>
        {
            return None;
        }
        _ => {}
    }
    while let [rest @ .., "please" | "claude" | "now" | "maintenant"]
    | [rest @ .., "can" | "could" | "would" | "will", "you"] = before
    {
        before = rest;
    }
    Some(text[..tokens.get(before.len())?.0].trim())
}

/// Whether the microphone only heard our own voice. One or two words are more
/// likely to be the student's, who may well repeat what was just said.
fn is_echo(text: &str, over: &Option<Vec<String>>) -> bool {
    over.as_ref().is_some_and(|over| {
        let words = words(text);
        words.len() >= 3 && over.windows(words.len()).any(|said| said == words)
    })
}

/// To compare two texts of the same sound, whose punctuation can differ.
fn letters_and_digits(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect()
}

fn last_sentence(text: &str) -> &str {
    let ends = ['.', '!', '?', '…'];
    let end = text
        .trim_end_matches(|character: char| ends.contains(&character) || character.is_whitespace())
        .len();
    let start = text.get(..end).and_then(|text| text.rfind(ends));
    start
        .and_then(|start| text.get(start..))
        .map_or(text, |text| text.trim_start_matches(ends))
}

fn joined(said: &[Said]) -> String {
    let texts: Vec<_> = said.iter().map(|said| said.text.as_str()).collect();
    texts.join(" ")
}

/// The end of a talk as text, for the session that goes on with it.
pub fn earlier_text(turns: &[Turn]) -> Option<String> {
    let first = turns.len().saturating_sub(EARLIER_TURNS);
    let lines: Vec<String> = turns
        .get(first..)?
        .iter()
        .map(|turn| {
            let answer = spoken_together(&turn.answer);
            let you = if turn.cut { "You, interrupted" } else { "You" };
            format!("Student: {}\n{you}: {answer}", turn.question)
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn spoken_together(sentences: &[Sentence]) -> String {
    sentences
        .iter()
        .map(|sentence| match &sentence.write {
            Some(formula) if sentence.pieces.is_empty() => format!("${formula}$"),
            _ => sentence.spoken(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests;
