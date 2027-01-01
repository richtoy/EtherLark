//! Graw's DFM-06, DFM-09 and DFM-17, used by weather services and armed forces: 1250 bit/s without a pause.
//!
//! ```text
//!  | 16 bits start | 7 words: settings, sensors | 13 words: data | 13 words: data |   every 0.224 s
//! ```
//!
//! Every bit is sent as two halves (Manchester code). A word has 4 bits of information and 4 to check them, and
//! the bits of the words in a part take turns. The data come in numbered portions (0 to 8): latitude in one, longitude
//! in the next, and so on. There is no checksum over them, so only portions that fit well are used.
//!
//! Learnt from rs1729's "RS" (GPL-3.0); this is code of our own.

use super::{Report, ecc};
use chrono::{NaiveDate, TimeDelta};

/// Half bits a second.
pub const BAUD: f64 = 2500.0;
/// The start as half bits, highest first. The bits are 0x45CF, with 01 for 1.
pub const START: u32 = 0b1001_1010_1001_1001_0101_1010_0101_0101;
/// Bits of a frame.
pub const BITS: usize = 280;
/// The parts of a frame: first bit and number of words.
pub const PARTS: [(usize, usize); 3] = [(16, 7), (72, 13), (176, 13)];

/// The words of a part, put in order: 4 bits each, and how many of the 8 received bits were wrong.
pub fn words(soft: &[f32], part: usize) -> Vec<(u8, u32)> {
    let (from, n) = PARTS[part];
    (0..n).map(|w| ecc::nearest(&std::array::from_fn(|j| soft[from + n * j + w]))).collect()
}

/// A part's contents as a number, if it can be trusted.
fn number(words: &[(u8, u32)]) -> Option<u64> {
    // two wrong bits in a word can mean several things, and nothing tells which one is right
    words.iter().all(|w| w.1 < 2).then(|| words.iter().fold(0, |v, w| v << 4 | w.0 as u64))
}

/// Puts the portions of one balloon together.
#[derive(Clone, Default)]
pub struct Collector {
    /// the newest value of each settings portion, 24 bits, and in which frame it came
    settings: [Option<(u32, u64)>; 16],
    frames: u64,
    /// halves of the serial number, and the number when it was last complete
    halves: [Option<u32>; 2],
    seen: Option<(u32, usize)>,
    serial: Option<(String, usize)>,
    /// data portions of this second
    data: [Option<u64>; 9],
    last: usize,
    /// how the data portions are laid out
    layout: u64,
    upside_down: bool,
}

/// Bits `from..from + n` of a 48-bit number, highest first.
fn field(v: u64, from: u32, n: u32) -> u64 {
    v >> (48 - from - n) & ((1 << n) - 1)
}
fn signed(v: u64, bits: u32) -> f64 {
    ((v << (64 - bits)) as i64 >> (64 - bits)) as f64
}

impl Collector {
    /// Takes a frame in. `soft`: its bits, the start included. Gives a report when a position is complete.
    pub fn add(&mut self, soft: &[f32], upside_down: bool) -> Option<Report> {
        self.frames += 1;
        if self.upside_down != upside_down {
            *self = Self { upside_down, ..Default::default() };
        }
        if let Some(v) = number(&words(soft, 0)) {
            self.setting((v >> 24) as usize, v as u32 & 0xFF_FFFF);
        }
        let mut out = None;
        for part in [1, 2] {
            if let Some(v) = number(&words(soft, part)) {
                out = self.portion((v & 15) as usize, v >> 4).or(out);
            }
        }
        out
    }

    fn setting(&mut self, id: usize, v: u32) {
        self.settings[id] = Some((v, self.frames));
        // The portion with the highest number has the serial number.
        let highest = (0..16).rev().find(|i| self.recent(*i).is_some());
        if id < 6 || highest != Some(id) {
            return;
        }
        // DFM-06: six decimal digits at once, after an empty portion 5A, 5B, 7A or 7B
        let empty = self.recent(id - 1).is_some_and(|v| matches!(v >> 20, 0xA | 0xB) && v & 0xF_FFFF == 0);
        let digits = (0..6).all(|i| v >> (4 * i) & 15 < 10);
        let found = if matches!(id, 6 | 8) && empty && digits && v != 0 {
            v
        } else if v >> 20 == 0xC && v & 15 < 2 {
            // later ones: a half at a time
            self.halves[(v & 1) as usize] = Some(v >> 4 & 0xFFFF);
            let [Some(high), Some(low)] = self.halves else { return };
            self.halves = [None; 2];
            high << 16 | low
        } else {
            return;
        };
        // no checksum: it counts when it comes twice
        if self.seen == Some((found, id)) {
            let text = if matches!(id, 6 | 8) { format!("{found:06X}") } else { found.to_string() };
            self.serial = Some((text, id));
        }
        self.seen = Some((found, id));
    }

