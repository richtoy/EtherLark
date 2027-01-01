//! The radio side of Zigbee and Thread at 2.4 GHz: from the signal to checked frames (IEEE 802.15.4,
//! O-QPSK, 250 kbit/s).
//!
//! ```text
//!  IQ ─▶ Ddc: one channel, 4 samples a µs ─▶ look for a pattern that repeats after 16 µs
//!                                                       │ the preamble: eight times the same symbol
//!                                                       ▼
//!                          frequency, start ─▶ 16 µs at a time: which of the 16 patterns is it?
//!                                                       │ 4 bits
//!                                                       ▼
//!                          start mark A7 ─▶ length ─▶ bytes ─▶ checksum ─▶ Frame
//! ```
//!
//! A symbol stands for 4 bits and is sent as 32 chips, 2 million a second. The even chips are half
//! waves in I, the odd ones in Q, half a chip pair later. So the arrow keeps its length and turns a quarter
//! per chip, one way or the other.

use crate::dsp::C32;
use std::f64::consts::{PI, TAU};

/// Samples a second in the channel: two per chip.
pub const RATE: f64 = 4e6;
/// Samples per symbol.
pub const SYMBOL: usize = 64;
/// Seconds per symbol.
pub const SYMBOL_S: f64 = 16e-6;
/// Symbols before the length: preamble and start mark.
const HEAD: usize = 10;
/// Half the width of a channel that must be received, Hz.
pub const HALF_WIDTH: f64 = 1.2e6;

/// The patterns of the 16 symbols, first chip in the highest bit. 1 to 7 are symbol 0 turned by 4
/// chips each time; 8 to 15 are 0 to 7 with every second chip inverted.
pub fn chips(symbol: u8) -> u32 {
    const ZERO: u32 = 0b1101_1001_1100_0011_0101_0010_0010_1110;
    let c = ZERO.rotate_right(4 * (symbol as u32 & 7));
    if symbol & 8 != 0 { c ^ 0x5555_5555 } else { c }
}

/// The transmitter's arrow for some symbols in a row, at `RATE`, `shift` samples later. Also for the examples and
/// the tests. The last half wave reaches two samples beyond the symbols.
pub fn waveform(symbols: &[u8], shift: f64) -> Vec<C32> {
    let mut out = vec![C32::new(0.0, 0.0); symbols.len() * SYMBOL + 2];
    for (k, &s) in symbols.iter().enumerate() {
        let c = chips(s);
        for i in 0..32 {
            let sign = if c >> (31 - i) & 1 == 1 { 1.0 } else { -1.0 };
            let at = k * SYMBOL + 2 * i;
            // a half wave is two chips long: four samples
            for (n, v) in out.iter_mut().enumerate().skip(at).take(5) {
                let t = n as f64 - shift - at as f64;
                if (0.0..4.0).contains(&t) {
                    let a = (sign * (PI * t / 4.0).sin()) as f32;
                    if i % 2 == 0 { v.re += a } else { v.im += a }
                }
            }
        }
    }
    out
}

/// The symbols of a whole transmission: preamble, start mark, length, bytes. Low half of a byte first.
pub fn symbols(frame: &[u8]) -> Vec<u8> {
    let mut all = vec![0u8, 0, 0, 0, 0xA7, frame.len() as u8];
    all.extend(frame);
    all.iter().flat_map(|b| [b & 15, b >> 4]).collect()
}

/// The checksum at the end of every frame (CRC-16 of the ITU, lowest bit first).
pub fn crc(b: &[u8]) -> u16 {
    b.iter().fold(0, |c, &b| (0..8).fold(c ^ b as u16, |c, _| if c & 1 == 1 { c >> 1 ^ 0x8408 } else { c >> 1 }))
}

// ---------------------------------------------------------------- one channel out of the band

/// Moves a channel to the middle, filters it and leaves 4 samples a µs.
pub struct Ddc {
    decim: usize,
    /// filter taps, already turning against the channel's offset; real and imaginary parts
    re: Vec<f32>,
    im: Vec<f32>,
    /// the last samples of the block before, then the new ones; real and imaginary parts apart, so that the processor
    /// can take several at a time
    x_re: Vec<f32>,
    x_im: Vec<f32>,
    /// turn of the next output, and from output to output
    turn: f64,
    step: f64,
}

