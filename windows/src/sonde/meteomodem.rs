//! Meteomodem's M10 and M20, from France: 4800 bit/s, a short frame every second.
//!
//! ```text
//!  | 1100 1100 … | start | length | kind | contents | 2 bytes checksum |
//! ```
//!
//! Every bit is sent as two halves, and what counts is whether a bit has the same halves as the one before it (1) or the
//! other way round (0). So it doesn't matter which frequency is which. There is no error correction, only
//! a checksum.
//!
//! Learnt from rs1729's "RS" (GPL-3.0), which has the calibration of the sensors partly from DF9DQ; this is code of our own.

use super::{Measured, Report};

/// Half bits a second. The M10 is a little faster (9615), which the symbol clock follows.
pub const BAUD: f64 = 9_608.0;
/// The start as half bits, highest first.
pub const START: u32 = 0b1001_1001_1001_1001_0100_1100_1001_1001;
/// The longest frame, bytes.
pub const LONGEST: usize = 0x77 + 1;

/// The bytes of a frame and how many bits had to be turned round.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub bytes: Vec<u8>,
    pub repaired: u32,
}

/// Reads the bytes. `halves`: all half bits after the start, positive = the same as in the start.
pub fn frame(halves: &[f32]) -> Option<Frame> {
    // how much each bit looks like "10" and not "01"; the start ends with "01"
    let bits: Vec<f32> = std::iter::once(-1.0).chain(halves.chunks_exact(2).map(|h| h[0] - h[1])).collect();
    let bytes = |bits: &[f32]| -> Vec<u8> {
        let same: Vec<bool> = bits.windows(2).map(|w| (w[0] > 0.0) == (w[1] > 0.0)).collect();
        same.chunks_exact(8).map(|b| b.iter().fold(0, |v, s| v << 1 | *s as u8)).collect()
    };
    let good = |b: &[u8]| {
        let n = b.first().map_or(0, |l| *l as usize);
        // (the kinds of this maker)
        let known = matches!(b.get(1), Some(0x9F | 0xAF | 0x49 | 0x20));
        known && (0x30..LONGEST).contains(&n) && b.len() > n && checksum(0, &b[..n - 1]).to_be_bytes() == b[n - 1..=n]
    };
    let b = bytes(&bits);
    let done = |b: Vec<u8>, repaired| Some(Frame { bytes: b[..=b[0] as usize].to_vec(), repaired });
    if good(&b) {
        return done(b, 0);
    }
    // The checksum is long enough to try turning the least sure ones round, alone or two at a time.
    let n = (b.first().copied().unwrap_or(0) as usize).clamp(0x30, LONGEST - 1) + 1;
    let mut weak: Vec<usize> = (1..bits.len().min(8 * n + 1)).collect();
    weak.sort_by(|a, b| bits[*a].abs().total_cmp(&bits[*b].abs()));
    weak.truncate(4);
    for (k, &i) in weak.iter().enumerate() {
        for &j in &weak[..=k] {
            let mut turned = bits.clone();
            turned[i] *= -1.0;
            if i != j {
                turned[j] *= -1.0;
            }
            let b = bytes(&turned);
            if good(&b) {
                return done(b, 1 + (i != j) as u32);
            }
        }
    }
    None
}

/// Goes on with the checksum `sum` over `bytes`.
pub fn checksum(sum: u16, bytes: &[u8]) -> u16 {
    bytes.iter().fold(sum, |c, &b| {
        let b = b.rotate_right(1);
        let b = b ^ b >> 2;
        let low = c as u8 & 0x3F;
        // bits 6 and 7: each the XOR of three others
        let odd = |mask: u8| (c as u8 & mask).count_ones() as u8 & 1;
        let t = low | odd(0b01_0101) << 6 | odd(0b10_1010) << 7;
        let s = (c >> 7) as u8;
        let s = s ^ s >> 2;
        c << 8 | (b ^ t ^ s) as u16
    })
}

