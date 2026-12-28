//! The only place that knows both the talk and the page: what the talk shows
//! becomes words and notices, and what the student does becomes its input.

use gpui::{App, Entity, Task};
use markdown_live_preview::TextPart;
use settings::Settings as _;
use suzuri_voice::{
    partner::ModelChoice,
    reply::{Piece, Sentence},
    talk::{Input, Show, State, Talk},
};
use util::ResultExt as _;

use crate::{
    TalkView, UserRequest, VoiceSettings,
    line::LineLook,
    sentences::{BROKE_OFF, Condition, notice},
    timings::NOTICE_STAYS,
    view::{Microphone, Status},
    words::Words,
};

/// What a running talk has to do with a request, if anything.
pub(crate) fn input_of(request: &UserRequest) -> Option<Input> {
    match request {
        UserRequest::PutAwayUnsent => Some(Input::PutAwayUnsent),
        UserRequest::StopSpeech => Some(Input::Hush),
        UserRequest::Quiet(quiet) => Some(Input::SetQuiet(*quiet)),
        UserRequest::Pause => Some(Input::NoteLeft),
        UserRequest::Resume => Some(Input::NoteBack),
        UserRequest::End => Some(Input::End),
        UserRequest::Start { .. }
        | UserRequest::Write(_)
        | UserRequest::Agree
        | UserRequest::Download
        | UserRequest::StopDownload
        | UserRequest::SignIn => None,
    }
}

/// The foot of the page and the line, as a talk uses them.
pub(crate) struct Page {
    view: Entity<TalkView>,
    /// The one that answers.
    model: ModelChoice,
    /// The question that is being answered. It stands with every sentence of the
    /// answer, and the view knows an answer that comes again by all of its words.
    asked: String,
    /// The question that was shown last, while nothing has come in its place.
    question: Option<String>,
    /// The question that the student put away with Escape. The talk does not know
    /// of that, and would bring it back after a notice.
    put_away: Option<String>,
    has_written_answer: bool,
    /// The written answer that a notice stands in place of.
    displaced: Option<Displaced>,
    /// Something was shown since the talk began.
    was_used: bool,
}

struct Displaced {
    answer: Words,
    /// `None` when it waits for `bring_answer_back`.
    comes_back: Option<Task<()>>,
}

impl Page {
    pub(crate) fn new(view: Entity<TalkView>, model: ModelChoice) -> Self {
        Self {
            view,
            model,
            asked: String::new(),
            question: None,
            put_away: None,
            has_written_answer: false,
            displaced: None,
            was_used: false,
        }
    }

    pub(crate) fn was_used(&self) -> bool {
        self.was_used
    }

    /// The student says something new, which is shown even if it is the same.
    pub(crate) fn new_words_come(&mut self) {
        self.put_away = None;
    }

    pub(crate) fn asks(&mut self, question: &str) {
        self.asked = question.to_string();
        self.has_written_answer = false;
    }

    pub(crate) fn show(&mut self, show: Show, cx: &mut App) {
        if matches!(
            show,
            Show::Sentence(_) | Show::BrokenOff(_) | Show::Answer(_)
        ) {
            self.view.update(cx, |view, _| view.answer_has_begun());
        }
        let words = match show {
            Show::Question(question) => {
                self.show_question(question, cx);
                return;
            }
            Show::Notice(notice) => {
                self.tell(&Condition::Talk(notice), cx);
                return;
            }
            Show::Nothing => {
                self.make_room(cx);
                self.view.update(cx, |view, cx| {
                    view.show_notice(None, cx);
                    view.clear_words(cx);
                });
                return;
            }
            Show::Sentence(sentence) => words_of(&self.asked, &[sentence], false),
            Show::Cut(sentence) => Words {
                cut: true,
                ..words_of(&self.asked, &[sentence], false)
            },
            Show::BrokenOff(sentence) => words_of(&self.asked, &[sentence], true),
            Show::Answer(answer) => {
                self.has_written_answer = true;
                Words {
                    stays: true,
                    ..words_of(&answer.question, &answer.sentences, answer.broke_off)
                }
            }
        };
        self.make_room(cx);
        self.was_used = true;
        self.view.update(cx, |view, cx| view.show_words(words, cx));
    }

    fn show_question(&mut self, question: String, cx: &mut App) {
        self.make_room(cx);
        self.was_used = true;
        if self.put_away.as_ref() == Some(&question) {
            self.view.update(cx, |view, cx| view.show_notice(None, cx));
            return;
        }
        let words = Words {
            said: text(&question),
            ..Words::default()
        };
        self.question = Some(question);
        self.view.update(cx, |view, cx| view.show_words(words, cx));
    }

    pub(crate) fn tell(&mut self, condition: &Condition, cx: &mut App) {
        self.make_room(cx);
        self.was_used = true;
        tell(&self.view, condition, &self.model, cx);
    }

