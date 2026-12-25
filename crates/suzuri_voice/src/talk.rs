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
    /// What was heard since the last question went out.
    unsent: Vec<Said>,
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
    /// The words of the last two sentences, when it began while one sounded.
    over: Vec<String>,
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
            unsent: Vec::new(),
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
            Input::End => self.end(EndReason::Asked, now, outputs),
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

    fn leave(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        self.stop_sound(outputs);
        self.away_since = Some(now);
        self.set_microphone(outputs);
        self.unsent.clear();
        if let Some(answer) = &mut self.answer {
            answer.restated = None;
        }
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

    /// Opens or closes the microphone, if that has to change. Closing it makes the
    /// speech program forget the clips.
    fn set_microphone(&mut self, outputs: &mut Vec<Output>) {
        let microphone = self.speech && self.away_since.is_none() && self.stuck.is_none();
        if microphone != self.microphone {
            self.microphone = microphone;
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
        let over = self.answer.as_ref().map(Answer::words_in_the_air);
        self.clips.push_back(Clip {
            began: now,
            over: over.unwrap_or_default(),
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
        let Some(clip) = self.clips.pop_front() else {
            return;
        };
        let text = text.trim();
        let before = if goes_on { self.last_text.as_str() } else { "" };
        let words = words(text);
        let new_words = words
            .strip_prefix(self::words(before).as_slice())
            .unwrap_or(&words);
        let part = last_spoken(&self.unsent).or_else(|| self.unanswered()?.last_spoken());
        let is_same =
            |before: &str| goes_on && letters_and_digits(text) == letters_and_digits(before);
        let is_new = !new_words.is_empty()
            && !is_same(before)
            && !part.is_some_and(is_same)
            && !is_echo(new_words, &clip.over);
        let replaces = goes_on && self.last_text_counts && part.is_some();
        if !text.is_empty() {
            self.last_text = text.to_string();
            self.last_text_counts = replaces || is_new;
        }
        if is_new {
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
        let unanswered = self.unanswered();
        let restated = unanswered.and_then(|answer| answer.restated.as_deref());
        let command = match restated {
            None => Command::read(&joined(&self.unsent)),
            Some(text) if self.unsent.is_empty() => {
                let question = unanswered.and_then(|answer| last_spoken(&answer.said));
                Command::read_after(question.unwrap_or_default(), text)
            }
            Some(_) => None,
        };
        if let Some(command) = command {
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
            self.obey(command, now, outputs);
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
        let mut said = self
            .unanswered()
            .map(Answer::said_so_far)
            .unwrap_or_default();
        said.extend_from_slice(&self.unsent);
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

    /// Opens a session if there is none, and asks the question if one waits.
    fn send(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        self.retry_at = None;
        self.open_session(outputs);
        if let Some(answer) = &mut self.answer
            && answer.progress == Progress::Unasked
        {
            self.last_turn += 1;
            answer.turn = TurnId(self.last_turn);
            answer.is_known = true;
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

/// In small letters and without punctuation, because the recogniser is free with both.
fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('’', "'")
        .split(|character: char| !character.is_alphanumeric() && character != '\'')
        .filter(|word| holds_words(word))
        .map(str::to_string)
        .collect()
}

/// Whether the microphone only heard our own voice. One or two words are more
/// likely to be the student's, who may well repeat what was just said.
fn is_echo(words: &[String], over: &[String]) -> bool {
    words.len() >= 3 && over.windows(words.len()).any(|said| said == words)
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
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rand::{Rng as _, SeedableRng as _, rngs::StdRng};

    /// What has to be true whatever happens. Every test looks at it.
    #[derive(Debug, Default)]
    struct Promises {
        inputs: Vec<String>,
        away: bool,
        quiet: bool,
        ended: bool,
        microphone: bool,
        session_is_open: bool,
        /// Something failed since the last `Open`.
        may_open: bool,
        /// There are new words since the last `Ask`, or something failed.
        may_ask: bool,
        last_asked: String,
        last_turn: u64,
        last_sentence: u64,
        page: Option<Show>,
        /// The answer to the last question was written.
        is_written: bool,
    }

    impl Promises {
        fn expect(&mut self, input: &Input) {
            self.inputs.push(format!("{input:?}"));
            match input {
                Input::NoteLeft => self.away = true,
                Input::NoteBack => self.away = false,
                Input::Typed(_) => self.may_ask = true,
                Input::Heard { text, goes_on, .. } => {
                    let asked = letters_and_digits(&self.last_asked);
                    let is_a_cough = *goes_on && letters_and_digits(text) == asked;
                    self.may_ask |= holds_words(text) && !is_a_cough;
                }
                Input::Partner(PartnerEvent::Failed { turn, .. }) => {
                    self.may_ask = true;
                    self.may_open = true;
                    self.session_is_open &= turn.is_some();
                }
                _ => {}
            }
        }

        fn check(&mut self, input: Option<&Input>, outputs: &[Output], talk: &Talk, now: Instant) {
            let lines: Vec<_> = outputs.iter().map(line).collect();
            let story = format!("{:#?} gave {lines:?}", self.inputs);
            assert!(outputs.is_empty() || !self.ended, "after the end: {story}");
            for output in outputs {
                assert!(!self.ended, "the end is not the last: {story}");
                match output {
                    Output::Open => {
                        let may_open = mem::take(&mut self.may_open) || input.is_none();
                        assert!(may_open, "opened without need: {story}");
                        self.session_is_open = true;
                    }
                    Output::Ask { turn, question } => {
                        assert!(self.session_is_open, "nobody to ask: {story}");
                        assert!(mem::take(&mut self.may_ask), "asked twice: {story}");
                        assert!(turn.0 > self.last_turn, "an old turn: {story}");
                        self.last_turn = turn.0;
                        self.last_asked.clone_from(&question.text);
                        self.is_written = false;
                    }
                    // The answer did not come in time.
                    Output::StopPartner if input == Some(&Input::Tick) => self.may_ask = true,
                    Output::Microphone(on) => {
                        assert!(input.is_none() || *on != self.microphone, "again: {story}");
                        assert!(!on || !self.away, "it hears the student away: {story}");
                        self.microphone = *on;
                    }
                    Output::Say { id, .. } => {
                        assert!(!self.away && !self.quiet, "not silent: {story}");
                        assert!(id.0 > self.last_sentence, "an old sentence: {story}");
                        self.last_sentence = id.0;
                    }
                    Output::Show(_) | Output::MoveLine(_) => {
                        assert!(
                            !self.away || input == Some(&Input::NoteLeft),
                            "shown to nobody: {story}"
                        );
                        if let Output::Show(show) = output {
                            self.is_written |= matches!(show, Show::Answer(_));
                            self.page = Some(show.clone());
                        }
                    }
                    Output::Quiet(quiet) => self.quiet = *quiet,
                    Output::End(_) => self.ended = true,
                    _ => {}
                }
            }
            match talk.next_wake() {
                Some(wake) => assert!(wake > now && !self.ended, "it wakes too late: {story}"),
                None => assert!(self.ended, "it never wakes: {story}"),
            }
            assert_eq!(talk.state() == State::Ended, self.ended, "{story}");
            assert_eq!(
                talk.state() == State::Away,
                self.away && !self.ended,
                "{story}"
            );
            if !self.ended && !self.away {
                self.check_page(talk, now, &story);
            }
        }

        fn check_page(&self, talk: &Talk, now: Instant, story: &str) {
            let Some(page) = &self.page else {
                return;
            };
            if let Show::Notice(notice) = page {
                let is_true = match notice {
                    Notice::Offline { .. } => talk.connection == Some(Problem::Offline),
                    Notice::NotInstalled | Notice::SignIn | Notice::Unavailable(_) => {
                        talk.stuck.as_ref() == Some(notice)
                    }
                    Notice::NoMicrophone
                    | Notice::MicrophoneBusy
                    | Notice::MicrophoneRefused
                    | Notice::NoSoundArriving => {
                        talk.deaf.map(Trouble::notice).as_ref() == Some(notice)
                    }
                    Notice::NoSpeaker | Notice::NoVoice => {
                        talk.mute.map(Trouble::notice).as_ref() == Some(notice)
                    }
                    Notice::SpeechProgramStopped | Notice::NeedsSpeechFiles => !talk.speech,
                    _ => true,
                };
                assert!(is_true, "{notice:?} is not true: {story}");
            }
            let can_be_read = self.is_written
                && talk.stuck.is_none()
                && talk.connection.is_none()
                && talk.state() != State::Hearing;
            if can_be_read {
                let comes_back = matches!(page, Show::Notice(_))
                    && talk
                        .next_wake()
                        .is_some_and(|wake| wake <= now + Duration::from_secs(6));
                assert!(
                    matches!(page, Show::Answer(_)) || comes_back,
                    "the written answer is lost: {story}"
                );
            }
        }
    }

    /// Plays a talk. Every step gives what it led to as short lines.
    struct Script {
        talk: Talk,
        now: Instant,
        /// What the player has to say.
        to_say: VecDeque<SentenceId>,
        promises: Promises,
    }

    impl Script {
        fn start(options: TalkOptions) -> (Self, Vec<String>) {
            let now = Instant::now();
            let mut promises = Promises {
                quiet: options.quiet,
                ..Default::default()
            };
            let (talk, outputs) = Talk::start(options, now);
            promises.check(None, &outputs, &talk, now);
            let mut script = Self {
                talk,
                now,
                to_say: VecDeque::new(),
                promises,
            };
            let lines = script.lines(outputs);
            (script, lines)
        }

        fn new() -> Self {
            Self::start(options()).0
        }

        fn quiet() -> Self {
            Self::start(TalkOptions {
                quiet: true,
                ..options()
            })
            .0
        }

        fn on(&mut self, input: Input) -> Vec<String> {
            self.promises.expect(&input);
            let outputs = self.talk.handle(input.clone(), self.now);
            self.promises
                .check(Some(&input), &outputs, &self.talk, self.now);
            self.lines(outputs)
        }

        /// Whatever has happened, a question is asked and answered, or the talk is
        /// over.
        fn goes_on_or_ends(&mut self) {
            self.on(Input::NoteBack);
            while self.talk.state() == State::Hearing {
                self.on(heard(""));
            }
            if self.talk.state() != State::Ended {
                let asked = self.type_in("Does it go on?");
                let story = format!("{:#?} gave {asked:?}", self.promises.inputs);
                assert!(
                    asked.last().is_some_and(
                        |line| line.starts_with("ask ") && line.contains("Does it go on?")
                    ),
                    "{story}"
                );
                self.reply("Yes.");
                self.sound_all();
                let turn = self.talk.turns().last();
                assert!(
                    turn.is_some_and(|turn| turn.question.ends_with("Does it go on?")
                        && turn.answer.len() == 1
                        && !turn.cut),
                    "{turn:?} {story}"
                );
                let state = self.talk.state();
                assert!(
                    matches!(state, State::Listening | State::CannotHear),
                    "{state:?} {story}"
                );
                self.on(Input::End);
            }
            assert_eq!(self.talk.state(), State::Ended);
            assert_eq!(self.type_in("Hello?"), NOTHING);
        }

        fn wait(&mut self, seconds: u64) -> Vec<String> {
            self.now += Duration::from_secs(seconds);
            self.on(Input::Tick)
        }

        /// How long until the next `Tick`, in seconds.
        fn wakes_in(&self) -> Option<u64> {
            let wake = self.talk.next_wake()?;
            Some(wake.duration_since(self.now).as_secs())
        }

        fn lines(&mut self, outputs: Vec<Output>) -> Vec<String> {
            for output in &outputs {
                match output {
                    Output::Say { id, .. } => self.to_say.push_back(*id),
                    Output::StopSound => self.to_say.clear(),
                    _ => {}
                }
            }
            outputs.iter().map(line).collect()
        }

        fn hear(&mut self, text: &str) -> Vec<String> {
            let mut lines = self.on(Input::SpeechStarted);
            lines.extend(self.on(heard(text)));
            lines
        }

        fn type_in(&mut self, text: &str) -> Vec<String> {
            self.on(Input::Typed(text.to_string()))
        }

        /// More of the answer to the last question.
        fn text(&mut self, text: &str) -> Vec<String> {
            let turn = TurnId(self.talk.last_turn);
            let text = text.to_string();
            self.on(Input::Partner(PartnerEvent::Text { turn, text }))
        }

        fn done(&mut self) -> Vec<String> {
            let turn = TurnId(self.talk.last_turn);
            self.on(Input::Partner(PartnerEvent::Done { turn }))
        }

        fn reply(&mut self, text: &str) -> Vec<String> {
            let mut lines = self.text(text);
            lines.extend(self.done());
            lines
        }

        /// The first sentence that waits is heard up to a byte.
        fn sound(&mut self, spoken: usize) -> Vec<String> {
            let id = *self.to_say.front().expect("a sentence to say");
            self.on(Input::SoundReached { id, spoken })
        }

        fn sound_if_any(&mut self, spoken: usize) -> Vec<String> {
            if self.to_say.is_empty() {
                return Vec::new();
            }
            self.sound(spoken)
        }

        fn finish_if_any(&mut self) -> Vec<String> {
            match self.to_say.pop_front() {
                Some(id) => self.on(Input::SoundFinished(id)),
                None => Vec::new(),
            }
        }

        fn sound_one(&mut self) -> Vec<String> {
            let mut lines = self.sound(0);
            lines.extend(self.finish_if_any());
            lines
        }

        fn sound_all(&mut self) -> Vec<String> {
            let mut lines = Vec::new();
            while !self.to_say.is_empty() {
                lines.extend(self.sound_one());
            }
            lines
        }
    }

    fn options() -> TalkOptions {
        TalkOptions {
            language: Language::English,
            quiet: false,
            speech: true,
            earlier: Vec::new(),
            patience: Duration::from_secs(30),
        }
    }

    fn heard(text: &str) -> Input {
        Input::Heard {
            text: text.to_string(),
            language: Language::English,
            goes_on: false,
        }
    }

    /// The text holds that of the clip before it.
    fn went_on(text: &str) -> Input {
        Input::Heard {
            text: text.to_string(),
            language: Language::English,
            goes_on: true,
        }
    }

    fn line(output: &Output) -> String {
        let one = |sentence: &Sentence| sentence.spoken();
        let all = |sentences: &[Sentence]| {
            let spoken: Vec<_> = sentences.iter().map(one).collect();
            spoken.join(" / ")
        };
        match output {
            Output::Open => "open".to_string(),
            Output::Ask { turn, question } => {
                let mut line = format!("ask {}: {}", turn.0, question.text);
                if question.typed {
                    line.push_str(" (typed)");
                }
                if question.replaces {
                    line.push_str(" (replaces)");
                }
                if let Some(heard) = &question.heard {
                    line.push_str(&format!(" (heard: {heard})"));
                }
                line
            }
            Output::StopPartner => "stop claude".to_string(),
            Output::Microphone(on) => format!("microphone {on}"),
            Output::Listen(language) => format!("listen {}", language.code()),
            Output::Say {
                id,
                sentence,
                language,
            } => match language {
                Language::English => format!("say {}: {}", id.0, one(sentence)),
                Language::French => format!("say {} in French: {}", id.0, one(sentence)),
            },
            Output::GoesOn => "goes on".to_string(),
            Output::StopSound => "stop sound".to_string(),
            Output::MoveLine(at) => format!("line at {at}"),
            Output::Show(Show::Question(question)) => format!("question: {question}"),
            Output::Show(Show::Sentence(sentence)) => format!("show: {}", one(sentence)),
            Output::Show(Show::Cut(sentence)) => format!("cut: {}", one(sentence)),
            Output::Show(Show::Answer(answer)) => {
                let kind = if answer.broke_off {
                    "broke off"
                } else {
                    "answer"
                };
                format!("{kind}: {}", all(&answer.sentences))
            }
            Output::Show(Show::BrokenOff(sentence)) => format!("broke off: {}", one(sentence)),
            Output::Show(Show::Notice(notice)) => format!("notice: {notice:?}"),
            Output::Show(Show::Nothing) => "show nothing".to_string(),
            Output::Quiet(quiet) => format!("quiet {quiet}"),
            Output::Keep(turn) => {
                let cut = if turn.cut { " (cut)" } else { "" };
                format!("keep{cut}: {} -> {}", turn.question, all(&turn.answer))
            }
            Output::End(ending) => format!("end: {:?}, {}", ending.reason, ending.questions),
        }
    }

    const NOTHING: [&str; 0] = [];

    #[test]
    fn starting() {
        let (script, lines) = Script::start(options());
        assert_eq!(lines, ["open", "listen en", "microphone true"]);
        assert_eq!(script.talk.state(), State::Listening);
    }

    #[test]
    fn a_question_and_its_answer() {
        let mut script = Script::new();
        assert_eq!(script.on(Input::SpeechStarted), NOTHING);
        assert_eq!(script.talk.state(), State::Hearing);
        assert_eq!(
            script.on(heard("Why is the slope zero?")),
            [
                "question: Why is the slope zero?",
                "ask 1: Why is the slope zero?"
            ]
        );
        assert_eq!(script.talk.state(), State::Thinking);

        assert_eq!(script.text("@at 42\nBoth sides"), NOTHING);
        assert_eq!(
            script.text(" are equal. The"),
            ["say 1: Both sides are equal."]
        );
        assert_eq!(script.talk.state(), State::Thinking);
        assert_eq!(
            script.sound(0),
            ["line at 42", "show: Both sides are equal."]
        );
        assert_eq!(script.talk.state(), State::Speaking);
        assert_eq!(script.sound(10), NOTHING);
        assert_eq!(script.text(" middle stays level."), NOTHING);
        assert_eq!(script.done(), ["say 2: The middle stays level."]);

        assert_eq!(script.on(Input::SoundFinished(SentenceId(1))), NOTHING);
        script.to_say.pop_front();
        assert_eq!(script.talk.state(), State::Speaking);
        assert_eq!(
            script.sound_all(),
            [
                "show: The middle stays level.",
                "keep: Why is the slope zero? -> Both sides are equal. / The middle stays level.",
            ]
        );
        assert_eq!(script.talk.state(), State::Listening);
        let [turn] = script.talk.turns() else {
            panic!("one turn was kept");
        };
        assert!(!turn.cut && !turn.typed);
    }

    #[test]
    fn a_question_before_ready_is_asked_at_once() {
        let mut script = Script::new();
        assert_eq!(script.hear("Why?"), ["question: Why?", "ask 1: Why?"]);
        assert_eq!(script.on(Input::Partner(PartnerEvent::Ready)), NOTHING);
        assert_eq!(script.reply("Because."), ["say 1: Because."]);
    }

    #[test]
    fn a_sentence_is_shown_when_it_sounds_not_when_it_comes() {
        let mut script = Script::new();
        script.hear("Why?");
        assert_eq!(script.reply("One.\nTwo.\n"), ["say 1: One.", "say 2: Two."]);
        assert_eq!(script.sound_one(), ["show: One."]);
        assert_eq!(
            script.sound_one(),
            ["show: Two.", "keep: Why? -> One. / Two."]
        );
    }

    #[test]
    fn a_sentence_the_voice_could_not_say_is_shown() {
        let mut script = Script::new();
        script.hear("Why?");
        script.reply("One.\nTwo.\n");
        assert_eq!(
            script.on(Input::SoundFinished(SentenceId(1))),
            ["show: One."]
        );
        assert_eq!(
            script.on(Input::SoundFinished(SentenceId(2))),
            ["show: Two.", "keep: Why? -> One. / Two."]
        );
    }

    #[test]
    fn a_formula_without_words_is_shown_and_not_said() {
        let mut script = Script::new();
        script.hear("Write it down");
        assert_eq!(
            script.reply("@at 3\n@write $a = b$"),
            ["line at 3", "show: ", "keep: Write it down -> "]
        );
    }

    #[test]
    fn not_for_me_shows_nothing() {
        let mut script = Script::new();
        script.hear("Six times four");
        assert_eq!(script.text("@none\n"), ["show nothing"]);
        assert_eq!(script.done(), NOTHING);
        assert_eq!(script.talk.state(), State::Listening);
        assert_eq!(script.talk.turns(), []);
        assert_eq!(
            script.hear("What is the lid?"),
            ["question: What is the lid?", "ask 2: What is the lid?"]
        );
    }

    #[test]
    fn muttering_leaves_a_written_answer_on_the_page() {
        let mut script = Script::quiet();
        script.hear("why?");
        script.reply("One.\nTwo.");
        script.hear("Six times four");
        assert_eq!(script.reply("@none"), ["answer: One. / Two."]);
        let Some(Show::Answer(answer)) = &script.talk.page else {
            panic!("the answer stands there");
        };
        assert_eq!(answer.question, "why?");
        // Also when it is stopped before Claude has said so.
        script.hear("Six times four");
        assert_eq!(
            script.hear("stop"),
            ["goes on", "stop claude", "answer: One. / Two."]
        );

        // Something that is for Claude takes its place.
        script.hear("and now?");
        script.reply("Three.");
        script.hear("Six times four");
        assert_eq!(script.reply("@none"), ["answer: Three."]);
        script.type_in("Six times four");
        assert_eq!(script.reply("@none"), ["notice: NoAnswer"]);
        assert_eq!(script.wait(6), NOTHING);
    }

    #[test]
    fn not_for_me_to_a_typed_question() {
        let mut script = Script::new();
        script.type_in("Six times four");
        assert_eq!(script.reply("@none"), ["notice: NoAnswer"]);
        assert_eq!(script.talk.turns(), []);
    }

    #[test]
    fn an_empty_answer() {
        let mut script = Script::new();
        script.hear("Why?");
        assert_eq!(script.done(), ["notice: NoAnswer"]);
        assert_eq!(script.talk.state(), State::Listening);
    }

    #[test]
    fn empty_words_ask_nothing() {
        let mut script = Script::new();
        for text in ["", " ", "...", "?"] {
            assert_eq!(script.hear(text), NOTHING);
            assert_eq!(script.type_in(text), NOTHING);
        }
        assert_eq!(script.on(heard("Words of no clip")), NOTHING);
        assert_eq!(script.talk.state(), State::Listening);
    }

    #[test]
    fn typed_is_marked() {
        let mut script = Script::new();
        assert_eq!(
            script.type_in(" Why is that? "),
            ["question: Why is that?", "ask 1: Why is that? (typed)"]
        );
        script.reply("Because.");
        script.sound_all();
        assert!(script.talk.turns().iter().all(|turn| turn.typed));
    }

    #[test]
    fn quiet_shows_the_whole_answer_at_done() {
        let mut script = Script::quiet();
        script.hear("Why?");
        assert_eq!(script.text("@at 3\nOne.\nTwo.\n"), NOTHING);
        assert_eq!(script.talk.state(), State::Thinking);
        assert_eq!(
            script.done(),
            [
                "line at 3",
                "answer: One. / Two.",
                "keep: Why? -> One. / Two."
            ]
        );
        assert_eq!(script.talk.state(), State::Listening);
    }

    #[test]
    fn typing_works_without_microphone_and_speech_files() {
        let (mut script, lines) = Script::start(TalkOptions {
            speech: false,
            ..options()
        });
        assert_eq!(lines, ["open", "listen en", "microphone false"]);
        assert_eq!(script.hear("Nobody can hear this"), NOTHING);
        assert_eq!(script.talk.state(), State::Listening);
        assert_eq!(
            script.type_in("Why?"),
            ["question: Why?", "ask 1: Why? (typed)"]
        );
        assert_eq!(
            script.reply("Because."),
            ["answer: Because.", "keep: Why? -> Because."]
        );
    }

    #[test]
    fn old_events_are_ignored() {
        let mut script = Script::new();
        script.hear("Why?");
        script.reply("One.");
        script.sound_all();
        script.hear("And then?");
        script.text("Two.\n");
        script.sound(0);
        for input in [
            Input::Partner(PartnerEvent::Text {
                turn: TurnId(1),
                text: "Old.\n".to_string(),
            }),
            Input::Partner(PartnerEvent::Done { turn: TurnId(1) }),
            Input::Partner(PartnerEvent::Failed {
                turn: Some(TurnId(1)),
                problem: Problem::Busy,
            }),
            Input::SoundReached {
                id: SentenceId(1),
                spoken: 4,
            },
            Input::SoundFinished(SentenceId(1)),
        ] {
            assert_eq!(script.on(input.clone()), NOTHING, "{input:?}");
        }
        assert_eq!(script.done(), NOTHING);
        assert_eq!(
            script.on(Input::SoundFinished(SentenceId(2))),
            ["keep: And then? -> Two."]
        );
    }

    #[test]
    fn the_language_follows_what_was_heard() {
        let mut script = Script::new();
        script.on(Input::SpeechStarted);
        assert_eq!(
            script.on(Input::Heard {
                text: "Pourquoi ?".to_string(),
                language: Language::French,
                goes_on: false,
            }),
            ["question: Pourquoi ?", "ask 1: Pourquoi ?"]
        );
        assert_eq!(
            script.reply("Voilà.\nThe slope is zero in the middle.\nLa pente est nulle.\n"),
            [
                "say 1 in French: Voilà.",
                "say 2: The slope is zero in the middle.",
                "say 3 in French: La pente est nulle.",
            ]
        );
    }

    #[test]
    fn a_failure_ends_the_wait() {
        let mut script = Script::new();
        script.hear("Why?");
        assert_eq!(
            script.on(Input::Partner(PartnerEvent::Failed {
                turn: Some(TurnId(1)),
                problem: Problem::Busy,
            })),
            ["notice: Busy"]
        );
        assert_eq!(script.talk.state(), State::Listening);
    }

    /// Three sentences wait to be said, and Claude has not finished.
    fn asked_why() -> Script {
        let mut script = Script::new();
        script.hear("why is this");
        assert_eq!(
            script.text("It is a cube.\n@at 4\nThe [[L|length]] counts.\nThat is all.\n"),
            [
                "say 1: It is a cube.",
                "say 2: The length counts.",
                "say 3: That is all."
            ]
        );
        script
    }

    #[test]
    fn going_on_before_the_answer_is_heard_joins() {
        let mut script = Script::new();
        script.hear("why is this");
        assert_eq!(script.on(Input::SpeechStarted), ["goes on"]);
        assert_eq!(script.text("It is a cube.\n"), NOTHING);
        assert_eq!(
            script.on(heard("cubed")),
            [
                "stop claude",
                "question: why is this cubed",
                "ask 2: why is this cubed (replaces)"
            ]
        );
        let late = Input::Partner(PartnerEvent::Text {
            turn: TurnId(1),
            text: "The end.\n".to_string(),
        });
        assert_eq!(script.on(late), NOTHING);
        assert_eq!(
            script.reply("For the bending."),
            ["say 1: For the bending."]
        );
        assert_eq!(
            script.sound_all(),
            [
                "show: For the bending.",
                "keep: why is this cubed -> For the bending."
            ]
        );
    }

    #[test]
    fn going_on_while_the_voice_gets_ready_joins() {
        let mut script = asked_why();
        assert_eq!(script.on(Input::SpeechStarted), ["stop sound", "goes on"]);
        assert_eq!(
            script.on(heard("cubed")),
            [
                "stop claude",
                "question: why is this cubed",
                "ask 2: why is this cubed (replaces)"
            ]
        );
    }

    #[test]
    fn going_on_twice_joins_all() {
        let mut script = Script::new();
        script.type_in("why is");
        script.hear("this");
        assert_eq!(
            script.hear("cubed"),
            [
                "stop claude",
                "question: why is this cubed",
                "ask 3: why is this cubed (typed) (replaces)"
            ]
        );
    }

    #[test]
    fn going_on_after_muttering_joins() {
        let mut script = Script::new();
        script.hear("six times four");
        script.on(Input::SpeechStarted);
        assert_eq!(script.reply("@none"), NOTHING);
        assert_eq!(
            script.on(heard("is that right")),
            [
                "question: six times four is that right",
                "ask 2: six times four is that right (replaces)"
            ]
        );
    }

    #[test]
    fn a_cough_while_thinking_loses_nothing() {
        let mut script = Script::new();
        script.hear("why is this");
        script.on(Input::SpeechStarted);
        assert_eq!(script.reply("It is a cube.\nThat is all."), NOTHING);
        assert_eq!(script.talk.state(), State::Hearing);
        assert_eq!(
            script.on(heard("")),
            ["say 1: It is a cube.", "say 2: That is all."]
        );
    }

    #[test]
    fn a_second_start_before_the_first_words() {
        let mut script = Script::new();
        script.on(Input::SpeechStarted);
        script.on(Input::SpeechStarted);
        assert_eq!(script.on(heard("why")), ["question: why", "goes on"]);
        assert_eq!(script.talk.state(), State::Hearing);
        assert_eq!(
            script.on(heard("is it cubed")),
            ["question: why is it cubed", "ask 1: why is it cubed"]
        );
    }

    #[test]
    fn speaking_over_it_stops_it() {
        let mut script = asked_why();
        script.sound_one();
        script.sound(0);
        assert_eq!(script.sound("The length co".len()), NOTHING);
        assert_eq!(
            script.on(Input::SpeechStarted),
            ["stop sound", "cut: The length"]
        );
        assert_eq!(
            script.on(heard("and the height?")),
            [
                "stop claude",
                "keep (cut): why is this -> It is a cube. / The length",
                "question: and the height?",
                "ask 2: and the height? (heard: It is a cube. The length)",
            ]
        );
        assert_eq!(script.reply("Not at all."), ["say 4: Not at all."]);
    }

    #[test]
    fn typing_over_it_stops_it() {
        let mut script = asked_why();
        script.sound(5);
        assert_eq!(
            script.type_in("and the height?"),
            [
                "stop sound",
                "cut: It is",
                "stop claude",
                "keep (cut): why is this -> It is",
                "question: and the height?",
                "ask 2: and the height? (typed) (heard: It is)",
            ]
        );
    }

    #[test]
    fn what_was_heard_is_not_lost_when_the_next_question_goes_on() {
        let mut script = asked_why();
        script.sound(5);
        script.hear("and");
        assert_eq!(
            script.hear("the height?"),
            [
                "goes on",
                "stop claude",
                "question: and the height?",
                "ask 3: and the height? (replaces) (heard: It is)"
            ]
        );
    }

    #[test]
    fn a_cough_over_a_sentence() {
        let mut script = asked_why();
        script.sound_one();
        script.sound(5);
        script.on(Input::SpeechStarted);
        assert_eq!(
            script.on(heard("")),
            ["say 4: The length counts.", "say 5: That is all."]
        );
        script.done();
        assert_eq!(
            script.sound_all(),
            [
                "line at 4",
                "show: The length counts.",
                "show: That is all.",
                "keep: why is this -> It is a cube. / The length counts. / That is all.",
            ]
        );
    }

    #[test]
    fn a_sentence_said_again_has_a_new_id() {
        let mut script = asked_why();
        let before = script.to_say.back().copied();
        script.sound(0);
        script.hear("");
        assert!(script.to_say.iter().all(|id| Some(*id) > before));
        assert_eq!(script.on(Input::SoundFinished(SentenceId(1))), NOTHING);
    }

    #[test]
    fn a_sentence_is_said_again_only_once() {
        let mut script = asked_why();
        script.sound(5);
        assert_eq!(
            script.hear(""),
            [
                "stop sound",
                "cut: It is",
                "say 4: It is a cube.",
                "say 5: The length counts.",
                "say 6: That is all.",
            ]
        );
        script.sound(2);
        assert_eq!(
            script.hear(""),
            [
                "stop sound",
                "cut: It is",
                "show: It is a cube.",
                "say 7: The length counts.",
                "say 8: That is all.",
            ]
        );
    }

    #[test]
    fn shift_stops_the_sentence() {
        let mut script = asked_why();
        script.sound(5);
        assert_eq!(
            script.on(Input::Hush),
            [
                "stop sound",
                "cut: It is",
                "stop claude",
                "keep (cut): why is this -> It is"
            ]
        );
        assert_eq!(script.talk.state(), State::Listening);
        assert_eq!(
            script.hear("and the height?"),
            [
                "question: and the height?",
                "ask 2: and the height? (heard: It is)"
            ]
        );
        assert_eq!(script.reply("No."), ["say 4: No."]);
        script.sound_all();
        assert_eq!(script.hear("why?"), ["question: why?", "ask 3: why?"]);
    }

    #[test]
    fn shift_stops_an_answer_held_by_a_cough() {
        let mut script = asked_why();
        script.sound(0);
        script.on(Input::SpeechStarted);
        assert_eq!(script.on(Input::Hush), ["stop claude", "show nothing"]);
        assert_eq!(script.on(heard("")), NOTHING);
        assert_eq!(script.talk.state(), State::Listening);
        assert_eq!(script.talk.turns(), []);
    }

    #[test]
    fn shift_within_the_first_word_clears_the_page() {
        let mut script = asked_why();
        script.sound(0);
        assert_eq!(
            script.on(Input::Hush),
            ["stop sound", "cut: ", "stop claude", "show nothing"]
        );
        assert_eq!(script.talk.state(), State::Listening);
        assert_eq!(script.talk.turns(), []);
    }

    #[test]
    fn shift_leaves_the_words_of_a_new_question() {
        for (reached, stopped) in [
            (0, vec!["stop claude", "question: and"]),
            (
                5,
                vec![
                    "stop claude",
                    "keep (cut): why is this -> It is",
                    "question: and",
                ],
            ),
        ] {
            let mut script = asked_why();
            script.sound(reached);
            script.on(Input::SpeechStarted);
            script.on(Input::SpeechStarted);
            script.on(heard("and"));
            assert_eq!(script.on(Input::Hush), stopped);
        }
    }

    #[test]
    fn a_cough_after_a_question_leaves_it_on_the_page() {
        let mut script = asked_why();
        script.sound(5);
        script.on(Input::SpeechStarted);
        script.on(Input::SpeechStarted);
        assert_eq!(
            script.on(heard("and the height?")),
            ["question: and the height?", "goes on"]
        );
        assert_eq!(
            script.on(heard("")),
            [
                "stop claude",
                "keep (cut): why is this -> It is",
                "question: and the height?",
                "ask 2: and the height? (heard: It is)",
            ]
        );
    }

    #[test]
    fn shift_does_nothing_when_nothing_sounds() {
        let mut script = Script::new();
        assert_eq!(script.on(Input::Hush), NOTHING);
        script.hear("why?");
        assert_eq!(script.on(Input::Hush), NOTHING);
        assert_eq!(script.talk.state(), State::Thinking);

        let mut script = Script::quiet();
        script.hear("why?");
        script.text("One.\n");
        assert_eq!(script.on(Input::Hush), NOTHING);
        assert_eq!(script.done(), ["answer: One.", "keep: why? -> One."]);
    }

    #[test]
    fn talking_after_the_answer_is_over() {
        let mut script = asked_why();
        script.done();
        script.sound_all();
        assert_eq!(
            script.hear("thanks, and now?"),
            ["question: thanks, and now?", "ask 2: thanks, and now?"]
        );
    }

    #[test]
    fn speaking_on_the_last_syllable_cuts_nothing() {
        let mut script = Script::new();
        script.hear("why?");
        script.reply("It is a cube.");
        script.sound("It is a cube.".len());
        assert_eq!(
            script.hear("and now?"),
            [
                "stop sound",
                "cut: It is a cube.",
                "keep: why? -> It is a cube.",
                "question: and now?",
                "ask 2: and now?",
            ]
        );
    }

    #[test]
    fn claude_does_not_answer_itself() {
        let ask = |clip_began: &str, text: &str| {
            let mut script = Script::new();
            script.hear("why?");
            script.reply("Look at the top.\nThe slope is zero in the middle.\n");
            script.sound_one();
            match clip_began {
                "while it sounds" => script.sound(10),
                _ => script.sound_all(),
            };
            script.hear(text).iter().any(|line| line.starts_with("ask"))
        };
        for echo in [
            "slope is zero in the",
            "Slope is ZERO, in the?",
            "the top, the slope is",
        ] {
            assert!(!ask("while it sounds", echo), "{echo:?} is an echo");
            assert!(ask("afterwards", echo), "{echo:?} is said by the student");
        }
        for question in [
            "zero",
            "is zero",
            "why is the slope zero",
            "zero in the lid",
        ] {
            assert!(ask("while it sounds", question), "{question:?}");
        }
    }

    /// Everything that happens after a question with an answer of three sentences.
    fn an_answer() -> Vec<Input> {
        let text = |text: &str| {
            Input::Partner(PartnerEvent::Text {
                turn: TurnId(1),
                text: text.to_string(),
            })
        };
        let reached = |id, spoken| Input::SoundReached {
            id: SentenceId(id),
            spoken,
        };
        let finished = |id| Input::SoundFinished(SentenceId(id));
        vec![
            text("One and "),
            text("one.\nTwo"),
            reached(1, 0),
            text(" and two.\n"),
            reached(1, 5),
            finished(1),
            reached(2, 0),
            text("Three and three."),
            finished(2),
            Input::Partner(PartnerEvent::Done { turn: TurnId(1) }),
            reached(3, 0),
            reached(3, 7),
            finished(3),
        ]
    }

    #[test]
    fn speaking_at_every_moment() {
        let count = an_answer().len();
        let moments = (0..=count).flat_map(|from| (from..=count).map(move |to| (from, to)));
        for ((from, until), is_joined) in
            moments.flat_map(|moment| [(moment, false), (moment, true)])
        {
            let mut script = Script::new();
            script.hear("why");
            let mut before = Vec::new();
            let mut after = Vec::new();
            for (index, input) in an_answer().into_iter().map(Some).chain([None]).enumerate() {
                if index == from {
                    before.extend(script.on(Input::SpeechStarted));
                }
                if index == until {
                    let goes_on = before.iter().any(|line| line == "goes on");
                    after.extend(script.on(if is_joined && goes_on {
                        went_on("why not")
                    } else {
                        heard("not")
                    }));
                }
                if let Some(input) = input {
                    let lines = if index < until {
                        &mut before
                    } else {
                        &mut after
                    };
                    lines.extend(script.on(input));
                }
            }
            let moment =
                format!("from {from} until {until} joined {is_joined}: {before:?} {after:?}");

            let all = || before.iter().chain(&after);
            let starting = |start: &'static str| {
                all()
                    .filter(move |line| line.starts_with(start))
                    .collect::<Vec<_>>()
            };
            let asked = starting("ask");
            let [ask] = asked.as_slice() else {
                panic!("one question {moment}");
            };
            let was_over = before.iter().any(|line| line.starts_with("keep:"));
            let heard_in_part = !starting("keep (cut)").is_empty();
            assert_eq!(
                !starting("goes on").is_empty(),
                !was_over && !heard_in_part,
                "{moment}"
            );
            if was_over {
                assert_eq!(*ask, "ask 2: not", "{moment}");
            } else if heard_in_part {
                assert!(ask.starts_with("ask 2: not (heard: One"), "{moment}");
            } else {
                assert_eq!(*ask, "ask 2: why not (replaces)", "{moment}");
            }
            assert!(
                !after
                    .iter()
                    .any(|line| line.starts_with("say") || line.starts_with("show")),
                "{moment}"
            );
            let mut said: Vec<_> = starting("say")
                .into_iter()
                .filter_map(|line| line.split_once(": "))
                .map(|(_, sentence)| sentence)
                .collect();
            let count = said.len();
            said.sort_unstable();
            said.dedup();
            assert_eq!(said.len(), count, "{moment}");
            let is_done = until > 9;
            assert_eq!(
                starting("stop claude").len(),
                usize::from(!is_done),
                "{moment}"
            );
        }
    }

    #[test]
    fn a_cough_at_any_moment_loses_nothing() {
        type Step = fn(&mut Script) -> Vec<String>;
        let steps: [Step; 9] = [
            |script| script.text("One and one.\nTwo"),
            |script| script.sound_if_any(5),
            |script| script.text(" and two.\n"),
            |script| script.finish_if_any(),
            |script| script.sound_if_any(0),
            |script| script.reply("Three and three."),
            |script| script.finish_if_any(),
            |script| script.sound_if_any(8),
            |script| script.finish_if_any(),
        ];
        let count = steps.len();
        let moments = (0..=count).flat_map(|from| (from..=count).map(move |to| (from, to)));
        for ((from, until), cough) in moments.flat_map(|moment| {
            [heard(""), went_on("Why?"), went_on("")].map(|cough| (moment, cough))
        }) {
            let mut script = Script::new();
            script.hear("why");
            let mut lines = Vec::new();
            for index in 0..=count {
                if index == from {
                    lines.extend(script.on(Input::SpeechStarted));
                }
                if index == until {
                    let goes_on = lines.contains(&"goes on".to_string());
                    let cough = if goes_on { cough.clone() } else { heard("") };
                    lines.extend(script.on(cough));
                }
                if let Some(step) = steps.get(index) {
                    lines.extend(step(&mut script));
                }
            }
            lines.extend(script.sound_all());
            assert_eq!(
                lines.last().map(String::as_str),
                Some("keep: why -> One and one. / Two and two. / Three and three."),
                "from {from} until {until}: {lines:?}"
            );
            assert!(!lines.contains(&"stop claude".to_string()));
        }
    }

    #[test]
    fn going_on_replaces_the_text() {
        let mut script = Script::new();
        script.hear("Why is this queue");
        assert_eq!(script.on(Input::SpeechStarted), ["goes on"]);
        assert_eq!(
            script.on(went_on("Why is this cubed?")),
            [
                "stop claude",
                "question: Why is this cubed?",
                "ask 2: Why is this cubed? (replaces)"
            ]
        );

        // Also when nobody knew the first text yet.
        let mut script = Script::new();
        script.on(Input::SpeechStarted);
        assert_eq!(script.on(Input::SpeechStarted), NOTHING);
        assert_eq!(
            script.on(heard("Why is this queue")),
            ["question: Why is this queue", "goes on"]
        );
        assert_eq!(
            script.on(went_on("Why is this cubed?")),
            ["question: Why is this cubed?", "ask 1: Why is this cubed?"]
        );
    }

    #[test]
    fn a_cough_after_a_question_changes_nothing() {
        for cough in [
            went_on("Why is the forty eight, there?"),
            went_on("Why is the fortyeight there?"),
            went_on(""),
            heard(""),
        ] {
            let mut script = Script::new();
            script.hear("why is the forty-eight there");
            script.on(Input::SpeechStarted);
            assert_eq!(script.reply("For the bending."), NOTHING);
            assert_eq!(script.on(cough), ["say 1: For the bending."]);
        }
    }

    #[test]
    fn a_cough_after_shift_does_not_ask_again() {
        let mut script = asked_why();
        script.sound(0);
        assert_eq!(
            script.on(Input::SpeechStarted),
            ["stop sound", "cut: ", "goes on"]
        );
        script.on(Input::Hush);
        assert_eq!(script.on(went_on("Why is this?")), NOTHING);
        assert_eq!(script.talk.state(), State::Listening);
    }

    #[test]
    fn going_on_twice() {
        let mut script = Script::new();
        script.hear("why");
        script.on(Input::SpeechStarted);
        script.on(went_on("why is this"));
        assert_eq!(script.on(Input::SpeechStarted), ["goes on"]);
        assert_eq!(
            script.on(went_on("why is this cubed")),
            [
                "stop claude",
                "question: why is this cubed",
                "ask 3: why is this cubed (replaces)"
            ]
        );
    }

    #[test]
    fn going_on_that_could_not_be_joined() {
        let mut script = Script::new();
        script.hear("why is");
        script.on(Input::SpeechStarted);
        assert_eq!(
            script.on(heard("this")).last().map(String::as_str),
            Some("ask 2: why is this (replaces)")
        );
        // This one holds the clip before it and not the first.
        script.on(Input::SpeechStarted);
        assert_eq!(
            script
                .on(went_on("this one cubed"))
                .last()
                .map(String::as_str),
            Some("ask 3: why is this one cubed (replaces)")
        );
    }

    #[test]
    fn going_on_from_a_command_keeps_the_question() {
        let mut script = Script::new();
        script.hear("why is this");
        script.on(Input::SpeechStarted);
        script.on(heard("speak"));
        script.on(Input::SpeechStarted);
        assert_eq!(
            script
                .on(went_on("speak of the cube"))
                .last()
                .map(String::as_str),
            Some("ask 2: why is this speak of the cube (replaces)")
        );
    }

    #[test]
    fn a_typed_question_is_not_gone_on_from() {
        let mut script = Script::new();
        script.type_in("why is this");
        assert_eq!(script.on(Input::SpeechStarted), NOTHING);
        assert_eq!(
            script.on(heard("cubed")).last().map(String::as_str),
            Some("ask 2: why is this cubed (typed) (replaces)")
        );

        // What was typed meanwhile is not lost.
        let mut script = Script::new();
        script.hear("why is this");
        script.on(Input::SpeechStarted);
        script.type_in("and that");
        assert_eq!(
            script
                .on(went_on("why is this cubed"))
                .last()
                .map(String::as_str),
            Some("ask 3: why is this cubed and that (typed) (replaces)")
        );
    }

    #[test]
    fn an_answered_question_is_not_gone_on_from() {
        let mut script = asked_why();
        script.sound_one();
        assert_eq!(script.on(Input::SpeechStarted), ["stop sound"]);
        script.on(heard(""));
        script.done();
        script.sound_all();
        assert_eq!(script.on(Input::SpeechStarted), NOTHING);
        // A cough. Whatever comes next would go on from the old question.
        assert_eq!(script.on(Input::SpeechStarted), NOTHING);
        assert_eq!(script.on(heard("")), NOTHING);
        assert_eq!(
            script.on(heard("and now?")),
            ["question: and now?", "ask 2: and now?"]
        );
    }

    #[test]
    fn ten_minutes_of_silence_end_it() {
        let mut script = Script::new();
        assert_eq!(script.wakes_in(), Some(600));
        assert_eq!(script.wait(599), NOTHING);
        assert_eq!(script.hear(""), NOTHING);
        assert_eq!(script.wakes_in(), Some(1));
        assert_eq!(script.wait(1), ["end: Silence, 0"]);
        assert_eq!(script.wakes_in(), None);
        assert_eq!(script.wait(1), NOTHING);

        let again: [fn(&mut Script); 3] = [
            |script| {
                script.hear("six times four");
                script.reply("@none");
            },
            |script| {
                script.type_in("why?");
                script.reply("@none");
            },
            |script| {
                script.type_in("why?");
                script.reply("It is so.");
                script.now += Duration::from_secs(20);
                script.sound_all();
            },
        ];
        for again in again {
            let mut script = Script::new();
            script.wait(500);
            again(&mut script);
            assert_eq!(script.wakes_in(), Some(600));
            assert_eq!(script.wait(599), NOTHING);
            let lines = script.wait(1);
            assert!(lines.iter().any(|line| line.starts_with("end: Silence")));
        }
    }

    #[test]
    fn silence_does_not_end_it_while_somebody_speaks() {
        let speaking_at_the_end = || {
            let mut script = Script::new();
            script.wait(597);
            script.on(Input::SpeechStarted);
            assert_eq!(script.wait(3), NOTHING);
            script
        };
        let mut script = speaking_at_the_end();
        script.now += Duration::from_secs(20);
        assert_eq!(script.on(heard("why?")), ["question: why?", "ask 1: why?"]);

        let mut script = speaking_at_the_end();
        assert_eq!(script.on(heard("")), ["end: Silence, 0"]);

        // The words never come.
        let mut script = speaking_at_the_end();
        assert_eq!(script.wakes_in(), Some(87));
        assert_eq!(script.wait(87), ["end: Silence, 0"]);

        let (mut script, _) = Script::start(TalkOptions {
            speech: false,
            ..options()
        });
        script.wait(595);
        script.on(Input::SpeechReady);
        assert_eq!(script.wakes_in(), Some(600));
    }

    #[test]
    fn leaving_closes_the_microphone() {
        let mut script = asked_why();
        script.sound(5);
        assert_eq!(
            script.on(Input::NoteLeft),
            ["stop sound", "microphone false", "show nothing"]
        );
        assert_eq!(script.talk.state(), State::Away);
        assert_eq!(script.reply("One more.\n"), NOTHING);
        assert_eq!(script.on(Input::NoteLeft), NOTHING);
        assert_eq!(script.on(Input::Hush), NOTHING);
    }

    #[test]
    fn coming_back_goes_on() {
        let mut script = asked_why();
        script.sound_one();
        script.sound(5);
        // The cough does not count together with the leaving.
        script.hear("");
        script.sound(5);
        script.on(Input::NoteLeft);
        script.reply("One more.");
        assert_eq!(script.wait(599), NOTHING);
        assert_eq!(
            script.on(Input::NoteBack),
            [
                "microphone true",
                "say 6: The length counts.",
                "say 7: That is all.",
                "say 8: One more.",
            ]
        );
        assert_eq!(script.wakes_in(), Some(600));
        assert_eq!(
            script.sound_all().last().map(String::as_str),
            Some(
                "keep: why is this -> \
                 It is a cube. / The length counts. / That is all. / One more."
            )
        );
        assert_eq!(script.on(Input::NoteBack), NOTHING);
    }

    #[test]
    fn coming_back_shows_what_stood_there() {
        let mut script = Script::new();
        script.hear("why?");
        script.on(Input::NoteLeft);
        assert_eq!(
            script.on(Input::NoteBack),
            ["microphone true", "question: why?"]
        );

        let mut script = Script::quiet();
        script.hear("why?");
        script.reply("One.");
        script.on(Input::NoteLeft);
        assert_eq!(
            script.on(Input::NoteBack),
            ["microphone true", "answer: One."]
        );

        script.hear("and now?");
        script.on(Input::NoteLeft);
        assert_eq!(script.reply("Two."), NOTHING);
        assert_eq!(
            script.on(Input::NoteBack),
            [
                "microphone true",
                "question: and now?",
                "answer: Two.",
                "keep: and now? -> Two."
            ]
        );
    }

    #[test]
    fn leaving_in_the_middle_of_a_word() {
        let mut script = Script::new();
        script.on(Input::SpeechStarted);
        script.on(Input::SpeechStarted);
        script.on(heard("why"));
        assert_eq!(
            script.on(Input::NoteLeft),
            ["microphone false", "show nothing"]
        );
        assert_eq!(script.on(heard("is it cubed")), NOTHING);
        assert_eq!(script.on(Input::SpeechStarted), NOTHING);
        assert_eq!(script.on(Input::NoteBack), ["microphone true"]);
        assert_eq!(script.on(heard("is it cubed")), NOTHING);
        assert_eq!(script.talk.state(), State::Listening);
        assert_eq!(script.hear("now"), ["question: now", "ask 1: now"]);
    }

    #[test]
    fn ten_minutes_away_end_it() {
        let mut script = asked_why();
        script.done();
        script.sound(5);
        script.wait(20);
        script.on(Input::NoteLeft);
        assert_eq!(script.wakes_in(), Some(600));
        assert_eq!(script.wait(599), NOTHING);
        assert_eq!(
            script.wait(1),
            ["keep (cut): why is this -> It is", "end: Away, 1"]
        );
        assert_eq!(script.on(Input::NoteBack), NOTHING);

        // Also when the timer is late.
        let mut script = Script::new();
        script.on(Input::NoteLeft);
        script.now += AWAY;
        assert_eq!(script.on(Input::NoteBack), ["end: Away, 0"]);
    }

    #[test]
    fn commands_only_when_alone() {
        let quiet = Some(Command::Quiet(true));
        let speak = Some(Command::Quiet(false));
        let stop = Some(Command::Stop);
        let english = Some(Command::Language(Language::English));
        let french = Some(Command::Language(Language::French));
        for (text, command) in [
            ("Quiet.", quiet),
            (" be quiet! ", quiet),
            ("Tais-toi…", quiet),
            ("Silence", quiet),
            ("speak again", speak),
            ("Parle-moi.", speak),
            ("stop", stop),
            ("Arrête !", stop),
            ("In English.", english),
            ("Parle français !", french),
            ("en français", french),
            ("", None),
            ("Quiet?", None),
            ("stop at line three", None),
            ("show me why", None),
            ("why stop", None),
        ] {
            assert_eq!(Command::read(text), command, "{text:?}");
        }

        for (first, second, asked) in [
            (heard("why the"), heard("silence"), "ask 1: why the silence"),
            (
                heard("stop"),
                heard("at line three"),
                "ask 1: stop at line three",
            ),
            (
                heard("stop"),
                went_on("stop at line three"),
                "ask 1: stop at line three",
            ),
        ] {
            let mut script = Script::new();
            script.on(Input::SpeechStarted);
            script.on(Input::SpeechStarted);
            script.on(first);
            assert_eq!(script.on(second).last().map(String::as_str), Some(asked));
        }
    }

    #[test]
    fn a_command_that_goes_on_from_a_question() {
        for (text, last) in [
            ("Why is this? Stop.", "show nothing"),
            ("Why is that? Quiet!", "notice: Quiet"),
            ("Why is this? In French.", "notice: Listening(French)"),
            // Understood a little otherwise.
            ("Why is the? Stop.", "show nothing"),
            // More than a command was new.
            (
                "Why is this? Show me the steps. In French.",
                "ask 2: Why is this? Show me the steps. In French. (replaces)",
            ),
            (
                "Why is this? Explain. Stop.",
                "ask 2: Why is this? Explain. Stop. (replaces)",
            ),
            ("Why is this stop?", "ask 2: Why is this stop? (replaces)"),
            (
                "Why is this? Is it a stop?",
                "ask 2: Why is this? Is it a stop? (replaces)",
            ),
        ] {
            let mut script = Script::new();
            script.hear("Why is this?");
            script.on(Input::SpeechStarted);
            assert_eq!(
                script.on(went_on(text)).last().map(String::as_str),
                Some(last)
            );
            if last.starts_with("notice: Listening") {
                assert_eq!(script.text("So.\nTo"), ["say 1 in French: So."]);
            }
        }
    }

    #[test]
    fn a_command_in_two_clips_leaves_the_page_as_it_was() {
        let mut script = Script::quiet();
        script.hear("why?");
        script.reply("One.");
        script.on(Input::SpeechStarted);
        script.on(Input::SpeechStarted);
        assert_eq!(script.on(heard("in")), ["question: in", "goes on"]);
        assert_eq!(
            script.on(went_on("in French")),
            ["answer: One.", "listen fr", "notice: Listening(French)"]
        );
        assert_eq!(script.wait(6), ["answer: One."]);
    }

    #[test]
    fn quiet_and_speak() {
        let mut script = asked_why();
        script.sound(5);
        assert_eq!(
            script.hear("Quiet."),
            ["stop sound", "cut: It is", "quiet true", "notice: Quiet"]
        );
        // Claude only writes now, and there is nothing to stop with Shift.
        assert_eq!(script.talk.state(), State::Thinking);
        assert_eq!(script.on(Input::Hush), NOTHING);
        assert_eq!(script.hear("quiet"), ["notice: Quiet"]);
        assert_eq!(script.hear("parle"), ["quiet false", "notice: Speaking"]);
        assert_eq!(script.text("One more.\n"), NOTHING);
        assert_eq!(
            script.done(),
            [
                "line at 4",
                "answer: It is a cube. / The length counts. / That is all. / One more.",
                "keep: why is this -> \
                 It is a cube. / The length counts. / That is all. / One more.",
            ]
        );
        script.hear("and now?");
        assert_eq!(script.reply("Two."), ["say 4: Two."]);

        // What this writes into the settings comes back.
        assert_eq!(script.on(Input::SetQuiet(false)), NOTHING);

        let (mut script, _) = Script::start(TalkOptions {
            quiet: true,
            speech: false,
            ..options()
        });
        assert_eq!(
            script.on(Input::SetQuiet(false)),
            ["quiet false", "notice: NeedsSpeechFiles"]
        );
        assert_eq!(
            script.on(Input::SpeechReady),
            ["listen en", "microphone true", "show nothing"]
        );
    }

    #[test]
    fn stop_says_nothing_to_claude() {
        let mut script = Script::new();
        assert_eq!(script.hear("Stop."), NOTHING);
        script.hear("why is this");
        script.on(Input::SpeechStarted);
        assert_eq!(script.on(heard("stop")), ["stop claude", "show nothing"]);
        assert_eq!(script.talk.state(), State::Listening);
        assert_eq!(
            script.hear("and that?"),
            ["question: and that?", "ask 2: and that?"]
        );

        let mut script = asked_why();
        script.sound(5);
        assert_eq!(
            script.hear("Arrête !"),
            [
                "stop sound",
                "cut: It is",
                "stop claude",
                "keep (cut): why is this -> It is"
            ]
        );
        assert_eq!(
            script.hear("and that?").last().map(String::as_str),
            Some("ask 2: and that? (heard: It is)")
        );
    }

    #[test]
    fn the_language_can_be_asked_for() {
        let mut script = Script::new();
        assert_eq!(
            script.hear("Speak French."),
            ["listen fr", "notice: Listening(French)"]
        );
        script.on(Input::SpeechStarted);
        assert_eq!(
            script.on(Input::Heard {
                text: "en anglais".to_string(),
                language: Language::French,
                goes_on: false,
            }),
            ["listen en", "notice: Listening(English)"]
        );
        assert_eq!(script.hear("in English"), NOTHING, "it stands there");
        script.hear("why?");
        // It does not stop the answer.
        script.text("Yes.\n");
        script.sound(0);
        assert_eq!(
            script.hear("In French."),
            [
                "stop sound",
                "cut: ",
                "goes on",
                "listen fr",
                "notice: Listening(French)",
                "say 2 in French: Yes."
            ]
        );
    }

    #[test]
    fn speech_can_come_later() {
        let (mut script, _) = Script::start(TalkOptions {
            speech: false,
            ..options()
        });
        script.type_in("why?");
        assert_eq!(
            script.on(Input::SpeechReady),
            ["listen en", "microphone true"]
        );
        assert_eq!(script.on(Input::SpeechReady), NOTHING);
        assert_eq!(script.reply("Yes."), ["say 1: Yes."]);
        script.sound_all();
        script.on(Input::SetQuiet(true));
        script.hear("why?");
        assert_eq!(script.reply("Yes."), ["answer: Yes.", "keep: why? -> Yes."]);

        // What was begun in writing ends in writing.
        let (mut script, _) = Script::start(TalkOptions {
            speech: false,
            ..options()
        });
        script.type_in("why?");
        script.text("One.\nTwo");
        script.on(Input::SpeechReady);
        assert_eq!(
            script.done(),
            ["answer: One. / Two", "keep: why? -> One. / Two"]
        );
    }

    #[test]
    fn quiet_in_the_middle_of_an_answer_writes_it() {
        let mut script = asked_why();
        script.sound(5);
        assert_eq!(
            script.on(Input::SetQuiet(true)),
            ["stop sound", "cut: It is", "quiet true", "notice: Quiet"]
        );
        assert_eq!(
            script.done(),
            [
                "line at 4",
                "answer: It is a cube. / The length counts. / That is all.",
                "keep: why is this -> It is a cube. / The length counts. / That is all.",
            ]
        );
    }

    #[test]
    fn ending_keeps_what_was_heard() {
        let mut script = asked_why();
        script.sound(5);
        assert_eq!(
            script.on(Input::End),
            [
                "stop sound",
                "cut: It is",
                "keep (cut): why is this -> It is",
                "end: Asked, 1"
            ]
        );
    }

    fn failed(turn: Option<u64>, problem: Problem) -> Input {
        Input::Partner(PartnerEvent::Failed {
            turn: turn.map(TurnId),
            problem,
        })
    }

    fn waiting(turn: Option<u64>, problem: Problem) -> Input {
        Input::Partner(PartnerEvent::Waiting {
            turn: turn.map(TurnId),
            problem,
        })
    }

    #[test]
    fn offline_keeps_the_question() {
        let mut script = Script::new();
        script.hear("why?");
        assert_eq!(
            script.on(failed(Some(1), Problem::Offline)),
            ["notice: Offline { asks_later: true }"]
        );
        assert_eq!(script.talk.state(), State::Listening);
        assert_eq!(script.wakes_in(), Some(5));
        assert_eq!(script.wait(4), NOTHING);
        assert_eq!(script.wait(1), ["ask 2: why?"]);
        assert_eq!(script.on(failed(Some(2), Problem::Offline)), NOTHING);
        assert_eq!(script.wait(5), ["ask 3: why?"]);
        assert_eq!(
            script.text("Because.\n"),
            ["question: why?", "say 1: Because."]
        );
        script.done();
        assert_eq!(
            script.sound_all(),
            ["show: Because.", "keep: why? -> Because."]
        );
    }

    #[test]
    fn offline_in_mid_answer_keeps_no_question() {
        let mut script = asked_why();
        script.sound(0);
        assert_eq!(script.on(failed(Some(1), Problem::Offline)), NOTHING);
        assert_eq!(
            script.sound_all().split_off(3),
            [
                "broke off: That is all.",
                "keep (cut): why is this -> It is a cube. / The length counts. / That is all.",
            ]
        );
        assert_eq!(script.wakes_in(), Some(600));

        let mut script = Script::quiet();
        script.hear("why?");
        script.text("One.\n");
        assert_eq!(
            script.on(failed(Some(1), Problem::Offline)),
            ["broke off: One.", "keep (cut): why? -> One."]
        );
        assert_eq!(script.wait(6), NOTHING);
        script.on(Input::Trouble(Trouble::NoSoundArriving));
        assert_eq!(script.on(Input::MicrophoneBack), ["broke off: One."]);
    }

    #[test]
    fn a_written_answer_comes_back_after_a_notice() {
        let answered = || {
            let mut script = Script::quiet();
            script.hear("why?");
            script.reply("One.");
            script
        };

        let mut script = Script::quiet();
        script.hear("why?");
        script.text("One.\n");
        assert_eq!(
            script.on(failed(Some(1), Problem::Limit { until: None })),
            [
                "broke off: One.",
                "keep (cut): why? -> One.",
                "notice: Limit { until: None }"
            ]
        );
        assert_eq!(script.wakes_in(), Some(6));
        assert_eq!(script.wait(5), NOTHING);
        assert_eq!(script.wait(1), ["broke off: One."]);
        assert_eq!(script.wakes_in(), Some(594));

        // A notice that is not true any more goes at once.
        let mut script = answered();
        script.on(Input::Trouble(Trouble::NoSoundArriving));
        assert_eq!(script.on(Input::MicrophoneBack), ["answer: One."]);
        script.on(Input::Trouble(Trouble::NoSoundArriving));
        assert_eq!(script.wait(6), ["answer: One."]);
        assert_eq!(script.on(Input::MicrophoneBack), NOTHING);

        // Every notice has its time.
        script.on(Input::SetQuiet(false));
        script.wait(4);
        assert_eq!(script.hear("quiet"), ["quiet true", "notice: Quiet"]);
        assert_eq!(script.wait(4), NOTHING);
        assert_eq!(script.wait(2), ["answer: One."]);

        // One that asks for something stays until that is done.
        let mut script = answered();
        script.on(failed(None, Problem::SignedOut));
        assert_eq!(script.wait(60), NOTHING);
        assert_eq!(
            script.on(Input::TryAgain),
            ["open", "microphone true", "answer: One."]
        );
        script.on(failed(None, Problem::Offline));
        assert_eq!(script.wait(5), ["open"]);
        assert_eq!(script.wait(5), NOTHING);
        assert_eq!(
            script.on(Input::Partner(PartnerEvent::Ready)),
            ["answer: One."]
        );

        // Away from the note.
        script.on(Input::SetQuiet(false));
        script.on(Input::NoteLeft);
        assert_eq!(script.wait(6), NOTHING);
        assert_eq!(
            script.on(Input::NoteBack),
            ["microphone true", "answer: One."]
        );

        // The next question takes its place for good.
        script.on(Input::Trouble(Trouble::NoSoundArriving));
        script.type_in("and now?");
        script.on(Input::Trouble(Trouble::NoMicrophone));
        assert_eq!(script.wait(6), NOTHING);
        assert_eq!(script.on(Input::MicrophoneBack), ["question: and now?"]);
    }

    #[test]
    fn offline_while_opening() {
        let mut script = Script::new();
        assert_eq!(
            script.on(failed(None, Problem::Offline)),
            ["notice: Offline { asks_later: false }"]
        );
        assert_eq!(script.wait(5), ["open"]);
        assert_eq!(script.on(failed(None, Problem::Offline)), NOTHING);
        assert_eq!(
            script.hear("why?"),
            ["question: why?", "open", "ask 1: why?"]
        );
        assert_eq!(
            script.on(failed(None, Problem::Offline)),
            ["notice: Offline { asks_later: true }"]
        );
        assert_eq!(script.wait(5), ["open", "ask 2: why?"]);
        assert_eq!(
            script.on(Input::Partner(PartnerEvent::Ready)),
            ["question: why?"]
        );
        assert_eq!(script.talk.state(), State::Thinking);

        let mut script = Script::new();
        script.on(failed(None, Problem::Offline));
        script.wait(5);
        assert_eq!(
            script.on(Input::Partner(PartnerEvent::Ready)),
            ["show nothing"]
        );

        // The network swallows everything.
        assert_eq!(
            script.on(failed(None, Problem::Other("No.".to_string()))),
            ["notice: NotReached"]
        );

        // Claude Code starts, and then stops.
        let mut script = Script::new();
        script.on(failed(None, Problem::Offline));
        script.wait(5);
        assert_eq!(
            script.on(failed(None, Problem::Stopped)),
            ["show nothing", "open"]
        );
    }

    #[test]
    fn going_on_talking_while_offline() {
        let mut script = Script::new();
        script.hear("why is this");
        script.on(failed(Some(1), Problem::Offline));
        assert_eq!(script.on(Input::SpeechStarted), ["goes on"]);
        // Not while somebody speaks.
        assert_eq!(script.wait(5), NOTHING);
        assert_eq!(
            script.on(heard("cubed")),
            [
                "question: why is this cubed",
                "ask 2: why is this cubed (replaces)"
            ]
        );
        assert_eq!(
            script.on(failed(Some(2), Problem::Offline)),
            ["notice: Offline { asks_later: true }"]
        );
        assert_eq!(script.wait(5), ["ask 3: why is this cubed (replaces)"]);

        // A new session has nothing to replace.
        script.on(failed(None, Problem::Offline));
        assert_eq!(script.wait(5), ["open", "ask 4: why is this cubed"]);
        script.on(failed(Some(4), Problem::Offline));
        assert_eq!(script.hear("stop"), ["goes on", "show nothing"]);
        assert_eq!(script.wait(5), NOTHING);
    }

    #[test]
    fn waiting_shows_the_notice_only() {
        let mut script = Script::new();
        script.hear("why?");
        assert_eq!(
            script.on(waiting(Some(1), Problem::Offline)),
            ["notice: Offline { asks_later: true }"]
        );
        assert_eq!(script.wait(20), NOTHING);
        assert_eq!(script.on(waiting(Some(1), Problem::Offline)), NOTHING);
        assert_eq!(script.wait(29), NOTHING);
        // The question is kept also when Claude Code says nothing more.
        assert_eq!(script.wait(1), ["stop claude"]);
        assert_eq!(script.wait(5), ["ask 2: why?"]);
        assert_eq!(
            script.reply("Because."),
            ["question: why?", "say 1: Because."]
        );
    }

    #[test]
    fn signed_out() {
        for (problem, notice) in [
            (Problem::SignedOut, "notice: SignIn"),
            (Problem::NotInstalled, "notice: NotInstalled"),
            (
                Problem::Unavailable("No such model.".to_string()),
                "notice: Unavailable(\"No such model.\")",
            ),
        ] {
            let mut script = Script::new();
            script.hear("why?");
            assert_eq!(
                script.on(failed(None, problem.clone())),
                ["microphone false", notice]
            );
            assert_eq!(script.talk.state(), State::Stuck);
            assert_eq!(script.wakes_in(), Some(600));
            assert_eq!(script.hear("hello?"), NOTHING);
            assert_eq!(script.on(Input::SetQuiet(true)), ["quiet true"]);
            script.on(Input::SetQuiet(false));
            assert_eq!(
                script.on(Input::TryAgain),
                ["open", "microphone true", "question: why?", "ask 2: why?"]
            );
            assert_eq!(script.on(Input::TryAgain), NOTHING);

            // Writing a question tries again too.
            script.on(failed(Some(2), problem.clone()));
            assert_eq!(
                script.type_in("and that?"),
                [
                    "open",
                    "microphone true",
                    "question: why?",
                    "question: why? and that?",
                    "ask 3: why? and that? (typed)"
                ]
            );

            let mut script = Script::new();
            script.on(failed(None, problem));
            assert_eq!(
                script.on(Input::TryAgain),
                ["open", "microphone true", "show nothing"]
            );
        }
    }

    #[test]
    fn signed_out_while_speaking() {
        let mut script = Script::new();
        script.on(Input::SpeechStarted);
        script.on(Input::SpeechStarted);
        script.on(heard("why?"));
        assert_eq!(
            script.on(failed(None, Problem::SignedOut)),
            ["question: why?", "microphone false", "notice: SignIn"]
        );
        assert_eq!(
            script.on(Input::TryAgain).last().map(String::as_str),
            Some("ask 1: why?")
        );

        // The words go on from a question that waits.
        let mut script = Script::new();
        script.hear("why is this");
        script.on(failed(Some(1), Problem::Offline));
        script.on(Input::SpeechStarted);
        script.on(Input::SpeechStarted);
        script.on(went_on("why is this cubed"));
        script.on(failed(None, Problem::SignedOut));
        assert_eq!(
            script.on(Input::TryAgain).last().map(String::as_str),
            Some("ask 2: why is this cubed")
        );
    }

    #[test]
    fn signing_in_while_away() {
        let mut script = Script::new();
        script.hear("why?");
        script.on(failed(None, Problem::SignedOut));
        assert_eq!(script.on(Input::NoteLeft), ["show nothing"]);
        assert_eq!(script.on(Input::TryAgain), ["open", "ask 2: why?"]);
        assert_eq!(script.reply("Because."), NOTHING);
        assert_eq!(
            script.on(Input::NoteBack),
            ["microphone true", "question: why?", "say 1: Because."]
        );

        // Back without having signed in.
        let mut script = Script::new();
        script.hear("why?");
        script.on(failed(None, Problem::SignedOut));
        script.on(Input::NoteLeft);
        assert_eq!(script.on(Input::NoteBack), ["notice: SignIn"]);
        assert_eq!(script.talk.state(), State::Stuck);
    }

    #[test]
    fn a_problem_while_away_is_shown_on_coming_back() {
        let mut script = Script::new();
        script.hear("why?");
        script.on(Input::NoteLeft);
        assert_eq!(script.on(failed(Some(1), Problem::Offline)), NOTHING);
        assert_eq!(script.wait(100), NOTHING);
        assert_eq!(
            script.on(Input::NoteBack),
            [
                "microphone true",
                "notice: Offline { asks_later: true }",
                "ask 2: why?"
            ]
        );
    }

    #[test]
    fn claude_stops_once() {
        let mut script = Script::new();
        script.hear("why?");
        script.reply("One.");
        script.sound_all();
        script.hear("and now?");
        script.text("Half a sen");
        assert_eq!(
            script.on(failed(None, Problem::Stopped)),
            ["open", "ask 3: and now?"]
        );
        assert_eq!(script.talk.turns().len(), 1);
        assert_eq!(script.reply("Two."), ["say 2: Two."]);
        script.sound_all();
        script.wait(60);
        assert_eq!(script.on(failed(None, Problem::Stopped)), ["open"]);
    }

    #[test]
    fn claude_stops_while_the_student_goes_on() {
        for (words, ask) in [
            (heard(""), "ask 2: why is this"),
            (heard("cubed"), "ask 2: why is this cubed"),
        ] {
            let mut script = Script::new();
            script.hear("why is this");
            script.on(failed(Some(1), Problem::Offline));
            script.on(Input::SpeechStarted);
            assert_eq!(
                script.on(failed(None, Problem::Stopped)),
                ["question: why is this", "open"]
            );
            assert_eq!(script.on(words).last().map(String::as_str), Some(ask));
        }
    }

    #[test]
    fn a_session_that_is_over_has_nothing_to_say() {
        let mut script = Script::new();
        script.hear("why?");
        script.on(failed(None, Problem::SignedOut));
        for input in [
            failed(None, Problem::Stopped),
            failed(Some(1), Problem::Busy),
            waiting(None, Problem::Offline),
            Input::Partner(PartnerEvent::Ready),
        ] {
            assert_eq!(script.on(input), NOTHING);
        }
        assert_eq!(script.talk.state(), State::Stuck);
    }

    #[test]
    fn claude_stops_twice_in_a_minute() {
        let mut script = Script::new();
        script.hear("why?");
        script.on(failed(None, Problem::Stopped));
        script.wait(29);
        assert_eq!(
            script.on(failed(None, Problem::Stopped)),
            ["notice: ClaudeStopped", "end: ClaudeStopped, 0"]
        );
    }

    #[test]
    fn claude_stops_in_mid_answer() {
        let mut script = asked_why();
        script.sound(5);
        assert_eq!(script.on(failed(None, Problem::Stopped)), NOTHING);
        assert_eq!(script.talk.state(), State::Speaking);
        assert_eq!(
            script.sound_all(),
            [
                "line at 4",
                "show: The length counts.",
                "show: That is all.",
                "broke off: That is all.",
                "keep (cut): why is this -> It is a cube. / The length counts. / That is all.",
                "open",
            ]
        );
        assert_eq!(
            script.hear("and now?").last().map(String::as_str),
            Some("ask 2: and now? (heard: It is a cube. The length counts. That is all.)")
        );

        // The student does not wait for the end.
        let mut script = asked_why();
        script.sound(5);
        script.on(failed(None, Problem::Stopped));
        assert_eq!(
            script.hear("and now?"),
            [
                "stop sound",
                "cut: It is",
                "keep (cut): why is this -> It is",
                "question: and now?",
                "open",
                "ask 2: and now? (heard: It is)",
            ]
        );

        let mut script = asked_why();
        script.sound(5);
        script.on(failed(None, Problem::Stopped));
        assert_eq!(
            script.on(Input::Hush),
            [
                "stop sound",
                "cut: It is",
                "keep (cut): why is this -> It is",
                "open"
            ]
        );
    }

    #[test]
    fn a_complete_answer_is_said_to_its_end() {
        let mut script = asked_why();
        script.done();
        script.sound(5);
        assert_eq!(script.on(failed(None, Problem::SignedOut)), NOTHING);
        assert_eq!(
            script.sound_all().split_off(3),
            [
                "keep: why is this -> It is a cube. / The length counts. / That is all.",
                "microphone false",
                "notice: SignIn",
            ]
        );
    }

    #[test]
    fn no_answer_in_30_seconds() {
        let mut script = Script::new();
        script.hear("why?");
        script.wait(20);
        script.text("Beca");
        assert_eq!(script.wakes_in(), Some(30));
        assert_eq!(script.wait(29), NOTHING);
        assert_eq!(script.wait(1), ["stop claude", "notice: NoAnswer"]);
        assert_eq!(script.text("use.\n"), NOTHING);
        assert_eq!(script.talk.state(), State::Listening);

        // A question that goes on is not given up.
        script.hear("why is this");
        script.on(Input::SpeechStarted);
        assert_eq!(script.wait(40), NOTHING);
        assert_eq!(
            script.on(heard("cubed")).last().map(String::as_str),
            Some("ask 3: why is this cubed (replaces)")
        );
        script.on(Input::SpeechStarted);
        script.now += Duration::from_secs(40);
        assert_eq!(script.on(heard("")), ["stop claude", "notice: NoAnswer"]);

        // What has come is said first.
        let mut script = asked_why();
        assert_eq!(script.wait(30), ["stop claude"]);
        let lines = script.sound_all();
        assert!(lines.contains(&"broke off: That is all.".to_string()));
        assert!(script.talk.turns().iter().all(|turn| turn.cut));
    }

    #[test]
    fn a_slow_model_is_given_more_time() {
        let (mut script, _) = Script::start(TalkOptions {
            patience: Duration::from_secs(120),
            ..options()
        });
        script.hear("why?");
        assert_eq!(script.wait(119), NOTHING);
        script.text("Beca");
        assert_eq!(script.wait(119), NOTHING);
        assert_eq!(script.wait(1), ["stop claude", "notice: NoAnswer"]);
    }

    #[test]
    fn limit_busy_and_too_long() {
        for (problem, notice) in [
            (Problem::Busy, "notice: Busy"),
            (
                Problem::Limit { until: Some(9) },
                "notice: Limit { until: Some(9) }",
            ),
            (Problem::Other("Oh.".to_string()), "notice: NoAnswer"),
        ] {
            let mut script = Script::new();
            script.hear("why?");
            assert_eq!(script.on(failed(Some(1), problem.clone())), [notice]);
            assert_eq!(script.talk.state(), State::Listening);
            assert_eq!(script.wakes_in(), Some(600));
            assert_eq!(
                script.hear("and now?"),
                ["question: and now?", "ask 2: and now?"]
            );
            script.on(failed(None, problem));
            assert_eq!(
                script.hear("and now?"),
                ["question: and now?", "open", "ask 3: and now?"]
            );
        }
    }

    #[test]
    fn a_full_session_is_followed_by_a_new_one() {
        let too_long = |turn| failed(Some(turn), Problem::TooLong);
        let mut script = Script::new();
        script.hear("why?");
        script.reply("Because.");
        script.sound_all();
        script.hear("and now?");
        assert_eq!(script.on(too_long(2)), ["open", "ask 3: and now?"]);
        // A note that is too long for a new one is too long.
        assert_eq!(script.on(too_long(3)), ["notice: TooLong"]);
        assert_eq!(
            script.hear("and now?"),
            ["question: and now?", "open", "ask 4: and now?"]
        );
        assert_eq!(script.reply("Two."), ["say 2: Two."]);

        // When a part of the answer has come, the next question goes to a new one.
        script.sound_all();
        script.hear("and then?");
        script.text("Three.\n");
        script.on(too_long(5));
        assert_eq!(
            script.sound_all(),
            [
                "show: Three.",
                "broke off: Three.",
                "keep (cut): and then? -> Three."
            ]
        );
        assert_eq!(
            script.hear("why?"),
            ["question: why?", "open", "ask 6: why? (heard: Three.)"]
        );
    }

    #[test]
    fn a_program_that_cannot_be_used_is_not_started_again() {
        let mut script = Script::new();
        assert_eq!(
            script.on(failed(None, Problem::Unusable)),
            ["notice: ClaudeUnusable", "end: ClaudeUnusable, 0"]
        );
    }

    #[test]
    fn an_old_program_is_still_unusable_for_the_voice() {
        let end = |problem: Problem| {
            let at_the_start = Script::new().on(failed(None, problem.clone()));
            let mut script = Script::new();
            script.hear("Why?");
            script.text("One.\nTwo");
            (at_the_start, script.on(failed(None, problem)))
        };
        let (at_the_start, in_an_answer) = end(Problem::TooOld);
        assert_eq!(
            at_the_start,
            ["notice: ClaudeUnusable", "end: ClaudeUnusable, 0"]
        );
        assert_eq!((at_the_start, in_an_answer), end(Problem::Unusable));
        for is_asked in [true, false] {
            assert_eq!(
                Notice::of(Problem::TooOld, is_asked),
                Notice::ClaudeUnusable
            );
        }
    }

    #[test]
    fn microphone_troubles() {
        for (trouble, notice) in [
            (Trouble::NoMicrophone, "notice: NoMicrophone"),
            (Trouble::MicrophoneBusy, "notice: MicrophoneBusy"),
            (Trouble::MicrophoneRefused, "notice: MicrophoneRefused"),
            (Trouble::NoSoundArriving, "notice: NoSoundArriving"),
        ] {
            let mut script = Script::new();
            assert_eq!(script.on(Input::Trouble(trouble)), [notice]);
            assert_eq!(script.on(Input::Trouble(trouble)), NOTHING);
            assert_eq!(script.talk.state(), State::CannotHear);
            script.type_in("why?");
            script.reply("One.");
            script.sound_all();
            assert_eq!(script.talk.turns().len(), 1);
            assert_eq!(script.talk.state(), State::CannotHear);
            script.on(Input::MicrophoneBack);
            assert_eq!(script.talk.state(), State::Listening);
            script.on(Input::Trouble(trouble));
            assert_eq!(script.on(Input::MicrophoneBack), ["show nothing"]);

            // In the middle of a clip.
            script.hear("why");
            script.on(Input::SpeechStarted);
            assert_eq!(script.reply("One."), NOTHING);
            assert_eq!(script.on(Input::Trouble(trouble)), ["say 2: One.", notice]);
            assert_eq!(script.talk.state(), State::Thinking);
            script.sound(2);
            script.on(Input::MicrophoneBack);
            // The words were not lost after all.
            assert_eq!(
                script.on(Input::SpeechStarted),
                ["stop sound", "cut: ", "goes on"]
            );
            assert_eq!(script.on(heard("")), NOTHING);
            assert_eq!(
                script.on(heard("is it")).last().map(String::as_str),
                Some("ask 3: why is it (replaces)")
            );
        }
    }

    #[test]
    fn words_that_wait_are_asked_when_the_microphone_is_lost() {
        let mut script = Script::new();
        script.on(Input::SpeechStarted);
        script.on(Input::SpeechStarted);
        script.on(heard("why?"));
        assert_eq!(
            script.on(Input::Trouble(Trouble::NoMicrophone)),
            ["question: why?", "ask 1: why?", "notice: NoMicrophone"]
        );
    }

    #[test]
    fn speech_program_stops() {
        let mut script = asked_why();
        script.sound(5);
        script.on(Input::SpeechStarted);
        assert_eq!(
            script.on(Input::Trouble(Trouble::SpeechProgramStopped)),
            ["microphone false", "notice: SpeechProgramStopped"]
        );
        assert_eq!(script.talk.state(), State::Thinking);
        assert_eq!(
            script.done(),
            [
                "line at 4",
                "answer: It is a cube. / The length counts. / That is all.",
                "keep: why is this -> It is a cube. / The length counts. / That is all.",
            ]
        );
        assert_eq!(script.talk.state(), State::CannotHear);
        script.type_in("and now?");
        assert_eq!(
            script.reply("Two."),
            ["answer: Two.", "keep: and now? -> Two."]
        );
        script.on(Input::SetQuiet(true));
        assert_eq!(
            script.on(Input::SetQuiet(false)),
            ["quiet false", "notice: SpeechProgramStopped"]
        );
        assert_eq!(
            script.on(Input::SpeechReady),
            ["listen en", "microphone true", "answer: Two."]
        );
        assert_eq!(script.talk.state(), State::Listening);

        let mut script = Script::new();
        script.on(Input::Trouble(Trouble::SpeechProgramStopped));
        assert_eq!(
            script.on(Input::SpeechReady),
            ["listen en", "microphone true", "show nothing"]
        );
        script.on(Input::Trouble(Trouble::SpeechProgramStopped));
        script.on(Input::SetQuiet(true));
        script.on(Input::NoteLeft);
        script.on(Input::SpeechReady);
        script.on(Input::SetQuiet(false));
        assert_eq!(
            script.on(Input::NoteBack),
            ["microphone true", "notice: Speaking"]
        );
    }

    #[test]
    fn the_speech_program_comes_back() {
        let mut script = Script::new();
        script.on(Input::SpeechStarted);
        assert_eq!(script.on(Input::SpeechProgramRestarted), ["listen en"]);
        assert_eq!(script.talk.state(), State::Listening);
        assert_eq!(script.on(heard("why")), NOTHING);

        let mut script = asked_why();
        script.sound_one();
        script.sound(5);
        for ids in [(4, 5), (6, 7), (8, 9)] {
            assert_eq!(
                script.on(Input::SpeechProgramRestarted),
                [
                    "stop sound".to_string(),
                    "listen en".to_string(),
                    format!("say {}: The length counts.", ids.0),
                    format!("say {}: That is all.", ids.1),
                ]
            );
            script.sound(5);
        }
    }

    #[test]
    fn no_loudspeaker_writes() {
        let mut script = asked_why();
        script.done();
        script.sound(5);
        assert_eq!(
            script.on(Input::Trouble(Trouble::NoSpeaker)),
            [
                "stop sound",
                "line at 4",
                "answer: It is a cube. / The length counts. / That is all.",
                "keep: why is this -> It is a cube. / The length counts. / That is all.",
                "notice: NoSpeaker",
            ]
        );
        assert_eq!(script.talk.state(), State::Listening);
        script.hear("and now?");
        assert_eq!(script.text("One.\n"), NOTHING);
        // This answer was begun in writing.
        assert_eq!(script.on(Input::LoudspeakerBack), NOTHING);
        assert_eq!(script.done(), ["answer: One.", "keep: and now? -> One."]);
        script.hear("and then?");
        assert_eq!(script.reply("Two."), ["say 4: Two."]);
        script.sound_all();

        script.on(Input::Trouble(Trouble::NoSpeaker));
        assert_eq!(script.on(Input::LoudspeakerBack), ["show nothing"]);

        // A loudspeaker that came back while nobody was there is not told.
        script.on(Input::Trouble(Trouble::NoSpeaker));
        script.on(Input::NoteLeft);
        script.on(Input::NoteBack);
        script.hear("and then?");
        assert_eq!(script.reply("Two."), ["say 5: Two."]);

        script.sound_all();
        script.on(Input::Trouble(Trouble::NoSpeaker));
        script.on(Input::SetQuiet(true));
        script.on(Input::NoteLeft);
        script.on(Input::SetQuiet(false));
        assert_eq!(
            script.on(Input::NoteBack),
            ["microphone true", "notice: Speaking"]
        );

        let mut script = Script::quiet();
        assert_eq!(script.on(Input::Trouble(Trouble::NoSpeaker)), NOTHING);
        assert_eq!(
            script.on(Input::SetQuiet(false)),
            ["quiet false", "notice: NoSpeaker"]
        );
    }

    #[test]
    fn a_voice_that_fails_writes_until_the_sound_is_opened_anew() {
        let mut script = asked_why();
        script.done();
        assert_eq!(
            script.on(Input::Trouble(Trouble::NoVoice)).last(),
            Some(&"notice: NoVoice".to_string())
        );
        script.on(Input::SetQuiet(true));
        assert_eq!(
            script.on(Input::SetQuiet(false)),
            ["quiet false", "notice: NoVoice"]
        );
        script.on(Input::NoteLeft);
        script.on(Input::NoteBack);
        script.hear("and now?");
        assert_eq!(script.reply("Two."), ["say 4: Two."]);
    }

    /// One of everything that can happen, with ids that fit this moment.
    fn everything(script: &Script) -> Vec<Vec<Input>> {
        let turn = TurnId(script.talk.last_turn);
        let mut all = vec![
            vec![Input::SpeechStarted],
            vec![Input::SpeechStarted, Input::SpeechStarted],
            vec![Input::Typed("And that?".to_string())],
            vec![Input::Hush],
            vec![Input::SetQuiet(true)],
            vec![Input::SetQuiet(false)],
            vec![Input::End],
            vec![Input::NoteLeft],
            vec![Input::NoteBack],
            vec![Input::NoteLeft, Input::NoteBack],
            vec![Input::TryAgain],
            vec![Input::Tick],
            vec![Input::MicrophoneBack],
            vec![Input::LoudspeakerBack],
            vec![Input::SpeechProgramRestarted],
            vec![Input::SpeechReady],
            vec![Input::Partner(PartnerEvent::Ready)],
            vec![Input::Partner(PartnerEvent::Text {
                turn,
                text: "@at 7\nMore of it.\n".to_string(),
            })],
            vec![Input::Partner(PartnerEvent::Text {
                turn,
                text: "@none\n".to_string(),
            })],
            vec![Input::Partner(PartnerEvent::Done { turn })],
        ];
        for text in ["", "And now?", "Stop.", "quiet", "speak", "in French"] {
            let mut joined = "Why? ".to_string();
            joined.push_str(text);
            for words in [heard(text), went_on(&joined)] {
                all.push(vec![words.clone()]);
                all.push(vec![Input::SpeechStarted, words]);
            }
        }
        for trouble in [
            Trouble::NoMicrophone,
            Trouble::MicrophoneBusy,
            Trouble::MicrophoneRefused,
            Trouble::NoSoundArriving,
            Trouble::NoSpeaker,
            Trouble::NoVoice,
            Trouble::SpeechProgramStopped,
        ] {
            all.push(vec![Input::Trouble(trouble)]);
        }
        for problem in [
            Problem::NotInstalled,
            Problem::SignedOut,
            Problem::Unavailable("No.".to_string()),
            Problem::Offline,
            Problem::Busy,
            Problem::Limit { until: None },
            Problem::TooLong,
            Problem::Stopped,
            Problem::TooOld,
            Problem::Unusable,
            Problem::Other("No.".to_string()),
        ] {
            all.push(vec![failed(None, problem.clone())]);
            all.push(vec![failed(Some(turn.0), problem)]);
        }
        for problem in [Problem::Offline, Problem::Busy] {
            all.push(vec![waiting(None, problem.clone())]);
            all.push(vec![waiting(Some(turn.0), problem)]);
        }
        if let Some(id) = script.to_say.front().copied() {
            all.push(vec![Input::SoundReached { id, spoken: 4 }]);
        }
        all
    }

    #[test]
    fn everything_at_every_moment() {
        type Step = fn(&mut Script) -> Vec<String>;
        let steps: [Step; 14] = [
            |script| script.on(Input::SpeechStarted),
            |script| script.on(heard("Why?")),
            |script| script.text("One and one.\nTwo"),
            |script| script.sound_if_any(5),
            |script| script.text(" and two.\n"),
            |script| script.finish_if_any(),
            |script| script.sound_if_any(0),
            |script| script.reply("Three and three."),
            |script| script.finish_if_any(),
            |script| script.sound_if_any(8),
            |script| script.finish_if_any(),
            |script| script.type_in("And then?"),
            |script| script.reply("Four."),
            |script| script.sound_all(),
        ];
        let start = |quiet, speech| {
            Script::start(TalkOptions {
                quiet,
                speech,
                ..options()
            })
            .0
        };
        for (quiet, speech) in [(false, true), (true, true), (false, false)] {
            for moment in 0..=steps.len() {
                let reach = || {
                    let mut script = start(quiet, speech);
                    for step in steps.iter().take(moment) {
                        step(&mut script);
                    }
                    script
                };
                for inputs in everything(&reach()) {
                    for (times, seconds) in [(1, 0), (2, 0), (1, 5), (1, 30), (2, 601)] {
                        let mut script = reach();
                        for input in std::iter::repeat_n(&inputs, times).flatten() {
                            script.on(input.clone());
                        }
                        script.wait(seconds);
                        for step in steps.iter().skip(moment) {
                            step(&mut script);
                        }
                        script.goes_on_or_ends();
                    }
                }
            }
        }
    }

    #[test]
    fn everything_in_any_order() {
        let mut random = StdRng::seed_from_u64(31);
        for _ in 0..200 {
            let (mut script, _) = Script::start(TalkOptions {
                quiet: random.random_bool(0.2),
                speech: random.random_bool(0.9),
                ..options()
            });
            for _ in 0..60 {
                match random.random_range(0..10) {
                    0 => {
                        let wait = [0, 1, 4, 10, 30, 59, 300];
                        script.wait(wait[random.random_range(0..wait.len())]);
                    }
                    1 => {
                        script.sound_if_any(random.random_range(0..12));
                    }
                    2 => {
                        script.finish_if_any();
                    }
                    3 => {
                        script.hear("Why is it so?");
                    }
                    4 => {
                        script.text("One of them. And");
                    }
                    5 => {
                        script.reply("The other.");
                    }
                    _ => {
                        let mut all = everything(&script);
                        // Most would be over before anything has happened.
                        all.retain(|inputs| inputs != &[Input::End] || random.random_bool(0.1));
                        for input in all.swap_remove(random.random_range(0..all.len())) {
                            script.on(input);
                        }
                    }
                }
            }
            script.goes_on_or_ends();
        }
    }

    #[test]
    fn earlier_text_holds_the_last_twenty() {
        assert_eq!(earlier_text(&[]), None);

        let mut script = Script::new();
        script.hear("Why the four?");
        script.reply("@at 31\nThe [[4|four]] is for the sides.\nThere are [[n|n]] of them.\n");
        script.sound_all();
        let turn = script.talk.turns().first().expect("a turn").clone();
        assert_eq!(
            earlier_text(std::slice::from_ref(&turn)).as_deref(),
            Some("Student: Why the four?\nYou: The four is for the sides. There are n of them.")
        );

        let turns: Vec<_> = (1..=23)
            .map(|number| Turn {
                question: format!("Question {number}."),
                cut: number == 23,
                ..turn.clone()
            })
            .collect();
        let text = earlier_text(&turns).expect("a text");
        assert_eq!(text.matches("Student: ").count(), 20);
        assert!(text.starts_with("Student: Question 4.\n"));
        assert!(text.contains("Student: Question 23.\nYou, interrupted: The four"));

        let (script, _) = Script::start(TalkOptions {
            earlier: turns.clone(),
            ..options()
        });
        assert_eq!(script.talk.turns(), turns);
    }

    #[test]
    fn nothing_comes_after_the_end() {
        let (mut script, _) = Script::start(TalkOptions {
            earlier: vec![Turn {
                question: "Before?".to_string(),
                typed: false,
                answer: Vec::new(),
                cut: false,
            }],
            ..options()
        });
        script.hear("Why?");
        script.reply("One.");
        script.sound_all();
        assert_eq!(script.on(Input::End), ["end: Asked, 1"]);
        assert_eq!(script.talk.state(), State::Ended);
        assert_eq!(script.hear("Hello?"), NOTHING);
        assert_eq!(script.on(Input::End), NOTHING);
    }
}
