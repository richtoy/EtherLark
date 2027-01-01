//! Inside a DAB or DAB+ channel: 1536 carriers, and the table of contents that they repeat.
//!
//! ```text
//!  | silence | reference | contents  | stations, 72 symbols                    |   one frame, 96 ms
//!  | 1.3 ms  | 1.2 ms    | 3 symbols | (each has a slice of every quarter)     |
//! ```
//!
//! The mode's own decoder is a C++ library that only gives results. So the steps are done here
//! again, for one frame and up to the table of contents; a test makes sure that the library
//! understands the same signal in the same way. The sound itself isn't taken apart.

use super::*;
use crate::dab::receiver::INPUT_RATE;
use crate::dsp::resampler::Channelizer;
use crate::rds::rds_char;
use rustfft::FftPlanner;
use std::collections::BTreeMap;

/// Samples at 2.048 MS/s: the useful part of a symbol, the copy of its end that goes before it,
/// the silence, and the whole frame.
const USEFUL: usize = 2048;
const GUARD: usize = 504;
const SYMBOL: usize = USEFUL + GUARD;
const SILENCE: usize = 2656;
const FRAME: usize = SILENCE + SYMBOLS * SYMBOL;
/// The reference, 3 with contents, 72 with stations.
const SYMBOLS: usize = 76;
const CARRIERS: usize = 1536;
/// So much of the frozen signal is searched for names, seconds.
const PIECE: f64 = 4.0;
/// Bits in a quarter of the contents, before and after the repair.
const CODED: usize = 2304;
const PLAIN: usize = 768;

// ---------------------------------------------------------------- what the standard lays down

/// The FFT bin of a carrier (-768 to 768, without 0).
fn bin(carrier: i32) -> usize {
    carrier.rem_euclid(USEFUL as i32) as usize
}

/// The reference symbol, by FFT bin (ETSI EN 300 401, 14.3.2).
fn reference() -> Vec<C32> {
    const H: [[u8; 16]; 4] = [
        [0, 2, 0, 0, 0, 0, 1, 1, 2, 0, 0, 0, 2, 2, 1, 1],
        [0, 3, 2, 3, 0, 1, 3, 0, 2, 1, 2, 3, 2, 3, 3, 0],
        [0, 0, 0, 2, 0, 2, 1, 3, 2, 2, 0, 2, 2, 0, 1, 3],
        [0, 1, 2, 1, 0, 3, 3, 2, 2, 3, 2, 1, 2, 1, 3, 2],
    ];
    // for every 32 carriers from the lowest on: the row above (0-3 upwards below the middle,
    // 0, 3, 2, 1 above it) and what to add
    const ADD: [u8; 48] = [
        1, 2, 0, 1, 3, 2, 2, 3, 2, 1, 2, 3, 1, 2, 3, 3, 2, 2, 2, 1, 1, 3, 1, 2, //
        3, 1, 1, 1, 2, 2, 1, 0, 2, 2, 3, 3, 0, 2, 1, 3, 3, 3, 3, 0, 3, 0, 1, 1,
    ];
    let mut z = vec![C32::default(); USEFUL];
    for n in 0..CARRIERS {
        let block = n / 32;
        let row = if block < 24 { block % 4 } else { (4 - block % 4) % 4 };
        let quarter = H[row][n % 16] + ADD[block];
        z[bin(carrier_at(n))] = C32::from_polar(1.0, quarter as f32 * std::f32::consts::FRAC_PI_2);
    }
    z
}

/// The `n`-th carrier from below.
fn carrier_at(n: usize) -> i32 {
    let k = n as i32 - 768;
    if k < 0 { k } else { k + 1 }
}

/// Which carrier the `n`-th pair of bits is on: the order is mixed (14.6.1).
fn order() -> Vec<i32> {
    std::iter::successors(Some(0i32), |v| Some((13 * v + 511) % 2048))
        .take(USEFUL)
        .filter(|v| (256..=256 + CARRIERS as i32).contains(v) && *v != 1024)
        .map(|v| v - 1024)
        .collect()
}

/// Which of the four copies of every bit are sent (11.2: PI 16, PI 15 and the tail's).
fn sent(k: usize) -> bool {
    match k {
        0..2688 => k % 4 < 3,
        2688..3072 => k % 4 < 2 || k % 4 == 2 && k % 32 != 30,
        _ => k % 4 < 2,
    }
}

/// The four copies of a bit: each mixes it with some of the six bits before it.
fn copies(seven: u32) -> [bool; 4] {
    [0o133, 0o171, 0o145, 0o133].map(|p: u32| (seven & p).count_ones() % 2 == 1)
}

/// Adds the spare bits.
fn protect(plain: &[bool]) -> Vec<bool> {
    let mut seven = 0u32;
    (plain.iter().copied().chain([false; 6]))
        .flat_map(|b| {
            seven = seven >> 1 | (b as u32) << 6;
            copies(seven)
        })
        .enumerate()
        .filter_map(|(k, b)| sent(k).then_some(b))
        .collect()
}

/// Finds the bits that fit best to what was received (Viterbi). `soft`: 0 for sure is large, 1 for
/// sure is small, and 0.0 says nothing.
fn unprotect(soft: &[f32]) -> Vec<bool> {
    let mut soft = soft.iter();
    // for each of the 64 possible six bits before: how well the best way there fits
    let mut score = [f32::MIN; 64];
    score[0] = 0.0;
    let mut came: Vec<[u8; 64]> = Vec::with_capacity(PLAIN + 6);
    for step in 0..PLAIN + 6 {
        let got: [f32; 4] = std::array::from_fn(|c| if sent(step * 4 + c) { *soft.next().unwrap_or(&0.0) } else { 0.0 });
        let mut next = [f32::MIN; 64];
        let mut from = [0u8; 64];
        for seven in 0..128u32 {
            let (before, after) = ((seven & 63) as usize, (seven >> 1) as usize);
            let fits: f32 = copies(seven).iter().zip(got).map(|(&b, g)| if b { -g } else { g }).sum();
            if score[before] > f32::MIN && score[before] + fits > next[after] {
                next[after] = score[before] + fits;
                from[after] = before as u8;
            }
        }
        score = next;
        came.push(from);
    }
    // back from the end, which is known: six zeros
    let mut at = 0usize;
    let mut bits: Vec<bool> = came
        .iter()
        .rev()
        .map(|from| {
            let bit = at & 32 != 0;
            at = from[at] as usize;
            bit
        })
        .collect();
    bits.reverse();
    bits.truncate(PLAIN);
    bits
}

