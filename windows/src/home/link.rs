//! From the radio signal to checked frames: one [`Link`] per radio channel.
//!
//! ```text
//! IQ ──▶ channel filter ──▶ frequency over time (pager::fsk::Signal) ──▶ search for the start
//!        of a frame ──▶ bits ──▶ bytes ──▶ length and checksum right? ──▶ Frame
//! ```
//!
//! All these radios use 2-FSK: the carrier jumps between two frequencies. Every frame begins
//! with a preamble (0101…, so that a receiver finds the beat) and a fixed pattern that marks where
//! the bytes begin. The search compares the signal with that pattern a few times per symbol, but
//! only where something is stronger than the noise. That keeps it cheap: the channels are
//! silent nearly all the time.

use crate::dsp::C32;
use crate::dsp::resampler::Channelizer;
use crate::pager::fsk::{Match, Signal, pattern};

/// Seconds of signal kept: longer than the longest frame.
const HISTORY_S: f64 = 0.25;
/// A frame has to be this much stronger than the noise, dB.
const MIN_SNR_DB: f32 = 4.0;
/// Positions tried per symbol while searching.
const STEPS: f64 = 3.0;

/// How a kind of frame looks on the air.
pub struct Format {
    /// symbols per second; with Manchester coding there are two per bit
    pub baud: f64,
    pub manchester: bool,
    /// end of the preamble and the start pattern, as symbols
    pub start: Vec<i8>,
    /// bytes needed to know the length
    pub head: usize,
    /// length of the whole frame from its first bytes; None = not a frame
    pub length: fn(&[u8]) -> Option<usize>,
    /// is the checksum right?
    pub check: fn(&[u8]) -> bool,
    /// distance of the two frequencies from the middle, Hz
    pub deviation: std::ops::Range<f32>,
    /// symbols of preamble before `start`, for the length on the air
    pub preamble: f64,
}

/// `bytes` as symbols. Manchester: a 1 is sent as 1 0 and a 0 as 0 1.
pub fn symbols(bytes: &[u8], manchester: bool) -> Vec<i8> {
    let bits = bytes.iter().flat_map(|&b| pattern(b as u64, 8));
    if manchester { bits.flat_map(|b| [b, -b]).collect() } else { bits.collect() }
}

/// A frame with a correct checksum.
#[derive(Clone, Debug)]
pub struct Frame {
    /// which of the link's formats
    pub format: usize,
    pub bytes: Vec<u8>,
    /// begin and end, seconds of signal
    pub start: f64,
    pub end: f64,
    pub snr_db: f32,
    /// where the transmitter's middle frequency was found, Hz
    pub freq: f64,
    pub deviation: f32,
}

struct Search {
    format: Format,
    /// where to look next, samples
    at: f64,
    /// start pattern found: first data symbol, and the fit
    found: Option<(f64, Match)>,
}

/// One radio channel with the formats that can occur on it.
pub struct Link {
    pub freq: f64,
    rate: f64,
    channel: Channelizer,
    bb: Vec<C32>,
    signal: Signal,
    /// None until the first block
    noise_db: Option<f32>,
    noise_at: f64,
    /// pieces of 1 ms in a row that were clearly stronger than the noise
    loud: u32,
    searches: Vec<Search>,
    /// start patterns whose frame had errors
    pub broken: u64,
}

impl Link {
    /// `pass`: half the bandwidth of the signal, Hz.
    pub fn new(in_rate: f64, freq: f64, pass: f64, formats: Vec<Format>) -> Self {
        // at least 8 samples per symbol
        let fastest = formats.iter().map(|f| f.baud).fold(0.0, f64::max);
        let rate = (fastest * 8.0).min(in_rate);
        Self {
            freq,
            rate,
            channel: Channelizer::new(in_rate, rate, pass * 1.5),
            bb: Vec::new(),
            signal: Signal::with(rate, pass, pass * 0.6),
            noise_db: None,
            noise_at: 0.0,
            loud: 0,
            searches: formats.into_iter().map(|format| Search { format, at: 0.0, found: None }).collect(),
            broken: 0,
        }
    }

    pub fn noise_db(&self) -> f32 {
        self.noise_db.unwrap_or(-150.0)
    }

    pub fn level_db(&self) -> f32 {
        self.signal.level_db
    }

    /// Seconds of signal so far.
    pub fn now(&self) -> f64 {
        self.signal.end() / self.rate
    }

    /// Decodes a block received at `center`.
    pub fn process(&mut self, iq: &[C32], center: f64, out: &mut Vec<Frame>) {
        self.channel.set_offset(self.freq - center);
        self.bb.clear();
        self.channel.process(iq, &mut self.bb);
        self.signal.push(&self.bb, (HISTORY_S * self.rate) as usize);
        self.follow_noise();
        for k in 0..self.searches.len() {
            self.search(k, out);
        }
    }

