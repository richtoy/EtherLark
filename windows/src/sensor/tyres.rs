//! Tyre pressure sensors (TPMS).
//!
//! One function per type. Each looks for the pattern in front of a frame, undoes the coding, and
//! believes the result only if the checksum is right. Names, layouts and scales were learnt
//! from the comments of rtl_433 (GPL-2.0-or-later, <https://github.com/merbanan/rtl_433>) by many
//! contributors; the code here is new.
//!
//! Pressures are above the pressure of the air around (what a gauge shows), in kPa. 100 kPa = 1 bar.
//! The scales of some types are only fitted to a few cars.
//!
//! Most of these send the same way: FSK with about 19 kbit/s, Manchester coded, after a long run of
//! 0101… that ends in ..0110. Then only the length and the checksum tell the types apart.

use super::bits::{Bits, Package, Slice, crc7, crc8, crc16, sum, xor};
use super::{Device, Kind, Reading};

const fn pcm(bit: f32) -> Slice {
    Slice::Pcm { bit, gap: 5000.0, reset: 5000.0 }
}
const fn half(half: f32, reset: f32) -> Slice {
    Slice::Manchester { half, reset }
}
const fn tyre(name: &'static str, used: &'static str, fsk: bool, slice: Slice, read: fn(&Package) -> Option<Reading>) -> Device {
    Device { name, used, kind: Kind::Tyre, fsk, slice, read }
}

pub const DEVICES: &[Device] = &[
    tyre("Schrader GG4", "several makes", false, half(120.0, 480.0), schrader),
    tyre("Schrader EG53MA4 / GM", "Opel, Saab, Chevrolet, GM", false, half(122.0, 800.0), schrader_gm),
    tyre("Schrader SMD3MA4", "Subaru, Nissan, Infiniti, Renault Koleos", false, pcm(120.0), schrader_smd),
    tyre("Schrader BMW MRXBC5A4", "BMW", false, half(123.0, 800.0), schrader_bmw),
    tyre("Schrader RDC3", "motorcycles", false, half(122.0, 375.0), schrader_motorcycle),
    tyre("Schrader FSK", "Hyundai i20", true, pcm(52.0), schrader_fsk),
    tyre("Steelmate", "Steelmate, R-Lake (added later)", true, half(50.0, 300.0), steelmate),
    tyre("VDO TG1C", "Abarth 124, Fiat 124, Mazda MX-5", true, pcm(52.0), abarth),
    tyre("EGQ Q85", "Shenzhen EGQ (added later)", true, pcm(52.0), egq),
    tyre("Airpuxem", "Airpuxem (added later)", true, pcm(52.0), airpuxem),
    tyre("AVE", "AVE (added later)", true, pcm(100.0), ave),
    tyre("BMW Gen 4/5", "BMW, Audi", true, pcm(25.0), bmw),
    tyre("BMW Gen 2/3", "BMW", true, pcm(52.0), bmw3),
    tyre("Careud", "Careud, motorcycles and trucks", true, pcm(52.0), careud),
    tyre("VDO Citroën", "Citroën, Peugeot, Fiat, Mitsubishi", true, pcm(52.0), citroen),
    tyre("Continental Jeep", "Jeep", true, pcm(52.0), jeep),
    tyre("EezTire", "EezTire, Carchet, TST 507 (added later)", false, pcm(50.0), eeztire),
    tyre("TRW GQ4-44T", "Hyundai Elantra, Honda Civic", true, pcm(49.0), elantra),
    tyre("VDO Ford", "Ford", true, pcm(52.0), ford),
    tyre("Gear Hive", "Gear Hive (added later)", false, half(120.0, 800.0), gear_hive),
    tyre("TRW Honda", "Honda", true, pcm(50.0), honda),
    tyre("VDO Hyundai", "Hyundai, Kia", true, pcm(52.0), hyundai),
    tyre("SP372", "iMars T240, Jansite TY-468 (added later)", false, pcm(50.0), sp372),
    tyre("Jansite TY02S", "Jansite (added later)", true, pcm(52.0), jansite),
    tyre("Jansite Solar", "Jansite (added later)", true, pcm(51.0), jansite_solar),
    tyre("Jansite TY588", "Jansite (added later)", true, pcm(51.0), jansite_ty588),
    tyre("TRW Kia", "Kia Rio, Hyundai", true, pcm(50.0), kia),
    tyre("Mercedes Sprinter", "Mercedes-Benz Sprinter", true, half(25.0, 2000.0), mercedes),
    tyre("Nissan", "Nissan", true, pcm(117.0), nissan),
    tyre("Pacific PMV-107J", "Toyota, Lexus (315 MHz)", true, pcm(100.0), pmv107j),
    tyre("Pacific PMV-C210", "Toyota, Lexus", true, pcm(52.0), toyota),
    tyre("Porsche", "Porsche Boxster, Cayman", true, pcm(52.0), porsche),
    tyre("Renault", "Renault, Dacia", true, pcm(52.0), renault),
    tyre("Renault 0435R", "Renault Mégane III, Laguna III, Zoe", true, pcm(52.0), renault_0435r),
    tyre("Sefis M3", "Sefis, Careud, Sykik (added later)", true, pcm(52.0), sefis),
    tyre("SmarTire", "Aston Martin DB9", false, pcm(167.0), smartire),
    tyre("Truck Solar", "trucks (added later)", true, pcm(52.0), truck),
    tyre("TRW GQ4-70T", "Chrysler, Dodge, Jeep, Fiat", false, half(52.0, 150.0), trw),
    tyre("TRW GQ4-70T", "Chrysler, Dodge, Jeep, Fiat", true, half(52.0, 150.0), trw),
    tyre("TyreGuard 400", "Davies Craig (added later)", false, half(100.0, 500.0), tyreguard),
    tyre("Valve cap solar", "sets with a solar display (added later)", false, Slice::Pcm { bit: 111.0, gap: 1000.0, reset: 4000.0 }, valve_cap),
    tyre("Zeepin C240", "Zeepin (added later)", false, pcm(54.0), zeepin),
];

