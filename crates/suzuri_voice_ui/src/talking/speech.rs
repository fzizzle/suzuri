//! Listening and speaking in a talk that is on. The microphone, the loudspeaker
//! and the speech program are opened here and nowhere else, and all of them end
//! with the `Speech` of the talk.

use std::{
    collections::VecDeque,
    sync::mpsc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use futures::{
    StreamExt as _,
    channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded},
    select_biased,
};
use gpui::{AppContext as _, Context, Task};
use suzuri_voice::{
    helper::{Helper, HelperEvent, HelperEvents, files::FilesState},
    language::Language,
    sound::{MicrophoneSink, Player, Sound, SoundEvent, SoundProblem, spoken_until},
    talk::{Input, Notice, Output, SentenceId, State, Trouble},
};
use suzuri_voice_helper::protocol::{Component, PieceId};
use util::ResultExt as _;

use super::{Talking, open_question_field, place::wait_until};
use crate::{follow::call_is_running, sentences::Condition};

const SENTENCE_PAUSE: Duration = Duration::from_millis(150);
/// A speech program that ends twice within this is not started again.
const RESTART: Duration = Duration::from_secs(60);

/// All that a talk has for listening and speaking. When it is dropped, the
/// devices close first and the program ends.
pub(super) struct Speech {
    /// The talk speaks and listens, or would if the note were in front.
    pub(super) is_on: bool,
    /// The microphone and the loudspeaker.
    sound: Option<OpenSound>,
    program: Option<SpeechProgram>,
    /// How many of the two were opened, which gives each its number.
    opened: usize,
    language: Language,
    /// What the voice was given and has not finished.
    given: VecDeque<(PieceId, String)>,
    last_given: PieceId,
    /// When the speech program last ended by itself.
    ended_at: Option<Instant>,
    /// How many sentences in a row the voice could not say.
    failures_of_voice: usize,
    /// Looks at the files on the disk, or whether a call is over.
    pub(super) looks: Option<Task<()>>,
    /// The files were damaged or could not be fetched. When speech is wanted and
    /// they are missing they are offered again, as the notice that did so has gone.
    pub(super) offers_files: bool,
    /// What came of an output. The talk is told when all of them are carried out.
    pub(super) next_input: Option<Input>,
}

struct OpenSound {
    number: usize,
    sound: Sound,
    /// Takes the sink of another speech program. The thread of the microphone
    /// looks here itself, so that nothing has to wait for it.
    new_sink: mpsc::Sender<MicrophoneSink>,
    _events: Task<()>,
    /// Closes it when a call begins.
    _makes_room: Task<()>,
}

struct SpeechProgram {
    number: usize,
    helper: Helper,
    /// How often it was told to finish what it heard.
    round: usize,
    finishing: Option<Task<()>>,
    players: UnboundedSender<Player>,
    _voice: Task<()>,
    _events: Task<()>,
}

/// What is done when speech is wanted in a talk that is in writing, and the files
/// for it are missing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WithoutFiles {
    SaySo,
    OpenField,
}

impl Speech {
    pub(super) fn new(is_on: bool) -> Self {
        Self {
            is_on,
            sound: None,
            program: None,
            opened: 0,
            language: Language::English,
            given: VecDeque::new(),
            last_given: 0,
            ended_at: None,
            failures_of_voice: 0,
            looks: None,
            offers_files: false,
            next_input: None,
        }
    }

    pub(super) fn sound_is_open(&self) -> bool {
        self.sound.is_some()
    }

    #[cfg(test)]
    pub(super) fn has_program(&self) -> bool {
        self.program.is_some()
    }

    /// How much of the sentence that sounds has been heard.
    pub(super) fn voice_has_reached(&self) -> Option<Input> {
        let position = self.sound.as_ref()?.sound.position()?;
        let (piece, text) = self
            .given
            .iter()
            .find(|(piece, _)| *piece == position.piece)?;
        Some(Input::SoundReached {
            id: SentenceId(*piece),
            spoken: spoken_until(text, &position),
        })
    }

    fn number(&mut self) -> usize {
        self.opened += 1;
        self.opened
    }

    fn say(&mut self, piece: PieceId, text: String, language: Language) {
        if let Some(program) = &self.program {
            program.helper.say(piece, text.clone(), language);
        }
        self.given.push_back((piece, text));
        self.last_given = piece;
    }

