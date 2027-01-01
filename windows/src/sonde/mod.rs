//! BALLOON mode: the radiosondes of weather balloons, 400 to 406 MHz.
//!
//! ```text
//! engine thread: IQ ─▶ bank ─┬▶ where is something sent? ─▶ a Channel for each place
//!                            └▶ Channel: a filter for each kind ─▶ FM demodulator ─▶ search for the start of a frame
//!                                                                      │ rs41, dfm, meteomodem, imet
//!            UI ◀── SondeStatus twice a second ◀── Tracker (one entry per balloon) ◀── Report
//! ```
//!
//! Twice a day, at the same moment all over the world, weather services let balloons go up. Under each
//! hangs a radiosonde that measures temperature, humidity and wind (from how it drifts) up to 35 km, where the balloon bursts.
//! It falls down on a small parachute and goes on sending.
//!
//! Times are seconds of received signal, not the clock, so a recording gives the same result as
//! the live signal.

pub mod bank;
pub mod dfm;
pub mod ecc;
pub mod example;
pub mod imet;
pub mod meteomodem;
mod notch;
pub mod rs41;

use crate::adsb::cpr::distance_bearing;
use crate::dsp::C32;
use crate::pager::fsk::{Match, Signal, pattern};
use bank::{Bank, Piece};
use chrono::{DateTime, NaiveDateTime, NaiveTime, TimeDelta};

/// Parts of the band (400.0 to 406.1 MHz, Hz) for a receiver that can't take in all of it. In their middle, where some
/// receivers have a signal of their own, is no balloon: those are at whole multiples of 10 kHz.
pub const PARTS: [u64; 3] = [401_105_000, 403_105_000, 405_005_000];
pub const ALL: u64 = 403_005_000;
/// Receiving so many samples a second, all of the band fits in.
pub const RATE_ALL: u32 = 8_000_000;
/// The lowest rate for which the parts above leave no gaps.
pub const RATE_PART: u32 = 2_400_000;

/// A channel where no frame came goes this long after it was last seen in the spectrum (or opened, if others are waiting for
/// it), and a place where it was in vain isn't tried again for a while.
const TRY_S: f64 = 4.0;
const VAIN_S: f64 = 20.0;
/// So long it is remembered that a place was tried: others go first.
const TRIED_S: f64 = 300.0;
/// A balloon's channel stays open so long after its last frame.
const KEEP_S: f64 = 40.0;
/// No more channels than this at the same time: with a HackRF, 16 took 80 % of a fast PC's time.
const MOST: usize = 10;
/// The Microscope has more time, and no second turn.
const MOST_FROZEN: usize = 32;
/// A balloon is no longer heard after this time, and leaves the list after the other.
pub const LOST_S: f64 = 30.0;
const FORGET_S: f64 = 4.0 * 3600.0;
/// Farther than any balloon can be heard: at 35 km height the horizon is 670 km away.
const MAX_RANGE_KM: f64 = 900.0;

/// What the sensors measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Measured {
    /// °C
    pub temperature: Option<f64>,
    /// relative, %
    pub humidity: Option<f64>,
    /// hPa; None for those that leave the sensor out, as height and temperature give the pressure too
    pub pressure: Option<f64>,
}

/// What one frame (or a second's worth of them) says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub maker: &'static str,
    pub model: String,
    /// empty while it isn't known
    pub serial: String,
    /// number of the frame
    pub number: Option<u32>,
    /// UTC
    pub time: Option<NaiveDateTime>,
    /// UTC, from those that send no date
    pub clock: Option<NaiveTime>,
    /// degrees, and metres above the ellipsoid (in the Benelux about 45 m more than above the sea)
    pub position: Option<(f64, f64, f64)>,
    /// over ground, m/s, and where to, degrees
    pub speed: Option<f64>,
    pub heading: Option<f64>,
    /// m/s, negative = it falls
    pub climb: Option<f64>,
    pub satellites: Option<u32>,
    pub measured: Measured,
    /// V
    pub battery: Option<f64>,
    /// how much of the calibration data has arrived, 0 to 1
    pub calibration: Option<f32>,
    /// the frequency it says it is set to, Hz
    pub set_to: Option<f64>,
    /// another instrument that hangs on it
    pub extra: Option<String>,
    /// a military one that encrypts position and data
    pub encrypted: bool,
}

impl Report {
    /// Position and motion from coordinates whose zero is the middle of the Earth, as a GPS receiver gives them:
    /// 3 × 4 bytes in cm and 3 × 2 bytes in cm/s.
    fn place_earth_centred(&mut self, b: &[u8]) {
        let p: [f64; 3] = std::array::from_fn(|i| i32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap()) as f64 / 100.0);
        let v: [f64; 3] = std::array::from_fn(|i| i16::from_le_bytes([b[12 + 2 * i], b[13 + 2 * i]]) as f64 / 100.0);
        let Some((lat, lon, alt)) = geographic(p) else { return };
        self.position = Some((lat, lon, alt));
        let ((sp, cp), (sl, cl)) = (lat.to_radians().sin_cos(), lon.to_radians().sin_cos());
        let north = -v[0] * sp * cl - v[1] * sp * sl + v[2] * cp;
        let east = -v[0] * sl + v[1] * cl;
        self.speed = Some(north.hypot(east));
        self.heading = Some(east.atan2(north).to_degrees().rem_euclid(360.0));
        self.climb = Some(v[0] * cp * cl + v[1] * cp * sl + v[2] * sp);
    }
}

/// The Earth as GPS sees it: half axes of the ellipsoid, m.
const EARTH: (f64, f64) = (6_378_137.0, 6_356_752.314_245);

/// Latitude, longitude (degrees) and height (m) of a point given in metres from the middle of the Earth.
fn geographic(p: [f64; 3]) -> Option<(f64, f64, f64)> {
    let (a, b) = EARTH;
    let e = 1.0 - b * b / (a * a);
    let r = p[0].hypot(p[1]);
    if r < 1.0 {
        return None; // no position yet
    }
    // Bowring's formula: exact to millimetres at these heights
    let (s, c) = (p[2] * a).atan2(r * b).sin_cos();
    let lat = (p[2] + e * a * a / b * s.powi(3)).atan2(r - e * a * c.powi(3));
    let alt = r / lat.cos() - a / (1.0 - e * lat.sin().powi(2)).sqrt();
    (-1_000.0..80_000.0).contains(&alt).then(|| (lat.to_degrees(), p[1].atan2(p[0]).to_degrees(), alt))
}

/// GPS doesn't know leap seconds: so much UTC is behind it up to now.
const LEAP: TimeDelta = TimeDelta::seconds(18);

/// Time in UTC from the week and milliseconds of GPS.
fn gps_time(week: i64, ms: i64) -> Option<NaiveDateTime> {
    let start = DateTime::from_timestamp(315_964_800, 0)?.naive_utc();
    ((1300..5000).contains(&week) && (0..604_800_000).contains(&ms))
        .then(|| start + TimeDelta::weeks(week) + TimeDelta::milliseconds(ms) - LEAP)
}

