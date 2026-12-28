//! Finds Mode S messages in the signal on 1090 MHz.
//!
//! The transmitter is simply on or off, so only the power |IQ|² matters. A message starts with four
//! pulses at fixed places, then every bit is 1 µs with the pulse in its first half (1) or its
//! second half (0):
//!
//! ```text
//!         ┌┐ ┌┐      ┌┐ ┌┐              ┌┐  │  ┌┐│┌┐  │
//!         ││ ││      ││ ││              ││  │  │││││  │
//! power ──┘└─┘└──────┘└─┘└──────────────┘└──┴──┘└┴┘└──┴─ …
//!    µs   0  1      3.5 4.5             8 "1" 9 "0" 10 "1"
//! ```
//!
//! A pulse is 0.5 µs: 1.2 samples at the RTL-SDR's 2.4 MS/s. So pulses do not line up with samples,
//! and the decoder must place them *between* samples. It keeps a running sum of the power; the
//! energy in any stretch of time, also one that starts halfway a sample, is then the difference of
//! two (interpolated) values of that sum. The same code works for every sample rate from 2 MS/s.

use crate::dsp::C32;

/// Length of a half bit ("chip"), seconds.
const CHIP: f64 = 0.5e-6;
/// Chips before the first bit.
const PREAMBLE: usize = 16;
/// Messages less clear than this are not worth checking (see [`Candidate::clarity`]).
const LEAST_CLARITY: f32 = 0.25;
/// Lowest sample rate that can work.
pub const MIN_RATE: u32 = 2_000_000;

/// A message as received, not checked yet.
pub struct Candidate {
    pub bytes: [u8; 14],
    /// 7 or 14 bytes, by its downlink format
    pub len: usize,
    /// seconds since the start of the signal
    pub time: f64,
    /// power of the pulses, dBFS
    pub level_db: f32,
    /// how clearly the bits were 0 or 1: 0 = noise, 1 = perfect
    pub clarity: f32,
}

pub struct Demod {
    rate: f64,
    /// samples per chip
    chip: f64,
    /// power of the samples not finished yet: the end of the previous block, then the new one
    power: Vec<f32>,
    /// `sum[i]` = power of all samples before `i`
    sum: Vec<f64>,
    /// number of samples before `power[0]`
    before: u64,
    /// mean noise power per sample
    pub noise: f32,
    /// moving average over this many samples first (high sample rates: less noise)
    smooth: usize,
    smooth_tail: Vec<C32>,
    /// begin and end of the four pulses after a start on a whole sample: samples and fraction
    edges: [(usize, f64, f64); 8],
}