    fn stop_sound(&mut self) {
        if let Some(program) = &self.program {
            program.helper.hush();
        }
        if let Some(open) = &self.sound {
            open.sound.stop(self.last_given);
        }
        self.given.clear();
    }

    /// Has the voice of the program go to the loudspeaker, and what the microphone
    /// hears to the program, whichever of the two was opened last.
    fn connect(&self) {
        let (Some(open), Some(program)) = (&self.sound, &self.program) else {
            return;
        };
        // Both fail only when the other side has ended, which is told otherwise.
        open.new_sink.send(program.helper.microphone_sink()).ok();
        program.players.unbounded_send(open.sound.player()).ok();
    }
}

impl Talking {
    pub(super) fn carry_out_sound(&mut self, output: Output, cx: &mut Context<Self>) {
        let Some(running) = &mut self.running else {
            return;
        };
        let speech = &mut running.speech;
        match output {
            Output::Microphone(true) => self.open_sound(cx),
            Output::Microphone(false) => {
                if speech.sound.take().is_some() {
                    self.view.update(cx, |view, cx| view.set_level(0., cx));
                }
                if let Some(program) = &mut speech.program {
                    program.round += 1;
                    program.helper.finish_hearing();
                    if program.finishing.is_none() {
                        program.finishing = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_secs(30))
                                .await;
                            this.update(cx, |this, cx| this.speech_has_stopped(cx))
                                .log_err();
                        }));
                    }
                }
            }
            Output::Listen(language) => {
                speech.language = language;
                if let Some(program) = &speech.program {
                    program.helper.hear_in(language);
                }
            }
            Output::GoesOn => {
                if let Some(program) = &speech.program {
                    program.helper.goes_on();
                }
            }
            Output::Say {
                id,
                sentence,
                language,
            } => speech.say(id.0, sentence.spoken(), language),
            Output::StopSound => speech.stop_sound(),
            Output::Open
            | Output::Ask { .. }
            | Output::StopPartner
            | Output::MoveLine(_)
            | Output::Show(_)
            | Output::Quiet(_)
            | Output::Keep(_)
            | Output::End(_) => {}
        }
    }

    /// The only place where a microphone is opened.
    fn open_sound(&mut self, cx: &mut Context<Self>) {
        let is_in_front = self.is_note_in_front(cx);
        let has_call = call_is_running(cx);
        let Some(running) = &mut self.running else {
            return;
        };
        if !is_in_front || has_call {
            running.speech.next_input = Some(Input::NoteLeft);
            if has_call {
                // Which ends the talk and says why.
                let this = cx.weak_entity();
                cx.defer(move |cx| {
                    this.update(cx, |this, cx| this.look_for_note(cx)).log_err();
                });
            }
            return;
        }
        let has_program = running.speech.program.is_some() || self.start_speech_program(cx);
        let Some(running) = &mut self.running else {
            return;
        };
        let speech = &mut running.speech;
        if !has_program {
            speech.next_input = Some(Input::Trouble(Trouble::SpeechProgramStopped));
            return;
        }
        let devices = self.outside.devices(cx);
        let number = speech.number();
        let (new_sink, new_sinks) = mpsc::channel();
        let (sound, mut events) = Sound::open(devices, passes_on_to(new_sinks));
        // What was given to the voice before may still be on its way.
        sound.stop(speech.last_given);
        let events = cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                let goes_on = this.update(cx, |this, cx| this.sound_says(number, event, cx));
                if !matches!(goes_on, Ok(true)) {
                    break;
                }
            }
        });
        let makes_room = wait_until(|_, cx| call_is_running(cx), Self::look_for_note, cx);
        speech.sound = Some(OpenSound {
            number,
            sound,
            new_sink,
            _events: events,
            _makes_room: makes_room,
        });
        speech.connect();
    }

    /// Returns whether there is more to listen to, as events of a sound that is
    /// closed can come after that.
    fn sound_says(&mut self, number: usize, event: SoundEvent, cx: &mut Context<Self>) -> bool {
        let is_open = |this: &Self| {
            let speech = this.running.as_ref().map(|running| &running.speech);
            let open = speech.and_then(|speech| speech.sound.as_ref());
            open.is_some_and(|open| open.number == number)
        };
        if !is_open(self) {
            return false;
        }
        let input = match event {
            SoundEvent::Level(level) => {
                self.view.update(cx, |view, cx| view.set_level(level, cx));
                return true;
            }
            SoundEvent::PieceStarted { piece } => Input::SoundReached {
                id: SentenceId(piece),
                spoken: 0,
            },
            SoundEvent::PieceEnded { piece } => {
                if let Some(running) = &mut self.running {
                    running.speech.given.retain(|(given, _)| *given > piece);
                }
                Input::SoundFinished(SentenceId(piece))
            }
            SoundEvent::Listening | SoundEvent::SoundArriving => Input::MicrophoneBack,
            SoundEvent::LoudspeakerBack => Input::LoudspeakerBack,
            SoundEvent::NoSoundArriving => Input::Trouble(Trouble::NoSoundArriving),
            SoundEvent::Problem(problem) => Input::Trouble(match problem {
                SoundProblem::NoMicrophone => Trouble::NoMicrophone,
                SoundProblem::MicrophoneBusy => Trouble::MicrophoneBusy,
                SoundProblem::MicrophoneRefused => Trouble::MicrophoneRefused,
                SoundProblem::NoSpeaker => Trouble::NoSpeaker,
            }),
        };
        self.handle(input, cx);
        is_open(self)
    }

    /// Returns whether there is one now.
    fn start_speech_program(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(running) = &mut self.running else {
            return false;
        };
        let speech = &mut running.speech;
        let start = self.outside.speech_files().start_message(speech.language);
        let program = self.outside.speech_program();
        let started = program
            .context("there is no speech program")
            .and_then(|program| self.outside.start_helper(&program, start, cx));
        let Some((helper, events)) = started.log_err() else {
            return false;
        };
        let number = speech.number();
        let (players, received_players) = unbounded();
        let (others, mut received_others) = unbounded();
        let voice = cx.background_spawn(hand_over(events, received_players, others));
        let events = cx.spawn(async move |this, cx| {
            while let Some((round, event)) = received_others.next().await {
                let goes_on = this.update(cx, |this, cx| {
                    this.speech_program_says(number, round, event, cx)
                });
                if !matches!(goes_on, Ok(true)) {
                    break;
                }
            }
        });
        speech.program = Some(SpeechProgram {
            number,
            helper,
            round: 0,
            finishing: None,
            players,
            _voice: voice,
            _events: events,
        });
        speech.connect();
        true
    }

    /// Returns whether there is more to listen to, as events of a program that was
    /// given up can come after that.
    fn speech_program_says(
        &mut self,
        number: usize,
        round: usize,
        event: HelperEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let round_now = |this: &Self| {
            let speech = this.running.as_ref().map(|running| &running.speech);
            let program = speech.and_then(|speech| speech.program.as_ref());
            program
                .filter(|program| program.number == number)
                .map(|program| program.round)
        };
        let Some(round_now_is) = round_now(self) else {
            return false;
        };
        match event {
            HelperEvent::SpeechStarted if round == round_now_is => {
                self.handle(Input::SpeechStarted, cx);
            }
            HelperEvent::Heard { text, goes_on, .. } if round != round_now_is => {
                self.handle(Input::InterruptedWords { text, goes_on }, cx);
            }
            HelperEvent::HearingFinished if round == round_now_is => {
                if let Some(program) = self
                    .running
                    .as_mut()
                    .and_then(|running| running.speech.program.as_mut())
                {
                    program.finishing = None;
                }
            }
            HelperEvent::Heard {
                text,
                language,
                goes_on,
            } => {
                if !text.is_empty()
                    && let Some(running) = &mut self.running
                {
                    // Another program would begin in the language of before.
                    running.speech.language = language;
                }
                let heard = Input::Heard {
                    text,
                    language,
                    goes_on,
                };
                self.handle(heard, cx);
            }
            HelperEvent::Failed { component, message } => {
                log::warn!("a part of the speech program failed ({component:?}): {message}");
                match component {
                    // The rest works, but nothing would ever be heard.
                    Component::Recogniser | Component::Activity => self.speech_has_stopped(cx),
                    // A piece that is not spoken ends without a sound, which has its
                    // sentence shown, but not for as long as it takes to read. One
                    // sentence can be the fault of its words.
                    Component::Voice => {
                        if let Some(running) = &mut self.running {
                            running.speech.failures_of_voice += 1;
                            if running.speech.failures_of_voice > 1 {
                                self.handle(Input::Trouble(Trouble::NoVoice), cx);
                            }
                        }
                    }
                    Component::LanguageGuess => {}
                }
            }
            HelperEvent::Voice { .. } => {
                if let Some(running) = &mut self.running {
                    running.speech.failures_of_voice = 0;
                }
            }
            HelperEvent::Gone { before_ready } => self.speech_program_ended(before_ready, cx),
            HelperEvent::Ready
            | HelperEvent::SpeechStarted
            | HelperEvent::HearingFinished
            | HelperEvent::Spoken { .. } => {}
        }
        round_now(self).is_some()
    }

    fn speech_program_ended(&mut self, before_ready: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(running) = &mut self.running else {
            return;
        };
        let speech = &mut running.speech;
        speech.program = None;
        let before = speech.ended_at.replace(now);
        let is_first = before.is_none_or(|before| now.saturating_duration_since(before) >= RESTART);
        if before_ready {
            self.speech_has_stopped(cx);
            self.look_for_damaged_files(cx);
        } else if !is_first {
            self.speech_has_stopped(cx);
        } else if speech.sound.is_some() {
            // Without a microphone it can wait for the next one.
            if self.start_speech_program(cx) {
                self.handle(Input::SpeechProgramRestarted, cx);
            } else {
                self.speech_has_stopped(cx);
            }
        }
    }

    /// The talk goes on in writing, and nothing of the speech program is needed.
    fn speech_has_stopped(&mut self, cx: &mut Context<Self>) {
        if let Some(running) = &mut self.running {
            running.speech.program = None;
        }
        self.handle(Input::Trouble(Trouble::SpeechProgramStopped), cx);
    }

    /// Damaged files are the likely reason when the program could not begin.
    fn look_for_damaged_files(&mut self, cx: &mut Context<Self>) {
        let look = self
            .outside
            .speech_files()
            .discard_damaged(cx.background_executor());
        let looks = cx.spawn(async move |this, cx| {
            let damaged = look.await.log_err().unwrap_or_default();
            if damaged.is_empty() {
                return;
            }
            log::warn!("damaged speech files were removed: {damaged:?}");
            this.update(cx, |this, cx| {
                if let Some(running) = &mut this.running
                    && !running.speech.is_on
                    && !matches!(running.talk.state(), State::Away | State::Stuck)
                {
                    let missing = Condition::Talk(Notice::NeedsSpeechFiles);
                    running.page.tell_meanwhile(&missing, cx);
                }
            })
            .log_err();
        });
        if let Some(running) = &mut self.running {
            running.speech.looks = Some(looks);
            running.speech.offers_files = true;
        }
    }

    /// Goes on aloud with a talk that is in writing, if it can.
    pub(super) fn turn_speech_on(&mut self, otherwise: WithoutFiles, cx: &mut Context<Self>) {
        let is_possible = self.outside.speech_program().is_some() && self.download.is_none();
        if !call_is_running(cx) {
            // It is asked for again before the end of the call was noticed.
            self.take_call_off(cx);
        }
        let Some(running) = &mut self.running else {
            return;
        };
        if call_is_running(cx) {
            running.page.tell_meanwhile(&Condition::CallRunning, cx);
            let goes_on = move |this: &mut Self, cx: &mut Context<Self>| {
                if this.take_call_off(cx) {
                    this.turn_speech_on(otherwise, cx);
                }
            };
            running.speech.looks = Some(wait_until(Self::is_call_over, goes_on, cx));
            return;
        }
        if !is_possible {
            running.speech.looks = None;
            self.speech_is_missing(otherwise, cx);
            return;
        }
        let files = self.outside.speech_files();
        let state = cx.background_spawn(async move { files.state() });
        running.speech.looks = Some(cx.spawn(async move |this, cx| {
            let state = state.await;
            this.update(cx, |this, cx| match state {
                FilesState::Ready => this.handle(Input::SpeechReady, cx),
                FilesState::Missing { .. } => this.speech_is_missing(otherwise, cx),
            })
            .log_err();
        }));
    }

    fn speech_is_missing(&mut self, otherwise: WithoutFiles, cx: &mut Context<Self>) {
        let has_program = self.outside.speech_program().is_some();
        let Some(running) = &mut self.running else {
            return;
        };
        let offers_files = running.speech.offers_files && has_program && self.download.is_none();
        if otherwise == WithoutFiles::OpenField && !offers_files {
            if let Some(note) = running.note.upgrade() {
                open_question_field(&note, &self.view, cx);
            }
        } else if !has_program {
            running.page.tell_meanwhile(&Condition::NoSpeechProgram, cx);
        } else if self.download.is_some() {
            self.show_download(cx);
        } else {
            let missing = Condition::Talk(Notice::NeedsSpeechFiles);
            running.page.tell_meanwhile(&missing, cx);
        }
    }
}

