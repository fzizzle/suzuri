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
    MicrophoneRefused,
    NoSoundArriving,
    NoSpeaker,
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

#[derive(Clone, Debug, PartialEq)]
pub enum Show {
    Question(String),
    Sentence(Sentence),
    /// The part of the sentence on screen that was heard.
    Cut(Sentence),
    /// All of a written answer.
    Answer(Vec<Sentence>),
    Notice(Notice),
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    NotInstalled,
    SignIn,
    Unavailable(String),
    Offline,
    Busy,
    Limit {
        /// In seconds since the start of 1970.
        until: Option<i64>,
    },
    NoAnswer,
    TooLong,
    ClaudeStopped,
    NoMicrophone,
    MicrophoneRefused,
    NoSoundArriving,
    NoSpeaker,
    SpeechProgramStopped,
    NeedsSpeechFiles,
    Quiet,
    Speaking,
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
}

#[derive(Debug)]
pub struct Talk {
    started: Instant,
    ended: bool,
    /// The microphone and the voice are wanted and there.
    speech: bool,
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
    /// The last text that was understood is part of the question. If not, a text
    /// that goes on from it does not hold the question.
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
    last_words_at: Instant,
    away_since: Option<Instant>,
}

/// Something the microphone hears.
#[derive(Debug)]
struct Clip {
    /// The words of the last two sentences, when it began while one sounded.
    over: Vec<String>,
    /// `Output::GoesOn` was given for it.
    goes_on: bool,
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

/// The answer to the last question, until it is over.
#[derive(Debug)]
struct Answer {
    turn: TurnId,
    question: Question,
    /// The parts of `question`.
    said: Vec<Said>,
    /// A new text for the last spoken part, from somebody who went on. Not asked yet.
    restated: Option<String>,
    reply: Reply,
    not_for_me: bool,
    done: bool,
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
    fn new(turn: TurnId, question: Question, said: Vec<Said>) -> Self {
        Self {
            turn,
            question,
            said,
            restated: None,
            reply: Reply::new(),
            not_for_me: false,
            done: false,
            sentences: Vec::new(),
            written: false,
            finished: 0,
            given_to_voice: VecDeque::new(),
            sounds: false,
            reached: 0,
            interruptions: 0,
        }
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
            microphone: options.speech,
            quiet: options.quiet,
            language: options.language,
            clips: VecDeque::new(),
            unsent: Vec::new(),
            last_text_counts: false,
            heard_before: None,
            answer: None,
            last_turn: 0,
            last_sentence: 0,
            earlier_turns: options.earlier.len(),
            turns: options.earlier,
            page: None,
            last_words_at: now,
            away_since: None,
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
        outputs
    }

    fn take(&mut self, input: Input, now: Instant, outputs: &mut Vec<Output>) {
        match input {
            Input::SpeechStarted => self.speech_started(outputs),
            Input::Heard {
                text,
                language,
                goes_on,
            } => self.heard(&text, language, goes_on, now, outputs),
            Input::Typed(text) => {
                if holds_words(&text) {
                    self.last_words_at = now;
                    self.interrupt(outputs);
                    self.unsent.push(Said {
                        text: text.trim().to_string(),
                        typed: true,
                    });
                    self.ask(outputs);
                }
            }
            Input::Hush => {
                if self.away_since.is_none()
                    && self.answer.as_ref().is_some_and(Answer::is_being_heard)
                {
                    self.stop(outputs);
                }
            }
            Input::SoundReached { id, spoken } => self.sound_reached(id, spoken, outputs),
            Input::SoundFinished(id) => self.sound_finished(id, now, outputs),
            Input::Partner(event) => self.partner(event, outputs),
            Input::Trouble(trouble) => self.show(Show::Notice(trouble.notice()), outputs),
            Input::SetQuiet(quiet) => {
                // The setting that this writes comes back as an input.
                if quiet != self.quiet {
                    self.set_quiet(quiet, outputs);
                }
            }
            Input::End => self.end(EndReason::Asked, now, outputs),
            Input::SpeechReady => {
                if !self.speech {
                    self.speech = true;
                    outputs.push(Output::Listen(self.language));
                    self.set_microphone(outputs);
                    self.take_off(Notice::NeedsSpeechFiles, outputs);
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
                    self.go_on(outputs);
                }
            }
            Input::MicrophoneBack
            | Input::SpeechProgramRestarted
            | Input::TryAgain
            | Input::Tick => {}
        }
    }

