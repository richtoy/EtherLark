//! FLEX, the pager system of the Dutch emergency services (P2000, 169.650 MHz).
//!
//! Time is cut into frames of 1.875 s, 128 to a cycle of 4 minutes. A pager only has to listen to
//! its own frame. Every frame starts at 1600 symbols per second and may then change gear:
//!
//! ```text
//!   Sync 1 (90 ms)                       Sync 2   11 blocks of 160 ms
//! ┌──────────┬──────┬──────┬──────┬─────┬───────┬──────┬──────┬─   ─┬───────┐
//! │ 0101 …   │ A    │ 0101 │ not A│ FIW │       │  0   │  1   │  …  │  10   │
//! └──────────┴──────┴──────┴──────┴─────┴───────┴──────┴──────┴─   ─┴───────┘
//!   32 bits    32     16     32     32    25 ms
//!               └ says speed and levels  └ cycle and frame number
//! ```
//!
//! * 1600 or 3200 symbols per second, 2 or 4 frequencies: 1600 to 6400 bit/s.
//! * The bits are dealt out over one, two or four *phases* (A to D), each a stream of its own of
//!   1600 bit/s. In each, a block is 8 words of 32 bits, sent interleaved (first bit of all 8 words,
//!   second bit of all 8 words, …), so that a short disturbance costs every word one bit, which
//!   the error correction repairs.
//! * The 88 words of a phase are: block information, addresses, one "vector" per address (what kind of
//!   message, and where), then the messages.
//! * One text for many pagers: short instructions first tell each pager to also listen to a
//!   temporary address, then the text is sent once to that address.
//!
//! Words are numbered from their lowest bit here, as in the FLEX documents: the first bit sent is
//! bit 0. The format comes from Motorola's patents on it and from public descriptions; the results were compared
//! with multimon-ng, no code was taken from it.

use super::bch;
use super::fsk::{Match, RATE, Signal, pattern};
use super::{Kind, Message, System};
use std::collections::HashMap;

/// First symbols are always at this speed.
const SYNC_BAUD: f64 = 1600.0;
/// Fixed half of the A pattern; the other half says how the rest of the frame is sent.
const A_FIXED: u32 = 0x5939;
/// (code, symbols per second, levels) with 1 = the higher frequency
const SPEEDS: [(u16, u32, u32); 5] =
    [(0x78F3, 1600, 2), (0x84E7, 3200, 2), (0x4F97, 1600, 4), (0x215F, 3200, 4), (0xB383, 3200, 4)];
/// Symbols from the start of A to the frame information word, and to sync 2.
const TO_FIW: f64 = 80.0;
const TO_SYNC2: f64 = 112.0;
const SYNC2_S: f64 = 0.025;
const BLOCK_S: f64 = 0.16;
/// Signal to keep: a whole frame and a bit.
pub const HISTORY: usize = (2.0 * RATE) as usize;

/// What the network says about itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub cycle: u8,
    pub frame: u8,
    pub baud: u32,
    pub levels: u32,
    /// from the block information, when sent
    pub date: Option<(u32, u32, u32)>,
    pub time: Option<(u32, u32, f32)>,
    pub frames: u64,
    /// words received, repaired and lost
    pub words: u64,
    pub repaired: u64,
    pub lost: u64,
    /// text fragments whose own checksum was right, and all of them
    pub texts_ok: u64,
    pub texts: u64,
}

/// A frame whose start was found and whose end has yet to arrive.
struct Pending {
    data: f64,
    end: f64,
    baud: f64,
    levels: u32,
    fit: Match,
    cycle: u8,
    frame: u8,
}

pub struct Decoder {
    sync: Vec<i8>,
    code: Vec<i8>,
    /// next position to look for a frame start
    at: f64,
    pending: Option<Pending>,
    /// temporary address (with its phase) → the pagers told to listen to it, and when
    groups: HashMap<(u8, u32), (f64, Vec<u32>)>,
    /// long texts come in pieces: (address, message number) → when, text so far
    pieces: HashMap<(u32, u32), (f64, Message)>,
    pub network: Network,
}

