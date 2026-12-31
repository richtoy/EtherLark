//! Eye patterns for the SLOW mode: FSK, ASK, PM and PSK with symbols of a fraction of a second to
//! a minute.
//!
//! ```text
//! history ─▶ filter around the signal ─▶ FSK:  frequency ──────────────────────┐
//!                                     └▶ rest: carrier found and taken out ────┤
//!          ┌───────────────────────────────────────────────────────────────────┘
//!          └▶ receive filter for the shaping ─▶ symbol clock ─▶ levels or phases ─▶ eye, quality
//! ```
//!
//! There are few symbols: a hundred of them take minutes. A loop, as fast decoders use for the
//! clock and the carrier, would spend them all on settling. So everything here is a search over
//! one block, the newest symbols, and starts afresh each time.
//!
//! What follows a drift (centre, level, carrier phase) is worked out for each symbol from its
//! neighbours *without itself*. With itself included, even noise would seem to fit a little.

use super::{C32, RATE};
use crate::dsp::filters::lowpass_taps;
use rustfft::FftPlanner;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

/// Fewer symbols than this say nothing.
pub const MIN_SYMBOLS: usize = 20;
pub const BAUDS: std::ops::RangeInclusive<f64> = 0.01..=10.0;
pub const SYMBOLS: [usize; 5] = [50, 100, 200, 400, 800];
/// The eye is this many symbols wide, with so many points for each.
const EYE_SYMBOLS: usize = 2;
const EYE_POINTS: usize = 16;
/// Traces drawn at most: the newest ones.
const TRACES: usize = 400;
/// Neighbours on either side that say where the centre, level or carrier phase is.
const NEAR: usize = 12;
/// The symbol rate is looked for this far either side of the one given.
const RATE_SEARCH: f64 = 0.02;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Fsk2,
    Fsk4,
    Ask2,
    Ask4,
    /// phase steps that leave a carrier: less than ±90°
    Pm2,
    Pm4,
    Bpsk,
    Qpsk,
    Psk8,
    /// differential: each symbol is the change from the one before
    Dbpsk,
    Dqpsk,
    D8psk,
}

impl Kind {
    pub const ALL: [Kind; 12] = [
        Kind::Fsk2, Kind::Fsk4, Kind::Ask2, Kind::Ask4, Kind::Pm2, Kind::Pm4,
        Kind::Bpsk, Kind::Qpsk, Kind::Psk8, Kind::Dbpsk, Kind::Dqpsk, Kind::D8psk,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Kind::Fsk2 => "2-FSK",
            Kind::Fsk4 => "4-FSK",
            Kind::Ask2 => "2-ASK / OOK",
            Kind::Ask4 => "4-ASK",
            Kind::Pm2 => "2-PM",
            Kind::Pm4 => "4-PM",
            Kind::Bpsk => "BPSK",
            Kind::Qpsk => "QPSK",
            Kind::Psk8 => "8-PSK",
            Kind::Dbpsk => "DBPSK",
            Kind::Dqpsk => "DQPSK",
            Kind::D8psk => "D8PSK",
        }
    }
    pub fn about(self) -> &'static str {
        match self {
            Kind::Fsk2 | Kind::Fsk4 => "Each symbol is a tone. WSPR is 4-FSK",
            Kind::Ask2 | Kind::Ask4 => "Each symbol is a level. DCF77 and MSF are 2-ASK",
            Kind::Pm2 | Kind::Pm4 => "Each symbol is a small phase step, less than ±90°, so that the carrier stays",
            Kind::Bpsk | Kind::Qpsk | Kind::Psk8 => "Each symbol is a phase out of 2, 4 or 8 around the whole circle. No carrier is left",
            Kind::Dbpsk | Kind::Dqpsk | Kind::D8psk => "Each symbol is a phase change from the one before. Copes better with an unsteady phase",
        }
    }
    /// From the command line: "2fsk", "qpsk".
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.to_lowercase().replace(['-', ' '], "");
        Self::ALL.into_iter().find(|k| k.label().to_lowercase().replace('-', "").split(" /").next() == Some(&s))
    }
    fn fsk(self) -> bool {
        matches!(self, Kind::Fsk2 | Kind::Fsk4)
    }
    fn ask(self) -> bool {
        matches!(self, Kind::Ask2 | Kind::Ask4)
    }
    pub fn differential(self) -> bool {
        matches!(self, Kind::Dbpsk | Kind::Dqpsk | Kind::D8psk)
    }
    /// Phases of a PSK. The others have levels on one axis.
    pub fn phases(self) -> Option<usize> {
        match self {
            Kind::Bpsk | Kind::Dbpsk => Some(2),
            Kind::Qpsk | Kind::Dqpsk => Some(4),
            Kind::Psk8 | Kind::D8psk => Some(8),
            _ => None,
        }
    }
    fn levels(self) -> usize {
        if matches!(self, Kind::Fsk4 | Kind::Ask4 | Kind::Pm4) { 4 } else { 2 }
    }
    /// Which plot over time shows these symbols best: 0 phase, 1 frequency, 2 level.
    pub fn plot(self) -> usize {
        if self.fsk() { 1 } else if self.ask() { 2 } else { 0 }
    }
    /// Unit of the eye's height.
    pub fn unit(self) -> &'static str {
        match self {
            Kind::Fsk2 | Kind::Fsk4 => "Hz",
            Kind::Pm2 | Kind::Pm4 => "°",
            _ => "",
        }
    }
}

