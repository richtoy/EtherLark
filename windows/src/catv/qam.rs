//! Blind single-carrier QAM receiver for one cable channel (DVB-C / EuroDOCSIS SC-QAM).
//!
//! Works on a capture (a slice of IQ at the HackRF rate, tuned to the channel centre), not on a
//! stream, so every stage can look at the whole signal before it starts:
//!
//! ```text
//!  IQ @ fs ─▶ DC and I/Q error ─▶ symbol rate from the |x|² cyclic line ─▶ coarse carrier
//!  offset from the x⁴ line ─▶ Gardner timing recovery, with the root-raised-cosine matched
//!  filter (α = 0.15) as its interpolator (2 samples/symbol) ─▶ T/2 fractionally spaced
//!  equaliser: CMA (blind, phase-free) to open the eye, then decision-directed LMS + 2nd-order
//!  phase loop ─▶ zero-lag phase smoothing ─▶ decisions, MER, constellation
//! ```
//!
//! The QAM order is found by running the decision-directed stage for 16, 64 and 256-QAM from
//! the same CMA start and keeping the one with the best MER (a wrong grid gives a poor MER).
//!
//! The loops that take the time are compiled twice, plain and for AVX2 (see `avx2_twin`), and
//! work on real and imaginary parts kept apart where that lets the compiler use the vector unit.

use crate::dsp::C32;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex;

/// DVB-C / J.83 Annex A roll-off.
pub const ROLLOFF: f64 = 0.15;

/// One symbol decision: odd grid coordinates (±1, ±3, … ±15), plus how sure it is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Decision {
    pub x: i8,
    pub y: i8,
    /// reliability 0…255: the distance from the received point to the nearest decision
    /// boundary, in units of half the grid spacing (255 = on the grid point or outside the
    /// outer ring, 0 = on a boundary). Reed-Solomon uses it to pick erasures.
    pub q: u8,
}

/// Two decisions are equal when they name the same grid point (whatever their reliability).
impl PartialEq for Decision {
    fn eq(&self, o: &Self) -> bool {
        self.x == o.x && self.y == o.y
    }
}
impl Eq for Decision {}

/// Decision on one axis: the nearest odd coordinate to `v` (grid units), at most `top`
/// (= 2·levels − 1), and how far `v` is from the nearest boundary (0…1). An error pointing
/// outward from the outermost level can't cross a boundary.
#[inline(always)]
fn slice_axis(v: f32, top: f32) -> (f32, f32) {
    let d = (2.0 * (v * 0.5).floor() + 1.0).max(-top).min(top);
    (d, if v.abs() > top { 1.0 } else { 1.0 - (v - d).abs() })
}

/// Outermost coordinate of a square QAM: 3, 7 or 15.
fn top_level(order: u32) -> f32 {
    (order as f32).sqrt() - 1.0
}

impl Decision {
    /// The decision for a point `y` in grid units, with its reliability (see [`Decision::q`]).
    #[inline(always)]
    fn of(y: C32, top: f32) -> Self {
        let ((x, mx), (y, my)) = (slice_axis(y.re, top), slice_axis(y.im, top));
        Self::new(x, y, mx.min(my))
    }
    /// From coordinates and the smaller of the two margins (0…1).
    #[inline(always)]
    fn new(x: f32, y: f32, margin: f32) -> Self {
        let q = (margin * 255.0).max(0.0).min(255.0);
        // SAFETY: `slice_axis` limits x and y to ±15 and q is limited just above. (A plain `as`
        // also checks for values out of range, which costs time here.)
        unsafe {
            Self {
                x: x.to_int_unchecked::<i32>() as i8,
                y: y.to_int_unchecked::<i32>() as i8,
                q: q.to_int_unchecked::<i32>() as u8,
            }
        }
    }
    /// Stands for "not known" where a list says which symbols were sent: 0 is not a coordinate.
    pub const UNKNOWN: Self = Self { x: 0, y: 0, q: 0 };
}

/// What the receiver made of the capture.
#[derive(Clone, Debug, Default)]
pub struct QamResult {
    /// estimated symbol rate (Hz, in the HackRF's clock) and the strength of its cyclic line
    /// above the background (dB); below ~8 dB there is probably no single-carrier QAM here
    pub symbol_rate: f64,
    pub rate_line_db: f32,
    /// carrier offset from the tuned frequency, Hz
    pub freq_offset: f64,
    /// 16, 64 or 256; 0 = not locked
    pub order: u32,
    /// MER of the chosen order (dB) and of every order tried
    pub mer_db: f32,
    pub mer_by_order: Vec<(u32, f32)>,
    /// equalised symbols for the constellation plot (unit average power)
    pub points: Vec<C32>,
    /// decisions for everything after the equaliser converged
    pub decisions: Vec<Decision>,
    /// the equalised points behind `decisions` (grid / unit power, same index), kept for the
    /// data-aided second pass (see [`refine_phase`])
    pub symbols: Vec<C32>,
    /// timing loop: measured clock offset of the transmitter vs the HackRF, ppm
    pub clock_ppm: f64,
    /// channel power (dBFS) in the capture
    pub level_db: f32,
    /// steps, for the log
    pub notes: Vec<String>,
}

// ------------------------------------------------------------------ helpers

fn fft_inplace(buf: &mut [Complex<f32>]) {
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(buf.len());
    fft.process(buf);
}

/// Root-raised-cosine pulse at `t` symbols from its centre.
fn rrc(t: f64, alpha: f64) -> f64 {
    let pi = std::f64::consts::PI;
    if t.abs() < 1e-9 {
        1.0 - alpha + 4.0 * alpha / pi
    } else if (t.abs() - 1.0 / (4.0 * alpha)).abs() < 1e-9 {
        alpha / 2f64.sqrt()
            * ((1.0 + 2.0 / pi) * (pi / (4.0 * alpha)).sin()
                + (1.0 - 2.0 / pi) * (pi / (4.0 * alpha)).cos())
    } else {
        ((pi * t * (1.0 - alpha)).sin() + 4.0 * alpha * t * (pi * t * (1.0 + alpha)).cos())
            / (pi * t * (1.0 - (4.0 * alpha * t).powi(2)))
    }
}

/// Root-raised-cosine taps, `sps` samples per symbol, ±`span` symbols, unit DC gain.
pub fn rrc_taps(sps: f64, alpha: f64, span: usize) -> Vec<f32> {
    let n = (span as f64 * sps).ceil() as i64;
    let h: Vec<f64> = (-n..=n).map(|i| rrc(i as f64 / sps, alpha)).collect();
    let s: f64 = h.iter().sum();
    h.iter().map(|v| (v / s) as f32).collect()
}

