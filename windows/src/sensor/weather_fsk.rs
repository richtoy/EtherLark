//! Weather stations that switch between two frequencies (FSK), mostly at 868 MHz.
//!
//! They are newer than the ones in [`super::weather`], and most have a radio chip that begins a frame with
//! `AA AA .. 2D D4`. All have a good checksum. Layouts and scales were learnt from the comments of rtl_433
//! (GPL-2.0-or-later, <https://github.com/merbanan/rtl_433>) by many contributors; the code here is new.

use super::bits::{Bits, Package, Slice, bcd, crc8, crc16, lfsr8_back, lfsr8_mirrored, lfsr16, signed, sum, xor};
use super::weather::air;
use super::{Device, Kind, Reading};

const fn pcm(bit: f32, reset: f32) -> Slice {
    Slice::Pcm { bit, gap: reset, reset }
}
const fn weather(name: &'static str, used: &'static str, slice: Slice, read: fn(&Package) -> Option<Reading>) -> Device {
    Device { name, used, kind: Kind::Weather, fsk: true, slice, read }
}

pub const DEVICES: &[Device] = &[
    weather("Ecowitt", "Ecowitt, Fine Offset, Froggit, Ambient Weather, Misol, TFA", pcm(58.0, 5000.0), ecowitt),
    weather("LaCrosse TX29", "LaCrosse, TFA 30.3159, Conrad", pcm(56.0, 4000.0), lacrosse_it),
    weather("LaCrosse TX35", "LaCrosse, TFA 30.3155", pcm(105.0, 4000.0), lacrosse_it),
    weather("LaCrosse TX22U", "LaCrosse", pcm(116.0, 5900.0), tx22),
    weather("Bresser 5-in-1", "Bresser", pcm(122.3, 5000.0), bresser_5in1),
    weather("Bresser 6-in-1", "Bresser, Froggit, Ventus, Sencor", pcm(122.3, 5000.0), bresser_6in1),
    weather("Bresser 7-in-1", "Bresser", pcm(122.3, 5000.0), bresser_7in1),
    weather("Bresser lightning", "Bresser", pcm(122.3, 5000.0), bresser_lightning),
    weather("TFA 30.3196", "TFA Modus Plus", Slice::Manchester { half: 245.0, reset: 3000.0 }, tfa_303196),
    weather("TFA Marbella", "TFA 30.3238 pool", pcm(105.0, 2000.0), marbella),
    weather("ThermoPro TX7B", "ThermoPro", pcm(108.0, 1500.0), thermopro_tx7b),
    weather("Davis Vantage", "Davis Vantage Pro2, Vantage Vue", pcm(52.0, 2000.0), davis),
    weather("Emax / Vevor", "Emax, Optex, Infactory, Auriol, TechniSat, Vevor, LaCrosse", pcm(88.5, 9000.0), emax),
];

fn tenth(x: i32) -> f32 {
    x as f32 / 10.0
}
fn celsius(fahrenheit: f32) -> f32 {
    (fahrenheit - 32.0) / 1.8
}
fn flag(x: u8, bit: u8) -> Option<bool> {
    Some(x >> bit & 1 == 1)
}
fn number(b: &[u8]) -> u64 {
    b.iter().fold(0, |x, &b| x << 8 | b as u64)
}
/// `n` bits from bit `from` on
fn field(b: &[u8], from: usize, n: usize) -> u64 {
    (from..from + n).fold(0, |x, k| x << 1 | (b[k / 8] >> (7 - k % 8) & 1) as u64)
}
/// A decimal number of `digits` nibbles, from nibble `from` on
fn decimal(b: &[u8], from: usize, digits: usize) -> Option<f32> {
    bcd(field(b, 4 * from, 4 * digits), digits as u32)
}
/// What follows each `sync`: at least `n` bytes, at most 48. Bytes behind the end of the row are zero.
fn frames<'a>(p: &'a Package, sync: &'a [u8], n: usize) -> impl Iterator<Item = Vec<u8>> + 'a {
    p.rows.iter().flat_map(move |r| {
        r.find(sync, 8 * sync.len()).into_iter().filter(move |k| k + 8 * n <= r.len()).map(|k| Bits(r.0[k..r.len().min(k + 384)].to_vec()).all_bytes()).collect::<Vec<_>>()
    })
}
const SYNC: &[u8] = &[0xAA, 0x2D, 0xD4];

