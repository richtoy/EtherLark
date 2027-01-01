//! From the signal of one AIS channel to the bytes of its messages.
//!
//! The frequency jumps by 2400 Hz to either side, 9600 times a second, with soft edges (GMSK). One
//! transmission lasts 27 ms ("a slot"), or a few of them:
//!
//! ```text
//!  | 0101…    | 01111110  | message and checksum         | 01111110 |
//!  | 24 bits  | flag      | 168 bits, or up to 1000      | flag     |
//! ```
//!
//! * A jump of the frequency means 0, staying where it is means 1 (NRZI). So it doesn't matter which
//!   of the two frequencies is which.
//! * After five 1s the sender puts in a 0, which the receiver takes out again. So six 1s in a row can
//!   only be a flag.
//!
//! ```text
//!  channel, 48 kHz ─▶ frequency ─▶ search for 0101… and the flag ─▶ where, how far off the frequency
//!         └──────────────────────▶ most likely row of symbols (Viterbi) ─▶ bits ─▶ bytes, checksum
//! ```
//!
//! The search looks at the frequency only. Reading uses the whole signal: the phase tells much more
//! than the frequency when the signal is weak. For every recent row of symbols one candidate is
//! followed, each with its own idea of the carrier's phase, and the one that fits best wins.

use crate::dsp::C32;
use crate::dsp::filters::{DecimFirC, design_lowpass};
use std::sync::LazyLock;

/// Rate of the channel's signal, samples per second.
pub const RATE: f64 = 48_000.0;
pub const BAUD: f64 = 9600.0;
/// Samples per symbol
pub const SPS: usize = 5;
/// The flag and the last part of the 0101… before it: this is what the search looks for.
const KNOWN: usize = 24;
/// Symbols of the longest transmission, five slots, without the 0101… before it
const LONGEST: usize = 1256;
/// Symbols in which most messages end (one slot)
const SLOT: usize = 232;
/// Samples that must follow the start of the known symbols before they are looked at
const AHEAD: usize = (KNOWN + LONGEST + 4) * SPS;
/// ... and that are kept before it
const BEHIND: usize = 16 * SPS;
/// How well the known symbols have to fit, 1 = exactly. In pure noise this lets a few a second
/// through; the checksum sorts those out.
const FIT: f32 = 0.72;
/// Tuning errors up to here are followed, Hz.
const MAX_OFFSET: f32 = 3_000.0;
/// Half the bandwidth for the search, and the filter's edge
const PASS: f64 = 6_500.0;
const EDGE: f64 = 3_500.0;

/// One received message.
#[derive(Clone, Debug)]
pub struct Burst {
    /// the message without its checksum
    pub bytes: Vec<u8>,
    /// where the flag's first symbol starts, in samples since the beginning
    pub at: f64,
    /// of the sender, beside the channel's middle, Hz
    pub offset_hz: f32,
    pub level_db: f32,
    /// symbols from the flag's first to the closing flag's last: true = the higher frequency
    pub symbols: Vec<bool>,
    /// the symbol before those
    pub before: bool,
}

/// The phase of a sender over one symbol, which the last three symbols decide: how many turns since
/// its start, for each of the 8 combinations (newest symbol in the lowest bit).
struct Shapes {
    wave: [[C32; SPS]; 8],
    /// the frequency over each of the known symbols, as the search expects it; for 0101… that ends
    /// in 1 and that ends in 0
    jumps: [[f32; KNOWN]; 2],
    /// the known symbols themselves
    known: [[bool; KNOWN]; 2],
}

/// The part of a symbol's turn that has happened `t` symbols after it began to show, 0 to 1. It is
/// spread over three symbols: a step of the frequency behind a Gaussian filter with BT = 0.4.
pub fn turned(t: f64) -> f64 {
    static SUM: LazyLock<Vec<f64>> = LazyLock::new(|| {
        // the Gaussian's width, in symbols
        let sigma = 2f64.ln().sqrt() / (std::f64::consts::TAU * 0.4);
        let n = 3 * 64;
        let bell: Vec<f64> = (-96..=96).map(|i| (-(i as f64 / 64.0 / sigma).powi(2) / 2.0).exp()).collect();
        // the symbol itself is the middle one of the three
        let soft = |t: f64| (0..64).map(|k| t - 1.0 - (k as f64 + 0.5) / 64.0).map(|d| bell.get((d * 64.0 + 96.0).round() as usize).copied().unwrap_or(0.0)).sum::<f64>();
        let mut sum = vec![0.0; n + 1];
        for i in 0..n {
            sum[i + 1] = sum[i] + soft((i as f64 + 0.5) / 64.0);
        }
        let all = sum[n];
        sum.iter().map(|s| s / all).collect()
    });
    let x = t.clamp(0.0, 3.0) * 64.0;
    let i = (x as usize).min(SUM.len() - 2);
    SUM[i] + (x - i as f64) * (SUM[i + 1] - SUM[i])
}