/// Brings the voice from the speech program to the loudspeaker without the
/// foreground thread, and hands everything else on with the round it is of.
async fn hand_over(
    mut events: HelperEvents,
    mut players: UnboundedReceiver<Player>,
    others: UnboundedSender<(usize, HelperEvent)>,
) {
    let mut player: Option<Player> = None;
    let mut round = 0;
    let mut finished = 0;
    // The listener can begin a new clip before the recogniser answers an old one.
    let mut clips = VecDeque::new();
    let mut has_voice_failed = false;
    let mut hand_over_one = |event, player: &Option<Player>, round| match (event, player) {
        (
            HelperEvent::Voice {
                piece,
                rate,
                samples,
            },
            Some(player),
        ) => {
            player.play(piece, rate, &samples);
            if std::mem::take(&mut has_voice_failed) {
                let works_again = HelperEvent::Voice {
                    piece,
                    rate,
                    samples: Vec::new(),
                };
                others.unbounded_send((round, works_again)).ok();
            }
        }
        (HelperEvent::Spoken { piece }, Some(player)) => player.finish(piece, SENTENCE_PAUSE),
        (HelperEvent::Voice { .. } | HelperEvent::Spoken { .. }, None) => {}
        // Fails only when the talk has let go of the program.
        (event, _) => {
            has_voice_failed |= matches!(
                event,
                HelperEvent::Failed {
                    component: Component::Voice,
                    ..
                }
            );
            others.unbounded_send((round, event)).ok();
        }
    };
    loop {
        let event = select_biased! {
            new = players.select_next_some() => {
                player = Some(new);
                continue;
            },
            event = events.next() => event,
            complete => return,
        };
        let Some(event) = event else { return };
        match event {
            HelperEvent::HearingFinished => round += 1,
            HelperEvent::Heard { .. } => {
                if let Some(started) = clips.pop_front() {
                    hand_over_one(event, &player, started);
                }
            }
            _ => {
                if matches!(event, HelperEvent::SpeechStarted) {
                    clips.push_back(round);
                }
                hand_over_one(event, &player, round);
            }
        }
        let through = clips.front().copied().unwrap_or(round);
        if through > finished {
            finished = through;
            hand_over_one(HelperEvent::HearingFinished, &player, finished);
        }
    }
}