/// A frame of the family that is right: CRC in byte `n`, sum of all before it in byte `n + 1`
fn right(b: &[u8], n: usize) -> bool {
    b.len() > n + 1 && crc8(&b[..n], 0x31, 0) == b[n] && sum(&b[..n + 1]) as u8 == b[n + 1]
}

/// Fine Offset builds these for many names. The first byte says which sensor it is.
fn ecowitt(p: &Package) -> Option<Reading> {
    let all: Vec<Vec<u8>> = frames(p, SYNC, 8).collect();
    all.iter().enumerate().find_map(|(k, b)| {
        let id3 = Some(number(&b[1..4]));
        match b[0] {
            0x24 if right(b, 15) => outdoor(b),
            // particles
            0x41 | 0x42 if right(b, 6) => Some(Reading {
                name: Some("Ecowitt WH41 / WH43"),
                id: Some(b[1] as u64),
                note: format!("PM2.5 {:.1} µg/m³", field(b, 18, 14) as f32 / 10.0),
                check: 24,
                ..Default::default()
            }),
            0x51 if right(b, 12) => Some(Reading { name: Some("Ecowitt WH51"), id: id3, note: format!("soil moisture {} %", b[6]), battery_low: Some(b[4] & 0x1F < 13), check: 24, ..Default::default() }),
            0x30 | 0x37 if right(b, 5) => {
                let v = air(b[1] as u64, Some((b[2] >> 4 & 7) + 1), tenth(field(b, 22, 10) as i32 - 400), (b[4] <= 100).then_some(b[4] as f32), flag(b[2], 2), 24)?;
                Some(Reading { name: Some("Ecowitt WH31"), ..v })
            }
            0x40 if right(b, 7) => Some(Reading { name: Some("Ecowitt WH40"), id: Some(field(b, 12, 20)), rain: Some(field(b, 40, 16) as f32 / 10.0), check: 24, ..Default::default() }),
            0x20 if right(b, 8) => Some(Reading { name: Some("Ecowitt WN20"), id: Some(number(&b[2..4])), rain: Some(field(b, 40, 16) as f32 / 10.0), battery_low: Some(b[4] < 110), check: 24, ..Default::default() }),
            0x68 if right(b, 14) => {
                let base = Reading { name: Some("Ecowitt WS68"), id: Some(number(&b[2..4])), lux: Some(field(b, 32, 16) as f32 * 10.0), uv: Some(b[13] as f32 / 10.0), check: 24, ..Default::default() };
                Some(wind(b[7], b[10], b[11], b[12], base))
            }
            0x80 if right(b, 16) => Some(all_in_one(b, "Ecowitt WS80", id3)),
            0x90 if right(b, 30) => {
                let hpa = field(b, 114, 14);
                Some(Reading { rain: Some(field(b, 152, 16) as f32 / 10.0), air_hpa: (hpa != 0x3FFF).then_some(hpa as f32 / 10.0), ..all_in_one(b, "Ecowitt WS90", id3) })
            }
            0x85 if right(b, 26) => {
                let base = Reading { name: Some("Ecowitt WS85"), id: id3, rain: Some(field(b, 120, 16) as f32 / 10.0), battery_low: Some(b[4] < 120), check: 24, ..Default::default() };
                Some(wind(b[5], b[7], b[8], b[9], base))
            }
            0x34 | 0x38 if right(b, 7) => {
                let t = signed(field(b, 36, 12), 12);
                // only the probe for hot water counts from zero
                let t = tenth(if b[4] >> 4 == 4 { t } else { t - 400 });
                (-60.0..=130.0).contains(&t).then_some(Reading {
                    name: Some(if b[0] == 0x38 { "Ecowitt WN38" } else { "Ecowitt WN34" }),
                    id: id3,
                    temperature: Some(t),
                    battery_low: Some(b[6] & 0x7F <= 60),
                    check: 24,
                    ..Default::default()
                })
            }
            _ => match b[0] >> 4 {
                0xD | 0xE if sum(&b[..6]) as u8 == b[6] => indoor(b),
                0xA if b.len() > 9 && crc8(&b[..10], 0x31, 0) == 0 => {
                    let h = (b[3] <= 100).then_some(b[3] as f32);
                    let v = air(field(b, 4, 8), None, tenth(magnitude(field(b, 12, 12))), h, Some(b[8] >> 4 == 1), 16)?;
                    Some(Reading {
                        name: Some("Fine Offset WH1080"),
                        wind: Some(b[4] as f32 * 0.34),
                        gust: Some(b[5] as f32 * 0.34),
                        rain: Some(field(b, 52, 12) as f32 * 0.3),
                        direction: Some((b[8] & 15) as f32 * 22.5),
                        ..v
                    })
                }
                // Only a CRC, so the same frame has to come twice.
                5 if b.len() > 8 && crc8(&b[..9], 0x31, 0) == 0 && all.get(k + 1).is_some_and(|c| c.get(..9) == b.get(..9)) => {
                    let t = field(b, 14, 10) as i32;
                    let v = air(field(b, 4, 8), None, tenth(if b[1] & 8 != 0 { -t } else { t }), (b[3] <= 100).then_some(b[3] as f32), flag(b[1], 2), 20)?;
                    Some(Reading { name: Some("TFA 30.3151"), wind: Some(b[4] as f32 * 0.34), gust: Some(b[5] as f32 * 0.34), rain: Some(field(b, 48, 16) as f32 * 0.5), ..v })
                }
                _ => None,
            },
        }
    })
}
/// Highest bit is the sign.
fn magnitude(x: u64) -> i32 {
    if x & 0x800 != 0 { -((x & 0x7FF) as i32) } else { x as i32 }
}
/// Speeds in 0.1 m/s; their highest bits are in the flags. All ones: no value.
fn wind(flags: u8, average: u8, from: u8, gust: u8, r: Reading) -> Reading {
    let nine = |bit: u8, low: u8| Some(((flags >> bit & 1) as u32) << 8 | low as u32).filter(|x| *x != 0x1FF);
    Reading { wind: nine(4, average).map(|x| x as f32 / 10.0), direction: nine(5, from).map(|x| x as f32), gust: nine(6, gust).map(|x| x as f32 / 10.0), ..r }
}
/// WS80 and WS90: kind, number (3 bytes), light (2), battery (0.02 V), flags, temperature, humidity, wind, direction, gust, UV
fn all_in_one(b: &[u8], name: &'static str, id: Option<u64>) -> Reading {
    let some = |x: u64, none: u64| (x != none).then_some(x as f32);
    let base = Reading {
        name: Some(name),
        id,
        temperature: some(field(b, 62, 10), 0x3FF).map(|t| t / 10.0 - 40.0),
        humidity: some(b[9] as u64, 0xFF),
        uv: some(b[13] as u64, 0xFF).map(|x| x / 10.0),
        lux: some(field(b, 32, 16), 0xFFFF).map(|x| x * 10.0),
        battery_low: Some(b[6] < 120),
        check: 24,
        ..Default::default()
    };
    wind(b[7], b[10], b[11], b[12], base)
}
/// WH24, WH65 and WS69: 24, number, direction, `dww?B` and temperature (11), humidity, wind, gust, rain (2), UV (2), light (3),
/// CRC, sum. The newest have a barometer behind that.
fn outdoor(b: &[u8]) -> Option<Reading> {
    let some = |x: u64, none: u64| (x != none).then_some(x as f32);
    // The old WH24 has other cups for wind and rain. It can't be told from the frame alone, and is rare.
    let speed = 0.51;
    let direction = (b[3] as u32 >> 7) << 8 | b[2] as u32;
    let average = (b[3] as u64 >> 4 & 1) << 8 | b[6] as u64;
    let uv = field(b, 80, 16);
    const LIMITS: [u64; 13] = [432, 851, 1210, 1570, 2017, 2450, 2761, 3100, 3512, 3918, 4277, 4650, 5029];
    let pressure = (b.len() > 24 && crc8(&b[..24], 0x31, 0) == 0 && sum(&b[..24]) as u8 == b[24]).then(|| field(b, 136, 24)).filter(|p| *p < 0x1_FFFF);
    Some(Reading {
        name: Some("Ecowitt WH65 / WS69"),
        id: Some(b[1] as u64),
        temperature: some(field(b, 29, 11), 0x7FF).map(|t| t / 10.0 - 40.0),
        humidity: some(b[5] as u64, 0xFF),
        wind: some(average, 0x1FF).map(|x| x / 8.0 * speed),
        gust: some(b[7] as u64, 0xFF).map(|x| x * speed),
        direction: (direction != 0x1FF).then_some(direction as f32),
        rain: Some(field(b, 64, 16) as f32 * 0.254),
        uv: (uv != 0xFFFF).then(|| LIMITS.iter().filter(|l| **l < uv).count() as f32),
        lux: some(field(b, 96, 24), 0xFF_FFFF).map(|x| x / 10.0),
        air_hpa: pressure.map(|p| p as f32 / 100.0),
        battery_low: flag(b[3], 3),
        check: 24,
        ..Default::default()
    })
}
/// WH25 and WH32: D or E, number (8), `B?` and temperature (10), humidity, air pressure (16), sum, xor
fn indoor(b: &[u8]) -> Option<Reading> {
    let hpa = field(b, 32, 16);
    let v = air(field(b, 4, 8), None, tenth(field(b, 14, 10) as i32 - 400), Some(b[3] as f32), flag(b[1], 3), 13)?;
    let twice = xor(&b[..6]).rotate_left(4) == b[7];
    let air_hpa = (b[0] >> 4 == 0xE && (3000..=11_000).contains(&hpa)).then_some(hpa as f32 / 10.0);
    Some(Reading { name: Some(if air_hpa.is_some() { "Ecowitt WH25 / WH32B" } else { "Ecowitt WH32" }), air_hpa, check: if twice { 21 } else { 13 }, ..v })
}

