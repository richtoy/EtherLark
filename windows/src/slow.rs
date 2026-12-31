//! SLOW mode: signals that take a second or a minute for one symbol.
//!
//! ```text
//! IQ ──▶ shift (f64) ──▶ filter and decimate ──▶ history at 375 S/s, up to 2 hours
//!                                                  ├▶ long FFTs ─▶ waterfall rows
//!                                                  ├▶ FFT peak around the filter ─▶ line: frequency, drift
//!                                                  ├▶ newest symbols ─▶ eye pattern ([`eye`], on a thread of its own)
//!                                                  └▶ drift removed ─▶ narrow filter ─▶ phase, frequency, level
//! ```
//!
//! Everything after the history can be worked out again from it. So a change of resolution, span
//! or filter also applies to what was received before: no need to wait for the signal to repeat.
//!
//! Three kinds of frequency occur here, all in Hz from the tuned one:
//! *raw* is what the history holds; *true* is raw less the receiver's own error (`bias`); the
//! settings and the status hold true ones.

pub mod eye;

use crate::dsp::C32;
use crate::dsp::filters::lowpass_taps;
use crate::dsp::resampler::Channelizer;
use rustfft::{Fft, FftPlanner};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Samples per second of the history. ±150 Hz of it is clean.
pub const RATE: f64 = 375.0;
pub const HALF_BAND: f64 = 150.0;
const HISTORY: usize = (2.0 * 3600.0 * RATE) as usize;
/// Waterfall size.
pub const ROWS: usize = 360;
pub const COLUMNS: usize = 640;
/// Points of the phase plot kept at most, and handed to the UI.
const POINTS: usize = 40_000;
const SHOWN: usize = 1500;
/// A line must stand this far above the noise to be measured or followed.
const MIN_SNR_DB: f32 = 14.0;
/// Drifts tried when looking for the line, in steps of 2 / (measuring time)², either way.
const DRIFTS: i32 = 8;
/// Time per block for catching up after a change of settings.
const BUDGET: Duration = Duration::from_millis(8);

pub const SPANS: [f64; 9] = [300.0, 100.0, 50.0, 20.0, 10.0, 5.0, 2.0, 1.0, 0.5];
pub const RESOLUTIONS: [f64; 9] = [1.0, 0.5, 0.2, 0.1, 0.05, 0.02, 0.01, 0.005, 0.002];
pub const WIDTHS: [f64; 9] = [50.0, 20.0, 10.0, 5.0, 2.0, 1.0, 0.5, 0.2, 0.1];
pub const TRACK_TIMES: [f64; 6] = [5.0, 10.0, 30.0, 60.0, 120.0, 300.0];
pub const PLOT_TIMES: [f64; 6] = [60.0, 300.0, 900.0, 1800.0, 3600.0, 7200.0];

/// Known slow signals: name, frequency, what is there.
pub const PRESETS: [(&str, u64, &str); 6] = [
    ("DCF77", 77_500, "German time signal: a steady carrier, one amplitude symbol per second. Good for a first try"),
    ("MSF", 60_000, "British time signal, one amplitude symbol per second"),
    ("WSPR 80 m", 3_570_100, "Amateur beacons: four tones 1.46 Hz apart, two minutes long, within 100 Hz of here"),
    ("WSPR 40 m", 7_040_100, "Amateur beacons: four tones 1.46 Hz apart, two minutes long, within 100 Hz of here"),
    ("WSPR 30 m", 10_140_200, "Amateur beacons: four tones 1.46 Hz apart, two minutes long, within 100 Hz of here"),
    ("QRSS 30 m", 10_140_000, "Amateur beacons with very slow Morse, within 100 Hz of here"),
];

/// Settings of the mode; also what the engine needs to know.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlowConfig {
    /// middle of the ±150 Hz that are kept, Hz
    pub freq: u64,
    /// waterfall: width, and resolution (0 = automatic)
    pub span: f64,
    pub resolution: f64,
    /// the filter: centre (true, from `freq`) and full width
    pub offset: f64,
    pub width: f64,
    /// follow the drift of the strongest line within ±capture of the filter's centre
    pub track: bool,
    pub track_s: f64,
    pub capture: f64,
    /// how much too high the receiver reads, parts per million
    pub error_ppm: f64,
    pub plot_s: f64,
    /// phase as one line instead of folded into ±180°
    pub unwrap: bool,
    /// plots shown: phase, frequency, level
    pub plots: [bool; 3],
    pub eye: eye::EyeConfig,
}

impl Default for SlowConfig {
    fn default() -> Self {
        Self {
            freq: 77_500,
            span: 20.0,
            resolution: 0.0,
            offset: 0.0,
            width: 1.0,
            track: false,
            track_s: 30.0,
            capture: 5.0,
            error_ppm: 0.0,
            plot_s: 300.0,
            unwrap: true,
            plots: [true; 3],
            eye: Default::default(),
        }
    }
}

