//! Sends made-up weather balloons, for the tests and the Microscope's examples.

use super::ecc::{self, CHECK, N, hamming};
use super::{Kind, dfm, imet, meteomodem, rs41, saturation};
use crate::dsp::C32;
use chrono::{DateTime, Datelike, NaiveDateTime, Timelike};

/// What a balloon has to tell.
#[derive(Clone, Debug)]
pub struct Flight {
    pub time: NaiveDateTime,
    pub lat: f64,
    pub lon: f64,
    pub alt: f64,
    /// to the east, to the north and up, m/s
    pub motion: [f64; 3],
    pub temperature: f64,
    pub humidity: f64,
}

impl Flight {
    /// Somewhere over the North Sea, `s` seconds after noon.
    pub fn after(s: f64) -> Self {
        let noon = DateTime::from_timestamp(1_798_804_800, 0).unwrap().naive_utc();
        Self {
            time: noon + chrono::TimeDelta::milliseconds((s * 1000.0) as i64),
            lat: 54.0 + s * 8.0 / 111_000.0,
            lon: 3.0 + s * 20.0 / 65_000.0,
            alt: 5_500.0 + 5.0 * s,
            motion: [20.0, 8.0, 5.0],
            temperature: -18.5,
            humidity: 40.0,
        }
    }
    fn speed_heading(&self) -> (f64, f64) {
        (self.motion[0].hypot(self.motion[1]), self.motion[0].atan2(self.motion[1]).to_degrees().rem_euclid(360.0))
    }
    /// Week and milliseconds of GPS
    fn gps(&self) -> (i64, i64) {
        let ms = self.time.and_utc().timestamp_millis() - 315_964_800_000 + 18_000;
        (ms / 604_800_000, ms % 604_800_000)
    }
    /// cm and cm/s from the middle of the Earth
    fn earth_centred(&self) -> Vec<u8> {
        let (a, b) = super::EARTH;
        let ((sp, cp), (sl, cl)) = (self.lat.to_radians().sin_cos(), self.lon.to_radians().sin_cos());
        let n = a / (1.0 - (1.0 - b * b / a / a) * sp * sp).sqrt();
        let p = [(n + self.alt) * cp * cl, (n + self.alt) * cp * sl, (n * b * b / a / a + self.alt) * sp];
        let [e, no, u] = self.motion;
        let v = [-sl * e - sp * cl * no + cp * cl * u, cl * e - sp * sl * no + cp * sl * u, cp * no + sp * u];
        let mut out: Vec<u8> = p.iter().flat_map(|x| ((x * 100.0).round() as i32).to_le_bytes()).collect();
        out.extend(v.iter().flat_map(|x| ((x * 100.0).round() as i16).to_le_bytes()));
        out
    }
}

/// The resistors' values are corrected by this factor; about what real ones have.
const CORRECTION: f64 = 1.28;

/// Calibration data that go with [`counts`].
fn calibration() -> [u8; 51 * 16] {
    let mut c = [0; 51 * 16];
    let mut put = |at: usize, v: &[f32]| v.iter().enumerate().for_each(|(i, v)| c[at + 4 * i..at + 4 * i + 4].copy_from_slice(&v.to_le_bytes()));
    put(61, &[750.0, 1100.0, 0.0, 47.0]);
    for (curve, correction) in [(77, 89), (293, 305)] {
        put(curve, &[-243.911, 0.187654, 8.2e-6]);
        put(correction, &[CORRECTION as f32, 0.0, 0.0]);
    }
    put(117, &[45.0, 5.0]);
    put(125 + 6 * 4, &[100.0]);
    c[2..4].copy_from_slice(&[0x40, 87]); // 403.49 MHz
    c[0x218..0x21F].copy_from_slice(b"RS41-SG");
    c
}

/// What the sensors count: for the temperature, the humidity and the temperature of the humidity sensor, each with two references.
fn counts(f: &Flight) -> [u32; 9] {
    let (f1, f2) = (135_000.0, 190_000.0);
    let of_temperature = |t: f64| {
        let (a, b, c) = (8.2e-6, 0.187654, -243.911 - t);
        let r = (-b + (b * b - 4.0 * a * c).sqrt()) / (2.0 * a);
        f1 + (r / CORRECTION - 750.0) * (f2 - f1) / 350.0
    };
    let sensor = f.temperature + 5.0;
    let wet = f.humidity / 100.0 * saturation(f.temperature) / saturation(sensor);
    let capacity = 45.0 * (1.0 + wet / 5.0);
    let (c1, c2) = (440_000.0, 540_000.0);
    [of_temperature(f.temperature), f1, f2, c1 + (c2 - c1) * capacity / 47.0, c1, c2, of_temperature(sensor), f1, f2].map(|v| v.round() as u32)
}

