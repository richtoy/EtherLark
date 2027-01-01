//! Tests with signals made here. All codes are invented.
//!
//! `every_table_format` sends each format of the table as the table describes it, with the uneven
//! pulses of a cheap remote: that tests the reading and the choice between look-alikes. The
//! formats in `special.rs` have senders of their own below, written from the description of the
//! signal and not from the reader.

use super::protocols::{PROTOCOLS, Protocol};
use super::pulse::{LONG, OFF, ON, Order, reverse, tests::train};
use super::*;
use crate::dsp::C32;

pub type Wave = Vec<(bool, f32)>;

/// Random numbers, the same ones every time.
struct Rng(u64);
impl Rng {
    /// 0 up to 1.
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        (-2.0 * (1.0 - self.next()).ln()).sqrt() * (std::f64::consts::TAU * self.next()).cos()
    }
}

fn bits(d: u128, n: usize) -> impl Iterator<Item = bool> {
    (0..n).rev().map(move |k| d >> k & 1 == 1)
}

/// `count` frames of a table format, and silence.
pub fn send(p: &Protocol, code: u128, n: usize, count: usize) -> Wave {
    let w = &p.pwm;
    let mut out = vec![(OFF, 30_000.0)];
    for _ in 0..count {
        for (k, &(on, min, max)) in w.lead.iter().enumerate() {
            // the silence between frames, or the middle of what is allowed
            let us = if max == LONG { w.gap.max(min * 1.15) } else { (min + max) / 2.0 };
            // chips that need a preamble get ten pulses of it
            if k == 0 && !on && max < 2000.0 {
                let short = w.zero.0.min(w.zero.1);
                out.extend([(ON, short), (OFF, short)].repeat(10));
                continue;
            }
            out.push((on, us));
        }
        for b in bits(code, n) {
            let (x, y) = if b { w.one } else { w.zero };
            let first = w.order == Order::OnOff;
            out.extend([(first, x), (!first, y)]);
        }
        // when only the off time tells 0 from 1, the next frame has to follow at once
        let at_once = w.lead[0].0 && w.zero.0 == w.one.0;
        if w.order == Order::OnOff && !at_once {
            if w.last != pulse::Last::Bit {
                out.push((ON, w.zero.0.min(w.one.0)));
            } else {
                // the off time of the last bit is part of the silence
                out.pop();
            }
        }
        if w.last == pulse::Last::StopThenNext {
            out.push((OFF, 690.0));
        } else if w.lead[0].2 != LONG && !at_once {
            out.push((OFF, 10_000.0));
        }
    }
    out.push((ON, 1.0));
    out.push((OFF, 200_000.0));
    out
}

/// A code that this format accepts: arbitrary bits, the fixed ones as they must be, and the lowest
/// ones tried until the checksum is right.
fn example(p: &Protocol, n: usize) -> u128 {
    let mask = u128::MAX >> (128 - n);
    let mut d = 0x9A6C_35B1_D24E_8F07_53C9_6E1A_B478_2D65u128 & mask;
    match p.name {
        "AOK" => d = d & (mask >> 8) | 0xA3 << (n - 8),
        "Holtek" => d = d & (mask >> 4) | 5 << 36,
        "Hörmann HSM" => d |= 0xFE0_0000_0003,
        // its last bit is always 0: only the off time differs, and there it is part of the silence
        "Hollarm" => d &= !1,
        // no switch in the position "10"
        "Dickert MAHS" => d = 0b01_11_00_01_11_11_00_00_01_11_01_00_11_01_01_11_00_01,
        _ => {}
    }
    (0..1u128 << 16).map(|k| d ^ k << (p.name == "Hollarm") as u32).find(|&d| (p.read)(d, n).is_some_and(|i| i.sure || p.name != "Nero Radio")).unwrap()
}

/// Every pulse a little too long or too short.
fn uneven(w: &Wave, by: f64, rng: &mut Rng) -> Wave {
    w.iter().map(|&(on, us)| (on, us * (1.0 + (rng.next() * 2.0 - 1.0) * by) as f32)).collect()
}

fn read(w: &Wave) -> Vec<(Hit, Vec<&'static str>)> {
    best(decode(&train(w)))
}

