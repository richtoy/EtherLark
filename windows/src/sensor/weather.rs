//! Weather stations and thermometers that switch their carrier on and off, mostly at 433.92 MHz.
//!
//! One function per type. Layouts and scales were learnt from the comments of rtl_433
//! (GPL-2.0-or-later, <https://github.com/merbanan/rtl_433>) by many contributors; the code here is new.
//!
//! Many cheap sensors have no checksum. They send the same row three to twenty times instead, so [`often`]
//! asks for equal rows, and `check` in the result stays low: then a second message has to confirm it.
//!
//! In the layouts, every letter is a bit (or a nibble where it says so): I number, C channel, B battery,
//! T temperature, H humidity, X checksum.

use super::bits::{Bits, Package, Slice, bcd, crc4, crc8, lfsr8_back, lfsr8_mirrored, lfsr8, nibbles, signed, sum, xor};
use super::{Device, Kind, Reading};

const fn ppm(zero: f32, one: f32, gap: f32, reset: f32) -> Slice {
    Slice::Ppm { zero, one, gap, reset }
}
const fn pwm(one: f32, zero: f32, sync: f32, gap: f32, reset: f32) -> Slice {
    Slice::Pwm { one, zero, sync, gap, reset }
}
const fn pcm(bit: f32, reset: f32) -> Slice {
    Slice::Pcm { bit, gap: reset, reset }
}
const fn half(half: f32, reset: f32) -> Slice {
    Slice::Manchester { half, reset }
}
const fn weather(name: &'static str, used: &'static str, slice: Slice, read: fn(&Package) -> Option<Reading>) -> Device {
    Device { name, used, kind: Kind::Weather, fsk: false, slice, read }
}

// Ways to send that several types share.
/// 0.5 ms on, then 1 or 2 ms off
const SHORT: Slice = ppm(1000.0, 2000.0, 3000.0, 8400.0);
/// 0.5 ms on, then 2 or 4 ms off
const LONG: Slice = ppm(2000.0, 4000.0, 6600.0, 10_500.0);
/// 0.25 or 0.5 ms on, 0.75 ms in total; rows begin with pulses of 0.75 ms
const FAST: Slice = pwm(480.0, 240.0, 800.0, 640.0, 5500.0);
/// 0.5 or 1.5 ms on, 1 ms off (Fine Offset)
const FINE: Slice = pwm(520.0, 1500.0, 0.0, 2000.0, 12_000.0);

pub const DEVICES: &[Device] = &[
    weather("Nexus", "Nexus, FreeTec, Sencor, Solight, Baldr and many others", SHORT, nexus),
    weather("Rubicson", "Rubicson, TFA 30.3197, Solight TE44, EMOS", SHORT, rubicson),
    weather("Eurochron", "Eurochron, Conrad", SHORT, eurochron),
    weather("Hyundai WS Senzor", "Hyundai", SHORT, hyundai),
    weather("Baldr rain gauge", "Baldr, RainPoint", SHORT, baldr_rain),
    weather("Bresser 3CH (old)", "Bresser", SHORT, bresser_old),
    weather("Prologue", "Prologue, ThermoPro TX2, Clas Ohlson", LONG, prologue),
    weather("ThermoPro TX2C", "ThermoPro", LONG, thermopro_tx2c),
    weather("Alecto V1", "Alecto WS3500, Auriol H13726, Ventus WS155, Unitec", LONG, alecto),
    weather("Springfield", "Springfield, soil moisture", LONG, springfield),
    weather("TFA Twin Plus", "TFA 30.3049, Conrad KW9010", LONG, twin_plus),
    weather("TFA Pool", "TFA 30.3160", LONG, tfa_pool),
    weather("Oregon SL109H", "Oregon Scientific", LONG, sl109h),
    weather("Kedsum", "Kedsum, Pearl NC-7415, Conrad S3318P, Esperanza EWS-103", LONG, kedsum),
    weather("Vauno EN8822C", "Vauno, Auriol AFT 77 A1", LONG, vauno),
    weather("Auriol AHFL", "Auriol (Lidl)", LONG, auriol_ahfl),
    weather("Ambient TX-8300", "Ambient Weather, TFA 30.3211", LONG, tx8300),
    weather("inFactory", "inFactory, Pearl, nor-tec, Tchibo", ppm(2000.0, 4000.0, 6000.0, 20_000.0), infactory),
    weather("GT-WT-02", "Globaltronics (Aldi), Auriol", ppm(2500.0, 5000.0, 8000.0, 12_000.0), gt_wt_02),
    weather("ThermoPro TP11", "ThermoPro", ppm(500.0, 1500.0, 2300.0, 4000.0), thermopro_tp11),
    weather("ThermoPro TP12", "ThermoPro TP08, TP12, TP20", ppm(500.0, 1500.0, 2300.0, 4000.0), thermopro_tp12),
    weather("Auriol AFW2A1", "Auriol (Lidl)", ppm(576.0, 1536.0, 2300.0, 3954.0), auriol_afw2a1),
    weather("Auriol AFT 77 B2", "Auriol (Lidl)", ppm(500.0, 920.0, 1104.0, 2275.0), auriol_aft77b2),
    weather("Digitech XC-0324", "Digitech, Ambient Weather FT005TH", ppm(520.0, 1000.0, 3000.0, 3000.0), digitech),
    weather("LaCrosse TX141", "LaCrosse, TFA 30.3221", FAST, tx141),
    weather("Bresser 3CH", "Bresser, Renkforce", FAST, bresser_3ch),
    weather("Geevon", "Geevon TX16-3, TX19-1", FAST, geevon),
    weather("Eurochron EFTH-800", "Eurochron", FAST, efth800),
    weather("TFA Drop", "TFA 30.3233 rain gauge", FAST, tfa_drop),
    weather("GT-WT-03", "Globaltronics (Aldi)", pwm(625.0, 256.0, 860.0, 1000.0, 60_000.0), gt_wt_03),
    weather("Auriol HG02832", "Auriol (Lidl)", pwm(612.0, 252.0, 860.0, 750.0, 5000.0), auriol_hg02832),
    weather("LaCrosse TX3/TX4/TX7", "LaCrosse", pwm(550.0, 1400.0, 0.0, 3000.0, 8000.0), lacrosse),
    weather("LaCrosse WS-2310", "LaCrosse WS-2310, WS-3600", pwm(368.0, 1464.0, 0.0, 3000.0, 8000.0), lacrosse_ws),
    weather("LaCrosse WS7000", "LaCrosse, ELV WS 2000, Conrad", pwm(400.0, 800.0, 0.0, 1100.0, 1100.0), ws7000),
    weather("Ecowitt WH53", "Ecowitt, for pools and ponds", FINE, wh53),
    weather("Rubicson 48942", "Rubicson, for pools", pwm(480.0, 260.0, 730.0, 5000.0, 6000.0), rubicson_pool),
    weather("Fine Offset", "Fine Offset, TFA, Alecto, Froggit, Telldus", FINE, fine_offset),
    weather("Opus XT300", "Opus, Imagintronix, soil moisture", pwm(544.0, 932.0, 0.0, 10_000.0, 31_000.0), opus),
    weather("EMOS E6016", "EMOS", pwm(796.0, 285.0, 1836.0, 1200.0, 3000.0), emos),
    weather("Philips AJ3650", "Philips clock radios", pwm(6000.0, 2000.0, 0.0, 9000.0, 30_000.0), philips),
    weather("Ambient F007TH", "Ambient Weather, TFA 30.3208, SwitchDoc", half(500.0, 1250.0), ambient),
    weather("Cotech 36-7959", "Cotech, SwitchDoc, Sainlogic, Ragova", half(500.0, 1250.0), cotech),
    weather("EMOS TTX201", "EMOS, IROX", half(500.0, 1250.0), ttx201),
    weather("Oregon Scientific", "Oregon Scientific v2.1 and v3", half(460.0, 2400.0), oregon),
    weather("Hideki", "Hideki, Cresta, TFA, Bresser 5CH", pcm(500.0, 4000.0), hideki),
    weather("WT450", "UPM, WT450H, WT260H, WT405H", pcm(976.0, 6000.0), wt450),
    weather("Sainlogic SA8", "Sainlogic, Gevanti", pcm(200.0, 2500.0), sainlogic),
    weather("LaCrosse TX22U", "LaCrosse", pcm(120.0, 5000.0), |p| super::weather_fsk::tx22(&Package { rows: p.rows.iter().map(Bits::not).collect(), at: p.at })),
];

