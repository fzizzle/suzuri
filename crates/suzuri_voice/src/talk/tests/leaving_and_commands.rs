//! Silence, leaving the note and coming back, and what is said to the program itself.

use super::*;
use pretty_assertions::assert_eq;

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
fn what_ends_the_talk_and_what_does_not() {
    let end = Some(Command::End);
    let stop = Some(Command::Stop);
    for (text, command) in [
        ("Stop listening.", end),
        ("stop the talk", end),
        ("End the talk.", end),
        ("end talk", end),
        ("Stop talking to me!", end),
        ("Goodbye.", end),
        ("Bye.", end),
        ("That is all.", end),
        ("That’s all.", end),
        ("We are done.", end),
        ("We're done.", end),
        ("Arrête d’écouter.", end),
        ("Au revoir !", end),
        ("C'est tout.", end),
        ("Ok stop listening please", end),
        ("Okay, Claude, that's all. Thanks!", end),
        ("Thank you, goodbye.", end),
        ("Bye, thank you.", end),
        ("Stop.", stop),
        ("Stop talking.", stop),
        ("Why does it stop listening to the load?", None),
        ("why does it stop listening to the load", None),
        ("Stop listening?", None),
        ("Goodbye?", None),
        ("stop listening to me and explain", None),
        ("that is all it takes", None),
        ("we are done with the first part", None),
        ("say goodbye", None),
        ("thank you", None),
        ("Ok, Claude, please.", None),
    ] {
        assert_eq!(Command::read(text), command, "{text:?}");
    }
}

#[test]
fn saying_goodbye_ends_it_as_shift_twice_does() {
    let listening = || {
        let mut script = asked_why();
        script.done();
        script.sound_all();
        script
    };
    let thinking = || {
        let mut script = asked_why();
        script.done();
        script.sound_all();
        script.hear("and now?");
        script
    };
    let speaking = || {
        let mut script = asked_why();
        script.sound(5);
        script
    };
    let moments: [(fn() -> Script, &[&str]); 3] = [
        (listening, &["end: Asked, 1"]),
        (thinking, &["end: Asked, 1"]),
        (
            speaking,
            &[
                "stop sound",
                "cut: It is",
                "keep (cut): why is this -> It is",
                "end: Asked, 1",
            ],
        ),
    ];
    for (moment, ending) in moments {
        assert_eq!(moment().on(Input::End), ending);
        let mut script = moment();
        let mut lines = script.hear("Ok, stop listening please.");
        // The speech program hears of this when somebody begins to speak.
        lines.retain(|line| line != "goes on");
        assert_eq!(lines, ending);
        assert_eq!(script.talk.state(), State::Ended);
    }
}

#[test]
fn its_own_goodbye_does_not_end_the_talk() {
    for farewell in ["Goodbye.", "That's all.", "Au revoir."] {
        for (is_sounding, ends) in [(true, false), (false, true)] {
            let mut script = Script::new();
            script.hear("why?");
            script.reply(&format!("{farewell}\nThe slope is zero.\n"));
            if is_sounding {
                script.sound(3);
            } else {
                script.sound_all();
            }
            script.hear(farewell);
            let has_ended = script.talk.state() == State::Ended;
            assert_eq!(has_ended, ends, "{farewell:?}, sounding: {is_sounding}");
        }
    }
}

#[test]
fn a_command_that_goes_on_from_a_question() {
    for (text, last) in [
        ("Why is this? Stop.", "show nothing"),
        ("Why is that? Quiet!", "notice: Quiet"),
        ("Why is this? In French.", "notice: Listening(French)"),
        ("Why is this? Stop listening.", "end: Asked, 0"),
        ("Why is the? Okay, bye.", "end: Asked, 0"),
        (
            "Why is this? Does it stop listening?",
            "ask 2: Why is this? Does it stop listening? (replaces)",
        ),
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