/// pounds per square inch
const PSI: f32 = 6.894_76;

/// The end of a run of 0101…
const SYNC: ([u8; 3], usize) = ([0xAA, 0xAA, 0xA9], 24);
const SYNC16: ([u8; 2], usize) = ([0xAA, 0xA9], 16);

fn number(b: &[u8]) -> u64 {
    b.iter().fold(0, |x, &b| x << 8 | b as u64)
}

/// Every Manchester coded stretch behind `sync` with at least `n` whole bytes, and its length in bits.
fn coded(p: &Package, sync: (&[u8], usize), n: usize) -> impl Iterator<Item = (Vec<u8>, usize)> {
    behind(p, sync, n, Bits::manchester)
}
fn differential(p: &Package, sync: (&[u8], usize), n: usize) -> impl Iterator<Item = (Vec<u8>, usize)> {
    behind(p, sync, n, Bits::differential)
}
fn behind(p: &Package, sync: (&[u8], usize), n: usize, code: fn(&Bits, usize) -> Bits) -> impl Iterator<Item = (Vec<u8>, usize)> {
    p.rows.iter().flat_map(move |r| r.find(sync.0, sync.1).into_iter().map(move |k| code(r, k)).collect::<Vec<_>>()).filter_map(move |b| Some((b.bytes(0, n)?, b.len())))
}
/// The `n` bytes behind each `sync`, without further coding.
fn plain<'a>(p: &'a Package, sync: (&'a [u8], usize), n: usize) -> impl Iterator<Item = Vec<u8>> + 'a {
    p.rows.iter().flat_map(move |r| r.find(sync.0, sync.1).into_iter().filter_map(|k| r.bytes(k, n)).collect::<Vec<_>>())
}
fn inverted(b: Vec<u8>) -> Vec<u8> {
    b.into_iter().map(|b| !b).collect()
}

/// Pressure in kPa and temperature in °C. None if no tyre can be like that.
fn tyre_values(id: u64, kpa: f32, celsius: f32, check: u8) -> Option<Reading> {
    ((-45.0..=126.0).contains(&celsius) && kpa <= 1400.0 && id != 0).then(|| Reading {
        id: Some(id),
        tyre_kpa: Some(kpa.max(0.0)),
        temperature: Some(celsius),
        check,
        ..Default::default()
    })
}

fn schrader(p: &Package) -> Option<Reading> {
    let r = p.rows.iter().find(|r| (66..=70).contains(&r.len()))?;
    (2..=6).filter_map(|k| r.bytes(k, 8)).find_map(|b| {
        if b[0] >> 4 != 0xF || b[7] != crc8(&b[..7], 0x07, 0xF0) {
            return None;
        }
        tyre_values(number(&b[1..5]) & 0xFFF_FFFF, b[5] as f32 * 2.5, b[6] as f32 - 50.0, 12)
    })
}

fn schrader_gm(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        // the first seven bits of the flags are always the same; the pattern ends inside them
        r.find(&[0, 0, 0, 0x4C], 31).into_iter().find_map(|k| {
            let b = r.bytes(k - 7, 10)?;
            // the frame ends the row
            if sum(&b[..9]) as u8 != b[9] || r.len() > k + 73 + 4 {
                return None;
            }
            let low = (b[2] >> 5 & 1) == 1;
            let v = tyre_values(number(&b[3..7]), b[7] as f32 * 2.75, b[8] as f32 - 60.0, 15)?;
            Some(Reading { battery_low: Some(low), ..v })
        })
    })
}

