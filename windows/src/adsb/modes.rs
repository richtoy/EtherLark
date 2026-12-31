//! Mode S messages: checksum, repair of single wrong bits, and the fields inside.
//!
//! A message is 56 or 112 bits. Its first five bits are the *downlink format* (DF), the last 24 a
//! checksum. In DF 11, 17 and 18 the checksum stands on its own, so a message proves itself. In the
//! replies to radar (DF 0, 4, 5, 16, 20, 21) the aircraft's address is XORed onto the checksum:
//! whatever is left over *is* the address, and only a known address says that nothing was damaged.
//!
//! ```text
//! DF17/18 "extended squitter" = ADS-B
//! bits   5     3    24        56                         24
//!      ┌────┬────┬─────────┬────────────────────────────┬──────────┐
//!      │ DF │ CA │ address │ ME: type code + contents   │ checksum │
//!      └────┴────┴─────────┴────────────────────────────┴──────────┘
//! ```
//!
//! Bit numbers below count from 1 at the first bit sent, as the standards do (ICAO Annex 10
//! volume IV, RTCA DO-260B; the open book "The 1090 Megahertz Riddle" by Junzi Sun explains them).

use super::cpr;

/// CRC-24 generator without its top bit: x^24 + x^23 + … + x^3 + 1.
const POLY: u32 = 0xFFF409;

/// Remainder table for one byte at a time.
static CRC: std::sync::LazyLock<[u32; 256]> = std::sync::LazyLock::new(|| {
    let mut t = [0u32; 256];
    for (i, e) in t.iter_mut().enumerate() {
        let mut c = (i as u32) << 16;
        for _ in 0..8 {
            c = if c & 0x80_0000 != 0 { (c << 1) ^ POLY } else { c << 1 };
        }
        *e = c & 0xFF_FFFF;
    }
    t
});

/// Checksum of a whole message XOR the checksum it carries: 0 = undamaged (DF 17/18), else the
/// address (radar replies), the interrogator code (DF 11), or a pattern that depends only on
/// which bits are wrong.
pub fn syndrome(msg: &[u8]) -> u32 {
    let (data, parity) = msg.split_at(msg.len() - 3);
    let crc = data.iter().fold(0u32, |c, &b| {
        ((c << 8) ^ CRC[(((c >> 16) as u8) ^ b) as usize]) & 0xFF_FFFF
    });
    crc ^ u32::from_be_bytes([0, parity[0], parity[1], parity[2]])
}

/// Which single bit (0 = first sent) gives this syndrome in a 112-bit message, if any.
pub fn single_error(syn: u32) -> Option<usize> {
    static BITS: std::sync::LazyLock<std::collections::HashMap<u32, usize>> =
        std::sync::LazyLock::new(|| {
            // the first five bits (DF) are left out: changing them would turn one kind of
            // message into another, which has a different kind of checksum
            (5..112)
                .map(|i| {
                    let mut m = [0u8; 14];
                    m[i / 8] = 0x80 >> (i % 8);
                    (syndrome(&m), i)
                })
                .collect()
        });
    BITS.get(&syn).copied()
}

/// Bits `first..=last` of a message, numbered from 1, as a number.
fn bits(m: &[u8], first: usize, last: usize) -> u32 {
    (first - 1..last).fold(0, |v, i| (v << 1) | ((m[i / 8] >> (7 - i % 8)) & 1) as u32)
}

pub fn df(m: &[u8]) -> u8 {
    m[0] >> 3
}

/// The address field of DF 11, 17 and 18.
pub fn address(m: &[u8]) -> u32 {
    bits(m, 9, 32)
}

/// Where a velocity comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Speed {
    /// over the ground, from the navigation system: speed and track
    Ground,
    /// through the air (indicated), with the heading of the nose
    Indicated,
    /// through the air (true), with the heading of the nose
    True,
}