static SHAPES: LazyLock<Shapes> = LazyLock::new(|| {
    let sign = |up: bool| if up { 1.0 } else { -1.0 };
    let wave = std::array::from_fn(|s| {
        std::array::from_fn(|k| {
            let t = k as f64 / SPS as f64;
            // a symbol turns the phase by a quarter
            let turn: f64 = (0..3).map(|i| sign(s >> i & 1 == 1) * turned(t + i as f64)).sum();
            C32::from_polar(1.0, (turn * std::f64::consts::FRAC_PI_2) as f32)
        })
    });
    let known = [1, 0].map(|last| {
        // bits: …0101 or …1010, then the flag 01111110; a 0 changes the frequency
        let bits: Vec<bool> = (0..KNOWN).map(|k| if k < KNOWN - 8 { (KNOWN - 9 - k) % 2 != last } else { k != KNOWN - 8 && k != KNOWN - 1 }).collect();
        let mut up = true;
        std::array::from_fn(|k| {
            up ^= k > 0 && !bits[k];
            up
        })
    });
    let jumps = known.map(|k: [bool; KNOWN]| {
        let (near, own) = (turned(1.0), turned(2.0) - turned(1.0));
        std::array::from_fn(|i| {
            // (before the first one is a symbol that the pattern doesn't know: take its opposite's half)
            let at = |j: usize| sign(k[j]);
            let left = if i == 0 { 0.0 } else { at(i - 1) };
            let right = if i + 1 == KNOWN { 0.0 } else { at(i + 1) };
            (own * at(i) + near * (left + right)) as f32
        })
    });
    Shapes { wave, jumps, known }
});

/// A place where the known symbols seem to be.
struct Start {
    /// of the first known symbol, in samples of `Channel::iq`
    at: f64,
    offset_hz: f32,
    /// which of the two patterns, and is it upside down?
    pattern: usize,
    flip: bool,
}

/// The receiver of one channel.
pub struct Channel {
    filter: DecimFirC,
    delay: usize,
    filtered: Vec<C32>,
    last: C32,
    /// the channel's newest signal; the first sample is number `first`
    iq: Vec<C32>,
    first: u64,
    /// running sum of the frequency, Hz: `sum[i]` is that of all samples before `iq[i]`
    sum: Vec<f32>,
    /// next place for the search, as an index of `iq`
    next: usize,
    /// places that were looked at closely, for the tests
    pub tried: u64,
}

impl Default for Channel {
    fn default() -> Self {
        let taps = design_lowpass(RATE, PASS, EDGE, 255);
        let delay = taps.len() / 2;
        Self {
            filter: DecimFirC::new(taps, 1),
            delay,
            filtered: Vec::new(),
            last: C32::new(1.0, 0.0),
            iq: Vec::new(),
            first: 0,
            sum: vec![0.0],
            next: BEHIND,
            tried: 0,
        }
    }
}

impl Channel {
    /// Takes the next samples and hands over the messages that are complete. They come a bit later
    /// than they could ([`AHEAD`], 0.13 s): then there is no need to wait for the long ones.
    pub fn process(&mut self, x: &[C32], out: &mut Vec<Burst>) {
        self.iq.extend_from_slice(x);
        self.filtered.clear();
        self.filter.process(x, &mut self.filtered);
        let mut acc = *self.sum.last().unwrap_or(&0.0);
        for &v in &self.filtered {
            let step = v * self.last.conj();
            self.last = v;
            // (in units of 48 kHz / 2π, so that it stays small)
            acc += step.im.atan2(step.re);
            self.sum.push(acc);
        }
        while self.next + AHEAD + self.delay + 4 * SPS < self.iq.len() {
            self.next += match self.look(self.next) {
                Some(s) => {
                    self.tried += 1;
                    match self.read(&s) {
                        Some((b, len)) => {
                            out.push(b);
                            len
                        }
                        None => SPS,
                    }
                }
                None => 1,
            };
        }
        let drop = self.next.saturating_sub(BEHIND);
        if drop > 1 << 14 {
            self.iq.drain(..drop);
            self.sum.drain(..drop);
            let base = self.sum[0];
            self.sum.iter_mut().for_each(|s| *s -= base);
            self.first += drop as u64;
            self.next -= drop;
        }
    }

