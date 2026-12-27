//! Turning the device's sound into the 16 kHz the speech engines expect.
//!
//! 16 kHz sound can hold nothing above 8 kHz. Simply dropping samples folds
//! everything higher back into the speech: a 10 kHz cymbal or hiss is then
//! heard as a 6 kHz tone, as loud as before. The filter here takes the high
//! sounds out first, and carries over from one piece of sound to the next.

use std::f64::consts::PI;

/// How far folded sound is pushed down, in dB.
const REJECTION_DB: f64 = 70.0;
/// Width of the slope from "kept" to "removed", as a share of the lower rate:
/// 1.2 kHz for 16 kHz output, so speech is untouched up to 7.1 kHz.
const SLOPE: f64 = 0.075;
/// Middle of that slope: 7.7 kHz for 16 kHz output.
const CUTOFF: f64 = 0.481;

/// Changes the sample rate of one stream of mono sound.
#[derive(Debug)]
pub(crate) struct Resampler {
    /// Input samples to move on per output sample, as `down / up`.
    up: usize,
    down: usize,
    /// One filter of `taps` weights for each of the `up` positions between
    /// two input samples.
    filters: Vec<f32>,
    taps: usize,
    /// Input not used up yet, after `taps / 2 - 1` samples already used.
    waiting: Vec<f32>,
    /// Position of the next output sample in `waiting`: whole samples and
    /// `up`-ths of one.
    at: usize,
    between: usize,
}

impl Resampler {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss,
        reason = "filter lengths are a few hundred and weights fit in f32"
    )]
    pub(crate) fn new(from_rate: u32, to_rate: u32) -> Self {
        let divisor = gcd(from_rate, to_rate);
        let up = (to_rate / divisor) as usize;
        let down = (from_rate / divisor) as usize;

        let from = f64::from(from_rate);
        let lower = from.min(f64::from(to_rate));
        let cutoff = lower * CUTOFF / from;
        // Kaiser's formulas for a filter of this slope and rejection.
        let length = (REJECTION_DB - 7.95) / (14.36 * lower * SLOPE / from);
        let half = (length / 2.0).ceil() as usize;
        let taps = 2 * half;
        let beta = 0.1102 * (REJECTION_DB - 8.7);

        let mut filters = Vec::with_capacity(up * taps);
        for position in 0..up {
            let between = position as f64 / up as f64;
            let weights: Vec<f64> = (0..taps)
                .map(|k| {
                    let distance = k as f64 - (half as f64 - 1.0) - between;
                    let window = 1.0 - (distance / half as f64).powi(2);
                    if window < 0.0 {
                        return 0.0;
                    }
                    2.0 * cutoff * sinc(2.0 * cutoff * distance) * bessel_i0(beta * window.sqrt()) / bessel_i0(beta)
                })
                .collect();
            // Every position keeps the loudness exactly.
            let sum: f64 = weights.iter().sum();
            filters.extend(weights.iter().map(|w| (w / sum) as f32));
        }

        Self {
            up,
            down,
            filters,
            taps,
            waiting: vec![0.0; half - 1],
            at: 0,
            between: 0,
        }
    }

    /// The new samples that `input` completes.
    pub(crate) fn process(&mut self, input: &[f32]) -> Vec<f32> {
        self.waiting.extend_from_slice(input);
        let mut output = Vec::with_capacity(input.len() * self.up / self.down + 1);
        while self.at + self.taps <= self.waiting.len() {
            let filter = &self.filters[self.between * self.taps..][..self.taps];
            let sound = &self.waiting[self.at..][..self.taps];
            output.push(filter.iter().zip(sound).map(|(w, s)| w * s).sum());
            self.between += self.down;
            self.at += self.between / self.up;
            self.between %= self.up;
        }
        let used = self.at.min(self.waiting.len());
        self.waiting.drain(..used);
        self.at -= used;
        output
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 { 1.0 } else { (PI * x).sin() / (PI * x) }
}

/// Modified Bessel function of the first kind, order 0 (Kaiser window).
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

#[cfg(test)]
#[expect(clippy::cast_precision_loss, reason = "test tones are short")]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: u32, seconds: f64) -> Vec<f32> {
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a short tone")]
        let n = (f64::from(rate) * seconds) as usize;
        (0..n)
            .map(|i| {
                #[expect(clippy::cast_possible_truncation, reason = "a sample")]
                let s = (2.0 * PI * hz * i as f64 / f64::from(rate)).sin() as f32;
                s
            })
            .collect()
    }

    /// Loudness of a tone after conversion, 1.0 = unchanged.
    fn level_after(hz: f64, rate: u32) -> f32 {
        let mut r = Resampler::new(rate, 16_000);
        let sound = tone(hz, rate, 0.5);
        // In pieces of 10 ms, as devices send it.
        let out: Vec<f32> = sound.chunks(rate as usize / 100).flat_map(|c| r.process(c)).collect();
        let middle = &out[1_000..out.len() - 100];
        (2.0 * middle.iter().map(|s| s * s).sum::<f32>() / middle.len() as f32).sqrt()
    }

    #[test]
    fn speech_is_kept_and_high_sounds_do_not_fold_into_it() {
        for rate in [44_100, 48_000, 96_000, 192_000] {
            for hz in [200.0, 1_000.0, 4_000.0, 7_000.0] {
                let level = level_after(hz, rate);
                assert!((level - 1.0).abs() < 0.01, "{hz} Hz at {rate}: {level}");
            }
            for hz in [8_500.0, 10_000.0, 12_000.0, 15_000.0, 20_000.0] {
                let level = level_after(hz, rate);
                assert!(level < 0.001, "{hz} Hz at {rate}: {level}");
            }
        }
    }

    #[test]
    fn a_headset_with_a_lower_rate_works_too() {
        for rate in [8_000, 11_025] {
            let level = level_after(1_000.0, rate);
            assert!((level - 1.0).abs() < 0.01, "{rate}: {level}");
        }
    }

    #[test]
    fn pieces_of_any_size_give_the_same_sound() {
        let sound = tone(440.0, 44_100, 1.0);
        let whole = Resampler::new(44_100, 16_000).process(&sound);
        let mut r = Resampler::new(44_100, 16_000);
        let mut pieces = Vec::new();
        let (mut from, mut size) = (0, 1);
        while from < sound.len() {
            let to = (from + size).min(sound.len());
            pieces.extend(r.process(&sound[from..to]));
            from = to;
            size = size * 7 % 1_009;
        }
        assert_eq!(whole, pieces);
        // One second in, one second out, less the few milliseconds still held.
        assert!((15_950..=16_000).contains(&whole.len()), "{}", whole.len());
    }
}
