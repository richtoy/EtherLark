//! Our own tests: for every type a sender, written from the description of the format and not from the decoder,
//! with checksums worked out in another way. All numbers are invented.

use super::*;
use crate::remote::pulse::Pulse;

// ---- building messages ----

/// A message as bits.
#[derive(Clone, Debug, PartialEq)]
struct M(Vec<bool>);

fn m() -> M {
    M(Vec::new())
}
/// `hex("A5 0")` is 1010 0101 0000
fn hex(s: &str) -> M {
    s.chars().filter_map(|c| c.to_digit(16)).fold(m(), |m, d| m.n(d as i64, 4))
}

impl M {
    /// `w` bits of `v`, highest first
    fn n(mut self, v: i64, w: usize) -> M {
        self.0.extend((0..w).rev().map(|k| v >> k.min(63) & 1 == 1));
        self
    }
    /// `w` bits that say nothing. Without zeros in a row: a receiver would lose count.
    fn fill(mut self, w: usize) -> M {
        self.0.extend((0..w).map(|k| k % 2 == 1));
        self
    }
    /// `w` bits of `v`, lowest first
    fn r(mut self, v: i64, w: usize) -> M {
        self.0.extend((0..w).map(|k| v >> k & 1 == 1));
        self
    }
    fn b(self, bytes: &[u8]) -> M {
        bytes.iter().fold(self, |m, b| m.n(*b as i64, 8))
    }
    fn and(mut self, o: &M) -> M {
        self.0.extend(&o.0);
        self
    }
    fn not(&self) -> M {
        M(self.0.iter().map(|b| !b).collect())
    }
    /// value of the bits `from..from + w`
    fn at(&self, from: usize, w: usize) -> i64 {
        self.0[from..from + w].iter().fold(0, |x, b| x * 2 + *b as i64)
    }
    fn bytes(&self) -> Vec<u8> {
        (0..self.0.len() / 8).map(|k| self.at(8 * k, 8) as u8).collect()
    }
    /// sum of all pieces of `w` bits
    fn sum(&self, w: usize) -> i64 {
        (0..self.0.len() / w).map(|k| self.at(k * w, w)).sum()
    }
    fn xor(&self, w: usize) -> i64 {
        (0..self.0.len() / w).fold(0, |x, k| x ^ self.at(k * w, w))
    }
    /// CRC as a long division on paper: the start value goes on top of the first bits, zeros behind the last one,
    /// and what is left is the rest.
    fn crc(&self, w: usize, poly: i64, start: i64) -> i64 {
        let mut x = self.0.clone();
        x.extend(vec![false; w]);
        for k in 0..w {
            x[k] ^= start >> (w - 1 - k) & 1 == 1;
        }
        for k in 0..self.0.len() {
            if x[k] {
                for j in 0..w {
                    x[k + 1 + j] ^= poly >> (w - 1 - j) & 1 == 1;
                }
            }
        }
        M(x[self.0.len()..].to_vec()).at(0, w)
    }
    /// `self` and its CRC-8
    fn with_crc(self, poly: i64, start: i64) -> M {
        let c = self.crc(8, poly, start);
        self.n(c, 8)
    }
    fn with_sum(self) -> M {
        let c = self.sum(8);
        self.n(c, 8)
    }
    fn with_xor(self) -> M {
        let c = self.xor(8);
        self.n(c, 8)
    }
    /// The digest of LaCrosse and others: the xor of the keys at all ones. The keys come from the last one backwards or
    /// from the first one on.
    fn digest(&self, w: u32, generator: u32, key: u32) -> i64 {
        let keys = std::iter::successors(Some(key), |k| Some(k >> 1 ^ if k & 1 == 1 { generator } else { 0 }));
        self.0.iter().zip(keys).filter(|(b, _)| **b).fold(0, |x, (_, k)| x ^ (k & ((1u64 << w) - 1) as u32)) as i64
    }
    /// The same with the last bit first and the key shifted to the left.
    fn digest_mirrored(&self, generator: u8, key: u8) -> i64 {
        let keys = std::iter::successors(Some(key), |k| Some(k << 1 ^ if k & 0x80 != 0 { generator } else { 0 }));
        self.0.iter().rev().zip(keys).filter(|(b, _)| **b).fold(0, |x, (_, k)| x ^ k) as i64
    }
    /// Every byte with its lowest bit first
    fn low_first(&self) -> M {
        M(self.0.chunks(8).flat_map(|c| c.iter().rev().copied()).collect())
    }
    /// 1 becomes 01, 0 becomes 10
    fn code(&self) -> M {
        M(self.0.iter().flat_map(|b| [!b, *b]).collect())
    }
    /// Every bit begins with a change; a 0 has another one halfway. `level`: what was there before.
    fn turns(&self, mut level: bool) -> M {
        let mut out = Vec::new();
        for b in &self.0 {
            level = !level;
            out.push(level);
            level ^= !b;
            out.push(level);
        }
        M(out)
    }
}

/// Decimal digits as nibbles: `dec(213)` is 0x213
fn dec(x: i64) -> i64 {
    i64::from_str_radix(&x.to_string(), 16).unwrap()
}
/// °C in tenths to °F in tenths
fn fahrenheit(tenths: i64) -> i64 {
    tenths * 9 / 5 + 320
}

// ---- sending them ----

/// Pulses as (on, µs)
pub type P = Vec<(bool, f32)>;

/// One level per bit
fn nrz(bits: &M, us: f32) -> P {
    let mut out: P = Vec::new();
    for b in &bits.0 {
        match out.last_mut() {
            Some(l) if l.0 == *b => l.1 += us,
            _ => out.push((*b, us)),
        }
    }
    out
}
/// 1 is on-off, 0 is off-on; `half` is the length of each
fn manchester(bits: &M, half: f32) -> P {
    nrz(&bits.not().code(), half)
}
/// The length of the pause tells the bit. One more pulse ends the row.
fn pauses(rows: &[M], on: f32, zero: f32, one: f32, gap: f32) -> P {
    let mut out = Vec::new();
    for r in rows {
        for b in &r.0 {
            out.extend([(true, on), (false, if *b { one } else { zero })]);
        }
        out.extend([(true, on), (false, gap)]);
    }
    out
}
/// The length of the pulse tells the bit: (on, off) for each. `start`: pulses before each row.
fn lengths(rows: &[M], start: &[(f32, f32)], one: (f32, f32), zero: (f32, f32), gap: f32) -> P {
    let mut out = Vec::new();
    for r in rows {
        for (on, off) in start.iter().copied().chain(r.0.iter().map(|b| if *b { one } else { zero })) {
            out.extend([(true, on), (false, off)]);
        }
        out.last_mut().unwrap().1 = gap;
    }
    out
}
/// The same row `n` times
fn times(n: usize, r: M) -> Vec<M> {
    vec![r; n]
}

/// Simple random numbers, -1 to 1
struct Dice(u32);
impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / 8_388_608.0 - 1.0
    }
}

/// As a receiver sees it: every edge a little early or late, and the clock of the sender 1 % too slow.
fn train(p: P, fsk: bool) -> Train {
    let short = p.iter().map(|p| p.1).fold(f32::MAX, f32::min);
    let mut dice = Dice(7);
    let mut t = 0.0f64;
    let mut edges = vec![0.0f64];
    for (_, us) in &p {
        t += *us as f64 * 1.01;
        edges.push(t + (dice.roll() * 0.12 * short) as f64);
    }
    let pulses = p.iter().zip(edges.windows(2)).map(|((on, _), e)| Pulse { on: *on, us: (e[1] - e[0]) as f32, at: e[0] * 1e-6 }).collect();
    Train { freq: 0.0, fsk, pulses, level_db: -10.0 }
}

/// A reading in a few words
fn say(r: &Reading) -> String {
    let mut s = Vec::new();
    let mut add = |x: Option<String>| s.extend(x);
    add(r.id.map(|x| format!("#{x:X}")));
    add(r.channel.map(|x| format!("ch{x}")));
    add(r.temperature.map(|x| format!("{x:.1}C")));
    add(r.humidity.map(|x| format!("{x:.0}%")));
    add(r.wind.map(|x| format!("wind {x:.1}")));
    add(r.gust.map(|x| format!("gust {x:.1}")));
    add(r.direction.map(|x| format!("from {x:.0}")));
    add(r.rain.map(|x| format!("rain {x:.1}")));
    add(r.air_hpa.map(|x| format!("{x:.0}hPa")));
    add(r.uv.map(|x| format!("uv {x:.1}")));
    add(r.lux.map(|x| format!("{x:.0}lux")));
    add(r.tyre_kpa.map(|x| format!("{x:.0}kPa")));
    add(r.battery_low.map(|x| if x { "low" } else { "ok" }.to_string()));
    add((!r.note.is_empty()).then(|| format!("({})", r.note)));
    s.join(" ")
}

const OOK: bool = false;
const FSK: bool = true;

/// Checks a list of messages: name, modulation, pulses, what must come out. All mistakes in one go.
fn check(all: Vec<(&str, bool, P, &str)>) -> Vec<String> {
    let mut wrong = String::new();
    let mut names = Vec::new();
    for (name, fsk, p, want) in all {
        let hits = decode(&train(p, fsk));
        let got: Vec<String> = hits.iter().map(|h| format!("{}: {}", h.name, say(&h.reading))).collect();
        if got.first() != Some(&format!("{name}: {want}")) {
            wrong += &format!("\nwant {name}: {want}\n got {got:?}");
        }
        names.push(name.to_string());
    }
    assert!(wrong.is_empty(), "{wrong}");
    names
}

// ---- tyres ----

/// The usual start: a long run of 0101… that ends in ..01
const RUN: &str = "AAAA AAAA AAAA AAA9";

/// FSK behind the usual start
fn usual(data: &M) -> P {
    nrz(&hex(RUN).and(&data.code()), 52.0)
}
fn after(start: &str, coded: &M) -> M {
    hex(start).and(coded)
}
/// Finds the bits that make `right` true. Only for checks that aren't a formula but a condition.
fn choose(w: usize, right: impl Fn(i64) -> bool) -> i64 {
    (0..1 << w).find(|v| right(*v)).expect("one value fits")
}
/// The check of two Schrader types: all pairs of bits add up to 1, modulo 4.
fn pairs(m: &M) -> bool {
    m.sum(2) % 4 == 1
}

