//! From the received band to pulses.
//!
//! ```text
//! band ──▶ spectrum: which frequencies switch on and off? ──▶ for each: narrow filter ─┬▶ strength ──▶ pulses (OOK)
//!                                                                                      └▶ frequency ─▶ pulses (FSK)
//! ```
//!
//! Remotes are not precise: one says 433.92 MHz and sends on 433.85. So the whole band around the
//! chosen frequency is watched and every signal gets a filter of its own.
//!
//! Most remotes switch their carrier on and off (OOK). A few keep it on and move it a little (FSK).

use super::pulse::Pulse;
use crate::dsp::C32;
use crate::dsp::filters::{DecimFirC, design_lowpass};
use crate::dsp::resampler::Channelizer;
use rustfft::FftPlanner;

/// Sample rate of one signal: 5 µs per sample.
pub const RATE: f64 = 200_000.0;
/// One-sided width of its filter, Hz.
const PASS: f64 = 22_000.0;
/// Signals looked at per round, strongest first.
const MOST: usize = 4;
/// Two signals closer than this count as one, Hz.
const APART: f64 = 40_000.0;
/// Pulses shorter than this are noise, µs.
const GLITCH: f32 = 60.0;

/// Finds signals that come and go. Returns their distance from the centre in Hz.
pub fn find(iq: &[C32], rate: f64, reach: f64) -> Vec<f64> {
    // bins of about 2 kHz: 0.5 ms per spectrum
    let n = ((rate / 2_000.0) as usize).next_power_of_two();
    let count = iq.len() / n;
    if count < 20 {
        return Vec::new();
    }
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let window: Vec<f32> = (0..n).map(|k| 0.5 - 0.5 * (std::f32::consts::TAU * k as f32 / n as f32).cos()).collect();
    // power by time, one row per bin
    let mut power = vec![0f32; n * count];
    let mut work = vec![C32::default(); n];
    for (t, x) in iq.chunks_exact(n).enumerate() {
        for ((w, x), a) in work.iter_mut().zip(x).zip(&window) {
            *w = x * a;
        }
        fft.process(&mut work);
        for (k, w) in work.iter().enumerate() {
            power[k * count + t] = w.norm_sqr();
        }
    }
    // per bin: the strongest 4 % and the quietest tenth
    let (hi, lo) = (count - 1 - count / 25, count / 10);
    let levels: Vec<(f32, f32)> = power
        .chunks_exact_mut(count)
        .map(|row| {
            let strong = *row.select_nth_unstable_by(hi, f32::total_cmp).1;
            (strong, *row.select_nth_unstable_by(lo, f32::total_cmp).1)
        })
        .collect();
    let mut all: Vec<f32> = levels.iter().map(|l| l.0).collect();
    let floor = *all.select_nth_unstable_by(n / 2, f32::total_cmp).1;

    let hz = |k: usize| (if k < n / 2 { k as f64 } else { k as f64 - n as f64 }) * rate / n as f64;
    let mut order: Vec<usize> = (0..n)
        // steady carriers and the receiver's own one in the middle don't change: leave them out
        .filter(|&k| hz(k).abs() < reach && levels[k].0 > 12.0 * floor && levels[k].0 > 5.0 * levels[k].1)
        .collect();
    order.sort_by(|&a, &b| levels[b].0.total_cmp(&levels[a].0));
    let mut found: Vec<usize> = Vec::new();
    for k in order {
        // much weaker ones are the edges of the strongest, or its mirror image
        if found.len() == MOST || found.first().is_some_and(|&f| levels[k].0 < levels[f].0 * 3e-4) {
            break;
        }
        if found.iter().all(|&f| (hz(k) - hz(f)).abs() > APART) {
            found.push(k);
        }
    }
    // the middle of the strong bins around each
    found
        .iter()
        .map(|&k| {
            let (mut sum, mut at) = (0.0, 0.0);
            for d in -8..=8i64 {
                let p = levels[(k as i64 + d).rem_euclid(n as i64) as usize].0 as f64;
                sum += p;
                at += p * d as f64;
            }
            hz(k) + at / sum * rate / n as f64
        })
        .collect()
}

/// Pulses of one signal.
pub struct Train {
    pub fsk: bool,
    pub pulses: Vec<Pulse>,
}

/// One signal, filtered.
pub struct Signal {
    iq: Vec<C32>,
    /// seconds since the start at the first sample
    start: f64,
    size: Vec<f32>,
    /// strength of the signal around each block of [`BLOCK`] samples, 0 where there is none
    peak: Vec<f32>,
}

/// 1 ms
const BLOCK: usize = 200;