impl Decoder {
    pub fn new() -> Self {
        // A, 0101…, not A. The code half of A is left open (0).
        let half = |v: u32| pattern(v as u64, 16);
        let mut sync = vec![0; 16];
        sync.extend(half(A_FIXED));
        sync.extend(half(0x5555));
        sync.extend(vec![0; 16]);
        sync.extend(half(!A_FIXED & 0xFFFF));
        Self {
            sync,
            code: Vec::new(),
            at: 0.0,
            pending: None,
            groups: HashMap::new(),
            pieces: HashMap::new(),
            network: Network::default(),
        }
    }

    pub fn process(&mut self, s: &Signal, out: &mut Vec<Message>) {
        loop {
            if let Some(p) = &self.pending {
                if s.end() < p.end + 4.0 {
                    return;
                }
                let p = self.pending.take().unwrap();
                self.at = p.end;
                self.frame(s, &p, out);
            }
            if !self.search(s) {
                return;
            }
        }
    }

    /// Looks for the start of a frame. True when `pending` was set.
    fn search(&mut self, s: &Signal) -> bool {
        let len = RATE / SYNC_BAUD;
        self.at = self.at.max(s.start());
        // sync 1 and one symbol to shift
        while self.at + (TO_SYNC2 + 1.0) * len < s.end() {
            let m = s.compare(self.at, len, &self.sync);
            if m.quality > 0.7 && (1500.0..8000.0).contains(&m.deviation.abs()) {
                let (t, _) = s.align(self.at + len / 4.0, len, &self.sync);
                if let Some(p) = self.start(s, t, len) {
                    self.pending = Some(p);
                    return true;
                }
            }
            self.at += len / 6.0;
        }
        false
    }

    /// Reads the speed and the frame information word at a possible start.
    fn start(&mut self, s: &Signal, t: f64, len: f64) -> Option<Pending> {
        let rough = s.compare(t, len, &self.sync);
        let sign = rough.deviation.signum();
        // the code is sent twice, the second time upside down: take the difference
        let mut code = 0u16;
        for k in 0..16 {
            let d = s.symbol(t + k as f64 * len, len) - s.symbol(t + (k + 48) as f64 * len, len);
            code = code << 1 | (d * sign > 0.0) as u16;
        }
        let &(code, baud, levels) = SPEEDS.iter().find(|c| (c.0 ^ code).count_ones() <= 2)?;
        // now the whole pattern is known: a better measurement
        self.code.clear();
        for w in [code as u32, A_FIXED, 0x5555, !(code as u32) & 0xFFFF, !A_FIXED & 0xFFFF] {
            self.code.extend(pattern(w as u64, 16));
        }
        let (t, fit) = s.align(t, len, &self.code);
        if fit.quality < 0.75 {
            return None;
        }
        let mut fiw = 0u32;
        for k in 0..32 {
            let y = s.symbol(t + (TO_FIW + k as f64) * len, len);
            fiw |= (((y - fit.offset) * sign > 0.0) as u32) << k;
        }
        let (fiw, _) = repair(fiw)?;
        if !checksum_ok(fiw) {
            return None;
        }
        let data = t + TO_SYNC2 * len + SYNC2_S * RATE;
        Some(Pending {
            data,
            end: data + 11.0 * BLOCK_S * RATE,
            baud: baud as f64,
            levels,
            fit,
            cycle: (fiw >> 4 & 0xF) as u8,
            frame: (fiw >> 8 & 0x7F) as u8,
        })
    }

