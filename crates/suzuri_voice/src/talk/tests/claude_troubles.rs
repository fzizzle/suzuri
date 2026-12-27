//! No connection, signed out, and a Claude that stops, refuses or takes too long.

use super::*;
use pretty_assertions::assert_eq;

#[test]
fn offline_keeps_the_question() {
    let mut script = Script::new();
    script.hear("why?");
    assert_eq!(
        script.on(failed(Some(1), Problem::Offline)),
        ["notice: Offline { asks_later: true }"]
    );
    assert_eq!(script.talk.state(), State::Listening);
    assert_eq!(script.wakes_in(), Some(5));
    assert_eq!(script.wait(4), NOTHING);
    assert_eq!(script.wait(1), ["ask 2: why?"]);
    assert_eq!(script.on(failed(Some(2), Problem::Offline)), NOTHING);
    assert_eq!(script.wait(5), ["ask 3: why?"]);
    assert_eq!(
        script.text("Because.\n"),
        ["question: why?", "say 1: Because."]
    );
    script.done();
    assert_eq!(
        script.sound_all(),
        ["show: Because.", "keep: why? -> Because."]
    );
}

#[test]
fn offline_in_mid_answer_keeps_no_question() {
    let mut script = asked_why();
    script.sound(0);
    assert_eq!(script.on(failed(Some(1), Problem::Offline)), NOTHING);
    assert_eq!(
        script.sound_all().split_off(3),
        [
            "broke off: That is all.",
            "keep (cut): why is this -> It is a cube. / The length counts. / That is all.",
        ]
    );
    assert_eq!(script.wakes_in(), Some(600));

    let mut script = Script::quiet();
    script.hear("why?");
    script.text("One.\n");
    assert_eq!(
        script.on(failed(Some(1), Problem::Offline)),
        ["broke off: One.", "keep (cut): why? -> One."]
    );
    assert_eq!(script.wait(6), NOTHING);
    script.on(Input::Trouble(Trouble::NoSoundArriving));
    assert_eq!(script.on(Input::MicrophoneBack), ["broke off: One."]);
}

#[test]
fn a_written_answer_comes_back_after_a_notice() {
    let answered = || {
        let mut script = Script::quiet();
        script.hear("why?");
        script.reply("One.");
        script
    };

    let mut script = Script::quiet();
    script.hear("why?");
    script.text("One.\n");
    assert_eq!(
        script.on(failed(Some(1), Problem::Limit { until: None })),
        [
            "broke off: One.",
            "keep (cut): why? -> One.",
            "notice: Limit { until: None }"
        ]
    );
    assert_eq!(script.wakes_in(), Some(6));
    assert_eq!(script.wait(5), NOTHING);
    assert_eq!(script.wait(1), ["broke off: One."]);
    assert_eq!(script.wakes_in(), Some(594));

    // A notice that is not true any more goes at once.
    let mut script = answered();
    script.on(Input::Trouble(Trouble::NoSoundArriving));
    assert_eq!(script.on(Input::MicrophoneBack), ["answer: One."]);
    script.on(Input::Trouble(Trouble::NoSoundArriving));
    assert_eq!(script.wait(6), ["answer: One."]);
    assert_eq!(script.on(Input::MicrophoneBack), NOTHING);

    // Every notice has its time.
    script.on(Input::SetQuiet(false));
    script.wait(4);
    assert_eq!(script.hear("quiet"), ["quiet true", "notice: Quiet"]);
    assert_eq!(script.wait(4), NOTHING);
    assert_eq!(script.wait(2), ["answer: One."]);

    // One that asks for something stays until that is done.
    let mut script = answered();
    script.on(failed(None, Problem::SignedOut));
    assert_eq!(script.wait(60), NOTHING);
    assert_eq!(
        script.on(Input::TryAgain),
        ["open", "microphone true", "answer: One."]
    );
    script.on(failed(None, Problem::Offline));
    assert_eq!(script.wait(5), ["open"]);
    assert_eq!(script.wait(5), NOTHING);
    assert_eq!(
        script.on(Input::Partner(PartnerEvent::Ready)),
        ["answer: One."]
    );

    // Away from the note.
    script.on(Input::SetQuiet(false));
    script.on(Input::NoteLeft);
    assert_eq!(script.wait(6), NOTHING);
    assert_eq!(
        script.on(Input::NoteBack),
        ["microphone true", "answer: One."]
    );

    // The next question takes its place for good.
    script.on(Input::Trouble(Trouble::NoSoundArriving));
    script.type_in("and now?");
    script.on(Input::Trouble(Trouble::NoMicrophone));
    assert_eq!(script.wait(6), NOTHING);
    assert_eq!(script.on(Input::MicrophoneBack), ["question: and now?"]);
}