    /// When to send `Input::Tick`.
    pub fn next_wake(&self) -> Option<Instant> {
        (!self.ended).then(|| self.ends_at().0)
    }

    pub fn state(&self) -> State {
        if self.ended {
            State::Ended
        } else if self.away_since.is_some() {
            State::Away
        } else if self.is_hearing() {
            State::Hearing
        } else {
            match &self.answer {
                Some(answer) if answer.is_being_heard() => State::Speaking,
                Some(_) => State::Thinking,
                None => State::Listening,
            }
        }
    }

    /// All that were kept, those of the earlier talk first.
    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }

    fn speaks(&self) -> bool {
        self.speech && !self.quiet
    }

    fn is_hearing(&self) -> bool {
        !self.clips.is_empty()
    }

    fn ends_at(&self) -> (Instant, EndReason) {
        match self.away_since {
            Some(since) => (since + AWAY, EndReason::Away),
            None => (self.last_words_at + SILENCE, EndReason::Silence),
        }
    }

    fn time_passes(&mut self, now: Instant, outputs: &mut Vec<Output>) {
        let (at, reason) = self.ends_at();
        if now >= at {
            self.end(reason, now, outputs);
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
    }

    /// Takes a notice off the page that is not true any more.
    fn take_off(&mut self, notice: Notice, outputs: &mut Vec<Output>) {
        if self.page == Some(Show::Notice(notice)) {
            let question = self.unanswered().map(|answer| answer.question.text.clone());
            self.show(question.map_or(Show::Nothing, Show::Question), outputs);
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
        // The page is cleared, and still it is known what stood there.
        outputs.push(Output::Show(Show::Nothing));
        if !matches!(self.page, Some(Show::Answer(_))) {
            self.page = None;
        }
    }

    fn show_page_again(&mut self, outputs: &mut Vec<Output>) {
        let question = self.unanswered().map(|answer| answer.question.text.clone());
        let show = match self.page.take() {
            Some(show @ (Show::Answer(_) | Show::Notice(_))) => Some(show),
            _ => question.map(Show::Question),
        };
        if let Some(show) = show {
            self.show(show, outputs);
        }
    }

    /// Opens or closes the microphone, if that has to change. Closing it makes the
    /// speech program forget the clips.
    fn set_microphone(&mut self, outputs: &mut Vec<Output>) {
        let microphone = self.speech && self.away_since.is_none();
        if microphone != self.microphone {
            self.microphone = microphone;
            self.clips.clear();
            outputs.push(Output::Microphone(microphone));
        }
    }

    fn set_quiet(&mut self, quiet: bool, outputs: &mut Vec<Output>) {
        if quiet {
            self.interrupt(outputs);
        }
        self.quiet = quiet;
        outputs.push(Output::Quiet(quiet));
        self.show_quiet(outputs);
        self.go_on(outputs);
    }

    fn show_quiet(&mut self, outputs: &mut Vec<Output>) {
        let notice = if self.quiet {
            Notice::Quiet
        } else if !self.speech {
            Notice::NeedsSpeechFiles
        } else {
            Notice::Speaking
        };
        self.show(Show::Notice(notice), outputs);
    }

    fn speech_started(&mut self, outputs: &mut Vec<Output>) {
        if !self.microphone {
            return;
        }
        let over = self.answer.as_ref().map(Answer::words_in_the_air);
        self.clips.push_back(Clip {
            over: over.unwrap_or_default(),
            goes_on: false,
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
        // What this text holds once more.
        let before = last_spoken(&self.unsent)
            .or_else(|| self.unanswered()?.last_spoken())
            .filter(|_| goes_on && self.last_text_counts);
        let words = words(text);
        let words_before = before.map(self::words).unwrap_or_default();
        let new_words = words
            .strip_prefix(words_before.as_slice())
            .unwrap_or(&words);
        let is_new = !new_words.is_empty()
            && before.map(letters_and_digits) != Some(letters_and_digits(text))
            && !is_echo(new_words, &clip.over);
        let replaces = before.is_some();
        if !replaces && !text.is_empty() {
            self.last_text_counts = is_new;
        }
        if is_new {
            self.language = language;
            self.last_words_at = now;
            self.add_text(text.to_string(), replaces);
            if self.is_hearing() {
                self.show_unsent(outputs);
                // Only now, because after a cough it would go on from a question
                // that was answered long ago.
                self.let_last_clip_go_on(outputs);
            }
        }
        self.decide(outputs);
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
    fn decide(&mut self, outputs: &mut Vec<Output>) {
        if self.is_hearing() {
            return;
        }
        let restated = self
            .unanswered()
            .and_then(|answer| answer.restated.as_deref());
        let command = match restated {
            None => Command::read(&joined(&self.unsent)),
            // It holds the question that was asked before the command.
            Some(text) if self.unsent.is_empty() => Command::read(last_sentence(text)),
            Some(_) => None,
        };
        if let Some(command) = command {
            if !mem::take(&mut self.unsent).is_empty() {
                self.last_text_counts = false;
            }
            if let Some(answer) = &mut self.answer {
                answer.restated = None;
            }
            self.obey(command, outputs);
        } else if restated.is_some() || !self.unsent.is_empty() {
            self.ask(outputs);
        } else {
            self.go_on(outputs);
        }
    }

    fn obey(&mut self, command: Command, outputs: &mut Vec<Output>) {
        match command {
            Command::Quiet(quiet) if quiet != self.quiet => self.set_quiet(quiet, outputs),
            Command::Quiet(_) => {
                self.show_quiet(outputs);
                self.go_on(outputs);
            }
            Command::Stop => self.stop(outputs),
            Command::Language(language) => {
                if language != self.language {
                    self.language = language;
                    outputs.push(Output::Listen(language));
                }
                self.go_on(outputs);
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

    fn ask(&mut self, outputs: &mut Vec<Output>) {
        let mut said = mem::take(&mut self.unsent);
        let mut heard = self.heard_before.take();
        let mut replaces = false;
        if let Some(unanswered) = self.unanswered() {
            said.splice(0..0, unanswered.said_so_far());
            heard = unanswered.question.heard.clone();
            replaces = true;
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
        // After `Keep`, which lets the words on the page leave after a while.
        self.show(Show::Question(question.text.clone()), outputs);
        self.last_turn += 1;
        let turn = TurnId(self.last_turn);
        self.answer = Some(Answer::new(turn, question.clone(), said));
        outputs.push(Output::Ask { turn, question });
    }

    fn stop(&mut self, outputs: &mut Vec<Output>) {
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
            self.show(Show::Nothing, outputs);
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
        if !answer.done {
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
        let cut = !answer.done || heard != answer.sentences;
        let text = spoken_together(&heard);
        self.keep(answer.question, heard, cut, outputs);
        cut.then_some(text)
    }

    fn partner(&mut self, event: PartnerEvent, outputs: &mut Vec<Output>) {
        match event {
            PartnerEvent::Text { turn, text } => {
                self.read(turn, |reply| reply.push(&text), false, outputs)
            }
            PartnerEvent::Done { turn } => self.read(turn, Reply::finish, true, outputs),
            PartnerEvent::Failed { turn, problem } => {
                if turn.is_none() || turn == self.answer.as_ref().map(|answer| answer.turn) {
                    self.interrupt(outputs);
                    if let Some(answer) = self.answer.take() {
                        self.heard_before = self.keep_heard_part(answer, outputs);
                    }
                    self.show(Show::Notice(problem.into()), outputs);
                }
            }
            PartnerEvent::Waiting { problem, .. } => {
                self.show(Show::Notice(problem.into()), outputs)
            }
            PartnerEvent::Ready => {}
        }
    }

    fn read(
        &mut self,
        turn: TurnId,
        read: impl FnOnce(&mut Reply) -> Vec<Part>,
        done: bool,
        outputs: &mut Vec<Output>,
    ) {
        let Some(answer) = self
            .answer
            .as_mut()
            .filter(|answer| answer.turn == turn && !answer.done)
        else {
            return;
        };
        answer.done = done;
        for part in read(&mut answer.reply) {
            match part {
                Part::NotForMe => answer.not_for_me = true,
                Part::Sentence(sentence) => answer.sentences.push(sentence),
            }
        }
        self.go_on(outputs);
    }

    /// Does all that can be done with the answer now: say what has come, write it,
    /// or bring it to its end.
    fn go_on(&mut self, outputs: &mut Vec<Output>) {
        let speaks = self.speaks();
        let is_held = self.is_hearing() || self.away_since.is_some();
        let Some(answer) = &mut self.answer else {
            return;
        };
        answer.written |= !speaks && !answer.sentences.is_empty();
        if is_held {
            return;
        }
        if !answer.written {
            self.give_to_voice(outputs);
        }
        let is_over = |answer: &mut Answer| {
            answer.not_for_me
                || answer.done && (answer.written || answer.finished == answer.sentences.len())
        };
        let Some(answer) = self.answer.take_if(is_over) else {
            return;
        };
        if answer.not_for_me && !answer.question.typed {
            self.show(Show::Nothing, outputs);
        } else if answer.sentences.is_empty() {
            self.show(Show::Notice(Notice::NoAnswer), outputs);
        } else {
            if answer.written {
                let mut places = answer
                    .sentences
                    .iter()
                    .filter_map(|sentence| sentence.at.clone());
                outputs.extend(places.next().map(Output::MoveLine));
                self.show(Show::Answer(answer.sentences.clone()), outputs);
            }
            self.keep(answer.question, answer.sentences, false, outputs);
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
        self.go_on(outputs);
    }
}

impl Trouble {
    fn notice(self) -> Notice {
        match self {
            Self::NoMicrophone => Notice::NoMicrophone,
            Self::MicrophoneRefused => Notice::MicrophoneRefused,
            Self::NoSoundArriving => Notice::NoSoundArriving,
            Self::NoSpeaker => Notice::NoSpeaker,
            Self::SpeechProgramStopped => Notice::SpeechProgramStopped,
        }
    }
}

impl From<Problem> for Notice {
    fn from(problem: Problem) -> Self {
        match problem {
            Problem::NotInstalled => Self::NotInstalled,
            Problem::SignedOut => Self::SignIn,
            Problem::Unavailable(message) => Self::Unavailable(message),
            Problem::Offline => Self::Offline,
            Problem::Busy => Self::Busy,
            Problem::Limit { until } => Self::Limit { until },
            Problem::TooLong => Self::TooLong,
            Problem::Stopped => Self::ClaudeStopped,
            Problem::Other(_) => Self::NoAnswer,
        }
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

    /// Plays a talk. Every step gives what it led to as short lines.
    struct Script {
        talk: Talk,
        now: Instant,
        /// What the player has to say.
        to_say: VecDeque<SentenceId>,
    }

    impl Script {
        fn start(options: TalkOptions) -> (Self, Vec<String>) {
            let now = Instant::now();
            let (talk, outputs) = Talk::start(options, now);
            let mut script = Self {
                talk,
                now,
                to_say: VecDeque::new(),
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
            let outputs = self.talk.handle(input, self.now);
            self.lines(outputs)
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
            Output::Show(Show::Answer(sentences)) => format!("answer: {}", all(sentences)),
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
            ("Why is this? In French.", "listen fr"),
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
            if last == "listen fr" {
                assert_eq!(script.text("So.\nTo"), ["say 1 in French: So."]);
            }
        }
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
        assert_eq!(script.hear("Speak French."), ["listen fr"]);
        script.on(Input::SpeechStarted);
        assert_eq!(
            script.on(Input::Heard {
                text: "en anglais".to_string(),
                language: Language::French,
                goes_on: false,
            }),
            ["listen en"]
        );
        assert_eq!(script.hear("in English"), NOTHING);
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