/// 9 (4 bits), number (6), `N?`, decimal temperature + 40 (3 digits), `B`, humidity (7), CRC
fn lacrosse_it(p: &Package) -> Option<Reading> {
    frames(p, SYNC, 5).find_map(|b| {
        if b[0] >> 4 != 9 || crc8(&b[..5], 0x31, 0) != 0 {
            return None;
        }
        let h = b[3] & 0x7F;
        let v = air(field(&b, 4, 6), None, decimal(&b, 3, 3)? / 10.0 - 40.0, (h <= 100).then_some(h as f32), flag(b[3], 7), 14)?;
        // 125 instead of the humidity: this is the temperature of the second probe
        Some(if h == 125 { Reading { channel: Some(2), ..v } } else { v })
    })
}

/// Number, flags, then one to five pairs of bytes: what it is (4 bits) and its value (12), CRC
pub fn tx22(p: &Package) -> Option<Reading> {
    frames(p, &[0xAA, 0xAA, 0x2D, 0xD4], 5).find_map(|b| {
        let n = [5, 3, 2, 1].into_iter().find(|n| b.len() > 2 + 2 * n && crc8(&b[..2 + 2 * n], 0x31, 0) == b[2 + 2 * n])?;
        let mut r = Reading { id: Some(b[0] as u64), check: 14, ..Default::default() };
        for q in b[2..2 + 2 * n].chunks(2) {
            let x = field(q, 4, 12);
            let twice = match q[0] >> 4 {
                0 => r.temperature.replace(bcd(x, 3)? / 10.0 - 40.0),
                1 => r.humidity.replace(bcd(x, 3)?),
                2 => r.rain.replace(x as f32 * 0.518),
                3 => {
                    r.direction = Some((x >> 8) as f32 * 22.5);
                    r.wind.replace((x & 0xFF) as f32 / 36.0)
                }
                4 => r.gust.replace(x as f32 / 36.0),
                _ => return None,
            };
            if twice.is_some() {
                return None;
            }
        }
        (r.humidity.is_none_or(|h| h <= 100.0) && r.temperature.is_none_or(|t| t <= 70.0)).then_some(r)
    })
}