    /// The value of a settings portion if it came lately. (A round of all of them takes 2 to 3 s.)
    fn recent(&self, id: usize) -> Option<u32> {
        self.settings[id].filter(|s| self.frames - s.1 < 50).map(|s| s.0)
    }

    fn portion(&mut self, id: usize, v: u64) -> Option<Report> {
        if id > 8 {
            return None;
        }
        // Portion 8 ends the second. It is not always sent: then the next second's first one does.
        let mut out = None;
        if id <= self.last {
            out = self.report();
            self.data = [None; 9];
        }
        self.last = id;
        self.data[id] = Some(v);
        if id == 0 {
            self.layout = field(v, 16, 8);
        }
        if id == 8 {
            out = self.report();
            self.data = [None; 9];
        }
        out
    }

    /// What this second's portions say together, if the position is complete.
    fn report(&self) -> Option<Report> {
        let d = &self.data;
        // the layouts: in which portion latitude, longitude and height are, and the milliseconds
        let (first, ms) = match self.layout {
            2 => (2, d[1].map(|v| field(v, 32, 16))),
            3 | 4 => (1, d[0].map(|v| field(v, 0, 16))),
            _ => return None,
        };
        let value = |i: usize| d[i].map(|v| signed(field(v, 0, 32), 32));
        let (lat, lon, alt) = (value(first)? / 1e7, value(first + 1)? / 1e7, value(first + 2)? / 100.0);
        if lat.abs() > 90.0 || lon.abs() > 180.0 || (lat == 0.0 && lon == 0.0) || !(-500.0..50_000.0).contains(&alt) {
            return None;
        }
        // speed, heading and climb are beside them, one portion earlier in the later layouts
        let beside = |i: usize| d[if self.layout == 2 { 2 + i } else { i }].map(|v| field(v, 32, 16));
        let minute = d[8].and_then(|v| {
            let n = |from, n| field(v, from, n) as u32;
            NaiveDate::from_ymd_opt(n(0, 12) as i32, n(12, 4), n(16, 5))?.and_hms_opt(n(21, 5), n(26, 6), 0)
        });
        let (serial, kind) = self.serial.clone().unwrap_or_default();
        let voltage = 5 + if self.with_pressure(kind) { 2 } else { 0 };
        Some(Report {
            maker: "Graw",
            model: self.model(kind).into(),
            serial,
            time: minute.zip(ms).map(|(t, ms)| t + TimeDelta::milliseconds(ms as i64)),
            position: Some((lat, lon, alt)),
            speed: beside(0).map(|v| signed(v, 16) / 100.0),
            heading: beside(1).map(|v| v as f64 / 100.0),
            climb: beside(2).map(|v| signed(v, 16) / 100.0),
            satellites: d[1].filter(|_| self.layout == 2).map(|v| (v >> 16).count_ones()),
            measured: super::Measured { temperature: self.temperature(kind), ..Default::default() },
            battery: self.recent(voltage).filter(|_| kind >= 10).map(|v| (v >> 4 & 0xFFFF) as f64 / 1000.0),
            ..Default::default()
        })
    }

    /// Has it a pressure sensor? Then the other values are in other portions. `kind`: portion of the serial number.
    fn with_pressure(&self, kind: usize) -> bool {
        match kind {
            8 | 13 => true,
            12 => self.recent(6).map(float24).is_some_and(|v| v < 220e3),
            _ => false,
        }
    }

    fn is_17(&self, kind: usize) -> bool {
        match kind {
            10 => self.upside_down && self.serial.as_ref().and_then(|s| s.0.parse::<u32>().ok()).is_some_and(|n| n >= 23_000_000),
            11 | 13 => true,
            12 => !self.with_pressure(kind),
            _ => false,
        }
    }

    fn model(&self, kind: usize) -> &'static str {
        match kind {
            6 | 8 => "DFM-06",
            10.. if self.is_17(kind) => "DFM-17",
            10.. => "DFM-09",
            _ => "DFM",
        }
    }

    /// Air temperature, from a resistor that changes with it (a thermistor).
    fn temperature(&self, kind: usize) -> Option<f64> {
        if kind == 0 {
            return None;
        }
        let at = if self.with_pressure(kind) { [1, 5, 6] } else { [0, 3, 4] };
        let [f, f1, f2] = at.map(|i| self.recent(i).map(float24));
        let (f, f1, f2) = (f?, f1?, f2?);
        let known = if self.is_17(kind) { 332e3 } else { 220e3 };
        let r = (f - f1) / f2 * known;
        if f * f1 * f2 == 0.0 || r <= 0.0 {
            return None;
        }
        super::thermistor(r, [1.09698417e-3, 2.39564629e-4, 2.48821437e-6, 5.84354921e-8])
    }
}

/// A number with its size in the first 4 bits.
fn float24(v: u32) -> f64 {
    (v & 0xF_FFFF) as f64 / (1u32 << (v >> 20 & 15)) as f64
}
