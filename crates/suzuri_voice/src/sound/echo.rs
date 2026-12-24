pub use implementation::Echo;

/// The canceller works on 10 ms at a time, at 16 kHz and with one channel.
pub const ECHO_FRAME: usize = 160;

#[cfg(not(any(all(target_os = "windows", target_env = "gnu"), target_os = "freebsd")))]
mod implementation {
    use std::sync::Arc;

    use libwebrtc::native::apm;
    use parking_lot::Mutex;
    use suzuri_voice_helper::protocol::RATE;

    use super::ECHO_FRAME;

    /// Takes our own voice out of what the microphone hears, and evens out
    /// what is left. The loudspeaker and the microphone each hold a clone.
    ///
    /// The canceller of the audio crate is private to it and does not clean
    /// up the microphone otherwise. This one is set up as for calls.
    #[derive(Clone)]
    pub struct Echo(Arc<Mutex<Canceller>>);

    struct Canceller {
        module: apm::AudioProcessingModule,
        failed: bool,
    }

    impl Default for Echo {
        fn default() -> Self {
            Self(Arc::new(Mutex::new(Canceller {
                module: apm::AudioProcessingModule::new(apm::AudioProcessingConfig {
                    echo_canceller_enabled: true,
                    gain_controller2: apm::GainController2Config {
                        enabled: true,
                        adaptive_digital: apm::AdaptiveDigitalConfig {
                            enabled: true,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    high_pass_filter_enabled: true,
                    noise_suppression_enabled: true,
                }),
                failed: false,
            })))
        }
    }

    impl Echo {
        /// The sound that goes to the loudspeaker.
        pub fn played(&self, frame: &mut [i16; ECHO_FRAME]) {
            let mut canceller = self.0.lock();
            let result = canceller
                .module
                .process_reverse_stream(frame, RATE as i32, 1);
            canceller.note(result);
        }

        /// The sound of the microphone, which is cleaned in place.
        pub fn heard(&self, frame: &mut [i16; ECHO_FRAME]) {
            let mut canceller = self.0.lock();
            let result = canceller.module.process_stream(frame, RATE as i32, 1);
            canceller.note(result);
        }
    }

    impl Canceller {
        /// A hundred frames come in a second, so only the first failure is
        /// written down.
        fn note(&mut self, result: Result<(), libwebrtc::RtcError>) {
            if let Err(error) = result
                && !self.failed
            {
                self.failed = true;
                log::error!("The echo canceller failed: {}", error.message);
            }
        }
    }
}

#[cfg(any(all(target_os = "windows", target_env = "gnu"), target_os = "freebsd"))]
mod implementation {
    use super::ECHO_FRAME;

    /// libwebrtc does not exist here, so our own voice stays in the sound.
    #[derive(Clone, Default)]
    pub struct Echo;

    impl Echo {
        pub fn played(&self, _frame: &mut [i16; ECHO_FRAME]) {}
        pub fn heard(&self, _frame: &mut [i16; ECHO_FRAME]) {}
    }
}

#[cfg(all(
    test,
    not(any(all(target_os = "windows", target_env = "gnu"), target_os = "freebsd"))
))]
pub(super) mod tests {
    use std::f32::consts::PI;

    use rand::{Rng as _, SeedableRng as _, rngs::StdRng};
    use suzuri_voice_helper::protocol::RATE;

    use super::*;

    /// Syllables of a buzzing voice with some breath, and pauses between words.
    pub fn speech(seconds: usize) -> Vec<f32> {
        let mut random = StdRng::seed_from_u64(7);
        let mut turn = 0.0;
        (0..seconds * RATE as usize)
            .map(|index| {
                let time = index as f32 / RATE as f32;
                let pitch = 130.0 + 25.0 * (2.0 * PI * 0.7 * time).sin();
                turn += 2.0 * PI * pitch / RATE as f32;
                let buzz = (1..=18)
                    .map(|harmonic| {
                        let color = 1.0 + (harmonic as f32 * 0.9 + 5.0 * time).sin();
                        color * (turn * harmonic as f32).sin() / harmonic as f32
                    })
                    .sum::<f32>();
                let syllable = (2.0 * PI * 3.7 * time).sin().max(0.0);
                let word = if time % 1.3 < 1.0 { 1.0 } else { 0.0 };
                0.15 * syllable * word * (buzz + 0.2 * random.random_range(-1.0..1.0))
            })
            .collect()
    }

    fn frame(samples: &[f32], start: usize, strength: f32) -> [i16; ECHO_FRAME] {
        std::array::from_fn(|index| {
            let sample = samples.get(start + index).copied().unwrap_or_default();
            (sample * strength * 32_767.0) as i16
        })
    }

    pub fn power(samples: &[i16]) -> f32 {
        samples
            .iter()
            .map(|sample| (*sample as f32).powi(2))
            .sum::<f32>()
    }

    /// What is left of our own voice from the third second on.
    fn left_of_the_echo(tell_the_canceller: bool) -> f32 {
        let delay = RATE as usize * 80 / 1000;
        let voice = speech(8);
        let mut at_the_microphone = vec![0.0; delay];
        at_the_microphone.extend_from_slice(&voice);
        let echo = Echo::default();
        let mut left = 0.0;
        for start in (0..voice.len()).step_by(ECHO_FRAME) {
            let mut played = if tell_the_canceller {
                frame(&voice, start, 1.0)
            } else {
                [0; ECHO_FRAME]
            };
            echo.played(&mut played);
            let mut heard = frame(&at_the_microphone, start, 1.0 / 3.0);
            echo.heard(&mut heard);
            if start >= 3 * RATE as usize {
                left += power(&heard);
            }
        }
        left
    }

    #[test]
    fn test_the_voice_is_taken_out_of_the_microphone() {
        let told = left_of_the_echo(true);
        let not_told = left_of_the_echo(false);
        let gain = 10.0 * (not_told / told.max(1.0)).log10();
        assert!(gain >= 15.0, "only {gain} dB");
    }

    #[test]
    fn test_the_student_is_still_heard() {
        let student = speech(8);
        let echo = Echo::default();
        let mut before = 0.0;
        let mut after = 0.0;
        for start in (0..student.len()).step_by(ECHO_FRAME) {
            echo.played(&mut [0; ECHO_FRAME]);
            let mut heard = frame(&student, start, 0.5);
            before += power(&heard);
            echo.heard(&mut heard);
            after += power(&heard);
        }
        let change = 10.0 * (after / before).log10();
        assert!(change > -6.0, "{change} dB");
    }
}