/// 13 bytes inverted, then the same 13: number of ones, number, kind, gust, direction, wind, temperature, humidity, rain, flags.
/// Decimal, with the digits in a strange order.
fn bresser_5in1(p: &Package) -> Option<Reading> {
    frames(p, &[0xAA, 0xAA, 0x2D, 0xD4], 26).find_map(|b| {
        if (0..13).any(|k| b[k] != !b[k + 13]) {
            return None;
        }
        let m = &b[13..26];
        // two digits in one byte, the higher ones in the next
        let d = |k: usize| bcd((m[k + 1] as u64 & 15) << 8 | m[k] as u64, 3).map(|x| x / 10.0);
        let rain = bcd((m[11] as u64) << 8 | m[10] as u64, 4)? / 10.0;
        let base = Reading { id: Some(m[1] as u64), battery_low: flag(m[12], 7), temperature: d(7).map(|t| if m[12] & 15 != 0 { -t } else { t }), check: 40, ..Default::default() };
        if (0x39..=0x3B).contains(&(m[2] & 0x7F)) {
            return Some(Reading { name: Some("Bresser rain gauge"), rain: Some(rain * 2.5), ..base });
        }
        Some(Reading {
            rain: Some(rain),
            humidity: bcd(m[9] as u64, 2),
            gust: Some(((m[4] as u32 & 15) << 8 | m[3] as u32) as f32 / 10.0),
            direction: Some((m[4] >> 4) as f32 * 22.5),
            wind: d(5),
            ..base
        })
    })
}