/// The sequence that is added so that the bits look like chance (energy dispersal).
fn stir(bits: &mut [bool]) {
    let mut reg = 0x1FFu32;
    for b in bits {
        let new = (reg >> 8 ^ reg >> 4) & 1;
        reg = reg << 1 | new;
        *b ^= new == 1;
    }
}

fn crc(bytes: &[u8]) -> u16 {
    !bytes.iter().fold(0xFFFFu16, |c, &b| (0..8).fold(c ^ (b as u16) << 8, |c, _| c << 1 ^ if c & 0x8000 != 0 { 0x1021 } else { 0 }))
}

type Block = [u8; 32];

fn good(b: &Block) -> bool {
    crc(&b[..30]) == u16::from_be_bytes([b[30], b[31]])
}

// ---------------------------------------------------------------- a transmitter

/// Frames that all carry these 12 blocks of contents. The stations send chance.
pub fn transmit(blocks: &[Block; 12], frames: usize, rng: &mut noise::Rng) -> Vec<C32> {
    let contents: Vec<bool> = (blocks.chunks(3))
        .flat_map(|three| {
            let mut bits: Vec<bool> = three.iter().flatten().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 == 1)).collect();
            stir(&mut bits);
            protect(&bits)
        })
        .collect();
    let (order, reference) = (order(), reference());
    let ifft = FftPlanner::new().plan_fft_inverse(USEFUL);
    let mut x = Vec::with_capacity(frames * FRAME);
    for _ in 0..frames {
        x.extend([C32::default(); SILENCE]);
        let mut z = reference.clone();
        for l in 0..SYMBOLS {
            if l > 0 {
                let bit: Vec<bool> = match contents.get((l - 1) * 2 * CARRIERS..l * 2 * CARRIERS) {
                    Some(b) => b.to_vec(),
                    None => (0..2 * CARRIERS).map(|_| rng.uniform() < 0.5).collect(),
                };
                for (n, &c) in order.iter().enumerate() {
                    let side = |b: bool| if b { -std::f32::consts::FRAC_1_SQRT_2 } else { std::f32::consts::FRAC_1_SQRT_2 };
                    z[bin(c)] *= C32::new(side(bit[n]), side(bit[n + CARRIERS]));
                }
            }
            let mut t = z.clone();
            ifft.process(&mut t);
            t.iter_mut().for_each(|v| *v *= 0.1 / (CARRIERS as f32).sqrt());
            x.extend_from_slice(&t[USEFUL - GUARD..]);
            x.extend_from_slice(&t);
        }
    }
    x
}

fn block(entries: &[&[u8]]) -> Block {
    let mut b = [0u8; 32];
    let all = entries.concat();
    b[..all.len()].copy_from_slice(&all);
    if all.len() < 30 {
        b[all.len()] = 0xFF;
    }
    let c = crc(&b[..30]);
    b[30..].copy_from_slice(&c.to_be_bytes());
    b
}

fn label(kind: u8, id: u16, name: &str) -> Vec<u8> {
    let mut e = vec![1 << 5 | 21, kind];
    e.extend(id.to_be_bytes());
    e.extend(format!("{name:16}").bytes());
    // the first 8 letters are the short name
    e.extend([0xFF, 0x00]);
    e
}

/// A made-up channel with three stations.
fn made_up() -> [Block; 12] {
    const STATIONS: [(u16, &str, u16); 3] = [(0xF101, "Ether One", 84), (0xF102, "Lark Classics", 96), (0xF103, "Radio Nowhere", 48)];
    let id = 0xF042u16;
    let [a, b] = id.to_be_bytes();
    let first = [5, 0, a, b, 0, 0];
    let mut slices = vec![0, 1];
    let mut services = vec![0, 2];
    let mut start = 0u16;
    for (i, (sid, _, size)) in STATIONS.iter().enumerate() {
        let i = i as u8;
        slices.extend([i << 2 | (start >> 8) as u8, start as u8, 0x80 | 2 << 2 | (size >> 8) as u8, *size as u8]);
        services.extend(sid.to_be_bytes());
        services.extend([1, 63, i << 2 | 2]);
        start += size;
    }
    slices[0] = slices.len() as u8 - 1;
    services[0] = services.len() as u8 - 1;
    let group = [
        block(&[&first, &slices]),
        block(&[&services]),
        block(&[&label(0, id, "Example mux")]),
        block(&[&label(1, STATIONS[0].0, STATIONS[0].1)]),
        block(&[&label(1, STATIONS[1].0, STATIONS[1].1)]),
        block(&[&label(1, STATIONS[2].0, STATIONS[2].1)]),
    ];
    std::array::from_fn(|k| group[k % 6])
}

pub fn example() -> Option<Story> {
    let mut rng = noise::Rng(7);
    let x = transmit(&made_up(), 3, &mut rng);
    // an echo from a hill 9 km further, and a receiver that is 1.3 kHz beside
    let late = 61;
    let turn = std::f64::consts::TAU * 1300.0 / INPUT_RATE as f64;
    let mut y = noise::noise(x.len(), 0.012, &mut rng);
    for (k, v) in y.iter_mut().enumerate() {
        let echo = if k < late { C32::default() } else { x[k - late] * C32::new(-0.2, 0.3) };
        *v += (x[k] + echo) * C32::from_polar(1.0, (k as f64 * turn).rem_euclid(std::f64::consts::TAU) as f32);
    }
    find(&Frozen::from_samples(&y, INPUT_RATE, 227.36e6), 227.36e6).pop()
}

// ---------------------------------------------------------------- the receiver