/// The row that comes most often, if that is at least `times` and its length fits.
fn often(p: &Package, times: usize, length: std::ops::RangeInclusive<usize>) -> Option<&Bits> {
    let count = |r: &&Bits| p.rows.iter().filter(|x| x == r).count();
    let r = p.rows.iter().filter(|r| length.contains(&r.len())).max_by_key(count)?;
    (count(&r) >= times && r.0.iter().any(|&b| b) && !r.0.iter().all(|&b| b)).then_some(r)
}

/// What a thermometer says. None if the air can't be like that.
pub fn air(id: u64, channel: Option<u8>, celsius: f32, humidity: Option<f32>, low: Option<bool>, check: u8) -> Option<Reading> {
    ((-50.0..=80.0).contains(&celsius) && humidity.is_none_or(|h| (0.0..=100.0).contains(&h))).then(|| Reading {
        id: Some(id),
        channel,
        temperature: Some(celsius),
        humidity,
        battery_low: low,
        check,
        ..Default::default()
    })
}
fn celsius(fahrenheit: f32) -> f32 {
    (fahrenheit - 32.0) / 1.8
}
fn tenth(x: i32) -> f32 {
    x as f32 / 10.0
}
fn flag(x: u8, bit: u8) -> Option<bool> {
    Some(x >> bit & 1 == 1)
}
/// All four bits of every nibble in the opposite order.
fn mirrored_nibbles(b: &[u8]) -> Vec<u8> {
    b.iter().flat_map(|b| [(b >> 4).reverse_bits() >> 4, (b & 15).reverse_bits() >> 4]).collect()
}

// ---- 1 and 2 ms ----

/// `IIIIIIII B0CCTTTT TTTTTTTT 1111HHHH HHHH`, no checksum. The sauna sensor has 1111 one nibble earlier.
fn nexus(p: &Package) -> Option<Reading> {
    let r = often(p, 3, 36..=40).filter(|r| r.len() != 38 && r.len() != 39)?;
    let b = r.all_bytes();
    if rubicson(p).is_some() {
        return None;
    }
    let channel = Some((b[1] >> 4 & 3) + 1);
    if b[1] & 0x3F == 0x3F && b[3] & 15 == 1 {
        let t = signed((b[2] as u64) << 8 | (b[3] & 0xF0) as u64, 16) >> 4;
        let v = Reading { temperature: Some(tenth(t)), ..air(b[0] as u64, None, 0.0, None, Some(b[1] >> 7 == 0), 8)? };
        return (-20..=1500).contains(&t).then_some(Reading { name: Some("Nexus sauna"), ..v });
    }
    // Two more names for the same, with 0101 instead of 1111; one of them adds 1010 at the end.
    let (name, check) = match (b[3] >> 4, r.len()) {
        (15, 36 | 37) => (None, 6),
        (5, 36 | 37) => (Some("TS-808x"), 6),
        (5, 40) if b[4] & 15 == 10 => (Some("Vocoo 6202"), 10),
        _ => return None,
    };
    if b[1] >> 4 & 3 == 3 {
        return None;
    }
    let t = signed(r.number(12, 12)?, 12);
    let h = r.number(28, 8)? as f32;
    Some(Reading { name, ..air(b[0] as u64, channel, tenth(t), (h > 0.0).then_some(h), Some(b[1] >> 7 == 0), check)? })
}

/// As Nexus, with a CRC in the place of the humidity.
fn rubicson(p: &Package) -> Option<Reading> {
    let (r, check) = often(p, 3, 36..=38).map(|r| (r, 12)).or_else(|| Some((often(p, 1, 36..=37)?, 8)))?;
    let b = r.bytes(0, 4)?;
    let crc = r.number(28, 8)? as u8;
    if b[3] >> 4 != 15 || crc8(&[b[0], b[1], b[2], b[3] & 0xF0, crc], 0x31, 0x6C) != 0 {
        return None;
    }
    air(b[0] as u64, Some((b[1] >> 4 & 3) + 1), tenth(signed(r.number(12, 12)?, 12)), None, Some(b[1] >> 7 == 0), check)
}

/// `IIIIIIII B00P0000 HHHHHHHH TTTTTTTT TTTT`, no checksum
fn eurochron(p: &Package) -> Option<Reading> {
    let r = often(p, 3, 36..=36)?;
    let b = r.bytes(0, 4)?;
    if b[1] & 0x6F != 0 || b[2] == 0 {
        return None;
    }
    air(b[0] as u64, None, tenth(signed(r.number(24, 12)?, 12)), Some(b[2] as f32), flag(b[1], 7), 5)
}

/// `TTTTTTTT TTTTBSCC IIIIIIII`, no checksum
fn hyundai(p: &Package) -> Option<Reading> {
    let r = often(p, 5, 24..=24)?;
    let b = r.bytes(0, 3)?;
    (b[1] & 3 < 3).then_some(())?;
    air(b[2] as u64, Some((b[1] & 3) + 1), tenth(signed(r.number(0, 12)?, 12)), None, Some(b[1] >> 3 & 1 == 0), 3)
}

/// Number (12 bits), flags (4), rain in 1/1000 inch (20)
fn baldr_rain(p: &Package) -> Option<Reading> {
    let r = often(p, 3, 36..=37)?;
    let rain = r.number(16, 20)?;
    let flags = r.number(12, 4)?;
    if rain >= 0x1_0000 || flags & 7 != 0 || r.number(0, 12)? == 0 {
        return None;
    }
    Some(Reading { id: r.number(0, 12), rain: Some(rain as f32 * 0.0254), check: 4, ..Default::default() })
}

/// `II F TTT f HH 0000` in nibbles; the flags are channel (low bit first), button, battery
fn bresser_old(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 52..=52)?;
    let flags = r.number(8, 4)? as u8;
    let channel = flags >> 3 & 1 | flags >> 1 & 2;
    if r.number(24, 4)? != 15 || r.number(36, 16)? != 0 || channel == 0 {
        return None;
    }
    air(r.number(0, 8)?, Some(channel), tenth(signed(r.number(12, 12)?, 12)), Some(r.number(28, 8)? as f32), flag(flags, 0), 14)
}

// ---- 2 and 4 ms ----

/// Type 9 or 5 (4 bits), number (8), `BPCC`, temperature (12), humidity (8). No checksum.
fn prologue(p: &Package) -> Option<Reading> {
    let r = often(p, 3, 36..=37)?;
    if !matches!(r.number(0, 4)?, 9 | 5) || alecto(p).is_some() {
        return None;
    }
    let f = r.number(12, 4)? as u8;
    let h = r.number(28, 8)?;
    // the battery bit means "good" in some and "low" in others (ThermoPro)
    air(r.number(4, 8)?, Some((f & 3) + 1), tenth(signed(r.number(16, 12)?, 12)), (h != 0xCC).then_some(h as f32), None, 3)
}

