//! From pulses to bits, and the checksums that say whether the bits are right.
//!
//! ```text
//! pulses ──▶ Slice (what is a 0, what is a 1?) ──▶ packages of rows ──▶ a decoder in `weather` or `tyres`
//! ```
//!
//! Sensors use five ways to send a bit:
//!
//! ```text
//! PCM         on = 1, off = 0, each for a fixed time          ▁▔▔▁▔▁▁  = 0 1 1 0 1 0 0
//! Manchester  a change of level in the middle of every bit    ▔▁ or ▁▔
//! PWM         the length of the "on" time                     ▔▁▁▁ or ▔▔▔▁
//! PPM         the length of the "off" time after a pulse      ▔▁▁ or ▔▁▁▁▁
//! differential Manchester: a change at the start of each bit, and one in its middle for a 0
//! ```
//!
//! Many tyre sensors send PCM whose bits are again Manchester coded. For those, the start of a frame
//! is found first by a pattern that Manchester code can't hold: see [`Bits::manchester`].
//!
//! A *row* is what comes between two short silences, a *package* what comes between two long ones.
//! Weather stations often send one message several times in a package, once per row.

use crate::remote::pulse::Pulse;

/// Bits in the order in which they were sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bits(pub Vec<bool>);

/// Rows that belong together, and when the first one started (s).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Package {
    pub rows: Vec<Bits>,
    pub at: f64,
}

impl Bits {
    pub fn len(&self) -> usize {
        self.0.len()
    }
    /// Highest bit first. None if there aren't that many.
    pub fn number(&self, from: usize, n: usize) -> Option<u64> {
        Some(self.0.get(from..from + n)?.iter().fold(0, |x, &b| x << 1 | b as u64))
    }
    /// `n` whole bytes, highest bit first.
    pub fn bytes(&self, from: usize, n: usize) -> Option<Vec<u8>> {
        Some(self.0.get(from..from + 8 * n)?.chunks_exact(8).map(|c| c.iter().fold(0, |x, &b| x << 1 | b as u8)).collect())
    }
    /// All bits as bytes, the last one filled up with zeros.
    pub fn all_bytes(&self) -> Vec<u8> {
        self.0.chunks(8).map(|c| c.iter().fold(0u8, |x, &b| x << 1 | b as u8) << (8 - c.len())).collect()
    }
    pub fn not(&self) -> Bits {
        Bits(self.0.iter().map(|b| !b).collect())
    }
    /// Every place where the first `n` bits of `pattern` occur; the result is the index after them.
    pub fn find(&self, pattern: &[u8], n: usize) -> Vec<usize> {
        let want: Vec<bool> = (0..n).map(|k| pattern[k / 8] >> (7 - k % 8) & 1 == 1).collect();
        self.0.windows(n).enumerate().filter(|(_, w)| *w == &want[..]).map(|(k, _)| k + n).collect()
    }
    /// Manchester bits from here on, until a pair without a change: 01 is 1, 10 is 0.
    pub fn manchester(&self, from: usize) -> Bits {
        let rest = self.0.get(from..).unwrap_or(&[]);
        Bits(rest.chunks_exact(2).take_while(|c| c[0] != c[1]).map(|c| c[1]).collect())
    }
    /// Differential Manchester bits: no change in the middle is 1, a change is 0. Whether `from` is
    /// the start or the middle of a bit shows at the first long pulse. Stops where a bit does
    /// not begin with a change.
    pub fn differential(&self, from: usize) -> Bits {
        let x = self.0.get(from..).unwrap_or(&[]);
        let mut out = Vec::new();
        let mut k = 0;
        // short pulses only: a 0 for every two of them, in whichever way they are paired
        while k + 2 < x.len() && x[k] != x[k + 1] && x[k + 1] != x[k + 2] {
            out.push(false);
            k += 2;
        }
        if k + 2 < x.len() && x[k] != x[k + 1] {
            // the long pulse starts one later than thought: so do the bits
            k += 1;
        }
        let mut before = x.get(k).is_some_and(|b| !b);
        while let Some(&[a, b]) = x.get(k..k + 2) {
            if a == before {
                break;
            }
            out.push(a == b);
            before = b;
            k += 2;
        }
        Bits(out)
    }
}

/// How to turn pulses into bits. All times in µs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slice {
    /// `bit`: length of one
    Pcm { bit: f32, gap: f32, reset: f32 },
    /// `half`: half a bit. The first change is the middle of a 0. on→off is 1.
    Manchester { half: f32, reset: f32 },
    /// length of the "on" time. `sync`: a longer pulse that starts a row, or 0.
    Pwm { one: f32, zero: f32, sync: f32, gap: f32, reset: f32 },
    /// length of the "off" time
    Ppm { zero: f32, one: f32, gap: f32, reset: f32 },
}

