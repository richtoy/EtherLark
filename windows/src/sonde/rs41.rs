//! The Vaisala RS41, the most common weather balloon: 4800 bit/s, about one frame a second.
//!
//! ```text
//!  ~~~~~~ | 8 bytes start | 2 × 24 check bytes | 1 length | blocks: number, length, contents, CRC-16 | ~~~~~~
//!           all of it is XORed with a fixed row of 64 bytes;  lowest bit first
//! ```
//!
//! The error correction (Reed-Solomon) works on two interleaved words: one from the even bytes, one from
//! the odd ones. The sensors send bare counts. What temperature they mean follows from calibration data, which are
//! sent along in 51 portions, one in each frame.
//!
//! The format was worked out by radio amateurs. Learnt from rs1729's "RS" (GPL-3.0), where the
//! formulas for humidity and pressure go back to DF9DQ and stsst; this is code of our own.

use super::ecc::{self, CHECK, N};
use super::{Measured, Report};
use std::collections::HashMap;

pub const BAUD: f64 = 4800.0;
/// The first 8 bytes as they are sent, lowest bit first.
pub const START: [u8; 8] = [0x10, 0xB6, 0xCA, 0x11, 0x22, 0x96, 0x12, 0xF8];
/// Bytes of a normal frame, and of one with room for the data of more instruments.
pub const SHORT: usize = 320;
pub const LONG: usize = 518;
/// Where the blocks begin, and where the length is.
pub const BLOCKS: usize = 57;
pub const LENGTH: usize = 56;
/// Portions of calibration data, 16 bytes each.
const PORTIONS: usize = 51;

/// The bytes that a frame is XORed with. From the 25th on, each is the XOR of those 16, 14, 12 and 10 places before it.
pub const MASK: [u8; 64] = {
    let first: [u8; 24] = [
        0x96, 0x83, 0x3E, 0x51, 0xB1, 0x49, 0x08, 0x98, 0x32, 0x05, 0x59, 0x0E, 0xF9, 0x44, 0xC6, 0x26, 0x21, 0x60, 0xC2, 0xEA, 0x79, 0x5D, 0x6D, 0xA1,
    ];
    let mut m = [0; 64];
    let mut i = 0;
    while i < 64 {
        m[i] = if i < 24 { first[i] } else { m[i - 16] ^ m[i - 14] ^ m[i - 12] ^ m[i - 10] };
        i += 1;
    }
    m
};

/// A frame after the error correction.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub bytes: Vec<u8>,
    /// wrong bytes that were put right, in each of the two words; None: too many
    pub repaired: [Option<usize>; 2],
    /// the bytes as they arrived, without the mask
    pub raw: Vec<u8>,
}

/// Place in the frame of byte `i` of word 0 or 1.
fn place(word: usize, i: usize) -> usize {
    if i < CHECK { 8 + word * CHECK + i } else { LENGTH + word + 2 * (i - CHECK) }
}

/// The length that a frame says it has.
pub fn length(byte: u8) -> usize {
    // 0x0F or 0xF0: the one that more bits agree with
    if (byte ^ 0xF0).count_ones() < 4 { LONG } else { SHORT }
}

/// Takes the mask off and repairs errors. `soft`: the bits, positive = 1, with their size as a measure of how sure they are.
pub fn frame(soft: &[f32]) -> Frame {
    let mut bytes: Vec<u8> = (soft.chunks_exact(8).enumerate())
        .map(|(i, b)| b.iter().rev().fold(0u8, |v, s| v << 1 | (*s > 0.0) as u8) ^ MASK[i % 64])
        .collect();
    let raw = bytes.clone();
    bytes.resize(LONG, 0);
    let sure = |i: usize| soft.get(8 * i..8 * i + 8).map_or(f32::MAX, |b| b.iter().fold(f32::MAX, |a, s| a.min(s.abs())));
    let mut repaired = [None; 2];
    for (w, fixed) in repaired.iter_mut().enumerate() {
        let mut word: [u8; N] = std::array::from_fn(|i| bytes[place(w, i)]);
        // the bytes that were hardest to read, worst first
        let mut weak: Vec<usize> = (0..N).filter(|i| place(w, *i) < raw.len()).collect();
        weak.sort_by(|a, b| sure(place(w, *a)).total_cmp(&sure(place(w, *b))));
        // A word with too many errors can be repaired into a wrong one if nearly all check bytes are spent
        // on the unsure places. The CRC of each block notices that.
        *fixed = [0, 8, 14, 18].into_iter().find_map(|n| ecc::rs().repair(&mut word, &weak[..n.min(weak.len())]));
        for (i, b) in word.iter().enumerate() {
            bytes[place(w, i)] = *b;
        }
    }
    bytes.truncate(raw.len());
    Frame { bytes, repaired, raw }
}

