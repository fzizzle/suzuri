use std::{any::Any, sync::Arc, time::Duration};

use anyhow::{Context as _, Result};
use audio::AudioSettings;
use cpal::{
    BufferSize, Device, DeviceId, ErrorKind, FromSample, SampleFormat, SizedSample, Stream,
    StreamConfig, SupportedBufferSize, SupportedStreamConfig, SupportedStreamConfigRange,
    traits::{DeviceTrait as _, StreamTrait as _},
};
use gpui::App;
use parking_lot::Mutex;
use settings::Settings as _;

use super::SoundProblem;

/// What a device is asked for. Any rate works, but most devices run at this
/// one and then nothing has to be resampled.
const WISHED_RATE: u32 = 48_000;
/// About 20 ms.
const WISHED_BUFFER: u32 = 1_024;
const TIMEOUT: Duration = Duration::from_millis(100);

/// How a device takes or gives its samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
}

/// Is called with what the microphone heard, the channels side by side.
pub type Hear = Box<dyn FnMut(&[f32]) + Send>;
/// Fills what the loudspeaker plays next, of which the first sample is heard
/// after the given time.
pub type Speak = Box<dyn FnMut(&mut [f32], Duration) + Send>;
/// Is called when an open device can no longer be used.
pub type Lost = Box<dyn FnMut(SoundProblem) + Send>;

/// Opens the microphone and the loudspeaker. Both may take long. What comes
/// back is the open device, which closes when it is dropped.
pub trait Devices: Send + 'static {
    /// Whether the microphone may be opened at all. A system that has to ask the
    /// student first returns when they have answered.
    fn may_use_microphone(&mut self) -> bool {
        true
    }

    fn microphone(
        &mut self,
        make: Box<dyn FnOnce(Format) -> Hear>,
        lost: Lost,
    ) -> Result<Box<dyn Any>, SoundProblem>;

    fn speaker(
        &mut self,
        make: Box<dyn FnOnce(Format) -> Speak>,
        lost: Lost,
    ) -> Result<Box<dyn Any>, SoundProblem>;
}

/// The devices of this computer, as chosen in the settings for calls.
///
/// The audio crate opens streams too, but its input stream does not say when
/// the device is gone, and its output stream is tied to an echo canceller of
/// its own.
pub struct SystemDevices {
    microphone: Option<DeviceId>,
    speaker: Option<DeviceId>,
    last_failures: [Option<String>; 2],
}

impl SystemDevices {
    pub fn from_settings(cx: &App) -> Self {
        let settings = AudioSettings::get_global(cx);
        Self {
            microphone: settings.input_audio_device.clone(),
            speaker: settings.output_audio_device.clone(),
            last_failures: [None, None],
        }
    }

    /// Opening is tried again every few seconds, so the same failure is
    /// written down once.
    fn opened(&mut self, side: Side, stream: Result<Stream>) -> Result<Box<dyn Any>, SoundProblem> {
        let last_failure = &mut self.last_failures[side as usize];
        match stream {
            Ok(stream) => {
                *last_failure = None;
                Ok(Box::new(stream))
            }
            Err(error) => {
                let failure = format!("Could not open the {}: {error:#}", side.name());
                if last_failure.as_ref() != Some(&failure) {
                    log::error!("{failure}");
                    *last_failure = Some(failure);
                }
                let cause = error.downcast_ref::<cpal::Error>().map(cpal::Error::kind);
                Err(side.problem(cause))
            }
        }
    }
}

impl Devices for SystemDevices {
    #[cfg(target_os = "macos")]
    fn may_use_microphone(&mut self) -> bool {
        super::permission::may_use_microphone()
    }

    fn microphone(
        &mut self,
        make: Box<dyn FnOnce(Format) -> Hear>,
        lost: Lost,
    ) -> Result<Box<dyn Any>, SoundProblem> {
        let stream = open_microphone(self.microphone.as_ref(), make, lost);
        self.opened(Side::Microphone, stream)
    }

    fn speaker(
        &mut self,
        make: Box<dyn FnOnce(Format) -> Speak>,
        lost: Lost,
    ) -> Result<Box<dyn Any>, SoundProblem> {
        let stream = open_speaker(self.speaker.as_ref(), make, lost);
        self.opened(Side::Speaker, stream)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Microphone,
    Speaker,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Self::Microphone => "microphone",
            Self::Speaker => "loudspeaker",
        }
    }

    fn problem(self, cause: Option<ErrorKind>) -> SoundProblem {
        match (self, cause) {
            (Self::Microphone, Some(ErrorKind::PermissionDenied)) => {
                SoundProblem::MicrophoneRefused
            }
            (Self::Microphone, Some(ErrorKind::DeviceBusy)) => SoundProblem::MicrophoneBusy,
            (Self::Microphone, _) => SoundProblem::NoMicrophone,
            (Self::Speaker, _) => SoundProblem::NoSpeaker,
        }
    }

    /// What an error of an open device means. None if the device goes on.
    fn problem_after(self, error: ErrorKind) -> Option<SoundProblem> {
        match error {
            ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => None,
            error => Some(self.problem(Some(error))),
        }
    }
}