/// All of these have 220 kPa (32 psi, 2.2 bar) as near as their steps allow, and 21 °C.
#[test]
fn tyre_sensors() {
    let zeros = || m().n(0, 3);
    let trw = |b8: i64| m().n(1, 16).n(0x5C, 8).n(0x3141592, 32).n(0x20, 8).n(80, 8).n(71, 8).n(b8, 8);
    let trw = |b8| M(trw(b8).0[16..].to_vec()).with_crc(0x07, 0);
    let vdo = |id, p| m().n(0x42, 8).and(&m().n(id, 32).n(0x11, 8).n(p, 8).n(71, 8).n(0x35, 8).with_xor());
    let valve = {
        let key = 0x9Ai64;
        let plus = |x: i64| (x + key) & 0x7F;
        let less = |x: i64| (x - key) & 0x7F;
        // number 0xA5B6C7: 1 0 1, then 3 × 7 bits
        let id = 0xA5_B6C7i64;
        let top = |k: i64| (id >> k & 1) << 7;
        m().n(key, 8).n(plus(0), 8).n(less(106 - 21), 8).n(plus(id >> 14 & 0x7F), 8).n(top(23) | less(id >> 7 & 0x7F), 8).n(top(22) | plus(id & 0x7F), 8).n(top(21) | less(127 - 44), 8).n(key ^ 0x80, 8)
    };
    let names = check(vec![
        ("Schrader GG4", OOK, manchester(&zeros().and(&m().n(0xF07, 12).n(0x314_159A, 28).n(88, 8).n(71, 8).with_crc(0x07, 0xF0)), 120.0), "#314159A 21.0C 220kPa"),
        (
            "Schrader EG53MA4 / GM",
            OOK,
            manchester(&m().n(0, 24).and(&m().n(0x4C9F_40, 24).n(0x1234_5678, 32).n(80, 8).n(81, 8).with_sum()), 122.0),
            "#12345678 21.0C 220kPa ok",
        ),
        ("Schrader SMD3MA4", OOK, {
            // the 1 in front belongs to the pattern
            let d = |c| m().n(1, 1).n(7, 3).n(0x31_4159, 24).n(160, 8).n(c, 2);
            let d = d(choose(2, |c| pairs(&d(c))));
            nrz(&hex("5555").n(0x1557, 14).and(&d.not().code()), 120.0)
        }, "#314159 221kPa (driving; if the sensor is a NIS315G3 (Nissan, Infiniti): 2.76 bar)"),
        ("Schrader BMW MRXBC5A4", OOK, {
            let d = |c| m().n(0x31_4159, 24).n(220, 9).n(c, 2);
            // weights 3 and 2 in turns
            let right = |c| (d(c).0.iter().enumerate().map(|(k, b)| *b as i64 * (3 - k as i64 % 2)).sum::<i64>() + 3) % 4 == c;
            manchester(&hex("7FFF").n(2, 3).and(&d(choose(2, right))).n(71, 7), 123.0)
        }, "#314159 21.0C 220kPa"),
        ("Schrader RDC3", OOK, manchester(&m().n(0x0FFF, 13).and(&m().n(0x15, 6).n(0x31_4159, 24).n(440, 10).n(71, 8).with_crc(0x07, 0xE0)), 122.0), "#314159 21.0C 220kPa"),
        ("Schrader FSK", FSK, usual(&m().n(0x3141_5926, 32).n(128, 9).n(0x21, 7).n(76, 8).n(0x0E, 8).with_sum()), "#31415926 21.0C 221kPa (driving)"),
        ("Steelmate", FSK, manchester(&m().n(0, 16).and(&m().n(1, 8).n(0x3141, 16).n(70, 8).n(71, 8).n(90, 8).with_sum().low_first().not()), 50.0), "#3141 21.0C 219kPa (battery 3.00 V)"),
        ("VDO TG1C", FSK, usual(&m().n(0x3141_5926, 32).n(0x11, 8).n(160, 8).n(71, 8).n(0x64, 8).with_xor()), "#31415926 21.0C 221kPa"),
        ("EGQ Q85", FSK, {
            let d = m().n(0x3141_5926, 32).n(0x11, 8).n(73, 8).n(76, 8).n(0x64, 8).with_xor().n(0x05, 8);
            let c = d.crc(16, 0x1021, 0xFFFF);
            usual(&d.n(c & 255, 8).n(c >> 8, 8))
        }, "#31415926 21.0C 219kPa"),
        ("Airpuxem", FSK, usual(&m().n(5, 4).and(&m().n(0x3141_5926, 32).n(0x82, 8).n(64, 8).n(21, 8).n(150, 8).with_crc(0x2F, 0xAA))), "#31415926 21.0C 220kPa (position 2, battery 3.0 V)"),
        ("AVE", FSK, nrz(&after("CCCC CCCC CCCD", &m().n(0x3141_5926, 32).n(140, 8).n(71, 8).n(0x38, 8).with_crc(0x31, 0xFF).turns(true)), 100.0), "#31415926 21.0C 219kPa low"),
        ("BMW Gen 4/5", FSK, nrz(&after("AAAA AAAA AA59", &m().n(3, 8).n(0x3141_5926, 32).n(90, 8).n(73, 8).n(0x1234, 16).n(90, 8).with_crc(0x2F, 0xAA).not().code()), 25.0), "#31415926 21.0C 220kPa (made by HUF, should be 2.2 bar)"),
        ("BMW Gen 4/5", FSK, nrz(&after("AAAA AAAA AA59", &m().n(0x88, 8).n(0x3141_5926, 32).n(90, 8).n(73, 8).with_crc(0x2F, 0xAA).not().code()), 25.0), "#31415926 21.0C 220kPa (pressure changes quickly (Audi))"),
        ("BMW Gen 2/3", FSK, {
            let d = m().n(0x3141_5926, 32).n(131, 8).n(61, 8).n(0x1234, 16);
            let c = d.crc(16, 0x1021, 0);
            nrz(&after("CCCC CCCD", &d.n(c, 16).turns(true)), 52.0)
        }, "#31415926 21.0C 220kPa"),
        ("BMW Gen 2/3", FSK, {
            let d = m().n(0x3141_5926, 32).n(131, 8).n(61, 8).n(0x12_3456, 24);
            let c = d.crc(16, 0x1021, 0);
            nrz(&after("CCCC CCCD", &d.n(c, 16).turns(true)), 52.0)
        }, "#31415926 21.0C 220kPa"),
        ("Careud", FSK, {
            let k = 0x6D;
            let d = m().n(0x31 ^ k, 8).n(0x41 ^ k, 8).n(76 ^ k, 8).n(141 ^ k, 8).n(k, 8);
            let c = d.crc(16, 0x8005, 0);
            nrz(&after("5555 5555 5696 A5AA", &d.n(c, 16).not().code()), 52.0)
        }, "#3141 21.0C 219kPa"),
        ("Careud", FSK, {
            let k = 0x6D;
            let d = m().n(0x3141, 16).n(0x59 ^ k, 8).n(0x26 ^ k, 8).n(76 ^ k, 8).n(180 ^ k, 8).n(k, 8);
            let c = d.crc(16, 0x8005, 0);
            nrz(&after("5555 5555 5696 A5AA", &d.n(c, 16).not().code()), 52.0)
        }, "#31415926 21.0C (truck; pressure value 180 (scale not known))"),
        ("VDO Citroën", FSK, usual(&vdo(0x3141_5926, 161)), "#31415926 21.0C 220kPa"),
        ("Continental Jeep", FSK, usual(&vdo(0x3141_5926, 81)), "#31415926 21.0C 221kPa"),
        ("EezTire", OOK, {
            let d = m().n(0x31_4159, 24).n(88, 8).n(71, 8).n(0x90, 8).n(0, 8);
            // the sum, but with the highest bit set if it needs more than 8
            let s = d.0.chunks(8).map(|c| M(c.to_vec()).at(0, 8)).sum::<i64>();
            nrz(&m().n(0, 16).n(if s > 255 { s | 0x80 } else { s } & 255, 8).and(&d).code(), 50.0)
        }, "#314159 21.0C 220kPa low (leaks quickly)"),
        ("TRW GQ4-44T", FSK, nrz(&after("5555 5555 7155", &m().n(160, 8).n(71, 8).n(0x3141_5926, 32).n(2, 8).with_crc(0x07, 0).code()), 49.0), "#31415926 21.0C 220kPa low"),
        ("VDO Ford", FSK, usual(&m().n(0x3141_5926, 32).n(128, 8).n(77, 8).n(0x44, 8).with_sum()), "#31415926 21.0C 221kPa (driving)"),
        ("Gear Hive", OOK, {
            let plain = [0x27, 0x31, 0x41, 0x59, 0x26, 150 + 60, 21 + 107, 0x90, 0x11u8];
            let mixed = plain.iter().scan(0x53u8, |last, x| Some(std::mem::replace(last, *last ^ x) ^ x)).collect::<Vec<_>>();
            manchester(&hex("0000 9653").b(&mixed), 120.0)
        }, "#31415926 21.0C 222kPa"),
        ("TRW Honda", FSK, nrz(&hex("5555 5555 5").n(0xDAE354 >> 1, 23).and(&m().n(160, 8).n(71, 8).n(0x3141_5926, 32).n(1, 8).with_crc(0x07, 0).code()), 50.0), "#31415926 21.0C 221kPa"),
        ("VDO Hyundai", FSK, usual(&m().n(0x42, 8).n(0x3141_5926, 32).n(0x11, 8).n(160, 8).n(71, 8).n(0x35, 8).with_crc(0x07, 0xAA)), "#31415926 21.0C 220kPa"),
        ("SP372", OOK, nrz(&after("AAAA AAAA AAAA", &m().b(&[0x5C, 0x3C, 103, 0xA1, 0x5A, 100, 85, 0x5C]).not().code()), 50.0), "#FB 21.0C 220kPa"),
        ("Jansite TY02S", FSK, usual(&m().n(0x314_1592, 28).n(3, 4).n(130, 8).n(71, 8).n(0x11, 8)), "#3141592 21.0C 221kPa (no checksum: may be another type)"),
        ("Jansite Solar", FSK, {
            let d = m().n(0x31_4159, 24).n(0x11, 8).n(76, 8).n(138, 8).n(0x42, 8);
            let c = d.crc(16, 0x8005, 0);
            nrz(&after("AAAA", &hex("DD33").and(&d).n(c, 16).not().code()), 51.0)
        }, "#314159 21.0C 221kPa"),
        ("Jansite TY588", FSK, nrz(&after("5555 99AA 5A6A 9AA", &m().b(&[0x5C, 0x3C, 70, 0x11, 0x1F, 90, 88, 0x5C]).code()), 51.0), "21.0C 220kPa"),
        ("TRW Kia", FSK, {
            let d = m().n(3, 4).n(160, 8).n(71, 8).n(0x3141_5926, 32).n(0x9A5, 12);
            let c = d.crc(8, 0x07, 0x76);
            nrz(&after("5555 5555 ED71", &d.n(c >> 3, 5).code()), 50.0)
        }, "#31415926 21.0C 221kPa"),
        ("Mercedes Sprinter", FSK, manchester(&m().n(2, 16).and(&m().n(0xA3, 8).n(0x3141_5926, 32).n(88, 8).n(72, 8).n(0x1234, 16).with_crc(0x2F, 0xAA)), 25.0), "#31415926 21.0C 221kPa (driving)"),
        ("Nissan", FSK, {
            let d = |c| m().n(5, 3).n(0x31_4159, 24).n(140, 8).n(c, 2);
            let d = d(choose(2, |c| pairs(&m().n(1, 1).and(&d(c)))));
            nrz(&hex("F555 555 5E").and(&d.not().code()), 117.0)
        }, "#314159 221kPa"),
        ("Pacific PMV-107J", FSK, {
            // the CRC counts six zeros in front that aren't sent
            let d = m().n(0, 6).n(0x314_1592, 28).n(0x20, 6).n(129, 8).n(!129 & 255, 8).n(61, 8).with_crc(0x13, 0);
            nrz(&m().n(0x3E, 6).and(&M(d.0[6..].to_vec()).turns(false)), 100.0)
        }, "#3141592 21.0C 221kPa low"),
        ("Pacific PMV-C210", FSK, {
            let d = m().n(0x3141_5926, 32).n(1, 1).n(156, 8).n(61, 8).n(0, 7).n(!156 & 255, 8).with_crc(0x07, 0x80);
            // the last of the ones is where the first bit begins
            nrz(&m().n(0xA9E >> 1, 11).and(&d.turns(true)), 52.0)
        }, "#31415926 21.0C 221kPa"),
        ("Porsche", FSK, {
            let d = m().n(0x3141_5926, 32).n(128, 8).n(61, 8).n(0x1234, 16);
            let c = d.crc(16, 0x1021, 0xFFFF);
            nrz(&hex("3333 3333 2").and(&d.n(c, 16).turns(false)), 52.0)
        }, "#31415926 21.0C 220kPa"),
        ("Renault", FSK, usual(&m().n(0x35, 6).n(293, 10).n(51, 8).n(0x59_4131, 24).n(0x1234, 16).with_crc(0x07, 0)), "#314159 21.0C 220kPa"),
        ("Renault 0435R", FSK, usual(&{
            let d = |x| m().n(0x31_4159, 24).n(0xD0, 8).n(165, 8).n(71, 8).n(30, 8).n(x, 8).n(0x85, 8);
            d(d(0).xor(8))
        }), "#314159 21.0C 220kPa (driving)"),
        ("Sefis M3", FSK, {
            // pressure 220 × 102.4 + 3584: page 3, which is written as 2
            let p = 26_112;
            let d = m().n(0x1207, 16).n(0x07, 8).n(0x33, 8).n(2, 3).n(p & 0x1FFF, 13).n(0x42, 8);
            let c = d.crc(16, 0x1021, 0);
            nrz(&after("5555 5555 6699 96A6", &d.n(c, 16).not().code()), 52.0)
        }, "21.0C 220kPa"),
        ("SmarTire", OOK, {
            let d = m().n(128, 8).n(0, 2).n(0x31_4159, 22).n(1, 1).n(0x15, 7);
            let c = d.crc(7, 0x45, 0x6F);
            nrz(&hex("AAAA AAAA 32B4").and(&d.n(c, 7).turns(false)), 167.0)
        }, "#314159 220kPa (is being inflated)"),
        ("Truck Solar", FSK, usual(&m().n(6, 4).and(&m().n(0x3141_5926, 32).n(7, 8).n(1, 4).n(820, 12).n(21, 8).with_xor())), "#31415926 21.0C 820kPa ok (wheel 7)"),
        ("TRW GQ4-70T", OOK, manchester(&m().n(1, 16).and(&trw(0x0E)), 52.0), "#3141592 21.0C 221kPa (standing still)"),
        ("TRW GQ4-70T", FSK, manchester(&hex("7FFF").and(&trw(0x4E)), 52.0), "#3141592 21.0C 221kPa (driving)"),
        ("TyreGuard 400", OOK, manchester(&zeros().and(&hex("FD5F D5F").n(0x314_1592, 28).n(220, 8).n(61, 8).n(1, 8).with_crc(0x31, 0xDD)), 100.0), "#3141592 21.0C 220kPa (leaks)"),
        ("Valve cap solar", OOK, {
            let mut p = nrz(&after("AAAA AAAA", &valve.not().code()), 111.0);
            p.push((false, 2500.0));
            // the last pulse may be a pause already
            [p.clone(), p].concat()
        }, "#A5B6C7 21.0C 220kPa"),
        ("Zeepin C240", OOK, {
            let k = 0x37i64;
            let d = [k, k, 71 - k, 0x31 + k, 0x41 - k, 0x59 + k, 143 - k, k];
            let d = d.iter().fold(m(), |m, x| m.n(x & 255, 8));
            nrz(&after("FFFF AAAA AAAA", &d.code()), 54.0)
        }, "#314159 21.0C 220kPa"),
    ]);
    everything(tyres::DEVICES, names);
}