/// How the sender rounds its symbols off, to need less bandwidth.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    Hard,
    Gauss,
    RootRaised,
    Raised,
}

impl Shape {
    pub const ALL: [Shape; 4] = [Shape::Hard, Shape::Gauss, Shape::RootRaised, Shape::Raised];
    pub fn label(self) -> &'static str {
        match self {
            Shape::Hard => "none",
            Shape::Gauss => "Gaussian",
            Shape::RootRaised => "root raised cosine",
            Shape::Raised => "raised cosine",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EyeConfig {
    pub on: bool,
    pub kind: Kind,
    /// symbols per second
    pub baud: f64,
    pub shape: Shape,
    /// Gaussian: its 3 dB bandwidth over the symbol rate
    pub bt: f64,
    /// (root) raised cosine
    pub rolloff: f64,
    /// the receive filter that goes with the shaping; without it, the signal as it came
    pub filter: bool,
    /// newest symbols used
    pub symbols: usize,
}

impl Default for EyeConfig {
    fn default() -> Self {
        Self { on: false, kind: Kind::Fsk2, baud: 1.0, shape: Shape::Hard, bt: 0.5, rolloff: 0.35, filter: true, symbols: 100 }
    }
}

impl EyeConfig {
    /// Width of the main part of the signal's spectrum, not counting how far FSK tones are apart.
    pub fn bandwidth(&self) -> f64 {
        self.baud
            * match self.shape {
                Shape::Hard => 3.0,
                Shape::Gauss => 2.0,
                Shape::RootRaised | Shape::Raised => 1.0 + self.rolloff,
            }
    }
    /// Seconds of history wanted, with a little for the filters' ends.
    pub fn seconds(&self, width: f64) -> f64 {
        (self.symbols as f64 + 20.0) / self.baud + 10.0 / width
    }
}

/// What a block of signal gave.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Eye {
    /// symbols there were
    pub symbols: usize,
    /// the symbols really stand apart; otherwise the rest is only the best try
    pub found: bool,
    /// symbols per second as measured
    pub baud: f64,
    /// true frequency of the carrier or of the middle of the tones at the end, from the tuned one
    pub offset: f64,
    /// change of that over the block, Hz per minute
    pub drift: f64,
    /// Traces `EYE_SYMBOLS` wide with a symbol's middle in the middle: value, or real part for PSK
    pub i: Vec<Vec<f32>>,
    /// imaginary part, PSK only
    pub q: Vec<Vec<f32>>,
    /// values at the symbols' middles, oldest first
    pub values: Vec<C32>,
    /// the levels they belong to (not for PSK)
    pub levels: Vec<f64>,
    /// symbols on each level or phase
    pub counts: Vec<usize>,
    /// free part of the distance between neighbours at the middle, worst case: 0 to 1
    pub opening: f64,
    /// strength of the symbols over what is left when they are taken away
    pub snr_db: f64,
    /// what `found` was decided on
    pub score: f64,
}

/// Everything about one choice of symbol instants.
#[derive(Default)]
struct Fit {
    /// larger is better: distance of neighbours over twice the scatter, or 1 / error for PSK
    quality: f64,
    found: bool,
    score: f64,
    /// per symbol: what is subtracted (levels), and what the result is divided by
    shift: Vec<f64>,
    gain: Vec<f64>,
    /// per symbol: phase taken out (PSK), radians, not folded
    turn: Vec<f64>,
    values: Vec<C32>,
    class: Vec<usize>,
    levels: Vec<f64>,
    noise: f64,
}

/// Works out the eye of `x` (at [`RATE`]). `offset` is the filter's centre and `width` its width;
/// the result's `offset` counts from the same point as this one.
pub fn analyse(x: &[C32], offset: f64, width: f64, cfg: &EyeConfig) -> Eye {
    let mut out = Eye { baud: cfg.baud, offset, ..Default::default() };
    let m = cfg.kind.phases().unwrap_or(1) as f64;
    // a carrier is searched in all that passes, so don't let in more than is needed
    let width = match cfg.kind.phases() {
        _ if cfg.kind.fsk() => width,
        Some(_) => width.min(12.0 * cfg.baud),
        None => width.min(60.0 * cfg.baud),
    };
    // the carrier search takes the m-th power, which needs m times the room
    let (z, fs) = select(x, offset, width, (16.0 * cfg.baud).max(1.2 * width * m.max(2.5)));
    let have = (z.len() as f64 / fs * cfg.baud) as usize;
    out.symbols = have.min(cfg.symbols);
    if have < MIN_SYMBOLS {
        return out;
    }
    // ---- a waveform that only has the symbols in it, and the symbol clock
    let (wave, fs, path, clock, fit) = if cfg.kind.fsk() {
        let f: Vec<C32> = z.windows(2).map(|w| C32::new(((w[1] * w[0].conj()).arg() as f64 / TAU * fs) as f32, 0.0)).collect();
        let (f, fs) = thin(f, fs, cfg.baud);
        let wave = filter(&f, &receive_taps(cfg, fs));
        let Some((clock, fit)) = clock(&wave, fs / cfg.baud, cfg) else { return out };
        (wave, fs, None, clock, fit)
    } else {
        // long stretches find a weaker carrier, short ones follow a restless one
        let found = carrier(&z, fs, cfg.baud, m, 32.0);
        let restless = (!cfg.kind.ask()).then(|| carrier(&z, fs, cfg.baud, m, 12.0));
        // The m-th power of rounded symbols has more lines, a symbol rate apart. Next to the true
        // carrier the receive filter fits worse, so the best result tells which one it is.
        let beside = match cfg.kind.phases() {
            None => 0,
            Some(2) => 1,
            Some(_) => 2,
        };
        let mut tries: Vec<Path> = (-beside..=beside)
            .flat_map(|k| [Some(&found), restless.as_ref()].into_iter().flatten().map(move |p| p.moved(k as f64 * cfg.baud / m)))
            .collect();
        if matches!(cfg.kind, Kind::Pm2 | Kind::Pm4) {
            // Phase steps pull the measured carrier about a little: a steady drift may fit better.
            // Even that is a bit off, which bends the phase: try bends of 15° at the ends
            let half = z.len() as f64 / fs / 2.0;
            let bend = 2.0 * 15.0 / 360.0 / (half * half);
            tries.extend((-3..=3).map(|k| found.straight(k as f64 * bend)));
        }
        let mut best: Option<(Vec<C32>, f64, Option<Path>, Clock, Fit)> = None;
        for path in tries {
            let (flat, fs) = thin(path.remove(&z, fs), fs, cfg.baud);
            let wave = detect(filter(&flat, &receive_taps(cfg, fs)), fs / cfg.baud, cfg.kind);
            let Some((clock, fit)) = clock(&wave, fs / cfg.baud, cfg) else { return out };
            if best.as_ref().is_none_or(|b| fit.quality > b.4.quality) {
                best = Some((wave, fs, Some(path), clock, fit));
            }
        }
        best.unwrap()
    };
    let n = clock.n;
    out.symbols = n;
    (out.found, out.score) = (fit.found, fit.score);
    out.baud = fs / clock.step;
    // ---- where the signal is
    let minutes = (n - 1) as f64 / out.baud / 60.0;
    if let Some(p) = &path {
        (out.offset, out.drift) = (offset + p.ends().1, (p.ends().1 - p.ends().0) / minutes);
    } else {
        // the ends of what was subtracted, evened out over a few symbols
        let k = 6.min(n);
        let mean = |s: &[f64]| s.iter().sum::<f64>() / s.len() as f64;
        let (a, b) = (mean(&fit.shift[..k]), mean(&fit.shift[n - k..]));
        (out.offset, out.drift) = (offset + b, (b - a) / minutes);
    }
    // ---- the eye, with the same corrections as the symbols
    let half = (EYE_SYMBOLS * EYE_POINTS / 2) as i64;
    let between = |v: &[f64], t: f64| {
        let t = t.clamp(0.0, (n - 1) as f64);
        let k = (t as usize).min(n.saturating_sub(2));
        v[k] + (v[(k + 1).min(n - 1)] - v[k]) * (t - k as f64)
    };
    for k in n.saturating_sub(TRACES)..n {
        let trace: Option<Vec<C32>> = (-half..=half)
            .map(|j| {
                let t = k as f64 + j as f64 / EYE_POINTS as f64;
                let v = at(&wave, clock.first + t * clock.step)?;
                Some(if cfg.kind.phases().is_some() {
                    let (s, c) = (-between(&fit.turn, t)).sin_cos();
                    v * C32::new(c as f32, s as f32) / between(&fit.gain, t) as f32
                } else {
                    C32::new(((v.re as f64 - between(&fit.shift, t)) / between(&fit.gain, t)) as f32, 0.0)
                })
            })
            .collect();
        // the first and last ones may stick out of the signal
        let Some(trace) = trace else { continue };
        out.i.push(trace.iter().map(|v| v.re).collect());
        if cfg.kind.phases().is_some() {
            out.q.push(trace.iter().map(|v| v.im).collect());
        }
    }
    // ---- how good it is
    let classes = cfg.kind.phases().unwrap_or(cfg.kind.levels());
    out.counts = vec![0; classes];
    fit.class.iter().for_each(|&c| out.counts[c] += 1);
    if let Some(m) = cfg.kind.phases() {
        let step = TAU / m as f64;
        let worst = fit.values.iter().zip(&fit.class).map(|(v, &c)| (v * point(c, m).conj()).arg().abs() as f64).fold(0.0, f64::max);
        out.opening = (1.0 - 2.0 * worst / step).max(0.0);
        out.snr_db = -10.0 * fit.noise.max(1e-9).log10();
    } else {
        let step = fit.levels[1] - fit.levels[0];
        let reach = |c: usize, up: bool| {
            let d = fit.values.iter().zip(&fit.class).filter(|(_, k)| **k == c).map(|(v, _)| v.re as f64 - fit.levels[c]);
            d.map(|d| if up { d } else { -d }).fold(0.0, f64::max)
        };
        out.opening = (0..classes - 1).map(|c| 1.0 - (reach(c, true) + reach(c + 1, false)) / step).fold(1.0, f64::min).max(0.0);
        // the levels as if all were equally frequent
        let power = step * step * ((classes * classes - 1) as f64) / 12.0;
        out.snr_db = 10.0 * (power / fit.noise.max(1e-12 * power)).log10();
    }
    (out.values, out.levels) = (fit.values, fit.levels);
    out
}

/// What carries the symbols: level, phase in degrees, or for PSK the signal itself.
fn detect(wave: Vec<C32>, sps: f64, kind: Kind) -> Vec<C32> {
    match kind {
        Kind::Ask2 | Kind::Ask4 => wave.iter().map(|w| C32::new(w.norm(), 0.0)).collect(),
        Kind::Pm2 | Kind::Pm4 => {
            // Not folded. The mean of the neighbourhood is the carrier: count its turns, and the
            // phase from there, so that a noisy moment can't add a turn for good
            let mean = running_sum(&wave, (NEAR as f64 * sps) as usize);
            let (mut turned, mut last) = (0.0, mean[0]);
            let full: Vec<f64> = wave
                .iter()
                .zip(&mean)
                .map(|(w, c)| {
                    turned += (c * last.conj()).arg() as f64;
                    last = *c;
                    (turned + (w * c.conj()).arg() as f64).to_degrees()
                })
                .collect();
            let middle = full.iter().sum::<f64>() / full.len() as f64;
            full.iter().map(|v| C32::new((v - middle) as f32, 0.0)).collect()
        }
        Kind::Dbpsk | Kind::Dqpsk | Kind::D8psk => (0..wave.len())
            .filter_map(|i| at(&wave, i as f64 - sps).map(|b| wave[i] * b.conj() / b.norm().max(1e-20)))
            .collect(),
        _ => wave,
    }
}

/// Shifts `offset` to 0, keeps ±`width` / 2 and thins out to `want` samples per second or more.
fn select(x: &[C32], offset: f64, width: f64, want: f64) -> (Vec<C32>, f64) {
    // the same filter as for the plots, so the eye shows the same signal
    let taps = lowpass_taps((5.5 * RATE / (0.6 * width)).ceil() as usize | 1, RATE, width * 0.7);
    let step = ((RATE / want) as usize).max(1);
    let (s, c) = (-TAU * offset / RATE).sin_cos();
    let (mut re, mut im) = (1.0f64, 0.0f64);
    let shifted: Vec<C32> = x
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let y = x * C32::new(re as f32, im as f32);
            (re, im) = (re * c - im * s, re * s + im * c);
            if i % 4096 == 0 {
                let n = re.hypot(im);
                (re, im) = (re / n, im / n);
            }
            y
        })
        .collect();
    let y = shifted.windows(taps.len()).step_by(step).map(|w| w.iter().zip(&taps).fold(C32::default(), |s, (x, t)| s + x * t)).collect();
    (y, RATE / step as f64)
}