fn open_microphone(
    id: Option<&DeviceId>,
    make: Box<dyn FnOnce(Format) -> Hear>,
    lost: Lost,
) -> Result<Stream> {
    let device = audio::resolve_device(id, true)?;
    let supported = device
        .supported_input_configs()
        .ok()
        .and_then(|supported| choose(supported, Side::Microphone));
    let supported = match supported {
        Some(supported) => supported,
        None => device.default_input_config()?,
    };
    let hear = Arc::new(Mutex::new(make(format_of(&supported))));
    let lost = Arc::new(Mutex::new(lost));
    let stream = with_buffer(&supported, |config| {
        let open = match supported.sample_format() {
            SampleFormat::F32 => input_stream::<f32>,
            SampleFormat::I16 => input_stream::<i16>,
            SampleFormat::I24 => input_stream::<cpal::I24>,
            SampleFormat::I32 => input_stream::<i32>,
            SampleFormat::U8 => input_stream::<u8>,
            _ => return Err(ErrorKind::UnsupportedConfig.into()),
        };
        open(&device, config, hear.clone(), lost.clone())
    })?;
    stream.play()?;
    log::info!("Opened the microphone: {supported:?}");
    Ok(stream)
}

fn open_speaker(
    id: Option<&DeviceId>,
    make: Box<dyn FnOnce(Format) -> Speak>,
    lost: Lost,
) -> Result<Stream> {
    let device = audio::resolve_device(id, false)?;
    let supported = device
        .supported_output_configs()
        .ok()
        .and_then(|supported| choose(supported, Side::Speaker));
    let supported = match supported {
        Some(supported) => supported,
        None => device.default_output_config()?,
    };
    let speak = Arc::new(Mutex::new(make(format_of(&supported))));
    let lost = Arc::new(Mutex::new(lost));
    let stream = with_buffer(&supported, |config| {
        let open = match supported.sample_format() {
            SampleFormat::F32 => output_stream::<f32>,
            SampleFormat::I16 => output_stream::<i16>,
            SampleFormat::I24 => output_stream::<cpal::I24>,
            SampleFormat::I32 => output_stream::<i32>,
            SampleFormat::U8 => output_stream::<u8>,
            _ => return Err(ErrorKind::UnsupportedConfig.into()),
        };
        open(&device, config, speak.clone(), lost.clone())
    })?;
    stream.play()?;
    log::info!("Opened the loudspeaker: {supported:?}");
    Ok(stream)
}

fn input_stream<T>(
    device: &Device,
    config: StreamConfig,
    hear: Arc<Mutex<Hear>>,
    lost: Arc<Mutex<Lost>>,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut samples = Vec::new();
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            samples.clear();
            samples.extend(data.iter().map(|sample| f32::from_sample_(*sample)));
            (hear.lock())(&samples);
        },
        on_error(Side::Microphone, lost),
        Some(TIMEOUT),
    )
}

fn output_stream<T>(
    device: &Device,
    config: StreamConfig,
    speak: Arc<Mutex<Speak>>,
    lost: Arc<Mutex<Lost>>,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let mut samples = Vec::new();
    device.build_output_stream(
        config,
        move |data: &mut [T], info| {
            let timestamp = info.timestamp();
            let delay = timestamp.playback.duration_since(timestamp.callback);
            samples.clear();
            samples.resize(data.len(), 0.0);
            (speak.lock())(&mut samples, delay);
            for (sample, data) in samples.iter().zip(data) {
                *data = T::from_sample_(*sample);
            }
        },
        on_error(Side::Speaker, lost),
        Some(TIMEOUT),
    )
}

fn on_error(side: Side, lost: Arc<Mutex<Lost>>) -> impl FnMut(cpal::Error) + Send + 'static {
    let mut told = false;
    move |error| {
        if let Some(problem) = side.problem_after(error.kind())
            && !told
        {
            told = true;
            log::error!("The {} failed: {error}", side.name());
            (lost.lock())(problem);
        }
    }
}

/// Tries the wished buffer first and then what the device likes, because some
/// refuse a size that they named themselves.
fn with_buffer(
    supported: &SupportedStreamConfig,
    open: impl Fn(StreamConfig) -> Result<Stream, cpal::Error>,
) -> Result<Stream> {
    let mut config = supported.config();
    if let SupportedBufferSize::Range { min, max } = *supported.buffer_size() {
        config.buffer_size = BufferSize::Fixed(WISHED_BUFFER.max(min).min(max));
        match open(config) {
            Ok(stream) => return Ok(stream),
            Err(error) => log::debug!("No sound with {config:?}: {error}"),
        }
    }
    config.buffer_size = BufferSize::Default;
    open(config).with_context(|| format!("no sound with {config:?}"))
}

fn format_of(supported: &SupportedStreamConfig) -> Format {
    Format {
        rate: supported.sample_rate(),
        channels: supported.channels(),
    }
}