    /// The mean frequency (Hz) of `SPS` samples from `i`.
    fn frequency(&self, i: usize) -> f32 {
        // the filter's output comes `delay` samples late
        // (and `sum` holds the steps from each sample to the next)
        let i = i + self.delay + 1;
        (self.sum[i + SPS] - self.sum[i]) * (RATE / std::f64::consts::TAU / SPS as f64) as f32
    }

    /// How well the known symbols fit from `i` on: fit (negative: upside down), offset, pattern.
    fn compare(&self, i: usize) -> (f32, f32, usize) {
        let y: [f32; KNOWN] = std::array::from_fn(|k| self.frequency(i + k * SPS));
        let mean = y.iter().sum::<f32>() / KNOWN as f32;
        let spread = y.iter().map(|v| (v - mean).powi(2)).sum::<f32>();
        let mut best = (0.0f32, 0.0, 0);
        for (p, e) in SHAPES.jumps.iter().enumerate() {
            let middle = e.iter().sum::<f32>() / KNOWN as f32;
            let own = e.iter().map(|v| (v - middle).powi(2)).sum::<f32>();
            let both = y.iter().zip(e).map(|(y, e)| y * (e - middle)).sum::<f32>();
            let fit = both / (own * spread).sqrt().max(1e-9);
            let deviation = both / own;
            // a strong carrier's tiny wobble can look like the pattern, too
            if fit.abs() > best.0.abs() && (1_200.0..4_500.0).contains(&deviation.abs()) {
                best = (fit, mean - deviation * middle, p);
            }
        }
        best
    }

    /// Do the known symbols begin within a symbol from `i`? Only the place where they fit best counts.
    fn look(&self, i: usize) -> Option<Start> {
        let here = self.compare(i);
        if here.0.abs() < FIT || here.1.abs() > MAX_OFFSET {
            return None;
        }
        let (k, c) = (0..SPS).map(|k| (k, self.compare(i + k))).max_by(|a, b| a.1.0.abs().total_cmp(&b.1.0.abs()))?;
        Some(Start { at: (i + k) as f64, offset_hz: c.1, pattern: c.2, flip: c.0 < 0.0 })
    }

    /// The signal from `at` for `n` symbols, turned back by `offset_hz`, at 5 samples a symbol.
    fn straighten(&self, at: f64, n: usize, offset_hz: f32, out: &mut Vec<C32>) {
        out.clear();
        let whole = at.floor();
        let t = (at - whole) as f32;
        // a curve through four samples (Lagrange)
        let w = [
            -t * (t - 1.0) * (t - 2.0) / 6.0,
            (t + 1.0) * (t - 1.0) * (t - 2.0) / 2.0,
            -(t + 1.0) * t * (t - 2.0) / 2.0,
            (t + 1.0) * t * (t - 1.0) / 6.0,
        ];
        let step = C32::from_polar(1.0, -offset_hz * std::f32::consts::TAU / RATE as f32);
        let mut turn = C32::new(1.0, 0.0);
        let from = whole as usize - 1;
        for s in self.iq[from..(from + n * SPS + 3).min(self.iq.len())].windows(4) {
            out.push((s[0] * w[0] + s[1] * w[1] + s[2] * w[2] + s[3] * w[3]) * turn);
            turn *= step;
        }
        // rounding makes it longer or shorter, but far less than 1 % in 7000 steps
    }

