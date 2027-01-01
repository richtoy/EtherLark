//! InterMet's iMet-1 and iMet-4, from the USA. The Belgian and Dutch air bases use the iMet-4.
//!
//! ```text
//!  FM ─▶ a whistle of 1200 Hz (1) or 2200 Hz (0), 1200 bit/s ─▶ characters: 0 | 8 bits, lowest first | 1
//!     ─▶ packets, several in a row once a second: | 01 | kind | contents | 2 bytes checksum |
//! ```
//!
//! This is the sound that the first modems made on a telephone line ("Bell 202"). Between the packets the whistle
//! stays at 1200 Hz. The sonde sends no serial number, no date and no speed: the app works the speed out from how the
//! position changes.
//!
//! The layout of the packets was learnt from rs1729's "RS" (GPL-3.0); this is code of our own.

use super::{Measured, Report};
use crate::pager::fsk::{Match, Signal};
use chrono::NaiveTime;

pub const MAKER: &str = "InterMet";
/// Bits a second, and the two whistles, Hz.
pub const BAUD: f64 = 1_200.0;
pub const TONES: [f64; 2] = [1_200.0, 2_200.0];
/// Bits of a character.
pub const CHARACTER: usize = 10;
/// Steps in which the sound is looked at, a bit. The lower whistle has so many in a wave, too.
const STEPS: usize = 8;
/// Longer contents from another instrument (kind 3) aren't believed.
const MOST_EXTRA: usize = 64;
/// What every packet begins with: a 1 before it, the character 01, and a kind from 1 to 7 (0 = any bit here).
const START: [i8; 21] = [1, -1, 1, -1, -1, -1, -1, -1, -1, -1, 1, -1, 0, 0, 0, -1, -1, -1, -1, -1, 1];
/// So many of the least sure bits are tried, up to three of them at a time.
const WEAK: usize = 7;
/// How well the start must fit.
const QUALITY: f32 = 0.7;

/// The checksum (CRC-16 of the CCITT).
pub fn crc(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0x1D0F, |c, b| (0..8).fold(c ^ (*b as u16) << 8, |c, _| if c & 0x8000 != 0 { c << 1 ^ 0x1021 } else { c << 1 }))
}

/// Bytes of a packet, the checksum included, from its kind and the byte after that.
fn length(kind: u8, next: u8) -> Option<usize> {
    match kind {
        1 => Some(14),
        2 => Some(18),
        3 => Some(next as usize + 5).filter(|n| *n <= MOST_EXTRA + 5),
        4 => Some(20),
        5 => Some(30),
        _ => None,
    }
}

/// A packet, and where it was in the signal.
#[derive(Clone, Debug)]
pub struct Packet {
    pub bytes: Vec<u8>,
    /// how many bits had to be turned round
    pub repaired: u32,
    /// where each bit begins, in samples of the signal
    pub times: Vec<f64>,
    /// every bit, start and stop bits too: 1 and -1 are as strong as in the packet's start
    pub soft: Vec<f32>,
}

/// Turns the demodulated signal into sound, and looks for packets in it.
#[derive(Default)]
pub struct Modem {
    /// number of the next step of sound
    next: u64,
    /// mean frequency in each step, without the tuning error, and the number of the first one
    sound: Vec<f32>,
    first: u64,
    /// how much louder the low whistle is than the high one in the bit that begins at each step
    tone: Vec<f32>,
    /// where to look next
    at: u64,
}

impl Modem {
    /// Takes in what is new in `signal`.
    pub fn listen(&mut self, signal: &Signal) {
        let step = signal.rate() / BAUD / STEPS as f64;
        // the tuning error is the mean over 12 waves of the low whistle
        let around = signal.rate() / 100.0;
        let drop = self.sound.len().saturating_sub(STEPS * (MOST_EXTRA + 40) * CHARACTER);
        self.sound.drain(..drop);
        self.tone.drain(..drop.min(self.tone.len()));
        self.first += drop as u64;
        loop {
            let t = self.next as f64 * step;
            if t + around > signal.end() {
                break;
            }
            let sound = signal.symbol(t, step) - signal.symbol(t - around / 2.0, around);
            // In a weak signal the noise nearly cancels the carrier at times, and its frequency is then anything. So what comes
            // with less power than usual counts for less.
            let usual = signal.power(t - around / 2.0, around).max(1e-30);
            self.sound.push(sound * (signal.power(t, step) / usual).min(1.0) as f32);
            self.next += 1;
        }
        let waves: [[(f32, f32); STEPS]; 2] = TONES.map(|f| std::array::from_fn(|i| ((i as f64 * f / BAUD / STEPS as f64 * std::f64::consts::TAU) as f32).sin_cos()));
        while self.tone.len() + STEPS <= self.sound.len() {
            let bit = &self.sound[self.tone.len()..][..STEPS];
            let loud = |w: &[(f32, f32); STEPS]| {
                let (s, c) = bit.iter().zip(w).fold((0.0, 0.0), |a, (x, w)| (a.0 + x * w.0, a.1 + x * w.1));
                s.hypot(c) * 2.0 / STEPS as f32
            };
            self.tone.push(loud(&waves[0]) - loud(&waves[1]));
        }
    }