/// Temperature (°C) of a resistor that changes with it. `c`: coefficients of Steinhart and Hart's formula.
fn thermistor(r: f64, c: [f64; 4]) -> Option<f64> {
    let l = r.ln();
    let t = 1.0 / (c[0] + c[1] * l + c[2] * l * l + c[3] * l.powi(3)) - 273.15;
    (-120.0..60.0).contains(&t).then_some(t)
}

/// Pressure of the vapour over water at a temperature in °C, Pa (Hyland and Wexler).
fn saturation(t: f64) -> f64 {
    let t = t + 273.15;
    (-5800.2206 / t + 1.3914993 + 6.5459673 * t.ln() - 4.8640239e-2 * t + 4.1764768e-5 * t * t - 1.4452093e-8 * t.powi(3)).exp()
}

/// Pressure at a height (m) on an average day, hPa.
fn standard_pressure(h: f64) -> f64 {
    let k = 9.80665 * 0.0289644 / 8.31446;
    // where a layer begins, pressure and temperature (K) there, and change per metre
    let (from, p, t, l) = match h {
        32_000.0.. => (32_000.0, 8.6802, 228.65, 0.0028),
        20_000.0.. => (20_000.0, 54.7489, 216.65, 0.001),
        11_000.0.. => (11_000.0, 226.321, 216.65, 0.0),
        _ => (0.0, 1013.25, 288.15, -0.0065),
    };
    if l == 0.0 { p * (-k * (h - from) / t).exp() } else { p * (1.0 + l * (h - from) / t).powf(-k / l) }
}

/// Another instrument, from the number that its data begin with.
fn instrument(data: &str) -> String {
    match data.get(..2) {
        Some("01" | "05") => "ozone sensor".into(),
        Some("08") => "frost point hygrometer".into(),
        Some(n) => format!("instrument {n}"),
        None => "instrument".into(),
    }
}

// ---------------------------------------------------------------- one channel

/// The kinds of signal, each with its own symbols, filter and start pattern.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Rs41,
    Dfm,
    Meteomodem,
    Imet,
}

/// Those whose symbols are two frequencies. (The iMet's are sounds, see [`Channel::imet`].)
const KINDS: [Kind; 3] = [Kind::Rs41, Kind::Dfm, Kind::Meteomodem];

impl Kind {
    /// Symbols a second.
    pub fn baud(self) -> f64 {
        match self {
            Kind::Rs41 => rs41::BAUD,
            Kind::Dfm => dfm::BAUD,
            Kind::Meteomodem => meteomodem::BAUD,
            Kind::Imet => imet::BAUD,
        }
    }
    /// What the filter lets through to either side, Hz, and the width of its edge.
    fn filter(self) -> (f64, f64) {
        match self {
            Kind::Rs41 => (4_000.0, 2_500.0),
            Kind::Dfm => (5_000.0, 2_500.0),
            Kind::Meteomodem => (9_000.0, 3_000.0),
            Kind::Imet => (4_000.0, 2_000.0),
        }
    }
    pub fn start(self) -> Vec<i8> {
        match self {
            Kind::Rs41 => pattern(rs41::START.iter().fold(0, |v, b| v << 8 | b.reverse_bits() as u64), 64),
            Kind::Dfm => pattern(dfm::START as u64, 32),
            Kind::Meteomodem => pattern(meteomodem::START as u64, 32),
            Kind::Imet => Vec::new(),
        }
    }
    /// How well the start must fit. Noise does it a few times a second, and then the frame makes no sense.
    fn quality(self) -> f32 {
        if self == Kind::Rs41 { 0.55 } else { 0.7 }
    }
    /// Symbols of the longest frame, the start included.
    fn longest(self) -> usize {
        match self {
            Kind::Rs41 => rs41::LONG * 8,
            Kind::Dfm => dfm::BITS * 2,
            Kind::Meteomodem => 32 + meteomodem::LONGEST * 16,
            Kind::Imet => 0,
        }
    }
}

/// A frame that was received, for the Microscope.
#[derive(Clone, Debug)]
pub struct Seen {
    pub kind: Kind,
    /// where it starts, in samples of the channel, and where each symbol was read (its beginning)
    pub at: f64,
    pub times: Vec<f64>,
    pub fit: Match,
    /// the symbols, 1 and -1 being the two frequencies of the start
    pub soft: Vec<f32>,
    /// power of the noise that the filter lets through, measured beside the signal
    pub noise: f32,
    pub report: Option<Report>,
}

struct Search {
    kind: Kind,
    pattern: Vec<i8>,
    grid: Grid,
    filter: Vec<f32>,
    signal: Signal,
    samples: Vec<C32>,
    /// where to look next
    at: f64,
    found: Option<(f64, Match)>,
}

/// For an iMet only every so many of a channel's samples are used.
const THIN: usize = 3;

/// Listens for an iMet.
struct Ear {
    signal: Signal,
    modem: imet::Modem,
    /// where its signal begins, in samples of the channel
    from: f64,
}

/// One place in the band, listened to for every kind of balloon.
pub struct Channel {
    /// bin in the middle
    middle: i64,
    /// Hz from the middle of the band
    pub offset: f64,
    searches: Vec<Search>,
    imet: [Option<Ear>; 2],
    imet_filter: Vec<f32>,
    /// samples to leave out before the next one that counts
    imet_skip: usize,
    /// where the messages of the last second were
    imet_last: Vec<f64>,
    /// what came in the last seconds, believed or not, with the time and whether it had no error
    imet_heard: Vec<(f64, bool, Report)>,
    notch: notch::Notch,
    dfm: dfm::Collector,
    /// seconds
    pub since: f64,
    in_spectrum: f64,
    last_frame: Option<f64>,
    /// keep the frames and the samples, for the Microscope
    pub trace: Option<Vec<Seen>>,
    pub kept: Vec<(Kind, Vec<C32>)>,
}

/// Seconds that the demodulated signal is kept: the longest frame and some more.
const HISTORY_S: f64 = 1.1;

/// A report, the frequency it came on (Hz from the middle of the band) and the signal's strength above the noise in dB.
type Heard = (Report, f64, f32);

impl Channel {
    pub fn new(bank: &Bank, offset: f64, now: f64) -> Self {
        let rate = bank.channel_rate();
        let search = |kind: Kind| {
            let (pass, edge) = kind.filter();
            Search {
                kind,
                pattern: kind.start(),
                grid: Grid::new(&kind.start()),
                filter: bank.filter(pass, edge),
                signal: Signal::filtered_before(rate),
                samples: Vec::new(),
                at: 0.0,
                found: None,
            }
        };
        let middle = bank.nearest(offset);
        Self {
            middle,
            offset: middle as f64 * bank.bin(),
            searches: KINDS.into_iter().map(search).collect(),
            imet: [Some(Ear { signal: Signal::filtered_before(rate / THIN as f64), modem: Default::default(), from: 0.0 }), None],
            imet_filter: bank.filter(Kind::Imet.filter().0, Kind::Imet.filter().1),
            imet_skip: 0,
            imet_last: Vec::new(),
            imet_heard: Vec::new(),
            notch: notch::Notch::new(rate / THIN as f64, Kind::Imet.filter().0 + 1_000.0),
            dfm: Default::default(),
            since: now,
            in_spectrum: now,
            last_frame: None,
            trace: None,
            kept: Vec::new(),
        }
    }

