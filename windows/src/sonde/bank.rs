//! Cuts narrow channels out of a wide band, and finds out where in the band something is sent.
//!
//! ```text
//!  IQ ─▶ pieces that overlap by half ─▶ FFT ─┬▶ mean power of every bin ─▶ signals about 6 kHz wide or more
//!                                            └▶ a few hundred bins around a channel × filter ─▶ inverse FFT
//!                                               = that channel, at about 94 kHz
//! ```
//!
//! The band for weather balloons is 6 MHz wide and a signal in it only 6 to 20 kHz. Filtering the band
//! again for every signal would cost far too much. The FFT of the whole band is made once, and after it a
//! channel more costs next to nothing ("fast convolution", overlap-save).

use crate::dsp::C32;
use crate::dsp::filters::design_lowpass;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// About the rate of a channel: 5 samples for each of the fastest symbols.
const RATE: f64 = 93_750.0;
/// A new look at the spectrum this often.
const LOOK_S: f64 = 0.15;
/// The width over which the power is averaged when looking for signals.
const SIGNAL_HZ: f64 = 6_000.0;
/// So much stronger than the noise beside it must a signal be (as a factor).
const THRESHOLD: f32 = 1.8;

/// A place in the band where something is sent.
#[derive(Clone, Copy, Debug)]
pub struct Found {
    /// Hz from the middle of the band
    pub offset: f64,
    /// power above the noise, as a factor
    pub strength: f32,
}

/// The FFT of one piece of the band.
pub struct Piece {
    bins: Vec<C32>,
    /// pieces since the start
    number: u64,
}

pub struct Bank {
    rate: f64,
    n: usize,
    fft: Arc<dyn Fft<f32>>,
    back: Arc<dyn Fft<f32>>,
    /// bins for a channel
    m: usize,
    /// what came in and wasn't used up yet; starts with the half of the last piece
    input: Vec<C32>,
    number: u64,
    scratch: Vec<C32>,
    /// sum of the bins' power since the last look, and of how many pieces
    power: Vec<f32>,
    pieces: usize,
    /// noise power in a bin, for every stretch of [`Self::stretch`] bins
    floor: Vec<f32>,
}

impl Bank {
    pub fn new(rate: f64) -> Self {
        let n = ((rate / 300.0) as usize).next_power_of_two().max(256);
        let m = ((RATE / rate * n as f64 / 2.0).round() as usize * 2).min(n);
        let mut p = FftPlanner::new();
        Self {
            rate,
            n,
            fft: p.plan_fft_forward(n),
            back: p.plan_fft_inverse(m),
            m,
            input: vec![C32::default(); n / 2],
            number: 0,
            scratch: Vec::new(),
            power: vec![0.0; n],
            pieces: 0,
            floor: Vec::new(),
        }
    }

    /// Width of a bin, Hz.
    pub fn bin(&self) -> f64 {
        self.rate / self.n as f64
    }

    /// Sample rate of the channels.
    pub fn channel_rate(&self) -> f64 {
        self.bin() * self.m as f64
    }

    /// The filter for a channel that reaches `pass` Hz to either side, as its value for each of the `m` bins.
    pub fn filter(&self, pass: f64, edge: f64) -> Vec<f32> {
        // as long as the overlap allows
        let taps = design_lowpass(self.rate, pass, edge, self.n / 2 + 1);
        let mut h = vec![C32::default(); self.n];
        // its middle at 0, so that it delays nothing and is real
        let half = taps.len() / 2;
        for (i, t) in taps.iter().enumerate() {
            h[(i + self.n - half) % self.n].re = *t;
        }
        self.fft.process(&mut h);
        (0..self.m).map(|i| h[self.index(i, 0)].re).collect()
    }

    /// Place in the FFT of a channel's bin `i`, for the channel around bin `middle`.
    fn index(&self, i: usize, middle: i64) -> usize {
        // the inverse FFT, too, has the positive frequencies first
        let k = if i < self.m / 2 { i as i64 } else { i as i64 - self.m as i64 };
        (middle + k).rem_euclid(self.n as i64) as usize
    }

    /// The bin nearest to `offset` Hz from the middle of the band.
    pub fn nearest(&self, offset: f64) -> i64 {
        (offset / self.bin()).round() as i64
    }