/// Every type in the list has been tested.
fn everything(devices: &[Device], names: Vec<String>) {
    let left: Vec<_> = devices.iter().map(|d| d.name).filter(|n| !names.iter().any(|x| x == n)).collect();
    assert!(left.is_empty(), "no test for {left:?}");
}

// ---- weather, on-off keyed ----

/// Rows with a pulse of 0.5 ms and 1 or 2 ms between
fn short(n: usize, r: M) -> P {
    pauses(&times(n, r), 500.0, 1000.0, 2000.0, 4000.0)
}
/// The same, 2 or 4 ms
fn long(n: usize, r: M) -> P {
    pauses(&times(n, r), 500.0, 2000.0, 4000.0, 9000.0)
}
/// 0.25 or 0.5 ms on, after four pulses of 0.75 ms
fn fast(n: usize, r: M) -> P {
    lengths(&times(n, r), &[(750.0, 750.0); 4], (500.0, 250.0), (250.0, 500.0), 1500.0)
}
/// Fine Offset
fn fine(r: M) -> P {
    lengths(&[r.clone(), r], &[], (500.0, 1000.0), (1500.0, 1000.0), 30_000.0)
}
impl M {
    /// Sum of the nibbles when each has its lowest bit first
    fn sum_low(&self) -> i64 {
        self.0.chunks(4).map(|c| c.iter().rev().fold(0, |x, b| x * 2 + *b as i64)).sum()
    }
    /// Is the number of ones among the bits `from..`, every `step`-th, odd?
    fn odd(&self, from: usize, step: usize) -> i64 {
        (self.0.iter().skip(from).step_by(step).filter(|b| **b).count() % 2) as i64
    }
    /// Last byte first
    fn back(&self) -> M {
        self.bytes().iter().rev().fold(m(), |x, b| x.n(*b as i64, 8))
    }
}

/// Alecto V1: everything lowest bit first
fn alecto(rest: M, add: i64) -> P {
    let d = m().r(0x5B, 8).and(&rest);
    let s = d.sum_low();
    long(4, d.r(if add == 7 { s + 7 } else { 15 - s }, 4))
}
/// Oregon version 3: nibbles, lowest bit first, sum behind `n[..end]`
fn oregon(nibbles: &[i64], end: usize) -> M {
    let mut n = nibbles.to_vec();
    n.resize(end, 0);
    let s: i64 = n.iter().sum();
    n.extend([s & 15, s >> 4, 0, 0]);
    n.iter().fold(m(), |m, x| m.r(*x, 4))
}
fn oregon3(nibbles: &[i64], end: usize) -> P {
    manchester(&m().n(0, 24).r(0xA, 4).and(&oregon(nibbles, end)), 480.0)
}
fn oregon2(nibbles: &[i64], end: usize) -> P {
    manchester(&m().n(0xFFFF, 16).r(0xA, 4).and(&oregon(nibbles, end)).code(), 480.0)
}
/// LaCrosse TX3: kind, three digits
fn lacrosse(kind: i64, digits: i64) -> P {
    let id = 0x5Bi64;
    let odd = (digits.count_ones() % 2) as i64;
    let d = hex("0A").n(kind, 4).n(id, 7).n(odd, 1).n(digits, 12).n(digits >> 4, 8);
    let s = d.sum(4);
    lengths(&times(2, d.n(s, 4)), &[], (550.0, 1000.0), (1400.0, 1000.0), 5000.0)
}
/// LaCrosse WS-2310 (model 9) and WS-3600 (model 6)
fn lacrosse_ws(model: i64, gust: i64, kind: i64, v: i64) -> P {
    let tail = m().n(0x15, 8).n(v, 12);
    // from the last bit before the value on, together with the parity bit: odd
    let even = 1 - M(tail.0[7..].to_vec()).odd(0, 1);
    let d = m().n(model, 8).n(gust, 1).n(even, 1).n(kind, 2).n(0x5B, 8).and(&tail).n(!(v >> 4), 8);
    let s = d.sum(4);
    lengths(&[d.n(s, 4)], &[], (368.0, 1000.0), (1464.0, 1000.0), 5000.0)
}
/// LaCrosse WS7000: nibbles, each followed by a 1
fn ws7000(body: &[i64]) -> P {
    let x = body.iter().fold(0, |x, n| x ^ n);
    let s = body.iter().sum::<i64>() + x + 5;
    let d = body.iter().chain(&[x, s]).fold(m().n(1, 11), |m, n| m.r(*n, 4).n(1, 1));
    lengths(&[d], &[], (400.0, 800.0), (800.0, 400.0), 5000.0)
}
/// Hideki: bytes with a parity bit; the last two are xor and CRC
fn hideki(b: &[i64]) -> P {
    let d = b.iter().fold(m(), |m, x| m.r(*x, 8)).with_xor().with_crc(0x07, 0);
    let mut out = m().n(0, 6).n(0xF2, 8);
    for c in d.0.chunks(8) {
        let c = M(c.to_vec());
        out = out.and(&c).n(c.odd(0, 1), 1);
    }
    nrz(&out.turns(false), 500.0)
}
/// LaCrosse TX22: temperature, humidity, rain, wind, gust
fn tx22() -> M {
    hex("AAAA AAAA 2DD4").and(&m().n(0x5B, 8).n(0xC5, 8).n(dec(615), 16).n(0x1000 | dec(45), 16).n(0x2000 | 24, 16).n(0x3A00 | 122, 16).n(0x4000 | 184, 16).with_crc(0x31, 0))
}

