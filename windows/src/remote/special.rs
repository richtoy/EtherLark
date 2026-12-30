//! The remotes whose signal isn't plain pulse width coding: three-level symbols, Manchester code,
//! codes in two parts. One function each; every function goes through the whole pulse train.
//!
//! Sources and limits are the same as in [`super::protocols`].

use super::pulse::{self, Last, LONG, OFF, ON, Order, Pulse, Pwm, chips, manchester, number, reverse, runs};
use super::protocols::{Info, crc8, named};

/// A code found in the pulse train.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub name: &'static str,
    pub used: &'static str,
    pub rolling: bool,
    pub data: u128,
    pub bits: usize,
    pub info: Info,
    /// index of the first pulse and of the one after the last
    pub first: usize,
    pub end: usize,
    /// shortest pulse, µs
    pub short_us: f32,
    pub misfit: f32,
}

/// Name, use and kind of a format, to make its hits.
struct Kind(&'static str, &'static str, bool);

impl Kind {
    fn hit(&self, data: u128, bits: usize, info: Info, span: (usize, usize), short_us: f32, misfit: f32) -> Hit {
        Hit { name: self.0, used: self.1, rolling: self.2, data, bits, info, first: span.0, end: span.1, short_us, misfit }
    }
}

/// Every format in this file.
pub const ALL: [fn(&[Pulse], &mut Vec<Hit>); 19] = [
    intertechno, legrand, chamberlain, security_plus_1, megacode, belkorn, keyfinder2, ppa, honeywell, marantec, power_smart, revers_rb2,
    security_plus_2, somfy, telcoma, came_atomo, came_twee, nero_long, nero_rolling,
];

fn near(q: Option<&Pulse>, on: bool, us: f32, tol: f32) -> bool {
    q.is_some_and(|q| q.on == on && (q.us - us).abs() < tol)
}
fn silence(q: Option<&Pulse>, least: f32) -> bool {
    q.is_none_or(|q| !q.on && q.us >= least)
}
fn sure(i: Info) -> Info {
    Info { sure: true, ..i }
}
fn id(serial: u128, button: impl Into<String>) -> Info {
    Info { serial: Some(serial as u64), button: button.into(), ..Default::default() }
}

/// Self-learning sockets. A bit is two pulses: short + long pause is 0, long + short is 1.
/// Both short is a dimmer command, with four more bits for the level.
fn intertechno(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Intertechno V3", "sockets, lamps (KlikAanKlikUit)", false);
    for i in 0..p.len() {
        if p[i].on || p[i].us < 7900.0 || !near(p.get(i + 1), ON, 275.0, 150.0) || !near(p.get(i + 2), OFF, 2750.0, 500.0) {
            continue;
        }
        let (mut k, mut d, mut n) = (i + 3, 0u128, 0);
        while let [a, b, c, e, ..] = p[k.min(p.len())..] {
            let long = |q: Pulse| q.us > 700.0;
            if !near(Some(&a), ON, 275.0, 160.0) || !near(Some(&c), ON, 275.0, 160.0) || b.us > 1800.0 || e.us > 1800.0 || n == 36 {
                break;
            }
            match (long(b), long(e)) {
                (true, false) => d = d << 1 | 1,
                (false, true) => d <<= 1,
                (false, false) if n == 27 => d <<= 1,
                _ => break,
            }
            n += 1;
            k += 4;
        }
        // stop pulse
        if !(n == 32 || n == 36) || !near(p.get(k), ON, 275.0, 160.0) || !silence(p.get(k + 1), 3000.0) {
            continue;
        }
        let dim = n == 36;
        let low = if dim { d >> 4 } else { d };
        let to = if low >> 5 & 1 == 1 { "all".into() } else { format!("{:04b}", low & 15) };
        let button = match (dim, low >> 4 & 1) {
            (true, _) => format!("Dim {} %", (d & 15) * 100 / 15),
            (_, 1) => "On".into(),
            _ => "Off".into(),
        };
        out.push(K.hit(d, n, Info { note: format!("unit {to}"), ..id(low >> 6 & 0x3FF_FFFF, button) }, (i, k + 1), 275.0, 0.1));
    }
}