    /// Reads what follows a start. Also returns how many samples the search may skip.
    fn read(&self, s: &Start) -> Option<(Burst, usize)> {
        let sh = &*SHAPES;
        let known: [bool; KNOWN] = std::array::from_fn(|k| sh.known[s.pattern][k] != s.flip);
        // A symbol shows over three symbols' time, its own in the middle. In step `n` of the reading,
        // symbol `n` is the newest of three: the step covers the time of symbol n - 1, and begins
        // one symbol before the symbol itself.
        let mut x = Vec::new();
        let mut best: Option<(f32, f64, f32)> = None;
        // the exact place and frequency: where the known symbols fit best, now with the phase
        for k in -4..=4 {
            let at = s.at + k as f64 * 0.5;
            self.straighten(at - SPS as f64, KNOWN, s.offset_hz, &mut x);
            let seen = against(&x, &known);
            let turn: C32 = seen.windows(2).map(|w| w[1] * w[0].conj()).sum();
            let drift = turn.arg();
            let sum: C32 = seen.iter().enumerate().map(|(i, c)| c * C32::from_polar(1.0, -drift * i as f32)).sum();
            if best.is_none_or(|b| sum.norm() > b.0) {
                best = Some((sum.norm(), at, drift));
            }
        }
        let (strength, at, drift) = best?;
        let amplitude = strength / (KNOWN - 2) as f32;
        let offset_hz = s.offset_hz + drift * (BAUD / std::f64::consts::TAU) as f32;
        for n in [KNOWN + SLOT, KNOWN + LONGEST] {
            self.straighten(at - SPS as f64, n, offset_hz, &mut x);
            let symbols = most_likely(&x, &known, amplitude);
            if let Some((bytes, used)) = unpack(&symbols[KNOWN - 9..]) {
                let len = (KNOWN - 8 + used) * SPS;
                // now that all symbols are known, all of them tell the frequency
                let seen = against(&x, &symbols[..KNOWN - 8 + used]);
                let drift: C32 = seen.windows(2).map(|w| w[1] * w[0].conj()).sum();
                let offset_hz = offset_hz + drift.arg() * (BAUD / std::f64::consts::TAU) as f32;
                let from = at as usize + (KNOWN - 8) * SPS;
                let body = &self.iq[from..from + used * SPS];
                let power = body.iter().map(|v| v.norm_sqr()).sum::<f32>() / body.len() as f32;
                let b = Burst {
                    bytes,
                    at: self.first as f64 + at + ((KNOWN - 8) * SPS) as f64,
                    offset_hz,
                    level_db: 10.0 * power.max(1e-15).log10(),
                    symbols: symbols[KNOWN - 8..KNOWN - 8 + used].to_vec(),
                    before: symbols[KNOWN - 9],
                };
                return Some((b, len));
            }
        }
        None
    }
}

/// The signal compared with known symbols: one arrow per symbol from the third on, which all point
/// the same way if it fits.
fn against(x: &[C32], known: &[bool]) -> Vec<C32> {
    let mut quarters = 0i32;
    let mut out = Vec::with_capacity(known.len());
    for n in 2..known.len() {
        let shape = known[n] as usize | (known[n - 1] as usize) << 1 | (known[n - 2] as usize) << 2;
        out.push(correlate(&x[n * SPS..], shape) * quarter(-quarters));
        quarters += if known[n - 2] { 1 } else { -1 };
    }
    out
}

/// How much of `shape` is in the next symbol.
fn correlate(x: &[C32], shape: usize) -> C32 {
    x.iter().zip(&SHAPES.wave[shape]).map(|(x, w)| x * w.conj()).sum::<C32>() / SPS as f32
}

fn quarter(n: i32) -> C32 {
    [C32::new(1.0, 0.0), C32::new(0.0, 1.0), C32::new(-1.0, 0.0), C32::new(0.0, -1.0)][n.rem_euclid(4) as usize]
}

/// How many of the latest symbols tell the candidates apart: 2^4 = 16 of them
const MEMORY: usize = 4;

/// One candidate for the row of symbols.
#[derive(Clone, Copy)]
struct Path {
    score: f32,
    /// quarter turns of all symbols that are completely over
    quarters: i32,
    /// of the carrier, and its change per symbol
    phase: C32,
    drift: f32,
}

