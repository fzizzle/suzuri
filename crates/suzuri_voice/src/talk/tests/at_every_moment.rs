//! Anything at any moment, and what holds at the end.

use super::*;
use pretty_assertions::assert_eq;
use rand::{Rng as _, SeedableRng as _, rngs::StdRng};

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
