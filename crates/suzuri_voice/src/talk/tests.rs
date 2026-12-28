//! The tests of the talk: here what they share, one file for each subject beside it.

mod answers;
mod at_every_moment;
mod claude_troubles;
mod going_on;
mod leaving_and_commands;
mod sound_troubles;

use super::*;
use pretty_assertions::assert_eq;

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
        let lines: Vec<_> = outputs
            .iter()
            .map(|output| line(output, &talk.not_sent))
            .collect();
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
                Output::Ask { turn, .. } => self.talk.sent(*turn),
                Output::Say { id, .. } => self.to_say.push_back(*id),
                Output::StopSound => self.to_say.clear(),
                _ => {}
            }
        }
        outputs
            .iter()
            .map(|output| line(output, &self.talk.not_sent))
            .collect()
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

fn line(output: &Output, not_sent: &[String]) -> String {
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
        Output::End(ending) => {
            let mut line = format!("end: {:?}, {}", ending.reason, ending.questions);
            if !not_sent.is_empty() {
                let said = not_sent.join(" ");
                line.push_str(&format!(" (not sent: {said})"));
            }
            line
        }
    }
}

const NOTHING: [&str; 0] = [];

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