#[test]
fn every_table_format() {
    let mut rng = Rng(5);
    let mut wrong = Vec::new();
    for p in PROTOCOLS {
        for &n in p.pwm.bits.iter().filter(|&&n| p.pwm.bits[0] != 64 || n == 64) {
            let code = example(p, n);
            for by in [0.0, 0.05] {
                let got = read(&uneven(&send(p, code, n, 4), by, &mut rng));
                let right = got.iter().filter(|(h, _)| h.name == p.name && h.data == code && h.bits == n).count();
                if right != 4 || got.len() != 4 {
                    wrong.push(format!("{} {n} bits {code:X}, uneven {by}: {:?}", p.name, got.iter().map(|(h, a)| (h.name, h.bits, h.data, h.misfit, a)).collect::<Vec<_>>()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn names_are_unique() {
    let mut names: Vec<_> = PROTOCOLS.iter().map(|p| p.name).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), PROTOCOLS.len());
}

// ---------- senders for the special formats

fn pairs(out: &mut Wave, p: &[(bool, f32)]) {
    out.extend_from_slice(p);
}

/// Half bits of `te`; on→off is `one`.
fn halves(out: &mut Wave, d: u128, n: usize, te: f32, one: bool) {
    for b in bits(d, n) {
        let first = b == one;
        pairs(out, &[(first, te), (!first, te)]);
    }
}

fn crc8_slow(bytes: &[u8], poly: u16, start: u16) -> u8 {
    // long division, bit by bit
    let mut r = start;
    for b in bytes {
        r ^= *b as u16;
        for _ in 0..8 {
            r <<= 1;
            if r > 255 {
                r ^= 256 | poly;
            }
        }
    }
    r as u8
}

fn framed(gap: f32, frame: impl Fn(&mut Wave), count: usize) -> Wave {
    let mut w = vec![(OFF, gap.max(30_000.0))];
    for _ in 0..count {
        frame(&mut w);
        w.push((OFF, gap));
    }
    w.push((OFF, 200_000.0));
    w
}

/// The one thing that `w` holds.
fn only(w: &Wave, name: &str, count: usize) -> Hit {
    let got = read(w);
    assert!(got.len() == count && got.iter().all(|(h, _)| h.name == name), "{name}: {got:?}");
    // and with uneven pulses
    let mut rng = Rng(3);
    let again = read(&uneven(w, 0.04, &mut rng));
    assert!(again.len() == count && again.iter().all(|(h, _)| h.name == name && h.data == got[0].0.data), "{name}, uneven: {again:?}");
    got[0].0.clone()
}

#[test]
fn intertechno() {
    let frame = |d: u128, n: usize| {
        move |w: &mut Wave| {
            pairs(w, &[(ON, 275.0), (OFF, 2675.0)]);
            for (k, b) in bits(d, n).enumerate() {
                let (x, y) = match b {
                    _ if n == 36 && k == 27 => (275.0, 275.0),
                    true => (1225.0, 275.0),
                    false => (275.0, 1225.0),
                };
                pairs(w, &[(ON, 275.0), (OFF, x), (ON, 275.0), (OFF, y)]);
            }
            w.push((ON, 275.0));
        }
    };
    let h = only(&framed(10_000.0, frame(0x1234567 << 6 | 0b01_0010, 32), 4), "Intertechno V3", 4);
    assert_eq!((h.info.serial, h.info.button.as_str(), h.info.note.as_str()), (Some(0x1234567), "On", "unit 0010"));
    let h = only(&framed(10_000.0, frame((0x1234567 << 6 | 0b00_0010) << 4 | 9, 36), 4), "Intertechno V3", 4);
    assert_eq!((h.info.serial, h.info.button.as_str()), (Some(0x1234567), "Dim 60 %"));
}

#[test]
fn legrand() {
    let code = 0b10_1101_0011_0001_0110u128;
    let frame = |w: &mut Wave| {
        for b in bits(code, 18) {
            let long = if b { 1125.0 } else { 375.0 };
            pairs(w, &[(OFF, 1500.0 - long), (ON, long)]);
        }
    };
    // the off time of the first bit becomes part of the silence
    assert_eq!(only(&framed(5_500.0, frame, 4), "Legrand", 4).data, code);
}

/// Off then on, four units together.
fn levels(w: &mut Wave, s: &[u8], te: f32) {
    for &x in s {
        let on = x as f32 + 1.0;
        pairs(w, &[(OFF, (4.0 - on) * te), (ON, on * te)]);
    }
}

#[test]
fn chamberlain() {
    // 1 = two units on, 0 = three
    for (symbols, text) in [
        (&[1u8, 2, 1, 1, 2, 2, 0, 0, 1, 0][..], "1011001"),
        (&[1, 2, 1, 1, 2, 0, 2, 1, 0], "10110001"),
        (&[1, 2, 1, 1, 2, 2, 1, 1, 2, 0], "101100110"),
    ] {
        let frame = |w: &mut Wave| {
            w.push((ON, 1000.0));
            levels(w, symbols, 1000.0);
        };
        let h = only(&framed(39_000.0, frame, 3), "Chamberlain Code", 3);
        assert_eq!((h.bits, h.info.note), (text.len(), format!("switches {text}")));
    }
}

#[test]
fn security_plus_1() {
    // counter bits in opposite order, both numbers in base 3, mixed two by two
    let (counter, serial, button) = (0x1234_5678u32, 0x0ABC_DE4u64, 1);
    let fixed = serial * 27 + 9 + 2 * 3 + button;
    let base3 = |mut x: u64| {
        let mut d = [0u8; 20];
        for q in d.iter_mut().rev() {
            *q = (x % 3) as u8;
            x /= 3;
        }
        d
    };
    let (r, f) = (base3(counter.reverse_bits() as u64), base3(fixed));
    let half = |from: usize| {
        let (mut sum, mut s) = (0, Vec::new());
        for k in from..from + 10 {
            sum += r[k];
            s.push(r[k]);
            sum += f[k];
            s.push(sum % 3);
        }
        s
    };
    let mut w = vec![(OFF, 60_000.0)];
    for _ in 0..3 {
        for (start, from) in [(500.0, 0), (1500.0, 10)] {
            w.push((ON, start));
            levels(&mut w, &half(from), 500.0);
            w.push((OFF, 60_000.0));
        }
    }
    let h = only(&w, "Security+ 1.0", 3);
    assert_eq!((h.info.serial, h.info.counter, h.info.button.as_str()), (Some(serial), Some(counter), "Left"));
}

#[test]
fn megacode() {
    let code = 1u128 << 23 | 6 << 19 | 0xBEEF << 3 | 0b101;
    // one pulse per 6 ms: at 5 ms for a 1, at 2 ms for a 0
    let mut w: Wave = Vec::new();
    for _ in 0..3 {
        for b in bits(code, 24) {
            let before = if b { 5000.0 } else { 2000.0 };
            pairs(&mut w, &[(OFF, before), (ON, 1000.0), (OFF, 5000.0 - before)]);
        }
        w.push((OFF, 11_000.0));
    }
    w.insert(0, (OFF, 30_000.0));
    let h = only(&w, "MegaCode", 3);
    assert_eq!((h.data, h.info.serial, h.info.button.as_str(), h.info.note.as_str()), (code, Some(0xBEEF), "5", "facility 6"));
}

#[test]
fn belkorn() {
    // sync, serial, 5 bytes, high counter byte (twice: for odd and even counters), low byte, button
    let d = 0x801u128 << 106 | 0x5_1234_5678 << 70 | 0xA5C3_96 << 46 | 0x5A << 38 | 0x02 << 22 | 0x02 << 14 | 0x34 << 6 | 0b000100;
    let d = d | 0x02 << 30;
    let frame = |w: &mut Wave| {
        for (k, b) in bits(d, 118).enumerate() {
            w.push((k % 2 == 0, if b { 962.0 } else { 481.0 }));
        }
        w.push((ON, 481.0));
    };
    let h = only(&framed(9_000.0, frame, 3), "BelKorn", 3);
    assert_eq!((h.info.serial, h.info.counter, h.info.button.as_str()), (Some(0x5_1234_5678), Some(0x234), "3"));
}

#[test]
fn keyfinder2() {
    let frame = |w: &mut Wave| {
        for (k, b) in bits(0b110_01101_101, 11).enumerate() {
            let (s, l) = if k < 3 { (1500.0, 2500.0) } else { (350.0, 1020.0) };
            pairs(w, &if b { [(ON, s), (OFF, l)] } else { [(ON, l), (OFF, s)] });
        }
    };
    assert_eq!(only(&framed(12_000.0, frame, 3), "Keyfinder 2", 3).info.button, "Green");
}

#[test]
fn ppa() {
    let (slow, fast) = (0x2ABCDEu128 << 6 | 2 << 4 | 5, 0x9C61E4u128 << 4 | 8);
    let word = |w: &mut Wave, d: u128, te: f32| {
        w.push((ON, te));
        for b in bits(d, 28) {
            let low = if b { 2.0 } else { 1.0 };
            pairs(w, &[(OFF, low * te), (ON, (3.0 - low) * te)]);
        }
    };
    let mut w = vec![(OFF, 50_000.0)];
    for _ in 0..4 {
        word(&mut w, slow, 500.0);
        w.push((OFF, 12_260.0));
    }
    for _ in 0..3 {
        // the last slow frame is followed by a shorter silence
        w.last_mut().unwrap().1 = 6_280.0;
        word(&mut w, fast, 250.0);
        w.push((OFF, 6_280.0));
    }
    w.push((OFF, 90_000.0));
    let got = read(&w);
    let h = &got.iter().find(|(h, _)| h.name == "PPA").unwrap().0;
    assert_eq!((h.info.serial, h.info.button.as_str(), h.info.note.as_str()), (Some(0x2ABCDE), "2", "rolling part 9C61E4"));
    assert!(got.iter().all(|(h, _)| h.name == "PPA"), "{got:?}");
}

#[test]
fn honeywell() {
    // CRC by long division over body and 16 zeros
    let body = 0x8_4D2C3_28u32;
    let mut r = (body as u64) << 16;
    for k in (16..48).rev() {
        if r >> k & 1 == 1 {
            r ^= 0x18005 << (k - 16);
        }
    }
    let d = 0xFFFEu128 << 48 | (body as u128) << 16 | r as u128;
    let h = only(&framed(20_000.0, |w| halves(w, d, 64, 142.0, false), 3), "Honeywell 5800", 3);
    assert_eq!((h.info.serial, h.info.note.as_str()), (Some(0x4D2C3), "channel 8, contact closed, reed, battery low"));
}

#[test]
fn marantec() {
    let d = 0x1_3005_1A2Bu64 << 16 | 0x3C00;
    let d = d | crc8_slow(&d.to_be_bytes()[1..7], 0x1D, 1) as u64;
    // the first bit is always 1; its first half can't be told from silence
    let h = only(&framed(11_000.0, |w| halves(w, d as u128, 49, 1000.0, false), 3), "Marantec", 3);
    assert_eq!((h.data as u64, h.info.serial, h.info.button.as_str()), (d, Some(0x51A23C), "B"));
}

#[test]
fn power_smart() {
    // FD, channel 3, "Up", number 1A42 … and the same inverted
    let first = 0xFDu64 << 24 | 1 << (49 + 2 - 32) | 1 << (55 - 32) | 0x42 << 8 >> 8;
    let second = 0xAAu64 << 24 | (!(first >> 8) & 0xFFFF) << 8 | (!first & 0xFF).wrapping_sub(1) & 0xFF;
    let d = (first as u128) << 32 | second as u128;
    let mut w = vec![(OFF, 30_000.0)];
    for _ in 0..3 {
        halves(&mut w, d, 64, 225.0, true);
    }
    w.push((OFF, 90_000.0));
    let got = read(&w);
    assert!(!got.is_empty() && got.iter().all(|(h, _)| h.name == "Power Smart" && h.data == d), "{got:X?}");
    assert_eq!((got[0].0.info.button.as_str(), got[0].0.info.note.as_str()), ("Up", "channel 3"));
}

#[test]
fn revers() {
    let d = 0xFFFF_FFFFu128 << 32 | 0x5A3C96 << 10 | 0x200;
    let h = only(&framed(20_000.0, |w| halves(w, d, 64, 250.0, false), 3), "Revers RB2", 3);
    assert_eq!(h.info.serial, Some(0x3F_FFFF_FFFF & (d >> 10) as u64));
}

#[test]
fn security_plus_2() {
    // counter: 28 bits in opposite order, 18 digits in base 3
    let (counter, number) = (0x0123_4567u32 & 0x0FFF_FFFF, 0x68_42CB_A1A4u64);
    let mut x = reverse(counter as u128, 28);
    let mut t = [0u32; 18];
    for d in t.iter_mut().rev() {
        *d = (x % 3) as u32;
        x /= 3;
    }
    // nine digits for each half
    let digits = [[14, 15, 16, 17, 6, 7, 8, 9, 1], [10, 11, 12, 13, 2, 3, 4, 5, 0]].map(|h| h.map(|k| t[k]));
    let fixed = [(number >> 20) as u32, number as u32 & 0xFFFFF];
    let half = |k: usize| {
        let (d, f) = (digits[k], fixed[k]);
        let order = d[0] << 2 | d[1];
        let invert = d[2] << 2 | d[3];
        let tail = d[4..].iter().fold(0, |n, x| n << 2 | x);
        // what the receiver calls first, second, third
        let want = [f >> 10, f & 0x3FF, tail];
        // place on the air of each, and which places are inverted
        let place = match order {
            0 => [0, 2, 1],
            1 => [1, 2, 0],
            2 | 10 => [0, 1, 2],
            4 | 8 => [2, 0, 1],
            5 => [1, 0, 2],
            _ => [2, 1, 0],
        };
        let flip = match invert {
            0 => 0b110,
            1 => 0b010,
            2 => 0b001,
            4 => 0b111,
            5 | 10 => 0b101,
            6 => 0b011,
            8 => 0b100,
            _ => 0,
        };
        let mut air = [0u32; 3];
        for (w, p) in want.iter().zip(place) {
            air[p] = if flip >> (2 - p) & 1 == 1 { !w & 0x3FF } else { *w };
        }
        let mut data = 0xFu128 << 42 | (k as u128) << 40 | (order as u128) << 34 | (invert as u128) << 30;
        for b in 0..10 {
            for (p, a) in air.iter().enumerate() {
                data |= ((a >> (9 - b) & 1) as u128) << (29 - 3 * b - p);
            }
        }
        data
    };
    let mut w = vec![(OFF, 70_000.0)];
    for _ in 0..3 {
        for k in 0..2 {
            halves(&mut w, half(k), 62, 250.0, false);
            w.push((OFF, 69_000.0));
        }
    }
    let h = only(&w, "Security+ 2.0", 3);
    assert_eq!((h.info.counter, h.info.serial, h.info.button.as_str()), (Some(counter), Some(0x42CB_A1A4), "68"));
}

/// Seven bytes: key, command + checksum, counter, number. Then each is XORed with the one before.
fn somfy_bytes(top: u8, command: u8, counter: u16, number: u32) -> [u8; 7] {
    let n = number.to_le_bytes();
    let c = counter.to_be_bytes();
    let mut b = [top, command << 4, c[0], c[1], n[2], n[1], n[0]];
    let sum = b.iter().fold(0, |s, x| s ^ x ^ x >> 4) & 15;
    b[1] |= sum;
    for k in 1..7 {
        b[k] ^= b[k - 1];
    }
    b
}

#[test]
fn somfy() {
    let send = |b: &[u8]| {
        let mut w = vec![(OFF, 30_000.0)];
        for k in 0..3 {
            let sync = [(ON, 2560.0), (OFF, 2560.0)].repeat(if k == 0 { 2 } else { 7 });
            w.extend(sync);
            pairs(&mut w, &[(ON, 4550.0), (OFF, 640.0)]);
            for x in b {
                halves(&mut w, *x as u128, 8, 640.0, false);
            }
            w.push((OFF, 30_000.0));
        }
        w.push((OFF, 90_000.0));
        w
    };
    let b = somfy_bytes(0xA7, 4, 0x1234, 0xABCDEF);
    let h = only(&send(&b), "Somfy Telis", 3);
    assert_eq!((h.info.serial, h.info.counter, h.info.button.as_str()), (Some(0xABCDEF), Some(0x1234), "Down"));
    let mut b = somfy_bytes(0xA4, 0, 0x1234, 0xABCDEF).to_vec();
    b.extend([1, 2, 3]);
    let h = only(&send(&b), "Somfy Keytis", 3);
    assert_eq!((h.info.serial, h.info.button.as_str(), h.bits), (Some(0xABCDEF), "1", 80));
}

#[test]
fn telcoma() {
    let d = 0xFFu128 << 24 | 0x1A2B3 << 3 | 1;
    let h = only(&framed(25_000.0, |w| halves(w, d, 32, 1270.0, true), 3), "Telcoma Edge", 3);
    assert_eq!((h.data, h.info.serial, h.info.button.as_str()), (d, Some(0x1A2B3), "1"));
}

#[test]
fn came_atomo() {
    let mut w = vec![(OFF, 72_000.0)];
    for count in 1..5u8 {
        let mut x = [count, 0x12, 0x34, 0x0A, 0xBC, 0xDE, 0xF0, 0x20];
        // the count starts a shift register; its top bit flips the bits that follow
        let mut r = (128 - count as u32) & 0x7F;
        for k in 8..59 {
            let feed = (r >> 3 & 1) ^ (r >> 4 & 1);
            r = (r << 1 | feed) & 0xFF;
            x[k / 8] ^= ((r >> 7) as u8) << (7 - k % 8);
        }
        x[0] = (x[0] ^ 5) & 0x7F;
        let d = !(u64::from_be_bytes(x) >> 4) & (1 << 60) - 1 | 1 << 60;
        // inverted once more on the air: 1 is on→off. A long pulse starts the frame.
        halves(&mut w, d as u128, 62, 600.0, true);
        w.push((OFF, 12_000.0));
    }
    w.push((OFF, 90_000.0));
    let h = only(&w, "CAME Atomo", 4);
    assert_eq!((h.info.serial, h.info.counter, h.info.button.as_str()), (Some(0x0ABC_DEF0), Some(0x1234), "2"));
}

#[test]
fn came_twee() {
    let code = 0x0BEB_5DA0u32 & !0xF;
    let mut w = vec![(OFF, 30_000.0)];
    for k in 0..15u32 {
        // the lowest digit counts; all others are XORed with a repeated digit pair
        let mask = (0..3).fold(k * 0x11, |m, b| m | (0x0E + 0x0F * k) << (8 * b + 8));
        let lo = code ^ mask;
        let d = 0x3FFF72u128 << 32 | lo as u128;
        halves(&mut w, d, 54, 500.0, true);
        w.push((OFF, 25_000.0));
    }
    w.push((OFF, 90_000.0));
    let h = only(&w, "CAME TWEE", 15);
    assert_eq!((h.data, h.info.button.as_str()), (code as u128, "A"));
}

/// Pieces of 208 µs.
fn pieces(w: &mut Wave, d: u128, n: usize) {
    w.extend(bits(d, n).map(|b| (b, 208.0)));
}

#[test]
fn nero_radio_rolling_forms() {
    // long range: known start, 176 pieces of contents
    let mut w = vec![(OFF, 30_000.0)];
    for _ in 0..2 {
        w.extend([(ON, 208.0), (OFF, 208.0)].repeat(33));
        pairs(&mut w, &[(ON, 400.0), (OFF, 1240.0)]);
        pieces(&mut w, 0x54C, 11);
        for s in [0x896Cu128, 0x7435, 0xCF7C, 0x117B, 0x22DE, 0x3754, 0x43AB, 0x5791, 0x6A87, 0x76C2, 0x8DB1, 0x9B94, 0xA9C3, 0xB433, 0xD54B] {
            pieces(&mut w, s, 16);
        }
        w.push((OFF, 5_000.0));
    }
    w.push((OFF, 90_000.0));
    assert_eq!(only(&w, "Nero Radio long range", 2).data, 0x22DE_3754_43AB_5791_6A87_76C2_8DB1_9B94);

    // normal: words of 4 data and 3 check bits, on→off is 1; then the last byte once more
    let code = 0x1234_5678_9ABC_DEF0u128;
    let word = |x: u128| x << 3 | [7, 6, 5, 3].iter().enumerate().fold(0, |c, (k, p)| c ^ p * (x >> k & 1));
    let mut w = vec![(OFF, 30_000.0)];
    for _ in 0..2 {
        w.extend([(ON, 208.0), (OFF, 208.0)].repeat(46));
        pairs(&mut w, &[(ON, 208.0), (OFF, 830.0)]);
        pieces(&mut w, 0xE24, 12);
        for k in (0..16).rev() {
            halves(&mut w, word(code >> (4 * k) & 15), 7, 208.0, true);
        }
        pieces(&mut w, word(code >> 4 & 15), 7);
        pieces(&mut w, 0, 1);
        pieces(&mut w, word(code & 15), 7);
        w.push((OFF, 5_000.0));
    }
    w.push((OFF, 90_000.0));
    assert_eq!(only(&w, "Nero Radio rolling", 2).data, code);
}

// ---------- contents

fn info(name: &str, d: u128, n: usize) -> protocols::Info {
    (PROTOCOLS.iter().find(|p| p.name == name).unwrap().read)(d, n).unwrap()
}

/// Ditec and Prastel: mixes seven bytes the way the remote does.
fn mix(mut b: [u8; 7]) -> u128 {
    let times = |x: u8, n: u32| (0..n).fold(x as u32, |x, _| (x * 21 + 1) & 0xFF) as u8;
    b[5] ^= 0xA7;
    b[6] = times(b[6] ^ 0x69, b[5] as u32);
    b[5] = times(b[5], 254) ^ b[6] >> 7;
    let mut b = b.map(u8::reverse_bits);
    b[2] = (!b[2]).rotate_left(4) & 0xDF;
    let low = b[2..].iter().fold(0u128, |n, x| n << 8 | *x as u128);
    // turned by three places; what falls off the top is always the same
    (b[0] as u128) << 48 | (b[1] as u128) << 40 | low << 3 & 0xFF_FFFF_FFFF
}

#[test]
fn ditec_and_prastel_contents() {
    for (lo, hi) in [(0x34, 0x12), (0xFF, 0x00), (0x00, 0xFF)] {
        // number in bytes 0, 4, 1, 3; button in 2; counter in 5 and 6
        let i = info("Ditec GOL4", mix([0x11, 0x33, 0xF2, 0x44, 0x22, lo, hi]) >> 2, 54);
        assert_eq!((i.serial, i.button.as_str(), i.counter), (Some(0x1122_3344), "2", Some((hi as u32) << 8 | lo as u32)));
        let d = mix([0, 0x50, 0x76, 0x78, 0x3D, lo, hi]);
        // 42 of the 54 bits are sent
        let sent = (d >> 32 & 0xFFF) << 30 | d >> 2 & 0x3FFF_FFFF;
        let i = info("Prastel", sent, 42);
        assert_eq!((i.serial, i.button.as_str(), i.counter), (Some(0x35678), "2", Some((hi as u32) << 8 | lo as u32)));
    }
}

#[test]
fn keeloq_contents() {
    // sent lowest bit first: encrypted part, number, button
    let i = info("KeeLoq", reverse(0x5_0ABCDEF_12345678, 64), 64);
    assert_eq!((i.serial, i.button.as_str(), i.counter), (Some(0x0ABCDEF), "5", None));
}

#[test]
fn other_contents() {
    let i = info("Dooya", 0xE1DC03 << 16 | 0x05_55, 40);
    assert_eq!((i.serial, i.button.as_str(), i.note.as_str()), (Some(0xE1DC03), "Stop", "single channel"));
    let i = info("Holtek HT12X", 0b1010_0101_1101, 12);
    assert_eq!((i.button.as_str(), i.note.as_str()), ("3", "switches 10100101"));
    assert_eq!(info("Holtek HT12X", 0b1010_0101_0011, 12).button, "pattern 0011");
    let i = info("BETT", 0b11_10_00_11_10_00_11_10_00, 18);
    assert_eq!(i.note, "switches +0−+0−+0−");
    let philips = |d| info("Philips fan", d, 40);
    let i = philips(0x12_3456_7E0E);
    assert_eq!((i.serial, i.button.as_str(), i.sure), (Some(0x123456), "Light on", true));
    // the next press: only the counter and the check differ
    assert_eq!(philips(0x12_3456_7D0D).button, "Light on");
    assert_eq!(philips(0x12_3456_AC_DC).button, "Fan 2");
    assert!((table("Philips fan").read)(0x12_3456_7E0F, 40).is_none());
    let i = info("Magellan", (0x12_3456u128 << 8 | crc8_slow(&[0x12, 0x34, 0x56], 0x31, 0) as u128) & 0xFFFF_FFFF, 32);
    assert_eq!(i.serial, Some(0x2C48));
    assert!((PROTOCOLS.iter().find(|p| p.name == "Magellan").unwrap().read)(0x12345600, 32).is_none());
}

// ---------- whole chain, from radio signal to list

const RATE: f64 = 1_024_000.0;

/// Adds a transmission. OOK: carrier on and off. FSK: always on, `shift` Hz up or down.
fn transmit(iq: &mut [C32], at: f64, w: &Wave, hz: f64, amp: f32, shift: Option<f64>) {
    let (mut t, mut phase) = (at * RATE, 0.0f64);
    for &(on, us) in w {
        let end = t + us as f64 * 1e-6 * RATE;
        for x in iq.iter_mut().take(end as usize).skip(t as usize) {
            phase += (hz + shift.map_or(0.0, |s| if on { s } else { -s })) / RATE * std::f64::consts::TAU;
            if on || shift.is_some() {
                *x += C32::new(phase.cos() as f32, phase.sin() as f32) * amp;
            }
        }
        t = end;
    }
}

fn noise(seconds: f64, sigma: f64, seed: u64) -> Vec<C32> {
    let mut rng = Rng(seed);
    (0..(seconds * RATE) as usize).map(|_| C32::new((rng.gauss() * sigma) as f32, (rng.gauss() * sigma) as f32)).collect()
}

fn receive(iq: &[C32]) -> RemoteStatus {
    let mut r = Receiver::default();
    let mut last = RemoteStatus::default();
    // blocks of an odd size, so that frames fall across their borders
    for b in iq.chunks(50_021) {
        last = r.process(b, RATE, 433.92e6, 0.0).unwrap_or(last);
    }
    last
}

pub fn table(name: &str) -> &'static Protocol {
    PROTOCOLS.iter().find(|p| p.name == name).unwrap()
}

#[test]
fn counts_presses_and_repeats() {
    let mut iq = noise(4.0, 0.01, 1);
    let w = send(table("Princeton"), 0x7C5703, 24, 10);
    transmit(&mut iq, 0.3, &w[1..w.len() - 2].to_vec(), 73_000.0, 0.15, None);
    transmit(&mut iq, 2.3, &w[1..w.len() - 2].to_vec(), 73_000.0, 0.15, None);
    let s = receive(&iq);
    assert_eq!(s.received, 2, "{:#?}", s.messages);
    for m in &s.messages {
        assert_eq!((m.name, m.code, m.frames), ("Princeton", 0x7C5703, 10));
        assert!((m.freq_hz - 433.993e6).abs() < 3e3, "{}", m.freq_hz);
        assert!((m.level_db + 16.5).abs() < 1.5, "{}", m.level_db);
    }
}

/// Each press of the Philips remote has its own counter, so two quick ones are two lines. The frames
/// follow each other without a silence, after an extra long start.
#[test]
fn philips_fan_presses() {
    let mut iq = noise(3.0, 0.01, 1);
    for (at, code) in [(0.3, 0x12_3456_7E0Eu128), (0.75, 0x12_3456_7D0D)] {
        let mut w = send(table("Philips fan"), code, 40, 5);
        w.truncate(w.len() - 3);
        w.splice(..1, [(ON, 7750.0), (OFF, 2548.0)]);
        transmit(&mut iq, at, &w, -1_000.0, 0.15, None);
    }
    let s = receive(&iq);
    let got: Vec<_> = s.messages.iter().map(|m| (m.name, m.info.button.as_str(), m.code, m.frames)).collect();
    assert_eq!(got, [("Philips fan", "Light on", 0x12_3456_7D0D, 5), ("Philips fan", "Light on", 0x12_3456_7E0E, 5)]);
}

/// Two remotes at the same moment on different frequencies, one a hundred times weaker, beside a
/// carrier that is always there.
#[test]
fn two_remotes_and_a_carrier() {
    let mut iq = noise(2.0, 0.002, 2);
    let (a, b) = (table("CAME"), table("Dooya"));
    transmit(&mut iq, 0.4, &send(a, 0x216, 12, 12), -250_000.0, 0.3, None);
    transmit(&mut iq, 0.4, &send(b, 0xA1B2C3_0155, 40, 6), 180_000.0, 0.03, None);
    transmit(&mut iq, 0.0, &vec![(ON, 2e6)], 400_000.0, 0.2, None);
    let s = receive(&iq);
    let mut names: Vec<_> = s.messages.iter().map(|m| (m.name, m.code)).collect();
    names.sort();
    assert_eq!(names, [("CAME", 0x216), ("Dooya", 0xA1B2C3_0155)]);
}

#[test]
fn frequency_shift() {
    for shift in [2_400.0, 9_000.0, -5_000.0] {
        let mut iq = noise(1.5, 0.004, 3);
        let w = send(table("Ansonic"), 0x55A, 12, 10);
        let n = w.len();
        // without the long silence at both ends: the carrier is only on while sending
        transmit(&mut iq, 0.4, &w[1..n - 2].to_vec(), 40_000.0, 0.2, Some(shift));
        let s = receive(&iq);
        assert!(s.messages.iter().any(|m| m.name == "Ansonic" && m.code == 0x55A && m.fsk), "{shift}: {:#?}", s.messages);
        assert_eq!(s.received, 1, "{shift}: {:#?}", s.messages);
    }
}

/// Two presses of a lamp remote at 2.4 GHz, off the middle, among Wi-Fi-like bursts of noise.
pub fn lamp_presses(rate: f64) -> Vec<C32> {
    let mut rng = Rng(6);
    let mut iq: Vec<C32> = (0..(2.4 * rate) as usize).map(|_| C32::new((rng.gauss() * 0.01) as f32, (rng.gauss() * 0.01) as f32)).collect();
    for k in 0..40 {
        let at = ((0.05 + 0.055 * k as f64) * rate) as usize;
        for x in iq.iter_mut().skip(at).take((0.0007 * rate) as usize) {
            *x += C32::new((rng.gauss() * 0.1) as f32, (rng.gauss() * 0.1) as f32);
        }
    }
    for (start, counter, command, value) in [(0.3, 7, 0x3A, 75), (1.3, 8, 0x34, 0)] {
        let bits = lamp::tests::frame([1, 2, 3, 4, 5], 1, counter, command, value);
        for n in 0..40 {
            let (at, mut phase, mut smooth) = (((start + n as f64 * 0.00598) * rate) as usize, 0.0f64, 0.0f64);
            for k in 0..(bits.len() as f64 * 1e-6 * rate) as usize {
                let b = bits[(k as f64 / rate * 1e6) as usize];
                // the edges of the bits are rounded
                smooth += ((if b { 273e3 } else { -273e3 }) - smooth) * (3.5e6 / rate).min(1.0);
                phase += std::f64::consts::TAU * (60e3 + smooth) / rate;
                iq[at + k] += C32::new(phase.cos() as f32, phase.sin() as f32) * 0.08;
            }
        }
    }
    iq
}

/// At the sample rate of the app and at a HackRF one.
#[test]
fn lamp_remote() {
    for rate in [2_400_000.0, 8_000_000.0] {
        let iq = lamp_presses(rate);
        let mut r = Receiver::default();
        let mut s = RemoteStatus::default();
        for b in iq.chunks(100_003) {
            s = r.process(b, rate, lamp::FREQ as f64, 0.0).unwrap_or(s);
        }
        assert_eq!(s.received, 2, "{rate}: {:#?}", s.messages);
        let m = &s.messages;
        assert_eq!((m[0].info.button.as_str(), m[0].info.counter), ("On, switch 1", Some(8)));
        assert_eq!((m[1].info.button.as_str(), m[1].info.note.as_str()), ("−", "lamps of switch 1, level 75 %"));
        assert!(m.iter().all(|m| m.frames >= 32 && (m.level_db + 21.9).abs() < 1.5), "{rate}: {:?}", m.iter().map(|m| (m.frames, m.level_db)).collect::<Vec<_>>());
    }
}

/// Weak presses beside the constant offset of the receiver and with 8-bit samples, as from a HackRF
/// with low gain.
#[test]
fn weak_lamp_remote() {
    let rate = 2_400_000.0;
    let mut out = Vec::new();
    for amp in [0.05, 0.03, 0.02, 0.015] {
        let mut rng = Rng(11);
        let mut iq: Vec<C32> = (0..(1.2 * rate) as usize).map(|_| C32::new((rng.gauss() * 0.003) as f32, (rng.gauss() * 0.003) as f32)).collect();
        let bits = lamp::tests::frame([1, 2, 3, 4, 5], 1, 9, 0x34, 0);
        for n in 0..40 {
            let (at, mut phase) = (((0.3 + n as f64 * 0.00598) * rate) as usize, 0.0f64);
            for k in 0..(bits.len() as f64 * 1e-6 * rate) as usize {
                phase += std::f64::consts::TAU * (10e3 + if bits[(k as f64 / rate * 1e6) as usize] { 273e3 } else { -273e3 }) / rate;
                iq[at + k] += C32::new(phase.cos() as f32, phase.sin() as f32) * amp;
            }
        }
        for x in &mut iq {
            *x = C32::new(((x.re + 0.02) * 128.0).round() / 128.0, ((x.im - 0.015) * 128.0).round() / 128.0);
        }
        let mut r = Receiver::default();
        let mut s = RemoteStatus::default();
        for b in iq.chunks(100_003) {
            s = r.process(b, rate, lamp::FREQ as f64, 0.0).unwrap_or(s);
        }
        out.push(s.messages.front().map_or(0, |m| m.frames));
    }
    assert!(out[..3].iter().all(|n| *n >= 36), "{out:?}");
}

/// A strong press while Wi-Fi is busy most of the time.
#[test]
fn lamp_remote_during_wifi() {
    let rate = 2_400_000.0;
    let mut rng = Rng(12);
    let mut iq = Vec::new();
    while iq.len() < (1.2 * rate) as usize {
        let (on, off) = (200e-6 + rng.next() * 2e-3, 30e-6 + rng.next() * 300e-6);
        let amp = 0.01 + rng.next() * 0.04;
        for (time, amp) in [(on, amp), (off, 0.002)] {
            iq.extend((0..(time * rate) as usize).map(|_| C32::new((rng.gauss() * amp) as f32, (rng.gauss() * amp) as f32)));
        }
    }
    let bits = lamp::tests::frame([1, 2, 3, 4, 5], 1, 9, 0x34, 0);
    for n in 0..40 {
        let (at, mut phase) = (((0.3 + n as f64 * 0.00598) * rate) as usize, 0.0f64);
        for k in 0..(bits.len() as f64 * 1e-6 * rate) as usize {
            phase += std::f64::consts::TAU * (10e3 + if bits[(k as f64 / rate * 1e6) as usize] { 273e3 } else { -273e3 }) / rate;
            iq[at + k] += C32::new(phase.cos() as f32, phase.sin() as f32) * 0.3;
        }
    }
    let found = lamp::find(&iq, rate).len();
    assert!(found >= 36, "{found}");
}

/// A held button counts on by itself after 40 frames, which is still one press.
#[test]
fn held_lamp_remote() {
    let rate = 2_400_000.0;
    let mut rng = Rng(13);
    let mut iq: Vec<C32> = (0..(1.4 * rate) as usize).map(|_| C32::new((rng.gauss() * 0.003) as f32, (rng.gauss() * 0.003) as f32)).collect();
    for n in 0..120 {
        let bits = lamp::tests::frame([1, 2, 3, 4, 5], 1, 9 + (n >= 40) as u8, 0x42, 0);
        let (at, mut phase) = (((0.3 + n as f64 * 0.00598) * rate) as usize, 0.0f64);
        for k in 0..(bits.len() as f64 * 1e-6 * rate) as usize {
            phase += std::f64::consts::TAU * if bits[(k as f64 / rate * 1e6) as usize] { 273e3 } else { -273e3 } / rate;
            iq[at + k] += C32::new(phase.cos() as f32, phase.sin() as f32) * 0.1;
        }
    }
    let mut r = Receiver::default();
    let mut s = RemoteStatus::default();
    for b in iq.chunks(100_003) {
        s = r.process(b, rate, lamp::FREQ as f64, 0.0).unwrap_or(s);
    }
    assert_eq!(s.received, 1);
    assert_eq!((s.messages[0].info.button.as_str(), s.messages[0].info.counter), ("Sun (held)", Some(9)));
    assert!(s.messages[0].frames >= 118, "{}", s.messages[0].frames);
}

#[test]
fn unknown_signals_are_described() {
    let mut iq = noise(1.5, 0.004, 4);
    let mut w: Wave = Vec::new();
    for _ in 0..3 {
        for b in bits(0xB3A5_96C1_7D, 40) {
            pairs(&mut w, &[(ON, 220.0), (OFF, if b { 1900.0 } else { 3100.0 })]);
        }
        pairs(&mut w, &[(ON, 220.0), (OFF, 9_000.0)]);
    }
    transmit(&mut iq, 0.3, &w, 10_000.0, 0.2, None);
    let s = receive(&iq);
    assert_eq!(s.received, 1, "{:#?}", s.messages);
    let m = &s.messages[0];
    assert!(m.name == "Unknown" && m.info.note.starts_with("41 pulses, on 2") && !m.known(), "{m:?}");
}

#[test]
fn noise_gives_nothing() {
    assert_eq!(receive(&noise(8.0, 0.05, 9)).received, 0);
}

/// Random pulses of the usual lengths: nothing that needs no second frame may come out.
#[test]
fn random_pulses_are_not_believed() {
    let mut rng = Rng(8);
    let mut found = Vec::new();
    for _ in 0..200 {
        let mut on = true;
        let w: Wave = (0..2000)
            .map(|_| {
                on = !on;
                let long = !on && rng.next() < 0.03;
                (on, if long { 4000.0 + 20_000.0 * rng.next() as f32 } else { 150.0 + 1200.0 * rng.next() as f32 })
            })
            .collect();
        found.extend(read(&w).into_iter().filter(|(h, _)| h.info.sure || h.bits >= LONG_CODE).map(|(h, _)| h.name));
    }
    assert!(found.is_empty(), "{found:?}");
}
