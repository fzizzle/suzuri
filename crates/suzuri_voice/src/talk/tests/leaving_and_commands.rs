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
fn words_recognised_after_leaving_exclude_the_voice_and_split_commands() {
    for (before, late, kept) in [
        ("", "It is a cube.", ""),
        ("Stop", "listening.", ""),
        ("Be", "quiet.", ""),
        ("Why?", "It is a cube.", "Why?"),
        ("Why?", "And the plate?", "Why? And the plate?"),
    ] {
        for returned in [true, false] {
            let mut script = asked_why();
            script.sound(5);
            script.on(Input::SpeechStarted);
            if !before.is_empty() {
                script.on(Input::SpeechStarted);
                script.on(heard(before));
            }
            script.on(Input::NoteLeft);
            if returned {
                script.on(Input::NoteBack);
            }
            script.on(Input::InterruptedWords {
                text: late.into(),
                goes_on: false,
            });
            if !returned {
                script.on(Input::NoteBack);
            }
            assert_eq!(
                script.talk.not_sent.join(" "),
                kept,
                "{before} / {late}, returned {returned}"
            );
        }
    }
}

#[test]
fn both_halves_of_a_command_can_arrive_after_the_return() {
    let mut script = Script::new();
    script.on(Input::SpeechStarted);
    script.on(Input::SpeechStarted);
    script.on(Input::NoteLeft);
    script.on(Input::NoteBack);
    for text in ["Stop", "listening."] {
        script.on(Input::InterruptedWords {
            text: text.into(),
            goes_on: false,
        });
    }
    assert!(
        script.talk.not_sent.is_empty(),
        "{:?}",
        script.talk.not_sent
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
    assert_eq!(
        script.on(Input::InterruptedWords {
            text: "is it cubed".into(),
            goes_on: false
        }),
        NOTHING
    );
    assert_eq!(script.on(Input::SpeechStarted), NOTHING);
    assert_eq!(script.on(Input::NoteBack), ["microphone true"]);
    assert_eq!(script.talk.not_sent.join(" "), "why is it cubed");
    assert_eq!(script.on(heard("is it cubed")), NOTHING);
    assert_eq!(script.talk.state(), State::Listening);
    assert_eq!(script.hear("now"), ["question: now", "ask 1: now"]);
}

#[test]
fn leaving_keeps_only_the_new_words_of_a_longer_clip() {
    let mut script = Script::new();
    script.hear("Why is this?");
    script.on(Input::SpeechStarted);
    script.on(Input::SpeechStarted);
    script.on(went_on("Why is this? And this?"));
    for _ in 0..2 {
        script.on(Input::NoteLeft);
        assert_eq!(
            script.on(Input::NoteBack),
            ["microphone true", "question: Why is this?"]
        );
        assert_eq!(script.talk.not_sent, ["And this?"]);
    }
}

#[test]
fn late_words_belong_to_their_own_pause_and_are_kept_once() {
    let mut script = asked_why();
    script.sound(5);
    for (before, longer, kept) in [
        ("Why?", "Why? And the plate?", "Why? And the plate?"),
        (
            "What about the nut?",
            "What about the nut? And the bolt?",
            "Why? And the plate? What about the nut? And the bolt?",
        ),
    ] {
        script.on(Input::SpeechStarted);
        script.on(Input::SpeechStarted);
        script.on(heard(before));
        script.on(Input::NoteLeft);
        script.on(Input::NoteBack);
        assert_eq!(
            script.on(Input::InterruptedWords {
                text: longer.into(),
                goes_on: true,
            }),
            NOTHING
        );
        assert_eq!(script.on(Input::HearingFinished), NOTHING);
        assert_eq!(script.talk.not_sent.join(" "), kept);
    }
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

fn clips(said: &str) -> impl Iterator<Item = (&str, Option<&str>)> {
    let splits = said
        .match_indices(' ')
        .map(|(at, _)| (&said[..at], Some(&said[at + 1..])));
    std::iter::once((said, None)).chain(splits)
}

fn ends(mut script: Script, first: Input, rest: Option<&str>) -> bool {
    script.on(Input::SpeechStarted);
    if rest.is_some() {
        script.on(Input::SpeechStarted);
    }
    script.on(first);
    if let Some(rest) = rest {
        assert_eq!(script.talk.state(), State::Hearing);
        script.on(heard(rest));
    }
    script.talk.state() == State::Ended
}

/// Each sentence at each moment: in silence, while Claude speaks, going on from a
/// question, and last in a breath that said something else first.
#[test]
fn what_ends_the_talk_and_what_does_not() {
    const ALWAYS: [bool; 4] = [true, true, true, true];
    const ALONE: [bool; 4] = [true, false, false, false];
    const NEVER: [bool; 4] = [false, false, false, false];
    let moments: [(fn() -> Script, fn(&str) -> Input); 4] = [
        (Script::new, heard),
        (
            || {
                let mut script = asked_why();
                script.sound(5);
                script
            },
            heard,
        ),
        (
            || {
                let mut script = Script::new();
                script.hear("why is this");
                script
            },
            |said| went_on(&format!("why is this? {said}")),
        ),
        (Script::new, |said| {
            heard(&format!("The load is ten. {said}"))
        }),
    ];
    let mut wrong = Vec::new();
    for (said, expected) in [
        ("Stop listening.", ALWAYS),
        ("Now I see how. End the talk.", ALWAYS),
        ("The spring does that. Stop listening.", ALWAYS),
        ("I see why. Stop listening.", ALWAYS),
        ("Now I know how to do it. Stop listening.", ALWAYS),
        ("Stop listening. Bye.", ALWAYS),
        ("Stop listening, that's all.", ALWAYS),
        ("End this talk", ALWAYS),
        ("Turn off your microphone", ALWAYS),
        ("Mic off", ALWAYS),
        ("stop listening now", ALWAYS),
        ("Stop listening to me.", ALWAYS),
        ("Ok, stop listening, please. Thank you.", ALWAYS),
        ("Stop talking to me!", ALWAYS),
        ("Stop the talk.", ALWAYS),
        ("End the talk.", ALWAYS),
        ("End the conversation.", ALWAYS),
        ("Exit speak mode.", ALWAYS),
        ("Leave voice mode now.", ALWAYS),
        ("Microphone off.", ALWAYS),
        ("Turn off the microphone, please.", ALWAYS),
        ("Turn off the mic, please.", ALWAYS),
        ("Don't turn the mic off.", NEVER),
        ("Do not turn the mic off.", NEVER),
        ("Why didn't you stop listening?", NEVER),
        ("Why won't it stop listening?", NEVER),
        ("Why don't you stop listening?", NEVER),
        ("Maybe not. Stop listening.", ALWAYS),
        ("Why not? Stop listening.", ALWAYS),
        ("Stop listening, that's it.", ALWAYS),
        ("Arrête d’écouter.", ALWAYS),
        ("Arrête de m’écouter.", ALWAYS),
        ("Goodbye.", ALONE),
        ("Bye.", ALONE),
        ("Bye bye.", ALONE),
        ("That is all.", ALONE),
        ("Okay, Claude, that’s all. Thanks!", ALONE),
        ("Thanks, that's it.", ALONE),
        ("We're done.", ALONE),
        ("Merci, au revoir !", ALONE),
        ("C'est tout.", ALONE),
        ("Stop.", NEVER),
        ("Stop talking.", NEVER),
        ("Why does it stop listening to the load?", NEVER),
        ("Stop listening to me and explain.", NEVER),
        ("Stop listening?", ALWAYS),
        ("Can you stop listening?", ALWAYS),
        ("Microphone off?", ALWAYS),
        ("the load is ten stop listening", ALWAYS),
        ("The load is ten, STOP LISTENING!", ALWAYS),
        ("The load is ten — stop listening to me now please.", ALWAYS),
        ("Why does the beam stop here? Stop listening?", ALWAYS),
        ("I get it. Stop listening.", ALWAYS),
        ("Please could you stop listening to me?", ALWAYS),
        ("Why is it? Microphone off.", ALWAYS),
        ("How do I stop listening?", NEVER),
        ("Why can't I stop listening?", NEVER),
        ("Why doesn't it stop listening?", NEVER),
        ("When do you stop listening?", NEVER),
        ("Don't stop listening.", NEVER),
        ("Please do not end the talk.", NEVER),
        ("Never turn off the microphone.", NEVER),
        ("why does the microphone stop listening", NEVER),
        ("Can the microphone stop listening?", ALWAYS),
        ("Why did you stop listening?", NEVER),
        ("How do you stop listening?", NEVER),
        ("Why is the microphone off?", NEVER),
        ("How to end the conversation", NEVER),
        ("Does the student stop listening?", ALWAYS),
        ("How can I leave voice mode?", NEVER),
        ("Does he stop listening?", ALWAYS),
        ("Why does the beam stop here?", NEVER),
        ("Goodbye to the shear force", NEVER),
        ("Stop listening to the reaction, look at the load.", NEVER),
        ("Goodbye?", ALONE),
        ("That's it.", NEVER),
        ("that is all it takes", NEVER),
        ("say goodbye", NEVER),
        ("Thank you.", NEVER),
    ] {
        for (first, rest) in clips(said) {
            let ended = moments.map(|(start, input)| ends(start(), input(first), rest));
            if ended != expected {
                wrong.push(format!("{first:?} / {rest:?}: {ended:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What Claude says neither ends the talk with a goodbye nor keeps the student
/// from ending it.
#[test]
fn claude_neither_ends_the_talk_nor_holds_it_open() {
    let mut wrong = Vec::new();
    for (spoken, text, expected) in [
        ("That is all.", "That is all.", false),
        ("That is all.", "That's all.", false),
        ("Au revoir.", "Au revoir.", false),
        ("You can say stop listening to end.", "stop listening", true),
        ("Say microphone off.", "Microphone off.", true),
        ("Say exit voice mode.", "Exit voice mode.", true),
        ("Say stop listening to me.", "Stop listening to me.", true),
    ] {
        for (first, rest) in clips(text) {
            let mut script = Script::new();
            script.hear("why?");
            script.reply(&format!("{spoken}\n"));
            script.sound(3);
            if ends(script, heard(first), rest) != expected {
                wrong.push(format!("{spoken:?} heard as {first:?} / {rest:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_echo_before_the_student_is_as_good_as_silence() {
    // Claude is speaking, and `open` clips have begun.
    let speaking = |open: usize| {
        let mut script = Script::new();
        script.hear("why?");
        script.reply("The slope is zero in the middle.\n");
        script.sound(10);
        for _ in 0..open {
            script.on(Input::SpeechStarted);
        }
        script
    };
    // What two of them held is known.
    let listen = |open: usize, first: &str, second: &str| {
        let mut script = speaking(open);
        let mut lines = script.on(heard(first));
        lines.extend(script.on(heard(second)));
        lines
    };
    let mut wrong = Vec::new();
    // With a third clip still open, the student's words only come to the page.
    for open in [2, 3] {
        for student in ["why is that", "Stop.", "In French.", "Stop listening."] {
            let alone = listen(open, "", student);
            if (open, student) == (2, "Stop listening.") {
                assert_eq!(alone.last().unwrap(), "end: Asked, 1");
            }
            let lines = listen(open, "slope is zero in the", student);
            if lines != alone {
                wrong.push(format!("{student:?} of {open}: {lines:?}"));
            }
        }
    }
    // Two clips too short to be known for an echo are one together.
    let lines = listen(2, "the slope", "is zero");
    if lines.iter().any(|line| line.starts_with("ask ")) {
        wrong.push(format!("in two halves: {lines:?}"));
    }
    // What is typed while a clip is open is sent without the echo.
    let mut script = speaking(2);
    script.on(heard("slope is zero in the"));
    let lines = script.type_in("what is a slope");
    if !lines
        .iter()
        .any(|line| line.starts_with("ask 2: what is a slope (typed)"))
    {
        wrong.push(format!("typed: {lines:?}"));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_sentence_with_the_first_new_word_is_left_whole() {
    for (sent, heard_again, last) in [
        (
            "is it 10",
            "Is it 10.5 newtons?",
            "end: Asked, 0 (not sent: Is it 10.5 newtons?)",
        ),
        (
            "why is it",
            "Why is? It bends.",
            "end: Asked, 0 (not sent: It bends.)",
        ),
        ("why is it", "Why is it?", "end: Asked, 0"),
    ] {
        let mut script = Script::new();
        script.hear(sent);
        script.on(Input::SpeechStarted);
        let lines = script.on(went_on(&format!("{heard_again} Stop listening.")));
        assert_eq!(lines.last().unwrap(), last, "{heard_again}");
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
        let mut lines = script.hear("Please stop listening now.");
        // The speech program hears of this when somebody begins to speak.
        lines.retain(|line| line != "goes on");
        assert_eq!(lines, ending);
        assert_eq!(script.talk.state(), State::Ended);
    }
}

#[test]
fn what_was_said_before_the_words_that_end_goes_with_the_end() {
    let load = "The load is 10.5 kN.";
    for (clips, left) in [
        (vec![heard("The load is 10.5 kN. Stop listening.")], load),
        (vec![heard("Okay. Stop listening.")], "Okay."),
        (
            vec![heard("The load is TEN can you stop listening?")],
            "The load is TEN",
        ),
        (
            vec![heard("The load is ten stop"), heard("listening")],
            "The load is ten",
        ),
        (
            vec![heard("The load is ten, stop listening.")],
            "The load is ten,",
        ),
        (
            vec![heard("The load is ten — stop listening.")],
            "The load is ten —",
        ),
        (
            vec![heard(load), went_on("The load is 10.5 kN. Stop listening.")],
            load,
        ),
        (vec![heard(load), heard("Microphone off.")], load),
        (
            vec![heard("The mic is on. Turn off the mic.")],
            "The mic is on.",
        ),
        (
            vec![heard(load), heard("And the span."), heard("End the talk.")],
            "The load is 10.5 kN. And the span.",
        ),
    ] {
        let mut script = Script::new();
        for _ in &clips {
            script.on(Input::SpeechStarted);
        }
        let story = format!("{clips:?}");
        let lines: Vec<_> = clips.into_iter().flat_map(|clip| script.on(clip)).collect();
        let last = lines.last().map(String::as_str);
        assert_eq!(
            last,
            Some(format!("end: Asked, 0 (not sent: {left})").as_str()),
            "{story}"
        );
        assert!(
            !lines.iter().any(|line| line.starts_with("ask ")),
            "{story}"
        );
    }
}

#[test]
fn a_command_that_goes_on_from_a_question() {
    for (text, last) in [
        ("Why is this? Stop.", "show nothing"),
        ("Why is that? Quiet!", "notice: Quiet"),
        ("Why is this? In French.", "notice: Listening(French)"),
        ("Why is this? Stop listening.", "end: Asked, 0"),
        (
            "WHY IS THIS, Okay. Stop listening?",
            "end: Asked, 0 (not sent: WHY IS THIS, Okay.)",
        ),
        // A goodbye that follows a question is part of it, however it was understood.
        (
            "Why is the? Okay, bye.",
            "ask 2: Why is the? Okay, bye. (replaces)",
        ),
        ("Why? That's all.", "ask 2: Why? That's all. (replaces)"),
        (
            "Why is this? Does it stop listening?",
            "end: Asked, 0 (not sent: Does it)",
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
