//! Finds active Bluetooth Low Energy connections, for IQ at 20 MS/s (HackRF).
//!
//! A connected device no longer advertises. The two sides meet every connection interval (7.5 ms
//! to 4 s) on another one of 37 channels; the central sends first, the peripheral answers 150 µs
//! after the end of that packet. Ten of the channels, 2 MHz apart, are received at once, so about a
//! quarter of the meetings is heard. A packet, least significant bit first, 1 or 2 Mbit/s:
//!
//! ```text
//!  | preamble | access address | header | payload     | CRC-24 |
//!  | 1 or 2 B | 4 bytes        | 2 B    | 0–251 bytes | 3 B    |      1M: 80 µs + 8 µs per byte
//!                              |<------- whitened by channel -------->|
//! ```
//!
//! The access address and the start value of the CRC are picked at random when a connection
//! starts, and only told then. Here both are read off the packets: an access address is taken from
//! any burst that could be a packet and lasts as long as its header says, and running the CRC
//! backwards gives the start value that would make it right. When two packets on
//! different channels agree in both (56 bits), the connection is real. From then on the CRC works as usual.
//!
//! Chain: 10 channels (4 MS/s each) → bursts → preamble and frequency error → bits, see
//! [`BitReader`] → [`Packet`] → [`Table`].
//!
//! Only what kind of packet it is gets out of here: the payload is dropped after the CRC.
//! Mice, keyboards and most others encrypt it anyway.

use super::{C32, mul_add};
use crate::ble::{BitReader, Patterns, Whitener, waveform};
use crate::logitech::{double_rate, mean_power};
use std::collections::{HashMap, VecDeque};

/// Channels received at once, 2 MHz apart. The hardware is tuned between the middle two, so the
/// HackRF's DC spike is in none of them.
pub const CHANNELS: usize = 10;
/// 20 MS/s in, 4 MS/s out for each channel.
const DECIM: usize = 5;
const TAPS: usize = 60;
/// Outputs of the filter bank done together, an even number.
const BATCH: usize = 64;
/// Groups of five samples the filter needs besides the current one.
const HISTORY: usize = TAPS / DECIM - 1;
/// Channel samples per microsecond.
const PER_US: usize = 4;
/// Samples per bit when reading, for both rates.
const SPS: usize = 4;
const MOD_INDEX: f32 = 0.5;
/// Channel samples per power value: 2 µs.
const AVG: usize = 8;
/// How far over the noise a burst must be (power ratio, 7 dB).
const BURST_RATIO: f32 = 5.0;
/// A signal this much weaker (15 dB) than one on another channel at the same time belongs to it.
const SPILL_RATIO: f32 = 32.0;
/// Bits of access address and header.
const HEAD_BITS: usize = 32 + 16;
/// Duration limits in power values: an empty packet lasts 44 µs at 2 Mbit/s, the longest 2120 µs.
const MIN_STEPS: usize = 19;
const MAX_STEPS: usize = 1090;
/// Samples (4 MS/s) taken along on both sides of a burst.
const MARGIN: usize = 24;
/// Mean phase advance over a bit, without sign, above which it can't be such a packet: they have
/// about 1.2 rad, noise and Wi-Fi 1.57.
const MAX_ADVANCE: f32 = 1.42;
/// Alternation, summed over the preamble, that a start must have; about 6 if undisturbed.
const MIN_CLEAR: f32 = 2.4;
/// Alignments tried per burst besides those at its very start.
const MAX_TRIES: usize = 6;
/// How far the packet's end may be from the burst's, µs.
const END_SLACK_US: usize = 6;
/// Some transmitters send a bare carrier before the packet: Logi Bolt 14 µs.
const CARRIER_US: usize = 20;
/// Of advertising, which is no connection.
const ADVERTISING: u32 = 0x8E89_BED6;
/// A candidate address is forgotten after this time, µs.
const FORGET_US: f64 = 20e6;

#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    /// start of the preamble, µs since the receiver's creation
    pub t_us: f64,
    pub dur_us: f32,
    /// frequency, MHz
    pub mhz: u16,
    pub addr: u32,
    /// start value of the checksum as read off this packet; right if `crc_ok`
    pub crc_init: u32,
    /// 2 Mbit/s instead of 1
    pub fast: bool,
    pub crc_ok: bool,
    /// payload length, bytes; 0 only keeps the connection up. Encrypted ones include 4 bytes of
    /// checksum.
    pub bytes: usize,
    /// lower two bits of the header: 1 and 2 data, 3 control
    pub llid: u8,
    pub rssi_db: f32,
    /// frequency error of the transmitter (plus the HackRF's), Hz
    pub cfo_hz: f32,
}

/// Index of the data channel on `mhz`, which seeds the whitening; None between channels and on
/// the advertising channels.
pub fn data_channel(mhz: u16) -> Option<u8> {
    match mhz {
        2404..=2424 if mhz % 2 == 0 => Some(((mhz - 2404) / 2) as u8),
        2428..=2478 if mhz % 2 == 0 => Some(((mhz - 2428) / 2) as u8 + 11),
        _ => None,
    }
}

/// The rules the specification has for access addresses: they rule out most wrong ones.
fn valid_address(a: u32) -> bool {
    let edges = a ^ (a >> 1);
    let run = |v: u32| {
        // a run of seven or more ones
        let two = v & (v >> 1);
        let four = two & (two >> 2);
        four & (two >> 4) & (v >> 6) != 0
    };
    (a ^ ADVERTISING).count_ones() > 1
        && !run(a)
        && !run(!a)
        && a != a.rotate_left(8)
        && (edges & 0x7FFF_FFFF).count_ones() <= 24
        && ((edges >> 26) & 0x1F).count_ones() >= 2
}

/// CRC register after `bytes`, bits in the order sent, for start value `init` (as [`crc_start`]
/// gives it).
#[cfg(test)]
fn crc_end(init: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(init, |mut r, &b| {
        for k in 0..8 {
            let out = (r ^ (b >> k) as u32) & 1;
            r = (r >> 1) ^ if out == 1 { 0xDA_6000 } else { 0 };
        }
        r
    })
}

/// The start value for which `crc` is the right checksum of `bytes`: [`crc_end`] backwards.
fn crc_start(crc: u32, bytes: &[u8]) -> u32 {
    bytes.iter().rev().fold(crc, |mut r, &b| {
        for k in (0..8).rev() {
            // the polynomial's top bit is set, and the shift leaves 0 there
            let out = r >> 23 & 1;
            r = ((r ^ if out == 1 { 0xDA_6000 } else { 0 }) << 1) & 0xFF_FFFF;
            r |= out ^ (b >> k) as u32 & 1;
        }
        r
    })
}