impl Ddc {
    /// None if the rate isn't a multiple of 4 MHz.
    pub fn new(rate: f64, offset: f64) -> Option<Self> {
        let decim = (rate / RATE).round() as usize;
        if decim == 0 || (rate - decim as f64 * RATE).abs() > 1.0 {
            return None;
        }
        // sinc with a Hamming window; what folds back onto the channel starts at 2.8 MHz
        let n = 8 * decim + 1;
        let cut = 1.55e6 / rate;
        let (mut re, mut im, mut sum) = (Vec::new(), Vec::new(), 0.0);
        for k in 0..n {
            let t = k as f64 - (n / 2) as f64;
            let sinc = if t == 0.0 { 2.0 * cut } else { (TAU * cut * t).sin() / (PI * t) };
            let h = sinc * (0.54 - 0.46 * (TAU * k as f64 / (n - 1) as f64).cos());
            sum += h;
            // the samples are multiplied by this in order of time
            let a = -TAU * offset / rate * k as f64;
            re.push((h * a.cos()) as f32);
            im.push((h * a.sin()) as f32);
        }
        re.iter_mut().chain(&mut im).for_each(|v| *v /= sum as f32);
        Some(Self {
            decim,
            re,
            im,
            x_re: vec![0.0; n - 1],
            x_im: vec![0.0; n - 1],
            turn: 0.0,
            step: (-offset / RATE).rem_euclid(1.0),
        })
    }

    pub fn process(&mut self, x: &[C32], out: &mut Vec<C32>) {
        self.x_re.extend(x.iter().map(|v| v.re));
        self.x_im.extend(x.iter().map(|v| v.im));
        let count = (self.x_re.len() + 1).saturating_sub(self.re.len()).div_ceil(self.decim);
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
            // SAFETY: the processor has these instructions
            unsafe { self.filter_avx(count, out) };
            return;
        }
        self.filter(count, out);
    }

    /// The same with the wider vectors that nearly every PC since 2013 has: twice as fast.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn filter_avx(&mut self, count: usize, out: &mut Vec<C32>) {
        self.filter(count, out);
    }

    #[inline(always)]
    fn filter(&mut self, count: usize, out: &mut Vec<C32>) {
        let n = self.re.len();
        let turn = |t: f64| {
            let (s, c) = (t * TAU).sin_cos();
            C32::new(c as f32, s as f32)
        };
        // (exact at the start of each block, so rounding errors can't grow)
        let (mut w, step) = (turn(self.turn), turn(self.step));
        for k in 0..count {
            let at = k * self.decim;
            let (a, b) = (&self.x_re[at..at + n], &self.x_im[at..at + n]);
            let y = dot(a, b, &self.re, &self.im);
            out.push(y * w);
            w *= step;
        }
        self.turn = (self.turn + self.step * count as f64).fract();
        let used = (count * self.decim).min(self.x_re.len());
        self.x_re.drain(..used);
        self.x_im.drain(..used);
    }
}

/// Sum of (a + jb)(c + jd), eight at a time so that the compiler uses the vector unit.
#[inline(always)]
fn dot(a: &[f32], b: &[f32], c: &[f32], d: &[f32]) -> C32 {
    let (mut re, mut im) = ([0f32; 8], [0f32; 8]);
    let whole = a.len() / 8 * 8;
    for (((a, b), c), d) in a.chunks_exact(8).zip(b.chunks_exact(8)).zip(c.chunks_exact(8)).zip(d.chunks_exact(8)) {
        for i in 0..8 {
            re[i] += a[i] * c[i] - b[i] * d[i];
        }
        for i in 0..8 {
            im[i] += a[i] * d[i] + b[i] * c[i];
        }
    }
    let mut y = C32::new(re.iter().sum(), im.iter().sum());
    for i in whole..a.len() {
        y += C32::new(a[i], b[i]) * C32::new(c[i], d[i]);
    }
    y
}