#[test]
fn offline_while_opening() {
    let mut script = Script::new();
    assert_eq!(
        script.on(failed(None, Problem::Offline)),
        ["notice: Offline { asks_later: false }"]
    );
    assert_eq!(script.wait(5), ["open"]);
    assert_eq!(script.on(failed(None, Problem::Offline)), NOTHING);
    assert_eq!(
        script.hear("why?"),
        ["question: why?", "open", "ask 1: why?"]
    );
    assert_eq!(
        script.on(failed(None, Problem::Offline)),
        ["notice: Offline { asks_later: true }"]
    );
    assert_eq!(script.wait(5), ["open", "ask 2: why?"]);
    assert_eq!(
        script.on(Input::Partner(PartnerEvent::Ready)),
        ["question: why?"]
    );
    assert_eq!(script.talk.state(), State::Thinking);

    let mut script = Script::new();
    script.on(failed(None, Problem::Offline));
    script.wait(5);
    assert_eq!(
        script.on(Input::Partner(PartnerEvent::Ready)),
        ["show nothing"]
    );

    // The network swallows everything.
    assert_eq!(
        script.on(failed(None, Problem::Other("No.".to_string()))),
        ["notice: NotReached"]
    );

    // Claude Code starts, and then stops.
    let mut script = Script::new();
    script.on(failed(None, Problem::Offline));
    script.wait(5);
    assert_eq!(
        script.on(failed(None, Problem::Stopped)),
        ["show nothing", "open"]
    );
}

#[test]
fn going_on_talking_while_offline() {
    let mut script = Script::new();
    script.hear("why is this");
    script.on(failed(Some(1), Problem::Offline));
    assert_eq!(script.on(Input::SpeechStarted), ["goes on"]);
    // Not while somebody speaks.
    assert_eq!(script.wait(5), NOTHING);
    assert_eq!(
        script.on(heard("cubed")),
        [
            "question: why is this cubed",
            "ask 2: why is this cubed (replaces)"
        ]
    );
    assert_eq!(
        script.on(failed(Some(2), Problem::Offline)),
        ["notice: Offline { asks_later: true }"]
    );
    assert_eq!(script.wait(5), ["ask 3: why is this cubed (replaces)"]);

    // A new session has nothing to replace.
    script.on(failed(None, Problem::Offline));
    assert_eq!(script.wait(5), ["open", "ask 4: why is this cubed"]);
    script.on(failed(Some(4), Problem::Offline));
    assert_eq!(script.hear("stop"), ["goes on", "show nothing"]);
    assert_eq!(script.wait(5), NOTHING);
}

#[test]
fn waiting_shows_the_notice_only() {
    let mut script = Script::new();
    script.hear("why?");
    assert_eq!(
        script.on(waiting(Some(1), Problem::Offline)),
        ["notice: Offline { asks_later: true }"]
    );
    assert_eq!(script.wait(20), NOTHING);
    assert_eq!(script.on(waiting(Some(1), Problem::Offline)), NOTHING);
    assert_eq!(script.wait(29), NOTHING);
    // The question is kept also when Claude Code says nothing more.
    assert_eq!(script.wait(1), ["stop claude"]);
    assert_eq!(script.wait(5), ["ask 2: why?"]);
    assert_eq!(
        script.reply("Because."),
        ["question: why?", "say 1: Because."]
    );
}