/// Whether the two addresses are the same bits, read one to eight bits apart.
fn shifted(a: u32, b: u32) -> bool {
    (1..=8).any(|k| a >> k == b & (u32::MAX >> k) || b >> k == a & (u32::MAX >> k))
}

struct Known {
    crc_init: u32,
    /// heard on two channels with this start value
    sure: bool,
    /// channel of the last packet, MHz
    mhz: u16,
    fast: bool,
    last_us: f64,
}

/// Splits 20 MS/s samples into the channels: a filter and a 10-point DFT for every fifth sample.
///
/// It runs all the time and takes most of the receiver's time, so it is laid out for the
/// processor's vector units: each step is a loop over [`BATCH`] hops, on real and imaginary parts
/// kept apart. The channels are at odd MHz, half a point beside those of the DFT. Turning the
/// input by a quarter every five samples puts them right, and leaves nothing complex to multiply
/// by outside of the two 5-point DFTs.
pub struct FilterBank {
    taps: [f32; TAPS],
    /// Input by its place among five samples, first the real and then the imaginary parts. Holds
    /// the [`HISTORY`] last values, followed by new ones.
    lanes: Box<[[f32; HISTORY + BATCH]; 2 * DECIM]>,
    /// new values in the lanes
    fill: usize,
    /// input that doesn't make five samples yet
    rest: Vec<C32>,
    /// quarter turns of the next five samples
    turn: usize,
    /// outputs to leave out at the start, for which the filter isn't full yet
    skip: usize,
}

pub struct Receiver {
    center_mhz: u16,
    filter: FilterBank,
    /// samples of each channel, from sample `base` on
    y: Vec<Vec<C32>>,
    base: [u64; CHANNELS],
    noise: [f32; CHANNELS],
    patterns: Patterns,
    /// addresses heard, the sure ones and candidates
    known: HashMap<u32, Known>,
}

/// What could be read from a burst.
struct Reading {
    packet: Packet,
}

impl Default for FilterBank {
    fn default() -> Self {
        Self::new()
    }
}

type Batch = [f32; BATCH];

impl FilterBank {
    pub fn new() -> Self {
        use std::f64::consts::{PI, TAU};
        // 2 Mbit/s packets are about 2 MHz wide, as far apart as the channels
        let m = (TAPS - 1) as f64 / 2.0;
        let mut taps: [f32; TAPS] = std::array::from_fn(|i| {
            let x = i as f64 - m; // never 0: the number of taps is even
            let w = 0.54 - 0.46 * (TAU * i as f64 / (TAPS - 1) as f64).cos();
            ((TAU * 1.05 / 20.0 * x).sin() / (PI * x) * w) as f32
        });
        let gain: f32 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= gain);
        Self {
            taps,
            lanes: Box::new([[0.0; HISTORY + BATCH]; 2 * DECIM]),
            fill: 0,
            rest: Vec::new(),
            turn: 0,
            skip: HISTORY,
        }
    }

    /// Splits 20 MS/s samples into the channels and appends to theirs, lowest first.
    pub fn process(&mut self, x: &[C32], y: &mut [Vec<C32>]) {
        let missing = (DECIM - self.rest.len()) % DECIM;
        let (head, x) = x.split_at(missing.min(x.len()));
        self.rest.extend_from_slice(head);
        if self.rest.len() == DECIM {
            let five = std::mem::take(&mut self.rest);
            self.add(&five, y);
        }
        let whole = x.len() / DECIM * DECIM;
        self.add(&x[..whole], y);
        self.rest.extend_from_slice(&x[whole..]);
    }

    /// `x`: a multiple of five samples.
    fn add(&mut self, mut x: &[C32], y: &mut [Vec<C32>]) {
        while !x.is_empty() {
            let n = (BATCH - self.fill).min(x.len() / DECIM);
            let (now, later) = x.split_at(n * DECIM);
            x = later;
            for (i, five) in now.chunks_exact(DECIM).enumerate() {
                // times (-j)^turn
                let (c, s) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][self.turn];
                self.turn = (self.turn + 1) % 4;
                for (p, v) in five.iter().enumerate() {
                    self.lanes[p][HISTORY + self.fill + i] = v.re * c + v.im * s;
                    self.lanes[DECIM + p][HISTORY + self.fill + i] = v.im * c - v.re * s;
                }
            }
            self.fill += n;
            if self.fill == BATCH {
                self.batch(y);
                self.skip = 0;
                self.lanes.iter_mut().for_each(|l| l.copy_within(BATCH.., 0));
                self.fill = 0;
            }
        }
    }

    /// With w = e^(-jπ/10), v(n) the filtered sum of samples n, n+10, … (every other one of them
    /// negative), channel k is Σ v(n) w^(n(2k+1)), n from 0 to 9, turned by (-j)^(hop (2k+1)).
    ///
    /// Samples 5 later have been turned a quarter further. That undoes the signs, and n and n+5
    /// combine to a sum for even k and a difference for odd k. What is left for n up to 4 is
    /// w^(n(4m+1)) = (-j)^n e^(-j2πn(m-1)/5) for k = 2m, and
    /// w^(n(4m+3)) = j^n e^(-j2πn(m-3)/5) for k = 2m+1: 5-point DFTs.
    fn batch(&self, y: &mut [Vec<C32>]) {
        let mut sums = [[[0f32; BATCH]; 2 * DECIM]; 2];
        for (lane, l) in self.lanes.iter().enumerate() {
            // the filter's taps for this lane, alternating between n and n+5
            let mut u = [[0f32; BATCH]; 2];
            for k in 0..TAPS / DECIM {
                let tap = self.taps[lane % DECIM + DECIM * k];
                let l: &Batch = l[k..][..BATCH].try_into().unwrap();
                for (u, v) in u[k % 2].iter_mut().zip(l) {
                    *u = mul_add(tap, *v, *u);
                }
            }
            for i in 0..BATCH {
                sums[0][lane][i] = u[0][i] + u[1][i];
                sums[1][lane][i] = u[0][i] - u[1][i];
            }
        }
        // odd channels turn the other way: every other hop is negative
        let first = (self.turn + 4 - BATCH % 4) % 4 + 4 - HISTORY % 4;
        for (odd, sums) in sums.iter().enumerate() {
            let (re, im) = sums.split_at(DECIM);
            let out = dft5(re.try_into().unwrap(), im.try_into().unwrap(), odd == 1);
            for (point, (re, im)) in out.iter().enumerate() {
                let m = (point + if odd == 1 { 3 } else { 1 }) % DECIM;
                // point k is the channel at 2k+1 MHz, from 11 on the negative ones
                let y = &mut y[(2 * m + odd + CHANNELS / 2) % CHANNELS];
                let sign = if odd == 1 && first % 2 == 1 { -1.0 } else { 1.0 };
                let signs = [sign, if odd == 1 { -sign } else { sign }];
                y.extend((self.skip..BATCH).map(|i| C32::new(re[i], im[i]) * signs[i % 2]));
            }
        }
    }
}