/// What a frame says. None for frames without a position.
pub fn read(b: &[u8]) -> Option<Report> {
    let be = |at: usize, n: usize| b.get(at..at + n).map(|b| b.iter().fold(0i64, |v, x| v << 8 | *x as i64));
    let signed = |at, n: usize| be(at, n).map(|v| (v << (64 - 8 * n) >> (64 - 8 * n)) as f64);
    let le = |at: usize, n: usize| b.get(at..at + n).map(|b| b.iter().rev().fold(0u32, |v, x| v << 8 | *x as u32));
    let mut r = Report { maker: "Meteomodem", ..Default::default() };
    // speed to the east, to the north and up, in units of `scale` m/s
    let mut motion = |at: [usize; 3], scale: f64| -> Option<()> {
        let [e, n, u] = [signed(at[0], 2)? * scale, signed(at[1], 2)? * scale, signed(at[2], 2)? * scale];
        r.speed = Some(e.hypot(n));
        r.heading = Some(e.atan2(n).to_degrees().rem_euclid(360.0));
        r.climb = Some(u);
        Some(())
    };
    // the weeks start again at 0 every 1024
    let week = |w: i64| if w < 1304 { w + 1024 } else { w };
    match b.get(1)? {
        0x9F => {
            motion([4, 6, 8], 0.005)?;
            r.time = super::gps_time(week(be(0x20, 2)?), be(0x0A, 4)?);
            let turn = 360.0 / 2f64.powi(32);
            r.position = Some((signed(0x0E, 4)? * turn, signed(0x12, 4)? * turn, signed(0x16, 4)? / 1000.0));
            r.satellites = Some(b[0x1E] as u32);
        }
        0xAF => {
            motion([0x0F, 0x11, 0x13], 0.01)?;
            r.position = Some((signed(4, 4)? / 1e6, signed(8, 4)? / 1e6, signed(0x0C, 3)? / 100.0));
            let (t, d) = (be(0x15, 3)? as u32, be(0x18, 3)? as u32);
            r.time = chrono::NaiveDate::from_ymd_opt(2000 + (d % 100) as i32, d / 100 % 100, d / 10_000)
                .and_then(|d| d.and_hms_opt(t / 10_000, t / 100 % 100, t % 100));
        }
        0x20 => {
            motion([0x0B, 0x0D, 0x18], 0.01)?;
            r.time = super::gps_time(week(be(0x1A, 2)?), be(0x0F, 3)? * 1000);
            r.position = Some((signed(0x1C, 4)? / 1e6, signed(0x20, 4)? / 1e6, be(0x08, 3)? as f64 / 100.0));
        }
        _ => return None,
    }
    r.position = r.position.filter(|p| *p != (0.0, 0.0, 0.0) && p.0.abs() <= 90.0 && p.1.abs() <= 180.0);
    if b[1] == 0x20 {
        r.model = "M20".into();
        let n = le(0x12, 3)?;
        let month = n & 0x7F;
        r.serial = format!("{}{:02}-{}-{}{:04}", month / 12, month % 12 + 1, (n >> 7 & 7) + 1, n >> 23 & 1, n >> 10 & 0x1FFF);
        r.number = Some(b[0x15] as u32);
        r.battery = Some(b[0x26] as f64 * 3.3 / 255.0);
        r.measured = m20(b);
    } else {
        r.model = if b[1] == 0xAF { "M10+" } else { "M10" }.into();
        let s = b.get(0x5D..0x62)?;
        let n = u16::from_le_bytes([s[3], s[4]]);
        r.serial = format!("{:X}{:02}-{:X}-{}{:04}", s[2] >> 4, s[2] & 15, s[0] & 15, n >> 13, n & 0x1FFF);
        r.number = b.get(0x62).map(|n| *n as u32);
        r.battery = le(0x45, 2).map(|v| 2.709 * v as f64 * 2.5 / 1023.0);
        r.measured = m10(b);
    }
    Some(r)
}

/// Air temperature from the voltage over the sensor, measured in one of three ranges.
fn temperature(range: usize, count: f64) -> Option<f64> {
    let (series, parallel) = *[(12.1e3, 1e20), (36.5e3, 330e3), (475e3, 2e6)].get(range)?;
    let x = (4095.0 - count) / count;
    super::thermistor(series / (x - series / parallel), [1.07303516e-3, 2.41296733e-4, 2.26744154e-6, 6.52855181e-8])
}

fn m10(b: &[u8]) -> Measured {
    let n = |at: usize| u16::from_le_bytes([b[at], b[at + 1]]) as f64;
    let count = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], 0]) as f64;
    let air = temperature(b[0x3E] as usize, n(0x3F) - 40_960.0);
    // the sensor's capacity compared to what it has at 55 %; the influence of the cold is a rule of thumb
    let humidity = air.filter(|_| count(0x32) > 0.0).map(|t| {
        let mut rh = (count(0x35) / count(0x32) - 0.8955) / 0.002;
        if t < 0.0 {
            rh -= t / 5.5;
        }
        if t < -30.0 {
            rh *= 1.0 + (-30.0 - t) / 75.0;
        }
        rh.clamp(0.0, 100.0)
    });
    Measured { temperature: air, humidity, pressure: None }
}

fn m20(b: &[u8]) -> Measured {
    let n = |at: usize| u16::from_le_bytes([b[at], b[at + 1]]) as f64;
    let air = n(4);
    let air = temperature((air / 4096.0) as usize, air % 4096.0);
    // temperature of the humidity sensor
    let x = (4095.0 - n(6)) / n(6);
    let sensor = 1.0 / (1.0 / 298.15 + (22.1e3 / x / 2.2e3).ln() / 3650.0) - 273.15;
    let (wet, calibration) = (n(2), n(0x2F));
    let x = (wet + 80e3) * 6.4e8 / (calibration + 80e3) * (1.0 - 5.8e-4 * (sensor - 25.0));
    let x = 4.16e9 / x;
    let rh = 10.087 * x.powi(3) - 211.62 * x * x + 1388.2 * x - 2797.0;
    // the lowest byte of the pressure is only there in newer ones
    let version = b.get(b[0] as usize - 2).copied().unwrap_or(0);
    let low = if (7..=0x20).contains(&version) { b[0x16] } else { 0 };
    let hpa = u32::from_le_bytes([low, b[0x24], b[0x25], 0]) as f64 / 4096.0;
    Measured {
        temperature: air,
        humidity: (wet < 48_000.0 && (-20.0..120.0).contains(&rh)).then(|| rh.clamp(0.0, 100.0)),
        pressure: (1.0..1100.0).contains(&hpa).then_some(hpa),
    }
}
