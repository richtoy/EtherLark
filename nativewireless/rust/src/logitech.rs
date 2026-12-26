//! Receiver for Logitech's 2.4 GHz mice and keyboards ("Unifying", orange star, and the older
//! non-Unifying receivers that use the same radio), for IQ at 20 MS/s (HackRF).
//!
//! These use Nordic's nRF24 radios: "Enhanced ShockBurst", 2 Mbit/s GFSK, ±320 kHz. A mouse and
//! its receiver stay on one of 24 channels, 3 MHz apart (2405–2474 MHz), and move to another when
//! it gets bad. Nothing is sent while the device sleeps. A packet, most significant bit first:
//!
//! ```text
//!  | preamble | address | length  no.  no-ack | payload    | CRC-16 |
//!  | 8 bits   | 5 bytes | 6 bits   2     1    | 0–32 bytes | 2 bytes|      36.5 µs + 4 µs per byte
//!    01010101 or 10101010, so that the address's first bit goes on alternating
//! ```
//!
//! The receiver answers every packet with the same address, usually without payload ("ACK").
//! Both send a bare carrier for about 48 µs before a packet.
//! There is no fixed sync word, so packets are found by their power and confirmed by the CRC.
//! Logitech payloads end in a checksum of their own, which tells them from other nRF24 devices.
//!
//! Chain: 6 band-pass filters (4 MS/s each) → bursts of the right duration → preamble and
//! frequency error → bits, see [`BitReader`] → CRC → [`Packet`].
//!
//! Only what kind of packet it is gets out of here. The payload (movements, keys) is dropped as
//! soon as its checksums are verified; most keyboards encrypt theirs anyway. Newer "Logi Bolt" devices
//! are Bluetooth Low Energy and can't be heard this way.

use super::{C32, mul_add};
use crate::ble::{BitReader, Patterns, waveform};
use crate::lanes::{BATCH, Batch, DECIM, Lanes};
use std::collections::{HashMap, HashSet, VecDeque};

/// Channels received at once, 3 MHz apart, and none in the middle, where the HackRF's DC spike is.
pub const CHANNELS: usize = 6;
const TAPS: usize = 48;
/// Groups of five samples the filter needs besides the newest.
const HISTORY: usize = TAPS.div_ceil(DECIM) - 1;
/// Points the filtered samples are summed up on.
const POINTS: usize = 20;
/// Channel samples per microsecond.
const PER_US: usize = 4;
/// Samples per bit after interpolation.
const SPS: usize = 4;
/// ±320 kHz at 2 Mbit/s.
const MOD_INDEX: f32 = 0.32;
/// Channel samples per power value: 2 µs.
const AVG: usize = 8;
/// How far over the noise a burst must be (power ratio, 7 dB).
const BURST_RATIO: f32 = 5.0;
const MAX_PAYLOAD: usize = 32;
/// Bits of address and packet control field.
const HEAD_BITS: usize = 40 + 9;
/// Duration limits, in power values: the shortest packet lasts 36.5 µs, the longest 164.5.
const MIN_STEPS: usize = 16;
/// Before that, the transmitters send a bare carrier for about 48 µs.
const MAX_STEPS: usize = 114;
/// Samples (4 MS/s) taken along on both sides of a burst.
const MARGIN: usize = 24;
/// A preamble starts at most this many samples (8 MS/s) before the power seems to rise.
const EARLY: usize = 4 * SPS;
/// Shortest packet, in samples at 8 MS/s: preamble, head and CRC.
const SHORTEST: usize = (8 + HEAD_BITS + 16) * SPS;
/// Mean phase advance over a bit, without sign, above which it can't be such a packet: they have
/// about 0.8 rad, noise and Wi-Fi 1.5.
const MAX_ADVANCE: f32 = 1.25;
/// Alternation, summed over the preamble, that a start must have: 2.4 rad if undisturbed.
const MIN_CLEAR: f32 = 1.2;
/// Alignments tried per burst.
const MAX_TRIES: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    /// start of the preamble, µs since the receiver's creation
    pub t_us: f64,
    /// channel in the receiver's band: 0–5, lowest frequency first
    pub channel: usize,
    /// in the order sent. A receiver's devices share the first four bytes.
    pub addr: [u8; 5],
    /// packet number, 0–3: stays the same when a packet is repeated
    pub number: u8,
    pub crc: u16,
    /// payload length, bytes
    pub bytes: usize,
    /// Logitech's frame type, if the payload has Logitech's checksum
    pub frame: Option<u8>,
    pub rssi_db: f32,
    /// frequency error of the transmitter (plus the HackRF's), Hz
    pub cfo_hz: f32,
}

/// What a frame type means. The lower five bits are the kind of report; the names follow
/// published analyses of the protocol.
pub fn frame_name(frame: u8) -> &'static str {
    match frame & 0x1F {
        0x00 => "Keep-alive",
        0x01 => "Keyboard, not encrypted",
        0x02 => "Mouse",
        0x03 => "Media keys",
        0x04 => "Power keys",
        0x0E => "Keyboard lights",
        0x0F => "Keep-alive setting",
        0x10 | 0x11 => "Settings (HID++)",
        0x13 => "Keyboard, encrypted",
        0x1F => "Pairing",
        _ => "Other",
    }
}

/// Whether a frame comes from the mouse or keyboard; the receiver's lack this bit.
pub fn from_device(frame: u8) -> bool {
    frame & 0x40 != 0
}

/// Checksum over address, control field and payload: polynomial 0x1021, start value 0xFFFF.
fn crc16(bits: impl Iterator<Item = bool>) -> u16 {
    bits.fold(0xFFFF, |r: u16, b| {
        (r << 1) ^ if (r >> 15 == 1) != b { 0x1021 } else { 0 }
    })
}

/// Number made of `bits`, most significant first.
fn number(bits: &[bool]) -> u16 {
    bits.iter().fold(0, |n, &b| n << 1 | b as u16)
}