/// As Prologue, with nine zeros at the end
fn thermopro_tx2c(p: &Package) -> Option<Reading> {
    let r = often(p, 3, 45..=45)?;
    if !matches!(r.number(0, 4)?, 9 | 5 | 6) || r.number(36, 9)? != 0 {
        return None;
    }
    let f = r.number(12, 4)? as u8;
    let h = r.number(28, 8)?;
    air(r.number(4, 8)?, Some((f & 3) + 1), tenth(signed(r.number(16, 12)?, 12)), (h != 0x0A).then_some(h as f32), Some(f >> 3 == 1), 10)
}

/// Every byte is sent lowest bit first; the last nibble is a sum. A station sends temperature, rain and wind
/// in messages of their own.
fn alecto(p: &Package) -> Option<Reading> {
    let r = often(p, 3, 36..=37)?;
    let b = r.bytes(0, 4)?;
    let m: Vec<u8> = b.iter().map(|b| b.reverse_bits()).collect();
    let s = nibbles(&m) as u8;
    let want = if b[1] & 0x7F == 0x6C { s.wrapping_add(7) } else { 0xFu8.wrapping_sub(s) } & 15;
    if want.reverse_bits() >> 4 != r.number(32, 4)? as u8 {
        return None;
    }
    let id = m[0] as u64;
    let low = flag(b[1], 7);
    let base = Reading { id: Some(id), battery_low: low, check: 8, ..Default::default() };
    if b[1] & 0x60 == 0x60 {
        return match b[1] & 15 {
            0xC => Some(Reading { name: Some("Alecto V1 rain gauge"), rain: Some(((m[3] as u32) << 8 | m[2] as u32) as f32 * 0.25), ..base }),
            8 if b[2] == 0 => Some(Reading { name: Some("Alecto V1 wind"), wind: Some(m[3] as f32 * 0.2), ..base }),
            0xE | 0xF => {
                let d = (m[2] as u32) << 1 | (b[1] & 1) as u32;
                (d <= 360).then_some(Reading { name: Some("Alecto V1 wind"), gust: Some(m[3] as f32 * 0.2), direction: Some(d as f32), ..base })
            }
            _ => None,
        };
    }
    let t = signed((m[2] as u64) << 4 | (m[1] >> 4) as u64, 12);
    air(id, None, tenth(t), Some(bcd(m[3] as u64, 2)?), low, 8)
}

/// Number (8), `BPCC`, temperature (12), moisture in tenths (4), xor of all nibbles (4)
fn springfield(p: &Package) -> Option<Reading> {
    let r = often(p, 3, 36..=37)?;
    let b = r.bytes(0, 4)?;
    let x = xor(&b);
    let moisture = b[3] >> 4;
    if x >> 4 != x & 15 || moisture > 10 {
        return None;
    }
    let v = air(b[0] as u64, Some((b[1] >> 4 & 3) + 1), tenth(signed(r.number(12, 12)?, 12)), None, flag(b[1], 7), 5)?;
    Some(Reading { note: format!("soil moisture {} %", moisture as u32 * 10), ..v })
}

/// `IIIICCII B???TTTT TTTTTSSS HHHHHHH1 XXXX`, all numbers lowest bit first; X: sum of the nibbles
fn twin_plus(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 36..=36)?;
    let b = r.bytes(0, 4)?;
    let m: Vec<u8> = b.iter().map(|b| b.reverse_bits()).collect();
    let sign = b[2] & 7;
    if nibbles(&m) as u8 & 15 != (r.number(32, 4)? as u8).reverse_bits() >> 4 || !matches!(sign, 0 | 7) || b[3] & 1 == 0 {
        return None;
    }
    let t = ((m[2] & 0x1F) as i32) << 4 | (m[1] >> 4) as i32 | if sign == 7 { -512 } else { 0 };
    let id = (m[0] & 15 | m[0] >> 2 & 0x30) as u64;
    air(id, Some(b[0] >> 2 & 3), tenth(t), Some((m[3] & 0x7F) as f32 - 28.0), flag(b[1], 7), 8)
}

/// `XXXXIIII IIIITTTT TTTTTTTT CCBF`; X: sum of the nibbles minus one
fn tfa_pool(p: &Package) -> Option<Reading> {
    let r = often(p, 3, 28..=28)?;
    let b = r.all_bytes();
    if b[0] >> 4 != ((nibbles(&b) as u8).wrapping_sub(b[0] >> 4).wrapping_sub(1)) & 15 {
        return None;
    }
    air(r.number(4, 8)?, Some(b[3] >> 6), tenth(signed(r.number(12, 12)?, 12)), None, None, 5)
}

/// Sum of all others (4 bits), channel (2), decimal humidity (8), temperature (12), status (4), number (8)
fn sl109h(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 38..=38)?;
    let rest = Bits([&[false; 2][..], &r.0[4..], &[false; 4]].concat()).all_bytes();
    let channel = r.number(4, 2)? as u8;
    if nibbles(&rest) as u64 & 15 != r.number(0, 4)? || channel == 3 {
        return None;
    }
    air(r.number(30, 8)?, Some(if channel == 0 { 3 } else { channel }), tenth(signed(r.number(14, 12)?, 12)), Some(bcd(r.number(6, 8)?, 2)?), None, 7)
}

/// `00 IIIIIIII BBCCtttt TTTTtttt hhhhHHHH FFFFXXXX`: the nibbles of temperature (°F + 90) and humidity go
/// from low to high. X: CRC-4.
fn kedsum(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 42..=42)?;
    let b = r.bytes(2, 5)?;
    if r.number(0, 2)? != 0 || crc4(&b[..4], 3, 0) ^ b[4] >> 4 != b[4] & 15 {
        return None;
    }
    let t = ((b[2] & 15) as i32) << 8 | (b[2] & 0xF0) as i32 | (b[1] & 15) as i32;
    let h = (b[3] & 15) << 4 | b[3] >> 4;
    air(b[0] as u64, Some((b[1] >> 4 & 3) + 1), celsius(tenth(t - 900)), (h != 0).then_some(h as f32), None, 7)
}

/// `IIIIIIII ??CCTTTT TTTTTTTT HHHHHHHF FFFBXXXXXX`; X: sum of the nibbles
fn vauno(p: &Package) -> Option<Reading> {
    let r = often(p, 3, 42..=43)?;
    let b = r.bytes(0, 5)?;
    if r.number(36, 6)? as u32 != (nibbles(&b[..4]) + (b[4] >> 4) as u32) & 63 {
        return None;
    }
    air(b[0] as u64, Some((b[1] >> 4 & 3) + 1), tenth(signed(r.number(12, 12)?, 12)), Some((b[3] >> 1) as f32), flag(b[4], 4), 7)
}

/// `IIIIIIII BPCCTTTT TTTTTTTT HHHHHHH0 0100XXXXXX`: a Vauno with fixed bits
fn auriol_ahfl(p: &Package) -> Option<Reading> {
    let v = vauno(p)?;
    let r = often(p, 3, 42..=43)?;
    let b = r.bytes(0, 5)?;
    (b[3] & 1 == 0 && b[4] >> 4 == 4).then_some(Reading { battery_low: flag(b[1], 7), check: 10, ..v })
}

/// Two bits that count, four bytes, the same four inverted, a sum. The first bit of a row is unreliable.
fn tx8300(p: &Package) -> Option<Reading> {
    p.rows.iter().filter(|r| r.len() == 74).find_map(|r| {
        let mut b = r.bytes(2, 9)?;
        b[0] = b[0] & 0x7F | !b[4] & 0x80;
        let s = |mask: u8| !(b[..4].iter().map(|x| (x & mask & 15) + (x >> 4 & mask)).sum::<u8>()) & 15;
        if (0..4).any(|k| b[k] != !b[k + 4]) || s(15) << 4 | s(5) != b[8] {
            return None;
        }
        let t = bcd((b[2] as u64 & 15) << 8 | b[3] as u64, 3)? / 10.0;
        air((b[1] as u64 & 7) << 4 | b[2] as u64 >> 4, Some(b[1] >> 4 & 3), if b[1] & 8 != 0 { -t } else { t }, bcd(b[0] as u64, 2), None, 30)
    })
}