/// Where and how the frames lie in the signal.
struct Rhythm {
    /// where the first frame's reference symbol should begin (its useful part)
    first: usize,
    /// how far the signal is beside the middle, Hz
    off: f64,
    /// of the silence, dB
    silence_db: f32,
    signal_db: f32,
}

/// One frame after the FFT.
struct Taken {
    /// the reference symbol's place found, a sample number
    at: usize,
    /// strength of the paths, one a sample; the strongest is at 200
    paths: Vec<f32>,
    /// every symbol's carriers by FFT bin
    symbols: Vec<Vec<C32>>,
}

struct Tuner {
    fft: std::sync::Arc<dyn rustfft::Fft<f32>>,
    back: std::sync::Arc<dyn rustfft::Fft<f32>>,
    reference: Vec<C32>,
}

impl Tuner {
    fn new() -> Self {
        let mut p = FftPlanner::new();
        Self { fft: p.plan_fft_forward(USEFUL), back: p.plan_fft_inverse(USEFUL), reference: reference() }
    }

    /// The carriers of the symbol whose useful part is at `at`.
    fn carriers(&self, x: &[C32], at: usize, off: f64) -> Vec<C32> {
        let turn = off / INPUT_RATE as f64;
        let mut z: Vec<C32> = (x[at..at + USEFUL].iter().enumerate())
            .map(|(k, v)| v * C32::from_polar(1.0, (-((at + k) as f64 * turn).fract() * std::f64::consts::TAU) as f32))
            .collect();
        self.fft.process(&mut z);
        z
    }

    /// Compares with the reference, `shift` carriers beside: the strength of what arrived when.
    fn paths(&self, z: &[C32], shift: i32) -> Vec<f32> {
        let mut h: Vec<C32> = (0..USEFUL).map(|k| z[(k as i32 + shift).rem_euclid(USEFUL as i32) as usize] * self.reference[k].conj()).collect();
        self.back.process(&mut h);
        h.iter().map(|v| v.norm_sqr()).collect()
    }

    fn rhythm(&self, x: &[C32]) -> Option<Rhythm> {
        // The silence shows when all frames are laid over each other.
        const STEP: usize = 64;
        let mut fold = vec![0.0f32; FRAME / STEP];
        let frames = x.len() / FRAME;
        for f in x.chunks_exact(FRAME).take(frames) {
            for (s, c) in fold.iter_mut().zip(f.chunks_exact(STEP)) {
                *s += power(c) / frames as f32;
            }
        }
        let wide = SILENCE / STEP;
        let sum = |b: usize| (0..wide).map(|k| fold[(b + k) % fold.len()]).sum::<f32>() / wide as f32;
        let (b, low) = (0..fold.len()).map(|b| (b, sum(b))).min_by(|a, b| a.1.total_cmp(&b.1))?;
        let mean = fold.iter().sum::<f32>() / fold.len() as f32;
        if low > mean * 0.85 || mean <= 0.0 {
            return None;
        }
        let first = (b * STEP + SILENCE + GUARD) % FRAME;
        // Every symbol begins with a copy of its end. How far the arrow turned between the two
        // tells how far off the frequency is, up to half the distance of two carriers.
        let mut same = C32::default();
        let mut all = 0.0;
        for l in 0..SYMBOLS {
            let at = first + l * SYMBOL - GUARD + 100;
            if at + USEFUL + 300 > x.len() {
                break;
            }
            for (a, b) in x[at..at + 300].iter().zip(&x[at + USEFUL..]) {
                same += a.conj() * b;
                all += (a.norm_sqr() + b.norm_sqr()) / 2.0;
            }
        }
        if same.norm() < 0.2 * all {
            return None;
        }
        let apart = INPUT_RATE as f64 / USEFUL as f64;
        let fine = same.arg() as f64 / std::f64::consts::TAU * apart;
        // the reference tells how many whole carriers it is besides
        let z = self.carriers(x, first.checked_sub(200)?, fine);
        let (shift, _) = (-40..=40)
            .map(|s| (s, self.paths(&z, s).iter().fold(0.0f32, |a, &v| a.max(v))))
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        Some(Rhythm { first, off: fine + shift as f64 * apart, silence_db: db(low), signal_db: db(mean) })
    }

    /// Takes the frame that should have its reference at `at`, with this many symbols.
    fn take(&self, x: &[C32], at: usize, off: f64, symbols: usize) -> Option<Taken> {
        let early = at.checked_sub(200)?;
        if early + (symbols - 1) * SYMBOL + 2 * USEFUL + 400 > x.len() {
            return None;
        }
        let paths = self.paths(&self.carriers(x, early, off), 0);
        let peak = (0..USEFUL).max_by(|&a, &b| paths[a].total_cmp(&paths[b]))?;
        // (more than half round is before, not after)
        let at = (early + peak).checked_sub(if peak > USEFUL / 2 { USEFUL } else { 0 })?;
        let paths = (0..USEFUL).map(|k| paths[(peak + USEFUL - 200 + k) % USEFUL]).collect();
        // a little early: the copy in front makes that harmless, and something may arrive before
        // the strongest path
        let from = at.checked_sub(60)?;
        let symbols = (0..symbols).map(|l| self.carriers(x, from + l * SYMBOL, off)).collect();
        Some(Taken { at, paths, symbols })
    }
}

/// How far each carrier turned from one symbol to the next, in the order of the bits.
fn turned(t: &Taken, l: usize, order: &[i32]) -> Vec<C32> {
    let z: Vec<C32> = order.iter().map(|&c| t.symbols[l][bin(c)] * t.symbols[l - 1][bin(c)].conj()).collect();
    let mean = z.iter().map(|v| v.norm()).sum::<f32>() / z.len() as f32;
    z.iter().map(|v| v / mean.max(1e-20)).collect()
}

/// The table of contents of a frame.
struct Contents {
    /// as received
    raw: Vec<bool>,
    /// after the repair, without the added sequence taken off
    plain: Vec<bool>,
    blocks: Vec<Block>,
    /// bits that the repair turned round
    wrong: Vec<bool>,
}

