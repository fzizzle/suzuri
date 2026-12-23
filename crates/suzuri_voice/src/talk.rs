//! Every rule of the conversation, without a window, a clock or a network: inputs
//! go in, outputs come out, and whoever owns the `Talk` carries them out in order.

use std::{
    collections::VecDeque,
    mem,
    time::{Duration, Instant},
};

use crate::{
    language::Language,
    partner::{PartnerEvent, Problem, Question, TurnId},
    reply::{At, Part, Reply, Sentence},
};

/// How many turns of an earlier talk a new session is told about.
const EARLIER_TURNS: usize = 20;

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
    hears: bool,
    can_speak: bool,
    quiet: bool,
    /// The one heard last, for sentences that do not show their own.
    language: Language,
    /// Clips that have begun and whose words are not known yet. Nothing is decided
    /// while there are any.
    open_clips: usize,
    /// What was heard since the last question went out.
    unsent: Vec<String>,
    answer: Option<Answer>,
    last_turn: u64,
    last_sentence: u64,
    turns: Vec<Turn>,
    earlier_turns: usize,
}

/// The answer to the last question, until it is over.
#[derive(Debug)]
struct Answer {
    turn: TurnId,
    question: Question,
    reply: Reply,
    not_for_me: bool,
    done: bool,
    sentences: Vec<Sentence>,
    /// How many of `sentences` are over.
    finished: usize,
    /// Those after the finished ones that were given to the voice.
    given_to_voice: VecDeque<SentenceId>,
    /// The first of `given_to_voice` can be heard.
    sounds: bool,
}

impl Answer {
    fn new(turn: TurnId, question: Question) -> Self {
        Self {
            turn,
            question,
            reply: Reply::new(),
            not_for_me: false,
            done: false,
            sentences: Vec::new(),
            finished: 0,
            given_to_voice: VecDeque::new(),
            sounds: false,
        }
    }

    fn is_being_heard(&self) -> bool {
        self.sounds || self.finished > 0
    }

    fn show_next(&self, outputs: &mut Vec<Output>) {
        if let Some(sentence) = self.sentences.get(self.finished) {
            outputs.extend(sentence.at.clone().map(Output::MoveLine));
            outputs.push(Output::Show(Show::Sentence(sentence.clone())));
        }
    }

    fn finish_next(&mut self) {
        self.finished += 1;
        self.sounds = false;
    }
}