    /// The bit that begins at a step. None: it isn't there yet.
    fn bit(&self, at: f64) -> Option<f32> {
        self.tone.get((at.round() as u64).checked_sub(self.first)? as usize).copied()
    }

    /// How the start fits.
    fn compare(&self, at: u64) -> Option<Match> {
        self.bit((at + (START.len() * STEPS) as u64) as f64)?;
        let (mut n, mut s, mut p, mut sp, mut ss) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (k, &want) in START.iter().enumerate().filter(|w| *w.1 != 0) {
            let y = self.bit((at + (k * STEPS) as u64) as f64)?;
            n += 1.0;
            s += y;
            p += want as f32;
            sp += y * want as f32;
            ss += y * y;
        }
        let (mean, lean) = (s / n, p / n);
        let spread = (ss / n - mean * mean).max(1e-9);
        let room = 1.0 - lean * lean;
        let deviation = (sp / n - mean * lean) / room;
        Some(Match { offset: mean - deviation * lean, deviation, quality: deviation * room.sqrt() / spread.sqrt() })
    }

    /// The next packet, once all of it is there.
    pub fn packet(&mut self, signal: &Signal) -> Option<Packet> {
        self.at = self.at.max(self.first);
        loop {
            let fit = self.compare(self.at)?;
            if fit.quality < QUALITY {
                self.at += 1;
                continue;
            }
            // the best place within the next bit
            let (mut best, mut fit) = (self.at, fit);
            for at in self.at + 1..self.at + STEPS as u64 {
                let f = self.compare(at)?;
                if f.quality * f.deviation > fit.quality * fit.deviation {
                    (best, fit) = (at, f);
                }
            }
            // from the first bit of the first character on
            let from = (best + STEPS as u64) as f64;
            let soft = |clock: f64, n: usize| -> Option<Vec<f32>> {
                (0..n).map(|k| self.bit(from + k as f64 * STEPS as f64 * clock).map(|y| (y - fit.offset) / fit.deviation)).collect()
            };
            let head = bytes(&soft(1.0, 3 * CHARACTER)?);
            let Some(n) = length(head[1], head[2]) else {
                self.at = best + 1;
                continue;
            };
            // the clocks of the two sides can differ a little
            soft(1.005, n * CHARACTER)?;
            let good = [1.0, 0.997, 1.003].into_iter().find_map(|clock| {
                let soft = soft(clock, n * CHARACTER)?;
                let (bytes, repaired) = check(&soft)?;
                let step = signal.rate() / BAUD / STEPS as f64;
                let times = (0..soft.len()).map(|k| (from + k as f64 * STEPS as f64 * clock) * step).collect();
                Some(Packet { bytes, repaired, times, soft })
            });
            match good {
                Some(p) => {
                    // the last bit is the 1 before the next packet
                    self.at = best + ((n * CHARACTER) * STEPS) as u64 - STEPS as u64;
                    return Some(p);
                }
                None => self.at = best + 1,
            }
        }
    }
}

/// The bytes of characters.
fn bytes(soft: &[f32]) -> Vec<u8> {
    soft.chunks_exact(CHARACTER).map(|c| (0..8).fold(0, |v, i| v | ((c[i + 1] > 0.0) as u8) << i)).collect()
}

/// The bytes of a whole packet if the checksum is right, if need be after turning some of the least sure bits round, and how many.
pub fn check(soft: &[f32]) -> Option<(Vec<u8>, u32)> {
    // what a bit changes in the checksum doesn't depend on the others, so there is no need to work it out again for each try
    let error = |b: &[u8]| crc(&b[..b.len() - 2]) ^ u16::from_be_bytes([b[b.len() - 2], b[b.len() - 1]]);
    let mut b = bytes(soft);
    if b[0] != 1 {
        return None;
    }
    let wrong = error(&b);
    if wrong == 0 {
        return Some((b, 0));
    }
    let mut weak: Vec<usize> = (CHARACTER..soft.len()).filter(|i| (1..9).contains(&(i % CHARACTER))).collect();
    weak.sort_by(|a, b| soft[*a].abs().total_cmp(&soft[*b].abs()));
    weak.truncate(WEAK);
    let turn = |b: &mut [u8], i: usize| b[i / CHARACTER] ^= 1 << (i % CHARACTER - 1);
    let change: Vec<u16> = weak.iter().map(|&i| { turn(&mut b, i); let e = error(&b) ^ wrong; turn(&mut b, i); e }).collect();
    // the fewest first
    let mut sets: Vec<u32> = (1..1u32 << weak.len()).filter(|s| s.count_ones() <= 3).collect();
    sets.sort_by_key(|s| s.count_ones());
    let set = sets.into_iter().find(|s| (0..weak.len()).filter(|k| s >> k & 1 == 1).fold(wrong, |e, k| e ^ change[k]) == 0)?;
    (0..weak.len()).filter(|k| set >> k & 1 == 1).for_each(|k| turn(&mut b, weak[k]));
    Some((b, set.count_ones()))
}