/// The first bit has no off time: the silence stands in for it.
fn legrand(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Legrand", "doorbells", false);
    const PWM: Pwm = Pwm {
        order: Order::OffOn,
        zero: (1125.0, 375.0),
        one: (375.0, 1125.0),
        lead: &[(OFF, 4800.0, LONG), (ON, 225.0, 1500.0)],
        last: Last::Stop,
        bits: &[17],
        gap: 6000.0,
        clock: (0.8, 1.25),
    };
    for i in 0..p.len() {
        if let Some(f) = PWM.read(p, i) {
            let first = (p[i + 1].us > 750.0 * f.clock) as u128;
            out.push(K.hit(first << 17 | f.data, 18, Info::default(), (f.first, f.end), 375.0 * f.clock, f.misfit));
        }
    }
}

/// Symbols of four units, off then on: 3+1, 2+2 or 1+3. Returns 0, 1, 2 for these, and the end.
fn three_level(p: &[Pulse], start: usize, te: f32) -> (Vec<u8>, usize) {
    let (mut s, mut k) = (Vec::new(), start);
    while let [a, b, ..] = p[k.min(p.len())..] {
        let on = (b.us / te).round();
        if a.on || !(1.0..=3.0).contains(&on) || (b.us - on * te).abs() > 0.4 * te || (a.us - (4.0 - on) * te).abs() > 0.45 * te {
            break;
        }
        s.push(on as u8 - 1);
        k += 2;
    }
    (s, k)
}

/// Seven, eight or nine switches, with fixed symbols (0) at places that tell which.
fn chamberlain(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Chamberlain Code", "garage doors (USA)", false);
    for i in 0..p.len() {
        if p[i].on || p[i].us < 30_000.0 || !near(p.get(i + 1), ON, 1000.0, 250.0) {
            continue;
        }
        let (s, end) = three_level(p, i + 2, 1000.0);
        if !silence(p.get(end), 5000.0) {
            continue;
        }
        let bits: Vec<u8> = match s[..] {
            [a, b, c, d, e, f, 0, 0, g, 0] => vec![a, b, c, d, e, f, g],
            // the sixth switch doesn't exist: always off
            [a, b, c, d, e, 0, f, g, 0] => vec![a, b, c, d, e, 2, f, g],
            [a, b, c, d, e, f, g, h, j, 0] => vec![a, b, c, d, e, f, g, h, j],
            _ => continue,
        };
        if bits.contains(&0) {
            continue;
        }
        let bits: Vec<bool> = bits.iter().map(|&b| b == 1).collect();
        let text: String = bits.iter().map(|&b| if b { '1' } else { '0' }).collect();
        out.push(K.hit(number(&bits), bits.len(), Info { note: format!("switches {text}"), ..Default::default() }, (i, end), 1000.0, 0.1));
    }
}

/// Security+ 1.0: two packets of 21 three-level symbols. Counter and number are woven into each
/// other, and every symbol of the number has the sum of the ones before added to it.
fn security_plus_1(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Security+ 1.0", "garage doors (USA)", true);
    // (packet, first pulse, end, symbols)
    let mut packets: Vec<(usize, usize, usize, Vec<u8>)> = Vec::new();
    for i in 0..p.len() {
        if p[i].on || p[i].us < 20_000.0 {
            continue;
        }
        let which = if near(p.get(i + 1), ON, 500.0, 250.0) {
            0
        } else if near(p.get(i + 1), ON, 1500.0, 250.0) {
            1
        } else {
            continue;
        };
        let (s, end) = three_level(p, i + 2, 500.0);
        if s.len() == 20 && silence(p.get(end), 5000.0) {
            packets.push((which, i, end, s));
        }
    }
    let mut k = 0;
    while k + 1 < packets.len() {
        let (a, b) = (&packets[k], &packets[k + 1]);
        if a.0 == b.0 || b.1 != a.2 {
            k += 1;
            continue;
        }
        let (one, two) = if a.0 == 0 { (a, b) } else { (b, a) };
        let (mut rolling, mut fixed) = (0u64, 0u64);
        for s in [&one.3, &two.3] {
            let mut sum = 0;
            for x in s.chunks(2) {
                sum += x[0] as u64;
                let digit = (60 + x[1] as u64 - sum) % 3;
                sum += digit;
                rolling = rolling * 3 + x[0] as u64;
                fixed = fixed * 3 + digit;
            }
        }
        let counter = reverse(rolling as u128 & 0xFFFF_FFFF, 32);
        let info = if fixed / 9 % 3 == 0 {
            // a keypad: its number and the PIN typed on it. The PIN is not shown.
            Info { note: "keypad (PIN not shown)".into(), ..id((fixed / 27 % 2187) as u128, "") }
        } else {
            id((fixed / 27) as u128, ["Middle", "Left", "Right"][(fixed % 3) as usize])
        };
        out.push(K.hit((fixed as u128) << 32 | counter, 42, sure(Info { counter: Some(counter as u32), ..info }), (a.1, b.2), 500.0, 0.1));
        k += 2;
    }
}