/// `IIIIIIII XXXXPB?? TTTTTTTT TTTThhhh HHHH??CC`: °F + 90, decimal humidity, CRC-4 with the last nibble moved into
/// its place
fn infactory(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 40..=42)?;
    let b = r.bytes(0, 5)?;
    let moved = [b[0], b[1] & 15 | b[4] << 4, b[2], b[3]];
    if b[4] & 3 == 0 || crc4(&moved, 3, 0) ^ b[4] >> 4 != b[1] >> 4 {
        return None;
    }
    let h = (b[3] & 15) as f32 * 10.0 + bcd((b[4] >> 4) as u64, 1)?;
    let t = r.number(16, 12)? as i32;
    if h < 10.0 {
        return None;
    }
    air(b[0] as u64, Some(b[4] & 3), celsius(tenth(t - 900)), Some(h), flag(b[1], 2), 10)
}

/// `IIIIIIII BPCCTTTT TTTTTTTT HHHHHHHX XXXXX`; X: sum of the nibbles. Humidity 10 and 110 mean "too low" and
/// "too high".
fn gt_wt_02(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        let k = match r.len() {
            37 => 0,
            39 => 2,
            _ => return None,
        };
        let b = r.bytes(k, 4)?;
        if (nibbles(&b) - (b[3] & 1) as u32) & 63 != r.number(k + 31, 6)? as u32 || b[1] >> 4 & 3 == 3 || b == [0; 4] {
            return None;
        }
        let h = globaltronics_humidity(b[3] >> 1)?;
        let t = tenth(signed(r.number(k + 12, 12)?, 12));
        (-20.0..=60.0).contains(&t).then_some(())?;
        air(b[0] as u64, Some((b[1] >> 4 & 3) + 1), t, Some(h), flag(b[1], 7), 8)
    })
}
fn globaltronics_humidity(h: u8) -> Option<f32> {
    match h {
        10 => Some(0.0),
        110 => Some(100.0),
        20..=95 => Some(h as f32),
        _ => None,
    }
}

// ---- 0.5 and 1.5 ms ----

/// Number (12), temperature + 20 (12), digest (8)
fn thermopro_tp11(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 32..=33)?;
    let b = r.bytes(0, 4)?;
    if lfsr8_mirrored(&b[..3], 0x51, 0x04) != b[3] {
        return None;
    }
    grill(r.number(0, 12)?, tenth(r.number(12, 12)? as i32 - 200), None, 13)
}

/// Two probes: number (8), first (low byte), high nibbles of both, second (low byte), digest (8)
fn thermopro_tp12(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 40..=41)?;
    let b = r.bytes(0, 5)?;
    if lfsr8_mirrored(&b[..4], 0x51, 0x04) != b[4] {
        return None;
    }
    let one = ((b[2] & 0xF0) as i32) << 4 | b[1] as i32;
    let two = ((b[2] & 15) as i32) << 8 | b[3] as i32;
    grill(b[0] as u64, tenth(one - 200), Some(tenth(two - 200)), 13)
}
/// Meat may be hotter than weather.
fn grill(id: u64, one: f32, two: Option<f32>, check: u8) -> Option<Reading> {
    (one <= 320.0 && two.is_none_or(|t| t <= 320.0)).then(|| Reading {
        id: Some(id),
        temperature: Some(one),
        note: two.map(|t| format!("second probe {t:.1} °C")).unwrap_or_default(),
        check,
        ..Default::default()
    })
}

/// `IIIIIIII BPCCTTTT TTTTTTTT 1010HHHH HHHH`
fn auriol_afw2a1(p: &Package) -> Option<Reading> {
    let r = often(p, 3, 36..=37)?;
    let b = r.bytes(0, 4)?;
    if b[3] >> 4 != 0xA {
        return None;
    }
    air(b[0] as u64, Some((b[1] >> 4 & 3) + 1), tenth(signed(r.number(12, 12)?, 12)), Some(r.number(28, 8)? as f32), Some(b[1] >> 7 == 0), 5)
}

/// A5, then number, decimal temperature with a sign, sum and digest. The first nibble isn't counted.
fn auriol_aft77b2(p: &Package) -> Option<Reading> {
    p.rows.iter().filter(|r| (68..=69).contains(&r.len()) && r.number(0, 8) == Some(0xA5)).find_map(|r| {
        let b = r.bytes(4, 8)?;
        if sum(&b[..6]) as u8 != b[6] || lfsr8(&b[..6], 0x83, 0xEC) != b[7] {
            return None;
        }
        let t = bcd(r.number(32, 12)?, 3)? / 10.0;
        air(b[1] as u64, None, if b[3] & 0x80 != 0 { -t } else { t }, None, None, 24)
    })
}

/// 5F, number, temperature + 40 and humidity (both lowest bit first), xor
fn digitech(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        r.find(&[0x5F], 8).into_iter().find_map(|k| {
            let b = r.bytes(k - 8, 6)?;
            if xor(&b) != 0 || b[1..5] == [0; 4] {
                return None;
            }
            let t = ((b[3].reverse_bits() & 15) as i32) << 8 | b[2].reverse_bits() as i32;
            let h = b[4].reverse_bits();
            air(b[1] as u64, None, tenth(t - 400), (h != 0).then_some(h as f32), None, 13)
        })
    })
}

// ---- 0.25 and 0.5 ms ----

/// `IIIIIIII BPCCTTTT TTTTTTTT` (+ 50 °C); then humidity and digest, or a sum. The big one (64 bits) also comes as
/// a wind sensor.
fn tx141(p: &Package) -> Option<Reading> {
    let channel = |b: u8| Some((b >> 4 & 3) + 1);
    if let Some(r) = often(p, 2, 64..=65) {
        let b = r.bytes(0, 8)?;
        if b[0] >> 3 != 1 || crc8(&b, 0x31, 0) != 0 {
            return None;
        }
        let id = r.number(5, 19)?;
        let first = r.number(32, 12)? as i32;
        let second = r.number(44, 12)? as f32;
        return match b[3] & 15 {
            1 => Some(Reading { name: Some("LaCrosse TX141W"), ..air(id, channel(b[3]), tenth(first - 500), Some(second), flag(b[3], 7), 17)? }),
            2 if second <= 360.0 => Some(Reading {
                name: Some("LaCrosse TX141W"),
                id: Some(id),
                channel: channel(b[3]),
                wind: Some(tenth(first) / 3.6),
                direction: Some(second),
                battery_low: flag(b[3], 7),
                check: 17,
                ..Default::default()
            }),
            _ => None,
        };
    }
    if let Some(r) = often(p, 2, 40..=41) {
        let b = r.bytes(0, 5)?;
        if lfsr8_mirrored(&b[..4], 0x31, 0xF4) != b[4] || b[0] == 0 || b[3] == 0 {
            return None;
        }
        return air(b[0] as u64, channel(b[1]), tenth(r.number(12, 12)? as i32 - 500), Some(b[3] as f32), flag(b[1], 7), 13);
    }
    let r = often(p, 3, 33..=37).filter(|r| matches!(r.len(), 33 | 37))?;
    let b = r.bytes(0, 4)?;
    if (sum(&b[..3]) + 0x56 + 255 - b[3] as u32) % 255 != 0 || b[0] == 0 {
        return None;
    }
    air(b[0] as u64, channel(b[1]), tenth(r.number(12, 12)? as i32 - 500), None, Some(b[1] >> 7 == 0), 12)
}