fn contents(t: &Taken, order: &[i32]) -> Contents {
    let soft: Vec<f32> = (1..4)
        .flat_map(|l| {
            let z = turned(t, l, order);
            z.iter().map(|v| v.re).chain(z.iter().map(|v| v.im)).collect::<Vec<_>>()
        })
        .collect();
    let mut c = Contents { raw: soft.iter().map(|&s| s < 0.0).collect(), plain: vec![], blocks: vec![], wrong: vec![] };
    for quarter in soft.chunks(CODED) {
        let mut bits = unprotect(quarter);
        c.wrong.extend(protect(&bits).iter().zip(quarter).map(|(&b, &s)| b != (s < 0.0)));
        c.plain.extend(&bits);
        stir(&mut bits);
        for b in bits.chunks(256) {
            c.blocks.push(std::array::from_fn(|k| b[k * 8..k * 8 + 8].iter().fold(0, |v, &b| v << 1 | b as u8)));
        }
    }
    c
}

/// What the table of contents says.
#[derive(Default)]
struct Known {
    id: u16,
    name: String,
    /// number: start, size (0 = not worked out), kbit/s
    slices: BTreeMap<u8, (u16, u16, u16)>,
    /// number of the station: its name
    names: BTreeMap<u32, String>,
    /// number of the station: what it is, and its slice
    services: BTreeMap<u32, (&'static str, Option<u8>)>,
}

/// The entries of a block: where they are, kind, and contents.
fn entries(b: &Block) -> Vec<(std::ops::Range<usize>, u8)> {
    let mut all = Vec::new();
    let mut p = 0;
    while p < 30 && b[p] != 0xFF {
        let to = p + 1 + (b[p] & 31) as usize;
        if to > 30 || to == p + 1 {
            break;
        }
        all.push((p..to, b[p] >> 5));
        p = to;
    }
    all
}

fn text(b: &[u8]) -> String {
    b.iter().map(|&c| rds_char(c as u16)).collect::<String>().trim_end().to_string()
}

impl Known {
    fn learn(&mut self, b: &Block) {
        for (range, kind) in entries(b) {
            let e = &b[range.start + 1..range.end];
            let be = |p: usize| u16::from_be_bytes([e[p], e[p + 1]]);
            match (kind, e[0]) {
                // (the first bits: for now, and for this channel)
                (0, h) if h & 0xC0 == 0 => {
                    let long = h & 0x20 != 0;
                    let mut p = 1;
                    match h & 31 {
                        0 if e.len() >= 5 => self.id = be(1),
                        1 => {
                            while p + 3 <= e.len() {
                                let (number, start) = (e[p] >> 2, be(p) & 1023);
                                if e[p + 2] & 0x80 == 0 {
                                    self.slices.insert(number, (start, 0, 0));
                                    p += 3;
                                    continue;
                                }
                                if p + 4 > e.len() {
                                    break;
                                }
                                let (option, level, size) = (e[p + 2] >> 4 & 7, (e[p + 2] >> 2 & 3) as usize, be(p + 2) & 1023);
                                let kbit = match option {
                                    0 => size / [12, 8, 6, 4][level] * 8,
                                    1 => size / [27, 21, 18, 15][level] * 32,
                                    _ => 0,
                                };
                                self.slices.insert(number, (start, size, kbit));
                                p += 4;
                            }
                        }
                        2 => {
                            let n = if long { 4 } else { 2 };
                            while p + n < e.len() {
                                let sid = e[p..p + n].iter().fold(0u32, |v, &b| v << 8 | b as u32);
                                let parts = (e[p + n] & 15) as usize;
                                p += n + 1;
                                // the main part is what counts
                                for k in 0..parts {
                                    let Some(&[a, b]) = e.get(p + 2 * k..p + 2 * k + 2) else { break };
                                    if b & 2 == 0 {
                                        continue;
                                    }
                                    let what = match (a >> 6, a & 63) {
                                        (0, 63) => "DAB+",
                                        (0, _) => "DAB (MP2)",
                                        _ => "data",
                                    };
                                    self.services.insert(sid, (what, (a >> 6 < 3).then_some(b >> 2)));
                                }
                                p += 2 * parts;
                            }
                        }
                        _ => {}
                    }
                }
                (1, h) if e.len() >= 19 && h >> 4 == 0 => match h & 7 {
                    0 => self.name = text(&e[3..19]),
                    1 => drop(self.names.insert(be(1) as u32, text(&e[3..19]))),
                    5 if e.len() >= 21 => drop(self.names.insert((be(1) as u32) << 16 | be(3) as u32, text(&e[5..21]))),
                    _ => {}
                },
                _ => {}
            }
        }
    }

