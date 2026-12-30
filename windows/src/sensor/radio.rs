//! From the received band to pulses, for short and fast signals.
//!
//! The REMOTE mode has a front end of its own ([`crate::remote::signal`]), made for long, slow
//! presses. A tyre sensor sends for only 8 ms, and changes its frequency every 25 to 100 µs over 100 kHz.
//! So this one looks for shorter signals, keeps more bandwidth, and has a better frequency detector.
//!
//! ```text
//! band ──▶ spectrum every 0.4 ms: where does something come and go?
//!            └▶ for each: ┬▶ narrow filter ──▶ strength ──▶ pulses (OOK: carrier on and off)
//!                         └▶ wide filter ──▶ frequency, burst by burst ──▶ pulses (FSK), 2 speeds × 2 polarities
//! ```

use crate::dsp::C32;
use crate::dsp::filters::{DecimFirC, design_lowpass};
use crate::dsp::resampler::Channelizer;
use crate::remote::pulse::Pulse;
use rustfft::FftPlanner;

/// Highest sample rate of one signal: 2.5 µs per sample.
pub const RATE: f64 = 400_000.0;
/// One-sided filter widths, Hz.
const NARROW: f64 = 28_000.0;
const WIDE: f64 = 85_000.0;
/// Signals looked at per round.
const MOST: usize = 6;
/// Closer than this counts as one signal: OOK, and FSK with its two frequencies.
const APART: f64 = 40_000.0;
const APART_FSK: f64 = 95_000.0;

/// Finds signals that come and go. Returns their distance from the centre in Hz, strongest first.
pub fn find(iq: &[C32], rate: f64, reach: f64) -> Vec<f64> {
    // bins of 2 to 4 kHz
    let n = ((rate / 2_400.0) as usize).next_power_of_two();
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
    // Per bin: the level reached during about 2 ms, and the usual one.
    let hi = count - 1 - ((0.002 * rate / n as f64) as usize).max(2);
    let levels: Vec<(f32, f32)> = power
        .chunks_exact_mut(count)
        .map(|row| {
            let strong = *row.select_nth_unstable_by(hi, f32::total_cmp).1;
            (strong, *row.select_nth_unstable_by(count / 5, f32::total_cmp).1)
        })
        .collect();
    let mut all: Vec<f32> = levels.iter().map(|l| l.1).collect();
    // in noise, a fifth of the time the power is below 0.22 of its average
    let floor = *all.select_nth_unstable_by(n / 2, f32::total_cmp).1 / 0.22;
    let hz = |k: usize| (if k < n / 2 { k as f64 } else { k as f64 - n as f64 }) * rate / n as f64;
    let mut order: Vec<usize> =
        (0..n).filter(|&k| hz(k).abs() < reach && levels[k].0 > 14.0 * floor && levels[k].0 > 12.0 * levels[k].1).collect();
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
    found.iter().map(|&k| hz(k)).collect()
}

/// Pulses of one signal.
pub struct Train {
    pub freq: f64,
    pub fsk: bool,
    pub pulses: Vec<Pulse>,
    pub level_db: f32,
}

/// One signal, filtered.
struct Channel {
    iq: Vec<C32>,
    size: Vec<f32>,
    /// strength of the signal around each block, 0 where there is none
    peak: Vec<f32>,
    /// samples per block
    block: usize,
    rate: f64,
}

impl Channel {
    fn new(iq: &[C32], rate: f64, offset: f64, width: f64, reach_ms: usize) -> Self {
        let own = RATE.min(rate);
        let mut ch = Channelizer::new(rate, own, (own * 0.45).min(150_000.0));
        ch.set_offset(offset);
        let mut wide = Vec::new();
        ch.process(iq, &mut wide);
        let mut out = Vec::new();
        DecimFirC::new(design_lowpass(own, width, 20_000.0, 95), 1).process(&wide, &mut out);
        let size: Vec<f32> = out.iter().map(|x| x.norm()).collect();
        let mut sorted = size.clone();
        let fifth = sorted.len() / 5;
        let noise = if sorted.is_empty() { 0.0 } else { *sorted.select_nth_unstable_by(fifth, f32::total_cmp).1 };
        let block = (own * 0.0005) as usize;
        // A block counts by its tenth strongest sample, so that one spike does nothing.
        let blocks: Vec<f32> = size
            .chunks(block)
            .map(|b| {
                let mut b = b.to_vec();
                let k = b.len().saturating_sub(10);
                *b.select_nth_unstable_by(k, f32::total_cmp).1
            })
            .collect();
        let r = reach_ms * 2;
        let peak = (0..blocks.len())
            .map(|k| {
                let around = &blocks[k.saturating_sub(r)..(k + r + 1).min(blocks.len())];
                let p = around.iter().copied().fold(0.0, f32::max);
                // Rayleigh noise: a fifth of the samples is below 0.67 sigma. 5.5 sigma is no noise.
                if p > 8.0 * noise.max(1e-5) { p } else { 0.0 }
            })
            .collect();
        Self { iq: out, size, peak, block, rate: own }
    }

    fn level(&self, k: usize) -> f32 {
        self.peak[(k / self.block).min(self.peak.len() - 1)]
    }

    /// Runs of samples in which `x` is above 0: (level, from, to). Shorter ones than `glitch` belong
    /// to what is around them.
    fn runs(x: &[f32], glitch: f32) -> Vec<(bool, f32, f32)> {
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
                Some(l) if to - from < glitch || l.0 == on => l.2 = to,
                _ => out.push((on, from, to)),
            }
            on = !on;
            from = to;
        }
        out
    }

    fn pulses(&self, runs: &[(bool, f32, f32)], from: usize, start: f64) -> Vec<Pulse> {
        let us = 1e6 / self.rate as f32;
        runs.iter().map(|&(on, a, b)| Pulse { on, us: (b - a) * us, at: start + (from as f64 + a as f64) / self.rate }).collect()
    }
}