fn passes_on_to(new_sinks: mpsc::Receiver<MicrophoneSink>) -> MicrophoneSink {
    let mut sink: Option<MicrophoneSink> = None;
    Box::new(move |samples, own_voice| {
        sink = new_sinks.try_iter().last().or_else(|| sink.take());
        if let Some(sink) = &mut sink {
            sink(samples, own_voice);
        }
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[gpui::test]
    async fn a_pause_separates_old_speech_from_new_even_when_the_program_ends() {
        let (events, received_events) = unbounded();
        let (_players, received_players) = unbounded();
        let (others, mut received_others) = unbounded();
        let gone = HelperEvent::Gone {
            before_ready: false,
        };
        let heard = HelperEvent::Heard {
            text: "Why?".into(),
            language: Language::English,
            goes_on: false,
        };
        for event in [
            HelperEvent::SpeechStarted,
            HelperEvent::HearingFinished,
            HelperEvent::SpeechStarted,
            heard.clone(),
            gone.clone(),
        ] {
            events.unbounded_send(event).expect("it is listened to");
        }
        drop(events);
        hand_over(received_events, received_players, others).await;
        assert_eq!(
            received_others.next().await,
            Some((0, HelperEvent::SpeechStarted))
        );
        assert_eq!(
            received_others.next().await,
            Some((1, HelperEvent::SpeechStarted))
        );
        assert_eq!(received_others.next().await, Some((0, heard)));
        assert_eq!(
            received_others.next().await,
            Some((1, HelperEvent::HearingFinished))
        );
        assert_eq!(received_others.next().await, Some((1, gone)));
        assert_eq!(received_others.next().await, None);
    }
}