/// The contents of one message.
#[derive(Clone, Debug, PartialEq)]
pub enum Info {
    Callsign { name: String, category: &'static str },
    /// `alt_ft`: None = not available. `gnss`: height above the ellipsoid instead of pressure
    Airborne { alt_ft: Option<i32>, gnss: bool, cpr: cpr::Frame },
    Surface { speed_kt: Option<f32>, track: Option<f32>, cpr: cpr::Frame },
    Velocity { kind: Speed, speed_kt: Option<f32>, heading: Option<f32>, climb_fpm: Option<i32> },
    /// emergency state (0 = none) and squawk
    Status { emergency: u8, squawk: u16 },
    /// altitude set on the autopilot, altimeter setting in hPa
    Target { alt_ft: Option<i32>, qnh: Option<f32> },
    /// ADS-B version of the transponder
    Version(u8),
    Altitude(i32),
    /// four octal digits as a decimal-looking number, 7700 = "7700"
    Squawk(u16),
    /// a valid message with nothing used from it
    Other,
}

/// What the message says (ADS-B for DF 17/18, altitude or squawk for radar replies).
pub fn decode(m: &[u8]) -> Info {
    match df(m) {
        0 | 4 | 16 | 20 => altitude13(bits(m, 20, 32)).map_or(Info::Other, Info::Altitude),
        5 | 21 => Info::Squawk(squawk(bits(m, 20, 32))),
        17 => extended(&m[4..11]),
        // DF18 comes from ground stations and vehicles; CF 0, 1 and 6 carry ADS-B contents. Other
        // values are rebroadcast radar tracks (TIS-B) with a coarser layout
        18 if matches!(m[0] & 7, 0 | 1 | 6) => extended(&m[4..11]),
        _ => Info::Other,
    }
}

/// Short name of the kind of message, for the statistics.
pub fn kind(m: &[u8]) -> &'static str {
    match df(m) {
        17 | 18 => match m[4] >> 3 {
            1..=4 => "callsign",
            5..=8 => "surface position",
            9..=18 | 20..=22 => "position",
            19 => "velocity",
            28 => "status",
            29 => "target state",
            31 => "operation status",
            _ => "other ADS-B",
        },
        11 => "all-call reply",
        0 | 16 => "collision avoidance",
        4 | 20 => "altitude reply",
        5 | 21 => "squawk reply",
        _ => "other",
    }
}

/// The 56-bit ME field of an extended squitter.
fn extended(me: &[u8]) -> Info {
    let b = |first, last| bits(me, first, last);
    let tc = b(1, 5);
    let cpr = || cpr::Frame { odd: b(22, 22) == 1, lat: b(23, 39), lon: b(40, 56) };
    match tc {
        1..=4 => {
            // six bits per character: 1-26 letters, 32 space, 48-57 digits
            let name: String = (0..8)
                .map(|i| match b(9 + 6 * i, 14 + 6 * i) as u8 {
                    c @ 1..=26 => (b'A' - 1 + c) as char,
                    c @ 48..=57 => c as char,
                    32 => ' ',
                    _ => '?',
                })
                .collect();
            Info::Callsign { name: name.trim_end().into(), category: category(tc, b(6, 8)) }
        }
        5..=8 => {
            let track = (b(13, 13) == 1).then(|| b(14, 20) as f32 * 360.0 / 128.0);
            Info::Surface { speed_kt: surface_speed(b(6, 12)), track, cpr: cpr() }
        }
        9..=18 => Info::Airborne { alt_ft: altitude12(b(9, 20)), gnss: false, cpr: cpr() },
        20..=22 => {
            // height above the WGS-84 ellipsoid, in metres
            let m = b(9, 20);
            let alt_ft = (m > 0).then(|| (m as f32 * 3.28084).round() as i32);
            Info::Airborne { alt_ft, gnss: true, cpr: cpr() }
        }
        19 => velocity(me),
        28 if b(6, 8) == 1 => Info::Status { emergency: b(9, 11) as u8, squawk: squawk(b(12, 24)) },
        29 if b(6, 7) == 1 => {
            let (alt, qnh) = (b(10, 20), b(21, 29));
            Info::Target {
                alt_ft: (alt > 0).then(|| (alt as i32 - 1) * 32),
                qnh: (qnh > 0).then(|| 800.0 + (qnh - 1) as f32 * 0.8),
            }
        }
        31 if b(6, 8) <= 1 => Info::Version(b(41, 43) as u8),
        _ => Info::Other,
    }
}