fn schrader_smd(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        // the last bit of the pattern counts as the first data bit
        r.find(&[0x55, 0x5E], 16).into_iter().find_map(|k| {
            let b = r.manchester(k - 2).not();
            // 1 fixed, 3 flags, 24 number, 8 pressure, 2 check
            if !(38..=40).contains(&b.len()) || (0..19).map(|k| b.number(2 * k, 2).unwrap_or(0)).sum::<u64>() % 4 != 1 {
                return None;
            }
            let (flags, id, raw) = (b.number(1, 3)?, b.number(4, 24)?, b.number(28, 8)? as f32);
            let what = match flags {
                0 => "learning",
                3 => "pressure changes quickly",
                5 => "woken up",
                7 => "driving",
                _ => "",
            };
            (id != 0).then(|| Reading {
                id: Some(id),
                tyre_kpa: Some(raw * 0.2 * PSI),
                note: format!("{what}{}if the sensor is a NIS315G3 (Nissan, Infiniti): {:.2} bar", if what.is_empty() { "" } else { "; " }, raw * 0.25 * PSI / 100.0),
                check: 9,
                ..Default::default()
            })
        })
    })
}

fn schrader_bmw(p: &Package) -> Option<Reading> {
    p.rows.iter().filter(|r| (60..=62).contains(&r.len())).find_map(|r| {
        let k = *r.find(&[0x7F, 0xFF], 16).first()?;
        let (id, kpa) = (r.number(k + 3, 24)?, r.number(k + 27, 9)? as f32);
        let celsius = r.number(k + 38, 7)? as f32 - 50.0;
        // over number, pressure and the two check bits themselves
        let all = &r.0[k + 3..k + 38];
        let ones = all.iter().filter(|b| **b).count();
        let even = all.iter().step_by(2).filter(|b| **b).count();
        if r.number(k + 36, 2)? as usize != (even + 2 * ones + 3) % 4 || kpa > 450.0 || !(-40.0..=85.0).contains(&celsius) || id == 0xFF_FFFF {
            return None;
        }
        tyre_values(id, kpa, celsius, 9)
    })
}

fn schrader_motorcycle(p: &Package) -> Option<Reading> {
    plain(p, (&[0x7F, 0xF8], 13), 7).find_map(|b| {
        if crc8(&b, 0x07, 0xE0) != 0 {
            return None;
        }
        let kpa = ((b[3] & 3) as u16 * 256 + b[4] as u16) as f32 * 0.5;
        tyre_values(number(&b[..4]) >> 2 & 0xFF_FFFF, kpa, b[5] as f32 - 50.0, 12)
    })
}

fn schrader_fsk(p: &Package) -> Option<Reading> {
    // many others look the same but are longer
    coded(p, (&SYNC.0, SYNC.1), 9).filter(|(_, n)| *n <= 76).find_map(|(b, _)| {
        if sum(&b[..8]) as u8 != b[8] || b[5] & 0x48 != 0 {
            return None;
        }
        let raw = (b[4] as u16) << 1 | b[5] as u16 >> 7;
        let v = tyre_values(number(&b[..4]), raw as f32 * 0.25 * PSI, b[6] as f32 - 55.0, 10)?;
        let note = match b[7] {
            0x01 => "pressure changes",
            0x0E | 0x1C | 0x1D => "driving",
            _ => "",
        };
        Some(Reading { note: note.into(), ..v })
    })
}

fn steelmate(p: &Package) -> Option<Reading> {
    // lowest bit first, and the other way round
    p.rows.iter().find_map(|r| {
        r.find(&[0, 0, 0x7F], 24).into_iter().find_map(|k| {
            let b: Vec<u8> = inverted(r.bytes(k - 8, 7)?).into_iter().map(u8::reverse_bits).collect();
            if sum(&b[..6]) as u8 != b[6] {
                return None;
            }
            let v = tyre_values(number(&b[1..3]), b[3] as f32 * 3.125, b[4] as f32 - 50.0, 14)?;
            let note = match b[5] {
                0xFF => "leaks quickly".into(),
                0xFE => "leaks slowly".into(),
                mv => format!("battery {:.2} V", 3.9 - mv as f32 * 0.01),
            };
            Some(Reading { note, ..v })
        })
    })
}

fn abarth(p: &Package) -> Option<Reading> {
    coded(p, (&SYNC.0, SYNC.1), 9).filter(|(_, n)| *n < 90).find_map(|(b, _)| if xor(&b) != 0 { None } else { tyre_values(number(&b[..4]), b[5] as f32 * 1.38, b[6] as f32 - 50.0, 8) })
}

fn egq(p: &Package) -> Option<Reading> {
    coded(p, (&SYNC.0, SYNC.1), 12).find_map(|(b, _)| {
        if xor(&b[..9]) != 0 || crc16(&b[..10], 0x1021, 0xFFFF) != u16::from_le_bytes([b[10], b[11]]) {
            return None;
        }
        tyre_values(number(&b[..4]), b[5] as f32 * 3.0, b[6] as f32 - 55.0, 24)
    })
}