/// `IIIIIIII BPCCTTTT TTTTTTTT HHHHHHHH XXXXXXXX`: °F + 90; X: sum
fn bresser_3ch(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 40..=42)?;
    let b = r.bytes(0, 5)?;
    if sum(&b[..4]) as u8 != b[4] || b[1] >> 4 & 3 == 0 || b[3] > 110 {
        return None;
    }
    air(b[0] as u64, Some(b[1] >> 4 & 3), celsius(tenth(r.number(12, 12)? as i32 - 900)), Some(b[3].min(100) as f32), flag(b[1], 7), 12)
}

/// Number, `BPCC????`, temperature + 50 (12), 0000, humidity, AA 55 AA, checksum: a CRC in one model, a digest in
/// the other
fn geevon(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 72..=73)?;
    let b = r.bytes(0, 9)?;
    let name = if crc8(&b, 0x31, 0x7B) == 0 {
        "Geevon TX16-3"
    } else if lfsr8_back(&b[..8], 0x98, 0x25) == b[8] {
        "Geevon TX19-1"
    } else {
        return None;
    };
    if b[5..8] != [0xAA, 0x55, 0xAA] {
        return None;
    }
    let v = air(b[0] as u64, Some((b[1] >> 4 & 3) + 1), tenth(r.number(16, 12)? as i32 - 500), Some(b[4] as f32), flag(b[1], 7), 30)?;
    Some(Reading { name: Some(name), ..v })
}

/// `?CCCIIII IIIIIIII B?TTTTTT TTTT???? HHHHHHHH XXXXXXXX`: humidity decimal, X: CRC
fn efth800(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 48..=49)?;
    let b = r.bytes(0, 6)?;
    if crc8(&b, 0x31, 0) != 0 {
        return None;
    }
    air(r.number(4, 12)?, Some((b[0] >> 4 & 7) + 1), tenth(signed(r.number(18, 10)?, 10)), Some(bcd(b[4] as u64, 2)?), flag(b[2], 7), 13)
}

/// 3 (4 bits), number (20), `BP??`, counter (4), rain (low byte), AA, rain (high byte), digest. The rain counter begins
/// at minus ten.
fn tfa_drop(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 64..=82)?;
    let b = r.bytes(0, 8)?;
    if b[0] >> 4 != 3 || lfsr8_mirrored(&b[..7], 0x31, 0xF4) != b[7] {
        return None;
    }
    let tips = ((b[6] as u16) << 8 | b[4] as u16).wrapping_add(10);
    Some(Reading { id: r.number(4, 20), rain: Some(tips as f32 * 0.254), battery_low: flag(b[3], 7), check: 13, ..Default::default() })
}

/// `IIIIIIII HHHHHHHH BPCCTTTT TTTTTTTT XXXXXXXX`; X: a key that is shifted for every bit and starts again with
/// every byte
fn gt_wt_03(p: &Package) -> Option<Reading> {
    p.rows.iter().filter(|r| r.len() == 41).find_map(|r| {
        let b = r.bytes(0, 5)?;
        let x = b[..4].iter().fold(0x2D, |s, d| (0..8).filter(|i| d >> (7 - i) & 1 == 1).fold(s, |s, i| s ^ (0x3100u16 >> i) as u8));
        if x != b[4] || b[2] >> 4 & 3 == 3 {
            return None;
        }
        let h = globaltronics_humidity(b[1])?;
        air(b[0] as u64, Some((b[2] >> 4 & 3) + 1), tenth(signed(r.number(20, 12)?, 12)), Some(h), flag(b[2], 7), 12)
    })
}

/// `IIIIIIII HHHHHHHH BPCCTTTT TTTTTTTT XXXXXXXX`; X: CRC of the xor of the first four
fn auriol_hg02832(p: &Package) -> Option<Reading> {
    p.rows.iter().filter(|r| (40..=41).contains(&r.len())).find_map(|r| {
        let b = r.bytes(0, 5)?;
        if crc8(&[xor(&b[..4])], 0x31, 0x53) != b[4] || b[..4] == [0; 4] {
            return None;
        }
        air(b[0] as u64, Some((b[2] >> 4 & 3) + 1), tenth(signed(r.number(20, 12)?, 12)), Some(b[1] as f32), flag(b[2], 7), 11)
    })
}

// ---- LaCrosse with short and long pulses ----

/// Eleven nibbles: 0, A, kind, number (7 bits) and parity, three decimal digits, the first two again, sum
fn lacrosse(p: &Package) -> Option<Reading> {
    p.rows.iter().filter(|r| r.len() == 44).find_map(|r| {
        let n: Vec<u8> = (0..11).map(|k| r.number(4 * k, 4).unwrap_or(0) as u8).collect();
        let ones = (n[4] & 1) as u32 + n[5..8].iter().map(|n| n.count_ones()).sum::<u32>();
        if n[..2] != [0, 10] || n[..10].iter().sum::<u8>() & 15 != n[10] || ones % 2 != 0 || n[5] != n[8] || n[6] != n[9] {
            return None;
        }
        let id = (n[3] << 3 | n[4] >> 1) as u64;
        match n[2] {
            0 => air(id, None, bcd(r.number(20, 12)?, 3)? / 10.0 - 50.0, None, None, 21),
            0xE => {
                let h = bcd(r.number(20, 8)?, 2)?;
                Some(Reading { id: Some(id), humidity: Some(h), check: 21, ..Default::default() })
            }
            0xA => Some(Reading { id: Some(id), rain: Some(r.number(20, 12)? as f32 * 0.2667), check: 21, ..Default::default() }),
            _ => None,
        }
    })
}

/// Thirteen nibbles: 0, 9 or 6, kind, number (8 bits), a value of three nibbles, two of them inverted, sum
fn lacrosse_ws(p: &Package) -> Option<Reading> {
    p.rows.iter().filter(|r| r.len() == 52).find_map(|r| {
        let n: Vec<u8> = (0..13).map(|k| r.number(4 * k, 4).unwrap_or(0) as u8).collect();
        let (name, zero) = match n[..2] {
            [0, 9] => ("LaCrosse WS-2310", 30.0),
            [0, 6] => ("LaCrosse WS-3600", 40.0),
            _ => return None,
        };
        let odd = |a: usize, b: usize| r.0[a..b].iter().filter(|b| **b).count() % 2 == 1;
        if n[7] != !n[10] & 15 || n[8] != !n[11] & 15 || n[..12].iter().sum::<u8>() & 15 != n[12] || odd(27, 40) == r.0[9] {
            return None;
        }
        let base = Reading { name: Some(name), id: r.number(12, 8), check: 20, ..Default::default() };
        let value = r.number(28, 12)?;
        let speed = (n[7] as f32 * 16.0 + n[8] as f32) / 10.0;
        let direction = Some(n[9] as f32 * 22.5);
        match n[2] >> 1 & 4 | n[2] & 3 {
            0 => Some(Reading { temperature: Some(bcd(value, 3)? / 10.0 - zero), ..base }),
            1 => Some(Reading { humidity: Some(bcd(value >> 4, 2)?), ..base }),
            2 => Some(Reading { rain: Some(value as f32 * 0.518), ..base }),
            3 => Some(Reading { wind: Some(speed), direction, ..base }),
            7 => Some(Reading { gust: Some(speed), direction, ..base }),
            _ => None,
        }
    })
}

