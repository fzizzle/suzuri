//! Engines without speech, so that every ordinary build has a speech program
//! that runs and answers. They open no model and no device.
#![cfg(not(suzuri_speech))]

use std::{collections::HashMap, f32::consts::TAU, thread, time::Duration};

use anyhow::Result;

use crate::{
    protocol::{Language, RATE, Start},
    server::{Activity, Engines, Recogniser, Voice},
};

pub const NAME: &str = "stand-in";
/// With this in place of the recogniser's file, recognising never ends.
pub const RECOGNISER_THAT_NEVER_ENDS: &str = "never-ends";
/// Written to standard output for each clip, as real speech libraries do.
pub const STRAY_LINE: &str = "stand-in recogniser at work";

const VOICE_RATE: u32 = 22_050;
const VOICE_CHUNK: usize = 1_024;
const SAMPLES_PER_LETTER: usize = VOICE_RATE as usize * 60 / 1_000;
const PITCH: f32 = 220.0;
const LOUDNESS: f32 = 0.3;
const LOUD_ENOUGH_FOR_SPEECH: f32 = 0.02;

pub fn stand_in_engines(start: &Start) -> Result<Engines> {
    let never_ends = start.recogniser.as_os_str() == RECOGNISER_THAT_NEVER_ENDS;
    let voice = || Box::new(StandInVoice) as Box<dyn Voice>;
    Ok(Engines {
        name: NAME,
        activity: Box::new(StandInActivity),
        recogniser: Box::new(StandInRecogniser { never_ends }),
        guesser: None,
        voices: HashMap::from([(Language::English, voice()), (Language::French, voice())]),
    })
}

struct StandInActivity;

impl Activity for StandInActivity {
    fn probability(&mut self, frame: &[f32]) -> Result<f32> {
        let energy = frame.iter().map(|sample| sample * sample).sum::<f32>();
        let loudness = (energy / frame.len().max(1) as f32).sqrt();
        Ok(if loudness > LOUD_ENOUGH_FOR_SPEECH {
            1.0
        } else {
            0.0
        })
    }
}

struct StandInRecogniser {
    never_ends: bool,
}

impl Recogniser for StandInRecogniser {
    fn text(&mut self, audio: &[f32], _language: Language) -> Result<String> {
        // The run before the first question is on silence and has to end.
        if audio.iter().all(|sample| *sample == 0.0) {
            return Ok(String::new());
        }
        println!("{STRAY_LINE}");
        if self.never_ends {
            loop {
                thread::sleep(Duration::from_secs(1));
            }
        }
        Ok(format!(
            "heard {:.1} seconds",
            audio.len() as f32 / RATE as f32
        ))
    }
}

struct StandInVoice;

impl Voice for StandInVoice {
    fn speak(&mut self, text: &str, on_sound: &mut dyn FnMut(&[f32], u32) -> bool) -> Result<()> {
        let sound = (0..text.chars().count() * SAMPLES_PER_LETTER)
            .map(|sample| LOUDNESS * (TAU * PITCH * sample as f32 / VOICE_RATE as f32).sin())
            .collect::<Vec<_>>();
        for chunk in sound.chunks(VOICE_CHUNK) {
            if !on_sound(chunk, VOICE_RATE) {
                break;
            }
        }
        Ok(())
    }
}