/// A microphone is wanted with one channel. A loudspeaker is wanted with two,
/// because one alone can come out on the left side only.
fn choose(
    supported: impl IntoIterator<Item = SupportedStreamConfigRange>,
    side: Side,
) -> Option<SupportedStreamConfig> {
    supported
        .into_iter()
        .filter(|range| (1..=2).contains(&range.channels()))
        .filter_map(|range| {
            let format = match range.sample_format() {
                SampleFormat::F32 => 0,
                SampleFormat::I16 => 1,
                SampleFormat::I32 => 2,
                _ => return None,
            };
            let channels = match side {
                Side::Microphone => range.channels(),
                Side::Speaker => 2 - range.channels(),
            };
            Some(((format, channels), range.try_with_sample_rate(WISHED_RATE)?))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, supported)| supported)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(channels: u16, rates: (u32, u32), format: SampleFormat) -> SupportedStreamConfigRange {
        SupportedStreamConfigRange::new(
            channels,
            rates.0,
            rates.1,
            SupportedBufferSize::Unknown,
            format,
        )
    }

    #[test]
    fn test_format_choice() {
        let chosen = |side, ranges: &[SupportedStreamConfigRange]| {
            choose(ranges.iter().copied(), side).map(|chosen| {
                (
                    chosen.sample_rate(),
                    chosen.channels(),
                    chosen.sample_format(),
                )
            })
        };
        let all = (8_000, 192_000);
        let ranges = [
            range(2, all, SampleFormat::I32),
            range(8, all, SampleFormat::F32),
            range(2, all, SampleFormat::I16),
            range(1, all, SampleFormat::I16),
            range(1, (44_100, 44_100), SampleFormat::F32),
            range(2, all, SampleFormat::U8),
        ];
        assert_eq!(
            chosen(Side::Microphone, &ranges),
            Some((48_000, 1, SampleFormat::I16))
        );
        assert_eq!(
            chosen(Side::Speaker, &ranges),
            Some((48_000, 2, SampleFormat::I16))
        );
        assert_eq!(
            chosen(
                Side::Speaker,
                &[
                    range(2, all, SampleFormat::I16),
                    range(1, all, SampleFormat::F32)
                ]
            ),
            Some((48_000, 1, SampleFormat::F32))
        );
        // The default of the device is taken instead.
        assert_eq!(
            chosen(
                Side::Speaker,
                &[
                    range(2, (44_100, 44_100), SampleFormat::F32),
                    range(6, all, SampleFormat::F32),
                    range(2, all, SampleFormat::U8),
                ]
            ),
            None
        );
    }

    #[test]
    fn test_only_real_losses_count() {
        for error in [
            ErrorKind::Xrun,
            ErrorKind::DeviceChanged,
            ErrorKind::RealtimeDenied,
        ] {
            assert_eq!(Side::Microphone.problem_after(error), None);
            assert_eq!(Side::Speaker.problem_after(error), None);
        }
        for error in [
            ErrorKind::DeviceNotAvailable,
            ErrorKind::StreamInvalidated,
            ErrorKind::HostUnavailable,
        ] {
            assert_eq!(
                Side::Microphone.problem_after(error),
                Some(SoundProblem::NoMicrophone)
            );
            assert_eq!(
                Side::Speaker.problem_after(error),
                Some(SoundProblem::NoSpeaker)
            );
        }
        assert_eq!(
            Side::Microphone.problem_after(ErrorKind::PermissionDenied),
            Some(SoundProblem::MicrophoneRefused)
        );
    }

    #[test]
    fn test_a_microphone_that_another_program_has_is_busy() {
        let mut devices = SystemDevices {
            microphone: None,
            speaker: None,
            last_failures: [None, None],
        };
        let mut opened = |side| {
            let error = anyhow::Error::from(cpal::Error::from(ErrorKind::DeviceBusy));
            devices.opened(side, Err(error.context("no sound"))).err()
        };
        assert_eq!(opened(Side::Microphone), Some(SoundProblem::MicrophoneBusy));
        assert_eq!(opened(Side::Speaker), Some(SoundProblem::NoSpeaker));
        assert_eq!(
            Side::Microphone.problem_after(ErrorKind::DeviceBusy),
            Some(SoundProblem::MicrophoneBusy)
        );
    }

    #[test]
    fn test_a_failing_device_is_reported_once() {
        let problems = Arc::new(Mutex::new(Vec::new()));
        let lost: Lost = {
            let problems = problems.clone();
            Box::new(move |problem| problems.lock().push(problem))
        };
        let mut on_error = on_error(Side::Speaker, Arc::new(Mutex::new(lost)));
        on_error(ErrorKind::Xrun.into());
        assert_eq!(*problems.lock(), []);
        on_error(ErrorKind::DeviceNotAvailable.into());
        on_error(ErrorKind::DeviceNotAvailable.into());
        assert_eq!(*problems.lock(), [SoundProblem::NoSpeaker]);
    }
}