/// 21.5 °C, 45 %, and so on. Sensors without a checksum say little about themselves, so these tests also show that no
/// other type takes them for its own.
#[test]
fn weather_sensors() {
    let ok = |id: i64| m().n(id, 8);
    // number 5B, battery, second channel, 21.5 °C
    let usual = |battery: i64| ok(0x5B).n(battery, 1).n(0, 1).n(1, 2).n(215, 12);
    let f = fahrenheit(215);
    let names = check(vec![
        ("Nexus", OOK, short(6, usual(1).n(15, 4).n(45, 8)), "#5B ch2 21.5C 45% ok"),
        ("Nexus", OOK, short(6, ok(0x5B).n(1, 4).n(-73, 12).n(15, 4).n(45, 8)), "#5B ch2 -7.3C 45% low"),
        ("Nexus sauna", OOK, short(6, ok(0x5B).n(0xBF, 8).n(805, 12).n(1, 4).n(0, 4)), "#5B 80.5C ok"),
        ("TS-808x", OOK, short(6, usual(1).n(5, 4).n(45, 8)), "#5B ch2 21.5C 45% ok"),
        ("Vocoo 6202", OOK, short(6, usual(1).n(5, 4).n(45, 8).n(10, 4)), "#5B ch2 21.5C 45% ok"),
        ("Rubicson", OOK, {
            let d = usual(1).n(15, 4);
            let c = d.clone().n(0, 4).crc(8, 0x31, 0x6C);
            short(6, d.n(c, 8))
        }, "#5B ch2 21.5C ok"),
        ("Eurochron", OOK, short(6, ok(0x5B).n(0x80, 8).n(45, 8).n(215, 12)), "#5B 21.5C 45% low"),
        ("Hyundai WS Senzor", OOK, short(8, m().n(215, 12).n(0b1001, 4).n(0x5B, 8)), "#5B ch2 21.5C ok"),
        ("Baldr rain gauge", OOK, short(6, m().n(0x5B7, 12).n(0, 4).n(500, 20)), "#5B7 rain 12.7"),
        ("Bresser 3CH (old)", OOK, short(4, ok(0x5B).n(0b0101, 4).n(215, 12).n(15, 4).n(45, 8).n(0, 16)), "#5B ch2 21.5C 45% low"),
        ("Prologue", OOK, long(6, m().n(9, 4).n(0x5B, 8).n(0b1001, 4).n(215, 12).n(45, 8)), "#5B ch2 21.5C 45%"),
        ("ThermoPro TX2C", OOK, long(6, m().n(9, 4).n(0x5B, 8).n(0b1001, 4).n(215, 12).n(45, 8).n(0, 9)), "#5B ch2 21.5C 45% low"),
        ("Alecto V1", OOK, alecto(m().n(0b1000, 4).r(215, 12).r(dec(45), 8), 0), "#5B 21.5C 45% low"),
        ("Alecto V1 rain gauge", OOK, alecto(m().n(0x6C, 8).r(50, 16), 7), "#5B rain 12.5 ok"),
        ("Alecto V1 wind", OOK, alecto(m().n(0x68, 8).r(0, 8).r(17, 8), 0), "#5B wind 3.4 ok"),
        ("Alecto V1 wind", OOK, alecto(m().n(0x6F, 8).r(112, 8).r(25, 8), 0), "#5B gust 5.0 from 225 ok"),
        ("Springfield", OOK, {
            let d = usual(0).n(4, 4);
            let x = d.xor(4);
            long(6, d.n(x, 4).n(0, 4))
        }, "#5B ch2 21.5C ok (soil moisture 40 %)"),
        ("TFA Twin Plus", OOK, {
            let d = m().r(0xB, 4).n(2, 2).r(1, 2).n(0b1000, 4).r(215, 9).n(0, 3).r(45 + 28, 7).n(1, 1);
            let s = d.sum_low();
            long(4, d.r(s, 4))
        }, "#1B ch2 21.5C 45% low"),
        ("TFA Pool", OOK, {
            let d = ok(0x5B).n(215, 12).n(0b1000, 4);
            let s = d.sum(4) - 1;
            long(6, m().n(s, 4).and(&d))
        }, "#5B ch2 21.5C"),
        ("Oregon SL109H", OOK, {
            let d = m().n(2, 2).n(dec(45), 8).n(215, 12).n(0, 4).n(0x5B, 8);
            let s = m().n(0, 2).and(&d).n(0, 4).sum(4);
            long(4, m().n(s, 4).and(&d))
        }, "#5B ch2 21.5C 45%"),
        ("Kedsum", OOK, {
            let (t, h) = (f + 900, 45);
            let d = ok(0x5B).n(0b1001, 4).n(t, 4).n(t >> 4, 4).n(t >> 8, 4).n(h, 4).n(h >> 4, 4);
            let c = d.crc(4, 3, 0);
            long(4, m().n(0, 2).and(&d).n(6, 4).n(c ^ 6, 4))
        }, "#5B ch2 21.5C 45%"),
        ("Vauno EN8822C", OOK, {
            let d = usual(0).n(45, 7).n(0, 4).n(1, 1);
            let s = d.sum(4);
            long(4, d.n(s, 6))
        }, "#5B ch2 21.5C 45% low"),
        ("Auriol AHFL", OOK, {
            let d = usual(1).n(45, 7).n(0, 1).n(4, 4);
            let s = d.sum(4);
            long(4, d.n(s, 6))
        }, "#5B ch2 21.5C 45% low"),
        ("Ambient TX-8300", OOK, {
            let d = m().n(dec(45), 8).n(0b0010, 4).n(5, 4).n(0xB, 4).n(dec(215), 12);
            // the second sum counts only the bits with the values 1 and 4
            let s: i64 = (0..8).map(|k| d.at(4 * k, 4) & 5).sum();
            long(2, m().n(1, 2).and(&d).and(&d.not()).n(!d.sum(4), 4).n(!s, 4))
        }, "#5B ch2 21.5C 45%"),
        ("inFactory", OOK, {
            let (t, flags) = (f + 900, 0b0100);
            // the CRC counts the channel in its own place
            let c = ok(0x5B).n(2, 4).n(flags, 4).n(t, 12).n(4, 4).crc(4, 3, 0) ^ 5;
            pauses(&times(4, ok(0x5B).n(c, 4).n(flags, 4).n(t, 12).n(4, 4).n(5, 4).n(2, 4)), 500.0, 2000.0, 4000.0, 16_000.0)
        }, "#5B ch2 21.5C 45% low"),
        ("GT-WT-02", OOK, {
            let d = usual(1).n(45, 7);
            let s = d.clone().n(0, 1).sum(4);
            pauses(&times(6, d.n(s, 6)), 500.0, 2500.0, 5000.0, 9000.0)
        }, "#5B ch2 21.5C 45% low"),
        ("ThermoPro TP11", OOK, {
            let d = m().n(0x5B7, 12).n(615 + 200, 12);
            let c = d.digest_mirrored(0x51, 0x04);
            pauses(&times(4, d.n(c, 8)), 500.0, 500.0, 1500.0, 3000.0)
        }, "#5B7 61.5C"),
        ("ThermoPro TP12", OOK, {
            let (a, b) = (615 + 200, 1505 + 200);
            let d = ok(0x5B).n(a, 8).n(a >> 8, 4).n(b, 12);
            let c = d.digest_mirrored(0x51, 0x04);
            pauses(&times(4, d.n(c, 8)), 500.0, 500.0, 1500.0, 3000.0)
        }, "#5B 61.5C (second probe 150.5 °C)"),
        ("Auriol AFW2A1", OOK, pauses(&times(6, usual(1).n(10, 4).n(45, 8)), 500.0, 576.0, 1536.0, 3000.0), "#5B ch2 21.5C 45% ok"),
        ("Auriol AFT 77 B2", OOK, {
            // the first nibble isn't part of the sums
            let d = hex("5C").n(0x5B, 8).n(2, 8).n(8, 4).n(dec(73), 12).n(0, 8);
            let c = d.digest(8, 0x83, 0xEC);
            pauses(&times(4, hex("A").and(&d.with_sum()).n(c, 8)), 250.0, 500.0, 920.0, 1700.0)
        }, "#5B -7.3C"),
        ("Digitech XC-0324", OOK, pauses(&[hex("5F").n(0x5B, 8).r(615, 12).n(0, 4).r(45, 8).with_xor()], 500.0, 520.0, 1000.0, 5000.0), "#5B 21.5C 45%"),
        ("LaCrosse TX141W", OOK, fast(3, m().n(1, 5).n(0x5_B7C1, 19).n(0b1001, 4).n(1, 4).n(715, 12).n(45, 12).with_crc(0x31, 0)), "#5B7C1 ch2 21.5C 45% low"),
        ("LaCrosse TX141W", OOK, fast(3, m().n(1, 5).n(0x5_B7C1, 19).n(0b0001, 4).n(2, 4).n(122, 12).n(225, 12).with_crc(0x31, 0)), "#5B7C1 ch2 wind 3.4 from 225 ok"),
        ("LaCrosse TX141", OOK, {
            let d = ok(0x5B).n(0b1001, 4).n(715, 12).n(45, 8);
            let c = d.digest_mirrored(0x31, 0xF4);
            fast(4, d.n(c, 8))
        }, "#5B ch2 21.5C 45% low"),
        ("LaCrosse TX141", OOK, {
            let d = ok(0x5B).n(0b1001, 4).n(715, 12);
            let c = (d.sum(8) + 0x56) % 255;
            fast(4, d.n(c, 8).n(1, 1))
        }, "#5B ch2 21.5C ok"),
        ("Bresser 3CH", OOK, fast(4, ok(0x5B).n(0b1010, 4).n(f + 900, 12).n(45, 8).with_sum()), "#5B ch2 21.5C 45% low"),
        ("Geevon TX16-3", OOK, fast(4, ok(0x5B).n(0b1001_0000, 8).n(715, 12).n(0, 4).n(45, 8).and(&hex("AA55AA")).with_crc(0x31, 0x7B)), "#5B ch2 21.5C 45% low"),
        ("Geevon TX19-1", OOK, {
            let d = ok(0x5B).n(0b1001_0000, 8).n(715, 12).n(0, 4).n(45, 8).and(&hex("AA55AA"));
            let c = d.back().digest(8, 0x98, 0x25);
            fast(4, d.n(c, 8))
        }, "#5B ch2 21.5C 45% low"),
        ("Eurochron EFTH-800", OOK, fast(3, m().n(1, 4).n(0x5B7, 12).n(2, 2).n(215, 10).n(0, 4).n(dec(45), 8).with_crc(0x31, 0)), "#5B7 ch2 21.5C 45% low"),
        ("TFA Drop", OOK, {
            // 300 tips, and the counter starts at -10
            let d = m().n(3, 4).n(0x5_B7C1, 20).n(0x80, 8).n(290 & 255, 8).n(0xAA, 8).n(290 >> 8, 8);
            let c = d.digest_mirrored(0x31, 0xF4);
            fast(3, d.n(c, 8).n(0, 1))
        }, "#5B7C1 rain 76.2 low"),
        ("GT-WT-03", OOK, {
            let d = ok(0x5B).n(45, 8).n(0b1001, 4).n(215, 12);
            // the keys for the eight bits of every byte
            let keys = [0x00, 0x80, 0x40, 0x20, 0x10, 0x88, 0xC4, 0x62];
            let x = d.0.iter().enumerate().filter(|(_, b)| **b).fold(0x2D, |x, (k, _)| x ^ keys[k % 8]);
            lengths(&times(3, d.n(x, 8).n(1, 1)), &[(860.0, 860.0); 4], (625.0, 235.0), (256.0, 600.0), 20_000.0)
        }, "#5B ch2 21.5C 45% low"),
        ("Auriol HG02832", OOK, {
            let d = ok(0x5B).n(45, 8).n(0b1001, 4).n(215, 12);
            let c = m().n(d.xor(8), 8).crc(8, 0x31, 0x53);
            lengths(&times(3, d.n(c, 8)), &[(860.0, 860.0); 4], (612.0, 240.0), (252.0, 600.0), 2000.0)
        }, "#5B ch2 21.5C 45% low"),
        ("LaCrosse TX3/TX4/TX7", OOK, lacrosse(0, dec(715)), "#5B 21.5C"),
        ("LaCrosse TX3/TX4/TX7", OOK, lacrosse(0xE, dec(450)), "#5B 45%"),
        ("LaCrosse TX3/TX4/TX7", OOK, lacrosse(0xA, 48), "#5B rain 12.8"),
        ("LaCrosse WS-2310", OOK, lacrosse_ws(9, 0, 0, dec(515)), "#5B 21.5C"),
        ("LaCrosse WS-3600", OOK, lacrosse_ws(6, 0, 0, dec(615)), "#5B 21.5C"),
        ("LaCrosse WS-2310", OOK, lacrosse_ws(9, 0, 1, dec(450)), "#5B 45%"),
        ("LaCrosse WS-2310", OOK, lacrosse_ws(9, 0, 2, 25), "#5B rain 12.9"),
        ("LaCrosse WS-2310", OOK, lacrosse_ws(9, 0, 3, 34 << 4 | 10), "#5B wind 3.4 from 225"),
        ("LaCrosse WS-2310", OOK, lacrosse_ws(9, 1, 3, 51 << 4 | 10), "#5B gust 5.1 from 225"),
        ("LaCrosse WS7000 thermometer", OOK, ws7000(&[0, 5 + 8, 3, 7, 0]), "#5 -7.3C"),
        ("LaCrosse WS7000 temperature and humidity", OOK, ws7000(&[1, 5, 5, 1, 2, 0, 5, 4]), "#5 21.5C 45%"),
        ("LaCrosse WS7000 rain gauge", OOK, ws7000(&[2, 5, 0x4, 0xF, 0x1]), "#5 (rain counter 500)"),
        ("LaCrosse WS7000 wind", OOK, ws7000(&[3, 5, 2, 2, 1, 5, 2, 2 << 2]), "#5 wind 3.4 from 225"),
        ("LaCrosse WS7000 with barometer", OOK, ws7000(&[4, 5, 5, 1, 2, 0, 5, 4, 3, 1, 8, 0]), "#5 21.5C 45% 1013hPa"),
        ("LaCrosse WS2500 light", OOK, ws7000(&[5, 5, 5, 1, 2, 2, 0, 0, 0]), "#5 21500lux"),
        ("Ecowitt WH53", OOK, fine(m().n(0x7F, 7).and(&hex("53").n(0x5B, 8).n(1, 4).n(0, 2).n(615, 10).n(0xFF, 8).with_crc(0x31, 0))), "#5B ch2 21.5C"),
        ("Rubicson 48942", OOK, {
            let d = m().n(1, 4).n(0x15B, 10).n(0, 2).n(1, 1).n(215 + 1024, 11).n(0, 4).with_crc(0x31, 0).n(0, 1);
            lengths(&times(3, d), &[(730.0, 730.0); 4], (480.0, 280.0), (270.0, 490.0), 730.0)
        }, "#15B ch2 21.5C low"),
        ("Fine Offset WH2", OOK, fine(m().n(0xFF, 8).and(&m().n(4, 4).n(0x5B, 8).n(215, 12).n(45, 8).with_crc(0x31, 0))), "#5B 21.5C 45%"),
        ("Fine Offset WH5", OOK, fine(m().n(0x7F, 7).and(&m().n(4, 4).n(0x5B, 8).n(615, 12).n(45, 8).with_crc(0x31, 0))), "#5B 21.5C 45%"),
        ("Telldus / Proove", OOK, fine(m().n(0x1FF, 9).and(&m().n(4, 4).n(0x5B, 8).n(0x800 | 73, 12).n(45, 8).with_crc(0x31, 0))), "#5B -7.3C 45%"),
        ("Fine Offset WH2A", OOK, fine(m().n(0x7F, 7).and(&m().n(4, 4).n(0x5B, 8).n(215, 12).n(45, 8).with_crc(0x31, 0).with_sum())), "#5B 21.5C 45%"),
        ("TFA 30.3225", OOK, fine(m().n(0x7F, 7).and(&m().n(4, 4).n(0x5B, 8).n(0x800 | 615, 12).n(255, 8).with_crc(0x31, 0).with_sum())), "#5B 21.5C low"),
        ("Alecto WS-1200", OOK, fine(m().n(0x7F, 7).and(&m().n(3, 4).n(0x5B, 8).n(615, 12).n(42, 8).n(0, 8).n(0x11, 8).with_crc(0x31, 0))), "#5B 21.5C rain 12.6 ok"),
        ("Fine Offset WH0530", OOK, fine(m().n(0x7F, 7).and(&m().n(3, 4).n(0x5B, 8).n(615, 12).n(42, 8).n(0, 8).n(0x11, 8).with_crc(0x31, 0).with_sum())), "#5B 21.5C rain 12.6 ok"),
        ("Alecto WS-1200 V2", OOK, fine(m().n(0x7F, 7).and(&m().n(3, 4).n(0x5B, 8).n(615, 12).n(42, 8).n(0, 8).n(0x11, 8).with_crc(0x31, 0).with_sum()).n(0x12_3456, 24)), "#5B 21.5C rain 12.6 ok"),
        ("Fine Offset WH1080", OOK, fine(m().n(0xFF, 8).and(&m().n(10, 4).n(0x5B, 8).n(615, 12).n(45, 8).n(10, 8).n(15, 8).n(0, 4).n(42, 12).n(1, 4).n(10, 4).with_crc(0x31, 0))), "#5B 21.5C 45% wind 3.4 gust 5.1 from 225 rain 12.6 low"),
        ("Fine Offset WH3080", OOK, fine(m().n(0xFF, 8).and(&m().n(7, 4).n(0x5B, 8).n(3, 4).n(0x55, 8).n(50_000, 24).with_crc(0x31, 0))), "#5B uv 3.0 5000lux"),
        ("Fine Offset WH1050", OOK, fine(m().n(0x7F, 7).and(&m().n(5, 4).n(0x5B, 8).n(0b0100, 2).n(0, 0).n(615, 10).n(45, 8).n(10, 8).n(15, 8).n(42, 16).with_crc(0x31, 0))), "#5B 21.5C 45% wind 3.4 gust 5.1 rain 12.6 ok"),
        ("Opus XT300", OOK, {
            let d = m().n(0b0101_0110, 8).n(40, 8).n(61, 8).n(255, 8).with_sum();
            lengths(&times(2, hex("FF").and(&d)), &[], (544.0, 1000.0), (932.0, 600.0), 20_000.0)
        }, "ch2 21.0C (soil moisture 40 %)"),
        ("EMOS E6016", OOK, {
            let d = hex("AAA583").n(0x5B, 8).n(0x80, 8).n(0, 24).n(1, 4).n(215, 12).n(45, 8).n(12, 8).n(10, 4).n(4, 4).with_sum();
            lengths(&times(2, d), &[(1836.0, 1000.0)], (796.0, 285.0), (285.0, 796.0), 2000.0)
        }, "#5B ch2 21.5C 45% wind 3.5 from 225 ok"),
        ("EMOS E6018", OOK, {
            let d = hex("AAA583").n(0x5B, 8).n(0, 8).n(0, 24).n(1, 4).n(215, 12).n(45, 8).n(0, 8).n(0, 8).with_sum();
            lengths(&times(2, d), &[(1836.0, 1000.0)], (796.0, 285.0), (285.0, 796.0), 2000.0)
        }, "#5B ch2 21.5C 45% low"),
        ("EMOS E6016 rain gauge", OOK, {
            let d = hex("AAA58A").n(0x5B, 8).n(0, 20).n(18, 12).with_sum();
            lengths(&times(2, d), &[(1836.0, 1000.0)], (796.0, 285.0), (285.0, 796.0), 2000.0)
        }, "#5B rain 12.6"),
        ("Philips AJ3650", OOK, {
            let d = m().n(1, 4).n(0, 4).n(715, 10).n(0, 6).n(0b0001, 4);
            let c = d.crc(4, 9, 1);
            let d = m().n(0, 4).and(&d).n(c, 4);
            lengths(&[d.clone().and(&d).and(&d)], &[], (6000.0, 2000.0), (2000.0, 6000.0), 12_000.0)
        }, "ch2 21.5C ok"),
        ("Ambient F007TH", OOK, {
            let d = m().n(0x46, 8).n(0x5B, 8).n(0b1001, 4).n(f + 400, 12).n(45, 8);
            let c = d.digest(8, 0x98, 0x3E) ^ 0x64;
            manchester(&m().n(1, 8).and(&d).n(c, 8), 500.0)
        }, "#5B ch2 21.5C 45% low"),
        ("Cotech 36-7959", OOK, manchester(
            &hex("014").and(&m().n(0xC, 4).n(0x5B, 8).n(0b1100, 4).n(34, 8).n(51, 8).n(300 & 255, 8).n(0, 4).n(126, 12).n(0b1000, 4).n(f + 400, 12).n(45, 8).n(70_000 & 0xFFFF, 16).n(30, 8).with_crc(0x31, 0xC0)), 500.0),
            "#5B 21.5C 45% wind 3.4 gust 5.1 from 300 rain 12.6 uv 3.0 70000lux low"),
        ("EMOS TTX201", OOK, {
            let d = m().n(0x5B, 8).n(0b1000_1001, 8).n(0, 4).n(215, 12).n(0x14, 8);
            let s = d.sum(4);
            manchester(&m().n(0, 4).n(s, 6).and(&d).n(15, 4), 500.0)
        }, "#5B ch2 21.5C low"),
        ("Oregon THGR122N / THGR228N", OOK, oregon2(&[1, 0xD, 2, 0, 2, 0xB, 5, 4, 5, 1, 2, 0, 5, 4], 15), "#5B ch2 21.5C 45% low"),
        ("Oregon THN132N / THR228N", OOK, oregon2(&[0xE, 0xC, 4, 0, 2, 0xB, 5, 0, 3, 7, 0, 8], 12), "#5B ch2 -7.3C ok"),
        ("Oregon BTHR918", OOK, oregon2(&[5, 0xD, 5, 0, 2, 0xB, 5, 0, 5, 1, 2, 0, 5, 4, 0, 218 & 15, 218 >> 4], 19), "#5B ch2 21.5C 45% 1013hPa ok"),
        ("Oregon UVR128", OOK, oregon2(&[0xE, 0xC, 7, 0, 2, 0xB, 5, 0, 3, 0], 12), "#5B ch2 uv 3.0 ok"),
        ("Oregon RGR968", OOK, oregon2(&[2, 0xD, 1, 0, 2, 0xB, 5, 0, 0, 0, 0, 6, 2, 1], 16), "#5B ch2 rain 12.6 ok"),
        ("Oregon WGR968", OOK, oregon2(&[3, 0xD, 0, 0, 2, 0xB, 5, 0, 5, 2, 2, 1, 5, 0, 4, 3], 17), "#5B ch2 wind 3.4 gust 5.1 from 225 ok"),
        ("Oregon THGR810", OOK, oregon3(&[0xF, 8, 2, 4, 2, 0xB, 5, 0, 5, 1, 2, 0, 5, 4], 15), "#5B ch2 21.5C 45% ok"),
        ("Oregon THN802", OOK, oregon3(&[0xC, 8, 4, 4, 2, 0xB, 5, 0, 5, 1, 2], 12), "#5B ch2 21.5C ok"),
        ("Oregon UV800", OOK, oregon3(&[0xD, 8, 7, 4, 1, 0xB, 5, 0, 3], 13), "#5B ch1 uv 3.0 ok"),
        ("Oregon PCR800", OOK, oregon3(&[2, 9, 1, 4, 0, 0xB, 5, 0, 0, 0, 0, 0, 0, 0, 5], 18), "#5B ch0 rain 12.7 ok"),
        ("Oregon WGR800", OOK, oregon3(&[1, 9, 8, 4, 0, 0xB, 5, 0, 10, 0, 0, 1, 5, 0, 4, 3], 17), "#5B ch0 wind 3.4 gust 5.1 from 225 ok"),
        ("Hideki", OOK, hideki(&[2 << 5 | 0xB, 7 << 1, 0, 0x15, 0xC2, 0x45, 0]), "#B ch2 21.5C 45% ok"),
        ("Hideki", OOK, hideki(&[2 << 5 | 0xB, 5 << 1, 0, 0x73, 0x00]), "#B ch2 -7.3C low"),
        ("Hideki rain gauge", OOK, hideki(&[2 << 5 | 0xB, 0x40 | 6 << 1, 0, 18, 0, 0]), "#B ch2 rain 12.6 ok"),
        // 7.6 and 11.4 mph
        ("Hideki wind", OOK, hideki(&[6 << 5 | 0xB, 11 << 1, 0, 0x15, 0xC2, 0, 0, 0x76, 0x40, 0x11, 0xB0]), "#B ch5 21.5C wind 3.4 gust 5.1 from 68 ok"),
        ("WT450", OOK, {
            let d = m().n(0xC, 4).n(0xB, 4).n(1, 2).n(0, 2).n(1, 1).n(45, 7).n((71.5 * 16.0) as i64, 12).n(1, 2);
            let (a, b) = (d.odd(0, 2), d.odd(1, 2));
            nrz(&d.n(a, 1).n(b, 1).not().turns(false), 976.0)
        }, "#B ch2 21.5C 45% low"),
        ("Sainlogic SA8", OOK, {
            let two = |m: M, x: i64| m.n(x & 255, 8).n(x >> 8, 8);
            let d = two(m().n(0x5B7C_1D2E_3F40, 48).n(0, 80), 215).n(45, 8).n(0, 40);
            let d = two(two(two(two(d, 510), 340), 225), 29).n(0, 24).n(0x10, 8);
            let c = d.crc(16, 0x8005, 0xFFFF);
            let bytes = two(hex("465424").and(&d), c).bytes();
            nrz(&bytes.iter().fold(hex("AAAA FC95"), |m, b| m.n(0, 1).r(*b as i64, 8).n(1, 1)), 200.0)
        }, "#5B7C1D2E3F40 21.5C 45% wind 3.4 gust 5.1 from 225 rain 12.4 ok"),
        ("LaCrosse TX22U", OOK, nrz(&m().n(0, 1).and(&tx22().not()).n(1, 3), 120.0), "#5B 21.5C 45% wind 3.4 gust 5.1 from 225 rain 12.4"),
    ]);
    // these names stand for a whole family
    let names = names.into_iter().chain(["Oregon Scientific", "Fine Offset", "Geevon", "LaCrosse WS7000"].map(String::from)).collect();
    everything(weather::DEVICES, names);
}