/// [`BATCH`] 5-point DFTs of x(n) (-j)^n, or of x(n) j^n if `back`. Gives real and imaginary part
/// of each point.
fn dft5(re: &[Batch; 5], im: &[Batch; 5], back: bool) -> [(Batch, Batch); 5] {
    // cos and sin of 72° and 144°
    const C: [f32; 2] = [0.309_017, -0.809_017];
    const S: [f32; 2] = [0.951_056_5, 0.587_785_25];
    let mut out = [([0f32; BATCH], [0f32; BATCH]); 5];
    let q = if back { -1.0 } else { 1.0 };
    for i in 0..BATCH {
        let x0 = (re[0][i], im[0][i]);
        let x1 = (q * im[1][i], -q * re[1][i]);
        let x2 = (-re[2][i], -im[2][i]);
        let x3 = (-q * im[3][i], q * re[3][i]);
        let x4 = (re[4][i], im[4][i]);
        let (a, b) = ((x1.0 + x4.0, x1.1 + x4.1), (x2.0 + x3.0, x2.1 + x3.1));
        let (d, e) = ((x1.0 - x4.0, x1.1 - x4.1), (x2.0 - x3.0, x2.1 - x3.1));
        let even = |c1: f32, c2: f32| {
            (
                mul_add(c1, a.0, mul_add(c2, b.0, x0.0)),
                mul_add(c1, a.1, mul_add(c2, b.1, x0.1)),
            )
        };
        let odd = |s1: f32, s2: f32| {
            (mul_add(s1, d.0, s2 * e.0), mul_add(s1, d.1, s2 * e.1))
        };
        let (m1, m2) = (even(C[0], C[1]), even(C[1], C[0]));
        let (n1, n2) = (odd(S[0], S[1]), odd(S[1], -S[0]));
        (out[0].0[i], out[0].1[i]) = (x0.0 + a.0 + b.0, x0.1 + a.1 + b.1);
        (out[1].0[i], out[1].1[i]) = (m1.0 + n1.1, m1.1 - n1.0);
        (out[2].0[i], out[2].1[i]) = (m2.0 + n2.1, m2.1 - n2.0);
        (out[3].0[i], out[3].1[i]) = (m2.0 - n2.1, m2.1 + n2.0);
        (out[4].0[i], out[4].1[i]) = (m1.0 - n1.1, m1.1 + n1.0);
    }
    out
}

impl Receiver {
    /// `center_mhz` is the hardware's frequency, an odd number.
    pub fn new(center_mhz: u16) -> Self {
        Self {
            center_mhz,
            filter: FilterBank::new(),
            y: vec![Vec::new(); CHANNELS],
            base: [0; CHANNELS],
            noise: [0.0; CHANNELS],
            patterns: Patterns::new(MOD_INDEX),
            known: HashMap::new(),
        }
    }

    /// Frequency of a channel, lowest first.
    fn mhz(&self, channel: usize) -> u16 {
        self.center_mhz + 2 * channel as u16 + 1 - CHANNELS as u16
    }

    /// Noise floor in a channel's 2 MHz, dBFS: the mean over the channels.
    pub fn noise_db(&self) -> f32 {
        let mean = self.noise.iter().sum::<f32>() / CHANNELS as f32;
        10.0 * mean.max(1e-10).log10()
    }

    /// Processes 20 MS/s samples and appends the packets of connections, in order of time.
    pub fn process(&mut self, x: &[C32], out: &mut Vec<Packet>) {
        self.filter.process(x, &mut self.y);
        let mut found = Vec::new();
        let power: Vec<Vec<f32>> = self
            .y
            .iter()
            .map(|y| y.chunks_exact(AVG).map(mean_power).collect())
            .collect();
        let start = self.base;
        for ch in 0..CHANNELS {
            // one of them is an advertising channel
            if data_channel(self.mhz(ch)).is_some() {
                self.scan_channel(ch, &power, &start, &mut found);
            } else {
                let keep = power[ch].len().saturating_sub(MAX_STEPS) * AVG;
                self.base[ch] += keep as u64;
                self.y[ch].drain(..keep);
            }
        }
        // a strong packet is also heard on the channels beside its own: keep the strongest
        found.sort_by(|a, b| b.packet.rssi_db.total_cmp(&a.packet.rssi_db));
        let mut kept: Vec<Reading> = Vec::new();
        for r in found {
            let copy = |q: &Reading| {
                q.packet.addr == r.packet.addr && (q.packet.t_us - r.packet.t_us).abs() < 20.0
            };
            if !kept.iter().any(copy) {
                kept.push(r);
            }
        }
        kept.sort_by(|a, b| a.packet.t_us.total_cmp(&b.packet.t_us));
        for r in kept {
            let t = r.packet.t_us;
            let k = self.known.entry(r.packet.addr).or_insert(Known {
                crc_init: r.packet.crc_init,
                sure: false,
                mhz: r.packet.mhz,
                fast: r.packet.fast,
                last_us: f64::NEG_INFINITY,
            });
            let agrees = k.crc_init == r.packet.crc_init;
            if !k.sure {
                // Anything else that is sent twice alike, such as a wifi beacon, is misread twice
                // alike. A connection changes channel, and with it the whitening of its bits.
                k.sure = agrees && k.mhz != r.packet.mhz;
                k.mhz = r.packet.mhz;
                k.crc_init = r.packet.crc_init;
            }
            k.last_us = t;
            if k.sure {
                out.push(Packet {
                    crc_ok: agrees,
                    ..r.packet
                });
            }
        }
        let now = self.base[0] as f64 / PER_US as f64;
        if self.known.len() > 5000 || self.known.values().any(|k| now - k.last_us > 2.0 * FORGET_US)
        {
            self.known.retain(|_, k| now - k.last_us < FORGET_US);
        }
    }