/// The most likely row of symbols. `x` starts one symbol before the first of them, and the first
/// ones are `known`.
fn most_likely(x: &[C32], known: &[bool], amplitude: f32) -> Vec<bool> {
    const N: usize = 1 << MEMORY;
    let nothing = Path { score: f32::MIN, quarters: 0, phase: C32::new(1.0, 0.0), drift: 0.0 };
    // (x covers n symbols; after the last one there is half a symbol that nobody needs)
    let steps = x.len() / SPS;
    let scale = 1.0 / amplitude.max(1e-9);
    let mut paths = [nothing; N];
    // the carrier's phase from the known symbols
    let seen: C32 = against(&x[..known.len() * SPS], known).iter().sum();
    let mut state = 0;
    let mut quarters = 0;
    for (n, &up) in known.iter().enumerate() {
        state = (state << 1 | up as usize) & (N - 1);
        if n >= 2 {
            quarters += if known[n - 2] { 1 } else { -1 };
        }
    }
    paths[state] = Path { score: 0.0, quarters, phase: seen / seen.norm().max(1e-9), drift: 0.0 };
    // for every step and state: was the oldest symbol, which is forgotten here, up?
    let mut from: Vec<u16> = Vec::with_capacity(steps);
    for n in known.len()..steps {
        let here = &x[n * SPS..];
        let parts: [C32; 8] = std::array::from_fn(|s| correlate(here, s) * scale);
        let mut next = [nothing; N];
        let mut came = 0u16;
        for (s, p) in paths.iter().enumerate() {
            if p.score == f32::MIN {
                continue;
            }
            let back = (p.phase * quarter(p.quarters)).conj();
            for up in 0..2 {
                let to = (s << 1 | up) & (N - 1);
                let c = parts[to & 7] * back;
                let score = p.score + c.re;
                if score > next[to].score {
                    // the carrier's phase follows slowly
                    let drift = p.drift + 0.004 * c.im.clamp(-1.0, 1.0);
                    let turn = drift + 0.10 * c.im.clamp(-1.0, 1.0);
                    next[to] = Path {
                        score,
                        // the third-newest symbol is over now
                        quarters: p.quarters + if to >> 2 & 1 == 1 { 1 } else { -1 },
                        phase: p.phase * C32::new(1.0 - turn * turn / 2.0, turn),
                        drift,
                    };
                    came = came & !(1 << to) | ((s >> (MEMORY - 1)) as u16) << to;
                }
            }
        }
        paths = next;
        from.push(came);
    }
    // back from the best end
    let mut s = (0..N).max_by(|a, b| paths[*a].score.total_cmp(&paths[*b].score)).unwrap_or(0);
    let mut out = vec![false; steps];
    out[..known.len()].copy_from_slice(known);
    for n in (known.len()..steps).rev() {
        out[n] = s & 1 == 1;
        s = s >> 1 | ((from[n - known.len()] >> s & 1) as usize) << (MEMORY - 1);
    }
    out
}

/// From symbols to bits: 0 where the frequency changed.
pub fn bits(symbols: &[bool]) -> impl Iterator<Item = bool> {
    symbols.windows(2).map(|w| w[0] == w[1])
}

/// Takes the symbols from the one before the flag until the closing flag apart. Returns the message, if its checksum
/// fits, and how many symbols it was with both flags.
pub fn unpack(symbols: &[bool]) -> Option<(Vec<u8>, usize)> {
    let mut all = Vec::with_capacity(symbols.len());
    let mut ones = 0;
    for (i, bit) in bits(symbols).enumerate().skip(8) {
        match (bit, ones) {
            // a flag: its 0 and five of its 1s look like a part of the message
            (true, 5) => {
                let end = all.len().checked_sub(6)?;
                // (not checked: the 1 and the 0 that complete the flag)
                return from_bits(&all[..end]).map(|b| (b, i + 2));
            }
            (false, 5) => ones = 0,
            (bit, _) => {
                all.push(bit);
                ones = if bit { ones + 1 } else { 0 };
            }
        }
    }
    None
}

/// Bytes without their checksum; None if it doesn't fit.
fn from_bits(bits: &[bool]) -> Option<Vec<u8>> {
    if bits.len() % 8 != 0 || bits.len() < 56 {
        return None;
    }
    // every byte comes lowest bit first
    let mut bytes: Vec<u8> = bits.chunks(8).map(|c| c.iter().rev().fold(0, |v, b| v << 1 | *b as u8)).collect();
    let sum = bytes.split_off(bytes.len() - 2);
    (checksum(&bytes).to_le_bytes() == sum[..]).then_some(bytes)
}