fn airpuxem(p: &Package) -> Option<Reading> {
    p.rows.iter().flat_map(|r| r.find(&SYNC.0, SYNC.1).into_iter().map(|k| r.manchester(k))).find_map(|m| {
        let b = m.bytes(4, 9)?;
        if m.number(0, 4)? != 5 || b[8] != crc8(&b[..8], 0x2F, 0xAA) {
            return None;
        }
        let raw = b[5] as u16 | (b[4] as u16 >> 7) << 8 | (b[4] as u16 >> 3 & 1) << 9;
        let v = tyre_values(number(&b[..4]), raw as f32 - 100.0, b[6] as i8 as f32, 12)?;
        Some(Reading { note: format!("position {}, battery {:.1} V", b[4] & 7, b[7] as f32 * 0.02), ..v })
    })
}

fn ave(p: &Package) -> Option<Reading> {
    differential(p, (&[0xCC, 0xCC, 0xCC, 0xCD], 32), 8).find_map(|(b, _)| {
        if crc8(&b, 0x31, 0xFF) != 0 {
            return None;
        }
        let (zero, step) = match b[6] >> 6 {
            0 => (47.0, 2.352),
            2 => (18.2, 5.491),
            3 => (0.0, 5.491),
            _ => (0.0, 2.352),
        };
        let v = tyre_values(number(&b[..4]), (b[4] as f32 - zero) * step, b[5] as f32 - 50.0, 16)?;
        Some(Reading { battery_low: Some(b[6] >> 3 & 7 == 7), ..v })
    })
}

fn bmw(p: &Package) -> Option<Reading> {
    let sync: (&[u8], usize) = (&[0xAA, 0x59], 16);
    let maker = |id: u8| match id {
        0x03 => "HUF",
        0x23 => "Schrader",
        0x80 => "Continental",
        0x88 => "Audi",
        _ => "",
    };
    let long = coded(p, sync, 11).map(|(b, _)| inverted(b)).find_map(|b| {
        if crc8(&b, 0x2F, 0xAA) != 0 {
            return None;
        }
        let v = tyre_values(number(&b[1..5]), b[5] as f32 * 2.45, b[6] as f32 - 52.0, 16)?;
        let set = if b[0] == 3 { format!(", should be {:.1} bar", b[9] as f32 * 0.0245) } else { String::new() };
        Some(Reading { note: format!("made by {}{set}", if maker(b[0]).is_empty() { "?" } else { maker(b[0]) }), ..v })
    });
    // Audi sends a shorter one when the pressure changes quickly
    long.or_else(|| {
        coded(p, sync, 8).filter(|(_, n)| *n < 88).map(|(b, _)| inverted(b)).find_map(|b| {
            if crc8(&b, 0x2F, 0xAA) != 0 {
                return None;
            }
            let v = tyre_values(number(&b[1..5]), b[5] as f32 * 2.45, b[6] as f32 - 52.0, 14)?;
            Some(Reading { note: "pressure changes quickly (Audi)".into(), ..v })
        })
    })
}

fn bmw3(p: &Package) -> Option<Reading> {
    // the third generation has one byte more
    let find = |n| differential(p, (&[0xCC, 0xCD], 16), n).map(|x| x.0).find(|b| crc16(b, 0x1021, 0) == 0);
    find(10).or_else(|| find(11)).and_then(|b| tyre_values(number(&b[..4]), (b[4] as f32 - 43.0) * 2.5, b[5] as f32 - 40.0, 16))
}

fn careud(p: &Package) -> Option<Reading> {
    let sync: (&[u8], usize) = (&[0x56, 0x96, 0xA5, 0xAA], 32);
    // every byte before the key is mixed with it
    if let Some(b) = coded(p, sync, 7).map(|x| inverted(x.0)).find(|b| crc16(b, 0x8005, 0) == 0) {
        let k = b[4];
        let id = number(&[b[0] ^ k, b[1] ^ k]);
        return tyre_values(id, (b[3] ^ k) as f32 * 1.576 - 3.0, (b[2] ^ k) as f32 - 55.0, 24);
    }
    let b = coded(p, sync, 9).map(|x| inverted(x.0)).find(|b| crc16(b, 0x8005, 0) == 0)?;
    let k = b[6];
    let v = tyre_values(number(&[b[0], b[1], b[2] ^ k, b[3] ^ k]), 0.0, (b[4] ^ k) as f32 - 55.0, 24)?;
    Some(Reading { tyre_kpa: None, note: format!("truck; pressure value {} (scale not known)", b[5] ^ k), ..v })
}