/// All pulse trains in a piece of the band that starts at `start` seconds.
pub fn trains(iq: &[C32], rate: f64, reach: f64, start: f64) -> Vec<Train> {
    let mut out = Vec::new();
    let mut wide_done: Vec<f64> = Vec::new();
    for offset in find(iq, rate, reach) {
        // ---- carrier on and off
        let ch = Channel::new(iq, rate, offset, NARROW, 12);
        let x: Vec<f32> = ch.size.iter().enumerate().map(|(k, s)| if ch.level(k) > 0.0 { s / ch.level(k) - 0.5 } else { -0.5 }).collect();
        let runs = Channel::runs(&x, 20e-6 * ch.rate as f32);
        let mut pulses = ch.pulses(&runs, 0, start);
        // cut off by the block
        if pulses.first().is_some_and(|p| p.on) {
            pulses.remove(0);
        }
        if pulses.last().is_some_and(|p| p.on) {
            pulses.pop();
        }
        let top = ch.peak.iter().copied().fold(1e-6, f32::max);
        out.push(Train { freq: offset, fsk: false, pulses, level_db: 20.0 * top.log10() });

        // ---- two frequencies
        if wide_done.iter().any(|f| (f - offset).abs() < APART_FSK) {
            continue;
        }
        wide_done.push(offset);
        fsk(iq, rate, offset, start, &mut out);
    }
    out
}

fn fsk(iq: &[C32], rate: f64, offset: f64, start: f64, out: &mut Vec<Train>) {
    // The strongest frequency is one of the two, so the middle can be 60 kHz away: first look, then centre.
    let mut ch = Channel::new(iq, rate, offset, 120_000f64.min(rate * 0.4), 0);
    let mut sum = (0.0, 0.0);
    for b in bursts(&ch) {
        let step: Vec<f32> = (b.0 + 1..b.1).map(|k| (ch.iq[k] * ch.iq[k - 1].conj()).arg()).collect();
        let (lo, hi) = spread(&step);
        // a strong signal counts more than a piece of noise
        let weight = (ch.level((b.0 + b.1) / 2) as f64).powi(2) * step.len() as f64;
        sum = (sum.0 + ((lo + hi) / 2.0) as f64 * weight, sum.1 + weight);
    }
    if sum.1 == 0.0 {
        return;
    }
    let centre = offset + sum.0 / sum.1 * ch.rate / std::f64::consts::TAU;
    ch = Channel::new(iq, rate, centre, WIDE.min(rate * 0.35), 0);
    for (a, b) in bursts(&ch) {
        // frequency by the phase step from sample to sample
        let step: Vec<f32> = (a + 1..b).map(|k| (ch.iq[k] * ch.iq[k - 1].conj()).arg()).collect();
        // Two speeds: a short average for fast sensors, a longer one with less noise for the others.
        for (average, glitch) in [(9e-6, 11e-6), (24e-6, 24e-6)] {
            let n = ((average * ch.rate).round() as usize).max(1);
            let mut hz = Vec::with_capacity(step.len());
            let mut s: f32 = step.iter().take(n).sum();
            for k in n..step.len() {
                hz.push(s / n as f32);
                s += step[k] - step[k - n];
            }
            if hz.len() < 40 {
                continue;
            }
            let (lo, hi) = spread(&hz);
            let width = (hi - lo) as f64 * ch.rate / std::f64::consts::TAU;
            // both frequencies must occur, and clearly
            if !(6_000.0..170_000.0).contains(&width) {
                continue;
            }
            let level = 20.0 * ch.peak[(a + b) / 2 / ch.block].max(1e-6).log10();
            for sign in [1.0, -1.0] {
                let x: Vec<f32> = hz.iter().map(|h| (h - (lo + hi) / 2.0) * sign).collect();
                let runs = Channel::runs(&x, glitch * ch.rate as f32);
                out.push(Train { freq: centre, fsk: true, pulses: ch.pulses(&runs, a + n / 2, start), level_db: level });
            }
        }
    }
}

/// The lower and the upper frequency: an eighth of the time is spent beyond each.
fn spread(x: &[f32]) -> (f32, f32) {
    let mut s = x.to_vec();
    s.sort_by(f32::total_cmp);
    (s[s.len() / 8], s[s.len() * 7 / 8])
}

/// Where a signal is there without a break for at least 1.5 ms: first sample, and the one after the last.
fn bursts(ch: &Channel) -> Vec<(usize, usize)> {
    // strength in the blocks around: a burst has one strength
    let tops: Vec<f32> = (0..ch.peak.len()).map(|b| ch.peak[b.saturating_sub(3)..(b + 4).min(ch.peak.len())].iter().copied().fold(0.0, f32::max)).collect();
    let top = |k: usize| tops[k / ch.block];
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut from = None;
    let hold = (60e-6 * ch.rate) as usize;
    let mut low = 0;
    let least = (0.0015 * ch.rate) as usize;
    for k in 0..=ch.size.len() {
        let there = k < ch.size.len() && ch.size[k] > 0.35 * top(k) && top(k) > 0.0;
        if there {
            from = from.or(Some(k));
            low = 0;
        } else if let Some(a) = from {
            low += 1;
            if low > hold || k == ch.size.len() {
                let b = k + 1 - low;
                // a little off the edges, where the frequency jumps about
                if b > a + least {
                    out.push((a + 4, b - 3));
                }
                from = None;
                low = 0;
            }
        }
    }
    out
}