/// Digest (16), number (32), kind (4), `S` channel (3), wind (24, inverted), direction (12), 4 free, temperature and humidity or
/// (inverted) rain (24), UV (12, inverted), flags (4), sum
fn bresser_6in1(p: &Package) -> Option<Reading> {
    frames(p, &[0xAA, 0xAA, 0x2D, 0xD4], 18).find_map(|b| {
        if lfsr16(&b[2..17], 0x8810, 0x5412) as u64 != number(&b[..2]) || sum(&b[2..18]) as u8 != 0xFF {
            return None;
        }
        let kind = b[6] >> 4;
        let not: Vec<u8> = b.iter().map(|b| !b).collect();
        let is_rain = b[16] & 1 == 1;
        let mut r = Reading {
            name: match kind {
                2 => Some("Bresser thermometer"),
                3 => Some("Bresser pool thermometer"),
                4 => Some("Bresser soil sensor"),
                _ => None,
            },
            id: Some(number(&b[2..6])),
            channel: Some(b[6] & 7),
            check: 30,
            ..Default::default()
        };
        if is_rain {
            r.rain = decimal(&not, 24, 6).map(|x| x / 10.0);
        } else if let Some(t) = decimal(&b, 24, 3) {
            // below zero: 1000 more, except in one model
            let minus = b[13] & 8 != 0;
            r.temperature = Some(if minus && t < 500.0 { -t } else if minus { t - 1000.0 } else { t } / 10.0);
            r.battery_low = Some(b[13] & 2 == 0);
            let h = decimal(&b, 28, 2);
            if kind == 4 {
                const MOISTURE: [u8; 16] = [0, 7, 13, 20, 27, 33, 40, 47, 53, 60, 67, 73, 80, 87, 93, 99];
                r.note = h.and_then(|h| MOISTURE.get((h as usize).wrapping_sub(1))).map(|m| format!("soil moisture {m} %")).unwrap_or_default();
            } else if kind != 3 {
                r.humidity = h.filter(|h| *h > 0.0);
            }
        }
        if !matches!(kind, 2..=4) {
            if let (Some(gust), Some(high), Some(low)) = (decimal(&not, 14, 3), decimal(&not, 18, 2), decimal(&not, 17, 1)) {
                r.gust = Some(gust / 10.0);
                r.wind = Some(high + low / 10.0);
                r.direction = decimal(&b, 20, 3).filter(|d| *d <= 360.0);
            }
            if b[16] & 15 == 0 {
                r.uv = decimal(&not, 30, 3).map(|x| x / 10.0);
            }
        }
        Some(r)
    })
}