impl SlowConfig {
    /// Resolution in use, Hz.
    pub fn res(&self) -> f64 {
        if self.resolution > 0.0 {
            return self.resolution;
        }
        let want = self.span / 200.0;
        RESOLUTIONS.into_iter().find(|&r| r <= want * 1.01).unwrap_or(RESOLUTIONS[RESOLUTIONS.len() - 1])
    }
    /// Seconds of signal in one waterfall row, and between rows.
    pub fn row_time(&self) -> (f64, f64) {
        let t = 1.5 / self.res(); // a Hann window blurs to 1.5 / length
        (t, (t / 8.0).max(0.25))
    }
    /// Length of the phase plot: narrower filters give fewer points, so they can show more.
    pub fn plot_time(&self) -> f64 {
        self.plot_s.min(POINTS as f64 / (4.0 * self.width))
    }
}

pub struct Row {
    /// end of the row's stretch of signal, seconds of history
    pub at: f64,
    /// level per column over the span, dBFS
    pub db: Vec<f32>,
}

/// The strongest line near the filter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Line {
    pub offset: f64,
    pub level_db: f32,
    pub snr_db: f32,
    /// Hz per minute, once there is enough to tell
    pub drift: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub at: f64,
    /// degrees, not folded
    pub phase: f64,
    /// true frequency from the tuned one
    pub offset: f64,
    pub db: f32,
}

/// Engine → UI snapshot.
#[derive(Clone, Default)]
pub struct SlowStatus {
    pub serial: u64,
    /// seconds received
    pub now: f64,
    /// oldest first; the span and centre they were made for
    pub rows: VecDeque<Arc<Row>>,
    pub span: f64,
    pub line: Option<Line>,
    pub points: Vec<Point>,
    /// phase left after taking out a steady frequency error, degrees rms
    pub phase_rms: Option<f64>,
    /// the last eye pattern, once there is one for these settings
    pub eye: Option<Arc<eye::Eye>>,
    /// still catching up after a change of settings
    pub busy: bool,
}

/// One measurement of the line: the middle of its stretch of signal, raw frequency.
#[derive(Clone, Copy)]
struct Fix {
    at: f64,
    freq: f64,
    level_db: f32,
    snr_db: f32,
}

/// Where the frequency that is taken out passes through: sample, raw frequency, phase (turns).
#[derive(Clone, Copy)]
struct Knot {
    at: f64,
    freq: f64,
    turns: f64,
}

pub struct Receiver {
    cfg: SlowConfig,
    /// input rate and tuned frequency; another one starts afresh
    key: (u32, u64),
    /// receiver error taken out in the shift; later changes of the setting are `bias`
    shift_ppm: f64,
    osc: (f64, f64),
    shifted: Vec<C32>,
    channel: Channelizer,
    /// samples `first..first + hist.len()` since the start
    hist: Vec<C32>,
    first: usize,
    planner: FftPlanner<f32>,

    rows: VecDeque<Arc<Row>>,
    /// end of the next waterfall row, and of the next measurement of the line
    next_row: usize,
    next_fix: usize,
    fixes: VecDeque<Fix>,
    /// the drift (in steps) that fitted the last one, if it was a line
    drift: Option<i32>,

    knots: Vec<Knot>,
    /// history without the drift, from sample `flat_first` on
    flat: Vec<C32>,
    flat_first: usize,
    taps: Vec<f32>,
    step: usize,
    /// middle of the next point
    next_point: usize,
    points: VecDeque<(usize, C32)>,

    eye: Option<Arc<eye::Eye>>,
    eye_job: Option<EyeJob>,
    /// what the last one was made for and of (end of the signal), and when to make the next
    eye_made: Option<(EyeKey, usize)>,
    eye_due: Instant,

    published: Instant,
    serial: u64,
}

/// Settings an eye pattern depends on: its own, and centre (raw) and width of the filter.
type EyeKey = (eye::EyeConfig, f64, f64);

/// An eye pattern being worked out. It can take a second, which the receiver can't wait.
struct EyeJob {
    key: EyeKey,
    begin: Instant,
    thread: std::thread::JoinHandle<eye::Eye>,
}