/// Nibbles, lowest bit first, with a 1 after each: kind, address (0-7, + 8 below zero), decimal digits from the last to the
/// first, xor, sum + 5
fn ws7000(p: &Package) -> Option<Reading> {
    let r = p.rows.iter().find(|r| r.len() >= 40)?;
    let k = *r.find(&[0x01], 8).first()?;
    let n: Vec<u8> = r.0[k..].chunks(5).take_while(|c| c.len() >= 4 && c.get(4).is_none_or(|b| *b)).map(|c| (0..4).map(|i| (c[i] as u8) << i).sum()).collect();
    let kind = *n.first()?;
    let digits = *[3, 6, 3, 6, 10, 7].get(kind as usize)?;
    let n = n.get(..digits + 4)?;
    let (body, last) = n.split_at(digits + 3);
    if xor(body) != 0 || (sum(body) + 5) as u8 & 15 != last[0] {
        return None;
    }
    let d = |from: usize| (n[from] < 10 && n[from + 1] < 10 && n[from + 2] < 10).then(|| n[from + 2] as f32 * 10.0 + n[from + 1] as f32 + n[from] as f32 / 10.0);
    let id = Some((n[1] & 7) as u64);
    let sign = if n[1] & 8 != 0 { -1.0 } else { 1.0 };
    let base = Reading { id, check: 16, ..Default::default() };
    Some(match kind {
        0 => Reading { name: Some("LaCrosse WS7000 thermometer"), temperature: Some(d(2)? * sign), ..base },
        1 => Reading { name: Some("LaCrosse WS7000 temperature and humidity"), temperature: Some(d(2)? * sign), humidity: Some(d(5)?), ..base },
        // a counter of the bucket; one tip is about 0.3 mm
        2 => Reading { name: Some("LaCrosse WS7000 rain gauge"), note: format!("rain counter {}", (n[4] as u32) << 8 | (n[3] as u32) << 4 | n[2] as u32), ..base },
        3 => {
            let direction = (n[7] >> 2) as f32 * 100.0 + n[6] as f32 * 10.0 + n[5] as f32;
            Reading { name: Some("LaCrosse WS7000 wind"), wind: Some(d(2)? / 3.6), direction: Some(direction), ..base }
        }
        4 => Reading {
            name: Some("LaCrosse WS7000 with barometer"),
            temperature: Some(d(2)? * sign),
            humidity: Some(d(5)?),
            air_hpa: Some(d(8)? * 10.0 + 200.0),
            ..base
        },
        _ => Reading { name: Some("LaCrosse WS2500 light"), lux: Some(d(2)? * 10.0 * 10f32.powi(n[5] as i32)), ..base },
    })
}

/// Seven ones, 53, number (8), channel − 1 (4), 00, temperature + 40 °C (10), FF, CRC over all
fn wh53(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        let k = r.find(&[0xF5, 0x30], 12).first()? - 8;
        let b = r.bytes(k, 6)?;
        if crc8(&b, 0x31, 0) != 0 || b[2] >> 4 > 2 || b[2] & 12 != 0 || b[4] != 0xFF {
            return None;
        }
        air(b[1] as u64, Some((b[2] >> 4) + 1), tenth(r.number(k + 22, 10)? as i32 - 400), None, None, 24)
    })
}

/// Channel − 1 (4), number (10), 00, battery empty, temperature + 102.4 °C (11), 0000, CRC, 0
fn rubicson_pool(p: &Package) -> Option<Reading> {
    let r = often(p, 2, 41..=41)?;
    let b = r.bytes(0, 5)?;
    if b[3] & 15 != 0 || r.0[40] || b == [0; 5] || b[0] >> 4 > 7 || crc8(&b, 0x31, 0) != 0 {
        return None;
    }
    air(r.number(4, 10)?, Some((b[0] >> 4) + 1), tenth(r.number(17, 11)? as i32 - 1024), None, flag(b[2], 7), 13)
}

// ---- Fine Offset, 433 MHz ----

/// Seven or eight ones, then one of many layouts. The first nibble and the length tell which; all end with the same CRC
/// (some have a sum behind it).
fn fine_offset(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        // the first pulse may be lost while the transmitter starts
        let lead = match r.len() {
            47 | 55 | 63 | 71 | 79 | 87 | 95 => 7,
            48 | 64 | 80 | 88 => 8,
            49 => 9,
            _ => return None,
        };
        if !r.0[..lead].iter().all(|b| *b) {
            return None;
        }
        let whole = (r.len() - lead) / 8;
        let b = r.bytes(lead, whole)?;
        let id = r.number(lead + 4, 8)?;
        let good = |n: usize| crc8(&b[..n], 0x31, 0) == 0;
        let summed = |n: usize| sum(&b[..n]) as u8 == b[n];
        let magnitude = |x: i32| if x & 0x800 != 0 { -(x & 0x7FF) } else { x };
        let t12 = r.number(lead + 12, 12)? as i32;
        match (b[0] >> 4, whole) {
            (4, 5 | 6) if good(5) => {
                let h = (b[3] != 0xFF).then_some(b[3] as f32);
                if whole == 6 {
                    if !summed(5) {
                        return None;
                    }
                    if h.is_none() {
                        return Some(Reading { name: Some("TFA 30.3225"), ..air(id, None, tenth((t12 & 0x7FF) - 400), None, Some(t12 & 0x800 != 0), 24)? });
                    }
                    return Some(Reading { name: Some("Fine Offset WH2A"), ..air(id, None, tenth(magnitude(t12)), h, None, 24)? });
                }
                // Two models differ only in how they write the temperature. Take the one that makes sense.
                let shifted = tenth(t12 - 400);
                if lead == 7 && (-40.0..=60.0).contains(&shifted) {
                    return Some(Reading { name: Some("Fine Offset WH5"), ..air(id, None, shifted, h, None, 16)? });
                }
                Some(Reading { name: Some(if lead == 9 { "Telldus / Proove" } else { "Fine Offset WH2" }), ..air(id, None, tenth(magnitude(t12)), h, None, 16)? })
            }
            // thermometer in a rain gauge
            (3, 7 | 8 | 11) if good(7) && (whole == 7 || summed(7)) => {
                let name = match whole {
                    7 => "Alecto WS-1200",
                    8 => "Fine Offset WH0530",
                    _ => "Alecto WS-1200 V2",
                };
                let v = air(id, None, tenth((t12 & 0x7FF) - 400), None, Some(t12 & 0x800 != 0), 20)?;
                Some(Reading { name: Some(name), rain: Some(((b[4] as u32) << 8 | b[3] as u32) as f32 * 0.3), ..v })
            }
            (0xA, 10) if good(10) => {
                let v = air(id, None, tenth((t12 & 0x3FF) - 400), (b[3] <= 100).then_some(b[3] as f32), Some(b[8] >> 4 == 1), 20)?;
                Some(Reading {
                    name: Some("Fine Offset WH1080"),
                    wind: Some(b[4] as f32 * 0.34),
                    gust: Some(b[5] as f32 * 0.34),
                    rain: Some((((b[6] & 15) as u32) << 8 | b[7] as u32) as f32 * 0.3),
                    direction: Some((b[8] & 15) as f32 * 22.5),
                    ..v
                })
            }
            (7, 7) if good(7) => Some(Reading {
                name: Some("Fine Offset WH3080"),
                id: Some(id),
                uv: Some((b[1] & 15) as f32),
                lux: Some(r.number(lead + 24, 24)? as f32 / 10.0),
                check: 20,
                ..Default::default()
            }),
            (5, 9) if good(9) => {
                let v = air(id, None, tenth((t12 & 0x3FF) - 400), (b[3] <= 100).then_some(b[3] as f32), flag(b[1], 2), 20)?;
                Some(Reading {
                    name: Some("Fine Offset WH1050"),
                    wind: Some(b[4] as f32 * 0.34),
                    gust: Some(b[5] as f32 * 0.34),
                    rain: Some(((b[6] as u32) << 8 | b[7] as u32) as f32 * 0.3),
                    ..v
                })
            }
            _ => None,
        }
    })
}

// ---- others ----