/// All bytes are mixed with AA. Digest (16), number (16), direction (12), 4 free, kind and channel (8, not mixed), gust and wind (3
/// digits each), rain (6), 8 free, temperature (3), flags, humidity (2), light (6), UV (3)
fn bresser_7in1(p: &Package) -> Option<Reading> {
    frames(p, &[0xAA, 0xAA, 0x2D, 0xD4], 23).find_map(|mut raw| {
        raw.resize(raw.len().max(25), 0);
        let kind = raw[6] >> 4;
        let b: Vec<u8> = raw.iter().map(|b| b ^ 0xAA).collect();
        if raw[21] == 0 || lfsr16(&b[2..25], 0x8810, 0xBA95) as u64 ^ number(&b[..2]) != 0x6DF1 {
            return None;
        }
        let d = |from, n| decimal(&b, from, n);
        let base = Reading { id: Some(number(&b[2..4])), channel: Some(raw[6] & 7), battery_low: Some(b[15] & 6 == 6), check: 26, ..Default::default() };
        let gas = |name, what: &str, unit: &str| Reading { name: Some(name), note: d(8, 4).map(|x| format!("{what} {x:.0} {unit}")).unwrap_or_default(), ..base.clone() };
        match kind {
            1 | 12 | 13 => {
                let t = d(28, 3)?;
                let wind = kind != 12;
                Some(Reading {
                    name: match kind {
                        12 => Some("Bresser 3-in-1"),
                        13 => Some("Bresser 8-in-1"),
                        _ => None,
                    },
                    temperature: Some(if t > 600.0 { t - 1000.0 } else { t } / 10.0),
                    humidity: d(32, 2),
                    rain: d(20, 6).map(|x| x / 10.0),
                    direction: d(8, 3).filter(|_| wind),
                    gust: d(14, 3).filter(|_| wind).map(|x| x / 10.0),
                    wind: d(17, 3).filter(|_| wind).map(|x| x / 10.0),
                    lux: d(34, 6).filter(|_| wind),
                    uv: d(40, 3).filter(|_| wind).map(|x| x / 10.0),
                    ..base.clone()
                })
            }
            8 => Some(Reading { name: Some("Bresser air quality"), note: d(21, 4).zip(d(25, 4)).map(|(a, b)| format!("PM2.5 {a:.0}, PM10 {b:.0} µg/m³")).unwrap_or_default(), ..base.clone() }),
            10 => Some(gas("Bresser CO2", "CO2", "ppm")),
            11 => Some(gas("Bresser formaldehyde", "formaldehyde", "ppb")),
            _ => None,
        }
    })
}

/// Also mixed with AA: digest (16), number (16), strikes (3 digits), `B???`, kind 9 and channel 0 (not mixed), distance in km
fn bresser_lightning(p: &Package) -> Option<Reading> {
    frames(p, &[0xAA, 0xAA, 0x2D, 0xD4], 10).find_map(|raw| {
        let b: Vec<u8> = raw[..10].iter().map(|b| b ^ 0xAA).collect();
        if raw[6] & 0xF7 != 0x90 || lfsr16(&b[2..10], 0x8810, 0xABF9) as u64 ^ number(&b[..2]) != 0x899E {
            return None;
        }
        // the first digit counts to 15
        let strikes = (b[4] >> 4) as u32 * 100 + (b[4] & 15) as u32 * 10 + (b[5] >> 4) as u32;
        Some(Reading { id: Some(number(&b[2..4])), battery_low: flag(raw[5], 3), note: format!("{strikes} strikes, last at {} km", b[7]), check: 24, ..Default::default() })
    })
}