impl Receiver {
    pub fn new(rate: u32, cfg: SlowConfig) -> Self {
        let mut r = Self {
            key: (rate, cfg.freq),
            shift_ppm: cfg.error_ppm,
            osc: (1.0, 0.0),
            shifted: Vec::new(),
            channel: Channelizer::new(rate as f64, RATE, HALF_BAND),
            hist: Vec::new(),
            first: 0,
            planner: FftPlanner::new(),
            rows: VecDeque::new(),
            next_row: 0,
            next_fix: 0,
            fixes: VecDeque::new(),
            drift: None,
            knots: Vec::new(),
            flat: Vec::new(),
            flat_first: 0,
            taps: Vec::new(),
            step: 1,
            next_point: 0,
            points: VecDeque::new(),
            eye: None,
            eye_job: None,
            eye_made: None,
            eye_due: Instant::now(),
            published: Instant::now() - Duration::from_secs(1),
            serial: 0,
            cfg,
        };
        r.restart_rows();
        r.restart_line();
        r
    }

    fn end(&self) -> usize {
        self.first + self.hist.len()
    }

    /// raw − true, Hz.
    fn bias(&self) -> f64 {
        (self.cfg.error_ppm - self.shift_ppm) * 1e-6 * self.cfg.freq as f64
    }

    /// Takes over new settings, and works out again what depends on them.
    pub fn set(&mut self, cfg: &SlowConfig) {
        if *cfg == self.cfg {
            return;
        }
        let old = std::mem::replace(&mut self.cfg, cfg.clone());
        if cfg.freq != old.freq || self.bias().abs() > 20.0 {
            *self = Self::new(self.key.0, cfg.clone());
            return;
        }
        let shift = cfg.error_ppm != old.error_ppm;
        if shift || (cfg.span, cfg.res()) != (old.span, old.res()) {
            self.restart_rows();
        }
        if shift || (cfg.offset, cfg.track_s, cfg.capture) != (old.offset, old.track_s, old.capture) {
            self.restart_line();
        } else if (cfg.width, cfg.track, cfg.plot_s) != (old.width, old.track, old.plot_s) {
            self.restart_points();
        }
    }

    fn restart_rows(&mut self) {
        self.rows.clear();
        let hop = self.hop();
        self.next_row = self.first.max(self.end().saturating_sub(ROWS * hop)) + hop;
    }

    fn hop(&self) -> usize {
        (self.cfg.row_time().1 * RATE).round() as usize
    }

    fn restart_line(&mut self) {
        self.fixes.clear();
        self.drift = None;
        // as far back as the plot goes, and one measurement more
        let back = ((self.cfg.plot_time() + 2.0 * self.cfg.track_s) * RATE) as usize;
        self.next_fix = self.first.max(self.end().saturating_sub(back)) + (self.cfg.track_s * RATE) as usize;
        self.restart_points();
    }

    fn restart_points(&mut self) {
        let width = self.cfg.width;
        // 6 dB down at ±0.7 × width, stops at ±width (a Blackman window's length for that)
        let taps = lowpass_taps((5.5 * RATE / (0.6 * width)).ceil() as usize | 1, RATE, width * 0.7);
        self.step = ((RATE / (4.0 * width)) as usize).max(1);
        let back = (self.cfg.plot_time() * RATE) as usize + taps.len() / 2;
        self.flat_first = self.first.max(self.end().saturating_sub(back + taps.len()));
        self.next_point = self.flat_first + taps.len() / 2;
        self.taps = taps;
        self.flat.clear();
        self.points.clear();
        self.knots.clear();
        if self.cfg.track {
            let fixes: Vec<Fix> = self.fixes.iter().copied().collect();
            fixes.into_iter().for_each(|f| self.add_knot(f));
        } else {
            self.knots.push(Knot { at: self.flat_first as f64, freq: self.cfg.offset + self.bias(), turns: 0.0 });
        }
    }

    fn add_knot(&mut self, f: Fix) {
        if f.snr_db < MIN_SNR_DB {
            return;
        }
        let turns = self.knots.last().map_or(0.0, |k| k.turns + (k.freq + f.freq) / 2.0 * (f.at - k.at) / RATE);
        self.knots.push(Knot { at: f.at, freq: f.freq, turns });
    }

    /// Frequency (raw) and phase (turns) taken out at a sample; `k` remembers the place in the list.
    fn removed(&self, at: f64, k: &mut usize) -> (f64, f64) {
        while *k + 1 < self.knots.len() && self.knots[*k + 1].at <= at {
            *k += 1;
        }
        let a = self.knots[*k];
        let t = at - a.at;
        // before the first and after the last knot: that knot's frequency
        let slope = match self.knots.get(*k + 1) {
            Some(b) if t > 0.0 => (b.freq - a.freq) / (b.at - a.at),
            _ => 0.0,
        };
        (a.freq + slope * t, a.turns + (a.freq + slope * t / 2.0) * t / RATE)
    }