    pub fn process(&mut self, bank: &mut Bank, pieces: &[Piece], now: f64, memory: &mut rs41::Memory, out: &mut Vec<Heard>) {
        let mut wrong_by = None;
        for k in 0..self.searches.len() {
            let s = &mut self.searches[k];
            s.samples.clear();
            for p in pieces {
                bank.channel(p, self.middle, &s.filter, &mut s.samples);
            }
            let rate = s.signal.rate();
            s.signal.push(&s.samples, (HISTORY_S * rate) as usize);
            if self.trace.is_some() {
                let i = self.kept.iter().position(|k| k.0 == s.kind).unwrap_or_else(|| {
                    self.kept.push((s.kind, Vec::new()));
                    self.kept.len() - 1
                });
                self.kept[i].1.extend_from_slice(&s.samples);
            }
            while let Some((start, fit)) = self.searches[k].next_start() {
                let s = &mut self.searches[k];
                // the whole of the longest frame, and a bit for the clock to move
                let len = rate / s.kind.baud();
                if s.signal.end() < start + (s.kind.longest() + 4) as f64 * len {
                    s.found = Some((start, fit));
                    break;
                }
                let (kind, (times, soft)) = (s.kind, read(&s.signal, start, len, fit, s.kind.longest()));
                let (used, report) = understand(kind, &soft, fit, &mut self.dfm, memory);
                let s = &mut self.searches[k];
                // after noise that looked like a start, go on right behind it
                s.at = if used > 0 { times[used.min(times.len() - 1)] - 4.0 * len } else { start + 2.0 * len };
                if used == 0 {
                    continue;
                }
                self.last_frame = Some(now);
                let noise = bank.noise(self.offset, 2.0 * kind.filter().0 + kind.filter().1).max(1e-20);
                let power = s.signal.power(start, used as f64 * len) as f32 / noise;
                if let Some(r) = report.clone() {
                    out.push((r, self.offset + fit.offset as f64, 10.0 * (power - 1.0).max(0.01).log10()));
                }
                if let Some(t) = &mut self.trace {
                    t.push(Seen { kind, at: start, times, fit, soft: soft[..used].to_vec(), noise, report });
                }
                if fit.offset.abs() as f64 > 2.5 * bank.bin() {
                    wrong_by = Some(fit.offset as f64);
                }
            }
        }
        wrong_by = self.imet(bank, pieces, now, out).or(wrong_by);
        // Move the channel to the middle of the signal. The Microscope has its samples from a channel that stays.
        if let Some(d) = wrong_by.filter(|_| self.trace.is_none()) {
            self.middle += bank.nearest(d);
            self.offset = self.middle as f64 * bank.bin();
            self.notch = notch::Notch::new(bank.channel_rate() / THIN as f64, self.notch.reach);
            self.imet[1] = None;
        }
    }

    /// The same for the iMet, whose bits are sounds. Gives how far it is beside the middle, if that is too far.
    fn imet(&mut self, bank: &mut Bank, pieces: &[Piece], now: f64, out: &mut Vec<Heard>) -> Option<f64> {
        let (kind, rate) = (Kind::Imet, bank.channel_rate());
        let mut x = Vec::new();
        pieces.iter().for_each(|p| bank.channel(p, self.middle, &self.imet_filter, &mut x));
        let count = x.len();
        if self.trace.is_some() {
            match self.kept.iter_mut().find(|k| k.0 == kind) {
                Some(k) => k.1.extend_from_slice(&x),
                None => self.kept.push((kind, x.clone())),
            }
        }
        // the filter leaves 12 kHz, for which fewer samples do
        x = x.into_iter().skip(self.imet_skip).step_by(THIN).collect();
        self.imet_skip = (THIN - (count - self.imet_skip) % THIN) % THIN;
        let rate = rate / THIN as f64;
        self.notch.listen(&x);
        let from = self.imet[0].as_ref().map_or(0.0, |e| e.signal.end());
        // As it came, and where there is a steady line beside it, once more without that. Both, because the whistle between
        // the messages makes steady lines, too.
        match (self.notch.line, &self.imet[1]) {
            (None, _) => self.imet[1] = None,
            (Some(_), None) => self.imet[1] = Some(Ear { signal: Signal::filtered_before(rate), modem: Default::default(), from }),
            _ => {}
        }
        let mut wrong_by = None;
        for ear in self.imet.iter_mut().flatten() {
            ear.signal.push(&x, (HISTORY_S * rate) as usize);
            ear.modem.listen(&ear.signal);
            while let Some(mut p) = ear.modem.packet(&ear.signal) {
                let (start, len) = (p.times[0], p.times.len() as f64 * rate / imet::BAUD);
                let bits = rate / imet::BAUD * 3.0;
                if self.imet_last.iter().any(|l| (l - start - ear.from).abs() < bits) {
                    continue; // the other one had it
                }
                let report = imet::read(&p.bytes);
                if let Some(r) = &report {
                    if !imet::likely(r, None) {
                        continue;
                    }
                    self.imet_heard.retain(|h| now - h.0 < KEEP_S);
                    // A single message can be chance, above all after a repair. Two that fit together can't. (In the Microscope there
                    // may be only one.)
                    let fits = r.extra.is_none() && self.imet_heard.iter().any(|h| imet::alike(&h.2, r) && imet::likely(r, Some(&h.2)));
                    let clean = p.repaired == 0;
                    let another = self.imet_heard.iter().any(|h| imet::alike(&h.2, r));
                    let believed = fits || clean && !another && (self.last_frame.is_some() || self.trace.is_some() || self.imet_heard.iter().any(|h| h.1 && now - h.0 < 10.0));
                    if r.extra.is_none() {
                        self.imet_heard.push((now, clean, r.clone()));
                    }
                    if !(believed || clean && r.extra.is_some() && self.last_frame.is_some()) {
                        continue;
                    }
                }
                self.imet_last.retain(|l| start + ear.from - l < 2.0 * rate);
                self.imet_last.push(start + ear.from);
                self.last_frame = Some(now);
                let (pass, edge) = kind.filter();
                let noise = bank.noise(self.offset, 2.0 * pass + edge).max(1e-20);
                let power = ear.signal.power(start, len) as f32 / noise;
                let offset = ear.signal.symbol(start, len);
                if let Some(r) = report.clone() {
                    out.push((r, self.offset + offset as f64, 10.0 * (power - 1.0).max(0.01).log10()));
                }
                if let Some(t) = &mut self.trace {
                    p.times.iter_mut().for_each(|t| *t = (*t + ear.from) * THIN as f64);
                    let fit = Match { offset, deviation: 0.0, quality: 1.0 };
                    t.push(Seen { kind, at: p.times[0], times: p.times, fit, soft: p.soft, noise, report });
                }
                if offset.abs() as f64 > 2.5 * bank.bin() {
                    wrong_by = Some(offset as f64);
                }
            }
            // (for the second one)
            self.notch.remove(&mut x);
        }
        wrong_by
    }
}

/// So many places in a symbol are tried for a start.
const PLACES: usize = 4;