/// Emitter category: `tc` 4 = set A, 3 = B, 2 = C.
fn category(tc: u32, ca: u32) -> &'static str {
    match (tc, ca) {
        (4, 1) => "light",
        (4, 2) => "small",
        (4, 3) => "large",
        (4, 4) => "high vortex",
        (4, 5) => "heavy",
        (4, 6) => "high performance",
        (4, 7) => "helicopter",
        (3, 1) => "glider",
        (3, 2) => "balloon",
        (3, 3) => "parachutist",
        (3, 4) => "ultralight",
        (3, 6) => "drone",
        (3, 7) => "spacecraft",
        (2, 1) => "emergency vehicle",
        (2, 2 | 3) => "ground vehicle",
        (2, 4..=7) => "obstacle",
        _ => "",
    }
}

/// Ground speed of a surface position: steps that grow with the speed.
fn surface_speed(v: u32) -> Option<f32> {
    let v_ = v as f32;
    Some(match v {
        1 => 0.0,
        2..=8 => 0.125 * (v_ - 1.0),
        9..=12 => 1.0 + 0.25 * (v_ - 9.0),
        13..=38 => 2.0 + 0.5 * (v_ - 13.0),
        39..=93 => 15.0 + (v_ - 39.0),
        94..=108 => 70.0 + 2.0 * (v_ - 94.0),
        109..=123 => 100.0 + 5.0 * (v_ - 109.0),
        124 => 175.0,
        _ => return None,
    })
}

fn velocity(me: &[u8]) -> Info {
    let b = |first, last| bits(me, first, last);
    let sub = b(6, 8);
    if !(1..=4).contains(&sub) {
        return Info::Other;
    }
    // subtypes 2 and 4 are the supersonic versions, in steps of 4 knots
    let scale = if sub % 2 == 0 { 4.0 } else { 1.0 };
    let climb = b(38, 46);
    let climb_fpm = (climb > 0).then(|| {
        let v = (climb as i32 - 1) * 64;
        if b(37, 37) == 1 { -v } else { v }
    });
    if sub <= 2 {
        // speed towards the east and the north, each a sign and a value (0 = unknown)
        let part = |sign, v: u32| (v > 0).then(|| (v - 1) as f32 * scale * if sign == 1 { -1.0 } else { 1.0 });
        let (e, n) = (part(b(14, 14), b(15, 24)), part(b(25, 25), b(26, 35)));
        let (speed_kt, heading) = match (e, n) {
            (Some(e), Some(n)) => (Some(e.hypot(n)), Some(e.atan2(n).to_degrees().rem_euclid(360.0))),
            _ => (None, None),
        };
        Info::Velocity { kind: Speed::Ground, speed_kt, heading, climb_fpm }
    } else {
        let v = b(26, 35);
        Info::Velocity {
            kind: if b(25, 25) == 1 { Speed::True } else { Speed::Indicated },
            speed_kt: (v > 0).then(|| (v - 1) as f32 * scale),
            heading: (b(14, 14) == 1).then(|| b(15, 24) as f32 * 360.0 / 1024.0),
            climb_fpm,
        }
    }
}

/// 13-bit altitude of radar replies: like the 12-bit one with the M (metres) bit in the middle.
fn altitude13(v: u32) -> Option<i32> {
    if v & 0x40 != 0 {
        return None; // metric altitudes: defined, but not in use
    }
    altitude12(((v & 0x1F80) >> 1) | (v & 0x3F))
}

/// 12-bit altitude in feet. The Q bit chooses steps of 25 ft or the old Gillham code (100 ft).
fn altitude12(v: u32) -> Option<i32> {
    if v == 0 {
        return None;
    }
    if v & 0x10 != 0 {
        return Some((((v & 0xFE0) >> 1) | (v & 0xF)) as i32 * 25 - 1000);
    }
    // order of the bits: C1 A1 C2 A2 C4 A4 B1 Q B2 D2 B4 D4 (D1 is not used for altitudes)
    let bit = |i: u32| (v >> (11 - i)) & 1;
    let (c, a) = ([bit(0), bit(2), bit(4)], [bit(1), bit(3), bit(5)]);
    let (b, d) = ([bit(6), bit(8), bit(10)], [bit(9), bit(11)]);
    // 500 ft steps: D2 D4 A1 A2 A4 B1 B2 B4 as a Gray code
    let gray = |bits: &[u32]| {
        let mut acc = 0;
        bits.iter().fold(0u32, |n, &x| {
            acc ^= x;
            (n << 1) | acc
        })
    };
    let n500 = gray(&[d[0], d[1], a[0], a[1], a[2], b[0], b[1], b[2]]) as i32;
    // 100 ft steps: C1 C2 C4, a Gray code of 1..5 that runs backwards in every other 500 ft
    let mut n100 = match gray(&c) as i32 {
        0 | 5 | 6 => return None,
        7 => 5,
        n => n,
    };
    if n500 % 2 == 1 {
        n100 = 6 - n100;
    }
    Some(n500 * 500 + n100 * 100 - 1300)
}