/// FF, `010101CC`, moisture, temperature + 40, FF, sum
fn opus(p: &Package) -> Option<Reading> {
    p.rows.iter().filter(|r| r.len() == 48).find_map(|r| {
        let b = r.bytes(0, 6)?;
        if b[0] != 0xFF || b[1] & 0xFC != 0x54 || sum(&b[1..5]) as u8 != b[5] || b[2] > 101 {
            return None;
        }
        let v = air(0, Some(b[1] & 3), b[3] as f32 - 40.0, None, None, 20)?;
        Some(Reading { id: None, note: format!("soil moisture {} %", b[2]), ..v })
    })
}

/// AA A5 83 (weather) or AA A5 8A (rain), number, ... , sum
fn emos(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        let b = r.all_bytes();
        if b.get(..2)? != [0xAA, 0xA5] {
            return None;
        }
        let id = b[3] as u64;
        if b[2] == 0x8A && (72..=73).contains(&r.len()) && sum(&b[..8]) as u8 == b[8] {
            let rain = r.number(52, 12)? as f32 * 0.7;
            return Some(Reading { name: Some("EMOS E6016 rain gauge"), id: Some(id), rain: Some(rain), check: 28, ..Default::default() });
        }
        if b[2] != 0x83 || !(112..=120).contains(&r.len()) || sum(&b[..13]) as u8 != b[13] {
            return None;
        }
        let v = air(id, Some((b[8] >> 4 & 3) + 1), tenth(signed(r.number(68, 12)?, 12)), Some(b[10] as f32), Some(b[12] >> 2 & 1 == 0), 28)?;
        // the simpler one has no wind sensor
        if b[4] >> 6 != 2 {
            return Some(Reading { name: Some("EMOS E6018"), ..v });
        }
        Some(Reading { wind: Some(b[11] as f32 * 0.295), direction: Some((b[12] >> 4) as f32 * 22.5), ..v })
    })
}

/// Three times `0000 0001CCCC TTTTTTTT TT000000 0B01XXXX`, temperature + 50, X: CRC-4
fn philips(p: &Package) -> Option<Reading> {
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for b in p.rows.iter().flat_map(|r| r.find(&[0x01], 8).into_iter().filter_map(|k| r.bytes(k - 4, 4))) {
        if crc4(&b, 9, 1) != 0 || b[2] & 0x3F != 0 || b[3] & 0xB0 != 0x10 {
            continue;
        }
        if !seen.contains(&b) {
            seen.push(b);
            continue;
        }
        let channel = match b[0] & 15 {
            0 => Some(2),
            2 => Some(1),
            4 => Some(3),
            _ => None,
        };
        let t = (b[1] as i32) << 2 | (b[2] >> 6) as i32;
        return Some(Reading { id: None, ..air(0, channel, tenth(t - 500), None, flag(b[3], 6), 16)? });
    }
    None
}

/// 014 or FD4, model (4 bits), number, `BCCCTTTT TTTTTTTT`, humidity, digest; °F + 40. Up to three times in a row.
fn ambient(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        [[0x01, 0x40], [0xFD, 0x40]].iter().flat_map(|s| r.find(s, 12)).find_map(|k| {
            let b = r.bytes(k - 4, 6)?;
            if lfsr8(&b[..5], 0x98, 0x3E) ^ 0x64 != b[5] {
                return None;
            }
            let t = ((b[2] & 15) as i32) << 8 | b[3] as i32;
            air(b[1] as u64, Some((b[2] >> 4 & 7) + 1), celsius(tenth(t - 400)), Some(b[4] as f32), flag(b[2], 7), 15)
        })
    })
}

/// 014, kind (4), number (8), `Bdgw` (highest bits of the next three), wind, gust, direction, 0 and rain (12), flags (4),
/// temperature (12, °F + 40), humidity, light (16), UV, CRC
fn cotech(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        r.find(&[0x01, 0x40], 12).into_iter().find_map(|k| {
            let b = r.bytes(k, 14)?;
            if crc8(&b, 0x31, 0xC0) != 0 {
                return None;
            }
            let high = |bit: u8, low: u8| (((b[1] >> bit & 1) as u32) << 8 | low as u32) as f32;
            let t = r.number(k + 60, 12)? as i32;
            let v = air(r.number(k + 4, 8)?, None, celsius(tenth(t - 400)), Some(b[9] as f32), flag(b[1], 3), 16)?;
            // without a light sensor the UV byte is FB
            let light = b[12] <= 150;
            let lux = ((b[7] >> 7) as u32) << 16 | (b[10] as u32) << 8 | b[11] as u32;
            Some(Reading {
                wind: Some(high(0, b[2]) / 10.0),
                gust: Some(high(1, b[3]) / 10.0),
                direction: Some(high(2, b[4])),
                rain: Some(r.number(k + 44, 12)? as f32 / 10.0),
                uv: light.then_some(b[12] as f32 / 10.0),
                lux: light.then_some(lux as f32),
                ..v
            })
        })
    })
}

/// 0000, sum (6), number (8), `S000BCCC 0NNNTTTT TTTTTTTT`, model (8), F
fn ttx201(p: &Package) -> Option<Reading> {
    p.rows.iter().filter(|r| (50..=54).contains(&r.len())).find_map(|r| {
        // the first bit is lost now and then
        [2, 1].into_iter().find_map(|k| {
            let b = r.bytes(k, 6)?;
            if r.0[..k + 2].iter().any(|b| *b) || (nibbles(&b[1..6]) & 63) as u8 != b[0] & 63 || b[2] & 0x70 != 0 || b[3] >> 7 != 0 || !matches!(b[5], 0x14 | 0) || b[..5] == [0; 5] {
                return None;
            }
            air(b[1] as u64, Some((b[2] & 7) + 1), tenth(signed(r.number(k + 28, 12)?, 12)), None, flag(b[2], 3), 16)
        })
    })
}

/// How an Oregon sensor writes its values
enum Oregon {
    Air { humidity: bool, barometer: Option<(f32, f32)> },
    Uv,
    /// 10 or 1000 to the inch or millimetre
    RainInch,
    RainMm,
    Wind,
    WindDegrees,
}