/// CRC-16 as in HDLC and X.25.
pub fn checksum(bytes: &[u8]) -> u16 {
    let mut c = 0xFFFFu16;
    for b in bytes {
        c ^= *b as u16;
        for _ in 0..8 {
            c = if c & 1 == 1 { c >> 1 ^ 0x8408 } else { c >> 1 };
        }
    }
    !c
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::ais::example::{modulate, position, transmission};
    use crate::explain::noise::{Rng, noise};

    /// Sends `n` messages, each with another number, and returns how many came back whole.
    fn received(n: u32, snr_db: f64, offset: f64, more: usize) -> (usize, u64) {
        let mut rng = Rng(7);
        // SNR in a bandwidth of 9600 Hz, which is the energy per bit over the noise density
        let sigma = (10f64.powf(-snr_db / 10.0) * RATE / BAUD / 2.0).sqrt() * 0.1;
        let gap = 0.030 + more as f64 * 8.0 / BAUD;
        let mut iq = noise(((n as f64 * gap + 0.3) * RATE) as usize, sigma, &mut rng);
        let messages: Vec<Vec<u8>> = (0..n)
            .map(|k| position(1, 244_000_000 + k, 0, Some((52.0 + k as f64 * 0.01, 4.0)), k as f32 * 0.1, 100.0, k, None))
            .map(|m| if more > 0 { vec![m; more.div_ceil(21)].concat() } else { m })
            .collect();
        for (k, m) in messages.iter().enumerate() {
            let at = 0.002 + k as f64 * gap + rng.uniform() * 1e-3;
            modulate(&mut iq, RATE, at, &transmission(m), offset + 200.0 * (rng.uniform() - 0.5), 0.1);
        }
        if let Ok(dir) = std::env::var("AIS_OUT") {
            let (mut f, mut y) = (DecimFirC::new(design_lowpass(RATE, 8_000.0, 4_000.0, 255), 1), Vec::new());
            f.process(&iq, &mut y);
            let sound: Vec<u8> = y.windows(2).map(|w| ((w[1] * w[0].conj()).arg() * 8_000.0) as i16).flat_map(i16::to_le_bytes).collect();
            std::fs::write(format!("{dir}/ais_{snr_db}.s16"), sound).unwrap();
        }
        let mut c = Channel::default();
        let mut out = Vec::new();
        for b in iq.chunks(1237) {
            c.process(b, &mut out);
        }
        for b in &out {
            assert!(messages.contains(&b.bytes), "a message that nobody sent");
            assert!((b.offset_hz as f64 - offset).abs() < 250.0, "{}", b.offset_hz);
        }
        (out.len(), c.tried)
    }

    #[test]
    fn strong_messages() {
        assert_eq!(received(100, 25.0, 0.0, 0).0, 100);
        // a receiver that is 9 ppm off
        assert_eq!(received(100, 25.0, 1_500.0, 0).0, 100);
        assert_eq!(received(50, 25.0, -1_500.0, 0).0, 50);
        // five slots long
        assert_eq!(received(20, 25.0, 300.0, 120).0, 20);
    }

    #[test]
    fn weak_messages() {
        let n = received(200, 9.0, 300.0, 0).0;
        assert!(n >= 120, "{n}");
    }

    /// Prints how many of 500 messages arrive at each signal-to-noise ratio. With `AIS_OUT=dir` it
    /// also writes the sound of an FM receiver there (48 kHz, 16 bit), for other decoders.
    #[test]
    #[ignore]
    fn sensitivity() {
        for snr in (5..=14).chain([20, 30]) {
            let (n, tried) = received(500, snr as f64, 300.0, 0);
            println!("{snr} dB: {:.1} %  ({tried} tried)", n as f64 / 5.0);
        }
    }

    /// The flag, the 0 after five 1s and the checksum.
    #[test]
    fn bits_and_checksum() {
        assert_eq!(checksum(b"123456789"), 0x906E);
        for m in [vec![0xFF; 21], vec![0; 21], (0..53).collect::<Vec<u8>>()] {
            let t = transmission(&m);
            // after the 24 bits of 0101…
            let (bytes, used) = unpack(&t[23..]).unwrap();
            assert_eq!(bytes, m);
            assert!(t[24..].len() >= used && used >= (m.len() + 4) * 8);
            let mut bad = t.clone();
            bad[90] ^= true;
            assert!(unpack(&bad[23..]).is_none_or(|b| b.0 != m));
        }
    }

    #[test]
    fn shape_of_a_symbol() {
        assert!(turned(0.0) == 0.0 && (turned(1.5) - 0.5).abs() < 0.01 && (turned(3.0) - 1.0).abs() < 1e-9);
        // most of it happens in its own time
        assert!((0.7..0.95).contains(&(turned(2.0) - turned(1.0))), "{}", turned(2.0) - turned(1.0));
        let k = &SHAPES.known;
        // both patterns end in the flag: a change, seven times the same, a change
        for p in k {
            assert!(p[KNOWN - 9] != p[KNOWN - 8] && p[KNOWN - 8..KNOWN - 1].iter().all(|v| *v == p[KNOWN - 8]) && p[KNOWN - 1] != p[KNOWN - 2]);
        }
        assert_ne!(k[0], k[1]);
    }
}