/// Citroën and Jeep send the same frame, with other steps of pressure.
fn vdo(p: &Package) -> Option<Vec<u8>> {
    coded(p, (&SYNC16.0, SYNC16.1), 10).filter(|(_, n)| *n <= 81).map(|x| x.0).find(|b| xor(&b[1..]) == 0 && b[6] != 0 && b[7] != 0)
}
fn citroen(p: &Package) -> Option<Reading> {
    let b = vdo(p)?;
    tyre_values(number(&b[1..5]), b[6] as f32 * 1.364, b[7] as f32 - 50.0, 8)
}
fn jeep(p: &Package) -> Option<Reading> {
    let b = vdo(p)?;
    // Nobody drives with 1.5 bar in a Citroën, but a Jeep then has 3 bar.
    let check = if (60..110).contains(&b[6]) { 9 } else { 7 };
    tyre_values(number(&b[1..5]), b[6] as f32 * 2.728, b[7] as f32 - 50.0, check)
}

fn eeztire(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        let m = r.manchester(0);
        // the whole row, and nothing else
        let b = m.bytes(0, 10).filter(|_| m.len() == 80)?;
        let mut s = sum(&b[3..]);
        if s > 255 {
            s |= 0x80;
        }
        // Frames of the SP372 family can have the same checksum: they repeat their first byte.
        if s as u8 != b[2] || b[8] & 0x0F != 0 || b[9] & 0xDE != 0 || b[9] == b[2] && (b[2] ^ b[3]) & 15 == 0 {
            return None;
        }
        let kpa = ((b[9] & 1) as u16 * 256 + b[6] as u16) as f32 * 2.5;
        let v = tyre_values(number(&b[3..6]), kpa, b[7] as f32 - 50.0, 16)?;
        let note = match b[8] >> 4 & 3 {
            1 => "leaks quickly",
            2 | 3 => "is being inflated",
            _ => "",
        };
        Some(Reading { battery_low: Some(b[8] >> 7 == 1), note: note.into(), ..v })
    })
}

fn elantra(p: &Package) -> Option<Reading> {
    coded(p, (&[0x71, 0x55], 16), 8).find_map(|(b, _)| {
        if crc8(&b, 0x07, 0) != 0 {
            return None;
        }
        let v = tyre_values(number(&b[2..6]), b[0] as f32 + 60.0, b[1] as f32 - 50.0, 16)?;
        Some(Reading { battery_low: Some(b[6] >> 1 & 1 == 1), ..v })
    })
}

fn ford(p: &Package) -> Option<Reading> {
    coded(p, (&SYNC16.0, SYNC16.1), 8).filter(|(_, n)| *n < 72).find_map(|(b, _)| {
        if sum(&b[..7]) as u8 != b[7] || b[6] & 0x90 != 0 || number(&b[..4]) == 0 {
            return None;
        }
        let note = match b[6] & 0x4C {
            0x08 => "learning",
            0x04 => "standing still",
            0x44 => "driving",
            _ => return None,
        };
        let raw = (b[6] as u16 & 0x20) << 3 | b[4] as u16;
        Some(Reading {
            id: Some(number(&b[..4])),
            tyre_kpa: Some(raw as f32 * 0.25 * PSI),
            // with the highest bit set, it is something else
            temperature: (b[5] < 0x80).then_some(b[5] as f32 - 56.0),
            note: note.into(),
            check: 11,
            ..Default::default()
        })
    })
}

fn gear_hive(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        let k = *r.find(&[0, 0, 0x96, 0x53], 32).first()?;
        let b = r.bytes(k - 8, 10).filter(|_| (71..=73).contains(&(r.len() - k)))?;
        // each byte is mixed with the one before
        let d: Vec<u8> = b.windows(2).map(|w| w[0] ^ w[1]).collect();
        let high = d[7] >> 4 & 3;
        if d[7] < 0x80 || !(1..=2).contains(&high) {
            return None;
        }
        let raw = (high as u16 - 1) * 256 + d[5].wrapping_sub(60) as u16;
        tyre_values(number(&d[1..5]), raw as f32 * 0.2146 * PSI, d[6] as f32 - 107.0, 12)
    })
}

fn honda(p: &Package) -> Option<Reading> {
    coded(p, (&[0xDA, 0xE3, 0x54], 23), 8).find_map(|(b, _)| if crc8(&b, 0x07, 0) != 0 || (1..50).contains(&b[0]) { None } else { tyre_values(number(&b[2..6]), b[0] as f32 * 0.2 * PSI, b[1] as f32 - 50.0, 16) })
}

fn hyundai(p: &Package) -> Option<Reading> {
    coded(p, (&SYNC.0, SYNC.1), 10).find_map(|(b, _)| if b[9] != crc8(&b[..9], 0x07, 0xAA) { None } else { tyre_values(number(&b[1..5]), b[6] as f32 * 1.375, b[7] as f32 - 50.0, 9) })
}