/// CRC-16 of a block's contents.
pub fn crc(bytes: &[u8]) -> u16 {
    crate::home::link::crc16(bytes, 0x1021, 0xFFFF)
}

/// A block in a frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// place of its first byte (the number)
    pub at: usize,
    pub id: u8,
    pub len: usize,
    pub ok: bool,
}

impl Block {
    pub fn contents<'a>(&self, frame: &'a [u8]) -> &'a [u8] {
        &frame[self.at + 2..self.at + 2 + self.len]
    }
}

/// The blocks of a frame, in order.
pub fn blocks(f: &[u8]) -> Vec<Block> {
    let mut all: Vec<Block> = Vec::new();
    let read = |at: usize| {
        let (id, len) = (*f.get(at)?, *f.get(at + 1)? as usize);
        let sum = f.get(at + 2 + len..at + 4 + len)?;
        let ok = len > 0 && crc(&f[at + 2..at + 2 + len]) == u16::from_le_bytes([sum[0], sum[1]]);
        Some(Block { at, id, len, ok })
    };
    let mut at = BLOCKS;
    while let Some(b) = read(at) {
        at += b.len + 4;
        all.push(b);
    }
    // A wrong length leads astray. The usual places of the blocks are known.
    for at in [0x39, 0x65, 0x93, 0xB5, 0x112] {
        if !all.iter().any(|b| b.ok && b.at <= at && at < b.at + b.len + 4) {
            all.extend(read(at).filter(|b| b.ok));
        }
    }
    all.sort_by_key(|b| (b.at, !b.ok));
    all.dedup_by_key(|b| b.at);
    all
}

/// What the calibration portions of one balloon said so far.
#[derive(Clone)]
pub struct Calibration {
    bytes: [u8; PORTIONS * 16],
    have: u64,
}

impl Default for Calibration {
    fn default() -> Self {
        Self { bytes: [0; PORTIONS * 16], have: 0 }
    }
}

impl Calibration {
    pub fn add(&mut self, portion: u8, data: &[u8]) {
        let i = portion as usize;
        if i < PORTIONS {
            self.bytes[i * 16..i * 16 + 16].copy_from_slice(data);
            self.have |= 1 << i;
        }
    }
    pub fn portions(&self) -> u32 {
        self.have.count_ones()
    }
    /// Are these bytes there?
    fn has(&self, from: usize, to: usize) -> bool {
        (from / 16..=(to - 1) / 16).all(|i| self.have >> i & 1 == 1)
    }
    /// `n` numbers from `at` on, if they are there.
    fn floats<const K: usize>(&self, at: usize) -> Option<[f64; K]> {
        self.has(at, at + 4 * K)
            .then(|| std::array::from_fn(|i| f32::from_le_bytes(self.bytes[at + 4 * i..at + 4 * i + 4].try_into().unwrap()) as f64))
    }

    /// "RS41-SG", "RS41-SGP", ...
    pub fn model(&self) -> Option<String> {
        let name = self.has(0x218, 0x222).then(|| &self.bytes[0x218..0x222])?;
        let name: String = name.iter().take_while(|c| c.is_ascii_graphic()).map(|c| *c as char).collect();
        name.starts_with("RS41").then_some(name)
    }
    /// The frequency it is set to, Hz.
    pub fn frequency(&self) -> Option<f64> {
        let (low, high) = (self.bytes[2], self.bytes[3]);
        self.has(2, 4).then(|| 400e6 + 40e3 * high as f64 + 10e3 * (low >> 6) as f64)
    }