/// Means of so many samples that 16 to 32 are left per symbol.
fn thin(x: Vec<C32>, fs: f64, baud: f64) -> (Vec<C32>, f64) {
    let n = ((fs / baud / 16.0) as usize).max(1);
    if n == 1 {
        return (x, fs);
    }
    (x.chunks_exact(n).map(|c| c.iter().sum::<C32>() / n as f32).collect(), fs / n as f64)
}

/// The receive filter: with what the sender did to a symbol, it gives a pulse that is 0 at the
/// middle of all other symbols. So a perfect signal has a fully open eye, whatever its shaping.
fn receive_taps(cfg: &EyeConfig, fs: f64) -> Vec<f32> {
    let sps = fs / cfg.baud;
    if !cfg.filter {
        return vec![1.0];
    }
    if cfg.shape == Shape::Hard {
        // the mean over one symbol, with part samples at the ends
        let half = ((sps - 1.0) / 2.0).max(0.0);
        let whole = half.floor() as usize;
        let mut taps = vec![1.0; 2 * whole + 1];
        let part = (half - whole as f64) as f32;
        taps.insert(0, part);
        taps.push(part);
        let sum: f32 = taps.iter().sum();
        return taps.iter().map(|t| t / sum).collect();
    }
    let raised = |f: f64, r: f64| match f {
        f if f <= (1.0 - r) / 2.0 => 1.0,
        f if f >= (1.0 + r) / 2.0 => 0.0,
        f => 0.5 * (1.0 + (PI / r * (f - (1.0 - r) / 2.0)).cos()),
    };
    let r = cfg.rolloff.clamp(0.05, 1.0);
    // response at `f` symbol rates
    let response = |f: f64| match cfg.shape {
        Shape::RootRaised => raised(f, r).sqrt(),
        // the sender did it all: let it pass, and stop what is beside it
        Shape::Raised => {
            let beside = (f - (1.0 + r) / 2.0) / 0.3;
            0.5 * (1.0 + (PI * beside.clamp(0.0, 1.0)).cos())
        }
        // take the sender's rounding back, up to a raised cosine
        _ => {
            let hard = if f < 1e-9 { 1.0 } else { (PI * f).sin() / (PI * f) };
            let gauss = (-(f / cfg.bt.max(0.2)).powi(2) * 2f64.ln() / 2.0).exp();
            if f >= 0.75 { 0.0 } else { raised(f, 0.5) / (hard * gauss) }
        }
    };
    const SPAN: f64 = 8.0;
    const STEPS: usize = 300;
    let n = (SPAN * sps) as i64;
    let grid: Vec<(f64, f64)> = (0..STEPS).map(|k| (k as f64 + 0.5) / STEPS as f64 * 1.5).map(|f| (f, response(f))).collect();
    let taps: Vec<f64> = (-n..=n)
        .map(|i| {
            let t = i as f64 / sps;
            // the ends fade out
            let fade = (PI * t / SPAN / 2.0).cos().powi(2);
            fade * grid.iter().map(|(f, a)| a * (TAU * f * t).cos()).sum::<f64>()
        })
        .collect();
    let sum: f64 = taps.iter().sum();
    taps.iter().map(|t| (t / sum) as f32).collect()
}