    /// Decodes the 11 blocks of a frame.
    fn frame(&mut self, s: &Signal, p: &Pending, out: &mut Vec<Message>) {
        let len = RATE / p.baud;
        let per_block = (BLOCK_S * p.baud) as usize;
        let mut words = [[0u32; 88]; 4];
        let mut shift = 0.0;
        let value = |t: f64| (s.symbol(t, len) - p.fit.offset) / p.fit.deviation;
        for block in 0..11 {
            let start = p.data + block as f64 * BLOCK_S * RATE;
            // Follow small clock errors: symbols are largest when read exactly in their place.
            let strength = |d: f64| (0..per_block).map(|k| value(start + shift + d + k as f64 * len).powi(2)).sum::<f32>();
            let step = len * 0.04;
            let (before, here, after) = (strength(-step * 2.0), strength(0.0), strength(step * 2.0));
            if before > here && before > after {
                shift -= step;
            } else if after > here {
                shift += step;
            }
            for k in 0..per_block {
                let y = value(start + shift + k as f64 * len);
                // four levels are a Gray code: from high to low 10, 11, 01, 00
                let (a, b) = (y > 0.0, y.abs() < 2.0 / 3.0);
                // at 3200 symbols per second phases A/B and C/D take turns
                let (pair, k) = if p.baud > 2000.0 { (2 * (k % 2), k / 2) } else { (0, k) };
                let (word, bit) = (block * 8 + k % 8, k / 8);
                words[pair][word] |= (a as u32) << bit;
                words[pair + 1][word] |= (b as u32) << bit;
            }
        }
        self.network.cycle = p.cycle;
        self.network.frame = p.frame;
        self.network.baud = p.baud as u32;
        self.network.levels = p.levels;
        self.network.frames += 1;
        let stamp = p.end / RATE;
        self.groups.retain(|_, g| stamp - g.0 < 300.0);
        for (phase, w) in words.iter().enumerate() {
            if (phase % 2 == 1 && p.levels == 2) || (phase >= 2 && p.baud < 2000.0) {
                continue;
            }
            let mut repaired = 0;
            let w = w.map(|w| match repair(w) {
                Some((w, n)) => {
                    repaired += n;
                    self.network.repaired += (n > 0) as u64;
                    Some(w)
                }
                None => {
                    self.network.lost += 1;
                    None
                }
            });
            self.network.words += 88;
            self.phase(&w, phase as u8, p, stamp, out);
        }
        // a text whose end never came: show what there is
        let old: Vec<_> = self.pieces.iter().filter(|(_, p)| stamp - p.0 > 120.0).map(|(k, _)| *k).collect();
        for k in old {
            let (_, mut m) = self.pieces.remove(&k).unwrap();
            m.text.push('…');
            out.push(m);
        }
    }

    /// Reads the 88 words of one phase.
    fn phase(&mut self, w: &[Option<u32>; 88], phase: u8, p: &Pending, stamp: f64, out: &mut Vec<Message>) {
        let Some(info) = w[0] else { return };
        // nothing but filling in this phase
        if info == 0 || info == 0x1F_FFFF || !checksum_ok(info) {
            return;
        }
        let first = (info >> 8 & 3) as usize + 1;
        let vectors = (info >> 10 & 0x3F) as usize;
        if vectors < first || 2 * vectors - first > 88 {
            return;
        }
        for x in w[1..first].iter().flatten().filter(|x| checksum_ok(**x)) {
            let field = |shift: u32, n: u32| x >> shift & ((1 << n) - 1);
            match field(4, 3) {
                1 => {
                    // five bits count the years from 1994, so they started again in 2026
                    let year = 1994 + field(7, 5);
                    let year = if year < 2020 { year + 32 } else { year };
                    self.network.date = Some((year, field(17, 4), field(12, 5)))
                }
                2 => self.network.time = Some((field(7, 5), field(12, 6), field(18, 3) as f32 * 7.5)),
                _ => {}
            }
        }
        let mut i = first;
        while i < vectors {
            let v = vectors + i - first;
            let long = w[i].is_some_and(is_long);
            let address = match (w[i], long) {
                (Some(a), false) if (0x8001..=0x1F_7FFE).contains(&a) => Some(a - 0x8000),
                // two words: the second counts down
                (Some(a), true) if (1..=0x8000).contains(&a) => {
                    w.get(i + 1).copied().flatten().map(|b| a + ((b ^ 0x1F_FFFF) << 15) + 0x1F_9000)
                }
                _ => None,
            };
            i += 1 + long as usize;
            let (Some(address), Some(vector)) = (address, w.get(v).copied().flatten()) else { continue };
            if !checksum_ok(vector) {
                continue;
            }
            let mut m = Message {
                system: System::Flex,
                baud: (p.baud as u32) * (p.levels / 2),
                channel: format!("{}/{:03} {}", p.cycle, p.frame, (b'A' + phase) as char),
                to: vec![address],
                at: stamp,
                ..Default::default()
            };
            let start = (vector >> 7 & 0x7F) as usize;
            let count = (vector >> 14 & 0x7F) as usize;
            // the words of the message; for a long address the first one follows its vector
            let body = |count: usize| -> Vec<Option<u32>> {
                let mut b = Vec::new();
                if long {
                    b.push(w.get(v + 1).copied().flatten());
                }
                let rest = count - b.len().min(count);
                b.extend((start..start + rest).map(|k| w.get(k).copied().flatten()));
                b
            };
            match vector >> 4 & 7 {
                1 => {
                    // short instruction 0: also listen to a temporary address
                    if vector >> 7 & 7 == 0 {
                        let g = self.groups.entry((phase, vector >> 17 & 0xF)).or_default();
                        g.0 = stamp;
                        if !g.1.contains(&address) {
                            g.1.push(address);
                        }
                    }
                    continue;
                }
                2 => {
                    m.kind = Kind::Tone;
                    if vector >> 7 & 3 == 0 {
                        // up to three digits fit in the vector itself
                        m.text = (0..3).map(|k| digit(vector >> (9 + 4 * k) & 0xF)).collect::<String>().trim().into();
                        if !m.text.is_empty() {
                            m.kind = Kind::Numeric;
                        }
                    }
                }
                t @ (3 | 4 | 7) => {
                    m.kind = Kind::Numeric;
                    let body = body((vector >> 14 & 7) as usize + 1);
                    m.lost = body.iter().filter(|b| b.is_none()).count() as u32;
                    // digits run on across words, after 2 bits of checksum (10 when numbered)
                    let bits: Vec<u32> =
                        body.iter().flat_map(|b| (0..21).map(move |i| b.unwrap_or(0) >> i & 1)).skip(if t == 7 { 10 } else { 2 }).collect();
                    m.text = bits.chunks_exact(4).map(|c| digit(c[0] | c[1] << 1 | c[2] << 2 | c[3] << 3)).collect::<String>().trim_end().into();
                }
                5 => {
                    let body = body(count);
                    if body.len() < 2 || start + count > 88 + long as usize {
                        continue;
                    }
                    self.text(m, &body, phase, stamp, out);
                    continue;
                }
                0 => m.kind = Kind::Secure,
                _ => m.kind = Kind::Binary,
            }
            self.deliver(m, phase, out);
        }
    }

