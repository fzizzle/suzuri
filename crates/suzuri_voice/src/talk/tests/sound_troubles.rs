//! The microphone, the speech program and the loudspeaker.

use super::*;
use pretty_assertions::assert_eq;

#[test]
fn microphone_troubles() {
    for (trouble, notice) in [
        (Trouble::NoMicrophone, "notice: NoMicrophone"),
        (Trouble::MicrophoneBusy, "notice: MicrophoneBusy"),
        (Trouble::MicrophoneRefused, "notice: MicrophoneRefused"),
        (Trouble::NoSoundArriving, "notice: NoSoundArriving"),
    ] {
        let mut script = Script::new();
        assert_eq!(script.on(Input::Trouble(trouble)), [notice]);
        assert_eq!(script.on(Input::Trouble(trouble)), NOTHING);
        assert_eq!(script.talk.state(), State::CannotHear);
        script.type_in("why?");
        script.reply("One.");
        script.sound_all();
        assert_eq!(script.talk.turns().len(), 1);
        assert_eq!(script.talk.state(), State::CannotHear);
        script.on(Input::MicrophoneBack);
        assert_eq!(script.talk.state(), State::Listening);
        script.on(Input::Trouble(trouble));
        assert_eq!(script.on(Input::MicrophoneBack), ["show nothing"]);

        // In the middle of a clip.
        script.hear("why");
        script.on(Input::SpeechStarted);
        assert_eq!(script.reply("One."), NOTHING);
        assert_eq!(script.on(Input::Trouble(trouble)), ["say 2: One.", notice]);
        assert_eq!(script.talk.state(), State::Thinking);
        script.sound(2);
        script.on(Input::MicrophoneBack);
        // The words were not lost after all.
        assert_eq!(
            script.on(Input::SpeechStarted),
            ["stop sound", "cut: ", "goes on"]
        );
        assert_eq!(script.on(heard("")), NOTHING);
        assert_eq!(
            script.on(heard("is it")).last().map(String::as_str),
            Some("ask 3: why is it (replaces)")
        );
    }
}

#[test]
fn words_that_wait_are_asked_when_the_microphone_is_lost() {
    let mut script = Script::new();
    script.on(Input::SpeechStarted);
    script.on(Input::SpeechStarted);
    script.on(heard("why?"));
    assert_eq!(
        script.on(Input::Trouble(Trouble::NoMicrophone)),
        ["question: why?", "ask 1: why?", "notice: NoMicrophone"]
    );
}

#[test]
fn speech_program_stops() {
    let mut script = asked_why();
    script.sound(5);
    script.on(Input::SpeechStarted);
    assert_eq!(
        script.on(Input::Trouble(Trouble::SpeechProgramStopped)),
        ["microphone false", "notice: SpeechProgramStopped"]
    );
    assert_eq!(script.talk.state(), State::Thinking);
    assert_eq!(
        script.done(),
        [
            "line at 4",
            "answer: It is a cube. / The length counts. / That is all.",
            "keep: why is this -> It is a cube. / The length counts. / That is all.",
        ]
    );
    assert_eq!(script.talk.state(), State::CannotHear);
    script.type_in("and now?");
    assert_eq!(
        script.reply("Two."),
        ["answer: Two.", "keep: and now? -> Two."]
    );
    script.on(Input::SetQuiet(true));
    assert_eq!(
        script.on(Input::SetQuiet(false)),
        ["quiet false", "notice: SpeechProgramStopped"]
    );
    assert_eq!(
        script.on(Input::SpeechReady),
        ["listen en", "microphone true", "answer: Two."]
    );
    assert_eq!(script.talk.state(), State::Listening);

    let mut script = Script::new();
    script.on(Input::Trouble(Trouble::SpeechProgramStopped));
    assert_eq!(
        script.on(Input::SpeechReady),
        ["listen en", "microphone true", "show nothing"]
    );
    script.on(Input::Trouble(Trouble::SpeechProgramStopped));
    script.on(Input::SetQuiet(true));
    script.on(Input::NoteLeft);
    script.on(Input::SpeechReady);
    script.on(Input::SetQuiet(false));
    assert_eq!(
        script.on(Input::NoteBack),
        ["microphone true", "notice: Speaking"]
    );
}

#[test]
fn the_speech_program_comes_back() {
    let mut script = Script::new();
    script.on(Input::SpeechStarted);
    assert_eq!(script.on(Input::SpeechProgramRestarted), ["listen en"]);
    assert_eq!(script.talk.state(), State::Listening);
    assert_eq!(script.on(heard("why")), NOTHING);

    let mut script = asked_why();
    script.sound_one();
    script.sound(5);
    for ids in [(4, 5), (6, 7), (8, 9)] {
        assert_eq!(
            script.on(Input::SpeechProgramRestarted),
            [
                "stop sound".to_string(),
                "listen en".to_string(),
                format!("say {}: The length counts.", ids.0),
                format!("say {}: That is all.", ids.1),
            ]
        );
        script.sound(5);
    }
}

#[test]
fn no_loudspeaker_writes() {
    let mut script = asked_why();
    script.done();
    script.sound(5);
    assert_eq!(
        script.on(Input::Trouble(Trouble::NoSpeaker)),
        [
            "stop sound",
            "line at 4",
            "answer: It is a cube. / The length counts. / That is all.",
            "keep: why is this -> It is a cube. / The length counts. / That is all.",
            "notice: NoSpeaker",
        ]
    );
    assert_eq!(script.talk.state(), State::Listening);
    script.hear("and now?");
    assert_eq!(script.text("One.\n"), NOTHING);
    // This answer was begun in writing.
    assert_eq!(script.on(Input::LoudspeakerBack), NOTHING);
    assert_eq!(script.done(), ["answer: One.", "keep: and now? -> One."]);
    script.hear("and then?");
    assert_eq!(script.reply("Two."), ["say 4: Two."]);
    script.sound_all();

    script.on(Input::Trouble(Trouble::NoSpeaker));
    assert_eq!(script.on(Input::LoudspeakerBack), ["show nothing"]);

    // A loudspeaker that came back while nobody was there is not told.
    script.on(Input::Trouble(Trouble::NoSpeaker));
    script.on(Input::NoteLeft);
    script.on(Input::NoteBack);
    script.hear("and then?");
    assert_eq!(script.reply("Two."), ["say 5: Two."]);

    script.sound_all();
    script.on(Input::Trouble(Trouble::NoSpeaker));
    script.on(Input::SetQuiet(true));
    script.on(Input::NoteLeft);
    script.on(Input::SetQuiet(false));
    assert_eq!(
        script.on(Input::NoteBack),
        ["microphone true", "notice: Speaking"]
    );

    let mut script = Script::quiet();
    assert_eq!(script.on(Input::Trouble(Trouble::NoSpeaker)), NOTHING);
    assert_eq!(
        script.on(Input::SetQuiet(false)),
        ["quiet false", "notice: NoSpeaker"]
    );
}

#[test]
fn a_voice_that_fails_writes_until_the_sound_is_opened_anew() {
    let mut script = asked_why();
    script.done();
    assert_eq!(
        script.on(Input::Trouble(Trouble::NoVoice)).last(),
        Some(&"notice: NoVoice".to_string())
    );
    script.on(Input::SetQuiet(true));
    assert_eq!(
        script.on(Input::SetQuiet(false)),
        ["quiet false", "notice: NoVoice"]
    );
    script.on(Input::NoteLeft);
    script.on(Input::NoteBack);
    script.hear("and now?");
    assert_eq!(script.reply("Two."), ["say 4: Two."]);
}