// ---- weather, two frequencies ----

fn frame(d: &M, us: f32) -> P {
    nrz(&hex("AAAA AAAA 2DD4").and(d).n(0b0101, 4), us)
}
/// Two bytes, each one more than its value
fn plus_one(m: M, x: i64) -> M {
    m.n((x >> 8) + 1, 8).n((x & 255) + 1, 8)
}

#[test]
fn weather_sensors_fsk() {
    let f = fahrenheit(215);
    // ---- the Ecowitt family: CRC, then sum
    let eco = |d: M| frame(&d.with_crc(0x31, 0).with_sum(), 58.0);
    let kind = |k: i64| m().n(k, 8);
    let outdoor = || kind(0x24).n(0x5B, 8).n(300 & 255, 8).n(0b1000_0, 5).n(615, 11).n(45, 8).n(53, 8).n(10, 8).n(50, 16).n(1300, 16).n(50_000, 24).with_crc(0x31, 0).with_sum();
    // ---- Bresser
    let bresser = |d: M| frame(&d, 122.0);
    let six = |d: M| {
        // all bytes add up to FF
        let s = d.sum(8);
        let d = d.n(0xFF - (s & 255), 8);
        let c = M(d.0[..120].to_vec()).digest(16, 0x8810, 0x5412);
        bresser(m().n(c, 16).and(&d))
    };
    let seven = |kind: i64, d: M| {
        let mut d = d;
        while d.0.len() < 184 {
            d = d.n(0x00, 8);
        }
        // the kind isn't mixed with AA
        let mixed = |x: &M| M(x.0.iter().enumerate().map(|(k, b)| *b ^ (k % 2 == 0)).collect());
        let at = 32;
        for k in 0..8 {
            d.0[at + k] = ((kind ^ 0xAA) >> (7 - k)) & 1 == 1;
        }
        let c = d.digest(16, 0x8810, 0xBA95) ^ 0x6DF1;
        bresser(mixed(&m().n(c, 16).and(&d)))
    };
    let five = |k: i64, rain: i64| {
        let d = m().n(0x5B, 8).n(k, 8).n(51, 8).n(10, 4).n(0, 4).n(dec(34), 8).n(0, 8).n(dec(215) & 255, 8).n(2, 8).n(dec(45), 8).n(dec(rain) & 255, 8).n(dec(rain) >> 8, 8).n(0x80, 8);
        let ones = d.0.iter().filter(|b| **b).count() as i64;
        let d = m().n(ones, 8).and(&d);
        bresser(d.not().and(&d))
    };
    // ---- Davis: lowest bit first
    let davis = |k: i64, rest: M| {
        let d = m().n(k, 4).n(1, 1).n(4, 3).n(8, 8).n(159, 8).and(&rest);
        let c = d.crc(16, 0x1021, 0);
        nrz(&hex("AAAA AAAA CB89").and(&d.n(c, 16).low_first()).n(0b1010, 4), 52.0)
    };
    let emax = |mut d: M, extra: i64| {
        while d.0.len() < 31 * 8 {
            d = d.fill(8);
        }
        let s = d.sum(8) - extra;
        nrz(&hex("AAAA AAAA CACA 54").and(&d.n(s, 8)).n(0b1010, 4), 88.5)
    };
    let station = |t: i64, last: i64| {
        let d = m().n(0xAA, 8).n(0x02, 8).n(0x5B7, 12).n(0b1000, 4).n(0, 4).n(t, 12).n(45, 8);
        let d = plus_one(plus_one(plus_one(d, 61), 225), 63).n(3 + 1, 8);
        plus_one(d, 5000).n(28, 8).fill(12 * 8).n(last, 8).n(0, 8)
    };
    let names = check(vec![
        ("Ecowitt WH65 / WS69", FSK, frame(&outdoor(), 58.0), "#5B 21.5C 45% wind 3.4 gust 5.1 from 300 rain 12.7 uv 3.0 5000lux ok"),
        ("Ecowitt WH65 / WS69", FSK, frame(&outdoor().n(101_325, 24).n(0, 24).with_crc(0x31, 0).with_sum(), 58.0), "#5B 21.5C 45% wind 3.4 gust 5.1 from 300 rain 12.7 1013hPa uv 3.0 5000lux ok"),
        ("Ecowitt WH41 / WH43", FSK, eco(kind(0x41).n(0x5B, 8).n(1, 2).n(123, 14).n(0, 16)), "#5B (PM2.5 12.3 µg/m³)"),
        ("Ecowitt WH51", FSK, eco(kind(0x51).n(0x5B_7C1D, 24).n(12, 8).n(0, 8).n(40, 8).n(0, 40)), "#5B7C1D low (soil moisture 40 %)"),
        ("Ecowitt WH31", FSK, eco(kind(0x30).n(0x5B, 8).n(1, 4).n(0, 2).n(615, 10).n(45, 8)), "#5B ch2 21.5C 45% ok"),
        ("Ecowitt WH40", FSK, eco(kind(0x40).n(0, 4).n(0x5_B7C1, 20).n(0, 8).n(126, 16)), "#5B7C1 rain 12.6"),
        ("Ecowitt WN20", FSK, eco(kind(0x20).n(0, 8).n(0x5B7C, 16).n(150, 8).n(126, 16).n(0, 8)), "#5B7C rain 12.6 ok"),
        ("Ecowitt WS68", FSK, eco(kind(0x68).n(0, 8).n(0x5B7C, 16).n(500, 16).n(0, 8).n(0b0010_0000, 8).n(0, 16).n(34, 8).n(300 & 255, 8).n(51, 8).n(30, 8)), "#5B7C wind 3.4 gust 5.1 from 300 uv 3.0 5000lux"),
        ("Ecowitt WS80", FSK, eco(kind(0x80).n(0x5B_7C1D, 24).n(500, 16).n(150, 8).n(0b0010_00, 6).n(615, 10).n(45, 8).n(34, 8).n(300 & 255, 8).n(51, 8).n(30, 8).n(0, 16)), "#5B7C1D 21.5C 45% wind 3.4 gust 5.1 from 300 uv 3.0 5000lux ok"),
        ("Ecowitt WS90", FSK, eco(
            kind(0x90).n(0x5B_7C1D, 24).n(500, 16).n(110, 8).n(0b0010_00, 6).n(615, 10).n(45, 8).n(34, 8).n(300 & 255, 8).n(51, 8).n(30, 8).n(0, 2).n(10_130, 14).fill(24).n(126, 16).fill(72)),
            "#5B7C1D 21.5C 45% wind 3.4 gust 5.1 from 300 rain 12.6 1013hPa uv 3.0 5000lux low"),
        ("Ecowitt WS85", FSK, eco(kind(0x85).n(0x5B_7C1D, 24).n(150, 8).n(0b0010_0000, 8).n(0, 8).n(34, 8).n(300 & 255, 8).n(51, 8).fill(40).n(126, 16).fill(72)), "#5B7C1D wind 3.4 gust 5.1 from 300 rain 12.6 ok"),
        ("Ecowitt WN34", FSK, eco(kind(0x34).n(0x5B_7C1D, 24).n(3, 4).n(615, 12).n(75, 8)), "#5B7C1D 21.5C ok"),
        ("Ecowitt WN38", FSK, eco(kind(0x38).n(0x5B_7C1D, 24).n(4, 4).n(985, 12).n(50, 8)), "#5B7C1D 98.5C low"),
        ("Ecowitt WH25 / WH32B", FSK, {
            let d = m().n(0xE, 4).n(0x5B, 8).n(0, 2).n(615, 10).n(45, 8).n(10_130, 16);
            let x = d.xor(8);
            frame(&d.with_sum().n(x, 4).n(x >> 4, 4), 58.0)
        }, "#5B 21.5C 45% 1013hPa ok"),
        ("Ecowitt WH32", FSK, frame(&m().n(0xD, 4).n(0x5B, 8).n(2, 2).n(615, 10).n(45, 8).n(0, 16).with_sum().n(0x77, 8), 58.0), "#5B 21.5C 45% low"),
        ("Fine Offset WH1080", FSK, frame(&m().n(10, 4).n(0x5B, 8).n(0x800 | 73, 12).n(45, 8).n(10, 8).n(15, 8).n(0, 4).n(42, 12).n(0, 4).n(10, 4).with_crc(0x31, 0), 58.0), "#5B -7.3C 45% wind 3.4 gust 5.1 from 225 rain 12.6 ok"),
        ("TFA 30.3151", FSK, {
            let d = m().n(5, 4).n(0x5B, 8).n(0b0100 >> 2, 2).n(215, 10).n(45, 8).n(10, 8).n(15, 8).n(25, 16).with_crc(0x31, 0);
            nrz(&hex("AAAA AAAA 2DD4").and(&d).and(&hex("AAAA AAAA 2DD4")).and(&d).n(5, 4), 58.0)
        }, "#5B 21.5C 45% wind 3.4 gust 5.1 rain 12.5 low"),
        ("LaCrosse TX29", FSK, frame(&m().n(9, 4).n(0x1B, 6).n(0, 2).n(dec(615), 12).n(1, 1).n(45, 7).with_crc(0x31, 0), 58.0), "#1B 21.5C 45% low"),
        ("LaCrosse TX35", FSK, frame(&m().n(9, 4).n(0x1B, 6).n(0, 2).n(dec(327), 12).n(0, 1).n(125, 7).with_crc(0x31, 0), 105.0), "#1B ch2 -7.3C ok"),
        ("LaCrosse TX22U", FSK, nrz(&tx22().n(5, 4), 116.0), "#5B 21.5C 45% wind 3.4 gust 5.1 from 225 rain 12.4"),
        ("Bresser 5-in-1", FSK, five(0x81, 126), "#5B 21.5C 45% wind 3.4 gust 5.1 from 225 rain 12.6 low"),
        ("Bresser rain gauge", FSK, five(0xBA, 50), "#5B 21.5C rain 12.5 low"),
        ("Bresser 6-in-1", FSK, six(m().n(0x5B7C_1D2E, 32).n(0x12, 8).n(!dec(51), 12).n(!4, 4).n(!3, 8).n(dec(225), 12).n(0, 4).n(dec(215), 12).n(2, 4).n(dec(45), 8).n(!dec(30), 12).n(0, 4)), "#5B7C1D2E ch2 21.5C 45% wind 3.4 gust 5.1 from 225 uv 3.0 ok"),
        ("Bresser 6-in-1", FSK, six(m().n(0x5B7C_1D2E, 32).n(0x12, 8).n(!dec(51), 12).n(!4, 4).n(!3, 8).n(dec(225), 12).n(0, 4).n(!dec(126), 24).n(0xFFF, 12).n(1, 4)), "#5B7C1D2E ch2 wind 3.4 gust 5.1 from 225 rain 12.6"),
        ("Bresser thermometer", FSK, six(m().n(0x5B7C_1D2E, 32).n(0x22, 8).fill(40).n(dec(1000 - 73), 12).n(8, 4).n(dec(45), 8).n(0x5A5A, 16)), "#5B7C1D2E ch2 -7.3C 45% low"),
        ("Bresser pool thermometer", FSK, six(m().n(0x5B7C_1D2E, 32).n(0x32, 8).fill(40).n(dec(215), 12).n(2, 4).n(dec(45), 8).n(0x5A5A, 16)), "#5B7C1D2E ch2 21.5C ok"),
        ("Bresser soil sensor", FSK, six(m().n(0x5B7C_1D2E, 32).n(0x42, 8).fill(40).n(dec(215), 12).n(2, 4).n(dec(7), 8).n(0x5A5A, 16)), "#5B7C1D2E ch2 21.5C ok (soil moisture 40 %)"),
        ("Bresser 7-in-1", FSK, seven(0x12, m().n(0x5B7C, 16).n(dec(225), 12).n(0, 4).n(0, 8).n(dec(51), 12).n(dec(34), 12).n(dec(126), 24).n(0, 8).n(dec(215), 12).n(6, 4).n(dec(45), 8).n(dec(50_000), 24).n(dec(30), 12)), "#5B7C ch2 21.5C 45% wind 3.4 gust 5.1 from 225 rain 12.6 uv 3.0 50000lux low"),
        ("Bresser CO2", FSK, seven(0xA2, m().n(0x5B7C, 16).n(dec(812), 16)), "#5B7C ch2 ok (CO2 812 ppm)"),
        ("Bresser formaldehyde", FSK, seven(0xB2, m().n(0x5B7C, 16).n(dec(12), 16)), "#5B7C ch2 ok (formaldehyde 12 ppb)"),
        ("Bresser air quality", FSK, seven(0x82, m().n(0x5B7C, 16).n(0, 52).n(dec(12), 16).n(dec(21), 16)), "#5B7C ch2 ok (PM2.5 12, PM10 21 µg/m³)"),
        ("Bresser lightning", FSK, {
            let d = m().n(0x5B7C, 16).n(0x047, 12).n(8 ^ 10, 4).n(0x90 ^ 0xAA, 8).n(12, 8).n(0, 16);
            let c = d.digest(16, 0x8810, 0xABF9) ^ 0x899E;
            bresser(M(m().n(c, 16).and(&d).0.iter().enumerate().map(|(k, b)| *b ^ (k % 2 == 0)).collect()))
        }, "#5B7C low (47 strikes, last at 12 km)"),
        ("TFA 30.3196", FSK, {
            let d = hex("A8").n(1, 4).n(615, 12).n(1, 1).n(45, 7);
            let c = d.digest(16, 0x8810, 0x22D0) ^ 0x5B7C;
            manchester(&hex("5555 5555").and(&d.n(c, 16).code()).n(0, 2), 245.0)
        }, "#5B7C ch2 21.5C 45% low"),
        ("TFA Marbella", FSK, {
            let d = m().n(0x5B_7C1D, 24).n(0x82, 8).n(615, 12).n(10, 4).n(0xAA, 8);
            let c = d.digest_mirrored(0x31, 0x31);
            frame(&d.n(c, 8), 105.0)
        }, "#5B7C1D 21.5C low"),
        ("ThermoPro TX7B", FSK, {
            let d = m().n(0x5B, 8).n(0b1001_0000, 8).n(615, 12).n(0, 4).n(45, 8).and(&hex("AA55AA"));
            let c = d.back().digest(8, 0x98, 0x25);
            nrz(&hex("5555 5555 2DD4").and(&d).n(c, 8).n(5, 4), 108.0)
        }, "#5B ch2 21.5C 45% low"),
        // wind: 8 mph, 159 of 255 parts of a circle
        ("Davis Vantage", FSK, davis(8, m().n(f, 12).n(8, 4).n(0, 8)), "#5 21.5C wind 3.6 from 224 low"),
        ("Davis Vantage", FSK, davis(8, m().n(-32, 12).n(8, 4).n(0, 8)), "#5 -19.6C wind 3.6 from 224 low"),
        ("Davis Vantage", FSK, davis(4, m().n(150, 10).n(0, 14)), "#5 wind 3.6 from 224 uv 3.0 low"),
        ("Davis Vantage", FSK, davis(6, m().n(500, 10).n(0, 14)), "#5 wind 3.6 from 224 low (sun 879 W/m²)"),
        ("Davis Vantage", FSK, davis(9, m().n(12, 8).n(0, 16)), "#5 wind 3.6 gust 5.4 from 224 low"),
        ("Davis Vantage", FSK, davis(10, m().n(450 & 255, 8).n(450 >> 8, 4).n(8, 4).n(0, 8)), "#5 45% wind 3.6 from 224 low"),
        ("Davis Vantage", FSK, davis(14, m().n(77, 8).n(0, 16)), "#5 wind 3.6 from 224 low (rain counter 77)"),
        ("Emax thermometer", FSK, {
            let t = f + 900;
            emax(m().n(0xAA, 8).n(0xA2, 8).n(0x5B7, 12).n(0b1001, 4).n(0, 4).n(t >> 4, 8).n(0, 4).n(0, 4).n(t, 4).n(45, 8), 0)
        }, "#5B7 ch2 21.5C 45% low"),
        ("Altronics X7064A", FSK, {
            let t = 715;
            emax(m().n(0xAA, 8).n(0xA2, 8).n(0x5B7, 12).n(0b0011, 4).n(0, 4).n(t >> 4, 8).n(0, 4).n(0, 4).n(t, 4).n(45, 8), 0x9A)
        }, "#5B7 ch2 21.5C 45% ok"),
        ("Emax W6", FSK, emax(station(f + 900, 1), 0), "#5B7 ch2 21.5C 45% wind 3.4 from 225 rain 12.6 uv 3.0 5000lux low"),
        ("LaCrosse WSTX62", FSK, emax(station(715, 0x16), 0), "#5B7 ch2 21.5C 45% wind 3.4 gust 5.2 from 225 rain 12.6 uv 3.0 5000lux low"),
        ("Vevor 7-in-1", FSK, {
            let d = plus_one(m().n(0xAA00, 16).n(0x5B7C, 16).n(0x80, 8).n(715, 16).n(45, 8), 102).n(23, 8);
            let d = plus_one(plus_one(plus_one(d, 225), 54).n(4, 8), 5000).n(1, 8).with_sum();
            nrz(&hex("AAAA AAAA CACA 54").and(&d).n(2, 8).n(0b0101, 4), 88.5)
        }, "#5B7C 21.5C 45% wind 3.4 gust 5.1 from 225 rain 12.6 uv 3.0 5000lux low"),
    ]);
    let names = names.into_iter().chain(["Ecowitt", "Emax / Vevor"].map(String::from)).collect();
    everything(weather_fsk::DEVICES, names);
}