    /// An alphanumeric message, or a piece of one.
    fn text(&mut self, mut m: Message, body: &[Option<u32>], phase: u8, stamp: f64, out: &mut Vec<Message>) {
        m.kind = Kind::Text;
        m.lost = body.iter().filter(|b| b.is_none()).count() as u32;
        let header = body[0];
        let (more, piece, number) = match header {
            Some(h) => (h >> 10 & 1 == 1, h >> 11 & 3, h >> 13 & 0x3F),
            None => (false, 3, 0),
        };
        if m.lost == 0 {
            let sum: u32 = body.iter().flatten().enumerate().map(|(k, &x)| {
                let x = if k == 0 { x & !0x3FF } else { x };
                (x & 0xFF) + (x >> 8 & 0xFF) + (x >> 16)
            }).sum();
            self.network.texts += 1;
            self.network.texts_ok += (!sum & 0x3FF == header.unwrap_or(0) & 0x3FF) as u64;
        }
        for (k, word) in body[1..].iter().enumerate() {
            // the first piece (number 3) starts with a signature in the place of one character
            for c in (if k == 0 && piece == 3 { 1 } else { 0 })..3 {
                match word {
                    Some(x) => m.text.push((x >> (7 * c) & 0x7F) as u8 as char),
                    None => m.text.push('\u{FFFD}'),
                }
            }
        }
        // the filling after the end
        m.text.truncate(m.text.trim_end_matches(['\x03', '\0', '\x04']).len());

        let key = (m.to[0], number);
        if piece != 3 {
            if let Some((_, mut before)) = self.pieces.remove(&key) {
                before.text += &m.text;
                before.lost += m.lost;
                before.at = m.at;
                m = before;
            } else {
                m.text.insert(0, '…');
            }
        }
        if more {
            self.pieces.insert(key, (stamp, m));
        } else {
            self.deliver(m, phase, out);
        }
    }

    /// Hands a message over; one to a temporary address goes to the pagers behind it.
    fn deliver(&mut self, mut m: Message, phase: u8, out: &mut Vec<Message>) {
        m.text = super::clean(&m.text);
        const TEMPORARY: u32 = 0x1F_7800 - 0x8000;
        if (TEMPORARY..TEMPORARY + 16).contains(&m.to[0]) {
            m.group = true;
            if let Some((_, to)) = self.groups.remove(&(phase, m.to[0] - TEMPORARY)) {
                m.to = to;
            }
        }
        out.push(m);
    }
}