/// Splits 20 MS/s samples into the channels, 4 MS/s for each. See [`crate::lanes`] for how the
/// work is laid out.
pub struct FilterBank {
    taps: [f32; TAPS],
    lanes: Lanes<{ HISTORY + BATCH }, false>,
}

pub struct Receiver {
    filter: FilterBank,
    /// samples of each channel, from sample `base` on
    y: Vec<Vec<C32>>,
    base: [u64; CHANNELS],
    noise: [f32; CHANNELS],
    patterns: Patterns,
}

impl Default for Receiver {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for FilterBank {
    fn default() -> Self {
        Self::new()
    }
}

impl FilterBank {
    pub fn new() -> Self {
        use std::f64::consts::{PI, TAU};
        // A packet is about 1.8 MHz wide; the next channel starts 2 MHz from the middle
        let m = (TAPS - 1) as f64 / 2.0;
        let low: [f64; TAPS] = std::array::from_fn(|i| {
            let x = i as f64 - m; // never 0: the number of taps is even
            let w = 0.54 - 0.46 * (TAU * i as f64 / (TAPS - 1) as f64).cos();
            (TAU * 1.0 / 20.0 * x).sin() / (PI * x) * w
        });
        let gain: f64 = low.iter().sum();
        Self {
            taps: low.map(|t| (t / gain) as f32),
            lanes: Lanes::new(),
        }
    }

    /// Splits 20 MS/s samples into the channels and appends to theirs, lowest first.
    pub fn process(&mut self, x: &[C32], y: &mut [Vec<C32>]) {
        let taps = &self.taps;
        self.lanes.process(x, |lanes, skip| Self::batch(taps, lanes, skip, y));
    }

    /// The channels are at q · 0.5 MHz with q = ±3, ±9 and ±15. They come from sums over the
    /// filtered samples x(n) e^(-jπqn/20), which has the opposite sign 20 samples later. So those
    /// are summed first, every other one negative, which leaves 20 points for all channels.
    fn batch(
        taps: &[f32; TAPS],
        lanes: &[[f32; HISTORY + BATCH]; 2 * DECIM],
        skip: usize,
        y: &mut [Vec<C32>],
    ) {
        let mut v = [[[0f32; BATCH]; POINTS]; 2];
        for (n, tap) in taps.iter().enumerate() {
            let tap = if n / POINTS % 2 == 0 { *tap } else { -tap };
            for (part, v) in v.iter_mut().enumerate() {
                let l = &lanes[part * DECIM + n % DECIM][n / DECIM..];
                let l: &Batch = l[..BATCH].try_into().unwrap();
                for (v, l) in v[n % POINTS].iter_mut().zip(l) {
                    *v = mul_add(tap, *l, *v);
                }
            }
        }
        let [re, im] = &v;
        for up in [false, true] {
            for (q, (re, im)) in [-15i32, -3, 9].into_iter().zip(three(re, im, up)) {
                let q = if up { -q } else { q };
                // Still at its own frequency: q eighths of a turn per output, and a batch is
                // a multiple of eight.
                let turns: [C32; 8] = std::array::from_fn(|i| {
                    let eighths = (q * i as i32).rem_euclid(8);
                    C32::from_polar(1.0, -std::f32::consts::FRAC_PI_4 * eighths as f32)
                });
                let y = &mut y[((q + 15) / 6) as usize];
                y.extend((skip..BATCH).map(|i| C32::new(re[i], im[i]) * turns[i % 8]));
            }
        }
    }
}

/// Σ x(n) e^(-jπqn/20) over the 20 points for q = -15, -3 and 9, or for 15, 3 and -9 if `up`.
/// Real and imaginary part of each.
///
/// All three q are 1 modulo 4. So the second ten points are a quarter turn from the first. With
/// q = 4m+5 the rest is (e^(-jπ/4))^n e^(-j2πnm/10), eighths of a turn and a 10-point DFT, of
/// which m = 5, 8 and 1 are needed. Its points n and n+5 have the same sign for the even m and
/// opposite ones for the odd, where (-1)^n remains; what is left are points of 5-point DFTs.
/// The opposite q are the same with the imaginary parts negated before and after.
fn three(re: &[Batch; POINTS], im: &[Batch; POINTS], up: bool) -> [(Batch, Batch); 3] {
    // cos and sin of 72° and 144°
    const C: [f32; 2] = [0.309_017, -0.809_017];
    const S: [f32; 2] = [0.951_056_5, 0.587_785_25];
    const R: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let sign = if up { -1.0 } else { 1.0 };
    // the ten points, turned by n eighths, then sum and difference of n and n+5
    let mut sum = [[[0f32; BATCH]; 2]; 5];
    let mut diff = [[[0f32; BATCH]; 2]; 5];
    for n in 0..5 {
        let (re, im) = ([0, 5, 10, 15].map(|k| &re[n + k]), [0, 5, 10, 15].map(|k| &im[n + k]));
        let (sum, diff) = (&mut sum[n], &mut diff[n]);
        // (-1)^n for the odd points; and n+5 is turned by five eighths more
        let alternate = if n % 2 == 0 { 1.0 } else { -1.0 };
        let (c, s) = [(1.0, 0.0), (R, R), (0.0, 1.0), (-R, R), (-1.0, 0.0)][n];
        for i in 0..BATCH {
            let a = (re[0][i] + sign * im[2][i], sign * im[0][i] - re[2][i]);
            let b = (re[1][i] + sign * im[3][i], sign * im[1][i] - re[3][i]);
            let b = (-R * (b.0 + b.1), R * (b.0 - b.1));
            let turned = |v: (f32, f32)| (v.0 * c + v.1 * s, v.1 * c - v.0 * s);
            let (p, m) = (turned((a.0 + b.0, a.1 + b.1)), turned((a.0 - b.0, a.1 - b.1)));
            (sum[0][i], sum[1][i]) = p;
            (diff[0][i], diff[1][i]) = (alternate * m.0, alternate * m.1);
        }
    }
    let mut out = [([0f32; BATCH], [0f32; BATCH]); 3];
    for i in 0..BATCH {
        // point 4 or 3 of a 5-point DFT
        let point = |x: &[[Batch; 2]; 5], c: [f32; 2], s: [f32; 2]| {
            let part = |k: usize, l: usize| {
                let (x1, x2, x3, x4) = (x[1][k][i], x[2][k][i], x[3][k][i], x[4][k][i]);
                let even = mul_add(c[0], x1 + x4, mul_add(c[1], x2 + x3, x[0][k][i]));
                let (y1, y2, y3, y4) = (x[1][l][i], x[2][l][i], x[3][l][i], x[4][l][i]);
                (even, mul_add(s[0], y1 - y4, s[1] * (y2 - y3)))
            };
            let ((re, a), (im, b)) = (part(0, 1), part(1, 0));
            (re - a, sign * (im + b))
        };
        let all = |k: usize| diff.iter().map(|d| d[k][i]).sum::<f32>();
        (out[0].0[i], out[0].1[i]) = (all(0), sign * all(1));
        (out[1].0[i], out[1].1[i]) = point(&sum, C, S);
        (out[2].0[i], out[2].1[i]) = point(&diff, [C[1], C[0]], [S[1], -S[0]]);
    }
    out
}

impl Receiver {
    pub fn new() -> Self {
        Self {
            filter: FilterBank::new(),
            y: vec![Vec::new(); CHANNELS],
            base: [0; CHANNELS],
            noise: [0.0; CHANNELS],
            patterns: Patterns::new(MOD_INDEX),
        }
    }