    fn station(&self, sid: u32) -> String {
        self.names.get(&sid).cloned().unwrap_or(format!("station {sid:X}"))
    }
}

/// Removes steady carriers and what is beside the block, as the mode does before decoding. Without this
/// a carrier fills the silence, and no frame is found. Returns how many carriers there were.
fn clean(x: Vec<C32>) -> (Vec<C32>, usize) {
    #[cfg(feature = "dab")]
    {
        let mut c = crate::dab::condition::Conditioner::new();
        // it needs a moment to notice the carriers, so it hears the first second twice
        x[..x.len().min(INPUT_RATE as usize)].chunks(65_536).for_each(|b| drop(c.process(b)));
        let y = x.chunks(65_536).flat_map(|b| c.process(b)).collect();
        (y, c.carriers().len())
    }
    #[cfg(not(feature = "dab"))]
    (x, 0)
}

pub fn find(f: &Frozen, channel: f64) -> Vec<Story> {
    let rate = f.tuning.rate as f64;
    let offset = channel - f.tuning.center;
    if offset.abs() + 768_000.0 > rate / 2.0 {
        return Vec::new();
    }
    let start = f.len().saturating_sub((PIECE * rate) as u64);
    let mut x = f.samples(start, f.len());
    if f.tuning.rate != INPUT_RATE || offset.abs() >= 1.0 {
        // as in the engine
        let mut c = Channelizer::new(rate, INPUT_RATE as f64, 780_000.0);
        c.set_offset(offset);
        let mut out = Vec::new();
        c.process(&x, &mut out);
        x = out;
    }
    let tuner = Tuner::new();
    if x.len() < 2 * FRAME {
        return Vec::new();
    }
    let (x, removed) = clean(x);
    let Some(r) = tuner.rhythm(&x) else {
        return Vec::new();
    };
    let order = order();
    // All frames for the names, which come in turns. The one to be shown: with a name in it, and
    // complete.
    let mut known = Known::default();
    let mut best: Option<(usize, usize)> = None;
    let (mut arrived, mut blocks) = (0, 0);
    let mut at = r.first;
    while at + FRAME - SILENCE + USEFUL <= x.len() {
        if let Some(t) = tuner.take(&x, at, r.off, 4) {
            let c = contents(&t, &order);
            let fine: Vec<&Block> = c.blocks.iter().filter(|b| good(b)).collect();
            fine.iter().for_each(|b| known.learn(b));
            blocks += c.blocks.len();
            arrived += fine.len();
            let worth = fine.len() + 20 * fine.iter().any(|b| is_name(b)) as usize;
            if best.is_none_or(|b| worth >= b.0) {
                best = Some((worth, t.at));
            }
        }
        at += FRAME;
    }
    let Some(t) = best.and_then(|b| tuner.take(&x, b.1, r.off, SYMBOLS)) else {
        return Vec::new();
    };
    let c = contents(&t, &order);
    let names: Vec<String> = known.services.keys().filter_map(|s| known.names.get(s).cloned()).collect();
    let more = if names.len() > 3 { format!(" and {} more", names.len() - 3) } else { String::new() };
    let begin = t.at.saturating_sub(GUARD + SILENCE);
    let ms = Unit::ms(INPUT_RATE as f64);
    let end = |symbols: usize| (SILENCE + symbols * SYMBOL) as f32 / ms.samples;
    let parts = [("Silence", 0.0, end(0)), ("Reference", end(0), end(1)), ("Contents", end(1), end(4)), ("Stations", end(4), end(SYMBOLS))];
    let around = (0.002 * INPUT_RATE as f64) as usize;
    let from = begin.saturating_sub(around);
    let y = &x[from..(begin + FRAME + around).min(x.len())];
    let pages = vec![
        frame(&x, begin, &r),
        carriers(&t, &r, removed),
        paths(&t),
        turns(&t, &order),
        repair(&c, arrived, blocks),
        message(&c),
        stations(&known),
    ];
    vec![Story {
        name: format!("{} at {:.3} MHz", if known.name.is_empty() { "DAB" } else { known.name.as_str() }, channel / 1e6),
        says: names[..names.len().min(3)].join(", ") + &more,
        at: start as f64 / rate + begin as f64 / INPUT_RATE as f64,
        strength_db: Some(r.signal_db - r.silence_db),
        complete: c.blocks.iter().all(good),
        strip: Strip::new(y, -((begin - from) as f32) / ms.samples, ms.samples, ms.name, &parts),
        pages,
    }]
}

fn is_name(b: &Block) -> bool {
    entries(b).iter().any(|(r, kind)| *kind == 1 && b[r.start + 1] & 7 == 1)
}

fn frame(x: &[C32], begin: usize, r: &Rhythm) -> Page {
    let y: Vec<f32> = x[begin..].iter().take(SILENCE + 6 * SYMBOL).copied().collect::<Vec<_>>().chunks(48).map(|c| db(power(c))).collect();
    let to = (y.len() * 48) as f32 / INPUT_RATE as f32 * 1e3;
    let ms = |s: usize| s as f32 / INPUT_RATE as f32 * 1e3;
    let mut g = Graph::of(y, (0.0, to), "ms", "dB").range(r.silence_db - 6.0, r.signal_db + 8.0).span(0.0, ms(SILENCE), "silence", part_color(0));
    for l in 0..6 {
        let (a, b) = (ms(SILENCE + l * SYMBOL), ms(SILENCE + (l + 1) * SYMBOL));
        let (name, part) = match l {
            0 => ("reference", 1),
            1..4 => ("contents", 2),
            _ => ("stations", 3),
        };
        // (a gap between them, or they would be one)
        g = g.span(a + 0.02, b - 0.02, name, part_color(part));
    }
    Page {
        title: "A short silence says: here it begins",
        part: Some(0),
        pictures: vec![picture("Strength of the signal (dB)", Drawn::Graph(g))],
        short: "The transmitter never stops, but every 96 thousandths of a second it is silent for a moment. The app looks for this gap. \
                After it follow 76 symbols, each a little more than a thousandth of a second long."
            .into(),
        curious: vec![
            format!("The signal is {:.0} dB above the silence. For good sound it should be about 10 dB or more.", r.signal_db - r.silence_db),
            "In the silence some transmitters send a very weak pattern that tells which one they are.".into(),
            "The frames come from an exact clock. So the app lays many of them over each other, and finds the gap also in much noise.".into(),
            source("nativedab/src/main/cpp/dab/src/ofdm/timesyncer.cpp", "timeSyncer::sync"),
            source("windows/src/explain/dab.rs", "Tuner::rhythm"),
        ],
    }
}

fn carriers(t: &Taken, r: &Rhythm, removed: usize) -> Page {
    // the mean of all symbols, from bin -1024 on
    let y: Vec<f32> = (0..USEFUL)
        .map(|k| db(t.symbols.iter().map(|s| s[(k + USEFUL / 2) % USEFUL].norm_sqr()).sum::<f32>() / SYMBOLS as f32))
        .collect();
    let mut inside = y[256..1792].to_vec();
    inside.sort_by(f32::total_cmp);
    let mid = inside[CARRIERS / 2];
    let y = y.iter().map(|v| v - mid).collect();
    let weakest = inside[CARRIERS / 50] - mid;
    let g = Graph::of(y, (-1.024, 1.024), "MHz", "dB").range(-30.0, 12.0).span(-0.768, 0.768, "1536 carriers", part_color(3));
    let mut curious = vec![
        format!("The weakest carriers are {:.0} dB below the middle one.", -weakest),
        format!("The signal is {:.2} kHz beside the tuned frequency, by the receiver's own clock. The app has corrected that.", r.off / 1e3),
        "The method is called OFDM. Wi-Fi, 4G and 5G use it as well. The FFT, a way of computing, takes the carriers apart in one go.".into(),
    ];
    if removed > 0 {
        let what = if removed == 1 { "1 steady carrier that doesn't".to_string() } else { format!("{removed} steady carriers that don't") };
        curious.insert(0, format!("The app has taken out {what} belong to the station. They come from the receiver itself or from devices nearby."));
    }
    Page {
        title: "1536 small transmitters side by side",
        part: Some(3),
        pictures: vec![picture("Strength of every carrier (dB)", Drawn::Graph(g))],
        short: "The channel is not one fast signal but 1536 slow ones, exactly 1 kHz apart. Echoes from houses and hills weaken a few of \
                them, but never all. All stations are spread over all of them."
            .into(),
        curious,
    }
    .source("nativedab/src/main/cpp/dab/src/ofdm/ofdm-decoder.cpp", "ofdmDecoder::processBlock_0")
    .source("windows/src/explain/dab.rs", "Tuner::carriers")
}

fn paths(t: &Taken) -> Page {
    // 40 µs before the strongest path until 260 µs after it
    let us = 1e6 / INPUT_RATE as f32;
    let top = t.paths[200];
    let y: Vec<f32> = (200 - 80..200 + 532).map(|k| db(t.paths[k] / top)).collect();
    let (a, b) = (-80.0 * us, 532.0 * us);
    // echoes that stand out: greatest within some samples, and not just from the narrow band
    let echo = (204..200 + GUARD)
        .filter(|&k| (k - 3..=k + 3).all(|j| t.paths[j] <= t.paths[k]) && t.paths[k] > top * 0.03)
        .max_by(|&a, &b| t.paths[a].total_cmp(&t.paths[b]));
    let mut g = Graph::of(y, (a, b), "µs", "dB").range(-35.0, 5.0).span(0.0, GUARD as f32 * us, "echoes in here do no harm", part_color(1));
    let mut curious = vec![
        "The reference symbol is the same in all DAB transmitters of the world. The app knows it by heart, and compares.".to_string(),
        format!(
            "Each symbol starts with a copy of its own end, {:.0} µs long. An echo of up to {:.0} km further only falls into the copy, which the app throws away.",
            GUARD as f32 * us,
            GUARD as f32 * us * 0.3
        ),
        "Because of this, many transmitters can send the same programme on the same frequency. To the receiver they are echoes that help.".into(),
    ];
    if let Some(k) = echo {
        let late = (k - 200) as f32 * us;
        g = g.mark(late, "an echo");
        curious.insert(0, format!("The strongest echo comes {late:.1} µs later: a way that is {:.1} km longer.", late * 0.2998));
    }
    Page {
        title: "A symbol that the app knows by heart",
        part: Some(1),
        pictures: vec![picture("What arrives when (dB)", Drawn::Graph(g))],
        short: "The first symbol is always the same. By comparing, the app finds out to a millionth of a second when the signal arrives. \
                It also sees every echo, and every other transmitter of the same network, as another peak."
            .into(),
        curious,
    }
    .source("nativedab/src/main/cpp/dab/src/ofdm/phasereference.cpp", "phaseReference::findIndex")
    .source("windows/src/explain/dab.rs", "Tuner::paths")
}

fn turns(t: &Taken, order: &[i32]) -> Page {
    let level = (t.symbols[4].iter().map(|v| v.norm_sqr()).sum::<f32>() / CARRIERS as f32).sqrt().max(1e-20);
    let before = order.iter().map(|&c| (t.symbols[4][bin(c)] / level, POINT)).collect();
    let after = turned(t, 4, order).iter().map(|&v| (v, POINT)).collect();
    // (the length says how strong a carrier is; the words stand outside, where they can be read)
    let q = 1.35;
    let places = [("00", q, q), ("10", -q, q), ("11", -q, -q), ("01", q, -q)].map(|(s, x, y)| (C32::new(x, y), s.to_string())).to_vec();
    Page {
        title: "Only the change counts",
        part: Some(3),
        pictures: vec![
            picture("Arrows of one symbol", Drawn::Dots(Dots { dots: before, range: 2.4, ..Default::default() })),
            picture("Turned since the symbol before", Drawn::Dots(Dots { dots: after, places, range: 2.4, ..Default::default() })),
        ],
        short: "Every carrier is an arrow. Where it points means nothing: on the way it was turned somehow. But compared with the symbol \
                before, it turned by one of four angles. That gives two bits, for each of the 1536 carriers."
            .into(),
        curious: vec![
            "This is called DQPSK. It needs no knowledge of the way that the signal took, so it also works in a moving car.".into(),
            "Points near the middle belong to weak carriers. The app trusts them less.".into(),
            "Neighbouring bits travel on carriers far apart. So a gap in the spectrum doesn't hit neighbours.".into(),
            source("nativedab/src/main/cpp/dab/src/ofdm/ofdm-decoder.cpp", "ofdmDecoder::decode"),
            source("windows/src/explain/dab.rs", "turned"),
        ],
    }
}

fn repair(c: &Contents, arrived: usize, blocks: usize) -> Page {
    let wrong = c.wrong.iter().filter(|w| **w).count();
    // The stretch with the most to repair, 288 bits. It starts with a new group of three.
    let from = (0..c.raw.len() - 288).step_by(96).max_by_key(|&k| (c.wrong[k..k + 288].iter().filter(|w| **w).count(), std::cmp::Reverse(k))).unwrap_or(0);
    let raw = super::bits(&c.raw[from..from + 288], 6, 8, |k| if c.wrong[from + k..(from + k + 6).min(c.wrong.len())].contains(&true) { BAD } else { part_color(2) });
    // the same place after the repair: three bits came from one, nearly
    let plain = (from * PLAIN / CODED).min(c.plain.len() - 96);
    let clean = super::bits(&c.plain[plain..plain + 96], 2, 8, |_| part_color(1));
    Page {
        title: "Three bits for every one",
        part: Some(2),
        pictures: vec![picture("A piece as received (red: something is wrong)", raw), picture("After the repair", clean)],
        short: format!(
            "Each bit is sent about three times, mixed with the six bits before it. The app looks for the message that fits best to \
             everything received. Here it had to correct {wrong} of {} bits.",
            c.raw.len()
        ),
        curious: vec![
            format!("{arrived} of {blocks} blocks in the frozen piece passed their checksum."),
            "The search is called the Viterbi algorithm, after its inventor.".into(),
            "The table of contents is protected better than the stations. So a weak channel may show all names, but play nothing.".into(),
            source("nativedab/src/main/cpp/dab/src/support/viterbi-spiral/viterbi-spiral.cpp", "viterbiSpiral::deconvolve"),
            source("windows/src/explain/dab.rs", "unprotect"),
        ],
    }
}

fn message(c: &Contents) -> Page {
    let fine: Vec<&Block> = c.blocks.iter().filter(|b| good(b)).collect();
    let b = fine.iter().find(|b| is_name(b)).or(fine.first()).copied().unwrap_or(&c.blocks[0]);
    let ok = good(b);
    let field = |bytes, name, value: String, main| Field { bytes, name, value, main, hidden: false, private: false };
    let mut fields = Vec::new();
    let mut used = 0;
    for (r, kind) in entries(b).into_iter().filter(|_| ok) {
        let e = &b[r.start + 1..r.end];
        let be = |p: usize| e.get(p..p + 2).map_or(0, |v| u16::from_be_bytes([v[0], v[1]]));
        let more = |p: usize| text(e.get(p..p + 16).unwrap_or(&[]));
        let (value, main) = match (kind, e[0] & if kind == 1 { 7 } else { 31 }) {
            (0, 0) => (format!("this is channel {:04X}", be(1)), false),
            (0, 1) => ("which slice belongs to what".into(), false),
            (0, 2) => ("which stations there are".into(), false),
            (0, 10) => ("date and time".into(), false),
            (0, 17) => ("kinds of programme".into(), false),
            (0, n) => (format!("a table (number {n})"), false),
            (1, 0) => (format!("the whole channel is called {}", more(3)), true),
            (1, 1) => (format!("station {:04X} is called {}", be(1), more(3)), true),
            (1, 5) => (format!("a data service is called {}", more(5)), true),
            (1 | 2, _) => ("another name".into(), false),
            _ => ("something the app doesn't use".into(), false),
        };
        used = r.end;
        fields.push(field(r, if kind == 1 { "Name" } else { "Table" }, value, main));
    }
    if used < 30 {
        fields.push(field(used..30, "Rest", if ok { "nothing" } else { "not readable" }.into(), false));
    }
    fields.push(field(30..32, "Checksum", if ok { "correct" } else { "wrong" }.into(), false));
    Page {
        title: "The table of contents",
        part: Some(2),
        pictures: vec![picture("", Drawn::Message(Message { bytes: b.to_vec(), fields, title: "One block, 32 bytes".into() }))],
        short: "Ten times a second the channel says what is in it: the stations, their names, and where to find each of them. That is why a \
                DAB radio knows all names at once, before it has played anything."
            .into(),
        curious: vec![
            "Each block of 32 bytes has a checksum. Twelve of them fit into a frame.".into(),
            "There is no room for everything every time. The names take turns, and need about a second for a round.".into(),
            source("nativedab/src/main/cpp/dab/src/ofdm/fib-decoder.cpp", "fibDecoder::process_FIB"),
            source("windows/src/explain/dab.rs", "entries"),
        ],
    }
}

fn stations(k: &Known) -> Page {
    let rows: Vec<Row> = (k.services.iter().take(18))
        .map(|(&sid, &(what, slice))| {
            let kbit = slice.and_then(|s| k.slices.get(&s)).map_or(0, |s| s.2);
            row(format!("{sid:X}"), k.station(sid), if kbit > 0 { format!("{what}, {kbit} kbit/s") } else { what.into() })
        })
        .collect();
    let rows = if rows.is_empty() { vec![row("", "not heard yet", "")] } else { rows };
    // 864 units are in each quarter of a frame
    let mut g = Graph::of(vec![0.0, 0.0], (0.0, 864.0), "units", "").range(0.0, 1.0);
    for (i, (_, &(start, size, _))) in k.slices.iter().enumerate().filter(|(_, s)| s.1.1 > 0) {
        g = g.span(start as f32, (start + size) as f32, format!("{}", i + 1), part_color(i));
    }
    let used: u32 = k.slices.values().map(|s| s.1 as u32).sum();
    Page {
        title: "Every station has its slice",
        part: Some(3),
        pictures: vec![picture(format!("Stations ({})", k.services.len()), Drawn::Rows(rows)), picture("Who gets which part of the 864 units", Drawn::Graph(g))],
        short: "The rest of the frame is divided like a cake. To play a station, the app takes only its slice and repairs it in the same \
                way. The slice holds sound that was made small (AAC or MP2), and often a text and pictures."
            .into(),
        curious: vec![
            format!("{used} of the 864 units are in use. A bigger slice means better sound or better protection."),
            "The bits of a slice are also spread over 16 quarter frames, almost half a second. So a short dropout does no harm. That is one reason why DAB is late.".into(),
            "This view ends here: the sound is decoded by the DAB mode itself.".into(),
            source("nativedab/src/main/cpp/dab/src/backend/msc-handler.cpp", "mscHandler::process_mscBlock"),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_channel() {
        let s = example().unwrap();
        s.check();
        assert!(s.complete);
        assert_eq!(s.name, "Example mux at 227.360 MHz");
        assert_eq!(s.says, "Ether One, Lark Classics, Radio Nowhere");
        let text = s.texts(false);
        for t in ["station F101 is called Ether One", "DAB+, 112 kbit/s", "echo comes 29.8 µs later", "1.30 kHz beside", "228 of the 864"] {
            assert!(text.contains(t), "{t}: {text}");
        }
    }

    #[test]
    fn repairs() {
        let mut rng = noise::Rng(2);
        let plain: Vec<bool> = (0..PLAIN).map(|_| rng.uniform() < 0.5).collect();
        let sent = protect(&plain);
        assert_eq!(sent.len(), CODED);
        let mut soft: Vec<f32> = sent.iter().map(|&b| if b { -1.0 } else { 1.0 }).collect();
        for k in (0..CODED).step_by(17) {
            soft[k] *= -0.8;
        }
        assert_eq!(unprotect(&soft), plain);
    }

    /// Anywhere in a wider signal, with the strongest path not the first.
    #[test]
    fn off_centre() {
        let mut rng = noise::Rng(9);
        let x = transmit(&made_up(), 3, &mut rng);
        // twice as fast and 400 kHz beside: every second sample is made from its neighbours
        let y: Vec<C32> = (0..2 * x.len() - 2)
            .map(|k| {
                let v = if k % 2 == 0 { x[k / 2] } else { (x[k / 2] + x[k / 2 + 1]) * 0.5 };
                v * C32::from_polar(1.0, (k as f64 * 400e3 / 4.096e6).fract() as f32 * std::f32::consts::TAU)
            })
            .collect();
        let s = find(&Frozen::from_samples(&y, 4_096_000, 200e6), 200.4e6);
        assert_eq!(s[0].says, "Ether One, Lark Classics, Radio Nowhere");
        let nothing = noise::noise(3 * FRAME, 0.1, &mut rng);
        assert!(find(&Frozen::from_samples(&nothing, INPUT_RATE, 200e6), 200e6).is_empty());
    }

    /// As on 12A in practice: the receiver's own carrier in the middle and two strangers, together
    /// stronger than the station. They also fill the silence. The mode removes them, so this has to.
    #[test]
    fn strong_carriers_in_the_block() {
        let mut rng = noise::Rng(21);
        let sent = transmit(&made_up(), 24, &mut rng);
        // the receiver's clock runs 25 ppm fast, and its tuning is off by as much
        let ppm = 25e-6;
        let n = (sent.len() as f64 / (1.0 + ppm)) as usize - 20;
        let mut x = noise::noise(n, 0.02, &mut rng);
        let turn = |k: usize, hz: f64| C32::from_polar(1.0, ((k as f64 * hz / INPUT_RATE as f64).fract() * std::f64::consts::TAU) as f32);
        let beside = noise::noise(n, 0.05, &mut rng);
        let mut slow = C32::new(0.0, 0.0);
        for k in 0..n {
            let at = k as f64 * (1.0 + ppm);
            let (whole, part) = (at as usize, at.fract());
            // a value between two samples, from 16 neighbours
            for j in 0..16usize {
                let d = j as f64 - 7.0 - part;
                let sinc = if d.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * d).sin() / (std::f64::consts::PI * d) };
                let window = (std::f64::consts::PI * d / 16.0).cos().powi(2);
                if let Some(v) = (whole + j).checked_sub(7).and_then(|i| sent.get(i)) {
                    x[k] += *v * (sinc * window) as f32 * turn(k, 223.936e6 * ppm);
                }
            }
            for (hz, level) in [(0.0, 0.05), (64_300.0, 0.04), (73_550.0, 0.15)] {
                x[k] += turn(k, hz) * level;
            }
            // the edge of another station, 900 kHz higher
            slow += (beside[k] - slow) * 0.1;
            x[k] += slow * turn(k, 900_000.0) * 4.0;
        }
        let all = find(&Frozen::from_samples(&x, INPUT_RATE, 223.936e6), 223.936e6);
        let s = all.first().expect("a DAB signal");
        s.check();
        assert_eq!(s.says, "Ether One, Lark Classics, Radio Nowhere");
        assert!(s.texts(false).contains("3 steady carriers"), "{}", s.texts(false));
    }

    /// Freezes the last seconds of real recordings: DAB_FILES holds their paths, with ; between them.
    /// Shows only what kind of signal was found and how many stations.
    #[test]
    #[ignore = "needs recordings at 2.048 MS/s, 8 bits signed (HackRF)"]
    fn recordings() {
        for path in std::env::var("DAB_FILES").unwrap().split(';') {
            use std::io::{Read, Seek, SeekFrom};
            let mut file = std::fs::File::open(path).unwrap();
            let long = file.metadata().unwrap().len();
            // from several places, as if frozen there
            for part in 1..=5 {
                let from = long / 6 * part & !1;
                file.seek(SeekFrom::Start(from)).unwrap();
                let mut raw = Vec::new();
                (&mut file).take(INPUT_RATE as u64 * 2 * 4).read_to_end(&mut raw).unwrap();
                let mut x = Vec::new();
                crate::source::convert(crate::settings::FileFormat::Cs8, &raw, &mut x);
                let all = find(&Frozen::from_samples(&x, INPUT_RATE, 223.936e6), 223.936e6);
                let what = all.first().map_or("nothing".into(), |s| format!("{} stations, {} pages", s.says.split(", ").count(), s.pages.len()));
                println!("{path} at {:.0} s: {what}", from as f64 / 2.0 / INPUT_RATE as f64);
            }
        }
    }

    /// The app's real decoder reads the same from this signal. So what is shown here is what it does.
    #[cfg(feature = "dab")]
    #[test]
    fn same_as_the_decoder() {
        let mut rng = noise::Rng(4);
        let x = transmit(&made_up(), 4, &mut rng);
        let mut d = crate::dab::receiver::DabReceiver::new();
        let begin = std::time::Instant::now();
        while begin.elapsed().as_secs() < 20 {
            for c in x.chunks(FRAME / 4) {
                d.process(c, INPUT_RATE, 227_360_000, &mut Vec::new());
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            if d.state.services.len() == 3 && d.state.services.iter().all(|s| !s.label.is_empty()) {
                break;
            }
        }
        let mut names: Vec<_> = d.state.services.iter().map(|s| s.label.trim().to_string()).collect();
        names.sort();
        assert_eq!(names, ["Ether One", "Lark Classics", "Radio Nowhere"]);
        assert_eq!(d.state.ensemble_id, 0xF042);
        d.release();
    }
}