/// Manchester twice. A8, `??CC` and temperature + 40 (12), `B` and humidity (7), digest (16)
fn tfa_303196(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        // the pattern reaches four bits into the data
        r.find(&[0x55, 0x56], 16).into_iter().find_map(|k| {
            let b = r.manchester(k - 4).bytes(0, 6)?;
            if b[0] != 0xA8 {
                return None;
            }
            // the number is hidden in the digest, so that a wrong frame looks like another sensor
            let id = lfsr16(&b[..4], 0x8810, 0x22D0) as u64 ^ number(&b[4..]);
            air(id, Some((b[1] >> 4 & 3) + 1), tenth(field(&b, 12, 12) as i32 - 400), Some((b[3] & 0x7F) as f32), flag(b[3], 7), 9)
        })
    })
}

/// Number (24), `B???NNN?`, temperature + 40 (12), A, AA, digest
fn marbella(p: &Package) -> Option<Reading> {
    frames(p, SYNC, 8).find_map(|b| {
        if b[6] != 0xAA || lfsr8_mirrored(&b[..7], 0x31, 0x31) != b[7] {
            return None;
        }
        air(number(&b[..3]), None, tenth(field(&b, 32, 12) as i32 - 400), None, flag(b[3], 7), 17)
    })
}

/// Number, `BPCC0000`, temperature + 40 (12), humidity (12), AA 55 AA, digest
fn thermopro_tx7b(p: &Package) -> Option<Reading> {
    frames(p, &[0x55, 0x2D, 0xD4], 9).find_map(|b| {
        if b[5..8] != [0xAA, 0x55, 0xAA] || lfsr8_back(&b[..8], 0x98, 0x25) != b[8] {
            return None;
        }
        air(b[0] as u64, Some((b[1] >> 4 & 3) + 1), tenth(field(&b, 16, 12) as i32 - 400), Some(b[4] as f32), flag(b[1], 7), 30)
    })
}

/// Every byte lowest bit first. What it is (4 bits), `B` and number (3), wind (mph), direction, a value that is different in every
/// message (3 bytes), CRC-16
fn davis(p: &Package) -> Option<Reading> {
    frames(p, &[0xAA, 0xCB, 0x89], 8).find_map(|b| {
        let b: Vec<u8> = b[..8].iter().map(|b| b.reverse_bits()).collect();
        if b[..6] == [0; 6] || crc16(&b, 0x1021, 0) != 0 {
            return None;
        }
        let ten = field(&b, 24, 10);
        let digital = b[4] & 8 != 0;
        let mut r = Reading {
            id: Some((b[0] & 7) as u64 + 1),
            wind: Some(b[1] as f32 * 0.447_04),
            direction: (b[2] != 0).then_some(b[2] as f32 * 360.0 / 255.0),
            battery_low: flag(b[0], 3),
            check: 18,
            ..Default::default()
        };
        match b[0] >> 4 {
            4 if ten != 0x3FF => r.uv = Some(ten as f32 / 50.0),
            6 if ten < 0x3FE => r.note = format!("sun {:.0} W/m²", ten as f32 * 1.758),
            8 if digital => r.temperature = Some(celsius(tenth(signed(field(&b, 24, 12), 12)))),
            // an older sensor: a resistor that depends on the temperature
            8 if (1..=1000).contains(&ten) => {
                let kiloohm = 0.018_810_99 / (1.0 / ten as f64 - 0.000_998_802_7);
                r.temperature = Some((1.0 / (0.002_783_573 + 0.000_250_940_6 * kiloohm.ln()) - 273.0) as f32);
            }
            9 => r.gust = Some(b[3] as f32 * 0.447_04),
            0xA => {
                let h = (b[4] as u32 >> 4) << 8 | b[3] as u32;
                r.humidity = (h != 0).then(|| if digital { h as f32 / 10.0 } else { 710.23 - 0.301 * h as f32 }.clamp(0.0, 100.0));
            }
            0xE if b[3] != 0x80 => r.note = format!("rain counter {}", b[3] & 0x7F),
            _ => {}
        }
        Some(r)
    })
}