/// The symbols that begin at every quarter of a symbol, worked out once, and how well a pattern fits there. The search needs
/// most of the decoder's time, and this way it is several times faster than with [`Signal::compare`].
struct Grid {
    /// for each of the quarters one symbol after another, so that those of a pattern are side by side
    symbols: [Vec<f32>; PLACES],
    /// number of the first ones, in symbols since the start
    first: usize,
    pattern: Vec<f32>,
    /// mean of the pattern
    lean: f32,
}

impl Grid {
    fn new(pattern: &[i8]) -> Self {
        let pattern: Vec<f32> = pattern.iter().map(|p| *p as f32).collect();
        // (the sum below goes by eights)
        assert!(pattern.len() % 8 == 0);
        Self { symbols: Default::default(), first: 0, lean: pattern.iter().sum::<f32>() / pattern.len() as f32, pattern }
    }

    /// Takes in what is new. `len`: samples in a symbol.
    fn update(&mut self, signal: &Signal, len: f64) {
        let first = (signal.start() / len).ceil() as usize;
        if first > self.first {
            let old = first - self.first;
            self.symbols.iter_mut().for_each(|s| drop(s.drain(..old.min(s.len()))));
            self.first = first;
        }
        for (place, s) in self.symbols.iter_mut().enumerate() {
            let at = |k: usize| (k as f64 + place as f64 / PLACES as f64) * len;
            let mut k = self.first + s.len();
            while at(k) + len <= signal.end() {
                s.push(signal.symbol(at(k), len));
                k += 1;
            }
        }
    }

    /// Quality and deviation at a quarter's number, as [`Signal::compare`] gives them. None: not all of it is there.
    fn compare(&self, quarter: usize) -> Option<(f32, f32)> {
        let from = (quarter / PLACES).checked_sub(self.first)?;
        let y = self.symbols[quarter % PLACES].get(from..from + self.pattern.len())?;
        let (mut s, mut sp, mut ss) = ([0f32; 8], [0f32; 8], [0f32; 8]);
        for (y, p) in y.chunks_exact(8).zip(self.pattern.chunks_exact(8)) {
            for i in 0..8 {
                s[i] += y[i];
                sp[i] += y[i] * p[i];
                ss[i] += y[i] * y[i];
            }
        }
        let n = self.pattern.len() as f32;
        let mean = |v: [f32; 8]| v.iter().sum::<f32>() / n;
        let (s, sp, ss) = (mean(s), mean(sp), mean(ss));
        let room = (1.0 - self.lean * self.lean).max(1e-6);
        let deviation = (sp - s * self.lean) / room;
        Some((deviation.abs() * room.sqrt() / (ss - s * s).max(1e-9).sqrt(), deviation))
    }
}

impl Search {
    /// The next place where the start of a frame may be.
    fn next_start(&mut self) -> Option<(f64, Match)> {
        if let Some(f) = self.found.take() {
            return Some(f);
        }
        let len = self.signal.rate() / self.kind.baud();
        let step = len / PLACES as f64;
        self.at = self.at.max(self.signal.start() + len);
        let last = self.signal.end() - (self.pattern.len() + 2) as f64 * len;
        self.grid.update(&self.signal, len);
        let mut quarter = (self.at / step).ceil() as usize;
        while (quarter as f64) * step < last {
            let (quality, deviation) = self.grid.compare(quarter)?;
            if quality > self.kind.quality() && (800.0..12_000.0).contains(&deviation.abs()) {
                self.at = quarter as f64 * step;
                // the best place within the next symbol
                let (t, _) = (0..5)
                    .map(|k| self.at + k as f64 * step)
                    .map(|t| (t, self.signal.compare(t, len, &self.pattern).quality))
                    .max_by(|a, b| a.1.total_cmp(&b.1))?;
                return Some(self.signal.align(t, len, &self.pattern));
            }
            quarter += 1;
            self.at = quarter as f64 * step;
        }
        None
    }
}

/// Reads `n` symbols from `t` on, each `len` samples long, with a clock that follows the signal's own. Gives where each
/// was, and how far it was from the middle frequency (1 = as far as the start's).
fn read(signal: &Signal, mut t: f64, mut len: f64, fit: Match, n: usize) -> (Vec<f64>, Vec<f32>) {
    let (mut times, mut soft) = (Vec::with_capacity(n), Vec::with_capacity(n));
    let usual = len;
    let value = |t: f64, len: f64| (signal.symbol(t, len) - fit.offset) / fit.deviation;
    for _ in 0..n {
        let y = value(t, len);
        if soft.last().is_some_and(|last: &f32| last * y < 0.0) {
            // Where the frequency changes, a symbol's length around the border has as much of the one as of the other.
            // If this clock is late, it has more of the new one.
            let late = (value(t - len / 2.0, len) * y.signum()).clamp(-0.5, 0.5) as f64 * len / 2.0;
            t -= 0.08 * late;
            len = (len - 0.0008 * late).clamp(usual * 0.995, usual * 1.005);
        }
        times.push(t);
        soft.push(y);
        t += len;
    }
    (times, soft)
}

/// Decodes a frame. Gives how many symbols it has (0 = it was none) and what it says.
fn understand(kind: Kind, soft: &[f32], fit: Match, dfm: &mut dfm::Collector, memory: &mut rs41::Memory) -> (usize, Option<Report>) {
    match kind {
        Kind::Rs41 => {
            // the length is in a byte that can be wrong, too: then the other one fits
            let bit = |i: usize| (soft[rs41::LENGTH * 8 + i] > 0.0) as u8;
            let n = rs41::length((0..8).fold(0, |v, i| v | bit(i) << i) ^ rs41::MASK[rs41::LENGTH % 64]);
            for n in [n, rs41::SHORT + rs41::LONG - n] {
                let f = rs41::frame(&soft[..8 * n]);
                if rs41::blocks(&f.bytes).iter().any(|b| b.ok && b.len > 1) {
                    return (8 * n, rs41::read(&f, memory));
                }
            }
            (0, None)
        }
        Kind::Dfm => {
            // (the start is 32 halves = 16 bits)
            let bits: Vec<f32> = soft.chunks_exact(2).map(|h| h[1] - h[0]).collect();
            let wrong = |p| dfm::words(&bits, p).iter().filter(|w| w.1 > 0).count();
            // Without a checksum, noise is told by its many wrong bits: more than half of the words would have one
            if (0..3).map(wrong).sum::<usize>() > 10 {
                return (0, None);
            }
            (soft.len(), dfm.add(&bits, fit.deviation < 0.0))
        }
        Kind::Meteomodem => match meteomodem::frame(&soft[32..]) {
            Some(f) => (32 + 16 * f.bytes.len(), meteomodem::read(&f.bytes)),
            None => (0, None),
        },
        Kind::Imet => (0, None),
    }
}

// ---------------------------------------------------------------- the balloons

/// A point of a flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// seconds of signal
    pub at: f64,
    pub lat: f64,
    pub lon: f64,
    pub alt: f64,
    pub temperature: Option<f32>,
    pub humidity: Option<f32>,
}