/// One pulse of 1 ms in every 6 ms; its place in there is the bit.
fn megacode(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("MegaCode", "gates, garage doors (USA)", false);
    for i in 0..p.len() {
        if p[i].on || p[i].us < 9600.0 || !near(p.get(i + 1), ON, 1000.0, 250.0) {
            continue;
        }
        let (mut d, mut n, mut k) = (1u128, 1, i + 2);
        while n < 24 && !p.get(k).is_none_or(|q| q.on) && near(p.get(k + 1), ON, 1000.0, 250.0) {
            // a pulse 3 ms earlier or later than the last one
            let low = p[k].us - if d & 1 == 1 { 0.0 } else { 3000.0 };
            match low {
                4200.0..5800.0 => d = d << 1 | 1,
                1200.0..2800.0 => d <<= 1,
                _ => break,
            }
            n += 1;
            k += 2;
        }
        if n == 24 && silence(p.get(k), 9000.0) {
            let info = Info { note: format!("facility {:X}", d >> 19 & 15), ..id(d >> 3 & 0xFFFF, format!("{:X}", d & 7)) };
            out.push(K.hit(d, 24, info, (i, k), 1000.0, 0.1));
        }
    }
}

/// Every pulse *and* every pause is a bit: short 0, long 1.
fn belkorn(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("BelKorn", "gates", true);
    for i in 0..p.len() {
        if p[i].on || p[i].us < 2500.0 || p.len() < i + 119 {
            continue;
        }
        let q = &p[i + 1..i + 119];
        if !q.iter().all(|q| (300.0..1150.0).contains(&q.us)) {
            continue;
        }
        let d = q.iter().fold(0, |d, q| d << 1 | (q.us > 721.0) as u128);
        let part = |from: usize, n: usize| d >> (118 - from - n) & ((1 << n) - 1);
        if part(0, 12) != 0x801 || part(112, 6).count_ones() != 1 {
            continue;
        }
        let low = part(104, 8);
        let high = part(if low & 1 == 1 { 88 } else { 96 }, 8);
        let info = Info { counter: Some((high << 8 | low) as u32), ..id(part(12, 36), (part(112, 6).trailing_zeros() + 1).to_string()) };
        out.push(K.hit(d, 118, sure(info), (i, i + 119), 481.0, 0.1));
    }
}

/// Three wide bits, then eight narrow ones.
fn keyfinder2(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Keyfinder 2", "key finders", false);
    'next: for i in 0..p.len() {
        let (mut d, mut k) = (0, i);
        for n in 0..11 {
            let (short, long, tol) = if n < 3 { (1500.0, 2500.0, 360.0) } else { (350.0, 1020.0, 180.0) };
            // the pause of the last bit may run on
            let pause = |us| near(p.get(k + 1), OFF, us, tol) || n == 10 && silence(p.get(k + 1), us);
            if near(p.get(k), ON, short, tol) && pause(long) {
                d = d << 1 | 1;
            } else if near(p.get(k), ON, long, tol) && pause(short) {
                d <<= 1;
            } else {
                continue 'next;
            }
            k += 2;
        }
        let info = Info { button: named(d & 7, &["", "", "", "Purple", "Blue", "Green", "Red"]), ..Default::default() };
        out.push(K.hit(d, 11, info, (i, k - 1), 350.0, 0.1));
    }
}