// ---- the whole way: radio signal in, list out ----

/// A radio signal with several senders and noise. Senders: frequency (Hz from the centre), start (s), strength, FSK?, pulses.
pub fn on_air(rate: f64, seconds: f64, noise: f32, senders: &[(f64, f64, f32, bool, P)]) -> Vec<C32> {
    let mut dice = Dice(99);
    // the sum of a few random numbers has the bell shape of real noise
    let mut bell = || (0..4).map(|_| dice.roll()).sum::<f32>() * 0.87 * noise;
    let mut out: Vec<C32> = (0..(rate * seconds) as usize).map(|_| C32::new(bell(), bell())).collect();
    for (freq, start, level, fsk, pulses) in senders {
        let (mut t, mut phase) = (*start * rate, 0f64);
        for (on, us) in pulses {
            let end = t + *us as f64 * 1e-6 * rate;
            // FSK: 35 kHz up or down
            let hz = freq + if !fsk { 0.0 } else if *on { 35_000.0 } else { -35_000.0 };
            for x in out.iter_mut().take(end as usize).skip(t as usize) {
                phase = (phase + hz / rate).fract();
                if *on || *fsk {
                    *x += C32::from_polar(*level, (phase * std::f64::consts::TAU) as f32);
                }
            }
            t = end;
        }
    }
    out
}