    /// The noise is the median power of pieces of 1 ms that hold no signal. A piece is taken for a
    /// signal while it is much stronger than the noise; only if that lasts for seconds, the noise
    /// itself has gone up, for example because the gain was changed.
    fn follow_noise(&mut self) {
        let piece = self.rate / 1000.0;
        let db = |p: f64| 10.0 * p.max(1e-15).log10() as f32;
        self.noise_at = self.noise_at.max(self.signal.start());
        let mut list = Vec::new();
        while self.noise_at + piece <= self.signal.end() {
            list.push(db(self.signal.power(self.noise_at, piece)));
            self.noise_at += piece;
        }
        if list.is_empty() {
            return;
        }
        match &mut self.noise_db {
            Some(n) => {
                for v in list {
                    self.loud = if v > *n + 5.0 { self.loud + 1 } else { 0 };
                    *n += match self.loud {
                        0 if v > *n => 0.01,
                        0 => -0.01,
                        1..3000 => 0.0,
                        _ => 0.05,
                    };
                }
            }
            n => {
                // the filters are still filling at the very start
                list.sort_by(f32::total_cmp);
                *n = Some(list[list.len() / 2]);
            }
        }
    }

    fn search(&mut self, k: usize, out: &mut Vec<Frame>) {
        let sig = &self.signal;
        let noise = self.noise_db.unwrap_or(-150.0);
        let gate = 10f64.powf((noise + MIN_SNR_DB) as f64 / 10.0);
        let s = &mut self.searches[k];
        let f = &s.format;
        let len = self.rate / f.baud;
        let span = f.start.len() as f64 * len;
        let per_byte = if f.manchester { 16.0 } else { 8.0 } * len;
        s.at = s.at.max(sig.start() + 2.0 * len);
        loop {
            // ---- find a start pattern
            let (data, m) = match s.found {
                Some(x) => x,
                None => {
                    if s.at + span + 3.0 * len > sig.end() {
                        return;
                    }
                    if sig.power(s.at, span) < gate {
                        // silence: nothing can begin in the first half of this stretch
                        s.at += span / 4.0;
                        continue;
                    }
                    let near = |m: &Match, q: f32| m.quality > q && f.deviation.contains(&m.deviation.abs());
                    let m = sig.compare(s.at, len, &f.start);
                    if !near(&m, 0.75) {
                        s.at += len / STEPS;
                        continue;
                    }
                    // twice, as the search can be more than half a symbol early
                    let (t, _) = sig.align(s.at, len, &f.start);
                    let (t, m) = sig.align(t, len, &f.start);
                    if !near(&m, 0.8) {
                        s.at += len / STEPS;
                        continue;
                    }
                    *s.found.insert((t + span, m))
                }
            };
            // ---- read the frame, once all of it is there
            let have = ((sig.end() - data) / per_byte).max(0.0) as usize;
            if have < f.head {
                return;
            }
            let read = |n: usize| -> Vec<u8> {
                let bit = |i: usize| {
                    let y = if f.manchester {
                        let t = data + (2 * i) as f64 * len;
                        sig.symbol(t, len) - sig.symbol(t + len, len)
                    } else {
                        sig.symbol(data + i as f64 * len, len) - m.offset
                    };
                    (y * m.deviation > 0.0) as u8
                };
                (0..n).map(|b| (0..8).fold(0, |v, i| v << 1 | bit(8 * b + i))).collect()
            };
            let total = (f.length)(&read(f.head));
            if total.is_some_and(|n| have < n) {
                return;
            }
            s.found = None;
            let bytes = total.map(read).unwrap_or_default();
            if total.is_none() || !(f.check)(&bytes) {
                self.broken += total.is_some() as u64;
                s.at = data - span + len;
                continue;
            }
            let end = data + bytes.len() as f64 * per_byte;
            let begin = data - span - f.preamble * len;
            let level_db = 10.0 * sig.power(data, end - data).max(1e-15).log10() as f32;
            out.push(Frame {
                format: k,
                bytes,
                start: begin / self.rate,
                end: end / self.rate,
                snr_db: level_db - noise,
                freq: self.freq + m.offset as f64,
                deviation: m.deviation.abs(),
            });
            s.at = end;
        }
    }
}

/// CRC with 16 bits, highest bit first.
pub fn crc16(bytes: &[u8], poly: u16, init: u16) -> u16 {
    bytes.iter().fold(init, |c, &b| {
        (0..8).fold(c ^ (b as u16) << 8, |c, _| if c & 0x8000 != 0 { c << 1 ^ poly } else { c << 1 })
    })
}