// ---------------------------------------------------------------- the patterns

/// The 16 patterns as they are received, for two places of the samples half a sample apart.
struct Patterns {
    /// by place and symbol: real parts, then the negative imaginary parts (for the comparison)
    of: [[([f32; SYMBOL], [f32; SYMBOL]); 16]; 2],
}

impl Patterns {
    fn new() -> Self {
        let of = [0.0, 0.5].map(|shift| {
            std::array::from_fn(|s| {
                // with itself before and after, for the half wave that reaches over the border: wrong for other
                // neighbours, but that is one chip of 32
                let w = waveform(&[s as u8; 3], shift);
                let w = &w[SYMBOL..2 * SYMBOL];
                let size = w.iter().map(|v| v.norm_sqr()).sum::<f32>().sqrt();
                (std::array::from_fn(|i| w[i].re / size), std::array::from_fn(|i| -w[i].im / size))
            })
        });
        Self { of }
    }
}

/// A symbol's samples, with the frequency error taken out.
struct Cut {
    re: [f32; SYMBOL],
    im: [f32; SYMBOL],
    power: f32,
}

/// `turns`: where the error's turn is at sample `at`; `step`: how much of a turn it makes per sample.
fn cut(z: &[C32], at: usize, turns: f64, step: f64) -> Cut {
    let mut c = Cut { re: [0.0; SYMBOL], im: [0.0; SYMBOL], power: 0.0 };
    let turn = |t: f64| {
        let (s, c) = (-t * TAU).sin_cos();
        C32::new(c as f32, s as f32)
    };
    let (mut w, d) = (turn(turns), turn(step));
    for (i, v) in z[at..at + SYMBOL].iter().enumerate() {
        let y = v * w;
        w *= d;
        c.re[i] = y.re;
        c.im[i] = y.im;
        c.power += v.norm_sqr();
    }
    c
}

// ---------------------------------------------------------------- frames

/// A frame as it was received.
#[derive(Clone, Debug)]
pub struct Frame {
    /// first sample of the preamble, and the end, seconds of signal
    pub start: f64,
    pub end: f64,
    /// without the length, with the checksum
    pub bytes: Vec<u8>,
    pub crc_ok: bool,
    /// strength, dBFS, and over the noise
    pub level_db: f32,
    pub snr_db: f32,
    /// frequency error, Hz
    pub offset: f32,
    /// how well the patterns fitted, 0 to 1
    pub fit: f32,
}

/// What the Microscope wants to see besides.
#[derive(Clone, Debug, Default)]
pub struct Trace {
    /// place of each symbol in the samples, from the first one that was read
    pub at: Vec<f64>,
    pub symbols: Vec<u8>,
    /// for each: how much it looked like each of the 16
    pub likeness: Vec<[f32; 16]>,
    /// 32 chips as received, each -1 to 1, by symbol
    pub chips: Vec<[f32; 32]>,
    /// the frequency error, in turns per sample
    pub step: f64,
}

enum Found {
    Frame(Box<Frame>, usize),
    /// it goes on beyond the samples that are here
    NeedMore,
    Nothing,
}

/// Places compared per step of the search.
const HOP: usize = 32;
/// Steps that are added up, twice the length of a symbol in all.
const HOPS: usize = 4;
/// How alike two symbols in a row must be (0 to 1, squared). Noise reaches 0.1 once in many seconds.
const ALIKE: f32 = 0.2;
/// To tell a plain carrier from the preamble: 3 µs, where the preamble is least like itself (3 %).
const STEADY: usize = 12;

/// Decodes one channel.
pub struct Demod {
    patterns: Patterns,
    /// samples not done yet; the first has number `first`
    z: Vec<C32>,
    first: u64,
    /// next place to search, in `z`
    pos: usize,
    /// of the last steps: the likeness, and the power now and a symbol before
    sums: [(C32, f32, f32); HOPS],
    /// powers of the last blocks of 16 µs, for the noise
    blocks: Vec<f32>,
    noise: f32,
    /// a steady carrier in the middle of the channel, as the slow mean of the samples, and from how many blocks
    carrier: (C32, f32),
    /// blocks seen, and those that were busy
    pub seen: u64,
    pub busy: u64,
    /// transmissions that started right, but had a bad checksum or a nonsense length
    pub broken: u64,
}