    /// Takes a block of IQ around `center` (Hz). Returns a snapshot four times a second.
    pub fn process(&mut self, iq: &[C32], rate: u32, center: f64) -> Option<SlowStatus> {
        if self.key != (rate, self.cfg.freq) {
            *self = Self::new(rate, self.cfg.clone());
        }
        // the app's usual mixer counts in f32: over hours that is a drift of its own
        let shift = self.cfg.freq as f64 * (1.0 + self.shift_ppm * 1e-6) - center;
        let (s, c) = (-TAU * shift / rate as f64).sin_cos();
        let (mut re, mut im) = self.osc;
        self.shifted.clear();
        self.shifted.extend(iq.iter().map(|x| {
            let y = x * C32::new(re as f32, im as f32);
            (re, im) = (re * c - im * s, re * s + im * c);
            y
        }));
        let n = re.hypot(im);
        self.osc = (re / n, im / n);
        self.channel.process(&self.shifted, &mut self.hist);
        if self.hist.len() > HISTORY + HISTORY / 20 {
            let drop = self.hist.len() - HISTORY;
            self.hist.drain(..drop);
            self.first += drop;
        }
        let begin = Instant::now();
        let mut busy = false;
        while self.row() | self.fix() {
            if begin.elapsed() > BUDGET {
                busy = true;
                break;
            }
        }
        self.advance_points();
        self.advance_eye();
        if self.published.elapsed() < Duration::from_millis(250) && !cfg!(test) {
            return None;
        }
        self.published = Instant::now();
        Some(self.status(busy))
    }

    /// Spectrum of samples `a..b` with a Hann window: power per bin (|amplitude|²) at `n` points.
    /// A line that drifts by `drift` Hz/s is made to stand still at its frequency in the middle.
    fn spectrum(&mut self, a: usize, b: usize, n: usize, drift: f64) -> Vec<f32> {
        let x = &self.hist[a - self.first..b - self.first];
        let len = x.len() as f64;
        let mut buf = vec![C32::default(); n];
        for (i, (o, v)) in buf.iter_mut().zip(x).enumerate() {
            *o = v * (0.5 - 0.5 * (TAU * (i as f64 + 0.5) / len).cos()) as f32;
        }
        if drift != 0.0 {
            for (i, o) in buf[..x.len()].iter_mut().enumerate() {
                let t = (i as f64 + 0.5 - len / 2.0) / RATE;
                let (s, c) = (-TAU * drift * t * t / 2.0).sin_cos();
                *o *= C32::new(c as f32, s as f32);
            }
        }
        let fft: Arc<dyn Fft<f32>> = self.planner.plan_fft_forward(n);
        fft.process(&mut buf);
        let scale = (2.0 / len).powi(2) as f32;
        buf.iter().map(|v| v.norm_sqr() * scale).collect()
    }

    /// Makes one waterfall row if its signal is there.
    fn row(&mut self) -> bool {
        let end = self.next_row;
        if end > self.end() {
            return false;
        }
        let hop = self.hop();
        self.next_row += hop;
        let len = (self.cfg.row_time().0 * RATE).round() as usize;
        // the first rows after a start use what there is: coarser, but not empty
        let from = end.saturating_sub(len).max(self.first);
        if end < from + hop.min(len) {
            return true;
        }
        let n = (len * 2).next_power_of_two();
        let p = self.spectrum(from, end, n, 0.0);
        let (bias, span) = (self.bias(), self.cfg.span);
        let bin = |f: f64| f / RATE * n as f64;
        let get = |i: i64| p[i.rem_euclid(n as i64) as usize];
        let db = (0..COLUMNS)
            .map(|x| {
                let f = |x: f64| bias + (x / COLUMNS as f64 - 0.5) * span;
                let (a, b) = (bin(f(x as f64)), bin(f(x as f64 + 1.0)));
                let v = if b - a >= 1.0 {
                    // several bins per column: the strongest, so that thin lines stay
                    (a.round() as i64..b.round() as i64).map(get).fold(0.0, f32::max)
                } else {
                    let m = (a + b) / 2.0;
                    let w = (m - m.floor()) as f32;
                    get(m.floor() as i64) * (1.0 - w) + get(m.floor() as i64 + 1) * w
                };
                10.0 * v.max(1e-20).log10()
            })
            .collect();
        self.rows.push_back(Arc::new(Row { at: end as f64 / RATE, db }));
        while self.rows.len() > ROWS {
            self.rows.pop_front();
        }
        true
    }