/// Sends it through the receiver in blocks and returns the last list.
fn receive(rx: &mut Receiver, iq: &[C32], rate: f64) -> SensorStatus {
    iq.chunks(65_536).filter_map(|b| rx.process(b, rate, 433.92e6, 0.0)).last().unwrap_or_default()
}
fn list(s: &SensorStatus) -> Vec<String> {
    let mut l: Vec<String> = s.sensors.iter().map(|s| format!("{}: {}", s.name, say(&s.reading))).collect();
    l.sort();
    l
}

pub fn nexus(id: i64, tenths: i64) -> P {
    short(8, m().n(id, 8).n(0b1001, 4).n(tenths, 12).n(15, 4).n(45, 8))
}
/// Citroën: its checksum has 8 bits, too few to believe it at once
pub fn citroen(id: i64) -> P {
    usual(&m().n(0x42, 8).and(&m().n(id, 32).n(0x11, 8).n(161, 8).n(71, 8).n(0x35, 8).with_xor()))
}

#[test]
fn on_the_air() {
    let rate = 2_400_000.0;
    // about 15 dB above the noise of their own channel, and partly at the same time
    let truck = usual(&m().n(6, 4).and(&m().n(0x3141_5926, 32).n(7, 8).n(1, 4).n(820, 12).n(21, 8).with_xor()));
    let iq = on_air(
        rate,
        1.6,
        0.03,
        &[
            (-310_000.0, 0.10, 0.05, OOK, nexus(0x5B, 215)),
            (420_000.0, 0.25, 0.05, FSK, truck.clone()),
            (420_000.0, 0.35, 0.05, FSK, truck),
            (120_000.0, 0.60, 0.08, FSK, frame(&m().n(9, 4).n(0x1B, 6).n(0, 2).n(dec(615), 12).n(1, 1).n(45, 7).with_crc(0x31, 0), 58.0)),
        ],
    );
    let mut rx = Receiver::default();
    let s = receive(&mut rx, &iq, rate);
    assert_eq!(list(&s), ["LaCrosse TX29: #1B 21.5C 45% low", "Nexus: #5B ch2 21.5C 45% ok", "Truck Solar: #31415926 21.0C 820kPa ok (wheel 7)"]);
    let nexus = s.sensors.iter().find(|s| s.name == "Nexus").unwrap();
    assert!((nexus.freq_hz - 433.61e6).abs() < 3000.0, "{}", nexus.freq_hz);
    assert_eq!((nexus.heard, nexus.kind, s.sensors.iter().filter(|s| s.kind == Kind::Tyre).count()), (1, Kind::Weather, 1));
}

/// Every message is heard, wherever it falls between two looks, strong or weak.
#[test]
fn none_missed() {
    let rate = 2_400_000.0;
    let thgr = || {
        let one = oregon2(&[1, 0xD, 2, 0, 1, 0xB, 5, 0, 4, 0, 2, 0, 3, 3], 15);
        [one.clone(), vec![(false, 9_000.0)], one].concat()
    };
    for level in [0.36, 0.02] {
        let senders: Vec<_> = (0..12).map(|k| (-42_000.0, 0.3 + k as f64 * 1.537, level, OOK, thgr())).collect();
        let s = receive(&mut Receiver::default(), &on_air(rate, 19.0, 0.008, &senders), rate);
        assert_eq!(list(&s), ["Oregon THGR122N / THGR228N: #5B ch1 20.4C 33% ok"], "{level}");
        assert_eq!(s.received, 12, "{level}");
    }
}

/// On air, a device sent bursts on seven frequencies without a break. They must not hide a sensor that is much weaker.
#[test]
fn beside_a_steady_signal() {
    let rate = 2_400_000.0;
    let mut senders: Vec<_> = (0..7).map(|k| (80_000.0 + 160_000.0 * k as f64 - if k == 6 { 1_500_000.0 } else { 0.0 }, 0.0, 0.05, OOK, [(true, 9_000.0), (false, 31_000.0)].repeat(650))).collect();
    let one = oregon2(&[1, 0xD, 2, 0, 1, 0xB, 5, 0, 4, 0, 2, 0, 3, 3], 15);
    senders.extend((0..5).map(|k| (-63_000.0, 10.0 + k as f64 * 3.1, 0.008, OOK, one.clone())));
    let s = receive(&mut Receiver::default(), &on_air(rate, 25.0, 0.010, &senders), rate);
    assert_eq!(list(&s), ["Oregon THGR122N / THGR228N: #5B ch1 20.4C 33% ok"]);
    assert_eq!(s.received, 5);
}

/// Only what is there all the time is steady, not something that sends every few seconds.
#[test]
fn what_is_steady() {
    let mut rx = Receiver::default();
    for k in 0..200 {
        rx.count(if k % 6 < 3 { &[100_000.0, -60_000.0] } else { &[100_500.0] });
        assert!(k < 20 || rx.steady() == [100_000.0]);
    }
}

/// How weak a sensor may be: for tuning, prints how many of 12 messages were heard at each level.
#[test]
#[ignore = "measures"]
fn sensitivity() {
    let rate = 2_400_000.0;
    let one = oregon2(&[1, 0xD, 2, 0, 1, 0xB, 5, 0, 4, 0, 2, 0, 3, 3], 15);
    for level in [0.010, 0.007, 0.005, 0.0035, 0.0025, 0.0018] {
        let senders: Vec<_> = (0..12).map(|k| (-42_000.0 + 700.0 * k as f64, 0.3 + k as f64 * 1.537, level, OOK, one.clone())).collect();
        println!("LEVEL {level}: {}", receive(&mut Receiver::default(), &on_air(rate, 19.0, 0.010, &senders), rate).received);
    }
}

/// Noise alone, and signals that aren't sensors, give nothing.
#[test]
fn nothing_there() {
    let rate = 1_000_000.0;
    let mut dice = Dice(5);
    let chatter: P = (0..3000).map(|k| (k % 2 == 0, 100.0 + (dice.roll() + 1.0) * 700.0)).collect();
    let iq = on_air(rate, 1.5, 0.05, &[(50_000.0, 0.1, 0.5, OOK, chatter.clone()), (-250_000.0, 0.2, 0.5, FSK, chatter)]);
    assert_eq!(list(&receive(&mut Receiver::default(), &iq, rate)), Vec::<String>::new());
}