impl Talk {
    pub fn start(options: TalkOptions, now: Instant) -> (Self, Vec<Output>) {
        let talk = Self {
            started: now,
            ended: false,
            hears: options.speech,
            can_speak: options.speech,
            quiet: options.quiet,
            language: options.language,
            open_clips: 0,
            unsent: Vec::new(),
            answer: None,
            last_turn: 0,
            last_sentence: 0,
            earlier_turns: options.earlier.len(),
            turns: options.earlier,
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
        match input {
            Input::SpeechStarted => {
                if self.hears {
                    self.open_clips += 1;
                }
            }
            Input::Heard { text, language } => self.heard(text, language, &mut outputs),
            Input::Typed(text) => {
                if holds_words(&text) {
                    self.add_question(text, &mut outputs);
                    outputs.push(self.ask(true));
                }
            }
            Input::SoundReached { id, .. } => self.sound_reached(id, &mut outputs),
            Input::SoundFinished(id) => self.sound_finished(id, &mut outputs),
            Input::Partner(event) => self.partner(event, &mut outputs),
            Input::Trouble(trouble) => outputs.push(show_notice(trouble.notice())),
            Input::SetQuiet(quiet) => {
                self.quiet = quiet;
                outputs.push(Output::Quiet(quiet));
            }
            Input::End => {
                self.ended = true;
                outputs.push(Output::End(Ending {
                    reason: EndReason::Asked,
                    questions: self.turns.len() - self.earlier_turns,
                    lasted: now.duration_since(self.started),
                }));
            }
            Input::Hush
            | Input::MicrophoneBack
            | Input::SpeechProgramRestarted
            | Input::SpeechReady
            | Input::NoteLeft
            | Input::NoteBack
            | Input::TryAgain
            | Input::Tick => {}
        }
        outputs
    }

    /// When to send `Input::Tick`.
    pub fn next_wake(&self) -> Option<Instant> {
        None
    }

    pub fn state(&self) -> State {
        if self.ended {
            State::Ended
        } else if self.open_clips > 0 {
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

    fn heard(&mut self, text: String, language: Language, outputs: &mut Vec<Output>) {
        if self.open_clips == 0 {
            return;
        }
        self.open_clips -= 1;
        if holds_words(&text) {
            self.language = language;
            self.add_question(text, outputs);
        }
        if self.open_clips > 0 {
            return;
        }
        if self.unsent.is_empty() {
            self.go_on(outputs);
        } else {
            outputs.push(self.ask(false));
        }
    }

    fn add_question(&mut self, text: String, outputs: &mut Vec<Output>) {
        self.unsent.push(text.trim().to_string());
        outputs.push(Output::Show(Show::Question(self.unsent.join(" "))));
    }

    fn ask(&mut self, typed: bool) -> Output {
        let question = Question {
            text: mem::take(&mut self.unsent).join(" "),
            typed,
            replaces: false,
            heard: None,
        };
        self.last_turn += 1;
        let turn = TurnId(self.last_turn);
        self.answer = Some(Answer::new(turn, question.clone()));
        Output::Ask { turn, question }
    }

    fn partner(&mut self, event: PartnerEvent, outputs: &mut Vec<Output>) {
        match event {
            PartnerEvent::Text { turn, text } => {
                self.read(turn, |reply| reply.push(&text), false, outputs)
            }
            PartnerEvent::Done { turn } => self.read(turn, Reply::finish, true, outputs),
            PartnerEvent::Failed { turn, problem } => {
                if turn.is_none() || turn == self.answer.as_ref().map(|answer| answer.turn) {
                    self.answer = None;
                    outputs.push(show_notice(problem.into()));
                }
            }
            PartnerEvent::Waiting { problem, .. } => outputs.push(show_notice(problem.into())),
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
        if self.open_clips > 0 {
            return;
        }
        let speaks = self.can_speak && !self.quiet;
        let Some(answer) = &mut self.answer else {
            return;
        };
        if speaks {
            while let Some(sentence) = answer
                .sentences
                .get(answer.finished + answer.given_to_voice.len())
            {
                if sentence.pieces.is_empty() {
                    if !answer.given_to_voice.is_empty() {
                        break;
                    }
                    answer.show_next(outputs);
                    answer.finish_next();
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
        let is_over = answer.not_for_me
            || answer.done && (!speaks || answer.finished == answer.sentences.len());
        if !is_over {
            return;
        }
        let Some(answer) = self.answer.take() else {
            return;
        };
        if answer.not_for_me && !answer.question.typed {
            outputs.push(Output::Show(Show::Nothing));
        } else if answer.sentences.is_empty() {
            outputs.push(show_notice(Notice::NoAnswer));
        } else {
            if !speaks {
                outputs.push(Output::Show(Show::Answer(answer.sentences.clone())));
            }
            self.keep(answer.question, answer.sentences, false, outputs);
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

    fn sound_reached(&mut self, id: SentenceId, outputs: &mut Vec<Output>) {
        if let Some(answer) = self.answer_saying(id)
            && !mem::replace(&mut answer.sounds, true)
        {
            answer.show_next(outputs);
        }
    }

    fn sound_finished(&mut self, id: SentenceId, outputs: &mut Vec<Output>) {
        let Some(answer) = self.answer_saying(id) else {
            return;
        };
        // A sentence that the voice failed to say ends without a beginning.
        if !answer.sounds {
            answer.show_next(outputs);
        }
        answer.given_to_voice.pop_front();
        answer.finish_next();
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

fn show_notice(notice: Notice) -> Output {
    Output::Show(Show::Notice(notice))
}

fn holds_words(text: &str) -> bool {
    text.contains(char::is_alphanumeric)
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

/// Stands in for `language::language_of`, which is made in another branch.
fn language_of(text: &str) -> Option<Language> {
    const ENGLISH: &str = " the and of is are was were to in that this these with for it its as by \
        at from which what why where when how there not we you be been have has do does can will \
        should then than if but so ";
    const FRENCH: &str = " le la les l des du de d et est sont était un une dans que qu qui quoi \
        pour avec sur par au aux ce cette ces c il elle ils nous vous je j ne n pas plus donc mais \
        où comment pourquoi quand si alors être fait ça y se s ";
    let text = text.to_lowercase();
    let count = |list: &str| {
        text.split(|character: char| !character.is_alphabetic())
            .filter(|word| !word.is_empty() && list.contains(&format!(" {word} ")))
            .count()
    };
    let (english, french) = (count(ENGLISH), count(FRENCH));
    let is_clear = |hits: usize, other: usize| hits >= 2 && 2 * hits >= 3 * other;
    if is_clear(english, french) {
        Some(Language::English)
    } else if is_clear(french, english) {
        Some(Language::French)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// Plays a talk. Every step gives what it led to as short lines.
    struct Script {
        talk: Talk,
        now: Instant,
        /// What the player has to say, with the length of each sentence.
        to_say: VecDeque<(SentenceId, usize)>,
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

        fn lines(&mut self, outputs: Vec<Output>) -> Vec<String> {
            for output in &outputs {
                match output {
                    Output::Say { id, sentence, .. } => {
                        self.to_say.push_back((*id, sentence.spoken().len()));
                    }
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
            let (id, _) = *self.to_say.front().expect("a sentence to say");
            self.on(Input::SoundReached { id, spoken })
        }

        fn sound_one(&mut self) -> Vec<String> {
            let mut lines = self.sound(0);
            let (id, _) = self.to_say.pop_front().expect("a sentence to say");
            lines.extend(self.on(Input::SoundFinished(id)));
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
            ["answer: One. / Two.", "keep: Why? -> One. / Two."]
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