/// One balloon.
#[derive(Clone, Debug, Default)]
pub struct Sonde {
    /// stays the same while the app runs
    pub key: u64,
    /// Hz
    pub freq: f64,
    /// the newest value of everything
    pub now: Report,
    pub first: f64,
    pub last: f64,
    pub position_at: f64,
    pub measured_at: f64,
    pub frames: u64,
    /// above the noise, dB
    pub snr_db: f32,
    /// where it was, oldest first
    pub track: Vec<Point>,
    /// the highest point
    pub top: Option<Point>,
    /// positions in a row that didn't fit the last one
    misfits: u32,
}

impl Sonde {
    pub fn place(&self) -> Option<(f64, f64)> {
        self.now.position.map(|p| (p.0, p.1))
    }
    pub fn alt(&self) -> Option<f64> {
        self.now.position.map(|p| p.2)
    }
    /// The balloon has burst: it is well below its highest point.
    pub fn burst(&self) -> bool {
        self.top.zip(self.alt()).is_some_and(|(t, a)| a < t.alt - 300.0)
    }
    pub fn name(&self) -> String {
        if self.now.serial.is_empty() { format!("{:.3} MHz", self.freq / 1e6) } else { self.now.serial.clone() }
    }

    fn update(&mut self, t: f64, r: Report, freq: f64, snr_db: f32, home: Option<(f64, f64)>) {
        self.frames += 1;
        self.last = t;
        self.freq += if self.frames == 1 { freq } else { 0.2 * (freq - self.freq) };
        self.snr_db += if self.frames == 1 { snr_db } else { 0.2 * (snr_db - self.snr_db) };
        // what this frame doesn't say stays as it was
        let n = &mut self.now;
        fn take<T>(old: &mut Option<T>, new: Option<T>) {
            if new.is_some() {
                *old = new;
            }
        }
        // (an iMet's position alone doesn't tell which one it is)
        if !n.model.starts_with(&r.model) {
            n.model = r.model;
        }
        (n.maker, n.encrypted) = (r.maker, r.encrypted);
        if !r.serial.is_empty() {
            n.serial = r.serial;
        }
        take(&mut n.number, r.number);
        take(&mut n.time, r.time);
        take(&mut n.clock, r.clock);
        take(&mut n.satellites, r.satellites);
        take(&mut n.battery, r.battery);
        take(&mut n.calibration, r.calibration);
        take(&mut n.set_to, r.set_to);
        take(&mut n.extra, r.extra);
        if r.measured != Measured::default() {
            n.measured = r.measured;
            self.measured_at = t;
        }
        let Some((lat, lon, alt)) = r.position else { return };
        if home.is_some_and(|h| distance_bearing(h, (lat, lon)).0 > MAX_RANGE_KM) {
            return;
        }
        if let Some(old) = n.position {
            // even in the jet stream no balloon is faster than 150 m/s
            let (way, time) = (distance_bearing((old.0, old.1), (lat, lon)).0, t - self.position_at);
            if way > 0.5 + 0.15 * time || (alt - old.2).abs() > 500.0 + 150.0 * time {
                self.misfits += 1;
                if self.misfits < 4 {
                    return;
                }
                // the old position was the wrong one
                self.track.clear();
                self.top = None;
            }
        }
        self.misfits = 0;
        n.position = r.position;
        (n.speed, n.heading, n.climb) = (r.speed, r.heading, r.climb);
        if r.speed.is_none() {
            // it doesn't say: from where it was some seconds ago
            if let Some(p) = self.track.iter().rev().find(|p| t - p.at >= 9.0).filter(|p| t - p.at < 60.0) {
                let (way, heading) = distance_bearing((p.lat, p.lon), (lat, lon));
                (n.speed, n.heading, n.climb) = (Some(way * 1000.0 / (t - p.at)), Some(heading), Some((alt - p.alt) / (t - p.at)));
            }
        }
        self.position_at = t;
        let fresh = |v: Option<f64>| v.filter(|_| t - self.measured_at < 5.0).map(|v| v as f32);
        let p = Point { at: t, lat, lon, alt, temperature: fresh(self.now.measured.temperature), humidity: fresh(self.now.measured.humidity) };
        if self.top.is_none_or(|t| alt > t.alt) {
            self.top = Some(p);
        }
        // a point every 5 s: a flight of three hours has 2000
        if self.track.last().is_none_or(|l| t - l.at >= 5.0) {
            self.track.push(p);
        }
    }
}

/// Engine → UI snapshot.
#[derive(Clone, Debug, Default)]
pub struct SondeStatus {
    pub serial: u64,
    /// signal time, for "seen … ago"
    pub now: f64,
    /// heard now first, then the one lost last
    pub sondes: Vec<Sonde>,
    /// signals that are looked into at the moment and are no balloon so far, Hz
    pub unknown: Vec<f64>,
    /// what is received, Hz
    pub band: (f64, f64),
}

/// The whole decoder. Owned by the engine thread while the mode is on.
pub struct Receiver {
    bank: Bank,
    rate: u32,
    center: f64,
    channels: Vec<Channel>,
    /// places that were tried in vain: frequency, until when to leave them alone, and when that was
    tried: Vec<(f64, f64, f64)>,
    memory: rs41::Memory,
    sondes: Vec<Sonde>,
    home: Option<(f64, f64)>,
    now: f64,
    published: f64,
    serial: u64,
    keys: u64,
    /// for the command line: every report
    pub list: Option<Vec<(f64, f64, Report)>>,
}

impl Receiver {
    pub fn new(rate: u32, center: f64) -> Self {
        Self {
            bank: Bank::new(rate as f64),
            rate,
            center,
            channels: Vec::new(),
            tried: Vec::new(),
            memory: Default::default(),
            sondes: Vec::new(),
            home: None,
            now: 0.0,
            published: 0.0,
            serial: 0,
            keys: 0,
            list: None,
        }
    }

    /// Where the antenna is, if known: a position too far away from it is wrong.
    pub fn set_home(&mut self, home: Option<(f64, f64)>) {
        self.home = home;
    }

    /// Another part of the band, or another rate. The balloons stay in the list.
    pub fn tune(&mut self, rate: u32, center: f64) {
        if rate != self.rate || center != self.center {
            self.bank = Bank::new(rate as f64);
            // back here, everything may be tried again, but first what had no turn yet
            for c in self.channels.drain(..).filter(|c| c.last_frame.is_none()) {
                self.tried.push((self.center + c.offset, self.now, self.now));
            }
            self.tried.iter_mut().for_each(|t| t.1 = self.now);
            (self.rate, self.center) = (rate, center);
        }
    }

    /// Decodes a block of IQ. Returns a snapshot when it is time for one.
    pub fn process(&mut self, iq: &[C32]) -> Option<SondeStatus> {
        self.now += iq.len() as f64 / self.rate as f64;
        let pieces = self.bank.push(iq);
        if let Some(found) = self.bank.look() {
            self.open(&found);
        }
        let now = self.now;
        let mut heard = Vec::new();
        for c in &mut self.channels {
            c.process(&mut self.bank, &pieces, now, &mut self.memory, &mut heard);
        }
        for (r, offset, snr) in heard {
            let freq = self.center + offset;
            if let Some(l) = &mut self.list {
                l.push((now, freq, r.clone()));
            }
            self.update(r, freq, snr);
        }
        if now - self.published < 0.5 {
            return None;
        }
        self.published = now;
        self.sondes.retain(|s| now - s.last < FORGET_S);
        Some(self.status())
    }