/// Defines `$name` as `$body` compiled for AVX2 when the processor has it, else as it is. The
/// arithmetic is the same (no fused multiply-add), so both give the same results; AVX2 only does
/// eight values at a time. With `fir`, the body gets one more argument: [`fir_sum`] or its AVX2
/// version.
macro_rules! avx2_twin {
    ($(#[$doc:meta])* fn $name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)? = $body:path $(, fir $fir:tt)?) => {
        $(#[$doc])*
        fn $name($($arg: $ty),*) $(-> $ret)? {
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                fn twin($($arg: $ty),*) $(-> $ret)? {
                    $body($($arg,)* $(avx2_twin!(@avx2 $fir))?)
                }
                if std::arch::is_x86_feature_detected!("avx2") {
                    // SAFETY: just checked that the processor has AVX2
                    return unsafe { twin($($arg),*) };
                }
            }
            $body($($arg,)* $(avx2_twin!(@plain $fir))?)
        }
    };
    (@avx2 sum) => { |x: &[f32], taps: &[f32]| fir_sum_avx2(x, taps) };
    (@plain sum) => { fir_sum };
}

thread_local! {
    /// Set on threads that already run in parallel with others (the radio decoder runs one
    /// capture per core): their filters then stay on that one thread instead of fanning out
    /// over all cores again, which only adds switching and cache traffic.
    static SINGLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Keep this thread's demodulation on this thread (see `SINGLE`).
pub fn single_threaded() {
    SINGLE.with(|s| s.set(true));
}

/// Threads to split one capture's work over (see `SINGLE`).
fn threads() -> usize {
    if SINGLE.with(|s| s.get()) {
        1
    } else {
        std::thread::available_parallelism().map(|v| v.get()).unwrap_or(4).clamp(1, 16)
    }
}

/// Items per thread when `n` are split over the threads in multiples of `unit`.
fn part_len(n: usize, unit: usize) -> usize {
    n.div_ceil(threads()).div_ceil(unit).max(1) * unit
}

/// Runs `f` on each job, on threads of their own if there is more than one. Returns the results
/// in order.
fn in_parallel<J: Send, R: Send>(jobs: Vec<J>, f: impl Fn(J) -> R + Sync) -> Vec<R> {
    if jobs.len() < 2 {
        return jobs.into_iter().map(f).collect();
    }
    std::thread::scope(|s| {
        let f = &f;
        let workers: Vec<_> = jobs.into_iter().map(|j| s.spawn(move || f(j))).collect();
        workers.into_iter().map(|w| w.join().expect("worker")).collect()
    })
}

/// The samples as plain numbers: re, im, re, im, …
fn as_floats(x: &[C32]) -> &[f32] {
    // SAFETY: Complex<f32> is repr(C) with two f32 fields
    unsafe { std::slice::from_raw_parts(x.as_ptr().cast(), x.len() * 2) }
}

/// Numbers added up side by side in a filter sum: four AVX2 registers, so that the processor
/// needn't wait for one addition to finish before it starts the next.
const LANES: usize = 32;

/// Σ taps·x for real taps on complex samples. `x`: re, im, re, im, …; `taps`: every tap twice.
/// Both have the same length, a multiple of [`LANES`].
#[inline(always)]
fn fir_sum(x: &[f32], taps: &[f32]) -> C32 {
    let mut acc = [0f32; LANES];
    for (x, h) in x.chunks_exact(LANES).zip(taps.chunks_exact(LANES)) {
        for l in 0..LANES {
            acc[l] += x[l] * h[l];
        }
    }
    let half: [f32; LANES / 2] = std::array::from_fn(|l| acc[l] + acc[l + LANES / 2]);
    let sum = folded(&half);
    C32::new(sum[0] + sum[2], sum[1] + sum[3])
}

/// [`fir_sum`], with the same result, written out: the compiler doesn't find the eight-wide form
/// by itself here.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
fn fir_sum_avx2(x: &[f32], taps: &[f32]) -> C32 {
    use std::arch::x86_64::*;
    let mut acc = [_mm256_setzero_ps(); LANES / 8];
    for (x, h) in x.chunks_exact(LANES).zip(taps.chunks_exact(LANES)) {
        for (i, a) in acc.iter_mut().enumerate() {
            // SAFETY: both chunks have LANES = 4 · 8 values, and i < 4
            let (x, h) = unsafe { (_mm256_loadu_ps(x.as_ptr().add(8 * i)), _mm256_loadu_ps(h.as_ptr().add(8 * i))) };
            *a = _mm256_add_ps(*a, _mm256_mul_ps(x, h));
        }
    }
    let half = [_mm256_add_ps(acc[0], acc[2]), _mm256_add_ps(acc[1], acc[3])];
    let eight = _mm256_add_ps(half[0], half[1]);
    let four = _mm_add_ps(_mm256_castps256_ps128(eight), _mm256_extractf128_ps::<1>(eight));
    let two = _mm_add_ps(four, _mm_movehl_ps(four, four));
    C32::new(_mm_cvtss_f32(two), _mm_cvtss_f32(_mm_shuffle_ps::<1>(two, two)))
}

/// Adds up 16 lanes to 4 (lane l goes to l mod 4). Halving them step by step is what the vector
/// unit does well; from one running sum over the lanes the compiler makes slow code, and lets it
/// spoil the loop before it, too.
#[inline(always)]
fn folded(v: &[f32; 16]) -> [f32; 4] {
    let mut a = [0f32; 8];
    for l in 0..8 {
        a[l] = v[l] + v[l + 8];
    }
    let mut b = [0f32; 4];
    for l in 0..4 {
        b[l] = a[l] + a[l + 4];
    }
    b
}

/// FIR filter (real taps, complex data), split over the CPU cores. Output has the input's
/// length; the group delay is removed so output[i] lines up with input[i].
pub fn fir_parallel(x: &[C32], taps: &[f32]) -> Vec<C32> {
    let half = taps.len() / 2;
    // every tap twice, and zeros up to a multiple of LANES
    let mut twice: Vec<f32> = taps.iter().flat_map(|&h| [h, h]).collect();
    twice.resize(twice.len().next_multiple_of(LANES), 0.0);
    // zeros around the input for the outputs near its ends
    let mut padded = vec![C32::new(0.0, 0.0); half];
    padded.extend_from_slice(x);
    padded.resize(x.len() + twice.len() / 2, C32::new(0.0, 0.0));
    let mut out = vec![C32::new(0.0, 0.0); x.len()];
    let part = part_len(x.len(), 1);
    in_parallel(out.chunks_mut(part).enumerate().collect(), |(i, o)| {
        fir_part(&padded[i * part..], &twice, o)
    });
    out
}

avx2_twin! {
    /// `out[k]` = Σ `taps2[2i]`·`x[k + i]`
    fn fir_part(x: &[C32], taps2: &[f32], out: &mut [C32]) = fir_part_body, fir sum
}
#[inline(always)]
fn fir_part_body(x: &[C32], taps2: &[f32], out: &mut [C32], fir: impl Fn(&[f32], &[f32]) -> C32) {
    let x = as_floats(x);
    for (k, y) in out.iter_mut().enumerate() {
        *y = fir(&x[2 * k..2 * k + taps2.len()], taps2);
    }
}

/// (cos, sin) of `x` for |x| ≤ ~2π, to about 1e-6. The library's functions are more exact than
/// is useful here and take several times as long.
#[inline(always)]
fn cos_sin(x: f32) -> (f32, f32) {
    // the nearest quarter turn, and what is left of the angle (|r| ≤ π/4)
    let n = (x * std::f32::consts::FRAC_2_PI + 0.5).floor();
    let r = x - n * std::f32::consts::FRAC_PI_2;
    let r2 = r * r;
    let s = r * (1.0 - r2 * (1.0 / 6.0 - r2 * (1.0 / 120.0 - r2 / 5040.0)));
    let c = 1.0 - r2 * (0.5 - r2 * (1.0 / 24.0 - r2 * (1.0 / 720.0 - r2 / 40320.0)));
    match n as i32 & 3 {
        0 => (c, s),
        1 => (-s, c),
        2 => (-c, -s),
        _ => (s, -c),
    }
}

/// What a capture's average power and direct-conversion errors are.
struct InputStats {
    mean: C32,
    /// power without the mean, and E[x²] without the mean
    power: f32,
    square: C32,
}

avx2_twin! {
    /// Measured on one block of samples in four, which is plenty and saves reading all of the
    /// (big) capture from memory once more.
    fn input_stats(x: &[C32]) -> InputStats = input_stats_body
}
#[inline(always)]
fn input_stats_body(x: &[C32]) -> InputStats {
    // sums of re, im, re², im², re·im; in f32 within a block, in f64 over the blocks
    let mut sums = [0f64; 5];
    let mut n = 0usize;
    for block in x.chunks_exact(4096).step_by(4) {
        let mut acc = [[0f32; 8]; 5];
        for v in block.chunks_exact(8) {
            for l in 0..8 {
                let (re, im) = (v[l].re, v[l].im);
                acc[0][l] += re;
                acc[1][l] += im;
                acc[2][l] += re * re;
                acc[3][l] += im * im;
                acc[4][l] += re * im;
            }
        }
        for (s, a) in sums.iter_mut().zip(&acc) {
            *s += a.iter().map(|&v| v as f64).sum::<f64>();
        }
        n += block.len();
    }
    let [re, im, rr, ii, ri] = sums.map(|s| s / n.max(1) as f64);
    let (rr, ii, ri) = (rr - re * re, ii - im * im, ri - re * im);
    InputStats {
        mean: C32::new(re as f32, im as f32),
        power: (rr + ii) as f32,
        square: C32::new((rr - ii) as f32, (2.0 * ri) as f32),
    }
}

/// Index of the largest value in `v[lo..hi]` and a parabolic refinement (fractional bin).
fn peak_refined(v: &[f32], lo: usize, hi: usize) -> (f64, f32) {
    let mut bi = lo;
    for i in lo..hi {
        if v[i] > v[bi] {
            bi = i;
        }
    }
    let frac = if bi > 0 && bi + 1 < v.len() {
        let (a, b, c) = (v[bi - 1] as f64, v[bi] as f64, v[bi + 1] as f64);
        let d = a - 2.0 * b + c;
        if d.abs() > 1e-20 { 0.5 * (a - c) / d } else { 0.0 }
    } else {
        0.0
    };
    (bi as f64 + frac, v[bi])
}

/// Median of a slice (copies).
fn median(v: &[f32]) -> f32 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    s[s.len() / 2]
}

// ------------------------------------------------------------------ estimators

/// Symbol rate from the spectral line that |x|² has at the symbol rate (a QAM signal is
/// cyclostationary with period 1/Rs). Searches `lo..hi` Hz. Returns (rate, line strength dB).
pub fn estimate_symbol_rate(x: &[C32], fs: f64, lo: f64, hi: f64) -> (f64, f32) {
    // largest power of two that fits, at most 2^19 (~26 ms at 20 Msps, 6 Hz resolution)
    let mut n = 1usize << 19;
    while n > x.len() {
        n >>= 1;
    }
    let mut buf: Vec<Complex<f32>> = x[..n]
        .iter()
        .map(|c| Complex::new(c.norm_sqr(), 0.0))
        .collect();
    // remove the mean (the huge DC line) before the FFT
    let mean = buf.iter().map(|c| c.re).sum::<f32>() / n as f32;
    buf.iter_mut().for_each(|c| c.re -= mean);
    fft_inplace(&mut buf);
    let mag: Vec<f32> = buf.iter().map(|c| c.norm_sqr()).collect();
    let bin_hz = fs / n as f64;
    let a = ((lo / bin_hz) as usize).max(1);
    let b = ((hi / bin_hz) as usize).min(n / 2 - 1);
    if b <= a + 4 {
        return (0.0, 0.0);
    }
    let (pk, pv) = peak_refined(&mag, a, b);
    let bg = median(&mag[a..b]).max(1e-30);
    (pk * bin_hz, 10.0 * (pv / bg).log10())
}

/// Carrier offset from the line x⁴ has at 4·Δf (square QAM has E[a⁴] ≠ 0). Searches ±`max` Hz.
fn estimate_freq_offset(y: &[C32], fs: f64, max: f64) -> (f64, f32) {
    let mut n = 1usize << 18;
    while n > y.len() {
        n >>= 1;
    }
    // skip the filter's start-up
    let start = (y.len() - n).min(2048);
    let mut buf: Vec<Complex<f32>> = y[start..start + n]
        .iter()
        .map(|c| {
            let c2 = c * c;
            c2 * c2
        })
        .collect();
    fft_inplace(&mut buf);
    let mag: Vec<f32> = buf.iter().map(|c| c.norm_sqr()).collect();
    let bin_hz = fs / n as f64;
    let kmax = ((4.0 * max / bin_hz) as usize).min(n / 2 - 2);
    // search bins −kmax..kmax (negative frequencies wrap to the top of the FFT)
    let mut best = (0i64, 0f32);
    for k in -(kmax as i64)..=(kmax as i64) {
        let idx = k.rem_euclid(n as i64) as usize;
        if mag[idx] > best.1 {
            best = (k, mag[idx]);
        }
    }
    // parabolic refinement around the peak
    let at = |k: i64| mag[k.rem_euclid(n as i64) as usize] as f64;
    let (a, b, c) = (at(best.0 - 1), at(best.0), at(best.0 + 1));
    let d = a - 2.0 * b + c;
    let frac = if d.abs() > 1e-30 { 0.5 * (a - c) / d } else { 0.0 };
    let bg = median(&mag[..mag.len().min(4096)]).max(1e-30);
    (
        (best.0 as f64 + frac) * bin_hz / 4.0,
        10.0 * (best.1 / bg).log10(),
    )
}

// ------------------------------------------------------------------ timing recovery

/// Complex values as separate real and imaginary parts.
#[derive(Default)]
struct Split {
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Split {
    fn with_capacity(n: usize) -> Self {
        Self { re: Vec::with_capacity(n), im: Vec::with_capacity(n) }
    }
    fn len(&self) -> usize {
        self.re.len()
    }
    fn get(&self, i: usize) -> C32 {
        C32::new(self.re[i], self.im[i])
    }
}

/// The matched filter at any point between two samples: a table of taps for [`PHASES`] steps from
/// one sample to the next. The nearest step is at most 1/256 sample off, which puts the error
/// some 55 dB below the signal.
struct Interpolator {
    /// taps per step
    len: usize,
    /// `PHASES + 1` rows of taps, every tap twice (see [`fir_sum`])
    rows: Vec<f32>,
}

const PHASES: usize = 128;

impl Interpolator {
    fn new(sps: f64) -> Self {
        let len = (16.0 * sps).ceil() as usize;
        let len = len.next_multiple_of(LANES / 2);
        let mut rows = Vec::with_capacity((PHASES + 1) * 2 * len);
        for p in 0..=PHASES {
            let mu = p as f64 / PHASES as f64;
            // the first tap goes with the sample len/2 − 1 before the one at or before the point
            let h: Vec<f64> = (0..len)
                .map(|i| rrc((i as f64 - (len / 2 - 1) as f64 - mu) / sps, ROLLOFF))
                .collect();
            let s: f64 = h.iter().sum();
            rows.extend(h.iter().flat_map(|v| [(v / s) as f32; 2]));
        }
        Self { len, rows }
    }
    /// The filtered signal at sample position `t`, for len/2 ≤ t < samples − len/2.
    #[inline(always)]
    fn at(&self, x: &[f32], t: f64, fir: &impl Fn(&[f32], &[f32]) -> C32) -> C32 {
        let i = t as usize;
        let row = ((t - i as f64) * PHASES as f64 + 0.5) as usize;
        let first = i + 1 - self.len / 2;
        let n = 2 * self.len;
        fir(&x[2 * first..2 * first + n], &self.rows[row * n..(row + 1) * n])
    }
}

/// Corrections for the received samples. They are applied to the matched filter's output, where
/// they give the same as on its input (its taps are real), on fewer samples.
struct Corrections {
    mean: C32,
    /// what to take off of the conjugate signal (the I/Q image)
    beta: C32,
    /// what undoes the carrier offset, turns per sample
    turn: f64,
}

impl Corrections {
    /// Corrects the value `v` at sample position `t`.
    #[inline(always)]
    fn apply(&self, v: C32, t: f64) -> C32 {
        let v = v - self.mean;
        let v = v - self.beta * v.conj();
        // whole turns are taken off in f64 (no drift)
        let turns = self.turn * t;
        let part = (turns - turns as i64 as f64) as f32;
        let (c, s) = cos_sin(part * 2.0 * std::f32::consts::PI);
        v * C32::new(c, s)
    }
}

avx2_twin! {
    /// Matched filter and Gardner timing recovery. `power`: of the filtered signal. Returns
    /// samples at 2 per symbol: [mid, strobe, mid, strobe, …] (strobes at odd indices) and the
    /// average period correction (fraction) at the end.
    fn gardner(x: &[C32], sps: f64, fix: &Corrections, power: f32) -> (Split, f64) = gardner_body, fir sum
}
#[inline(always)]
fn gardner_body(
    x: &[C32],
    sps: f64,
    fix: &Corrections,
    power: f32,
    fir: impl Fn(&[f32], &[f32]) -> C32,
) -> (Split, f64) {
    let filter = Interpolator::new(sps);
    let n = x.len();
    let x = as_floats(x);
    let mut out = Split::with_capacity((n as f64 / sps * 2.02) as usize + 4);
    // normalise the error by the signal power so the loop gain doesn't depend on the level
    let norm = 1.0 / power.max(1e-20) as f64;
    // loop gains (per symbol): proportional and integral. Small: the clock offset is found
    // by the integrator in a few thousand symbols, and the pattern jitter of Gardner's
    // detector at α = 0.15 stays well below the 256-QAM decision distance.
    let kp = knob("KP", 4e-3) as f64;
    let ki = knob("KI", 4e-6) as f64;
    let mut integ = 0.0f64;
    let edge = (filter.len / 2) as f64;
    let mut t = edge; // position of the next mid-point sample
    let mut prev = C32::new(0.0, 0.0);
    while t + sps + edge + 4.0 < n as f64 {
        let mid = fix.apply(filter.at(x, t, &fir), t);
        let ts = t + 0.5 * sps * (1.0 + integ);
        let st = fix.apply(filter.at(x, ts, &fir), ts);
        // Gardner: e = Re{(y[k−1] − y[k]) · conj(y[k−½])}; e < 0 means sampling late
        let e = ((prev - st) * mid.conj()).re as f64 * norm;
        let e = e.clamp(-2.0, 2.0);
        integ += ki * e;
        integ = integ.clamp(-0.01, 0.01);
        out.re.extend([mid.re, st.re]);
        out.im.extend([mid.im, st.im]);
        prev = st;
        t = ts + 0.5 * sps * (1.0 + integ + kp * e);
    }
    (out, integ)
}

// ------------------------------------------------------------------ equaliser + carrier loop

/// Grid scale: a square M-QAM with odd coordinates ±1, ±3, … has average power 2(M−1)/3.
pub fn grid_scale(order: u32) -> f32 {
    (2.0 * (order as f32 - 1.0) / 3.0).sqrt()
}

/// Equaliser length in T/2 taps (32 symbols) and the position of the main tap. Most of the
/// span is after the main tap: cable echoes (reflections at taps, splitters and connectors)
/// arrive late, up to a few µs (1 µs ≈ 7 symbols).
const NTAPS: usize = 64;
const CENTER: usize = 16;

/// Development knob: a number from the environment (CATV_<NAME>) or the default.
pub fn knob(name: &str, default: f32) -> f32 {
    std::env::var(format!("CATV_{name}"))
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Fractionally spaced, *widely linear* equaliser with its phase loop.
///
/// Widely linear: it has taps for the signal and for the conjugate signal. A zero-IF receiver
/// like the HackRF has a small gain/phase mismatch between its I and Q paths, which adds a mirror
/// image of the channel onto itself (the channel sits on 0 Hz, so its image falls right on top of
/// it); the conjugate taps learn to cancel that image, which an ordinary equaliser can't.
///
/// Taps w on the signal and v on the conjugate signal are the same as four real filters, from
/// each of the input's parts to each of the output's:
///
/// ```text
/// re = Σ rr·x.re + ri·x.im     rr = w.re + v.re    ri = v.im − w.im
/// im = Σ ir·x.re + ii·x.im     ir = w.im + v.im    ii = w.re − v.re
/// ```
///
/// which is half the arithmetic, and the LMS steps for w (err·x*) and v (err·x) together are
/// just 2·err.re·x.re, 2·err.re·x.im, 2·err.im·x.re and 2·err.im·x.im.
#[derive(Clone)]
struct Equalizer {
    /// in the order of the samples: element i belongs to tap NTAPS − 1 − i
    rr: [f32; NTAPS],
    ri: [f32; NTAPS],
    ir: [f32; NTAPS],
    ii: [f32; NTAPS],
    theta: f32,
    freq: f32,
    /// phase loop gains (per symbol)
    ka: f32,
    kb: f32,
    /// adapt the conjugate taps in decision-directed mode
    wl: bool,
}

impl Equalizer {
    fn new() -> Self {
        let mut one = [0.0; NTAPS];
        one[NTAPS - 1 - CENTER] = 1.0;
        Self {
            rr: one,
            ri: [0.0; NTAPS],
            ir: [0.0; NTAPS],
            ii: one,
            theta: 0.0,
            freq: 0.0,
            ka: knob("KA", 0.15),
            kb: knob("KB", 2e-4),
            wl: knob("WL", 1.0) > 0.5,
        }
    }
    /// The samples under the taps for symbol k, z[2k+2 ..= 2k+1+NTAPS], as fixed-size arrays (no
    /// bounds checks in the loops). Tap CENTER sits on the strobe sample 2k+1+NTAPS−CENTER (odd,
    /// because NTAPS − CENTER is even).
    #[inline(always)]
    fn window(z: &Split, k: usize) -> (&[f32; NTAPS], &[f32; NTAPS]) {
        let at = 2 * k + 2..2 * k + 2 + NTAPS;
        (z.re[at.clone()].try_into().unwrap(), z.im[at].try_into().unwrap())
    }
    /// Filter output for symbol k.
    #[inline(always)]
    fn output(&self, z: &Split, k: usize) -> C32 {
        let (xr, xi) = Self::window(z, k);
        // summed in 16 lanes so the compiler can use the vector unit (it may not reorder a
        // single running sum)
        let mut re = [0f32; 16];
        let mut im = [0f32; 16];
        for i in (0..NTAPS).step_by(16) {
            for l in 0..16 {
                re[l] += self.rr[i + l] * xr[i + l] + self.ri[i + l] * xi[i + l];
                im[l] += self.ir[i + l] * xr[i + l] + self.ii[i + l] * xi[i + l];
            }
        }
        let (re, im) = (folded(&re), folded(&im));
        C32::new(re[0] + re[1] + re[2] + re[3], im[0] + im[1] + im[2] + im[3])
    }
    /// LMS-type update with error `err` (desired − output, in signal units) and step `mu`.
    /// `wl`: also adapt the conjugate taps. Not during CMA: the modulus of s* is that of s,
    /// so a blind widely linear equaliser can drift towards a mix of s and s*.
    #[inline(always)]
    fn update(&mut self, z: &Split, k: usize, err: C32, mu: f32, wl: bool) {
        let (xr, xi) = Self::window(z, k);
        if wl {
            let (a, b) = (2.0 * mu * err.re, 2.0 * mu * err.im);
            for i in 0..NTAPS {
                self.rr[i] += a * xr[i];
                self.ri[i] += a * xi[i];
                self.ir[i] += b * xr[i];
                self.ii[i] += b * xi[i];
            }
        } else {
            let (a, b) = (mu * err.re, mu * err.im);
            for i in 0..NTAPS {
                // the step of w alone: err·x*
                let (re, im) = (a * xr[i] + b * xi[i], b * xr[i] - a * xi[i]);
                self.rr[i] += re;
                self.ii[i] += re;
                self.ir[i] += im;
                self.ri[i] -= im;
            }
        }
    }
    /// Number of symbols available in `z`.
    fn symbols(z: &Split) -> usize {
        (z.len().saturating_sub(NTAPS + 2)) / 2
    }

    /// Sets the phase loop from the outputs for the last symbols before `k`: the fourth power
    /// takes the data out of a square QAM's phase, but for quarter turns (which the differential
    /// code of the quadrants allows for). Left to find the phase by itself, the decision-directed
    /// loop sometimes never does with 256-QAM: it only pulls in when it starts close.
    fn aim(&mut self, z: &Split, k: usize) {
        let sum = (k.saturating_sub(1000)..k).fold(C32::new(0.0, 0.0), |sum, k| {
            let y = self.output(z, k);
            sum + (y * y) * (y * y)
        });
        // E[a⁴] of a square QAM is negative
        self.theta = (-sum).arg() / 4.0;
        self.freq = 0.0;
    }

    /// Blind CMA over symbols `k0..k1`. `r2` = E|a|⁴ / E|a|² of the constellation.
    fn cma(&mut self, z: &Split, k0: usize, k1: usize, r2: f32, mu: f32) {
        cma(self, z, k0, k1, r2, mu);
    }

    /// Decision-directed equalisation with a 2nd-order phase loop over `k0..k1`. Adds the points
    /// (unit power) to `pts`, and returns the MER over the last half.
    fn dd(&mut self, z: &Split, k0: usize, k1: usize, order: u32, mu: f32, pts: Option<&mut Vec<C32>>) -> f32 {
        dd(self, z, k0, k1, order, mu, pts)
    }
}

avx2_twin! {
    /// [`Equalizer::cma`]
    fn cma(eq: &mut Equalizer, z: &Split, k0: usize, k1: usize, r2: f32, mu: f32) = cma_body
}
#[inline(always)]
fn cma_body(eq: &mut Equalizer, z: &Split, k0: usize, k1: usize, r2: f32, mu: f32) {
    for k in k0..k1 {
        let y = eq.output(z, k);
        let e = y * (r2 - y.norm_sqr());
        eq.update(z, k, e, mu, false);
    }
}

avx2_twin! {
    /// [`Equalizer::dd`]
    fn dd(
        eq: &mut Equalizer,
        z: &Split,
        k0: usize,
        k1: usize,
        order: u32,
        mu: f32,
        pts: Option<&mut Vec<C32>>,
    ) -> f32 = dd_body
}
#[inline(always)]
fn dd_body(eq: &mut Equalizer, z: &Split, k0: usize, k1: usize, order: u32, mu: f32, mut pts: Option<&mut Vec<C32>>) -> f32 {
    use std::f32::consts::PI;
    let top = top_level(order);
    let scale = grid_scale(order);
    let (ka, kb, wl) = (eq.ka, eq.kb, eq.wl);
    let mut es = 0f64;
    let mut ss = 0f64;
    let half = k0 + (k1 - k0) / 2;
    for k in k0..k1 {
        let raw = eq.output(z, k);
        let (c, s) = cos_sin(eq.theta);
        let rot = C32::new(c, -s);
        let y = raw * rot * scale; // grid units
        let d = C32::new(slice_axis(y.re, top).0, slice_axis(y.im, top).0);
        let err = d - y;
        // phase error: angle of y relative to the decision
        let pe = (y * d.conj()).im / d.norm_sqr().max(1.0);
        eq.freq += kb * pe;
        eq.theta += eq.freq + ka * pe;
        if eq.theta > PI {
            eq.theta -= 2.0 * PI;
        } else if eq.theta < -PI {
            eq.theta += 2.0 * PI;
        }
        // LMS on the un-rotated error, back in signal units
        let e_sig = err * rot.conj() * (1.0 / scale);
        eq.update(z, k, e_sig, mu, wl);
        if k >= half {
            es += err.norm_sqr() as f64;
            ss += d.norm_sqr() as f64;
        }
        if let Some(p) = pts.as_deref_mut() {
            p.push(y * (1.0 / scale));
        }
    }
    mer(ss, es)
}

/// MER in dB from the summed powers of the sent symbols and of the errors.
fn mer(signal: f64, error: f64) -> f32 {
    if error > 0.0 { (10.0 * (signal / error).log10()) as f32 } else { 60.0 }
}

// ------------------------------------------------------------------ the receiver

/// Demodulates a capture. `fs` = sample rate, `rs_hint` = symbol rate to use instead of the
/// estimate (None = estimate in 5.0–7.2 MHz), `want_decisions` = keep decisions for FEC.
pub fn demodulate(x: &[C32], fs: f64, rs_hint: Option<f64>, want_decisions: bool) -> QamResult {
    let mut r = QamResult::default();
    // CATV_TIMING=1: print how long each stage takes (development)
    let timing = std::env::var_os("CATV_TIMING").is_some();
    let t0 = std::time::Instant::now();
    let lap = |what: &str| {
        if timing {
            println!("timing: {what} at {:.0} ms", t0.elapsed().as_secs_f64() * 1000.0);
        }
    };
    if x.len() < 200_000 {
        r.notes.push("capture too short".into());
        return r;
    }
    // --- DC: the HackRF's LO leakage sits right in the middle of the channel; it gets subtracted
    let stats = input_stats(x);
    r.level_db = 10.0 * stats.power.max(1e-20).log10();
    // --- I/Q imbalance, first order: a proper (circular) signal has E[x²] = 0; a gain/phase
    // mismatch r = μs + νs* makes E[r²] ≈ 2·μν·E|s|². Removing β·r* with β = E[r²] / 2E|r|²
    // cancels most of the mirror image; the widely linear equaliser cleans up the rest.
    let beta = stats.square / (2.0 * stats.power.max(1e-20));
    let beta = if knob("IQ", 1.0) > 0.5 { beta } else { C32::new(0.0, 0.0) };
    r.notes.push(format!(
        "I/Q image {:.1} dBc corrected",
        20.0 * beta.norm().max(1e-6).log10()
    ));
    // the start of the capture with both corrections, for the two estimates below
    let head: Vec<C32> = x[..x.len().min(1 << 19)]
        .iter()
        .map(|&c| {
            let d = c - stats.mean;
            d - beta * d.conj()
        })
        .collect();

    // --- symbol rate. Look at |x|² after a wide channel filter (rejects the neighbours,
    // which have their own symbol-rate lines).
    let pre = rrc_taps(fs / 7.0e6, 0.35, 8);
    let xf = fir_parallel(&head, &pre);
    let (rs_est, line_db) = estimate_symbol_rate(&xf, fs, 5.0e6, 7.2e6);
    r.rate_line_db = line_db;
    drop(xf);
    let rs = match rs_hint {
        Some(v) => v,
        None => rs_est,
    };
    r.symbol_rate = rs;
    r.notes.push(format!(
        "symbol rate {:.4} MS/s (line {:.1} dB)",
        rs_est / 1e6,
        line_db
    ));
    if rs_hint.is_none() && line_db < 8.0 {
        r.notes.push("no symbol-rate line: not single-carrier QAM".into());
        return r;
    }
    let sps = fs / rs;
    lap("DC, I/Q, symbol rate");

    // --- coarse carrier offset, after the matched filter
    let taps = rrc_taps(sps, ROLLOFF, 10);
    let y = fir_parallel(&head[..head.len().min((1 << 18) + 4096)], &taps);
    let (df, fline) = estimate_freq_offset(&y, fs, 200e3);
    r.freq_offset = df;
    r.notes.push(format!("carrier offset {df:+.0} Hz (x⁴ line {fline:.1} dB)"));
    let power = y.iter().map(|c| c.norm_sqr()).sum::<f32>() / y.len() as f32;
    drop((head, y));
    lap("carrier offset");

    // --- matched filter and timing recovery
    let fix = Corrections {
        mean: stats.mean,
        beta,
        turn: -df / fs,
    };
    let (mut z, integ) = gardner(x, sps, &fix, power);
    lap("matched filter, timing recovery");
    r.clock_ppm = integ * 1e6;
    // normalise to unit power
    let p = (0..z.len() / 2).map(|k| z.get(2 * k + 1).norm_sqr() as f64).sum::<f64>()
        / (z.len() / 2).max(1) as f64;
    let g = 1.0 / p.max(1e-20).sqrt() as f32;
    z.re.iter_mut().chain(z.im.iter_mut()).for_each(|v| *v *= g);
    let nsym = Equalizer::symbols(&z);
    if nsym < 60_000 {
        r.notes.push("too few symbols".into());
        return r;
    }

    // --- blind start: CMA, two passes with falling step size
    let mut eq = Equalizer::new();
    let ncma = 40_000.min(nsym / 3);
    eq.cma(&z, 0, ncma / 2, 1.36, knob("MU_CMA1", 5e-4));
    eq.cma(&z, ncma / 2, ncma, 1.36, knob("MU_CMA2", 1e-4));
    if knob("DIAG", 0.0) > 0.5 {
        let raw: Vec<C32> = (ncma..ncma + 20_000).map(|k| eq.output(&z, k)).collect();
        save_png(&raw, "catv_cma.png");
        save_png(&raw[..2000], "catv_cma_short.png");
        // the same 2000 symbols derotated by the 4th-power phase of that short window
        let m4 = raw[..2000].iter().fold(C32::new(0.0, 0.0), |a, c| a + (c * c) * (c * c));
        let ph = (m4.arg() - std::f32::consts::PI) / 4.0;
        let rot = C32::new(ph.cos(), -ph.sin());
        let d: Vec<C32> = raw[..2000].iter().map(|c| c * rot).collect();
        save_png(&d, "catv_cma_short_rot.png");
        // all 20000, derotated block by block (500 symbols), phases unwrapped in quarter turns
        let mut out = Vec::new();
        let mut prev = 0f32;
        for blk in raw.chunks(500) {
            let m4 = blk.iter().fold(C32::new(0.0, 0.0), |a, c| a + (c * c) * (c * c));
            let mut ph = (m4.arg() - std::f32::consts::PI) / 4.0;
            let q = std::f32::consts::FRAC_PI_2;
            while ph - prev > q / 2.0 { ph -= q; }
            while ph - prev < -q / 2.0 { ph += q; }
            prev = ph;
            let rot = C32::new(ph.cos(), -ph.sin());
            out.extend(blk.iter().map(|c| c * rot));
            println!("block phase {:.1}°", ph.to_degrees());
        }
        save_png(&out, "catv_cma_blockrot.png");
        let pre: Vec<C32> = (ncma..ncma + 20_000).map(|k| z.get(2 * k + 1 + NTAPS - CENTER)).collect();
        save_png(&pre, "catv_pre.png");
    }

    lap("CMA");
    // --- order: try each from the CMA state on the same stretch, keep the best MER
    let ntry = 25_000.min((nsym - ncma) / 2);
    eq.aim(&z, ncma);
    let mut best = (0u32, -99f32, eq.clone());
    for order in [16u32, 64, 256] {
        let mut e = eq.clone();
        let mer = e.dd(&z, ncma, ncma + ntry, order, knob("MU_DD1", 2e-4), None);
        r.mer_by_order.push((order, mer));
        if mer > best.1 {
            best = (order, mer, e);
        }
    }
    let (order, _, mut eq) = best;
    lap("order trial");
    // a wrong grid gives ~10–15 dB; locked 64-QAM needs ~22 dB and 256-QAM ~28 dB to decode
    let locked_mer = match order {
        16 => 14.0,
        64 => 19.0,
        _ => 24.0,
    };

    // --- the rest of the capture: decisions and the constellation
    let k0 = ncma + ntry;
    let mut pts = Vec::with_capacity(nsym - k0);
    // In blocks of 20 000 symbols. A decision-directed loop that loses lock (a burst of noise,
    // a cycle slip) can wander off for good; when a block's MER falls well below the best
    // block so far, the equaliser and phase loop are put back to the state after the last good
    // block. The MER reported is the median over the blocks.
    let block = 20_000;
    let mu = knob("MU_DD2", 1e-4);
    let mut good = eq.clone();
    let mut best_mer = f32::MIN;
    let mut mers = Vec::new();
    let mut restores = 0;
    let mut k = k0;
    while k < nsym {
        let k1 = (k + block).min(nsym);
        if k1 - k < 2000 {
            break;
        }
        let m = eq.dd(&z, k, k1, order, mu, Some(&mut pts));
        if m < best_mer - 4.0 && best_mer >= locked_mer {
            eq = good.clone();
            eq.aim(&z, k1);
            restores += 1;
        } else if m < locked_mer {
            // not locked yet: start the phase loop again
            eq.aim(&z, k1);
        } else {
            good = eq.clone();
            best_mer = best_mer.max(m);
        }
        mers.push(m);
        if knob("DIAG", 0.0) > 0.5 && mers.len() <= 30 {
            println!("block {} MER {m:.1} freq {:.2e} theta {:.2}", mers.len(), eq.freq, eq.theta);
        }
        k = k1;
    }
    let mut mer = if mers.is_empty() { 0.0 } else { median(&mers) };
    lap("decision-directed equaliser");
    // --- second pass on the phase. The loop above is causal: it can only react to phase noise
    // after it happened. Offline we can do better: take each symbol's residual phase against its
    // decision, smooth it with a centred (zero-lag) moving average, take that out, decide again.
    drop(z);
    let w = knob("SMOOTH", 8.0) as usize;
    let mut dec = Vec::new();
    if w > 0 && pts.len() > 4 * w {
        let mut smooth = vec![C32::new(0.0, 0.0); pts.len()];
        let (m2, d) = refine_phase(&pts, order, &[], w, Some(&mut smooth));
        if m2 > mer {
            r.notes.push(format!("phase smoothing: MER {mer:.1} → {m2:.1} dB"));
            mer = m2;
            dec = d;
            pts = smooth;
        }
    }
    if want_decisions && dec.is_empty() {
        let (top, scale) = (top_level(order), grid_scale(order));
        dec = pts.iter().map(|&p| Decision::of(p * scale, top)).collect();
    }
    lap("phase smoothing");
    if restores > 0 {
        r.notes.push(format!("equaliser restored {restores}× after losing lock"));
    }
    r.mer_db = mer;
    r.order = if mer >= locked_mer { order } else { 0 };
    r.notes.push(format!(
        "best grid {order}-QAM, MER {mer:.1} dB ({})",
        r.mer_by_order
            .iter()
            .map(|(o, m)| format!("{o}: {m:.1}"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    if knob("DIAG", 0.0) > 0.5 {
        diag(&pts, order);
    }
    // keep the last few thousand points for the plot
    let keep = 4000.min(pts.len());
    r.points = pts[pts.len() - keep..].to_vec();
    if want_decisions {
        r.symbols = pts;
        r.decisions = dec;
    }
    r
}

/// Symbols handled at a time by [`refine_phase`].
const REFINE_BLOCK: usize = 1024;

/// Zero-lag phase correction: takes each symbol's phase error against what was sent, averages it
/// over the symbol and its `w` neighbours on either side, takes that out and decides again.
///
/// Without `known` (empty) "what was sent" is the decision. Later passes give the symbols known
/// from packets that Reed-Solomon corrected (see `fec::TsDecoder`): inside a burst of phase noise
/// the decisions themselves go wrong and drag the phase estimate along with them; the known
/// symbols (about 3 in 4 at the HackRF's ~29 dB MER) don't.
///
/// Returns the MER (against the known symbols where known) and the decisions, and stores the
/// corrected points in `out`, if given.
pub fn refine_phase(
    pts: &[C32],
    order: u32,
    known: &[Decision],
    w: usize,
    out: Option<&mut [C32]>,
) -> (f32, Vec<Decision>) {
    let known_weight = knob("KNOWN_W", 16.0);
    let mut dec = vec![Decision::UNKNOWN; pts.len()];
    let part = part_len(pts.len(), REFINE_BLOCK);
    let mut points = out.map(|o| o.chunks_mut(part));
    let jobs = dec
        .chunks_mut(part)
        .enumerate()
        .map(|(i, d)| (i * part, d, points.as_mut().and_then(|p| p.next()).unwrap_or_default()))
        .collect();
    let sums = in_parallel(jobs, |(start, dec, out)| {
        refine_part(&Refine { pts, order, known, w, known_weight }, start, dec, out)
    });
    let (ss, es) = sums.iter().fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
    (mer(ss, es), dec)
}

/// The input of [`refine_phase`].
struct Refine<'a> {
    pts: &'a [C32],
    order: u32,
    known: &'a [Decision],
    w: usize,
    known_weight: f32,
}

avx2_twin! {
    /// [`refine_phase`] for the symbols from `start` that go into `dec` (and `out`, if that isn't
    /// empty). Returns the summed powers of the sent symbols and of the errors.
    fn refine_part(r: &Refine, start: usize, dec: &mut [Decision], out: &mut [C32]) -> (f64, f64) = refine_part_body
}
#[inline(always)]
fn refine_part_body(r: &Refine, start: usize, dec: &mut [Decision], out: &mut [C32]) -> (f64, f64) {
    let top = top_level(r.order);
    let scale = grid_scale(r.order);
    let n = r.pts.len();
    let (mut signal, mut error) = (0f64, 0f64);
    // for the block's symbols and `w` more on either side: the point (grid units) and the running
    // sum of (point · conj(sent)), whose angle is the phase error. Its length grows with |sent|²,
    // which is as it should be: outer points tell the phase best. The sum starts again for every
    // block and is in f64: over a whole capture the rounding errors would outgrow the short
    // stretches that are taken from it.
    let room = REFINE_BLOCK + 2 * r.w + 1;
    let (mut yr, mut yi) = (vec![0f32; room], vec![0f32; room]);
    let (mut pr, mut pi) = (vec![0f32; room], vec![0f32; room]);
    let (mut sr, mut si) = (vec![0f64; room], vec![0f64; room]);
    let (mut kx, mut ky) = (vec![0f32; room], vec![0f32; room]);
    let (mut ar, mut ai) = ([0f32; REFINE_BLOCK], [0f32; REFINE_BLOCK]);
    let (mut dx, mut dy, mut dm) = ([0f32; REFINE_BLOCK], [0f32; REFINE_BLOCK], [0f32; REFINE_BLOCK]);
    for (b, dec) in dec.chunks_mut(REFINE_BLOCK).enumerate() {
        let k0 = start + b * REFINE_BLOCK;
        let len = dec.len();
        let from = k0.saturating_sub(r.w);
        let to = (k0 + len + r.w).min(n);
        let m = to - from;
        for (i, p) in r.pts[from..to].iter().enumerate() {
            yr[i] = p.re * scale;
            yi[i] = p.im * scale;
        }
        kx[..m].fill(0.0);
        for (i, d) in r.known.iter().take(to).skip(from).enumerate() {
            kx[i] = d.x as f32;
            ky[i] = d.y as f32;
        }
        {
            let (yr, yi, kx, ky) = (&yr[..m], &yi[..m], &kx[..m], &ky[..m]);
            let (pr, pi) = (&mut pr[..m], &mut pi[..m]);
            for i in 0..m {
                let known = kx[i] != 0.0;
                let dx = if known { kx[i] } else { slice_axis(yr[i], top).0 };
                let dy = if known { ky[i] } else { slice_axis(yi[i], top).0 };
                // known symbols get a higher weight since they can't be wrong
                let weight = if known { r.known_weight } else { 1.0 };
                pr[i] = (yr[i] * dx + yi[i] * dy) * weight;
                pi[i] = (yi[i] * dx - yr[i] * dy) * weight;
            }
        }
        let (mut a, mut b) = (0f64, 0f64);
        for i in 0..m {
            a += pr[i] as f64;
            b += pi[i] as f64;
            sr[i + 1] = a;
            si[i + 1] = b;
        }
        let lead = k0 - from;
        if lead == r.w && to == k0 + len + r.w {
            // the whole window is there for all of the block's symbols
            let ends = 2 * r.w + 1;
            let (lo, hi) = (&sr[..len], &sr[ends..ends + len]);
            for (a, (lo, hi)) in ar.iter_mut().zip(lo.iter().zip(hi)) {
                *a = (hi - lo) as f32;
            }
            let (lo, hi) = (&si[..len], &si[ends..ends + len]);
            for (a, (lo, hi)) in ai.iter_mut().zip(lo.iter().zip(hi)) {
                *a = (hi - lo) as f32;
            }
        } else {
            for i in 0..len {
                let lo = (i + lead).saturating_sub(r.w);
                let hi = (i + lead + r.w + 1).min(m);
                ar[i] = (sr[hi] - sr[lo]) as f32;
                ai[i] = (si[hi] - si[lo]) as f32;
            }
        }
        // turn the points back, decide, and add up the powers in 8 lanes
        {
            let (yr, yi) = (&yr[lead..lead + len], &yi[lead..lead + len]);
            let (kx, ky) = (&kx[lead..lead + len], &ky[lead..lead + len]);
            let (ar, ai) = (&mut ar[..len], &mut ai[..len]);
            let (dx, dy, dm) = (&mut dx[..len], &mut dy[..len], &mut dm[..len]);
            let (ps, pe) = (&mut pr[..len], &mut pi[..len]);
            for i in 0..len {
                let size = (ar[i] * ar[i] + ai[i] * ai[i]).sqrt();
                // (0 for the angle of nothing: the point is then left as it is)
                let c = if size > 0.0 { ar[i] / size } else { 1.0 };
                let s = if size > 0.0 { ai[i] / size } else { 0.0 };
                ar[i] = yr[i] * c + yi[i] * s;
                ai[i] = yi[i] * c - yr[i] * s;
                let ((x, mx), (y, my)) = (slice_axis(ar[i], top), slice_axis(ai[i], top));
                (dx[i], dy[i], dm[i]) = (x, y, mx.min(my));
                let known = kx[i] != 0.0;
                let x = if known { kx[i] } else { x };
                let y = if known { ky[i] } else { y };
                let (ex, ey) = (x - ar[i], y - ai[i]);
                ps[i] = x * x + y * y;
                pe[i] = ex * ex + ey * ey;
            }
            for (i, d) in dec.iter_mut().enumerate() {
                *d = Decision::new(dx[i], dy[i], dm[i]);
            }
        }
        let mut power = [[0f32; 8]; 2];
        for (sum, v) in power.iter_mut().zip([&pr, &pi]) {
            for v in v[..len].chunks(8) {
                for (s, v) in sum.iter_mut().zip(v) {
                    *s += v;
                }
            }
        }
        signal += power[0].iter().sum::<f32>() as f64;
        error += power[1].iter().sum::<f32>() as f64;
        if !out.is_empty() {
            let at = k0 - start;
            for (i, o) in out[at..at + len].iter_mut().enumerate() {
                *o = C32::new(ar[i], ai[i]) * (1.0 / scale);
            }
        }
    }
    (signal, error)
}

/// Development: density plot of points (unit power) into a PNG.
pub fn save_png(pts: &[C32], path: &str) {
    let n = 400u32;
    let mut img = image::GrayImage::new(n, n);
    let mut acc = vec![0u32; (n * n) as usize];
    for p in pts {
        let x = ((p.re / 1.6 + 1.0) * 0.5 * n as f32) as i64;
        let y = ((1.0 - p.im / 1.6) * 0.5 * n as f32) as i64;
        if x >= 0 && y >= 0 && x < n as i64 && y < n as i64 {
            acc[(y as u32 * n + x as u32) as usize] += 1;
        }
    }
    let mx = *acc.iter().max().unwrap_or(&1) as f32;
    for (i, a) in acc.iter().enumerate() {
        let v = ((*a as f32 / mx).sqrt() * 255.0) as u8;
        img.put_pixel(i as u32 % n, i as u32 / n, image::Luma([v]));
    }
    let _ = img.save(path);
}

fn diag(pts: &[C32], order: u32) {
    save_png(&pts[pts.len() / 2..], "catv_dd.png");
    let top = top_level(order);
    let scale = grid_scale(order);
    let mut rings: std::collections::BTreeMap<i32, (f64, f64, usize)> = Default::default();
    for p in pts.iter().skip(pts.len() / 2) {
        let y = *p * scale;
        let d = C32::new(slice_axis(y.re, top).0, slice_axis(y.im, top).0);
        let e = y - d;
        let u = d / d.norm();
        let rad = (e * u.conj()).re;
        let tan = (e * u.conj()).im;
        let key = d.norm_sqr() as i32;
        let r = rings.entry(key).or_default();
        r.0 += (rad * rad) as f64;
        r.1 += (tan * tan) as f64;
        r.2 += 1;
    }
    for (k, (r, t, n)) in rings.iter().step_by(4) {
        println!(
            "ring |d|²={k:4}: rms radial {:.3} tangential {:.3} (n {n})",
            (r / *n as f64).sqrt(),
            (t / *n as f64).sqrt()
        );
    }
}

/// A transmitter, for the tests and the Microscope's example: sends the points `dec` at `rs` a
/// second as `n` samples at `fs`, `df` Hz beside the middle, with noise. It needs 40 points more
/// than fit into the samples.
pub fn transmit(dec: &[Decision], order: u32, fs: f64, rs: f64, df: f64, snr_db: f64, n: usize) -> Vec<C32> {
    let mut seed = 12345u64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 2000) as f32 / 1000.0 - 1.0
    };
    // symbols at 8 samples per symbol, then RRC, then to `fs` by linear interpolation
    let up = 8;
    let mut upv = vec![C32::new(0.0, 0.0); dec.len() * up];
    for (d, v) in dec.iter().zip(upv.iter_mut().step_by(up)) {
        *v = C32::new(d.x as f32, d.y as f32) / grid_scale(order);
    }
    let shaped = fir_parallel(&upv, &rrc_taps(up as f64, ROLLOFF, 10));
    let noise = 10f64.powf(-snr_db / 20.0) as f32 * 0.12;
    (0..n)
        .map(|i| {
            let t = i as f64 / fs * rs * up as f64 + 100.0;
            let k = t.floor() as usize;
            let mu = (t - k as f64) as f32;
            let s = shaped[k] * (1.0 - mu) + shaped[k + 1] * mu;
            let ph = 2.0 * std::f64::consts::PI * df * i as f64 / fs;
            s * C32::new(ph.cos() as f32, ph.sin() as f32) * 3.0 + C32::new(rnd(), rnd()) * noise
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Random symbols as an RRC-shaped QAM signal at `fs`, with a carrier offset and noise.
    fn synth(order: u32, fs: f64, rs: f64, df: f64, snr_db: f64, n: usize) -> (Vec<C32>, Vec<Decision>) {
        let levels = ((order as f64).sqrt() as i32) / 2;
        let mut seed = 12345u64;
        let mut at = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (2 * (seed % (2 * levels as u64)) as i32 - (2 * levels - 1)) as i8
        };
        let dec: Vec<_> = (0..(n as f64 / fs * rs) as usize + 40).map(|_| Decision { x: at(), y: at(), q: 255 }).collect();
        (transmit(&dec, order, fs, rs, df, snr_db, n), dec)
    }

    #[test]
    fn locks_256qam() {
        let (x, _) = synth(256, 20e6, 6.875e6, 3_000.0, 40.0, 600_000);
        let r = demodulate(&x, 20e6, None, false);
        eprintln!("{:#?}", r.notes);
        assert!((r.symbol_rate - 6.875e6).abs() < 2e3, "rate {}", r.symbol_rate);
        assert!((r.freq_offset - 3000.0).abs() < 200.0);
        assert_eq!(r.order, 256);
        assert!(r.mer_db > 26.0);
    }

    #[test]
    fn plain_and_avx2_agree() {
        let (x, _) = synth(256, 20e6, 6.9e6, 0.0, 30.0, 100_000);
        let taps: Vec<f32> = (0..64).flat_map(|i| [(i as f32 * 0.7).sin(); 2]).collect();
        let (mut a, mut b) = (vec![C32::default(); 1000], vec![C32::default(); 1000]);
        fir_part(&x, &taps, &mut a);
        fir_part_body(&x, &taps, &mut b, fir_sum);
        assert_eq!(a, b);
        let (fix, sps) = (Corrections { mean: x[0] * 0.01, beta: x[1] * 0.01, turn: 1e-4 }, 20.0 / 6.9);
        let (a, ppm) = gardner(&x, sps, &fix, 0.01);
        let (b, ppm2) = gardner_body(&x, sps, &fix, 0.01, fir_sum);
        assert_eq!((&a.re, &a.im, ppm), (&b.re, &b.im, ppm2));
        let (mut e, mut f) = (Equalizer::new(), Equalizer::new());
        let n = Equalizer::symbols(&a);
        assert_eq!(e.dd(&a, 0, n, 64, 1e-4, None), dd_body(&mut f, &a, 0, n, 64, 1e-4, None));
        assert_eq!((e.rr, e.ri, e.ir, e.ii, e.theta), (f.rr, f.ri, f.ir, f.ii, f.theta));
        let (mut da, mut db) = (vec![Decision::UNKNOWN; x.len()], vec![Decision::UNKNOWN; x.len()]);
        let r = Refine { pts: &x, order: 256, known: &[], w: 4, known_weight: 16.0 };
        assert_eq!(refine_part(&r, 0, &mut da, &mut []), refine_part_body(&r, 0, &mut db, &mut []));
        assert_eq!(da, db);
    }

    #[test]
    fn cos_sin_is_close() {
        for i in -700..=700 {
            let x = i as f32 / 100.0;
            let (c, s) = cos_sin(x);
            assert!((c - x.cos()).abs() < 2e-6 && (s - x.sin()).abs() < 2e-6, "{x}");
        }
    }

    #[test]
    fn refine_removes_phase_errors() {
        // a phase that swings by ±0.15 rad within 200 symbols, over several blocks
        let (_, sent) = synth(256, 20e6, 6.9e6, 0.0, 40.0, 20_000);
        let scale = grid_scale(256);
        let pts: Vec<C32> = sent
            .iter()
            .enumerate()
            .map(|(i, d)| C32::new(d.x as f32, d.y as f32) / scale * C32::from_polar(1.0, 0.15 * (i as f32 / 32.0).sin()))
            .collect();
        let wrong = |dec: &[Decision]| dec.iter().zip(&sent).filter(|(a, b)| a != b).count();
        let (_, plain) = refine_phase(&pts, 256, &[], 4, None);
        // three symbols in four known
        let known: Vec<Decision> = sent.iter().enumerate().map(|(i, &d)| if i % 4 == 3 { Decision::UNKNOWN } else { d }).collect();
        let mut out = vec![C32::default(); pts.len()];
        let (mer, helped) = refine_phase(&pts, 256, &known, 4, Some(&mut out));
        assert!(wrong(&plain) > 100);
        assert_eq!(wrong(&helped), 0);
        assert!(mer > 35.0, "{mer}");
        assert!((out[4000].re * scale - sent[4000].x as f32).abs() < 0.3);
    }

    #[test]
    fn locks_from_any_phase() {
        let (x, _) = synth(256, 20e6, 6.9e6, 1_000.0, 32.0, 600_000);
        for deg in (0..90).step_by(9) {
            let turn = C32::from_polar(1.0, (deg as f32).to_radians());
            let x: Vec<C32> = x.iter().map(|v| v * turn).collect();
            let r = demodulate(&x, 20e6, None, false);
            assert_eq!(r.order, 256, "{deg} degrees: {:?}", r.notes);
        }
    }

    #[test]
    fn aims_at_the_phase() {
        // points at 2 samples per symbol, the strobe's under the main tap
        let (_, dec) = synth(256, 20e6, 6.9e6, 0.0, 40.0, 10_000);
        let turn = C32::from_polar(1.0 / grid_scale(256), 0.6);
        let mut z = Split::default();
        for d in &dec {
            let v = C32::new(d.x as f32, d.y as f32) * turn;
            z.re.extend([0.0, v.re]);
            z.im.extend([0.0, v.im]);
        }
        let mut eq = Equalizer::new();
        eq.aim(&z, 2000);
        assert!((eq.theta - 0.6).abs() < 0.08, "{}", eq.theta);
    }

    #[test]
    fn mer_vs_snr() {
        for snr in [24.0, 27.0, 30.0, 33.0] {
            let (x, _) = synth(256, 20e6, 6.9e6, 1_400.0, snr, 600_000);
            let r = demodulate(&x, 20e6, None, false);
            eprintln!("snr param {snr}: {}", r.notes.last().unwrap());
        }
    }

    #[test]
    fn locks_64qam() {
        let (x, _) = synth(64, 20e6, 6.952e6, -7_000.0, 35.0, 600_000);
        let r = demodulate(&x, 20e6, None, false);
        eprintln!("{:#?}", r.notes);
        assert!((r.symbol_rate - 6.952e6).abs() < 2e3);
        assert_eq!(r.order, 64);
    }
}