#[test]
fn signed_out() {
    for (problem, notice) in [
        (Problem::SignedOut, "notice: SignIn"),
        (Problem::NotInstalled, "notice: NotInstalled"),
        (
            Problem::Unavailable("No such model.".to_string()),
            "notice: Unavailable(\"No such model.\")",
        ),
    ] {
        let mut script = Script::new();
        script.hear("why?");
        assert_eq!(
            script.on(failed(None, problem.clone())),
            ["microphone false", notice]
        );
        assert_eq!(script.talk.state(), State::Stuck);
        assert_eq!(script.wakes_in(), Some(600));
        assert_eq!(script.hear("hello?"), NOTHING);
        assert_eq!(script.on(Input::SetQuiet(true)), ["quiet true"]);
        script.on(Input::SetQuiet(false));
        assert_eq!(
            script.on(Input::TryAgain),
            ["open", "microphone true", "question: why?", "ask 2: why?"]
        );
        assert_eq!(script.on(Input::TryAgain), NOTHING);

        // Writing a question tries again too.
        script.on(failed(Some(2), problem.clone()));
        assert_eq!(
            script.type_in("and that?"),
            [
                "open",
                "microphone true",
                "question: why?",
                "question: why? and that?",
                "ask 3: why? and that? (typed)"
            ]
        );

        let mut script = Script::new();
        script.on(failed(None, problem));
        assert_eq!(
            script.on(Input::TryAgain),
            ["open", "microphone true", "show nothing"]
        );
    }
}

#[test]
fn signed_out_while_speaking() {
    let mut script = Script::new();
    script.on(Input::SpeechStarted);
    script.on(Input::SpeechStarted);
    script.on(heard("why?"));
    assert_eq!(
        script.on(failed(None, Problem::SignedOut)),
        ["question: why?", "microphone false", "notice: SignIn"]
    );
    assert_eq!(
        script.on(Input::TryAgain).last().map(String::as_str),
        Some("ask 1: why?")
    );

    // The words go on from a question that waits.
    let mut script = Script::new();
    script.hear("why is this");
    script.on(failed(Some(1), Problem::Offline));
    script.on(Input::SpeechStarted);
    script.on(Input::SpeechStarted);
    script.on(went_on("why is this cubed"));
    script.on(failed(None, Problem::SignedOut));
    assert_eq!(
        script.on(Input::TryAgain).last().map(String::as_str),
        Some("ask 2: why is this cubed")
    );
}

#[test]
fn signing_in_while_away() {
    let mut script = Script::new();
    script.hear("why?");
    script.on(failed(None, Problem::SignedOut));
    assert_eq!(script.on(Input::NoteLeft), ["show nothing"]);
    assert_eq!(script.on(Input::TryAgain), ["open", "ask 2: why?"]);
    assert_eq!(script.reply("Because."), NOTHING);
    assert_eq!(
        script.on(Input::NoteBack),
        ["microphone true", "question: why?", "say 1: Because."]
    );

    // Back without having signed in.
    let mut script = Script::new();
    script.hear("why?");
    script.on(failed(None, Problem::SignedOut));
    script.on(Input::NoteLeft);
    assert_eq!(script.on(Input::NoteBack), ["notice: SignIn"]);
    assert_eq!(script.talk.state(), State::Stuck);
}

#[test]
fn a_problem_while_away_is_shown_on_coming_back() {
    let mut script = Script::new();
    script.hear("why?");
    script.on(Input::NoteLeft);
    assert_eq!(script.on(failed(Some(1), Problem::Offline)), NOTHING);
    assert_eq!(script.wait(100), NOTHING);
    assert_eq!(
        script.on(Input::NoteBack),
        [
            "microphone true",
            "notice: Offline { asks_later: true }",
            "ask 2: why?"
        ]
    );
}

