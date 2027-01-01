//! A made-up home with a bridge, lamps and a dimmer, for the tests, the Microscope and the pictures. All
//! addresses are invented; the contents are random bytes, as encrypted ones look.

use super::phy;
use crate::dsp::C32;

/// Adds a frame (with checksum) to `x`, whose middle is `offset` Hz below the signal. `clock`: the
/// transmitter's clock error, in millionths.
pub fn transmit(x: &mut [C32], rate: f64, at: f64, offset: f64, level: f32, frame: &[u8], clock: f64) {
    let symbols = phy::symbols(frame);
    let chips: Vec<f32> =
        symbols.iter().flat_map(|&s| (0..32).map(move |i| if phy::chips(s) >> (31 - i) & 1 == 1 { 1.0 } else { -1.0 })).collect();
    let chip_rate = 2e6 * (1.0 + clock * 1e-6);
    let first = (at * rate).ceil() as usize;
    let count = ((chips.len() + 1) as f64 / chip_rate * rate) as usize;
    for (n, v) in x.iter_mut().enumerate().skip(first).take(count) {
        // in chips since the start; a half wave lasts two
        let t = (n as f64 / rate - at) * chip_rate;
        let k = t as usize;
        let wave = |i: usize| chips.get(i).copied().unwrap_or(0.0) * (std::f64::consts::FRAC_PI_2 * (t - i as f64)).sin() as f32;
        let (a, b) = (wave(k), if k > 0 { wave(k - 1) } else { 0.0 });
        let y = if k % 2 == 0 { C32::new(a, b) } else { C32::new(b, a) };
        *v += y * level * C32::from_polar(1.0, ((offset * n as f64 / rate).fract() * std::f64::consts::TAU) as f32);
    }
}

#[cfg(test)]
/// How long a frame is on the air, seconds.
pub fn airtime(frame: &[u8]) -> f64 {
    (phy::symbols(frame).len() * phy::SYMBOL) as f64 / phy::RATE
}

pub const PAN: u16 = 0x1A2B;
pub const BRIDGE: u16 = 0x0001;
#[cfg(test)]
pub const KITCHEN: u16 = 0xA00B;
#[cfg(test)]
pub const HALL: u16 = 0xC00D;
#[cfg(test)]
pub const DIMMER: u16 = 0xB00C;

/// The invented long address: Philips' first three bytes, then zeros and the short one.
pub fn long(short: u16) -> u64 {
    0x0017_8800_0000_0000 | short as u64
}

fn finish(mut b: Vec<u8>) -> Vec<u8> {
    b.extend(phy::crc(&b).to_le_bytes());
    b
}

/// Another hop of a message: `hop` sends it to `to`, `from` was the first to send it, `dest` is the
/// last to get it. `command`: of the network itself.
pub struct Hop {
    pub hop: u16,
    pub next: u16,
    pub from: u16,
    pub dest: u16,
    pub mac_sequence: u8,
    pub sequence: u8,
    pub radius: u8,
    pub command: bool,
    pub contents: usize,
}

impl Hop {
    pub fn frame(&self) -> Vec<u8> {
        let ack = self.next < 0xFFF8;
        let mut b = vec![if ack { 0x61 } else { 0x41 }, 0x88, self.mac_sequence];
        b.extend(PAN.to_le_bytes());
        b.extend(self.next.to_le_bytes());
        b.extend(self.hop.to_le_bytes());
        b.extend([0x08 | self.command as u8, 0x02]);
        b.extend(self.dest.to_le_bytes());
        b.extend(self.from.to_le_bytes());
        b.extend([self.radius, self.sequence, 0x28, 1, 0, 0, 0]);
        b.extend(long(self.hop).to_le_bytes());
        b.push(0);
        b.extend((0..self.contents).map(|i| (i as u8).wrapping_mul(151) ^ self.sequence.wrapping_mul(93) ^ 0x3C));
        finish(b)
    }
}

#[cfg(test)]
pub fn ack(sequence: u8) -> Vec<u8> {
    finish(vec![2, 0, sequence])
}

#[cfg(test)]
/// "Anything for me?"
pub fn poll(network: u16, from: u16, to: u16, sequence: u8) -> Vec<u8> {
    let mut b = vec![0x63, 0x88, sequence];
    b.extend(network.to_le_bytes());
    b.extend(to.to_le_bytes());
    b.extend(from.to_le_bytes());
    b.push(4);
    finish(b)
}

#[cfg(test)]
/// What is on the air in a second and a half, as (time, sender, frame): the dimmer is pressed, the bridge tells
/// all lamps, and the lamps pass it on. Each `round` has other numbers.
pub fn evening(round: u8) -> Vec<(f64, u16, Vec<u8>)> {
    let m = |hop, next, from, dest, mac_sequence: u8, sequence: u8, radius, command, contents| {
        let (mac_sequence, sequence) = (mac_sequence.wrapping_add(4 * round), sequence.wrapping_add(round));
        Hop { hop, next, from, dest, mac_sequence, sequence, radius, command, contents }.frame()
    };
    let mut all: Vec<(f64, u16, Vec<u8>)> = Vec::new();
    let mut add = |at: f64, from: u16, f: Vec<u8>, confirm: Option<u16>| {
        let end = at + airtime(&f) + 192e-6;
        let n = f[2];
        all.push((at, from, f));
        if let Some(c) = confirm {
            all.push((end, c, ack(n)));
        }
    };
    add(0.010, KITCHEN, m(KITCHEN, 0xFFFF, KITCHEN, 0xFFFC, 20, 40, 1, true, 18), None);
    add(0.100, DIMMER, poll(PAN, DIMMER, KITCHEN, 70u8.wrapping_add(4 * round)), Some(KITCHEN));
    // the button: by way of the kitchen lamp to the bridge
    add(0.200, DIMMER, m(DIMMER, KITCHEN, DIMMER, BRIDGE, 71, 5, 30, false, 32), Some(KITCHEN));
    add(0.212, KITCHEN, m(KITCHEN, BRIDGE, DIMMER, BRIDGE, 21, 5, 29, false, 32), Some(BRIDGE));
    // to all lamps, which pass it on
    add(0.300, BRIDGE, m(BRIDGE, 0xFFFF, BRIDGE, 0xFFFD, 130, 9, 30, false, 24), None);
    add(0.318, KITCHEN, m(KITCHEN, 0xFFFF, BRIDGE, 0xFFFD, 22, 9, 29, false, 24), None);
    add(0.331, HALL, m(HALL, 0xFFFF, BRIDGE, 0xFFFD, 90, 9, 29, false, 24), None);
    // one that isn't confirmed at first
    let again = m(BRIDGE, HALL, BRIDGE, HALL, 131, 10, 30, false, 20);
    add(0.700, BRIDGE, again.clone(), None);
    add(0.706, BRIDGE, again, Some(HALL));
    add(0.740, HALL, m(HALL, BRIDGE, HALL, BRIDGE, 91, 50, 30, false, 28), Some(BRIDGE));
    add(1.100, DIMMER, poll(PAN, DIMMER, KITCHEN, 72u8.wrapping_add(4 * round)), Some(KITCHEN));
    add(1.250, HALL, m(HALL, 0xFFFF, HALL, 0xFFFC, 92, 51, 1, true, 18), None);
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all
}
