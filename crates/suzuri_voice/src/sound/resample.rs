use std::f32::consts::PI;

/// How far the filter reaches to each side, in zero crossings.
const ZERO_CROSSINGS: f32 = 16.0;
/// Where the filter cuts, as a share of the lower of the two half rates.
const CUT_OFF: f32 = 0.9;

/// Changes the sample rate of a stream that comes in pieces of any size.
///
/// The resampler of libwebrtc works on whole blocks of 10 ms, and at the
/// 22,050 Hz of the voices such a block has 220.5 samples.
pub struct Resampler {
    up: usize,
    down: usize,
    taps: usize,
    /// `up` filters of `taps` values each, one for every place an outgoing
    /// sample can have between two incoming ones.
    filters: Vec<f32>,
    phase: usize,
    waiting: Vec<f32>,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        let from = from.max(1) as usize;
        let to = to.max(1) as usize;
        let divisor = greatest_common_divisor(from, to);
        let up = to / divisor;
        let down = from / divisor;
        if up == down {
            return Self {
                up,
                down,
                taps: 0,
                filters: Vec::new(),
                phase: 0,
                waiting: Vec::new(),
            };
        }

        let cut_off = CUT_OFF * (up as f32 / down as f32).min(1.0);
        let reach = ZERO_CROSSINGS / cut_off;
        let half = reach.ceil() as usize;
        let taps = 2 * half;
        let mut filters = Vec::with_capacity(up * taps);
        for phase in 0..up {
            let center = (half - 1) as f32 + phase as f32 / up as f32;
            let filter = (0..taps)
                .map(|tap| {
                    let distance = tap as f32 - center;
                    sinc(cut_off * distance) * blackman(distance / reach)
                })
                .collect::<Vec<_>>();
            let sum = filter.iter().sum::<f32>();
            filters.extend(filter.iter().map(|value| value / sum));
        }
        Self {
            up,
            down,
            taps,
            filters,
            phase: 0,
            // The first sample out stands exactly on the first sample in.
            waiting: vec![0.0; half - 1],
        }
    }

    pub fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        if self.taps == 0 {
            out.extend_from_slice(samples);
            return;
        }
        self.waiting.extend_from_slice(samples);
        let mut start = 0;
        while let Some(window) = self.waiting.get(start..start + self.taps) {
            let filter = self
                .filters
                .iter()
                .skip(self.phase * self.taps)
                .take(self.taps);
            out.push(window.iter().zip(filter).map(|(a, b)| a * b).sum());
            self.phase += self.down;
            start += self.phase / self.up;
            self.phase %= self.up;
        }
        self.waiting.drain(..start.min(self.waiting.len()));
    }

    /// Gives what the filter still holds back. Call it once, when no more
    /// sound follows.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        self.push(&vec![0.0; self.taps / 2], out);
    }
}

fn greatest_common_divisor(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn sinc(x: f32) -> f32 {
    if x.abs() < 1e-6 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// `x` runs from -1 to 1 over the length of the filter.
fn blackman(x: f32) -> f32 {
    if x.abs() >= 1.0 {
        0.0
    } else {
        0.42 + 0.5 * (PI * x).cos() + 0.08 * (2.0 * PI * x).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frequency: f32, rate: u32, seconds: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as usize)
            .map(|index| 0.5 * (2.0 * PI * frequency * index as f32 / rate as f32).sin())
            .collect()
    }

    fn resample(from: u32, to: u32, samples: &[f32], piece: usize) -> Vec<f32> {
        let mut resampler = Resampler::new(from, to);
        let mut out = Vec::new();
        for samples in samples.chunks(piece) {
            resampler.push(samples, &mut out);
        }
        out
    }

    /// Without the ends, where the filter runs in and out.
    fn decibels(samples: &[f32]) -> f32 {
        let middle = &samples[samples.len() / 10..samples.len() * 9 / 10];
        let power = middle.iter().map(|sample| sample * sample).sum::<f32>() / middle.len() as f32;
        10.0 * power.max(1e-20).log10()
    }

    #[test]
    fn test_a_tone_keeps_its_loudness() {
        for (from, to) in [(48_000, 16_000), (22_050, 48_000)] {
            let tone = tone(1_000.0, from, 1.0);
            let resampled = resample(from, to, &tone, 480);
            let change = decibels(&resampled) - decibels(&tone);
            assert!(change.abs() < 0.2, "{from} to {to}: {change} dB");
        }
    }

    #[test]
    fn test_high_tones_do_not_fold_back() {
        let tone = tone(10_000.0, 48_000, 1.0);
        let resampled = resample(48_000, 16_000, &tone, 480);
        let change = decibels(&resampled) - decibels(&tone);
        assert!(change < -40.0, "{change} dB");
    }

    #[test]
    fn test_pieces_of_any_size_give_the_same() {
        for (from, to) in [(48_000, 16_000), (22_050, 48_000), (44_100, 16_000)] {
            let tone = tone(440.0, from, 0.2);
            let at_once = resample(from, to, &tone, tone.len());
            for piece in [1, 7, 441] {
                assert_eq!(resample(from, to, &tone, piece), at_once);
            }
        }
    }

    #[test]
    fn test_length_is_right() {
        for (from, to) in [
            (44_100, 16_000),
            (48_000, 16_000),
            (96_000, 16_000),
            (22_050, 48_000),
        ] {
            let mut resampler = Resampler::new(from, to);
            let mut out = Vec::new();
            resampler.push(&vec![0.1; from as usize], &mut out);
            let delay = (resampler.taps / 2 * to as usize).div_ceil(from as usize);
            assert!(
                out.len() <= to as usize && out.len() + delay + 1 >= to as usize,
                "{from}: {}",
                out.len()
            );
            resampler.finish(&mut out);
            assert!(
                out.len().abs_diff(to as usize) <= 1,
                "{from}: {}",
                out.len()
            );
        }
    }
}