impl Slice {
    pub fn cut(&self, p: &[Pulse]) -> Vec<Package> {
        let (gap, reset) = match *self {
            Slice::Pcm { gap, reset, .. } | Slice::Pwm { gap, reset, .. } | Slice::Ppm { gap, reset, .. } => (gap, reset),
            Slice::Manchester { reset, .. } => (reset, reset),
        };
        let mut out = Vec::new();
        for part in p.split(|q| !q.on && q.us > reset) {
            let Some(first) = part.first() else { continue };
            let mut rows: Vec<Bits> = Vec::new();
            for row in part.split(|q| !q.on && q.us > gap) {
                self.row(row, &mut rows);
            }
            rows.retain(|r| r.len() > 7);
            if !rows.is_empty() {
                out.push(Package { rows, at: first.at });
            }
        }
        out
    }

    fn row(&self, p: &[Pulse], rows: &mut Vec<Bits>) {
        let mut b = Vec::new();
        match *self {
            Slice::Pcm { bit, reset, .. } => {
                for q in p {
                    let n = (q.us / bit).round().min(400.0) as usize;
                    b.extend(std::iter::repeat_n(q.on, n));
                }
                // the last bits may be zeros: they look like the silence
                b.extend(std::iter::repeat_n(false, (reset / bit).min(24.0) as usize));
            }
            Slice::Manchester { half, .. } => {
                b.push(false);
                let mut since = 0.0;
                // the first pulse may be "off" in FSK: the bits start at the first change to "on"
                for q in p.iter().skip_while(|q| !q.on) {
                    since += q.us;
                    if since > 1.5 * half {
                        // at the end of this pulse the level changes in the middle of a bit
                        b.push(q.on);
                        since = 0.0;
                    }
                }
            }
            Slice::Pwm { one, zero, sync, .. } => {
                for q in p.iter().filter(|q| q.on) {
                    let near = |x: f32| (q.us / x).ln().abs();
                    let (a, z, s) = (near(one), near(zero), if sync > 0.0 { near(sync) } else { f32::MAX });
                    let best = a.min(z).min(s);
                    if best > 0.55 {
                        // no pulse of this format
                        rows.push(Bits(std::mem::take(&mut b)));
                    } else if best == s {
                        rows.push(Bits(std::mem::take(&mut b)));
                    } else {
                        b.push(best == a);
                    }
                }
            }
            Slice::Ppm { zero, one, .. } => {
                // the last pulse has no "off" time: that is the silence
                let last = p.iter().rposition(|q| q.on).unwrap_or(0);
                let mut on = (f32::MAX, 0f32);
                let mut done = |b: &mut Vec<bool>, on: &mut (f32, f32)| {
                    let b = std::mem::take(b);
                    // The "on" pulses are all alike. If not, this is another way of sending.
                    if on.1 < 2.4 * on.0 {
                        rows.push(Bits(b));
                    }
                    *on = (f32::MAX, 0.0);
                };
                for q in &p[..last.max(1).min(p.len())] {
                    if q.on {
                        on = (on.0.min(q.us), on.1.max(q.us));
                    } else if q.us < 0.6 * zero || q.us > 1.5 * one {
                        // belongs to a preamble
                        done(&mut b, &mut on);
                    } else {
                        b.push((q.us - one).abs() < (q.us - zero).abs());
                    }
                }
                done(&mut b, &mut on);
                return;
            }
        }
        rows.push(Bits(b));
    }
}