/// The list: weak checksums need a second message, repeats count once, newer values replace older ones, and tyres are forgotten.
#[test]
fn keeping_a_list() {
    let mut rx = Receiver::default();
    let mut hear = |at: f64, fsk: bool, p: P| {
        let mut t = train(p, fsk);
        t.pulses.iter_mut().for_each(|p| p.at += at);
        for h in decode(&t) {
            rx.add(h, &t);
        }
        rx.status.now = at;
        list(&rx.status)
    };
    let none = Vec::<String>::new();
    assert_eq!(hear(1.0, FSK, citroen(0x3141_5926)), none);
    // another number doesn't count as the second message
    assert_eq!(hear(1.2, FSK, citroen(0x2718_2818)), none);
    assert_eq!(hear(1.4, FSK, citroen(0x3141_5926)), ["VDO Citroën: #31415926 21.0C 220kPa"]);
    // rain, wind and temperature come in turns and end up together
    hear(2.0, OOK, lacrosse(0, dec(715)));
    let got = hear(4.0, OOK, lacrosse(0xE, dec(450)));
    assert_eq!(got[0], "LaCrosse TX3/TX4/TX7: #5B 21.5C 45%");
    let got = hear(6.0, OOK, lacrosse(0, dec(725)));
    assert_eq!(got[0], "LaCrosse TX3/TX4/TX7: #5B 22.5C 45%");
    let s = rx.status.sensors.iter().find(|s| s.kind == Kind::Weather).unwrap();
    assert_eq!((s.heard, rx.status.received), (3, 4));

    // eleven minutes later: the tyre is gone, the thermometer isn't
    rx.freq = 433.92e6;
    rx.rate = 1e6;
    rx.before = 660_000_000;
    rx.band = on_air(1e6, 1.1, 0.01, &[]);
    let s = rx.look().unwrap();
    assert_eq!(s.sensors.iter().map(|s| s.kind).collect::<Vec<_>>(), [Kind::Weather]);
}

/// Two types that look alike: the one with more right bits wins, and the other is named.
#[test]
fn the_best_one() {
    let hit = |name, check, at| Hit { name, used: "", kind: Kind::Tyre, reading: Reading { check, ..Default::default() }, at, also: Vec::new() };
    let got = best(vec![hit("a", 8, 0.0), hit("b", 11, 0.01), hit("c", 5, 0.5)]);
    assert_eq!(got.iter().map(|h| (h.name, h.also.clone())).collect::<Vec<_>>(), [("b", vec!["a"]), ("c", vec![])]);
    // with a long checksum there is no doubt
    assert_eq!(best(vec![hit("a", 8, 0.0), hit("b", 24, 0.01)])[0].also, Vec::<&str>::new());
    let jeep = decode(&train(citroen(0x3141_5926), FSK));
    assert_eq!((jeep[0].name, &jeep[0].also[..]), ("VDO Citroën", &["Continental Jeep"][..]));
}

#[test]
fn values_as_text() {
    let r = Reading { temperature: Some(-0.4), direction: Some(355.0), tyre_kpa: Some(220.4), ..Default::default() };
    let v: Vec<String> = r.values().into_iter().map(|(a, b)| format!("{a} {b}")).collect();
    assert_eq!(v, ["pressure 2.20 bar", "temperature -0.4 °C", "from N (355°)"]);
}

/// Broken frames are not believed: every single wrong bit is noticed by a type with a CRC.
#[test]
fn one_wrong_bit() {
    let right = m().n(0x35, 6).n(293, 10).n(51, 8).n(0x59_4131, 24).n(0x1234, 16).with_crc(0x07, 0);
    assert_eq!(decode(&train(usual(&right), FSK))[0].name, "Renault");
    for k in 0..right.0.len() {
        let mut bad = right.clone();
        bad.0[k] = !bad.0[k];
        assert!(decode(&train(usual(&bad), FSK)).iter().all(|h| h.name != "Renault"), "bit {k}");
    }
}

/// Writes a recording with invented sensors, for trying the window: `SENSOR_DEMO` is the folder.
#[test]
#[ignore = "writes a file"]
fn demo_recording() {
    let rate = 2_400_000.0;
    let ford = |id: i64, raw: i64, celsius: i64| usual(&m().n(id, 32).n(raw, 8).n(celsius + 56, 8).n(0x44, 8).with_sum());
    let cotech = |wind: i64| {
        let d = m().n(0xC, 4).n(0x5B, 8).n(0, 4).n(wind, 8).n(wind + 17, 8).n(225, 8).n(0, 4).n(126, 12).n(0, 4).n(fahrenheit(74) + 400, 12).n(83, 8).n(5200, 16).n(8, 8);
        manchester(&hex("014").and(&d.with_crc(0x31, 0xC0)), 500.0)
    };
    let mut senders = Vec::new();
    for k in 0..6 {
        let t = k as f64 * 5.0;
        senders.extend([
            (-80_000.0, t + 0.3, 0.10, OOK, nexus(0x9C, 214 + k)),
            (30_000.0, t + 1.2, 0.16, OOK, cotech(30 + 3 * k)),
            (-20_000.0, t + 2.1, 0.08, FSK, ford(0x1234_5601, 134, 19)),
            (15_000.0, t + 2.5, 0.07, FSK, ford(0x1234_5602, 133, 20)),
            (-5_000.0, t + 2.9, 0.09, FSK, ford(0x1234_5603, 126, 18)),
            (110_000.0, t + 3.6, 0.05, OOK, fine(m().n(0xFF, 8).and(&m().n(4, 4).n(0x3D, 8).n(0x800 | 23, 12).n(91, 8).with_crc(0x31, 0)))),
        ]);
    }
    let iq = on_air(rate, 30.0, 0.012, &senders);
    let bytes: Vec<u8> = iq.iter().flat_map(|x| [x.re, x.im]).map(|x| (x * 127.5 + 127.5).clamp(0.0, 255.0) as u8).collect();
    std::fs::write(std::path::Path::new(&std::env::var("SENSOR_DEMO").unwrap()).join("sensors_433920000Hz_2400000sps.cu8"), bytes).unwrap();
}

/// How long a busy second takes to decode. Run it in a release build.
#[test]
#[ignore = "measures time"]
fn speed() {
    let bytes = std::fs::read(std::path::Path::new(&std::env::var("SENSOR_DEMO").unwrap()).join("sensors_433920000Hz_2400000sps.cu8")).unwrap();
    let iq: Vec<C32> = bytes[..2 * 24_000_000].chunks_exact(2).map(|b| C32::new(b[0] as f32 / 127.5 - 1.0, b[1] as f32 / 127.5 - 1.0)).collect();
    let mut rx = Receiver::default();
    let t = std::time::Instant::now();
    let n = receive(&mut rx, &iq, 2.4e6).received;
    println!("{n} transmissions, {:.0} % of real time", t.elapsed().as_secs_f64() * 10.0);
    let part = &iq[..2_640_000];
    let t = std::time::Instant::now();
    let found = radio::find(part, 2.4e6, 1e6).len();
    println!("find {found}: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    let t = std::time::Instant::now();
    let trains = radio::trains(part, 2.4e6, 0.0, radio::choose(radio::find(part, 2.4e6, 1e6), &[]));
    println!("trains {}: {:.0} ms", trains.len(), t.elapsed().as_secs_f64() * 1e3);
    let t = std::time::Instant::now();
    trains.iter().for_each(|t| drop(decode(t)));
    println!("decode: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
}

/// Private check with recordings outside the repository: `SENSOR_FILES` is a list of files, one per line.
#[test]
#[ignore = "needs recordings"]
fn recordings() {
    let list = std::fs::read_to_string(std::env::var("SENSOR_FILES").unwrap()).unwrap();
    let files: Vec<&str> = list.lines().collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some(f) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let raw = std::fs::read(f).unwrap();
                    let iq: Vec<C32> = if f.ends_with("cs16") {
                        raw.chunks_exact(4).map(|c| C32::new(i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0, i16::from_le_bytes([c[2], c[3]]) as f32 / 32768.0)).collect()
                    } else if f.ends_with("cs8") {
                        raw.chunks_exact(2).map(|c| C32::new(c[0] as i8 as f32 / 128.0, c[1] as i8 as f32 / 128.0)).collect()
                    } else {
                        raw.chunks_exact(2).map(|c| C32::new((c[0] as f32 - 127.5) / 128.0, (c[1] as f32 - 127.5) / 128.0)).collect()
                    };
                    let name = f.rsplit('/').next().unwrap();
                    let rate = name.split(['_', '.']).filter_map(|p| p.strip_suffix('k')?.parse::<f64>().ok()).last().unwrap_or(250.0) * 1e3;
                    // noise around it, as strong as in the quiet parts of the recording
                    let mut parts: Vec<f32> = iq.chunks(256).map(|c| c.iter().map(|x| x.norm()).sum::<f32>() / c.len() as f32).collect();
                    let fifth = parts.len() / 5;
                    let faint = *parts.select_nth_unstable_by(fifth, f32::total_cmp).1 * 1.3;
                    let mut x = 1u32;
                    let mut noise = || {
                        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        ((x >> 16) as f32 / 32768.0 - 1.0) * faint
                    };
                    let quiet: Vec<C32> = (0..(rate * 0.05) as usize).map(|_| C32::new(noise(), noise())).collect();
                    let all: Vec<C32> = quiet.iter().chain(&iq).chain(&quiet).copied().collect();
                    if let Ok(want) = std::env::var("SENSOR_ROWS") {
                        // what the decoder of this name gets to see
                        for t in radio::trains(&all, rate, 0.0, radio::choose(radio::find(&all, rate, 1e6f64.min(rate * 0.45)), &[])) {
                            for d in tyres::DEVICES.iter().chain(weather::DEVICES).chain(weather_fsk::DEVICES).filter(|d| d.name == want && d.fsk == t.fsk) {
                                for r in d.slice.cut(&t.pulses).iter().flat_map(|p| &p.rows) {
                                    let hex: String = r.all_bytes().iter().map(|b| format!("{b:02x}")).collect();
                                    println!("{:.0} Hz {:.0} dB {{{}}} {hex}", t.freq, t.level_db, r.len());
                                }
                            }
                            if std::env::var("SENSOR_PULSES").is_ok() {
                                let us: Vec<String> = t.pulses.iter().skip(20).take(40).map(|p| format!("{}{:.0}", if p.on { '+' } else { '-' }, p.us)).collect();
                                println!("fsk {} {}: {}", t.fsk, t.pulses.len(), us.join(" "));
                            }
                        }
                        continue;
                    }
                    let mut rx = Receiver::default();
                    let mut last = None;
                    for c in all.chunks((rate * 0.05) as usize) {
                        last = rx.process(c, rate, 433.92e6, 0.0).or(last);
                    }
                    last = rx.look().or(last);
                    let _g = out.lock();
                    println!("FILE {f}");
                    let st = last.unwrap_or_default();
                    for (s, sure) in st.sensors.iter().map(|s| (s, "")).chain(rx.doubtful.iter().map(|d| (&d.0, "(once)"))) {
                        println!("  HIT {}{sure} | {:?} | also {:?}", s.name, s.reading, s.also);
                    }
                }
            });
        }
    });
}

/// For the tests of the ISM mode: an Oregon sensor, and a LaCrosse TX29 (FSK)
pub fn thgr122n() -> P {
    let one = oregon2(&[1, 0xD, 2, 0, 1, 0xB, 5, 0, 4, 0, 2, 0, 3, 3], 15);
    [one.clone(), vec![(false, 9_000.0)], one].concat()
}
pub fn tx29() -> P {
    frame(&m().n(9, 4).n(0x1B, 6).n(0, 2).n(dec(615), 12).n(1, 1).n(45, 7).with_crc(0x31, 0), 58.0)
}
