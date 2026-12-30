//! What both pager systems need from the signal: FM demodulation, finding a sync pattern, and
//! reading symbols.
//!
//! Pagers use FSK: the carrier jumps between two (or four) frequencies, 4800 or 4500 Hz to either
//! side. After the FM discriminator that is a voltage with two (four) levels. [`Signal`] holds the
//! last seconds of it, with a running sum, so the mean over any symbol costs two look-ups.

use crate::dsp::C32;
use crate::dsp::filters::{DecimFirC, design_lowpass};

/// Rate of the baseband, samples per second.
pub const RATE: f64 = 48_000.0;

/// The demodulated signal. Positions are samples since the start, as `f64`: symbols rarely
/// begin exactly on a sample.
///
/// The home radio mode uses it too, with another rate.
pub struct Signal {
    rate: f64,
    filter: DecimFirC,
    last: C32,
    filtered: Vec<C32>,
    /// `sum[i]` = sum of the frequency (Hz) of all samples before `first + i`
    sum: Vec<f64>,
    /// the same for the power, to tell how strong a stretch of signal is
    power: Vec<f64>,
    first: u64,
    /// mean power of the newest block, dBFS
    pub level_db: f32,
}

impl Signal {
    pub fn new() -> Self {
        // 4.8 kHz deviation plus the modulation: ±7 kHz lets everything through that matters
        Self::with(RATE, 7_000.0, 4_000.0)
    }

    /// `rate` of the baseband, half the bandwidth to let through, and how wide the filter's edge is.
    pub fn with(rate: f64, pass: f64, edge: f64) -> Self {
        Self {
            rate,
            filter: DecimFirC::new(design_lowpass(rate, pass, edge, 255), 1),
            last: C32::new(1.0, 0.0),
            filtered: Vec::new(),
            sum: vec![0.0],
            power: vec![0.0],
            first: 0,
            level_db: -150.0,
        }
    }

    /// Demodulates a block and keeps `history` samples from before it.
    pub fn push(&mut self, iq: &[C32], history: usize) {
        let drop = (self.sum.len() - 1).saturating_sub(history);
        self.sum.drain(..drop);
        self.first += drop as u64;
        // keep the numbers small: only differences count
        let base = self.sum[0];
        self.sum.iter_mut().for_each(|s| *s -= base);
        self.power.drain(..drop);
        let base = self.power[0];
        self.power.iter_mut().for_each(|s| *s -= base);

        self.filtered.clear();
        self.filter.process(iq, &mut self.filtered);
        let mut acc = *self.sum.last().unwrap();
        let before = *self.power.last().unwrap();
        let mut power = before;
        for &x in &self.filtered {
            // the phase step from one sample to the next is the frequency
            let step = x * self.last.conj();
            self.last = x;
            acc += step.im.atan2(step.re) as f64 * self.rate / std::f64::consts::TAU;
            power += x.norm_sqr() as f64;
            self.sum.push(acc);
            self.power.push(power);
        }
        if !self.filtered.is_empty() {
            self.level_db = 10.0 * (((power - before) / self.filtered.len() as f64) as f32).max(1e-15).log10();
        }
    }

    /// Position just after the newest sample.
    pub fn end(&self) -> f64 {
        (self.first + self.sum.len() as u64 - 1) as f64
    }
    pub fn start(&self) -> f64 {
        self.first as f64
    }

    fn until(&self, t: f64) -> f64 {
        let x = (t - self.first as f64).clamp(0.0, (self.sum.len() - 1) as f64);
        let i = x as usize;
        let next = self.sum[(i + 1).min(self.sum.len() - 1)];
        self.sum[i] + (x - i as f64) * (next - self.sum[i])
    }

    /// Mean power from `t` for `len` samples, whole samples only.
    pub fn power(&self, t: f64, len: f64) -> f64 {
        let i = |t: f64| ((t - self.first as f64).max(0.0) as usize).min(self.power.len() - 1);
        let (a, b) = (i(t), i(t + len));
        (self.power[b] - self.power[a]) / (b - a).max(1) as f64
    }

    /// Mean frequency (Hz) of the symbol that starts at `t` and lasts `len` samples.
    #[inline]
    pub fn symbol(&self, t: f64, len: f64) -> f32 {
        ((self.until(t + len) - self.until(t)) / len) as f32
    }

    /// How well the symbols from `t` follow `pattern` (+1 / -1, 0 = any).
    pub fn compare(&self, t: f64, len: f64, pattern: &[i8]) -> Match {
        // Least squares fit of  symbol = offset + deviation * pattern.  The patterns have as many
        // +1 as -1, so offset and deviation don't influence each other.
        let (mut n, mut s, mut sp, mut ss) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (k, &p) in pattern.iter().enumerate() {
            if p != 0 {
                let y = self.symbol(t + k as f64 * len, len);
                n += 1.0;
                s += y;
                sp += y * p as f32;
                ss += y * y;
            }
        }
        let offset = s / n;
        let spread = (ss / n - offset * offset).max(1e-9);
        let deviation = sp / n;
        Match { offset, deviation, quality: deviation.abs() / spread.sqrt() }
    }

    /// Moves `t` by up to half a symbol to where the pattern fits best.
    pub fn align(&self, t: f64, len: f64, pattern: &[i8]) -> (f64, Match) {
        let steps = 12;
        (-steps..=steps)
            .map(|k| t + k as f64 * len * 0.5 / steps as f64)
            .map(|t| (t, self.compare(t, len, pattern)))
            // the fit is nearly as good a bit off the middle, the deviation is not
            .max_by(|a, b| (a.1.quality * a.1.deviation.abs()).total_cmp(&(b.1.quality * b.1.deviation.abs())))
            .unwrap()
    }
}

/// Result of [`Signal::compare`].
#[derive(Clone, Copy, Debug)]
pub struct Match {
    /// where the middle between the two frequencies is, Hz (tuning error)
    pub offset: f32,
    /// distance from the middle to the outer frequencies, Hz; negative = upside down
    pub deviation: f32,
    /// 1 = exactly the pattern, 0 = nothing like it
    pub quality: f32,
}

/// The bits of a number as a pattern, highest first.
pub fn pattern(bits: u64, n: usize) -> Vec<i8> {
    (0..n).rev().map(|i| if bits >> i & 1 == 1 { 1 } else { -1 }).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::adsb::demod::tests::Rng;

    /// FM signal at `rate` from frequencies per symbol, with noise at an SNR measured in the
    /// ±7 kHz channel. `ppm`: error of the sender's clock.
    pub fn modulate(symbols: &[(f64, f64)], rate: f64, offset: f64, snr_db: f64, seed: u64) -> Vec<C32> {
        let mut rng = Rng(seed);
        let sigma = (10f64.powf(-snr_db / 10.0) * rate / 14_000.0 / 2.0).sqrt();
        let (mut out, mut phase, mut time, mut f) = (Vec::new(), 0.0f64, 0.0, 0.0);
        // real transmitters round the edges a little: a one-pole filter of 4 kHz
        let k = 1.0 - (-std::f64::consts::TAU * 4000.0 / rate).exp();
        for &(freq, seconds) in symbols {
            time += seconds;
            while (out.len() as f64) < time * rate {
                f += k * (freq - f);
                phase += std::f64::consts::TAU * (f + offset) / rate;
                out.push(C32::new(
                    (phase.cos() + sigma * rng.gauss()) as f32,
                    (phase.sin() + sigma * rng.gauss()) as f32,
                ));
            }
        }
        out
    }
}