    /// Temperature of a platinum resistor. `count`: for it, and for two resistors that are known exactly.
    fn temperature(&self, count: [f64; 3], curve: usize, correction: usize) -> Option<f64> {
        let [r1, r2] = self.floats(61)?;
        let (p, c): ([f64; 3], [f64; 3]) = (self.floats(curve)?, self.floats(correction)?);
        let [f, f1, f2] = count;
        if f2 == f1 {
            return None;
        }
        let gain = (f2 - f1) / (r2 - r1);
        let r = (f / gain - (f1 * r2 - f2 * r1) / (f2 - f1)) * c[0];
        let t = (p[0] + p[1] * r + p[2] * r * r + c[1]) * (1.0 + c[2]);
        (-120.0..80.0).contains(&t).then_some(t)
    }

    /// Relative humidity from the capacity of the sensor. `air`, `sensor`: temperatures. `hpa`: pressure.
    fn humidity(&self, count: [f64; 3], air: f64, sensor: f64, hpa: f64) -> Option<f64> {
        let [c1, c2] = self.floats(69)?;
        let [h0, h1] = self.floats(117)?;
        let curve: [f64; 42] = self.floats(125)?;
        let (by_pressure, by_heat): ([f64; 3], [f64; 12]) = (self.floats(678)?, self.floats(698)?);
        let [f, f1, f2] = count;
        if f2 == f1 {
            return None;
        }
        let capacity = c1 + (c2 - c1) * (f - f1) / (f2 - f1);
        let mut c = (capacity / h0 - 1.0) * h1;
        let t = (sensor - 20.0) / 180.0;
        // the pressure has an influence, and that one depends on the temperature
        let bar = hpa / 1000.0;
        let mut less = 0.0;
        for j in 0..3 {
            let b = by_pressure[j];
            let p = b * (bar / (1.0 + b * bar) - c.powi(j as i32) / (1.0 + b));
            less += p * (0..4).map(|k| by_heat[4 * j + k] * t.powi(k as i32)).sum::<f64>();
        }
        c -= less;
        let rh: f64 = (0..7).map(|j| c.powi(j as i32) * (0..6).map(|k| curve[6 * j + k] * t.powi(k as i32)).sum::<f64>()).sum();
        // the sensor is heated, so the air at it is drier than outside
        let rh = rh * super::saturation(sensor) / super::saturation(air);
        rh.is_finite().then(|| rh.clamp(0.0, 100.0))
    }

    /// Pressure, hPa. `heat`: temperature of the sensor.
    fn pressure(&self, count: [f64; 3], heat: f64) -> Option<f64> {
        // only the models with a P in their name have the sensor
        if !self.model()?.contains('P') {
            return None;
        }
        let c: [f64; 18] = self.floats(606)?;
        // where each of them belongs in the 6 × 4 table (the other places are 0)
        let at = [0, 4, 8, 12, 16, 20, 24, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11];
        let mut table = [0.0; 25];
        at.iter().zip(c).for_each(|(i, v)| table[*i] = v);
        let [f, f1, f2] = count;
        if f2 == f1 || f == f1 {
            return None;
        }
        let a = table[24] / ((f - f1) / (f2 - f1));
        let p: f64 = (0..6).map(|j| a.powi(j as i32) * (0..4).map(|k| table[4 * j + k] * heat.powi(k as i32)).sum::<f64>()).sum();
        (0.5..1200.0).contains(&p).then_some(p)
    }
}

/// Calibration data by serial number: they stay the same during the flight.
pub type Memory = HashMap<String, Calibration>;

fn u24(b: &[u8]) -> f64 {
    u32::from_le_bytes([b[0], b[1], b[2], 0]) as f64
}