    /// Takes a block in and gives the pieces that are complete now.
    pub fn push(&mut self, iq: &[C32]) -> Vec<Piece> {
        self.input.extend_from_slice(iq);
        let hop = self.n / 2;
        let mut out = Vec::new();
        let mut at = 0;
        self.scratch.resize(self.fft.get_inplace_scratch_len(), C32::default());
        while at + self.n <= self.input.len() {
            let mut bins = self.input[at..at + self.n].to_vec();
            self.fft.process_with_scratch(&mut bins, &mut self.scratch);
            let k = 1.0 / self.n as f32;
            bins.iter_mut().for_each(|b| *b *= k);
            self.add_power(&bins);
            out.push(Piece { bins, number: self.number });
            self.number += 1;
            at += hop;
        }
        self.input.drain(..at);
        out
    }

    fn add_power(&mut self, x: &[C32]) {
        // A Hann window over the piece is this sum of neighbours here. Without it a strong signal
        // would leak into all of the band.
        let n = self.n;
        for k in 0..n {
            let v = x[k] * 0.5 - (x[(k + n - 1) % n] + x[(k + 1) % n]) * 0.25;
            self.power[k] += v.norm_sqr();
        }
        self.pieces += 1;
    }

    /// The channel's samples of one piece, added to `out`. `middle`: from [`Self::nearest`].
    pub fn channel(&mut self, piece: &Piece, middle: i64, filter: &[f32], out: &mut Vec<C32>) {
        let m = self.m;
        let mut y: Vec<C32> = (0..m).map(|i| piece.bins[self.index(i, middle)] * filter[i]).collect();
        self.scratch.resize(self.scratch.len().max(self.back.get_inplace_scratch_len()), C32::default());
        self.back.process_with_scratch(&mut y, &mut self.scratch);
        // Each piece starts half a length later. An odd bin has then turned by a half turn more.
        let sign = if middle & 1 == 1 && piece.number & 1 == 1 { -1.0 } else { 1.0 };
        // The filter reaches a quarter of the length to either side, so the middle half is right.
        out.extend(y[m / 4..m / 4 + m / 2].iter().map(|v| v * sign));
    }

    /// Noise power within `width` Hz around `offset`.
    pub fn noise(&self, offset: f64, width: f64) -> f32 {
        let k = (self.nearest(offset) + self.n as i64 / 2).clamp(0, self.n as i64 - 1) as usize;
        let per_bin = self.floor.get(k / self.stretch()).copied().unwrap_or(0.0);
        // (the Hann window lets 0.375 of the noise through)
        per_bin / 0.375 * (width / self.bin()) as f32
    }

    /// Bins over which the noise is measured: 60 kHz.
    fn stretch(&self) -> usize {
        ((60_000.0 / self.bin()) as usize).max(1)
    }

    /// The signals in the band, strongest first, if it is time for a new look.
    pub fn look(&mut self) -> Option<Vec<Found>> {
        if (self.pieces * self.n / 2) as f64 / self.rate < LOOK_S {
            return None;
        }
        let n = self.n;
        // lowest frequency first
        let p: Vec<f32> = (0..n).map(|k| self.power[(k + n / 2) % n] / self.pieces as f32).collect();
        self.power.fill(0.0);
        self.pieces = 0;

        // The noise is what the middle one of the bins nearby has. A signal is narrower than half a stretch.
        let stretch = self.stretch();
        let medians: Vec<f32> = p.chunks(stretch).map(|c| median(c.to_vec())).collect();
        self.floor = (0..medians.len()).map(|i| median(medians[i.saturating_sub(1)..(i + 2).min(medians.len())].to_vec())).collect();
        let floor = |k: usize| self.floor[k / stretch].max(1e-20);

        // mean over the width of a signal
        let w = ((SIGNAL_HZ / self.bin()) as usize).max(1);
        let mut sum = vec![0.0f64; n + 1];
        for k in 0..n {
            sum[k + 1] = sum[k] + (p[k] / floor(k)) as f64;
        }
        let near = |k: usize| {
            let (a, b) = (k.saturating_sub(w / 2), (k + w / 2 + 1).min(n));
            ((sum[b] - sum[a]) / (b - a) as f64) as f32
        };
        let mean: Vec<f32> = (0..n).map(near).collect();
        // the receiver's filter cuts the outermost part of the band off
        let edge = n / 24;
        let apart = (10_000.0 / self.bin()) as usize;
        let mut found = Vec::new();
        for k in edge..n - edge {
            let around = k.saturating_sub(apart)..(k + apart + 1).min(n);
            if mean[k] < THRESHOLD || mean[around.clone()].iter().any(|v| *v > mean[k]) {
                continue;
            }
            // the signal's centre of gravity, and how much of it is in a single line
            let above = |i: usize| (p[i] / floor(i) - 1.0).max(0.0);
            let (mut all, mut weighted) = (0.0f32, 0.0f32);
            for i in around.clone() {
                // (only the signal's own bins: the noise further out would pull)
                if mean[i] > 1.0 + (mean[k] - 1.0) * 0.2 {
                    all += above(i);
                    weighted += above(i) * (i as f32 - k as f32);
                }
            }
            let line = around.clone().map(above).fold(0.0, f32::max) * 1.5;
            if all <= 0.0 || line > 0.7 * all {
                continue; // an unmodulated carrier
            }
            let middle = k as f64 + (weighted / all) as f64;
            found.push(Found { offset: (middle - n as f64 / 2.0) * self.bin(), strength: mean[k] });
        }
        found.sort_by(|a, b| b.strength.total_cmp(&a.strength));
        Some(found)
    }
}