/// The bytes of an RS41 frame, before the mask.
pub fn rs41_frame(serial: &str, number: u16, f: &Flight, long: bool) -> Vec<u8> {
    let mut b: Vec<u8> = rs41::START.iter().zip(rs41::MASK).map(|(a, m)| a ^ m).collect();
    b.resize(rs41::LENGTH, 0);
    b.push(if long { 0xF0 } else { 0x0F });
    let mut block = |id: u8, contents: &[u8]| {
        b.extend([id, contents.len() as u8]);
        b.extend(contents);
        b.extend(rs41::crc(contents).to_le_bytes());
    };
    let mut head = vec![0; 40];
    head[..2].copy_from_slice(&number.to_le_bytes());
    head[2..10].copy_from_slice(serial.as_bytes());
    head[10] = 29;
    let portion = number as usize % 51;
    head[23] = portion as u8;
    head[24..].copy_from_slice(&calibration()[portion * 16..portion * 16 + 16]);
    block(0x79, &head);
    let mut sensors: Vec<u8> = counts(f).iter().flat_map(|c| c.to_le_bytes()[..3].to_vec()).collect();
    sensors.resize(42, 0);
    block(0x7A, &sensors);
    let (week, ms) = f.gps();
    let mut time = (week as u16).to_le_bytes().to_vec();
    time.extend((ms as u32).to_le_bytes());
    time.resize(30, 0);
    block(0x7C, &time);
    block(0x7D, &[0; 89]);
    let mut place = f.earth_centred();
    place.extend([9, 5, 12]);
    block(0x7B, &place);
    let size = if long { rs41::LONG } else { rs41::SHORT };
    if long {
        block(0x7E, b"\x0005010B1C");
    }
    let left = size - b.len() - 4;
    b.extend([0x76, left as u8]);
    b.extend(vec![0; left]);
    b.extend(rs41::crc(&vec![0; left]).to_le_bytes());
    // the check bytes, with zeros where a short frame has nothing
    let mut all = b.clone();
    all.resize(rs41::LONG, 0);
    for w in 0..2 {
        let mut word: [u8; N] = std::array::from_fn(|i| if i < CHECK { 0 } else { all[rs41::LENGTH + w + 2 * (i - CHECK)] });
        ecc::rs().seal(&mut word);
        b[8 + w * CHECK..8 + (w + 1) * CHECK].copy_from_slice(&word[..CHECK]);
    }
    b
}

fn sign(one: bool) -> i8 {
    if one { 1 } else { -1 }
}

/// Symbols of an RS41 frame, with the 0101… that it begins with.
pub fn rs41_symbols(frame: &[u8]) -> Vec<i8> {
    let mut s: Vec<i8> = (0..320).map(|i| sign(i % 2 == 1)).collect();
    s.extend(frame.iter().zip(rs41::MASK.iter().cycle()).flat_map(|(b, m)| (0..8).map(move |i| sign((b ^ m) >> i & 1 == 1))));
    s
}

/// A round of a DFM's data: 5 frames, 1.12 s. `second` counts on from call to call.
pub fn dfm_symbols(serial: u32, second: usize, f: &Flight) -> Vec<i8> {
    let be = |v: i64, bits: u32| (v & ((1i64 << bits) - 1)) as u64;
    let (speed, heading) = f.speed_heading();
    let t = f.time;
    let data: [u64; 9] = [
        2 << 24 | be(second as i64, 8) << 16,
        0x0101_0155 << 16 | (t.second() * 1000 + t.and_utc().timestamp_subsec_millis()) as u64,
        be((f.lat * 1e7).round() as i64, 32) << 16 | be((speed * 100.0) as i64, 16),
        be((f.lon * 1e7).round() as i64, 32) << 16 | be((heading * 100.0) as i64, 16),
        be((f.alt * 100.0).round() as i64, 32) << 16 | be((f.motion[2] * 100.0) as i64, 16),
        0,
        0,
        0,
        (t.year() as u64) << 36 | (t.month() as u64) << 32 | (t.day() as u64) << 27 | (t.hour() as u64) << 22 | (t.minute() as u64) << 16 | 7 << 8,
    ];
    // the thermistor and two fixed resistors, each as 4 bits of size and 20 of value
    let of = |v: f64| 4 << 20 | (v * 16.0) as u32;
    let resistance = 24_000.0;
    let mut settings: [u32; 11] = [
        of(1000.0 + resistance / 220e3 * 20_000.0), 0, 0, of(1000.0), of(20_000.0), 0, 0, 0, 0, 0, // 0 to 9
        0xC << 20,
    ];
    let mut out = Vec::new();
    // 9 data portions, two at a time; 11 settings portions in a row
    for k in 0..5 {
        let mut bits = vec![0u8; dfm::BITS];
        let mut part = |p: usize, digits: u64| {
            let (from, n) = dfm::PARTS[p];
            for w in 0..n {
                let word = hamming((digits >> (4 * (n - 1 - w)) & 15) as u8);
                (0..8).for_each(|j| bits[from + n * j + w] = word >> (7 - j) & 1);
            }
        };
        let id = (second * 5 + k) % 11;
        // the serial number comes half by half
        settings[10] = 0xC << 20 | if (second * 5 + k) / 11 % 2 == 0 { serial >> 16 << 4 } else { (serial & 0xFFFF) << 4 | 1 };
        part(0, (id as u64) << 24 | settings[id] as u64);
        for p in 0..2 {
            // (the tenth place stays empty)
            let i = 2 * k + p;
            part(p + 1, if i < 9 { data[i] << 4 | i as u64 } else { 15 });
        }
        (0..16).for_each(|i| bits[i] = (0x45CF >> (15 - i) & 1) as u8);
        out.extend(bits.iter().flat_map(|b| [sign(*b == 0), sign(*b == 1)]));
    }
    out
}