    /// Tells what the talk itself does not know of. The talk shows a written answer
    /// again after its own notices, and would leave it off the page after this one.
    /// That a call is running stays there until `bring_answer_back`, as something is
    /// promised for its end.
    pub(crate) fn tell_meanwhile(&mut self, condition: &Condition, cx: &mut App) {
        let words = self.view.read(cx).words.as_ref();
        let answer = words
            .filter(|words| words.stays() && !words.fade.is_leaving())
            .map(|words| words.words().clone())
            .or_else(|| self.displaced.take().map(|displaced| displaced.answer));
        self.tell(condition, cx);
        self.displaced = answer.map(|answer| {
            let leaves_by_itself = *condition != Condition::CallRunning;
            let comes_back = leaves_by_itself.then(|| {
                let words = answer.clone();
                let view = self.view.downgrade();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(NOTICE_STAYS).await;
                    view.update(cx, |view, cx| view.show_words(words, cx))
                        .log_err();
                })
            });
            Displaced { answer, comes_back }
        });
    }

    /// Shows the written answer again that made room for the news of a call, if
    /// nothing else has come since.
    pub(crate) fn bring_answer_back(&mut self, cx: &mut App) {
        let waits = |displaced: &mut Displaced| displaced.comes_back.is_none();
        if let Some(displaced) = self.displaced.take_if(waits) {
            self.view
                .update(cx, |view, cx| view.show_words(displaced.answer, cx));
        }
    }

    /// Nothing more is said for now, so that the words can leave.
    pub(crate) fn turn_is_over(&mut self, cx: &mut App) {
        self.view.update(cx, |view, cx| view.words_finished(cx));
    }

    /// Call it before something else takes the place of what is shown.
    fn make_room(&mut self, cx: &App) {
        self.displaced = None;
        if let Some(question) = self.question.take() {
            let words = self.view.read(cx).words.as_ref();
            // Until something comes in its place, only the student takes it away.
            if words.is_none_or(|words| words.fade.is_leaving()) {
                self.put_away = Some(question);
            }
        }
    }

    pub(crate) fn follow(&self, talk: &Talk, sound_is_open: bool, cx: &mut App) {
        use LineLook::*;
        let mic = if !sound_is_open {
            Microphone::Off
        } else if talk.microphone_is_missing() {
            Microphone::Missing
        } else {
            Microphone::On
        };
        let written = self.has_written_answer && !self.view.read(cx).is_answer_put_away();
        let state = talk.state();
        let (look, status) = match state {
            State::Listening if mic == Microphone::On => (Some(Listening), Status::Listening),
            State::Listening if written => (Some(Speaking), Status::WrittenAnswer),
            State::Listening => (None, Status::InWriting),
            State::Hearing => (Some(Hearing), Status::Hearing),
            State::Thinking => (Some(Thinking), Status::Thinking(mic)),
            State::Speaking => (Some(Speaking), Status::Speaking(mic)),
            State::CannotHear => (Some(CannotHear), Status::NoAudio(mic)),
            State::Away => (None, Status::Paused),
            State::Stuck => (None, Status::NeedsAttention),
            State::Ended => return,
        };
        self.view.update(cx, |view, cx| {
            view.show_unsent(talk.not_sent().filter(|_| state != State::Away), cx);
            view.set_status(status, cx);
            view.set_look(look, cx);
            view.set_speaking(state == State::Speaking, cx);
        });
    }
}

/// Shows a notice on the note that is drawn on, if there is one.
pub(crate) fn tell(
    view: &Entity<TalkView>,
    condition: &Condition,
    model: &ModelChoice,
    cx: &mut App,
) {
    view.update(cx, |view, cx| {
        // It would wait for the next note otherwise.
        if view.note().is_some() {
            let notice = notice(condition, model);
            let has_shift_twice = VoiceSettings::get_global(cx).shift_twice;
            let notice = if has_shift_twice {
                notice
            } else {
                notice.without_shift_twice()
            };
            view.show_notice(Some(notice), cx);
        }
    });
}

fn words_of(question: &str, sentences: &[Sentence], broke_off: bool) -> Words {
    let mut words = Words {
        said: text(question),
        ..Words::default()
    };
    for sentence in sentences {
        if !words.sentence.is_empty() && !sentence.pieces.is_empty() {
            words.push(TextPart::Text(" ".into()), " ");
        }
        for piece in &sentence.pieces {
            words.push(part(piece), piece.spoken());
        }
        let formula = sentence.write.as_ref();
        words.formulas.extend(formula.map(|latex| latex.into()));
    }
    if broke_off {
        let dash = if words.sentence.is_empty() {
            ""
        } else {
            " — "
        };
        let broke_off = format!("{dash}{BROKE_OFF}");
        words.push(TextPart::Text(broke_off.clone().into()), &broke_off);
    }
    words
}

fn text(text: &str) -> Vec<TextPart> {
    vec![TextPart::Text(text.to_string().into())]
}

fn part(piece: &Piece) -> TextPart {
    match piece {
        Piece::Words(words) => TextPart::Text(words.into()),
        Piece::Formula { drawn, .. } => TextPart::Formula(drawn.into()),
    }
}