impl Demod {
    pub fn new() -> Self {
        Self {
            patterns: Patterns::new(),
            z: Vec::new(),
            first: 0,
            pos: SYMBOL,
            sums: [(C32::new(0.0, 0.0), 0.0, 0.0); HOPS],
            blocks: Vec::new(),
            noise: 0.0,
            carrier: (C32::new(0.0, 0.0), 0.0),
            seen: 0,
            busy: 0,
            broken: 0,
        }
    }

    pub fn noise_db(&self) -> f32 {
        10.0 * self.noise.max(1e-12).log10()
    }

    /// Takes samples at `RATE`, adds the frames that are complete.
    pub fn process(&mut self, x: &[C32], out: &mut Vec<Frame>) {
        // The HackRF itself makes steady carriers at 2420, 2440 and 2460 MHz, right in the middle of channels 14,
        // 18 and 22. Taken out here: they hide the noise and weak frames. (A frame is over long before the mean
        // follows it, and its chips are as often on one side as on the other.)
        let new = self.z.len();
        for b in x.chunks(SYMBOL) {
            let (mean, n) = &mut self.carrier;
            *n = (*n + 1.0).min(64.0);
            *mean += (b.iter().sum::<C32>() / b.len() as f32 - *mean) / *n;
            let mean = *mean;
            self.z.extend(b.iter().map(|v| v - mean));
        }
        let mut n = new;
        while n + SYMBOL <= self.z.len() {
            self.measure(n);
            n += SYMBOL;
        }
        while self.pos + HOP <= self.z.len() {
            let mut s = (C32::new(0.0, 0.0), 0.0, 0.0);
            for (a, b) in self.z[self.pos..self.pos + HOP].iter().zip(&self.z[self.pos - SYMBOL..]) {
                s.0 += a * b.conj();
                s.1 += a.norm_sqr();
                s.2 += b.norm_sqr();
            }
            let n = self.pos / HOP % HOPS;
            let before = std::mem::replace(&mut self.sums[n], s);
            let all = self.sums.iter().fold((C32::new(0.0, 0.0), 0.0, 0.0), |a, s| (a.0 + s.0, a.1 + s.1, a.2 + s.2));
            if all.0.norm_sqr() > ALIKE * all.1 * all.2 && all.1 > 0.0 && !self.steady(self.pos + HOP, all.0) {
                let end = self.pos + HOP;
                match self.receive(end, all.0, None) {
                    Found::NeedMore => {
                        self.sums[n] = before;
                        break;
                    }
                    Found::Nothing => self.pos += HOP,
                    Found::Frame(f, to) => {
                        self.broken += !f.crc_ok as u64;
                        // after a broken one the next may start anywhere, such as inside it
                        self.pos = if f.crc_ok { to / HOP * HOP } else { self.pos + 8 * HOP };
                        self.sums = [(C32::new(0.0, 0.0), 0.0, 0.0); HOPS];
                        out.push(*f);
                    }
                }
            } else {
                self.pos += HOP;
            }
        }
        // what may still be needed: the preamble of a frame found in the next step, and a little before it
        let old = self.pos.saturating_sub(8 * SYMBOL).min(self.z.len()) / (HOP * HOPS) * (HOP * HOPS);
        self.z.drain(..old);
        self.first += old as u64;
        self.pos -= old;
    }

    /// Is it a plain carrier before `end`? That is as much alike at every distance, a preamble only after a whole
    /// symbol (`alike`). Compared with each other, because noise makes both smaller.
    fn steady(&self, end: usize, alike: C32) -> bool {
        let b = &self.z[end.saturating_sub(HOP * HOPS)..end];
        let near: C32 = b[STEADY..].iter().zip(b).map(|(a, b)| a * b.conj()).sum();
        near.norm() > 0.5 * alike.norm()
    }