    /// Measures the strongest line near the filter if there is new signal for it.
    fn fix(&mut self) -> bool {
        let end = self.next_fix;
        if end > self.end() {
            return false;
        }
        let len = (self.cfg.track_s * RATE) as usize;
        self.next_fix += len / 4;
        if end < self.first + len {
            return true;
        }
        let n = (len * 4).next_power_of_two();
        let bin = n as f64 / RATE;
        let mid = (self.cfg.offset + self.bias()).clamp(-HALF_BAND, HALF_BAND);
        let reach = |r: f64| (((mid - r).max(-HALF_BAND) * bin).round() as i64)..=(((mid + r).min(HALF_BAND) * bin).round() as i64);
        // a drifting line is smeared over many bins, with no clear top: undo the drift that makes
        // the highest one. Near the last one first; all of them when nothing was found there.
        let unit = 2.0 / (len as f64 / RATE).powi(2);
        let tried = self.drift.map_or(-DRIFTS..=DRIFTS, |d| (d - 1).max(-DRIFTS)..=(d + 1).min(DRIFTS));
        let mut best = (f32::MIN, 0, 0, Vec::new());
        for d in tried {
            let p = self.spectrum(end - len, end, n, d as f64 * unit);
            let at = |i: i64| p[i.rem_euclid(n as i64) as usize];
            let peak = reach(self.cfg.capture).max_by(|&a, &b| at(a).total_cmp(&at(b))).unwrap_or(0);
            if at(peak) > best.0 {
                best = (at(peak), peak, d, p);
            }
        }
        let (_, peak, drift, p) = best;
        if p.is_empty() {
            return true;
        }
        let get = |i: i64| p[i.rem_euclid(n as i64) as usize];
        // the noise: median of a wide stretch, so that the line itself doesn't count
        let mut around: Vec<f32> = reach(self.cfg.capture.max(10.0)).map(get).collect();
        let m = around.len() / 2;
        let noise = *around.select_nth_unstable_by(m, f32::total_cmp).1;
        // the top of the line lies between bins: parabola through three
        let l = |i: i64| get(i).max(1e-30).ln() as f64;
        let (a, b, c) = (l(peak - 1), l(peak), l(peak + 1));
        let curve = a - 2.0 * b + c;
        let part = if curve < 0.0 { (0.5 * (a - c) / curve).clamp(-0.5, 0.5) } else { 0.0 };
        let fix = Fix {
            at: end as f64 - len as f64 / 2.0,
            freq: (peak as f64 + part) / bin,
            level_db: 10.0 * get(peak).max(1e-20).log10(),
            snr_db: 10.0 * (get(peak).max(1e-20) / noise.max(1e-20)).log10(),
        };
        self.drift = (fix.snr_db >= MIN_SNR_DB).then_some(drift);
        self.fixes.push_back(fix);
        let keep = (HISTORY / (len / 4)).max(8);
        while self.fixes.len() > keep {
            self.fixes.pop_front();
        }
        if self.cfg.track {
            self.add_knot(fix);
        }
        true
    }

    /// Takes the drift out of new signal and filters it.
    fn advance_points(&mut self) {
        // while following, only up to the last measurement: later ones change what comes after it
        let until = match self.knots.last() {
            None => return,
            Some(k) if self.cfg.track => (k.at as usize).min(self.end()),
            Some(_) => self.end(),
        };
        let from = self.flat_first + self.flat.len();
        let mut k = self.knots.partition_point(|k| k.at <= from as f64).saturating_sub(1);
        for i in from..until {
            let (_, turns) = self.removed(i as f64, &mut k);
            let (s, c) = (-TAU * turns.fract()).sin_cos();
            // the history may have dropped samples that were still wanted
            let x = i.checked_sub(self.first).map_or(C32::default(), |j| self.hist[j]);
            self.flat.push(x * C32::new(c as f32, s as f32));
        }
        let half = self.taps.len() / 2;
        while self.next_point + self.taps.len() - half <= self.flat_first + self.flat.len() {
            let a = self.next_point - half - self.flat_first;
            let z = self.flat[a..a + self.taps.len()].iter().zip(&self.taps).fold(C32::default(), |s, (x, t)| s + x * t);
            self.points.push_back((self.next_point, z));
            self.next_point += self.step;
        }
        let keep = (self.cfg.plot_time() * RATE) as usize / self.step + 1;
        while self.points.len() > keep {
            self.points.pop_front();
        }
        let used = self.next_point - half - self.flat_first;
        if used > 1 << 16 {
            self.flat.drain(..used);
            self.flat_first += used;
            // the points still shown need theirs, for the frequency
            let oldest = self.points.front().map_or(self.flat_first, |p| p.0) as f64;
            let k = self.knots.partition_point(|k| k.at <= oldest).saturating_sub(2);
            self.knots.drain(..k);
        }
    }