    /// `power` has the power of all channels in steps of [`AVG`], from samples `start` on.
    fn scan_channel(
        &mut self,
        ch: usize,
        power: &[Vec<f32>],
        start: &[u64; CHANNELS],
        out: &mut Vec<Reading>,
    ) {
        let mut y = std::mem::take(&mut self.y[ch]);
        let p = &power[ch];
        // what is heard here at step `i` comes from a much stronger packet on another channel
        let spill = |i: usize, level: f32| {
            (0..CHANNELS).any(|c| {
                let at = (start[ch] / AVG as u64 + i as u64).checked_sub(start[c] / AVG as u64);
                at.and_then(|k| power[c].get(k as usize))
                    .is_some_and(|&v| v > SPILL_RATIO * level)
            })
        };
        // noise: a low percentile, so packets don't count
        if p.len() >= 40 {
            let k = p.len() / 4;
            let now = *p.clone().select_nth_unstable_by(k, f32::total_cmp).1;
            let n = &mut self.noise[ch];
            *n = if *n == 0.0 { now } else { *n * 0.9 + now * 0.1 };
        }
        let limit = self.noise[ch].max(1e-12) * BURST_RATIO;
        const SIDE: usize = MARGIN / AVG;
        let mut keep = p.len().saturating_sub(SIDE);
        let mut i = SIDE;
        while i < p.len() {
            // a packet starts with a rise of 6 dB, from noise or from something weaker
            if p[i] < limit || p[i] < 4.0 * p[i - 2] {
                i += 1;
                continue;
            }
            let level = p[i..p.len().min(i + 4)].iter().copied().fold(0.0, f32::max);
            let end =
                (i..p.len().min(i + MAX_STEPS + 1)).find(|&k| k > i + 2 && p[k] < level / 4.0);
            let steps = end.unwrap_or(p.len()) - i;
            if steps <= MAX_STEPS && end.is_none_or(|e| e + SIDE > p.len()) {
                keep = i - SIDE; // goes on in the next block
                break;
            }
            // a rise takes two or three steps: once is enough
            let mut next = i + 3;
            if (MIN_STEPS..=MAX_STEPS).contains(&steps) && !spill(i + 3, level) {
                let z = &y[i * AVG - MARGIN..(i + steps) * AVG + MARGIN];
                if let Some(mut r) = self.burst(z, self.mhz(ch)) {
                    r.packet.t_us +=
                        (self.base[ch] + (i * AVG - MARGIN) as u64) as f64 / PER_US as f64;
                    out.push(r);
                    next = i + steps;
                }
            }
            i = next;
        }
        y.drain(..keep * AVG);
        self.base[ch] += (keep * AVG) as u64;
        self.y[ch] = y;
    }

    /// Reads the packet in `y`, which has [`MARGIN`] samples of what is around it on both sides.
    fn burst(&self, y: &[C32], mhz: u16) -> Option<Reading> {
        let slow = self.read(y, MARGIN, mhz, false);
        if slow.as_ref().is_some_and(|r| self.fits_known(r)) {
            return slow;
        }
        let fast = self.read(&double_rate(y), 2 * MARGIN, mhz, true);
        if fast.as_ref().is_some_and(|r| self.fits_known(r)) {
            return fast;
        }
        slow.or(fast)
    }

    fn fits_known(&self, r: &Reading) -> bool {
        let k = self.known.get(&r.packet.addr);
        k.is_some_and(|k| k.crc_init == r.packet.crc_init && k.fast == r.packet.fast)
    }

    /// Reads `z`, 4 samples per bit, with `margin` samples of surroundings.
    fn read(&self, z: &[C32], margin: usize, mhz: u16, fast: bool) -> Option<Reading> {
        let (first, last) = (margin, z.len() - margin);
        // the preamble: one byte, or two at 2 Mbit/s
        let preamble = if fast { 16 } else { 8 };
        let shortest = (preamble + HEAD_BITS + 24) * SPS;
        if last - first + 4 * SPS < shortest {
            return None;
        }
        // phase advance over the bit that ends at sample n
        let turn = |n: usize| z[n] * z[n - SPS].conj();
        let v: Vec<f32> = (0..z.len().min(first + (preamble + HEAD_BITS + 24) * SPS))
            .map(|n| if n < SPS { 0.0 } else { turn(n).arg() })
            .collect();
        let body = &v[first + SPS..v.len().min(last)];
        if body.iter().map(|v| v.abs()).sum::<f32>() > MAX_ADVANCE * body.len() as f32 {
            return None;
        }
        // Preamble and the address's first bit alternate. Nine bits, the outer ones counted
        // half, so that a frequency error cancels out.
        let full = mean_power(&z[first + SPS..last - SPS]);
        let w: Vec<f32> = (0..v.len())
            .map(|n| if n < SPS { 0.0 } else { turn(n).im / full })
            .collect();
        // The longer preamble has the same again before that.
        let clear = |s: usize| {
            let nine = |s: usize| {
                let at = |b: usize| w[s + (b + 1) * SPS];
                let sum = |from: usize| (from..9).step_by(2).map(at).sum::<f32>();
                sum(0) - 0.5 * (at(0) + at(8)) - sum(1)
            };
            match s.checked_sub(8 * SPS) {
                Some(b) if fast => (nine(s) + nine(b)).abs() / 2.0,
                _ if fast => 0.0,
                _ => nine(s).abs(),
            }
        };
        // Where the address starts follows from the nine bits' end. The burst may start with bare
        // carrier; its end is known.
        let earliest = first.saturating_sub(4 * SPS);
        let latest = (last + 2 * SPS).saturating_sub(shortest).max(first + 4 * SPS);
        let latest = latest.min(first + 60 * SPS) + (preamble - 8) * SPS;
        let c: Vec<f32> = (earliest..latest.min(w.len() - 10 * SPS)).map(clear).collect();
        let mut starts: Vec<usize> = (1..c.len().saturating_sub(1))
            .filter(|&i| c[i] > c[i - 1] && c[i] >= c[i + 1] && c[i] > MIN_CLEAR)
            .collect();
        // Usually it is where the power rises. Other places alternate too, often more clearly.
        let carrier = CARRIER_US * if fast { 2 * SPS } else { SPS };
        let usual = first + (preamble - 4) * SPS + carrier - earliest;
        starts.sort_by(|&a, &b| (a > usual).cmp(&(b > usual)).then(c[b].total_cmp(&c[a])));
        starts.truncate(starts.iter().filter(|&&i| i <= usual).count() + MAX_TRIES);
        let mut best: Option<Reading> = None;
        for s in starts.into_iter().map(|i| i + earliest) {
            for s in [s, s - 1, s + 1] {
                if let Some(r) = self.decode(z, &v, s, last, preamble, mhz, fast) {
                    if self.fits_known(&r) {
                        return Some(r);
                    }
                    best.get_or_insert(r);
                }
            }
        }
        best
    }