/// A slow frame with the serial number, repeated, then a fast one with the rolling code.
fn ppa(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("PPA", "gates", true);
    const SLOW: Pwm = Pwm {
        order: Order::OffOn,
        zero: (500.0, 1000.0),
        one: (1000.0, 500.0),
        lead: &[(OFF, 8500.0, LONG), (ON, 350.0, 700.0)],
        last: Last::Stop,
        bits: &[28],
        gap: 0.0,
        clock: (0.85, 1.18),
    };
    const FAST: Pwm = Pwm { zero: (250.0, 500.0), one: (500.0, 250.0), lead: &[(OFF, 4500.0, 13_500.0), (ON, 150.0, 350.0)], ..SLOW };
    let mut slow: Option<pulse::Frame> = None;
    for i in 0..p.len() {
        if let Some(f) = SLOW.read(p, i).filter(|f| f.data & 15 == 5) {
            // keep the first of the same ones
            slow = Some(match slow {
                Some(s) if s.data == f.data => pulse::Frame { end: f.end, ..s },
                _ => f,
            });
        } else if let (Some(s), Some(f)) = (slow, FAST.read(p, i).filter(|f| f.data & 15 == 8)) {
            if f.first >= s.end {
                let info = Info { note: format!("rolling part {:06X}", f.data >> 4), ..id(s.data >> 6, format!("{:X}", s.data >> 4 & 3)) };
                out.push(K.hit(s.data << 28 | f.data, 56, sure(info), (s.first, f.end), 250.0, s.misfit));
            }
        }
    }
}

/// All readings of the runs with half-bit time `te`: with the first half bit inside the silence
/// (`true`) or after it.
fn each_run(p: &[Pulse], te: f32, least: usize, mut f: impl FnMut(Vec<bool>, bool, (usize, usize), f32)) {
    for (i, end, c, err) in runs(p, te, least) {
        f(manchester(&c), true, (i - 1, end), err);
        f(manchester(&c[1..]), false, (i - 1, end), err);
    }
}

/// 5800-series alarm sensors: 16 bits of preamble, 4 of channel, 20 of serial number, 8 of state, CRC.
fn honeywell(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Honeywell 5800", "alarm sensors", false);
    fn crc(bytes: &[u8], poly: u16) -> u16 {
        bytes.iter().fold(0, |crc, &b| (0..8).fold(crc ^ (b as u16) << 8, |c, _| if c & 0x8000 != 0 { c << 1 ^ poly } else { c << 1 }))
    }
    each_run(p, 141.0, 100, |b, _, span, err| {
        for w in b.windows(62) {
            // the first two bits are often lost
            let d = number(w);
            let body = (d >> 16) as u32;
            let poly = match body >> 28 {
                2 | 4 | 10 => 0x8050,
                8 => 0x8005,
                _ => continue,
            };
            if d >> 48 != 0x3FFE || crc(&body.to_be_bytes(), poly) != d as u16 {
                continue;
            }
            let mut n = format!("channel {}, contact {}", body >> 28, if body >> 7 & 1 == 1 { "open" } else { "closed" });
            for (bit, t) in [(6, "tamper"), (5, "reed"), (4, "alarm"), (3, "battery low"), (2, "sign of life")] {
                if body >> bit & 1 == 1 {
                    n += ", ";
                    n += t;
                }
            }
            out.push(K.hit(d & 0xFFFF_FFFF_FFFF, 48, sure(Info { note: n, ..id(body as u128 >> 8 & 0xFFFFF, "") }), span, 141.0, err));
            break;
        }
    });
}

fn marantec(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Marantec", "garage doors", false);
    each_run(p, 1000.0, 60, |b, in_silence, span, err| {
        let d = number(&b);
        if in_silence && b.len() == 49 && crc8(&(d as u64).to_be_bytes()[1..7], 0x1D, 1) == d as u8 {
            let info = id((d >> 12 & 0xFFFFFF00) | d >> 8 & 0xFF, format!("{:X}", d >> 16 & 15));
            out.push(K.hit(d, 49, sure(info), span, 1000.0, err));
        }
    });
}

/// The second half of the message is the first one inverted.
fn power_smart(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Power Smart", "blinds and screens", false);
    each_run(p, 225.0, 110, |b, _, span, err| {
        for w in b.windows(64) {
            let d = !(number(w) as u64);
            if d & 0xFF00_0000_FF00_0000 != 0xFD00_0000_AA00_0000
                || (d >> 40) as u16 != (!d >> 8) as u16
                || (d >> 32) as u8 != (!d as u8).wrapping_sub(1)
            {
                continue;
            }
            let button = named((d >> 54 & 2 | d >> 40 & 1) as u128, &["", "Down", "Up", "Stop"]);
            let list: Vec<_> = (0..6).filter(|k| d >> (49 + k) & 1 == 1).map(|k| (k + 1).to_string()).collect();
            let serial = d >> 33 & 0x3FFF00 | d >> 32 & 0xFF;
            out.push(K.hit(d as u128, 64, sure(Info { note: format!("channel {}", list.join(", ")), ..id(serial as u128, button) }), span, 225.0, err));
            break;
        }
    });
}