    /// Follows the noise: the level that a fifth of the time stays below.
    fn measure(&mut self, from: usize) {
        let p = self.z[from..from + SYMBOL].iter().map(|v| v.norm_sqr()).sum::<f32>() / SYMBOL as f32;
        self.seen += 1;
        self.busy += (p > self.noise * 4.0 && self.noise > 0.0) as u64;
        self.blocks.push(p);
        // (the first value comes sooner, for the frames of the first moments)
        if self.blocks.len() == if self.noise == 0.0 { 100 } else { 1000 } {
            let n = self.blocks.len() / 5;
            let (_, &mut low, _) = self.blocks.select_nth_unstable_by(n, f32::total_cmp);
            self.noise = if self.noise == 0.0 { low } else { self.noise * 0.8 + low * 0.2 };
            self.blocks.clear();
        }
    }

    /// Reads a frame whose preamble has been going on for the last two or three symbols before `end`.
    /// `alike`: the sum of the comparison, whose angle tells the frequency.
    fn receive(&self, end: usize, alike: C32, mut trace: Option<&mut Trace>) -> Found {
        let z = &self.z;
        let from = end.saturating_sub(SYMBOL * 3 / 2);
        if from + 4 * SYMBOL > z.len() {
            return Found::NeedMore;
        }
        // ---- where does a symbol begin, and how far is the frequency off? The angle leaves a choice:
        // a whole turn more or less between two symbols looks the same
        let part = alike.arg() as f64 / TAU;
        let mut best = (0.0f32, 0usize, 0.0f64);
        let (re, im) = &self.patterns.of[0][0];
        for whole in -3..=3 {
            let step = (part + whole as f64) / SYMBOL as f64;
            // the samples without this error, once for all places
            let c = [cut(z, from, 0.0, step), cut(z, from + SYMBOL, step * SYMBOL as f64, step)];
            let (a, b) = (c.each_ref().map(|c| c.re).concat(), c.each_ref().map(|c| c.im).concat());
            for t in 0..SYMBOL {
                let m = dot(&a[t..t + SYMBOL], &b[t..t + SYMBOL], re, im).norm_sqr();
                if m > best.0 {
                    best = (m, t, step);
                }
            }
        }
        let (match_, t, mut step) = best;
        let mut at = from + t;
        let power = |at: usize| z[at..at + SYMBOL].iter().map(|v| v.norm_sqr()).sum::<f32>();
        if match_ < 0.25 * power(at) {
            return Found::Nothing;
        }

        // ---- symbol by symbol
        let (mut half, mut drift, mut turns) = (0usize, 0.0f32, 0.0f64);
        let mut last: Option<C32> = None;
        let (mut zeros, mut mark) = (0usize, false);
        let (mut nibbles, mut wanted) = (Vec::<u8>::new(), usize::MAX);
        let (mut fit, mut count, mut strength) = (0.0f32, 0usize, 0.0f32);
        let mut start = at;
        while nibbles.len() < wanted {
            if at + SYMBOL + 2 > z.len() {
                return Found::NeedMore;
            }
            let c = cut(z, at, turns, step);
            let like: [C32; 16] = std::array::from_fn(|s| {
                let (re, im) = &self.patterns.of[half][s];
                dot(&c.re, &c.im, re, im)
            });
            let s = (0..16).max_by(|&a, &b| like[a].norm_sqr().total_cmp(&like[b].norm_sqr())).unwrap_or(0);
            let good = like[s].norm_sqr() / c.power.max(1e-20);

            // ---- is it where it should be in the message?
            if !mark {
                match (s, zeros) {
                    (0, ..HEAD) => {
                        zeros += 1;
                        if zeros == 1 {
                            start = at;
                        }
                    }
                    (7, 1..) => mark = true,
                    _ => return Found::Nothing,
                }
            } else {
                nibbles.push(s as u8);
                if nibbles.len() == 1 && s != 10 {
                    return Found::Nothing;
                }
                if nibbles.len() == 3 {
                    let len = (nibbles[1] | nibbles[2] << 4) as usize & 127;
                    // the shortest is a confirmation
                    if len < 5 {
                        return Found::Nothing;
                    }
                    wanted = 3 + 2 * len;
                }
            }
            fit += good;
            strength += c.power / SYMBOL as f32;
            count += 1;
            if let Some(t) = trace.as_deref_mut() {
                let (re, im) = &self.patterns.of[half][s];
                let size = c.power.sqrt().max(1e-12);
                t.at.push(at as f64 + half as f64 / 2.0);
                t.symbols.push(s as u8);
                t.likeness.push(like.map(|v| v.norm() / size));
                // turned so that the first chips lie in I: what was sent, as it arrived
                let back = like[s].conj() / like[s].norm().max(1e-12);
                let scale = re.iter().chain(im).map(|v| v.abs()).fold(0.0, f32::max) * like[s].norm().max(1e-12);
                t.chips.push(std::array::from_fn(|i| {
                    // the top of the half wave is two samples after its start
                    let n = (2 * i + 2).min(SYMBOL - 1);
                    let v = C32::new(c.re[n], c.im[n]) * back / scale;
                    if i % 2 == 0 { v.re } else { v.im }
                }));
            }

            // ---- follow the frequency: the same angle is expected at every symbol
            if let Some(l) = last {
                let err = (like[s] * l.conj()).arg() as f64 / TAU;
                // quick at first, as the angle of the preamble was rough
                step += err / SYMBOL as f64 * if count < 6 { 0.4 } else { 0.1 };
            }
            last = Some(like[s]);

            // ---- and the clock: compare half a sample earlier and later
            let (re, im) = &self.patterns.of[1 - half][s];
            let at_half = |from: usize| {
                let c = cut(z, from, 0.0, step);
                dot(&c.re, &c.im, re, im).norm_sqr() / c.power.max(1e-20)
            };
            let (early, late) = if half == 0 { (at_half(at - 1), at_half(at)) } else { (at_half(at), at_half(at + 1)) };
            drift = drift * 0.85 + (late - early) / good.max(0.05) * 0.15;
            // (a quarter of a sample off makes a difference of about this)
            if drift.abs() > 0.06 && count > 2 {
                let now = 2 * at + half;
                let next = if drift > 0.0 { now + 1 } else { now - 1 };
                (at, half) = (next / 2, next % 2);
                drift = 0.0;
            }
            // the turn goes on without a jump
            turns = (turns + step * SYMBOL as f64).fract();
            at += SYMBOL;
        }
        let bytes: Vec<u8> = nibbles[3..].chunks(2).map(|n| n[0] | n[1] << 4).collect();
        let (body, sum) = bytes.split_at(bytes.len() - 2);
        let crc_ok = crc(body) == u16::from_le_bytes([sum[0], sum[1]]);
        if let Some(t) = trace {
            t.step = step;
        }
        // the preamble has eight symbols; the first were over before it was found
        let missed = 8usize.saturating_sub(zeros);
        let level = strength / count as f32;
        let time = |n: usize| (self.first + n as u64) as f64 / RATE;
        let level_db = 10.0 * level.max(1e-12).log10();
        Found::Frame(
            Box::new(Frame {
                start: time(start) - missed as f64 * SYMBOL_S,
                end: time(at),
                crc_ok,
                level_db,
                snr_db: 10.0 * ((level - self.noise).max(level * 1e-3) / self.noise.max(1e-12)).log10(),
                offset: (step * RATE) as f32,
                fit: fit / count as f32,
                bytes,
            }),
            at,
        )
    }
}