    /// Takes the eye pattern that is ready, and starts the next.
    fn advance_eye(&mut self) {
        let key: EyeKey = (self.cfg.eye, self.cfg.offset + self.bias(), self.cfg.width);
        if self.eye_made.is_some_and(|m| m.0 != key) || !key.0.on {
            (self.eye, self.eye_made) = (None, None);
        }
        if let Some(job) = self.eye_job.take_if(|j| j.thread.is_finished()) {
            let took = job.begin.elapsed();
            // settings changed meanwhile: not wanted any more
            if let (true, Ok(mut e)) = (job.key == key, job.thread.join()) {
                e.offset -= self.bias();
                self.eye = Some(Arc::new(e));
                // never more than a quarter of one processor core
                self.eye_due = Instant::now() + (took * 3).max(Duration::from_millis(700));
            }
        }
        let new = self.eye_made.is_none_or(|m| m.1 != self.end());
        if !key.0.on || self.eye_job.is_some() || !new || (self.eye.is_some() && Instant::now() < self.eye_due) {
            return;
        }
        let want = (key.0.seconds(key.2) * RATE) as usize;
        let x = self.hist[self.hist.len().saturating_sub(want)..].to_vec();
        self.eye_made = Some((key, self.end()));
        let thread = std::thread::spawn(move || eye::analyse(&x, key.1, key.2, &key.0));
        self.eye_job = Some(EyeJob { key, begin: Instant::now(), thread });
    }

    /// An eye pattern of the newest symbols, at once: for the command line.
    pub fn eye_now(&self, cfg: &eye::EyeConfig) -> eye::Eye {
        let want = (cfg.seconds(self.cfg.width) * RATE) as usize;
        let mut e = eye::analyse(&self.hist[self.hist.len().saturating_sub(want)..], self.cfg.offset + self.bias(), self.cfg.width, cfg);
        e.offset -= self.bias();
        e
    }

    fn line(&self) -> Option<Line> {
        let f = self.fixes.back().filter(|f| f.snr_db >= MIN_SNR_DB)?;
        // slope of a straight line through the last eight measurements
        let good: Vec<&Fix> = self.fixes.iter().rev().take(8).filter(|f| f.snr_db >= MIN_SNR_DB).collect();
        let drift = (good.len() >= 6).then(|| {
            let n = good.len() as f64;
            let (t, y) = (good.iter().map(|g| g.at).sum::<f64>() / n, good.iter().map(|g| g.freq).sum::<f64>() / n);
            let (a, b) = good.iter().fold((0.0, 0.0), |s, g| (s.0 + (g.at - t) * (g.freq - y), s.1 + (g.at - t).powi(2)));
            a / b * RATE * 60.0
        });
        Some(Line { offset: f.freq - self.bias(), level_db: f.level_db, snr_db: f.snr_db, drift })
    }

    /// What there is now.
    pub fn status(&mut self, busy: bool) -> SlowStatus {
        let mut turns = 0.0;
        let mut last: Option<C32> = None;
        let phase: Vec<f64> = self
            .points
            .iter()
            .map(|&(_, z)| {
                if let Some(l) = last {
                    turns += (z * l.conj()).arg() as f64 / TAU;
                } else {
                    turns = z.arg() as f64 / TAU;
                }
                last = Some(z);
                turns
            })
            .collect();
        let (n, dt, bias) = (phase.len(), self.step as f64 / RATE, self.bias());
        let every = n.div_ceil(SHOWN).max(1);
        let mut k = 0;
        // thinned out by their number since the start, so that they don't jump about
        let points = (0..n)
            .filter(|i| (self.points[*i].0 / self.step).is_multiple_of(every))
            .map(|i| {
                let (at, z) = self.points[i];
                let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
                let slope = if b > a { (phase[b] - phase[a]) / ((b - a) as f64 * dt) } else { 0.0 };
                k = k.min(self.knots.len().saturating_sub(1));
                let taken = self.removed(at as f64, &mut k).0;
                Point { at: at as f64 / RATE, phase: phase[i] * 360.0, offset: taken + slope - bias, db: 10.0 * z.norm_sqr().max(1e-20).log10() }
            })
            .collect();
        self.serial += 1;
        SlowStatus {
            serial: self.serial,
            now: self.end() as f64 / RATE,
            rows: self.rows.clone(),
            span: self.cfg.span,
            line: self.line(),
            points,
            phase_rms: (n >= 20).then(|| straightness(&phase) * 360.0),
            eye: self.eye.clone(),
            busy,
        }
    }

}

/// Distance (rms) of evenly spaced values from the best straight line through them.
fn straightness(y: &[f64]) -> f64 {
    let n = y.len() as f64;
    let (tm, ym) = ((n - 1.0) / 2.0, y.iter().sum::<f64>() / n);
    let (a, b) = y.iter().enumerate().fold((0.0, 0.0), |s, (i, v)| (s.0 + (i as f64 - tm) * (v - ym), s.1 + (i as f64 - tm).powi(2)));
    let slope = a / b;
    (y.iter().enumerate().map(|(i, v)| (v - ym - slope * (i as f64 - tm)).powi(2)).sum::<f64>() / n).sqrt()
}