fn revers_rb2(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Revers RB2", "gates", false);
    each_run(p, 250.0, 110, |b, _, span, err| {
        let found = b.windows(64).map(number).find(|d| d >> 48 & 0xFF == 0xFF && d & 0x3FF == 0x200);
        if let Some(d) = found {
            out.push(K.hit(d, 64, sure(id(d >> 10 & 0x3F_FFFF_FFFF, "")), span, 250.0, err));
        }
    });
}

/// Undoes the shuffling of Security+ 2.0: three interleaved parts, of which some are inverted and
/// which are swapped, as told by `order` and `invert`.
fn unshuffle(d: u128, size: usize, order: u8, invert: u8) -> Option<[u32; 3]> {
    let mut p = [0u32; 3];
    for k in 0..size * 3 {
        let q = &mut p[k % 3];
        *q = *q << 1 | (d >> (size * 3 - 1 - k) & 1) as u32;
    }
    let mask = (1 << size) - 1;
    let flip = match invert {
        0 => [true, true, false],
        1 => [false, true, false],
        2 => [false, false, true],
        4 => [true, true, true],
        5 | 10 => [true, false, true],
        6 => [false, true, true],
        8 => [true, false, false],
        9 => [false, false, false],
        _ => return None,
    };
    for (q, f) in p.iter_mut().zip(flip) {
        if f {
            *q = !*q & mask;
        }
    }
    let [a, b, c] = p;
    Some(match order {
        6 | 9 => [c, b, a],
        8 | 4 => [c, a, b],
        1 => [b, c, a],
        0 => [a, c, b],
        5 => [b, a, c],
        2 | 10 => [a, b, c],
        _ => return None,
    })
}

/// Half a Security+ 2.0 message: nine base-3 digits of the counter, 20 bits of the number and
/// (long form) 16 bits of data.
fn security_half(d: u128, long: bool) -> Option<([u8; 9], u32, u16)> {
    let size = if long { 18 } else { 10 };
    let head = (d >> (3 * size)) as u8;
    let p = unshuffle(d, size, head >> 4, head & 15)?;
    let mut digits = [0u8; 9];
    for k in 0..9 {
        digits[k] = if k < 4 {
            head >> (6 - 2 * k) & 3
        } else if long {
            (p[2] >> (16 - 2 * (k - 4)) & 3) as u8
        } else {
            (p[2] >> (8 - 2 * (k - 4)) & 3) as u8
        };
        if digits[k] == 3 {
            return None;
        }
    }
    Some(if long {
        // the first digits once more at the end
        if (0..4).any(|k| (p[2] >> (6 - 2 * k) & 3) as u8 != digits[k]) {
            return None;
        }
        (digits, p[0] << 2 & 0xFFC00 | p[1] >> 8 & 0x3FF, (p[0] << 8 | p[1] & 0xFF) as u16)
    } else {
        (digits, p[0] << 10 | p[1], 0)
    })
}