/// Repairs a word whose first bit is bit 0. Returns its 21 bits of information.
fn repair(w: u32) -> Option<(u32, u32)> {
    bch::repair(w.reverse_bits()).map(|(w, n)| (w.reverse_bits() & 0x1F_FFFF, n))
}

/// The control words add up to 15, taken four bits at a time.
fn checksum_ok(w: u32) -> bool {
    (0..6).map(|i| w >> (4 * i) & 0xF).sum::<u32>() & 0xF == 0xF
}

/// First words of long (two-word) addresses.
fn is_long(a: u32) -> bool {
    matches!(a, 1..=0x8000 | 0x1E_0001..=0x1F_0000 | 0x1F_7FFF..=0x1F_FFFE)
}

fn digit(v: u32) -> char {
    b"0123456789 U -]["[v as usize & 0xF] as char
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::pager::fsk::tests::modulate;

    fn word(info: u32) -> u32 {
        bch::encode(info.reverse_bits() >> 11).reverse_bits()
    }
    /// Fills in the lowest four bits so that the word adds up to 15.
    fn summed(w: u32) -> u32 {
        let s: u32 = (1..6).map(|i| w >> (4 * i) & 0xF).sum();
        w | (0xF - (s & 0xF))
    }

    /// A text message body: header, signature, characters.
    fn text_words(text: &str, piece: u32, more: bool, number: u32) -> Vec<u32> {
        let mut c: Vec<u32> = text.bytes().map(|b| b as u32).collect();
        if piece == 3 {
            c.insert(0, !c.iter().sum::<u32>() & 0x7F);
        }
        while c.len() % 3 != 0 {
            c.push(3);
        }
        let mut w = vec![(more as u32) << 10 | piece << 11 | number << 13];
        w.extend(c.chunks(3).map(|c| c[0] | c[1] << 7 | c[2] << 14));
        let sum: u32 = w.iter().map(|x| (x & 0xFF) + (x >> 8 & 0xFF) + (x >> 16)).sum();
        w[0] |= !sum & 0x3FF;
        w
    }

    /// What unused words hold: 0 and all ones in turn, which keeps the signal alternating.
    pub fn filling() -> Vec<u32> {
        (0..88).map(|k| if k % 2 == 0 { 0 } else { 0x1F_FFFF }).collect()
    }

    /// Puts (address words, vector type, extra vector bits, body) into the 88 words of a phase.
    fn layout(items: &[(Vec<u32>, u32, u32, Vec<u32>)]) -> Vec<u32> {
        let slots: usize = items.iter().map(|i| i.0.len()).sum();
        let first = 3; // block information, date, time
        let vectors = first + slots;
        let mut next = vectors + slots;
        let mut w = filling();
        w[0] = summed((first as u32 - 1) << 8 | (vectors as u32) << 10);
        w[1] = summed(1 << 4 | ((2026 - 1994) & 31) << 7 | 28 << 12 | 12 << 17);
        w[2] = summed(2 << 4 | 13 << 7 | 37 << 12 | 4 << 18);
        let mut i = first;
        for (address, kind, extra, body) in items {
            w[i..i + address.len()].copy_from_slice(address);
            let v = i - first + vectors;
            let mut v_word = kind << 4 | extra;
            if !body.is_empty() {
                let inline = address.len() - 1;
                w[v + 1..v + 1 + inline].copy_from_slice(&body[..inline]);
                let n = if *kind == 5 { body.len() } else { body.len() - 1 };
                v_word |= (next as u32) << 7 | (n as u32) << 14;
                w[next..next + body.len() - inline].copy_from_slice(&body[inline..]);
                next += body.len() - inline;
            }
            w[v] = summed(v_word);
            i += address.len();
        }
        w
    }

    /// Frequencies and durations of a frame. `phases`: 1, 2 or 4 lists of 88 words.
    pub fn frame(speed: usize, cycle: u32, number: u32, phases: &[Vec<u32>], invert: bool) -> Vec<(f64, f64)> {
        let (code, baud, levels) = SPEEDS[speed];
        let mut bits: Vec<bool> = Vec::new();
        let mut put = |v: u32, n: u32| bits.extend((0..n).rev().map(|i| v >> i & 1 == 1));
        put(0xAAAA_AAAA, 32);
        put((code as u32) << 16 | A_FIXED, 32);
        put(0x5555, 16);
        put(!((code as u32) << 16 | A_FIXED), 32);
        put(word(summed(cycle << 4 | number << 8)).reverse_bits(), 32);
        let high = |b: bool| if b { 4800.0 } else { -4800.0 };
        let mut out: Vec<(f64, f64)> = bits.iter().map(|&b| (high(b), 1.0 / 1600.0)).collect();
        let sym = 1.0 / baud as f64;
        for k in 0..baud / 40 {
            out.push((high(k % 2 == 0), sym));
        }
        let words: Vec<Vec<u32>> = phases.iter().map(|p| p.iter().map(|&w| word(w)).collect()).collect();
        for block in 0..11 {
            for k in 0..256 {
                let bit = |p: usize| words[p][block * 8 + k % 8] >> (k / 8) & 1 == 1;
                for pair in 0..(baud / 1600) as usize {
                    out.push((
                        match levels {
                            2 => high(bit(pair)),
                            _ => match (bit(2 * pair), bit(2 * pair + 1)) {
                                (true, false) => 4800.0,
                                (true, true) => 1600.0,
                                (false, true) => -1600.0,
                                (false, false) => -4800.0,
                            },
                        },
                        sym,
                    ));
                }
            }
        }
        if invert {
            out.iter_mut().for_each(|s| s.0 = -s.0);
        }
        out
    }

    pub const TEXT: &str = "TEST 1 a made-up alarm for the decoder, Example Street 12 Nowhere";

    /// Two pagers called to a temporary address, a numeric and a long-address message.
    fn first_phase() -> Vec<u32> {
        let group = 5u32;
        let numeric = |s: &str| {
            let mut bits = vec![0u32; 2];
            for c in s.bytes() {
                let v = b"0123456789 U -][".iter().position(|&x| x == c).unwrap() as u32;
                bits.extend((0..4).map(|i| v >> i & 1));
            }
            while bits.len() % 21 != 0 {
                bits.push(((bits.len() - 2) % 4 >= 2) as u32); // filled with spaces (12)
            }
            bits.chunks(21).map(|c| c.iter().enumerate().map(|(i, b)| b << i).sum()).collect::<Vec<u32>>()
        };
        let long = 3_000_000u32 - 0x1F_9000;
        layout(&[
            (vec![120_901 + 0x8000], 1, group << 17 | 30 << 10, vec![]),
            (vec![1_420_999 + 0x8000], 1, group << 17 | 30 << 10, vec![]),
            (vec![0x1F_7800 + group], 5, 0, text_words(TEXT, 3, false, 7)),
            (vec![500_001 + 0x8000], 3, 0, numeric("0123-45 678")),
            (vec![long & 0x7FFF, (long >> 15) ^ 0x1F_FFFF], 5, 0, text_words("Long address", 3, false, 1)),
            (vec![600_002 + 0x8000], 2, 1 << 7, vec![]),
        ])
    }

    fn decode(iq: &[crate::dsp::C32]) -> (Vec<Message>, Network) {
        let (mut s, mut d, mut out) = (Signal::new(), Decoder::new(), Vec::new());
        for b in iq.chunks(2400) {
            s.push(b, HISTORY);
            d.process(&s, &mut out);
        }
        (out, d.network)
    }

    fn check(m: &[Message]) {
        let got: Vec<(Kind, &[u32], &str)> = m.iter().map(|m| (m.kind, &m.to[..], m.text.as_str())).collect();
        assert_eq!(
            got[..4],
            [
                (Kind::Text, &[120_901, 1_420_999][..], TEXT),
                (Kind::Numeric, &[500_001][..], "0123-45 678"),
                (Kind::Text, &[3_000_000][..], "Long address"),
                (Kind::Tone, &[600_002][..], ""),
            ]
        );
        assert!(m[0].group && !m[1].group);
    }

    #[test]
    fn every_speed_and_polarity() {
        for speed in 0..4 {
            let (_, baud, levels) = SPEEDS[speed];
            let other = |n: u32| layout(&[(vec![700_000 + n + 0x8000], 5, 0, text_words(&format!("Phase {n}"), 3, false, n))]);
            let mut phases = vec![first_phase()];
            phases.extend((1..baud / 1600 * (levels / 2)).map(other));
            let invert = speed % 2 == 1;
            // noise, frame, a second frame that is empty
            let mut sym = vec![(0.0, 0.3)];
            sym.extend(frame(speed, 3, 77, &phases, invert));
            sym.extend(frame(speed, 3, 78, &vec![filling(); phases.len()], invert));
            sym.push((0.0, 0.1));
            let (m, n) = decode(&modulate(&sym, RATE, 700.0, 25.0, 3));
            check(&m);
            assert_eq!(m.len(), 4 + phases.len() - 1, "speed {speed}");
            assert_eq!((n.cycle, n.frame, n.frames, n.lost), (3, 78, 2, 0));
            assert_eq!((n.date, n.time), (Some((2026, 12, 28)), Some((13, 37, 30.0))));
            assert_eq!(n.texts, n.texts_ok);
        }
    }

    /// A text in three pieces, spread over frames; and a slightly fast transmitter clock.
    #[test]
    fn pieces_and_clock_error() {
        let a = vec![120_901 + 0x8000];
        let parts = [("This text ", 3, true), ("comes in ", 0, true), ("pieces.", 1, false)];
        let mut sym = Vec::new();
        for (k, (t, piece, more)) in parts.iter().enumerate() {
            sym.extend(frame(0, 0, k as u32, &[layout(&[(a.clone(), 5, 0, text_words(t, *piece, *more, 9))])], false));
        }
        sym.push((0.0, 0.1));
        sym.iter_mut().for_each(|s| s.1 *= 1.0 - 60e-6);
        let (m, _) = decode(&modulate(&sym, RATE, -900.0, 20.0, 4));
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].text, "This text comes in pieces.");
    }

    #[test]
    fn weak_signal() {
        let mut sym = vec![(0.0, 0.1)];
        for k in 0..8 {
            sym.extend(frame(0, 0, k, &[first_phase()], false));
        }
        sym.push((0.0, 0.1));
        let (m, n) = decode(&modulate(&sym, RATE, 300.0, 9.0, 5));
        let good = m.iter().filter(|m| m.text == TEXT).count();
        assert!(good >= 7, "{good} of 8, {n:?}");
    }

    /// Writes the same frame as sound for multimon-ng:
    /// `PAGER_OUT=dir cargo test pager -- --ignored`, `multimon-ng -a FLEX -t raw dir/flex0.s16`
    #[test]
    #[ignore]
    fn export_for_multimon() {
        let dir = std::env::var("PAGER_OUT").unwrap();
        for speed in 0..4 {
            let (_, baud, levels) = SPEEDS[speed];
            let n = (baud / 1600 * (levels / 2)) as usize;
            let mut phases = vec![filling(); n];
            phases[0] = first_phase();
            let mut sym = vec![(0.0, 0.3)];
            for k in 0..3 {
                sym.extend(frame(speed, 3, 77 + k, &phases, false));
            }
            crate::pager::tests::write_sound(&format!("{dir}/flex{speed}.s16"), &sym);
        }
    }

    /// A frame of invented messages for the demonstration recording.
    pub fn demo_frame(k: usize) -> Vec<u32> {
        let to = |n: u32| vec![n + 0x8000];
        let group = |n: u32| (vec![n + 0x8000], 1, 3 << 17, vec![]);
        match k {
            0 => layout(&[(to(100_001), 5, 0, text_words("TEST P 1 Proefalarm brandmelding Voorbeeldstraat Nergenshuizen", 3, false, 1))]),
            2 => layout(&[
                group(100_002),
                group(100_003),
                group(100_004),
                group(100_005),
                group(100_006),
                (vec![0x1F_7803], 5, 0, text_words("TEST A2 Oefening, geen inzet nodig. Fictieweg 1 Testdorp", 3, false, 2)),
            ]),
            4 => layout(&[
                (to(100_007), 3, 0, vec![0x1A_5A5 & 0x1F_FFFF]),
                (to(100_008), 5, 0, text_words("TEST Proefbericht van de demo-opname", 3, false, 3)),
            ]),
            _ => filling(),
        }
    }
}