#[test]
fn claude_stops_once() {
    let mut script = Script::new();
    script.hear("why?");
    script.reply("One.");
    script.sound_all();
    script.hear("and now?");
    script.text("Half a sen");
    assert_eq!(
        script.on(failed(None, Problem::Stopped)),
        ["open", "ask 3: and now?"]
    );
    assert_eq!(script.talk.turns().len(), 1);
    assert_eq!(script.reply("Two."), ["say 2: Two."]);
    script.sound_all();
    script.wait(60);
    assert_eq!(script.on(failed(None, Problem::Stopped)), ["open"]);
}

#[test]
fn claude_stops_while_the_student_goes_on() {
    for (words, ask) in [
        (heard(""), "ask 2: why is this"),
        (heard("cubed"), "ask 2: why is this cubed"),
    ] {
        let mut script = Script::new();
        script.hear("why is this");
        script.on(failed(Some(1), Problem::Offline));
        script.on(Input::SpeechStarted);
        assert_eq!(
            script.on(failed(None, Problem::Stopped)),
            ["question: why is this", "open"]
        );
        assert_eq!(script.on(words).last().map(String::as_str), Some(ask));
    }
}

#[test]
fn a_session_that_is_over_has_nothing_to_say() {
    let mut script = Script::new();
    script.hear("why?");
    script.on(failed(None, Problem::SignedOut));
    for input in [
        failed(None, Problem::Stopped),
        failed(Some(1), Problem::Busy),
        waiting(None, Problem::Offline),
        Input::Partner(PartnerEvent::Ready),
    ] {
        assert_eq!(script.on(input), NOTHING);
    }
    assert_eq!(script.talk.state(), State::Stuck);
}

#[test]
fn claude_stops_twice_in_a_minute() {
    let mut script = Script::new();
    script.hear("why?");
    script.on(failed(None, Problem::Stopped));
    script.wait(29);
    assert_eq!(
        script.on(failed(None, Problem::Stopped)),
        ["notice: ClaudeStopped", "end: ClaudeStopped, 0"]
    );
}

#[test]
fn claude_stops_in_mid_answer() {
    let mut script = asked_why();
    script.sound(5);
    assert_eq!(script.on(failed(None, Problem::Stopped)), NOTHING);
    assert_eq!(script.talk.state(), State::Speaking);
    assert_eq!(
        script.sound_all(),
        [
            "line at 4",
            "show: The length counts.",
            "show: That is all.",
            "broke off: That is all.",
            "keep (cut): why is this -> It is a cube. / The length counts. / That is all.",
            "open",
        ]
    );
    assert_eq!(
        script.hear("and now?").last().map(String::as_str),
        Some("ask 2: and now? (heard: It is a cube. The length counts. That is all.)")
    );

    // The student does not wait for the end.
    let mut script = asked_why();
    script.sound(5);
    script.on(failed(None, Problem::Stopped));
    assert_eq!(
        script.hear("and now?"),
        [
            "stop sound",
            "cut: It is",
            "keep (cut): why is this -> It is",
            "question: and now?",
            "open",
            "ask 2: and now? (heard: It is)",
        ]
    );

    let mut script = asked_why();
    script.sound(5);
    script.on(failed(None, Problem::Stopped));
    assert_eq!(
        script.on(Input::Hush),
        [
            "stop sound",
            "cut: It is",
            "keep (cut): why is this -> It is",
            "open"
        ]
    );
}

#[test]
fn a_complete_answer_is_said_to_its_end() {
    let mut script = asked_why();
    script.done();
    script.sound(5);
    assert_eq!(script.on(failed(None, Problem::SignedOut)), NOTHING);
    assert_eq!(
        script.sound_all().split_off(3),
        [
            "keep: why is this -> It is a cube. / The length counts. / That is all.",
            "microphone false",
            "notice: SignIn",
        ]
    );
}