fn security_plus_2(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Security+ 2.0", "garage doors (USA)", true);
    let mut first: Option<(u128, bool, usize)> = None;
    each_run(p, 250.0, 118, |b, _, span, err| {
        for (n, long) in [(62, false), (86, true)] {
            let Some(from) = b.len().checked_sub(n) else { continue };
            let d = number(&b[from..]);
            // preamble, and the number of the half
            let half = if long {
                if d >> 66 != 0xF || d >> 62 & 3 != 1 {
                    continue;
                }
                d >> 64 & 3
            } else {
                if d >> 42 != 0xF {
                    continue;
                }
                d >> 40 & 3
            };
            let body = |d: u128| if long { d & 0x3FFF_FFFF_FFFF_FFFF } else { d & 0x3F_FFFF_FFFF };
            if half == 0 {
                first = Some((d, long, span.0));
            } else if let Some((d1, l1, start)) = first.filter(|_| half == 1)
                && l1 == long
                && let (Some(a), Some(b)) = (security_half(body(d1), long), security_half(body(d), long))
            {
                // the two halves of the counter are woven together
                let order = [(&b, 8, 9), (&a, 8, 9), (&b, 4, 8), (&a, 4, 8), (&b, 0, 4), (&a, 0, 4)];
                let digits = order.iter().flat_map(|(h, x, y)| h.0[*x..*y].iter());
                let rolling = digits.fold(0u128, |r, &t| r * 3 + t as u128);
                if rolling >= 1 << 28 {
                    continue;
                }
                let button = a.1 >> 12;
                let data = (a.2 as u32) << 16 | b.2 as u32;
                if long && (0..8).fold(button & 15, |c, k| c ^ data >> (4 * k) & 15) != 0 {
                    continue;
                }
                let counter = reverse(rolling, 28) as u32;
                // number and button of 40 bits; bits 32..39 hold the button
                let number = (a.1 as u128) << 20 | b.1 as u128;
                let note = if long { "keypad (PIN not shown)".to_string() } else { String::new() };
                let info = Info { counter: Some(counter), note, ..id(number & 0xFFFF_FFFF, format!("{button:X}")) };
                out.push(K.hit(number << 28 | counter as u128, n, sure(info), (start, span.1), 250.0, err));
            }
        }
    });
}

/// Somfy RTS: hardware sync pulses, one long pulse, then 56 bits (80 from a Keytis). Each byte is
/// XORed with the one before.
fn somfy(p: &[Pulse], out: &mut Vec<Hit>) {
    const TELIS: Kind = Kind("Somfy Telis", "blinds and screens", true);
    const KEYTIS: Kind = Kind("Somfy Keytis", "gates, garage doors", true);
    for i in 1..p.len() {
        if !near(p.get(i), ON, 4600.0, 900.0) || !near(p.get(i - 1), OFF, 2560.0, 900.0) {
            continue;
        }
        let (mut c, end, err) = chips(p, i + 1, 640.0, 2, 170);
        // the long pulse ends in the middle of a bit of its own
        c.insert(0, ON);
        c.push(OFF);
        let b = manchester(&c);
        let Some(b) = b.get(1..) else { continue };
        if b.len() != 56 && b.len() != 80 {
            continue;
        }
        let coded = number(&b[..56]);
        let d = coded ^ coded >> 8;
        let crc = (0..14).filter(|&k| k != 10).fold(0, |c, k| c ^ d >> (4 * k) & 15);
        if crc != d >> 40 & 15 {
            continue;
        }
        const B: [&str; 16] = ["", "My (stop)", "Up", "My + Up", "Down", "My + Down", "Up + Down", "", "Prog", "Sun + Flag", "Flag", "", "", "", "", ""];
        let (kind, button) = if b.len() == 56 {
            (TELIS, named(d >> 44 & 15, &B))
        } else {
            (KEYTIS, named(d >> 48 & 15, &["", "", "", "Prog", "1"]))
        };
        let info = Info { counter: Some((d >> 24 & 0xFFFF) as u32), ..id(d & 0xFFFFFF, button) };
        out.push(kind.hit(coded, b.len(), sure(info), (i - 1, end), 640.0, err));
    }
}

fn telcoma(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Telcoma Edge", "gates (also Cardin)", false);
    each_run(p, 1270.0, 40, |b, in_silence, span, err| {
        if in_silence || !(32..=33).contains(&b.len()) {
            return;
        }
        // on→off is 1 here
        let d = !number(&b[..32]) & 0xFFFF_FFFF;
        if d >> 24 == 0xFF {
            out.push(K.hit(d, 32, id(d >> 3 & 0x1FFFFF, format!("{}", d & 7)), span, 1270.0, err));
        }
    });
}