fn sealed(mut b: Vec<u8>) -> Vec<u8> {
    let sum = meteomodem::checksum(0, &b);
    b.extend(sum.to_be_bytes());
    b
}

fn put(b: &mut [u8], at: usize, n: usize, v: i64) {
    b[at..at + n].copy_from_slice(&v.to_be_bytes()[8 - n..]);
}

pub fn m10_frame(number: u8, f: &Flight) -> Vec<u8> {
    let mut b = vec![0; 0x63];
    b[..3].copy_from_slice(&[0x64, 0x9F, 0x20]);
    f.motion.iter().zip([4, 6, 8]).for_each(|(v, at)| put(&mut b, at, 2, (v * 200.0).round() as i64));
    let (week, ms) = f.gps();
    let turn = 2f64.powi(32) / 360.0;
    put(&mut b, 0x0A, 4, ms);
    put(&mut b, 0x0E, 4, (f.lat * turn).round() as i64);
    put(&mut b, 0x12, 4, (f.lon * turn).round() as i64);
    put(&mut b, 0x16, 4, (f.alt * 1000.0) as i64);
    put(&mut b, 0x1E, 1, 8);
    put(&mut b, 0x1F, 1, 18);
    put(&mut b, 0x20, 2, week);
    // range 1, in the middle of it; humidity 55 % at 20 °C
    b[0x3E] = 1;
    b[0x3F..0x41].copy_from_slice(&(0xA000u16 + 1500).to_le_bytes());
    b[0x32..0x35].copy_from_slice(&[0x40, 0x42, 0x0F]);
    b[0x35..0x38].copy_from_slice(&[0x40, 0x42, 0x0F]);
    b[0x5D..0x62].copy_from_slice(&[0x02, 0, 0x93, 0x39, 0x30]);
    b[0x62] = number;
    sealed(b)
}

#[cfg(test)]
pub fn m20_frame(number: u8, f: &Flight) -> Vec<u8> {
    let mut b = vec![0; 0x44];
    b[..2].copy_from_slice(&[0x45, 0x20]);
    b[2..8].copy_from_slice(&[0x00, 0x60, 0x00, 0x14, 0x20, 0x03]);
    put(&mut b, 0x08, 3, (f.alt * 100.0) as i64);
    f.motion.iter().zip([0x0B, 0x0D, 0x18]).for_each(|(v, at)| put(&mut b, at, 2, (v * 100.0).round() as i64));
    let (week, ms) = f.gps();
    put(&mut b, 0x0F, 3, ms / 1000);
    b[0x12..0x15].copy_from_slice(&[0x7B & 0x77, 0x31, 0x12]);
    b[0x15] = number;
    put(&mut b, 0x1A, 2, week);
    put(&mut b, 0x1C, 4, (f.lat * 1e6).round() as i64);
    put(&mut b, 0x20, 4, (f.lon * 1e6).round() as i64);
    b[0x24..0x27].copy_from_slice(&[0x40, 0x1F, 200]);
    b[0x2F..0x31].copy_from_slice(&[0x50, 0x46]);
    b[0x43] = 6;
    sealed(b)
}

/// Symbols of an M10 or M20 frame: whether a bit is like the one before it says what it is.
pub fn meteomodem_symbols(frame: &[u8]) -> Vec<i8> {
    let mut s: Vec<i8> = (0..40).flat_map(|_| [1, 1, -1, -1]).collect();
    s.extend((0..32).rev().map(|i| sign(meteomodem::START >> i & 1 == 1)));
    // the last bit of the start is "01"
    let mut up = false;
    for b in frame {
        for i in (0..8).rev() {
            up = (b >> i & 1 == 1) == up;
            s.extend([sign(up), sign(!up)]);
        }
    }
    s.extend([1, -1, 1, -1]);
    s
}