#[test]
fn no_answer_in_30_seconds() {
    let mut script = Script::new();
    script.hear("why?");
    script.wait(20);
    script.text("Beca");
    assert_eq!(script.wakes_in(), Some(30));
    assert_eq!(script.wait(29), NOTHING);
    assert_eq!(script.wait(1), ["stop claude", "notice: NoAnswer"]);
    assert_eq!(script.text("use.\n"), NOTHING);
    assert_eq!(script.talk.state(), State::Listening);

    // A question that goes on is not given up.
    script.hear("why is this");
    script.on(Input::SpeechStarted);
    assert_eq!(script.wait(40), NOTHING);
    assert_eq!(
        script.on(heard("cubed")).last().map(String::as_str),
        Some("ask 3: why is this cubed (replaces)")
    );
    script.on(Input::SpeechStarted);
    script.now += Duration::from_secs(40);
    assert_eq!(script.on(heard("")), ["stop claude", "notice: NoAnswer"]);

    // What has come is said first.
    let mut script = asked_why();
    assert_eq!(script.wait(30), ["stop claude"]);
    let lines = script.sound_all();
    assert!(lines.contains(&"broke off: That is all.".to_string()));
    assert!(script.talk.turns().iter().all(|turn| turn.cut));
}

#[test]
fn a_slow_model_is_given_more_time() {
    let (mut script, _) = Script::start(TalkOptions {
        patience: Duration::from_secs(120),
        ..options()
    });
    script.hear("why?");
    assert_eq!(script.wait(119), NOTHING);
    script.text("Beca");
    assert_eq!(script.wait(119), NOTHING);
    assert_eq!(script.wait(1), ["stop claude", "notice: NoAnswer"]);
}

#[test]
fn limit_busy_and_too_long() {
    for (problem, notice) in [
        (Problem::Busy, "notice: Busy"),
        (
            Problem::Limit { until: Some(9) },
            "notice: Limit { until: Some(9) }",
        ),
        (Problem::Other("Oh.".to_string()), "notice: NoAnswer"),
    ] {
        let mut script = Script::new();
        script.hear("why?");
        assert_eq!(script.on(failed(Some(1), problem.clone())), [notice]);
        assert_eq!(script.talk.state(), State::Listening);
        assert_eq!(script.wakes_in(), Some(600));
        assert_eq!(
            script.hear("and now?"),
            ["question: and now?", "ask 2: and now?"]
        );
        script.on(failed(None, problem));
        assert_eq!(
            script.hear("and now?"),
            ["question: and now?", "open", "ask 3: and now?"]
        );
    }
}

#[test]
fn a_full_session_is_followed_by_a_new_one() {
    let too_long = |turn| failed(Some(turn), Problem::TooLong);
    let mut script = Script::new();
    script.hear("why?");
    script.reply("Because.");
    script.sound_all();
    script.hear("and now?");
    assert_eq!(script.on(too_long(2)), ["open", "ask 3: and now?"]);
    // A note that is too long for a new one is too long.
    assert_eq!(script.on(too_long(3)), ["notice: TooLong"]);
    assert_eq!(
        script.hear("and now?"),
        ["question: and now?", "open", "ask 4: and now?"]
    );
    assert_eq!(script.reply("Two."), ["say 2: Two."]);

    // When a part of the answer has come, the next question goes to a new one.
    script.sound_all();
    script.hear("and then?");
    script.text("Three.\n");
    script.on(too_long(5));
    assert_eq!(
        script.sound_all(),
        [
            "show: Three.",
            "broke off: Three.",
            "keep (cut): and then? -> Three."
        ]
    );
    assert_eq!(
        script.hear("why?"),
        ["question: why?", "open", "ask 6: why? (heard: Three.)"]
    );
}

#[test]
fn an_old_program_is_still_unusable_for_the_voice() {
    let end = |problem: Problem| {
        let at_the_start = Script::new().on(failed(None, problem.clone()));
        let mut script = Script::new();
        script.hear("Why?");
        script.text("One.\nTwo");
        (at_the_start, script.on(failed(None, problem)))
    };
    let (at_the_start, in_an_answer) = end(Problem::TooOld);
    assert_eq!(
        at_the_start,
        ["notice: ClaudeUnusable", "end: ClaudeUnusable, 0"]
    );
    assert_eq!((at_the_start, in_an_answer), end(Problem::Unusable));
    for is_asked in [true, false] {
        assert_eq!(
            Notice::of(Problem::TooOld, is_asked),
            Notice::ClaudeUnusable
        );
    }
}
