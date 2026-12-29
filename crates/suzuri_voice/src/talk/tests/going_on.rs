//! Going on, coughing, speaking over the answer and stopping it.

use super::*;
use pretty_assertions::assert_eq;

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
        "slope is zero",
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
        "slope is",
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
    for ((from, until), is_joined) in moments.flat_map(|moment| [(moment, false), (moment, true)]) {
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
        let moment = format!("from {from} until {until} joined {is_joined}: {before:?} {after:?}");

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
    for ((from, until), cough) in moments
        .flat_map(|moment| [heard(""), went_on("Why?"), went_on("")].map(|cough| (moment, cough)))
    {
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