fn filter(x: &[C32], taps: &[f32]) -> Vec<C32> {
    x.windows(taps.len()).map(|w| w.iter().zip(taps).fold(C32::default(), |s, (x, t)| s + x * t)).collect()
}

/// Sum of the values up to `reach` away, for each.
fn running_sum(x: &[C32], reach: usize) -> Vec<C32> {
    let mut sums = Vec::with_capacity(x.len() + 1);
    let mut s = (0.0f64, 0.0f64);
    sums.push(s);
    for v in x {
        s = (s.0 + v.re as f64, s.1 + v.im as f64);
        sums.push(s);
    }
    (0..x.len())
        .map(|i| {
            let (a, b) = (sums[i.saturating_sub(reach)], sums[(i + reach + 1).min(x.len())]);
            C32::new((b.0 - a.0) as f32, (b.1 - a.1) as f32)
        })
        .collect()
}

/// Value between samples: a cubic through four. None outside.
fn at(x: &[C32], t: f64) -> Option<C32> {
    let i = t.floor();
    if i < 0.0 || i as usize + 1 >= x.len() {
        return None;
    }
    let (f, i) = ((t - i) as f32, i as usize);
    let (a, b, c, d) = (x[i.saturating_sub(1)], x[i], x[i + 1], x[(i + 2).min(x.len() - 1)]);
    let (k1, k2, k3) = ((c - a) * 0.5, a - b * 2.5 + c * 2.0 - d * 0.5, (d - a) * 0.5 + (b - c) * 1.5);
    Some(b + (k1 + (k2 + k3 * f) * f) * f)
}