/// Do both tell of the same things?
pub fn alike(a: &Report, b: &Report) -> bool {
    a.position.is_some() == b.position.is_some() && a.measured.temperature.is_some() == b.measured.temperature.is_some() && a.extra.is_some() == b.extra.is_some()
}

/// Could a balloon say this, and if it said `before` some seconds ago? The checksum is short: one in 65,000 wrong packets
/// has the right one by chance, and after trying to repair them, one in 1000.
pub fn likely(r: &Report, before: Option<&Report>) -> bool {
    let near = |a: Option<f64>, b: Option<f64>, by: f64| a.zip(b).is_none_or(|(a, b)| (a - b).abs() < by);
    let place = |r: &Report, k: usize| r.position.map(|p| [p.0, p.1, p.2][k]);
    let sane = match r.measured.temperature {
        Some(_) => r.measured.pressure.is_some() && r.measured.humidity.is_some(),
        None => r.extra.is_some() || r.clock.is_some() && r.position.is_none_or(|p| (-500.0..45_000.0).contains(&p.2)),
    };
    sane && before.is_none_or(|b| {
        (0..3).all(|k| near(place(r, k), place(b, k), [0.2, 0.3, 1_500.0][k]))
            && near(r.measured.temperature, b.measured.temperature, 10.0)
            && near(r.measured.pressure, b.measured.pressure, 60.0)
            // (nearly a day apart is around midnight)
            && r.clock.zip(b.clock).is_none_or(|(a, b)| !(120..86_280).contains(&(a - b).num_seconds().abs()))
    })
}

/// What a packet says.
pub fn read(b: &[u8]) -> Option<Report> {
    let u16_at = |at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
    let f32_at = |at: usize| f32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as f64;
    let mut r = Report { maker: MAKER, model: "iMet".into(), ..Default::default() };
    match *b.get(1)? {
        k @ (1 | 4) => {
            r.number = Some(u16_at(2) as u32);
            let pressure = (b[4] as u32 | (b[5] as u32) << 8 | (b[6] as u32) << 16) as f64 / 100.0;
            let (temperature, humidity) = (u16_at(7) as i16 as f64 / 100.0, u16_at(9) as f64 / 100.0);
            r.measured = Measured {
                temperature: Some(temperature).filter(|t| (-120.0..60.0).contains(t)),
                humidity: Some(humidity).filter(|h| (0.0..=110.0).contains(h)),
                pressure: Some(pressure).filter(|p| (1.0..1100.0).contains(p)),
            };
            r.battery = Some(b[11] as f64 / 10.0);
            if k == 4 {
                r.model = "iMet-4".into();
            }
        }
        k @ (2 | 5) => {
            let (lat, lon, alt) = (f32_at(2), f32_at(6), u16_at(10) as f64 - 5_000.0);
            r.satellites = Some(b[12] as u32);
            // (without satellites it sends zeros)
            if b[12] >= 4 && lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat, lon) != (0.0, 0.0) {
                r.position = Some((lat, lon, alt));
            }
            let clock = if k == 2 { 13 } else { 25 };
            // it gives the time of GPS
            r.clock = NaiveTime::from_hms_opt(b[clock] as u32, b[clock + 1] as u32, b[clock + 2] as u32).map(|t| t - super::LEAP);
            if k == 5 {
                let [e, n, u] = [13, 17, 21].map(f32_at);
                if e.hypot(n) < 200.0 && u.abs() < 200.0 {
                    r.speed = Some(e.hypot(n));
                    r.heading = Some(e.atan2(n).to_degrees().rem_euclid(360.0));
                    r.climb = Some(u);
                }
            }
        }
        3 => r.extra = Some(super::instrument(&b[3..b.len() - 2].iter().map(|b| format!("{b:02X}")).collect::<String>())),
        _ => return None,
    }
    Some(r)
}