impl Demod {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            chip: rate * CHIP,
            power: Vec::new(),
            sum: Vec::new(),
            before: 0,
            noise: 0.0,
            smooth: ((rate * 0.35e-6).round() as usize).max(1),
            smooth_tail: Vec::new(),
            edges: std::array::from_fn(|k| {
                let t = ([0.0, 2.0, 7.0, 9.0][k / 2] + (k % 2) as f64) * rate * CHIP;
                (t as usize, t.fract(), if k % 2 == 0 { -1.0 } else { 1.0 })
            }),
        }
    }

    /// Searches one block. `accept` checks a candidate and says whether it was a real message; if
    /// not, it is offered again with the pulses placed slightly earlier or later.
    pub fn process(&mut self, iq: &[C32], accept: &mut impl FnMut(&Candidate) -> bool) {
        if iq.is_empty() {
            return;
        }
        self.push(iq);
        self.measure_noise(iq.len());
        self.sum.clear();
        self.sum.push(0.0);
        let mut acc = 0.0f64;
        self.sum.extend(self.power.iter().map(|&p| {
            acc += p as f64;
            acc
        }));

        // a whole long message must fit after the start, with room to shift it a sample
        let need = ((PREAMBLE + 224) as f64 * self.chip).ceil() as usize + 4;
        let end = self.power.len().saturating_sub(need);
        let mut i = 1;
        let mut tried = -1.0;
        let least = 4.0 * self.chip * self.noise as f64 * 1.8;
        while i < end {
            // Quick look first, because this runs for every sample: is there power in the pulses?
            let pulses: f64 = self.edges.iter().map(|&(n, f, sign)| sign * (self.sum[i + n] + f * self.power[i + n] as f64)).sum();
            if pulses < least {
                i += 1;
                continue;
            }
            let Some(t) = self.preamble(i as f64) else {
                i += 1;
                continue;
            };
            if t == tried {
                i += 1;
                continue;
            }
            tried = t;
            let mut found = None;
            for shift in [0.0, 0.25, -0.25, 0.5, -0.5] {
                // nearly every preamble found is noise, which soon shows in unclear bits: give up
                let Some(c) = self.read(t + shift) else { continue };
                if accept(&c) {
                    found = Some(c.len);
                    break;
                }
            }
            i = match found {
                Some(len) => (t + (PREAMBLE + len * 16) as f64 * self.chip) as usize,
                None => i + 1,
            };
        }
        // keep what wasn't searched
        let done = i.min(self.power.len()).max(1) - 1;
        self.power.drain(..done);
        self.before += done as u64;
    }

    /// Power of the new samples, without the receiver's DC offset.
    fn push(&mut self, iq: &[C32]) {
        let dc = iq.iter().sum::<C32>() / iq.len() as f32;
        if self.smooth == 1 {
            self.power.extend(iq.iter().map(|x| (x - dc).norm_sqr()));
            return;
        }
        let n = self.smooth;
        let mut x = std::mem::take(&mut self.smooth_tail);
        x.extend_from_slice(iq);
        self.power.extend(x.windows(n).map(|w| (w.iter().sum::<C32>() / n as f32 - dc).norm_sqr()));
        self.smooth_tail = x[x.len().saturating_sub(n - 1)..].to_vec();
    }

    /// Noise from the median, which the short pulses hardly move. (For noise the power has an
    /// exponential distribution: median = ln 2 × mean.)
    fn measure_noise(&mut self, new: usize) {
        let mut p: Vec<f32> = self.power[self.power.len().saturating_sub(new)..].iter().step_by(37).copied().collect();
        if p.len() < 20 {
            return;
        }
        let mid = p.len() / 2;
        let m = *p.select_nth_unstable_by(mid, f32::total_cmp).1 / std::f32::consts::LN_2;
        self.noise = if self.noise == 0.0 { m } else { self.noise + 0.3 * (m - self.noise) };
    }

    /// Energy received before time `t` (in samples).
    #[inline]
    fn until(&self, t: f64) -> f64 {
        let i = t as usize;
        self.sum[i] + (t - i as f64) * self.power[i] as f64
    }

    #[inline]
    fn energy(&self, t: f64) -> f64 {
        self.until(t + self.chip) - self.until(t)
    }

    /// Is there a preamble around sample `i`? Returns its exact start.
    #[inline]
    fn preamble(&self, i: f64) -> Option<f64> {
        let h = self.chip;
        let pulses = |t: f64| self.energy(t) + self.energy(t + 2.0 * h) + self.energy(t + 7.0 * h) + self.energy(t + 9.0 * h);
        // everything in the preamble that isn't a pulse: chips 1, 3-6, 8, 10-15
        let quiet = |t: f64, p: f64| self.until(t + PREAMBLE as f64 * h) - self.until(t) - p;
        // place it: the most power in the pulses, the least between them
        let mut best = (f64::MIN, i, 0.0);
        for k in -2..=4 {
            let t = i + k as f64 * 0.25;
            let p = pulses(t);
            let score = p - quiet(t, p) / 3.0;
            if score > best.0 {
                best = (score, t, p);
            }
        }
        let (_, t, p) = best;
        let mean_pulse = p / 4.0;
        let mean_quiet = quiet(t, p) / 12.0;
        // each pulse must be there; two strong ones alone are something else
        let weakest = [0.0, 2.0, 7.0, 9.0].iter().map(|c| self.energy(t + c * h)).fold(f64::MAX, f64::min);
        (mean_pulse > 1.8 * mean_quiet && weakest > 0.3 * mean_pulse && weakest > mean_quiet).then_some(t)
    }

    /// Reads the bits of a message whose preamble starts at `t`.
    ///
    /// Comparing the two halves of each bit fails when a sample covers the end of one chip and the
    /// start of the next. So this looks for the bits whose *expected* samples are nearest to the
    /// received ones. A sample can straddle two bits, so what is best for a bit depends on the one
    /// before it: a path search (Viterbi) with that previous bit as its state.
    ///
    /// None when the bits are too unclear or the message is of a kind that doesn't exist.
    fn read(&self, t: f64) -> Option<Candidate> {
        let h = self.chip;
        // on-time of sample `i` for a pulse in chip `c`, 0..1
        let share = |i: usize, c: usize| {
            let (a, b) = (t + c as f64 * h, t + (c + 1) as f64 * h);
            ((i as f64 + 1.0).min(b) - (i as f64).max(a)).max(0.0) as f32
        };
        let amp = |i: usize| self.power[i].sqrt();

        // height of the pulses, from the preamble: least squares fit of the four pulses
        let (mut xy, mut yy) = (0.0f32, 0.0f32);
        for c in [0, 2, 7, 9] {
            let i0 = (t + c as f64 * h) as usize;
            for i in i0..=(i0 + h as usize + 1) {
                let w = share(i, c);
                xy += w * amp(i);
                yy += w * w;
            }
        }
        let a = xy / yy.max(1e-9);

        // cost[p]: how badly the best path fits whose last bit was p; paths as 112-bit numbers
        let mut cost = [0.0f32, 0.0];
        let mut path = [0u128; 2];
        let (mut len, mut k) = (14, 0);
        // the preamble ends with empty chips, just as a 1 does
        cost[0] = f32::MAX / 4.0;
        while k < len * 8 {
            let c = PREAMBLE + 2 * k; // the bit's first chip
            // the samples that begin before the end of this bit and after that of the last one
            let from = (t + c as f64 * h).floor() as usize;
            let to = (t + (c + 2) as f64 * h).floor() as usize;
            // misfit for every pair of previous and present bit
            let mut e = [[0.0f32; 2]; 2];
            for i in from..to {
                let x = amp(i);
                // a pulse is in the first chip for a 1, in the second for a 0
                let w = [share(i, c + 1), share(i, c)];
                // and a 0 before this bit ends with a pulse next to it
                let before = [share(i, c - 1), 0.0];
                for prev in 0..2 {
                    for bit in 0..2 {
                        e[prev][bit] += (x - a * (w[bit] + before[prev])).powi(2);
                    }
                }
            }
            let mut next = [(f32::MAX, 0u128); 2];
            for bit in 0..2 {
                for prev in 0..2 {
                    let total = cost[prev] + e[prev][bit];
                    if total < next[bit].0 {
                        next[bit] = (total, (path[prev] << 1) | bit as u128);
                    }
                }
            }
            cost = [next[0].0, next[1].0];
            path = [next[0].1, next[1].1];
            k += 1;
            if k % 8 == 0 {
                let best = (cost[1] < cost[0]) as usize;
                if cost[best] > (k * 2) as f32 * h as f32 * a * a * 0.25 * (1.0 - LEAST_CLARITY) {
                    return None;
                }
                if k == 8 {
                    match path[best] >> 3 {
                        0 | 4 | 5 | 11 => len = 7,
                        16 | 17 | 18 | 20 | 21 => {}
                        _ => return None,
                    }
                }
            }
        }
        let best = (cost[1] < cost[0]) as usize;
        let bits = path[best] << (128 - 8 * len);
        let mut bytes = [0u8; 14];
        bytes.copy_from_slice(&bits.to_be_bytes()[..14]);
        // what doesn't fit, compared to what all samples together would hold at half their height
        let samples = (len * 16) as f32 * h as f32;
        let misfit = cost[best] / (samples * a * a * 0.25).max(1e-20);
        Some(Candidate {
            bytes,
            len,
            time: (self.before as f64 + t) / self.rate,
            level_db: 20.0 * a.max(1e-6).log10(),
            clarity: (1.0 - misfit).max(0.0),
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::adsb::modes;
    use crate::adsb::modes::tests::hex;

    /// Small deterministic random generator, so that tests repeat exactly.
    pub struct Rng(pub u64);
    impl Rng {
        pub fn uniform(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        pub fn gauss(&mut self) -> f64 {
            (-2.0 * (1.0 - self.uniform()).ln()).sqrt() * (std::f64::consts::TAU * self.uniform()).cos()
        }
    }

    /// Adds a transmission at `at` seconds. The pulses are made at 16 times the sample rate and
    /// averaged, which gives them the soft edges a receiver sees.
    pub fn transmit(iq: &mut [C32], rate: f64, at: f64, msg: &[u8], amp: f64, offset_hz: f64) {
        let mut chips = vec![false; PREAMBLE + msg.len() * 16];
        for c in [0, 2, 7, 9] {
            chips[c] = true;
        }
        for k in 0..msg.len() * 8 {
            let one = msg[k / 8] & (0x80 >> (k % 8)) != 0;
            chips[PREAMBLE + 2 * k + !one as usize] = true;
        }
        let (i0, i1) = ((at * rate) as usize, ((at + chips.len() as f64 * CHIP) * rate) as usize + 2);
        for i in i0..i1.min(iq.len()) {
            let on = (0..16)
                .filter(|s| {
                    let c = ((i as f64 + *s as f64 / 16.0) / rate - at) / CHIP;
                    c >= 0.0 && chips.get(c as usize).copied().unwrap_or(false)
                })
                .count();
            let a = std::f64::consts::TAU * offset_hz * i as f64 / rate;
            iq[i] += C32::new(a.cos() as f32, a.sin() as f32) * (amp * on as f64 / 16.0) as f32;
        }
    }

    pub fn noise(n: usize, sigma: f64, rng: &mut Rng) -> Vec<C32> {
        (0..n).map(|_| C32::new((rng.gauss() * sigma) as f32, (rng.gauss() * sigma) as f32)).collect()
    }

    /// Sends 100 messages at random moments, returns how many came back whole.
    fn received(rate: f64, snr_db: f64) -> usize {
        let msg = hex("8D4840D6202CC371C32CE0576098");
        let mut rng = Rng(1);
        let sigma = 0.01;
        // SNR: pulse power over the noise in the sampled bandwidth
        let amp = sigma * 2f64.sqrt() * 10f64.powf(snr_db / 20.0);
        let mut iq = noise((rate * 0.1) as usize, sigma, &mut rng);
        for k in 0..100 {
            transmit(&mut iq, rate, 0.0002 + k as f64 * 0.00095 + rng.uniform() * 1e-5, &msg, amp, 30e3);
        }
        if let Ok(dir) = std::env::var("ADSB_OUT") {
            let raw: Vec<u8> = iq.iter().flat_map(|x| [x.re, x.im]).map(|v| (v * 800.0 + 127.5).round() as u8).collect();
            std::fs::write(format!("{dir}/adsb_{rate}_{snr_db}.cu8"), raw).unwrap();
        }
        let mut d = Demod::new(rate);
        let mut n = 0;
        // blocks of an odd size, so that messages fall across their borders
        for b in iq.chunks(7001) {
            d.process(b, &mut |c| {
                let ok = c.len == 14 && modes::syndrome(&c.bytes) == 0;
                if ok {
                    assert_eq!(&c.bytes[..], &msg[..]);
                    n += 1;
                }
                ok
            });
        }
        n
    }

    #[test]
    fn strong_messages_at_every_rate() {
        for rate in [2.0e6, 2.048e6, 2.4e6, 3.2e6, 4e6, 8e6] {
            assert_eq!(received(rate, 25.0), 100, "{rate}");
        }
    }

    #[test]
    fn weak_messages() {
        for (rate, snr, least) in [(2.4e6, 12.0, 70), (4e6, 10.0, 90)] {
            let n = received(rate, snr);
            assert!(n >= least, "{rate}: {n}");
        }
    }

    /// Prints how many of 100 messages arrive at each signal-to-noise ratio, and writes the
    /// signals to the folder `ADSB_OUT` for comparison with other decoders. December 2026, 2.4 MS/s
    /// at 12 dB, no repair of wrong bits: 76 here, 37 with dump1090-mutability 1.15.
    #[test]
    #[ignore]
    fn sensitivity() {
        for rate in [2.0e6, 2.4e6, 4e6, 8e6] {
            let r: Vec<String> = (8..=20).step_by(2).map(|s| format!("{s} dB: {}", received(rate, s as f64))).collect();
            println!("{:.1} MS/s  {}", rate / 1e6, r.join("  "));
        }
    }
}
