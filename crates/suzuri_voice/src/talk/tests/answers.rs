//! A question, its answer, and what stands on the page.

use super::*;
use pretty_assertions::assert_eq;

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