/// What a frame says. None if it isn't known from which balloon it is.
pub fn read(f: &Frame, memory: &mut Memory) -> Option<Report> {
    let b = &f.bytes;
    let all = blocks(b);
    let get = |id: u8, least: usize| all.iter().find(|k| k.ok && k.id == id && k.len >= least).map(|k| k.contents(b));

    let id = get(0x79, 40)?;
    let serial = std::str::from_utf8(&id[2..10]).ok().filter(|s| s.bytes().all(|c| c.is_ascii_alphanumeric()))?;
    let mut r = Report {
        maker: "Vaisala",
        model: "RS41".into(),
        serial: serial.into(),
        number: Some(u16::from_le_bytes([id[0], id[1]]) as u32),
        battery: Some(id[10] as f64 / 10.0),
        ..Default::default()
    };
    let cal = memory.entry(serial.into()).or_default();
    cal.add(id[23], &id[24..40]);
    r.calibration = Some(cal.portions() as f32 / PORTIONS as f32);
    r.set_to = cal.frequency();
    if let Some(m) = cal.model() {
        r.model = m;
    }

    if let Some(g) = get(0x7C, 6) {
        let week = u16::from_le_bytes([g[0], g[1]]) as i64;
        let ms = u32::from_le_bytes(g[2..6].try_into().unwrap()) as i64;
        r.time = super::gps_time(week, ms);
    }
    if let Some(p) = get(0x7B, 19) {
        r.place_earth_centred(&p[..18]);
        r.satellites = Some(p[18] as u32);
    }
    // newer ones have position and time in one block
    if let Some(p) = get(0x82, 26) {
        r.place_earth_centred(&p[..18]);
        let n = |i: usize| p[i] as u32;
        r.time = chrono::NaiveDate::from_ymd_opt(n(18) as i32 | (n(19) as i32) << 8, n(20), n(21))
            .and_then(|d| d.and_hms_milli_opt(n(22), n(23), n(24), n(25).min(99) * 10));
    }
    if let Some(s) = get(0x83, 25) {
        r.satellites = Some(s[4..25].iter().map(|b| b.count_ones()).sum());
    }
    // without a pressure sensor: the block 0x7F of the military model is shorter
    if let Some(m) = get(0x7A, 40).or_else(|| get(0x7F, 27)) {
        let count = |i: usize| [u24(&m[9 * i..]), u24(&m[9 * i + 3..]), u24(&m[9 * i + 6..])];
        let air = cal.temperature(count(0), 77, 89);
        let sensor = cal.temperature(count(2), 293, 305);
        let hpa = (m.len() >= 40).then(|| cal.pressure(count(3), i16::from_le_bytes([m[38], m[39]]) as f64 / 100.0)).flatten();
        let near = hpa.or_else(|| r.position.map(|p| super::standard_pressure(p.2)));
        r.measured = Measured {
            temperature: air,
            humidity: air.zip(sensor).zip(near).and_then(|((a, s), p)| cal.humidity(count(1), a, s, p)),
            pressure: hpa,
        };
    }
    r.encrypted = all.iter().any(|k| k.ok && k.id == 0x80);
    for k in all.iter().filter(|k| k.ok && k.id == 0x7E) {
        // a number of the instrument, and its data as hexadecimal digits
        if let Some(text) = k.contents(b).get(1..).and_then(|c| std::str::from_utf8(c).ok()) {
            r.extra = Some(super::instrument(text));
        }
    }
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_and_start() {
        assert_eq!(MASK[60..], [0xBF, 0x7B, 0x4C, 0xC1]);
        // (known from recordings)
        let start: Vec<u8> = START.iter().zip(MASK).map(|(a, m)| a ^ m).collect();
        assert_eq!(start, [0x86, 0x35, 0xF4, 0x40, 0x93, 0xDF, 0x1A, 0x60]);
        assert_eq!((length(0x0F), length(0xF0), length(0x4F), length(0xB0)), (SHORT, LONG, SHORT, LONG));
        // the block that fills up a normal frame has this CRC
        assert_eq!(crc(&[0; 17]), 0xC7EC);
    }
}