/// The receiver error (ppm) that makes a line now read at `offset` show at its true frequency.
pub fn error_for(freq: u64, offset: f64, error_ppm: f64, true_hz: f64) -> f64 {
    let received = freq as f64 * (1.0 + error_ppm * 1e-6) + offset;
    (received / true_hz - 1.0) * 1e6
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::adsb::demod::tests::Rng;

    const FS: u32 = 12_000;
    const TUNED: f64 = 4_997_000.0;

    /// A receiver's IQ: `phase(t)` in turns and `level(t)` of a signal around 4.998 MHz, in noise.
    fn signal(seconds: f64, noise: f64, phase: impl Fn(f64) -> f64, level: impl Fn(f64) -> f32) -> Vec<C32> {
        let mut rng = Rng(5);
        let hiss = crate::adsb::demod::tests::noise((seconds * FS as f64) as usize, noise, &mut rng);
        hiss.into_iter()
            .enumerate()
            .map(|(i, n)| {
                let t = i as f64 / FS as f64;
                let (s, c) = (TAU * (1000.0 * t + phase(t)).fract()).sin_cos();
                n + C32::new(c as f32, s as f32) * 0.1 * level(t)
            })
            .collect()
    }

    fn config() -> SlowConfig {
        SlowConfig { freq: 4_998_000, ..Default::default() }
    }

    fn run(r: &mut Receiver, iq: &[C32]) -> SlowStatus {
        let mut last = SlowStatus::default();
        for b in iq.chunks(512) {
            last = r.process(b, FS, TUNED).unwrap_or(last);
        }
        // catching up may take several blocks
        loop {
            last = r.process(&[], FS, TUNED).unwrap_or(last);
            if !last.busy {
                return last;
            }
        }
    }

    /// A line 1.2345 Hz up, 20 dB below the noise in 12 kHz: measured to a few mHz.
    #[test]
    fn measures_a_weak_line() {
        let iq = signal(90.0, 1.0, |t| 1.2345 * t, |_| 1.0);
        let s = run(&mut Receiver::new(FS, config()), &iq);
        let l = s.line.expect("no line");
        assert!((l.offset - 1.2345).abs() < 0.003, "{l:?}");
        assert!((l.level_db + 20.0).abs() < 1.0, "{l:?}");
        assert!(l.drift.unwrap().abs() < 0.02, "{l:?}");
        // the brightest column of the last row
        let row = s.rows.back().unwrap();
        let x = (0..COLUMNS).max_by(|&a, &b| row.db[a].total_cmp(&row.db[b])).unwrap();
        let f = ((x as f64 + 0.5) / COLUMNS as f64 - 0.5) * s.span;
        assert!((f - 1.2345).abs() < 0.1, "{f}");
    }

    #[test]
    fn noise_is_no_line() {
        let s = run(&mut Receiver::new(FS, config()), &signal(120.0, 1.0, |_| 0.0, |_| 0.0));
        assert_eq!(s.line, None);
    }

    /// Phase symbols of 4 s, ±45°, on a carrier that drifts 0.6 Hz per minute. Following the drift
    /// brings the symbols out; without it the phase runs away.
    #[test]
    fn drift_is_taken_out_and_phase_symbols_stay() {
        let bit = |t: f64| if [1, 0, 0, 1, 1, 0, 1, 0][(t / 4.0) as usize % 8] == 1 { 0.125 } else { -0.125 };
        let iq = signal(240.0, 0.1, |t| 0.3 * t + 0.005 * t * t + bit(t), |_| 1.0);
        let mut r = Receiver::new(FS, SlowConfig { track: true, track_s: 30.0, capture: 5.0, ..config() });
        let s = run(&mut r, &iq);
        assert!((s.line.unwrap().drift.unwrap() - 0.6).abs() < 0.1, "{:?}", s.line);
        // compare the middle of each symbol with the one before
        let at = |t: f64| s.points.iter().min_by(|a, b| (a.at - t).abs().total_cmp(&(b.at - t).abs())).unwrap().phase;
        for k in 10..45 {
            let t = k as f64 * 4.0 + 2.0;
            let want = (bit(t + 4.0) - bit(t)) * 360.0;
            let got = at(t + 4.0) - at(t);
            assert!((got - want).abs() < 30.0, "symbol {k}: {got:.0}° instead of {want:.0}°");
        }
        // the frequency read along the way is the drifting one
        let p = s.points.iter().find(|p| p.at > 102.0).unwrap();
        assert!((p.offset - (0.3 + 0.01 * p.at)).abs() < 0.15, "{p:?}");
        // the same signal again without following, from the history
        r.set(&SlowConfig { track: false, ..r.cfg.clone() });
        let s = run(&mut r, &[]);
        assert!(s.phase_rms.unwrap() > 300.0, "{:?}", s.phase_rms);
    }

    /// Two tones 0.5 Hz apart, 5 s each: the frequency plot shows them.
    #[test]
    fn frequency_symbols() {
        let tone = |t: f64| if (t / 5.0) as usize % 2 == 0 { -0.25 } else { 0.25 };
        // phase: the integral of the tone, back at 0 every 10 s
        let phase = |t: f64| { let u = t % 10.0; if u < 5.0 { -0.25 * u } else { -1.25 + 0.25 * (u - 5.0) } };
        let s = run(&mut Receiver::new(FS, SlowConfig { width: 2.0, ..config() }), &signal(100.0, 0.1, phase, |_| 1.0));
        for k in 2..18 {
            let t = k as f64 * 5.0 + 2.5;
            let near: Vec<f64> = s.points.iter().filter(|p| (p.at - t).abs() < 1.0).map(|p| p.offset).collect();
            let mean = near.iter().sum::<f64>() / near.len() as f64;
            assert!((mean - tone(t)).abs() < 0.05, "symbol {k}: {mean}");
        }
    }

    /// A signal just outside the ±150 Hz must not fold back into them.
    #[test]
    fn neighbours_stay_out() {
        for f in [230.0, 375.0, -700.0, 3000.0] {
            let s = run(&mut Receiver::new(FS, SlowConfig { span: 300.0, ..config() }), &signal(20.0, 1e-4, |t| f * t, |_| 1.0));
            let top = s.rows.back().unwrap().db.iter().copied().fold(f32::MIN, f32::max);
            assert!(top < -65.0, "{f} Hz: {top}");
        }
    }

    /// The receiver reads 0.23 ppm high: calibrating on a known line puts that and others right,
    /// also in what was received before.
    #[test]
    fn calibration() {
        let error = 0.23e-6 * 4_998_000.0;
        let mut r = Receiver::new(FS, config());
        let s = run(&mut r, &signal(60.0, 0.1, |t| error * t, |_| 1.0));
        let ppm = error_for(4_998_000, s.line.unwrap().offset, 0.0, 4_998_000.0);
        assert!((ppm - 0.23).abs() < 0.001, "{ppm}");
        r.set(&SlowConfig { error_ppm: ppm, ..config() });
        let s = run(&mut r, &[]);
        assert!(s.line.unwrap().offset.abs() < 0.002, "{:?}", s.line);
        assert!(s.points.last().unwrap().offset.abs() < 0.05);
    }

    /// Frequency symbols through the whole receiver, whose error of 1 Hz is corrected. Another
    /// kind of symbol makes a new eye from the same history.
    #[test]
    fn eye_from_the_history() {
        let tone = |k: usize| if (k * k / 3 + k / 5) % 2 == 0 { -0.5 } else { 0.5 };
        let phase = |t: f64| (0..t as usize).map(tone).sum::<f64>() + tone(t as usize) * t.fract() + 2.0 * t;
        // the sum over all symbols before is slow for every sample: keep it short
        let iq = signal(70.0, 0.1, phase, |_| 1.0);
        let on = eye::EyeConfig { on: true, symbols: 50, ..Default::default() };
        let cfg = SlowConfig { offset: 1.0, width: 5.0, error_ppm: 1e6 / 4_998_000.0, eye: on, ..config() };
        let mut r = Receiver::new(FS, SlowConfig { error_ppm: 0.0, ..cfg.clone() });
        run(&mut r, &iq);
        let mut wait = |cfg: &SlowConfig| {
            r.set(cfg);
            for _ in 0..500 {
                if let Some(e) = r.process(&[], FS, TUNED).and_then(|s| s.eye) {
                    return e;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("no eye");
        };
        let e = wait(&cfg);
        assert!(e.found && e.symbols == 50 && (e.offset - 1.0).abs() < 0.1, "{} {} {}", e.found, e.symbols, e.offset);
        assert!((e.levels[1] - e.levels[0] - 1.0).abs() < 0.08, "{:?}", e.levels);
        let e = wait(&SlowConfig { eye: eye::EyeConfig { kind: eye::Kind::Qpsk, ..on }, ..cfg });
        assert!(e.levels.is_empty() && !e.q.is_empty());
    }

    #[test]
    fn automatic_resolution() {
        let c = |span| SlowConfig { span, ..config() }.res();
        assert_eq!((c(300.0), c(20.0), c(0.5)), (1.0, 0.1, 0.002));
    }
}