impl Signal {
    pub fn new(iq: &[C32], rate: f64, offset: f64, start: f64) -> Self {
        let mut ch = Channelizer::new(rate, RATE, 60_000.0);
        ch.set_offset(offset);
        let mut wide = Vec::new();
        ch.process(iq, &mut wide);
        let mut out = Vec::new();
        DecimFirC::new(design_lowpass(RATE, PASS, 18_000.0, 63), 1).process(&wide, &mut out);
        let size: Vec<f32> = out.iter().map(|x| x.norm()).collect();

        // noise: in 90 % of the time it is stronger than this
        let mut sorted = size.clone();
        let tenth = sorted.len() / 10;
        let noise = if sorted.is_empty() { 0.0 } else { *sorted.select_nth_unstable_by(tenth, f32::total_cmp).1 };
        // A block counts by its fifth strongest sample, so that one spike does nothing.
        let blocks: Vec<f32> = size
            .chunks(BLOCK)
            .map(|b| {
                let mut b = b.to_vec();
                let k = b.len().saturating_sub(5);
                *b.select_nth_unstable_by(k, f32::total_cmp).1
            })
            .collect();
        let peak = (0..blocks.len())
            .map(|k| {
                let around = &blocks[k.saturating_sub(12)..(k + 13).min(blocks.len())];
                let p = around.iter().copied().fold(0.0, f32::max);
                if p > 13.0 * noise.max(1e-5) { p } else { 0.0 }
            })
            .collect();
        Self { iq: out, start, size, peak }
    }

    /// Level in dBFS at a moment.
    pub fn level_db(&self, at: f64) -> f32 {
        let k = ((at - self.start) * RATE) as usize / BLOCK;
        20.0 * self.peak.get(k).copied().unwrap_or(0.0).max(1e-6).log10()
    }

    pub fn trains(&self) -> Vec<Train> {
        let on: Vec<f32> = self.size.iter().enumerate().map(|(k, s)| if self.peak[k / BLOCK] > 0.0 { s / self.peak[k / BLOCK] - 0.5 } else { -0.5 }).collect();
        let pulses = self.pulses(&on);
        let mut out = Vec::new();
        out.extend(self.fsk(&pulses));
        out.push(Train { fsk: false, pulses });
        out
    }

    /// Cuts where `x` crosses zero. The first and last pulse are cut off by the block, so an "on"
    /// there is dropped.
    fn pulses(&self, x: &[f32]) -> Vec<Pulse> {
        let us = 1e6 / RATE as f32;
        let mut edges: Vec<f32> = Vec::new();
        for k in 1..x.len() {
            if (x[k - 1] > 0.0) != (x[k] > 0.0) {
                edges.push((k - 1) as f32 + x[k - 1] / (x[k - 1] - x[k]));
            }
        }
        let mut on = x.first().is_some_and(|x| *x > 0.0);
        let mut out: Vec<(bool, f32, f32)> = Vec::new();
        let mut from = 0.0;
        for to in edges.into_iter().chain([x.len() as f32]) {
            match out.last_mut() {
                // too short: part of what was before it, and so is what follows
                Some(l) if (to - from) * us < GLITCH || l.0 == on => l.2 = to,
                _ => out.push((on, from, to)),
            }
            on = !on;
            from = to;
        }
        if out.first().is_some_and(|p| p.0) {
            out.remove(0);
        }
        if out.last().is_some_and(|p| p.0) {
            out.pop();
        }
        out.iter().map(|&(on, a, b)| Pulse { on, us: (b - a) * us, at: self.start + a as f64 / RATE }).collect()
    }

    /// Where the carrier stays on for long, looks at its frequency. Two trains: with the higher
    /// frequency as "on" and with the lower one.
    fn fsk(&self, carrier: &[Pulse]) -> Vec<Train> {
        let mut hz = vec![0f32; self.iq.len()];
        let mut any = false;
        for p in carrier.iter().filter(|p| p.on && p.us > 6_000.0) {
            let a = ((p.at - self.start) * RATE) as usize + 4;
            let b = (a + (p.us as f64 * 1e-6 * RATE) as usize).saturating_sub(8).min(self.iq.len());
            if a < 6 || b < a + 100 {
                continue;
            }
            // phase step over a few samples: less noise than over one
            let f: Vec<f32> = (a..b)
                .map(|k| {
                    let s: C32 = (0..4).map(|d| self.iq[k - d] * self.iq[k - d - 2].conj()).sum();
                    s.im.atan2(s.re) * RATE as f32 / 2.0 / std::f32::consts::TAU
                })
                .collect();
            let mut sorted = f.clone();
            sorted.sort_by(f32::total_cmp);
            let (lo, hi) = (sorted[f.len() / 8], sorted[f.len() * 7 / 8]);
            // both frequencies must occur, and clearly
            if !(1_500.0..40_000.0).contains(&(hi - lo)) {
                continue;
            }
            any = true;
            for (h, f) in hz[a..b].iter_mut().zip(f) {
                *h = (f - (lo + hi) / 2.0) / (hi - lo);
            }
        }
        if !any {
            return Vec::new();
        }
        [1.0, -1.0]
            .map(|sign| {
                // outside the carrier: off
                let x: Vec<f32> = hz.iter().map(|h| if *h == 0.0 { -0.5 } else { h * sign }).collect();
                Train { fsk: true, pulses: self.pulses(&x) }
            })
            .into()
    }
}