/// CRC with 8 bits, highest bit first.
pub fn crc8(b: &[u8], poly: u8, start: u8) -> u8 {
    crate::remote::protocols::crc8(b, poly, start)
}
/// CRC with 8 bits, lowest bit first.
pub fn crc8_low(b: &[u8], poly: u8, start: u8) -> u8 {
    b.iter().fold(start, |crc, b| (0..8).fold(crc ^ b, |c, _| if c & 1 != 0 { c >> 1 ^ poly } else { c >> 1 }))
}
/// CRC with 16 bits, highest bit first.
pub fn crc16(b: &[u8], poly: u16, start: u16) -> u16 {
    b.iter().fold(start, |crc, &b| (0..8).fold(crc ^ (b as u16) << 8, |c, _| if c & 0x8000 != 0 { c << 1 ^ poly } else { c << 1 }))
}
/// CRC with 7 bits, highest bit first, over whole bytes.
pub fn crc7(b: &[u8], poly: u8, start: u8) -> u8 {
    b.iter().fold(start << 1, |crc, b| (0..8).fold(crc ^ b, |c, _| if c & 0x80 != 0 { c << 1 ^ poly << 1 } else { c << 1 })) >> 1
}
/// CRC with 4 bits over whole bytes; the result is in the lower half.
pub fn crc4(b: &[u8], poly: u8, start: u8) -> u8 {
    b.iter().fold(start << 4, |crc, b| (0..8).fold(crc ^ b, |c, _| if c & 0x80 != 0 { c << 1 ^ poly << 4 } else { c << 1 })) >> 4
}
pub fn sum(b: &[u8]) -> u32 {
    b.iter().map(|&x| x as u32).sum()
}
pub fn xor(b: &[u8]) -> u8 {
    b.iter().fold(0, |x, y| x ^ y)
}
/// Both halves of each byte, added up.
pub fn nibbles(b: &[u8]) -> u32 {
    b.iter().map(|x| (x >> 4) as u32 + (x & 15) as u32).sum()
}
/// A digest: a key is shifted for every bit, and added (XOR) where the bit is 1. `gen` is the feedback.
/// Highest bit first, key shifted right.
pub fn lfsr8(b: &[u8], generator: u8, mut key: u8) -> u8 {
    let mut s = 0;
    for &x in b {
        for k in (0..8).rev() {
            if x >> k & 1 == 1 {
                s ^= key;
            }
            key = if key & 1 == 1 { key >> 1 ^ generator } else { key >> 1 };
        }
    }
    s
}
/// The same from the last byte to the first.
pub fn lfsr8_back(b: &[u8], generator: u8, key: u8) -> u8 {
    lfsr8(&b.iter().rev().copied().collect::<Vec<_>>(), generator, key)
}
/// From the last bit to the first, key shifted left.
pub fn lfsr8_mirrored(b: &[u8], generator: u8, mut key: u8) -> u8 {
    let mut s = 0;
    for x in b.iter().rev() {
        for k in 0..8 {
            if x >> k & 1 == 1 {
                s ^= key;
            }
            key = if key & 0x80 != 0 { key << 1 ^ generator } else { key << 1 };
        }
    }
    s
}
/// [`lfsr8`] for 16 bits.
pub fn lfsr16(b: &[u8], generator: u16, mut key: u16) -> u16 {
    let mut s = 0;
    for &x in b {
        for k in (0..8).rev() {
            if x >> k & 1 == 1 {
                s ^= key;
            }
            key = if key & 1 == 1 { key >> 1 ^ generator } else { key >> 1 };
        }
    }
    s
}
/// Binary coded decimal: every four bits are one digit. None if one is above 9.
pub fn bcd(x: u64, digits: u32) -> Option<f32> {
    (0..digits).rev().try_fold(0.0, |n, k| {
        let d = x >> (4 * k) & 15;
        (d < 10).then_some(n * 10.0 + d as f32)
    })
}
/// The lowest `n` bits of `x` as a number with a sign.
pub fn signed(x: u64, n: u32) -> i32 {
    ((x << (64 - n)) as i64 >> (64 - n)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(s: &str) -> Bits {
        Bits(s.bytes().filter(|b| *b != b' ').map(|b| b == b'1').collect())
    }

    #[test]
    fn checksums() {
        // published check values for the text "123456789"
        let t = b"123456789";
        assert_eq!(crc8(t, 0x07, 0), 0xF4);
        assert_eq!(crc8_low(t, 0x8C, 0), 0xA1);
        assert_eq!(crc16(t, 0x1021, 0), 0x31C3);
        assert_eq!(crc16(t, 0x8005, 0), 0xFEE8);
        assert_eq!(crc7(t, 0x09, 0), 0x75);
        assert_eq!((sum(&[200, 100]), xor(&[3, 5]), nibbles(&[0x12, 0xF0])), (300, 6, 18));
        // appended to its data, a CRC gives 0
        assert_eq!(crc4(&[0xA5, 0x30, crc4(&[0xA5, 0x30], 3, 0) << 4], 3, 0), 0);
    }

    #[test]
    fn numbers() {
        assert_eq!((bcd(0x129, 3), bcd(0x1A0, 3)), (Some(129.0), None));
        assert_eq!((signed(0xFFF, 12), signed(0x7FF, 12), signed(0x80, 8)), (-1, 2047, -128));
        let b = bits("1010 0101 1100");
        assert_eq!((b.number(4, 8), b.number(4, 9), b.bytes(0, 1), b.all_bytes()), (Some(0x5C), None, Some(vec![0xA5]), vec![0xA5, 0xC0]));
        assert_eq!(b.find(&[0xA0], 3), [3, 8]);
    }

    #[test]
    fn manchester_codes() {
        assert_eq!(bits("01 10 10 01 11 01").manchester(0), bits("1001"));
        // 1: no change in the middle; every bit starts with a change
        assert_eq!(bits("00 11 01 00 10 1").differential(0), bits("11 010").0.into_iter().take(5).collect::<Vec<_>>().into());
    }

    impl From<Vec<bool>> for Bits {
        fn from(v: Vec<bool>) -> Self {
            Bits(v)
        }
    }
}