    /// Reads the packet whose address starts 8 bits after sample `s`, if it lasts as long as its
    /// header says.
    #[allow(clippy::too_many_arguments)]
    fn decode(
        &self,
        z: &[C32],
        v: &[f32],
        s: usize,
        last: usize,
        preamble: usize,
        mhz: u16,
        fast: bool,
    ) -> Option<Reading> {
        let step = (1..=8).map(|b| v[s + b * SPS]).sum::<f32>() / (8 * SPS) as f32;
        let mut reader = BitReader {
            z,
            patterns: &self.patterns,
            edge: s + 8 * SPS,
            step,
        };
        // samples from the address's start to the end of a packet with `len` bytes
        let size = |len: usize| (HEAD_BITS + 8 * len + 24) * SPS;
        if reader.edge + size(0) + 2 * SPS >= z.len() {
            return None;
        }
        // the length first: that rules out most wrong starts
        let slack = END_SLACK_US * if fast { 2 * PER_US } else { PER_US };
        let fits = |len: usize| (reader.edge + size(len)).abs_diff(last) <= slack;
        let mut w = Whitener::new(data_channel(mhz)?);
        w.byte(0);
        let mask = w.byte(0);
        // Only a few lengths fit. Their highest bits are the same, so one bit is often enough.
        let about = last.saturating_sub(reader.edge + size(0)) / (8 * SPS);
        let lengths = about.saturating_sub(3)..=(about + 3).min(255);
        let mut read = 0;
        for k in (0..8).rev() {
            read = read << 1 | (reader.bit(40 + k) > 0.0) as u8;
            let agrees = |len: usize| fits(len) && (len as u8 ^ mask) >> k == read;
            if !lengths.clone().any(agrees) {
                return None;
            }
        }
        // a better frequency estimate, from address and header
        let head: Vec<f32> = (0..HEAD_BITS).map(|q| reader.bit(q).signum()).collect();
        reader.step += frequency_rest(z, &head, reader.edge, step);
        let byte = |from: usize| -> u8 {
            (0..8).fold(0, |b, k| b | ((reader.bit(from + k) > 0.0) as u8) << k)
        };
        let addr = u32::from_le_bytes(std::array::from_fn(|i| byte(8 * i)));
        if !valid_address(addr) {
            return None;
        }
        // the preamble goes on alternating into the address
        if (v[s + 8 * SPS] > reader.step * SPS as f32) == (addr & 1 == 1) {
            return None;
        }
        let mut white = Whitener::new(data_channel(mhz)?);
        let header = [white.byte(byte(32)), white.byte(byte(40))];
        let len = header[1] as usize;
        let end = reader.edge + size(len);
        // LLID 0 and the header's top bits are reserved
        if header[0] & 3 == 0
            || header[0] & 0xC0 != 0
            || end.abs_diff(last) > slack
            || end + 2 * SPS >= z.len()
        {
            return None;
        }
        let mut bytes = header.to_vec();
        bytes.extend((0..len + 3).map(|i| white.byte(byte(HEAD_BITS + 8 * i))));
        let c = &bytes[2 + len..];
        let crc = u32::from_le_bytes([c[0], c[1], c[2], 0]);
        let start = reader.edge - preamble * SPS;
        let rate = if fast { 8.0 } else { 4.0 };
        Some(Reading {
            packet: Packet {
                t_us: start as f64 / rate,
                dur_us: ((end - start) as f64 / rate) as f32,
                mhz,
                addr,
                crc_init: crc_start(crc, &bytes[..2 + len]),
                fast,
                crc_ok: false,
                bytes: len,
                llid: header[0] & 3,
                rssi_db: 10.0 * mean_power(&z[reader.edge..end]).max(1e-20).log10(),
                cfo_hz: reader.step * rate as f32 * 1e6 / std::f32::consts::TAU,
            },
        })
    }
}

/// What is left of the frequency error (radians per sample) after `step`, from the bits known so
/// far, which start at sample `edge`.
fn frequency_rest(z: &[C32], bits: &[f32], edge: usize, step: f32) -> f32 {
    let w: Vec<C32> = waveform(bits, MOD_INDEX)
        .iter()
        .zip(&z[edge..])
        .map(|(r, z)| z * r.conj())
        .collect();
    const LAG: usize = 32;
    let turn: C32 = w[LAG..].iter().zip(&w).map(|(a, b)| a * b.conj()).sum();
    (turn * C32::from_polar(1.0, -step * LAG as f32)).arg() / LAG as f32
}

// ------------------------------------------------------------------ connections

/// The peripheral answers this long after the central's packet, µs.
const GAP_US: f64 = 150.0;
/// Connection intervals are multiples of this, µs.
const UNIT_US: f64 = 1250.0;
/// Error allowed in the gap: the clocks' 2 µs, and that of the times measured.
const GAP_SLACK_US: f64 = 8.0;
const MAX_ROWS: usize = 200;

/// An active connection.
#[derive(Clone, Debug, Default)]
pub struct Connection {
    pub addr: u32,
    /// start value of the checksum
    pub crc_init: u32,
    pub fast: bool,
    /// with a good CRC, and with a bad one
    pub packets: u64,
    pub bad: u64,
    /// packets with contents
    pub data: u64,
    /// those of the last second heard, and the most in one
    pub data_per_s: u32,
    pub max_data_per_s: u32,
    /// packets in the last second heard
    pub per_s: u32,
    /// signal of either side, dBFS
    pub rssi_db: f32,
    /// likewise, where it is known who sent: the central (PC, phone, receiver), and the peripheral (mouse, headphones…)
    pub central_db: Option<f32>,
    pub peripheral_db: Option<f32>,
    /// time between two meetings, ms, if known
    pub interval_ms: Option<f32>,
    /// longest packet with data, bytes
    pub longest: usize,
    /// channels heard on, of 37
    pub channels: u32,
    pub cfo_khz: f32,
    pub last_s: f64,
}

impl Connection {
    /// Mice and keyboards meet as often as the standard allows and send a few bytes. Hardly
    /// anything else does both.
    pub fn guess(&self) -> &'static str {
        let quick = self.interval_ms.is_some_and(|i| i <= 15.0);
        match self.longest {
            _ if !quick => "",
            1..=40 => "Probably a mouse or keyboard",
            0 => "Perhaps a mouse or keyboard at rest",
            _ => "",
        }
    }
}

/// A line of the packet list.
#[derive(Clone, Debug)]
pub struct Row {
    pub t: f64,
    pub mhz: u16,
    pub addr: u32,
    /// None if no packet before or after it was heard, so that either side could have sent it
    pub from_peripheral: Option<bool>,
    pub kind: &'static str,
    pub bytes: usize,
    pub rssi_db: f32,
}

/// What a packet is for, by its header.
pub fn kind_name(llid: u8, bytes: usize) -> &'static str {
    match (llid, bytes) {
        (3, _) => "Control",
        (_, 0) => EMPTY,
        _ => "Data",
    }
}

/// Packets without contents: they only keep the connection up.
pub const EMPTY: &str = "Keep-alive";