    /// Frequency of a channel relative to the hardware frequency, Hz.
    pub const fn offset_hz(channel: usize) -> i64 {
        channel as i64 * 3_000_000 - 7_500_000
    }

    /// Noise floor in a channel's 2 MHz, dBFS: the mean over the channels.
    pub fn noise_db(&self) -> f32 {
        let mean = self.noise.iter().sum::<f32>() / CHANNELS as f32;
        10.0 * mean.max(1e-10).log10()
    }

    /// Processes 20 MS/s samples and appends the packets found, in order of time.
    pub fn process(&mut self, x: &[C32], out: &mut Vec<Packet>) {
        self.filter.process(x, &mut self.y);
        let from = out.len();
        for ch in 0..CHANNELS {
            self.scan_channel(ch, out);
        }
        // a very strong packet is also heard on other channels: keep the strongest
        let mut found = out.split_off(from);
        found.sort_by(|a, b| b.rssi_db.total_cmp(&a.rssi_db));
        for p in found {
            let copy = |q: &Packet| q.addr == p.addr && (q.t_us - p.t_us).abs() < 20.0;
            if !out[from..].iter().any(copy) {
                out.push(p);
            }
        }
        out[from..].sort_by(|a, b| a.t_us.total_cmp(&b.t_us));
    }

