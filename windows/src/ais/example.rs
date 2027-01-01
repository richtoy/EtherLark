//! An AIS transmitter, for the tests and the Microscope's example. All ships are made up.

use super::demod::{BAUD, checksum, turned};
use crate::dsp::C32;

/// Puts fields of some bits one after the other.
#[derive(Default)]
pub struct Writer(Vec<bool>);

impl Writer {
    pub fn new(number: u32, mmsi: u32) -> Self {
        Self::default().put(number, 6).put(0, 2).put(mmsi, 30)
    }
    pub fn put(mut self, v: u32, n: usize) -> Self {
        self.0.extend((0..n).rev().map(|i| v.checked_shr(i as u32).unwrap_or(0) & 1 == 1));
        self
    }
    #[cfg(test)]
    pub fn text(self, s: &str, n: usize) -> Self {
        let all = s.bytes().chain(std::iter::repeat(b'@')).take(n);
        all.fold(self, |w, c| w.put((c & 0x3F) as u32, 6))
    }
    pub fn place(self, p: Option<(f64, f64)>) -> Self {
        let (lat, lon) = p.unwrap_or((91.0, 181.0));
        self.put((lon * 600_000.0).round() as i32 as u32, 28).put((lat * 600_000.0).round() as i32 as u32, 27)
    }
    /// Bytes, with zeros up to `bits`.
    pub fn bytes(mut self, bits: usize) -> Vec<u8> {
        self.0.resize(bits, false);
        self.0.chunks(8).map(|c| c.iter().fold(0, |v, b| v << 1 | *b as u8) << (8 - c.len())).collect()
    }
}

/// Position of a big ship (types 1 to 3).
#[allow(clippy::too_many_arguments)]
pub fn position(number: u32, mmsi: u32, status: u32, p: Option<(f64, f64)>, knots: f32, course: f32, heading: u32, turn: Option<i32>) -> Vec<u8> {
    let turn = turn.map_or(-128, |t| ((t.abs() as f32).sqrt() * 4.733).round() as i32 * t.signum());
    let w = Writer::new(number, mmsi).put(status, 4).put(turn as u32, 8).put((knots * 10.0).round() as u32, 10).put(1, 1);
    w.place(p).put((course * 10.0).round() as u32, 12).put(heading, 9).bytes(168)
}

/// Name and voyage of a big ship (type 5). `size`: length and width.
#[cfg(test)]
pub fn voyage(mmsi: u32, callsign: &str, name: &str, ship_type: u32, size: (u32, u32), draught: f32, destination: &str) -> Vec<u8> {
    let w = Writer::new(5, mmsi).put(0, 2).put(0, 30).text(callsign, 7).text(name, 20).put(ship_type, 8);
    let w = w.put(size.0 * 3 / 4, 9).put(size.0 - size.0 * 3 / 4, 9).put(size.1 / 2, 6).put(size.1 - size.1 / 2, 6).put(1, 4);
    w.put(7, 4).put(14, 5).put(18, 5).put(30, 6).put((draught * 10.0) as u32, 8).text(destination, 20).bytes(424)
}

/// The bits of a transmission as symbols (true: the higher frequency), from the 0101… to the end flag.
pub fn transmission(message: &[u8]) -> Vec<bool> {
    let flag = [false, true, true, true, true, true, true, false];
    let mut bits: Vec<bool> = (0..24).map(|i| i % 2 == 1).chain(flag).collect();
    let mut ones = 0;
    for b in message.iter().copied().chain(checksum(message).to_le_bytes()) {
        for i in 0..8 {
            let one = b >> i & 1 == 1;
            bits.push(one);
            ones = if one { ones + 1 } else { 0 };
            if ones == 5 {
                bits.push(false);
                ones = 0;
            }
        }
    }
    bits.extend(flag);
    let mut up = false;
    bits.iter().map(|b| { up ^= !b; up }).collect()
}

/// Adds a transmission to `iq` from `at` seconds on, with the transmitter's power going up and down
/// over four symbols.
pub fn modulate(iq: &mut [C32], rate: f64, at: f64, symbols: &[bool], offset_hz: f64, amplitude: f64) {
    let per = rate / BAUD;
    let sign = |up: bool| if up { 1.0 } else { -1.0 };
    let (first, last) = ((at * rate - 4.0 * per).ceil().max(0.0) as usize, (at * rate + (symbols.len() as f64 + 4.0) * per) as usize);
    let (mut over, mut done) = (0.0, 0);
    for i in first..last.min(iq.len()) {
        // in symbols; a symbol begins to show one symbol early
        let t = i as f64 / per - at * rate / per;
        while done < symbols.len() && t - (done as f64 - 1.0) >= 3.0 {
            over += sign(symbols[done]);
            done += 1;
        }
        let now: f64 = (done..symbols.len().min(done + 4)).map(|k| sign(symbols[k]) * turned(t - (k as f64 - 1.0))).sum();
        let phase = (over + now) * std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU * offset_hz * i as f64 / rate;
        let edge = ((t + 4.0) / 4.0).min((symbols.len() as f64 + 4.0 - t) / 4.0).clamp(0.0, 1.0);
        let v = C32::from_polar((amplitude * edge) as f32, phase.rem_euclid(std::f64::consts::TAU) as f32);
        iq[i] += v;
    }
}