/// The first byte, a count of the repeats, says how the others are scrambled.
fn came_atomo(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("CAME Atomo", "gates", true);
    each_run(p, 600.0, 90, |b, in_silence, span, err| {
        if !in_silence || b.len() != 62 {
            return;
        }
        let d = number(&b);
        let mut x = ((d as u64) << 4).to_be_bytes();
        x[0] = (x[0] ^ 5) & 0x7F;
        let mut r = x[0].wrapping_neg() & 0x7F;
        for k in 8..59 {
            r = r << 1 | matches!(r >> 3 & 3, 1 | 2) as u8;
            if r & 0x80 != 0 {
                x[k / 8] ^= 0x80 >> (k % 8);
            }
        }
        let button = match x[7] >> 4 {
            0 => "1",
            2 => "2",
            4 => "3",
            6 => "4",
            12 => "5",
            14 => "6",
            _ => return,
        };
        let serial = u32::from_be_bytes([x[3], x[4], x[5], x[6]]);
        let counter = u16::from_be_bytes([x[1], x[2]]);
        // without the count, so that repeats look the same
        let data = (counter as u128) << 40 | (serial as u128) << 8 | x[7] as u128;
        out.push(K.hit(data, 62, Info { counter: Some(counter as u32), ..id(serial as u128, button) }, span, 600.0, err));
    });
}

/// Fifteen variants of one code are sent in turn, each XORed with a number of its own.
fn came_twee(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("CAME TWEE", "gates", false);
    each_run(p, 500.0, 80, |b, _, span, err| {
        for w in b.windows(46) {
            let d = !number(w);
            if d >> 32 & 0x3FFF != 0x3F72 {
                continue;
            }
            let k = (d & 15) as u32;
            // 0x0E0E0E00, 0x1D1D1D11, 0x2C2C2C22 … and the last one is all ones
            let mask = if k == 15 { !0 } else { ((k * 0x0F + 0x0E) * 0x0101_0100) | (k * 0x11) };
            let code = d as u32 ^ mask;
            if code >> 28 != 0 {
                continue;
            }
            let dip = reverse(code as u128 >> 18 & 0xFFFF, 16) >> 6;
            let info = Info { button: format!("{:X}", code >> 4 & 15), note: format!("switches {dip:010b}"), ..Default::default() };
            out.push(K.hit(code as u128, 54, sure(info), span, 500.0, err));
            break;
        }
    });
}

/// Rolling form with long range: 251 chips, of which the first 75 never change.
fn nero_long(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Nero Radio long range", "blinds and screens", true);
    const START: u128 = 0x54C << 64 | 0x896C_7435_CF7C_117B;
    for i in 1..p.len() {
        if !near(p.get(i), OFF, 1240.0, 200.0) || !near(p.get(i - 1), ON, 400.0, 100.0) {
            continue;
        }
        let (c, end, err) = chips(p, i + 1, 208.0, 7, 260);
        // what is missing at the end is silence
        if c.len() >= 243 && number(&c[..75]) == START {
            out.push(K.hit(number(&c[75..203]), 176, sure(Info { note: "everything is encrypted".into(), ..Default::default() }), (i - 1, end), 208.0, err));
        }
    }
}

/// Rolling form: Hamming(7,4) words in Manchester code, and the last byte again without it.
fn nero_rolling(p: &[Pulse], out: &mut Vec<Hit>) {
    const K: Kind = Kind("Nero Radio rolling", "blinds and screens", true);
    fn word(b: &[bool]) -> Option<u128> {
        let w = number(b);
        let check = [7, 6, 5, 3].iter().enumerate().fold(0, |c, (k, x)| if w >> (3 + k) & 1 == 1 { c ^ x } else { c });
        (check == w & 7).then_some(w >> 3)
    }
    for i in 1..p.len() {
        if !near(p.get(i), OFF, 830.0, 120.0) || !near(p.get(i - 1), ON, 200.0, 90.0) {
            continue;
        }
        let (mut c, end, err) = chips(p, i + 1, 208.0, 16, 251);
        if c.len() < 235 || number(&c[..12]) != 0xE24 {
            continue;
        }
        c.resize(251, OFF);
        // on→off is 1 here
        let bits: Vec<bool> = manchester(&c[12..236]).iter().map(|b| !b).collect();
        let Some(words) = bits.chunks(7).map(word).collect::<Option<Vec<_>>>().filter(|w| w.len() == 16) else { continue };
        let d = words.iter().fold(0, |d, w| d << 4 | w);
        let (Some(a), Some(b)) = (word(&c[236..243]), word(&c[244..251])) else { continue };
        if a << 4 | b == d & 0xFF {
            out.push(K.hit(d, 72, sure(Info { note: "rolling part is not decoded".into(), ..Default::default() }), (i - 1, end), 208.0, err));
        }
    }
}