/// AA, kind (A thermometer, 0 station) and channel, number, flags, values, sum in byte 31 (Emax) or 19 (Vevor). In the stations most
/// bytes are one more than their value, so that no byte is zero.
fn emax(p: &Package) -> Option<Reading> {
    frames(p, &[0xAA, 0xCA, 0xCA, 0x54], 21).find_map(|b| {
        let less = |k: usize| b[k].wrapping_sub(1) as u32;
        let two = |k: usize| less(k) << 8 | less(k + 1);
        // bit 15: ten times as bright
        let light = |k: usize| {
            let x = two(k);
            Some(if x & 0x8000 != 0 { (x & 0x7FFF) * 10 } else { x } as f32)
        };
        if b[0] != 0xAA {
            return None;
        }
        if b[1] == 0 && sum(&b[..19]) as u8 == b[19] && b[20] == b[18].wrapping_add(1) {
            let v = air(field(&b, 16, 16), None, tenth(field(&b, 40, 16) as i32 - 500), Some(b[7] as f32), flag(b[4], 7), 30)?;
            return Some(Reading {
                name: Some("Vevor 7-in-1"),
                wind: Some(two(8) as f32 / 30.0),
                gust: Some(b[10] as f32 / 4.5),
                direction: Some((two(11) & 0xFFF) as f32),
                rain: Some(two(13) as f32 * 0.233),
                uv: Some((b[15] & 0x1F).saturating_sub(1) as f32),
                lux: light(16),
                ..v
            });
        }
        if b.len() < 32 {
            return None;
        }
        let kind = b[1] >> 4;
        let id = field(&b, 16, 12);
        let low = flag(b[3], 3);
        let channel = Some(b[1] & 15);
        let model = b[3] & 3;
        let s = sum(&b[..31]) as u8;
        if kind != 0 {
            let t = (field(&b, 36, 8) as i32) << 4 | (b[6] & 15) as i32;
            return match model {
                1 if s == b[31] => Some(Reading { name: Some("Emax thermometer"), ..air(id, channel, celsius(tenth(t - 900)), Some(b[7] as f32), low, 20)? }),
                3 if s.wrapping_sub(0x9A) == b[31] => Some(Reading { name: Some("Altronics X7064A"), ..air(id, channel, tenth(t - 500), Some(b[7] as f32), low, 20)? }),
                _ => None,
            };
        }
        if s != b[31] {
            return None;
        }
        let t = field(&b, 36, 12) as i32;
        let gusts = b[29] == 0x16;
        let dark = b[14..16] == [1, 1];
        // one station (LaCrosse WSTX62) writes °C
        let c = if gusts && !dark { tenth(t - 500) } else { celsius(tenth(t - 900)) };
        let sun = !(gusts && dark || less(13) >> 6 == 3);
        let v = air(id, channel, c, Some(b[6] as f32), low, 20)?;
        Some(Reading {
            name: Some(if gusts && !dark { "LaCrosse WSTX62" } else { "Emax W6" }),
            wind: Some(two(7) as f32 / 18.0),
            direction: Some((two(9) & 0xFFF) as f32),
            rain: Some(two(11) as f32 * 0.2),
            gust: gusts.then_some(b[16] as f32 / 5.4),
            uv: sun.then_some((less(13) & 0x1F) as f32),
            lux: if sun { light(14) } else { None },
            ..v
        })
    })
}