fn median(mut v: Vec<f32>) -> f32 {
    let i = v.len() / 2;
    *v.select_nth_unstable_by(i, f32::total_cmp).1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adsb::demod::tests::{Rng, noise};

    /// A tone in a channel comes out with its frequency, size and without jumps between the pieces.
    #[test]
    fn tone_in_a_channel() {
        for rate in [2.4e6, 2.048e6, 8e6] {
            let mut bank = Bank::new(rate);
            assert!((bank.channel_rate() - RATE).abs() < 2_000.0);
            let tone = |hz: f64| (0..(rate * 0.05) as usize).map(move |i| C32::from_polar(0.3, ((hz * i as f64 / rate).fract() * std::f64::consts::TAU) as f32));
            let middle = bank.nearest(-700_123.0);
            let at = middle as f64 * bank.bin();
            let x: Vec<C32> = tone(at + 1_000.0).zip(tone(at + 25_000.0)).map(|(a, b)| a + b).collect();
            let filter = bank.filter(6_000.0, 3_000.0);
            let mut y = Vec::new();
            for block in x.chunks(50_001) {
                for p in bank.push(block) {
                    bank.channel(&p, middle, &filter, &mut y);
                }
            }
            let step = (std::f64::consts::TAU * 1_000.0 / bank.channel_rate()) as f32;
            assert!(y.len() as f64 > 0.045 * bank.channel_rate());
            for w in y[400..].windows(2) {
                assert!((w[1].norm() - 0.3).abs() < 0.004, "{} at {rate}", w[1].norm());
                assert!(((w[1] * w[0].conj()).arg() - step).abs() < 0.02);
            }
        }
    }

    /// Finds a weak signal that is 6 kHz wide, and neither a carrier nor the noise.
    #[test]
    fn finds_signals() {
        let rate = 2.4e6;
        let mut rng = Rng(3);
        let mut x = noise((rate * 0.4) as usize, 0.01, &mut rng);
        // jumps between two frequencies at random, 10 dB stronger than the noise in 6 kHz
        let amplitude = (power_of(&x) * 6_000.0 / rate as f32 * 10.0).sqrt();
        let (mut phase, mut f) = (0.0f64, 2_400.0);
        for (i, v) in x.iter_mut().enumerate() {
            if i % 500 == 0 {
                f = if rng.uniform() < 0.5 { 2_400.0 } else { -2_400.0 };
            }
            phase = (phase + (403_000.0 + f) / rate).fract();
            *v += C32::from_polar(amplitude, (phase * std::f64::consts::TAU) as f32);
            *v += C32::from_polar(0.02, ((-300_000.0 * i as f64 / rate).fract() * std::f64::consts::TAU) as f32);
        }
        let mut bank = Bank::new(rate);
        let mut looks = 0;
        for b in x.chunks(60_000) {
            bank.push(b);
            if let Some(f) = bank.look() {
                looks += 1;
                assert_eq!(f.len(), 1, "{f:?}");
                assert!((f[0].offset - 403_000.0).abs() < 500.0, "{f:?}");
                let n = bank.noise(0.0, rate) / power_of(&x[..1]).max(0.0001);
                assert!(n > 0.0);
            }
        }
        assert_eq!(looks, 2);
    }

    fn power_of(x: &[C32]) -> f32 {
        x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len() as f32
    }
}