/// Two shops, one chip. Every sensor has constants of its own, and only a few are known: for the
/// others, only the change from message to message says something.
fn sp372(p: &Package) -> Option<Reading> {
    let fits = |b: &Vec<u8>| b[7] == b[0] && (b[0] ^ b[1]) & 15 == 0 && !b.iter().all(|x| *x == b[0]);
    // One bit too early often fits as well: the frame ends the row, so the shortest is right.
    let frames = coded(p, (&[0xAA; 4], 32), 8).map(|(b, n)| (inverted(b), n)).filter(|x| fits(&x.0));
    frames.min_by_key(|x| x.1).and_then(|(b, _)| {
        let unit = b[3].wrapping_add(b[4]);
        let known = match unit {
            0xFB => Some((224.0, 273.0)),
            0x64 => Some((153.0, 201.0)),
            _ => None,
        };
        let (t, q) = (b[2].wrapping_add(b[5]) as f32, b[5].wrapping_add(b[6]) as f32);
        Some(Reading {
            id: Some(unit as u64),
            tyre_kpa: known.map(|k| ((k.1 - q) * 2.5).max(0.0)),
            temperature: known.map(|k| k.0 - t),
            note: if known.is_none() { format!("the scale of this one isn't known: temperature value {}, pressure value {}", 255.0 - t, 255.0 - q) } else { String::new() },
            check: if known.is_some() { 10 } else { 6 },
            ..Default::default()
        })
    })
}

fn jansite(p: &Package) -> Option<Reading> {
    // No checksum is known. The length has to be right, and the values possible.
    let (b, _) = coded(p, (&SYNC.0, SYNC.1), 7).find(|(_, n)| (56..=58).contains(n))?;
    let v = tyre_values(number(&b[..4]) >> 4, b[4] as f32 * 1.7, b[5] as f32 - 50.0, 1)?;
    Some(Reading { note: "no checksum: may be another type".into(), ..v })
}

fn jansite_solar(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        r.find(&[0xA6, 0xA6, 0x5A], 24).into_iter().find_map(|k| {
            // the pattern is itself the start of the coded number DD 33
            let b = inverted(r.manchester(k - 24).bytes(0, 11)?);
            if b[..2] != [0xDD, 0x33] || crc16(&b[2..11], 0x8005, 0) != 0 {
                return None;
            }
            tyre_values(number(&b[2..5]), b[7] as f32 * 1.6, b[6] as f32 - 55.0, 32)
        })
    })
}

fn jansite_ty588(p: &Package) -> Option<Reading> {
    coded(p, (&[0x99, 0xAA, 0x5A, 0x6A, 0x9A, 0xA0], 44), 8).find_map(|(b, _)| {
        if b[7] != b[0] || b[3].wrapping_add(b[4]) != 0x30 || (b[0] ^ b[1]) & 15 != 0 {
            return None;
        }
        let (t, q) = (b[2].wrapping_add(b[5]) as f32 - 139.0, b[5].wrapping_add(b[6]) as f32 - 90.0);
        let v = tyre_values(1, q * 2.5, t, 20).filter(|_| q >= 0.0)?;
        // the number of the sensor isn't known
        Some(Reading { id: None, ..v })
    })
}

fn kia(p: &Package) -> Option<Reading> {
    p.rows.iter().flat_map(|r| r.find(&[0xED, 0x71], 16).into_iter().map(|k| r.manchester(k))).find_map(|m| {
        // four bits, then whole bytes, and five bits of the CRC
        let b = m.bytes(0, 8)?;
        if m.number(64, 5)? as u8 != crc8(&b, 0x07, 0x76) >> 3 {
            return None;
        }
        tyre_values(m.number(20, 32)?, m.number(4, 8)? as f32 * 0.2 * PSI, m.number(12, 8)? as f32 - 50.0, 14)
    })
}

fn mercedes(p: &Package) -> Option<Reading> {
    plain(p, (&[0x00, 0x20], 12), 10).find_map(|b| {
        if crc8(&b, 0x2F, 0xAA) != 0 || !matches!(b[0], 0x83 | 0xA3) {
            return None;
        }
        let v = tyre_values(number(&b[1..5]), b[5] as f32 / 2.75 * PSI, b[6] as f32 - 51.0, 20)?;
        Some(Reading { note: if b[0] == 0xA3 { "driving" } else { "standing still" }.into(), ..v })
    })
}

fn nissan(p: &Package) -> Option<Reading> {
    p.rows.iter().flat_map(|r| r.find(&[0xF5, 0x55, 0x55, 0x55, 0xE0], 36).into_iter().map(|k| r.manchester(k).not())).find_map(|b| {
        // together with a 1 in front, the pairs of bits add up to 1 (modulo 4)
        let mut pairs = Bits(vec![true]);
        pairs.0.extend(b.0.get(..37)?);
        if (0..19).map(|k| pairs.number(2 * k, 2).unwrap_or(0)).sum::<u64>() % 4 != 1 {
            return None;
        }
        let (id, raw) = (b.number(3, 24)?, b.number(27, 8)? as f32);
        (id != 0).then(|| Reading { id: Some(id), tyre_kpa: Some((raw * 0.25 - 3.0).max(0.0) * PSI), check: 11, ..Default::default() })
    })
}