/// Reads the first frame in `z` once more, keeping what is seen on the way.
pub fn explain(z: &[C32]) -> Option<(Frame, Trace)> {
    let mut d = Demod::new();
    d.z = z.to_vec();
    while d.pos + 4 * HOP <= z.len() {
        let mut all = (C32::new(0.0, 0.0), 0.0f32, 0.0f32);
        for (a, b) in z[d.pos..d.pos + 4 * HOP].iter().zip(&z[d.pos - SYMBOL..]) {
            all = (all.0 + a * b.conj(), all.1 + a.norm_sqr(), all.2 + b.norm_sqr());
        }
        if all.0.norm_sqr() > ALIKE * all.1 * all.2 {
            let mut t = Trace::default();
            if let Found::Frame(f, _) = d.receive(d.pos + 4 * HOP, all.0, Some(&mut t)) {
                if f.crc_ok {
                    return Some((*f, t));
                }
            }
        }
        d.pos += HOP;
    }
    None
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::explain::noise::{Rng, noise};

    /// Adds a frame's signal to `x` (any rate that is a multiple of 4 MHz), `offset` Hz beside the middle.
    /// `clock`: the transmitter's clock error, in millionths.
    pub fn add(x: &mut [C32], rate: f64, at: f64, offset: f64, level: f32, body: &[u8], clock: f64) {
        super::super::example::transmit(x, rate, at, offset, level, body, clock);
    }

    fn with_sum(b: &[u8]) -> Vec<u8> {
        let mut b = b.to_vec();
        b.extend(crc(&b).to_le_bytes());
        b
    }

    #[test]
    fn patterns_are_those_of_the_standard() {
        // symbols 1, 8 and 15 of the table in IEEE 802.15.4, section 12.2.4
        assert_eq!(chips(1), 0b1110_1101_1001_1100_0011_0101_0010_0010);
        assert_eq!(chips(8), 0b1000_1100_1001_0110_0000_0111_0111_1011);
        assert_eq!(chips(15), 0b1100_1001_0110_0000_0111_0111_1011_1000);
        // the check value of this CRC
        assert_eq!(crc(b"123456789"), 0x2189);
    }

    /// Share of frames that arrive, at some signal to noise ratio in 2 MHz.
    fn arrive(snr: f32, offset: f64, clock: f64, len: usize, tries: usize) -> usize {
        let mut rng = Rng(7 + len as u64);
        // noise with power 1 in 2 MHz is 2 in 4 MHz
        let mut x = noise(40_000 + tries * 20_000, 0.1, &mut rng);
        let level = (0.02f32 / 2.0 * 10f32.powf(snr / 10.0)).sqrt();
        let body: Vec<u8> = (0..len as u8).map(|i| i.wrapping_mul(37) ^ 0x5A).collect();
        let all = with_sum(&body);
        for k in 0..tries {
            add(&mut x, RATE, 0.0075 + k as f64 * 0.005 + k as f64 * 0.13e-6, offset, level, &all, clock);
        }
        let (mut d, mut got) = (Demod::new(), Vec::new());
        for b in x.chunks(5_000) {
            d.process(b, &mut got);
        }
        assert!(got.iter().filter(|f| f.crc_ok).all(|f| f.bytes == all));
        got.iter().filter(|f| f.crc_ok).count()
    }

    #[test]
    fn frames_arrive() {
        assert_eq!(arrive(15.0, 0.0, 0.0, 20, 20), 20);
        // long ones, with the worst errors that the standard allows, and the receiver's on top
        for (f, c) in [(140e3, 60.0), (-140e3, -60.0), (31e3, 40.0)] {
            assert_eq!(arrive(12.0, f, c, 120, 20), 20, "{f} Hz");
        }
        // weak, but not too weak
        let n = arrive(3.0, 50e3, 20.0, 40, 40);
        assert!(n >= 36, "{n} of 40");
    }

    #[test]
    fn nothing_in_noise_or_in_other_signals() {
        let (mut d, mut got) = (Demod::new(), Vec::new());
        d.process(&noise(4_000_000, 0.1, &mut Rng(3)), &mut got);
        // a carrier looks the same after 16 µs, too
        let tone: Vec<C32> = (0..400_000).map(|n| C32::from_polar(0.5, n as f32 * 0.7 % std::f32::consts::TAU)).collect();
        d.process(&tone, &mut got);
        assert!(got.is_empty(), "{got:?}");
    }

    /// The HackRF's own carriers: in the middle of channels 14, 18 and 22. Ten times as strong as the frames here.
    #[test]
    fn beside_a_carrier() {
        let body = with_sum(b"made up, of course");
        let mut x = noise(1_200_000, 0.05, &mut Rng(6));
        for k in 0..20 {
            add(&mut x, RATE, 0.02 + 0.012 * k as f64, 30e3, 0.15, &body, 10.0);
        }
        x.iter_mut().for_each(|v| *v += C32::new(0.3, 0.37));
        let (mut d, mut got) = (Demod::new(), Vec::new());
        x.chunks(3_333).for_each(|x| d.process(x, &mut got));
        assert_eq!(got.iter().filter(|g| g.crc_ok).count(), 20);
        assert!((got[9].level_db + 16.0).abs() < 1.0 && (got[9].snr_db - 7.0).abs() < 1.0, "{:?}", got[9]);
        let alike = |z: &[C32], end: usize| (end - 128..end).map(|n| z[n] * z[n - SYMBOL].conj()).sum::<C32>();
        // one elsewhere can't be taken out, but isn't taken for a preamble either
        let steady: Vec<C32> = (0..4096).map(|n| C32::from_polar(0.3, n as f32 * 0.5 % std::f32::consts::TAU)).collect();
        d.z = steady;
        assert!(d.steady(2048, alike(&d.z, 2048)));
        d.z = phy_preamble();
        assert!(!d.steady(300, alike(&d.z, 300)));
    }

    fn phy_preamble() -> Vec<C32> {
        let mut x = vec![C32::new(0.0, 0.0); 2000];
        add(&mut x, RATE, 0.0, 40e3, 0.3, &with_sum(b"made up"), 0.0);
        x
    }

    /// Four channels at once, as the HackRF gives them.
    #[test]
    fn out_of_a_wide_band() {
        let rate = 20e6;
        let mut x = noise(800_000, 0.03, &mut Rng(5));
        let body = with_sum(b"made up, of course");
        let places = [-7.5e6, -2.5e6, 2.5e6, 7.5e6];
        for (k, &f) in places.iter().enumerate() {
            add(&mut x, rate, 0.022 + 0.0001 * k as f64, f + 20e3, 0.05, &body, 10.0);
        }
        for &f in &places {
            let (mut c, mut d) = (Ddc::new(rate, f).unwrap(), Demod::new());
            let mut got = Vec::new();
            for b in x.chunks(65_537) {
                let mut z = Vec::new();
                c.process(b, &mut z);
                d.process(&z, &mut got);
            }
            assert_eq!(got.len(), 1, "{f}");
            let g = &got[0];
            assert!(g.crc_ok && (g.offset - 20e3).abs() < 2e3 && g.fit > 0.7, "{g:?}");
            assert!((g.start - 0.022).abs() < 0.0005 && (g.level_db + 26.0).abs() < 1.5, "{g:?}");
        }
    }

    /// How fast it is: `cargo test --release zigbee::phy::tests::speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn speed() {
        let x = noise(20_000_000, 0.03, &mut Rng(5));
        let (mut c, mut d) = (Ddc::new(20e6, 7.5e6).unwrap(), Demod::new());
        let mut z = Vec::new();
        let t = std::time::Instant::now();
        x.chunks(131_072).for_each(|b| c.process(b, &mut z));
        println!("filter {:?} for a second", t.elapsed());
        let t = std::time::Instant::now();
        d.process(&z, &mut Vec::new());
        println!("search {:?}", t.elapsed());
        // (noise 0.03: also one that is hardly above it)
        for (hz, level) in [(0.0, 0.3), (200e3, 0.3), (700.0, 0.05), (200e3, 0.03), (-90e3, 0.02), (40e3, 0.015)] {
            let tone: Vec<C32> = z.iter().enumerate().map(|(n, v)| v + C32::from_polar(level, (n as f64 * hz / RATE).fract() as f32 * std::f32::consts::TAU)).collect();
            let t = std::time::Instant::now();
            Demod::new().process(&tone, &mut Vec::new());
            println!("search beside a carrier at {hz} Hz, {level}: {:?}", t.elapsed());
        }
    }
}