    /// Opens channels where something is sent, and closes those that are no longer of use.
    fn open(&mut self, found: &[bank::Found]) {
        let (now, center) = (self.now, self.center);
        let mut new = Vec::new();
        for f in found {
            // the width of the widest signal
            match self.channels.iter_mut().find(|c| (c.offset - f.offset).abs() < 8_000.0) {
                Some(c) => c.in_spectrum = now,
                None => new.push(f.offset),
            }
        }
        self.tried.retain(|t| now - t.2 < TRIED_S);
        // Interference can have more lines than there are channels. So that it can't keep a balloon out, a place
        // that was never tried goes first, then the one that was tried longest ago.
        let last = |offset: f64| self.tried.iter().filter(|t| (t.0 - center - offset).abs() < 4_000.0).fold((0.0, 0.0), |a: (f64, f64), t| (a.0.max(t.1), a.1.max(t.2)));
        let mut new: Vec<_> = new.into_iter().map(|o| (o, last(o))).filter(|n| n.1.0 <= now).collect();
        new.sort_by(|a, b| a.1.1.total_cmp(&b.1.1));
        let mut waiting = (self.channels.len() + new.len()).saturating_sub(MOST);
        let tried = &mut self.tried;
        self.channels.retain(|c| {
            let keep = match c.last_frame {
                Some(t) => now - t < KEEP_S,
                None if waiting > 0 && now - c.since >= TRY_S => {
                    waiting -= 1;
                    false
                }
                // a signal that is always there can't block a place for ever
                None => now - c.in_spectrum < TRY_S && now - c.since < 3.0 * TRY_S,
            };
            if !keep && c.last_frame.is_none() {
                tried.push((center + c.offset, now + VAIN_S, now));
            }
            keep
        });
        for (offset, _) in new.into_iter().take(MOST.saturating_sub(self.channels.len())) {
            self.channels.push(Channel::new(&self.bank, offset, now));
        }
    }

    fn update(&mut self, r: Report, freq: f64, snr: f32) {
        // one without a serial number (yet) is known by its frequency
        let same = |s: &Sonde| s.now.maker == r.maker && s.now.serial == r.serial && !r.serial.is_empty();
        // (the iMet never sends one; only one at a time is likely to be heard on a frequency)
        let gone = if r.maker == imet::MAKER { 3600.0 } else { 120.0 };
        let near = |s: &Sonde| {
            s.now.maker == r.maker && (s.now.serial.is_empty() || r.serial.is_empty()) && (s.freq - freq).abs() < 4_000.0 && self.now - s.last < gone
        };
        let i = self.sondes.iter().position(same).or_else(|| self.sondes.iter().position(near)).unwrap_or_else(|| {
            self.keys += 1;
            self.sondes.push(Sonde { key: self.keys, first: self.now, ..Default::default() });
            self.sondes.len() - 1
        });
        self.sondes[i].update(self.now, r, freq, snr, self.home);
    }

    pub fn status(&mut self) -> SondeStatus {
        self.serial += 1;
        let mut sondes = self.sondes.clone();
        // those heard now keep their places, newest balloon first
        let lost = |s: &Sonde| if self.now - s.last < LOST_S { 0.0 } else { self.now - s.last };
        sondes.sort_by(|a, b| lost(a).total_cmp(&lost(b)).then(b.key.cmp(&a.key)));
        let half = self.rate as f64 * 11.0 / 24.0;
        SondeStatus {
            serial: self.serial,
            now: self.now,
            sondes,
            unknown: self.channels.iter().filter(|c| c.last_frame.is_none()).map(|c| self.center + c.offset).collect(),
            band: (self.center - half, self.center + half),
        }
    }
}

/// Everything in a stretch of signal, from its first sample on, for the Microscope: the channels with what they saw.
/// `play` gives the signal to the function that it gets, block by block. It is called twice: first to find out where something is sent.
pub fn examine(rate: u32, play: impl Fn(&mut dyn FnMut(&[C32]))) -> (Bank, Vec<Channel>) {
    let mut bank = Bank::new(rate as f64);
    let mut places: Vec<f64> = Vec::new();
    play(&mut |b| {
        bank.push(b);
        for f in bank.look().unwrap_or_default() {
            if places.len() < MOST_FROZEN && !places.iter().any(|p| (p - f.offset).abs() < 8_000.0) {
                places.push(f.offset);
            }
        }
    });
    let mut bank = Bank::new(rate as f64);
    let mut channels: Vec<Channel> = places.into_iter().map(|p| Channel { trace: Some(Vec::new()), ..Channel::new(&bank, p, 0.0) }).collect();
    let (mut memory, mut heard) = (Default::default(), Vec::new());
    let mut feed = |b: &[C32], end: bool| {
        let pieces = bank.push(b);
        if !end {
            bank.look(); // (measures the noise)
        }
        for c in &mut channels {
            c.process(&mut bank, &pieces, 0.0, &mut memory, &mut heard);
        }
    };
    play(&mut |b| feed(b, false));
    // (a frame is read when the longest one would have ended)
    feed(&vec![C32::default(); rate as usize], true);
    (bank, channels)
}

#[cfg(test)]
pub mod tests {
    use super::example::*;
    use super::*;
    use crate::adsb::demod::tests::{Rng, noise};

    /// A balloon for the test transmitter: kind, frequency from the middle of the band and amplitude.
    /// Each `seconds` long, on noise with a power of 1 in 10 kHz.
    fn sky(rate: f64, seconds: f64, balloons: &[(&str, f64, f64)], seed: u64) -> Vec<C32> {
        let mut x = noise((rate * seconds) as usize, (rate / 10e3 / 2.0).sqrt(), &mut Rng(seed));
        for &(what, freq, snr_db) in balloons {
            let amp = 10f32.powf(snr_db as f32 / 20.0);
            if what == "DFM" {
                let all: Vec<i8> = (0..(seconds / 1.12) as usize).flat_map(|s| dfm_symbols(17_031_234, s, &Flight::after(s as f64))).collect();
                send(&mut x, rate, 0.05, &all, Kind::Dfm, freq, amp);
                continue;
            }
            for s in 0..seconds as usize {
                let f = Flight::after(s as f64);
                let at = s as f64 + 0.11 + freq.abs() / 1e7;
                let (symbols, kind) = match what {
                    "RS41" => (rs41_symbols(&rs41_frame("T1234567", 200 + s as u16, &f, false)), Kind::Rs41),
                    "RS41+" => (rs41_symbols(&rs41_frame("T7654321", 200 + s as u16, &f, true)), Kind::Rs41),
                    "iMet" => {
                        send_imet(&mut x, rate, at, &imet_packets(200 + s as u16, &f), freq, amp);
                        continue;
                    }
                    "M10" => (meteomodem_symbols(&m10_frame(s as u8, &f)), Kind::Meteomodem),
                    _ => (meteomodem_symbols(&m20_frame(s as u8, &f)), Kind::Meteomodem),
                };
                send(&mut x, rate, at, &symbols, kind, freq, amp);
            }
        }
        x
    }