/// What an iMet-4 sends in a second: position, then pressure, temperature and humidity.
pub fn imet_packets(number: u16, f: &Flight) -> Vec<u8> {
    let mut gps = vec![1, 2];
    gps.extend((f.lat as f32).to_le_bytes());
    gps.extend((f.lon as f32).to_le_bytes());
    gps.extend(((f.alt + 5_000.0).round() as u16).to_le_bytes());
    let t = f.time + super::LEAP;
    gps.extend([9, t.hour() as u8, t.minute() as u8, t.second() as u8]);
    let mut air = vec![1, 4];
    air.extend(number.to_le_bytes());
    air.extend(&50_025u32.to_le_bytes()[..3]);
    air.extend(((f.temperature * 100.0) as i16).to_le_bytes());
    air.extend(((f.humidity * 100.0) as u16).to_le_bytes());
    air.push(59);
    // the temperatures inside, of the pressure and of the humidity sensor
    air.extend([900i16, 850, -1_700].iter().flat_map(|t| t.to_le_bytes()));
    [gps, air].into_iter().flat_map(|mut p| { let c = imet::crc(&p); p.extend(c.to_be_bytes()); p }).collect()
}

/// Adds a second of an iMet to `out`: a whistle that jumps between two pitches, on FM. Its bits are short and its waves long,
/// so the pitch changes in the middle of a wave, without a jump.
pub fn send_imet(out: &mut [C32], rate: f64, at: f64, bytes: &[u8], freq: f64, amp: f32) {
    let mut bits = vec![1u8; 40];
    bits.extend(bytes.iter().flat_map(|b| std::iter::once(0).chain((0..8).map(move |i| b >> i & 1)).chain([1])));
    // the low whistle goes on until nearly the next second
    bits.resize(1_150, 1);
    let (mut phase, mut sound) = (0.0f64, 0.0f64);
    for (i, x) in out.iter_mut().enumerate().skip((at * rate).ceil() as usize) {
        let Some(bit) = bits.get(((i as f64 / rate - at) * imet::BAUD) as usize) else { break };
        sound = (sound + imet::TONES[1 - *bit as usize] / rate).fract();
        // (as strong as they came from a real one)
        let deviation = if *bit == 1 { 4_000.0 } else { 3_100.0 };
        phase = (phase + (freq + deviation * (sound * std::f64::consts::TAU).sin()) / rate).fract();
        *x += C32::from_polar(amp, (phase * std::f64::consts::TAU) as f32);
    }
}

/// Adds a transmission to `out`. `at`: seconds; `freq`: Hz from the middle of the band.
pub fn send(out: &mut [C32], rate: f64, at: f64, symbols: &[i8], kind: Kind, freq: f64, amp: f32) {
    let (baud, deviation) = match kind {
        Kind::Rs41 => (rs41::BAUD, 2400.0),
        Kind::Dfm => (dfm::BAUD, 3000.0),
        Kind::Imet => unreachable!("it sends sounds: send_imet"),
        Kind::Meteomodem => (if symbols.len() > 1500 { 9_615.0 } else { 9_600.0 }, 5700.0),
    };
    // A Gaussian filter rounds the jumps: how much of a symbol is there at each moment from one before it until one after it.
    const STEPS: usize = 64;
    let bell: Vec<f64> = (0..STEPS).map(|i| (-0.5 * ((i as f64 / STEPS as f64 - 0.5) / 0.27).powi(2)).exp()).collect();
    let all: f64 = bell.iter().sum();
    let edge: Vec<f64> = bell.iter().scan(0.0, |s, b| { *s += b / all; Some(*s) }).collect();
    let mut phase = 0.0f64;
    let first = (at * rate).ceil() as usize;
    let value = |i: isize| symbols.get(i.max(0) as usize).copied().unwrap_or(0) as f64;
    for (i, x) in out.iter_mut().enumerate().skip(first) {
        let s = (i as f64 / rate - at) * baud + 0.5;
        if s >= symbols.len() as f64 {
            break;
        }
        // around each border from the middle of one symbol to the middle of the next
        let k = s as isize;
        let e = edge[((s - k as f64) * STEPS as f64) as usize];
        let f = value(k - 1) + (value(k) - value(k - 1)) * e;
        phase = (phase + (f * deviation + freq) / rate).fract();
        *x += C32::from_polar(amp, (phase * std::f64::consts::TAU) as f32);
    }
}