/// Frequency of the carrier over time: (seconds, Hz), a straight line from one to the next.
struct Path(Vec<(f64, f64)>);

impl Path {
    fn ends(&self) -> (f64, f64) {
        (self.0[0].1, self.0[self.0.len() - 1].1)
    }
    fn moved(&self, by: f64) -> Path {
        Path(self.0.iter().map(|&(t, f)| (t, f + by)).collect())
    }
    /// The best straight line through it, made steeper by `more` Hz/s.
    fn straight(&self, more: f64) -> Path {
        let n = self.0.len() as f64;
        let (t0, f0) = self.0.iter().fold((0.0, 0.0), |m, k| (m.0 + k.0 / n, m.1 + k.1 / n));
        let (a, b) = self.0.iter().fold((0.0, 0.0), |m, k| (m.0 + (k.0 - t0) * (k.1 - f0), m.1 + (k.0 - t0).powi(2)));
        Path(self.0.iter().map(|k| (k.0, f0 + (if b > 0.0 { a / b } else { 0.0 } + more) * (k.0 - t0))).collect())
    }
    fn remove(&self, z: &[C32], fs: f64) -> Vec<C32> {
        let (mut k, mut turns) = (0, 0.0f64);
        z.iter()
            .enumerate()
            .map(|(i, v)| {
                let t = i as f64 / fs;
                while k + 1 < self.0.len() && self.0[k + 1].0 <= t {
                    k += 1;
                }
                let (t0, f0) = self.0[k];
                let f = match self.0.get(k + 1) {
                    Some(&(t1, f1)) if t > t0 => f0 + (f1 - f0) * (t - t0) / (t1 - t0),
                    _ => f0,
                };
                let (s, c) = (-TAU * turns).sin_cos();
                turns = (turns + f / fs).fract();
                v * C32::new(c as f32, s as f32)
            })
            .collect()
    }
}