/// The usual way to write an access address.
pub fn fmt_addr(a: u32) -> String {
    format!("{a:08X}")
}

#[derive(Default)]
struct Track {
    con: Connection,
    /// data channels heard on, a bit each
    heard: u64,
    /// the last packet: its end, µs, its frequency, who sent it and level
    last: Option<(f64, u16, Option<bool>, f32)>,
    /// start of the last meeting, µs
    meeting: Option<f64>,
    /// times between the latest meetings heard, µs
    gaps: VecDeque<f64>,
    /// time of the latest packets, and whether they have contents
    recent: VecDeque<(f64, bool)>,
}

/// Collects the packets of each connection. Times are seconds unless it says otherwise.
#[derive(Default)]
pub struct Table {
    tracks: HashMap<u32, Track>,
    /// newest first: data and control, and those without contents, which would push the others out
    rows: [VecDeque<Row>; 2],
    /// creation time of the receiver the last packet came from
    t0: f64,
    /// time listened
    pub seconds: f64,
}

impl Table {
    /// `t0` is the time of the receiver's creation. A packet's time counts from there.
    pub fn add(&mut self, p: &Packet, t0: f64) {
        if t0 != self.t0 {
            // another visit to the band: times before it don't compare to the microsecond
            self.t0 = t0;
            for tr in self.tracks.values_mut() {
                (tr.last, tr.meeting) = (None, None);
            }
        }
        let t = t0 + p.t_us / 1e6;
        let tr = self.tracks.entry(p.addr).or_default();
        let c = &mut tr.con;
        c.addr = p.addr;
        c.last_s = t;
        tr.heard |= 1 << data_channel(p.mhz).unwrap_or(63);
        // Within a meeting the two take turns on one channel, 150 µs apart. A packet that doesn't
        // follow another starts a meeting, or the ones before it weren't heard.
        let end = p.t_us + p.dur_us as f64;
        let before = tr
            .last
            .filter(|l| l.1 == p.mhz && (p.t_us - l.0 - GAP_US).abs() < GAP_SLACK_US);
        if before.is_none() {
            if let Some(m) = tr.meeting {
                tr.gaps.push_back(p.t_us - m);
                if tr.gaps.len() > 60 {
                    tr.gaps.pop_front();
                }
            }
            tr.meeting = Some(p.t_us);
        }
        let from_peripheral = before.map(|l| !l.2.unwrap_or(false));
        let data = p.crc_ok && p.bytes > 0 && p.llid != 3;
        c.longest = c.longest.max(if data { p.bytes } else { 0 });
        if !p.crc_ok {
            c.bad += 1;
            tr.last = Some((end, p.mhz, from_peripheral, p.rssi_db));
            return;
        }
        (c.fast, c.crc_init) = (p.fast, p.crc_init);
        c.packets += 1;
        c.rssi_db = if c.packets == 1 {
            p.rssi_db
        } else {
            c.rssi_db * 0.9 + p.rssi_db * 0.1
        };
        c.cfo_khz = p.cfo_hz / 1000.0;
        let mut told = |peripheral: bool, db: f32| {
            let level = if peripheral {
                &mut c.peripheral_db
            } else {
                &mut c.central_db
            };
            *level = Some(level.map_or(db, |l| l * 0.9 + db * 0.1));
        };
        // the answer tells who sent the packet before it
        if let Some((_, _, None, db)) = before {
            told(false, db);
            let mut rows = self.rows.iter_mut().flat_map(|r| r.iter_mut().take(20));
            let first = tr.meeting.unwrap_or(0.0);
            let same = |r: &&mut Row| r.addr == p.addr && (r.t - t0 - first / 1e6).abs() < 1e-7;
            if let Some(r) = rows.find(same) {
                r.from_peripheral = Some(false);
            }
        }
        if let Some(side) = from_peripheral {
            told(side, p.rssi_db);
        }
        c.data += data as u64;
        tr.recent.push_back((t, data));
        while tr.recent.front().is_some_and(|r| r.0 <= t - 1.0) {
            tr.recent.pop_front();
        }
        let per_s = tr.recent.iter().filter(|r| r.1).count() as u32;
        c.max_data_per_s = c.max_data_per_s.max(per_s);
        tr.last = Some((end, p.mhz, from_peripheral, p.rssi_db));
        let kind = kind_name(p.llid, p.bytes);
        let rows = &mut self.rows[(kind == EMPTY) as usize];
        rows.push_front(Row {
            t,
            mhz: p.mhz,
            addr: p.addr,
            from_peripheral,
            kind,
            bytes: p.bytes,
            rssi_db: p.rssi_db,
        });
        rows.truncate(MAX_ROWS);
    }

    /// The preamble looks like the bits next to it, so now and then a packet is read a few bits
    /// off, and always with the same result: that is no other connection. Neither is one with the
    /// same start value of the checksum, which is random and has 24 bits: there a bit of the
    /// address was misread, which the checksum doesn't cover.
    fn is_ghost(&self, addr: u32) -> bool {
        let Some(own) = self.tracks.get(&addr).map(|t| &t.con) else {
            return false;
        };
        self.tracks.values().map(|t| &t.con).any(|c| {
            let same_start = c.packets > 0 && own.packets > 0 && c.crc_init == own.crc_init;
            c.addr != addr && c.packets > own.packets && (same_start || shifted(c.addr, addr))
        })
    }

    /// Forgets connections of which hardly anything was heard for a minute.
    pub fn tidy(&mut self, now: f64) {
        self.tracks
            .retain(|_, t| t.con.packets > 5 || now - t.con.last_s < 60.0);
    }

    /// The connections, those heard most first.
    pub fn connections(&self, now: f64) -> Vec<Connection> {
        let real = self.tracks.values().filter(|t| !self.is_ghost(t.con.addr));
        let mut list: Vec<Connection> = real.map(|t| t.snapshot(now)).collect();
        list.sort_by_key(|c| (std::cmp::Reverse(c.packets), c.addr));
        list
    }

    /// The latest packets, newest first. The others can reach further back than those without
    /// contents.
    pub fn rows(&self) -> Vec<Row> {
        let ghosts: Vec<u32> = self.tracks.keys().copied().filter(|&a| self.is_ghost(a)).collect();
        let real = |r: &&Row| !ghosts.contains(&r.addr);
        let mut rows: Vec<Row> = self.rows.iter().flatten().filter(real).cloned().collect();
        rows.sort_by(|a, b| b.t.total_cmp(&a.t));
        rows
    }
}

impl Track {
    fn snapshot(&self, now: f64) -> Connection {
        let mut c = self.con.clone();
        let last_second = || self.recent.iter().filter(|r| r.0 > now - 1.0);
        c.per_s = last_second().count() as u32;
        c.data_per_s = last_second().filter(|r| r.1).count() as u32;
        c.channels = self.heard.count_ones();
        c.interval_ms = self.interval();
        c
    }