/// Nibbles, lowest bit first: kind (4), channel, number (2), flags, values from the last digit to the first, sum (2) at a place
/// that depends on the kind. The older version (2.1) sends every bit twice, the second time inverted.
fn oregon(p: &Package) -> Option<Reading> {
    use Oregon::*;
    let r = p.rows.first()?;
    let old = r.find(&[0x55, 0x99], 16).into_iter().chain(r.find(&[0xAA, 0x99], 16)).map(|k| r.manchester(k));
    let new = r.find(&[0x00, 0x05], 16).into_iter().map(|k| Bits(r.0[k..].to_vec()));
    old.chain(new).find_map(|b| {
        let n = mirrored_nibbles(&b.all_bytes());
        let kind = n.get(..4)?.iter().fold(0u16, |x, n| x << 4 | *n as u16);
        let plain = |humidity| Air { humidity, barometer: None };
        // name, place of the sum, values
        let (name, end, values) = match kind {
            0x1D20 => ("Oregon THGR122N / THGR228N", 15, plain(true)),
            0x1D30 => ("Oregon THGR968", 15, plain(true)),
            0x5D60 => ("Oregon BHTR968", 19, Air { humidity: true, barometer: Some((856.0, 1.0)) }),
            0x5D50 => ("Oregon BTHR918", 19, Air { humidity: true, barometer: Some((795.0, 1.0)) }),
            0x5D53 => ("Oregon BTHGN129", 19, Air { humidity: true, barometer: Some((600.0, 2.0)) }),
            0xEC40 => ("Oregon THN132N / THR228N", 12, plain(false)),
            0xEC41 => ("Oregon AWR129", 12, plain(false)),
            0xCC43 | 0x0CD3 | 0x1CD3 | 0x2CD3 | 0x3CD3 | 0x4CD3 => ("Oregon THN129", 12, plain(false)),
            0xCC23 => ("Oregon THGR328N", 15, plain(true)),
            0xDCC3 | 0xCCC3 | 0xBCC3 | 0xACC3 | 0x9CC3 => ("Oregon RTGR328N", 15, plain(true)),
            k if k & 0xFFF == 0xCC3 => ("Oregon RTGN129 / RTGN318", 15, plain(true)),
            0xF8B4 => ("Oregon THGR810", 15, plain(true)),
            k if k & 0xF0FF == 0xF024 => ("Oregon THGR810", 15, plain(true)),
            0xC844 => ("Oregon THN802", 12, plain(false)),
            0xD874 => ("Oregon UV800", 13, Uv),
            0xEC70 => ("Oregon UVR128", 12, Uv),
            0x2914 | 0x2D14 => ("Oregon PCR800", 18, RainInch),
            0x2D10 => ("Oregon RGR968", 16, RainMm),
            0x1984 | 0x1994 => ("Oregon WGR800", 17, Wind),
            0x3D00 => ("Oregon WGR968", 17, WindDegrees),
            _ => return None,
        };
        if n.len() < end + 2 || n[..end].iter().map(|n| *n as u32).sum::<u32>() as u8 != n[end] | n[end + 1] << 4 {
            return None;
        }
        // decimal digits, the last one first
        let d = |from: usize, digits: usize| n[from..from + digits].iter().rev().try_fold(0.0, |x, n| (*n < 10).then_some(x * 10.0 + *n as f32));
        let base = Reading {
            name: Some(name),
            id: Some((n[6] << 4 | n[5]) as u64),
            channel: Some(n[4]),
            battery_low: flag(n[7], 2),
            check: 24,
            ..Default::default()
        };
        Some(match values {
            Air { humidity, barometer } => {
                let t = d(8, 3)? / 10.0 + (n[11] & 7) as f32 * 100.0;
                Reading {
                    temperature: Some(if n[11] & 8 != 0 { -t } else { t }),
                    humidity: if humidity { Some(d(12, 2)?) } else { None },
                    air_hpa: barometer.map(|(zero, step)| zero + step * (n[15] | n[16] << 4) as f32),
                    ..base
                }
            }
            Uv => Reading { uv: Some(d(8, 2)?), ..base },
            RainInch => Reading { rain: Some(d(12, 6)? * 0.0254), ..base },
            RainMm => Reading { rain: Some(d(11, 5)? / 10.0), ..base },
            Wind => Reading { direction: Some(n[8] as f32 * 22.5), gust: Some(d(11, 3)? / 10.0), wind: Some(d(14, 3)? / 10.0), ..base },
            WindDegrees => Reading { direction: Some(d(8, 3)?), gust: Some(d(11, 3)? / 10.0), wind: Some(d(14, 3)? / 10.0), ..base },
        })
    })
}

/// Differential bits, inverted. Every byte (lowest bit first) has a parity bit behind it; the last two are xor and CRC.
fn hideki(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        let r = r.differential(0);
        r.find(&[0b1111_0010], 8).into_iter().find_map(|k| {
            let b: Vec<u8> = r.0[k..].chunks_exact(9).take_while(|c| c.iter().filter(|b| **b).count() % 2 == 0).map(|c| c[..8].iter().fold(0, |x, b| x << 1 | *b as u8)).collect();
            // the length is in the second byte
            let n = (b.get(1)?.reverse_bits() >> 1 & 0x1F) as usize + 2;
            if !(7..=13).contains(&n) || n > b.len() || xor(&b[..n - 1]) != 0 || crc8(&b[..n], 0x07, 0) != 0 {
                return None;
            }
            let b: Vec<u8> = b[..n].iter().map(|b| b.reverse_bits()).collect();
            let c = b[0] >> 5;
            let base = Reading { id: Some((b[0] & 15) as u64), channel: Some(if c >= 5 { c - 1 } else { c }), battery_low: Some(b[4] >> 6 & 1 == 0), check: 30, ..Default::default() };
            if n == 8 {
                let rain = ((b[4] as u32) << 8 | b[3] as u32) as f32 * 0.7;
                return Some(Reading { name: Some("Hideki rain gauge"), rain: Some(rain), battery_low: Some(b[1] >> 6 & 1 == 0), ..base });
            }
            let t = bcd((b[4] as u64 & 15) << 8 | b[3] as u64, 3)? / 10.0;
            let base = Reading { temperature: Some(if b[4] >> 7 == 0 { -t } else { t }), ..base };
            match n {
                7 => Some(base),
                9 => Some(Reading { humidity: Some(bcd(b[5] as u64, 2)?), ..base }),
                13 => {
                    // speeds in tenths of a mile per hour; the direction is in a Gray code
                    let turn = [0, 15, 13, 14, 9, 10, 12, 11, 1, 2, 4, 3, 8, 7, 5, 6];
                    let wind = bcd((b[8] as u64 & 15) << 8 | b[7] as u64, 3)?;
                    let gust = bcd((b[9] as u64) << 4 | b[8] as u64 >> 4, 3)?;
                    Some(Reading {
                        name: Some("Hideki wind"),
                        wind: Some(wind * 0.044_704),
                        gust: Some(gust * 0.044_704),
                        direction: Some(turn[(b[10] >> 4) as usize] as f32 * 22.5),
                        ..base
                    })
                }
                _ => None,
            }
        })
    })
}

/// Differential bits: 1100, house (4), `CC??BHHH HHHHTTTT TTTTTTTT SS`, two parity bits. Temperature + 50 in 1/16 °C.
fn wt450(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        // The level changes at the start of each bit, and halfway through a 1.
        let r = r.0.get(..72)?;
        if r.windows(2).skip(1).step_by(2).any(|w| w[0] == w[1]) {
            return None;
        }
        let r = Bits(r.chunks_exact(2).map(|w| w[0] != w[1]).collect());
        let odd = |from: usize| r.0.iter().skip(from).step_by(2).filter(|b| **b).count() % 2 == 1;
        if r.number(0, 4)? != 0xC || odd(0) || odd(1) {
            return None;
        }
        let t = r.number(20, 12)? as f32 / 16.0 - 50.0;
        (-35.0..=75.0).contains(&t).then_some(())?;
        air(r.number(4, 4)?, Some(r.number(8, 2)? as u8 + 1), t, Some(r.number(13, 7)? as f32), Some(r.0[12]), 6)
    })
}

/// As from a serial port: a 0, eight bits (lowest first), a 1. After FC95: 465424, 36 bytes, CRC-16. Numbers have the low
/// byte first.
fn sainlogic(p: &Package) -> Option<Reading> {
    p.rows.iter().find_map(|r| {
        r.find(&[0xFC, 0x95], 16).into_iter().find_map(|k| {
            let b: Vec<u8> = r.0[k..].chunks_exact(10).take_while(|c| !c[0] && c[9]).map(|c| (0..8).map(|i| (c[i + 1] as u8) << i).sum()).collect();
            let x = |at: usize| (b[at + 1] as u16) << 8 | b[at] as u16;
            if b.len() < 41 || super::bits::crc16(&b[3..39], 0x8005, 0xFFFF) != x(39) {
                return None;
            }
            let id = b[3..9].iter().fold(0, |x, b| x << 8 | *b as u64);
            let v = air(id, None, tenth(x(19) as i16 as i32), Some(b[21] as f32), Some(b[38] & 0x10 == 0), 30)?;
            Some(Reading {
                gust: Some(x(27) as f32 / 100.0),
                wind: Some(x(29) as f32 / 100.0),
                direction: Some(x(31) as f32),
                rain: Some(x(33) as f32 * 0.428_936),
                ..v
            })
        })
    })
}