fn pmv107j(p: &Package) -> Option<Reading> {
    p.rows.iter().flat_map(|r| r.find(&[0xF8], 6).into_iter().map(|k| r.differential(k))).find_map(|m| {
        // 66 bits: the CRC treats them as if six zeros came first
        let mut full = Bits(vec![false; 6]);
        full.0.extend(m.0.get(..66)?);
        let b = full.bytes(0, 9)?;
        if crc8(&b[..8], 0x13, 0) != b[8] || b[5] != !b[6] {
            return None;
        }
        let v = tyre_values(number(&b[..5]) >> 6, (b[5] as f32 - 40.0) * 2.48, b[7] as f32 - 40.0, 16)?;
        let note = match (b[4] & 1, b[4] >> 1 & 1) {
            (1, _) => "self test failed",
            (_, 1) => "pressure changes quickly",
            _ => "",
        };
        Some(Reading { battery_low: Some(b[4] >> 5 & 1 == 1), note: note.into(), ..v })
    })
}

fn toyota(p: &Package) -> Option<Reading> {
    p.rows.iter().flat_map(|r| r.find(&[0xA9, 0xE0], 12).into_iter().map(|k| r.differential(k - 1))).find_map(|m| {
        let b = m.bytes(0, 9)?;
        let pressure = m.number(33, 8)? as u8;
        if crc8(&b[..8], 0x07, 0x80) != b[8] || pressure != !b[7] {
            return None;
        }
        tyre_values(number(&b[..4]), (pressure as f32 * 0.25 - 7.0) * PSI, m.number(41, 8)? as f32 - 40.0, 16)
    })
}

fn porsche(p: &Package) -> Option<Reading> {
    differential(p, (&[0x33, 0x33, 0x20], 20), 10).find_map(|(b, _)| if crc16(&b, 0x1021, 0xFFFF) != 0 { None } else { tyre_values(number(&b[..4]), b[4] as f32 * 2.5 - 100.0, b[5] as f32 - 40.0, 16) })
}

fn renault(p: &Package) -> Option<Reading> {
    coded(p, (&SYNC16.0, SYNC16.1), 9).filter(|(_, n)| *n < 80).find_map(|(b, _)| {
        if crc8(&b[..8], 0x07, 0) != b[8] {
            return None;
        }
        let raw = (b[0] as u16 & 3) << 8 | b[1] as u16;
        tyre_values(number(&[b[5], b[4], b[3]]), raw as f32 * 0.75, b[2] as f32 - 30.0, 9)
    })
}

fn renault_0435r(p: &Package) -> Option<Reading> {
    coded(p, (&SYNC16.0, SYNC16.1), 9).filter(|(_, n)| *n < 80).find_map(|(b, _)| {
        // the last byte counts the messages since the car started: 0x80 to 0x9D, then 0
        if xor(&b) != 0 || b[3] & 0xEF != 0xC0 || b[8] != 0 && !(0x80..=0x9E).contains(&b[8]) {
            return None;
        }
        let v = tyre_values(number(&b[..3]), b[4] as f32 / 0.75, b[5] as f32 - 50.0, 14)?;
        Some(Reading { note: if b[6] > 0 { "driving" } else { "" }.into(), ..v })
    })
}

fn sefis(p: &Package) -> Option<Reading> {
    coded(p, (&[0x66, 0x99, 0x96, 0xA6], 32), 9).map(|x| inverted(x.0)).find_map(|b| {
        if crc16(&b, 0x1021, 0) != 0 {
            return None;
        }
        let page = match b[4] >> 5 {
            7 => Some(0),
            4 => Some(1),
            5 => Some(2),
            2 => Some(3),
            _ => None,
        };
        let kpa = page.map(|q: u32| ((q << 13 | (b[4] as u32 & 31) << 8 | b[5] as u32) as f32 - 3584.0) / 102.4);
        Some(Reading {
            tyre_kpa: kpa.map(|k| k.max(0.0)),
            temperature: Some(14.0 + (b[2].wrapping_add(b[5]) & 15) as f32),
            check: 24,
            ..Default::default()
        })
    })
}