/// Finds the carrier. A PSK with `m` phases has none, but its m-th power does, at m times the
/// frequency: m times any of the phases is the same phase. (Levels and small phase steps: m = 1.)
fn carrier(z: &[C32], fs: f64, baud: f64, m: f64, stretch: f64) -> Path {
    // the amplitude stays as it is: its m-th power would let the noise peaks win
    let y: Vec<C32> = z.iter().map(|v| if m == 1.0 { *v } else { C32::from_polar(v.norm(), (v.arg() as f64 * m).rem_euclid(TAU) as f32) }).collect();
    // stretches of so many symbols, half overlapping
    let len = ((stretch / baud * fs) as usize).min(y.len());
    let hop = (len / 2).max(1);
    let starts: Vec<usize> = (0..=y.len() - len).step_by(hop).collect();
    let size = (2 * len).next_power_of_two();
    let fft = FftPlanner::new().plan_fft_forward(size);
    let seconds = len as f64 / fs;
    let bin = fs / size as f64;
    // drifts tried, over the whole block: a line that moves more than this per step is smeared
    let unit = 2.0 / (seconds * seconds);
    let mid = y.len() as f64 / 2.0 / fs;
    let spectra = |drift: f64| -> Vec<Vec<f32>> {
        starts
            .iter()
            .map(|&a| {
                let mut buf = vec![C32::default(); size];
                for (i, (o, v)) in buf.iter_mut().zip(&y[a..a + len]).enumerate() {
                    let t = (a + i) as f64 / fs - mid;
                    let (s, c) = (-TAU * (drift * t * t / 2.0).fract()).sin_cos();
                    let w = 0.5 - 0.5 * (TAU * (i as f64 + 0.5) / len as f64).cos();
                    *o = v * C32::new((c * w) as f32, (s * w) as f32);
                }
                fft.process(&mut buf);
                buf.iter().map(|v| v.norm_sqr()).collect()
            })
            .collect()
    };
    let reach = (size / 2 - 2) as i64;
    let mut best = (f32::MIN, 0.0, 0i64, Vec::new());
    for d in -24..=24 {
        let drift = d as f64 * unit;
        let s = spectra(drift);
        let sum = |i: i64| s.iter().map(|p| p[i.rem_euclid(size as i64) as usize]).sum::<f32>();
        for i in -reach..=reach {
            let v = sum(i);
            if v > best.0 {
                best = (v, drift, i, Vec::new());
            }
        }
        if best.1 == drift && best.3.is_empty() {
            best.3 = s;
        }
    }
    let (_, drift, top, s) = best;
    // What is not a steady drift: the best way through the stretches near that line. A step to
    // another bin costs something, so that noise doesn't pull it about.
    const NEAR_BINS: i64 = 12;
    let width = (2 * NEAR_BINS + 1) as usize;
    let level = s.iter().map(|p| p[top.rem_euclid(size as i64) as usize]).sum::<f32>() / s.len() as f32;
    let get = |p: &Vec<f32>, j: i64| p[(top + j).rem_euclid(size as i64) as usize] / level.max(1e-30);
    let mut score: Vec<f32> = (0..width).map(|j| get(&s[0], j as i64 - NEAR_BINS)).collect();
    let mut from: Vec<Vec<usize>> = Vec::new();
    for p in &s[1..] {
        let (mut next, mut came) = (vec![0.0; width], vec![0; width]);
        for j in 0..width {
            let (k, v) = (j.saturating_sub(3)..=(j + 3).min(width - 1))
                .map(|k| (k, score[k] - 0.05 * (k as f32 - j as f32).powi(2)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            (next[j], came[j]) = (v + get(p, j as i64 - NEAR_BINS), k);
        }
        score = next;
        from.push(came);
    }
    let mut j = (0..width).max_by(|&a, &b| score[a].total_cmp(&score[b])).unwrap();
    let mut knots = Vec::new();
    for (n, p) in s.iter().enumerate().rev() {
        // the top lies between bins
        let l = |d: i64| p[(top + j as i64 - NEAR_BINS + d).rem_euclid(size as i64) as usize].max(1e-30).ln() as f64;
        let (a, b, c) = (l(-1), l(0), l(1));
        let curve = a - 2.0 * b + c;
        let part = if curve < 0.0 { (0.5 * (a - c) / curve).clamp(-0.5, 0.5) } else { 0.0 };
        let t = (starts[n] as f64 + len as f64 / 2.0) / fs;
        let f = (top as f64 + j as f64 - NEAR_BINS as f64 + part) * bin + drift * (t - mid);
        knots.push((t, f / m));
        if n > 0 {
            j = from[n - 1][j];
        }
    }
    knots.reverse();
    // on to the ends of the block with the common drift
    let (a, b) = (knots[0], knots[knots.len() - 1]);
    let end = z.len() as f64 / fs;
    if a.0 > 0.0 {
        knots.insert(0, (0.0, a.1 - drift / m * a.0));
    }
    if end > b.0 {
        knots.push((end, b.1 + drift / m * (end - b.0)));
    }
    Path(knots)
}

/// Where the symbols are: `first + k × step` samples, for `k < n`.
#[derive(Clone, Copy)]
struct Clock {
    first: f64,
    step: f64,
    n: usize,
}

/// Finds the symbol instants: the ones at which the values stand apart best.
fn clock(wave: &[C32], sps: f64, cfg: &EyeConfig) -> Option<(Clock, Fit)> {
    // the newest symbols, up to the number wanted. One is kept free, to shift the instants
    if (wave.len() as f64) < (MIN_SYMBOLS + 2) as f64 * sps {
        return None;
    }
    let place = |step: f64, phase: f64| {
        let room = (wave.len() - 1) as f64 / step;
        let n = ((room - 1.0) as usize).min(cfg.symbols);
        Clock { first: (wave.len() - 1) as f64 - (n as f64 - phase) * step, step, n }
    };
    let try_it = |c: Clock| -> Option<(Clock, Fit)> {
        let v: Option<Vec<C32>> = (0..c.n).map(|k| at(wave, c.first + k as f64 * c.step)).collect();
        let v = v.filter(|v| v.len() >= MIN_SYMBOLS)?;
        Some((c, if let Some(m) = cfg.kind.phases() { fit_phases(&v, m) } else { fit_levels(&v, cfg.kind) }))
    };
    let better = |a: Option<(Clock, Fit)>, b: Option<(Clock, Fit)>| match (a, b) {
        (Some(a), Some(b)) => Some(if b.1.quality > a.1.quality { b } else { a }),
        (a, b) => a.or(b),
    };
    // The rate: whatever changes from symbol to symbol changes in step with it, so the strength
    // of the changes has a line there. The given rate is tried as well.
    let change: Vec<f64> = wave.windows(2).map(|w| (w[1] - w[0]).norm_sqr() as f64).collect();
    let mean = change.iter().sum::<f64>() / change.len() as f64;
    let count = wave.len() as f64 / sps;
    let steps = (RATE_SEARCH * count * 4.0).ceil() as i64;
    let line = |rate: f64| {
        let (s, c) = (TAU * rate / sps).sin_cos();
        let (mut re, mut im, mut a, mut b) = (1.0f64, 0.0f64, 0.0, 0.0);
        for v in &change {
            (a, b) = (a + (v - mean) * re, b + (v - mean) * im);
            (re, im) = (re * c - im * s, re * s + im * c);
        }
        a.hypot(b)
    };
    let strength: Vec<(f64, f64)> = (-steps..=steps).map(|i| 1.0 + i as f64 / (4.0 * count)).map(|r| (r, line(r))).collect();
    let top = strength.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(1.0, |t| t.0);
    let mut best = None;
    for rate in [1.0, top] {
        for i in 0..16 {
            best = better(best, try_it(place(sps / rate, i as f64 / 16.0)));
        }
    }
    // then finer: both ends of the row of symbols move on their own, which also changes the rate
    let mut unit = sps / 16.0;
    for _ in 0..5 {
        let (c, _) = best.as_ref()?;
        let c = *c;
        for (a, b) in [(-1.0, -1.0), (-1.0, 0.0), (-1.0, 1.0), (0.0, -1.0), (0.0, 1.0), (1.0, -1.0), (1.0, 0.0), (1.0, 1.0)] {
            let moved = Clock { first: c.first + a * unit, step: c.step + (b - a) * unit / (c.n - 1) as f64, n: c.n };
            best = better(best, try_it(moved));
        }
        if best.as_ref()?.0.first == c.first && best.as_ref()?.0.step == c.step {
            unit /= 2.0;
        }
    }
    best
}

/// Sum over the neighbours of each value, without itself.
fn neighbours(x: &[f64]) -> Vec<f64> {
    (0..x.len())
        .map(|i| x[i.saturating_sub(NEAR)..(i + NEAR + 1).min(x.len())].iter().sum::<f64>() - x[i])
        .collect()
}

/// Sorts values into equally spaced levels, whose middle (FSK, PM) or strength (ASK) may drift.
fn fit_levels(v: &[C32], kind: Kind) -> Fit {
    let (n, count) = (v.len(), kind.levels());
    let y: Vec<f64> = v.iter().map(|v| v.re as f64).collect();
    let t: Vec<f64> = (0..n).map(|k| k as f64 / (n - 1) as f64 - 0.5).collect();
    // First with a steady drift. If the levels are `d` apart, all values fall on the same point
    // of a circle with circumference `d`. Try drifts and distances until they do.
    let spread = |y: &[f64]| {
        let m = y.iter().sum::<f64>() / n as f64;
        (y.iter().map(|v| (v - m).powi(2)).sum::<f64>() / n as f64).sqrt()
    };
    let all = spread(&y).max(1e-12);
    // distances that go with a spread of 1, for symbols that are not quite equally frequent
    let (lo, hi) = if count == 2 { (1.5, 3.6) } else { (0.6, 1.5) };
    let mut best = (f64::MIN, 0.0, 1.0, 0.0);
    for i in -16i32..=16 {
        let slope = i as f64 * all / 4.0;
        let flat: Vec<f64> = y.iter().zip(&t).map(|(y, t)| y - slope * t).collect();
        let s = spread(&flat).max(1e-12);
        for j in 0..16 {
            let d = s * lo * (hi / lo as f64).powf(j as f64 / 15.0);
            let (a, b) = flat.iter().fold((0.0, 0.0), |m, y| {
                let (s, c) = (TAU * y / d).sin_cos();
                (m.0 + c, m.1 + s)
            });
            // a small bonus for the narrower spread: a slope of one level per symbol fits as well
            let score = a.hypot(b) / n as f64 - 0.05 * s / all;
            if score > best.0 {
                best = (score, slope, d, b.atan2(a) / TAU * d);
            }
        }
    }
    let (_, slope, mut d, base) = best;
    let mut shift: Vec<f64> = t.iter().map(|t| slope * t).collect();
    let mut gain = vec![1.0; n];
    // which of the levels on that circle are the used ones: those that hold the most
    let index = |y: f64, d: f64, base: f64| ((y - base) / d).round() as i64;
    let at: Vec<i64> = y.iter().zip(&shift).map(|(y, s)| index(y - s, d, base)).collect();
    let (first, last) = (*at.iter().min().unwrap(), *at.iter().max().unwrap());
    let low = (first..=last).max_by_key(|&l| (at.iter().filter(|&&a| a >= l && a < l + count as i64).count(), -l)).unwrap();
    let mut zero = base + low as f64 * d;
    let mut class: Vec<usize> = at.iter().map(|a| (a - low).clamp(0, count as i64 - 1) as usize).collect();
    let mut values = y.clone();
    for _ in 0..6 {
        // the levels: a straight line through (class, value)
        for ((o, y), (s, g)) in values.iter_mut().zip(&y).zip(shift.iter().zip(&gain)) {
            *o = (y - s) / g;
        }
        let (mc, mv) = (class.iter().sum::<usize>() as f64 / n as f64, values.iter().sum::<f64>() / n as f64);
        let (a, b) = class.iter().zip(&values).fold((0.0, 0.0), |m, (&c, v)| (m.0 + (c as f64 - mc) * (v - mv), m.1 + (c as f64 - mc).powi(2)));
        if b > 0.0 && a > 0.0 {
            d = a / b;
        }
        zero = mv - mc * d;
        let ideal: Vec<f64> = class.iter().map(|&c| zero + c as f64 * d).collect();
        // the drift: what the neighbours are off
        if kind.ask() {
            let (a, b): (Vec<f64>, Vec<f64>) = y.iter().zip(&ideal).map(|(y, l)| (y * l, l * l)).unzip();
            let floor = 0.05 * b.iter().sum::<f64>() / n as f64;
            gain = neighbours(&a).iter().zip(neighbours(&b)).map(|(a, b)| if b > floor { (a / b).max(0.05) } else { 1.0 }).collect();
            shift.fill(0.0);
        } else {
            let off: Vec<f64> = y.iter().zip(&ideal).map(|(y, l)| y - l).collect();
            let (a, b) = (neighbours(&off), neighbours(&vec![1.0; n]));
            // off to one side at the ends, where the neighbours are all on the other: take their slope
            let tilt = neighbours(&(0..n).map(|k| k as f64).collect::<Vec<_>>());
            shift = (0..n).map(|k| a[k] / b[k] + slope / (n - 1) as f64 * (k as f64 - tilt[k] / b[k])).collect();
        }
        for (k, c) in class.iter_mut().enumerate() {
            let v = (y[k] - shift[k]) / gain[k];
            *c = ((v - zero) / d).round().clamp(0.0, count as f64 - 1.0) as usize;
        }
    }
    for ((o, y), (s, g)) in values.iter_mut().zip(&y).zip(shift.iter().zip(&gain)) {
        *o = (y - s) / g;
    }
    // FSK and PM: 0 is the middle of the levels, and the drift holds the rest
    if !kind.ask() {
        let middle = zero + d * (count - 1) as f64 / 2.0;
        shift.iter_mut().for_each(|s| *s += middle);
        values.iter_mut().for_each(|v| *v -= middle);
        zero -= middle;
    }
    let levels: Vec<f64> = (0..count).map(|c| zero + c as f64 * d).collect();
    let noise = values.iter().zip(&class).map(|(v, &c)| (v - levels[c]).powi(2)).sum::<f64>() / n as f64;
    let quality = d / (2.0 * noise.sqrt()).max(1e-9 * d);
    // Noise can be sorted into levels too, the better the fewer symbols there are. This is more
    // than the best of 60 tries with noise (tests, noise_table)
    let enough = if count == 2 { 1.8 + 38.0 / n as f64 } else { 1.8 + 60.0 / n as f64 };
    // One odd symbol far from all others is not a level: a time signal leaves out one pulse a
    // minute, which stands out more than the symbols do. So the second most used level counts.
    let mut share: Vec<f64> = (0..count).map(|c| class.iter().filter(|&&k| k == c).count() as f64 / n as f64).collect();
    share.sort_by(|a, b| b.total_cmp(a));
    let used = share[1] >= LEAST_SHARE && share[count - 1] > 0.0;
    Fit {
        quality: quality * (share[1] / LEAST_SHARE).powi(2).min(1.0),
        score: quality,
        // phase steps of more than ±90° leave no carrier to measure from: that is noise turning
        found: used && quality > enough && !(matches!(kind, Kind::Pm2 | Kind::Pm4) && d * (count - 1) as f64 > 190.0),
        shift,
        gain,
        turn: Vec::new(),
        values: values.iter().map(|&v| C32::new(v as f32, 0.0)).collect(),
        class,
        levels,
        noise,
    }
}

/// Share of the symbols that a level must have to count as one.
const LEAST_SHARE: f64 = 0.12;

/// Phase `c` out of `m`. Turned so that four and eight lie beside the axes: their eyes then have
/// two and four levels.
pub fn point(c: usize, m: usize) -> C32 {
    let half = if m > 2 { 0.5 } else { 0.0 };
    C32::from_polar(1.0, ((c as f64 + half) / m as f64 * TAU) as f32)
}

/// Takes the slowly turning carrier phase out, as the neighbours show it, and sorts into `m`
/// phases. Which of them is 0° can't be told from the signal.
fn fit_phases(v: &[C32], m: usize) -> Fit {
    let (n, mf) = (v.len(), m as f64);
    let (re, im): (Vec<f64>, Vec<f64>) = v.iter().map(|v| {
        let (s, c) = (v.arg() as f64 * mf).sin_cos();
        (v.norm() as f64 * c, v.norm() as f64 * s)
    }).unzip();
    let (a, b) = (neighbours(&re), neighbours(&im));
    let size: Vec<f64> = v.iter().map(|v| v.norm() as f64).collect();
    let total = size.iter().sum::<f64>();
    // Each symbol's m-th power against that of its neighbours: 1 for a perfect signal. Noise gives
    // about 0, but the best of many symbol instants a little more (tests, noise_table)
    let agree = (0..n).map(|k| (re[k] * a[k] + im[k] * b[k]) / a[k].hypot(b[k]).max(1e-30)).sum::<f64>() / total.max(1e-30);
    let start = if m > 2 { PI } else { 0.0 };
    let mut turn: Vec<f64> = Vec::with_capacity(n);
    for k in 0..n {
        // known up to 1 / m of a turn: the one next to the last
        let t = (b[k].atan2(a[k]) - start) / mf;
        let last = turn.last().copied().unwrap_or(t);
        turn.push(t + ((last - t) / (TAU / mf)).round() * TAU / mf);
    }
    let ones = neighbours(&vec![1.0; n]);
    let gain: Vec<f64> = neighbours(&size).iter().zip(&ones).map(|(s, o)| (s / o).max(1e-20)).collect();
    let values: Vec<C32> = (0..n)
        .map(|k| {
            let (s, c) = (-turn[k]).sin_cos();
            v[k] * C32::new(c as f32, s as f32) / gain[k] as f32
        })
        .collect();
    let class: Vec<usize> = values
        .iter()
        .map(|v| {
            let half = if m > 2 { 0.5 } else { 0.0 };
            (v.arg() as f64 / TAU * mf - half).round().rem_euclid(mf) as usize % m
        })
        .collect();
    let noise = values.iter().zip(&class).map(|(v, &c)| (v - point(c, m)).norm_sqr() as f64).sum::<f64>() / n as f64;
    Fit {
        quality: 1.0 / noise.sqrt().max(1e-9),
        score: agree,
        found: agree > 0.28 + 11.0 / n as f64,
        shift: Vec::new(),
        gain,
        turn,
        values,
        class,
        levels: Vec::new(),
        noise,
    }
}

#[cfg(test)]
mod tests;