    fn receive(x: &[C32], rate: u32) -> (SondeStatus, Vec<(f64, f64, Report)>) {
        let mut r = Receiver::new(rate, 403e6);
        r.list = Some(Vec::new());
        // blocks of an odd size, so that frames fall across their borders
        for b in x.chunks(rate as usize / 21) {
            r.process(b);
        }
        (r.status(), r.list.take().unwrap())
    }

    fn close(r: &Report, what: &str) {
        let (lat, lon, alt) = r.position.expect(what);
        let s = (alt - 5_500.0) / 5.0;
        let f = Flight::after(s);
        assert!((s - s.round()).abs() < 0.01, "{what}: {r:?}");
        assert!((lat - f.lat).abs() < 2e-6 && (lon - f.lon).abs() < 2e-6, "{what}: {r:?}");
        assert!((r.speed.unwrap() - 21.54).abs() < 0.02 && (r.heading.unwrap() - 68.2).abs() < 0.05 && (r.climb.unwrap() - 5.0).abs() < 0.02, "{r:?}");
        if let Some(t) = r.time {
            assert!((t - f.time).num_milliseconds().abs() < 20, "{what}: {t}, not {}", f.time);
        }
    }

    /// All kinds at the same time, each with what it says.
    #[test]
    fn every_kind_at_once() {
        let rate = 2.4e6;
        let sky = sky(rate, 11.3, &[("RS41", -600_300.0, 18.0), ("RS41+", 250_000.0, 18.0), ("DFM", 400_200.0, 18.0), ("M10", 700_000.0, 20.0), ("M20", -200_000.0, 20.0)], 4);
        let (st, list) = receive(&sky, rate as u32);
        let mut names: Vec<String> = st.sondes.iter().map(|s| format!("{} {}", s.now.model, s.now.serial)).collect();
        names.sort();
        assert_eq!(names, ["DFM-09 17031234", "M10 903-2-14153", "M20 908-3-01164", "RS41 T1234567", "RS41 T7654321"]);
        assert!(st.unknown.is_empty(), "{:?}", st.unknown);
        for (_, _, r) in &list {
            close(r, &r.model);
        }
        for s in &st.sondes {
            let n = list.iter().filter(|l| l.2.maker == s.now.maker && (l.2.serial.is_empty() || l.2.serial == s.now.serial)).count();
            assert!(n >= 6, "{}: {n}", s.name());
            let at = [-600_300.0, 250_000.0, 400_200.0, 700_000.0, -200_000.0].map(|f| (s.freq - 403e6 - f).abs()).into_iter().fold(f64::MAX, f64::min);
            assert!(at < 150.0, "{}: {at} Hz off", s.name());
            assert!((s.snr_db - 18.0).abs() < 4.0, "{}: {} dB", s.name(), s.snr_db);
            assert!(s.now.time.is_some() && s.now.battery.is_some_and(|b| (0.0..7.0).contains(&b)));
        }
        let by = |m: &str| &st.sondes.iter().find(|s| s.now.model == m || s.now.serial == m).unwrap().now;
        assert_eq!(by("T7654321").extra.as_deref(), Some("ozone sensor"));
        assert!((by("DFM-09").measured.temperature.unwrap() + 12.0).abs() < 1.5, "{:?}", by("DFM-09").measured);
        assert!(by("M10").measured.temperature.is_some() && by("M20").measured.temperature.is_some());
    }

    /// The iMet sends neither serial number nor speed.
    #[test]
    fn imet() {
        let rate = 1.024e6;
        let (st, list) = receive(&sky(rate, 24.0, &[("iMet", 100_700.0, 18.0)], 4), rate as u32);
        assert_eq!(st.sondes.len(), 1, "{:?}", st.sondes);
        let (s, n) = (&st.sondes[0], &st.sondes[0].now);
        assert!(list.len() > 40, "{}", list.len());
        assert_eq!((n.model.as_str(), n.satellites, n.battery), ("iMet-4", Some(9), Some(5.9)));
        assert!((s.freq - 403_100_700.0).abs() < 150.0 && (s.snr_db - 18.0).abs() < 4.0, "{} {}", s.freq, s.snr_db);
        let f = Flight::after(23.0);
        let (lat, lon, alt) = n.position.unwrap();
        assert!((lat - f.lat).abs() < 1e-5 && (lon - f.lon).abs() < 1e-5 && (alt - f.alt).abs() < 1.0, "{n:?}");
        assert_eq!(n.clock, Some(f.time.time()));
        assert!((n.speed.unwrap() - 21.5).abs() < 1.5 && (n.heading.unwrap() - 68.2).abs() < 3.0 && (n.climb.unwrap() - 5.0).abs() < 0.5, "{n:?}");
        assert_eq!(n.measured, Measured { temperature: Some(-18.5), humidity: Some(40.0), pressure: Some(500.25) });
    }

    /// A packet that noise made, or that was repaired wrongly, is no balloon.
    #[test]
    fn imet_says_likely_things() {
        let p = imet_packets(7, &Flight::after(0.0));
        let (place, air) = (imet::read(&p[..18]).unwrap(), imet::read(&p[18..]).unwrap());
        let later = imet_packets(37, &Flight::after(30.0));
        assert!(imet::likely(&place, None) && imet::likely(&air, None) && imet::likely(&imet::read(&later[..18]).unwrap(), Some(&place)));
        let wrong = Report { position: Some((54.0, 0.0, 6_808.0)), ..place.clone() };
        assert!(!imet::likely(&wrong, Some(&place)));
        // one alone isn't believed
        let rate = 512e3;
        let mut x = sky(rate, 4.0, &[], 3);
        send_imet(&mut x, rate, 1.0, &p[..18], 90_000.0, 8.0);
        assert!(receive(&x, rate as u32).0.sondes.is_empty());
    }

    /// A steady carrier beside an iMet, stronger than it.
    #[test]
    fn imet_beside_a_carrier() {
        let rate = 1.024e6;
        let mut x = sky(rate, 16.0, &[("iMet", 100_000.0, 12.0)], 6);
        for (i, v) in x.iter_mut().enumerate() {
            *v += C32::from_polar(6.0, ((i as f64 * 100_435.0 / rate).fract() * std::f64::consts::TAU) as f32);
        }
        let (st, list) = receive(&x, rate as u32);
        assert!(list.len() >= 22, "{}", list.len());
        assert_eq!(st.sondes.len(), 1);
    }

    /// When all of the calibration data are there, an RS41 gives temperature and humidity.
    #[test]
    fn rs41_sensors() {
        let mut memory = Default::default();
        let mut last = None;
        for n in 0..51 {
            let f = Flight::after(n as f64);
            let b = rs41_frame("T1234567", n, &f, false);
            last = rs41::read(&rs41::Frame { bytes: b, ..Default::default() }, &mut memory);
        }
        let r = last.unwrap();
        assert_eq!((r.model.as_str(), r.calibration, r.set_to), ("RS41-SG", Some(1.0), Some(403.49e6)));
        assert!((r.measured.temperature.unwrap() + 18.5).abs() < 0.02, "{r:?}");
        assert!((r.measured.humidity.unwrap() - 40.0).abs() < 0.2, "{r:?}");
        assert_eq!(r.measured.pressure, None);
    }