    /// The meetings heard are whole numbers of intervals apart, since most are on channels not
    /// received: the longest interval that fits is the right one.
    fn interval(&self) -> Option<f32> {
        let gaps: Vec<f64> = self.gaps.iter().copied().filter(|&g| g < 2e6).collect();
        if gaps.len() < 8 {
            return None;
        }
        let fits = |interval: f64| {
            let good = gaps.iter().filter(|&&g| {
                let n = (g / interval).round();
                // the clocks may differ by 100 ppm
                n > 0.0 && (g - n * interval).abs() < 20.0 + g * 1e-4
            });
            good.count() * 4 >= gaps.len() * 3
        };
        let longest = gaps.iter().copied().fold(0.0, f64::max) / UNIT_US;
        (1..=longest.ceil() as u32)
            .rev()
            .map(|n| n as f64 * UNIT_US)
            .find(|&i| fits(i))
            .map(|i| (i / 1000.0) as f32)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::ble::crc24;
    use crate::logitech::tests::Rng;

    /// Adds a packet at 20 MS/s to `x`, amplitude 0.1, from sample `at` on. Returns its length.
    #[allow(clippy::too_many_arguments)]
    pub fn add_packet(
        x: &mut [C32],
        at: usize,
        center: u16,
        mhz: u16,
        cfo_hz: f64,
        fast: bool,
        (addr, init): (u32, u32),
        pdu: &[u8],
    ) -> usize {
        use std::f64::consts::TAU;
        let bits_of = |b: u8| (0..8).map(move |k| b >> k & 1 == 1);
        let preamble = if addr & 1 == 1 { 0x55 } else { 0xAA };
        let mut bytes = vec![preamble; 1 + fast as usize];
        bytes.extend(addr.to_le_bytes());
        let mut w = Whitener::new(data_channel(mhz).unwrap());
        let crc = crc_end(init, pdu).to_le_bytes();
        bytes.extend(pdu.iter().chain(&crc[..3]).map(|&b| w.byte(b)));
        let bits: Vec<bool> = bytes.into_iter().flat_map(bits_of).collect();
        let sps = if fast { 10 } else { 20 };
        let sigma = 2f64.ln().sqrt() / (TAU * 0.5) * sps as f64;
        let half = (3.0 * sigma) as i64;
        let g: Vec<f64> = (-half..=half)
            .map(|k| (-(k * k) as f64 / (2.0 * sigma * sigma)).exp())
            .collect();
        let norm: f64 = g.iter().sum();
        let level = |i: i64| match usize::try_from(i.div_euclid(sps as i64)) {
            Ok(b) if b < bits.len() => bits[b] as i32 as f64 * 2.0 - 1.0,
            _ => 0.0,
        };
        let f0 = (mhz as f64 - center as f64) * 1e6 + cfo_hz;
        let mut phase = 1.0f64;
        for i in 0..bits.len() * sps {
            let dev: f64 = (-half..=half)
                .zip(&g)
                .map(|(k, g)| g * level(i as i64 + k))
                .sum::<f64>()
                / norm;
            phase += TAU * (f0 + 0.25e6 * 20.0 / sps as f64 * dev) / 20e6;
            x[at + i] += C32::new((0.1 * phase.cos()) as f32, (0.1 * phase.sin()) as f32);
        }
        bits.len() * sps
    }

    /// Noise that gives packets from [`add_packet`] this SNR in 2 MHz.
    pub fn noise(len: usize, snr_db: f64, seed: u64) -> Vec<C32> {
        let mut r = Rng(seed);
        let power = 0.01 * 10.0 / 10f64.powf(snr_db / 10.0);
        (0..len).map(|_| r.noise(power)).collect()
    }

    pub const LINK: (u32, u32) = (0x5065_52A6, 0x12_3456);

    pub fn data(len: usize) -> Vec<u8> {
        let mut p = vec![2, len as u8];
        p.extend((0..len).map(|i| (i * 73 + 29) as u8));
        p
    }

    fn receive(x: &[C32], center: u16) -> Vec<Packet> {
        let mut rx = Receiver::new(center);
        let mut out = Vec::new();
        x.chunks(30_011).for_each(|b| rx.process(b, &mut out));
        out
    }

    #[test]
    fn crc_backwards() {
        let data = [1u8, 0x80, 0x37, 0xFF, 0];
        // the register is bit-reversed: advertising's 0x555555 is 0xAAAAAA here
        let c = crc24(&data);
        let c = u32::from_le_bytes([c[0], c[1], c[2], 0]);
        assert_eq!(crc_end(0xAA_AAAA, &data), c);
        assert_eq!(crc_start(c, &data), 0xAA_AAAA);
    }

    #[test]
    fn address_rules() {
        assert!(valid_address(LINK.0));
        for bad in [ADVERTISING, ADVERTISING ^ 4, 0, u32::MAX, 0x5555_5555, 0x5065_5280, 0x0065_52A6] {
            assert!(!valid_address(bad), "{bad:08X}");
        }
    }

    /// Pairs from recordings: the second one is the first, read a few bits off.
    #[test]
    fn shifted_addresses() {
        assert!(shifted(0xB936_6F15, 0x5C9B_378A) && shifted(0xB066_6D15, 0x5833_368A));
        assert!(shifted(0xB936_6F15, 0x9366_F155) && !shifted(0xB936_6F15, 0xB066_6D15));
    }

    /// The checksum doesn't cover the address, so one read wrong twice looks like a connection.
    #[test]
    fn misread_address() {
        let mut x = noise(3_000_000, 25.0, 12);
        let other = (LINK.0 ^ 0x6000_0000, LINK.1);
        for (k, link) in [LINK, LINK, other, LINK, LINK, other, LINK].into_iter().enumerate() {
            let mhz = 2444 + 2 * k as u16;
            add_packet(&mut x, 100_000 + k * 300_000, 2451, mhz, 0.0, false, link, &[1, 0]);
        }
        let mut t = Table::default();
        for p in receive(&x, 2451) {
            t.add(&p, 0.0);
        }
        assert_eq!(t.tracks.len(), 2);
        let addrs: Vec<u32> = t.connections(0.2).iter().map(|c| c.addr).collect();
        assert_eq!(addrs, [LINK.0]);
        assert!(t.rows().iter().all(|r| r.addr == LINK.0));
    }

    /// The same signal again on the same channel confirms nothing.
    #[test]
    fn repeats_on_one_channel() {
        let mut x = noise(3_000_000, 25.0, 13);
        for k in 0..5 {
            add_packet(&mut x, 100_000 + k * 300_000, 2451, 2450, 0.0, false, LINK, &[1, 0]);
        }
        assert!(receive(&x, 2451).is_empty());
        add_packet(&mut x, 2_000_000, 2451, 2454, 0.0, false, LINK, &[1, 0]);
        assert_eq!(receive(&x, 2451).len(), 1);
    }

    #[test]
    fn channel_numbers() {
        let all: Vec<u8> = (2400..2484).filter_map(data_channel).collect();
        assert_eq!(all, (0..37).collect::<Vec<_>>());
    }

    /// Both rates on all channels of a range, with frequency errors.
    #[test]
    fn packets_on_all_channels() {
        for fast in [false, true] {
            let mut x = noise(4_000_000, 25.0, 7);
            for k in 0..20 {
                let mhz = 2442 + 2 * (k % 10) as u16;
                let cfo = if k % 3 == 0 { 60e3 } else { -40e3 };
                let pdu = if k % 2 == 0 { vec![1, 0] } else { data(k + 4) };
                add_packet(&mut x, 50_000 + k * 190_000, 2451, mhz, cfo, fast, LINK, &pdu);
            }
            let p = receive(&x, 2451);
            // the first one only tells what to look for
            assert_eq!(p.len(), 19, "fast {fast}");
            for (k, p) in (1..).zip(&p) {
                let bytes = if k % 2 == 0 { 0 } else { k + 4 };
                assert_eq!((p.addr, p.bytes, p.fast, p.crc_ok), (LINK.0, bytes, fast, true));
                assert_eq!(p.mhz, 2442 + 2 * (k % 10) as u16);
                let t = (50_000 + k * 190_000) as f64 / 20.0;
                assert!((p.t_us - t).abs() < 3.0, "{} instead of {t}", p.t_us);
                assert!((p.rssi_db + 20.0).abs() < 1.5);
                let cfo = if k % 3 == 0 { 60e3 } else { -40e3 };
                assert!((p.cfo_hz - cfo).abs() < 10e3, "{}", p.cfo_hz);
            }
        }
    }

    /// Logi Bolt's transmitters send a bare carrier for 14 µs before the packet.
    #[test]
    fn carrier_before_the_packet() {
        for (fast, snr) in [(false, 30.0), (true, 30.0), (false, 16.0), (true, 16.0)] {
            let mut x = noise(4_100_000, snr, 21);
            for k in 0..100 {
                let at = 20_000 + k * 40_000;
                let mhz = 2446 + k as u16 % 2 * 4;
                let hz = (mhz as f32 - 2451.0) * 1e6;
                let phase = |i: usize| std::f32::consts::TAU * hz * i as f32 / 20e6;
                for i in 0..280 {
                    x[at - 280 + i] += C32::from_polar(0.1, phase(i));
                }
                let pdu = if k % 3 == 0 { data(18) } else { vec![1, 0] };
                add_packet(&mut x, at, 2451, mhz, 0.0, fast, LINK, &pdu);
            }
            let p = receive(&x, 2451);
            assert!(p.len() >= 95, "fast {fast}, {snr} dB: {}", p.len());
            assert!(p.iter().all(|p| p.crc_ok));
        }
    }

    fn yield_at(snr_db: f64, fast: bool, bytes: usize) -> f64 {
        const N: usize = 60;
        let mut x = noise(N * 40_000 + 50_000, snr_db, 3);
        for k in 0..N {
            let mhz = 2446 + k as u16 % 2 * 4;
            add_packet(&mut x, 20_000 + k * 40_000, 2451, mhz, 20e3, fast, LINK, &data(bytes));
        }
        let p = receive(&x, 2451);
        p.iter().filter(|p| p.addr == LINK.0 && p.crc_ok).count() as f64 / (N - 1) as f64
    }

    #[test]
    fn weak_packets() {
        for fast in [false, true] {
            let y = yield_at(16.0, fast, 20);
            assert!(y > 0.85, "fast {fast}: {y}");
        }
    }

    /// Prints the share of packets read, by SNR in 2 MHz.
    #[test]
    #[ignore]
    fn sensitivity() {
        for snr in [8, 9, 10, 11, 12, 13, 14, 16, 20] {
            let y = [false, true].map(|f| yield_at(snr as f64, f, 20) * 100.0);
            println!("{snr} dB: 1M {:.0} %, 2M {:.0} %", y[0], y[1]);
        }
    }

    #[test]
    fn nothing_in_noise_bursts() {
        let mut x = noise(6_000_000, 30.0, 5);
        let mut r = Rng(9);
        for k in 0..700 {
            let at = 5_000 + k * 8_500;
            let len = 900 + (k * 677) % 5_000;
            x[at..at + len].iter_mut().for_each(|v| *v += r.noise(0.02));
        }
        assert!(receive(&x, 2451).is_empty());
    }

    /// A connection with an interval of 7.5 ms that hops, of which only this band is heard.
    #[test]
    fn connection_table() {
        const INTERVAL: usize = 150_000;
        let mut x = noise(120 * INTERVAL, 25.0, 11);
        let mut heard = 0;
        for k in 0..118 {
            let ch = (k * 7 % 37) as u8;
            let mhz = (2404..=2478).find(|&m| data_channel(m) == Some(ch)).unwrap();
            if !(2442..=2460).contains(&mhz) {
                continue;
            }
            heard += 1;
            let at = 20_000 + k * INTERVAL;
            let len = add_packet(&mut x, at, 2451, mhz, 0.0, false, LINK, &[1, 0]);
            let answer = if k % 2 == 0 { data(11) } else { vec![1, 0] };
            add_packet(&mut x, at + len + 3000, 2451, mhz, 0.0, false, LINK, &answer);
        }
        let mut t = Table::default();
        for p in receive(&x, 2451) {
            t.add(&p, 5.0);
        }
        let c = &t.connections(5.9)[0];
        assert_eq!(c.packets, 2 * heard - 2);
        assert_eq!((c.interval_ms, c.bad), (Some(7.5), 0));
        assert_eq!((c.guess(), c.longest), ("Probably a mouse or keyboard", 11));
        assert!(c.data > heard / 3 && c.data_per_s > 0 && c.per_s > c.data_per_s);
        assert!(c.channels > 5 && c.central_db.is_some() && c.peripheral_db.is_some());
        let rows = t.rows();
        assert_eq!(rows.len() as u64, c.packets);
        assert!(rows.iter().filter(|r| r.kind == "Data").all(|r| r.from_peripheral == Some(true)));
        let known = rows.iter().filter(|r| r.from_peripheral == Some(false)).count() as u64;
        assert_eq!(known, heard - 1);
    }
}