    fn scan_channel(&mut self, ch: usize, out: &mut Vec<Packet>) {
        let mut y = std::mem::take(&mut self.y[ch]);
        let p: Vec<f32> = y.chunks_exact(AVG).map(mean_power).collect();
        // noise: a low percentile, so packets don't count
        if p.len() >= 40 {
            let k = p.len() / 4;
            let now = *p.clone().select_nth_unstable_by(k, f32::total_cmp).1;
            let n = &mut self.noise[ch];
            *n = if *n == 0.0 { now } else { *n * 0.9 + now * 0.1 };
        }
        let limit = self.noise[ch].max(1e-12) * BURST_RATIO;
        // power values needed before and after a burst
        const SIDE: usize = MARGIN / AVG;
        let mut keep = p.len().saturating_sub(SIDE);
        let mut i = SIDE;
        while i < p.len() {
            // A packet starts with a rise of 6 dB, from noise or from something weaker: Wi-Fi
            // further away, or its own transmitter waking up.
            if p[i] < limit || p[i] < 4.0 * p[i - 2] {
                i += 1;
                continue;
            }
            let level = p[i..p.len().min(i + 4)].iter().copied().fold(0.0, f32::max);
            // it ends where the level has fallen by 6 dB; longer ones are something else
            let end =
                (i..p.len().min(i + MAX_STEPS + 1)).find(|&k| k > i + 2 && p[k] < level / 4.0);
            let steps = end.unwrap_or(p.len()) - i;
            if steps <= MAX_STEPS && end.is_none_or(|e| e + SIDE > p.len()) {
                keep = i - SIDE; // goes on in the next block
                break;
            }
            let mut next = i + 1;
            if (MIN_STEPS..=MAX_STEPS).contains(&steps) {
                let z = &y[i * AVG - MARGIN..(i + steps) * AVG + MARGIN];
                if let Some(mut pkt) = self.burst(z) {
                    pkt.channel = ch;
                    pkt.t_us += (self.base[ch] + (i * AVG - MARGIN) as u64) as f64 / PER_US as f64;
                    out.push(pkt);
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
    fn burst(&self, y: &[C32]) -> Option<Packet> {
        let z = double_rate(y);
        let (first, last) = (2 * MARGIN, z.len() - 2 * MARGIN);
        // phase advance over the bit that ends at sample n
        let v = phase_steps(&z, SPS);
        let advance = v[first + SPS..last].iter().map(|v| v.abs()).sum::<f32>();
        if advance > MAX_ADVANCE * (last - first - SPS) as f32 {
            return None;
        }
        // The preamble and the address's first bit alternate. Where that is, the power doesn't
        // tell, because of the bare carrier before the packet; other places in the packet
        // alternate too. So try the clearest ones: where the packet ends is known.
        // Alternating bits turn the phase by only 0.3 rad each; the noise before the packet turns
        // it wildly, so weigh by the power.
        let full = mean_power(&z[first + SPS..last - SPS]);
        let w: Vec<f32> = (0..z.len())
            .map(|n| {
                if n < SPS {
                    0.0
                } else {
                    (z[n] * z[n - SPS].conj()).im / full
                }
            })
            .collect();
        // Nine bits, the outer ones counted half, so that a frequency error cancels out.
        let clear = |s: usize| {
            let at = |b: usize| w[s + (b + 1) * SPS];
            let sum = |from: usize| (from..9).step_by(2).map(at).sum::<f32>();
            (sum(0) - 0.5 * (at(0) + at(8)) - sum(1)).abs()
        };
        let earliest = first - EARLY;
        let c: Vec<f32> = (earliest
            ..(last + 2 * SPS)
                .saturating_sub(SHORTEST)
                .max(first + 8 * SPS))
            .map(clear)
            .collect();
        let mut starts: Vec<usize> = (1..c.len() - 1)
            .filter(|&i| c[i] > c[i - 1] && c[i] >= c[i + 1] && c[i] > MIN_CLEAR)
            .collect();
        starts.sort_by(|&a, &b| c[b].total_cmp(&c[a]));
        starts.truncate(MAX_TRIES);
        starts.into_iter().map(|i| i + earliest).find_map(|s| {
            [s, s - 1, s + 1]
                .into_iter()
                .find_map(|s| self.decode(&z, &v, s, last))
        })
    }

    /// Reads the packet whose preamble starts at sample `s`, if its length fits the burst's
    /// end and the CRC is right.
    fn decode(&self, z: &[C32], v: &[f32], s: usize, last: usize) -> Option<Packet> {
        // eight alternating bits: their mean is the frequency error
        let step = (1..=8).map(|b| v[s + b * SPS]).sum::<f32>() / (8 * SPS) as f32;
        let mut reader = BitReader {
            z,
            patterns: &self.patterns,
            edge: s + 8 * SPS,
            step,
        };
        let fits = |len: usize| {
            // the last bits look two further
            let end = s + (8 + HEAD_BITS + 8 * len + 16 + 2) * SPS;
            len <= MAX_PAYLOAD && end.abs_diff(last + 2 * SPS) < 10 * SPS && end < z.len()
        };
        let read = |r: &BitReader, bits: std::ops::Range<usize>| -> Vec<bool> {
            bits.map(|q| r.bit(q) > 0.0).collect()
        };
        // The length first: that rules out most wrong starts. Only a few lengths fit, so one or
        // two of its bits are often enough.
        let mut top = 0;
        for k in (0..6).rev() {
            top = top << 1 | (reader.bit(45 - k) > 0.0) as usize;
            if !(top << k..(top + 1) << k).any(fits) {
                return None;
            }
        }
        // a better frequency estimate, from the whole head
        let head = read(&reader, 0..HEAD_BITS);
        reader.step += frequency_rest(z, &head, reader.edge, step);
        let mut bits = read(&reader, 0..HEAD_BITS);
        let len = number(&bits[40..46]) as usize;
        if !fits(len) {
            return None;
        }
        let end = HEAD_BITS + 8 * len;
        bits.extend(read(&reader, HEAD_BITS..end + 16));
        let crc = number(&bits[end..]);
        if crc16(bits[..end].iter().copied()) != crc {
            return None;
        }
        let bytes: Vec<u8> = bits[HEAD_BITS..end]
            .chunks(8)
            .map(|b| number(b) as u8)
            .collect();
        // all bytes of a Logitech payload add up to 0. Frame type 0 with only zeros would, too.
        let sum = bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b));
        let logitech = matches!(len, 5 | 10 | 22) && sum == 0 && bytes[1] != 0;
        let span = &z[s..reader.edge + (end + 16) * SPS];
        Some(Packet {
            t_us: s as f64 / (2 * PER_US) as f64,
            channel: 0,
            addr: std::array::from_fn(|i| number(&bits[8 * i..8 * i + 8]) as u8),
            number: number(&bits[46..48]) as u8,
            crc,
            bytes: len,
            frame: logitech.then(|| bytes[1]),
            rssi_db: 10.0 * mean_power(span).max(1e-20).log10(),
            cfo_hz: reader.step * 8e6 / std::f32::consts::TAU,
        })
    }
}

pub(crate) fn mean_power(z: &[C32]) -> f32 {
    // four sums side by side: several times faster than one after the other
    let mut acc = [0f32; 4];
    let chunks = z.chunks_exact(4);
    let rest: f32 = chunks.remainder().iter().map(|v| v.norm_sqr()).sum();
    for c in chunks {
        for (a, v) in acc.iter_mut().zip(c) {
            *a += v.norm_sqr();
        }
    }
    (acc.iter().sum::<f32>() + rest) / z.len() as f32
}

/// Twice the sample rate; the samples in between by an 8-point interpolator.
pub(crate) fn double_rate(y: &[C32]) -> Vec<C32> {
    // half-band low-pass, Hamming window
    const H: [f32; 4] = [0.6167, -0.1600, 0.0527, -0.0094];
    let Some((&first, &last)) = y.first().zip(y.last()) else {
        return Vec::new();
    };
    // the ends repeat
    let mut long = vec![first; 3];
    long.extend_from_slice(y);
    long.extend([last; 4]);
    let mut z = Vec::with_capacity(2 * y.len());
    z.extend(long.windows(8).flat_map(|w| {
        let between = (w[3] + w[4]) * H[0]
            + (w[2] + w[5]) * H[1]
            + (w[1] + w[6]) * H[2]
            + (w[0] + w[7]) * H[3];
        [w[3], between]
    }));
    z
}

/// How far the phase, in radians, has turned at each sample since `lag` samples before; 0 for the
/// first ones.
pub(crate) fn phase_steps(z: &[C32], lag: usize) -> Vec<f32> {
    let mut v = vec![0.0; z.len()];
    for ((v, a), b) in v.iter_mut().skip(lag).zip(&z[lag.min(z.len())..]).zip(z) {
        let (re, im) = (a.re * b.re + a.im * b.im, a.im * b.re - a.re * b.im);
        // The arctangent for angles up to 45°, by a polynomial that is right to 1e-5, and the
        // others from it. Without branches or calls the compiler does several at once.
        let (x, y) = (re.abs(), im.abs());
        let (low, high) = if x < y { (x, y) } else { (y, x) };
        let q = low / high.max(f32::MIN_POSITIVE);
        let s = q * q;
        let p = [
            0.002_866_226, -0.016_165_737, 0.042_909_614, -0.075_289_64, 0.106_562_64,
            -0.142_088_94, 0.199_935_51, -0.333_331_45, 1.0,
        ];
        let angle = q * p.iter().fold(0.0, |sum, p| mul_add(sum, s, *p));
        let angle = if x < y { std::f32::consts::FRAC_PI_2 - angle } else { angle };
        let angle = if re < 0.0 { std::f32::consts::PI - angle } else { angle };
        *v = if im < 0.0 { -angle } else { angle };
    }
    v
}

/// What is left of the frequency error (radians per sample) after `step`, from the packet's bits
/// known so far, which start at sample `edge`.
fn frequency_rest(z: &[C32], bits: &[bool], edge: usize, step: f32) -> f32 {
    let levels: Vec<f32> = bits.iter().map(|&b| if b { 1.0 } else { -1.0 }).collect();
    let ideal = waveform(&levels, MOD_INDEX);
    // without the modulation a slow rotation remains
    let w: Vec<C32> = ideal
        .iter()
        .zip(&z[edge..])
        .map(|(r, z)| z * r.conj())
        .collect();
    const LAG: usize = 32;
    let turn: C32 = w[LAG..].iter().zip(&w).map(|(a, b)| a * b.conj()).sum();
    (turn * C32::from_polar(1.0, -step * LAG as f32)).arg() / LAG as f32
}

pub fn fmt_addr(a: &[u8; 5]) -> String {
    a.map(|b| format!("{b:02X}")).join(":")
}

// ------------------------------------------------------------------ tables

/// A mouse or keyboard together with its receiver: both use the same address.
#[derive(Clone, Debug, Default)]
pub struct Device {
    pub addr: [u8; 5],
    pub what: &'static str,
    /// packets from the device, repeats included
    pub packets: u64,
    /// packets sent again because the receiver's answer didn't arrive
    pub repeats: u64,
    /// packets from the receiver, mostly bare ACKs
    pub answers: u64,
    /// packets from the device in the last second, and the most there ever were
    pub per_s: u32,
    pub max_per_s: u32,
    /// level of the device and of its receiver, dBFS
    pub rssi_db: Option<f32>,
    pub receiver_db: Option<f32>,
    /// frequency error of the device, kHz
    pub cfo_khz: f32,
    /// last channel, MHz, and on how many it was heard
    pub mhz: u16,
    pub channels: u32,
    pub last_s: f64,
    /// what it sent, most frequent first
    pub kinds: Vec<(&'static str, u64)>,
}

/// Packets that only keep the connection up: they say nothing about what the device does.
pub fn is_upkeep(kind: &str) -> bool {
    matches!(kind, "Keep-alive" | "Keep-alive setting" | "ACK")
}

/// A device counts as in use for this long after a key, movement or the like, s. Longer finds
/// the next key at once after a pause; shorter finds a device sooner that changed its channel.
const IN_USE_S: f64 = 30.0;

/// Lines kept of each of the two kinds of packets, see [`is_upkeep`].
const MAX_ROWS: usize = 200;

/// A line of the packet list.
#[derive(Clone, Debug)]
pub struct Row {
    pub t: f64,
    pub mhz: u16,
    pub addr: [u8; 5],
    pub from_receiver: bool,
    pub kind: &'static str,
    pub bytes: usize,
    pub rssi_db: f32,
    pub repeat: bool,
}

#[derive(Default)]
struct Track {
    dev: Device,
    /// 3 MHz channels heard on, a bit each
    heard: u32,
    /// times of the device's packets in the last second
    times: VecDeque<f64>,
    /// time, number and CRC of the last one
    last: Option<(f64, u8, u16)>,
}

/// Collects the packets of each device. Times are seconds.
#[derive(Default)]
pub struct Table {
    tracks: HashMap<[u8; 5], Track>,
    /// Addresses heard more than once. A 16-bit CRC is right by chance now and then, but not
    /// twice for the same address, so only these are shown.
    sure: HashSet<[u8; 5]>,
    /// The latest packets, newest first: \[0\] the others, \[1\] those of [`is_upkeep`]. Apart,
    /// because the latter come up to 250 times a second and would push the others out at once.
    rows: [VecDeque<Row>; 2],
    /// address and time of the last packet that shows a device in use
    used: Option<([u8; 5], f64)>,
    /// time listened
    pub seconds: f64,
}

impl Table {
    /// Empties the tables. What is known of the devices stays: the next packet of one is shown
    /// at once, and the cycle stays with a device in use.
    pub fn clear(&mut self) {
        *self = Self {
            sure: std::mem::take(&mut self.sure),
            used: self.used,
            ..Default::default()
        };
    }

    pub fn add(&mut self, p: &Packet, mhz: u16, t: f64) {
        let tr = self.tracks.entry(p.addr).or_default();
        let d = &mut tr.dev;
        d.addr = p.addr;
        // without Logitech's frame type: an empty packet is an answer, others are somebody else's
        let from_receiver = p.frame.map_or(p.bytes == 0, |f| !from_device(f));
        let kind = match p.frame {
            Some(f) => frame_name(f),
            None if p.bytes == 0 => "ACK",
            None => NOT_LOGITECH,
        };
        let level = if from_receiver {
            &mut d.receiver_db
        } else {
            &mut d.rssi_db
        };
        *level = Some(level.map_or(p.rssi_db, |l| l * 0.9 + p.rssi_db * 0.1));
        // A repeat has the same number and contents and follows within a few ms
        let same = |l: (f64, u8, u16)| t - l.0 < 0.02 && (l.1, l.2) == (p.number, p.crc);
        let repeat = !from_receiver && tr.last.is_some_and(same);
        if from_receiver {
            d.answers += 1;
        } else {
            d.packets += 1;
            d.repeats += repeat as u64;
            d.cfo_khz = p.cfo_hz / 1000.0;
            tr.last = Some((t, p.number, p.crc));
            tr.times.push_back(t);
            while tr.times.front().is_some_and(|&f| f <= t - 1.0) {
                tr.times.pop_front();
            }
            d.max_per_s = d.max_per_s.max(tr.times.len() as u32);
        }
        match d.kinds.iter_mut().find(|k| k.0 == kind) {
            Some(k) => k.1 += 1,
            None => d.kinds.push((kind, 1)),
        }
        if d.packets + d.answers > 1 {
            self.sure.insert(p.addr);
        }
        d.mhz = mhz;
        d.last_s = t;
        tr.heard |= 1 << ((mhz.saturating_sub(2402) / 3).min(31));
        // Calls to the receiver's own address (00) don't count: the device is only heard there
        // while it looks for its receiver, which may answer on any channel.
        if !from_receiver && p.frame.is_some() && !is_upkeep(kind) && p.addr[4] != 0 {
            self.used = Some((p.addr, t));
        }
        let rows = &mut self.rows[is_upkeep(kind) as usize];
        rows.push_front(Row {
            t,
            mhz,
            addr: p.addr,
            from_receiver,
            kind,
            bytes: p.bytes,
            rssi_db: p.rssi_db,
            repeat,
        });
        rows.truncate(MAX_ROWS);
    }

    /// Forgets chance finds: one packet of an address, nothing else within a minute.
    pub fn tidy(&mut self, now: f64) {
        self.tracks
            .retain(|a, t| self.sure.contains(a) || now - t.dev.last_s < 60.0);
    }

    /// The devices, busiest first.
    pub fn devices(&self, now: f64) -> Vec<Device> {
        let mut list: Vec<Device> = self
            .tracks
            .values()
            .filter(|t| self.sure.contains(&t.dev.addr))
            .map(|t| t.snapshot(now))
            .collect();
        list.sort_by_key(|d| (std::cmp::Reverse(d.packets + d.answers), d.addr));
        list
    }

    /// Someone is typing or moving a mouse, or was a moment ago. Keep-alives alone don't count:
    /// they go on for a while after the last key.
    pub fn in_use(&self, now: f64) -> bool {
        self.used.is_some_and(|(addr, t)| {
            now - t < IN_USE_S && self.sure.contains(&addr)
        })
    }

    /// The latest packets of the devices listed, newest first. The other packets can reach
    /// further back than those of [`is_upkeep`].
    pub fn rows(&self) -> Vec<Row> {
        let listed = |r: &&Row| self.sure.contains(&r.addr);
        let mut rows: Vec<Row> = self.rows.iter().flatten().filter(listed).cloned().collect();
        rows.sort_by(|a, b| b.t.total_cmp(&a.t));
        rows
    }
}

const NOT_LOGITECH: &str = "Not Logitech";

impl Track {
    fn snapshot(&self, now: f64) -> Device {
        let mut d = self.dev.clone();
        d.kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
        d.channels = self.heard.count_ones();
        d.per_s = self.times.iter().filter(|&&t| t > now - 1.0).count() as u32;
        let sent = |names: &[&str]| d.kinds.iter().any(|k| names.contains(&k.0));
        let encrypted = sent(&["Keyboard, encrypted"]);
        let open = sent(&["Keyboard, not encrypted"]);
        // the receiver's own address: devices call it after waking up, until they are connected
        if d.addr[4] == 0 {
            d.what = "Reconnecting";
            return d;
        }
        d.what = match (
            encrypted || open || sent(&["Media keys", "Power keys"]),
            sent(&["Mouse"]),
        ) {
            (true, true) => "Keyboard with touchpad or mouse",
            (true, false) => "Keyboard",
            (false, true) => "Mouse",
            _ if sent(&[NOT_LOGITECH]) => "Other nRF24 device",
            _ => "Not known yet",
        };
        d
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Appends the checksum of a Logitech payload.
    pub fn with_checksum(mut p: Vec<u8>) -> Vec<u8> {
        p.push(p.iter().fold(0u8, |a, &b| a.wrapping_sub(b)));
        p
    }

    /// The bits of a packet as sent, preamble included.
    fn packet_bits(addr: [u8; 5], number: u8, payload: &[u8]) -> Vec<bool> {
        let msb = |v: u16, n: usize| (0..n).rev().map(move |k| v >> k & 1 == 1);
        let mut b: Vec<bool> = addr.iter().flat_map(|&a| msb(a as u16, 8)).collect();
        b.extend(
            msb(payload.len() as u16, 6)
                .chain(msb(number as u16, 2))
                .chain([false]),
        );
        b.extend(payload.iter().flat_map(|&p| msb(p as u16, 8)));
        let crc = crc16(b.iter().copied());
        b.extend(msb(crc, 16));
        let preamble = if b[0] { 0xAA } else { 0x55 };
        msb(preamble, 8).chain(b).collect()
    }

    pub struct Rng(pub u64);
    impl Rng {
        fn uniform(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }
        /// Complex noise of the given power per sample.
        pub fn noise(&mut self, power: f64) -> C32 {
            let (r, a) = (self.uniform(), self.uniform());
            let v = (-power * r.ln()).sqrt();
            C32::from_polar(v as f32, (a * std::f64::consts::TAU) as f32)
        }
    }

    /// Adds a packet at 20 MS/s to `x`, from sample `at` on.
    pub fn add_packet(
        x: &mut [C32],
        at: usize,
        channel: usize,
        cfo_hz: f64,
        (addr, number, payload): ([u8; 5], u8, &[u8]),
    ) {
        use std::f64::consts::TAU;
        let bits = packet_bits(addr, number, payload);
        // Gaussian filter (BT 0.5) over the bits, 10 samples each
        let sigma = 2f64.ln().sqrt() / (TAU * 0.5) * 10.0;
        let level = |i: i64| match usize::try_from(i.div_euclid(10)) {
            Ok(b) if b < bits.len() => {
                if bits[b] {
                    1.0
                } else {
                    -1.0
                }
            }
            _ => 0.0,
        };
        let g: Vec<f64> = (-12..=12)
            .map(|k| (-(k * k) as f64 / (2.0 * sigma * sigma)).exp())
            .collect();
        let norm: f64 = g.iter().sum();
        let f0 = Receiver::offset_hz(channel) as f64 + cfo_hz;
        let mut phase = 1.0f64;
        for i in 0..bits.len() * 10 {
            let dev: f64 = (-12..=12i64)
                .zip(&g)
                .map(|(k, g)| g * level(i as i64 + k))
                .sum::<f64>()
                / norm;
            phase += TAU * (f0 + 320e3 * dev) / 20e6;
            x[at + i] += C32::new((0.1 * phase.cos()) as f32, (0.1 * phase.sin()) as f32);
        }
    }

    /// Noise that gives packets from [`add_packet`] this SNR in 2 MHz.
    pub fn noise(len: usize, snr_db: f64, seed: u64) -> Vec<C32> {
        let mut r = Rng(seed);
        let power = 0.01 * 10.0 / 10f64.powf(snr_db / 10.0);
        (0..len).map(|_| r.noise(power)).collect()
    }

    pub const ADDR: [u8; 5] = [0x12, 0x34, 0x56, 0x78, 0x07];

    pub fn mouse() -> Vec<u8> {
        with_checksum(vec![0, 0xC2, 0, 0, 5, 0xF0, 0xFF, 0, 0])
    }

    /// Runs the receiver over `x` in blocks of an awkward size.
    fn receive(x: &[C32]) -> Vec<Packet> {
        let mut rx = Receiver::new();
        let mut out = Vec::new();
        x.chunks(30_011).for_each(|b| rx.process(b, &mut out));
        out
    }

    #[test]
    fn crc_check_value() {
        // the published check value of CRC-16 with this polynomial and start value
        let bits = b"123456789"
            .iter()
            .flat_map(|&b| (0..8).rev().map(move |k| b >> k & 1 == 1));
        assert_eq!(crc16(bits), 0x29B1);
    }

    #[test]
    fn packets_on_all_channels() {
        let mut x = noise(600_000, 25.0, 1);
        let encrypted = with_checksum([&[0, 0xD3][..], &[0x5A; 19]].concat());
        for ch in 0..CHANNELS {
            let at = 60_000 + ch * 80_000;
            let payload = if ch % 2 == 0 {
                mouse()
            } else {
                encrypted.clone()
            };
            let cfo = 30e3 * (ch as f64 - 2.5);
            add_packet(&mut x, at, ch, cfo, (ADDR, ch as u8 & 3, &payload));
            // the receiver's answer
            add_packet(&mut x, at + 6000, ch, 0.0, (ADDR, ch as u8 & 3, &[]));
        }
        let got = receive(&x);
        assert_eq!(got.len(), 12, "{got:?}");
        for (i, p) in got.iter().enumerate() {
            let ch = i / 2;
            assert_eq!((p.addr, p.channel, p.number), (ADDR, ch, ch as u8 & 3));
            let at = 60_000 + ch * 80_000 + (i % 2) * 6000;
            assert!(
                (p.t_us - at as f64 / 20.0).abs() < 3.0,
                "{} at {at}",
                p.t_us
            );
            assert!((p.rssi_db + 20.0).abs() < 1.0, "{}", p.rssi_db);
            let (frame, len) = [(Some(0xC2), 10), (Some(0xD3), 22)][ch % 2];
            assert_eq!(
                (p.frame, p.bytes),
                if i % 2 == 0 { (frame, len) } else { (None, 0) }
            );
            let cfo = if i % 2 == 0 {
                30e3 * (ch as f32 - 2.5)
            } else {
                0.0
            };
            assert!((p.cfo_hz - cfo).abs() < 15e3, "{} for {cfo}", p.cfo_hz);
        }
    }

    /// Share of mouse packets read at this SNR.
    fn yield_at(snr_db: f64, cfo_hz: f64) -> f64 {
        const N: usize = 60;
        let mut x = noise(N * 8000, snr_db, 7);
        for k in 0..N {
            // any alignment to the receiver's samples
            add_packet(
                &mut x,
                k * 8000 + 3000 + k % 23,
                k % CHANNELS,
                cfo_hz,
                (ADDR, 1, &mouse()),
            );
        }
        receive(&x).len() as f64 / N as f64
    }

    #[test]
    fn weak_and_off_frequency() {
        for (snr, cfo, want) in [(20.0, 0.0, 1.0), (20.0, 120e3, 1.0), (14.0, -60e3, 0.9)] {
            let y = yield_at(snr, cfo);
            println!("{snr} dB, {cfo} Hz: {y:.2}");
            assert!(y >= want, "{y} at {snr} dB, {cfo} Hz");
        }
    }

    #[test]
    #[ignore = "table for development"]
    fn sensitivity() {
        for snr in 8..18 {
            println!("{snr} dB: {:.2}", yield_at(snr as f64, 40e3));
        }
    }

    #[test]
    fn weaker_signals_around_the_packet() {
        // the transmitter's carrier 40 µs early, or weak Wi-Fi that goes on before and after
        let mut x = noise(400_000, 35.0, 5);
        let mut r = Rng(6);
        for k in 0..10 {
            let at = 20_000 + k * 36_000;
            add_packet(&mut x, at, 3, 0.0, (ADDR, k as u8 & 3, &mouse()));
            if k % 2 == 0 {
                for (i, v) in x[at - 800..at].iter_mut().enumerate() {
                    let turn = std::f32::consts::TAU * 1.5 / 20.0 * i as f32;
                    *v += C32::from_polar(0.015, turn);
                }
            } else {
                x[at - 3000..at + 6000]
                    .iter_mut()
                    .for_each(|v| *v += r.noise(0.0005));
            }
        }
        assert_eq!(receive(&x).len(), 10);
    }

    #[test]
    fn carrier_before_the_packet() {
        // as measured on a real keyboard and its receiver, on every length they use
        let mut x = noise(400_000, 25.0, 8);
        let bytes: Vec<Vec<u8>> = [2, 7, 19]
            .map(|n| with_checksum([&[0u8, 0x40][..], &vec![0x35; n]].concat()))
            .into_iter()
            .chain([vec![]])
            .collect();
        for (k, payload) in bytes.iter().enumerate() {
            let at = 30_000 + k * 80_000;
            add_packet(&mut x, at, 3, -50e3, (ADDR, 1, payload));
            for (i, v) in x[at - 960..at].iter_mut().enumerate() {
                let turn = std::f32::consts::TAU * 1.45 / 20.0 * i as f32;
                *v += C32::from_polar(0.1, turn);
            }
        }
        let got: Vec<usize> = receive(&x).iter().map(|p| p.bytes).collect();
        assert_eq!(got, [5, 10, 22, 0]);
    }

    #[test]
    fn nothing_in_noise_bursts() {
        // bursts of wide-band noise as long as packets, like Wi-Fi
        let mut x = noise(4_000_000, 20.0, 3);
        let mut r = Rng(4);
        for at in (10_000..3_990_000).step_by(5000) {
            for v in &mut x[at..at + 1530] {
                *v += r.noise(0.05);
            }
        }
        assert_eq!(receive(&x), []);
    }

    #[test]
    fn phase_of_all_angles() {
        let turn = |n: i32| C32::from_polar(0.3 + n as f32, n as f32 * 0.01);
        for n in -314..=314 {
            let v = phase_steps(&[turn(700), turn(700) * C32::from_polar(0.2, n as f32 * 0.01)], 1);
            assert!((v[1] - n as f32 * 0.01).abs() < 1e-5, "{n}: {}", v[1]);
        }
        assert_eq!(phase_steps(&[C32::new(0.0, 0.0); 3], 2), [0.0; 3]);
        assert_eq!(phase_steps(&[C32::new(1.0, 0.0)], 4), [0.0]);
    }

    #[test]
    fn device_table() {
        let mut t = Table::default();
        let p = |number, frame: Option<u8>, bytes, rssi_db| Packet {
            t_us: 0.0,
            channel: 0,
            addr: ADDR,
            number,
            crc: number as u16,
            bytes,
            frame,
            rssi_db,
            cfo_hz: 10e3,
        };
        t.add(&p(0, Some(0xC2), 10, -30.0), 2405, 0.0);
        assert!(t.devices(0.0).is_empty(), "one packet can be chance");
        t.add(&p(0, None, 0, -50.0), 2405, 0.0002);
        // sent again, then the next one
        t.add(&p(0, Some(0xC2), 10, -30.0), 2405, 0.002);
        t.add(&p(1, Some(0xC2), 10, -30.0), 2408, 0.008);
        let d = &t.devices(0.5)[0];
        assert_eq!(
            (d.what, d.packets, d.repeats, d.answers),
            ("Mouse", 3, 1, 1)
        );
        assert_eq!((d.per_s, d.channels, d.mhz), (3, 2, 2408));
        assert_eq!((d.rssi_db, d.receiver_db), (Some(-30.0), Some(-50.0)));
        t.add(&p(2, Some(0xD3), 22, -30.0), 2408, 2.0);
        assert_eq!(t.devices(9.0)[0].what, "Keyboard with touchpad or mouse");
        assert_eq!(t.devices(9.0)[0].per_s, 0);
        assert_eq!(t.rows().len(), 5);
        assert!(t.in_use(31.0) && !t.in_use(32.5));
        // upkeep doesn't push the other packets out
        for k in 0..1000 {
            let at = 3.0 + k as f64 * 0.004;
            t.add(&p(k as u8 & 3, Some(0x40), 5, -30.0), 2408, at);
            t.add(&p(k as u8 & 3, None, 0, -50.0), 2408, at + 0.0002);
        }
        assert!(!t.in_use(32.5), "keep-alives don't count as use");
        let rows = t.rows();
        assert_eq!(rows.len(), MAX_ROWS + 4);
        assert_eq!(rows.iter().filter(|r| !is_upkeep(r.kind)).count(), 4);
        assert!(rows.windows(2).all(|r| r[0].t >= r[1].t));
        // the receiver's own address
        for number in 0..2 {
            let mut call = p(number, Some(0xC2), 10, -30.0);
            call.addr[4] = 0;
            t.add(&call, 2411, 9.0);
        }
        assert_eq!(t.devices(9.0)[1].what, "Reconnecting");
        let mut calls = Table::default();
        for number in 0..2 {
            let mut call = p(number, Some(0xC2), 10, -30.0);
            call.addr[4] = 0;
            calls.add(&call, 2411, 9.0);
        }
        assert!(calls.devices(9.0).len() == 1 && !calls.in_use(9.1));
        t.tidy(100.0);
        assert_eq!(t.devices(100.0).len(), 2);
        // cleared, a known device shows with its first packet, and the cycle stays with it
        t.add(&p(1, Some(0xD3), 22, -30.0), 2408, 101.0);
        t.clear();
        assert!(t.devices(102.0).is_empty() && t.rows().is_empty() && t.in_use(102.0));
        t.add(&p(2, Some(0xD3), 22, -30.0), 2408, 103.0);
        assert_eq!((t.devices(103.0).len(), t.rows().len()), (1, 1));
    }
}