    /// Weak signals: how many of the frames come through.
    #[test]
    fn weak_signals() {
        let rate = 1.024e6;
        for (what, snr, least) in [("RS41", 7.0, 8), ("DFM", 9.0, 5), ("M20", 13.0, 7), ("iMet", 7.0, 15)] {
            let n = receive(&sky(rate, 11.0, &[(what, 150_000.0, snr)], 7), rate as u32).1.len();
            assert!(n >= least, "{what} at {snr} dB: {n}");
        }
    }

    /// Prints how many of 20 frames arrive at each signal-to-noise ratio (in 10 kHz).
    #[test]
    #[ignore]
    fn sensitivity() {
        let rate = 512e3;
        // `SONDE_KIND`: only one of them
        let only = std::env::var("SONDE_KIND").unwrap_or_default();
        for what in ["RS41", "DFM", "M10", "M20", "iMet"].into_iter().filter(|k| only.is_empty() || *k == only) {
            let n = |snr: i32| receive(&sky(rate, 21.0, &[(what, 90_000.0, snr as f64)], 11), rate as u32).1.len();
            println!("{what:5} {}", (3..=15).map(|s| format!("{s} dB: {}", n(s))).collect::<Vec<_>>().join("  "));
        }
    }

    /// Decodes recordings, for checks with real balloons: `SONDE_FILES` = names as the FILE source knows them, with `;` between them.
    #[test]
    #[ignore]
    fn recordings() {
        for path in std::env::var("SONDE_FILES").unwrap().split(';') {
            let (f, r, fmt) = crate::source::file::parse_file_name(path);
            let (raw, mut x) = (std::fs::read(path).unwrap(), Vec::new());
            crate::source::convert(fmt.unwrap(), &raw, &mut x);
            let mut rx = Receiver::new(r.unwrap(), f.unwrap() as f64);
            rx.list = Some(Vec::new());
            x.chunks(r.unwrap() as usize / 20).for_each(|b| {
                rx.process(b);
            });
            println!("{path}: {} s", x.len() as f64 / r.unwrap() as f64);
            for (t, f, r) in rx.list.take().unwrap() {
                println!("{t:7.2} {:.4} {r:?}", f / 1e6);
            }
        }
    }

    /// Nothing but noise and a carrier gives no balloon.
    #[test]
    fn noise_is_no_balloon() {
        let rate = 1.024e6;
        let mut x = sky(rate, 10.0, &[], 2);
        for (i, v) in x.iter_mut().enumerate() {
            *v += C32::from_polar(5.0, ((i as f64 * 0.1003).fract() * std::f64::consts::TAU) as f32);
        }
        let mut r = Receiver::new(rate as u32, 403e6);
        r.list = Some(Vec::new());
        r.channels.push(Channel { last_frame: Some(0.0), ..Channel::new(&r.bank, 50_000.0, 0.0) });
        for b in x.chunks(50_000) {
            r.process(b);
        }
        assert!(r.list.unwrap().is_empty());
        assert!(r.channels.iter().all(|c| c.offset == r.channels[0].offset));
    }

    /// Prints how much of the time the decoder needs with all channels in use.
    #[test]
    #[ignore]
    fn load() {
        for rate in [2.4e6, 8e6] {
            let mut x = sky(rate, 4.0, &[("iMet", 100_000.0, 15.0)], 5);
            for k in (0..14).filter(|k| *k != 7) {
                let freq = (k as f64 - 6.7) * 120_000.0;
                for (i, v) in x.iter_mut().enumerate() {
                    *v += C32::from_polar((rate / 1e6) as f32, ((i as f64 * freq / rate).fract() * std::f64::consts::TAU + (i as f64 / rate * 9e3).sin() * 1.5) as f32);
                }
            }
            let mut r = Receiver::new(rate as u32, 403e6);
            let t = std::time::Instant::now();
            x.chunks(rate as usize / 20).for_each(|b| {
                r.process(b);
            });
            println!("{rate}: {} channels, {:.0} % of the time", r.channels.len(), t.elapsed().as_secs_f64() / 4.0 * 100.0);
        }
    }

    /// Interference on many more places than there are channels, all stronger than the balloon, and a receiver that
    /// stays only a few seconds on each part of the band.
    #[test]
    fn interference_keeps_no_balloon_out() {
        let rate = 1.024e6;
        let mut x = sky(rate, 7.0, &[("RS41", 103_000.0, 15.0)], 5);
        let mut rng = Rng(9);
        for k in (0..26).filter(|k| *k != 16) {
            // (a line that noise makes 3 kHz wide)
            let (freq, mut a) = (-430e3 + 33e3 * k as f64, C32::default());
            let wide = noise(x.len() / 300 + 1, 1.0, &mut rng);
            for (i, v) in x.iter_mut().enumerate() {
                a += (wide[i / 300] - a) * 0.02;
                *v += a * 12.0 * C32::from_polar(1.0, ((i as f64 * freq / rate).fract() * std::f64::consts::TAU) as f32);
            }
        }
        let mut r = Receiver::new(rate as u32, 403e6);
        for _ in 0..3 {
            for b in x.chunks(50_000) {
                r.process(b);
            }
            assert!(r.channels.len() <= MOST);
            r.tune(rate as u32, 405e6);
            r.tune(rate as u32, 403e6);
        }
        assert_eq!(r.status().sondes.len(), 1);
    }

    /// The flight: highest point, burst, and a position that can't be right.
    #[test]
    fn follows_a_flight() {
        let mut s = Sonde::default();
        let at = |t: f64, lat: f64, alt: f64| (t, Report { maker: "x", position: Some((lat, 5.0, alt)), ..Default::default() });
        for (t, r) in [at(0.0, 52.0, 30_000.0), at(1.0, 52.0001, 30_005.0), at(2.0, 12.0, 30_010.0), at(7.0, 52.0005, 30_030.0), at(60.0, 52.005, 28_000.0)] {
            s.update(t, r, 403e6, 10.0, Some((51.0, 5.0)));
        }
        assert_eq!((s.track.len(), s.burst(), s.top.unwrap().alt, s.frames), (3, true, 30_030.0, 5));
        assert_eq!(s.place(), Some((52.005, 5.0)));
    }

    #[test]
    fn earth_and_air() {
        let f = Flight { lat: -33.0, lon: 151.0, alt: 21_000.0, ..Flight::after(0.0) };
        let b = rs41_frame("T1234567", 0, &f, false);
        let (lat, lon, alt) = rs41::read(&rs41::Frame { bytes: b, ..Default::default() }, &mut Default::default()).unwrap().position.unwrap();
        assert!((lat + 33.0).abs() < 1e-6 && (lon - 151.0).abs() < 1e-6 && (alt - 21_000.0).abs() < 0.02);
        for (h, p) in [(0.0, 1013.25), (5_500.0, 505.0), (11_001.0, 226.3), (32_001.0, 8.68)] {
            assert!((standard_pressure(h) / p - 1.0).abs() < 0.01);
        }
        assert!((saturation(20.0) - 2338.0).abs() < 5.0);
    }
}