fn smartire(p: &Package) -> Option<Reading> {
    p.rows.iter().flat_map(|r| r.find(&[0x32, 0xB4], 16).into_iter().map(|k| r.differential(k))).find_map(|m| {
        // the last bit has no end
        let mut m = Bits(m.0.get(..47)?.to_vec());
        m.0.push(false);
        let b = m.bytes(0, 6)?;
        if crc7(&b, 0x45, 0x6F) != 0 {
            return None;
        }
        // pressure and temperature come in turns
        let (value, kind) = (b[0] as f32 - 40.0, b[1] >> 6);
        (kind < 2).then(|| Reading {
            id: Some(number(&b[1..4]) & 0x3F_FFFF),
            tyre_kpa: (kind == 0).then_some((value * 2.5).max(0.0)),
            temperature: (kind == 1).then_some(value),
            note: if b[4] >> 7 == 1 { "is being inflated" } else { "" }.into(),
            check: 15,
            ..Default::default()
        })
    })
}

fn truck(p: &Package) -> Option<Reading> {
    p.rows.iter().flat_map(|r| r.find(&SYNC.0, SYNC.1).into_iter().map(|k| r.manchester(k))).find_map(|m| {
        let b = m.bytes(4, 9)?;
        let kpa = (b[5] as u16 & 15) << 8 | b[6] as u16;
        if xor(&b) != 0 || kpa > 1200 || b[4] == 0 || b[4] > 40 {
            return None;
        }
        let v = tyre_values(number(&b[..4]), kpa as f32, b[7] as i8 as f32, 11)?;
        Some(Reading { battery_low: Some(b[5] >> 4 & 3 == 0), note: format!("wheel {}", b[4]), ..v })
    })
}

fn trw(p: &Package) -> Option<Reading> {
    let all = plain(p, (&[0x00, 0x01], 16), 10).chain(plain(p, (&[0x7F, 0xFF], 16), 10));
    all.into_iter().find_map(|b| {
        if crc8(&b, 0x07, 0) != 0 || !matches!(b[0], 0x5C..=0x5E) {
            return None;
        }
        let v = tyre_values(number(&b[1..5]), b[6] as f32 * 0.4 * PSI, b[7] as f32 - 50.0, 24)?;
        let change = if matches!(b[5] >> 4, 6 | 9) { ", pressure changes" } else { "" };
        Some(Reading { note: format!("{}{change}", if b[8] == 0x0E { "standing still" } else { "driving" }), ..v })
    })
}

fn tyreguard(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        r.find(&[0xFD, 0x5F, 0xD5, 0xF0], 28).into_iter().find_map(|k| {
            let b = r.bytes(k - 28, 11)?;
            if crc8(&b, 0x31, 0xDD) != 0 {
                return None;
            }
            let v = tyre_values(number(&b[3..7]) & 0xFFF_FFFF, (b[7] as u16 | (b[9] as u16 & 0x70) << 4) as f32, b[8] as f32 - 40.0, 24)?;
            Some(Reading { note: if b[9] & 3 != 0 { "leaks" } else { "" }.into(), ..v })
        })
    })
}

fn valve_cap(p: &Package) -> Option<Reading> {
    let frames: Vec<Vec<u8>> = p
        .rows
        .iter()
        .filter_map(|r| r.find(&[0xAA, 0x90], 12).into_iter().find_map(|k| Some(r.manchester(k - 4).not().bytes(0, 8)?)))
        .collect();
    let b = frames.first()?;
    // no checksum, but every frame is sent twice, and its key comes back at the end
    if frames.len() < 2 || frames[1] != *b || (b[7] ^ b[0]) & 0x7F != 0 {
        return None;
    }
    let less = |x: u8| x.wrapping_sub(b[0]) as u64 & 0x7F;
    let more = |x: u8| x.wrapping_add(b[0]) as u64 & 0x7F;
    let top = |x: u8, k: u32| ((x >> 7) as u64) << k;
    let id = top(b[4], 23) | top(b[5], 22) | top(b[6], 21) | less(b[3]) << 14 | more(b[4]) << 7 | less(b[5]);
    let raw = more(b[6]);
    let mut v = tyre_values(id, (127 - raw) as f32 * 5.0, 106.0 - more(b[2]) as f32, 15)?;
    if raw == 0x7E {
        v.tyre_kpa = None;
    }
    v.note = match less(b[1]) {
        0x68 => "pressure changes",
        0x78 => "taken off",
        _ => "",
    }
    .into();
    Some(v)
}

fn zeepin(p: &Package) -> Option<Reading> {
    coded(p, (&[0xFF, 0xFF, 0xAA, 0xAA, 0xAA, 0xAA], 48), 8).find_map(|(b, _)| {
        let k = b[0];
        if b[1] != k || b[7] != k {
            return None;
        }
        let id = number(&[b[3].wrapping_sub(k), b[4].wrapping_add(k), b[5].wrapping_sub(k)]);
        // 6 or 7 steps are 0.1 bar
        tyre_values(id, b[6].wrapping_add(k) as f32 * 1.54, b[2].wrapping_add(k) as f32 - 50.0, 16)
    })
}