/// Squawk from its 13 bits C1 A1 C2 A2 C4 A4 0 B1 D1 B2 D2 B4 D4: digits A, B, C, D.
fn squawk(v: u32) -> u16 {
    let bit = |i: u32| ((v >> (12 - i)) & 1) as u16;
    let digit = |b1, b2, b4| bit(b1) + 2 * bit(b2) + 4 * bit(b4);
    1000 * digit(1, 3, 5) + 100 * digit(7, 9, 11) + 10 * digit(0, 2, 4) + digit(8, 10, 12)
}

/// Fills in the checksum (XOR `overlay`) of a message built by a test or the Microscope's example.
pub fn seal(m: &mut [u8], overlay: u32) {
    let n = m.len();
    m[n - 3..].fill(0);
    let c = (syndrome(m) ^ overlay).to_be_bytes();
    m[n - 3..].copy_from_slice(&c[1..]);
}

#[cfg(test)]
pub mod tests {
    pub use super::seal;
    use super::*;

    pub fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    // The messages below are the worked examples of "The 1090 Megahertz Riddle".

    #[test]
    fn callsign() {
        let m = hex("8D4840D6202CC371C32CE0576098");
        assert_eq!((syndrome(&m), df(&m), address(&m)), (0, 17, 0x4840D6));
        assert_eq!(decode(&m), Info::Callsign { name: "KLM1023".into(), category: "" });
    }

    #[test]
    fn velocities() {
        match decode(&hex("8D485020994409940838175B284F")) {
            Info::Velocity { kind: Speed::Ground, speed_kt: Some(v), heading: Some(h), climb_fpm: Some(-832) } => {
                assert!((v - 159.2).abs() < 0.1 && (h - 182.88).abs() < 0.01, "{v} {h}")
            }
            x => panic!("{x:?}"),
        }
        match decode(&hex("8DA05F219B06B6AF189400CBC33F")) {
            Info::Velocity { kind: Speed::True, speed_kt: Some(v), heading: Some(h), climb_fpm: Some(-2304) } => {
                assert!((v - 375.0).abs() < 0.1 && (h - 243.98).abs() < 0.01, "{v} {h}")
            }
            x => panic!("{x:?}"),
        }
    }

    #[test]
    fn altitudes() {
        match decode(&hex("8D40621D58C382D690C8AC2863A7")) {
            Info::Airborne { alt_ft: Some(38000), gnss: false, cpr } => assert!(!cpr.odd),
            x => panic!("{x:?}"),
        }
        // Gillham: every 100 ft step from -1200 ft up decodes to a different altitude
        let mut all: Vec<i32> = (1..4096).filter(|v| v & 0x10 == 0).filter_map(altitude12).collect();
        all.sort();
        assert!(all.windows(2).all(|w| w[1] - w[0] == 100), "{all:?}");
        assert_eq!((all[0], all.len()), (-1200, 1280));
    }

    #[test]
    fn repairs_one_bit() {
        let good = hex("8D4840D6202CC371C32CE0576098");
        for i in 5..112 {
            let mut m = good.clone();
            m[i / 8] ^= 0x80 >> (i % 8);
            assert_eq!(single_error(syndrome(&m)), Some(i));
        }
    }

    #[test]
    fn squawks() {
        // 7700: A = 7, B = 7, C = D = 0
        assert_eq!(squawk(0b0101010101010), 7700);
        assert_eq!(squawk(0b1010100000000), 70);
        assert_eq!(squawk(0b0000000010101), 7);
    }
}
